//! Text snapshots of laid-out lines, for tests, previews, and agents.
//!
//! [`to_text`] gives a plain grid that people and agents read and compare
//! cheaply; [`to_ansi`] adds colors and attributes as SGR escapes for viewing
//! in a terminal. Tests assert on what the text contains (a row, an option, a
//! width), never on a whole stored output.

use crate::render::color_code;
use crate::text::{Color, Line, Modifier, Style, grapheme_width};

#[cfg(feature = "testing")]
use std::io;
#[cfg(feature = "testing")]
use std::time::Duration;

#[cfg(feature = "testing")]
use crate::input::{
    Input, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
#[cfg(feature = "testing")]
use crate::layout::Size;
#[cfg(feature = "testing")]
use crate::render::Inline;
#[cfg(feature = "testing")]
use crate::runtime::{DEFAULT_MAX_FPS, Event, Model, Program, frame_interval};
#[cfg(feature = "testing")]
use crate::theme::ColorDepth;

/// One cell as a snapshot shows it: a symbol and its concrete look.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Cell {
    symbol: String,
    look: Look,
}

/// A style with defaults filled in, so two cells compare by what they show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Look {
    fg: Color,
    bg: Color,
    modifier: Modifier,
}

impl Look {
    const PLAIN: Self = Self {
        fg: Color::Reset,
        bg: Color::Reset,
        modifier: Modifier::empty(),
    };

    fn of(style: &Style) -> Self {
        Self {
            fg: style.fg.unwrap_or(Color::Reset),
            bg: style.bg.unwrap_or(Color::Reset),
            modifier: style.add_modifier,
        }
    }
}

/// `lines` as rows of `width` cells. A wide character takes its first cell;
/// the cells it covers are left out so it is written once.
fn grid(lines: &[Line], width: u16) -> Vec<Vec<Cell>> {
    let width = usize::from(width);
    lines
        .iter()
        .map(|line| {
            let mut row = Vec::new();
            let mut used = 0;
            for grapheme in line.styled_graphemes(&Style::new()) {
                let cells = grapheme_width(&grapheme.symbol);
                if cells == 0 {
                    continue;
                }
                if used + cells > width {
                    break;
                }
                used += cells;
                row.push(Cell {
                    symbol: grapheme.symbol.into_owned(),
                    look: Look::of(&grapheme.style),
                });
            }
            while used < width {
                row.push(Cell {
                    symbol: " ".to_owned(),
                    look: Look::PLAIN,
                });
                used += 1;
            }
            row
        })
        .collect()
}

/// The lines' characters, one row per line, without trailing spaces.
pub fn to_text(lines: &[Line], width: u16) -> String {
    let mut out = String::new();
    for (y, row) in grid(lines, width).into_iter().enumerate() {
        if y > 0 {
            out.push('\n');
        }
        let text: String = row.into_iter().map(|cell| cell.symbol).collect();
        out.push_str(text.trim_end());
    }
    out
}

/// The lines with ANSI SGR colors and attributes, for viewing in a terminal.
/// Each row starts from a reset and ends with one.
pub fn to_ansi(lines: &[Line], width: u16) -> String {
    let mut out = String::new();
    for (y, row) in grid(lines, width).into_iter().enumerate() {
        if y > 0 {
            out.push('\n');
        }
        let mut current = None;
        let mut text = String::new();
        for cell in row {
            if current != Some(cell.look) {
                text.push_str(&sgr(cell.look));
                current = Some(cell.look);
            }
            text.push_str(&cell.symbol);
        }
        out.push_str(text.trim_end());
        out.push_str("\x1b[0m");
    }
    out
}

fn sgr(look: Look) -> String {
    let mut codes = vec!["0".to_owned()];
    for (modifier, code) in [
        (Modifier::BOLD, "1"),
        (Modifier::DIM, "2"),
        (Modifier::ITALIC, "3"),
        (Modifier::UNDERLINED, "4"),
        (Modifier::REVERSED, "7"),
    ] {
        if look.modifier.contains(modifier) {
            codes.push(code.into());
        }
    }
    if look.fg != Color::Reset {
        codes.push(color_code(look.fg, false));
    }
    if look.bg != Color::Reset {
        codes.push(color_code(look.bg, true));
    }
    format!("\x1b[{}m", codes.join(";"))
}

/// How many rows the emulated terminal keeps above the screen.
#[cfg(feature = "testing")]
const SCROLLBACK_ROWS: usize = 10_000;

/// The time between frames at the runtime's default cap. A driven event lets
/// the clock run this long, so its change is drawn.
#[cfg(feature = "testing")]
fn frame() -> Duration {
    frame_interval(DEFAULT_MAX_FPS)
}

/// Runs a model on a virtual clock against an emulated terminal.
///
/// The model is driven by a [`Program`] with an [`Inline`] renderer, and every
/// byte the renderer writes is fed to a `vt100` emulator with scrollback. What
/// a user would see is read back with [`screen`](Self::screen),
/// [`scrollback`](Self::scrollback), and [`terminal_text`](Self::terminal_text).
/// Time only moves when the driver moves it, so frame requests and the frame
/// cap are exact.
///
/// The emulator does not rewrap text after a [`resize`](Self::resize); a real
/// terminal does, so tests should resize only where the text stays put.
#[cfg(feature = "testing")]
pub struct Driver<M: Model> {
    program: Program<M, Inline>,
    parser: vt100::Parser,
    size: Size,
    now: Duration,
    /// Every byte the renderer wrote, in order.
    written: Vec<u8>,
}

#[cfg(feature = "testing")]
impl<M: Model> Driver<M> {
    /// Start `model` on a `size` terminal and draw its first frame at time
    /// zero. Colors are reported as 24-bit, so the bytes exercise every style.
    pub fn new(model: M, size: Size) -> Self {
        let mut driver = Self {
            program: Program::new(model, Inline::new(ColorDepth::TrueColor), size),
            parser: vt100::Parser::new(
                size.height.try_into().expect("nonzero terminal height"),
                size.width.try_into().expect("nonzero terminal width"),
                SCROLLBACK_ROWS,
            ),
            size,
            now: Duration::ZERO,
            written: Vec::new(),
        };
        driver.draw();
        driver
    }

    /// The virtual time.
    pub fn now(&self) -> Duration {
        self.now
    }

    /// The terminal size, as the emulator has it.
    pub fn size(&self) -> Size {
        self.size
    }

    /// Deliver `event` now, then let the clock run one frame so that its
    /// change is drawn. A frame the model asked for within that time fires too.
    pub fn send(&mut self, event: Event<M::Msg>) {
        self.program.handle(event, self.now);
        self.advance(frame());
    }

    /// Deliver an input event, as [`send`](Self::send) does.
    pub fn input(&mut self, input: Input) {
        self.send(Event::Input(input));
    }

    /// Press `code` with `modifiers`.
    pub fn key(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        self.input(Input::Key(KeyEvent::new(code, modifiers)));
    }

    /// Type `text` one key at a time. A newline is Enter.
    pub fn type_text(&mut self, text: &str) {
        for ch in text.chars() {
            let code = if ch == '\n' {
                KeyCode::Enter
            } else {
                KeyCode::Char(ch)
            };
            self.key(code, KeyModifiers::NONE);
        }
    }

    /// Click the first cell of `text` where the screen shows it. Panics when it
    /// does not, with the screen.
    pub fn click(&mut self, text: &str) {
        let rows = self.screen();
        let found = rows.iter().enumerate().find_map(|(y, row)| {
            let before = &row[..row.find(text)?];
            Some((crate::text::width(before), y))
        });
        let Some((x, y)) = found else {
            panic!("the screen does not show {text:?}:\n{}", rows.join("\n"));
        };
        self.click_at(
            x.try_into().expect("a column"),
            y.try_into().expect("a row"),
        );
    }

    /// Press the main mouse button on a cell of the screen.
    pub fn click_at(&mut self, column: u16, row: u16) {
        self.input(Input::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
            hit: None,
        }));
    }

    /// Deliver pasted text as one event.
    pub fn paste(&mut self, text: &str) {
        self.input(Input::Paste(text.to_owned()));
    }

    /// Change the terminal's size, as a user resizing the window does.
    pub fn resize(&mut self, size: Size) {
        self.size = size;
        self.parser.screen_mut().set_size(
            size.height.try_into().expect("nonzero terminal height"),
            size.width.try_into().expect("nonzero terminal width"),
        );
        self.input(Input::Resize(size));
    }

    /// Move the clock to the next frame the program has due (a frame the
    /// model asked for, or a change held back by the frame cap) and draw it.
    /// False when nothing is due: the program is idle and the clock stays.
    pub fn next_frame(&mut self) -> bool {
        let Some(at) = self.due() else {
            return false;
        };
        self.now = self.now.max(at);
        self.draw();
        true
    }

    /// When the next frame is due. After quitting none is, as in `run_on`: only
    /// `finish` writes then.
    fn due(&self) -> Option<Duration> {
        let running = !self.program.quitting();
        running.then(|| self.program.next_frame_at()).flatten()
    }

    /// Move the clock forward by `by`. Each frame that falls due on the way is
    /// drawn at its own time, then the clock stops at the end and draws there.
    pub fn advance(&mut self, by: Duration) {
        let until = self.now + by;
        while let Some(at) = self.due() {
            if at > until {
                break;
            }
            self.now = self.now.max(at);
            self.draw();
        }
        self.now = until;
        self.draw();
    }

    /// The effects the model asked for since the last call, in order.
    pub fn take_effects(&mut self) -> Vec<M::Effect> {
        self.program.take_effects()
    }

    /// True once the model asked to quit.
    pub fn quitting(&self) -> bool {
        self.program.quitting()
    }

    /// The model.
    pub fn model(&self) -> &M {
        self.program.model()
    }

    /// The model, mutably.
    pub fn model_mut(&mut self) -> &mut M {
        self.program.model_mut()
    }

    /// The rows of the visible screen, each trimmed of trailing spaces.
    pub fn screen(&self) -> Vec<String> {
        self.parser
            .screen()
            .rows(0, self.size.width)
            .map(|row| row.trim_end().to_owned())
            .collect()
    }

    /// The rows that scrolled off the top, oldest first, trimmed.
    pub fn scrollback(&mut self) -> Vec<String> {
        // Reading scrollback means scrolling the emulator's view back, which
        // is a change to its state; the view is put back at the end.
        self.parser.screen_mut().set_scrollback(usize::MAX);
        let rows = self.parser.screen().scrollback();
        let mut out = Vec::with_capacity(rows);
        // At offset `k` the first visible row is scrollback row `rows - k`.
        for offset in (1..=rows).rev() {
            self.parser.screen_mut().set_scrollback(offset);
            let top = self
                .parser
                .screen()
                .rows(0, self.size.width)
                .next()
                .unwrap_or_default();
            out.push(top.trim_end().to_owned());
        }
        self.parser.screen_mut().set_scrollback(0);
        out
    }

    /// The scrollback followed by the screen, one line per row, with trailing
    /// blank rows left out. This is what a user could copy from the terminal.
    pub fn terminal_text(&mut self) -> String {
        let mut rows = self.scrollback();
        rows.extend(self.screen());
        while rows.last().is_some_and(String::is_empty) {
            rows.pop();
        }
        rows.join("\n")
    }

    /// Every byte the renderer has written so far.
    pub fn written(&self) -> &[u8] {
        &self.written
    }

    /// The program status reports written so far (see
    /// [`Model::statuses`]), each as its `key=value` pairs, oldest first.
    pub fn status_reports(&self) -> Vec<String> {
        crate::status::reports_in(&self.written)
    }

    /// Exit: write the exit status, print pending scrollback and `farewell`,
    /// then erase the live area, as [`Program::finish`] does.
    pub fn finish(&mut self, farewell: &[Line]) -> io::Result<()> {
        let mut out = Vec::new();
        self.program.finish(&mut out, farewell)?;
        self.absorb(&out);
        Ok(())
    }

    /// Draw the frame due at the current time, if any, and feed the bytes to
    /// the emulator.
    fn draw(&mut self) {
        if self.program.quitting() {
            return;
        }
        self.program.track_mouse();
        let mut out = Vec::new();
        // Writes to a vector do not fail.
        self.program
            .render(&mut out, self.now)
            .expect("writing to a vector never fails");
        self.absorb(&out);
        // Answer as a terminal does when it is asked where its cursor is.
        if out.windows(4).any(|bytes| bytes == b"\x1b[6n") {
            let (row, _) = self.parser.screen().cursor_position();
            let row = Input::CursorRow(row);
            self.program.handle(Event::Input(row), self.now);
        }
    }

    fn absorb(&mut self, bytes: &[u8]) {
        self.parser.process(bytes);
        self.written.extend_from_slice(bytes);
    }
}

/// Check that `render` lays out within every width in `widths`: each line fits
/// and something is drawn. Panics with the offending width and line.
pub fn assert_fits(
    name: &str,
    widths: impl IntoIterator<Item = u16>,
    render: impl Fn(u16) -> Vec<Line>,
) {
    for width in widths {
        let lines = render(width);
        assert!(!lines.is_empty(), "{name} at {width} drew nothing");
        for line in &lines {
            assert!(
                line.width() <= usize::from(width),
                "{name} at {width}: {} cells: {line}",
                line.width()
            );
        }
    }
}

#[cfg(all(test, feature = "testing"))]
mod driver_tests {
    use super::*;
    use crate::layout::{Block, HitId};
    use crate::runtime::Cx;

    /// Types into a line, prints lines on Enter and on request, and asks for
    /// frames. Its view shows the text and the frames seen.
    #[derive(Default)]
    struct Chat {
        text: String,
        frames: u32,
        sizes: Vec<Size>,
    }

    enum Msg {
        Print(&'static str),
        Schedule(Duration),
        Stop,
    }

    impl Model for Chat {
        type Msg = Msg;
        type Effect = String;

        fn update(&mut self, event: Event<Msg>, cx: &mut Cx<String>) {
            match event {
                Event::Input(Input::Key(KeyEvent {
                    code: KeyCode::Char(ch),
                    ..
                })) => {
                    self.text.push(ch);
                    cx.effect(format!("key {ch}"));
                }
                Event::Input(Input::Key(KeyEvent {
                    code: KeyCode::Enter,
                    ..
                })) => {
                    cx.print([Line::raw(format!("> {}", self.text))]);
                    self.text.clear();
                }
                Event::Input(Input::Resize(size)) => {
                    self.sizes.push(size);
                    cx.effect(format!("resized {}x{}", size.width, size.height));
                }
                Event::Input(Input::Paste(text)) => self.text.push_str(&text),
                Event::Input(_) => {}
                Event::Frame => self.frames += 1,
                Event::App(Msg::Print(text)) => cx.print([Line::raw(text)]),
                Event::App(Msg::Schedule(delay)) => cx.frame_in(delay),
                Event::App(Msg::Stop) => cx.quit(),
            }
        }

        fn view(&self, size: Size) -> Block {
            let mut block = Block::new(size.width);
            block.push_hit(
                format!("{} | frames {}", self.text, self.frames),
                HitId::new("line", 0),
            );
            block
        }
    }

    const SMALL: Size = Size::new(30, 5);

    /// Starts by printing a line and asking for work.
    struct Starter;

    impl Model for Starter {
        type Msg = ();
        type Effect = &'static str;

        fn init(&mut self, cx: &mut Cx<&'static str>) {
            cx.print([Line::raw("started")]);
            cx.effect("load");
        }

        fn update(&mut self, _event: Event<()>, _cx: &mut Cx<&'static str>) {}

        fn view(&self, size: Size) -> Block {
            Block::new(size.width)
        }
    }

    #[test]
    fn a_driver_starts_the_model_before_its_first_frame() {
        let mut driver = Driver::new(Starter, SMALL);
        assert_eq!(driver.take_effects(), ["load"]);
        assert_eq!(driver.screen()[0], "started");
    }

    fn driver() -> Driver<Chat> {
        Driver::new(Chat::default(), SMALL)
    }

    #[test]
    fn typing_shows_on_the_live_row_and_each_key_is_an_effect() {
        let mut driver = driver();
        driver.type_text("hi");
        assert_eq!(driver.screen()[0], "hi | frames 0");
        assert_eq!(driver.take_effects(), ["key h", "key i"]);
        assert_eq!(driver.model().text, "hi");
    }

    #[test]
    fn an_unchanged_event_writes_nothing() {
        let mut driver = driver();
        let before = driver.written().len();
        driver.input(Input::Focus(true));
        assert_eq!(driver.written().len(), before);
    }

    #[test]
    fn a_requested_frame_fires_at_its_virtual_time() {
        let mut driver = driver();
        let delay = frame() * 3;
        driver.send(Event::App(Msg::Schedule(delay)));
        // `send` ran one frame interval, which is before the frame is due.
        assert_eq!(driver.now(), frame());
        assert_eq!(driver.model().frames, 0, "not due yet");
        assert!(driver.next_frame());
        assert_eq!(driver.now(), delay, "the clock jumps to the frame");
        assert_eq!(driver.model().frames, 1);
        assert_eq!(driver.screen()[0], " | frames 1");
        assert!(!driver.next_frame(), "nothing else is due");
    }

    #[test]
    fn the_next_frame_is_a_change_held_back_by_the_frame_cap() {
        let mut driver = driver();
        driver.model_mut().text = "changed".into();
        assert!(driver.next_frame());
        assert_eq!(driver.now(), frame(), "one frame after the first draw");
        assert_eq!(driver.screen()[0], "changed | frames 0");
        assert!(!driver.next_frame());
    }

    #[test]
    fn printed_lines_go_to_scrollback_in_order_above_the_live_row() {
        let mut driver = Driver::new(Chat::default(), Size::new(30, 3));
        for word in ["one", "two", "three", "four"] {
            driver.send(Event::App(Msg::Print(word)));
        }
        driver.type_text("live");
        // Three rows: the two oldest lines scrolled off, the rest and the live
        // row are on screen.
        assert_eq!(driver.scrollback(), ["one", "two"]);
        assert_eq!(driver.screen()[..3], ["three", "four", "live | frames 0"]);
        assert_eq!(
            driver.terminal_text(),
            "one\ntwo\nthree\nfour\nlive | frames 0"
        );
    }

    /// More lines scroll off than the screen is tall; all come back in order,
    /// and reading them leaves the screen as it was.
    #[test]
    fn scrollback_longer_than_the_screen_reads_back_whole() {
        let mut driver = Driver::new(Chat::default(), Size::new(30, 3));
        let words = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"];
        for word in words {
            driver.send(Event::App(Msg::Print(word)));
        }
        driver.type_text("live");
        assert_eq!(driver.scrollback(), words[..8]);
        assert_eq!(driver.screen(), ["i", "j", "live | frames 0"]);
        assert_eq!(driver.scrollback(), words[..8], "a second read is the same");
    }

    #[test]
    fn a_resize_reaches_the_model_and_the_screen_takes_the_new_width() {
        let mut driver = driver();
        driver.resize(Size::new(12, 5));
        assert_eq!(driver.take_effects(), ["resized 12x5"]);
        assert_eq!(driver.model().sizes, [Size::new(12, 5)]);
        driver.type_text("abcdefghijklmnop");
        assert_eq!(driver.size(), Size::new(12, 5));
        assert_eq!(driver.screen()[0].len(), 12);
    }

    #[test]
    fn quitting_is_reported_and_finish_keeps_the_conversation_and_clears_the_live_area() {
        let mut driver = driver();
        driver.send(Event::App(Msg::Print("kept")));
        driver.send(Event::App(Msg::Stop));
        assert!(driver.quitting());
        driver
            .finish(&[Line::raw("bye")])
            .expect("writing to a vector never fails");
        assert_eq!(driver.terminal_text(), "kept\nbye");
        assert_eq!(driver.screen()[0], "kept");
        assert!(driver.screen()[2..].iter().all(String::is_empty));
    }

    #[test]
    fn an_idle_program_has_no_next_frame_and_the_clock_stays() {
        let mut driver = driver();
        let before = driver.written().len();
        assert!(!driver.next_frame());
        assert_eq!(driver.now(), Duration::ZERO);
        assert_eq!(driver.model().frames, 0);
        assert_eq!(driver.written().len(), before, "nothing was drawn");
    }

    /// Reports `working` while its text is not empty, otherwise `idle`, and
    /// `clear` on exit.
    struct Reporter(Chat);

    impl Model for Reporter {
        type Msg = Msg;
        type Effect = String;

        fn update(&mut self, event: Event<Msg>, cx: &mut Cx<String>) {
            self.0.update(event, cx);
        }

        fn view(&self, size: Size) -> Block {
            self.0.view(size)
        }

        fn statuses(&self) -> Vec<crate::status::ProgramStatus> {
            use crate::status::{ProgramStatus, State};
            let state = if self.0.text.is_empty() {
                State::Idle
            } else {
                State::Working
            };
            vec![ProgramStatus::new(state)]
        }

        fn exit_status(&self) -> Option<crate::status::ProgramStatus> {
            Some(crate::status::ProgramStatus::new(
                crate::status::State::Clear,
            ))
        }
    }

    #[test]
    fn status_reports_are_read_back_in_the_order_written() {
        let mut driver = Driver::new(Reporter(Chat::default()), SMALL);
        driver.type_text("abc");
        assert!(!driver.next_frame(), "the reports went out with the keys");
        driver.finish(&[]).expect("writing to a vector never fails");
        assert_eq!(
            driver.status_reports(),
            ["state=idle", "state=working", "state=clear"]
        );
        assert_eq!(driver.screen()[0], "", "reports draw nothing");
    }

    #[test]
    fn a_paste_is_one_event_that_the_model_takes_whole() {
        let mut driver = driver();
        driver.paste("pasted text");
        assert_eq!(driver.model().text, "pasted text");
        assert_eq!(driver.screen()[0], "pasted text | frames 0");
        assert!(driver.take_effects().is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::Span;

    #[test]
    fn wide_characters_are_written_once_and_trailing_spaces_are_trimmed() {
        let lines = [Line::raw("界a"), Line::raw("b")];
        assert_eq!(to_text(&lines, 8), "界a\nb");
    }

    #[test]
    fn ansi_output_switches_styles_and_resets_each_line() {
        let lines = [Line::from(Span::styled(
            "ok",
            Style::new().fg(Color::Green),
        ))];
        let ansi = to_ansi(&lines, 4);
        assert_eq!(ansi, "\x1b[0;32mok\x1b[0m\x1b[0m");
    }

    #[test]
    fn bright_indexed_and_rgb_colors_use_their_sgr_forms() {
        assert_eq!(color_code(Color::DarkGray, false), "90");
        assert_eq!(color_code(Color::White, true), "107");
        assert_eq!(color_code(Color::Indexed(203), false), "38;5;203");
        assert_eq!(color_code(Color::Rgb(1, 2, 3), true), "48;2;1;2;3");
        assert_eq!(color_code(Color::Reset, false), "39");
    }

    #[test]
    fn assert_fits_accepts_lines_within_the_width() {
        assert_fits("word", 1..=10, |width| {
            crate::layout::wrap(&[Span::raw("hello world")], usize::from(width))
        });
    }

    #[test]
    #[should_panic(expected = "too-wide at 3")]
    fn assert_fits_names_the_width_that_overflows() {
        assert_fits("too-wide", [3], |_| vec![Line::raw("abcd")]);
    }
}
