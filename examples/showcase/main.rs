//! A tour of termui-kit for someone deciding whether to use it: the same output
//! with and without design, one whole flow, the look with your own color, and
//! every widget. All the data is made up and nothing real is touched.
//!
//! ```sh
//! cargo run --example showcase
//! ```

#[cfg(feature = "testing")]
mod figures;
mod live;
mod look;
mod parts;
mod restore;
#[cfg(all(test, feature = "testing"))]
mod tests;
mod yours;

use std::io::{self, IsTerminal};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

use termui::input::{Input, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEventKind};
use termui::keys::key_line;
use termui::layout::{Block, HitId, Size};
use termui::markdown;
use termui::render::Inline;
use termui::runtime::{Cx, Event, Host, Model, run_on};
use termui::term::detect_colors;
use termui::text::{Line, Style};
use termui::theme::{Colors, Theme, Tone};
use termui::widgets::Handled;
use termui::widgets::band::Band;
use termui::widgets::card::{Card, dialog, dialog_width, over};
use termui::widgets::choice::{Choice, ChoiceAction};
use termui::widgets::layers::Layers;
use termui::widgets::list::{Item, List, Row};
use termui::widgets::meter::Meter;
use termui::widgets::report::Report;
use termui::widgets::screen::Screen;
use termui::widgets::steps::Steps;
use termui::widgets::tabs::Tabs;

use look::{Look, look_keys};
use parts::Parts;
use restore::{Next, Restore};
use yours::Yours;

/// Rows of a screen's body, the same on every screen so that nothing jumps.
/// With the band, the keys, and space around them it fills a 24-row terminal.
const BODY: u16 = 18;
/// Forms and prose stop here; wider is harder to read.
const READABLE: u16 = 92;

const LOGO: [&str; 2] = ["▀█▀ █▀▀ █▀█ █▀▄▀█ █ █ █", " █  ██▄ █▀▄ █ ▀ █ █▄█ █"];
const SECTIONS: [(&str, &str); 4] = [
    (
        "See the difference",
        "The same output twice: printed, and designed.",
    ),
    (
        "Try a real one",
        "Restore a database, from picking it to the report. All pretend.",
    ),
    (
        "Make it yours",
        "Your color and your theme, on light, dark, and few colors.",
    ),
    (
        "Browse the parts",
        "Every widget you would build with, ready to try.",
    ),
];

enum Place {
    Home,
    Difference(Tabs),
    Restore(Box<Restore>),
    Yours(Box<Yours>),
    Parts(Box<Parts>),
}

/// What opens over a screen and takes the keys until it closes.
enum Layer {
    /// The one question that would destroy something.
    Replace(Choice),
    ThemeFile,
}

/// What the host tells the app.
#[derive(Debug)]
enum Msg {
    /// How much of restore number `run` is done.
    Copied { run: u32, percent: u32 },
}

/// What the app asks the host for.
#[derive(Debug, PartialEq)]
enum Effect {
    Restore { run: u32 },
}

type Keys = Vec<(&'static str, &'static str)>;

/// One screen before it is framed.
struct View {
    band: Band,
    body: Block,
    keys: Keys,
}

struct App {
    look: Look,
    theme: Theme,
    menu: List,
    place: Place,
    layers: Layers<Layer>,
    /// Printed on the way out, so they stay in the scrollback.
    reports: Vec<Report>,
    runs: u32,
    mouse: bool,
    /// The time of the last event, which moving parts are drawn at.
    now: Duration,
}

impl App {
    fn new(terminal: Colors) -> Self {
        let look = Look::new(terminal);
        let rows = SECTIONS.map(|(name, _)| Row::Item(Item::new(name)));
        Self {
            theme: look.resolve().expect("the first look is valid"),
            look,
            menu: List::new(rows.to_vec()),
            place: Place::Home,
            layers: Layers::new(),
            reports: Vec::new(),
            runs: 0,
            mouse: false,
            now: Duration::ZERO,
        }
    }

    fn open(&mut self, section: usize) {
        self.place = match section {
            0 => {
                let mut tabs = Tabs::new(vec!["Printed".into(), "Designed".into()]);
                tabs.focused = true;
                Place::Difference(tabs)
            }
            1 => Place::Restore(Box::new(Restore::new())),
            2 => Place::Yours(Box::new(Yours::new(&self.look))),
            _ => Place::Parts(Box::new(Parts::new(self.now))),
        };
    }

    fn key(&mut self, key: KeyEvent, cx: &mut Cx<Effect>) {
        if key.is(KeyCode::Char('c'), KeyModifiers::CONTROL) {
            return self.leave(cx);
        }
        if let Some(&command) = look_keys().command(&key) {
            if command == look::LookKey::Mouse {
                self.mouse = !self.mouse;
            }
            self.look.change(command);
            return self.restyle();
        }
        if !self.layers.is_empty() {
            if self.layers.admit_key(cx.now()) {
                self.layer_key(key, cx);
            }
            return;
        }
        if key.is(KeyCode::Esc, KeyModifiers::NONE) {
            return self.back(cx);
        }
        self.input(&Input::Key(key), cx);
    }

    /// The screen has the keyboard and the mouse.
    fn input(&mut self, input: &Input, cx: &mut Cx<Effect>) {
        match &mut self.place {
            Place::Home => {
                let section = match input {
                    Input::Key(key) => match self.menu.handle(*key, SECTIONS.len()) {
                        Handled::Action(section) => Some(section),
                        _ => None,
                    },
                    _ if self.menu.select_at(clicked(input)) => self.menu.selected(),
                    _ => None,
                };
                if let Some(section) = section {
                    self.open(section);
                }
            }
            Place::Difference(tabs) => {
                match input {
                    Input::Key(key) => tabs.handle(*key),
                    _ => tabs.click(clicked(input)),
                };
            }
            Place::Restore(restore) => {
                let next = restore.input(input);
                self.follow(next, cx);
            }
            Place::Yours(yours) => {
                let show_file = yours.input(input, &mut self.look);
                self.restyle();
                if show_file {
                    self.layers.push(Layer::ThemeFile);
                }
            }
            Place::Parts(parts) => parts.input(input, &self.theme, cx),
        }
    }

    /// The top layer has the keyboard.
    fn layer_key(&mut self, key: KeyEvent, cx: &mut Cx<Effect>) {
        let answer = match self.layers.top_mut() {
            Some(Layer::Replace(ask)) => ask.handle(key),
            _ if matches!(key.code, KeyCode::Enter | KeyCode::Esc) => {
                Handled::Action(ChoiceAction::Dismissed)
            }
            _ => Handled::Ignored,
        };
        self.answer(answer, cx);
    }

    fn answer(&mut self, answer: Handled<ChoiceAction>, cx: &mut Cx<Effect>) {
        let Handled::Action(answer) = answer else {
            return;
        };
        self.layers.pop(cx.now());
        if let (Place::Restore(restore), ChoiceAction::Chose(1)) = (&mut self.place, answer) {
            self.runs += 1;
            restore.start(self.runs, cx.now());
            cx.effect(Effect::Restore { run: self.runs });
        }
    }

    fn follow(&mut self, next: Next, cx: &mut Cx<Effect>) {
        match next {
            Next::Stay => {}
            Next::Home => self.place = Place::Home,
            Next::Ask(question) => {
                self.layers
                    .push_with_grace("replace", Layer::Replace(question), cx.now());
            }
        }
    }

    /// Resolve the look again and show its settings where they can be edited.
    fn restyle(&mut self) {
        self.theme = self.look.resolve().expect("every look is valid");
        if let Place::Yours(yours) = &mut self.place {
            yours.follow(&self.look);
        }
    }

    /// Esc: one step back, and out from the opening screen.
    fn back(&mut self, cx: &mut Cx<Effect>) {
        match &mut self.place {
            Place::Home => self.leave(cx),
            Place::Restore(restore) => {
                self.reports.extend(restore.report());
                if !restore.back() {
                    self.place = Place::Home;
                }
            }
            _ => self.place = Place::Home,
        }
    }

    /// Print what should outlive the program, then quit.
    fn leave(&mut self, cx: &mut Cx<Effect>) {
        let width = cx.size().width;
        if let Place::Restore(restore) = &self.place {
            self.reports.extend(restore.report());
        }
        for report in &self.reports {
            cx.print(report.lines(&self.theme, width));
        }
        if self.look.toml() != Look::new(self.look.terminal).toml() {
            let file = format!("Your look, as `my-cli.toml`:\n```\n{}```", self.look.toml());
            cx.print(markdown::render(&self.theme, &file, width.into()));
            cx.print([Line::default()]);
        }
        let goodbye = Report::connected("Start your own with termui-kit")
            .next("https://github.com/patrickglass/termui-kit/blob/main/docs/start-a-cli.md");
        cx.print(goodbye.lines(&self.theme, width));
        cx.quit();
    }

    fn view_home(&self, width: u16) -> View {
        let theme = &self.theme;
        let detail = SECTIONS[self.menu.selected().unwrap_or(0)].1;
        let menu_width = if width >= 96 { 44 } else { width };
        let mut menu = Block::from_lines(menu_width, LOGO.map(|row| theme.faded(Tone::Calm, row)));
        menu.push("");
        menu.append(Block::text(
            menu_width,
            "Terminal programs people like to use.",
            Style::new(),
        ));
        menu.push("");
        menu.append(self.menu.render(theme, menu_width, BODY));
        menu.push("");
        menu.append(Block::text(menu_width, detail, &theme.muted));
        let body = if width >= 96 {
            Block::row([menu, example(theme, width - 48)], 4)
        } else {
            menu
        };
        View {
            band: Band::new("termui-kit"),
            body,
            keys: vec![("↑↓", "move"), ("enter", "open"), ("esc", "quit")],
        }
    }

    fn view_difference(&self, tabs: &Tabs, width: u16) -> View {
        let theme = &self.theme;
        let width = width.min(READABLE);
        let (example, caption) = if tabs.current() == 0 {
            (
                Block::text(width, PRINTED, Style::new()),
                "It is all there. Now find what went wrong, and press →.",
            )
        } else {
            (
                designed(theme, width),
                "Same facts. Now you know what to do.",
            )
        };
        let mut body = tabs.render(theme, width);
        body.push("");
        body.append(example);
        body.push("");
        body.append(Block::text(width, caption, &theme.muted));
        View {
            band: Band::new("termui-kit difference"),
            body,
            keys: vec![("←→", "compare"), ("esc", "back")],
        }
    }

    /// Band, body, the look, keys: every screen has these in the same rows.
    fn frame(&self, size: Size) -> Block {
        let (theme, width) = (&self.theme, size.width);
        let view = match &self.place {
            Place::Home => self.view_home(width),
            Place::Difference(tabs) => self.view_difference(tabs, width),
            Place::Restore(restore) => restore.view(theme, width, self.now),
            Place::Yours(yours) => yours.view(theme, &self.look, width),
            Place::Parts(parts) => parts.view(theme, width, self.now),
        };
        let (band, body, keys) = match self.layers.top() {
            None => (view.band, view.body, view.keys),
            Some(layer) => self.view_layer(layer, view),
        };
        let settings = self.look.settings(self.mouse);
        let settings = settings.iter().map(|(key, now)| (*key, now.as_str()));
        let screen = Screen::new(band)
            .body(body)
            .rows(BODY)
            .footer(key_line(theme, width, settings))
            .keys(keys)
            .render(theme, size);
        match self.look.page() {
            Some(page) => screen.filled(page),
            None => screen,
        }
    }

    fn view_layer(&self, layer: &Layer, under: View) -> (Band, Block, Keys) {
        let theme = &self.theme;
        let base = under.body.with_height(BODY);
        let cells = dialog_width(base.width());
        match layer {
            Layer::Replace(ask) => {
                let card = dialog(theme, Some(&ask.title), cells, |inner| {
                    let warning = "Everything written since the snapshot is lost for good.";
                    let mut body = Block::text(inner, warning, Style::new());
                    body.push("");
                    body.append(ask.render_options(theme, inner));
                    body
                });
                let keys = vec![("↑↓", "move"), ("enter", "choose"), ("esc", "keep it")];
                (under.band.tone(Tone::Danger), over(base, card), keys)
            }
            Layer::ThemeFile => {
                let card = dialog(theme, Some("my-cli.toml"), cells, |inner| {
                    let file = format!("```\n{}```", self.look.toml());
                    Block::from_lines(inner, markdown::render(theme, &file, inner.into()))
                });
                let keys = vec![("esc", "close")];
                (under.band, over(base, card), keys)
            }
        }
    }
}

impl Model for App {
    type Msg = Msg;
    type Effect = Effect;

    fn update(&mut self, event: Event<Msg>, cx: &mut Cx<Effect>) {
        self.now = cx.now();
        match event {
            Event::Input(Input::Key(key)) => self.key(key, cx),
            Event::Input(input) => {
                if self.layers.is_empty() {
                    self.input(&input, cx);
                } else if let Some(Layer::Replace(ask)) = self.layers.top_mut() {
                    let answer = ask.click(clicked(&input));
                    self.answer(answer, cx);
                }
            }
            Event::App(Msg::Copied { run, percent }) => {
                if let Place::Restore(restore) = &mut self.place {
                    restore.copied(run, percent, cx.now());
                }
            }
            Event::Frame => {}
        }
        if let Place::Parts(parts) = &mut self.place {
            parts.follow(&self.theme, self.now);
        }
        let next = match &self.place {
            Place::Restore(restore) => restore.next_frame_in(&self.theme, self.now),
            Place::Parts(parts) => parts.next_frame_in(&self.theme, self.now),
            _ => None,
        };
        if let Some(delay) = next {
            cx.frame_in(delay);
        }
    }

    fn view(&self, size: Size) -> Block {
        self.frame(size)
    }

    fn mouse(&self) -> bool {
        self.mouse
    }
}

const PRINTED: &str = "\
deploying checkout-api to production
[INFO] building image checkout-api:3.2.0
[INFO] build finished in 41s
[INFO] pushing image
[INFO] push finished in 9s
[INFO] starting 3 replicas
[WARN] memory usage 7.4 GiB of 8 GiB
[INFO] cpu usage 31% of 4 cores
[ERROR] replica 3: port 8080 did not open in 90s
deploy finished with errors
exit status 1";

/// A failed deploy as a program would show it: [`PRINTED`], designed.
fn designed(theme: &Theme, width: u16) -> Block {
    let at = Duration::from_secs;
    let mut steps = Steps::new(["Build the image", "Push it", "Start 3 replicas"], at(0));
    steps.complete(at(41));
    steps.complete(at(50));
    steps.fail(at(140));
    let report = Report::failed("Replica 3 did not start")
        .why("Port 8080 did not open in 90 seconds. Memory is nearly full.")
        .next("your-cli logs checkout-api --replica 3");
    let mut block = Band::new("deploy checkout-api")
        .meta("production")
        .render(theme, width);
    block.push("");
    block.append(steps.render(theme, width, at(140)));
    block.push("");
    for meter in [
        Meter::new("CPU", 31.0, 100.0).text("31% of 4 cores"),
        Meter::new("Memory", 7.4, 8.0).text("7.4 of 8 GiB"),
    ] {
        block.push(meter.label_width(6).line(theme, width));
    }
    block.push("");
    block.append(report.render(theme, width));
    block
}

/// [`designed`] in a box beside something else, on a wide terminal.
fn example(theme: &Theme, room: u16) -> Block {
    Card::new().render(theme, room.min(84), |inner| designed(theme, inner))
}

/// What a click of the main button landed on, if `input` is one.
fn clicked(input: &Input) -> Option<HitId> {
    match input {
        Input::Mouse(mouse) if mouse.kind == MouseEventKind::Down(MouseButton::Left) => mouse.hit,
        _ => None,
    }
}

/// Carries out effects. The restore is only a thread that counts.
struct Pretend;

impl Host<App> for Pretend {
    fn perform(&mut self, effect: Effect, send: &Sender<Msg>) {
        let Effect::Restore { run } = effect;
        let send = send.clone();
        thread::spawn(move || {
            for percent in 1..=100 {
                thread::sleep(Duration::from_millis(70));
                // The program quit first; nobody is waiting for the news.
                let _ = send.send(Msg::Copied { run, percent });
            }
        });
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(feature = "testing")]
    if let [flag, dir] = &std::env::args().skip(1).collect::<Vec<_>>()[..]
        && flag == "--figures"
    {
        return Ok(figures::draw(std::path::Path::new(dir))?);
    }
    if !(io::stdin().is_terminal() && io::stderr().is_terminal()) {
        return Err("the showcase is a tour to look at; run it in a terminal".into());
    }
    let colors = detect_colors();
    let renderer = Inline::new(colors.depth).with_cursor(true);
    run_on(
        io::stdin(),
        io::stderr(),
        App::new(colors),
        renderer,
        &mut Pretend,
    )?;
    Ok(())
}
