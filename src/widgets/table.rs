//! A table: titled columns that size themselves, a header that stays while the
//! rows scroll, and one selected row that survives a change of data.
//!
//! ```
//! use termui::widgets::Handled;
//! use termui::widgets::table::{Column, Table, TableAction, TableRow};
//! # use termui::input::{KeyCode, KeyEvent, KeyModifiers};
//!
//! let mut table = Table::new([
//!     Column::new("Name"),
//!     Column::new("State"),
//!     Column::new("Memory").right(),
//! ])
//! .rows([["api", "running", "812 MiB"], ["docs", "stopped", "0"]]);
//!
//! # let key = KeyEvent::new(KeyCode::Down, KeyModifiers::NONE);
//! # table.handle(key, 10);
//! # let key = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
//! match table.handle(key, 10) {
//!     Handled::Action(TableAction::Chosen(row)) => assert_eq!(row, 1),
//!     // A letter is free: use it on `table.selected()`.
//!     _ => {}
//! }
//!
//! // News: the selection stays on `docs`, and moves with it.
//! table.set_rows([
//!     TableRow::new(["db", "running", "2 GiB"]),
//!     TableRow::new(["api", "running", "790 MiB"]),
//!     TableRow::new(["docs", "starting", "12 MiB"]),
//! ]);
//! assert_eq!(table.selected(), Some(2));
//! ```
//!
//! [`Table::render`] draws the live table. [`Table::lines`] is the same table
//! for the scrollback or [`term::print`](crate::term::print): every row, no
//! selection, and nothing cut.
//!
//! The table does not sort. It shows the order the app says its rows are in
//! ([`Table::set_sort`]) and reports a click on a title. Cells are finished
//! text, so only the app knows that `12 GiB` is more than `812 MiB`.

use crate::input::{Input, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEventKind};
use crate::layout::{Block, HitId, Lines, Rect, flatten, gutter, truncate, wrap};
use crate::text::{Line, Modifier, Span, safe_text};
use crate::theme::Theme;
use crate::widgets::Handled;
use crate::widgets::list::{Item, List, Row, pointer_cells};

/// The hit key of a row. Pass the hit to [`Table::click`].
pub const ROW_KEY: &str = "table-row";
/// The hit key of a column's title. Pass the hit to [`Table::click`].
pub const TITLE_KEY: &str = "table-title";

/// Blank cells between columns.
const GAP: usize = 2;
/// A column that sizes itself is cut no shorter than this; then one drops.
const SHORTEST: usize = 12;
/// The same for the most important column, which says what the row is.
const SHORTEST_NAME: usize = 24;
/// A printed value gets at least this much room beside its column's title.
const VALUE_ROOM: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sizing {
    Fit,
    Fixed(u16),
    Fill,
}

/// One column: its title, how wide it is, and how much it matters.
///
/// A column fits its longest cell. When the columns do not all fit, long ones
/// are cut, ending in `…`, to no less than 12 cells (24 for the most important
/// one), and then whole columns drop, the last one first. A title alone is enough
/// to start with: `"Name".into()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    title: String,
    right: bool,
    sizing: Sizing,
    rank: Option<u8>,
}

impl Column {
    /// A left-aligned column as wide as its longest cell.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: one_line(&title.into()),
            right: false,
            sizing: Sizing::Fit,
            rank: None,
        }
    }

    /// Align the cells and the title right, as for numbers.
    #[must_use]
    pub fn right(mut self) -> Self {
        self.right = true;
        self
    }

    /// Make it exactly `cells` wide. Use it for a value that keeps changing, so
    /// that the columns after it stay still.
    #[must_use]
    pub fn width(mut self, cells: u16) -> Self {
        self.sizing = Sizing::Fixed(cells.max(1));
        self
    }

    /// Give it the room the other columns leave.
    #[must_use]
    pub fn fill(mut self) -> Self {
        self.sizing = Sizing::Fill;
        self
    }

    /// How much the column matters: 1 is the most important. The highest rank
    /// drops first, and the lowest never does. A column's rank is its place
    /// from the left unless this sets it; of two with the same rank, the one
    /// on the right drops first.
    #[must_use]
    pub fn rank(mut self, rank: u8) -> Self {
        self.rank = Some(rank);
        self
    }
}

impl<T: Into<String>> From<T> for Column {
    fn from(title: T) -> Self {
        Self::new(title)
    }
}

/// One row: a cell for each column, and what identifies it when the rows
/// change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableRow {
    /// Each cell's text on one line, safe to draw.
    cells: Vec<Vec<Span>>,
    key: Option<String>,
    disabled: bool,
}

impl TableRow {
    /// A row of `cells`, each text or a styled [`Line`]. Missing cells are
    /// blank, and cells past the last column are not shown.
    pub fn new<C: Into<Line>>(cells: impl IntoIterator<Item = C>) -> Self {
        let cells = cells.into_iter().map(|cell| {
            let spans = flatten(cell.into()).into_iter();
            spans
                .map(|span| Span::styled(one_line(&span.content), span.style))
                .collect()
        });
        Self {
            cells: cells.collect(),
            key: None,
            disabled: false,
        }
    }

    /// What identifies the row when the rows change, such as an id. Without a
    /// key, its first cell does.
    #[must_use]
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Draw the row muted, and let the selection pass over it.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    fn cell(&self, column: usize) -> &[Span] {
        self.cells.get(column).map_or(&[], Vec::as_slice)
    }

    fn identity(&self) -> String {
        let first = || self.cell(0).iter().map(|span| &*span.content).collect();
        self.key.clone().unwrap_or_else(first)
    }
}

impl<C: Into<Line>, const N: usize> From<[C; N]> for TableRow {
    fn from(cells: [C; N]) -> Self {
        Self::new(cells)
    }
}

impl<C: Into<Line>> From<Vec<C>> for TableRow {
    fn from(cells: Vec<C>) -> Self {
        Self::new(cells)
    }
}

/// The order rows are in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sort {
    /// The column they are sorted by, counted from 0 as the columns were given.
    pub column: usize,
    /// True for the greatest first, shown as `↓`; otherwise `↑`.
    pub descending: bool,
}

/// What a table reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableAction {
    /// Enter on a row, by its index in the rows as given.
    Chosen(usize),
    /// A click on a title asks for this order: up by a new column, or the other
    /// way around by the same one. Sort the rows, then call
    /// [`Table::set_rows`] and [`Table::set_sort`]. Until then nothing changes.
    Sort(Sort),
}

/// Rows under titled columns, with one selected row. Up and Down stop at the
/// ends and pass over disabled rows.
#[derive(Debug, Clone)]
pub struct Table {
    columns: Vec<Column>,
    rows: Vec<TableRow>,
    /// The widest cell of each column, without its title.
    widest: Vec<usize>,
    /// The same rows by key, which has the selection and the scroll position.
    list: List,
    sort: Option<Sort>,
    empty: String,
}

/// A column that is shown, by its index, and its width.
type Shown = (usize, usize);

impl Table {
    /// A table with no rows. Titles are enough for columns: `["Name", "State"]`.
    pub fn new<C: Into<Column>>(columns: impl IntoIterator<Item = C>) -> Self {
        let columns: Vec<Column> = columns.into_iter().map(Into::into).collect();
        Self {
            widest: vec![0; columns.len()],
            columns,
            rows: Vec::new(),
            list: List::new(Vec::new()),
            sort: None,
            empty: "Nothing to show".to_owned(),
        }
    }

    /// The table with these rows, the first enabled one selected.
    #[must_use]
    pub fn rows<R: Into<TableRow>>(mut self, rows: impl IntoIterator<Item = R>) -> Self {
        self.set_rows(rows);
        self
    }

    /// What to say when there are no rows: that there are none, and how to get
    /// one.
    #[must_use]
    pub fn empty(mut self, text: impl Into<String>) -> Self {
        self.empty = text.into();
        self
    }

    /// Replace the rows, such as with news or in another order. The selection
    /// stays on the row with the same key ([`TableRow::key`]), and the scroll
    /// position stays. When that row is gone, the nearest one that can be
    /// selected is. When it is disabled now, the pointer stays on it, but
    /// [`Table::selected`] is `None`, so no key acts on another row.
    pub fn set_rows<R: Into<TableRow>>(&mut self, rows: impl IntoIterator<Item = R>) {
        self.rows = rows.into_iter().map(Into::into).collect();
        for (column, widest) in self.widest.iter_mut().enumerate() {
            let cells = self.rows.iter().map(|row| cells_of(row.cell(column)));
            *widest = cells.max().unwrap_or(0);
        }
        let items = self.rows.iter().map(|row| {
            Row::Item(Item {
                disabled: row.disabled,
                ..Item::new(row.identity())
            })
        });
        self.list.set_rows(items.collect());
    }

    /// The selected row's index in the rows as given, for Enter or a letter to
    /// act on. `None` when no row can be selected, or when the one with the
    /// pointer has become disabled.
    pub fn selected(&self) -> Option<usize> {
        self.list.selected()
    }

    /// The selected row's key: the one the app gave it, or its first cell.
    pub fn selected_key(&self) -> Option<&str> {
        Some(key_of(&self.list.rows()[self.selected()?]))
    }

    /// Select the row with index `row`. Returns false when there is no such
    /// enabled row; the selection is then unchanged.
    pub fn select(&mut self, row: usize) -> bool {
        self.list.select(row)
    }

    /// The order last given to [`Table::set_sort`].
    pub fn sort(&self) -> Option<Sort> {
        self.sort
    }

    /// Say which order the rows are in, which draws the arrow. It moves no
    /// rows.
    pub fn set_sort(&mut self, sort: Option<Sort>) {
        self.sort = sort;
    }

    /// Move the selection with Up, Down, PageUp, PageDown, Home, and End, and
    /// choose with Enter. `height` is the one given to [`Table::render`].
    /// Letters and all other keys are ignored, for the app to use on
    /// [`Table::selected`].
    pub fn handle(&mut self, key: KeyEvent, height: usize) -> Handled<TableAction> {
        if key.is(KeyCode::Enter, KeyModifiers::NONE) && self.selected().is_none() {
            return Handled::Ignored;
        }
        let rows = height - usize::from(has_header(height));
        self.list.handle(key, rows).map(TableAction::Chosen)
    }

    /// Handle a key as [`Table::handle`] does, or a click of the main button as
    /// [`Table::click`] does.
    pub fn handle_input(&mut self, input: &Input, height: usize) -> Handled<TableAction> {
        match input {
            Input::Key(key) => self.handle(*key, height),
            Input::Mouse(mouse) if mouse.kind == MouseEventKind::Down(MouseButton::Left) => {
                self.click(mouse.hit)
            }
            _ => Handled::Ignored,
        }
    }

    /// Handle a click on what `hit` shows: a row is selected, and a title asks
    /// for a sort. A click never chooses, so nothing starts by a slip.
    pub fn click(&mut self, hit: Option<HitId>) -> Handled<TableAction> {
        match hit {
            Some(hit) if hit.key == ROW_KEY && self.select(hit.index as usize) => Handled::Consumed,
            Some(hit) if hit.key == TITLE_KEY => {
                let column = hit.index as usize;
                let up = Sort {
                    column,
                    descending: false,
                };
                Handled::Action(TableAction::Sort(Sort {
                    descending: self.sort == Some(up),
                    ..up
                }))
            }
            _ => Handled::Ignored,
        }
    }

    /// The header and the rows around the selection, in at most `max_height`
    /// rows. In a [`Screen`](crate::widgets::screen::Screen) that is the
    /// terminal's height less 5. Rows are hit regions keyed by [`ROW_KEY`] and
    /// titles by [`TITLE_KEY`].
    pub fn render(&self, theme: &Theme, width: u16, max_height: u16) -> Block {
        let lead_cells = u16_of(pointer_cells(theme));
        let room = width.saturating_sub(lead_cells);
        if self.rows.is_empty() {
            let text = Block::text(room.max(1), self.empty.clone(), &theme.muted);
            let mut block = Block::new(width);
            block.append(text);
            return block
                .indent(lead_cells.min(width - room))
                .window(0, max_height);
        }
        let shown = self.shown(room.into());
        let header = has_header(max_height.into());
        let mut block = Block::new(width);
        if header {
            let mut line = Line::raw(" ".repeat(lead_cells.into()));
            let titles = shown
                .iter()
                .map(|&(column, cells)| self.title(theme, column, cells).into());
            line.spans.extend(self.join(titles, &shown).spans);
            block.push(line);
            let mut x = lead_cells;
            for &(column, cells) in &shown {
                let area = Rect::new(x.min(width), 0, u16_of(cells), 1);
                block.hit(area, HitId::new(TITLE_KEY, column as u32));
                x = x.saturating_add(u16_of(cells + GAP));
            }
        }
        let name = self.most_important();
        let rows = self.list.render_found(
            theme,
            width,
            max_height - u16::from(header),
            &[],
            &mut |shown_row, _| {
                let cells = shown.iter().map(|&(column, cells)| {
                    let mut text = self.cell(theme, shown_row.index, column);
                    if shown_row.selected && Some(column) == name {
                        for span in &mut text {
                            span.style = theme.accent.clone().patch(&span.style);
                        }
                    }
                    truncate(&Line::from(text), cells)
                });
                self.join(cells, &shown)
            },
        );
        block.append(rows.map_hits(|hit| HitId::new(ROW_KEY, hit.index)));
        block
    }

    /// The whole table to keep: every row, and no selection, for
    /// [`Cx::print`](crate::runtime::Cx::print) or
    /// [`term::print`](crate::term::print). Nothing is dropped or cut. Long
    /// cells wrap, and when the columns do not fit side by side, each row
    /// becomes its name with its other cells under it.
    pub fn lines(&self, theme: &Theme, width: u16) -> Lines {
        let room = usize::from(width);
        if self.rows.is_empty() {
            return Block::text(width, self.empty.clone(), &theme.muted).into_lines();
        }
        let shown = self.shown(room);
        if shown.len() < self.columns.len() || total(&shown) > room {
            return self.stacked(theme, width);
        }
        let mut block = Block::new(width);
        let titles = shown
            .iter()
            .map(|&(column, _)| self.title(theme, column, usize::MAX));
        self.push_wrapped(&mut block, titles, &shown);
        for row in 0..self.rows.len() {
            let cells = shown
                .iter()
                .map(|&(column, _)| self.cell(theme, row, column));
            self.push_wrapped(&mut block, cells, &shown);
        }
        block.into_lines()
    }

    /// Each row as a name, and under it a line for every other cell with text.
    fn stacked(&self, theme: &Theme, width: u16) -> Lines {
        let room = usize::from(width);
        let name = self.most_important();
        let label = |column: usize| format!("  {}", self.columns[column].title);
        let others = (0..self.columns.len()).filter(|&column| Some(column) != name);
        let others: Vec<usize> = others.collect();
        let labels = others
            .iter()
            .map(|&column| crate::text::width(&label(column)));
        let labels = labels.max().unwrap_or(0) + GAP;
        let mut block = Block::new(width);
        for row in 0..self.rows.len() {
            let mut heading = name.map_or(Vec::new(), |name| self.cell(theme, row, name));
            for span in &mut heading {
                span.style = theme.accent.clone().patch(&span.style);
            }
            block.append(Block::from_lines(width, wrap(&heading, room)));
            for &column in &others {
                let cell = self.cell(theme, row, column);
                if cells_of(&cell) == 0 {
                    continue;
                }
                let title = Span::styled(label(column), theme.muted.clone());
                let lines = if labels + VALUE_ROOM > room {
                    let mut text = vec![title, Span::raw(" ")];
                    text.extend(cell);
                    wrap(&text, room)
                } else {
                    let blank = Span::raw(" ".repeat(labels));
                    gutter(title, blank, room, |inner| wrap(&cell, inner))
                };
                block.append(Block::from_lines(width, lines));
            }
        }
        block.into_lines()
    }

    /// Its rank and place: columns drop from the greatest down.
    fn weight(&self, column: usize) -> (usize, usize) {
        let rank = self.columns[column].rank;
        (rank.map_or(column + 1, usize::from), column)
    }

    fn most_important(&self) -> Option<usize> {
        (0..self.columns.len()).min_by_key(|&column| self.weight(column))
    }

    /// The width that shows a column whole. Every column keeps room for the
    /// arrow of a sorted table, so sorting by another one moves nothing.
    fn whole(&self, column: usize) -> usize {
        let arrow = if self.sort.is_some() { 2 } else { 0 };
        let title = crate::text::width(&self.columns[column].title) + arrow;
        title.max(self.widest[column]).max(1)
    }

    /// The columns that fit in `room` cells, and how wide each is.
    fn shown(&self, room: usize) -> Vec<Shown> {
        let name = self.most_important();
        let shortest = |column: usize| match self.columns[column].sizing {
            Sizing::Fixed(cells) => cells.into(),
            _ if Some(column) == name => self.whole(column).min(SHORTEST_NAME),
            _ => self.whole(column).min(SHORTEST),
        };
        let mut shown: Vec<Shown> = (0..self.columns.len())
            .map(|column| (column, shortest(column)))
            .collect();
        while shown.len() > 1 && total(&shown) > room {
            let least = (0..shown.len()).max_by_key(|&at| self.weight(shown[at].0));
            shown.remove(least.expect("more than one column"));
        }
        let mut left = room.saturating_sub(total(&shown));

        // Short columns are shown whole, and the long ones share the rest.
        let sizing = |column: usize| self.columns[column].sizing;
        let missing = |&(column, cells): &Shown| self.whole(column).saturating_sub(cells);
        let mut growing: Vec<usize> = (0..shown.len())
            .filter(|&at| !matches!(sizing(shown[at].0), Sizing::Fixed(_)))
            .collect();
        growing.sort_by_key(|&at| missing(&shown[at]));
        for (done, &at) in growing.iter().enumerate() {
            let more = missing(&shown[at]).min(left / (growing.len() - done));
            shown[at].1 += more;
            left -= more;
        }
        growing.retain(|&at| sizing(shown[at].0) == Sizing::Fill);
        growing.sort_unstable();
        for (done, &at) in growing.iter().enumerate() {
            let more = left.div_ceil(growing.len() - done);
            shown[at].1 += more;
            left -= more;
        }
        if let [(_, cells)] = shown.as_mut_slice() {
            *cells = (*cells).min(room);
        }
        shown
    }

    /// A cell's text, muted when its row is disabled.
    fn cell(&self, theme: &Theme, row: usize, column: usize) -> Vec<Span> {
        let row = &self.rows[row];
        let mut cell = row.cell(column).to_vec();
        if row.disabled {
            for span in &mut cell {
                span.style = theme.muted.clone();
            }
        }
        cell
    }

    /// A title in at most `room` cells. A cut one keeps its arrow.
    fn title(&self, theme: &Theme, column: usize, room: usize) -> Vec<Span> {
        let Column { title, right, .. } = &self.columns[column];
        let title = Line::raw(title.clone());
        let sorted = self.sort.filter(|sort| sort.column == column);
        let mut spans = match sorted {
            None => truncate(&title, room).spans,
            Some(sort) => {
                let arrow = Span::raw(if sort.descending { "↓" } else { "↑" });
                let title = truncate(&title, room.saturating_sub(2)).spans;
                if room <= 2 {
                    vec![arrow]
                } else if *right {
                    [vec![arrow, Span::raw(" ")], title].concat()
                } else {
                    [title, vec![Span::raw(" "), arrow]].concat()
                }
            }
        };
        // Bold, so that the header stands apart where there is no color.
        let style = match sorted {
            Some(_) => theme.accent.clone(),
            None => theme.muted.clone().add_modifier(Modifier::BOLD),
        };
        for span in &mut spans {
            span.style = style.clone();
        }
        spans
    }

    /// Cells side by side, each on its column's side. Nothing blank at the end.
    fn join(&self, cells: impl IntoIterator<Item = Line>, shown: &[Shown]) -> Line {
        let mut spans = Vec::new();
        let mut blank = 0;
        for (cell, &(column, width)) in cells.into_iter().zip(shown) {
            let used = cell.width();
            let free = width.saturating_sub(used);
            let (before, after) = if self.columns[column].right {
                (free, 0)
            } else {
                (0, free)
            };
            blank += before;
            if used > 0 {
                spans.push(Span::raw(" ".repeat(blank)));
                spans.extend(cell.spans);
                blank = 0;
            }
            blank += after + GAP;
        }
        spans.retain(|span| !span.content.is_empty());
        Line::from(spans)
    }

    /// Add a row whose cells take as many lines as they need.
    fn push_wrapped(
        &self,
        block: &mut Block,
        cells: impl Iterator<Item = Vec<Span>>,
        shown: &[Shown],
    ) {
        let wrapped: Vec<Lines> = cells
            .zip(shown)
            .map(|(cell, &(_, width))| wrap(&cell, width))
            .collect();
        let height = wrapped.iter().map(Vec::len).max().unwrap_or(1);
        for y in 0..height {
            let line = wrapped.iter().map(|lines| lines.get(y).cloned());
            block.push(self.join(line.map(Option::unwrap_or_default), shown));
        }
    }
}

/// The key a row of the table's list carries as its label.
fn key_of(row: &Row) -> &str {
    match row {
        Row::Header(text) => text,
        Row::Item(item) => &item.label,
    }
}

/// One row is for the selection; the header needs a second.
fn has_header(height: usize) -> bool {
    height > 1
}

/// Text from outside, safe to draw and on one line.
fn one_line(text: &str) -> String {
    safe_text(text).replace('\n', " ")
}

fn cells_of(spans: &[Span]) -> usize {
    match spans {
        [] => 0,
        [span] => span.width(),
        _ => Line::from(spans.to_vec()).width(),
    }
}

/// The cells the columns take with the gaps between them.
fn total(shown: &[Shown]) -> usize {
    let cells: usize = shown.iter().map(|(_, cells)| cells).sum();
    cells + GAP * shown.len().saturating_sub(1)
}

fn u16_of(cells: usize) -> u16 {
    u16::try_from(cells).unwrap_or(u16::MAX)
}

/// Representative states for the widget gallery and the fit test: a sorted
/// table with styled states and a disabled row, one that has scrolled, one with
/// no rows, and one that is printed.
#[cfg(any(test, feature = "samples"))]
pub(crate) fn samples(theme: &Theme) -> Vec<super::Sample> {
    let state = |mark: &str, text: &str, style: &crate::text::Style| {
        Line::from(Span::styled(format!("{mark} {text}"), style.clone()))
    };
    let marks = &theme.glyphs;
    let running = state(&marks.bullet, "running", &theme.success);
    let starting = state(&marks.pending, "starting", &theme.warning);
    let failed = state(&marks.cross, "failed", &theme.error);
    let row = |name: &'static str, state: &Line, memory: &'static str, region: &'static str| {
        TableRow::new([name.into(), state.clone(), memory.into(), region.into()])
    };
    let mut machines = Table::new([
        Column::new("Name"),
        Column::new("State").rank(2),
        Column::new("Memory").right().rank(3),
        Column::new("Region").rank(4),
    ])
    .rows([
        row("kernel-bisect", &running, "12.4 GiB", "Oregon"),
        row("api-refactor", &running, "3.1 GiB", "Oregon"),
        row("docs-preview", &starting, "812 MiB", "Frankfurt"),
        row("flaky-tests", &failed, "0", "Tokyo"),
        row("old-staging", &Line::raw("deleting"), "0", "Tokyo").disabled(true),
    ]);
    machines.set_sort(Some(Sort {
        column: 2,
        descending: true,
    }));
    machines.select(1);
    let mut scrolled = Table::new([Column::new("Build").right(), Column::new("Change").fill()])
        .rows((100..120).map(|build| [build.to_string(), format!("Change number {build}")]));
    scrolled.select(12);
    let empty = Table::new(["Name"]).empty("No machines yet. Press n to create one.");
    let printed = machines.clone();
    let draw = |table: Table, height: u16| -> Box<dyn Fn(u16) -> Block> {
        let theme = theme.clone();
        Box::new(move |width| table.render(&theme, width, height))
    };
    let theme = theme.clone();
    vec![
        ("table: sorted, states, disabled row", draw(machines, 8)),
        ("table: scrolled under its header", draw(scrolled, 5)),
        ("table: no rows", draw(empty, 8)),
        (
            "table: printed",
            Box::new(move |width| Block::from_lines(width, printed.lines(&theme, width))),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::assert_fits;

    #[test]
    fn samples_fit_every_width() {
        for (name, render) in samples(&Theme::default()) {
            assert_fits(name, 1..=140, |width| render(width).into_lines());
        }
    }
}
