//! termui's terminal backend on real Windows consoles: keys, text, paste, mouse,
//! resizes, what is drawn, and the console's settings afterwards. The second half is
//! about the calls into Windows in `src/term/windows_console.rs`: records of every
//! kind, full buffers, handles that are wrong or run out, and stopping.
#![cfg(windows)]

mod pseudo_console;

use std::io::{self, Seek};
use std::os::windows::io::{AsHandle, OwnedHandle};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use pseudo_console::{
    Console, LIMIT, Record, input, on_console, open_handles, put, set_code_page, settings,
};
use termui::input::{Input, KeyCode, KeyModifiers};
use termui::layout::{Block, Size};
use termui::render::Inline;
use termui::runtime::{Cx, Event, Model, run_on};
use termui::term::{InputReader, Options, Terminal, output_size, print};
use termui::text::{Color, Line, Span, Style};
use termui::theme::ColorDepth;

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
                if key.code == KeyCode::Char('q') {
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
            let _terminal = Terminal::enter().unwrap();
            assert_ne!(settings(), before);
            panic!("on purpose");
        });
        assert!(caught.is_err());
        assert_eq!(settings(), before);
        return;
    }
    Console::run("a_panic_restores_the_console", 80, 24).finish();
}

/// A handle of its own for `console`.
fn owned(console: impl AsHandle) -> OwnedHandle {
    console.as_handle().try_clone_to_owned().unwrap()
}

/// A reader of the console, and what it reads.
fn reader() -> (InputReader, Receiver<Input>) {
    let (send, inputs) = mpsc::channel();
    let reader = InputReader::spawn(move |input| {
        let _ = send.send(input);
    });
    (reader.unwrap(), inputs)
}

/// The next `count` characters typed. Anything but a character fails the test.
#[track_caller]
fn typed(inputs: &Receiver<Input>, count: usize) -> String {
    (0..count)
        .map(|at| match inputs.recv_timeout(LIMIT) {
            Ok(Input::Key(key)) => match key.code {
                KeyCode::Char(character) => character,
                other => panic!("character {at} was {other:?}"),
            },
            other => panic!("character {at} was {other:?}"),
        })
        .collect()
}

/// Check that nothing more is read.
#[track_caller]
fn silent(inputs: &Receiver<Input>) {
    let more = inputs.recv_timeout(Duration::from_millis(200));
    assert_eq!(more, Err(RecvTimeoutError::Timeout));
}

fn presses(text: &str) -> Vec<Record> {
    text.encode_utf16()
        .map(|unit| Record::Press(unit, 1))
        .collect()
}

/// Run `body` on a console of its own.
fn alone(test: &str, body: impl FnOnce()) {
    if on_console() {
        body();
    } else {
        Console::run(test, 80, 24).finish();
    }
}

/// Only presses are read as keys, whatever bytes the other records have.
#[test]
fn records_that_are_not_keys_are_passed_over() {
    alone("records_that_are_not_keys_are_passed_over", || {
        let (_reader, inputs) = reader();
        let others = [
            Record::Mouse,
            Record::Resize,
            Record::Menu,
            Record::Focus,
            Record::Ctrl,
            Record::Release(u16::from(b'x')),
        ];
        // Each alone, so that a read finds nothing else.
        for other in others {
            put(&[other]);
        }
        silent(&inputs);
        let mut mixed = Vec::new();
        for (at, letter) in ('a'..='z').enumerate() {
            mixed.push(Record::Press(letter as u16, 1));
            mixed.push(others[at % others.len()]);
        }
        put(&mixed);
        assert_eq!(typed(&inputs, 26), ('a'..='z').collect::<String>());
        silent(&inputs);
    });
}

/// One read takes 128 records. Around that many, and with far more waiting,
/// each arrives once and in order.
#[test]
fn full_buffers_lose_nothing() {
    alone("full_buffers_lose_nothing", || {
        let (_reader, inputs) = reader();
        let text = |count: usize| -> String { ('!'..='~').cycle().take(count).collect() };
        for count in [1, 127, 128, 129, 255, 256, 257, 20_000] {
            put(&presses(&text(count)));
            assert_eq!(typed(&inputs, count), text(count), "{count} records");
        }
        silent(&inputs);
    });
}

/// A character of two units is whole even when one read ends between them.
#[test]
fn a_character_across_two_reads_is_whole() {
    alone("a_character_across_two_reads_is_whole", || {
        // Everything waits before the reader starts, so its first read is full.
        let text = format!("{}😀é", "a".repeat(127));
        put(&presses(&text));
        let (_reader, inputs) = reader();
        assert_eq!(typed(&inputs, 129), text);
        // Half a character is dropped, and what follows is not.
        put(&[Record::Press(0xd83d, 1)]);
        put(&presses("b"));
        put(&[Record::Press(0xde00, 1)]);
        put(&presses("c"));
        assert_eq!(typed(&inputs, 2), "bc");
        silent(&inputs);
    });
}

#[test]
fn a_key_held_down_repeats() {
    alone("a_key_held_down_repeats", || {
        let (_reader, inputs) = reader();
        let a = u16::from(b'a');
        put(&[
            Record::Press(a, 3),
            Record::Press(a, 0),
            Record::Press(a, 5_000),
        ]);
        assert_eq!(typed(&inputs, 5_004), "a".repeat(5_004));
        silent(&inputs);
    });
}

/// A reader stops while it waits, and leaves what comes next to the next one.
#[test]
fn a_reader_stops_at_once_and_leaves_later_input() {
    alone("a_reader_stops_at_once_and_leaves_later_input", || {
        for _ in 0..20 {
            let (first, inputs) = reader();
            put(&presses("a"));
            assert_eq!(typed(&inputs, 1), "a");
            let asked = Instant::now();
            drop(first);
            assert!(asked.elapsed() < Duration::from_secs(1));
            assert_eq!(inputs.recv(), Err(mpsc::RecvError), "its thread has ended");
            put(&presses("next"));
            let (_second, inputs) = reader();
            assert_eq!(typed(&inputs, 4), "next");
        }
    });
}

/// Entering, reading, drawing, and printing many times leaves no handle open.
#[test]
fn no_handle_is_left_open() {
    alone("no_handle_is_left_open", || {
        let round = || {
            let terminal = Terminal::enter().unwrap();
            drop(reader());
            terminal.set_mouse(true).unwrap();
            assert_eq!(terminal.size(), Size::new(80, 24));
            drop(terminal);
            print(io::stderr(), ColorDepth::NoColor, |_| vec![Line::raw("x")]).unwrap();
        };
        // The first ones may open what the process keeps.
        (0..3).for_each(|_| round());
        let open = open_handles();
        (0..50).for_each(|_| round());
        // Threads that just ended may take a moment to be let go.
        let end = Instant::now() + LIMIT;
        while open_handles() > open && Instant::now() < end {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(open_handles() <= open, "{} from {open}", open_handles());
    });
}

/// A file or a pipe as input cannot be entered. The console is not touched, and a
/// reader of it ends by itself.
#[test]
fn an_input_that_is_not_a_console_is_refused() {
    alone("an_input_that_is_not_a_console_is_refused", || {
        let before = settings();
        let (pipe, _writer) = io::pipe().unwrap();
        for handle in [
            owned(tempfile::tempfile().unwrap()),
            OwnedHandle::from(pipe),
        ] {
            let entered = Terminal::enter_on(
                handle.try_clone().unwrap(),
                owned(io::stderr()),
                Options::default(),
            );
            let error = entered.unwrap_err().to_string();
            let step = "could not read the input terminal's settings";
            assert!(error.starts_with(step), "{error}");
            assert_eq!(settings(), before);
            assert_eq!(output_size(&handle), None);

            let (send, inputs) = mpsc::channel();
            let _reader = InputReader::spawn_on(handle, owned(io::stderr()), move |input| {
                let _ = send.send(input);
            });
            let ended = inputs.recv_timeout(LIMIT);
            assert_eq!(ended, Err(RecvTimeoutError::Disconnected));
        }
        // None of that keeps a terminal entered.
        drop(Terminal::enter().unwrap());
        assert_eq!(settings(), before);
    });
}

/// With a file as output, only the input's settings change, and come back.
#[test]
fn an_output_that_is_not_a_console_is_only_written_to() {
    alone("an_output_that_is_not_a_console_is_only_written_to", || {
        let before = settings();
        let mut file = tempfile::tempfile().unwrap();
        let output = owned(&file);
        let terminal = Terminal::enter_on(owned(io::stdin()), output, Options::default()).unwrap();
        let during = settings();
        assert_ne!(during.input, before.input);
        assert_eq!(
            (during.output, during.code_page),
            (before.output, before.code_page)
        );
        assert_eq!(terminal.size(), termui::term::FALLBACK_SIZE);
        drop(terminal);
        assert_eq!(settings(), before);
        file.rewind().unwrap();
        let written = io::read_to_string(&file).unwrap();
        assert!(written.starts_with("\x1b[?2004h"), "{written:?}");
        assert!(written.ends_with("\x1b[?25h"), "{written:?}");
    });
}

/// A handle without the right to read or to write either works or fails with
/// every setting as it was: never half of them changed.
#[test]
fn a_handle_without_every_right_changes_all_or_nothing() {
    alone(
        "a_handle_without_every_right_changes_all_or_nothing",
        || {
            let before = settings();
            for (read, write) in [(true, true), (true, false), (false, true)] {
                let console = owned(input(read, write));
                let entered = Terminal::enter_on(console, owned(io::stderr()), Options::default());
                assert!(entered.is_ok() || !(read && write), "{entered:?}");
                if entered.is_err() {
                    assert_eq!(settings(), before, "after a refusal");
                }
                drop(entered);
                assert_eq!(settings(), before, "read {read}, write {write}");
            }
        },
    );
}

/// The code page from before comes back, whichever it was, and is UTF-8 between.
#[test]
fn any_code_page_comes_back() {
    alone("any_code_page_comes_back", || {
        for page in [437, 850, 1252, 65001] {
            set_code_page(page);
            let before = settings();
            assert_eq!(before.code_page, page);
            let terminal = Terminal::enter().unwrap();
            assert_eq!(settings().code_page, 65001);
            drop(terminal);
            assert_eq!(settings(), before);
        }
    });
}

/// Sizes, modes, and output on other threads while a reader waits and reads.
#[test]
fn calls_from_many_threads_do_not_disturb_each_other() {
    alone("calls_from_many_threads_do_not_disturb_each_other", || {
        let before = settings();
        let terminal = Terminal::enter().unwrap();
        let (reader, inputs) = reader();
        let stop = AtomicBool::new(false);
        thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    while !stop.load(Ordering::Relaxed) {
                        assert_eq!(output_size(io::stderr()), Some(Size::new(80, 24)));
                        terminal.set_mouse(false).unwrap();
                    }
                });
            }
            for _ in 0..50 {
                put(&presses(&"0123456789".repeat(20)));
            }
            let text = typed(&inputs, 10_000);
            stop.store(true, Ordering::Relaxed);
            assert_eq!(text, "0123456789".repeat(1_000));
        });
        drop(reader);
        drop(terminal);
        assert_eq!(settings(), before);
    });
}

/// After many resizes in a row, the last size is the one shown.
#[test]
fn the_last_of_many_sizes_is_shown() {
    if on_console() {
        let renderer = Inline::new(ColorDepth::NoColor);
        let echo = Echo { last: "-".into() };
        run_on(io::stdin(), io::stderr(), echo, renderer, &mut ()).unwrap();
        return;
    }
    let mut console = Console::run("the_last_of_many_sizes_is_shown", 80, 24);
    console.wait_for("80x24");
    for step in 0..40 {
        console.resize(60 + step, 20 + step % 7);
    }
    console.resize(90, 28);
    console.wait_for("90x28");
    console.send("q");
    console.finish();
}

/// Closing the window ends a program that waits for keys: nothing hangs.
#[test]
fn closing_the_console_ends_the_program() {
    if on_console() {
        let renderer = Inline::new(ColorDepth::NoColor);
        let echo = Echo { last: "-".into() };
        let _ = run_on(io::stdin(), io::stderr(), echo, renderer, &mut ());
        return;
    }
    let mut console = Console::run("closing_the_console_ends_the_program", 80, 24);
    console.wait_for("80x24");
    assert!(console.close(), "it still runs");
}
