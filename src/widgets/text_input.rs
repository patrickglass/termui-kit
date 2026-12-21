//! A multi-line text editor: the typed text, a grapheme cursor, optional
//! history, and a wrapped body that draws the cursor.

use std::mem;

use unicode_segmentation::UnicodeSegmentation;

use super::Handled;
use crate::input::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crate::keys::{Binding, Bindings, KeyChord};
use crate::layout::Block;
use crate::text::{Line, Modifier, Span, Style, grapheme_width};
use crate::theme::Theme;

/// What a [`TextInput`] reports to its app after a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextInputAction {
    /// Enter was pressed. Carries the raw text, whitespace included, and
    /// leaves the text in place: the app checks it (empty, or a turn still
    /// running) and calls [`TextInput::take`] only when it accepts the prompt.
    Submit(String),
    /// Esc emptied a non-empty input.
    Cleared,
}

/// The commands a [`TextInput`] runs for its keys. Each has a binding in
/// [`TextInput::keys`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextCommand {
    /// Send the text.
    Submit,
    /// Add a line break at the cursor.
    Newline,
    /// Delete the grapheme before the cursor.
    Backspace,
    /// Delete the grapheme after the cursor.
    Delete,
    /// Move back one grapheme.
    Left,
    /// Move forward one grapheme.
    Right,
    /// Move to the start of the previous word.
    WordLeft,
    /// Move to the end of the next word.
    WordRight,
    /// Move to the start of the whole text.
    TextStart,
    /// Move to the end of the whole text.
    TextEnd,
    /// Delete everything before the cursor.
    KillToStart,
    /// Delete the word before the cursor, and the spaces after it.
    KillWordBack,
    /// Empty the input (Esc).
    Clear,
    /// Show the previous history entry, when the text has no line break.
    HistoryOlder,
    /// Show the next history entry, when the text has no line break.
    HistoryNewer,
}

/// A multi-line text editor. Its text is a `String` with a byte cursor that
/// always sits on a grapheme boundary, so one step moves over an emoji, a
/// combining sequence, or a flag as one unit.
///
/// Keys go through [`TextInput::handle`] and the bindings in
/// [`TextInput::keys`]. The app owns history: it supplies entries with
/// [`TextInput::set_history`] and adds accepted prompts with
/// [`TextInput::push_history`].
#[derive(Clone, PartialEq, Eq)]
pub struct TextInput {
    text: String,
    cursor: usize,
    history: Vec<String>,
    history_index: Option<usize>,
    /// Shown dimmed while the input is empty.
    pub placeholder: String,
    /// The key bindings. Apps read them for help and may rebind them.
    pub keys: Bindings<TextCommand>,
    single_line: bool,
    secret: bool,
}

impl std::fmt::Debug for TextInput {
    /// A secret's text is left out.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = if self.secret { "(secret)" } else { &self.text };
        f.debug_struct("TextInput")
            .field("text", &text)
            .field("single_line", &self.single_line)
            .finish_non_exhaustive()
    }
}

impl Default for TextInput {
    fn default() -> Self {
        Self::new()
    }
}

impl TextInput {
    /// An empty input with no placeholder, no history, and the default keys.
    pub fn new() -> Self {
        Self {
            text: String::new(),
            cursor: 0,
            history: Vec::new(),
            history_index: None,
            placeholder: String::new(),
            keys: default_keys(),
            single_line: false,
            secret: false,
        }
    }

    /// An input for one line, as in a form: line breaks become spaces, Enter
    /// always submits, long text scrolls sideways in one row, and Esc and,
    /// without history, Up and Down are left to the app.
    pub fn single_line() -> Self {
        Self {
            single_line: true,
            ..Self::new()
        }
    }

    /// A [`single_line`](Self::single_line) input drawn as bullets.
    pub fn secret() -> Self {
        Self {
            secret: true,
            ..Self::single_line()
        }
    }

    /// `text` as this input may hold it.
    fn clean(&self, text: &str) -> String {
        let clean = sanitize(text);
        if self.single_line {
            clean.replace(['\n', '\t'], " ")
        } else {
            clean
        }
    }

    /// The text, with line breaks as `\n`.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The cursor as a byte offset into [`TextInput::text`].
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// True when the text is empty. The placeholder is not text.
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Replace the text, with the cursor at its end. Tabs are kept (they draw
    /// as four spaces), `\r\n` and `\r` become `\n`, and other terminal
    /// control characters are dropped.
    pub fn set_text(&mut self, text: &str) {
        self.text = self.clean(text);
        self.cursor = self.text.len();
    }

    /// Insert pasted or typed text at the cursor, keeping line breaks, and
    /// move the cursor past it. Sanitized as [`TextInput::set_text`] does.
    pub fn insert(&mut self, text: &str) {
        let clean = self.clean(text);
        self.text.insert_str(self.cursor, &clean);
        self.cursor += clean.len();
    }

    /// Take the text and leave the input empty. The cursor and history
    /// position reset.
    pub fn take(&mut self) -> String {
        self.cursor = 0;
        self.history_index = None;
        mem::take(&mut self.text)
    }

    /// Empty the input. The cursor goes to the start.
    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
    }

    /// Delete the grapheme before the cursor.
    pub fn delete_back(&mut self) {
        let start = self.grapheme_before(self.cursor);
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    /// Delete the grapheme after the cursor.
    pub fn delete_forward(&mut self) {
        let end = self.grapheme_after(self.cursor);
        self.text.replace_range(self.cursor..end, "");
    }

    /// Move back one grapheme.
    pub fn move_left(&mut self) {
        self.cursor = self.grapheme_before(self.cursor);
    }

    /// Move forward one grapheme.
    pub fn move_right(&mut self) {
        self.cursor = self.grapheme_after(self.cursor);
    }

    /// Move to the start of the word before the cursor. Words are runs of
    /// non-whitespace, so line breaks separate them too.
    pub fn move_word_left(&mut self) {
        self.cursor = self.word_start(self.cursor);
    }

    /// Move to the end of the word after the cursor.
    pub fn move_word_right(&mut self) {
        self.cursor = self.word_end(self.cursor);
    }

    /// Move to the start of the cursor's line.
    pub fn move_line_start(&mut self) {
        self.cursor = self.text[..self.cursor].rfind('\n').map_or(0, |at| at + 1);
    }

    /// Move to the end of the cursor's line.
    pub fn move_line_end(&mut self) {
        self.cursor = self.text[self.cursor..]
            .find('\n')
            .map_or(self.text.len(), |at| self.cursor + at);
    }

    /// Move to the start of the whole text.
    pub fn move_text_start(&mut self) {
        self.cursor = 0;
    }

    /// Move to the end of the whole text.
    pub fn move_text_end(&mut self) {
        self.cursor = self.text.len();
    }

    /// Delete everything before the cursor.
    pub fn kill_to_start(&mut self) {
        self.text.replace_range(..self.cursor, "");
        self.cursor = 0;
    }

    /// Delete the spaces before the cursor and the word before them.
    pub fn kill_word_back(&mut self) {
        let start = self.word_start(self.cursor);
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    /// Replace the history the up and down keys walk through, oldest first,
    /// and leave the history position at the end.
    pub fn set_history(&mut self, entries: Vec<String>) {
        self.history = entries;
        self.history_index = None;
    }

    /// Add a submitted prompt as the newest entry. It is skipped when it
    /// equals the newest entry, as the app did before.
    pub fn push_history(&mut self, entry: String) {
        if self.history.last() != Some(&entry) {
            self.history.push(entry);
        }
    }

    /// Show the previous history entry. Returns false when there is none.
    pub fn history_older(&mut self) -> bool {
        self.recall(-1)
    }

    /// Show the next history entry. Past the newest, the input is empty again.
    /// Returns false when no history entry is showing.
    pub fn history_newer(&mut self) -> bool {
        self.recall(1)
    }

    fn recall(&mut self, step: isize) -> bool {
        if self.history.is_empty() {
            return false;
        }
        let last = self.history.len() - 1;
        let next = match (self.history_index, step < 0) {
            (None, true) => Some(last),
            (None, false) => return false,
            (Some(index), true) => Some(index.saturating_sub(1)),
            (Some(index), false) if index < last => Some(index + 1),
            (Some(_), false) => None,
        };
        self.history_index = next;
        self.text = next.map_or_else(String::new, |index| self.history[index].clone());
        self.cursor = self.text.len();
        true
    }

    /// Handle one key. Printable keys insert text. Keys with a binding run
    /// its command. Other keys are [`Handled::Ignored`], for the app. Key
    /// releases are ignored.
    pub fn handle(&mut self, key: &KeyEvent) -> Handled<TextInputAction> {
        if key.kind == KeyEventKind::Release {
            return Handled::Ignored;
        }
        // Editing and moving keys held with modifiers nothing binds act as the
        // plain key (Option+Backspace arrives as Alt+Backspace on macOS).
        let plain = matches!(
            key.code,
            KeyCode::Enter
                | KeyCode::Backspace
                | KeyCode::Delete
                | KeyCode::Left
                | KeyCode::Right
                | KeyCode::Up
                | KeyCode::Down
                | KeyCode::Home
                | KeyCode::End
                | KeyCode::Esc
        )
        .then(|| KeyEvent::new(key.code, KeyModifiers::NONE));
        let command = self
            .keys
            .command(key)
            .or_else(|| plain.as_ref().and_then(|plain| self.keys.command(plain)))
            .copied();
        let Some(command) = command else {
            return match key.code {
                KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.insert(ch.encode_utf8(&mut [0; 4]));
                    Handled::Consumed
                }
                _ => Handled::Ignored,
            };
        };
        self.run(command)
    }

    fn run(&mut self, command: TextCommand) -> Handled<TextInputAction> {
        if self.single_line {
            match command {
                TextCommand::Submit => {
                    return Handled::Action(TextInputAction::Submit(self.text.clone()));
                }
                TextCommand::Clear | TextCommand::Newline => return Handled::Ignored,
                TextCommand::HistoryOlder | TextCommand::HistoryNewer
                    if self.history.is_empty() =>
                {
                    return Handled::Ignored;
                }
                _ => {}
            }
        }
        match command {
            TextCommand::Submit => {
                // A backslash before the cursor makes a line break instead.
                if self.text[..self.cursor].ends_with('\\') {
                    let at = self.cursor - 1;
                    self.text.replace_range(at..self.cursor, "\n");
                    self.cursor = at + 1;
                    return Handled::Consumed;
                }
                return Handled::Action(TextInputAction::Submit(self.text.clone()));
            }
            TextCommand::Newline => self.insert("\n"),
            TextCommand::Backspace => self.delete_back(),
            TextCommand::Delete => self.delete_forward(),
            TextCommand::Left => self.move_left(),
            TextCommand::Right => self.move_right(),
            TextCommand::WordLeft => self.move_word_left(),
            TextCommand::WordRight => self.move_word_right(),
            TextCommand::TextStart => self.move_text_start(),
            TextCommand::TextEnd => self.move_text_end(),
            TextCommand::KillToStart => self.kill_to_start(),
            TextCommand::KillWordBack => self.kill_word_back(),
            TextCommand::Clear => {
                if self.is_empty() {
                    return Handled::Ignored;
                }
                self.clear();
                return Handled::Action(TextInputAction::Cleared);
            }
            // Multi-line text keeps the up and down keys for itself, as before.
            TextCommand::HistoryOlder if !self.text.contains('\n') => {
                self.history_older();
            }
            TextCommand::HistoryNewer if !self.text.contains('\n') => {
                self.history_newer();
            }
            TextCommand::HistoryOlder | TextCommand::HistoryNewer => {}
        }
        Handled::Consumed
    }

    /// The start of the grapheme before `at`, or 0.
    fn grapheme_before(&self, at: usize) -> usize {
        self.text[..at]
            .graphemes(true)
            .next_back()
            .map_or(0, |grapheme| at - grapheme.len())
    }

    /// The end of the grapheme after `at`, or `at` at the end of the text.
    fn grapheme_after(&self, at: usize) -> usize {
        self.text[at..]
            .graphemes(true)
            .next()
            .map_or(at, |grapheme| at + grapheme.len())
    }

    /// Where the word before `at` starts, after any whitespace between them.
    fn word_start(&self, at: usize) -> usize {
        let before = self.text[..at].trim_end();
        let start = before
            .char_indices()
            .rev()
            .find(|(_, ch)| ch.is_whitespace())
            .map_or(0, |(index, ch)| index + ch.len_utf8());
        self.boundary_at_or_before(start)
    }

    /// Where the word after `at` ends, after any whitespace before it.
    fn word_end(&self, at: usize) -> usize {
        let after = &self.text[at..];
        let rest = after.trim_start();
        let lead = after.len() - rest.len();
        let word = rest.find(char::is_whitespace).unwrap_or(rest.len());
        self.boundary_at_or_after(at + lead + word)
    }

    /// Every grapheme start, and the end of the text.
    fn boundaries(&self) -> impl Iterator<Item = usize> + '_ {
        self.text
            .grapheme_indices(true)
            .map(|(index, _)| index)
            .chain(std::iter::once(self.text.len()))
    }

    fn boundary_at_or_before(&self, at: usize) -> usize {
        self.boundaries()
            .take_while(|&index| index <= at)
            .last()
            .unwrap_or(0)
    }

    fn boundary_at_or_after(&self, at: usize) -> usize {
        self.boundaries()
            .find(|&index| index >= at)
            .unwrap_or(self.text.len())
    }

    /// Draw the text wrapped to `width`, with the cursor as a reversed cell
    /// in the accent style. The cursor is also set on the block, so a
    /// renderer may show the real terminal cursor instead. A cursor at the
    /// end, or before a line break, is a cell after the text. A tab draws as
    /// four spaces, with a cursor on it on the first. An empty input draws
    /// the placeholder in the muted style, with the cursor on its first
    /// character.
    pub fn render(&self, theme: &Theme, width: u16) -> Block {
        let mut block = Block::new(width);
        if width == 0 {
            return block;
        }
        let max = usize::from(width);
        let accent_cursor = theme.accent.clone().add_modifier(Modifier::REVERSED);
        let pieces = if self.text.is_empty() {
            let cursor_style = if self.placeholder.is_empty() {
                accent_cursor
            } else {
                theme.muted.clone().add_modifier(Modifier::REVERSED)
            };
            pieces(&self.placeholder, 0, &theme.muted, &cursor_style)
        } else if self.secret {
            let before = self.text[..self.cursor].graphemes(true).count();
            let bullets = "•".repeat(self.text.graphemes(true).count());
            let cursor = before * "•".len();
            pieces(&bullets, cursor, &Style::new(), &accent_cursor)
        } else {
            pieces(&self.text, self.cursor, &Style::new(), &accent_cursor)
        };
        if self.single_line {
            return one_row(pieces, width);
        }
        let mut rows = Rows::new(max);
        for piece in pieces {
            match piece {
                Piece::Cell(cell) => rows.push(cell),
                Piece::Break => rows.break_line(),
            }
        }
        let lines = rows.finish();
        let mut cursor = None;
        for (y, cells) in lines.iter().enumerate() {
            let mut x = 0;
            for cell in cells {
                if cell.cursor && cursor.is_none() {
                    cursor = Some((x, y));
                }
                x += cell.width;
            }
        }
        block = Block::from_lines(width, lines.iter().map(|cells| line_of(cells)));
        if let Some((x, y)) = cursor {
            let x = x.min(max - 1);
            block.set_cursor(
                u16::try_from(x).unwrap_or(u16::MAX),
                u16::try_from(y).unwrap_or(u16::MAX),
            );
        }
        block
    }
}

/// Text as typed or pasted, made safe to store and draw: line breaks are
/// `\n`, tabs stay (pasted code keeps them), and other control and
/// text-direction characters are dropped.
fn sanitize(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                clean.push('\n');
            }
            '\n' | '\t' => clean.push(ch),
            _ if is_unsafe(ch) => {}
            _ => clean.push(ch),
        }
    }
    clean
}

/// The characters `text::safe_text` escapes, which must not reach the screen.
fn is_unsafe(ch: char) -> bool {
    ch.is_control()
        || matches!(
            ch as u32,
            0x061c | 0x200e..=0x200f | 0x202a..=0x202e | 0x2066..=0x2069
        )
}

/// One grapheme as drawn, with its style. The cursor cell counts as a letter
/// when wrapping, so it is never dropped at a line end.
#[derive(Debug, Clone)]
struct Cell {
    text: String,
    width: usize,
    style: Style,
    cursor: bool,
}

enum Piece {
    Cell(Cell),
    /// A line break in the text.
    Break,
}

/// How a tab draws: this many spaces.
const TAB: &str = "    ";

/// The text as pieces, with the cursor drawn at byte `cursor`. A cursor that
/// sits on a line break, or after the last grapheme, is a cell of its own.
fn pieces(text: &str, cursor: usize, plain: &Style, cursor_style: &Style) -> Vec<Piece> {
    let cell = |shown: &str, style: &Style, cursor: bool| Cell {
        text: shown.to_owned(),
        width: grapheme_width(shown).max(usize::from(cursor)),
        style: style.clone(),
        cursor,
    };
    let spaces = |count: usize| Cell {
        text: " ".repeat(count),
        width: count,
        style: plain.clone(),
        cursor: false,
    };
    let mut pieces = Vec::new();
    for (at, grapheme) in text.grapheme_indices(true) {
        if grapheme == "\t" {
            if at == cursor {
                pieces.push(Piece::Cell(cell(" ", cursor_style, true)));
                pieces.push(Piece::Cell(spaces(TAB.len() - 1)));
            } else {
                pieces.push(Piece::Cell(spaces(TAB.len())));
            }
            continue;
        }
        let is_break = grapheme == "\n";
        if at == cursor {
            let shown = if is_break { " " } else { grapheme };
            pieces.push(Piece::Cell(cell(shown, cursor_style, true)));
        } else if !is_break {
            pieces.push(Piece::Cell(cell(grapheme, plain, false)));
        }
        if is_break {
            pieces.push(Piece::Break);
        }
    }
    if cursor >= text.len() {
        pieces.push(Piece::Cell(cell(" ", cursor_style, true)));
    }
    pieces
}

/// The cells on one row of `width`, starting where the cursor still fits.
fn one_row(pieces: Vec<Piece>, width: u16) -> Block {
    let max = usize::from(width);
    let cells: Vec<Cell> = pieces
        .into_iter()
        .filter_map(|piece| match piece {
            Piece::Cell(cell) => Some(cell),
            Piece::Break => None,
        })
        .collect();
    let at = cells.iter().position(|cell| cell.cursor).unwrap_or(0);
    let mut start = at;
    let mut used = cells.get(at).map_or(0, |cell| cell.width);
    while start > 0 && used + cells[start - 1].width <= max {
        start -= 1;
        used += cells[start].width;
    }
    let x: usize = cells[start..at].iter().map(|cell| cell.width).sum();
    let mut block = Block::from_lines(width, [line_of(&cells[start..])]);
    let x = u16::try_from(x).unwrap_or(u16::MAX);
    block.set_cursor(x.min(width.saturating_sub(1)), 0);
    block
}

/// Greedy word wrapping of cells: a word waits until a space or the end
/// decides whether it fits on the current row, and spaces at a break are
/// dropped. This follows `layout::wrap`, except that a cursor cell counts as
/// part of a word, so it stays on screen.
struct Rows {
    max: usize,
    lines: Vec<Vec<Cell>>,
    line_width: usize,
    word: Vec<Cell>,
    word_width: usize,
    space: Vec<Cell>,
    space_width: usize,
}

impl Rows {
    fn new(max: usize) -> Self {
        Self {
            max,
            lines: vec![Vec::new()],
            line_width: 0,
            word: Vec::new(),
            word_width: 0,
            space: Vec::new(),
            space_width: 0,
        }
    }

    fn push(&mut self, cell: Cell) {
        let blank = !cell.cursor && cell.text.chars().all(char::is_whitespace);
        if blank {
            self.place_word();
            self.space_width += cell.width;
            self.space.push(cell);
        } else {
            self.word_width += cell.width;
            self.word.push(cell);
        }
    }

    fn break_line(&mut self) {
        self.place_word();
        self.new_line();
    }

    fn new_line(&mut self) {
        self.lines.push(Vec::new());
        self.line_width = 0;
        self.space.clear();
        self.space_width = 0;
    }

    fn current(&mut self) -> &mut Vec<Cell> {
        self.lines.last_mut().expect("at least one row")
    }

    /// Put the pending word on the current row, or on a new one when it does
    /// not fit. A word wider than a row is broken between cells.
    fn place_word(&mut self) {
        if self.word.is_empty() {
            return;
        }
        if self.line_width > 0 && self.line_width + self.space_width + self.word_width > self.max {
            self.new_line();
        }
        let spaces = mem::take(&mut self.space);
        self.current().extend(spaces);
        self.line_width += self.space_width;
        self.space_width = 0;
        for cell in mem::take(&mut self.word) {
            if self.line_width > 0 && self.line_width + cell.width > self.max {
                self.new_line();
            }
            self.line_width += cell.width;
            self.current().push(cell);
        }
        self.word_width = 0;
    }

    fn finish(mut self) -> Vec<Vec<Cell>> {
        self.place_word();
        self.lines
    }
}

/// One row of cells as a line, with neighboring cells of one style merged.
fn line_of(cells: &[Cell]) -> Line {
    let mut spans: Vec<Span> = Vec::new();
    for cell in cells {
        match spans.last_mut() {
            Some(span) if span.style == cell.style => span.content.to_mut().push_str(&cell.text),
            _ => spans.push(Span::styled(cell.text.clone(), cell.style.clone())),
        }
    }
    Line::from(spans)
}

/// The keys of a plain input. Each command lists what the app did for the
/// same key before; the help labels are the keys shown to people.
fn default_keys() -> Bindings<TextCommand> {
    use TextCommand as Cmd;
    let chords = |keys: &[&str]| -> Vec<KeyChord> {
        keys.iter()
            .map(|text| {
                text.parse()
                    .unwrap_or_else(|error| panic!("built-in key `{text}`: {error}"))
            })
            .collect()
    };
    Bindings::new([
        (
            Cmd::Submit,
            Binding::new(chords(&["enter", "ctrl+enter"])).with_help("enter", "send"),
        ),
        (
            Cmd::Newline,
            Binding::new(chords(&["shift+enter", "alt+enter", "ctrl+j"]))
                .with_help("shift+enter", "new line"),
        ),
        (Cmd::Backspace, Binding::new(chords(&["backspace"]))),
        (Cmd::Delete, Binding::new(chords(&["delete"]))),
        (Cmd::Left, Binding::new(chords(&["left"]))),
        (Cmd::Right, Binding::new(chords(&["right"]))),
        (
            Cmd::WordLeft,
            Binding::new(chords(&["alt+left", "ctrl+left"])),
        ),
        (
            Cmd::WordRight,
            Binding::new(chords(&["alt+right", "ctrl+right"])),
        ),
        (Cmd::TextStart, Binding::new(chords(&["ctrl+a", "home"]))),
        (Cmd::TextEnd, Binding::new(chords(&["ctrl+e", "end"]))),
        (Cmd::KillToStart, Binding::new(chords(&["ctrl+u"]))),
        (Cmd::KillWordBack, Binding::new(chords(&["ctrl+w"]))),
        (
            Cmd::Clear,
            Binding::new(chords(&["esc"])).with_help("esc", "clear"),
        ),
        (
            Cmd::HistoryOlder,
            Binding::new(chords(&["up"])).with_help("↑", "earlier prompt"),
        ),
        (
            Cmd::HistoryNewer,
            Binding::new(chords(&["down"])).with_help("↓", "later prompt"),
        ),
    ])
}

/// Sample inputs for the gallery and the layout checks: empty with a
/// placeholder, the cursor mid-line, wrapped multi-line text, and the
/// input's own help line.
#[cfg(any(test, feature = "samples"))]
pub(crate) fn samples(theme: &Theme) -> Vec<super::Sample> {
    let mut empty = TextInput::new();
    empty.placeholder = "Reply to the agent, / for commands".into();
    let mut mid = TextInput::new();
    mid.set_text("pick the cursor here");
    for _ in 0..5 {
        mid.move_left();
    }
    let mut multi = TextInput::new();
    multi.set_text("first line\nsecond line that is long enough to wrap around the box");
    let keys = TextInput::new().keys;
    let (t1, t2, t3, t4) = (theme.clone(), theme.clone(), theme.clone(), theme.clone());
    vec![
        (
            "text input: empty with placeholder",
            Box::new(move |width| empty.render(&t1, width)),
        ),
        (
            "text input: the cursor mid-line",
            Box::new(move |width| mid.render(&t2, width)),
        ),
        (
            "text input: multi-line wrapped",
            Box::new(move |width| multi.render(&t3, width)),
        ),
        (
            "text input: help line",
            Box::new(move |width| {
                crate::keys::help_line(&t4, width, keys.iter().map(|(_, binding)| binding))
            }),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
    use crate::testing::{assert_fits, to_text};
    use crate::text::Modifier;
    use crate::theme::Theme;
    use unicode_segmentation::UnicodeSegmentation;

    fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    #[test]
    fn editing_keys_with_unbound_modifiers_act_as_the_plain_key() {
        let mut input = TextInput::new();
        input.set_text("ab");
        // Option+Backspace on macOS terminals arrives as Alt+Backspace.
        input.handle(&key(KeyCode::Backspace, KeyModifiers::ALT));
        assert_eq!(input.text(), "a");
        input.handle(&key(KeyCode::Left, KeyModifiers::SHIFT));
        assert_eq!(input.cursor(), 0);
        input.handle(&key(KeyCode::End, KeyModifiers::SHIFT));
        assert_eq!(input.cursor(), 1);
        assert_eq!(
            input.handle(&key(KeyCode::Enter, KeyModifiers::SUPER)),
            Handled::Action(TextInputAction::Submit("a".into()))
        );
        assert_eq!(
            input.handle(&key(KeyCode::Esc, KeyModifiers::SHIFT)),
            Handled::Action(TextInputAction::Cleared)
        );
    }

    fn typed(text: &str) -> TextInput {
        let mut input = TextInput::new();
        input.set_text(text);
        input
    }

    /// The rows of `input` drawn at `width`, as plain text.
    fn rows(input: &TextInput, width: u16) -> Vec<String> {
        let block = input.render(&Theme::default(), width);
        to_text(block.lines(), width)
            .lines()
            .map(|row| row.trim_end().to_owned())
            .collect()
    }

    /// The text of every reversed (cursor) cell in `block`, with its column.
    fn reversed(block: &Block) -> Vec<(u16, String)> {
        let mut found = Vec::new();
        for (row, line) in block.lines().iter().enumerate() {
            let mut column = 0usize;
            for grapheme in line.styled_graphemes(&Style::new()) {
                let cells = crate::text::grapheme_width(&grapheme.symbol);
                if grapheme.style.has_modifier(Modifier::REVERSED) {
                    found.push((
                        u16::try_from(column).unwrap_or(u16::MAX),
                        format!("{}@{row}", grapheme.symbol),
                    ));
                }
                column += cells;
            }
        }
        found
    }

    #[test]
    fn insert_keeps_newlines_and_inserts_at_the_cursor() {
        let mut input = typed("ac");
        input.move_left();
        input.insert("b\r\nx");
        assert_eq!(input.text(), "ab\nxc");
        assert_eq!(input.cursor(), "ab\nx".len());
    }

    #[test]
    fn insert_keeps_tabs_and_drops_terminal_controls() {
        let mut input = TextInput::new();
        input.insert("a\tb\x1b[31m\u{202e}c");
        assert_eq!(input.text(), "a\tb[31mc");
    }

    #[test]
    fn a_tab_draws_as_four_spaces_with_the_cursor_on_the_first() {
        let mut input = typed("a\tb");
        assert_eq!(rows(&input, 20), ["a    b"]);
        input.move_text_start();
        input.move_right();
        let block = input.render(&Theme::default(), 20);
        assert_eq!(rows(&input, 20), ["a    b"]);
        assert_eq!(reversed(&block), [(1, " @0".to_owned())]);
        assert_eq!(block.cursor(), Some(crate::layout::Pos { x: 1, y: 0 }));
        input.move_right();
        let after = input.render(&Theme::default(), 20);
        assert_eq!(reversed(&after), [(5, "b@0".to_owned())]);
    }

    #[test]
    fn backspace_removes_a_whole_emoji_zwj_sequence() {
        let family = "👨\u{200d}👩\u{200d}👧";
        let mut input = typed(&format!("x{family}"));
        input.delete_back();
        assert_eq!(input.text(), "x");
    }

    #[test]
    fn backspace_removes_a_base_with_its_combining_mark() {
        let mut input = typed("e\u{301}");
        input.delete_back();
        assert!(input.is_empty());
    }

    #[test]
    fn delete_forward_removes_a_whole_grapheme() {
        let mut input = typed("🇺🇸🇬🇧");
        input.move_text_start();
        input.delete_forward();
        assert_eq!(input.text(), "🇬🇧");
    }

    #[test]
    fn left_and_right_step_over_one_grapheme_each() {
        let mut input = typed("a👍🏽b");
        input.move_left();
        assert_eq!(input.cursor(), "a👍🏽".len());
        input.move_left();
        assert_eq!(input.cursor(), 1);
        input.move_right();
        assert_eq!(input.cursor(), "a👍🏽".len());
    }

    #[test]
    fn word_moves_skip_whitespace_then_a_word() {
        let mut input = typed("one  two three");
        input.move_word_left();
        assert_eq!(input.cursor(), "one  two ".len());
        input.move_word_left();
        assert_eq!(input.cursor(), "one  ".len());
        input.move_text_start();
        input.move_word_right();
        assert_eq!(input.cursor(), "one".len());
        input.move_word_right();
        assert_eq!(input.cursor(), "one  two".len());
    }

    #[test]
    fn kill_word_back_removes_trailing_space_and_the_word_before_it() {
        let mut input = typed("foo bar  ");
        input.kill_word_back();
        assert_eq!(input.text(), "foo ");
        assert_eq!(input.cursor(), 4);
    }

    #[test]
    fn kill_to_start_removes_everything_before_the_cursor() {
        let mut input = typed("hello world");
        input.move_left();
        input.move_left();
        input.kill_to_start();
        assert_eq!(input.text(), "ld");
        assert_eq!(input.cursor(), 0);
    }

    #[test]
    fn line_moves_stop_at_line_breaks_and_text_moves_span_the_text() {
        let mut input = typed("first\nsecond\nthird");
        input.move_line_start();
        assert_eq!(input.cursor(), "first\n".len() + "second\n".len());
        input.move_line_end();
        assert_eq!(input.cursor(), input.text().len());
        input.move_text_start();
        input.move_line_end();
        assert_eq!(input.cursor(), "first".len());
    }

    #[test]
    fn set_text_and_take_move_the_cursor_and_clear_the_input() {
        let mut input = typed("draft");
        assert_eq!(input.cursor(), 5);
        assert_eq!(input.take(), "draft");
        assert!(input.is_empty());
        assert_eq!(input.cursor(), 0);
    }

    #[test]
    fn history_recalls_older_then_newer_and_past_the_newest_is_empty() {
        let mut input = TextInput::new();
        input.set_history(vec!["one".into(), "two".into()]);
        assert!(input.history_older());
        assert_eq!(input.text(), "two");
        assert!(input.history_older());
        assert_eq!(input.text(), "one");
        assert!(input.history_newer());
        assert_eq!(input.text(), "two");
        assert!(input.history_newer());
        assert_eq!(input.text(), "");
        assert!(!input.history_newer());
    }

    #[test]
    fn push_history_skips_an_entry_equal_to_the_newest() {
        let mut input = TextInput::new();
        input.push_history("same".into());
        input.push_history("same".into());
        input.push_history("next".into());
        input.history_older();
        assert_eq!(input.text(), "next");
        input.history_older();
        assert_eq!(input.text(), "same");
    }

    fn press(code: KeyCode) -> KeyEvent {
        key(code, KeyModifiers::NONE)
    }

    #[test]
    fn enter_submits_the_raw_text_and_keeps_it_until_taken() {
        let mut input = typed("  hi  ");
        assert_eq!(
            input.handle(&press(KeyCode::Enter)),
            Handled::Action(TextInputAction::Submit("  hi  ".into()))
        );
        assert_eq!(input.text(), "  hi  ");
    }

    #[test]
    fn enter_after_a_backslash_adds_a_line_in_its_place() {
        let mut input = typed("ab\\");
        assert_eq!(input.handle(&press(KeyCode::Enter)), Handled::Consumed);
        assert_eq!(input.text(), "ab\n");
        assert_eq!(input.cursor(), 3);
    }

    #[test]
    fn newline_keys_add_a_line_and_ctrl_enter_submits() {
        let mut input = typed("a");
        for newline in [
            key(KeyCode::Enter, KeyModifiers::SHIFT),
            key(KeyCode::Enter, KeyModifiers::ALT),
            key(KeyCode::Char('j'), KeyModifiers::CONTROL),
        ] {
            assert_eq!(input.handle(&newline), Handled::Consumed);
        }
        assert_eq!(input.text(), "a\n\n\n");
        assert_eq!(
            input.handle(&key(KeyCode::Enter, KeyModifiers::CONTROL)),
            Handled::Action(TextInputAction::Submit("a\n\n\n".into()))
        );
    }

    #[test]
    fn esc_clears_only_when_there_is_text() {
        let mut input = typed("x");
        assert_eq!(
            input.handle(&press(KeyCode::Esc)),
            Handled::Action(TextInputAction::Cleared)
        );
        assert!(input.is_empty());
        assert_eq!(input.handle(&press(KeyCode::Esc)), Handled::Ignored);
    }

    #[test]
    fn up_and_down_recall_history_only_without_a_line_break() {
        let mut input = TextInput::new();
        input.set_history(vec!["old".into()]);
        assert_eq!(input.handle(&press(KeyCode::Up)), Handled::Consumed);
        assert_eq!(input.text(), "old");
        let mut multi = typed("a\nb");
        multi.set_history(vec!["old".into()]);
        assert_eq!(multi.handle(&press(KeyCode::Up)), Handled::Consumed);
        assert_eq!(multi.text(), "a\nb");
    }

    #[test]
    fn printable_keys_insert_and_unbound_keys_are_left_to_the_app() {
        let mut input = TextInput::new();
        assert_eq!(input.handle(&press(KeyCode::Char('é'))), Handled::Consumed);
        assert_eq!(input.handle(&press(KeyCode::Tab)), Handled::Ignored);
        assert_eq!(
            input.handle(&key(KeyCode::Char('z'), KeyModifiers::CONTROL)),
            Handled::Ignored
        );
        assert_eq!(input.text(), "é");
    }

    #[test]
    fn key_releases_do_nothing() {
        let mut input = TextInput::new();
        let release = KeyEvent {
            kind: KeyEventKind::Release,
            ..press(KeyCode::Char('q'))
        };
        assert_eq!(input.handle(&release), Handled::Ignored);
        assert!(input.is_empty());
    }

    #[test]
    fn default_keys_name_the_same_keys_as_the_app_did() {
        let input = TextInput::new();
        let command = |text: &str| {
            let chord: crate::keys::KeyChord = text.parse().expect("a key");
            input
                .keys
                .command(&KeyEvent::new(chord.code, chord.modifiers))
                .copied()
        };
        assert_eq!(command("ctrl+a"), Some(TextCommand::TextStart));
        assert_eq!(command("home"), Some(TextCommand::TextStart));
        assert_eq!(command("ctrl+e"), Some(TextCommand::TextEnd));
        assert_eq!(command("ctrl+u"), Some(TextCommand::KillToStart));
        assert_eq!(command("ctrl+w"), Some(TextCommand::KillWordBack));
        assert_eq!(command("ctrl+j"), Some(TextCommand::Newline));
        assert_eq!(command("alt+left"), Some(TextCommand::WordLeft));
        assert_eq!(command("esc"), Some(TextCommand::Clear));
        assert_eq!(command("ctrl+n"), None);
    }

    #[test]
    fn an_empty_input_shows_the_placeholder_with_the_cursor_on_its_first_letter() {
        let mut input = TextInput::new();
        input.placeholder = "Reply to the agent, / for commands".into();
        let theme = Theme::default();
        let block = input.render(&theme, 20);
        assert_eq!(
            to_text(block.lines(), 20)
                .lines()
                .map(str::trim_end)
                .collect::<Vec<_>>(),
            ["Reply to the agent,", "/ for commands"]
        );
        assert_eq!(block.cursor(), Some(crate::layout::Pos { x: 0, y: 0 }));
        let first = &block.lines()[0].spans[0];
        assert_eq!(first.content, "R");
        assert_eq!(
            first.style.add_modifier,
            theme.muted.add_modifier | Modifier::REVERSED
        );
        assert_eq!(first.style.fg, theme.muted.fg);
    }

    #[test]
    fn an_empty_input_without_placeholder_draws_one_accent_cell() {
        let block = TextInput::new().render(&Theme::default(), 10);
        assert_eq!(reversed(&block), [(0, " @0".to_owned())]);
        assert_eq!(block.height(), 1);
    }

    #[test]
    fn the_cursor_is_a_reversed_cell_on_the_character_it_sits_on() {
        let mut input = typed("abc");
        input.move_text_start();
        input.move_right();
        assert_eq!(rows(&input, 30), ["abc"]);
        let block = input.render(&Theme::default(), 30);
        assert_eq!(reversed(&block), [(1, "b@0".to_owned())]);
        assert_eq!(block.cursor(), Some(crate::layout::Pos { x: 1, y: 0 }));
    }

    #[test]
    fn the_cursor_at_the_end_is_a_reversed_space_after_the_text() {
        let input = typed("abc");
        let block = input.render(&Theme::default(), 30);
        assert_eq!(reversed(&block), [(3, " @0".to_owned())]);
        assert_eq!(block.cursor(), Some(crate::layout::Pos { x: 3, y: 0 }));
    }

    #[test]
    fn the_cursor_at_the_end_wraps_to_its_own_row_when_the_line_is_full() {
        let input = typed("abc");
        let block = input.render(&Theme::default(), 3);
        assert_eq!(block.height(), 2);
        assert_eq!(block.cursor(), Some(crate::layout::Pos { x: 0, y: 1 }));
    }

    #[test]
    fn the_cursor_before_a_line_break_is_a_cell_at_the_end_of_that_line() {
        let mut input = typed("abc\ndef");
        input.move_text_start();
        input.move_right();
        input.move_right();
        input.move_right();
        assert_eq!(rows(&input, 30), ["abc", "def"]);
        let block = input.render(&Theme::default(), 30);
        assert_eq!(reversed(&block), [(3, " @0".to_owned())]);
        assert_eq!(block.cursor(), Some(crate::layout::Pos { x: 3, y: 0 }));
    }

    #[test]
    fn text_wraps_at_spaces_and_the_cursor_follows_its_row() {
        let mut input = typed("hello world");
        input.move_text_start();
        assert_eq!(rows(&input, 8), ["hello", "world"]);
        input.move_text_end();
        input.move_left();
        let block = input.render(&Theme::default(), 8);
        assert_eq!(block.cursor(), Some(crate::layout::Pos { x: 4, y: 1 }));
    }

    #[test]
    fn a_wide_character_under_the_cursor_takes_two_columns() {
        let mut input = typed("漢字");
        input.move_text_start();
        input.move_right();
        let block = input.render(&Theme::default(), 10);
        assert_eq!(reversed(&block), [(2, "字@0".to_owned())]);
        assert_eq!(block.cursor(), Some(crate::layout::Pos { x: 2, y: 0 }));
    }

    #[test]
    fn with_the_cursor_at_the_start_the_rows_are_the_shared_word_wrap() {
        // The app's InputBox wrapped its text with the same algorithm as
        // `layout::wrap` (kit::wrap there), so the rows must be equal.
        let pieces = [
            "word",
            " ",
            "  ",
            "漢字",
            "👍🏽",
            "e\u{301}",
            "\n",
            "x",
            "longer-word-here",
        ];
        let mut seed: u64 = 0x1234_5678_9abc_def1;
        let mut next = move |bound: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            usize::try_from(seed % u64::try_from(bound).unwrap_or(1)).unwrap_or(0)
        };
        for _ in 0..300 {
            let count = next(10);
            let text: String = std::iter::once("a")
                .chain((0..count).map(|_| pieces[next(pieces.len())]))
                .collect();
            let width = u16::try_from(2 + next(20)).unwrap_or(2);
            let mut input = typed(&text);
            input.move_text_start();
            let shared: Vec<String> = to_text(
                &crate::layout::wrap(&[crate::text::Span::raw(text.clone())], usize::from(width)),
                width,
            )
            .lines()
            .map(|row| row.trim_end().to_owned())
            .collect();
            assert_eq!(rows(&input, width), shared, "{text:?} at {width}");
        }
    }

    #[test]
    fn every_edit_keeps_the_cursor_on_a_grapheme_boundary() {
        let palette = [
            "a",
            " ",
            "\n",
            "漢",
            "👍🏽",
            "e\u{301}",
            "👨\u{200d}👩",
            "🇺🇸",
            "x y",
        ];
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = move |bound: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            usize::try_from(seed % u64::try_from(bound).unwrap_or(1)).unwrap_or(0)
        };
        let mut input = TextInput::new();
        for _ in 0..2000 {
            match next(12) {
                0 => input.insert(palette[next(palette.len())]),
                1 => input.delete_back(),
                2 => input.delete_forward(),
                3 => input.move_left(),
                4 => input.move_right(),
                5 => input.move_word_left(),
                6 => input.move_word_right(),
                7 => input.move_line_start(),
                8 => input.move_line_end(),
                9 => input.kill_word_back(),
                10 => input.kill_to_start(),
                _ => input.move_text_end(),
            }
            let boundaries: Vec<usize> = input
                .text()
                .grapheme_indices(true)
                .map(|(at, _)| at)
                .chain(std::iter::once(input.text().len()))
                .collect();
            assert!(
                boundaries.contains(&input.cursor()),
                "cursor {} is inside a grapheme of {:?}",
                input.cursor(),
                input.text()
            );
        }
    }

    #[test]
    fn the_reversed_cell_is_exactly_where_the_cursor_reports_for_random_text() {
        let pieces = [
            "a",
            " ",
            "漢",
            "👍🏽",
            "e\u{301}",
            "👨\u{200d}👩\u{200d}👧",
            "🇺🇸",
            "\n",
            "\t",
            "word",
        ];
        let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
        let mut next = move |bound: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            usize::try_from(seed % u64::try_from(bound).unwrap_or(1)).unwrap_or(0)
        };
        for _ in 0..400 {
            let count = next(12);
            let text: String = (0..count).map(|_| pieces[next(pieces.len())]).collect();
            let mut input = typed(&text);
            let steps = next(count + 1);
            for _ in 0..steps {
                input.move_left();
            }
            let width = u16::try_from(2 + next(22)).unwrap_or(2);
            let block = input.render(&Theme::default(), width);
            let cells = reversed(&block);
            assert_eq!(cells.len(), 1, "{text:?} at {width}: {cells:?}");
            let cursor = block.cursor().expect("a cursor");
            assert_eq!(
                (cursor.x, usize::from(cursor.y)),
                (
                    cells[0].0,
                    cells[0]
                        .1
                        .rsplit('@')
                        .next()
                        .unwrap_or("0")
                        .parse()
                        .unwrap_or(0)
                ),
                "{text:?} at {width}"
            );
            for line in block.lines() {
                assert!(line.width() <= usize::from(width), "{text:?} at {width}");
            }
            let squashed: String = block
                .lines()
                .iter()
                .flat_map(|line| line.spans.iter().map(|span| span.content.to_string()))
                .collect::<String>()
                .chars()
                .filter(|ch| !ch.is_whitespace())
                .collect();
            let original: String = text.chars().filter(|ch| !ch.is_whitespace()).collect();
            assert_eq!(squashed, original, "{text:?} at {width}");
        }
    }

    #[test]
    fn every_sample_fits_every_width() {
        for (name, render) in samples(&Theme::default()) {
            assert_fits(name, 1..=140, |width| render(width).into_lines());
        }
    }
}
