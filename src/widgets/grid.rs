//! A grid of cells with one selected cell, such as models (rows) by effort
//! levels (columns). Arrows move the selection and stop at the edges. Some
//! cells can be disabled: the selection may rest on them, but Enter and a
//! second click do nothing there. The app draws each cell: it passes a closure
//! that returns the cell's text and style.

use crate::input::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crate::layout::{Block, HitId, Rect};
use crate::text::{Line, Modifier, Span, Style, width};
use crate::theme::Theme;
use crate::widgets::Handled;

/// The hit key of each cell. Its index is `row * columns + column`; use
/// [`Grid::cell_of`] to read it back.
pub const CELL_KEY: &str = "grid-cell";

/// What a grid reports: an enabled cell was chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridAction {
    /// An enabled cell was chosen.
    Chose {
        /// Its row, from 0.
        row: usize,
        /// Its column, from 0.
        column: usize,
    },
}

/// One cell as drawn: its text, centered in the cell, and its style.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CellDraw {
    /// The text in the cell.
    pub text: String,
    /// The style of the text.
    pub style: Style,
}

impl CellDraw {
    /// A cell showing `text` in `style`.
    pub fn new(text: impl Into<String>, style: Style) -> Self {
        Self {
            text: text.into(),
            style,
        }
    }
}

/// Rows by columns, with a selected cell and disabled cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grid {
    rows: usize,
    columns: usize,
    /// Row-major; `true` for a disabled cell.
    disabled: Vec<bool>,
    row: usize,
    column: usize,
    /// True when it has the keyboard, which fills the selected cell.
    pub focused: bool,
}

impl Grid {
    /// A grid of `rows` by `columns` cells, all enabled, with (0, 0) selected.
    pub fn new(rows: usize, columns: usize) -> Self {
        Self {
            rows,
            columns,
            disabled: vec![false; rows * columns],
            row: 0,
            column: 0,
            focused: false,
        }
    }

    /// Mark a cell disabled or enabled. Cells outside the grid are ignored.
    pub fn set_disabled(&mut self, row: usize, column: usize, disabled: bool) {
        if let Some(cell) = self.cell_index(row, column) {
            self.disabled[cell] = disabled;
        }
    }

    /// True for a disabled cell. Cells outside the grid count as disabled.
    pub fn is_disabled(&self, row: usize, column: usize) -> bool {
        self.cell_index(row, column)
            .is_none_or(|cell| self.disabled[cell])
    }

    /// The selected cell as (row, column).
    pub fn selected(&self) -> (usize, usize) {
        (self.row, self.column)
    }

    /// Select a cell, clamped to the grid. Disabled cells can be selected.
    pub fn select(&mut self, row: usize, column: usize) {
        self.row = row.min(self.rows.saturating_sub(1));
        self.column = column.min(self.columns.saturating_sub(1));
    }

    /// Move the selection with the arrows, stopping at the edges. Enter
    /// chooses the selected cell unless it is disabled, in which case nothing
    /// happens.
    pub fn handle(&mut self, key: KeyEvent) -> Handled<GridAction> {
        if key.kind == KeyEventKind::Release {
            return Handled::Ignored;
        }
        if self.rows == 0 || self.columns == 0 {
            return Handled::Ignored;
        }
        let (row, column) = (self.row, self.column);
        if key.is(KeyCode::Up, KeyModifiers::NONE) {
            self.select(row.saturating_sub(1), column);
        } else if key.is(KeyCode::Down, KeyModifiers::NONE) {
            self.select(row + 1, column);
        } else if key.is(KeyCode::Left, KeyModifiers::NONE) {
            self.select(row, column.saturating_sub(1));
        } else if key.is(KeyCode::Right, KeyModifiers::NONE) {
            self.select(row, column + 1);
        } else if key.is(KeyCode::Enter, KeyModifiers::NONE) {
            return self.choose(self.row, self.column);
        } else {
            return Handled::Ignored;
        }
        Handled::Consumed
    }

    /// A click on a cell selects it. A click on the cell that is already
    /// selected chooses it, as Enter would; a disabled cell is selected but
    /// never chosen. Clicks elsewhere are ignored.
    pub fn click(&mut self, hit: Option<HitId>) -> Handled<GridAction> {
        let Some((row, column)) = hit.and_then(|hit| self.cell_of(hit)) else {
            return Handled::Ignored;
        };
        if (row, column) == (self.row, self.column) {
            return self.choose(row, column);
        }
        self.select(row, column);
        Handled::Consumed
    }

    /// The cell a hit region names, when it is a cell of this grid.
    pub fn cell_of(&self, hit: HitId) -> Option<(usize, usize)> {
        if hit.key != CELL_KEY {
            return None;
        }
        let index = hit.index as usize;
        (index < self.rows * self.columns).then(|| (index / self.columns, index % self.columns))
    }

    /// The grid's lines: a header of column names, then one row per model
    /// with the pointer on the selected row.
    ///
    /// `labels` gives each row's name and `headers` each column's name; both
    /// are drawn in columns as wide as their longest label plus two spaces
    /// (labels) and `cell_width` cells (columns). `cell` draws each cell, and
    /// marks the selected one itself when the grid is not [`focused`](Self::focused);
    /// each cell is a hit region keyed by [`CELL_KEY`]. The app adds any panel,
    /// title, or hint around the result.
    pub fn render(
        &self,
        theme: &Theme,
        width_cells: u16,
        labels: &[String],
        headers: &[String],
        cell_width: usize,
        cell: impl Fn(usize, usize) -> CellDraw,
    ) -> Block {
        let mut block = Block::new(width_cells);
        let pointer = width(&theme.glyphs.pointer);
        let prefix = pointer + 1;
        let label_column = labels.iter().map(|label| width(label)).max().unwrap_or(0) + 2;
        let label_cells = |text: &str| pad_right(text, label_column);

        let mut header = " ".repeat(prefix + label_column);
        for column in 0..self.columns {
            let name = headers.get(column).map_or("", String::as_str);
            header.push_str(&center(name, cell_width));
        }
        // The line's own style, so a panel that keeps only spans draws it plain.
        block.push(Line::styled(header, theme.muted.clone()));

        for row in 0..self.rows {
            let selected = row == self.row;
            let (marker, name_style) = if selected {
                (format!("{} ", theme.glyphs.pointer), theme.accent.clone())
            } else {
                (" ".repeat(prefix), Style::new())
            };
            let name = labels.get(row).map_or("", String::as_str);
            let mut spans = vec![
                Span::styled(marker, name_style.clone()),
                Span::styled(label_cells(name), name_style),
            ];
            for column in 0..self.columns {
                let drawn = cell(row, column);
                let mut style = drawn.style;
                if self.focused && (row, column) == self.selected() {
                    style = style.add_modifier(Modifier::REVERSED);
                }
                spans.push(Span::styled(center(&drawn.text, cell_width), style));
            }
            let line = Line::from(spans);
            let y = block.height();
            block.push(line);
            for column in 0..self.columns {
                let x = prefix + label_column + column * cell_width;
                let index = row * self.columns + column;
                block.hit(
                    Rect::new(
                        u16::try_from(x).unwrap_or(u16::MAX),
                        y,
                        u16::try_from(cell_width).unwrap_or(u16::MAX),
                        1,
                    ),
                    HitId::new(CELL_KEY, u32::try_from(index).unwrap_or(u32::MAX)),
                );
            }
        }
        block
    }

    fn cell_index(&self, row: usize, column: usize) -> Option<usize> {
        (row < self.rows && column < self.columns).then(|| row * self.columns + column)
    }

    /// Select the cell and choose it, unless it is disabled.
    fn choose(&mut self, row: usize, column: usize) -> Handled<GridAction> {
        if self.is_disabled(row, column) {
            return Handled::Consumed;
        }
        Handled::Action(GridAction::Chose { row, column })
    }
}

/// `text` padded on the right with spaces to `cells` cells.
fn pad_right(text: &str, cells: usize) -> String {
    let missing = cells.saturating_sub(width(text));
    format!("{text}{}", " ".repeat(missing))
}

/// `text` centered in `cells` cells: any odd space goes on the right.
fn center(text: &str, cells: usize) -> String {
    let missing = cells.saturating_sub(width(text));
    let left = missing / 2;
    format!("{}{text}{}", " ".repeat(left), " ".repeat(missing - left))
}

/// Representative states for the widget gallery and the fit test: a model
/// by effort grid with one unsupported cell.
#[cfg(any(test, feature = "samples"))]
pub(crate) fn samples(theme: &Theme) -> Vec<super::Sample> {
    let (labels, headers) = sample_names();
    let mut grid = sample_grid();
    grid.select(1, 1);
    let theme = theme.clone();
    vec![(
        "grid: models by effort",
        Box::new(move |width| {
            grid.render(&theme, width, &labels, &headers, 8, |row, column| {
                cell_draw(&grid, row, column)
            })
        }),
    )]
}

#[cfg(any(test, feature = "samples"))]
fn sample_names() -> (Vec<String>, Vec<String>) {
    let labels = ["opus", "sonnet", "haiku"].map(str::to_owned).to_vec();
    let headers = ["low", "medium", "high", "max"].map(str::to_owned).to_vec();
    (labels, headers)
}

/// Three models by four efforts; the last model does not support `max`.
#[cfg(any(test, feature = "samples"))]
fn sample_grid() -> Grid {
    let mut grid = Grid::new(3, 4);
    grid.set_disabled(2, 3, true);
    grid
}

/// The mark for a cell: `●` on the selected cell, `–` when disabled, `·`
/// otherwise.
#[cfg(any(test, feature = "samples"))]
fn cell_draw(grid: &Grid, row: usize, column: usize) -> CellDraw {
    let dim = Style::new();
    if grid.is_disabled(row, column) {
        CellDraw::new("–", dim)
    } else if grid.selected() == (row, column) {
        CellDraw::new("●", Style::new().add_modifier(crate::text::Modifier::BOLD))
    } else {
        CellDraw::new("·", dim)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Panel;
    use crate::testing::{assert_fits, to_text};

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    /// The character column of the first `mark` on the line.
    fn column_of(line: &str, mark: char) -> usize {
        line.chars().position(|ch| ch == mark).unwrap()
    }

    #[test]
    fn arrows_move_the_selection_and_stop_at_the_edges() {
        let mut grid = Grid::new(3, 3);
        grid.handle(key(KeyCode::Up));
        assert_eq!(grid.selected(), (0, 0));
        for _ in 0..5 {
            grid.handle(key(KeyCode::Right));
        }
        assert_eq!(grid.selected(), (0, 2));
        for _ in 0..5 {
            grid.handle(key(KeyCode::Down));
        }
        assert_eq!(grid.selected(), (2, 2));
        assert_eq!(grid.handle(key(KeyCode::Left)), Handled::Consumed);
        assert_eq!(grid.selected(), (2, 1));
    }

    #[test]
    fn the_selection_can_rest_on_a_disabled_cell_but_enter_does_nothing_there() {
        let mut grid = Grid::new(3, 4);
        grid.set_disabled(2, 3, true);
        grid.select(2, 3);
        assert_eq!(grid.handle(key(KeyCode::Enter)), Handled::Consumed);
        grid.handle(key(KeyCode::Left));
        assert_eq!(
            grid.handle(key(KeyCode::Enter)),
            Handled::Action(GridAction::Chose { row: 2, column: 2 })
        );
    }

    #[test]
    fn a_click_selects_and_a_second_click_on_the_same_enabled_cell_chooses() {
        let mut grid = Grid::new(3, 4);
        let cell =
            |row: usize, column: usize| Some(HitId::new(CELL_KEY, (row * 4 + column) as u32));
        assert_eq!(grid.click(cell(1, 2)), Handled::Consumed);
        assert_eq!(grid.selected(), (1, 2));
        assert_eq!(
            grid.click(cell(1, 2)),
            Handled::Action(GridAction::Chose { row: 1, column: 2 })
        );
        assert_eq!(grid.click(Some(HitId::new("other", 0))), Handled::Ignored);
        assert_eq!(grid.click(None), Handled::Ignored);
    }

    #[test]
    fn a_disabled_cell_takes_the_selection_on_click_but_never_chooses() {
        let mut grid = Grid::new(3, 4);
        grid.set_disabled(2, 3, true);
        let disabled = Some(HitId::new(CELL_KEY, 11));
        assert_eq!(grid.click(disabled), Handled::Consumed);
        assert_eq!(
            grid.selected(),
            (2, 3),
            "the click still selects it, as today"
        );
        assert_eq!(grid.click(disabled), Handled::Consumed);
    }

    #[test]
    fn every_cell_has_a_hit_that_names_it() {
        let grid = Grid::new(3, 4);
        let (labels, headers) = sample_names();
        let block = grid.render(&Theme::default(), 60, &labels, &headers, 8, |_, _| {
            CellDraw::new("·", Style::new())
        });
        assert_eq!(block.hits().len(), 12);
        for hit in block.hits() {
            let (row, column) = grid.cell_of(hit.id).unwrap();
            assert_eq!(hit.id.index as usize, row * 4 + column);
        }
    }

    #[test]
    fn the_layout_matches_the_model_picker_grid() {
        let mut grid = Grid::new(3, 4);
        grid.set_disabled(2, 3, true);
        grid.select(1, 1);
        let (labels, headers) = sample_names();
        let block = grid.render(
            &Theme::default(),
            60,
            &labels,
            &headers,
            8,
            |row, column| cell_draw(&grid, row, column),
        );
        let text = to_text(block.lines(), 60);
        let lines: Vec<&str> = text.lines().collect();
        // Header: two cells of pointer, then the label column of 8 (the
        // longest name plus two), then each effort centered in 8 cells.
        let header = format!("{}  low    medium   high    max", " ".repeat(10));
        assert_eq!(lines[0], header, "{text}");
        let sonnet = lines.iter().find(|line| line.contains("sonnet")).unwrap();
        assert!(sonnet.starts_with("❯ sonnet  "), "{text}");
        // The selected dot sits under the centered "medium" label.
        assert_eq!(
            column_of(sonnet, '●'),
            column_of(lines[0], 'm') + 2,
            "{text}"
        );
        let haiku = lines.iter().find(|line| line.contains("haiku")).unwrap();
        assert!(haiku.contains('–'), "{text}");
        assert_eq!(text.matches('●').count(), 1, "{text}");
        assert!(text.matches("❯").count() == 1, "{text}");
    }

    #[test]
    fn inside_a_panel_the_hits_follow_the_drawn_cells() {
        let mut grid = Grid::new(3, 4);
        grid.select(0, 0);
        let (labels, headers) = sample_names();
        let panel = Panel {
            padding: 1,
            ..Panel::default()
        };
        let block = panel.block(60, |inner| {
            grid.render(&Theme::default(), inner, &labels, &headers, 8, |_, _| {
                CellDraw::new("·", Style::new())
            })
        });
        // The panel's top border is row 0 and the header row 1, so sonnet
        // (grid row 1) is panel row 3. Its low cell starts after the border,
        // the padding, the pointer, and the label column: 2 + 2 + 8 cells.
        let hit = block.hit_at(2 + 2 + 8, 3);
        assert_eq!(hit, Some(HitId::new(CELL_KEY, 4)), "sonnet, low");
    }

    #[test]
    fn an_empty_grid_ignores_keys() {
        let mut grid = Grid::new(0, 0);
        assert_eq!(grid.handle(key(KeyCode::Enter)), Handled::Ignored);
        assert_eq!(grid.handle(key(KeyCode::Down)), Handled::Ignored);
    }

    #[test]
    fn the_header_is_muted_as_its_line_style() {
        // A panel keeps only a line's spans, so inside one the header draws
        // plain.
        let theme = Theme::default();
        let (labels, headers) = sample_names();
        let block = sample_grid().render(&theme, 60, &labels, &headers, 8, |_, _| {
            CellDraw::new("·", Style::new())
        });
        let header = &block.lines()[0];
        assert_eq!(header.style, theme.muted);
        assert!(header.spans.iter().all(|span| span.style == Style::new()));
    }

    #[test]
    fn samples_fit_every_width() {
        for (name, render) in samples(&Theme::default()) {
            assert_fits(name, 1..=140, |width| render(width).into_lines());
        }
    }
}
