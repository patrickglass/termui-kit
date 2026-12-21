//! Line-based layout: text laid out for an exact width.
//!
//! A component describes itself as lines already laid out for a width, so its
//! height is its line count and measuring can never disagree with drawing.
//! Widths are terminal cells, measured by grapheme. No layout code subtracts
//! hand-picked offsets: the helpers compute every inner width from what they
//! draw.
//!
//! - [`wrap`]: word wrapping that keeps styles and knows wide characters.
//! - [`hard_wrap`]: grapheme wrapping that preserves spaces and indentation.
//! - [`gutter`]: a lead column (bullet, hook, number) beside a body.
//! - [`Panel`]: a bordered box with a title and padding, exactly `width` wide.
//! - [`fit`] and [`pad`]: cut or fill a line to a width.
//! - [`Block`]: lines plus what was drawn where (hit regions) and the cursor.
//!   Its combinators move both along with the lines, so a click maps to what
//!   was drawn without laying anything out again.

use unicode_segmentation::UnicodeSegmentation;

use crate::text::{Line, Span, Style, grapheme_width, safe_text, width};

/// Laid-out lines. Every line fits the width it was laid out for.
pub type Lines = Vec<Line>;

/// A size in cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Size {
    /// Columns.
    pub width: u16,
    /// Rows.
    pub height: u16,
}

impl Size {
    /// A size of `width` columns and `height` rows.
    pub const fn new(width: u16, height: u16) -> Self {
        Self { width, height }
    }
}

/// A rectangle of cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Rect {
    /// The left column.
    pub x: u16,
    /// The top row.
    pub y: u16,
    /// Columns covered.
    pub width: u16,
    /// Rows covered.
    pub height: u16,
}

impl Rect {
    /// The rectangle with its top left cell at `x`, `y`.
    pub const fn new(x: u16, y: u16, width: u16, height: u16) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// True when the cell at `x`, `y` is inside.
    pub fn contains(&self, x: u16, y: u16) -> bool {
        x >= self.x
            && y >= self.y
            && u32::from(x) < u32::from(self.x) + u32::from(self.width)
            && u32::from(y) < u32::from(self.y) + u32::from(self.height)
    }

    fn offset(self, dx: u16, dy: u16) -> Self {
        Self {
            x: self.x.saturating_add(dx),
            y: self.y.saturating_add(dy),
            ..self
        }
    }
}

/// Names a drawn element for hit testing: a key such as `"option"`, and an
/// index such as which option.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HitId {
    /// What kind of thing it is, such as a widget's key constant.
    pub key: &'static str,
    /// Which one of that kind.
    pub index: u32,
}

impl HitId {
    /// The region `index` of the kind `key`.
    pub const fn new(key: &'static str, index: u32) -> Self {
        Self { key, index }
    }
}

/// A cell position: `x` is the column and `y` the row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Pos {
    /// The column.
    pub x: u16,
    /// The row.
    pub y: u16,
}

/// A drawn region and what it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Hit {
    /// The cells it covers.
    pub area: Rect,
    /// What a click there means.
    pub id: HitId,
}

/// Lines laid out for `width`, with hit regions and an optional cursor, all
/// relative to the block's top-left cell.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Block {
    width: u16,
    lines: Lines,
    hits: Vec<Hit>,
    focus: Option<Focus>,
}

/// Where the keyboard is in a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Focus {
    at: Pos,
    /// The terminal's cursor goes there too.
    cursor: bool,
}

impl Focus {
    fn offset(self, dx: u16, dy: u16) -> Self {
        let at = Pos {
            x: self.at.x.saturating_add(dx),
            y: self.at.y.saturating_add(dy),
        };
        Self { at, ..self }
    }
}

impl Block {
    /// An empty block `width` cells wide.
    pub fn new(width: u16) -> Self {
        Self {
            width,
            ..Self::default()
        }
    }

    /// `lines`, each cut to `width`.
    pub fn from_lines(width: u16, lines: impl IntoIterator<Item = Line>) -> Self {
        let max = usize::from(width);
        Self {
            width,
            lines: lines.into_iter().map(|line| fit(&line, max)).collect(),
            ..Self::default()
        }
    }

    /// A paragraph: `text` in `style`, wrapped to `width`.
    pub fn text(width: u16, text: impl Into<String>, style: impl AsRef<Style>) -> Self {
        let text = Span::styled(text.into(), style.as_ref().clone());
        Self::from_lines(width, wrap(&[text], usize::from(width)))
    }

    /// The width the block was laid out for, in cells.
    pub fn width(&self) -> u16 {
        self.width
    }

    /// The number of lines.
    pub fn height(&self) -> u16 {
        u16::try_from(self.lines.len()).unwrap_or(u16::MAX)
    }

    /// True when the block has no lines.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// The lines.
    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// The lines, without the regions and the cursor.
    pub fn into_lines(self) -> Lines {
        self.lines
    }

    /// The clickable regions.
    pub fn hits(&self) -> &[Hit] {
        &self.hits
    }

    /// Where the terminal's cursor goes, if the block shows it.
    pub fn cursor(&self) -> Option<Pos> {
        self.focus
            .filter(|focus| focus.cursor)
            .map(|focus| focus.at)
    }

    /// The row with the keyboard: the cursor's, or the one given to
    /// [`set_focus_row`](Self::set_focus_row). A screen too short for the block
    /// keeps it in view.
    pub fn focus_row(&self) -> Option<u16> {
        self.focus.map(|focus| focus.at.y)
    }

    /// Add a line at the bottom, cut to the block's width.
    pub fn push(&mut self, line: impl Into<Line>) {
        self.lines.push(fit(&line.into(), usize::from(self.width)));
    }

    /// Add a line at the bottom that `id` covers across the whole width.
    pub fn push_hit(&mut self, line: impl Into<Line>, id: HitId) {
        let y = self.height();
        self.push(line);
        self.hit(Rect::new(0, y, self.width, 1), id);
    }

    /// Record that `area` shows `id`. Later hits are on top of earlier ones.
    pub fn hit(&mut self, area: Rect, id: HitId) {
        self.hits.push(Hit { area, id });
    }

    /// Put the cursor at column `x` of row `y`.
    pub fn set_cursor(&mut self, x: u16, y: u16) {
        self.focus = Some(Focus {
            at: Pos { x, y },
            cursor: true,
        });
    }

    /// Say that row `y` has the keyboard, without a cursor there.
    pub fn set_focus_row(&mut self, y: u16) {
        self.focus = Some(Focus {
            at: Pos { x: 0, y },
            cursor: false,
        });
    }

    /// The topmost hit region at a cell.
    pub fn hit_at(&self, x: u16, y: u16) -> Option<HitId> {
        self.hits
            .iter()
            .rev()
            .find(|hit| hit.area.contains(x, y))
            .map(|hit| hit.id)
    }

    /// Stack `below` under this block. Its hits and cursor move down with it;
    /// its cursor wins when both have one.
    pub fn append(&mut self, below: Block) {
        let dy = self.height();
        self.hits.extend(below.hits.into_iter().map(|hit| Hit {
            area: hit.area.offset(0, dy),
            ..hit
        }));
        if let Some(focus) = below.focus {
            self.focus = Some(focus.offset(0, dy));
        }
        let max = usize::from(self.width);
        self.lines
            .extend(below.lines.into_iter().map(|line| fit(&line, max)));
    }

    /// Blocks one under another, `width` wide.
    pub fn stack(width: u16, blocks: impl IntoIterator<Item = Block>) -> Self {
        let mut stacked = Self::new(width);
        for block in blocks {
            stacked.append(block);
        }
        stacked
    }

    /// Blocks side by side, each in a column as wide as its own width, with
    /// `gap` blank cells between columns. Shorter columns are padded with
    /// blank rows. The result is the columns' total width.
    pub fn row(columns: impl IntoIterator<Item = Block>, gap: u16) -> Self {
        let columns: Vec<Block> = columns.into_iter().collect();
        let gap_cells = usize::from(gap);
        let total = columns
            .iter()
            .map(|column| usize::from(column.width))
            .sum::<usize>()
            + gap_cells * columns.len().saturating_sub(1);
        let width = u16::try_from(total).unwrap_or(u16::MAX);
        let height = columns.iter().map(Block::height).max().unwrap_or(0);
        let mut row = Self::new(width);
        let mut x: u16 = 0;
        let mut lines = vec![Vec::<Span>::new(); usize::from(height)];
        for (index, column) in columns.into_iter().enumerate() {
            if index > 0 {
                for spans in &mut lines {
                    spans.push(Span::raw(" ".repeat(gap_cells)));
                }
                x = x.saturating_add(gap);
            }
            let cells = usize::from(column.width);
            for (y, spans) in lines.iter_mut().enumerate() {
                let line = column.lines.get(y).cloned().unwrap_or_default();
                spans.extend(flatten(pad(&line, cells)));
            }
            row.hits.extend(column.hits.iter().map(|hit| Hit {
                area: hit.area.offset(x, 0),
                ..*hit
            }));
            if let Some(focus) = column.focus {
                row.focus = Some(focus.offset(x, 0));
            }
            x = x.saturating_add(column.width);
        }
        row.lines = lines.into_iter().map(Line::from).collect();
        row
    }

    /// Draw `top` over this block with its top-left at column `x`, row `y`.
    /// The rows it covers are replaced in that span of columns, and its hits
    /// go on top. Rows past the bottom are not added.
    pub fn overlay(&mut self, top: Block, x: u16, y: u16) {
        let left = usize::from(x);
        let max = usize::from(self.width);
        for (row, line) in top.lines.iter().enumerate() {
            let Some(target) = self.lines.get_mut(usize::from(y) + row) else {
                break;
            };
            let cover = usize::from(top.width).min(max.saturating_sub(left));
            let mut spans = pad(&cut(target, 0, left), left).spans;
            spans.extend(flatten(pad(line, cover)));
            spans.extend(cut(target, left + cover, max).spans);
            // `cut` folded the target's line style into the pieces it kept.
            *target = fit(&Line::from(spans), max);
        }
        self.hits.extend(top.hits.into_iter().map(|hit| Hit {
            area: hit.area.offset(x, y),
            ..hit
        }));
        if let Some(focus) = top.focus {
            self.focus = Some(focus.offset(x, y));
        }
    }

    /// Move everything right by `cells` blank columns, keeping the width (the
    /// right edge is cut).
    #[must_use]
    pub fn indent(self, cells: u16) -> Self {
        let lead = " ".repeat(usize::from(cells));
        let width = self.width;
        let lines = self.lines.into_iter().map(|line| {
            let mut spans = vec![Span::raw(lead.clone())];
            spans.extend(line.spans);
            Line {
                spans,
                style: line.style,
            }
        });
        let mut moved = Self::from_lines(width, lines);
        moved.hits = self
            .hits
            .into_iter()
            .map(|hit| Hit {
                area: hit.area.offset(cells, 0),
                ..hit
            })
            .collect();
        moved.focus = self.focus.map(|focus| focus.offset(cells, 0));
        moved
    }

    /// Rows `start..start + height`, with hits and the cursor kept only where
    /// they fall inside.
    #[must_use]
    pub fn window(self, start: u16, height: u16) -> Self {
        let end = start.saturating_add(height);
        let lines = self
            .lines
            .into_iter()
            .skip(usize::from(start))
            .take(usize::from(height))
            .collect();
        let hits = self
            .hits
            .into_iter()
            .filter(|hit| hit.area.y < end && hit.area.y.saturating_add(hit.area.height) > start)
            .map(|hit| {
                let top = hit.area.y.max(start);
                let bottom = hit.area.y.saturating_add(hit.area.height).min(end);
                Hit {
                    area: Rect {
                        y: top - start,
                        height: bottom - top,
                        ..hit.area
                    },
                    ..hit
                }
            })
            .collect();
        let focus = self
            .focus
            .filter(|focus| focus.at.y >= start && focus.at.y < end)
            .map(|mut focus| {
                focus.at.y -= start;
                focus
            });
        Self {
            width: self.width,
            lines,
            hits,
            focus,
        }
    }

    /// The last `height` rows (all of them when shorter).
    #[must_use]
    pub fn tail(self, height: u16) -> Self {
        let start = self.height().saturating_sub(height);
        self.window(start, height)
    }

    /// The block with `style` under everything in it, across its whole width,
    /// such as a background.
    #[must_use]
    pub fn filled(mut self, style: impl AsRef<Style>) -> Self {
        let cells = usize::from(self.width);
        for line in &mut self.lines {
            let under = style.as_ref().clone().patch(&line.style);
            *line = pad(line, cells).style(under);
        }
        self
    }

    /// The block as one region: a click anywhere in it means `id`.
    #[must_use]
    pub fn clickable(mut self, id: HitId) -> Self {
        let area = Rect::new(0, 0, self.width, self.height());
        self.hits = vec![Hit { area, id }];
        self
    }

    /// The block with each region's id changed by `id`.
    pub(crate) fn map_hits(mut self, id: impl Fn(HitId) -> HitId) -> Self {
        for hit in &mut self.hits {
            hit.id = id(hit.id);
        }
        self
    }

    /// Pad with blank rows at the bottom to exactly `height` rows, or cut.
    #[must_use]
    pub fn with_height(mut self, height: u16) -> Self {
        if self.height() > height {
            return self.window(0, height);
        }
        self.lines.resize(usize::from(height), Line::default());
        self
    }
}

impl IntoIterator for Block {
    type Item = Line;
    type IntoIter = std::vec::IntoIter<Line>;

    /// The lines, such as to pass to [`Cx::print`](crate::runtime::Cx::print).
    fn into_iter(self) -> Self::IntoIter {
        self.lines.into_iter()
    }
}

/// One grapheme with its style and width.
struct Atom {
    text: String,
    style: Style,
    width: usize,
}

/// Word-wrap styled text to `max` cells. `\n` starts a new line, words longer
/// than a line are broken, and spaces at a break are dropped. Always returns
/// at least one line; a grapheme wider than `max` is clipped whole, leaving
/// its row empty. Control characters are shown escaped (see [`safe_text`]).
pub fn wrap(spans: &[Span], max: usize) -> Lines {
    let mut wrapper = Wrapper::new(max);
    for grapheme in safe_line(spans).styled_graphemes(&Style::new()) {
        if grapheme.symbol == "\n" {
            wrapper.place_word();
            wrapper.new_line();
        } else {
            wrapper.push(&grapheme.symbol, grapheme.style);
        }
    }
    wrapper.finish()
}

/// `spans` with their controls escaped (see [`safe_text`]), as one line.
fn safe_line(spans: &[Span]) -> Line {
    Line::from(
        spans
            .iter()
            .map(|span| Span::styled(safe_text(&span.content).into_owned(), span.style.clone()))
            .collect::<Vec<_>>(),
    )
}

/// Break text at grapheme boundaries to fit `max` cells, preserving spaces,
/// indentation, and explicit newlines. Unlike [`wrap`], words and trailing
/// spaces have no special treatment. Controls are escaped by [`safe_text`].
/// Returns at least one line; a grapheme wider than `max` is clipped whole.
pub fn hard_wrap(text: &str, max: usize, style: Style) -> Lines {
    let mut lines = Lines::new();
    let mut current = String::new();
    let mut used = 0;
    for grapheme in safe_text(text).graphemes(true) {
        let cells = grapheme_width(grapheme);
        if grapheme == "\n" || (used + cells > max && !current.is_empty()) {
            lines.push(Line::styled(std::mem::take(&mut current), style.clone()));
            used = 0;
        }
        if grapheme != "\n" {
            current.push_str(grapheme);
            used += cells;
        }
    }
    lines.push(Line::styled(current, style));
    lines.into_iter().map(|line| fit(&line, max)).collect()
}

/// Greedy line filling: a word waits in `word` until a space or the end
/// decides whether it fits on the current line.
struct Wrapper {
    max: usize,
    lines: Vec<Vec<Atom>>,
    line_width: usize,
    word: Vec<Atom>,
    word_width: usize,
    spaces: Vec<Atom>,
    spaces_width: usize,
}

impl Wrapper {
    fn new(max: usize) -> Self {
        Self {
            max,
            lines: vec![Vec::new()],
            line_width: 0,
            word: Vec::new(),
            word_width: 0,
            spaces: Vec::new(),
            spaces_width: 0,
        }
    }

    fn push(&mut self, text: &str, style: Style) {
        let atom = Atom {
            text: text.to_owned(),
            style,
            width: grapheme_width(text),
        };
        if text.chars().all(char::is_whitespace) {
            self.place_word();
            self.spaces_width += atom.width;
            self.spaces.push(atom);
        } else {
            self.word_width += atom.width;
            self.word.push(atom);
        }
    }

    fn new_line(&mut self) {
        self.lines.push(Vec::new());
        self.line_width = 0;
        self.spaces.clear();
        self.spaces_width = 0;
    }

    /// Move the pending word onto the current line, starting a new line first
    /// when it does not fit, and breaking it when it is wider than a line.
    fn place_word(&mut self) {
        if self.word.is_empty() {
            return;
        }
        if self.line_width > 0 && self.line_width + self.spaces_width + self.word_width > self.max {
            self.new_line();
        }
        let current = self.lines.last_mut().expect("at least one line");
        current.append(&mut self.spaces);
        self.line_width += self.spaces_width;
        self.spaces_width = 0;
        for atom in std::mem::take(&mut self.word) {
            if self.line_width > 0 && self.line_width + atom.width > self.max {
                self.new_line();
            }
            self.line_width += atom.width;
            self.lines.last_mut().expect("at least one line").push(atom);
        }
        self.word_width = 0;
    }

    fn finish(mut self) -> Lines {
        self.place_word();
        let max = self.max;
        self.lines
            .into_iter()
            .map(|atoms| {
                let line = join(atoms);
                if line.width() > max {
                    fit(&line, max)
                } else {
                    line
                }
            })
            .collect()
    }
}

/// The line's spans with the line's own style folded into each, so they keep
/// their look when moved into another line.
pub(crate) fn flatten(line: Line) -> Vec<Span> {
    let base = line.style;
    line.spans
        .into_iter()
        .map(|span| Span::styled(span.content, base.clone().patch(&span.style)))
        .collect()
}

/// Merge neighboring atoms with the same style into spans.
fn join(atoms: Vec<Atom>) -> Line {
    let mut spans: Vec<Span> = Vec::new();
    for atom in atoms {
        match spans.last_mut() {
            Some(last) if last.style == atom.style => last.content.to_mut().push_str(&atom.text),
            _ => spans.push(Span::styled(atom.text, atom.style)),
        }
    }
    Line::from(spans)
}

/// The cells `start..end` of `line`, keeping styles. A wide character that
/// straddles either edge is dropped.
fn cut(line: &Line, start: usize, end: usize) -> Line {
    let mut atoms = Vec::new();
    let mut at = 0;
    for grapheme in line.styled_graphemes(&Style::new()) {
        let symbol = safe_text(&grapheme.symbol);
        let cells = crate::text::width(&symbol);
        if at >= start && at + cells <= end {
            atoms.push(Atom {
                text: symbol.into_owned(),
                style: grapheme.style,
                width: cells,
            });
        } else if at < start && at + cells > start {
            // A wide character cut by the start edge leaves its covered
            // columns blank, so the cells after it keep their places.
            for _ in start..(at + cells).min(end) {
                atoms.push(Atom {
                    text: " ".to_owned(),
                    style: Style::new(),
                    width: 1,
                });
            }
        }
        at += cells;
        if at >= end {
            break;
        }
    }
    join(atoms)
}

/// Cut `line` to at most `max` cells, keeping styles. A wide character that
/// would straddle the edge is dropped. Control characters are shown escaped.
pub fn fit(line: &Line, max: usize) -> Line {
    let mut atoms = Vec::new();
    let mut used = 0;
    for grapheme in safe_line(&line.spans).styled_graphemes(&Style::new()) {
        let cells = grapheme_width(&grapheme.symbol);
        if used + cells > max {
            break;
        }
        used += cells;
        atoms.push(Atom {
            text: grapheme.symbol.into_owned(),
            style: grapheme.style,
            width: cells,
        });
    }
    let mut fitted = join(atoms);
    fitted.style = line.style.clone();
    fitted
}

/// [`fit`], ending in `…` when something was cut.
pub fn truncate(line: &Line, max: usize) -> Line {
    if safe_line(&line.spans).width() <= max {
        return fit(line, max);
    }
    let mut cut = fit(line, max.saturating_sub(1));
    if max > 0 {
        let style = cut.spans.last().map(|span| span.style.clone());
        cut.push_span(Span::styled("…", style.unwrap_or_default()));
    }
    cut
}

/// One row of a table: each cell in a column of the given width, with two
/// blank cells between columns. A cell that is too long ends in `…`. Give each
/// row the same widths and the columns line up.
///
/// ```
/// use termui::layout::columns;
///
/// let row = columns([("api".into(), 6), ("running".into(), 8)]);
/// assert_eq!(row.to_string(), "api     running ");
/// ```
pub fn columns(cells: impl IntoIterator<Item = (Line, usize)>) -> Line {
    let mut spans = Vec::new();
    for (index, (cell, width)) in cells.into_iter().enumerate() {
        if index > 0 {
            spans.push(Span::raw("  "));
        }
        spans.extend(flatten(pad(&truncate(&cell, width), width)));
    }
    Line::from(spans)
}

/// `line` cut or padded with spaces to exactly `cells` wide.
pub fn pad(line: &Line, cells: usize) -> Line {
    let mut fitted = fit(line, cells);
    let missing = cells.saturating_sub(fitted.width());
    if missing > 0 {
        fitted.spans.push(Span::raw(" ".repeat(missing)));
    }
    fitted
}

/// A lead column beside a body: `first` on the first line, `rest` on the
/// others. The lead is as wide as the wider of the two, measured, and `body`
/// is laid out for exactly the width that remains.
pub fn gutter(first: Span, rest: Span, max: usize, body: impl FnOnce(usize) -> Lines) -> Lines {
    let lead = width(&first.content).max(width(&rest.content));
    let inner = max.saturating_sub(lead);
    if inner == 0 {
        return vec![fit(&Line::from(first), max)];
    }
    let padded = |span: Span| {
        let missing = lead - width(&span.content);
        let mut content = span.content.into_owned();
        content.push_str(&" ".repeat(missing));
        Span::styled(content, span.style)
    };
    let (first, rest) = (padded(first), padded(rest));
    body(inner)
        .into_iter()
        .enumerate()
        .map(|(index, line)| {
            let mut spans = vec![if index == 0 {
                first.clone()
            } else {
                rest.clone()
            }];
            spans.extend(fit(&line, inner).spans);
            Line::from(spans)
        })
        .collect()
}

/// The characters that draw a box.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BorderSet {
    /// The top left corner.
    pub top_left: String,
    /// The top right corner.
    pub top_right: String,
    /// The bottom left corner.
    pub bottom_left: String,
    /// The bottom right corner.
    pub bottom_right: String,
    /// The top and bottom edges.
    pub horizontal: String,
    /// The left and right edges.
    pub vertical: String,
}

impl BorderSet {
    fn of(corners: [&str; 4], horizontal: &str, vertical: &str) -> Self {
        let [top_left, top_right, bottom_left, bottom_right] = corners.map(str::to_owned);
        Self {
            top_left,
            top_right,
            bottom_left,
            bottom_right,
            horizontal: horizontal.to_owned(),
            vertical: vertical.to_owned(),
        }
    }

    /// `╭─╮ │ ╰─╯`
    pub fn rounded() -> Self {
        Self::of(["╭", "╮", "╰", "╯"], "─", "│")
    }

    /// `┌─┐ │ └─┘`
    pub fn square() -> Self {
        Self::of(["┌", "┐", "└", "┘"], "─", "│")
    }

    /// `┏━┓ ┃ ┗━┛`
    pub fn heavy() -> Self {
        Self::of(["┏", "┓", "┗", "┛"], "━", "┃")
    }

    /// `╔═╗ ║ ╚═╝`
    pub fn double() -> Self {
        Self::of(["╔", "╗", "╚", "╝"], "═", "║")
    }

    /// `+-+ | +-+`, for terminals without box-drawing characters.
    pub fn ascii() -> Self {
        Self::of(["+", "+", "+", "+"], "-", "|")
    }
}

impl Default for BorderSet {
    fn default() -> Self {
        Self::rounded()
    }
}

/// A bordered box. Its lines are exactly the requested width.
#[derive(Debug, Clone, Default)]
pub struct Panel {
    /// Drawn in the top border.
    pub title: Option<Span>,
    /// The style of the border.
    pub border: Style,
    /// Blank columns between the border and the body on each side.
    pub padding: u16,
    /// The characters the border is drawn with.
    pub borders: BorderSet,
}

impl Panel {
    /// True when `max` cells leave room for the border and padding.
    pub fn framed(&self, max: usize) -> bool {
        max > 2 + 2 * usize::from(self.padding)
    }

    /// The body's width inside the border and padding at `max` cells.
    pub fn inner_width(&self, max: usize) -> usize {
        if self.framed(max) {
            max - 2 - 2 * usize::from(self.padding)
        } else {
            max
        }
    }

    /// Where body row 0, column 0 sits within the panel's lines.
    pub fn body_origin(&self, max: usize) -> (usize, usize) {
        if self.framed(max) {
            (1, 1 + usize::from(self.padding))
        } else {
            (0, 0)
        }
    }

    /// The panel's lines at `max` cells wide, with `body` laid out for the
    /// exact inner width. Narrower than the border itself, only the body shows.
    pub fn lines(&self, max: usize, body: impl FnOnce(usize) -> Lines) -> Lines {
        let inner = self.inner_width(max);
        let body = body(inner);
        self.frame(max, inner, body)
    }

    /// The panel around a body block: its hits and cursor move inside the
    /// border with it.
    pub fn block(&self, width: u16, body: impl FnOnce(u16) -> Block) -> Block {
        let max = usize::from(width);
        let inner = self.inner_width(max);
        let body = body(u16::try_from(inner).unwrap_or(u16::MAX));
        let (top, left) = self.body_origin(max);
        let (dx, dy) = (
            u16::try_from(left).unwrap_or(u16::MAX),
            u16::try_from(top).unwrap_or(u16::MAX),
        );
        let hits = body
            .hits
            .iter()
            .map(|hit| Hit {
                area: hit.area.offset(dx, dy),
                ..*hit
            })
            .collect();
        let focus = body.focus.map(|focus| focus.offset(dx, dy));
        let lines = self.frame(max, inner, body.lines);
        Block {
            width,
            lines,
            hits,
            focus,
        }
    }

    fn frame(&self, max: usize, inner: usize, body: Lines) -> Lines {
        if !self.framed(max) {
            return body.iter().map(|line| fit(line, max)).collect();
        }
        let padding = usize::from(self.padding);
        let glyphs = &self.borders;
        let border = |text: String| Span::styled(text, self.border.clone());
        let mut top = vec![border(glyphs.top_left.clone())];
        let mut used = width(&glyphs.top_left);
        if let Some(title) = &self.title {
            let title = fit(&Line::from(title.clone()), max.saturating_sub(used + 2));
            used += title.width();
            top.extend(title.spans);
        }
        let right = width(&glyphs.top_right);
        top.push(border(format!(
            "{}{}",
            glyphs
                .horizontal
                .repeat(max.saturating_sub(used + right) / width(&glyphs.horizontal).max(1)),
            glyphs.top_right
        )));
        let side = " ".repeat(padding);
        let mut lines = vec![fit(&Line::from(top), max)];
        for line in body {
            let mut spans = vec![border(glyphs.vertical.clone()), Span::raw(side.clone())];
            spans.extend(pad(&line, inner).spans);
            spans.push(Span::raw(side.clone()));
            spans.push(border(glyphs.vertical.clone()));
            lines.push(Line::from(spans));
        }
        let corners = width(&glyphs.bottom_left) + width(&glyphs.bottom_right);
        lines.push(Line::from(border(format!(
            "{}{}{}",
            glyphs.bottom_left,
            glyphs
                .horizontal
                .repeat(max.saturating_sub(corners) / width(&glyphs.horizontal).max(1)),
            glyphs.bottom_right
        ))));
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{Color, Modifier};

    /// Text with graphemes that join across code points: a combining mark,
    /// VS16, a ZWJ sequence with a skin tone, a flag, CJK, a newline, a
    /// control, and spaces to break at.
    const JOINING: &str =
        "ab \u{2708}\u{fe0f} cd e\u{301}f \u{1f469}\u{1f3fd}\u{200d}\u{1f4bb} 漢字 🇯🇵\ng\x1bh";

    /// `text` as spans, cut at each byte offset in `cuts`, cycling `styles`.
    fn spans_at(text: &str, cuts: &[usize], styles: &[Style]) -> Vec<Span> {
        let mut bounds = vec![0];
        bounds.extend_from_slice(cuts);
        bounds.push(text.len());
        bounds
            .windows(2)
            .enumerate()
            .map(|(index, pair)| {
                Span::styled(
                    text[pair[0]..pair[1]].to_owned(),
                    styles[index % styles.len()].clone(),
                )
            })
            .collect()
    }

    /// Each cell's symbol and width, in reading order.
    fn cells(buffer: &crate::render::Buffer) -> Vec<(String, u8)> {
        (0..buffer.height())
            .flat_map(|y| (0..buffer.width()).map(move |x| (x, y)))
            .map(|(x, y)| {
                let cell = buffer.cell(x, y).unwrap();
                (cell.symbol().to_owned(), cell.width())
            })
            .collect()
    }

    #[test]
    fn splitting_a_line_into_spans_changes_no_layout() {
        use crate::render::Buffer;
        let plain = Style::new();
        let styles = [Style::new().fg(Color::Red), Style::new().fg(Color::Blue)];
        let whole = vec![Span::styled(JOINING, plain.clone())];
        let one_row: String = JOINING.replace('\n', " ");
        let row_whole = Line::raw(one_row.clone());
        let boundaries: Vec<usize> = JOINING.char_indices().map(|(at, _)| at).skip(1).collect();
        let mut splits: Vec<Vec<usize>> = boundaries.iter().map(|&at| vec![at]).collect();
        splits.push(boundaries.clone());
        for cuts in &splits {
            let same = spans_at(JOINING, cuts, std::slice::from_ref(&plain));
            let mixed = spans_at(JOINING, cuts, &styles);
            for max in 1..=24 {
                // Equal styles lay out exactly as one span; other styles keep
                // the same text and widths.
                assert_eq!(wrap(&same, max), wrap(&whole, max), "{cuts:?} wrap {max}");
                let wrapped = wrap(&mixed, max);
                assert_eq!(
                    text(&wrapped),
                    text(&wrap(&whole, max)),
                    "{cuts:?} wrap {max}"
                );
                for line in &wrapped {
                    assert!(line.width() <= max, "{cuts:?} wrap {max}: {line}");
                }
            }
            let row_same = Line::from(spans_at(&one_row, cuts, std::slice::from_ref(&plain)));
            let row_mixed = Line::from(spans_at(&one_row, cuts, &styles));
            assert_eq!(row_same.width(), row_whole.width(), "{cuts:?}");
            assert_eq!(row_mixed.width(), row_whole.width(), "{cuts:?}");
            for max in 0..=44 {
                assert_eq!(
                    fit(&row_same, max),
                    fit(&row_whole, max),
                    "{cuts:?} fit {max}"
                );
                assert_eq!(
                    fit(&row_mixed, max).to_string(),
                    fit(&row_whole, max).to_string(),
                    "{cuts:?} fit {max}"
                );
                let width = u16::try_from(max).unwrap();
                let drawn = cells(&Buffer::from_lines(width, std::slice::from_ref(&row_whole)));
                for line in [&row_same, &row_mixed] {
                    let split = cells(&Buffer::from_lines(width, std::slice::from_ref(line)));
                    assert_eq!(split, drawn, "{cuts:?} drawn at {max}");
                }
            }
        }
    }

    #[test]
    fn joined_graphemes_wrap_and_fit_whole() {
        // Widths by hand: "ab" 2, "✈️" 2, "cd" 2, "éf" 2, "👩🏽‍💻" 2, "漢字" 4,
        // "🇯🇵" 2; then "g", the escaped control "\u{1b}" (6 cells), and "h".
        let spans = spans_at(JOINING, &[6, 14, 22, 26, 29, 45], &[Style::new()]);
        assert_eq!(
            text(&wrap(&spans, 5)),
            [
                "ab \u{2708}\u{fe0f}",
                "cd e\u{301}f",
                "\u{1f469}\u{1f3fd}\u{200d}\u{1f4bb}",
                "漢字",
                "🇯🇵",
                "g\\u{1",
                "b}h",
            ]
        );
        // A grapheme wider than the line is clipped, leaving its row empty.
        assert_eq!(text(&wrap(&[Span::raw("漢a")], 1)), ["", "a"]);
        let row = Line::from(spans_at(
            "ab \u{2708}\u{fe0f}\u{1f469}\u{1f3fd}\u{200d}\u{1f4bb}",
            &[6, 13, 17, 20],
            &[Style::new()],
        ));
        assert_eq!(row.width(), 7);
        assert_eq!(fit(&row, 4).to_string(), "ab ");
        assert_eq!(fit(&row, 5).to_string(), "ab \u{2708}\u{fe0f}");
        assert_eq!(fit(&row, 6).to_string(), "ab \u{2708}\u{fe0f}");
        assert_eq!(
            fit(&row, 7).to_string(),
            "ab \u{2708}\u{fe0f}\u{1f469}\u{1f3fd}\u{200d}\u{1f4bb}"
        );
    }

    fn text(lines: &[Line]) -> Vec<String> {
        lines.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn hard_wrap_preserves_whitespace_newlines_and_style() {
        let style = Style::new().add_modifier(Modifier::BOLD);
        let lines = hard_wrap("  abc \n\n z\n", 4, style.clone());
        assert_eq!(text(&lines), ["  ab", "c ", "", " z", ""]);
        assert!(lines.iter().all(|line| line.style == style));
        assert_eq!(text(&hard_wrap("", 4, style)), [""]);
    }

    #[test]
    fn hard_wrap_keeps_graphemes_whole_and_fits_tiny_widths() {
        for grapheme in ["👨‍👩", "👩🏽‍💻", "🇨🇦", "✈️", "e\u{301}", "界"]
        {
            let max = width(grapheme);
            let lines = hard_wrap(&grapheme.repeat(2), max, Style::new());
            assert_eq!(text(&lines), [grapheme, grapheme]);
        }
        for max in 0..=4 {
            let lines = hard_wrap("界a👨‍👩 z", max, Style::new());
            assert!(lines.iter().all(|line| line.width() <= max));
        }
        assert_eq!(text(&hard_wrap("界a", 1, Style::new())), ["", "a"]);
    }

    #[test]
    fn hard_wrap_escapes_controls_before_measuring() {
        let lines = hard_wrap("a\t\u{1b}b", 4, Style::new());
        assert!(lines.iter().all(|line| line.width() <= 4));
        assert_eq!(text(&lines).concat(), safe_text("a\t\u{1b}b"));
    }

    #[test]
    fn wrap_breaks_between_words_and_keeps_explicit_newlines() {
        let lines = wrap(&[Span::raw("the quick brown fox\njumps")], 10);
        assert_eq!(text(&lines), ["the quick", "brown fox", "jumps"]);
    }

    #[test]
    fn wrap_breaks_words_longer_than_a_line_and_counts_wide_characters() {
        assert_eq!(
            text(&wrap(&[Span::raw("abcdefghij")], 4)),
            ["abcd", "efgh", "ij"]
        );
        let lines = wrap(&[Span::raw("漢漢漢 x")], 4);
        assert_eq!(text(&lines), ["漢漢", "漢 x"]);
        assert!(lines.iter().all(|line| line.width() <= 4));
    }

    #[test]
    fn wrap_keeps_graphemes_whole() {
        // Each family emoji is one two-cell grapheme of five code points.
        let family = "👨\u{200d}👩\u{200d}👧";
        let lines = wrap(&[Span::raw(format!("{family}{family}{family}"))], 4);
        assert_eq!(
            text(&lines),
            [format!("{family}{family}"), family.to_owned()]
        );
    }

    #[test]
    fn wrap_keeps_styles_across_breaks() {
        let bold = Style::new().add_modifier(Modifier::BOLD);
        let lines = wrap(
            &[
                Span::styled("bold words", bold.clone()),
                Span::raw(" plain"),
            ],
            5,
        );
        assert_eq!(lines[0].spans[0].style, bold);
        assert_eq!(lines[2].spans[0].style, Style::default());
    }

    #[test]
    fn gutter_measures_its_lead_and_indents_continuation_lines() {
        let lines = gutter(Span::raw("❯ 1. "), Span::raw(""), 12, |inner| {
            wrap(&[Span::raw("one two three")], inner)
        });
        assert_eq!(text(&lines), ["❯ 1. one two", "     three"]);
    }

    #[test]
    fn panel_lines_are_exactly_the_requested_width_at_every_size() {
        for borders in [BorderSet::rounded(), BorderSet::ascii(), BorderSet::heavy()] {
            let panel = Panel {
                title: Some(Span::raw(" Title ")),
                padding: 1,
                borders,
                ..Default::default()
            };
            for max in 1..=60 {
                let lines = panel.lines(max, |inner| {
                    wrap(&[Span::raw("some body text here")], inner)
                });
                for line in &lines {
                    assert!(line.width() <= max, "{max}: {line}");
                    if max > 4 {
                        assert_eq!(line.width(), max, "{max}: {line}");
                    }
                }
            }
        }
    }

    #[test]
    fn controls_and_direction_changes_are_escaped_in_wrapped_and_fitted_text() {
        let wrapped = text(&wrap(&[Span::raw("a\x1b[31mb")], 40));
        assert_eq!(wrapped, ["a\\u{1b}[31mb"]);
        assert_eq!(fit(&Line::raw("\u{202e}x"), 40).to_string(), "\\u{202e}x");
    }

    #[test]
    fn fit_drops_a_wide_character_that_would_straddle_the_edge() {
        assert_eq!(fit(&Line::raw("a漢"), 2).to_string(), "a");
    }

    #[test]
    fn stacked_blocks_move_hits_and_the_cursor_down() {
        let mut first = Block::new(10);
        first.push("header");
        let mut second = Block::new(10);
        second.push_hit("one", HitId::new("option", 0));
        second.push_hit("two", HitId::new("option", 1));
        second.set_cursor(3, 1);
        let block = Block::stack(10, [first, second]);
        assert_eq!(block.height(), 3);
        assert_eq!(block.hit_at(5, 2), Some(HitId::new("option", 1)));
        assert_eq!(block.hit_at(5, 0), None);
        assert_eq!(block.cursor(), Some(Pos { x: 3, y: 2 }));
    }

    #[test]
    fn a_panel_moves_its_body_hits_inside_the_border() {
        let panel = Panel {
            padding: 1,
            ..Default::default()
        };
        let block = panel.block(20, |inner| {
            let mut body = Block::new(inner);
            body.push("a");
            body.push_hit("b", HitId::new("row", 7));
            body
        });
        assert_eq!(block.height(), 4);
        // Body row 1 is panel row 2; columns start after the border and padding.
        assert_eq!(block.hit_at(2, 2), Some(HitId::new("row", 7)));
        assert_eq!(block.hit_at(2, 1), None);
        assert!(block.lines().iter().all(|line| line.width() == 20));
    }

    #[test]
    fn rows_place_columns_side_by_side_and_offset_their_hits() {
        let mut left = Block::new(4);
        left.push("ab");
        left.push("cd");
        let mut right = Block::new(3);
        right.push_hit("x", HitId::new("cell", 1));
        right.set_cursor(1, 0);
        let row = Block::row([left, right], 1);
        assert_eq!(row.width(), 8);
        assert_eq!(text(row.lines()), ["ab   x  ", "cd      "]);
        assert_eq!(row.hit_at(5, 0), Some(HitId::new("cell", 1)));
        assert_eq!(row.hit_at(4, 0), None);
        assert_eq!(row.cursor(), Some(Pos { x: 6, y: 0 }));
    }

    #[test]
    fn an_overlay_replaces_the_covered_cells_and_its_hits_win() {
        let mut base = Block::from_lines(
            10,
            ["0123456789", "abcdefghij", "ABCDEFGHIJ"].map(Line::raw),
        );
        base.hit(Rect::new(0, 0, 10, 3), HitId::new("under", 0));
        let mut dialog = Block::new(4);
        dialog.push_hit("[ok]", HitId::new("button", 0));
        base.overlay(dialog, 3, 1);
        assert_eq!(
            text(base.lines()),
            ["0123456789", "abc[ok]hij", "ABCDEFGHIJ"]
        );
        assert_eq!(base.hit_at(4, 1), Some(HitId::new("button", 0)));
        assert_eq!(base.hit_at(0, 1), Some(HitId::new("under", 0)));
    }

    #[test]
    fn an_overlay_keeps_styles_on_both_sides() {
        let red = Style::new().fg(Color::Red);
        let mut base = Block::from_lines(6, [Line::styled("abcdef", red.clone())]);
        base.overlay(Block::from_lines(2, [Line::raw("XY")]), 2, 0);
        assert_eq!(base.lines()[0].to_string(), "abXYef");
        let colors: Vec<_> = base.lines()[0]
            .styled_graphemes(&Style::new())
            .map(|g| g.style.fg)
            .collect();
        assert_eq!(
            colors,
            [
                Some(Color::Red),
                Some(Color::Red),
                None,
                None,
                Some(Color::Red),
                Some(Color::Red)
            ]
        );
    }

    #[test]
    fn windows_keep_only_the_hits_and_cursor_inside() {
        let mut block = Block::new(5);
        for index in 0..5 {
            block.push_hit(format!("row {index}"), HitId::new("row", index));
        }
        block.set_cursor(0, 4);
        let window = block.clone().window(1, 2);
        assert_eq!(text(window.lines()), ["row 1", "row 2"]);
        assert_eq!(window.hit_at(0, 0), Some(HitId::new("row", 1)));
        assert_eq!(window.hits().len(), 2);
        assert_eq!(window.cursor(), None);
        let tail = block.tail(1);
        assert_eq!(tail.cursor(), Some(Pos { x: 0, y: 0 }));
    }

    #[test]
    fn indenting_moves_hits_and_cuts_the_right_edge() {
        let mut block = Block::new(5);
        block.push_hit("abcde", HitId::new("row", 0));
        let moved = block.indent(2);
        assert_eq!(moved.lines()[0].to_string(), "  abc");
        assert_eq!(moved.hit_at(1, 0), None);
        assert_eq!(moved.hit_at(2, 0), Some(HitId::new("row", 0)));
    }

    #[test]
    fn an_overlay_keeps_columns_when_a_wide_character_straddles_its_edge() {
        let mut base = Block::from_lines(8, [Line::raw("ab漢cdef")]);
        base.overlay(Block::from_lines(3, [Line::raw("XYZ")]), 0, 0);
        assert_eq!(base.lines()[0].to_string(), "XYZ cdef");
    }

    #[test]
    fn rows_and_overlays_keep_each_line_style() {
        let red = Style::new().fg(Color::Red);
        let row = Block::row([Block::from_lines(5, [Line::styled("hi", red.clone())])], 0);
        assert!(
            row.lines()[0]
                .styled_graphemes(&Style::new())
                .take(2)
                .all(|g| g.style.fg == Some(Color::Red))
        );
        let mut base = Block::from_lines(6, [Line::raw("abcdef")]);
        base.overlay(Block::from_lines(3, [Line::styled("ABC", red)]), 1, 0);
        let styles: Vec<_> = base.lines()[0]
            .styled_graphemes(&Style::new())
            .map(|g| g.style.fg)
            .collect();
        assert_eq!(styles[0], None);
        assert_eq!(styles[1..4], [Some(Color::Red); 3]);
        assert_eq!(styles[4], None);
    }

    #[test]
    fn a_window_keeps_the_visible_part_of_a_tall_hit() {
        let mut block = Block::from_lines(10, (0..5).map(|n| Line::raw(n.to_string())));
        block.hit(Rect::new(0, 0, 10, 3), HitId::new("tall", 0));
        let window = block.window(1, 2);
        assert_eq!(window.hit_at(0, 0), Some(HitId::new("tall", 0)));
        assert_eq!(window.hit_at(0, 1), Some(HitId::new("tall", 0)));
        assert_eq!(window.hits()[0].area, Rect::new(0, 0, 10, 2));
    }
}
