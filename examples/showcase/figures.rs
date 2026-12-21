//! The README's pictures of this showcase, drawn from the running model: a film
//! of a visit, and single screens. `make figures` writes them.

use std::io;
use std::path::Path;
use std::time::Duration;

use termui::input::{KeyCode, KeyModifiers};
use termui::layout::{Block, Size};
use termui::runtime::{Event, Model};
use termui::testing::Driver;
use termui::text::Style;
use termui::theme::{Background, ColorDepth, Colors};

use super::look::Look;
use super::{App, Msg, PRINTED, designed};

#[path = "../support/svg.rs"]
mod svg;

const SIZE: Size = Size {
    width: 80,
    height: 24,
};

const fn ms(time: u64) -> Duration {
    Duration::from_millis(time)
}

/// Someone at the keyboard, filmed.
struct Visit {
    driver: Driver<App>,
    frames: Vec<(Block, Duration)>,
}

impl Visit {
    fn new(background: Background) -> Self {
        let colors = Colors {
            depth: ColorDepth::TrueColor,
            background,
        };
        Self {
            driver: Driver::new(App::new(colors), SIZE),
            frames: Vec::new(),
        }
    }

    fn block(&self) -> Block {
        self.driver.model().view(SIZE)
    }

    /// Hold what is on the screen for `time`.
    fn hold(&mut self, time: Duration) {
        self.frames.push((self.block(), time));
        self.driver.advance(time);
    }

    fn press(&mut self, code: KeyCode) {
        self.driver.key(code, KeyModifiers::NONE);
    }

    fn ctrl(&mut self, letter: char) {
        self.driver
            .key(KeyCode::Char(letter), KeyModifiers::CONTROL);
    }

    fn type_slowly(&mut self, text: &str) {
        for ch in text.chars() {
            self.press(KeyCode::Char(ch));
            self.hold(ms(110));
        }
    }

    /// From the opening screen into section number `section`.
    fn open(&mut self, section: usize) {
        for _ in 0..section {
            self.press(KeyCode::Down);
        }
        self.press(KeyCode::Enter);
    }

    fn fill_in_form(&mut self) {
        self.open(1);
        self.press(KeyCode::Enter);
        self.driver.type_text("Bad deploy");
        self.press(KeyCode::Tab);
    }

    fn ask_question(&mut self) {
        self.fill_in_form();
        self.press(KeyCode::BackTab);
        self.press(KeyCode::BackTab);
        self.press(KeyCode::Enter);
        self.driver.advance(ms(600));
    }
}

/// The film. Returns the frames, and which one to show without motion.
fn tour(background: Background) -> (Vec<(Block, Duration)>, usize) {
    let mut visit = Visit::new(background);
    visit.hold(ms(1600));
    visit.press(KeyCode::Enter);
    visit.hold(ms(2600));
    visit.press(KeyCode::Right);
    visit.hold(ms(3600));
    let designed = visit.frames.len() - 1;

    visit.press(KeyCode::Esc);
    visit.hold(ms(500));
    visit.press(KeyCode::Down);
    visit.hold(ms(500));
    visit.press(KeyCode::Enter);
    visit.hold(ms(1100));
    visit.type_slowly("ord");
    visit.hold(ms(500));
    visit.press(KeyCode::Enter);
    visit.hold(ms(500));
    visit.type_slowly("Bad deploy");
    visit.press(KeyCode::Tab);
    visit.hold(ms(500));
    visit.press(KeyCode::Right);
    visit.hold(ms(700));
    for _ in 0..3 {
        visit.press(KeyCode::Tab);
        visit.hold(ms(250));
    }
    visit.press(KeyCode::Enter);
    visit.hold(ms(1500));
    visit.press(KeyCode::Down);
    visit.hold(ms(900));
    visit.press(KeyCode::Enter);
    for percent in (0..=100).step_by(5) {
        // The film is quicker than the work it shows.
        visit.driver.advance(ms(700));
        let news = Msg::Copied { run: 1, percent };
        visit.driver.send(Event::App(news));
        visit.hold(ms(if percent == 100 { 2400 } else { 160 }));
    }

    for _ in 0..2 {
        visit.press(KeyCode::Esc);
    }
    visit.press(KeyCode::Down);
    visit.press(KeyCode::Enter);
    visit.press(KeyCode::Tab);
    visit.hold(ms(900));
    for _ in 1..Look::BRANDS.len() {
        visit.press(KeyCode::Right);
        visit.hold(ms(900));
    }
    visit.ctrl('l');
    visit.hold(ms(1800));
    (visit.frames, designed)
}

/// One screen, reached by a visitor.
fn screen(background: Background, go: impl FnOnce(&mut Visit)) -> Block {
    let mut visit = Visit::new(background);
    go(&mut visit);
    visit.block()
}

pub(crate) fn draw(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for (look, background) in [("dark", Background::Dark), ("light", Background::Light)] {
        let theme = Visit::new(background).driver.model().theme.clone();
        let mut printed = Block::text(60, PRINTED, Style::new());
        let designed = designed(&theme, 60);
        printed = printed.with_height(designed.height());
        for (name, block) in [
            ("printed", printed),
            ("designed", designed),
            ("form", screen(background, Visit::fill_in_form)),
            ("question", screen(background, Visit::ask_question)),
            (
                "table",
                screen(background, |visit| {
                    visit.open(3);
                    visit.press(KeyCode::Right);
                    visit.press(KeyCode::Right);
                    visit.press(KeyCode::Char('s'));
                    visit.press(KeyCode::Down);
                    visit.press(KeyCode::Down);
                    visit.driver.advance(ms(3000));
                }),
            ),
            (
                "yours",
                screen(background, |visit| {
                    visit.ctrl('r');
                    visit.open(2);
                    visit.press(KeyCode::Tab);
                }),
            ),
        ] {
            let file = dir.join(format!("showcase-{name}-{look}.svg"));
            std::fs::write(file, svg::still(&block, background))?;
        }
    }
    let (frames, still_at) = tour(Background::Dark);
    let film = svg::film(&frames, still_at, Background::Dark);
    std::fs::write(dir.join("tour.svg"), film)
}
