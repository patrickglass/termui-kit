//! The terminal device on Windows 10 and later: a console.
//!
//! In virtual terminal mode a console takes the escape sequences termui writes
//! and sends the ones [`super::decode`] reads, so only the device differs here.
//! The calls into Windows, and their `unsafe` code, are in
//! [`super::windows_console`].

use std::fs::File;
use std::io::{self, IsTerminal, Write};
pub(crate) use std::os::windows::io::{AsHandle as AsDevice, OwnedHandle as OwnedDevice};
use std::time::Duration;

use windows_sys::Win32::System::Console::{
    DISABLE_NEWLINE_AUTO_RETURN, ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT,
    ENABLE_PROCESSED_OUTPUT, ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING,
};

use super::input::Wait;
use super::windows_console::{self as console, Key};
use crate::layout::Size;

/// The code page of UTF-8, `CP_UTF8`.
const UTF_8: u32 = 65001;

/// Virtual key codes: Alt (`VK_MENU`), Space, and 2.
const ALT: u16 = 0x12;
const SPACE: u16 = 0x20;
const TWO: u16 = 0x32;

/// A handle of its own for `device`.
pub(crate) fn owned(device: impl AsDevice) -> io::Result<OwnedDevice> {
    device.as_handle().try_clone_to_owned()
}

/// How an output console was before it was set up for escape sequences.
struct Output {
    mode: u32,
    /// How the console reads the bytes written to it.
    code_page: u32,
}

impl Output {
    fn read(output: &OwnedDevice) -> io::Result<Self> {
        Ok(Self {
            mode: console::mode(output.as_handle())?,
            code_page: console::code_page()?,
        })
    }

    /// Take UTF-8 and escape sequences, with `extra` mode bits. A failure changes
    /// nothing.
    fn set_up(&self, output: &OwnedDevice, extra: u32) -> io::Result<()> {
        let escapes = ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING;
        console::set_mode(output.as_handle(), self.mode | escapes | extra)?;
        console::set_code_page(UTF_8).inspect_err(|_| {
            let _ = console::set_mode(output.as_handle(), self.mode);
        })
    }

    /// Put both settings back, the second even when the first fails.
    fn restore(&self, output: &OwnedDevice) -> io::Result<()> {
        let page = console::set_code_page(self.code_page);
        console::set_mode(output.as_handle(), self.mode).and(page)
    }
}

/// The input mode for raw mode, from the one before it. The other bits stay, such
/// as the one that lets a person select text.
fn raw(mode: u32) -> u32 {
    let cooked = ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT;
    mode & !cooked | ENABLE_VIRTUAL_TERMINAL_INPUT
}

/// The consoles' settings before raw mode.
pub(crate) struct Settings {
    input: u32,
    /// `None` when the output is not a console.
    output: Option<Output>,
}

impl Settings {
    pub(crate) fn read(input: &OwnedDevice, output: &OwnedDevice) -> io::Result<Self> {
        Ok(Self {
            input: console::mode(input.as_handle())?,
            output: Output::read(output).ok(),
        })
    }

    /// Enter raw mode. A failure changes nothing.
    pub(crate) fn enter_raw(&self, input: &OwnedDevice, output: &OwnedDevice) -> io::Result<()> {
        // As in a raw Unix terminal, a line feed only moves down.
        if let Some(saved) = &self.output {
            saved.set_up(output, DISABLE_NEWLINE_AUTO_RETURN)?;
        }
        console::set_mode(input.as_handle(), raw(self.input)).inspect_err(|_| {
            if let Some(saved) = &self.output {
                let _ = saved.restore(output);
            }
        })
    }

    /// Put every setting back, each even when another fails.
    pub(crate) fn restore(&self, input: &OwnedDevice, output: &OwnedDevice) -> io::Result<()> {
        let restored = match &self.output {
            Some(saved) => saved.restore(output),
            None => Ok(()),
        };
        console::set_mode(input.as_handle(), self.input).and(restored)
    }
}

/// Write all of `text` to `output`.
pub(crate) fn write_all(output: &OwnedDevice, text: &str) -> io::Result<()> {
    File::from(output.try_clone()?).write_all(text.as_bytes())
}

pub(crate) fn is_terminal(output: impl AsDevice) -> bool {
    output.as_handle().is_terminal()
}

/// The width and height of the window onto the console `output` is; either may
/// be zero.
pub(crate) fn size(output: impl AsDevice) -> Option<Size> {
    let (columns, rows) = console::window(output.as_handle()).ok()?;
    Some(Size::new(cells(columns)?, cells(rows)?))
}

/// How many cells there are from the first to the last, both counted.
fn cells([first, last]: [i16; 2]) -> Option<u16> {
    u16::try_from(i32::from(last) - i32::from(first) + 1).ok()
}

/// Run `write` with `output` set up for escape sequences, and put it back.
pub(crate) fn with_escapes<T>(output: &OwnedDevice, write: impl FnOnce() -> T) -> T {
    let saved = Output::read(output)
        .ok()
        .filter(|saved| saved.set_up(output, 0).is_ok());
    let result = write();
    if let Some(saved) = saved {
        let _ = saved.restore(output);
    }
    result
}

/// The input console, as the bytes a terminal sends.
///
/// Keys are read rather than bytes: a read of bytes blocks when only a key's
/// release or a change of focus is waiting.
pub(crate) struct Source {
    input: OwnedDevice,
    keys: Vec<Key>,
    text: Utf16,
}

impl Source {
    pub(crate) fn new(input: OwnedDevice) -> Self {
        Self {
            input,
            keys: Vec::new(),
            text: Utf16::default(),
        }
    }

    /// Wait up to `wait` for input, and read what there is.
    pub(crate) fn read(&mut self, wait: Duration) -> Wait<'_> {
        match console::wait(self.input.as_handle(), wait) {
            Ok(true) => {}
            Ok(false) => return Wait::Idle,
            Err(_) => return Wait::Closed,
        }
        self.keys.clear();
        if console::read_keys(self.input.as_handle(), &mut self.keys).is_err() {
            return Wait::Closed;
        }
        self.text.bytes.clear();
        for key in self.keys.iter().filter(|key| types(key)) {
            for _ in 0..key.repeat.max(1) {
                self.text.push(key.unit);
            }
        }
        if self.text.bytes.is_empty() {
            Wait::Idle
        } else {
            Wait::Bytes(&self.text.bytes)
        }
    }
}

/// Whether `key` types its unit.
fn types(key: &Key) -> bool {
    if key.unit == 0 {
        // Ctrl+Space and Ctrl+@ type NUL. Other keys have it when they type nothing.
        key.pressed && key.ctrl && matches!(key.code, SPACE | TWO)
    } else {
        // Text that no key types, such as an emoji, comes with Alt's release.
        key.pressed || key.code == ALT
    }
}

/// UTF-16 units become UTF-8, whatever the reads were.
#[derive(Default)]
struct Utf16 {
    bytes: Vec<u8>,
    /// The first half of a character, until its second arrives.
    high: Option<u16>,
}

impl Utf16 {
    fn push(&mut self, unit: u16) {
        if (0xd800..0xdc00).contains(&unit) {
            self.high = Some(unit);
            return;
        }
        let units = self.high.take().into_iter().chain([unit]);
        // Half a character without the other is dropped.
        for character in char::decode_utf16(units).flatten() {
            let mut buffer = [0; 4];
            self.bytes
                .extend_from_slice(character.encode_utf8(&mut buffer).as_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::System::Console::{
        ENABLE_EXTENDED_FLAGS, ENABLE_INSERT_MODE, ENABLE_QUICK_EDIT_MODE,
    };

    use super::*;

    #[test]
    fn raw_mode_changes_only_its_own_bits() {
        let kept = ENABLE_EXTENDED_FLAGS | ENABLE_QUICK_EDIT_MODE | ENABLE_INSERT_MODE;
        let cooked = ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT;
        assert_eq!(raw(kept | cooked), kept | ENABLE_VIRTUAL_TERMINAL_INPUT);
        assert_eq!(raw(raw(kept | cooked)), raw(kept | cooked));
        assert_eq!(raw(0), ENABLE_VIRTUAL_TERMINAL_INPUT);
    }

    #[test]
    fn cells_count_both_ends_and_never_wrap() {
        assert_eq!(cells([0, 79]), Some(80));
        assert_eq!(cells([5, 5]), Some(1));
        assert_eq!(cells([0, -1]), Some(0));
        assert_eq!(cells([0, -2]), None);
        assert_eq!(cells([i16::MIN, i16::MAX]), None);
        assert_eq!(cells([0, i16::MAX]), Some(32768));
    }

    #[test]
    fn only_keys_that_type_something_do() {
        let press = Key {
            pressed: true,
            repeat: 1,
            code: 0x41,
            unit: u16::from(b'a'),
            ctrl: false,
        };
        let release = Key {
            pressed: false,
            ..press
        };
        assert!(types(&press));
        assert!(!types(&release));
        let alt = Key {
            code: ALT,
            ..release
        };
        assert!(types(&alt), "an emoji comes with Alt's release");
        assert!(!types(&Key { unit: 0, ..alt }));
        let nul = Key {
            unit: 0,
            ctrl: true,
            ..press
        };
        assert!(!types(&nul), "Ctrl with a key that has no text");
        for code in [SPACE, TWO] {
            let nul = Key { code, ..nul };
            assert!(types(&nul));
            assert!(!types(&Key { ctrl: false, ..nul }));
            assert!(!types(&Key {
                pressed: false,
                ..nul
            }));
        }
    }

    #[test]
    fn a_character_split_between_reads_is_put_together() {
        let mut text = Utf16::default();
        let units: Vec<u16> = "é😀".encode_utf16().collect();
        text.push(units[0]);
        text.push(units[1]);
        assert_eq!(text.bytes, "é".as_bytes());
        text.bytes.clear();
        text.push(units[2]);
        assert_eq!(text.bytes, "😀".as_bytes());
    }

    /// Any units at all give what the standard library makes of them, without
    /// the halves of characters.
    #[test]
    fn random_units_match_the_standard_library() {
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = |bound: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % bound
        };
        for _ in 0..2_000 {
            let units: Vec<u16> = (0..next(40))
                .map(|_| match next(4) {
                    0 => 0xd800 + next(0x400) as u16,
                    1 => 0xdc00 + next(0x400) as u16,
                    2 => next(0x80) as u16,
                    _ => next(0x1_0000) as u16,
                })
                .collect();
            let mut text = Utf16::default();
            units.iter().for_each(|unit| text.push(*unit));
            let expected: String = char::decode_utf16(units.iter().copied())
                .flatten()
                .collect();
            assert_eq!(text.bytes, expected.as_bytes(), "{units:x?}");
        }
    }

    /// Something that is not a console has no settings and no size, and reading it
    /// ends at once.
    #[test]
    fn a_pipe_is_not_a_console() {
        let (read, write) = io::pipe().unwrap();
        let (read, write) = (OwnedDevice::from(read), OwnedDevice::from(write));
        assert!(Settings::read(&read, &write).is_err());
        assert_eq!(size(&write), None);
        assert!(!is_terminal(&write));
        assert_eq!(with_escapes(&write, || 7), 7);
        write_all(&write, "waiting").unwrap();
        assert!(matches!(
            Source::new(read).read(Duration::from_secs(1)),
            Wait::Closed
        ));
    }
}
