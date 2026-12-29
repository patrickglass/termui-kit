//! termui's terminal backend on real pseudo-terminals: raw mode and its
//! restore, the bytes written to the output, the size, panics, and the input
//! reader with Esc and resizes.
//!
//! A process has at most one entered [`Terminal`], and its panic hook is
//! process-wide, so these live in their own test binary, apart from the unit
//! tests that panic on purpose, and each takes [`one_at_a_time`].

#![cfg(unix)]

use std::os::fd::OwnedFd;
use std::panic::catch_unwind;
use std::sync::{Mutex, MutexGuard, PoisonError, mpsc};

use rustix::termios::{LocalModes, Winsize, tcgetattr, tcsetwinsize};
use termui::input::{Input, KeyCode, KeyEvent, KeyModifiers};
use termui::layout::{Block, Size};
use termui::render::Inline;
use termui::runtime::{Cx, Event, Host, Model, run_on};
use termui::term::{InputReader, Options, Terminal, output_size, print};
use termui::text::{Color, Line, Modifier, Span, Style};
use termui::theme::ColorDepth;

/// The bytes a terminal entered with default options writes, and on restore.
const ENTER: &str = "\x1b[?2004h\x1b[?25l\x1b[>1u";
const RESTORE: &str = "\x1b[0m\x1b[<1u\x1b[?2004l\x1b[?25h";

/// Serializes these tests: one entered terminal per process, and a stable
/// count of open descriptors for the test that counts them. Every test that
/// opens anything takes it.
fn one_at_a_time() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A pseudo-terminal `cols` by `rows`: the controller and the terminal end.
/// Opened with NOCTTY, so it never becomes this process's controlling
/// terminal.
fn pseudo_terminal(cols: u16, rows: u16) -> (OwnedFd, OwnedFd) {
    use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
    use std::os::unix::fs::OpenOptionsExt;

    let controller = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
    grantpt(&controller).unwrap();
    unlockpt(&controller).unwrap();
    let name = ptsname(&controller, Vec::new()).unwrap();
    let terminal = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(rustix::fs::OFlags::NOCTTY.bits() as i32)
        .open(name.to_str().expect("UTF-8 terminal name"))
        .unwrap();
    let terminal = OwnedFd::from(terminal);
    set_size(&terminal, cols, rows);
    (controller, terminal)
}

fn set_size(terminal: &OwnedFd, cols: u16, rows: u16) {
    tcsetwinsize(
        terminal,
        Winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        },
    )
    .unwrap();
}

/// Read from the controller end until as many bytes as `expected` have
/// arrived, and check they are `expected`. Each read blocks until the
/// terminal end writes; a closed terminal end fails the test.
fn expect_output(controller: &OwnedFd, expected: &str) {
    let mut out = Vec::new();
    let mut buffer = [0_u8; 4096];
    while out.len() < expected.len() {
        let want = expected.len() - out.len();
        let read = rustix::io::read(controller, &mut buffer[..want]).unwrap_or_else(|error| {
            panic!(
                "waited for {expected:?}, got {:?}: {error}",
                String::from_utf8_lossy(&out)
            )
        });
        assert!(
            read > 0,
            "the terminal closed; waited for {expected:?}, got {:?}",
            String::from_utf8_lossy(&out)
        );
        out.extend_from_slice(&buffer[..read]);
    }
    assert_eq!(String::from_utf8_lossy(&out), expected);
}

fn enter(terminal: &OwnedFd, options: Options) -> Terminal {
    Terminal::enter_on(
        terminal.try_clone().unwrap(),
        terminal.try_clone().unwrap(),
        options,
    )
    .unwrap()
}

/// The local modes, without PENDIN, which the kernel sets itself when
/// canonical mode comes back.
fn local_modes(terminal: &OwnedFd) -> LocalModes {
    tcgetattr(terminal).unwrap().local_modes - LocalModes::PENDIN
}

/// Entering puts the input in raw mode and writes the output's modes;
/// dropping writes them off and puts back the previous settings.
#[test]
fn a_terminal_enters_raw_mode_and_restores_its_settings() {
    let _lock = one_at_a_time();
    let (controller, terminal) = pseudo_terminal(80, 24);
    let before = tcgetattr(&terminal).unwrap();
    assert!(before.local_modes.contains(LocalModes::ICANON));

    let guard = enter(&terminal, Options::default());
    let raw = tcgetattr(&terminal).unwrap();
    for mode in [LocalModes::ICANON, LocalModes::ECHO, LocalModes::ISIG] {
        assert!(!raw.local_modes.contains(mode), "{mode:?} is still on");
    }
    assert_eq!(guard.size(), Size::new(80, 24));
    expect_output(&controller, ENTER);

    drop(guard);
    let after = tcgetattr(&terminal).unwrap();
    assert_eq!(
        after.local_modes - LocalModes::PENDIN,
        before.local_modes - LocalModes::PENDIN
    );
    assert_eq!(after.input_modes, before.input_modes);
    assert_eq!(after.output_modes, before.output_modes);
    assert_eq!(after.control_modes, before.control_modes);
    expect_output(&controller, RESTORE);
}

/// Mouse capture is turned on only when asked, and off again on drop.
#[test]
fn mouse_capture_is_written_only_when_asked() {
    let _lock = one_at_a_time();
    let (controller, terminal) = pseudo_terminal(80, 24);
    let guard = enter(&terminal, Options { mouse: true });
    expect_output(
        &controller,
        "\x1b[?2004h\x1b[?25l\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1015h\x1b[?1006h\x1b[>1u",
    );
    drop(guard);
    expect_output(
        &controller,
        "\x1b[0m\x1b[<1u\x1b[?1006l\x1b[?1015l\x1b[?1003l\x1b[?1002l\x1b[?1000l\x1b[?2004l\x1b[?25h",
    );
}

/// A second terminal cannot be entered while one is, and is left untouched;
/// once the first is dropped, it can be.
#[test]
fn one_terminal_is_entered_at_a_time() {
    let _lock = one_at_a_time();
    let (first_controller, first) = pseudo_terminal(80, 24);
    let (second_controller, second) = pseudo_terminal(80, 24);
    let guard = enter(&first, Options::default());
    let error = Terminal::enter_on(
        second.try_clone().unwrap(),
        second.try_clone().unwrap(),
        Options::default(),
    )
    .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
    assert!(local_modes(&second).contains(LocalModes::ICANON));
    drop(guard);
    expect_output(&first_controller, &format!("{ENTER}{RESTORE}"));
    drop(enter(&second, Options::default()));
    expect_output(&second_controller, &format!("{ENTER}{RESTORE}"));
}

/// A panic while a terminal is entered restores it once: the panic hook
/// restores it, and the guard dropped during the unwind writes nothing more.
/// The next entry's bytes follow the restore directly, so no second pop of
/// the keyboard flags was written.
#[test]
fn a_panic_restores_the_terminal_once() {
    let _lock = one_at_a_time();
    let (controller, terminal) = pseudo_terminal(80, 24);
    let before = local_modes(&terminal);
    let caught = catch_unwind(|| {
        let _guard = enter(&terminal, Options::default());
        panic!("a panic in the interface");
    });
    assert!(caught.is_err());
    expect_output(&controller, &format!("{ENTER}{RESTORE}"));
    assert_eq!(local_modes(&terminal), before);

    drop(enter(&terminal, Options::default()));
    expect_output(&controller, &format!("{ENTER}{RESTORE}"));
}

/// A guard that outlives a caught panic still owns the terminal: the panic
/// restored it, another cannot be entered until the guard is dropped, and a
/// terminal entered after that is restored by its own panic.
#[test]
fn a_guard_that_outlives_a_caught_panic_keeps_the_terminal() {
    let _lock = one_at_a_time();
    let (first_controller, first) = pseudo_terminal(80, 24);
    let (second_controller, second) = pseudo_terminal(80, 24);
    let cooked = local_modes(&first);

    let guard = enter(&first, Options::default());
    assert!(catch_unwind(|| panic!("a panic in the interface")).is_err());
    expect_output(&first_controller, &format!("{ENTER}{RESTORE}"));
    assert_eq!(local_modes(&first), cooked);
    let error = Terminal::enter_on(
        second.try_clone().unwrap(),
        second.try_clone().unwrap(),
        Options::default(),
    )
    .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);

    drop(guard);
    let caught = catch_unwind(|| {
        let _guard = enter(&second, Options::default());
        panic!("a panic in the interface");
    });
    assert!(caught.is_err());
    expect_output(&second_controller, &format!("{ENTER}{RESTORE}"));
    assert_eq!(local_modes(&second), cooked);
}

/// The open descriptors in this process.
fn open_descriptors() -> usize {
    std::fs::read_dir("/dev/fd").unwrap().count()
}

/// Terminals entered and lost to caught panics leave no descriptor open.
#[test]
fn caught_panics_release_their_terminals() {
    let _lock = one_at_a_time();
    let (controller, terminal) = pseudo_terminal(80, 24);
    let open = open_descriptors();
    for _ in 0..4 {
        let caught = catch_unwind(|| {
            let _guard = enter(&terminal, Options::default());
            panic!("a panic in the interface");
        });
        assert!(caught.is_err());
        expect_output(&controller, &format!("{ENTER}{RESTORE}"));
    }
    assert_eq!(open_descriptors(), open);
}

/// An entry that fails partway undoes what it turned on, names the step, and
/// leaves no terminal entered.
#[test]
fn a_failed_entry_undoes_its_steps() {
    let _lock = one_at_a_time();
    let (controller, terminal) = pseudo_terminal(80, 24);
    let before = local_modes(&terminal);
    let scratch = ::tempfile::NamedTempFile::new().unwrap();
    let read_only = std::fs::File::open(scratch.path()).unwrap();
    let error = Terminal::enter_on(
        terminal.try_clone().unwrap(),
        OwnedFd::from(read_only),
        Options::default(),
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .starts_with("could not turn on bracketed paste"),
        "{error}"
    );
    assert_eq!(local_modes(&terminal), before);
    drop(enter(&terminal, Options::default()));
    expect_output(&controller, &format!("{ENTER}{RESTORE}"));
}

/// Something that is not a terminal cannot be entered, and the error names
/// the step.
#[test]
fn a_file_is_not_a_terminal() {
    let _lock = one_at_a_time();
    let file = tempfile();
    let error = Terminal::enter_on(
        OwnedFd::from(file.try_clone().unwrap()),
        OwnedFd::from(file),
        Options::default(),
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .starts_with("could not read the input terminal's settings"),
        "{error}"
    );
}

fn tempfile() -> std::fs::File {
    ::tempfile::tempfile().unwrap()
}

/// The size is the output terminal's own, whatever terminal runs the tests,
/// and it follows a resize; a zero size is no size.
#[test]
fn the_size_is_read_from_the_output_terminal() {
    let _lock = one_at_a_time();
    let (_controller, terminal) = pseudo_terminal(77, 19);
    assert_eq!(output_size(&terminal), Some(Size::new(77, 19)));
    set_size(&terminal, 120, 40);
    assert_eq!(output_size(&terminal), Some(Size::new(120, 40)));
    set_size(&terminal, 0, 0);
    assert_eq!(output_size(&terminal), None);
    assert_eq!(output_size(tempfile()), None);
}

/// A reader on `terminal` and a function that returns its next input.
fn reader(terminal: &OwnedFd) -> (InputReader, impl Fn() -> Input + use<>) {
    let (sender, inputs) = mpsc::channel();
    let reader = InputReader::spawn_on(
        terminal.try_clone().unwrap(),
        terminal.try_clone().unwrap(),
        move |input| {
            let _ = sender.send(input);
        },
    )
    .unwrap();
    let next = move || inputs.recv().expect("an input");
    (reader, next)
}

fn key(code: KeyCode, modifiers: KeyModifiers) -> Input {
    Input::Key(KeyEvent::new(code, modifiers))
}

/// Bytes typed on the terminal arrive decoded and in order, a key release
/// does not arrive, and a resize of the output terminal arrives with its new
/// size.
#[test]
fn a_reader_delivers_keys_and_resizes() {
    let _lock = one_at_a_time();
    let (controller, terminal) = pseudo_terminal(80, 24);
    // Raw mode, so the terminal passes bytes on without waiting for a newline.
    let guard = enter(&terminal, Options::default());
    expect_output(&controller, ENTER);
    let (reader, next) = reader(&terminal);

    rustix::io::write(&controller, b"a\x1b[97;1:3u\x1b[13;2u").unwrap();
    assert_eq!(next(), key(KeyCode::Char('a'), KeyModifiers::NONE));
    assert_eq!(next(), key(KeyCode::Enter, KeyModifiers::SHIFT));

    set_size(&terminal, 120, 40);
    assert_eq!(next(), Input::Resize(Size::new(120, 40)));
    drop(reader);
    drop(guard);
    expect_output(&controller, RESTORE);
}

/// A lone Esc is delivered once the input goes quiet, and an arrow key after
/// it is the arrow. (Sequences split across reads are the decoder's unit
/// tests: here a pause between two writes would be a real quiet input.)
#[test]
fn a_reader_resolves_esc_once_the_input_is_quiet() {
    let _lock = one_at_a_time();
    let (controller, terminal) = pseudo_terminal(80, 24);
    let guard = enter(&terminal, Options::default());
    expect_output(&controller, ENTER);
    let (reader, next) = reader(&terminal);

    rustix::io::write(&controller, b"\x1b").unwrap();
    assert_eq!(next(), key(KeyCode::Esc, KeyModifiers::NONE));

    rustix::io::write(&controller, b"\x1b[A").unwrap();
    assert_eq!(next(), key(KeyCode::Up, KeyModifiers::NONE));
    drop(reader);
    drop(guard);
    expect_output(&controller, RESTORE);
}

/// A paste whose end comes in a later write is delivered whole once the end
/// arrives.
#[test]
fn a_reader_waits_for_a_late_paste_end() {
    let _lock = one_at_a_time();
    let (controller, terminal) = pseudo_terminal(80, 24);
    let guard = enter(&terminal, Options::default());
    expect_output(&controller, ENTER);
    let (reader, next) = reader(&terminal);

    rustix::io::write(&controller, b"\x1b[200~first ").unwrap();
    rustix::io::write(&controller, b"second\x1b[201~").unwrap();
    assert_eq!(next(), Input::Paste("first second".into()));
    drop(reader);
    drop(guard);
    expect_output(&controller, RESTORE);
}

/// A reader on `terminal` and the channel its sink sends to. The channel
/// disconnects when the reader's thread ends and drops the sink.
fn reader_and_inputs(terminal: &OwnedFd) -> (InputReader, mpsc::Receiver<Input>) {
    let (sender, inputs) = mpsc::channel();
    let reader = InputReader::spawn_on(
        terminal.try_clone().unwrap(),
        terminal.try_clone().unwrap(),
        move |input| {
            let _ = sender.send(input);
        },
    )
    .unwrap();
    (reader, inputs)
}

/// A reader's thread ends on its own when its input closes.
#[test]
fn a_reader_stops_when_its_input_closes() {
    let _lock = one_at_a_time();
    let (controller, terminal) = pseudo_terminal(80, 24);
    let (reader, inputs) = reader_and_inputs(&terminal);
    drop(controller);
    assert_eq!(inputs.recv(), Err(mpsc::RecvError));
    drop(reader);
}

/// Dropping a reader stops its thread before the drop returns.
#[test]
fn a_reader_stops_when_dropped() {
    let _lock = one_at_a_time();
    let (_controller, terminal) = pseudo_terminal(80, 24);
    let (reader, inputs) = reader_and_inputs(&terminal);
    drop(reader);
    assert_eq!(inputs.try_recv(), Err(mpsc::TryRecvError::Disconnected));
}

/// Shows one line and quits on the first key, leaving a line behind.
struct Prompt;

impl Model for Prompt {
    type Msg = ();
    type Effect = std::convert::Infallible;

    fn update(&mut self, event: Event<()>, cx: &mut Cx<Self::Effect>) {
        if matches!(event, Event::Input(Input::Key(_))) {
            cx.print([Line::raw("picked")]);
            cx.quit();
        }
    }

    fn view(&self, size: Size) -> Block {
        Block::from_lines(size.width, [Line::raw("pick one")])
    }
}

/// Asks for its data at start, and quits when the data arrives.
struct Loader;

impl Model for Loader {
    type Msg = &'static str;
    type Effect = &'static str;

    fn init(&mut self, cx: &mut Cx<&'static str>) {
        cx.effect("load");
    }

    fn update(&mut self, event: Event<&'static str>, cx: &mut Cx<&'static str>) {
        if let Event::App(data) = event {
            cx.print([Line::raw(data)]);
            cx.quit();
        }
    }

    fn view(&self, size: Size) -> Block {
        Block::from_lines(size.width, [Line::raw("loading")])
    }
}

/// Loads on a thread, as an app's host would.
struct Loads;

impl Host<Loader> for Loads {
    fn perform(&mut self, effect: &'static str, send: &mpsc::Sender<&'static str>) {
        assert_eq!(effect, "load");
        let send = send.clone();
        std::thread::spawn(move || send.send("loaded").unwrap());
    }
}

/// The work a model asks for at start begins without waiting for a key.
#[test]
fn a_program_starts_its_work_before_any_key() {
    let _lock = one_at_a_time();
    let (_controller, terminal) = pseudo_terminal(80, 24);
    let (done, finished) = mpsc::channel();
    std::thread::spawn(move || {
        let inline = Inline::new(ColorDepth::NoColor);
        let ran = run_on(&terminal, &terminal, Loader, inline, &mut Loads).map(|_| ());
        done.send(ran.map_err(|error| error.to_string())).unwrap();
    });
    let ran = finished.recv_timeout(std::time::Duration::from_secs(5));
    assert_eq!(ran, Ok(Ok(())), "it waited for a key");
}

/// A program draws on the output it is given and takes keys from the input it
/// is given. When it returns, the terminal is restored and nothing reads the
/// input any more, so the next program gets every key.
#[test]
fn a_program_runs_on_the_terminal_it_is_given_and_hands_it_back() {
    let _lock = one_at_a_time();
    let (controller, terminal) = pseudo_terminal(80, 24);
    let before = local_modes(&terminal);
    rustix::io::write(&controller, b"x\n").unwrap();
    let inline = Inline::new(ColorDepth::NoColor);
    run_on(&terminal, &terminal, Prompt, inline, &mut ()).unwrap();
    assert_eq!(local_modes(&terminal), before);

    // Everything the program wrote, up to the end of the restore.
    let mut written = String::new();
    let mut buffer = [0_u8; 4096];
    while !written.ends_with("\x1b[?25h") {
        let read = rustix::io::read(&controller, &mut buffer).unwrap();
        written.push_str(std::str::from_utf8(&buffer[..read]).unwrap());
    }
    assert!(written.contains("picked"), "{written:?}");

    rustix::io::write(&controller, b"next\n").unwrap();
    let read = rustix::io::read(&terminal, &mut buffer).unwrap();
    assert_eq!(&buffer[..read], b"next\n");
}

/// Two lines, the first with a bold red word. The width is what `print` offers.
fn styled(width: u16) -> Vec<Line> {
    let red = Style::new().fg(Color::Red).add_modifier(Modifier::BOLD);
    vec![
        Line::from(vec![Span::raw("it "), Span::styled("failed", red)]),
        Line::raw(format!("width {width}")),
    ]
}

/// A terminal gets styles and its own width, and ends with the pen reset.
#[test]
fn printing_on_a_terminal_is_styled_and_fits_it() {
    let _lock = one_at_a_time();
    let (controller, terminal) = pseudo_terminal(33, 10);
    print(
        std::fs::File::from(terminal.try_clone().unwrap()),
        ColorDepth::Ansi16,
        styled,
    )
    .unwrap();
    expect_output(&controller, "it \x1b[1;31mfailed\x1b[0m\r\nwidth 33\r\n");
}

/// `NO_COLOR` drops colors on a terminal and keeps bold.
#[test]
fn printing_without_color_keeps_the_other_attributes() {
    let _lock = one_at_a_time();
    let (controller, terminal) = pseudo_terminal(33, 10);
    print(
        std::fs::File::from(terminal.try_clone().unwrap()),
        ColorDepth::NoColor,
        styled,
    )
    .unwrap();
    expect_output(&controller, "it \x1b[1mfailed\x1b[0m\r\nwidth 33\r\n");
}

/// A pipe or a file gets plain text, whatever the environment says.
#[test]
fn printing_to_a_file_is_plain_text() {
    let _lock = one_at_a_time();
    use std::io::{Read, Seek};

    let mut file = tempfile();
    print(&file, ColorDepth::TrueColor, styled).unwrap();
    file.rewind().unwrap();
    let mut text = String::new();
    file.read_to_string(&mut text).unwrap();
    assert_eq!(text, "it failed\nwidth 80\n");
}

/// Text from outside cannot send escape sequences.
#[test]
fn printing_never_passes_on_control_characters() {
    let _lock = one_at_a_time();
    use std::io::{Read, Seek};

    let mut file = tempfile();
    print(&file, ColorDepth::TrueColor, |_| {
        vec![Line::raw("a\x1b]0;x\x07b")]
    })
    .unwrap();
    file.rewind().unwrap();
    let mut text = String::new();
    file.read_to_string(&mut text).unwrap();
    assert!(!text.contains(['\x1b', '\x07']), "{text:?}");
}

/// Reports on the first key, and says so if it is drawn again after that.
struct Reporter {
    done: bool,
}

impl Model for Reporter {
    type Msg = ();
    type Effect = std::convert::Infallible;

    fn update(&mut self, event: Event<()>, cx: &mut Cx<Self::Effect>) {
        if let Event::Input(Input::Key(_)) = event {
            self.done = true;
            cx.print([Line::raw("the report")]);
            cx.quit();
        }
    }

    fn view(&self, size: Size) -> Block {
        let text = if self.done { "drawn again" } else { "working" };
        Block::from_lines(size.width, [Line::raw(text)])
    }

    fn mouse(&self) -> bool {
        true
    }
}

/// Drawing a tall live area once more would push the report off the screen.
/// The mouse is taken because the model asks, and given back.
#[test]
fn quitting_prints_what_is_left_without_drawing_again() {
    let _lock = one_at_a_time();
    let (controller, terminal) = pseudo_terminal(80, 24);
    let program = std::thread::spawn({
        let terminal = terminal.try_clone().unwrap();
        move || {
            let inline = Inline::new(ColorDepth::NoColor);
            let model = Reporter { done: false };
            run_on(&terminal, &terminal, model, inline, &mut ()).unwrap();
        }
    });
    let mut written = String::new();
    let mut buffer = [0_u8; 4096];
    let mut read_until = |end: &str| {
        while !written.contains(end) {
            let read = rustix::io::read(&controller, &mut buffer).unwrap();
            written.push_str(std::str::from_utf8(&buffer[..read]).unwrap());
        }
        written.clone()
    };
    let first = read_until("\x1b[6n");
    assert!(first.contains("\x1b[?1000h"), "{first:?}");
    rustix::io::write(&controller, b"\x1b[3;1Rx").unwrap();
    let all = read_until("\x1b[?2004l");
    program.join().unwrap();
    assert!(all.contains("the report"), "{all:?}");
    assert!(!all.contains("drawn again"), "{all:?}");
    assert!(all.contains("\x1b[?1000l"), "{all:?}");
}
