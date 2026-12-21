//! The inline renderer: a live area at the bottom of the terminal, with
//! finished lines printed above it into the terminal's own scrollback.
//!
//! Nothing here queries the terminal. The renderer remembers where its cursor
//! is relative to the top of the live area, moves only relatively (rows with
//! `CSI A`/`CSI B`, columns with `CSI G`, new rows with a line feed), and
//! writes only the cells that changed, inside a synchronized update.
//!
//! Byte strategy, by case:
//! - First frame, a width change, or scrollback: move to the live area's top,
//!   erase down (`CSI J`), print the scrollback lines (each ends with CRLF),
//!   then draw every non-blank cell of the live area.
//! - Any other frame: diff against the shown buffer and write only the changed
//!   cells. A new row is made with CRLF from the last row, which scrolls the
//!   terminal when the live area is at the bottom. Rows that disappear are
//!   erased from the first one down (`CSI J`).
//! - Every frame: hide the cursor, reset the pen first, and end with the pen
//!   reset, the real cursor (shown only when asked), and the end of the
//!   synchronized update. An unchanged frame writes nothing at all.
//! - Exit: move to the live area's top, erase down, show the cursor.

use std::io::{self, Write};

use super::ansi::{Look, set_pen};
use super::buffer::{Buffer, Cell, lay_out};
use crate::layout::{Block, Pos, Size};
use crate::runtime::Renderer;
use crate::text::Line;
use crate::theme::ColorDepth;

/// Draws the live area of an inline app and keeps what it drew, so the next
/// draw writes only the difference. See [`Inline::draw`].
pub struct Inline {
    depth: ColorDepth,
    show_cursor: bool,
    /// What the live area shows, or `None` when nothing is drawn yet or the
    /// terminal may have rewrapped it: the next draw then repaints.
    shown: Option<Buffer>,
    /// The cells each shown row writes, up to its last non-blank cell, for
    /// counting rows after the terminal rewraps them.
    row_widths: Vec<usize>,
    /// The rows the live area takes on screen.
    rows: u16,
    /// The terminal cursor's row, relative to the top of the live area.
    at_row: u16,
    /// The terminal cursor's column, or `None` when it must be re-synced.
    at_col: Option<u16>,
    /// The real cursor's position as the last draw left it, if shown.
    placed_cursor: Option<Pos>,
    /// The alternate screen is shown.
    alternate: bool,
    /// What the alternate screen shows, or `None` when it must be repainted.
    full: Option<Buffer>,
    place: Place,
}

/// Where the live area is on the screen. A frame's moves are relative, so the
/// terminal is asked for its cursor once, and line feeds are counted after that.
#[derive(Default)]
struct Place {
    tracked: bool,
    /// The live area's first row, when known.
    top: Option<u16>,
    /// The next frame asks.
    ask: bool,
    /// Questions without an answer yet. Only the last answer counts.
    asked: u16,
    /// The cursor's row in the live area when it last asked.
    asked_from: u16,
}

/// Save the cursor, go to the first column, ask where it is, and restore it.
const ASK_CURSOR: &str = "\x1b7\r\x1b[6n\x1b8";

impl Inline {
    /// A renderer for a terminal showing `depth` colors. The real cursor is
    /// hidden until [`Inline::with_cursor`] asks for it.
    pub fn new(depth: ColorDepth) -> Self {
        Self {
            depth,
            show_cursor: false,
            shown: None,
            row_widths: Vec::new(),
            rows: 0,
            at_row: 0,
            at_col: Some(0),
            placed_cursor: None,
            alternate: false,
            full: None,
            place: Place::default(),
        }
    }

    /// Show the real terminal cursor at the live block's cursor position
    /// (default: hidden; apps draw their own).
    #[must_use]
    pub fn with_cursor(mut self, show: bool) -> Self {
        self.show_cursor = show;
        self
    }

    /// Print `scrollback` above the live area into the terminal's scrollback,
    /// then draw `live` so the screen shows it, writing only what changed since
    /// the last draw. `screen` is the terminal size; the live area keeps only
    /// its last `screen.height - 1` rows so a redraw can always move back to
    /// its first row. Without a block cursor the cursor rests at the live
    /// area's last row, column 0.
    pub fn draw(
        &mut self,
        out: &mut dyn Write,
        screen: Size,
        scrollback: &[Line],
        live: &Block,
    ) -> io::Result<()> {
        if screen.width == 0 || screen.height == 0 {
            return Ok(());
        }
        let keep = usize::from(screen.height - 1);
        let all = live.lines();
        let skipped = all.len().saturating_sub(keep);
        let visible = &all[skipped..];
        let next = Buffer::from_lines(screen.width, visible);
        let cursor = if self.show_cursor {
            live.cursor().and_then(|pos| clip(pos, skipped, &next))
        } else {
            None
        };
        if scrollback.is_empty()
            && self.shown.as_ref() == Some(&next)
            && self.placed_cursor == cursor
            && !self.place.ask
        {
            return Ok(());
        }

        let incremental = scrollback.is_empty()
            && self
                .shown
                .as_ref()
                .is_some_and(|shown| shown.width() == screen.width);
        let mut frame = Frame::new(self.depth, self.at_row, self.at_col, self.rows);
        frame.screen = screen;
        frame.top = self.place.top;
        frame.start();
        {
            let changes = match (&self.shown, incremental) {
                (Some(shown), true) => shown.diff(&next),
                _ => {
                    frame.rewind_to_top();
                    for line in scrollback {
                        frame.print_scrollback(line);
                    }
                    Buffer::blank(screen.width, 0).diff(&next)
                }
            };
            for (x, y, cell) in changes {
                frame.write_cell(x, y, cell);
            }
        }
        frame.ensure_rows(next.height());
        if frame.height > next.height() {
            frame.clear_below(next.height());
        }
        if next.height() > 0 {
            let target = cursor.unwrap_or(Pos {
                x: 0,
                y: next.height() - 1,
            });
            frame.goto(target.x, target.y);
        }
        if cursor.is_some() {
            frame.show_cursor();
        }
        // An answer on its way is for the rows before this frame moved them.
        if self.place.ask || (self.place.asked > 0 && frame.fed) {
            frame.emit(ASK_CURSOR);
            self.place.ask = false;
            self.place.asked += 1;
            self.place.asked_from = frame.row;
        }
        frame.finish();
        out.write_all(&frame.out)?;
        out.flush()?;

        self.place.top = frame.top;
        self.at_row = frame.row;
        self.at_col = frame.col;
        self.rows = next.height();
        self.row_widths = written_widths(&next);
        self.placed_cursor = cursor;
        self.shown = Some(next);
        Ok(())
    }

    /// The terminal was resized: count the rows the shown live area now takes
    /// after the terminal rewraps it, and repaint on the next draw.
    pub fn resized(&mut self, screen: Size) {
        let width = usize::from(screen.width.max(1));
        let wrapped = |cells: usize| cells.max(1).div_ceil(width);
        let counted: usize = self.row_widths.iter().map(|&cells| wrapped(cells)).sum();
        // Where the cursor rests: at the placed cursor, or column 0 of the last
        // row. A reflowing terminal keeps it at that cell, so its row is the
        // rows above its line plus the rows its column wraps past.
        let rest = self.placed_cursor.unwrap_or(Pos {
            x: 0,
            y: self.rows.saturating_sub(1),
        });
        let above: usize = self
            .row_widths
            .iter()
            .take(usize::from(rest.y))
            .map(|&cells| wrapped(cells))
            .sum();
        let cursor_row = above + usize::from(rest.x) / width;
        // The live area never takes more rows than the screen can rewind over.
        let rows = counted.min(usize::from(screen.height.saturating_sub(1)));
        self.rows = u16::try_from(rows).unwrap_or(u16::MAX);
        self.at_row = u16::try_from(cursor_row.min(rows.saturating_sub(1))).unwrap_or(u16::MAX);
        self.at_col = None;
        self.shown = None;
        self.placed_cursor = None;
        self.full = None;
        self.place.top = None;
        self.place.ask = self.place.tracked;
    }

    /// Erase the live area and leave the cursor at the start of its first row
    /// (on exit). The cursor is shown again.
    pub fn clear(&mut self, out: &mut dyn Write) -> io::Result<()> {
        if self.shown.is_none() && self.rows == 0 {
            return Ok(());
        }
        let mut frame = Frame::new(self.depth, self.at_row, self.at_col, self.rows);
        frame.emit("\x1b[?2026h");
        frame.move_to_row(0);
        frame.emit("\r\x1b[J\x1b[?25h\x1b[?2026l");
        out.write_all(&frame.out)?;
        out.flush()?;
        self.shown = None;
        self.row_widths.clear();
        self.rows = 0;
        self.at_row = 0;
        self.at_col = Some(0);
        self.placed_cursor = None;
        Ok(())
    }

    /// Show `view` on the alternate screen (`CSI ?1049h`, which saves the
    /// cursor and leaves the main screen as it is), repainting it whole when
    /// it changed. Only its first `screen.height` rows are shown.
    pub fn draw_screen(
        &mut self,
        out: &mut dyn Write,
        screen: Size,
        view: &Block,
    ) -> io::Result<()> {
        if screen.width == 0 || screen.height == 0 {
            return Ok(());
        }
        let lines = view.lines();
        let shown = &lines[..lines.len().min(usize::from(screen.height))];
        let next = Buffer::from_lines(screen.width, shown);
        if self.full.as_ref() == Some(&next) {
            return Ok(());
        }
        let mut frame = Frame::new(self.depth, 0, Some(0), screen.height);
        frame.start();
        if !self.alternate {
            frame.emit("\x1b[?1049h");
            self.alternate = true;
        }
        frame.emit("\x1b[H\x1b[2J");
        for (x, y, cell) in Buffer::blank(screen.width, 0).diff(&next) {
            frame.write_cell(x, y, cell);
        }
        frame.finish();
        out.write_all(&frame.out)?;
        out.flush()?;
        self.full = Some(next);
        Ok(())
    }

    /// Go back to the main screen (`CSI ?1049l`, which restores the cursor),
    /// where the live area is as it was; the next draw repaints it.
    pub fn leave_screen(&mut self, out: &mut dyn Write) -> io::Result<()> {
        if !self.alternate {
            return Ok(());
        }
        self.alternate = false;
        self.full = None;
        out.write_all(b"\x1b[?1049l")?;
        out.flush()?;
        self.shown = None;
        Ok(())
    }

    /// Rows the live area takes on screen now.
    pub fn rows(&self) -> u16 {
        self.rows
    }
}

/// The runtime draws through this trait; each method forwards to the inherent
/// method of the same name, which keeps the byte strategy in one place.
impl Renderer for Inline {
    fn draw(
        &mut self,
        out: &mut dyn Write,
        screen: Size,
        scrollback: &[Line],
        live: &Block,
    ) -> io::Result<()> {
        Inline::draw(self, out, screen, scrollback, live)
    }

    fn resized(&mut self, screen: Size) {
        Inline::resized(self, screen);
    }

    fn clear(&mut self, out: &mut dyn Write) -> io::Result<()> {
        Inline::clear(self, out)
    }

    fn draw_screen(&mut self, out: &mut dyn Write, screen: Size, view: &Block) -> io::Result<()> {
        Inline::draw_screen(self, out, screen, view)
    }

    fn leave_screen(&mut self, out: &mut dyn Write) -> io::Result<()> {
        Inline::leave_screen(self, out)
    }

    fn locate(&mut self, on: bool) {
        self.place = Place {
            tracked: on,
            ask: on,
            // Answers to earlier questions still arrive.
            asked: self.place.asked,
            ..Place::default()
        };
    }

    fn located(&mut self, row: u16) {
        self.place.asked = self.place.asked.saturating_sub(1);
        if self.place.tracked && self.place.asked == 0 && !self.place.ask {
            self.place.top = Some(row.saturating_sub(self.place.asked_from));
        }
    }

    fn live_top(&self) -> Option<u16> {
        self.place.top
    }
}

/// For each row of `buffer`, the cells up to and including its last cell that
/// is not a blank in the default style: what the terminal holds after drawing,
/// since blank default cells are never written.
fn written_widths(buffer: &Buffer) -> Vec<usize> {
    let blank = Cell::blank();
    (0..buffer.height())
        .map(|y| {
            (0..buffer.width())
                .rev()
                .find(|&x| buffer.cell(x, y).is_some_and(|cell| *cell != blank))
                .map_or(0, |x| usize::from(x) + 1)
        })
        .collect()
}

/// The cursor position inside the drawn rows, or `None` when it is clipped
/// away or outside the drawn area.
fn clip(pos: Pos, skipped: usize, drawn: &Buffer) -> Option<Pos> {
    let y = u16::try_from(usize::from(pos.y).checked_sub(skipped)?).ok()?;
    (y < drawn.height() && pos.x < drawn.width()).then_some(Pos { x: pos.x, y })
}

/// The bytes of one frame, and the terminal state they leave behind: where
/// the cursor is, relative to the live area's top, and how many live rows
/// exist on screen.
struct Frame {
    out: Vec<u8>,
    depth: ColorDepth,
    pen: Look,
    /// The cursor's row, relative to the live area's top.
    row: u16,
    /// Live rows that exist on screen; the last one is `height - 1`.
    height: u16,
    /// The cursor's column, or `None` when it must be moved before writing.
    col: Option<u16>,
    screen: Size,
    /// The screen row of the live area's top, when known.
    top: Option<u16>,
    /// A line feed was written, so the live area may have moved.
    fed: bool,
}

impl Frame {
    fn new(depth: ColorDepth, row: u16, col: Option<u16>, height: u16) -> Self {
        Self {
            out: Vec::new(),
            depth,
            pen: Look::default(),
            row,
            height,
            col,
            screen: Size::default(),
            top: None,
            fed: false,
        }
    }

    fn emit(&mut self, text: &str) {
        self.out.extend_from_slice(text.as_bytes());
    }

    /// Open the synchronized update, hide the cursor, and start from a reset
    /// pen (the terminal's pen is not known after other output).
    fn start(&mut self) {
        self.emit("\x1b[?2026h\x1b[?25l\x1b[0m");
    }

    /// End the frame: reset the pen (which also closes a link) and the end of
    /// the synchronized update.
    fn finish(&mut self) {
        set_pen(&mut self.out, &mut self.pen, &Look::default());
        self.emit("\x1b[?2026l");
    }

    fn show_cursor(&mut self) {
        self.emit("\x1b[?25h");
    }

    /// Move the cursor to row `y` of the live area with a relative move. Rows
    /// up to `height` exist, so no line feed is needed.
    fn move_to_row(&mut self, y: u16) {
        if y < self.row {
            self.emit(&format!("\x1b[{}A", self.row - y));
        } else if y > self.row {
            self.emit(&format!("\x1b[{}B", y - self.row));
        }
        self.row = y;
    }

    /// Move the cursor to column `x`, with an absolute column move, unless it
    /// is already there.
    fn move_to_col(&mut self, x: u16) {
        if self.col != Some(x) {
            self.emit(&format!("\x1b[{}G", u32::from(x) + 1));
            self.col = Some(x);
        }
    }

    /// Make one more live row exist below the last one. The line feed scrolls
    /// the terminal when the cursor is on its last row.
    fn add_row(&mut self) {
        if self.height == 0 {
            self.move_to_row(0);
        } else {
            self.move_to_row(self.height - 1);
            // Erase with the default pen, or the new row takes the last
            // cell's background.
            set_pen(&mut self.out, &mut self.pen, &Look::default());
            self.emit("\r\n\x1b[K");
            self.fed = true;
            // On the last row, the line feed scrolled the screen.
            if let Some(top) = &mut self.top
                && *top + self.height >= self.screen.height
            {
                *top = top.saturating_sub(1);
            }
            self.row = self.height;
            self.col = Some(0);
        }
        self.height += 1;
    }

    /// Make at least `rows` live rows exist.
    fn ensure_rows(&mut self, rows: u16) {
        while self.height < rows {
            self.add_row();
        }
    }

    /// Go to column `x` of row `y`, making rows as needed.
    fn goto(&mut self, x: u16, y: u16) {
        self.ensure_rows(y + 1);
        self.move_to_row(y);
        self.move_to_col(x);
    }

    /// Write one changed cell. A cell covered by a wide character is drawn by
    /// that character, so it writes nothing.
    fn write_cell(&mut self, x: u16, y: u16, cell: &Cell) {
        if cell.width() == 0 {
            return;
        }
        self.goto(x, y);
        let look = Look::of(cell.style(), self.depth);
        set_pen(&mut self.out, &mut self.pen, &look);
        self.out.extend_from_slice(cell.symbol().as_bytes());
        // A wide or multi-code-point grapheme may not be measured the same by
        // every terminal, so the column is re-synced before the next cell.
        let multi = cell.symbol().chars().count() > 1;
        self.col = if cell.width() > 1 || multi {
            None
        } else {
            Some(x + u16::from(cell.width()))
        };
    }

    /// Move to the live area's top and erase it and everything below.
    fn rewind_to_top(&mut self) {
        self.move_to_row(0);
        self.emit("\r\x1b[J");
        self.col = Some(0);
        self.height = 0;
    }

    /// Print a scrollback line where the live area starts, then a line feed,
    /// so the next line starts below it.
    fn print_scrollback(&mut self, line: &Line) {
        let mut cells = 0;
        for cell in lay_out(line, usize::MAX) {
            cells += usize::from(cell.width());
            if cell.width() == 0 {
                continue;
            }
            let look = Look::of(cell.style(), self.depth);
            set_pen(&mut self.out, &mut self.pen, &look);
            self.out.extend_from_slice(cell.symbol().as_bytes());
        }
        set_pen(&mut self.out, &mut self.pen, &Look::default());
        self.emit("\r\n");
        self.fed = true;
        let rows = cells.max(1).div_ceil(usize::from(self.screen.width.max(1)));
        self.top = self.top.map(|top| {
            let below = usize::from(top) + rows;
            u16::try_from(below)
                .unwrap_or(u16::MAX)
                .min(self.screen.height.saturating_sub(1))
        });
        self.col = Some(0);
    }

    /// Erase from live row `rows` down, leaving `rows` live rows.
    fn clear_below(&mut self, rows: u16) {
        self.move_to_row(rows);
        set_pen(&mut self.out, &mut self.pen, &Look::default());
        self.emit("\r\x1b[J");
        self.col = Some(0);
        self.height = rows;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn through_the_renderer_trait_a_frame_writes_the_same_bytes_as_the_inherent_draw() {
        let screen = Size::new(20, 4);
        let live = Block::from_lines(20, [Line::raw("> ready")]);
        let scrollback = [Line::raw("earlier")];

        let mut direct = Inline::new(ColorDepth::Ansi16);
        let mut direct_out = Vec::new();
        direct
            .draw(&mut direct_out, screen, &scrollback, &live)
            .expect("writing to a vec never fails");

        let mut via_trait: Box<dyn Renderer> = Box::new(Inline::new(ColorDepth::Ansi16));
        let mut trait_out = Vec::new();
        via_trait
            .draw(&mut trait_out, screen, &scrollback, &live)
            .expect("writing to a vec never fails");

        assert!(!trait_out.is_empty());
        assert_eq!(trait_out, direct_out);
    }

    #[test]
    fn a_clipped_cursor_is_hidden_and_a_visible_one_moves_up_with_the_rows() {
        let drawn = Buffer::from_lines(4, &[Line::raw("a"), Line::raw("b")]);
        assert_eq!(
            clip(Pos { x: 1, y: 3 }, 2, &drawn),
            Some(Pos { x: 1, y: 1 })
        );
        assert_eq!(clip(Pos { x: 1, y: 1 }, 2, &drawn), None);
        assert_eq!(clip(Pos { x: 9, y: 2 }, 2, &drawn), None);
    }
}
