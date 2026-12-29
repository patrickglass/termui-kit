//! The calls into Windows, and the only `unsafe` code in termui.
//!
//! The standard library cannot set a console's modes, read its size, or wait for
//! its input with a timeout, so these functions call Windows for that. They are safe
//! to call with any handle: one that is not a console gives an error.
//!
//! What to check in here, and in a change to it:
//!
//! - A handle comes in as a [`BorrowedHandle`], so it is open during the call.
//! - A pointer is to a local variable, and Windows does not keep it after the call.
//! - A buffer's length is passed with it, from the buffer itself.
//! - A union is read only as the member that its record's type names.
//! - Only numbers and [`Key`]s go out: no handle, pointer, or Windows type.
//!
//! Each `unsafe` block does one thing and says why it is sound; Clippy checks both.
//! What the numbers mean is decided in [`super::sys`], which has no `unsafe`.
#![expect(
    unsafe_code,
    reason = "the standard library has no console modes, sizes, or timed reads"
)]

use std::io;
use std::os::windows::io::{AsRawHandle, BorrowedHandle};
use std::time::Duration;

use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::Console::{
    CONSOLE_SCREEN_BUFFER_INFO, GetConsoleMode, GetConsoleOutputCP, GetConsoleScreenBufferInfo,
    INPUT_RECORD, KEY_EVENT, LEFT_CTRL_PRESSED, RIGHT_CTRL_PRESSED, ReadConsoleInputW,
    SetConsoleMode, SetConsoleOutputCP,
};
use windows_sys::Win32::System::Threading::{INFINITE, WaitForSingleObject};

/// The most records one [`read_keys`] takes.
const BATCH: usize = 128;

/// A key pressed or released.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Key {
    pub(super) pressed: bool,
    /// How many times it was pressed, for a key held down.
    pub(super) repeat: u16,
    /// Which key: a virtual key code.
    pub(super) code: u16,
    /// The UTF-16 unit it types, or zero.
    pub(super) unit: u16,
    pub(super) ctrl: bool,
}

/// The last error, when a console function returned zero to say it failed.
fn check(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// The modes of an input or output console.
pub(super) fn mode(console: BorrowedHandle<'_>) -> io::Result<u32> {
    let mut mode = 0;
    // SAFETY: the handle is open while borrowed. `mode` is a local that Windows
    // writes one number to during the call.
    check(unsafe { GetConsoleMode(console.as_raw_handle(), &raw mut mode) })?;
    Ok(mode)
}

pub(super) fn set_mode(console: BorrowedHandle<'_>, mode: u32) -> io::Result<()> {
    // SAFETY: the handle is open while borrowed, and no pointer is passed.
    check(unsafe { SetConsoleMode(console.as_raw_handle(), mode) })
}

/// The code page in which this process's console reads the bytes written to it.
pub(super) fn code_page() -> io::Result<u32> {
    // SAFETY: nothing is passed.
    let page = unsafe { GetConsoleOutputCP() };
    if page == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(page)
    }
}

pub(super) fn set_code_page(page: u32) -> io::Result<()> {
    // SAFETY: only a number is passed. Windows refuses one that is no code page.
    check(unsafe { SetConsoleOutputCP(page) })
}

/// The first and last column, and the first and last row, of the window onto an
/// output console.
pub(super) fn window(console: BorrowedHandle<'_>) -> io::Result<([i16; 2], [i16; 2])> {
    let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
    // SAFETY: the handle is open while borrowed. `info` is a local of the type that
    // Windows fills in during the call.
    check(unsafe { GetConsoleScreenBufferInfo(console.as_raw_handle(), &raw mut info) })?;
    let window = info.srWindow;
    Ok(([window.Left, window.Right], [window.Top, window.Bottom]))
}

/// Wait up to `limit` for an input console to have records. False when it has none.
pub(super) fn wait(console: BorrowedHandle<'_>, limit: Duration) -> io::Result<bool> {
    // SAFETY: the handle is open while borrowed, and no pointer is passed.
    match unsafe { WaitForSingleObject(console.as_raw_handle(), millis(limit)) } {
        WAIT_OBJECT_0 => Ok(true),
        WAIT_TIMEOUT => Ok(false),
        _ => Err(io::Error::last_os_error()),
    }
}

/// `limit` in milliseconds, rounded up so that a short wait does not become none,
/// and never the number that means to wait forever.
fn millis(limit: Duration) -> u32 {
    u32::try_from(limit.as_nanos().div_ceil(1_000_000))
        .unwrap_or(INFINITE)
        .min(INFINITE - 1)
}

/// Take up to [`BATCH`] records from an input console, and add the keys in them to
/// `keys`. It waits when there are no records, so call [`wait`] first.
pub(super) fn read_keys(console: BorrowedHandle<'_>, keys: &mut Vec<Key>) -> io::Result<()> {
    let mut records = [INPUT_RECORD::default(); BATCH];
    let mut read = 0;
    // SAFETY: the handle is open while borrowed. `records` and `read` are locals.
    // Windows writes to them during the call, and at most as many records as the
    // length it is given, which is the array's own.
    let result = unsafe {
        ReadConsoleInputW(
            console.as_raw_handle(),
            records.as_mut_ptr(),
            records.len() as u32,
            &raw mut read,
        )
    };
    check(result)?;
    // Every record started as zeros, so even a wrong count could not show one that
    // was never written.
    keys.extend(records.iter().take(read as usize).filter_map(key));
    Ok(())
}

/// The key in `record`, when it is about a key.
fn key(record: &INPUT_RECORD) -> Option<Key> {
    if u32::from(record.EventType) != KEY_EVENT {
        return None;
    }
    // SAFETY: the type says that the event is a key's. Its fields are numbers, for
    // which any bits are a value.
    let event = unsafe { record.Event.KeyEvent };
    // SAFETY: the function that reads UTF-16 gave the record. The other member is
    // a number in the same bytes, so any bits are a value here too.
    let unit = unsafe { event.uChar.UnicodeChar };
    Some(Key {
        pressed: event.bKeyDown != 0,
        repeat: event.wRepeatCount,
        code: event.wVirtualKeyCode,
        unit,
        ctrl: event.dwControlKeyState & (LEFT_CTRL_PRESSED | RIGHT_CTRL_PRESSED) != 0,
    })
}

/// What needs no console. `tests/console.rs` runs the calls on real ones.
#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::os::windows::io::AsHandle;

    use windows_sys::Win32::System::Console::{
        COORD, FOCUS_EVENT, FOCUS_EVENT_RECORD, INPUT_RECORD_0, KEY_EVENT_RECORD,
        KEY_EVENT_RECORD_0, MENU_EVENT, MENU_EVENT_RECORD, MOUSE_EVENT, MOUSE_EVENT_RECORD,
        SHIFT_PRESSED, WINDOW_BUFFER_SIZE_EVENT, WINDOW_BUFFER_SIZE_RECORD,
    };

    use super::*;

    fn record(event: KEY_EVENT_RECORD) -> INPUT_RECORD {
        INPUT_RECORD {
            EventType: KEY_EVENT as u16,
            Event: INPUT_RECORD_0 { KeyEvent: event },
        }
    }

    #[test]
    fn a_key_record_gives_each_of_its_fields() {
        let event = KEY_EVENT_RECORD {
            bKeyDown: 1,
            wRepeatCount: 3,
            wVirtualKeyCode: 0x41,
            wVirtualScanCode: 0x1e,
            uChar: KEY_EVENT_RECORD_0 { UnicodeChar: 0xe9 },
            dwControlKeyState: SHIFT_PRESSED,
        };
        let expected = Key {
            pressed: true,
            repeat: 3,
            code: 0x41,
            unit: 0xe9,
            ctrl: false,
        };
        assert_eq!(key(&record(event)), Some(expected));
        for state in [LEFT_CTRL_PRESSED, RIGHT_CTRL_PRESSED | SHIFT_PRESSED] {
            let event = KEY_EVENT_RECORD {
                bKeyDown: 0,
                dwControlKeyState: state,
                ..event
            };
            let released = Key {
                pressed: false,
                ctrl: true,
                ..expected
            };
            assert_eq!(key(&record(event)), Some(released));
        }
    }

    /// The bytes of the other events are never read as a key.
    #[test]
    fn other_records_and_unknown_types_are_no_keys() {
        let all = COORD { X: -1, Y: -1 };
        let mouse = MOUSE_EVENT_RECORD {
            dwMousePosition: all,
            dwButtonState: u32::MAX,
            dwControlKeyState: u32::MAX,
            dwEventFlags: u32::MAX,
        };
        let others = [
            (MOUSE_EVENT, INPUT_RECORD_0 { MouseEvent: mouse }),
            (
                WINDOW_BUFFER_SIZE_EVENT,
                INPUT_RECORD_0 {
                    WindowBufferSizeEvent: WINDOW_BUFFER_SIZE_RECORD { dwSize: all },
                },
            ),
            (
                MENU_EVENT,
                INPUT_RECORD_0 {
                    MenuEvent: MENU_EVENT_RECORD {
                        dwCommandId: u32::MAX,
                    },
                },
            ),
            (
                FOCUS_EVENT,
                INPUT_RECORD_0 {
                    FocusEvent: FOCUS_EVENT_RECORD { bSetFocus: 1 },
                },
            ),
        ];
        for (kind, event) in others {
            let record = INPUT_RECORD {
                EventType: kind as u16,
                Event: event,
            };
            assert_eq!(key(&record), None, "type {kind}");
        }
        for kind in (0..=u16::MAX).filter(|kind| u32::from(*kind) != KEY_EVENT) {
            let record = INPUT_RECORD {
                EventType: kind,
                Event: INPUT_RECORD_0 { MouseEvent: mouse },
            };
            assert_eq!(key(&record), None, "type {kind}");
        }
    }

    #[test]
    fn waits_round_up_and_never_mean_forever() {
        assert_eq!(millis(Duration::ZERO), 0);
        assert_eq!(millis(Duration::from_nanos(1)), 1);
        assert_eq!(millis(Duration::from_millis(50)), 50);
        assert_eq!(millis(Duration::from_micros(50_001)), 51);
        let limit = u64::from(INFINITE);
        for long in [limit - 1, limit, limit + 1, u64::MAX] {
            assert_eq!(millis(Duration::from_millis(long)), INFINITE - 1);
        }
        assert_eq!(millis(Duration::MAX), INFINITE - 1);
    }

    /// Every function that takes a handle refuses a file and both ends of a pipe,
    /// and adds nothing to the keys.
    #[test]
    fn a_handle_that_is_not_a_console_is_an_error() {
        let file = tempfile::tempfile().unwrap();
        let (read, write) = io::pipe().unwrap();
        let null = File::open("NUL").unwrap();
        for handle in [
            file.as_handle(),
            read.as_handle(),
            write.as_handle(),
            null.as_handle(),
        ] {
            assert!(mode(handle).is_err());
            assert!(set_mode(handle, 0).is_err());
            assert!(window(handle).is_err());
            let mut keys = Vec::new();
            assert!(read_keys(handle, &mut keys).is_err());
            assert_eq!(keys, []);
        }
    }

    #[test]
    fn a_number_that_is_no_code_page_is_an_error() {
        assert!(set_code_page(u32::MAX).is_err());
    }
}
