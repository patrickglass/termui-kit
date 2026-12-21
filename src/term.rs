//! The real terminal: the only module of termui that touches it.
//!
//! [`Terminal`] is a guard over two terminal file descriptors: the input it
//! reads keys from and the output it draws on. Standard input and output by
//! default; any pseudo-terminal in tests. While it lives the input is in raw
//! mode, and the output has bracketed paste, the keyboard protocol that
//! reports Shift+Enter (terminals without it ignore the request), and the
//! cursor hidden. Dropping it puts back the input's exact previous settings
//! and turns the output's modes off. A panic hook installed by the guard
//! restores the terminal before the previous hook prints the message, so a
//! panic never leaves the terminal raw. There is no alternate screen and no
//! mouse capture unless [`Options::mouse`] asks for it.
//!
//! Everything goes through those descriptors. Nothing here opens `/dev/tty`
//! (the process's controlling terminal), which need not be the terminal on
//! those descriptors.
//!
//! The backend is Unix (macOS and Linux), through rustix, so this module needs
//! no `unsafe`. Environment detection is in `env`, decoding input bytes in
//! `decode`, and the reader thread in `input`.

#[cfg(not(unix))]
compile_error!("termui's terminal backend supports macOS and Linux only");

mod decode;
mod env;
mod input;

use std::fmt;
use std::io::{self, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::panic::PanicHookInfo;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};

use rustix::termios::{OptionalActions, Termios, tcgetattr, tcsetattr};

use crate::layout::{Lines, Size};
use crate::render::write_lines;
use crate::text::Line;
use crate::theme::ColorDepth;

pub use env::{colors_from_env, detect_colors};
pub use input::InputReader;

/// The size used when the terminal cannot report a usable one.
pub const FALLBACK_SIZE: Size = Size::new(80, 24);

/// What the guard turns on besides raw mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Options {
    /// Report mouse clicks, drags, and wheel ticks. Off by default so the
    /// terminal's own scrollback and text selection keep working.
    pub mouse: bool,
}

/// The escape sequences the guard writes (xterm's). The
/// terminal tests look for these exact bytes.
mod codes {
    pub(super) const BRACKETED_PASTE_ON: &str = "\x1b[?2004h";
    pub(super) const BRACKETED_PASTE_OFF: &str = "\x1b[?2004l";
    pub(super) const HIDE_CURSOR: &str = "\x1b[?25l";
    pub(super) const SHOW_CURSOR: &str = "\x1b[?25h";
    /// Clicks, drags, all motion, then rxvt's and SGR's report formats.
    pub(super) const MOUSE_ON: &str = "\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1015h\x1b[?1006h";
    pub(super) const MOUSE_OFF: &str = "\x1b[?1006l\x1b[?1015l\x1b[?1003l\x1b[?1002l\x1b[?1000l";
    /// Push the kitty keyboard protocol's "disambiguate escape codes" flag.
    pub(super) const KEYBOARD_PUSH: &str = "\x1b[>1u";
    /// Pop the flags pushed above.
    pub(super) const KEYBOARD_POP: &str = "\x1b[<1u";
    /// Default colors and no attributes.
    pub(super) const RESET_STYLE: &str = "\x1b[0m";
}

/// The terminal in raw mode, restored when dropped.
///
/// A process has at most one: the terminal UI owns its terminal, and the
/// panic hook restores whichever terminal is entered. Entering another while
/// one is alive is an error.
pub struct Terminal {
    restore: Arc<Restore>,
    /// Puts the previous panic hook back when the terminal is dropped.
    hook: Option<PanicHookGuard>,
}

/// The entered terminal's restoration, while its guard is alive. The panic
/// hook restores it from here and holds nothing itself; the guard releases the
/// slot only when it is dropped, after restoring the terminal and removing its
/// hook.
static ACTIVE: Mutex<Option<Arc<Restore>>> = Mutex::new(None);

fn active() -> MutexGuard<'static, Option<Arc<Restore>>> {
    ACTIVE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Restore the entered terminal, from the panic hook. The terminal stays
/// entered: its guard may outlive a caught panic, and still owns it. While
/// another thread holds the slot it is entering a terminal, which its guard
/// restores later, or dropping one, which it restores itself; the hook leaves
/// those alone.
fn restore_active() {
    let slot = match ACTIVE.try_lock() {
        Ok(slot) => Some(slot),
        Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    };
    if let Some(restore) = slot.as_deref().and_then(Option::as_ref) {
        restore.run();
    }
}

impl fmt::Debug for Terminal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Terminal")
            .field("options", &self.restore.options)
            .finish_non_exhaustive()
    }
}

/// An error from entering a terminal, naming the step that failed.
fn failed(step: &str, error: impl Into<io::Error>) -> io::Error {
    let error = error.into();
    io::Error::new(error.kind(), format!("could not {step}: {error}"))
}

impl Terminal {
    /// Enter raw mode on standard input and output, with default options.
    pub fn enter() -> io::Result<Self> {
        Self::enter_with(Options::default())
    }

    /// Enter raw mode on standard input and output with `options`.
    pub fn enter_with(options: Options) -> io::Result<Self> {
        Self::enter_on(
            io::stdin().as_fd().try_clone_to_owned()?,
            io::stdout().as_fd().try_clone_to_owned()?,
            options,
        )
    }

    /// Enter raw mode on `input` and turn on the state `options` asks for on
    /// `output`. Fails when another terminal is entered in this process. If a
    /// later step fails, the error drops the guard, which undoes the steps
    /// already taken.
    pub fn enter_on(input: OwnedFd, output: OwnedFd, options: Options) -> io::Result<Self> {
        Self::enter_device(Box::new(FdDevice::new(input, output)?), options)
    }

    /// Enter `device` as [`Terminal::enter_on`] enters its descriptors.
    fn enter_device(device: Box<dyn Device>, options: Options) -> io::Result<Self> {
        let restore = Arc::new(Restore {
            device,
            options,
            acquired: AtomicU8::new(0),
            restored: AtomicBool::new(false),
        });
        // Entry runs while holding the slot, so the panic hook never sees a
        // terminal that is half entered; the terminal is registered only once
        // entry is complete, and a failed entry undoes its own steps.
        let mut slot = active();
        if slot.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "a terminal is already entered in this process",
            ));
        }
        if let Err(error) = restore.turn_all_on() {
            restore.run();
            return Err(error);
        }
        *slot = Some(Arc::clone(&restore));
        drop(slot);
        Ok(Self {
            restore,
            hook: Some(PanicHookGuard::install(|_| restore_active())),
        })
    }

    /// The output terminal's size in cells, or [`FALLBACK_SIZE`] when it
    /// cannot be read.
    pub fn size(&self) -> Size {
        self.restore.device.size().unwrap_or(FALLBACK_SIZE)
    }

    /// Turn mouse reports on or off while the terminal is entered. Restoring
    /// the terminal turns them off.
    pub fn set_mouse(&self, on: bool) -> io::Result<()> {
        let held = self.restore.acquired.load(Ordering::SeqCst) & Mode::MOUSE != 0;
        match (on, held) {
            (true, false) => {
                self.restore
                    .turn_on(Mode::MOUSE, codes::MOUSE_ON, "turn on mouse capture")
            }
            (false, true) => {
                self.restore.device.write(codes::MOUSE_OFF)?;
                self.restore
                    .acquired
                    .fetch_and(!Mode::MOUSE, Ordering::SeqCst);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// The options the guard was entered with.
    pub fn options(&self) -> Options {
        self.restore.options
    }
}

impl Drop for Terminal {
    /// Restore the terminal, put the previous panic hook back, and only then
    /// release the slot, so a terminal entered next installs its hook after
    /// this one's is gone.
    fn drop(&mut self) {
        self.restore.run();
        drop(self.hook.take());
        let mut slot = active();
        if slot
            .as_ref()
            .is_some_and(|entered| Arc::ptr_eq(entered, &self.restore))
        {
            *slot = None;
        }
    }
}

/// The modes a terminal turned on, as bits of [`Restore::acquired`].
struct Mode;

impl Mode {
    const RAW: u8 = 1;
    const PASTE: u8 = 1 << 1;
    const CURSOR: u8 = 1 << 2;
    const MOUSE: u8 = 1 << 3;
    const KEYBOARD: u8 = 1 << 4;
}

/// The terminal I/O a guard performs. The entered terminal is a [`FdDevice`];
/// tests put a recording device in its place.
trait Device: Send + Sync {
    /// Write `text` to the output.
    fn write(&self, text: &str) -> io::Result<()>;
    /// Put the input in raw mode.
    fn enter_raw(&self) -> io::Result<()>;
    /// Put the input's settings from before raw mode back.
    fn restore_settings(&self) -> io::Result<()>;
    /// The output's size, or `None` when it cannot be read.
    fn size(&self) -> Option<Size>;
}

/// The terminal on its two descriptors, with the input's settings as they were
/// before the guard entered it.
struct FdDevice {
    input: OwnedFd,
    output: OwnedFd,
    saved: Termios,
}

impl FdDevice {
    fn new(input: OwnedFd, output: OwnedFd) -> io::Result<Self> {
        let saved = tcgetattr(&input)
            .map_err(|error| failed("read the input terminal's settings", error))?;
        Ok(Self {
            input,
            output,
            saved,
        })
    }
}

impl Device for FdDevice {
    fn write(&self, text: &str) -> io::Result<()> {
        write_all(&self.output, text)
    }

    fn enter_raw(&self) -> io::Result<()> {
        let mut raw = self.saved.clone();
        raw.make_raw();
        Ok(tcsetattr(&self.input, OptionalActions::Now, &raw)?)
    }

    fn restore_settings(&self) -> io::Result<()> {
        Ok(tcsetattr(&self.input, OptionalActions::Now, &self.saved)?)
    }

    fn size(&self) -> Option<Size> {
        output_size(&self.output)
    }
}

/// What an entered [`Terminal`] puts back: only the modes it turned on, once.
struct Restore {
    device: Box<dyn Device>,
    options: Options,
    /// The [`Mode`] bits turned on so far.
    acquired: AtomicU8,
    /// Set by the first [`Restore::run`].
    restored: AtomicBool,
}

impl Restore {
    fn acquire(&self, mode: u8) {
        self.acquired.fetch_or(mode, Ordering::SeqCst);
    }

    /// Enter raw mode and turn on the output modes `options` asks for,
    /// recording each one as it succeeds.
    fn turn_all_on(&self) -> io::Result<()> {
        self.device
            .enter_raw()
            .map_err(|error| failed("enter raw mode", error))?;
        self.acquire(Mode::RAW);
        self.turn_on(
            Mode::PASTE,
            codes::BRACKETED_PASTE_ON,
            "turn on bracketed paste",
        )?;
        self.turn_on(Mode::CURSOR, codes::HIDE_CURSOR, "hide the cursor")?;
        if self.options.mouse {
            self.turn_on(Mode::MOUSE, codes::MOUSE_ON, "turn on mouse capture")?;
        }
        // Terminals that do not support the protocol ignore the request, so a
        // failed write leaves the interface usable; it is not popped later.
        let _ = self.turn_on(Mode::KEYBOARD, codes::KEYBOARD_PUSH, "push keyboard flags");
        Ok(())
    }

    /// Write `code` to turn on `mode`, and record it once written.
    fn turn_on(&self, mode: u8, code: &str, step: &str) -> io::Result<()> {
        self.device
            .write(code)
            .map_err(|error| failed(step, error))?;
        self.acquire(mode);
        Ok(())
    }

    /// Undo the modes that were turned on, in reverse order, the first time
    /// it is called; later calls do nothing. Every step is attempted and
    /// errors are ignored, because this runs while unwinding or from a panic
    /// hook, where there is nobody to report to.
    fn run(&self) {
        if self.restored.swap(true, Ordering::SeqCst) {
            return;
        }
        let acquired = self.acquired.load(Ordering::SeqCst);
        let held = |mode: u8| acquired & mode != 0;
        let device = &self.device;
        // The interface draws in color on an output it set up; leave it with
        // the default style.
        if acquired & !Mode::RAW != 0 {
            let _ = device.write(codes::RESET_STYLE);
        }
        if held(Mode::KEYBOARD) {
            let _ = device.write(codes::KEYBOARD_POP);
        }
        if held(Mode::MOUSE) {
            let _ = device.write(codes::MOUSE_OFF);
        }
        if held(Mode::PASTE) {
            let _ = device.write(codes::BRACKETED_PASTE_OFF);
        }
        if held(Mode::CURSOR) {
            let _ = device.write(codes::SHOW_CURSOR);
        }
        if held(Mode::RAW) {
            let _ = device.restore_settings();
        }
    }
}

/// Write all of `text` to `output`, retrying short and interrupted writes.
fn write_all(output: &OwnedFd, text: &str) -> io::Result<()> {
    let mut bytes = text.as_bytes();
    while !bytes.is_empty() {
        match rustix::io::write(output, bytes) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(written) => bytes = &bytes[written..],
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// The size of standard output's terminal in cells, or [`FALLBACK_SIZE`] when
/// it cannot be read or reports zero (some pseudo-terminals do).
pub fn size() -> Size {
    stdout_size().unwrap_or(FALLBACK_SIZE)
}

/// The size of the terminal on standard output, where the interface draws, or
/// `None` when standard output is not a terminal or reports a zero size.
pub fn stdout_size() -> Option<Size> {
    output_size(io::stdout())
}

/// The size of the terminal `output` is, or `None` when it is not a terminal
/// or reports a zero size. Every size termui uses, at entry and on resize,
/// comes from here.
pub fn output_size(output: impl AsFd) -> Option<Size> {
    let size = rustix::termios::tcgetwinsize(output).ok()?;
    (size.ws_col > 0 && size.ws_row > 0).then(|| Size::new(size.ws_col, size.ws_row))
}

/// Print lines without running a program, for a command that only reports.
///
/// `draw` gets the width to lay out for. On a terminal that is the terminal's
/// width, and the lines keep their styles at `depth`. Anywhere else, such as a
/// pipe or a file, it is 80 and only the text is written.
///
/// ```no_run
/// use termui::term::{detect_colors, print};
/// use termui::theme::ThemeSet;
/// use termui::widgets::report::Report;
///
/// let colors = detect_colors();
/// let theme = ThemeSet::builtin().spec("graphite")?.theme(colors)?;
/// let report = Report::done("Deleted kernel-bisect").fact("4s");
/// print(std::io::stdout(), colors.depth, |width| report.lines(&theme, width))?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn print(
    mut output: impl Write + AsFd,
    depth: ColorDepth,
    draw: impl FnOnce(u16) -> Lines,
) -> io::Result<()> {
    let mut bytes = Vec::new();
    if rustix::termios::isatty(&output) {
        let size = output_size(&output).unwrap_or(FALLBACK_SIZE);
        write_lines(&mut bytes, &draw(size.width), depth);
    } else {
        let plain = draw(FALLBACK_SIZE.width)
            .iter()
            .map(|line| Line::raw(line.text().into_owned()))
            .collect::<Lines>();
        write_lines(&mut bytes, &plain, ColorDepth::NoColor);
    }
    output.write_all(&bytes)?;
    output.flush()
}

type PanicHook = Box<dyn Fn(&PanicHookInfo<'_>) + Send + Sync>;

/// A panic hook that runs the restore step first and then the hook that was
/// there before. On unwind the callback is disabled immediately. Rust forbids
/// changing hooks while panicking, so that path leaves an inert wrapper,
/// holding nothing but the previous hook, installed for good.
struct PanicHookGuard {
    previous: Option<Arc<PanicHook>>,
    active: Arc<AtomicBool>,
}

impl PanicHookGuard {
    /// Install a hook that calls `on_panic`, then the previous hook.
    fn install(on_panic: impl Fn(&PanicHookInfo<'_>) + Send + Sync + 'static) -> Self {
        let previous = Arc::new(std::panic::take_hook());
        let chained = Arc::clone(&previous);
        let active = Arc::new(AtomicBool::new(true));
        let enabled = Arc::clone(&active);
        std::panic::set_hook(Box::new(move |info| {
            if enabled.load(Ordering::SeqCst) {
                on_panic(info);
            }
            chained(info);
        }));
        Self {
            previous: Some(previous),
            active,
        }
    }
}

fn restore_hook(previous: Arc<PanicHook>) {
    drop(std::panic::take_hook());
    // Reuse the original Box on ordinary entry/drop, without accumulating a
    // forwarding closure each time the terminal is entered.
    let hook =
        Arc::try_unwrap(previous).unwrap_or_else(|shared| Box::new(move |info| shared(info)));
    std::panic::set_hook(hook);
}

impl fmt::Debug for PanicHookGuard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PanicHookGuard")
    }
}

impl Drop for PanicHookGuard {
    fn drop(&mut self) {
        self.active.store(false, Ordering::SeqCst);
        if std::thread::panicking() {
            return;
        }
        let Some(previous) = self.previous.take() else {
            return;
        };
        restore_hook(previous);
    }
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use super::*;

    /// Tests that enter a terminal or change the panic hook share the process,
    /// so they run one at a time.
    fn serial() -> MutexGuard<'static, ()> {
        static SERIAL: Mutex<()> = Mutex::new(());
        SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[test]
    fn the_panic_hook_restores_first_then_runs_the_previous_hook() {
        let _serial = serial();
        // The hook is process-wide and other tests may panic on purpose, so
        // only count the panic this test raises.
        const MARKER: &str = "termui-hook-test";
        fn ours(info: &PanicHookInfo<'_>) -> bool {
            info.payload().downcast_ref::<&str>() == Some(&MARKER)
        }
        static ORDER: AtomicUsize = AtomicUsize::new(0);
        static RESTORED_AT: AtomicUsize = AtomicUsize::new(0);
        static PREVIOUS_AT: AtomicUsize = AtomicUsize::new(0);

        // A quiet stand-in for the previous hook, so test output stays clean.
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(|info| {
            if ours(info) {
                PREVIOUS_AT.store(ORDER.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            }
        }));
        {
            let _guard = PanicHookGuard::install(|info| {
                if ours(info) {
                    RESTORED_AT.store(ORDER.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                }
            });
            let caught = catch_unwind(AssertUnwindSafe(|| std::panic::panic_any(MARKER)));
            assert!(caught.is_err());
        }
        // The guard has dropped, so the hook is the stand-in again; put back
        // the test harness's own hook.
        drop(std::panic::take_hook());
        std::panic::set_hook(before);

        assert_eq!(RESTORED_AT.load(Ordering::SeqCst), 1, "restore runs first");
        assert_eq!(
            PREVIOUS_AT.load(Ordering::SeqCst),
            2,
            "then the previous hook"
        );
    }

    #[test]
    fn a_hook_guard_can_unwind_and_be_installed_again() {
        const CHILD: &str = "TERMUI_UNWIND_TEST_CHILD";
        let _serial = serial();
        if std::env::var_os(CHILD).is_none() {
            // Hook changes and a regression's double-panic abort stay out of
            // the other tests.
            let child = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "term::tests::a_hook_guard_can_unwind_and_be_installed_again",
                ])
                .env(CHILD, "1")
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let output = child.wait_with_output().unwrap();
            assert!(output.status.success(), "{output:?}");
            return;
        }

        static RESTORED: AtomicUsize = AtomicUsize::new(0);
        static PREVIOUS: AtomicUsize = AtomicUsize::new(0);
        static DROPPED: AtomicUsize = AtomicUsize::new(0);
        struct AfterGuard;
        impl Drop for AfterGuard {
            fn drop(&mut self) {
                DROPPED.fetch_add(1, Ordering::SeqCst);
            }
        }
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {
            PREVIOUS.fetch_add(1, Ordering::SeqCst);
        }));
        for attempt in 1..=8 {
            let caught = catch_unwind(|| {
                let _after = AfterGuard;
                let _guard = PanicHookGuard::install(|_| {
                    RESTORED.fetch_add(1, Ordering::SeqCst);
                });
                panic!("guarded panic");
            });
            assert!(caught.is_err());
            assert_eq!(RESTORED.load(Ordering::SeqCst), attempt);
            assert_eq!(DROPPED.load(Ordering::SeqCst), attempt);
            // An old terminal must not restore again after its guard has gone.
            assert!(catch_unwind(|| panic!("unguarded panic")).is_err());
            assert_eq!(RESTORED.load(Ordering::SeqCst), attempt);
            assert_eq!(PREVIOUS.load(Ordering::SeqCst), attempt * 2);
        }
        // Ordinary entries do not accumulate wrappers around the existing hook.
        for _ in 0..8 {
            drop(PanicHookGuard::install(|_| {
                panic!("a dropped hook must not run");
            }));
        }
        assert!(catch_unwind(|| panic!("after normal drop")).is_err());
        assert_eq!(PREVIOUS.load(Ordering::SeqCst), 17);

        // A new hook installed by an embedding application after a caught
        // panic must not be overwritten on the next terminal entry.
        static REPLACEMENT: AtomicUsize = AtomicUsize::new(0);
        std::panic::set_hook(Box::new(|_| {
            REPLACEMENT.fetch_add(1, Ordering::SeqCst);
        }));
        drop(PanicHookGuard::install(|_| {}));
        assert!(catch_unwind(|| panic!("replacement hook")).is_err());
        assert_eq!(REPLACEMENT.load(Ordering::SeqCst), 1);
        assert_eq!(PREVIOUS.load(Ordering::SeqCst), 17);
        drop(std::panic::take_hook());
        std::panic::set_hook(before);
    }

    /// The sequences the guard writes, spelled out here rather than taken from
    /// the code under test.
    const PASTE_ON: &str = "\x1b[?2004h";
    const PASTE_OFF: &str = "\x1b[?2004l";
    const HIDE: &str = "\x1b[?25l";
    const SHOW: &str = "\x1b[?25h";
    const MOUSE_ON: &str = "\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1015h\x1b[?1006h";
    const MOUSE_OFF: &str = "\x1b[?1006l\x1b[?1015l\x1b[?1003l\x1b[?1002l\x1b[?1000l";
    const PUSH: &str = "\x1b[>1u";
    const POP: &str = "\x1b[<1u";
    const RESET: &str = "\x1b[0m";

    /// One call a guard made on its device.
    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Op {
        Write(String),
        EnterRaw,
        RestoreSettings,
    }

    type Log = Arc<Mutex<Vec<Op>>>;

    /// A device that records each call in its log. The call numbered `fail_at`
    /// (counting from zero) is recorded and then fails.
    struct Recording {
        log: Log,
        fail_at: Option<usize>,
    }

    impl Recording {
        fn device(fail_at: Option<usize>) -> (Box<dyn Device>, Log) {
            let log = Log::default();
            let device = Self {
                log: Arc::clone(&log),
                fail_at,
            };
            (Box::new(device), log)
        }

        fn record(&self, op: Op) -> io::Result<()> {
            let mut log = self.log.lock().unwrap_or_else(PoisonError::into_inner);
            let index = log.len();
            log.push(op);
            if self.fail_at == Some(index) {
                Err(io::Error::other("injected failure"))
            } else {
                Ok(())
            }
        }
    }

    impl Device for Recording {
        fn write(&self, text: &str) -> io::Result<()> {
            self.record(write(text))
        }

        fn enter_raw(&self) -> io::Result<()> {
            self.record(Op::EnterRaw)
        }

        fn restore_settings(&self) -> io::Result<()> {
            self.record(Op::RestoreSettings)
        }

        fn size(&self) -> Option<Size> {
            Some(Size::new(100, 30))
        }
    }

    fn ops(log: &Log) -> Vec<Op> {
        log.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn write(text: &str) -> Op {
        Op::Write(text.to_owned())
    }

    /// A failed entry undoes exactly the steps it took, and names the step that
    /// failed. The slot is free afterwards, so another terminal can enter.
    #[test]
    fn a_failed_entry_undoes_exactly_the_steps_it_took() {
        let _serial = serial();
        let default = Options::default();
        let mouse = Options { mouse: true };
        let cases = [
            (0, default, vec![Op::EnterRaw], "enter raw mode"),
            (
                1,
                default,
                vec![Op::EnterRaw, write(PASTE_ON), Op::RestoreSettings],
                "turn on bracketed paste",
            ),
            (
                2,
                default,
                vec![
                    Op::EnterRaw,
                    write(PASTE_ON),
                    write(HIDE),
                    write(RESET),
                    write(PASTE_OFF),
                    Op::RestoreSettings,
                ],
                "hide the cursor",
            ),
            (
                3,
                mouse,
                vec![
                    Op::EnterRaw,
                    write(PASTE_ON),
                    write(HIDE),
                    write(MOUSE_ON),
                    write(RESET),
                    write(PASTE_OFF),
                    write(SHOW),
                    Op::RestoreSettings,
                ],
                "turn on mouse capture",
            ),
        ];
        for (fail_at, options, expected, step) in cases {
            let (device, log) = Recording::device(Some(fail_at));
            let error = Terminal::enter_device(device, options).unwrap_err();
            assert!(error.to_string().contains(step), "{error}");
            assert_eq!(ops(&log), expected, "failing call {fail_at}");
            assert!(active().is_none(), "failing call {fail_at}");
        }
        let (device, _) = Recording::device(None);
        drop(Terminal::enter_device(device, Options::default()).unwrap());
    }

    /// A failed keyboard push is not an error, and the flags it would have
    /// pushed are not popped later.
    #[test]
    fn a_failed_keyboard_push_is_ignored_and_never_popped() {
        let _serial = serial();
        let (device, log) = Recording::device(Some(3));
        let terminal = Terminal::enter_device(device, Options::default()).unwrap();
        drop(terminal);
        assert_eq!(
            ops(&log),
            [
                Op::EnterRaw,
                write(PASTE_ON),
                write(HIDE),
                write(PUSH),
                write(RESET),
                write(PASTE_OFF),
                write(SHOW),
                Op::RestoreSettings,
            ]
        );
    }

    /// Restoration undoes the modes the entry turned on, in reverse order, and
    /// only once: a second restore, and the drop after it, write nothing.
    #[test]
    fn restoration_undoes_what_was_turned_on_once() {
        let _serial = serial();
        let (device, log) = Recording::device(None);
        let terminal = Terminal::enter_device(device, Options::default()).unwrap();
        assert_eq!(terminal.size(), Size::new(100, 30));
        let entered = [Op::EnterRaw, write(PASTE_ON), write(HIDE), write(PUSH)];
        assert_eq!(ops(&log), entered);
        terminal.restore.run();
        let restored = [
            write(RESET),
            write(POP),
            write(PASTE_OFF),
            write(SHOW),
            Op::RestoreSettings,
        ];
        let all: Vec<Op> = entered.iter().chain(&restored).cloned().collect();
        assert_eq!(ops(&log), all);
        terminal.restore.run();
        drop(terminal);
        assert_eq!(ops(&log), all);
    }

    /// Mouse capture is undone only when the entry turned it on.
    #[test]
    fn mouse_capture_is_undone_only_when_it_was_turned_on() {
        let _serial = serial();
        let (device, log) = Recording::device(None);
        drop(Terminal::enter_device(device, Options { mouse: true }).unwrap());
        assert_eq!(
            ops(&log),
            [
                Op::EnterRaw,
                write(PASTE_ON),
                write(HIDE),
                write(MOUSE_ON),
                write(PUSH),
                write(RESET),
                write(POP),
                write(MOUSE_OFF),
                write(PASTE_OFF),
                write(SHOW),
                Op::RestoreSettings,
            ]
        );
    }

    /// A panic restores the terminal once, through the hook. The drop after it
    /// writes nothing more, puts the hook back, and releases the slot, so the
    /// next terminal enters and is restored by its own drop.
    #[test]
    fn a_panic_restores_once_and_the_drop_after_it_releases_the_slot() {
        let _serial = serial();
        let restored = [
            Op::EnterRaw,
            write(PASTE_ON),
            write(HIDE),
            write(PUSH),
            write(RESET),
            write(POP),
            write(PASTE_OFF),
            write(SHOW),
            Op::RestoreSettings,
        ];
        let (device, log) = Recording::device(None);
        let terminal = Terminal::enter_device(device, Options::default()).unwrap();
        let caught = catch_unwind(AssertUnwindSafe(|| panic!("termui-restore-test")));
        assert!(caught.is_err());
        assert_eq!(ops(&log), restored);
        drop(terminal);
        assert_eq!(ops(&log), restored);
        assert!(active().is_none());

        let (device, next) = Recording::device(None);
        drop(Terminal::enter_device(device, Options::default()).unwrap());
        assert_eq!(ops(&next), restored);
    }

    /// A second terminal is refused before its device is touched.
    #[test]
    fn a_second_terminal_is_refused_and_left_alone() {
        let _serial = serial();
        let (first, _) = Recording::device(None);
        let guard = Terminal::enter_device(first, Options::default()).unwrap();
        let (second, second_log) = Recording::device(None);
        let error = Terminal::enter_device(second, Options::default()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert!(ops(&second_log).is_empty());
        drop(guard);
    }

    #[test]
    fn options_default_to_no_mouse_capture() {
        assert!(!Options::default().mouse);
    }

    #[test]
    fn size_is_never_zero() {
        let size = size();
        assert!(size.width > 0 && size.height > 0);
    }
}
