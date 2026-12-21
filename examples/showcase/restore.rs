//! The flow: pick a database, fill a short form, answer for what it destroys,
//! watch it, and keep the report.

use std::time::Duration;

use termui::input::{Input, KeyCode, KeyModifiers};
use termui::layout::{Block, columns};
use termui::text::{Line, Span};
use termui::theme::{Theme, Tone};
use termui::widgets::Handled;
use termui::widgets::band::Band;
use termui::widgets::choice::Choice;
use termui::widgets::filter_list::{FilterAction, FilterList};
use termui::widgets::form::{Form, FormAction};
use termui::widgets::list::{Item, Row};
use termui::widgets::meter::Meter;
use termui::widgets::report::Report;
use termui::widgets::steps::{Steps, format_elapsed};

use super::{BODY, READABLE, View, clicked};

/// Group, name, size in GiB, and state.
const DATABASES: [(&str, &str, f64, &str); 12] = [
    ("Production", "orders", 8.4, "failing"),
    ("Production", "customers", 3.1, "healthy"),
    ("Production", "catalog", 12.7, "healthy"),
    ("Production", "payments", 5.6, "slow"),
    ("Production", "sessions", 0.8, "healthy"),
    ("Staging", "orders-staging", 1.2, "healthy"),
    ("Staging", "catalog-staging", 2.0, "stopped"),
    ("Staging", "payments-staging", 0.9, "healthy"),
    ("Reporting", "daily-sales", 21.5, "healthy"),
    ("Reporting", "web-traffic", 48.2, "slow"),
    ("Reporting", "inventory", 6.3, "healthy"),
    ("Reporting", "forecasts", 4.4, "stopped"),
];
const SNAPSHOTS: [&str; 3] = ["an hour ago", "yesterday", "last week"];

/// What the app does after a key or a click.
pub(crate) enum Next {
    Stay,
    Home,
    Ask(Choice),
}

fn form() -> Form {
    Form::new()
        .text_field("reason", "Reason")
        .placeholder("Optional, for the people who ask later")
        .pick_one("snapshot", "Go back to the data from", SNAPSHOTS)
        .check_box("copy", "Keep a copy of the current data", true)
        .slider("workers", "Copy with this many workers", 1..=8, 4)
        .submit("Restore…")
}

struct Work {
    run: u32,
    steps: Steps,
    count: usize,
    percent: u32,
    started: Duration,
    ended: Duration,
}

enum Stage {
    Pick,
    Form,
    Work(Work),
}

pub(crate) struct Restore {
    list: FilterList,
    database: usize,
    form: Form,
    stage: Stage,
}

impl Restore {
    pub(crate) fn new() -> Self {
        let mut rows = Vec::new();
        let mut group = "";
        for (heading, name, ..) in DATABASES {
            if heading != group {
                rows.push(Row::Header(heading.into()));
                group = heading;
            }
            rows.push(Row::Item(Item::new(name)));
        }
        Self {
            list: FilterList::new(rows),
            database: 0,
            form: form(),
            stage: Stage::Pick,
        }
    }

    /// Handle a key, a paste, or a click.
    pub(crate) fn input(&mut self, input: &Input) -> Next {
        match &self.stage {
            Stage::Pick => {
                let picked = match input {
                    Input::Key(key) => self.list.handle(*key, BODY.into()),
                    _ if self.list.select_at(clicked(input)) => {
                        let database = self.list.selected();
                        database.map_or(Handled::Ignored, |at| {
                            Handled::Action(FilterAction::Chosen(at))
                        })
                    }
                    _ => Handled::Ignored,
                };
                match picked {
                    Handled::Action(FilterAction::Chosen(database)) => self.fill_in(database),
                    Handled::Action(FilterAction::Back) => return Next::Home,
                    Handled::Consumed | Handled::Ignored => {}
                }
            }
            Stage::Form => {
                if self.form.handle_input(input) == Handled::Action(FormAction::Submitted) {
                    return Next::Ask(self.question());
                }
            }
            Stage::Work(work) => {
                if let Input::Key(key) = input
                    && work.percent == 100
                    && key.is(KeyCode::Enter, KeyModifiers::NONE)
                {
                    self.stage = Stage::Pick;
                }
            }
        }
        Next::Stay
    }

    fn fill_in(&mut self, database: usize) {
        self.database = database;
        self.form = form();
        self.stage = Stage::Form;
    }

    fn name(&self) -> &'static str {
        DATABASES[self.database].1
    }

    /// The safe answer is first and no digit answers.
    fn question(&self) -> Choice {
        let snapshot = SNAPSHOTS[self.form.picked("snapshot")];
        let options = vec![
            "Keep it as it is".into(),
            format!("Replace {} with data from {snapshot}", self.name()),
        ];
        Choice::new(format!("Restore {}?", self.name()), options).numbered(false)
    }

    /// The question was answered: start restore number `run`.
    pub(crate) fn start(&mut self, run: u32, now: Duration) {
        let mut labels = vec!["Stop new writes", "Copy the snapshot", "Check every table"];
        if self.form.checked("copy") {
            labels.insert(1, "Save the current data");
        }
        self.stage = Stage::Work(Work {
            run,
            count: labels.len(),
            steps: Steps::new(labels, now),
            percent: 0,
            started: now,
            ended: now,
        });
    }

    pub(crate) fn copied(&mut self, run: u32, percent: u32, now: Duration) {
        let Stage::Work(work) = &mut self.stage else {
            return;
        };
        if work.run != run {
            return;
        }
        work.percent = percent;
        work.ended = now;
        let done = percent as usize * work.count / 100;
        while work.steps.current().is_some_and(|step| step < done) {
            work.steps.complete(now);
        }
    }

    /// What to leave in the scrollback if the visitor goes now.
    pub(crate) fn report(&self) -> Option<Report> {
        let Stage::Work(work) = &self.stage else {
            return None;
        };
        let name = self.name();
        Some(if work.percent == 100 {
            Report::done(format!("Restored {name}"))
                .fact(format!("{} GiB", DATABASES[self.database].2))
                .fact(format_elapsed(work.ended.saturating_sub(work.started)))
                .next(format!("your-cli check {name}"))
        } else {
            Report::stopped(format!("Stopped watching {name}"))
                .fact(format!("{}% restored", work.percent))
                .next(format!("your-cli restore {name} --resume"))
        })
    }

    /// Esc: one stage back, or false when the flow is over.
    pub(crate) fn back(&mut self) -> bool {
        let from_form = matches!(self.stage, Stage::Form);
        self.stage = Stage::Pick;
        from_form
    }

    pub(crate) fn next_frame_in(&self, theme: &Theme, now: Duration) -> Option<Duration> {
        match &self.stage {
            Stage::Work(work) => work.steps.next_frame_in(theme, now),
            _ => None,
        }
    }

    pub(crate) fn view(&self, theme: &Theme, width: u16, now: Duration) -> View {
        let body = width.min(READABLE);
        let band = Band::new("termui-kit restore");
        match &self.stage {
            Stage::Pick => View {
                band: band.meta(format!("{} databases", DATABASES.len())),
                body: self.view_list(theme, body),
                keys: vec![
                    ("↑↓", "move"),
                    ("enter", "choose"),
                    ("a-z", "filter"),
                    ("esc", "back"),
                ],
            },
            Stage::Form => View {
                band: band.meta(self.name()).tone(Tone::Warning),
                body: self.form.render(theme, body),
                keys: [self.form.keys(), vec![("esc", "back")]].concat(),
            },
            Stage::Work(work) => {
                let done = work.percent == 100;
                View {
                    band: band
                        .meta(self.name())
                        .tone(if done { Tone::Calm } else { Tone::Danger }),
                    body: self.view_work(theme, body, work, now),
                    keys: if done {
                        vec![("enter", "restore another"), ("esc", "back")]
                    } else {
                        vec![("esc", "stop watching")]
                    },
                }
            }
        }
    }

    fn view_list(&self, theme: &Theme, width: u16) -> Block {
        self.list.render_with(theme, width, BODY, |row, _| {
            let (_, _, size, state) = DATABASES[row.index];
            let (mark, style) = match state {
                "failing" => (&theme.glyphs.cross, &theme.error),
                "slow" => (&theme.glyphs.bullet, &theme.warning),
                "stopped" => (&theme.glyphs.pending, &theme.muted),
                _ => (&theme.glyphs.check, &theme.success),
            };
            let size = Span::styled(format!("{size:>5.1} GiB"), theme.muted.clone());
            columns([
                (Line::from(row.label(theme)), 16),
                (
                    Line::from(Span::styled(format!("{mark} {state}"), style.clone())),
                    9,
                ),
                (Line::from(size), 9),
            ])
        })
    }

    fn view_work(&self, theme: &Theme, width: u16, work: &Work, now: Duration) -> Block {
        let size = DATABASES[self.database].2;
        let copied = size * f64::from(work.percent) / 100.0;
        let meter =
            Meter::progress("Restored", copied, size).text(format!("{copied:.1} of {size} GiB"));
        let mut body = work.steps.render(theme, width, now);
        body.push("");
        body.push(meter.line(theme, width));
        if work.percent == 100
            && let Some(report) = self.report()
        {
            body.push("");
            body.append(report.render(theme, width));
            body.push("");
            let promise = "This report stays in your scrollback when you quit.";
            body.append(Block::text(width, promise, &theme.muted));
        }
        body
    }
}
