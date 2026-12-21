//! Lists an app draws itself, and lists whose rows change while they are open.
//! These check what a person sees and what Enter would act on, through the
//! public API.

use termui::input::{KeyCode, KeyEvent, KeyModifiers};
use termui::layout::{Block, HitId, columns};
use termui::testing::{assert_fits, to_text};
use termui::text::Line;
use termui::theme::{Background, ColorDepth, Colors, Theme, ThemeSet};
use termui::widgets::Handled;
use termui::widgets::filter_list::{self, FilterAction, FilterList};
use termui::widgets::list::{ITEM_KEY, Item, List, Row, ShownRow};

fn theme(depth: ColorDepth) -> Theme {
    let spec = ThemeSet::builtin().spec("graphite").unwrap();
    let background = Background::Dark;
    spec.theme(Colors { depth, background }).unwrap()
}

fn drawn(block: &Block) -> Vec<String> {
    let text = to_text(block.lines(), block.width());
    text.lines().map(str::to_owned).collect()
}

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

// Rows an app draws.

const STATES: [&str; 3] = ["running", "stopped", "running"];

fn machines() -> Vec<Row> {
    let mut busy = Item::new("docs");
    busy.disabled = true;
    vec![
        Row::Header("Machines".into()),
        Row::Item(Item::new("api")),
        Row::Item(busy),
        Row::Item(Item::new("kernel-bisect")),
    ]
}

/// The row type is the same one a filter list draws with.
fn draw_machine(theme: &Theme, row: &filter_list::ShownRow<'_>) -> Line {
    columns([(row.label(theme).into(), 14), (STATES[row.index].into(), 7)])
}

#[test]
fn an_app_draws_its_own_columns_and_the_list_draws_the_rest() {
    let theme = theme(ColorDepth::TrueColor);
    let mut list = List::new(machines());
    list.handle(press(KeyCode::Down), 10);
    let mut seen = Vec::new();
    let block = list.render_with(&theme, 30, 10, |row: &ShownRow<'_>, cells| {
        seen.push((row.index, row.item.label.clone(), row.selected, cells));
        draw_machine(&theme, row)
    });
    assert_eq!(
        drawn(&block),
        [
            "Machines",
            "  api             running",
            "  docs            stopped",
            "❯ kernel-bisect   running",
        ]
    );
    assert_eq!(
        seen,
        [
            (0, "api".to_owned(), false, 28),
            (1, "docs".to_owned(), false, 28),
            (2, "kernel-bisect".to_owned(), true, 28),
        ]
    );
    let chosen = &block.lines()[3];
    assert_eq!(chosen.width(), 30, "the fill reaches the edge");
    let fill = theme.selected.bg;
    assert!(chosen.spans.iter().all(|span| span.style.bg == fill));
    assert_eq!(chosen.spans[0].style.fg, theme.accent.fg);
    assert_eq!(block.lines()[2].spans[1].style, theme.muted, "disabled");
    assert_eq!(block.hit_at(0, 0), None, "a header is not a row");
    assert_eq!(block.hit_at(29, 3), Some(HitId::new(ITEM_KEY, 2)));
}

#[test]
fn drawing_a_list_yourself_scrolls_like_the_list_does() {
    let theme = theme(ColorDepth::NoColor);
    let mut list = List::new(numbered(0..12));
    for _ in 0..9 {
        list.handle(press(KeyCode::Down), 4);
    }
    let own = list.render_with(&theme, 20, 4, |row, _| row.label(&theme).into());
    assert_eq!(drawn(&own), drawn(&list.render(&theme, 20, 4)));
    assert_eq!(own.hits(), list.render(&theme, 20, 4).hits());
}

#[test]
fn rows_an_app_draws_are_cut_to_fit_every_width() {
    for depth in [ColorDepth::TrueColor, ColorDepth::NoColor] {
        let theme = theme(depth);
        let list = List::new(machines());
        let long = "数据 a row the app did not cut for the width it was given";
        assert_fits("own rows", 1..=140, |width| {
            let block = list.render_with(&theme, width, 5, |_, cells| {
                assert_eq!(cells, width.saturating_sub(2));
                Line::raw(long)
            });
            assert_eq!(block.height(), 4);
            block.into_lines()
        });
        let block = list.render_with(&theme, 20, 5, |_, _| Line::raw(long));
        assert!(drawn(&block)[1].ends_with('…'));
        assert!(
            list.render_with(&theme, 20, 0, |_, _| Line::raw(long))
                .is_empty()
        );
    }
}

fn numbered(range: std::ops::Range<usize>) -> Vec<Row> {
    range
        .map(|index| Row::Item(Item::new(format!("row {index}"))))
        .collect()
}

// Rows that change while the list is open.

/// `names` as rows. `Name:` is a header, `(name)` is disabled, and `key=label`
/// has a key.
fn rows(names: &str) -> Vec<Row> {
    let row = |name: &str| {
        if let Some(header) = name.strip_suffix(':') {
            return Row::Header(header.into());
        }
        let open = name.trim_matches(['(', ')']);
        let mut item = match open.split_once('=') {
            Some((key, label)) => Item::new(label).key(key),
            None => Item::new(open),
        };
        item.disabled = name.starts_with('(');
        Row::Item(item)
    };
    names.split_whitespace().map(row).collect()
}

/// The shown rows, with `>` at the pointer.
fn shown(block: &Block) -> String {
    let rows = drawn(block);
    let row = |row: &String| row.replace("❯ ", ">").trim().to_owned();
    rows.iter().map(row).collect::<Vec<_>>().join(" ")
}

fn show(list: &List, height: u16) -> String {
    shown(&list.render(&theme(ColorDepth::NoColor), 40, height))
}

/// A list of `before` with item `at` selected.
fn list_at(before: &str, at: usize) -> List {
    let mut list = List::new(rows(before));
    assert!(list.select(at), "{at} in {before}");
    list
}

#[test]
fn the_selection_stays_on_its_row_when_the_rows_change() {
    for (what, before, at, after, expected) in [
        ("nothing changes", "a b c", 1, "a b c", "a >b c"),
        (
            "a row is added above",
            "a b c",
            1,
            "new a b c",
            "new a >b c",
        ),
        (
            "a row is added below",
            "a b c",
            1,
            "a b c new",
            "a >b c new",
        ),
        ("a row above is removed", "a b c", 2, "b c", "b >c"),
        ("the rows are sorted", "a b c", 0, "c b a", "c b >a"),
        (
            "it is renamed, with a key",
            "1=a 2=b 3=c",
            1,
            "3=c 1=a 2=zebra",
            "c a >zebra",
        ),
        (
            "another row takes its old name",
            "1=a 2=b",
            1,
            "1=b 2=a",
            "b >a",
        ),
        ("a header is added above", "a b", 1, "H: a b", "H a >b"),
        ("its header is renamed", "H: a b", 1, "New: a b", "New a >b"),
        (
            "it moves to another group",
            "On: a b Off: c",
            1,
            "On: a Off: c b",
            "On a Off c >b",
        ),
    ] {
        let mut list = list_at(before, at);
        list.set_rows(rows(after));
        assert_eq!(show(&list, 20), expected, "{what}");
        let shown = expected
            .split(' ')
            .filter(|row| !row.starts_with(char::is_uppercase));
        let index = shown.clone().position(|row| row.starts_with('>'));
        assert_eq!(list.selected(), index, "{what}");
        let enter = list.handle(press(KeyCode::Enter), 20);
        assert_eq!(enter, Handled::Action(index.unwrap()), "{what}");
    }
}

#[test]
fn the_nearest_row_is_selected_when_the_selected_one_is_gone() {
    for (what, before, at, after, expected) in [
        ("first", "a b c", 0, "b c", ">b c"),
        ("middle", "a b c", 1, "a c", "a >c"),
        ("last", "a b c", 2, "a b", "a >b"),
        (
            "its name changed, and it has no key",
            "a b c",
            1,
            "a B c",
            "a >B c",
        ),
        (
            "rows were added above at the same time",
            "a b c d e",
            2,
            "x y a b d e",
            "x y a b >d e",
        ),
        ("the rows above it went too", "a b c d e", 2, "d e", ">d e"),
        (
            "its neighbors went too",
            "a b c d e f",
            2,
            "a e f",
            "a >e f",
        ),
        ("every row is another", "a b c", 1, "x y z", "x >y z"),
        ("fewer rows, all others", "a b c d", 3, "x y", "x >y"),
        (
            "the next row is disabled",
            "a b c d e",
            1,
            "a (c) (d) e",
            ">a (c) (d) e",
        ),
        (
            "it was the last of its group",
            "On: a b Off: c",
            1,
            "On: a Off: c",
            "On a Off >c",
        ),
        (
            "its group went",
            "On: a Off: b Lost: c",
            1,
            "On: a Lost: c",
            "On a Lost >c",
        ),
    ] {
        let mut list = list_at(before, at);
        list.set_rows(rows(after));
        let expected = expected.replace(['(', ')'], "");
        assert_eq!(show(&list, 20), expected, "{what}");
    }
}

/// A list that is empty for a moment, such as while it reloads.
#[test]
fn a_list_that_was_empty_goes_back_to_the_row_it_was_on() {
    let mut list = list_at("a b c d", 2);
    list.set_rows(Vec::new());
    assert_eq!(list.selected(), None);
    assert_eq!(show(&list, 20), "");
    assert_eq!(list.handle(press(KeyCode::Enter), 20), Handled::Ignored);
    list.handle(press(KeyCode::Down), 20);
    list.set_rows(rows("H:"));
    list.set_rows(rows("new a b c d"));
    assert_eq!(show(&list, 20), "new a b >c d");

    list.set_rows(Vec::new());
    list.set_rows(rows("x a b d"));
    assert_eq!(show(&list, 20), "x a b >d", "it did not come back");

    let mut empty = List::new(Vec::new());
    empty.set_rows(rows("H: (a) b"));
    assert_eq!(
        show(&empty, 20),
        "H a >b",
        "the first row, as in a new list"
    );
}

/// Moving to another row would let Enter act on a row nobody pointed at.
#[test]
fn a_selected_row_that_becomes_disabled_keeps_the_pointer_and_cannot_be_chosen() {
    let mut list = list_at("a b c", 1);
    list.set_rows(rows("a (b) c"));
    assert_eq!(show(&list, 20), "a >b c");
    assert_eq!(list.selected(), None, "nothing to act on");
    assert_eq!(list.handle(press(KeyCode::Enter), 20), Handled::Ignored);

    list.set_rows(rows("new a b c"));
    assert_eq!(list.selected(), Some(2), "it can be chosen again");
    list.set_rows(rows("new a (b) c"));
    list.handle(press(KeyCode::Down), 20);
    assert_eq!(show(&list, 20), "new a b >c");
    list.handle(press(KeyCode::Up), 20);
    assert_eq!(show(&list, 20), "new >a b c", "the pointer skips it again");

    list.set_rows(rows("(a) (b)"));
    list.set_rows(rows("a (b)"));
    assert_eq!(list.selected(), Some(0));
}

#[test]
fn rows_with_the_same_key_are_told_apart_by_their_order() {
    let second = |list: &List| show(list, 20);
    let mut list = list_at("a b b c", 2);
    list.set_rows(rows("new a b b c"));
    assert_eq!(second(&list), "new a b >b c");
    list.set_rows(rows("b b c"));
    assert_eq!(second(&list), "b >b c");
    list.set_rows(rows("b c"));
    assert_eq!(second(&list), ">b c", "one of the two is left");

    let mut list = list_at("1=x 1=y 2=z", 1);
    list.set_rows(rows("0=w 1=x 1=y 2=z"));
    assert_eq!(second(&list), "w x >y z");
}

/// Ten of twenty rows, `n5` to `n14`, with `n9` selected in the middle.
fn scrolled() -> List {
    let mut list = List::new(rows(&names(0..20)));
    for _ in 0..14 {
        list.handle(press(KeyCode::Down), 10);
    }
    for _ in 0..5 {
        list.handle(press(KeyCode::Up), 10);
    }
    assert_eq!(show(&list, 10), "n5 n6 n7 n8 >n9 n10 n11 n12 n13 n14");
    list
}

fn names(range: std::ops::Range<usize>) -> String {
    let names: Vec<_> = range.map(|index| format!("n{index}")).collect();
    names.join(" ")
}

#[test]
fn the_window_does_not_move_when_rows_outside_it_change() {
    let same = "n5 n6 n7 n8 >n9 n10 n11 n12 n13 n14";
    for (what, after) in [
        ("added at the top", format!("x y z {}", names(0..20))),
        ("removed above", names(3..20)),
        ("all removed above", names(5..20)),
        ("added below", format!("{} x y", names(0..20))),
        ("removed below", names(0..15)),
        ("a header above", format!("H: {}", names(0..20))),
        ("above and below", format!("x {} y", names(2..18))),
    ] {
        let mut list = scrolled();
        list.set_rows(rows(&after));
        assert_eq!(show(&list, 10), same, "{what}");
        // The next key moves the pointer, not the window.
        list.handle(press(KeyCode::Down), 10);
        let next = "n5 n6 n7 n8 n9 >n10 n11 n12 n13 n14";
        assert_eq!(show(&list, 10), next, "{what}");
    }
}

/// Selecting a row from the app moves the window only when it is drawn.
#[test]
fn the_window_does_not_move_after_the_app_selected_a_row() {
    for (at, same) in [
        (2, ">n2 n3 n4 n5"),
        (9, "n6 n7 n8 >n9"),
        (18, "n15 n16 n17 >n18"),
    ] {
        let mut list = scrolled();
        for _ in 0..2 {
            list.handle(press(KeyCode::Up), 4);
        }
        // Drawn in 4 rows, the window was n6 to n9, and only the pointer moved.
        assert_eq!(show(&list, 4), "n6 >n7 n8 n9");
        list.select(at);
        assert_eq!(show(&list, 4), same);
        list.set_rows(rows(&format!("x y {} z", names(0..20))));
        assert_eq!(show(&list, 4), same);
    }
}

#[test]
fn the_pointer_keeps_its_place_on_the_screen_when_rows_inside_the_window_change() {
    let mut list = scrolled();
    list.set_rows(rows(&names(0..20).replace("n7 ", "n7 x ")));
    assert_eq!(show(&list, 10), "n6 n7 x n8 >n9 n10 n11 n12 n13 n14");

    let mut list = scrolled();
    list.set_rows(rows(&names(0..20).replace("n9 ", "")));
    assert_eq!(show(&list, 10), "n5 n6 n7 n8 >n10 n11 n12 n13 n14 n15");

    let mut list = scrolled();
    list.set_rows(Vec::new());
    list.set_rows(rows(&names(0..20)));
    assert_eq!(show(&list, 10), "n5 n6 n7 n8 >n9 n10 n11 n12 n13 n14");

    let mut list = scrolled();
    list.set_rows(rows(&names(8..12)));
    assert_eq!(
        show(&list, 10),
        "n8 >n9 n10 n11",
        "all of a short list shows"
    );
}

/// Nothing says that there are rows above, so a new first row must show.
#[test]
fn a_list_at_its_top_shows_rows_added_there() {
    let mut list = List::new(rows(&names(0..20)));
    list.set_rows(rows(&format!("x {}", names(0..20))));
    assert_eq!(show(&list, 4), "x >n0 n1 n2");
    for _ in 0..3 {
        list.set_rows([rows("y"), list.rows().to_vec()].concat());
    }
    assert_eq!(show(&list, 4), "y y x >n0");
}

// The same, while a filter narrows the rows.

fn filter_show(list: &FilterList, height: u16) -> String {
    shown(&list.render(&theme(ColorDepth::NoColor), 40, height))
}

fn filter(before: &str, query: &str) -> FilterList {
    let mut list = FilterList::new(rows(before));
    for ch in query.chars() {
        list.handle(press(KeyCode::Char(ch)), 20);
    }
    list
}

#[test]
fn a_filter_keeps_its_query_and_its_selection_when_the_rows_change() {
    let before = "On: api app docs Off: apt";
    for (what, after, expected, chosen) in [
        (
            "a match is added above",
            "On: ape api app docs Off: apt",
            "On ape api >app Off apt",
            2,
        ),
        (
            "a row that does not match",
            "On: x api app Off: apt",
            "On api >app Off apt",
            2,
        ),
        (
            "it is removed",
            "On: api docs Off: apt",
            "On api Off >apt",
            2,
        ),
        ("only it is left", "On: docs Off: app", "Off >app", 1),
        (
            "the headers change",
            "A: api B: app docs apt",
            "A api B >app apt",
            1,
        ),
    ] {
        let mut list = filter(before, "ap");
        list.handle(press(KeyCode::Down), 20);
        assert_eq!(filter_show(&list, 20), "Filter: ap On api >app Off apt");
        list.set_rows(rows(after));
        assert_eq!(list.query(), "ap", "{what}");
        assert_eq!(
            filter_show(&list, 20),
            format!("Filter: ap {expected}"),
            "{what}"
        );
        assert_eq!(list.selected(), Some(chosen), "{what}");
        let enter = list.handle(press(KeyCode::Enter), 20);
        assert_eq!(
            enter,
            Handled::Action(FilterAction::Chosen(chosen)),
            "{what}"
        );
    }
}

#[test]
fn a_filtered_row_is_followed_by_its_key_while_its_name_matches() {
    let mut list = filter("1=api 2=app 3=apt", "ap");
    list.handle(press(KeyCode::Down), 20);
    list.set_rows(rows("3=apt 1=api 2=apple"));
    assert_eq!(filter_show(&list, 20), "Filter: ap apt api >apple");
    // Its new name does not match, so the row in its place is selected.
    list.set_rows(rows("3=apt 1=api 2=docs 4=ape"));
    assert_eq!(filter_show(&list, 20), "Filter: ap apt api >ape");
    assert_eq!(list.selected(), Some(3));
    // The key itself is not searched.
    assert_eq!(filter("api=web", "ap").selected(), None);
}

#[test]
fn a_filter_with_no_matches_left_goes_back_to_its_row_when_it_returns() {
    let mut list = filter("api app apt", "ap");
    list.handle(press(KeyCode::Down), 20);
    for gone in ["", "docs"] {
        list.set_rows(rows(gone));
        assert_eq!(filter_show(&list, 20), "Filter: ap No matches");
        assert_eq!(list.selected(), None);
        assert_eq!(list.handle(press(KeyCode::Enter), 20), Handled::Consumed);
        list.set_rows(rows("api app apt"));
        assert_eq!(list.selected(), Some(1), "after {gone:?}");
    }
}

#[test]
fn a_filter_keeps_the_pointer_on_a_row_that_becomes_disabled() {
    let mut list = filter("api app apt", "");
    list.handle(press(KeyCode::Down), 20);
    list.set_rows(rows("api (app) apt"));
    assert_eq!(list.selected(), None);
    assert_eq!(list.handle(press(KeyCode::Enter), 20), Handled::Consumed);
    // Typing does not move the pointer off it either.
    list.handle(press(KeyCode::Char('p')), 20);
    assert_eq!(filter_show(&list, 20), "Filter: p api >app apt");
    list.set_rows(rows("api app apt"));
    assert_eq!(list.selected(), Some(1));
}

#[test]
fn a_filtered_window_does_not_move_when_rows_outside_it_change() {
    let mut list = filter(&names(0..20), "n");
    // One row of the height is the filter's own.
    for key in [KeyCode::PageDown, KeyCode::Down, KeyCode::Down, KeyCode::Up] {
        list.handle(press(key), 6);
    }
    let same = "Filter: n n3 n4 n5 >n6 n7";
    assert_eq!(filter_show(&list, 6), same);
    list.set_rows(rows(&format!("new x {} new", names(1..20))));
    assert_eq!(filter_show(&list, 6), same);
}

#[test]
fn an_app_selects_a_row_of_a_filter_by_its_index_among_all_rows() {
    let mut list = filter("On: api docs (app) apt", "ap");
    assert!(list.select(3));
    assert_eq!(list.selected(), Some(3));
    for (item, why) in [(1, "hidden"), (2, "disabled"), (9, "not there")] {
        assert!(!list.select(item), "{why}");
        assert_eq!(list.selected(), Some(3), "{why}");
    }
}

/// Someone reading a long list starts to filter it.
#[test]
fn a_filter_starts_from_a_list_with_its_row_and_its_place() {
    let list = FilterList::from(scrolled());
    assert_eq!(list.query(), "");
    assert_eq!(list.selected(), Some(9));
    assert_eq!(
        filter_show(&list, 10),
        "Filter: type to filter n5 n6 n7 n8 >n9 n10 n11 n12 n13"
    );
    let empty = FilterList::from(List::new(Vec::new()));
    assert_eq!(empty.selected(), None);

    let mut busy = list_at("a b c", 1);
    busy.set_rows(rows("Empty: On: a (b) c"));
    let list = FilterList::from(busy);
    assert_eq!(list.selected(), None);
    assert_eq!(filter_show(&list, 10), "Filter: type to filter On a >b c");
    assert_eq!(list.rows().len(), 5, "every row is kept");
}

/// The program these pieces are for: an overview where a letter acts on the
/// selected row and `/` starts a filter, over rows that change on their own.
#[cfg(feature = "testing")]
mod overview {
    use termui::input::Input;
    use termui::layout::Size;
    use termui::runtime::{Cx, Event, Model};
    use termui::testing::Driver;

    use super::*;

    /// Its id, name, and state.
    type Machine = (&'static str, &'static str, &'static str);

    #[derive(Debug, PartialEq)]
    enum Effect {
        Start(&'static str),
        Stop(&'static str),
    }

    struct Overview {
        theme: Theme,
        machines: Vec<Machine>,
        list: List,
        /// Open while the person types a filter.
        filter: Option<FilterList>,
    }

    fn items(machines: &[Machine]) -> Vec<Row> {
        let item = |(id, name, _): &Machine| Row::Item(Item::new(*name).key(*id));
        machines.iter().map(item).collect()
    }

    impl Overview {
        fn new(machines: Vec<Machine>) -> Self {
            Self {
                theme: theme(ColorDepth::NoColor),
                list: List::new(items(&machines)),
                machines,
                filter: None,
            }
        }

        fn key(&mut self, key: KeyEvent, cx: &mut Cx<Effect>) {
            if let Some(filter) = &mut self.filter {
                if let Handled::Action(action) = filter.handle(key, HEIGHT) {
                    if let FilterAction::Chosen(machine) = action {
                        self.list.select(machine);
                    }
                    self.filter = None;
                }
                return;
            }
            if self.list.handle(key, HEIGHT) != Handled::Ignored {
                return;
            }
            let id = self.list.selected().map(|at| self.machines[at].0);
            match (key.code, id) {
                (KeyCode::Char('/'), _) => {
                    self.filter = Some(FilterList::from(self.list.clone()));
                }
                (KeyCode::Char('s'), Some(id)) => cx.effect(Effect::Start(id)),
                (KeyCode::Char('x'), Some(id)) => cx.effect(Effect::Stop(id)),
                _ => {}
            }
        }
    }

    const HEIGHT: usize = 5;

    impl Model for Overview {
        type Msg = Vec<Machine>;
        type Effect = Effect;

        fn update(&mut self, event: Event<Vec<Machine>>, cx: &mut Cx<Effect>) {
            match event {
                Event::Input(Input::Key(key)) => self.key(key, cx),
                Event::App(machines) => {
                    self.list.set_rows(items(&machines));
                    if let Some(filter) = &mut self.filter {
                        filter.set_rows(items(&machines));
                    }
                    self.machines = machines;
                }
                _ => {}
            }
        }

        fn view(&self, size: Size) -> Block {
            let draw = |row: &ShownRow<'_>, _| {
                let (_, _, state) = self.machines[row.index];
                columns([(row.label(&self.theme).into(), 8), (state.into(), 8)])
            };
            match &self.filter {
                Some(filter) => filter.render_with(&self.theme, size.width, 5, draw),
                None => self.list.render_with(&self.theme, size.width, 5, draw),
            }
        }
    }

    const MACHINES: [Machine; 4] = [
        ("7", "api", "running"),
        ("9", "docs", "stopped"),
        ("4", "kernel", "running"),
        ("2", "tests", "running"),
    ];

    fn driver() -> Driver<Overview> {
        Driver::new(Overview::new(MACHINES.to_vec()), Size::new(30, 10))
    }

    fn key(driver: &mut Driver<Overview>, code: KeyCode) {
        driver.key(code, KeyModifiers::NONE);
    }

    fn screen(driver: &Driver<Overview>) -> Vec<String> {
        let rows = driver.screen();
        let rows = rows.iter().map(|row| row.trim_end().to_owned());
        rows.filter(|row| !row.is_empty()).collect()
    }

    #[test]
    fn a_letter_acts_on_the_selected_machine() {
        let mut driver = driver();
        key(&mut driver, KeyCode::Down);
        driver.type_text("s");
        assert_eq!(driver.take_effects(), [Effect::Start("9")]);
        assert_eq!(
            screen(&driver),
            [
                "  api       running",
                "❯ docs      stopped",
                "  kernel    running",
                "  tests     running",
            ]
        );
    }

    #[test]
    fn a_filter_starts_on_the_same_machine_and_takes_the_letters() {
        let mut driver = driver();
        key(&mut driver, KeyCode::Down);
        key(&mut driver, KeyCode::Down);
        driver.type_text("/");
        assert_eq!(
            screen(&driver),
            [
                "Filter: type to filter",
                "  api       running",
                "  docs      stopped",
                "❯ kernel    running",
                "  tests     running",
            ]
        );
        driver.type_text("s");
        assert_eq!(
            screen(&driver),
            ["Filter: s", "❯ docs      stopped", "  tests     running"]
        );
        assert!(driver.take_effects().is_empty(), "`s` was typed");

        // Enter goes back with the machine that was found.
        key(&mut driver, KeyCode::Down);
        key(&mut driver, KeyCode::Enter);
        assert_eq!(screen(&driver)[3], "❯ tests     running");
        driver.type_text("x");
        assert_eq!(driver.take_effects(), [Effect::Stop("2")]);
    }

    #[test]
    fn leaving_a_filter_goes_back_to_where_the_list_was() {
        let mut driver = driver();
        key(&mut driver, KeyCode::Down);
        driver.type_text("/te");
        assert_eq!(screen(&driver)[1], "❯ tests     running");
        key(&mut driver, KeyCode::Esc);
        assert_eq!(screen(&driver)[1], "❯ docs      stopped");
        driver.type_text("x");
        assert_eq!(driver.take_effects(), [Effect::Stop("9")]);
    }

    #[test]
    fn a_machine_that_appears_never_changes_what_a_key_acts_on() {
        let mut driver = driver();
        key(&mut driver, KeyCode::Down);
        let mut machines = MACHINES.to_vec();
        machines.insert(0, ("1", "api-2", "running"));
        machines[2].1 = "guides";
        driver.send(Event::App(machines.clone()));
        assert_eq!(screen(&driver)[2], "❯ guides    stopped");
        driver.type_text("s");
        assert_eq!(driver.take_effects(), [Effect::Start("9")]);

        // Also while a filter is open, and in the list under it.
        driver.type_text("/i");
        assert_eq!(
            screen(&driver),
            [
                "Filter: i",
                "  api-2     running",
                "  api       running",
                "❯ guides    stopped",
            ]
        );
        machines.remove(0);
        driver.send(Event::App(machines));
        assert_eq!(screen(&driver)[0], "Filter: i");
        assert_eq!(screen(&driver)[2], "❯ guides    stopped");
        key(&mut driver, KeyCode::Enter);
        driver.type_text("s");
        assert_eq!(driver.take_effects(), [Effect::Start("9")]);
    }
}
