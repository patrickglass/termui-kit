//! termui's terminal backend on real Windows consoles: keys, text, paste, mouse,
//! resizes, what is drawn, and the console's settings afterwards.
//!
//! A process has one console, so each test starts this test binary again on a
//! pseudo-console of its own. That run takes the `on_console` branch, and this
//! one types, and reads the screen through an emulator.
#![cfg(windows)]
#![allow(unsafe_code)]

use std::fs::File;
use std::io::{self, Read, Write};
use std::mem;
use std::num::NonZero;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use termui::input::Input;
use termui::layout::{Block, Size};
use termui::render::Inline;
use termui::runtime::{Cx, Event, Model, run_on};
use termui::term::print;
use termui::text::{Color, Line, Span, Style};
use termui::theme::ColorDepth;
use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
use windows_sys::Win32::System::Console::{
    COORD, ClosePseudoConsole, CreatePseudoConsole, GetConsoleMode, GetConsoleOutputCP, HPCON,
    ResizePseudoConsole,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
    GetExitCodeProcess, InitializeProcThreadAttributeList, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
    PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOEXW, TerminateProcess,
    UpdateProcThreadAttribute, WaitForSingleObject,
};

const LIMIT: Duration = Duration::from_secs(10);

/// An argument that marks the run on the pseudo-console. The test harness takes
/// it as the name of one more test, which does not exist.
const ON_CONSOLE: &str = "this-run-is-on-a-console";

fn on_console() -> bool {
    std::env::args().any(|arg| arg == ON_CONSOLE)
}

/// This test binary running one test on a pseudo-console.
struct Console {
    console: HPCON,
    process: OwnedHandle,
    keys: File,
    output: Receiver<Vec<u8>>,
    emulator: vt100::Parser,
}

fn cells(count: i16) -> NonZero<u16> {
    NonZero::new(count.unsigned_abs()).unwrap()
}

fn pipe() -> (OwnedHandle, OwnedHandle) {
    let (mut read, mut write) = (ptr::null_mut(), ptr::null_mut());
    // SAFETY: both pointers outlive the call, and each handle gets one owner.
    unsafe {
        assert_ne!(CreatePipe(&mut read, &mut write, ptr::null(), 0), 0);
        (
            OwnedHandle::from_raw_handle(read),
            OwnedHandle::from_raw_handle(write),
        )
    }
}

impl Console {
    fn run(test: &str, cols: i16, rows: i16) -> Self {
        let (console_in, keys) = pipe();
        let (output, console_out) = pipe();
        let mut console: HPCON = 0;
        let size = COORD { X: cols, Y: rows };
        let program = std::env::current_exe().unwrap();
        let mut command: Vec<u16> = format!(
            "\"{}\" --exact {test} {ON_CONSOLE} --nocapture\0",
            program.display()
        )
        .encode_utf16()
        .collect();
        // SAFETY: every pointer is to a local that outlives the call it is passed
        // to, the attribute list outlives the process's creation, and each handle
        // that a call returns gets one owner.
        let process = unsafe {
            let result = CreatePseudoConsole(
                size,
                console_in.as_raw_handle(),
                console_out.as_raw_handle(),
                0,
                &mut console,
            );
            assert_eq!(result, 0);
            let mut bytes = 0;
            InitializeProcThreadAttributeList(ptr::null_mut(), 1, 0, &mut bytes);
            let mut list = vec![0_usize; bytes.div_ceil(mem::size_of::<usize>())];
            let list = list.as_mut_ptr().cast();
            assert_ne!(InitializeProcThreadAttributeList(list, 1, 0, &mut bytes), 0);
            assert_ne!(
                UpdateProcThreadAttribute(
                    list,
                    0,
                    PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                    console as *const _,
                    mem::size_of::<HPCON>(),
                    ptr::null_mut(),
                    ptr::null(),
                ),
                0
            );
            let mut start = STARTUPINFOEXW::default();
            start.StartupInfo.cb = mem::size_of::<STARTUPINFOEXW>() as u32;
            // Without this the process may write to this one's pipes instead.
            start.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            start.lpAttributeList = list;
            let mut started = PROCESS_INFORMATION::default();
            let created = CreateProcessW(
                ptr::null(),
                command.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                0,
                EXTENDED_STARTUPINFO_PRESENT,
                ptr::null(),
                ptr::null(),
                &raw const start.StartupInfo,
                &mut started,
            );
            assert_ne!(created, 0, "{}", io::Error::last_os_error());
            DeleteProcThreadAttributeList(list);
            drop(OwnedHandle::from_raw_handle(started.hThread));
            OwnedHandle::from_raw_handle(started.hProcess)
        };
        let (send, receive) = mpsc::channel();
        thread::spawn(move || {
            let mut output = File::from(output);
            let mut buffer = [0; 4096];
            while let Ok(read @ 1..) = output.read(&mut buffer) {
                if send.send(buffer[..read].to_vec()).is_err() {
                    break;
                }
            }
        });
        Self {
            console,
            process,
            keys: File::from(keys),
            output: receive,
            emulator: vt100::Parser::new(cells(rows), cells(cols), 100),
        }
    }

    fn send(&mut self, keys: &str) {
        self.keys.write_all(keys.as_bytes()).unwrap();
    }

    fn resize(&mut self, cols: i16, rows: i16) {
        self.emulator
            .screen_mut()
            .set_size(cells(rows), cells(cols));
        // SAFETY: the pseudo-console is open until this value is dropped.
        let result = unsafe { ResizePseudoConsole(self.console, COORD { X: cols, Y: rows }) };
        assert_eq!(result, 0);
    }

    /// Read the screen until it shows `text`.
    fn wait_for(&mut self, text: &str) {
        let end = Instant::now() + LIMIT;
        while !self.emulator.screen().contents().contains(text) {
            let left = end.saturating_duration_since(Instant::now());
            let Ok(bytes) = self.output.recv_timeout(left) else {
                panic!(
                    "waited for {text:?}:\n{}",
                    self.emulator.screen().contents()
                );
            };
            self.emulator.process(&bytes);
        }
    }

    /// Wait for the run to end, and check that its own assertions passed.
    fn finish(mut self) {
        self.wait_for("test result: ok");
        let mut code = 1;
        // SAFETY: the process handle is open, and `code` outlives the call.
        unsafe {
            let wait = WaitForSingleObject(self.process.as_raw_handle(), 10_000);
            assert_eq!(wait, WAIT_OBJECT_0);
            GetExitCodeProcess(self.process.as_raw_handle(), &mut code);
        }
        assert_eq!(code, 0);
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        // SAFETY: both handles are open, and the pseudo-console is closed once.
        // Ending a process that has ended does nothing.
        unsafe {
            TerminateProcess(self.process.as_raw_handle(), 1);
            ClosePseudoConsole(self.console);
        }
    }
}

/// The settings of this process's console that termui changes.
fn settings() -> (u32, u32, u32) {
    let (mut input, mut output) = (0, 0);
    // SAFETY: the standard handles are open, and both numbers outlive the calls.
    unsafe {
        assert_ne!(
            GetConsoleMode(io::stdin().as_raw_handle(), &mut input),
            0,
            "standard input is not a console"
        );
        assert_ne!(GetConsoleMode(io::stderr().as_raw_handle(), &mut output), 0);
        (input, output, GetConsoleOutputCP())
    }
}

/// Shows its size and the last input, and quits on `q`.
struct Echo {
    last: String,
}

impl Model for Echo {
    type Msg = ();
    type Effect = std::convert::Infallible;

    fn update(&mut self, event: Event<()>, cx: &mut Cx<Self::Effect>) {
        let Event::Input(input) = event else { return };
        self.last = match input {
            Input::Key(key) => {
                if key.code == termui::input::KeyCode::Char('q') {
                    cx.quit();
                }
                format!("{:?} {:?}", key.code, key.modifiers)
            }
            Input::Paste(text) => format!("paste {text:?}"),
            Input::Mouse(mouse) => format!("{:?} {},{}", mouse.kind, mouse.column, mouse.row),
            _ => return,
        };
    }

    fn view(&self, size: Size) -> Block {
        Block::from_lines(
            size.width,
            [
                Line::raw(format!("│ é😀 {}x{}", size.width, size.height)),
                Line::raw(format!("<{}>", self.last)),
            ],
        )
    }

    fn mouse(&self) -> bool {
        true
    }
}

/// Everything a person does reaches the model, and the console is then as it was.
#[test]
fn a_program_reads_a_console_and_restores_it() {
    if on_console() {
        let before = settings();
        let renderer = Inline::new(ColorDepth::TrueColor);
        let echo = Echo { last: "-".into() };
        run_on(io::stdin(), io::stderr(), echo, renderer, &mut ()).unwrap();
        assert_eq!(settings(), before);
        return;
    }
    let mut console = Console::run("a_program_reads_a_console_and_restores_it", 80, 24);
    console.wait_for("│ é😀 80x24");
    for (keys, shown) in [
        ("a", "<Char('a') KeyModifiers(0)>"),
        ("é", "<Char('é')"),
        ("😀", "<Char('😀')"),
        ("\r", "<Enter"),
        ("\t", "<Tab"),
        ("\x7f", "<Backspace"),
        ("\x1b[A", "<Up"),
        ("\x1b[15~", "<F(5)"),
        ("\x1b", "<Esc"),
        (
            "\x1b[200~two é😀 words\x1b[201~",
            "<paste \"two é😀 words\">",
        ),
        ("\x1b[<0;5;6M", "<Down(Left) 4,5>"),
    ] {
        console.send(keys);
        console.wait_for(shown);
    }
    console.resize(100, 30);
    console.wait_for("100x30");
    console.send("q");
    console.finish();
}

/// Ctrl+C and the modified keys are keys, not signals or text.
#[test]
fn modified_keys_are_told_apart() {
    if on_console() {
        let renderer = Inline::new(ColorDepth::NoColor);
        let echo = Echo { last: "-".into() };
        run_on(io::stdin(), io::stderr(), echo, renderer, &mut ()).unwrap();
        return;
    }
    use termui::input::{KeyCode, KeyModifiers};
    let mut console = Console::run("modified_keys_are_told_apart", 80, 24);
    console.wait_for("80x24");
    for (keys, code, modifiers) in [
        ("\x03", KeyCode::Char('c'), KeyModifiers::CONTROL),
        ("\x1b[1;5C", KeyCode::Right, KeyModifiers::CONTROL),
        ("\x1bx", KeyCode::Char('x'), KeyModifiers::ALT),
        ("\x1b[13;2u", KeyCode::Enter, KeyModifiers::SHIFT),
        ("\0", KeyCode::Char(' '), KeyModifiers::CONTROL),
    ] {
        console.send(keys);
        console.wait_for(&format!("<{code:?} {modifiers:?}>"));
    }
    console.send("q");
    console.finish();
}

/// A command that only reports is styled on a console and leaves it as it was.
#[test]
fn printing_on_a_console_keeps_its_text_and_settings() {
    if on_console() {
        let before = settings();
        print(io::stderr(), ColorDepth::TrueColor, |width| {
            let red = Style::new().fg(Color::Rgb(200, 0, 0));
            vec![Line::from(vec![Span::styled(
                format!("│ é😀 width {width}"),
                red,
            )])]
        })
        .unwrap();
        assert_eq!(settings(), before);
        return;
    }
    let mut console = Console::run("printing_on_a_console_keeps_its_text_and_settings", 70, 24);
    console.wait_for("│ é😀 width 70");
    console.finish();
}

/// A panic while the terminal is entered leaves the console as it was.
#[test]
fn a_panic_restores_the_console() {
    if on_console() {
        let before = settings();
        let caught = std::panic::catch_unwind(|| {
            let _terminal = termui::term::Terminal::enter().unwrap();
            assert_ne!(settings(), before);
            panic!("on purpose");
        });
        assert!(caught.is_err());
        assert_eq!(settings(), before);
        return;
    }
    Console::run("a_panic_restores_the_console", 80, 24).finish();
}
