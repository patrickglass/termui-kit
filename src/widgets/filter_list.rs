//! A [`List`] with a filter box above it. Typing narrows the rows to the ones
//! whose label or detail contains the query letters in order, so `thm` finds
//! `Theme`. Group headers with no matching item hide. Esc, or Backspace on an
//! empty query, goes back.

use unicode_segmentation::UnicodeSegmentation;

use crate::input::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crate::layout::{Block, HitId};
use crate::text::{Line, Span, width};
use crate::theme::Theme;
use crate::widgets::Handled;
use crate::widgets::list::{DrawRow, Found, Item, List, Row, item_line};

pub use crate::widgets::list::ShownRow;

/// What a filter list reports: an item was chosen, or the user backed out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterAction {
    /// Enter on an enabled item. The index counts all items in the list as
    /// they were given, not just the ones the filter shows.
    Chosen(usize),
    /// Esc, or Backspace on an empty query.
    Back,
}

/// Rows filtered by a query, with one selection that survives filtering.
#[derive(Debug, Clone)]
pub struct FilterList {
    /// Every row as it was given.
    rows: Vec<Row>,
    query: String,
    /// The rows the filter shows, and the selection.
    list: List,
    /// For each item the list shows, where it is among all items and what the
    /// query matched.
    found: Vec<Found>,
}

impl FilterList {
    /// A filter list over `rows`, showing everything with an empty query.
    pub fn new(rows: Vec<Row>) -> Self {
        List::new(rows).into()
    }

    /// Every row, headers and hidden rows included.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Change the rows while the list is open. The query stays, and so does the
    /// selection when its item still matches. Items are found again, and the
    /// nearest one is selected, as [`List::set_rows`] says.
    pub fn set_rows(&mut self, rows: Vec<Row>) {
        self.rows = rows;
        self.show_matches();
    }

    /// The query as typed.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Replace the query and refilter. The selection stays on its item when
    /// that item still shows.
    pub fn set_query(&mut self, query: &str) {
        self.query = query.to_owned();
        self.refilter();
    }

    /// The selected item's index among all items, as given.
    pub fn selected(&self) -> Option<usize> {
        let found = self.found.get(self.list.selected()?)?;
        Some(found.index)
    }

    /// Select the item with index `item` among all items, as given. Returns
    /// false when it is hidden, disabled, or not there; the selection is then
    /// unchanged.
    pub fn select(&mut self, item: usize) -> bool {
        self.position(item)
            .is_some_and(|position| self.list.select(position))
    }

    /// Handle a key. `height` is the number of rows the whole filter box and
    /// list are drawn in; the list pages by it. Esc goes back, and Backspace
    /// on an empty query goes back. Other printable keys edit the query.
    pub fn handle(&mut self, key: KeyEvent, height: usize) -> Handled<FilterAction> {
        if key.kind == KeyEventKind::Release {
            return Handled::Ignored;
        }
        if key.is(KeyCode::Esc, KeyModifiers::NONE) {
            return Handled::Action(FilterAction::Back);
        }
        if key.is(KeyCode::Backspace, KeyModifiers::NONE) {
            if self.query.is_empty() {
                return Handled::Action(FilterAction::Back);
            }
            if let Some((start, _)) = self.query.grapheme_indices(true).next_back() {
                self.query.truncate(start);
            }
            self.refilter();
            return Handled::Consumed;
        }
        if key.is(KeyCode::Enter, KeyModifiers::NONE) {
            return match self.selected() {
                Some(index) => Handled::Action(FilterAction::Chosen(index)),
                None => Handled::Consumed,
            };
        }
        if let KeyCode::Char(ch) = key.code {
            let typing = key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT;
            if typing {
                self.query.push(ch);
                self.refilter();
                return Handled::Consumed;
            }
            return Handled::Ignored;
        }
        match self.list.handle(key, height.saturating_sub(1)) {
            Handled::Ignored => Handled::Ignored,
            _ => Handled::Consumed,
        }
    }

    /// Select the clicked item. Returns true when an enabled item was selected.
    pub fn select_at(&mut self, hit: Option<HitId>) -> bool {
        self.list.select_at(hit)
    }

    /// The filter line, then the matching rows in at most `max_height` rows
    /// in all. The cursor sits at the end of the query. Item hits are keyed
    /// by [`crate::widgets::list::ITEM_KEY`] with the index among the shown
    /// items.
    pub fn render(&self, theme: &Theme, width: u16, max_height: u16) -> Block {
        self.render_with(theme, width, max_height, |row, cells| {
            item_line(theme, row, cells)
        })
    }

    /// [`FilterList::render`] with each row drawn by the app, for a list with
    /// its own columns. `draw` gets the row and the cells it has after the
    /// pointer; a longer line is cut. The list draws the pointer and the fill
    /// behind the selected row, as [`List::render_with`] does.
    pub fn render_with(
        &self,
        theme: &Theme,
        width: u16,
        max_height: u16,
        mut draw: impl FnMut(&ShownRow<'_>, u16) -> Line,
    ) -> Block {
        let draw: &mut DrawRow<'_> = &mut draw;
        let mut block = Block::new(width);
        let height = usize::from(max_height);
        if height == 0 {
            return block;
        }
        let prompt = Span::styled("Filter: ", theme.muted.clone());
        let prompt_cells = width_of(&prompt);
        if self.query.is_empty() {
            block.push(Line::from(vec![
                prompt,
                Span::styled("type to filter", theme.muted.clone()),
            ]));
            block.set_cursor(u16_of(prompt_cells), 0);
        } else {
            let query_cells = crate::text::width(&self.query);
            block.push(Line::from(vec![prompt, Span::raw(self.query.clone())]));
            block.set_cursor(u16_of(prompt_cells + query_cells), 0);
        }
        let rest = height - 1;
        if self.list.rows().is_empty() {
            if rest > 0 {
                block.push(Line::from(Span::styled("No matches", theme.muted.clone())));
            }
        } else {
            block.append(
                self.list
                    .render_found(theme, width, u16_of(rest), &self.found, draw),
            );
        }
        block
    }

    /// Show what a new query matches. The selection stays on its item when it
    /// still shows, and otherwise moves to the first enabled item.
    fn refilter(&mut self) {
        let pointer = self.list.pointer().and_then(|item| self.found.get(item));
        let pointer = pointer.map(|found| found.index);
        self.list = List::new(Vec::new());
        self.show_matches();
        if let Some(position) = pointer.and_then(|index| self.position(index)) {
            self.list.point_at(position);
        }
    }

    /// Give the list the rows that match the query.
    fn show_matches(&mut self) {
        let (shown, found) = matches(&self.rows, &self.query);
        self.list.set_rows(shown);
        self.found = found;
    }

    /// Where the list shows the item with index `item` among all items.
    fn position(&self, item: usize) -> Option<usize> {
        self.found.iter().position(|found| found.index == item)
    }
}

/// A filter over a list that is already open: the same rows, selection, and
/// place in the window, and an empty query. To go back, keep the list and
/// [`select`](List::select) the row that was chosen in it.
impl From<List> for FilterList {
    fn from(list: List) -> Self {
        let mut filter = Self {
            rows: list.rows().to_vec(),
            query: String::new(),
            list,
            found: Vec::new(),
        };
        filter.show_matches();
        filter
    }
}

/// The rows that `query` matches, with the headers of their groups, and what it
/// matched in each item of them.
fn matches(rows: &[Row], query: &str) -> (Vec<Row>, Vec<Found>) {
    let mut shown = Vec::new();
    let mut found = Vec::new();
    let mut header = None;
    let mut index = 0;
    for row in rows {
        match row {
            Row::Header(_) => header = Some(row),
            Row::Item(item) => {
                if let Some(matched) = matched(query, item, index) {
                    // A header shows only over an item that does.
                    shown.extend(header.take().cloned());
                    shown.push(row.clone());
                    found.push(matched);
                }
                index += 1;
            }
        }
    }
    (shown, found)
}

/// What `query` matched in `item`, which is number `index`: in its label, or
/// else in its detail. `None` when neither contains the query.
fn matched(query: &str, item: &Item, index: usize) -> Option<Found> {
    let mut found = Found {
        index,
        ..Found::default()
    };
    if let Some(label) = match_indices(query, &item.label) {
        found.label = label;
    } else {
        found.detail = match_indices(query, item.detail.as_deref()?)?;
    }
    Some(found)
}

/// Match `query` against `text` as an in-order subsequence, ignoring case.
/// Returns the grapheme indices in `text` that matched, or `None` when the
/// query letters do not appear in order. Graphemes compare as written, so a
/// precomposed accent does not match its decomposed form. Each query grapheme takes the next
/// matching grapheme of `text`, so the first match wins. An empty query
/// matches with no indices.
///
/// ```
/// use termui::widgets::filter_list::match_indices;
/// assert_eq!(match_indices("thm", "Theme"), Some(vec![0, 1, 3]));
/// assert_eq!(match_indices("mt", "Theme"), None);
/// ```
pub fn match_indices(query: &str, text: &str) -> Option<Vec<usize>> {
    let wanted: Vec<String> = query.graphemes(true).map(str::to_lowercase).collect();
    let haystack: Vec<String> = text.graphemes(true).map(str::to_lowercase).collect();
    let mut found = Vec::with_capacity(wanted.len());
    let mut from = 0;
    for want in &wanted {
        let at = (from..haystack.len()).find(|&index| haystack[index] == *want)?;
        found.push(at);
        from = at + 1;
    }
    Some(found)
}

fn width_of(span: &Span) -> usize {
    width(&span.content)
}

fn u16_of(cells: usize) -> u16 {
    u16::try_from(cells).unwrap_or(u16::MAX)
}

/// Representative states for the widget gallery and the fit test: a query
/// that narrows a grouped list, and an empty query in a short window.
#[cfg(any(test, feature = "samples"))]
pub(crate) fn samples(theme: &Theme) -> Vec<super::Sample> {
    let mut narrowed = FilterList::new(sample_rows());
    narrowed.set_query("thm");
    let plain = FilterList::new(sample_rows());
    let (narrowed_theme, plain_theme) = (theme.clone(), theme.clone());
    vec![
        (
            "filter list: query thm",
            Box::new(move |width| narrowed.render(&narrowed_theme, width, 6)),
        ),
        (
            "filter list: empty query, short window",
            Box::new(move |width| plain.render(&plain_theme, width, 4)),
        ),
    ]
}

#[cfg(any(test, feature = "samples"))]
fn sample_rows() -> Vec<Row> {
    let mut theme_item = Item::new("Theme");
    theme_item.detail = Some("Colors".into());
    theme_item.submenu = true;
    vec![
        Row::Header("Session".into()),
        Row::Item(Item::new("New")),
        Row::Item(Item::new("Clear")),
        Row::Header("Settings".into()),
        Row::Item(theme_item),
        Row::Item(Item::new("Thinking")),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{assert_fits, to_text};
    use crate::text::Modifier;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn type_text(list: &mut FilterList, text: &str) {
        for ch in text.chars() {
            list.handle(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE), 10);
        }
    }

    #[test]
    fn letters_match_in_order_anywhere_in_the_name() {
        assert_eq!(match_indices("thm", "Theme"), Some(vec![0, 1, 3]));
        assert_eq!(match_indices("THM", "theme"), Some(vec![0, 1, 3]));
        assert_eq!(match_indices("mt", "Theme"), None, "order matters");
        assert_eq!(
            match_indices("themes", "Theme"),
            None,
            "longer than the text"
        );
        assert_eq!(match_indices("", "Theme"), Some(vec![]));
    }

    #[test]
    fn matching_counts_graphemes_not_bytes_or_chars() {
        // Two-codepoint emoji with a skin tone is one grapheme.
        assert_eq!(match_indices("ok", "👍🏽 ok"), Some(vec![2, 3]));
        assert_eq!(match_indices("été", "ÉTÉ"), Some(vec![0, 1, 2]));
        // A letter followed by a combining accent is one grapheme; the bare
        // letter does not match it.
        assert_eq!(
            match_indices("cafe\u{301}", "Cafe\u{301}"),
            Some(vec![0, 1, 2, 3])
        );
        // Forms are compared as written: precomposed and decomposed do not match.
        assert_eq!(match_indices("café", "Cafe\u{301}"), None);
        assert_eq!(match_indices("cafe", "Cafe\u{301}"), None);
        assert_eq!(match_indices("e", "e\u{301}"), None);
    }

    #[test]
    fn typing_narrows_rows_keeps_their_order_and_drops_empty_groups() {
        let mut list = FilterList::new(sample_rows());
        type_text(&mut list, "th");
        let text = to_text(&list.render(&Theme::default(), 30, 10).into_lines(), 30);
        assert!(text.contains("Settings"), "{text}");
        assert!(text.contains("Theme"), "{text}");
        assert!(text.contains("Thinking"), "{text}");
        assert!(
            !text.contains("Session"),
            "the Session group has no match: {text}"
        );
        assert!(!text.contains("Clear"), "{text}");
        assert!(
            text.find("Theme").unwrap() < text.find("Thinking").unwrap(),
            "{text}"
        );
    }

    #[test]
    fn the_query_is_drawn_and_the_cursor_follows_it() {
        let mut list = FilterList::new(sample_rows());
        type_text(&mut list, "thm");
        let block = list.render(&Theme::default(), 30, 10);
        assert_eq!(block.cursor().unwrap().x, 11, "after `Filter: thm`");
        assert!(block.lines()[0].to_string().ends_with("thm"));
    }

    #[test]
    fn matched_letters_take_the_theme_matched_style() {
        let mut list = FilterList::new(sample_rows());
        type_text(&mut list, "thm");
        let block = list.render(&Theme::default(), 30, 10);
        let theme_line = block
            .lines()
            .iter()
            .find(|line| line.to_string().contains("Theme"))
            .unwrap();
        let underlined: String = theme_line
            .spans
            .iter()
            .filter(|span| span.style.has_modifier(Modifier::UNDERLINED))
            .map(|span| span.content.to_string())
            .collect();
        assert_eq!(underlined, "Thm");
    }

    #[test]
    fn enter_chooses_the_original_index_even_when_filtered() {
        let mut list = FilterList::new(sample_rows());
        type_text(&mut list, "th");
        assert_eq!(
            list.handle(key(KeyCode::Enter), 10),
            Handled::Action(FilterAction::Chosen(2)),
            "New and Clear are hidden, so the selection falls to Theme, item 2"
        );
    }

    #[test]
    fn the_selection_survives_filtering_and_falls_back_when_it_is_gone() {
        let mut list = FilterList::new(sample_rows());
        for _ in 0..3 {
            list.handle(key(KeyCode::Down), 10);
        }
        assert_eq!(list.selected(), Some(3), "Thinking");
        type_text(&mut list, "th");
        assert_eq!(list.selected(), Some(3));
        type_text(&mut list, "e");
        assert_eq!(list.query(), "the");
        assert_eq!(
            list.selected(),
            Some(2),
            "Thinking is hidden; Theme takes over"
        );
    }

    #[test]
    fn backspace_edits_the_query_and_on_an_empty_query_goes_back() {
        let mut list = FilterList::new(sample_rows());
        type_text(&mut list, "ab");
        assert_eq!(list.handle(key(KeyCode::Backspace), 10), Handled::Consumed);
        assert_eq!(list.query(), "a");
        list.handle(key(KeyCode::Backspace), 10);
        assert_eq!(list.query(), "");
        assert_eq!(
            list.handle(key(KeyCode::Backspace), 10),
            Handled::Action(FilterAction::Back)
        );
    }

    #[test]
    fn backspace_removes_a_whole_grapheme_with_its_combining_mark() {
        let mut list = FilterList::new(sample_rows());
        type_text(&mut list, "e\u{301}");
        list.handle(key(KeyCode::Backspace), 10);
        assert_eq!(list.query(), "");
    }

    #[test]
    fn esc_goes_back_whatever_the_query() {
        let mut list = FilterList::new(sample_rows());
        type_text(&mut list, "th");
        assert_eq!(
            list.handle(key(KeyCode::Esc), 10),
            Handled::Action(FilterAction::Back)
        );
    }

    #[test]
    fn disabled_items_show_but_cannot_be_chosen() {
        let mut item = Item::new("Compact");
        item.disabled = true;
        let mut list = FilterList::new(vec![Row::Item(item)]);
        assert_eq!(list.selected(), None);
        assert_eq!(list.handle(key(KeyCode::Enter), 10), Handled::Consumed);
        let text = to_text(&list.render(&Theme::default(), 20, 5).into_lines(), 20);
        assert!(text.contains("Compact"), "{text}");
    }

    #[test]
    fn a_click_selects_the_shown_item_and_enter_chooses_its_original_index() {
        let mut list = FilterList::new(sample_rows());
        type_text(&mut list, "th");
        let block = list.render(&Theme::default(), 30, 10);
        let row = block
            .lines()
            .iter()
            .position(|line| line.to_string().contains("Thinking"))
            .unwrap();
        let hit = block.hit_at(0, u16::try_from(row).unwrap());
        assert!(list.select_at(hit));
        assert_eq!(
            list.handle(key(KeyCode::Enter), 10),
            Handled::Action(FilterAction::Chosen(3))
        );
    }

    #[test]
    fn nothing_matching_says_so() {
        let mut list = FilterList::new(sample_rows());
        type_text(&mut list, "zzz");
        let text = to_text(&list.render(&Theme::default(), 30, 10).into_lines(), 30);
        assert!(text.contains("No matches"), "{text}");
    }

    #[test]
    fn samples_fit_every_width() {
        for (name, render) in samples(&Theme::default()) {
            assert_fits(name, 1..=140, |width| render(width).into_lines());
        }
    }
}
