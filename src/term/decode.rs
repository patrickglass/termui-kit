//! Terminal input bytes become termui [`Input`].
//!
//! A terminal in raw mode sends keys as bytes: printable text as UTF-8,
//! control keys as C0 bytes, and everything else as escape sequences (CSI
//! `ESC [`, SS3 `ESC O`). [`Decoder`] keeps the bytes of an unfinished sequence
//! between reads and turns each complete one into an input. It understands:
//!
//! - text, Enter (CR), Tab, Backspace (DEL), Ctrl+letter, Ctrl+Space, and
//!   Alt+key as `ESC` before the key;
//! - cursor, editing, and function keys in their xterm forms, with the xterm
//!   modifier parameter (`CSI 1;5A` is Ctrl+Up);
//! - the kitty keyboard protocol's `CSI code;modifiers:kind u` form, which
//!   [`Terminal`](super::Terminal) turns on (disambiguate) so Shift+Enter and the like are reported,
//!   including key repeats and releases;
//! - SGR, rxvt, and X10 mouse reports, bracketed paste, and focus in and out.
//!
//! A sequence termui has no name for (F25, a lock key, a reply to a query) is
//! consumed and dropped; bytes that are not a sequence termui reads are dropped
//! one sequence at a time, so the next key still decodes.

use crate::input::{
    Input, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

/// Decodes a terminal's input as a byte stream: an unfinished sequence is kept
/// until its next bytes arrive, whatever the reads were.
///
/// `ESC` is both the Esc key and the start of every sequence. A lone `ESC`,
/// and `ESC [` or `ESC O` with nothing after them, stay pending; the reader
/// calls [`Decoder::flush`] once no byte has arrived for [`ESC_QUIET`], which
/// makes them Esc, Alt+`[`, and Alt+`O`.
///
/// Between `ESC [ 200 ~` and `ESC [ 201 ~` the bytes are pasted text, never
/// keys. A paste is handed on in pieces of at most [`PASTE_PIECE`] bytes, each
/// ending on a character boundary, so a long paste is never held whole.
#[derive(Debug, Default)]
pub(crate) struct Decoder {
    pending: Vec<u8>,
    /// The paste so far, from its start marker on, until its end marker.
    paste: Option<Vec<u8>>,
    /// An overlong sequence is being dropped: its bytes are skipped through its
    /// final byte, or up to an `ESC`, which starts the next sequence.
    discarding: bool,
}

/// How long the input may be quiet before pending bytes are taken as keys.
pub(crate) const ESC_QUIET: std::time::Duration = std::time::Duration::from_millis(50);

/// The longest unfinished sequence kept; longer ones are not a sequence termui
/// reads, and are dropped.
const MAX_SEQUENCE: usize = 64;

/// The most pasted bytes held before they are handed on as one
/// [`Input::Paste`].
pub(crate) const PASTE_PIECE: usize = 1 << 20;

/// What the bytes so far make.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    /// The start of a sequence; more bytes are needed.
    More,
    /// A complete sequence, and the input it names, if termui has a name for it.
    Done(Option<Input>),
    /// The Esc key, from the first byte only; the rest stays pending (`ESC ESC`
    /// is Esc, then the start of whatever follows).
    EscThenRest,
    /// The start of a bracketed paste.
    PasteStart,
    /// The first `n` bytes are not UTF-8; they are dropped and the rest is
    /// decoded again.
    Skip(usize),
    /// Bytes that are not a sequence termui reads; they are dropped.
    Bad,
}

impl Decoder {
    /// Decode `bytes`, the next bytes of the stream.
    pub(crate) fn feed(&mut self, bytes: &[u8]) -> Vec<Input> {
        let mut out = Vec::new();
        for &byte in bytes {
            if let Some(paste) = &mut self.paste {
                paste.push(byte);
                if paste.ends_with(PASTE_END) {
                    paste.truncate(paste.len() - PASTE_END.len());
                    out.push(Input::Paste(String::from_utf8_lossy(paste).into_owned()));
                    self.paste = None;
                } else if paste.len() >= PASTE_PIECE {
                    out.push(Input::Paste(take_paste_piece(paste)));
                }
                continue;
            }
            if self.discarding {
                if byte != 0x1B {
                    self.discarding = !is_final(byte);
                    continue;
                }
                self.discarding = false;
            }
            // An ESC cannot continue a sequence: it ends an unfinished one, and
            // starts its own. (A lone pending ESC is handled by the parser.)
            if byte == 0x1B && self.pending.len() > 1 && self.pending[0] == 0x1B {
                self.pending.clear();
            }
            self.pending.push(byte);
            self.decode_pending(&mut out);
        }
        out
    }

    /// Decode what is pending, as far as it goes.
    fn decode_pending(&mut self, out: &mut Vec<Input>) {
        while !self.pending.is_empty() {
            match parse(&self.pending) {
                // Only a CSI sequence grows this long. Its remaining bytes are
                // dropped with it, through its final byte.
                Step::More if self.pending.len() > MAX_SEQUENCE => {
                    self.pending.clear();
                    self.discarding = true;
                }
                Step::More => return,
                Step::Done(input) => {
                    out.extend(input);
                    self.pending.clear();
                }
                Step::EscThenRest => {
                    out.push(Input::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
                    self.pending.remove(0);
                }
                Step::PasteStart => {
                    self.pending.clear();
                    self.paste = Some(Vec::new());
                }
                Step::Skip(count) => {
                    self.pending.drain(..count);
                }
                Step::Bad => self.pending.clear(),
            }
        }
    }

    /// The input went quiet: pending `ESC`, `ESC [`, or `ESC O` become Esc,
    /// Alt+`[`, or Alt+`O`, and any other unfinished escape sequence is
    /// dropped. An unfinished character (also after the ESC of Alt) and a
    /// paste keep waiting for their bytes.
    pub(crate) fn flush(&mut self) -> Vec<Input> {
        if !self.awaits_quiet() {
            return Vec::new();
        }
        self.discarding = false;
        let pending = std::mem::take(&mut self.pending);
        let alt = |ch| {
            let mut event = match parse_char(&[ch]) {
                Step::Done(Some(Input::Key(event))) => event,
                _ => unreachable!("an ASCII letter is a key"),
            };
            event.modifiers.insert(KeyModifiers::ALT);
            vec![Input::Key(event)]
        };
        match pending.as_slice() {
            [0x1B] => vec![Input::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))],
            [0x1B, b'['] => alt(b'['),
            [0x1B, b'O'] => alt(b'O'),
            _ => Vec::new(),
        }
    }

    /// Whether bytes of an unfinished sequence or a paste are held.
    #[cfg(test)]
    pub(crate) fn is_pending(&self) -> bool {
        !self.pending.is_empty() || self.paste.is_some()
    }

    /// Whether held bytes are waiting for [`ESC_QUIET`]: an unfinished
    /// escape sequence, or the rest of one too long to keep, which a quiet
    /// input resolves or drops. An unfinished character, with or without the
    /// ESC of Alt before it, and a paste only wait for their bytes.
    pub(crate) fn awaits_quiet(&self) -> bool {
        self.discarding || (self.pending.first() == Some(&0x1B) && !self.alt_character_pending())
    }

    /// Whether the held bytes are ESC and the start of a multi-byte character:
    /// Alt with a character whose bytes are still arriving.
    fn alt_character_pending(&self) -> bool {
        self.pending.first() == Some(&0x1B)
            && self
                .pending
                .get(1)
                .is_some_and(|&lead| (0xC2..=0xF4).contains(&lead))
    }
}

/// Take the start of `paste` up to a character boundary, keeping back the
/// bytes that may begin the end marker. A character that the cut would split
/// waits for the next piece.
fn take_paste_piece(paste: &mut Vec<u8>) -> String {
    let limit = paste.len() - (PASTE_END.len() - 1);
    // The last lead byte within a character's width of the cut, if the
    // character it starts runs past the cut. Malformed bytes before it do not
    // change this.
    let split = (limit.saturating_sub(3)..limit)
        .rev()
        .find(|&at| !is_continuation(paste[at]))
        .filter(|&at| at + char_width(paste[at]) > limit);
    let end = split.unwrap_or(limit);
    let piece: Vec<u8> = paste.drain(..end).collect();
    String::from_utf8_lossy(&piece).into_owned()
}

fn is_continuation(byte: u8) -> bool {
    byte & 0xC0 == 0x80
}

/// The width of the UTF-8 character a lead byte starts (1 for anything that is
/// not a lead byte).
fn char_width(lead: u8) -> usize {
    match lead {
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF7 => 4,
        _ => 1,
    }
}

fn key(code: KeyCode, modifiers: KeyModifiers) -> Step {
    Step::Done(Some(Input::Key(KeyEvent::new(code, modifiers))))
}

fn plain(code: KeyCode) -> Step {
    key(code, KeyModifiers::NONE)
}

/// Decode the start of `buffer`.
fn parse(buffer: &[u8]) -> Step {
    let Some(&first) = buffer.first() else {
        return Step::More;
    };
    match first {
        0x1B => parse_escape(buffer),
        b'\r' => plain(KeyCode::Enter),
        b'\t' => plain(KeyCode::Tab),
        0x7F => plain(KeyCode::Backspace),
        // Raw mode sends CR for Enter, so LF is Ctrl+J, as the other C0 bytes
        // are Ctrl+letter.
        byte @ 0x01..=0x1A => key(
            KeyCode::Char(char::from(byte - 0x01 + b'a')),
            KeyModifiers::CONTROL,
        ),
        byte @ 0x1C..=0x1F => key(
            KeyCode::Char(char::from(byte - 0x1C + b'4')),
            KeyModifiers::CONTROL,
        ),
        0x00 => key(KeyCode::Char(' '), KeyModifiers::CONTROL),
        _ => parse_char(buffer),
    }
}

/// One UTF-8 character. An uppercase letter carries Shift.
fn parse_char(buffer: &[u8]) -> Step {
    match std::str::from_utf8(buffer) {
        Ok(text) => match text.chars().next() {
            Some(ch) if ch.is_uppercase() => key(KeyCode::Char(ch), KeyModifiers::SHIFT),
            Some(ch) => plain(KeyCode::Char(ch)),
            None => Step::More,
        },
        // An incomplete character waits for its other bytes. Bytes that are
        // not UTF-8 are dropped, and what follows them is decoded again.
        Err(error) if error.error_len().is_none() && buffer.len() < 4 => Step::More,
        Err(error) => Step::Skip(error.error_len().unwrap_or(buffer.len()).max(1)),
    }
}

fn parse_escape(buffer: &[u8]) -> Step {
    let Some(&second) = buffer.get(1) else {
        return Step::More;
    };
    match second {
        b'O' => parse_ss3(buffer),
        b'[' => parse_csi(buffer),
        0x1B => Step::EscThenRest,
        // ESC before a key is Alt with that key.
        _ => match parse(&buffer[1..]) {
            Step::Done(Some(Input::Key(mut event))) => {
                event.modifiers.insert(KeyModifiers::ALT);
                Step::Done(Some(Input::Key(event)))
            }
            // The ESC goes with the bytes that are not UTF-8.
            Step::Skip(count) => Step::Skip(count + 1),
            other => other,
        },
    }
}

/// The key a final letter names in `ESC O X` and `CSI … X`: a cursor key,
/// Home or End, or F1 to F4.
fn letter_key(letter: u8) -> Option<KeyCode> {
    Some(match letter {
        b'A' => KeyCode::Up,
        b'B' => KeyCode::Down,
        b'C' => KeyCode::Right,
        b'D' => KeyCode::Left,
        b'H' => KeyCode::Home,
        b'F' => KeyCode::End,
        b'P'..=b'S' => KeyCode::F(1 + letter - b'P'),
        _ => return None,
    })
}

/// `ESC O` and one letter: cursor keys in application mode, and F1 to F4.
fn parse_ss3(buffer: &[u8]) -> Step {
    let Some(&last) = buffer.get(2) else {
        return Step::More;
    };
    letter_key(last).map_or(Step::Bad, plain)
}

const PASTE_START: &[u8] = b"\x1B[200~";
const PASTE_END: &[u8] = b"\x1B[201~";

fn parse_csi(buffer: &[u8]) -> Step {
    let Some(&third) = buffer.get(2) else {
        return Step::More;
    };
    match third {
        b'Z' => plain(KeyCode::BackTab),
        b'I' => Step::Done(Some(Input::Focus(true))),
        b'O' => Step::Done(Some(Input::Focus(false))),
        // The Linux console's F1 to F5: `ESC [ [ A` to `ESC [ [ E`.
        b'[' => match buffer.get(3) {
            None => Step::More,
            Some(&letter @ b'A'..=b'E') => plain(KeyCode::F(1 + letter - b'A')),
            Some(_) => Step::Bad,
        },
        b'M' => parse_x10_mouse(buffer),
        b'<' => match buffer.last() {
            Some(&last) if buffer.len() > 3 && is_final(last) => match last {
                b'm' | b'M' => parse_sgr_mouse(buffer),
                _ => Step::Bad,
            },
            _ => Step::More,
        },
        // Replies to queries (`CSI ? flags u`, `CSI ? … c`): nothing to report.
        b'?' => match buffer.last() {
            Some(&last) if buffer.len() > 3 && is_final(last) => Step::Done(None),
            _ => Step::More,
        },
        b';' | b'0'..=b'9' => parse_numbered(buffer),
        letter => letter_key(letter).map_or(Step::Bad, plain),
    }
}

/// The final byte of a CSI sequence.
fn is_final(byte: u8) -> bool {
    (0x40..=0x7E).contains(&byte)
}

/// A CSI sequence with numeric parameters, once its final byte is in.
fn parse_numbered(buffer: &[u8]) -> Step {
    if buffer == PASTE_START {
        return Step::PasteStart;
    }
    let last = buffer[buffer.len() - 1];
    if buffer.len() == 3 || !is_final(last) {
        return Step::More;
    }
    let Ok(params) = std::str::from_utf8(&buffer[2..buffer.len() - 1]) else {
        return Step::Bad;
    };
    match last {
        b'~' => parse_tilde(params),
        b'u' => parse_kitty(params),
        b'M' => parse_rxvt_mouse(params),
        // A cursor report. The question is asked from the first column, so it
        // cannot be a modified F3, whose second number is never 1.
        b'R' if params.ends_with(";1") => match params[..params.len() - 2].parse::<u16>() {
            Ok(row) if row > 0 => Step::Done(Some(Input::CursorRow(row - 1))),
            _ => Step::Bad,
        },
        letter => parse_modified_letter(params, letter),
    }
}

/// The modifier parameter, `mask` or `mask:kind`, as modifiers and a key kind.
/// The mask is one more than the bits: 1 Shift, 2 Alt, 4 Ctrl, 8 Super (16
/// Hyper and 32 Meta have no termui name and are dropped).
fn modifiers_and_kind(field: Option<&str>) -> Option<(KeyModifiers, KeyEventKind)> {
    let Some(field) = field else {
        return Some((KeyModifiers::NONE, KeyEventKind::Press));
    };
    let mut parts = field.split(':');
    let mask: u8 = parts.next()?.parse().ok()?;
    let kind = match parts.next().map(str::parse::<u8>) {
        None => KeyEventKind::Press,
        Some(Ok(2)) => KeyEventKind::Repeat,
        Some(Ok(3)) => KeyEventKind::Release,
        Some(Ok(_)) => KeyEventKind::Press,
        Some(Err(_)) => return None,
    };
    let bits = mask.saturating_sub(1);
    let mut modifiers = KeyModifiers::NONE;
    for (bit, modifier) in [
        (1, KeyModifiers::SHIFT),
        (2, KeyModifiers::ALT),
        (4, KeyModifiers::CONTROL),
        (8, KeyModifiers::SUPER),
    ] {
        if bits & bit != 0 {
            modifiers.insert(modifier);
        }
    }
    Some((modifiers, kind))
}

fn event(code: KeyCode, modifiers: KeyModifiers, kind: KeyEventKind) -> Step {
    let mut modifiers = modifiers;
    // BackTab is Shift+Tab already; keeping Shift would print it twice.
    if code == KeyCode::BackTab {
        modifiers.remove(KeyModifiers::SHIFT);
    }
    Step::Done(Some(Input::Key(KeyEvent {
        code,
        modifiers,
        kind,
    })))
}

/// `CSI 1;mod X`, or the older `CSI mod X`: a cursor key or F1 to F4 with
/// modifiers.
fn parse_modified_letter(params: &str, letter: u8) -> Step {
    let fields: Vec<&str> = params.split(';').collect();
    let modifier = match fields.as_slice() {
        [only] => Some(*only),
        [_, modifier, ..] => Some(*modifier),
        [] => None,
    };
    let Some((modifiers, kind)) = modifiers_and_kind(modifier) else {
        return Step::Bad;
    };
    let Some(code) = letter_key(letter) else {
        return Step::Bad;
    };
    event(code, modifiers, kind)
}

/// `CSI n;mod ~`: editing keys, and F5 to F20 in xterm's numbering, which
/// skips 16, 22, 27, and 30 (F15 is 28, F17 is 31).
fn parse_tilde(params: &str) -> Step {
    let mut fields = params.split(';');
    let Some(Ok(number)) = fields.next().map(str::parse::<u8>) else {
        return Step::Bad;
    };
    let Some((modifiers, kind)) = modifiers_and_kind(fields.next()) else {
        return Step::Bad;
    };
    let code = match number {
        1 | 7 => KeyCode::Home,
        2 => KeyCode::Insert,
        3 => KeyCode::Delete,
        4 | 8 => KeyCode::End,
        5 => KeyCode::PageUp,
        6 => KeyCode::PageDown,
        n @ 11..=15 => KeyCode::F(n - 10),
        n @ 17..=21 => KeyCode::F(n - 11),
        n @ 23..=26 => KeyCode::F(n - 12),
        n @ 28..=29 => KeyCode::F(n - 13),
        n @ 31..=34 => KeyCode::F(n - 14),
        _ => return Step::Bad,
    };
    event(code, modifiers, kind)
}

/// The kitty keyboard protocol: `CSI code[:shifted];mod[:kind] u`.
fn parse_kitty(params: &str) -> Step {
    let mut fields = params.split(';');
    let mut codes = fields.next().unwrap_or_default().split(':');
    let Some(Ok(codepoint)) = codes.next().map(str::parse::<u32>) else {
        return Step::Bad;
    };
    let Some((mut modifiers, kind)) = modifiers_and_kind(fields.next()) else {
        return Step::Bad;
    };
    let code = match kitty_functional(codepoint) {
        Some(Some(code)) => code,
        // A key termui has no name for (a lock key, media, a lone modifier).
        Some(None) => return Step::Done(None),
        None => match char::from_u32(codepoint) {
            Some('\x1B') => KeyCode::Esc,
            Some('\r') => KeyCode::Enter,
            Some('\t') if modifiers.contains(KeyModifiers::SHIFT) => KeyCode::BackTab,
            Some('\t') => KeyCode::Tab,
            Some('\x7F') => KeyCode::Backspace,
            Some(ch) => KeyCode::Char(ch),
            None => return Step::Bad,
        },
    };
    // With Shift, the second code is the shifted key (`A` for `a`); it
    // carries the Shift itself.
    let mut code = code;
    if modifiers.contains(KeyModifiers::SHIFT)
        && let Some(shifted) = codes
            .next()
            .and_then(|text| text.parse::<u32>().ok())
            .and_then(char::from_u32)
    {
        code = KeyCode::Char(shifted);
        modifiers.remove(KeyModifiers::SHIFT);
    }
    event(code, modifiers, kind)
}

/// Kitty's private-use codes for keys without a character. `None` is not one
/// of them; `Some(None)` is one termui has no name for.
fn kitty_functional(codepoint: u32) -> Option<Option<KeyCode>> {
    let keypad = |ch| Some(Some(KeyCode::Char(ch)));
    match codepoint {
        57399..=57408 => keypad(char::from(b'0' + (codepoint - 57399) as u8)),
        57409 => keypad('.'),
        57410 => keypad('/'),
        57411 => keypad('*'),
        57412 => keypad('-'),
        57413 => keypad('+'),
        57414 => Some(Some(KeyCode::Enter)),
        57415 => keypad('='),
        57416 => keypad(','),
        57417 => Some(Some(KeyCode::Left)),
        57418 => Some(Some(KeyCode::Right)),
        57419 => Some(Some(KeyCode::Up)),
        57420 => Some(Some(KeyCode::Down)),
        57421 => Some(Some(KeyCode::PageUp)),
        57422 => Some(Some(KeyCode::PageDown)),
        57423 => Some(Some(KeyCode::Home)),
        57424 => Some(Some(KeyCode::End)),
        57425 => Some(Some(KeyCode::Insert)),
        57426 => Some(Some(KeyCode::Delete)),
        // F13 to F24; F25 to F35 have no termui name.
        57376..=57387 => Some(Some(KeyCode::F(13 + (codepoint - 57376) as u8))),
        // Lock keys, Print Screen, Pause, Menu, F25 to F35, keypad Begin,
        // media keys, and the modifier keys themselves.
        57358..=57363 | 57388..=57398 | 57427..=57454 => Some(None),
        _ => None,
    }
}

/// The mouse button byte of xterm's reports, as a kind and modifiers.
fn mouse_button(cb: u16) -> Option<(MouseEventKind, KeyModifiers)> {
    let number = (cb & 0b11) | ((cb & 0b1100_0000) >> 4);
    let dragging = cb & 0b10_0000 != 0;
    let kind = match (number, dragging) {
        (0, false) => MouseEventKind::Down(MouseButton::Left),
        (1, false) => MouseEventKind::Down(MouseButton::Middle),
        (2, false) => MouseEventKind::Down(MouseButton::Right),
        (0, true) => MouseEventKind::Drag(MouseButton::Left),
        (1, true) => MouseEventKind::Drag(MouseButton::Middle),
        (2, true) => MouseEventKind::Drag(MouseButton::Right),
        (3, false) => MouseEventKind::Up(MouseButton::Left),
        (3..=5, true) => MouseEventKind::Moved,
        (4, false) => MouseEventKind::ScrollUp,
        (5, false) => MouseEventKind::ScrollDown,
        (6, false) => MouseEventKind::ScrollLeft,
        (7, false) => MouseEventKind::ScrollRight,
        _ => return None,
    };
    let mut modifiers = KeyModifiers::NONE;
    for (bit, modifier) in [
        (0b100, KeyModifiers::SHIFT),
        (0b1000, KeyModifiers::ALT),
        (0b1_0000, KeyModifiers::CONTROL),
    ] {
        if cb & bit != 0 {
            modifiers.insert(modifier);
        }
    }
    Some((kind, modifiers))
}

fn mouse(kind: MouseEventKind, modifiers: KeyModifiers, column: u16, row: u16) -> Step {
    Step::Done(Some(Input::Mouse(MouseEvent {
        kind,
        column,
        row,
        modifiers,
        hit: None,
    })))
}

/// `CSI < b;x;y M` (press) or `m` (release), with 1-based cells.
fn parse_sgr_mouse(buffer: &[u8]) -> Step {
    let Ok(params) = std::str::from_utf8(&buffer[3..buffer.len() - 1]) else {
        return Step::Bad;
    };
    let mut fields = params.split(';').map(str::parse::<u16>);
    let (Some(Ok(cb)), Some(Ok(x)), Some(Ok(y))) = (fields.next(), fields.next(), fields.next())
    else {
        return Step::Bad;
    };
    let Some((mut kind, modifiers)) = mouse_button(cb) else {
        return Step::Bad;
    };
    if buffer.last() == Some(&b'm')
        && let MouseEventKind::Down(button) = kind
    {
        kind = MouseEventKind::Up(button);
    }
    mouse(kind, modifiers, x.saturating_sub(1), y.saturating_sub(1))
}

/// `CSI b;x;y M`, rxvt's form, with the button offset by 32.
fn parse_rxvt_mouse(params: &str) -> Step {
    let mut fields = params.split(';').map(str::parse::<u16>);
    let (Some(Ok(cb)), Some(Ok(x)), Some(Ok(y))) = (fields.next(), fields.next(), fields.next())
    else {
        return Step::Bad;
    };
    let Some((kind, modifiers)) = cb.checked_sub(32).and_then(mouse_button) else {
        return Step::Bad;
    };
    mouse(kind, modifiers, x.saturating_sub(1), y.saturating_sub(1))
}

/// `CSI M b x y`, X10's form: three bytes, each offset by 32.
fn parse_x10_mouse(buffer: &[u8]) -> Step {
    if buffer.len() < 6 {
        return Step::More;
    }
    let Some((kind, modifiers)) = buffer[3]
        .checked_sub(32)
        .and_then(|cb| mouse_button(u16::from(cb)))
    else {
        return Step::Bad;
    };
    let cell = |byte: u8| u16::from(byte.saturating_sub(32)).saturating_sub(1);
    mouse(kind, modifiers, cell(buffer[4]), cell(buffer[5]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `bytes` in one read, then the input goes quiet.
    fn decode(bytes: &[u8]) -> Vec<Input> {
        let mut decoder = Decoder::default();
        let mut out = decoder.feed(bytes);
        out.extend(decoder.flush());
        out
    }

    /// `bytes` in reads that end at each of `splits`, then quiet.
    fn decode_split(bytes: &[u8], splits: &[usize]) -> Vec<Input> {
        let mut decoder = Decoder::default();
        let mut out = Vec::new();
        let mut start = 0;
        for &end in splits.iter().chain([bytes.len()].iter()) {
            out.extend(decoder.feed(&bytes[start..end]));
            start = end;
        }
        out.extend(decoder.flush());
        out
    }

    fn keys(bytes: &[u8]) -> Vec<KeyEvent> {
        decode(bytes)
            .into_iter()
            .map(|input| match input {
                Input::Key(event) => event,
                other => panic!("not a key: {other:?}"),
            })
            .collect()
    }

    fn one(bytes: &[u8]) -> KeyEvent {
        let decoded = keys(bytes);
        assert_eq!(decoded.len(), 1, "{bytes:?} gave {decoded:?}");
        decoded[0]
    }

    fn press(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    const NONE: KeyModifiers = KeyModifiers::NONE;
    const SHIFT: KeyModifiers = KeyModifiers::SHIFT;
    const CTRL: KeyModifiers = KeyModifiers::CONTROL;
    const ALT: KeyModifiers = KeyModifiers::ALT;

    #[test]
    fn text_is_characters_and_uppercase_carries_shift() {
        assert_eq!(
            keys(b"aZ1"),
            [
                press(KeyCode::Char('a'), NONE),
                press(KeyCode::Char('Z'), SHIFT),
                press(KeyCode::Char('1'), NONE),
            ]
        );
        assert_eq!(one("é".as_bytes()), press(KeyCode::Char('é'), NONE));
        assert_eq!(one("界".as_bytes()), press(KeyCode::Char('界'), NONE));
    }

    #[test]
    fn a_character_split_across_reads_waits_for_its_last_byte() {
        let mut decoder = Decoder::default();
        let bytes = "界".as_bytes();
        assert!(decoder.feed(&bytes[..1]).is_empty());
        assert!(decoder.feed(&bytes[1..2]).is_empty());
        assert_eq!(
            decoder.feed(&bytes[2..]),
            [Input::Key(press(KeyCode::Char('界'), NONE))]
        );
    }

    #[test]
    fn control_bytes_are_their_keys() {
        assert_eq!(one(b"\r"), press(KeyCode::Enter, NONE));
        assert_eq!(one(b"\t"), press(KeyCode::Tab, NONE));
        assert_eq!(one(b"\x7f"), press(KeyCode::Backspace, NONE));
        assert_eq!(one(b"\x03"), press(KeyCode::Char('c'), CTRL));
        assert_eq!(one(b"\x0a"), press(KeyCode::Char('j'), CTRL));
        assert_eq!(one(b"\x00"), press(KeyCode::Char(' '), CTRL));
        assert_eq!(one(b"\x1c"), press(KeyCode::Char('4'), CTRL));
        assert_eq!(one(b"\x1f"), press(KeyCode::Char('7'), CTRL));
    }

    #[test]
    fn a_lone_esc_waits_for_the_input_to_go_quiet() {
        let mut decoder = Decoder::default();
        assert!(decoder.feed(b"\x1b").is_empty());
        assert!(decoder.is_pending());
        assert_eq!(decoder.flush(), [Input::Key(press(KeyCode::Esc, NONE))]);
        assert!(!decoder.is_pending());
    }

    /// An arrow key whose `ESC` arrives in one read and `[A` in the next is
    /// the arrow, not Esc.
    #[test]
    fn an_escape_split_from_its_sequence_is_not_esc() {
        let mut decoder = Decoder::default();
        assert!(decoder.feed(b"\x1b").is_empty());
        assert_eq!(decoder.feed(b"[A"), [Input::Key(press(KeyCode::Up, NONE))]);
    }

    #[test]
    fn esc_esc_is_esc_and_then_whatever_follows() {
        assert_eq!(
            keys(b"\x1b\x1b"),
            [press(KeyCode::Esc, NONE), press(KeyCode::Esc, NONE)]
        );
        assert_eq!(
            keys(b"\x1b\x1b[A"),
            [press(KeyCode::Esc, NONE), press(KeyCode::Up, NONE)]
        );
    }

    /// With the input quiet, a pending `ESC [` or `ESC O` is Alt with that
    /// key; another unfinished sequence is dropped; a paste keeps waiting.
    /// A character whose last byte arrives after the input went quiet still
    /// arrives whole.
    #[test]
    fn a_character_completes_after_a_quiet_input() {
        let bytes = "界".as_bytes();
        let mut decoder = Decoder::default();
        assert!(decoder.feed(&bytes[..2]).is_empty());
        assert!(!decoder.awaits_quiet());
        assert!(decoder.flush().is_empty());
        assert_eq!(
            decoder.feed(&bytes[2..]),
            [Input::Key(press(KeyCode::Char('界'), NONE))]
        );
    }

    /// Bytes that are not UTF-8 drop only themselves: what follows them
    /// decodes, whether a key, a character, or a sequence.
    #[test]
    fn malformed_utf8_drops_only_itself() {
        // The start of a three-byte character, then a byte that cannot follow it.
        assert_eq!(keys(b"\xe7A"), [press(KeyCode::Char('A'), SHIFT)]);
        assert_eq!(keys("\u{e7}".as_bytes()), [press(KeyCode::Char('ç'), NONE)]);
        assert_eq!(keys(b"\xe7\x1b[A"), [press(KeyCode::Up, NONE)]);
        let mut with_char = b"\xe7\x80".to_vec();
        with_char.extend("界".as_bytes());
        assert_eq!(keys(&with_char), [press(KeyCode::Char('界'), NONE)]);
        assert_eq!(keys(b"\x1b\xffq"), [press(KeyCode::Char('q'), NONE)]);
        // Split at every position, the result is the same.
        for bytes in [&b"\xe7Ab"[..], b"\xff\xfec", b"\xe7\x1b[Ax"] {
            for split in 1..bytes.len() {
                assert_eq!(
                    decode_split(bytes, &[split]),
                    decode(bytes),
                    "{bytes:?} at {split}"
                );
            }
        }
    }

    /// Only an unfinished sequence waits for quiet input; a paste waits for
    /// its end however long it takes.
    #[test]
    fn only_an_unfinished_sequence_awaits_quiet_input() {
        let mut decoder = Decoder::default();
        assert!(!decoder.awaits_quiet());
        decoder.feed(b"\x1b[1");
        assert!(decoder.awaits_quiet());
        decoder.flush();
        assert!(!decoder.awaits_quiet());
        decoder.feed(b"\x1b[200~text");
        assert!(!decoder.awaits_quiet());
        decoder.flush();
        assert!(decoder.is_pending());
        assert!(!decoder.awaits_quiet());
    }

    #[test]
    fn a_quiet_input_resolves_what_is_pending() {
        assert_eq!(one(b"\x1b["), press(KeyCode::Char('['), ALT));
        assert_eq!(one(b"\x1bO"), press(KeyCode::Char('O'), SHIFT | ALT));
        assert!(decode(b"\x1b[1;").is_empty());
        assert!(decode("界".as_bytes()[..2].as_ref()).is_empty());

        let mut decoder = Decoder::default();
        assert!(decoder.feed(b"\x1b[200~par").is_empty());
        assert!(decoder.flush().is_empty());
        assert!(decoder.is_pending());
        assert_eq!(decoder.feed(b"t\x1b[201~"), [Input::Paste("part".into())]);
    }

    /// Every supported form decodes the same whatever the reads were: split
    /// at every position, and one byte per read.
    #[test]
    fn decoding_does_not_depend_on_where_reads_split() {
        let corpus: &[&[u8]] = &[
            b"\x1b[A",
            b"\x1bOA",
            b"\x1bOP",
            b"\x1b[1;5A",
            b"\x1b[5D",
            b"\x1b[3~",
            b"\x1b[15;2~",
            b"\x1b[13;2u",
            b"\x1b[97:65;2u",
            b"\x1b[97;1:3u",
            b"\x1b[57399u",
            b"\x1b[Z",
            b"\x1b[[A",
            b"\x1b[<0;10;5M",
            b"\x1b[<0;10;5m",
            b"\x1b[32;10;5M",
            &[0x1b, b'[', b'M', 32, 42, 37],
            b"\x1b[I",
            b"\x1b[?1uq",
            b"\x1b[200~hi \x1b[A there\x1b[201~",
            b"\x1ba",
            b"\x1b\r",
            b"\x1b\x1b[A",
            "a界é\r\t\x7f\x03".as_bytes(),
        ];
        for &bytes in corpus {
            let whole = decode(bytes);
            assert!(!whole.is_empty(), "{bytes:?} decodes to something");
            for split in 1..bytes.len() {
                assert_eq!(
                    decode_split(bytes, &[split]),
                    whole,
                    "{bytes:?} split at {split}"
                );
            }
            let every: Vec<usize> = (1..bytes.len()).collect();
            assert_eq!(
                decode_split(bytes, &every),
                whole,
                "{bytes:?} a byte at a time"
            );
        }
        // Everything at once, split everywhere, is the same as each alone.
        let all: Vec<u8> = corpus.concat();
        let expected: Vec<Input> = corpus.iter().flat_map(|bytes| decode(bytes)).collect();
        for split in 1..all.len() {
            assert_eq!(
                decode_split(&all, &[split]),
                expected,
                "the corpus split at {split}"
            );
        }
    }

    #[test]
    fn esc_before_a_key_is_alt() {
        assert_eq!(one(b"\x1ba"), press(KeyCode::Char('a'), ALT));
        assert_eq!(one(b"\x1b\r"), press(KeyCode::Enter, ALT));
        assert_eq!(one(b"\x1b\x7f"), press(KeyCode::Backspace, ALT));
        assert_eq!(one(b"\x1b\x03"), press(KeyCode::Char('c'), CTRL | ALT));
    }

    #[test]
    fn cursor_and_editing_keys_in_every_form() {
        for (bytes, code) in [
            (&b"\x1b[A"[..], KeyCode::Up),
            (b"\x1b[B", KeyCode::Down),
            (b"\x1b[C", KeyCode::Right),
            (b"\x1b[D", KeyCode::Left),
            (b"\x1b[H", KeyCode::Home),
            (b"\x1b[F", KeyCode::End),
            (b"\x1bOA", KeyCode::Up),
            (b"\x1bOH", KeyCode::Home),
            (b"\x1b[1~", KeyCode::Home),
            (b"\x1b[7~", KeyCode::Home),
            (b"\x1b[2~", KeyCode::Insert),
            (b"\x1b[3~", KeyCode::Delete),
            (b"\x1b[4~", KeyCode::End),
            (b"\x1b[5~", KeyCode::PageUp),
            (b"\x1b[6~", KeyCode::PageDown),
        ] {
            assert_eq!(one(bytes), press(code, NONE), "{bytes:?}");
        }
    }

    #[test]
    fn the_xterm_modifier_parameter_is_read() {
        assert_eq!(one(b"\x1b[1;5A"), press(KeyCode::Up, CTRL));
        assert_eq!(one(b"\x1b[1;2D"), press(KeyCode::Left, SHIFT));
        assert_eq!(one(b"\x1b[1;3H"), press(KeyCode::Home, ALT));
        assert_eq!(
            one(b"\x1b[1;9C"),
            press(KeyCode::Right, KeyModifiers::SUPER)
        );
        assert_eq!(one(b"\x1b[3;5~"), press(KeyCode::Delete, CTRL));
        assert_eq!(one(b"\x1b[5;7~"), press(KeyCode::PageUp, CTRL | ALT));
        // The older form with only the modifier.
        assert_eq!(one(b"\x1b[5D"), press(KeyCode::Left, CTRL));
        assert_eq!(one(b"\x1b[2A"), press(KeyCode::Up, SHIFT));
    }

    #[test]
    fn function_keys_one_to_twenty_four() {
        for (bytes, number) in [
            (&b"\x1bOP"[..], 1),
            (b"\x1bOS", 4),
            (b"\x1b[P", 1),
            (b"\x1b[Q", 2),
            (b"\x1b[S", 4),
            (b"\x1b[[A", 1),
            (b"\x1b[[E", 5),
            (b"\x1b[15~", 5),
            (b"\x1b[17~", 6),
            (b"\x1b[24~", 12),
            (b"\x1b[23~", 11),
            (b"\x1b[26~", 14),
            (b"\x1b[28~", 15),
            (b"\x1b[29~", 16),
            (b"\x1b[31~", 17),
            (b"\x1b[34~", 20),
            (b"\x1b[57387u", 24),
        ] {
            assert_eq!(one(bytes).code, KeyCode::F(number), "{bytes:?}");
        }
        assert_eq!(one(b"\x1b[1;5R"), press(KeyCode::F(3), CTRL));
        assert_eq!(one(b"\x1b[R"), press(KeyCode::F(3), NONE));
        // F25 and beyond have no termui name: consumed, nothing reported.
        assert!(decode(b"\x1b[57388u").is_empty());
    }

    #[test]
    fn back_tab_is_shift_tab_without_a_doubled_shift() {
        assert_eq!(one(b"\x1b[Z"), press(KeyCode::BackTab, NONE));
        assert_eq!(one(b"\x1b[9;2u"), press(KeyCode::BackTab, NONE));
    }

    #[test]
    fn kitty_keys_carry_their_modifiers() {
        assert_eq!(one(b"\x1b[13;2u"), press(KeyCode::Enter, SHIFT));
        assert_eq!(one(b"\x1b[13;3u"), press(KeyCode::Enter, ALT));
        assert_eq!(one(b"\x1b[27u"), press(KeyCode::Esc, NONE));
        assert_eq!(one(b"\x1b[127;5u"), press(KeyCode::Backspace, CTRL));
        assert_eq!(one(b"\x1b[99;5u"), press(KeyCode::Char('c'), CTRL));
        assert_eq!(
            one(b"\x1b[105;9u"),
            press(KeyCode::Char('i'), KeyModifiers::SUPER)
        );
        // Hyper (16) and Meta (32) have no termui name and are dropped.
        assert_eq!(one(b"\x1b[97;49u"), press(KeyCode::Char('a'), NONE));
    }

    #[test]
    fn a_kitty_shifted_key_carries_its_own_shift() {
        assert_eq!(one(b"\x1b[97:65;2u"), press(KeyCode::Char('A'), NONE));
        // Without the shifted code, Shift stays.
        assert_eq!(one(b"\x1b[97;2u"), press(KeyCode::Char('a'), SHIFT));
    }

    #[test]
    fn kitty_repeats_and_releases_keep_their_kind() {
        let repeat = one(b"\x1b[97;1:2u");
        assert_eq!(repeat.kind, KeyEventKind::Repeat);
        let release = one(b"\x1b[97;1:3u");
        assert_eq!(release.kind, KeyEventKind::Release);
        assert_eq!(one(b"\x1b[1;1:3A").kind, KeyEventKind::Release);
    }

    #[test]
    fn kitty_keypad_and_unnamed_keys() {
        assert_eq!(one(b"\x1b[57399u"), press(KeyCode::Char('0'), NONE));
        assert_eq!(one(b"\x1b[57414u"), press(KeyCode::Enter, NONE));
        assert_eq!(one(b"\x1b[57419;5u"), press(KeyCode::Up, CTRL));
        // Caps Lock, a media key, and Left Shift on its own report nothing.
        assert!(decode(b"\x1b[57358u\x1b[57428u\x1b[57441;2u").is_empty());
    }

    #[test]
    fn sgr_mouse_reports_are_zero_based_and_releases_are_up() {
        let mouse = |bytes: &[u8]| match decode(bytes).as_slice() {
            [Input::Mouse(event)] => *event,
            other => panic!("{bytes:?} gave {other:?}"),
        };
        let down = mouse(b"\x1b[<0;10;5M");
        assert_eq!(down.kind, MouseEventKind::Down(MouseButton::Left));
        assert_eq!((down.column, down.row), (9, 4));
        assert_eq!(
            mouse(b"\x1b[<0;10;5m").kind,
            MouseEventKind::Up(MouseButton::Left)
        );
        assert_eq!(
            mouse(b"\x1b[<2;1;1M").kind,
            MouseEventKind::Down(MouseButton::Right)
        );
        assert_eq!(
            mouse(b"\x1b[<32;3;3M").kind,
            MouseEventKind::Drag(MouseButton::Left)
        );
        assert_eq!(mouse(b"\x1b[<35;3;3M").kind, MouseEventKind::Moved);
        assert_eq!(mouse(b"\x1b[<64;1;1M").kind, MouseEventKind::ScrollUp);
        assert_eq!(mouse(b"\x1b[<65;1;1M").kind, MouseEventKind::ScrollDown);
        assert_eq!(mouse(b"\x1b[<66;1;1M").kind, MouseEventKind::ScrollLeft);
        assert_eq!(mouse(b"\x1b[<67;1;1M").kind, MouseEventKind::ScrollRight);
        let modified = mouse(b"\x1b[<20;1;1M");
        assert_eq!(modified.modifiers, SHIFT | CTRL);
        // A zero cell, which some terminals send, does not underflow.
        assert_eq!(mouse(b"\x1b[<0;0;0M").column, 0);
    }

    #[test]
    fn rxvt_and_x10_mouse_reports() {
        let mouse = |bytes: &[u8]| match decode(bytes).as_slice() {
            [Input::Mouse(event)] => *event,
            other => panic!("{bytes:?} gave {other:?}"),
        };
        let rxvt = mouse(b"\x1b[32;10;5M");
        assert_eq!(rxvt.kind, MouseEventKind::Down(MouseButton::Left));
        assert_eq!((rxvt.column, rxvt.row), (9, 4));
        let x10 = mouse(&[0x1b, b'[', b'M', 32, 32 + 10, 32 + 5]);
        assert_eq!(x10.kind, MouseEventKind::Down(MouseButton::Left));
        assert_eq!((x10.column, x10.row), (9, 4));
    }

    #[test]
    fn bracketed_paste_keeps_its_text_across_reads() {
        let mut decoder = Decoder::default();
        assert!(decoder.feed(b"\x1b[200~hi\n\tthe").is_empty());
        assert!(decoder.is_pending());
        assert_eq!(
            decoder.feed(b"re \x1b[A\x1b[201~x"),
            [
                Input::Paste("hi\n\tthere \x1b[A".into()),
                Input::Key(press(KeyCode::Char('x'), NONE)),
            ]
        );
        assert!(!decoder.is_pending());
        assert_eq!(decode(b"\x1b[200~\x1b[201~"), [Input::Paste(String::new())]);
    }

    /// A paste longer than one piece arrives as consecutive pastes that join
    /// to the whole text, each ending on a character boundary; its bytes are
    /// never keys.
    #[test]
    fn a_long_paste_arrives_in_pieces_that_join_to_the_text() {
        let text = "a界\r\x1b[A".repeat(PASTE_PIECE / 4);
        let bytes = [PASTE_START, text.as_bytes(), PASTE_END, b"x"].concat();
        let decoded = decode(&bytes);
        let (pastes, rest): (Vec<_>, Vec<_>) = decoded
            .into_iter()
            .partition(|input| matches!(input, Input::Paste(_)));
        assert!(pastes.len() > 1, "{} pieces", pastes.len());
        let joined: String = pastes
            .into_iter()
            .map(|input| match input {
                Input::Paste(piece) => {
                    assert!(piece.len() <= PASTE_PIECE);
                    piece
                }
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(joined, text);
        assert_eq!(rest, [Input::Key(press(KeyCode::Char('x'), NONE))]);
    }

    /// The end marker is found even when a piece boundary falls inside it.
    #[test]
    fn a_paste_end_across_a_piece_boundary_ends_the_paste() {
        for offset in 0..PASTE_END.len() + 2 {
            let text = "z".repeat(PASTE_PIECE - offset);
            let bytes = [PASTE_START, text.as_bytes(), PASTE_END, b"x"].concat();
            let decoded = decode(&bytes);
            let joined: String = decoded
                .iter()
                .filter_map(|input| match input {
                    Input::Paste(piece) => Some(piece.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(joined, text, "offset {offset}");
            assert_eq!(
                decoded.last(),
                Some(&Input::Key(press(KeyCode::Char('x'), NONE))),
                "offset {offset}"
            );
        }
    }

    /// An unfinished sequence longer than any termui reads is dropped, and
    /// the next key decodes.
    #[test]
    fn focus_in_and_out() {
        assert_eq!(
            decode(b"\x1b[I\x1b[O"),
            [Input::Focus(true), Input::Focus(false)]
        );
    }

    #[test]
    fn replies_to_queries_are_consumed_quietly() {
        assert_eq!(
            keys(b"\x1b[?1u\x1b[?62;22cq"),
            [press(KeyCode::Char('q'), NONE)]
        );
    }

    #[test]
    fn a_sequence_split_across_reads_completes() {
        let mut decoder = Decoder::default();
        assert!(decoder.feed(b"\x1b[1;").is_empty());
        assert_eq!(decoder.feed(b"5A"), [Input::Key(press(KeyCode::Up, CTRL))]);
    }

    #[test]
    fn unreadable_bytes_are_dropped_and_the_next_key_decodes() {
        assert_eq!(keys(b"\x1b[99xa"), [press(KeyCode::Char('a'), NONE)]);
        assert_eq!(keys(b"\x1bOxb"), [press(KeyCode::Char('b'), NONE)]);
        assert_eq!(keys(b"\xff\xfec"), [press(KeyCode::Char('c'), NONE)]);
    }

    #[test]
    fn several_keys_in_one_read_come_out_in_order() {
        assert_eq!(
            keys(b"a\x1b[Ab\r"),
            [
                press(KeyCode::Char('a'), NONE),
                press(KeyCode::Up, NONE),
                press(KeyCode::Char('b'), NONE),
                press(KeyCode::Enter, NONE),
            ]
        );
    }

    /// A flushed `ESC` is Esc, and a key after the flush is a key of its own,
    /// not Alt with the `ESC`.
    #[test]
    fn bytes_after_a_flushed_esc_are_new_keys() {
        let mut decoder = Decoder::default();
        assert!(decoder.feed(b"\x1b").is_empty());
        assert_eq!(decoder.flush(), [Input::Key(press(KeyCode::Esc, NONE))]);
        assert_eq!(
            decoder.feed(b"a"),
            [Input::Key(press(KeyCode::Char('a'), NONE))]
        );
    }

    /// A flushed `ESC [` is Alt+`[`; the `A` after it is a plain key.
    #[test]
    fn bytes_after_a_flushed_escape_sequence_are_new_keys() {
        let mut decoder = Decoder::default();
        assert!(decoder.feed(b"\x1b[").is_empty());
        assert_eq!(
            decoder.flush(),
            [Input::Key(press(KeyCode::Char('['), ALT))]
        );
        assert_eq!(
            decoder.feed(b"A"),
            [Input::Key(press(KeyCode::Char('A'), SHIFT))]
        );
    }

    /// A flush drops an unfinished sequence with no key of its own, and
    /// nothing of it reaches the next key.
    #[test]
    fn a_flush_drops_an_unfinished_sequence_and_the_next_key_is_its_own() {
        let mut decoder = Decoder::default();
        assert!(decoder.feed(b"\x1b[1;5").is_empty());
        assert!(decoder.flush().is_empty());
        assert!(!decoder.is_pending());
        assert_eq!(
            decoder.feed(b"q"),
            [Input::Key(press(KeyCode::Char('q'), NONE))]
        );
    }

    /// Quiet input never turns a partial character into Esc. The bytes wait for
    /// the rest of the character, which then decodes whole.
    #[test]
    fn going_quiet_keeps_a_partial_character_for_its_last_bytes() {
        let bytes = "😀".as_bytes();
        let mut decoder = Decoder::default();
        assert!(decoder.feed(&bytes[..1]).is_empty());
        assert!(decoder.flush().is_empty());
        assert!(decoder.is_pending());
        assert!(decoder.feed(&bytes[1..3]).is_empty());
        assert!(decoder.flush().is_empty());
        assert_eq!(
            decoder.feed(&bytes[3..]),
            [Input::Key(press(KeyCode::Char('😀'), NONE))]
        );
    }

    /// `ESC` and the key in separate reads, before the input goes quiet, is Alt+key.
    #[test]
    fn alt_with_esc_and_key_in_separate_reads_before_the_input_goes_quiet() {
        let mut decoder = Decoder::default();
        assert!(decoder.feed(b"\x1b").is_empty());
        assert_eq!(
            decoder.feed(b"a"),
            [Input::Key(press(KeyCode::Char('a'), ALT))]
        );
        assert!(!decoder.is_pending());
    }

    /// Alt with a multi-byte character split across reads is Alt+character.
    #[test]
    fn alt_with_a_character_split_across_reads() {
        let bytes = "界".as_bytes();
        let mut decoder = Decoder::default();
        assert!(decoder.feed(&[0x1B]).is_empty());
        assert!(decoder.feed(&bytes[..2]).is_empty());
        assert_eq!(
            decoder.feed(&bytes[2..]),
            [Input::Key(press(KeyCode::Char('界'), ALT))]
        );
        // A quiet input after any of the character's bytes keeps waiting for
        // the rest: Alt+界 still arrives whole.
        for split in 1..bytes.len() {
            let mut decoder = Decoder::default();
            let mut first = vec![0x1B];
            first.extend(&bytes[..split]);
            assert!(decoder.feed(&first).is_empty(), "split {split}");
            assert!(!decoder.awaits_quiet(), "split {split}");
            assert!(decoder.flush().is_empty(), "split {split}");
            assert_eq!(
                decoder.feed(&bytes[split..]),
                [Input::Key(press(KeyCode::Char('界'), ALT))],
                "split {split}"
            );
        }
        // A character that never completes drops only itself: the next key
        // arrives on its own.
        let mut decoder = Decoder::default();
        assert!(decoder.feed(&[0x1B, bytes[0], bytes[1]]).is_empty());
        assert!(decoder.flush().is_empty());
        assert_eq!(
            decoder.feed(b"a"),
            [Input::Key(press(KeyCode::Char('a'), NONE))]
        );
    }

    /// Bracketed paste text survives the input going quiet; the end marker may split at
    /// any byte, with the input quiet in between, and the paste ends once the
    /// marker is whole.
    #[test]
    fn a_paste_end_split_at_every_byte_survives_a_quiet_input() {
        let start: &[u8] = b"\x1b[200~";
        let end: &[u8] = b"\x1b[201~";
        for split in 0..end.len() {
            let mut decoder = Decoder::default();
            let mut first = start.to_vec();
            first.extend(b"hi");
            first.extend(&end[..split]);
            assert!(decoder.feed(&first).is_empty(), "split {split}");
            assert!(decoder.flush().is_empty(), "split {split}");
            assert!(!decoder.awaits_quiet(), "split {split}");
            assert!(decoder.is_pending(), "split {split}");
            let mut rest = end[split..].to_vec();
            rest.push(b'x');
            assert_eq!(
                decoder.feed(&rest),
                [
                    Input::Paste("hi".into()),
                    Input::Key(press(KeyCode::Char('x'), NONE)),
                ],
                "split {split}"
            );
            assert!(!decoder.is_pending(), "split {split}");
        }
    }

    /// A character that a piece boundary cuts is carried into the next piece
    /// whole.
    #[test]
    fn a_character_cut_by_a_piece_boundary_stays_whole() {
        let mut bytes = b"\x1b[200~".to_vec();
        bytes.extend(std::iter::repeat_n(b'z', PASTE_PIECE - 6));
        bytes.extend("界".as_bytes());
        bytes.extend(b"zz\x1b[201~");
        let decoded = decode(&bytes);
        let pieces = decoded
            .iter()
            .filter(|input| matches!(input, Input::Paste(_)))
            .count();
        assert!(pieces > 1, "{pieces} pieces");
        assert_eq!(
            paste_text(&decoded),
            format!("{}界zz", "z".repeat(PASTE_PIECE - 6))
        );
    }

    /// The same boundary, with a malformed byte earlier in the piece: only the
    /// malformed byte is replaced, and the character is still whole.
    #[test]
    fn a_character_cut_by_a_piece_boundary_after_malformed_bytes_stays_whole() {
        let mut bytes = b"\x1b[200~".to_vec();
        bytes.push(0xFF);
        bytes.extend(std::iter::repeat_n(b'z', PASTE_PIECE - 7));
        bytes.extend("界".as_bytes());
        bytes.extend(b"zz\x1b[201~");
        let decoded = decode(&bytes);
        assert_eq!(
            paste_text(&decoded),
            format!("\u{FFFD}{}界zz", "z".repeat(PASTE_PIECE - 7))
        );
    }

    /// The pasted text of all the paste pieces, joined in order.
    fn paste_text(decoded: &[Input]) -> String {
        decoded
            .iter()
            .filter_map(|input| match input {
                Input::Paste(piece) => Some(piece.as_str()),
                _ => None,
            })
            .collect()
    }

    /// A sequence longer than the cap is dropped through its final byte. Its
    /// parameter bytes are not typed as text, and the `q` ends it.
    #[test]
    fn an_overlong_sequence_is_dropped_through_its_final_byte() {
        let mut bytes = b"\x1b[".to_vec();
        bytes.extend(std::iter::repeat_n(b'1', 70));
        bytes.extend(b"qa");
        assert_eq!(keys(&bytes), [press(KeyCode::Char('a'), NONE)]);
    }

    /// The 64-byte cap is on an unfinished sequence. A mouse report of 63 or
    /// 64 bytes before its final `M` is read; 65 unfinished bytes are dropped,
    /// and the `M` that ends them is part of the dropped sequence.
    #[test]
    fn a_quiet_input_ends_the_dropping_of_an_overlong_sequence() {
        let mut bytes = b"\x1b[".to_vec();
        bytes.extend(std::iter::repeat_n(b'1', 70));
        let mut decoder = Decoder::default();
        assert_eq!(decoder.feed(&bytes), []);
        assert!(decoder.awaits_quiet());
        assert_eq!(decoder.flush(), []);
        assert!(!decoder.awaits_quiet());
        assert_eq!(
            decoder.feed(b"a"),
            [Input::Key(press(KeyCode::Char('a'), NONE))]
        );
    }

    #[test]
    fn the_cap_drops_a_sequence_still_unfinished_at_65_bytes() {
        // `ESC [ <`, zeros (the same value at any length), `;1;1`, then `M`.
        let report = |length: usize| {
            let mut bytes = b"\x1b[<".to_vec();
            bytes.extend(std::iter::repeat_n(b'0', length - 7));
            bytes.extend(b";1;1");
            bytes
        };
        for length in [63, 64] {
            let mut bytes = report(length);
            bytes.push(b'M');
            match decode(&bytes).as_slice() {
                [Input::Mouse(event)] => {
                    assert_eq!(
                        event.kind,
                        MouseEventKind::Down(MouseButton::Left),
                        "{length}"
                    );
                    assert_eq!((event.column, event.row), (0, 0), "{length}");
                }
                other => panic!("{length} bytes gave {other:?}"),
            }
        }
        let mut dropped = report(65);
        dropped.extend(b"Mq");
        assert_eq!(keys(&dropped), [press(KeyCode::Char('q'), NONE)]);
    }

    /// A mouse-style prefix ended by a final byte that is not a mouse report
    /// is dropped at that byte, and the next key decodes.
    #[test]
    fn a_mouse_prefix_ended_by_another_final_byte_is_dropped_there() {
        assert_eq!(keys(b"\x1b[<0;1;1xq"), [press(KeyCode::Char('q'), NONE)]);
    }

    /// `ESC` cannot continue a sequence: it ends an unfinished one and starts
    /// its own.
    #[test]
    fn esc_ends_an_unfinished_sequence_and_starts_its_own() {
        assert_eq!(keys(b"\x1b[1\x1b[A"), [press(KeyCode::Up, NONE)]);
        assert_eq!(keys(b"\x1bO\x1b[B"), [press(KeyCode::Down, NONE)]);
        assert_eq!(keys(b"\x1b[1\x1b"), [press(KeyCode::Esc, NONE)]);
    }

    /// Malformed UTF-8 in the middle of text, and split at a read boundary,
    /// drops only the malformed bytes.
    #[test]
    fn malformed_utf8_in_the_middle_of_text_drops_only_itself() {
        assert_eq!(
            keys(b"a\xff\xe7\x80\xffz"),
            [
                press(KeyCode::Char('a'), NONE),
                press(KeyCode::Char('z'), NONE)
            ]
        );
        for bytes in [&b"a\xff\xe7\x80\xffz"[..], &b"\xe7\x80Ab"[..]] {
            for split in 1..bytes.len() {
                assert_eq!(
                    decode_split(bytes, &[split]),
                    decode(bytes),
                    "{bytes:?} at {split}"
                );
            }
        }
    }
}
