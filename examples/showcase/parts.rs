//! Every widget, a page at a time, live.

use std::time::Duration;

use termui::input::{Input, KeyCode, KeyModifiers};
use termui::keys::{help_line, help_table};
use termui::layout::Block;
use termui::markdown;
use termui::runtime::Cx;
use termui::theme::{Theme, Tone};
use termui::widgets::Handled;
use termui::widgets::band::Band;
use termui::widgets::card::Card;
use termui::widgets::choice::{Choice, ChoiceAction};
use termui::widgets::controls::divider;
use termui::widgets::form::{Form, SUBMIT};
use termui::widgets::grid::{CellDraw, Grid};
use termui::widgets::list::{Item, List, Row};
use termui::widgets::meter::Meter;
use termui::widgets::report::Report;
use termui::widgets::scroll::Scroll;
use termui::widgets::spinner::Spinner;
use termui::widgets::steps::Steps;
use termui::widgets::tabs::Tabs;
use termui::widgets::text_input::TextInput;

use super::live::Live;
use super::look::look_keys;
use super::{BODY, Effect, READABLE, View, clicked};

const PAGES: [&str; 8] = [
    "Progress",
    "Lists",
    "Tables",
    "Questions",
    "Forms",
    "Grids",
    "Markdown",
    "Keys",
];
const PROGRESS: usize = 0;
const LISTS: usize = 1;
const TABLES: usize = 2;
const QUESTIONS: usize = 3;
const FORMS: usize = 4;
const GRIDS: usize = 5;
const MARKDOWN: usize = 6;
/// A plan and what it costs in the first region, in dollars.
const PLANS: [(&str, u32); 3] = [("Small", 5), ("Medium", 20), ("Large", 80)];
const REGIONS: [&str; 3] = ["Oregon", "Paris", "Tokyo"];

fn price(plan: usize, region: usize) -> String {
    format!("${}", PLANS[plan].1 * (10 + region as u32) / 10)
}

/// Rows a page has under the tabs.
const PAGE: u16 = BODY - 3;
/// How fast the answer is written.
const LETTER: Duration = Duration::from_millis(9);

const ANSWER: &str = "\
## Why the build is slow

Three things, **biggest first**:

- The cache key includes the *date*, so nothing is reused
- `cargo test` builds twice, once per feature set
- Images are pulled again for every job

| Change | Saves |
| --- | --- |
| Fix the cache key | 6 min |
| One feature set | 2 min |

```rust
let key = hash(lockfile);
```

> Start with the key. It is [one line](https://example.com/cache).
";

pub(crate) struct Parts {
    tabs: Tabs,
    list: List,
    live: Live,
    choice: Choice,
    /// The last answer or row chosen, to show that something happened.
    chosen: Option<String>,
    form: Form,
    grid: Grid,
    scroll: Scroll,
    /// When this page was opened, which its moving parts count from.
    opened: Duration,
}

impl Parts {
    pub(crate) fn new(now: Duration) -> Self {
        let mut tabs = Tabs::new(PAGES.map(String::from).to_vec());
        tabs.focused = true;
        let mut form = Form::new()
            .text_field("name", "Name")
            .placeholder("docs-preview")
            .secret_field("token", "Token")
            .value("correct-horse")
            .number_field("port", "Port", 1..=65535)
            .value("8080")
            .pick_many("extras", "Turn on", ["Backups", "Alerts", "Audit log"])
            .check_box("public", "Reachable from the internet", false)
            .slider("copies", "Copies", 1..=5, 2)
            .submit("Save");
        // The button has no use for ←→, so they still turn the page.
        form.focus_on(SUBMIT);
        let mut grid = Grid::new(PLANS.len(), REGIONS.len());
        grid.focused = true;
        grid.set_disabled(2, 2, true);
        let answers = [
            "Run it once",
            "Always allow it in this project",
            "Do not run it",
        ];
        let choice = Choice::new("Run `cargo test`?", answers.map(String::from).to_vec())
            .note(1, "you won't be asked again");

        let rows = vec![
            Row::Header("Appearance".into()),
            Row::Item(Item {
                submenu: true,
                ..Item::new("Theme")
                    .detail("colors and marks")
                    .value("graphite")
            }),
            Row::Item(
                Item::new("Motion")
                    .detail("spinners and streaming")
                    .value("full"),
            ),
            Row::Header("Account".into()),
            Row::Item(
                Item::new("Team")
                    .detail("who can see this")
                    .value("Platform"),
            ),
            Row::Item(Item {
                disabled: true,
                ..Item::new("Billing").detail("ask an owner")
            }),
            Row::Header("Danger".into()),
            Row::Item(Item::new("Sign out").detail("on this computer")),
        ];
        Self {
            tabs,
            list: List::new(rows),
            live: Live::new(),
            choice,
            chosen: None,
            form,
            grid,
            scroll: Scroll::top(),
            opened: now,
        }
    }

    /// The page has the keyboard first; the tabs get what it has no use for.
    pub(crate) fn input(&mut self, input: &Input, theme: &Theme, cx: &mut Cx<Effect>) {
        if self.page_input(input, theme, cx) {
            return;
        }
        let turned = match input {
            Input::Key(key) => self.tabs.handle(*key),
            _ => self.tabs.click(clicked(input)),
        };
        if turned.used() {
            self.turn_page(cx.now());
        }
    }

    fn page_input(&mut self, input: &Input, theme: &Theme, cx: &mut Cx<Effect>) -> bool {
        match (self.tabs.current(), input) {
            (LISTS, Input::Key(key)) => match self.list.handle(*key, PAGE.into()) {
                Handled::Action(item) => self.chose_item(item),
                other => return other.used(),
            },
            (LISTS, _) => {
                if self.list.select_at(clicked(input))
                    && let Some(item) = self.list.selected()
                {
                    self.chose_item(item);
                    return true;
                }
                return false;
            }
            (TABLES, _) => {
                let handled = self.live.input(input);
                if let Handled::Action(name) = &handled {
                    self.chosen = Some(name.clone());
                }
                return handled.used();
            }
            (QUESTIONS, _) => {
                let answer = match input {
                    Input::Key(key) => self.choice.handle(*key),
                    _ => self.choice.click(clicked(input)),
                };
                if let Handled::Action(ChoiceAction::Chose(option)) = answer {
                    self.chosen = Some(self.choice.options[option].clone());
                }
                return answer.used();
            }
            (FORMS, _) => return self.form.handle_input(input).used(),
            (GRIDS, Input::Key(key)) => {
                // Past the edge, ←→ turn the page.
                let before = self.grid.selected();
                let handled = self.grid.handle(*key);
                let sideways = matches!(key.code, KeyCode::Left | KeyCode::Right);
                return handled.used() && !(sideways && self.grid.selected() == before);
            }
            (GRIDS, _) => return self.grid.click(clicked(input)).used(),
            (MARKDOWN, Input::Key(key)) if key.is(KeyCode::Char(' '), KeyModifiers::NONE) => {
                self.turn_page(cx.now());
            }
            (MARKDOWN, Input::Key(key)) => {
                let rows = self.answer(theme, cx.size().width, cx.now()).height();
                return self.scroll.handle(*key, rows, PAGE).used();
            }
            (MARKDOWN, Input::Mouse(mouse)) => {
                let rows = self.answer(theme, cx.size().width, cx.now()).height();
                return self.scroll.wheel(mouse.kind, rows, PAGE).used();
            }
            _ => return false,
        }
        true
    }

    /// Bring what moves by itself up to `now`, in the current theme.
    pub(crate) fn follow(&mut self, theme: &Theme, now: Duration) {
        if self.tabs.current() == TABLES {
            self.live.update(theme, now.saturating_sub(self.opened));
        }
    }

    fn turn_page(&mut self, now: Duration) {
        self.opened = now;
        self.chosen = None;
        self.scroll = Scroll::bottom();
    }

    fn chose_item(&mut self, item: usize) {
        let mut items = self.list.rows().iter().filter_map(|row| match row {
            Row::Item(item) => Some(item),
            Row::Header(_) => None,
        });
        self.chosen = items.nth(item).map(|item| item.label.clone());
    }

    /// How much of the answer has been written, and whether that is all of it.
    fn written(&self, now: Duration) -> (String, bool) {
        let letters = now.saturating_sub(self.opened).as_millis() / LETTER.as_millis();
        let letters = usize::try_from(letters).unwrap_or(usize::MAX);
        let text: String = ANSWER.chars().take(letters).collect();
        let done = text.len() == ANSWER.len();
        (text, done)
    }

    fn answer(&self, theme: &Theme, width: u16, now: Duration) -> Block {
        let width = width.min(READABLE);
        let (text, _) = self.written(now);
        Block::from_lines(width, markdown::render(theme, &text, width.into()))
    }

    pub(crate) fn next_frame_in(&self, theme: &Theme, now: Duration) -> Option<Duration> {
        match self.tabs.current() {
            PROGRESS => self.steps().next_frame_in(theme, now),
            TABLES => Some(self.live.next_news_in(now.saturating_sub(self.opened))),
            MARKDOWN if !self.written(now).1 => Some(Duration::from_millis(33)),
            _ => None,
        }
    }

    fn steps(&self) -> Steps {
        let mut steps = Steps::new(["Fetch", "Build", "Publish"], self.opened);
        steps.complete(self.opened);
        steps
    }

    pub(crate) fn view(&self, theme: &Theme, width: u16, now: Duration) -> View {
        let cells = width.min(READABLE);
        let current = self.tabs.current();
        let (page, page_keys) = match current {
            PROGRESS => (self.view_progress(theme, cells, now), vec![]),
            LISTS => (
                self.with_chosen(theme, self.list.render(theme, cells, PAGE - 2)),
                vec![("↑↓", "move"), ("enter", "choose")],
            ),
            TABLES => (
                self.with_chosen(theme, self.live.view(theme, cells)),
                vec![("↑↓", "move"), ("s", "sort"), ("x", "stop or start")],
            ),
            QUESTIONS => {
                // `Choice::render` adds a line of keys, and this screen has one.
                let card = Card::new().title(self.choice.title.clone());
                let card = card.render(theme, cells, |inner| {
                    let detail = "It writes to the target folder and nowhere else.";
                    let mut body = Block::text(inner, detail, &theme.muted);
                    body.push("");
                    body.append(self.choice.render_options(theme, inner));
                    body
                });
                (self.with_chosen(theme, card), vec![("1-3", "answer")])
            }
            FORMS => (self.form.render(theme, cells), self.form.keys()),
            GRIDS => (self.view_grid(theme, cells), vec![("↑↓←→", "move")]),
            MARKDOWN => (
                self.view_markdown(theme, cells, now),
                vec![("↑↓", "scroll"), ("space", "again")],
            ),
            _ => (view_keys(theme, cells), vec![]),
        };
        let mut keys = page_keys;
        // A field that uses ←→ keeps them.
        if current != FORMS || self.form.focused() == SUBMIT {
            keys.push(("←→", "page"));
        }
        keys.push(("esc", "back"));
        let mut body = self.tabs.render(theme, cells);
        body.push("");
        body.append(page);
        View {
            band: Band::new("termui-kit parts").meta(PAGES[current]),
            body,
            keys,
        }
    }

    fn with_chosen(&self, theme: &Theme, mut page: Block) -> Block {
        if let Some(chosen) = &self.chosen {
            page.push("");
            let report = Report::done(format!("You chose “{chosen}”"));
            page.append(report.render(theme, page.width()));
        }
        page
    }

    fn view_progress(&self, theme: &Theme, width: u16, now: Duration) -> Block {
        let mut page = Block::new(width);
        for band in [
            Band::new("your-cli status").meta("routine"),
            Band::new("your-cli restart")
                .meta("interrupts")
                .tone(Tone::Warning),
            Band::new("your-cli delete")
                .meta("destroys")
                .tone(Tone::Danger),
        ] {
            page.append(band.render(theme, width));
        }
        page.push("");
        page.append(self.steps().render(theme, width, now));
        page.push("");
        for meter in [
            Meter::new("CPU", 31.0, 100.0).text("31%"),
            Meter::new("Memory", 7.4, 8.0).text("7.4 of 8 GiB"),
        ] {
            page.push(meter.label_width(6).line(theme, width));
        }
        page.push("");
        for report in [
            Report::done("Published 3.2.0").fact("41s"),
            Report::stopped("Stopped at your request"),
            Report::failed("Could not sign the build"),
            Report::connected("Opening a shell on web-1"),
        ] {
            page.append(report.render(theme, width));
        }
        page
    }

    fn view_grid(&self, theme: &Theme, width: u16) -> Block {
        let labels = PLANS.map(|(name, _)| name.to_owned());
        let headers = REGIONS.map(String::from);
        let grid = self
            .grid
            .render(theme, width, &labels, &headers, 9, |plan, region| {
                if self.grid.is_disabled(plan, region) {
                    return CellDraw::new("soon", theme.muted.clone());
                }
                CellDraw::new(price(plan, region), theme.success.clone())
            });
        let (plan, region) = self.grid.selected();
        let pick = if self.grid.is_disabled(plan, region) {
            format!("{} is not in {} yet", PLANS[plan].0, REGIONS[region])
        } else {
            let (plan_name, region_name) = (PLANS[plan].0, REGIONS[region]);
            format!(
                "{plan_name} in {region_name}: {} a month",
                price(plan, region)
            )
        };
        let mut page = Block::text(width, "What each plan costs, by region.", &theme.muted);
        page.push("");
        page.append(grid);
        page.push("");
        page.append(Block::text(width, pick, &theme.accent));
        page
    }

    fn view_markdown(&self, theme: &Theme, width: u16, now: Duration) -> Block {
        let answer = self.answer(theme, width, now);
        let mut page = self.scroll.view(answer, PAGE);
        if !self.written(now).1 {
            let mut line = Spinner::new(theme).line(theme, now);
            line.push_span(" writing");
            let rows = page.height().min(PAGE - 1);
            page = page.with_height(rows);
            page.push(line);
        }
        page
    }
}

fn view_keys(theme: &Theme, width: u16) -> Block {
    let look = look_keys();
    let mut page = Block::text(width, "The keys of this tour, as a table:", &theme.muted);
    page.append(help_table(theme, width, look.iter().map(|(_, key)| key)));
    page.push("");
    page.append(divider(theme, width));
    page.push("");
    let input = TextInput::new().keys;
    page.append(Block::text(
        width,
        "And a text input's, as a line:",
        &theme.muted,
    ));
    page.append(help_line(theme, width, input.iter().map(|(_, key)| key)));
    page
}
