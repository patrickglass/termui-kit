//! Windows pseudo-consoles for tests, and what a test asks of its own console.
//!
//! A process has one console, so a test starts this test binary again on a
//! pseudo-console of its own. That run takes the [`on_console`] branch, and the
//! first one types and reads the screen through an emulator.
//!
//! This is the only `unsafe` code outside the library's own, under the same rules:
//! see `src/term/windows_console.rs`. Everything a test can call here is safe.
#![expect(
    unsafe_code,
    reason = "the standard library has no pseudo-consoles or console records"
)]

use std::fs::File;
use std::io::{self, Read, Write};
use std::mem;
use std::num::NonZero;
use std::os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};
use std::ptr;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
use windows_sys::Win32::System::Console::{
    COORD, ClosePseudoConsole, CreatePseudoConsole, FOCUS_EVENT, FOCUS_EVENT_RECORD,
    GetConsoleMode, GetConsoleOutputCP, HPCON, INPUT_RECORD, INPUT_RECORD_0, KEY_EVENT,
    KEY_EVENT_RECORD, KEY_EVENT_RECORD_0, LEFT_CTRL_PRESSED, MENU_EVENT, MENU_EVENT_RECORD,
    MOUSE_EVENT, MOUSE_EVENT_RECORD, ResizePseudoConsole, SetConsoleOutputCP,
    WINDOW_BUFFER_SIZE_EVENT, WINDOW_BUFFER_SIZE_RECORD, WriteConsoleInputW,
};
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess,
    GetExitCodeProcess, GetProcessHandleCount, InitializeProcThreadAttributeList,
    PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOEXW,
    TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
};

/// How long anything here may take before the test fails.
pub(crate) const LIMIT: Duration = Duration::from_secs(10);

/// An argument that marks the run on the pseudo-console. The test harness takes
/// it as the name of one more test, which does not exist.
const ON_CONSOLE: &str = "this-run-is-on-a-console";

/// Whether this is the run on the pseudo-console.
pub(crate) fn on_console() -> bool {
    std::env::args().any(|arg| arg == ON_CONSOLE)
}

#[track_caller]
fn check(result: i32) {
    assert_ne!(result, 0, "{}", io::Error::last_os_error());
}

/// A pseudo-console, closed when dropped.
struct Pseudo(HPCON);

impl Pseudo {
    /// One that reads `input` and writes `output`, which it copies.
    fn new(size: COORD, input: &impl AsHandle, output: &impl AsHandle) -> Self {
        let mut console = 0;
        // SAFETY: both handles are open while borrowed, and `console` is a local
        // that is written during the call.
        let result = unsafe {
            CreatePseudoConsole(
                size,
                input.as_handle().as_raw_handle(),
                output.as_handle().as_raw_handle(),
                0,
                &raw mut console,
            )
        };
        assert_eq!(result, 0, "no pseudo-console");
        Self(console)
    }

    fn resize(&self, size: COORD) {
        // SAFETY: the pseudo-console is open until this value is dropped.
        let result = unsafe { ResizePseudoConsole(self.0, size) };
        assert_eq!(result, 0, "no resize");
    }
}

impl Drop for Pseudo {
    fn drop(&mut self) {
        // SAFETY: it was opened by `new`, and is closed only here.
        unsafe { ClosePseudoConsole(self.0) };
    }
}

/// A process's attribute list that names its pseudo-console. The list has the
/// address of nothing: Windows takes the pseudo-console's value itself.
struct Attributes {
    /// Words rather than bytes, so that it is aligned for what Windows puts in it.
    list: Vec<usize>,
}

impl Attributes {
    fn new(console: &Pseudo) -> Self {
        let mut bytes = 0;
        // SAFETY: a null list asks only for the size, written to a local.
        unsafe { InitializeProcThreadAttributeList(ptr::null_mut(), 1, 0, &raw mut bytes) };
        let mut list = vec![0; bytes.div_ceil(mem::size_of::<usize>())];
        // SAFETY: the list has at least the bytes Windows asked for.
        check(unsafe {
            InitializeProcThreadAttributeList(list.as_mut_ptr().cast(), 1, 0, &raw mut bytes)
        });
        // Made only now, so that only a list that was set up is deleted.
        let mut attributes = Self { list };
        // SAFETY: the list was set up for one attribute, and this is the first. The
        // pseudo-console's value goes where others have an address, as documented.
        check(unsafe {
            UpdateProcThreadAttribute(
                attributes.list.as_mut_ptr().cast(),
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                console.0 as *const _,
                mem::size_of::<HPCON>(),
                ptr::null_mut(),
                ptr::null(),
            )
        });
        attributes
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: `new` set the list up, and it is deleted only here.
        unsafe { DeleteProcThreadAttributeList(self.list.as_mut_ptr().cast()) };
    }
}

/// Start `command` on `console`.
fn start(command: &str, console: &Pseudo) -> OwnedHandle {
    let mut command: Vec<u16> = command.encode_utf16().chain([0]).collect();
    let mut attributes = Attributes::new(console);
    let mut start = STARTUPINFOEXW::default();
    start.StartupInfo.cb = mem::size_of::<STARTUPINFOEXW>() as u32;
    // Without this the process may write to this one's pipes instead.
    start.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    start.lpAttributeList = attributes.list.as_mut_ptr().cast();
    let mut started = PROCESS_INFORMATION::default();
    // SAFETY: the command ends with zero and may be written to. `start` has its own
    // size, and with the attribute list outlives the call. `started` is a local. Null
    // means the default everywhere it is passed.
    check(unsafe {
        CreateProcessW(
            ptr::null(),
            command.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            EXTENDED_STARTUPINFO_PRESENT,
            ptr::null(),
            ptr::null(),
            (&raw const start).cast(),
            &raw mut started,
        )
    });
    // SAFETY: the call succeeded, so the handle is open, and this is its only owner.
    drop(unsafe { OwnedHandle::from_raw_handle(started.hThread) });
    // SAFETY: as above.
    unsafe { OwnedHandle::from_raw_handle(started.hProcess) }
}

/// This test binary running one test on a pseudo-console.
pub(crate) struct Console {
    console: Option<Pseudo>,
    process: OwnedHandle,
    keys: io::PipeWriter,
    output: Receiver<Vec<u8>>,
    emulator: vt100::Parser,
}

fn cells(count: i16) -> NonZero<u16> {
    NonZero::new(count.unsigned_abs()).unwrap()
}

impl Console {
    /// Run `test` on a console with this many columns and rows.
    pub(crate) fn run(test: &str, columns: i16, rows: i16) -> Self {
        let (input, keys) = io::pipe().unwrap();
        let (mut screen, output) = io::pipe().unwrap();
        let size = COORD {
            X: columns,
            Y: rows,
        };
        let console = Pseudo::new(size, &input, &output);
        let program = std::env::current_exe().unwrap();
        let process = start(
            &format!(
                "\"{}\" --exact {test} {ON_CONSOLE} --nocapture",
                program.display()
            ),
            &console,
        );
        let (send, receive) = mpsc::channel();
        thread::spawn(move || {
            let mut buffer = [0; 4096];
            while let Ok(read @ 1..) = screen.read(&mut buffer) {
                // Read on without a receiver: closing may wait for that.
                let _ = send.send(buffer[..read].to_vec());
            }
        });
        Self {
            console: Some(console),
            process,
            keys,
            output: receive,
            emulator: vt100::Parser::new(cells(rows), cells(columns), 100),
        }
    }

    /// Send the bytes a terminal would for some keys.
    pub(crate) fn send(&mut self, keys: &str) {
        self.keys.write_all(keys.as_bytes()).unwrap();
    }

    pub(crate) fn resize(&mut self, columns: i16, rows: i16) {
        self.emulator
            .screen_mut()
            .set_size(cells(rows), cells(columns));
        let console = self.console.as_ref().expect("the console is open");
        console.resize(COORD {
            X: columns,
            Y: rows,
        });
    }

    /// Read the screen until it shows `text`.
    #[track_caller]
    pub(crate) fn wait_for(&mut self, text: &str) {
        let end = Instant::now() + LIMIT;
        while !self.emulator.screen().contents().contains(text) {
            let left = end.saturating_duration_since(Instant::now());
            let Ok(bytes) = self.output.recv_timeout(left) else {
                let shown = self.emulator.screen().contents();
                panic!("waited for {text:?}:\n{shown}");
            };
            self.emulator.process(&bytes);
        }
    }

    /// Whether the run ends within [`LIMIT`].
    fn ends(&self) -> bool {
        // SAFETY: the process's handle is open, and no pointer is passed.
        let wait =
            unsafe { WaitForSingleObject(self.process.as_raw_handle(), LIMIT.as_millis() as u32) };
        wait == WAIT_OBJECT_0
    }

    /// Wait for the run to end, and check that its own assertions passed.
    #[track_caller]
    pub(crate) fn finish(mut self) {
        self.wait_for("test result: ");
        assert!(self.ends(), "the run did not end");
        let mut code = 1;
        // SAFETY: the process's handle is open, and `code` is a local that is
        // written during the call.
        check(unsafe { GetExitCodeProcess(self.process.as_raw_handle(), &raw mut code) });
        let shown = self.emulator.screen().contents();
        assert_eq!(code, 0, "the run on the console failed:\n{shown}");
    }

    /// Close the console, as closing its window does. Whether the run then ends.
    pub(crate) fn close(mut self) -> bool {
        self.console = None;
        self.ends()
    }
}

impl Drop for Console {
    /// End the run, so that a failed test leaves nothing behind.
    fn drop(&mut self) {
        // SAFETY: the process's handle is open. One that has ended is left alone.
        unsafe { TerminateProcess(self.process.as_raw_handle(), 1) };
    }
}

// What follows is for the run on the console.

/// The console's settings that termui changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Settings {
    pub(crate) input: u32,
    pub(crate) output: u32,
    pub(crate) code_page: u32,
}

fn mode(console: BorrowedHandle<'_>) -> u32 {
    let mut mode = 0;
    // SAFETY: the handle is open while borrowed, and `mode` is a local that is
    // written during the call.
    check(unsafe { GetConsoleMode(console.as_raw_handle(), &raw mut mode) });
    mode
}

pub(crate) fn settings() -> Settings {
    Settings {
        input: mode(io::stdin().as_handle()),
        output: mode(io::stderr().as_handle()),
        // SAFETY: nothing is passed.
        code_page: unsafe { GetConsoleOutputCP() },
    }
}

pub(crate) fn set_code_page(page: u32) {
    // SAFETY: only a number is passed.
    check(unsafe { SetConsoleOutputCP(page) });
}

/// The input console, opened for reading, writing, or both.
pub(crate) fn input(read: bool, write: bool) -> File {
    let mut options = File::options();
    options.read(read).write(write).open("CONIN$").unwrap()
}

/// How many handles this process has open.
pub(crate) fn open_handles() -> u32 {
    let mut count = 0;
    // SAFETY: nothing is passed, and what it returns needs no closing.
    let process = unsafe { GetCurrentProcess() };
    // SAFETY: that handle is always open, and `count` is a local that is written
    // during the call.
    check(unsafe { GetProcessHandleCount(process, &raw mut count) });
    count
}

/// A record that a console's input can have.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Record {
    /// A key pressed that types a UTF-16 unit, this many times.
    Press(u16, u16),
    /// The same key released.
    Release(u16),
    /// Ctrl pressed: a key that types nothing.
    Ctrl,
    /// These have every bit set that a key could be mistaken for.
    Mouse,
    Resize,
    Menu,
    Focus,
}

impl Record {
    fn raw(self) -> INPUT_RECORD {
        let key = |pressed: bool, repeat, code, unit, state| {
            let event = KEY_EVENT_RECORD {
                bKeyDown: pressed.into(),
                wRepeatCount: repeat,
                wVirtualKeyCode: code,
                wVirtualScanCode: 0,
                uChar: KEY_EVENT_RECORD_0 { UnicodeChar: unit },
                dwControlKeyState: state,
            };
            (KEY_EVENT, INPUT_RECORD_0 { KeyEvent: event })
        };
        let all = COORD { X: -1, Y: -1 };
        let (kind, event) = match self {
            Self::Press(unit, repeat) => key(true, repeat, 0, unit, 0),
            Self::Release(unit) => key(false, 1, 0, unit, 0),
            Self::Ctrl => key(true, 1, 0x11, 0, LEFT_CTRL_PRESSED),
            Self::Mouse => {
                let event = MOUSE_EVENT_RECORD {
                    dwMousePosition: all,
                    dwButtonState: u32::MAX,
                    dwControlKeyState: u32::MAX,
                    dwEventFlags: u32::MAX,
                };
                (MOUSE_EVENT, INPUT_RECORD_0 { MouseEvent: event })
            }
            Self::Resize => {
                let event = WINDOW_BUFFER_SIZE_RECORD { dwSize: all };
                let event = INPUT_RECORD_0 {
                    WindowBufferSizeEvent: event,
                };
                (WINDOW_BUFFER_SIZE_EVENT, event)
            }
            Self::Menu => {
                let event = MENU_EVENT_RECORD {
                    dwCommandId: u32::MAX,
                };
                (MENU_EVENT, INPUT_RECORD_0 { MenuEvent: event })
            }
            Self::Focus => {
                let event = FOCUS_EVENT_RECORD { bSetFocus: 1 };
                (FOCUS_EVENT, INPUT_RECORD_0 { FocusEvent: event })
            }
        };
        INPUT_RECORD {
            EventType: kind as u16,
            Event: event,
        }
    }
}

/// Put `records` in the console's input at once, just as they are.
pub(crate) fn put(records: &[Record]) {
    let records: Vec<INPUT_RECORD> = records.iter().map(|record| record.raw()).collect();
    let mut written = 0;
    // SAFETY: standard input is open. The records and their number are the vector's,
    // which is only read, and `written` is a local that is written during the call.
    check(unsafe {
        WriteConsoleInputW(
            io::stdin().as_raw_handle(),
            records.as_ptr(),
            records.len() as u32,
            &raw mut written,
        )
    });
    assert_eq!(written as usize, records.len());
}
