//! Cell buffers: a frame as a grid of cells, one grapheme per cell.
//!
//! A wide character (two cells wide) takes two cells: the first holds the
//! symbol with width 2, the second is covered by it with width 0 and an empty
//! symbol. Diffing compares cells, so a wide character that changes to narrow
//! ones (or back) redraws every cell it touched.

use unicode_segmentation::UnicodeSegmentation;

use crate::text::{Line, Style, grapheme_width, safe_text};

/// One cell of a [`Buffer`]: a grapheme, how many cells it takes, and its
/// style.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    symbol: String,
    width: u8,
    style: Style,
}

impl Cell {
    /// A blank cell: one space in the default style.
    pub fn blank() -> Self {
        Self::new(" ", 1, Style::new())
    }

    fn new(symbol: &str, width: u8, style: Style) -> Self {
        Self {
            symbol: symbol.to_owned(),
            width,
            style,
        }
    }

    /// A cell covered by a wide character: no symbol, width 0.
    fn covered(style: Style) -> Self {
        Self::new("", 0, style)
    }

    /// The grapheme drawn in this cell; empty for a cell covered by a wide
    /// character.
    pub fn symbol(&self) -> &str {
        &self.symbol
    }

    /// Terminal cells the symbol takes from here: 1 or 2 for the cell that
    /// starts a symbol, 0 for the cell a wide character covers.
    pub fn width(&self) -> u8 {
        self.width
    }

    /// The style the symbol is drawn in.
    pub fn style(&self) -> &Style {
        &self.style
    }
}

/// A grid of cells, `width` by `height`, row by row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Buffer {
    width: u16,
    height: u16,
    cells: Vec<Cell>,
}

impl Buffer {
    /// A buffer of blank cells.
    pub fn blank(width: u16, height: u16) -> Self {
        let count = usize::from(width) * usize::from(height);
        Self {
            width,
            height,
            cells: vec![Cell::blank(); count],
        }
    }

    /// `lines`, one per row, laid out `width` cells wide. A line is cut before
    /// the first grapheme that does not fit, so a wide character never sits
    /// half on the right edge. Control characters are escaped first.
    pub fn from_lines(width: u16, lines: &[Line]) -> Self {
        let mut buffer = Self::blank(width, u16::try_from(lines.len()).unwrap_or(u16::MAX));
        let stride = usize::from(width);
        for (y, line) in lines.iter().enumerate() {
            for (x, cell) in lay_out(line, stride).into_iter().enumerate() {
                buffer.cells[y * stride + x] = cell;
            }
        }
        buffer
    }

    /// Columns in the buffer.
    pub fn width(&self) -> u16 {
        self.width
    }

    /// Rows in the buffer.
    pub fn height(&self) -> u16 {
        self.height
    }

    /// The cell at column `x` and row `y`, if inside the buffer.
    pub fn cell(&self, x: u16, y: u16) -> Option<&Cell> {
        if x >= self.width || y >= self.height {
            return None;
        }
        self.cells
            .get(usize::from(y) * usize::from(self.width) + usize::from(x))
    }

    /// The cells of `next` that differ from this buffer, with their column
    /// and row, in reading order. A cell outside this buffer counts as blank,
    /// so a buffer of another size diffs as if it were padded with blanks.
    pub fn diff<'a>(&self, next: &'a Buffer) -> Vec<(u16, u16, &'a Cell)> {
        let mut changes = Vec::new();
        for y in 0..next.height {
            for x in 0..next.width {
                let Some(after) = next.cell(x, y) else {
                    continue;
                };
                let changed = match self.cell(x, y) {
                    Some(before) => before != after,
                    None => *after != Cell::blank(),
                };
                if changed {
                    changes.push((x, y, after));
                }
            }
        }
        changes
    }
}

/// The cells `line` takes, in order, cut before the first grapheme that would
/// pass `max` cells. Escaped controls are laid out as their escape text.
pub(crate) fn lay_out(line: &Line, max: usize) -> Vec<Cell> {
    let mut cells: Vec<Cell> = Vec::new();
    for grapheme in line.styled_graphemes(&Style::new()) {
        let safe = safe_text(&grapheme.symbol);
        for symbol in safe.graphemes(true) {
            let columns = grapheme_width(symbol);
            if columns == 0 {
                continue;
            }
            if cells.len() + columns > max {
                return cells;
            }
            // `columns` is 1 or 2 (see grapheme_width).
            let width = u8::try_from(columns).unwrap_or(2);
            cells.push(Cell::new(symbol, width, grapheme.style.clone()));
            if width == 2 {
                cells.push(Cell::covered(grapheme.style.clone()));
            }
        }
    }
    cells
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{Color, Span};

    fn symbols(buffer: &Buffer, y: u16) -> Vec<String> {
        (0..buffer.width())
            .map(|x| buffer.cell(x, y).unwrap().symbol().to_owned())
            .collect()
    }

    fn positions(changes: &[(u16, u16, &Cell)]) -> Vec<(u16, u16)> {
        changes.iter().map(|(x, y, _)| (*x, *y)).collect()
    }

    #[test]
    fn graphemes_take_one_cell_and_wide_characters_cover_a_second() {
        let buffer = Buffer::from_lines(4, &[Line::raw("a漢b")]);
        assert_eq!(buffer.cell(0, 0).unwrap().symbol(), "a");
        assert_eq!(buffer.cell(1, 0).unwrap().width(), 2);
        assert_eq!(buffer.cell(2, 0).unwrap().width(), 0);
        assert_eq!(buffer.cell(2, 0).unwrap().symbol(), "");
        assert_eq!(buffer.cell(3, 0).unwrap().symbol(), "b");
    }

    #[test]
    fn a_wide_character_that_would_cross_the_right_edge_ends_the_line() {
        // The wide character needs columns 2 and 3; the line stops before it,
        // so the "c" after it is not drawn either.
        let buffer = Buffer::from_lines(3, &[Line::raw("ab漢c")]);
        assert_eq!(symbols(&buffer, 0), vec!["a", "b", " "]);
    }

    #[test]
    fn combining_marks_and_emoji_sequences_are_one_cell_each() {
        let buffer = Buffer::from_lines(3, &[Line::raw("e\u{301}👨\u{200d}👩")]);
        assert_eq!(buffer.cell(0, 0).unwrap().symbol(), "e\u{301}");
        assert_eq!(buffer.cell(0, 0).unwrap().width(), 1);
        assert_eq!(buffer.cell(1, 0).unwrap().symbol(), "👨\u{200d}👩");
        assert_eq!(buffer.cell(1, 0).unwrap().width(), 2);
        assert_eq!(buffer.cell(2, 0).unwrap().width(), 0);
    }

    #[test]
    fn control_characters_are_escaped_and_never_stored() {
        let buffer = Buffer::from_lines(30, &[Line::raw("a\x1b]8;;evil\x07b")]);
        let text: String = (0..30)
            .map(|x| buffer.cell(x, 0).unwrap().symbol())
            .collect();
        assert!(!text.chars().any(char::is_control));
        assert!(text.contains("\\u{1b}"));
    }

    #[test]
    fn styles_stay_with_their_graphemes() {
        let line = Line::from(vec![
            Span::styled("ab", Style::new().fg(Color::Red)),
            Span::raw("c"),
        ]);
        let buffer = Buffer::from_lines(3, &[line]);
        assert_eq!(buffer.cell(1, 0).unwrap().style().fg, Some(Color::Red));
        assert_eq!(buffer.cell(2, 0).unwrap().style().fg, None);
    }

    #[test]
    fn short_lines_are_padded_with_blank_cells() {
        let buffer = Buffer::from_lines(3, &[Line::raw("a")]);
        assert_eq!(buffer.cell(1, 0), Some(&Cell::blank()));
        assert_eq!(buffer.height(), 1);
    }

    #[test]
    fn diff_of_equal_buffers_is_empty() {
        let lines = [Line::raw("abc"), Line::raw("漢")];
        let before = Buffer::from_lines(4, &lines);
        assert!(before.diff(&Buffer::from_lines(4, &lines)).is_empty());
    }

    #[test]
    fn diff_lists_only_changed_cells_with_their_positions() {
        let before = Buffer::from_lines(5, &[Line::raw("abcde"), Line::raw("fghij")]);
        let after = Buffer::from_lines(5, &[Line::raw("abXde"), Line::raw("fghij")]);
        let changes = before.diff(&after);
        assert_eq!(positions(&changes), vec![(2, 0)]);
        assert_eq!(changes[0].2.symbol(), "X");
    }

    #[test]
    fn a_wide_character_replaced_by_narrow_ones_redraws_every_cell_it_covered() {
        let before = Buffer::from_lines(2, &[Line::raw("漢")]);
        let after = Buffer::from_lines(2, &[Line::raw("ab")]);
        assert_eq!(positions(&before.diff(&after)), vec![(0, 0), (1, 0)]);
    }

    #[test]
    fn a_narrow_character_replaced_by_a_wide_one_redraws_the_covered_cell() {
        let before = Buffer::from_lines(2, &[Line::raw("ab")]);
        let after = Buffer::from_lines(2, &[Line::raw("漢")]);
        let changes = before.diff(&after);
        assert_eq!(positions(&changes), vec![(0, 0), (1, 0)]);
        assert_eq!(changes[0].2.width(), 2);
        assert_eq!(changes[1].2.width(), 0);
    }

    #[test]
    fn a_wide_character_replaced_by_another_of_the_same_width_redraws_only_its_leader() {
        let before = Buffer::from_lines(2, &[Line::raw("漢")]);
        let after = Buffer::from_lines(2, &[Line::raw("字")]);
        assert_eq!(positions(&before.diff(&after)), vec![(0, 0)]);
    }

    #[test]
    fn a_restyled_wide_character_redraws_both_of_its_cells() {
        let before = Buffer::from_lines(2, &[Line::styled("漢", Style::new().fg(Color::Red))]);
        let after = Buffer::from_lines(2, &[Line::styled("漢", Style::new().fg(Color::Blue))]);
        assert_eq!(positions(&before.diff(&after)), vec![(0, 0), (1, 0)]);
    }

    #[test]
    fn a_diff_against_a_smaller_buffer_treats_missing_cells_as_blank() {
        let before = Buffer::blank(2, 1);
        let after = Buffer::from_lines(2, &[Line::raw("a"), Line::raw("b")]);
        assert_eq!(positions(&before.diff(&after)), vec![(0, 0), (0, 1)]);
    }
}
