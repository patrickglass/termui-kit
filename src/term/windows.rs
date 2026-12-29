//! The terminal device on Windows 10 and later: a console.
//!
//! In virtual terminal mode a console takes the escape sequences termui writes
//! and sends the ones [`super::decode`] reads, so only the device differs here.
//!
//! This is the one module with `unsafe` code. The standard library has no way to
//! set a console's modes, read its size, or read its input with a timeout, so
//! this calls the console functions of Windows directly.
#![allow(unsafe_code)]

use std::fs::File;
use std::io::{self, IsTerminal, Write};
use std::os::windows::io::AsRawHandle;
pub(crate) use std::os::windows::io::{AsHandle as AsDevice, OwnedHandle as OwnedDevice};
use std::time::Duration;

use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::Console::{
    CONSOLE_MODE, CONSOLE_SCREEN_BUFFER_INFO, DISABLE_NEWLINE_AUTO_RETURN, ENABLE_ECHO_INPUT,
    ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT, ENABLE_PROCESSED_OUTPUT,
    ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode,
    GetConsoleOutputCP, GetConsoleScreenBufferInfo, INPUT_RECORD, KEY_EVENT, LEFT_CTRL_PRESSED,
    RIGHT_CTRL_PRESSED, ReadConsoleInputW, SetConsoleMode, SetConsoleOutputCP,
};
use windows_sys::Win32::System::Threading::WaitForSingleObject;

use super::input::Wait;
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

/// `Err` with the last error when a console function returned zero.
fn check(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn mode(console: &OwnedDevice) -> io::Result<CONSOLE_MODE> {
    let mut mode = 0;
    // SAFETY: the handle is open while borrowed, and `mode` outlives the call.
    check(unsafe { GetConsoleMode(console.as_raw_handle(), &raw mut mode) })?;
    Ok(mode)
}

fn set_mode(console: &OwnedDevice, mode: CONSOLE_MODE) -> io::Result<()> {
    // SAFETY: the handle is open while borrowed; the call takes no pointers.
    check(unsafe { SetConsoleMode(console.as_raw_handle(), mode) })
}

fn set_code_page(page: u32) -> io::Result<()> {
    // SAFETY: the call takes a number and no pointers.
    check(unsafe { SetConsoleOutputCP(page) })
}

/// How an output console was before it was set up for escape sequences.
struct Output {
    mode: CONSOLE_MODE,
    /// How the console reads the bytes written to it.
    code_page: u32,
}

impl Output {
    fn read(output: &OwnedDevice) -> io::Result<Self> {
        Ok(Self {
            mode: mode(output)?,
            // SAFETY: the call takes nothing and returns a number.
            code_page: unsafe { GetConsoleOutputCP() },
        })
    }

    /// Take UTF-8 and escape sequences, with `extra` mode bits.
    fn set_up(&self, output: &OwnedDevice, extra: CONSOLE_MODE) -> io::Result<()> {
        let escapes = ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING;
        set_mode(output, self.mode | escapes | extra)?;
        set_code_page(UTF_8).inspect_err(|_| {
            let _ = set_mode(output, self.mode);
        })
    }

    fn restore(&self, output: &OwnedDevice) -> io::Result<()> {
        let page = set_code_page(self.code_page);
        set_mode(output, self.mode).and(page)
    }
}

/// The consoles' settings before raw mode.
pub(crate) struct Settings {
    input: CONSOLE_MODE,
    /// `None` when the output is not a console.
    output: Option<Output>,
}

impl Settings {
    pub(crate) fn read(input: &OwnedDevice, output: &OwnedDevice) -> io::Result<Self> {
        Ok(Self {
            input: mode(input)?,
            output: Output::read(output).ok(),
        })
    }

    pub(crate) fn enter_raw(&self, input: &OwnedDevice, output: &OwnedDevice) -> io::Result<()> {
        // As in a raw Unix terminal, a line feed only moves down.
        if let Some(saved) = &self.output {
            saved.set_up(output, DISABLE_NEWLINE_AUTO_RETURN)?;
        }
        let cooked = ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT;
        set_mode(input, self.input & !cooked | ENABLE_VIRTUAL_TERMINAL_INPUT).inspect_err(|_| {
            if let Some(saved) = &self.output {
                let _ = saved.restore(output);
            }
        })
    }

    pub(crate) fn restore(&self, input: &OwnedDevice, output: &OwnedDevice) -> io::Result<()> {
        let restored = self
            .output
            .as_ref()
            .map_or(Ok(()), |saved| saved.restore(output));
        set_mode(input, self.input).and(restored)
    }
}

/// Write all of `text` to `output`.
pub(crate) fn write_all(output: &OwnedDevice, text: &str) -> io::Result<()> {
    File::from(output.try_clone()?).write_all(text.as_bytes())
}

pub(crate) fn is_terminal(output: impl AsDevice) -> bool {
    output.as_handle().is_terminal()
}

/// The width and height of the window onto the console `output` is.
pub(crate) fn size(output: impl AsDevice) -> Option<Size> {
    let output = output.as_handle();
    let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
    // SAFETY: the handle is open while borrowed, and `info` outlives the call.
    check(unsafe { GetConsoleScreenBufferInfo(output.as_raw_handle(), &raw mut info) }).ok()?;
    let window = info.srWindow;
    let cells = |from: i16, to: i16| u16::try_from(i32::from(to) - i32::from(from) + 1).ok();
    Some(Size::new(
        cells(window.Left, window.Right)?,
        cells(window.Top, window.Bottom)?,
    ))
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
/// Key records are read rather than bytes: a read of bytes blocks when only
/// a key release or a focus change is waiting.
pub(crate) struct Source {
    input: OwnedDevice,
    text: Utf16,
}

impl Source {
    pub(crate) fn new(input: OwnedDevice) -> Self {
        Self {
            input,
            text: Utf16::default(),
        }
    }

    /// Wait up to `wait` for input, and read what there is.
    pub(crate) fn read(&mut self, wait: Duration) -> Wait<'_> {
        // Rounded up, so a wait of less than a millisecond does not spin.
        let millis = u32::try_from(wait.as_micros().div_ceil(1000)).unwrap_or(u32::MAX - 1);
        // SAFETY: the handle is open while borrowed; the call takes no pointers.
        match unsafe { WaitForSingleObject(self.input.as_raw_handle(), millis) } {
            WAIT_OBJECT_0 => {}
            WAIT_TIMEOUT => return Wait::Idle,
            _ => return Wait::Closed,
        }
        let mut records = [INPUT_RECORD::default(); 128];
        let mut read = 0;
        // SAFETY: the handle is open while borrowed, and the call writes at most
        // `records.len()` records and the count, which both outlive it.
        let result = unsafe {
            ReadConsoleInputW(
                self.input.as_raw_handle(),
                records.as_mut_ptr(),
                records.len() as u32,
                &raw mut read,
            )
        };
        if check(result).is_err() {
            return Wait::Closed;
        }
        self.text.bytes.clear();
        for record in &records[..read as usize] {
            if u32::from(record.EventType) != KEY_EVENT {
                continue;
            }
            // SAFETY: the event is a key's, as its type says, and both members of
            // the character's union are plain numbers.
            let (key, unit) = unsafe {
                let key = record.Event.KeyEvent;
                (key, key.uChar.UnicodeChar)
            };
            let pressed = key.bKeyDown != 0;
            let code = key.wVirtualKeyCode;
            let ctrl = key.dwControlKeyState & (LEFT_CTRL_PRESSED | RIGHT_CTRL_PRESSED) != 0;
            // Text that no key types, such as an emoji, comes with Alt's release.
            // Ctrl+Space and Ctrl+@ type NUL, which other keys only mean as no text.
            let typed = if unit == 0 {
                pressed && ctrl && matches!(code, SPACE | TWO)
            } else {
                pressed || code == ALT
            };
            if typed {
                for _ in 0..key.wRepeatCount.max(1) {
                    self.text.push(unit);
                }
            }
        }
        if self.text.bytes.is_empty() {
            Wait::Idle
        } else {
            Wait::Bytes(&self.text.bytes)
        }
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
    use super::*;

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

    #[test]
    fn half_a_character_is_dropped_and_the_next_one_kept() {
        let mut text = Utf16::default();
        for unit in [0xd83d, u16::from(b'a'), 0xde00, u16::from(b'b')] {
            text.push(unit);
        }
        assert_eq!(text.bytes, b"ab");
    }
}
