//! A vertical list of rows with one selection, group headers that the
//! selection skips, disabled rows, and a window that keeps the selection in
//! view. Used by the command palette, and by any list that needs the same
//! keys and hits.
//!
//! The rows may change while the list is open ([`List::set_rows`]). The
//! selection follows the row it is on, found again by its [`Item::key`].

use std::collections::HashMap;

use unicode_segmentation::UnicodeSegmentation;

use crate::input::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crate::layout::{Block, HitId, fit, pad, truncate};
use crate::text::{Line, Span, Style, width};
use crate::theme::Theme;
use crate::widgets::Handled;

/// The hit key every list row uses. Its index is the item's index among the
/// items (headers do not count), as [`List::select`] expects.
pub const ITEM_KEY: &str = "list-item";

/// One selectable row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Item {
    /// The text shown first, and matched by a filter.
    pub label: String,
    /// Dim text after the label, also matched by a filter.
    pub detail: Option<String>,
    /// A value shown at the right edge, such as the current theme's name.
    pub value: Option<String>,
    /// A disabled item is drawn muted and cannot be selected.
    pub disabled: bool,
    /// Draws `›` at the right edge: the item opens a submenu.
    pub submenu: bool,
    /// Tells this item from the others when the rows change, such as an id.
    /// It is never drawn or filtered on. Without one, the label is used.
    pub key: Option<String>,
}

impl Item {
    /// An enabled item with only a label.
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            ..Self::default()
        }
    }

    /// The item with dim text after its label.
    #[must_use]
    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// The item with a value at its right edge.
    #[must_use]
    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = Some(value.into());
        self
    }

    /// The item with a key that no other item has, so that
    /// [`List::set_rows`] knows it again after it is renamed.
    #[must_use]
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// What tells this item from the others.
    fn identity(&self) -> &str {
        self.key.as_deref().unwrap_or(&self.label)
    }
}

/// One row of a list: a group header that cannot be selected, or an item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// A heading, which cannot be selected.
    Header(String),
    /// An item, which can.
    Item(Item),
}

/// What a filter found in an item it shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Found {
    /// The item's index among all items, shown or not.
    pub index: usize,
    /// Which graphemes of the label and the detail matched, drawn in the
    /// theme's `matched` style.
    pub label: Vec<usize>,
    pub detail: Vec<usize>,
}

/// One shown row, for an app that draws its own columns
/// ([`List::render_with`] and
/// [`FilterList::render_with`](crate::widgets::filter_list::FilterList::render_with)).
#[derive(Debug)]
pub struct ShownRow<'a> {
    /// The item's index among all items, as given.
    pub index: usize,
    /// The item to draw.
    pub item: &'a Item,
    /// True when the pointer is on it.
    pub selected: bool,
    found: &'a Found,
}

impl ShownRow<'_> {
    /// The label, muted when the item is disabled and in the accent style
    /// when selected, with the characters a filter matched marked.
    pub fn label(&self, theme: &Theme) -> Vec<Span> {
        let base = if self.item.disabled {
            theme.muted.clone()
        } else if self.selected {
            theme.accent.clone()
        } else {
            Style::new()
        };
        highlight(&self.item.label, &self.found.label, &base, &theme.matched)
    }
}

/// Draws one row in the cells it has after the pointer.
pub(crate) type DrawRow<'a> = dyn FnMut(&ShownRow<'_>, u16) -> Line + 'a;

/// An item's identity, and how many items before it have the same one.
type Identity<'a> = (&'a str, usize);

/// Each item's identity and its row, in order.
fn identities(rows: &[Row]) -> Vec<(Identity<'_>, usize)> {
    let mut seen = HashMap::new();
    let items = rows.iter().enumerate().filter_map(|(row, entry)| {
        let Row::Item(item) = entry else {
            return None;
        };
        let count = seen.entry(item.identity()).or_insert(0);
        let nth = *count;
        *count += 1;
        Some(((item.identity(), nth), row))
    });
    items.collect()
}

/// Where the pointer was: the item it was on, and that item's row.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Place {
    identity: String,
    nth: usize,
    row: usize,
}

/// Rows with one selected item. Selection moves over enabled items only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct List {
    rows: Vec<Row>,
    /// Row index of the item the pointer is on; `None` when no item can be
    /// selected. The item is disabled only when [`List::set_rows`] made it so.
    selected: Option<usize>,
    /// Where the pointer was before [`List::set_rows`] left no row for it.
    lost: Option<Place>,
    /// First row shown, kept so the window moves only as far as needed.
    top: usize,
}

impl List {
    /// A list over `rows`, with the first enabled item selected.
    pub fn new(rows: Vec<Row>) -> Self {
        let mut list = Self {
            rows,
            selected: None,
            lost: None,
            top: 0,
        };
        list.selected = list.enabled_from(0);
        list
    }

    /// All rows, headers included.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Change the rows while the list is open. The selection stays on its
    /// item, and the window on the rows it shows. An item is found again by its
    /// [`Item::key`], or by its label without one; among items with the same
    /// key, by their order.
    ///
    /// When the selected item is gone, the nearest enabled one is selected: the
    /// one that took its place, or else the one above. When the selected item is
    /// now disabled, the pointer stays on it and [`List::selected`] is `None`
    /// until it is enabled or the pointer moves, so that Enter cannot act on a
    /// row nobody chose. After a time with no rows, such as during a reload, the
    /// selection goes back to its item.
    ///
    /// ```
    /// use termui::widgets::list::{Item, List, Row};
    ///
    /// let machine = |id: &str, name: &str| Row::Item(Item::new(name).key(id));
    /// let mut list = List::new(vec![machine("7", "api"), machine("9", "docs")]);
    /// list.select(1);
    /// list.set_rows(vec![machine("3", "web"), machine("7", "api"), machine("9", "guides")]);
    /// assert_eq!(list.selected(), Some(2));
    /// ```
    pub fn set_rows(&mut self, rows: Vec<Row>) {
        let was = self.place().or(self.lost.take());
        let old = std::mem::replace(&mut self.rows, rows);
        let Some(was) = was else {
            self.selected = self.enabled_from(0);
            return;
        };
        let now: HashMap<Identity<'_>, usize> = identities(&self.rows).into_iter().collect();
        let same = (0..=was.nth)
            .rev()
            .find_map(|nth| now.get(&(was.identity.as_str(), nth)).copied());
        let place = same.unwrap_or_else(|| place_of_gone(was.row, &identities(&old), &now));
        self.selected = same.or_else(|| self.enabled_near(place));

        let row = self.selected.unwrap_or(place);
        // At the top, rows added there should show. Anywhere else, the pointer
        // keeps its place in the window.
        if self.top > 0 {
            self.top = row.saturating_sub(was.row.saturating_sub(self.top));
        }
        if self.selected.is_none() {
            self.lost = Some(Place { row, ..was });
        }
    }

    /// Where the pointer is, for finding its item among other rows.
    fn place(&self) -> Option<Place> {
        let selected = self.selected?;
        let items = identities(&self.rows);
        let ((identity, nth), row) = *items.iter().find(|(_, row)| *row == selected)?;
        Some(Place {
            identity: identity.to_owned(),
            nth,
            row,
        })
    }

    /// The selected item's index among the items (headers do not count), or
    /// `None` when nothing can be chosen.
    pub fn selected(&self) -> Option<usize> {
        let row = self.selected.filter(|&row| self.is_enabled(row))?;
        Some(self.item_count_before(row))
    }

    /// The index of the item the pointer is on, which may be disabled.
    pub(crate) fn pointer(&self) -> Option<usize> {
        self.selected.map(|row| self.item_count_before(row))
    }

    /// Put the pointer on item `item`, which may be disabled.
    pub(crate) fn point_at(&mut self, item: usize) {
        self.selected = self.row_of(item).or(self.selected);
    }

    /// Select the enabled item with index `item`. Returns false when there is
    /// no such enabled item; the selection is then unchanged.
    pub fn select(&mut self, item: usize) -> bool {
        let found = self.row_of(item).filter(|&row| self.is_enabled(row));
        self.selected = found.or(self.selected);
        found.is_some()
    }

    /// The row of the item with index `item`.
    fn row_of(&self, item: usize) -> Option<usize> {
        let rows = self.rows.iter().enumerate();
        let mut items = rows.filter(|(_, entry)| matches!(entry, Row::Item(_)));
        items.nth(item).map(|(row, _)| row)
    }

    /// Move the selection for a key. `height` is the number of rows the list
    /// is drawn in; PageUp and PageDown move by it. Enter returns the selected
    /// item's index to choose it. Up and Down stop at the ends rather than
    /// wrapping.
    pub fn handle(&mut self, key: KeyEvent, height: usize) -> Handled<usize> {
        if key.kind == KeyEventKind::Release {
            return Handled::Ignored;
        }
        let page = height.max(1);
        let last = self.rows.len().checked_sub(1);
        let moved = if key.is(KeyCode::Enter, KeyModifiers::NONE) {
            return match self.selected() {
                Some(item) => Handled::Action(item),
                None => Handled::Ignored,
            };
        } else if key.is(KeyCode::Up, KeyModifiers::NONE) {
            self.step_up(1)
        } else if key.is(KeyCode::Down, KeyModifiers::NONE) {
            self.step_down(1)
        } else if key.is(KeyCode::PageUp, KeyModifiers::NONE) {
            self.step_up(page)
        } else if key.is(KeyCode::PageDown, KeyModifiers::NONE) {
            self.step_down(page)
        } else if key.is(KeyCode::Home, KeyModifiers::NONE) {
            self.enabled_from(0)
        } else if key.is(KeyCode::End, KeyModifiers::NONE) {
            last.and_then(|last| self.enabled_upto(last))
        } else {
            return Handled::Ignored;
        };
        if moved.is_some() {
            // Move from the window as it is drawn, wherever `select` left it.
            self.top = self.window_start(height);
            self.selected = moved;
            self.top = self.window_start(height);
        }
        Handled::Consumed
    }

    /// Select the item a click landed on. Returns true when an enabled item
    /// was selected; clicks on headers, disabled items, or elsewhere return
    /// false.
    pub fn select_at(&mut self, hit: Option<HitId>) -> bool {
        match hit {
            Some(hit) if hit.key == ITEM_KEY => self.select(hit.index as usize),
            _ => false,
        }
    }

    /// The rows in a window of at most `max_height` rows, with the selected
    /// row marked by the theme's pointer. Each item is a hit region keyed by
    /// [`ITEM_KEY`].
    pub fn render(&self, theme: &Theme, width: u16, max_height: u16) -> Block {
        self.render_with(theme, width, max_height, |row, cells| {
            item_line(theme, row, cells)
        })
    }

    /// [`List::render`] with each row drawn by the app, for a list with its
    /// own columns. `draw` gets the row and the cells it has after the
    /// pointer; a longer line is cut. The list draws the headers, the pointer,
    /// and the fill behind the selected row, and each item is a hit region.
    ///
    /// ```
    /// use termui::layout::columns;
    /// use termui::theme::Theme;
    /// use termui::widgets::list::{Item, List, Row};
    ///
    /// let states = ["running", "stopped"];
    /// let list = List::new(vec![Row::Item(Item::new("api")), Row::Item(Item::new("docs"))]);
    /// let theme = Theme::default();
    /// let block = list.render_with(&theme, 40, 10, |row, _| {
    ///     columns([(row.label(&theme).into(), 6), (states[row.index].into(), 7)])
    /// });
    /// assert_eq!(block.lines()[0].to_string().trim_end(), "❯ api     running");
    /// ```
    pub fn render_with(
        &self,
        theme: &Theme,
        width: u16,
        max_height: u16,
        mut draw: impl FnMut(&ShownRow<'_>, u16) -> Line,
    ) -> Block {
        self.render_found(theme, width, max_height, &[], &mut draw)
    }

    /// [`List::render_with`] for rows a filter chose. `found` has one entry
    /// per item, in order, or none when there is no filter.
    pub(crate) fn render_found(
        &self,
        theme: &Theme,
        width: u16,
        max_height: u16,
        found: &[Found],
        draw: &mut DrawRow<'_>,
    ) -> Block {
        let cells = usize::from(width);
        let mut block = Block::new(width);
        let height = usize::from(max_height);
        let start = self.window_start(height);
        let end = self.rows.len().min(start + height);
        let mut index = self.item_count_before(start);
        for (row, entry) in self.rows.iter().enumerate().take(end).skip(start) {
            match entry {
                Row::Header(text) => {
                    let line = Line::from(Span::styled(text.clone(), theme.muted.clone()));
                    block.push(truncate(&line, cells));
                }
                Row::Item(item) => {
                    let unfiltered = Found {
                        index,
                        ..Found::default()
                    };
                    let found = found.get(index).unwrap_or(&unfiltered);
                    let shown = ShownRow {
                        index: found.index,
                        item,
                        selected: self.selected == Some(row),
                        found,
                    };
                    let line = row_line(theme, &shown, cells, draw);
                    block.push_hit(line, HitId::new(ITEM_KEY, index_u32(index)));
                    index += 1;
                }
            }
        }
        block
    }

    /// The first row shown for a window of `height` rows: the last top,
    /// moved only as far as needed to keep the selection inside.
    fn window_start(&self, height: usize) -> usize {
        let len = self.rows.len();
        if height == 0 || len <= height {
            return 0;
        }
        let last_start = len - height;
        let mut top = self.top.min(last_start);
        if let Some(row) = self.selected {
            if row < top {
                top = row;
            }
            if row >= top + height {
                top = row + 1 - height;
            }
        }
        top.min(last_start)
    }

    fn is_enabled(&self, row: usize) -> bool {
        matches!(self.rows.get(row), Some(Row::Item(item)) if !item.disabled)
    }

    /// The first enabled item at or after `row`.
    fn enabled_from(&self, row: usize) -> Option<usize> {
        (row..self.rows.len()).find(|&index| self.is_enabled(index))
    }

    /// The last enabled item at or before `row`.
    fn enabled_upto(&self, row: usize) -> Option<usize> {
        (0..=row.min(self.rows.len().saturating_sub(1)))
            .rev()
            .find(|&index| self.is_enabled(index))
    }

    /// The enabled item nearest to `row`: the one below when two are as near.
    fn enabled_near(&self, row: usize) -> Option<usize> {
        let (above, below) = (self.enabled_upto(row), self.enabled_from(row));
        match (above, below) {
            (Some(above), Some(below)) if row - above < below - row => Some(above),
            _ => below.or(above),
        }
    }

    fn step_up(&self, by: usize) -> Option<usize> {
        let current = self.selected?;
        let target = current.saturating_sub(by);
        self.enabled_upto(target)
            .or_else(|| self.enabled_from(target))
            .or(self.selected)
    }

    fn step_down(&self, by: usize) -> Option<usize> {
        let current = self.selected?;
        let target = (current + by).min(self.rows.len().saturating_sub(1));
        self.enabled_from(target)
            .or_else(|| self.enabled_upto(target))
            .or(self.selected)
    }

    /// How many items come before `row`.
    fn item_count_before(&self, row: usize) -> usize {
        self.rows
            .iter()
            .take(row)
            .filter(|entry| matches!(entry, Row::Item(_)))
            .count()
    }
}

/// The row to be nearest to when the item that was at `was` is gone: just under
/// the closest item above it that is still there. Without one, its old row, but
/// no lower than the closest item below it.
fn place_of_gone(
    was: usize,
    old: &[(Identity<'_>, usize)],
    now: &HashMap<Identity<'_>, usize>,
) -> usize {
    let (above, below) = old.split_at(old.partition_point(|(_, row)| *row < was));
    let mut above = above.iter().rev();
    let mut below = below.iter();
    if let Some(row) = above.find_map(|(identity, _)| now.get(identity)) {
        return row + 1;
    }
    let below = below.find_map(|(identity, _)| now.get(identity));
    below.map_or(was, |&row| row.min(was))
}

fn index_u32(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(u32::MAX)
}

/// The cells before each row, which hold the pointer on the selected one.
pub(crate) fn pointer_cells(theme: &Theme) -> usize {
    width(&theme.glyphs.pointer) + 1
}

/// One row across `cells`: the pointer's column, what `draw` puts after it,
/// and the fill behind the selected row.
fn row_line(theme: &Theme, row: &ShownRow<'_>, cells: usize, draw: &mut DrawRow<'_>) -> Line {
    let pointer = if row.selected {
        Span::styled(format!("{} ", theme.glyphs.pointer), theme.accent.clone())
    } else {
        Span::raw(" ".repeat(pointer_cells(theme)))
    };
    let room = cells.saturating_sub(pointer.width());
    let body = truncate(&draw(row, u16::try_from(room).unwrap_or(u16::MAX)), room);
    let mut spans = vec![pointer];
    // Keep the line's own style, which a span may leave unset.
    spans.extend(body.spans.into_iter().map(|span| Span {
        style: span.style.patch(&body.style),
        ..span
    }));
    let line = fit(&Line::from(spans), cells);
    if row.selected {
        filled(line, &theme.selected, cells)
    } else {
        line
    }
}

/// `line` with `fill` behind it across `cells`. A theme without a fill leaves
/// the line as it is.
fn filled(line: Line, fill: &Style, cells: usize) -> Line {
    if *fill == Style::new() {
        return line;
    }
    let mut line = pad(&line, cells);
    for span in &mut line.spans {
        span.style = span.style.clone().patch(fill);
    }
    line
}

/// An item in the `cells` after the pointer: its label and detail, and its
/// value and submenu mark at the right edge.
pub(crate) fn item_line(theme: &Theme, row: &ShownRow<'_>, cells: u16) -> Line {
    let (item, cells) = (row.item, usize::from(cells));
    let mut left = row.label(theme);
    if let Some(detail) = &item.detail {
        left.push(Span::styled("  ", theme.muted.clone()));
        left.extend(highlight(
            detail,
            &row.found.detail,
            &theme.muted,
            &theme.matched,
        ));
    }
    let mut right = Vec::new();
    if let Some(value) = &item.value {
        right.push(value.clone());
    }
    if item.submenu {
        right.push("›".to_owned());
    }
    let right = fit(
        &Line::from(Span::styled(right.join("  "), theme.muted.clone())),
        cells,
    );
    let right_cells = right.width();
    let gap = if right_cells > 0 { 2 } else { 0 };
    let left = truncate(&Line::from(left), cells.saturating_sub(right_cells + gap));
    let fill = cells.saturating_sub(left.width() + right_cells);
    let mut spans = left.spans;
    spans.push(Span::raw(" ".repeat(fill)));
    spans.extend(right.spans);
    Line::from(spans)
}

/// `text` as spans, with the graphemes at `marks` drawn in `matched` over
/// `base`.
fn highlight(text: &str, marks: &[usize], base: &Style, matched: &Style) -> Vec<Span> {
    if marks.is_empty() {
        return vec![Span::styled(text.to_owned(), base.clone())];
    }
    text.graphemes(true)
        .enumerate()
        .map(|(index, grapheme)| {
            let style = if marks.contains(&index) {
                base.clone().patch(matched)
            } else {
                base.clone()
            };
            Span::styled(grapheme.to_owned(), style)
        })
        .collect()
}

/// Representative states for the widget gallery and the fit test: a list
/// scrolled to its selection, a grouped list with values, a submenu mark,
/// and a disabled row, and rows an app draws.
#[cfg(any(test, feature = "samples"))]
pub(crate) fn samples(theme: &Theme) -> Vec<super::Sample> {
    use crate::layout::columns;

    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    let mut scrolled = List::new(
        (0..12)
            .map(|index| Row::Item(Item::new(format!("row {index}"))))
            .collect(),
    );
    for _ in 0..9 {
        scrolled.handle(key(KeyCode::Down), 4);
    }
    let grouped = List::new(sample_rows());
    let states = [("api", "running"), ("docs", "stopped"), ("web", "running")];
    let mut own = List::new(states.map(|(name, _)| Row::Item(Item::new(name))).to_vec());
    own.select(1);
    let (scrolled_theme, grouped_theme) = (theme.clone(), theme.clone());
    let own_theme = theme.clone();
    vec![
        (
            "list: scrolled to the selection",
            Box::new(move |width| scrolled.render(&scrolled_theme, width, 4)),
        ),
        (
            "list: groups, value, submenu, disabled row",
            Box::new(move |width| grouped.render(&grouped_theme, width, 10)),
        ),
        (
            "list: columns an app draws",
            Box::new(move |width| {
                own.render_with(&own_theme, width, 4, |row, _| {
                    let state = match states[row.index].1 {
                        "running" => Span::styled("running", own_theme.success.clone()),
                        state => Span::styled(state, own_theme.muted.clone()),
                    };
                    columns([(row.label(&own_theme).into(), 8), (state.into(), 7)])
                })
            }),
        ),
    ]
}

#[cfg(any(test, feature = "samples"))]
fn sample_rows() -> Vec<Row> {
    let mut disabled = Item::new("Compact");
    disabled.disabled = true;
    vec![
        Row::Header("Session".into()),
        Row::Item(Item::new("New")),
        Row::Item(disabled),
        Row::Header("Settings".into()),
        Row::Item(Item {
            label: "Theme".into(),
            value: Some("graphite".into()),
            submenu: true,
            ..Item::default()
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{assert_fits, to_text};

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn numbered(count: usize) -> List {
        List::new(
            (0..count)
                .map(|index| Row::Item(Item::new(format!("row {index}"))))
                .collect(),
        )
    }

    #[test]
    fn the_first_enabled_item_is_selected_and_selection_skips_headers_and_disabled_items() {
        let mut list = List::new(sample_rows());
        assert_eq!(list.selected(), Some(0));
        assert_eq!(list.handle(key(KeyCode::Down), 10), Handled::Consumed);
        assert_eq!(
            list.selected(),
            Some(2),
            "Compact is disabled; Theme is item 2"
        );
        list.handle(key(KeyCode::Up), 10);
        assert_eq!(list.selected(), Some(0), "Up skips the disabled row too");
    }

    #[test]
    fn up_and_down_stop_at_the_ends_instead_of_wrapping() {
        let mut list = numbered(3);
        list.handle(key(KeyCode::Up), 10);
        assert_eq!(list.selected(), Some(0));
        for _ in 0..5 {
            list.handle(key(KeyCode::Down), 10);
        }
        assert_eq!(list.selected(), Some(2));
    }

    #[test]
    fn home_end_and_the_page_keys_move_by_the_given_height() {
        let mut list = numbered(10);
        list.handle(key(KeyCode::PageDown), 4);
        assert_eq!(list.selected(), Some(4));
        list.handle(key(KeyCode::PageUp), 3);
        assert_eq!(list.selected(), Some(1));
        list.handle(key(KeyCode::End), 4);
        assert_eq!(list.selected(), Some(9));
        list.handle(key(KeyCode::Home), 4);
        assert_eq!(list.selected(), Some(0));
    }

    #[test]
    fn the_window_scrolls_to_keep_the_selection_in_view() {
        let mut list = numbered(10);
        for _ in 0..7 {
            list.handle(key(KeyCode::Down), 3);
        }
        let theme = Theme::default();
        let text = to_text(&list.render(&theme, 20, 3).into_lines(), 20);
        assert_eq!(text.lines().count(), 3, "{text}");
        assert!(text.contains("❯ row 7"), "{text}");
        assert!(!text.contains("row 3"), "{text}");
        list.handle(key(KeyCode::Up), 3);
        let text = to_text(&list.render(&theme, 20, 3).into_lines(), 20);
        assert!(text.contains("❯ row 6"), "{text}");
    }

    #[test]
    fn a_click_selects_an_enabled_item_by_its_hit_and_ignores_the_rest() {
        let mut list = List::new(sample_rows());
        let block = list.render(&Theme::default(), 30, 10);
        let row_of = |label: &str| {
            block
                .lines()
                .iter()
                .position(|line| line.to_string().contains(label))
                .unwrap()
        };
        let hit_on = |label: &str| block.hit_at(0, u16::try_from(row_of(label)).unwrap());
        assert_eq!(hit_on("Session"), None, "headers are not hits");
        assert!(list.select_at(hit_on("Theme")));
        assert_eq!(list.selected(), Some(2));
        assert!(
            !list.select_at(hit_on("Compact")),
            "disabled items are not selected"
        );
        assert!(!list.select_at(None));
        assert_eq!(list.selected(), Some(2));
    }

    #[test]
    fn enter_chooses_the_selected_item_by_its_index_among_items() {
        let mut list = List::new(sample_rows());
        list.handle(key(KeyCode::End), 10);
        assert_eq!(list.handle(key(KeyCode::Enter), 10), Handled::Action(2));
    }

    #[test]
    fn the_pointer_marks_the_selected_row_and_the_value_and_submenu_sit_at_the_right() {
        let mut list = List::new(sample_rows());
        assert!(list.select(2));
        let text = to_text(&list.render(&Theme::default(), 30, 10).into_lines(), 30);
        let theme_row = text.lines().find(|line| line.contains("Theme")).unwrap();
        assert!(theme_row.starts_with("❯ Theme"), "{text}");
        assert!(theme_row.trim_end().ends_with("graphite  ›"), "{text}");
        assert_eq!(text.matches('❯').count(), 1, "{text}");
    }

    #[test]
    fn a_list_with_nothing_selectable_selects_nothing_and_ignores_enter() {
        let mut only_headers = List::new(vec![Row::Header("Empty".into())]);
        assert_eq!(only_headers.selected(), None);
        assert_eq!(
            only_headers.handle(key(KeyCode::Enter), 5),
            Handled::Ignored
        );
        assert_eq!(
            only_headers.handle(key(KeyCode::Down), 5),
            Handled::Consumed
        );
        assert_eq!(only_headers.selected(), None);
    }

    #[test]
    fn keys_the_list_does_not_use_are_ignored() {
        let mut list = numbered(2);
        assert_eq!(list.handle(key(KeyCode::Left), 5), Handled::Ignored);
        let mut release = key(KeyCode::Down);
        release.kind = KeyEventKind::Release;
        assert_eq!(list.handle(release, 5), Handled::Ignored);
        assert_eq!(list.selected(), Some(0));
    }

    #[test]
    fn samples_fit_every_width() {
        for (name, render) in samples(&Theme::default()) {
            assert_fits(name, 1..=140, |width| render(width).into_lines());
        }
    }
}
