//! A live table: machines whose numbers change, that come and go, and that can
//! be sorted and stopped while they do.

use std::time::Duration;

use termui::input::{Input, KeyCode, KeyModifiers};
use termui::layout::Block;
use termui::text::{Line, Span};
use termui::theme::Theme;
use termui::widgets::Handled;
use termui::widgets::table::{Column, Sort, Table, TableAction, TableRow};

/// Rows the table is drawn in: fewer than there are machines, so it scrolls.
const HEIGHT: u16 = 9;
/// How often there is news.
const NEWS: Duration = Duration::from_secs(1);

const NAME: usize = 0;
const CPU: usize = 2;
const MEMORY: usize = 3;
/// What `s` goes through.
const SORTS: [Sort; 3] = [
    Sort {
        column: NAME,
        descending: false,
    },
    Sort {
        column: CPU,
        descending: true,
    },
    Sort {
        column: MEMORY,
        descending: true,
    },
];

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum State {
    Running,
    Stopped,
    Deleting,
}

struct Machine {
    name: &'static str,
    region: &'static str,
    state: State,
    /// In MiB.
    memory: u32,
    /// Seconds from one busy moment to the next.
    pace: u32,
}

/// What the table shows of a machine now.
struct Reading<'a> {
    machine: &'a Machine,
    cpu: u32,
    memory: u32,
}

pub(crate) struct Live {
    machines: Vec<Machine>,
    table: Table,
    sort: Sort,
}

impl Live {
    pub(crate) fn new() -> Self {
        use State::{Deleting, Running, Stopped};
        let machines = [
            ("api-refactor", "Oregon", Running, 3180, 7),
            ("billing-fix", "Paris", Running, 910, 11),
            ("ci-runner", "Oregon", Running, 6040, 4),
            ("docs-preview", "Paris", Stopped, 512, 9),
            ("flaky-tests", "Tokyo", Running, 1400, 5),
            ("kernel-bisect", "Tokyo", Running, 12700, 13),
            ("load-test", "Oregon", Running, 7800, 6),
            ("old-staging", "Paris", Deleting, 256, 8),
            ("search-index", "Oregon", Running, 4400, 10),
            ("web-canary", "Tokyo", Running, 640, 3),
        ];
        let machines = machines.map(|(name, region, state, memory, pace)| Machine {
            name,
            region,
            state,
            memory,
            pace,
        });
        let table = Table::new([
            Column::new("Name"),
            Column::new("State"),
            // These change all the time. A fixed width keeps the rest still.
            Column::new("CPU").right().width(5),
            Column::new("Memory").right().width(8),
            Column::new("Region"),
        ]);
        Self {
            machines: machines.into(),
            table,
            sort: SORTS[0],
        }
    }

    /// The news at `time`. The table finds its selected row by its name, the
    /// first cell.
    pub(crate) fn update(&mut self, theme: &Theme, time: Duration) {
        let seconds = u32::try_from(time.as_secs()).unwrap_or(u32::MAX);
        let mut readings: Vec<Reading<'_>> = self
            .machines
            .iter()
            // This one comes and goes.
            .filter(|machine| machine.name != "ci-runner" || seconds % 12 < 8)
            .map(|machine| machine.read(seconds))
            .collect();
        readings.sort_by(|a, b| {
            let order = match self.sort.column {
                NAME => a.machine.name.cmp(b.machine.name),
                1 => a.machine.state.cmp(&b.machine.state),
                CPU => a.cpu.cmp(&b.cpu),
                MEMORY => a.memory.cmp(&b.memory),
                _ => a.machine.region.cmp(b.machine.region),
            };
            if self.sort.descending {
                order.reverse()
            } else {
                order
            }
        });
        let rows: Vec<TableRow> = readings.iter().map(|now| now.row(theme)).collect();
        self.table.set_rows(rows);
        self.table.set_sort(Some(self.sort));
    }

    pub(crate) fn next_news_in(&self, time: Duration) -> Duration {
        let past = time.as_millis() % NEWS.as_millis();
        NEWS - Duration::from_millis(u64::try_from(past).unwrap_or(0))
    }

    /// Reports the name of a machine that was chosen.
    pub(crate) fn input(&mut self, input: &Input) -> Handled<String> {
        let handled = self.table.handle_input(input, HEIGHT.into());
        let selected = self.table.selected_key().map(str::to_owned);
        match (handled, input) {
            (Handled::Action(TableAction::Chosen(_)), _) => match selected {
                Some(name) => Handled::Action(name),
                None => Handled::Consumed,
            },
            (Handled::Action(TableAction::Sort(sort)), _) => {
                self.sort = sort;
                Handled::Consumed
            }
            (Handled::Consumed, _) => Handled::Consumed,
            (Handled::Ignored, Input::Key(key))
                if key.is(KeyCode::Char('s'), KeyModifiers::NONE) =>
            {
                let at = SORTS.iter().position(|sort| *sort == self.sort);
                self.sort = SORTS[at.map_or(0, |at| (at + 1) % SORTS.len())];
                Handled::Consumed
            }
            (Handled::Ignored, Input::Key(key))
                if key.is(KeyCode::Char('x'), KeyModifiers::NONE) =>
            {
                let mut machines = self.machines.iter_mut();
                let machine = machines.find(|machine| Some(machine.name) == selected.as_deref());
                if let Some(machine) = machine {
                    machine.state = match machine.state {
                        State::Running => State::Stopped,
                        State::Stopped => State::Running,
                        State::Deleting => State::Deleting,
                    };
                }
                Handled::Consumed
            }
            (Handled::Ignored, _) => Handled::Ignored,
        }
    }

    pub(crate) fn view(&self, theme: &Theme, width: u16) -> Block {
        let mut page = self.table.render(theme, width, HEIGHT);
        page = page.with_height(HEIGHT);
        page.push("");
        let text = "The numbers and the order change. The pointer stays on its machine.";
        page.append(Block::text(width, text, &theme.muted));
        page
    }
}

impl Machine {
    /// Made-up numbers that rise and fall.
    fn read(&self, seconds: u32) -> Reading<'_> {
        let half = self.pace * 2;
        let at = (seconds + self.memory) % (half * 2);
        let busy = if at < half { at } else { half * 2 - at };
        let on = self.state == State::Running;
        Reading {
            machine: self,
            cpu: if on { 3 + busy * 90 / half } else { 0 },
            memory: if on { self.memory + busy * 40 } else { 0 },
        }
    }
}

impl Reading<'_> {
    fn row(&self, theme: &Theme) -> TableRow {
        let (mark, text, style) = match self.machine.state {
            State::Running => (&theme.glyphs.bullet, "running", &theme.success),
            State::Stopped => (&theme.glyphs.pending, "stopped", &theme.muted),
            State::Deleting => (&theme.glyphs.pending, "deleting", &theme.muted),
        };
        let memory = match self.memory {
            0 => "–".to_owned(),
            mib if mib < 1024 => format!("{mib} MiB"),
            mib => format!("{:.1} GiB", f64::from(mib) / 1024.0),
        };
        TableRow::new([
            self.machine.name.into(),
            Line::from(Span::styled(format!("{mark} {text}"), style.clone())),
            format!("{}%", self.cpu).into(),
            memory.into(),
            self.machine.region.into(),
        ])
        .disabled(self.machine.state == State::Deleting)
    }
}
