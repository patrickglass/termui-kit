//! The terminal device on Windows 10 and later: a console.
//!
//! In virtual terminal mode a console takes the escape sequences termui writes
//! and sends the ones [`super::decode`] reads, so only the device differs here.
//!
//! This is the only file with `unsafe` code. Each call takes handles that are
//! open for as long as it runs, and pointers to local variables.
#![expect(unsafe_code, reason = "the standard library has no console modes")]

use std::fs::File;
use std::io::{self, IsTerminal, Write};
use std::os::windows::io::AsRawHandle;
pub(crate) use std::os::windows::io::{AsHandle as AsDevice, OwnedHandle as OwnedDevice};
use std::time::Duration;

use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::Console::{
    CONSOLE_SCREEN_BUFFER_INFO, DISABLE_NEWLINE_AUTO_RETURN, ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT,
    ENABLE_PROCESSED_INPUT, ENABLE_PROCESSED_OUTPUT, ENABLE_VIRTUAL_TERMINAL_INPUT,
    ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, GetConsoleOutputCP,
    GetConsoleScreenBufferInfo, INPUT_RECORD, KEY_EVENT, ReadConsoleInputW, SetConsoleMode,
    SetConsoleOutputCP,
};
use windows_sys::Win32::System::Threading::WaitForSingleObject;

use super::input::Wait;
use crate::layout::Size;

/// The code page of UTF-8.
const UTF_8: u32 = 65001;

/// The virtual key code of Alt.
const ALT: u16 = 0x12;

/// The result of a call that returns zero when it fails.
fn check(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn mode(console: &OwnedDevice) -> io::Result<u32> {
    let mut mode = 0;
    // SAFETY: the handle is open, and `mode` is writable during the call.
    check(unsafe { GetConsoleMode(console.as_raw_handle(), &mut mode) })?;
    Ok(mode)
}

fn set_mode(console: &OwnedDevice, mode: u32) -> io::Result<()> {
    // SAFETY: the handle is open during the call.
    check(unsafe { SetConsoleMode(console.as_raw_handle(), mode) })
}

fn code_page() -> u32 {
    // SAFETY: it takes nothing, and only reads a setting.
    unsafe { GetConsoleOutputCP() }
}

fn set_code_page(page: u32) -> io::Result<()> {
    // SAFETY: it takes a number, and refuses one that is not a code page.
    check(unsafe { SetConsoleOutputCP(page) })
}

/// A handle of its own for `device`.
pub(crate) fn owned(device: impl AsDevice) -> io::Result<OwnedDevice> {
    device.as_handle().try_clone_to_owned()
}

/// How an output console was before it took escape sequences and UTF-8.
struct Output {
    mode: u32,
    code_page: u32,
}

impl Output {
    fn read(output: &OwnedDevice) -> io::Result<Self> {
        Ok(Self {
            mode: mode(output)?,
            code_page: code_page(),
        })
    }

    /// Take UTF-8 and escape sequences, with `extra` mode bits.
    fn set_up(&self, output: &OwnedDevice, extra: u32) -> io::Result<()> {
        let escapes = ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING;
        set_mode(output, self.mode | escapes | extra)?;
        set_code_page(UTF_8)
    }

    fn restore(&self, output: &OwnedDevice) -> io::Result<()> {
        let page = set_code_page(self.code_page);
        set_mode(output, self.mode).and(page)
    }
}

/// Both consoles' settings from before raw mode.
pub(crate) struct Settings {
    input: u32,
    output: Output,
}

impl Settings {
    pub(crate) fn read(input: &OwnedDevice, output: &OwnedDevice) -> io::Result<Self> {
        Ok(Self {
            input: mode(input)?,
            output: Output::read(output)?,
        })
    }

    /// Enter raw mode. A failure leaves the settings as they were.
    pub(crate) fn enter_raw(&self, input: &OwnedDevice, output: &OwnedDevice) -> io::Result<()> {
        let cooked = ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT;
        let raw = self.input & !cooked | ENABLE_VIRTUAL_TERMINAL_INPUT;
        // As in a raw Unix terminal, a line feed only moves down.
        self.output
            .set_up(output, DISABLE_NEWLINE_AUTO_RETURN)
            .and_then(|()| set_mode(input, raw))
            .inspect_err(|_| {
                let _ = self.restore(input, output);
            })
    }

    /// Put every setting back, each even when another fails.
    pub(crate) fn restore(&self, input: &OwnedDevice, output: &OwnedDevice) -> io::Result<()> {
        let restored = self.output.restore(output);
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

/// The width and height of the console's window; either may be zero.
pub(crate) fn size(output: impl AsDevice) -> Option<Size> {
    let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
    let console = output.as_handle().as_raw_handle();
    // SAFETY: the handle is open, and `info` is writable during the call.
    check(unsafe { GetConsoleScreenBufferInfo(console, &mut info) }).ok()?;
    let window = info.srWindow;
    let cells = |first: i16, last: i16| u16::try_from(i32::from(last) - i32::from(first) + 1).ok();
    Some(Size::new(
        cells(window.Left, window.Right)?,
        cells(window.Top, window.Bottom)?,
    ))
}

/// Run `write` while `output` takes escape sequences, then put it back.
pub(crate) fn with_escapes<T>(output: &OwnedDevice, write: impl FnOnce() -> T) -> T {
    let saved = Output::read(output).ok();
    if let Some(saved) = &saved {
        let _ = saved.set_up(output, 0);
    }
    let result = write();
    if let Some(saved) = &saved {
        let _ = saved.restore(output);
    }
    result
}

/// The input console, as the reader thread reads it.
///
/// It reads records rather than text: a wait also ends for records without
/// text, such as a key that is released, and reading text would then block.
pub(crate) struct Source {
    input: OwnedDevice,
    text: Text,
}

impl Source {
    pub(crate) fn new(input: OwnedDevice) -> Self {
        Self {
            input,
            text: Text::default(),
        }
    }

    pub(crate) fn wait_and_read(&mut self, wait: Duration) -> Wait {
        let console = self.input.as_raw_handle();
        // Rounded up, so that a wait shorter than a millisecond doesn't spin.
        let wait = wait.as_micros().div_ceil(1000).try_into().unwrap_or(1000);
        // SAFETY: the handle is open during the call.
        match unsafe { WaitForSingleObject(console, wait) } {
            WAIT_OBJECT_0 => {}
            WAIT_TIMEOUT => return Wait::Idle,
            _ => return Wait::Closed,
        }
        let mut records = [INPUT_RECORD::default(); 128];
        let mut read = 0;
        let room = records.len() as u32;
        // SAFETY: the handle is open, and `records` has `room` for what is written.
        let result = unsafe { ReadConsoleInputW(console, records.as_mut_ptr(), room, &mut read) };
        if check(result).is_err() {
            return Wait::Closed;
        }
        let bytes = self.text.of(&records[..read as usize]);
        if bytes.is_empty() {
            Wait::Idle
        } else {
            Wait::Bytes(bytes)
        }
    }
}

/// Turns key records into UTF-8.
#[derive(Default)]
struct Text {
    /// The first half of a character that comes in two records.
    half: Option<u16>,
}

impl Text {
    fn of(&mut self, records: &[INPUT_RECORD]) -> Vec<u8> {
        let mut units: Vec<u16> = self.half.take().into_iter().collect();
        for record in records {
            if u32::from(record.EventType) != KEY_EVENT {
                continue;
            }
            // SAFETY: `EventType` says that the union holds a key event.
            let key = unsafe { record.Event.KeyEvent };
            // SAFETY: both fields of this union are plain numbers of the same memory.
            let unit = unsafe { key.uChar.UnicodeChar };
            // A character typed as Alt and its number comes when Alt is released.
            if unit != 0 && (key.bKeyDown != 0 || key.wVirtualKeyCode == ALT) {
                units.extend(std::iter::repeat_n(unit, key.wRepeatCount.into()));
            }
        }
        if units
            .last()
            .is_some_and(|unit| (0xD800..0xDC00).contains(unit))
        {
            self.half = units.pop();
        }
        String::from_utf16_lossy(&units).into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use std::fs::OpenOptions;
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use std::sync::mpsc;

    use windows_sys::Win32::System::Console::{
        INPUT_RECORD_0, KEY_EVENT_RECORD, KEY_EVENT_RECORD_0, WriteConsoleInputW,
    };
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    use super::*;
    use crate::input::{Input, KeyCode, KeyEvent, KeyModifiers};
    use crate::term::{InputReader, Options, Terminal, output_size};

    fn record(unit: u16, down: bool, key: u16) -> INPUT_RECORD {
        INPUT_RECORD {
            EventType: KEY_EVENT as u16,
            Event: INPUT_RECORD_0 {
                KeyEvent: KEY_EVENT_RECORD {
                    bKeyDown: down.into(),
                    wRepeatCount: 1,
                    wVirtualKeyCode: key,
                    wVirtualScanCode: 0,
                    uChar: KEY_EVENT_RECORD_0 { UnicodeChar: unit },
                    dwControlKeyState: 0,
                },
            },
        }
    }

    fn typed(text: &str) -> Vec<INPUT_RECORD> {
        text.encode_utf16()
            .map(|unit| record(unit, true, 0))
            .collect()
    }

    #[test]
    fn records_become_the_text_that_was_typed() {
        let mut text = Text::default();
        assert_eq!(text.of(&typed("a\x1b[Aé")), "a\x1b[Aé".as_bytes());
        assert!(text.of(&[record(0, true, 0x10)]).is_empty(), "Shift alone");
        assert!(text.of(&[record(97, false, 65)]).is_empty(), "a released");
        assert_eq!(text.of(&[record(0xE9, false, ALT)]), "é".as_bytes());
        assert!(text.of(&[INPUT_RECORD::default()]).is_empty());
        let mut held = record(97, true, 65);
        held.Event.KeyEvent.wRepeatCount = 3;
        assert_eq!(text.of(&[held]), b"aaa");
    }

    #[test]
    fn a_character_split_between_reads_is_kept_whole() {
        let mut text = Text::default();
        let records = typed("x🦀y");
        assert_eq!(text.of(&records[..2]), b"x");
        assert_eq!(text.of(&records[2..]), "🦀y".as_bytes());
    }

    fn open(name: &str) -> OwnedDevice {
        let file = OpenOptions::new().read(true).write(true).open(name);
        file.unwrap().into()
    }

    /// In a process of its own, with a console that has no window.
    #[test]
    fn a_real_console_is_read_and_put_back() {
        const CHILD: &str = "TERMUI_CONSOLE_TEST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let output = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "term::windows::tests::a_real_console_is_read_and_put_back",
                ])
                .env(CHILD, "1")
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            let said = String::from_utf8_lossy(&output.stdout);
            assert!(
                said.contains("1 passed"),
                "the name is of this test: {said}"
            );
            return;
        }

        let (input, output) = (open("CONIN$"), open("CONOUT$"));
        set_code_page(437).unwrap();
        let settings = || (mode(&input).unwrap(), mode(&output).unwrap(), code_page());
        let before = settings();
        let terminal = Terminal::enter_on(
            owned(&input).unwrap(),
            owned(&output).unwrap(),
            Options::default(),
        )
        .unwrap();
        let (raw, drawing, page) = settings();
        assert_eq!(
            raw & (ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT),
            0
        );
        assert_ne!(drawing & ENABLE_VIRTUAL_TERMINAL_PROCESSING, 0);
        assert_ne!(drawing & DISABLE_NEWLINE_AUTO_RETURN, 0);
        assert_eq!(page, UTF_8);
        assert_eq!(output_size(&output), Some(terminal.size()));

        let (send, inputs) = mpsc::channel();
        let sink = move |input| {
            // The console may report its first size as a change.
            if !matches!(input, Input::Resize(_)) {
                let _ = send.send(input);
            }
        };
        let reader =
            InputReader::spawn_on(owned(&input).unwrap(), owned(&output).unwrap(), sink).unwrap();
        let mut keys = vec![record(0, true, 0x10)];
        keys.extend(typed("é\x03\x1b[A"));
        let mut written = 0;
        let (console, count) = (input.as_raw_handle(), keys.len() as u32);
        // SAFETY: the handle is open, and `keys` has `count` records.
        check(unsafe { WriteConsoleInputW(console, keys.as_ptr(), count, &mut written) }).unwrap();
        let key = |code, modifiers| Input::Key(KeyEvent::new(code, modifiers));
        for expected in [
            key(KeyCode::Char('é'), KeyModifiers::NONE),
            key(KeyCode::Char('c'), KeyModifiers::CONTROL),
            key(KeyCode::Up, KeyModifiers::NONE),
        ] {
            assert_eq!(inputs.recv_timeout(Duration::from_secs(5)), Ok(expected));
        }
        drop(reader);
        drop(terminal);
        assert_eq!(settings(), before);

        // For a line or two outside of a program.
        set_mode(&output, before.1 & !ENABLE_VIRTUAL_TERMINAL_PROCESSING).unwrap();
        let plain = settings();
        let (_, printing, page) = with_escapes(&output, settings);
        assert_ne!(printing & ENABLE_VIRTUAL_TERMINAL_PROCESSING, 0);
        assert_eq!(page, UTF_8);
        assert_eq!(settings(), plain);

        // Raw mode that fails halfway, for an input that is not a console.
        let file: OwnedDevice = tempfile::tempfile().unwrap().into();
        let saved = Settings::read(&input, &output).unwrap();
        assert!(saved.enter_raw(&file, &output).is_err());
        assert_eq!(settings(), plain);
    }

    #[test]
    fn a_file_is_not_a_console() {
        let file: OwnedDevice = tempfile::tempfile().unwrap().into();
        assert!(Settings::read(&file, &file).is_err());
        assert_eq!(size(&file), None);
        assert!(!is_terminal(&file));
        assert_eq!(with_escapes(&file, || 7), 7);
    }
}
