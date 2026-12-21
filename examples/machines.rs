//! A small, complete command: pick a machine, confirm, watch it being deleted,
//! and leave a report in the scrollback. The machines are made up.
//!
//! ```sh
//! cargo run --example machines
//! ```
//!
//! Copy it to start a program. The model draws and decides; the host does the
//! slow work on a thread and sends back progress.

use std::io;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

use termui::input::{Input, KeyCode, KeyEvent, KeyModifiers};
use termui::layout::{Block, Size, columns};
use termui::render::Inline;
use termui::runtime::{Cx, Event, Host, Model, run_on};
use termui::term::detect_colors;
use termui::text::{Line, Span, Style};
use termui::theme::{Colors, Theme, ThemeError, ThemeSet, Tone};
use termui::widgets::Handled;
use termui::widgets::band::Band;
use termui::widgets::card::Card;
use termui::widgets::choice::{Choice, ChoiceAction};
use termui::widgets::filter_list::{FilterAction, FilterList};
use termui::widgets::list::{Item, Row};
use termui::widgets::report::Report;
use termui::widgets::screen::Screen;
use termui::widgets::steps::Steps;

const MACHINES: [(&str, &str); 4] = [
    ("api-refactor", "running"),
    ("docs-preview", "stopped"),
    ("flaky-tests", "running"),
    ("kernel-bisect", "running"),
];
const STEPS: [&str; 2] = ["Power off", "Erase the disk"];
const LIST_ROWS: u16 = 10;

enum Stage {
    Pick,
    /// The first answer is the safe one, and no digit answers.
    Ask(usize, Choice),
    Work(usize, Steps),
}

struct App {
    theme: Theme,
    list: FilterList,
    stage: Stage,
}

/// What the host tells the app.
enum Msg {
    StepDone,
}

/// What the app asks the host for.
#[derive(Debug, PartialEq)]
enum Effect {
    Delete(usize),
}

impl App {
    fn new(theme: Theme) -> Self {
        let rows = MACHINES.map(|(name, _)| Row::Item(Item::new(name)));
        Self {
            theme,
            list: FilterList::new(rows.to_vec()),
            stage: Stage::Pick,
        }
    }

    fn key(&mut self, key: KeyEvent, cx: &mut Cx<Effect>) {
        if key.is(KeyCode::Char('c'), KeyModifiers::CONTROL) {
            if let Stage::Work(machine, _) = &self.stage {
                let report = Report::stopped(format!("Stopped watching {}", MACHINES[*machine].0));
                cx.print(report.lines(&self.theme, cx.size().width));
            }
            return cx.quit();
        }
        match &mut self.stage {
            Stage::Pick => match self.list.handle(key, usize::from(LIST_ROWS)) {
                Handled::Action(FilterAction::Chosen(machine)) => {
                    let options = vec!["Keep it".into(), "Delete machine and disk".into()];
                    let ask = Choice::new(MACHINES[machine].0, options).numbered(false);
                    self.stage = Stage::Ask(machine, ask);
                }
                Handled::Action(FilterAction::Back) => cx.quit(),
                Handled::Consumed | Handled::Ignored => {}
            },
            Stage::Ask(machine, ask) => match ask.handle(key) {
                Handled::Action(ChoiceAction::Chose(1)) => {
                    cx.effect(Effect::Delete(*machine));
                    self.stage = Stage::Work(*machine, Steps::new(STEPS, cx.now()));
                    self.animate(cx);
                }
                Handled::Action(_) => self.stage = Stage::Pick,
                Handled::Consumed | Handled::Ignored => {}
            },
            Stage::Work(..) => {}
        }
    }

    /// Ask for the next frame while something is moving.
    fn animate(&self, cx: &mut Cx<Effect>) {
        if let Stage::Work(_, steps) = &self.stage
            && let Some(delay) = steps.next_frame_in(&self.theme, cx.now())
        {
            cx.frame_in(delay);
        }
    }

    fn view_at(&self, size: Size, now: Duration) -> Block {
        let (theme, width) = (&self.theme, size.width);
        let (band, body, keys) = match &self.stage {
            Stage::Pick => (
                Band::new("machines").meta(format!("{} machines", MACHINES.len())),
                self.list.render_with(theme, width, LIST_ROWS, |row, _| {
                    let (_, state) = MACHINES[row.index];
                    let style = match state {
                        "running" => theme.success.clone(),
                        _ => theme.muted.clone(),
                    };
                    let state = Span::styled(state, style);
                    columns([(row.label(theme).into(), 14), (Line::from(state), 7)])
                }),
                vec![("↑↓", "move"), ("enter", "delete"), ("esc", "quit")],
            ),
            Stage::Ask(_, ask) => (
                Band::new("machines delete").tone(Tone::Danger),
                Card::new()
                    .title(ask.title.clone())
                    .render(theme, width.min(76), |inner| {
                        let warning = "Erases its disk. This can't be undone.";
                        let mut body = Block::text(inner, warning, Style::new());
                        body.push("");
                        body.append(ask.render_options(theme, inner));
                        body
                    }),
                vec![("↑↓", "move"), ("enter", "choose"), ("esc", "keep it")],
            ),
            Stage::Work(machine, steps) => (
                Band::new("machines delete")
                    .meta(MACHINES[*machine].0)
                    .tone(Tone::Danger),
                steps.render(theme, width, now),
                vec![("ctrl+c", "stop watching")],
            ),
        };
        Screen::new(band).body(body).keys(keys).render(theme, size)
    }
}

/// The app and the time of its last event, which its spinner is drawn at.
struct Timed {
    app: App,
    now: Duration,
}

impl Model for Timed {
    type Msg = Msg;
    type Effect = Effect;

    fn update(&mut self, event: Event<Msg>, cx: &mut Cx<Effect>) {
        self.now = cx.now();
        match event {
            Event::Input(Input::Key(key)) => self.app.key(key, cx),
            Event::App(Msg::StepDone) => {
                if let Stage::Work(machine, steps) = &mut self.app.stage {
                    steps.complete(cx.now());
                    if steps.current().is_none() {
                        let report = Report::done(format!("Deleted {}", MACHINES[*machine].0));
                        cx.print(report.lines(&self.app.theme, cx.size().width));
                        cx.quit();
                    }
                }
            }
            Event::Frame | Event::Input(_) => {}
        }
        self.app.animate(cx);
    }

    fn view(&self, size: Size) -> Block {
        self.app.view_at(size, self.now)
    }
}

/// Carries out effects. This one only pretends to work.
struct Pretend;

impl Host<Timed> for Pretend {
    fn perform(&mut self, Effect::Delete(_): Effect, send: &Sender<Msg>) {
        let send = send.clone();
        thread::spawn(move || {
            for _ in STEPS {
                thread::sleep(Duration::from_millis(1500));
                // The program quit first; nobody is waiting for the news.
                let _ = send.send(Msg::StepDone);
            }
        });
    }
}

fn theme(colors: Colors) -> Result<Theme, ThemeError> {
    let mut themes = ThemeSet::builtin();
    themes.add_str(include_str!("brand.toml"), "brand.toml")?;
    themes.spec("machines")?.theme(colors)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let colors = detect_colors();
    let model = Timed {
        app: App::new(theme(colors)?),
        now: Duration::ZERO,
    };
    let renderer = Inline::new(colors.depth).with_cursor(true);
    // Drawing on standard error keeps a piped standard output clean.
    run_on(io::stdin(), io::stderr(), model, renderer, &mut Pretend)?;
    Ok(())
}

#[cfg(all(test, feature = "testing"))]
mod tests {
    use super::*;
    use termui::testing::Driver;

    fn driver() -> Driver<Timed> {
        let app = App::new(theme(Colors::default()).unwrap());
        let now = Duration::ZERO;
        Driver::new(Timed { app, now }, Size::new(60, 20))
    }

    #[test]
    fn pressing_enter_twice_deletes_nothing() {
        let mut driver = driver();
        driver.key(KeyCode::Enter, KeyModifiers::NONE);
        driver.key(KeyCode::Enter, KeyModifiers::NONE);
        assert!(driver.take_effects().is_empty());
        assert!(!driver.quitting());
    }

    #[test]
    fn a_confirmed_machine_is_deleted_and_reported() {
        let mut driver = driver();
        driver.type_text("krn");
        driver.key(KeyCode::Enter, KeyModifiers::NONE);
        driver.key(KeyCode::Down, KeyModifiers::NONE);
        driver.key(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(driver.take_effects(), [Effect::Delete(3)]);
        for _ in STEPS {
            driver.send(Event::App(Msg::StepDone));
        }
        assert!(driver.quitting());
        driver.finish(&[]).unwrap();
        let text = driver.terminal_text();
        assert!(text.contains("✓ Deleted kernel-bisect"), "{text}");
    }
}
