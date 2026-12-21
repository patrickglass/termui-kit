//! A table as an app uses it: columns that size themselves and drop, a
//! selection that survives new rows, sorting, clicks, and printing.
#![cfg(feature = "testing")]

use termui::input::{Input, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use termui::input::{MouseButton, MouseEvent, MouseEventKind};
use termui::layout::Block;
use termui::testing::{assert_fits, to_text};
use termui::text::{Line, Modifier, Span, Style};
use termui::theme::{Background, ColorDepth, Colors, Theme, ThemeSet};
use termui::widgets::Handled;
use termui::widgets::table::{Column, Sort, Table, TableAction, TableRow};

fn theme_at(depth: ColorDepth) -> Theme {
    let background = Background::Dark;
    let spec = ThemeSet::builtin().spec("graphite").unwrap();
    spec.theme(Colors { depth, background }).unwrap()
}

fn dark() -> Theme {
    theme_at(ColorDepth::TrueColor)
}

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn drawn(block: &Block) -> Vec<String> {
    let text = to_text(block.lines(), block.width());
    text.lines().map(str::to_owned).collect()
}

fn shown(table: &Table, width: u16, height: u16) -> Vec<String> {
    drawn(&table.render(&dark(), width, height))
}

fn printed(table: &Table, width: u16) -> Vec<String> {
    let text = to_text(&table.lines(&dark(), width), width);
    text.lines().map(str::to_owned).collect()
}

fn style_of(line: &Line, part: &str) -> Style {
    let span = line.spans.iter().find(|span| span.content.contains(part));
    span.unwrap_or_else(|| panic!("no {part:?} in {line:?}"))
        .style
        .clone()
}

/// Machines with a name, a state, memory, and a region.
fn machines() -> Table {
    Table::new([
        Column::new("Name"),
        Column::new("State"),
        Column::new("Memory").right(),
        Column::new("Region"),
    ])
    .rows([
        ["api", "running", "812 MiB", "Oregon"],
        ["docs-preview", "stopped", "0", "Paris"],
        ["kernel-bisect", "running", "12 GiB", "Tokyo"],
    ])
}

/// A table of single cells, `a`, `b`, and so on.
fn letters(names: &str) -> Table {
    Table::new(["Name"]).rows(rows_of(names))
}

fn rows_of(names: &str) -> Vec<TableRow> {
    let names = names.chars().map(|name| TableRow::new([name.to_string()]));
    names.collect()
}

// Columns.

#[test]
fn columns_line_up_under_their_titles_and_fit_what_is_in_them() {
    assert_eq!(
        shown(&machines(), 60, 10),
        [
            "  Name           State     Memory  Region",
            "❯ api            running  812 MiB  Oregon",
            "  docs-preview   stopped        0  Paris",
            "  kernel-bisect  running   12 GiB  Tokyo",
        ]
    );
}

#[test]
fn a_fixed_column_keeps_its_width_and_a_filling_one_takes_what_is_left() {
    let table = Table::new([
        Column::new("Id").width(4),
        Column::new("What").fill(),
        Column::new("Age").right(),
    ])
    .rows([["123456", "Fix it", "2d"]]);
    assert_eq!(
        shown(&table, 30, 5),
        [
            "  Id    What               Age",
            "❯ 123…  Fix it              2d",
        ]
    );
}

#[test]
fn whole_columns_drop_from_the_right_before_a_short_cell_is_cut() {
    let titles = |width| shown(&machines(), width, 10).swap_remove(0);
    assert_eq!(titles(41), "  Name           State     Memory  Region");
    assert_eq!(titles(40), "  Name           State     Memory");
    assert_eq!(titles(32), "  Name           State");
    assert_eq!(titles(23), "  Name");
    let narrow = shown(&machines(), 12, 10);
    assert_eq!(narrow[3], "  kernel-bi…", "the first column never drops");
}

#[test]
fn an_app_says_which_columns_matter_most() {
    let table = Table::new([
        Column::new("Id").rank(4),
        Column::new("Name").rank(1),
        Column::new("Region").rank(3),
        Column::new("State").rank(2),
    ])
    .rows([["8f14e45f", "api", "Oregon", "running"]]);
    let titles = |width| shown(&table, width, 10).swap_remove(0);
    assert_eq!(titles(40), "  Id        Name  Region  State");
    assert_eq!(titles(30), "  Name  Region  State");
    assert_eq!(titles(20), "  Name  State");
    assert_eq!(titles(8), "  Name");
}

#[test]
fn long_cells_share_the_room_and_are_cut_before_a_column_drops() {
    let table = Table::new(["Name", "Image", "State"]).rows([[
        "api",
        "registry.example.com/team/api:3.2.0-rc1",
        "running",
    ]]);
    assert_eq!(
        shown(&table, 40, 5),
        [
            "  Name  Image                    State",
            "❯ api   registry.example.com/t…  running",
        ]
    );
}

/// A name cut short no longer says which row it is, so others go first.
#[test]
fn the_name_keeps_24_cells_while_another_column_can_still_drop() {
    let name = "api-refactor-2026-12-21-attempt-3";
    let table = Table::new(["Name", "State"]).rows([[name, "running"]]);
    assert_eq!(
        shown(&table, 35, 5)[1],
        "❯ api-refactor-2026-12-21…  running"
    );
    assert_eq!(
        shown(&table, 34, 5)[1],
        "❯ api-refactor-2026-12-21-attempt…"
    );
}

#[test]
fn wide_characters_and_control_characters_keep_the_columns_straight() {
    let table =
        Table::new(["Name", "Note"]).rows([["数据", "one\ntwo"], ["api", "a\u{1b}[31mred"]]);
    assert_eq!(
        shown(&table, 40, 5),
        ["  Name  Note", "❯ 数据  one two", "  api   a\\u{1b}[31mred",]
    );
}

#[test]
fn a_row_may_have_fewer_or_more_cells_than_there_are_columns() {
    let table = Table::new(["Name", "State"]).rows([
        TableRow::new(["api"]),
        TableRow::new(["docs", "stopped", "and more"]),
    ]);
    assert_eq!(
        shown(&table, 40, 5),
        ["  Name  State", "❯ api", "  docs  stopped"]
    );
}

#[test]
fn every_table_fits_every_width() {
    let long = Table::new([
        Column::new("名前"),
        Column::new("A title that goes on").right(),
        Column::new("What").fill(),
    ])
    .rows([[
        "漢字-machine",
        "1234567890",
        "a note longer than any narrow terminal is wide",
    ]]);
    let mut sorted = machines();
    sorted.set_sort(Some(Sort {
        column: 2,
        descending: true,
    }));
    let empty = Table::new(["Name"]).empty("No machines yet. Create one first.");
    let no_columns = Table::new(Vec::<Column>::new()).rows([["api"]]);
    for theme in [dark(), theme_at(ColorDepth::NoColor)] {
        for table in [&long, &sorted, &empty, &no_columns] {
            assert_fits("table", 1..=140, |w| {
                let block = table.render(&theme, w, 5);
                assert!(block.height() <= 5);
                for hit in block.hits() {
                    assert!(hit.area.x + hit.area.width <= w, "{hit:?} at {w}");
                }
                block.into_lines()
            });
            assert_fits("printed table", 1..=140, |w| table.lines(&theme, w));
        }
    }
    assert_eq!(long.render(&dark(), 0, 5).width(), 0);
}

// Rows and the selection.

#[test]
fn the_header_stays_while_the_rows_scroll() {
    let mut table = letters("abcdefgh");
    for _ in 0..5 {
        table.handle(press(KeyCode::Down), 4);
    }
    assert_eq!(shown(&table, 20, 4), ["  Name", "  d", "  e", "❯ f"]);
    table.handle(press(KeyCode::PageUp), 4);
    assert_eq!(shown(&table, 20, 4), ["  Name", "❯ c", "  d", "  e"]);
    table.handle(press(KeyCode::End), 4);
    assert_eq!(table.selected(), Some(7));
    table.handle(press(KeyCode::Home), 4);
    table.handle(press(KeyCode::PageDown), 4);
    assert_eq!(table.selected(), Some(3), "a page is the rows shown");
}

#[test]
fn a_short_space_keeps_the_selected_row_and_then_the_header() {
    let mut table = letters("abc");
    table.handle(press(KeyCode::End), 1);
    assert!(table.render(&dark(), 20, 0).is_empty());
    assert_eq!(shown(&table, 20, 1), ["❯ c"]);
    assert_eq!(shown(&table, 20, 2), ["  Name", "❯ c"]);
}

#[test]
fn enter_chooses_and_every_other_key_is_left_to_the_app() {
    let mut table = machines();
    table.handle(press(KeyCode::Down), 10);
    assert_eq!(
        table.handle(press(KeyCode::Enter), 10),
        Handled::Action(TableAction::Chosen(1))
    );
    for code in [
        KeyCode::Char('s'),
        KeyCode::Char(' '),
        KeyCode::Esc,
        KeyCode::Tab,
        KeyCode::Left,
        KeyCode::Backspace,
    ] {
        assert_eq!(table.handle(press(code), 10), Handled::Ignored);
    }
    let mut release = press(KeyCode::Enter);
    release.kind = KeyEventKind::Release;
    assert_eq!(table.handle(release, 10), Handled::Ignored);
    assert_eq!(table.selected(), Some(1));
    assert_eq!(table.selected_key(), Some("docs-preview"));
}

#[test]
fn the_selected_row_has_the_pointer_and_the_fill_and_keeps_its_colors() {
    let theme = dark();
    let state = Line::from(Span::styled("● running", theme.success.clone()));
    let table = Table::new(["Name", "State"]).rows([[Line::raw("api"), state]]);
    let block = table.render(&theme, 40, 5);
    let row = &block.lines()[1];
    assert_eq!(row.width(), 40, "the fill reaches the edge");
    assert!(row.spans.iter().all(|s| s.style.bg == theme.selected.bg));
    assert_eq!(style_of(row, "running").fg, theme.success.fg);
    assert!(style_of(row, "api").has_modifier(Modifier::BOLD));
}

#[test]
fn a_disabled_row_is_muted_and_skipped() {
    let theme = dark();
    let state = |text: &'static str| Line::from(Span::styled(text, theme.success.clone()));
    let mut table = Table::new(["Name", "State"]).rows([
        TableRow::new(["a".into(), state("one")]).disabled(true),
        TableRow::new(["b".into(), state("two")]),
        TableRow::new(["c".into(), state("three")]).disabled(true),
        TableRow::new(["d".into(), state("four")]),
    ]);
    assert_eq!(table.selected(), Some(1));
    table.handle(press(KeyCode::Down), 10);
    assert_eq!(table.selected(), Some(3));
    let block = table.render(&theme, 40, 10);
    assert_eq!(style_of(&block.lines()[3], "three"), theme.muted);
    assert_eq!(table.click(block.hit_at(3, 3)), Handled::Ignored);
    assert!(!table.select(0));
    assert_eq!(table.selected(), Some(3));
}

#[test]
fn a_table_with_nothing_to_select_ignores_enter() {
    let rows = rows_of("abc").into_iter().map(|row| row.disabled(true));
    let mut table = Table::new(["Name"]).rows(rows);
    assert_eq!(table.selected(), None);
    assert_eq!(table.selected_key(), None);
    table.handle(press(KeyCode::Down), 10);
    assert_eq!(table.handle(press(KeyCode::Enter), 10), Handled::Ignored);
    assert_eq!(shown(&table, 20, 10), ["  Name", "  a", "  b", "  c"]);
}

#[test]
fn an_empty_table_says_so_in_the_apps_words() {
    let mut table = Table::new(["Name"]);
    assert_eq!(shown(&table, 40, 10), ["  Nothing to show"]);
    table = table.empty("No machines yet. Press n to create one.");
    assert_eq!(
        shown(&table, 24, 10),
        ["  No machines yet. Press", "  n to create one."]
    );
    assert_eq!(shown(&table, 24, 1).len(), 1);
    assert_eq!(printed(&table, 24)[0], "No machines yet. Press n");
    assert_eq!(table.handle(press(KeyCode::Enter), 10), Handled::Ignored);
    table.set_rows(rows_of("ab"));
    assert_eq!(table.selected(), Some(0));
}

// New rows.

#[test]
fn new_rows_keep_the_selection_on_the_same_row() {
    let mut table = letters("abcdef");
    table.select(3);
    table.set_rows(rows_of("xyabcdef"));
    assert_eq!(table.selected_key(), Some("d"));
    assert_eq!(table.selected(), Some(5));
    table.set_rows(rows_of("fedcba"));
    assert_eq!(table.selected_key(), Some("d"));
}

#[test]
fn a_key_finds_a_row_whose_cells_all_changed() {
    let row = |key: &str, name: &'static str| TableRow::new([name]).key(key);
    let mut table = Table::new(["Name"]).rows([row("1", "api"), row("2", "docs")]);
    table.select(1);
    table.set_rows([row("3", "docs"), row("1", "api"), row("2", "guide")]);
    assert_eq!(table.selected(), Some(2));
    assert_eq!(table.selected_key(), Some("2"));
}

#[test]
fn when_the_selected_row_goes_the_one_in_its_place_is_selected() {
    let after = |rows: &str| {
        let mut table = letters("abcde");
        table.select(2);
        table.set_rows(rows_of(rows));
        table.selected_key().map(str::to_owned)
    };
    assert_eq!(after("abde").as_deref(), Some("d"));
    assert_eq!(after("ab").as_deref(), Some("b"));
    assert_eq!(after("de").as_deref(), Some("d"), "rows above went too");
    assert_eq!(after("adexyz").as_deref(), Some("d"));
    assert_eq!(after("abxde").as_deref(), Some("x"), "renamed in place");
    assert_eq!(after("vwxyz").as_deref(), Some("x"), "all of them changed");
    assert_eq!(after("v").as_deref(), Some("v"));
    assert_eq!(after(""), None);
}

#[test]
fn the_nearest_row_that_can_be_selected_takes_over() {
    let mut table = letters("abcde");
    table.select(2);
    let rows = rows_of("abde").into_iter().enumerate();
    table.set_rows(rows.map(|(at, row)| row.disabled(at == 2)));
    assert_eq!(table.selected_key(), Some("e"));
    table.set_rows(rows_of("abd").into_iter().enumerate().map(|(at, row)| {
        // Only the first can be selected.
        row.disabled(at > 0)
    }));
    assert_eq!(table.selected_key(), Some("a"));
}

/// Someone about to press a key must not act on another row than the one they
/// were on, so the pointer waits on it, and nothing is selected.
#[test]
fn a_selected_row_that_becomes_disabled_keeps_the_pointer_but_takes_no_keys() {
    let mut table = letters("abc");
    table.select(1);
    let busy = |table: &mut Table, busy: bool| {
        let rows = rows_of("abc").into_iter().enumerate();
        table.set_rows(rows.map(|(at, row)| row.disabled(busy && at == 1)));
    };
    busy(&mut table, true);
    assert_eq!(shown(&table, 20, 10)[2], "❯ b");
    assert_eq!(table.selected(), None);
    assert_eq!(table.selected_key(), None);
    assert_eq!(table.handle(press(KeyCode::Enter), 10), Handled::Ignored);
    busy(&mut table, false);
    assert_eq!(table.selected(), Some(1));
    busy(&mut table, true);
    table.handle(press(KeyCode::Down), 10);
    assert_eq!(table.selected(), Some(2));
}

#[test]
fn rows_with_the_same_key_keep_their_turn() {
    let mut table = letters("aabb");
    table.select(3);
    table.set_rows(rows_of("aaabb"));
    assert_eq!(table.selected(), Some(4));
    table.set_rows(rows_of("aab"));
    assert_eq!(table.selected(), Some(2));
}

#[test]
fn new_rows_keep_the_scroll_position() {
    let mut table = letters("abcdefghij");
    for _ in 0..6 {
        table.handle(press(KeyCode::Down), 5);
    }
    table.handle(press(KeyCode::Up), 5);
    let before = shown(&table, 20, 5);
    assert_eq!(before, ["  Name", "  d", "  e", "❯ f", "  g"]);
    table.set_rows(rows_of("abcdefghijkl"));
    assert_eq!(shown(&table, 20, 5), before);
    // It moves only as far as the selected row needs.
    table.set_rows(rows_of("fabcdeghij"));
    assert_eq!(shown(&table, 20, 5)[1], "❯ f");
    table.handle(press(KeyCode::Down), 5);
    table.set_rows(rows_of("bcdefghija"));
    assert_eq!(shown(&table, 20, 5)[4], "❯ a");
    table.handle(press(KeyCode::Up), 5);
    assert_eq!(
        shown(&table, 20, 5),
        ["  Name", "  h", "  i", "❯ j", "  a"],
        "the rows stay and the pointer moves"
    );
}

// Sorting.

#[test]
fn the_sorted_column_says_which_way_without_color() {
    let theme = theme_at(ColorDepth::NoColor);
    let mut table = machines();
    let header = |table: &Table| drawn(&table.render(&theme, 60, 10)).swap_remove(0);
    assert!(!header(&table).contains(['↑', '↓']));
    table.set_sort(Some(Sort {
        column: 0,
        descending: false,
    }));
    assert_eq!(header(&table), "  Name ↑         State      Memory  Region");
    table.set_sort(Some(Sort {
        column: 2,
        descending: true,
    }));
    // The titles stay where they are, and this one ends over its numbers.
    assert_eq!(header(&table), "  Name           State    ↓ Memory  Region");
    assert_eq!(table.sort().map(|sort| sort.column), Some(2));
}

#[test]
fn a_cut_title_keeps_its_arrow() {
    let mut table = Table::new([Column::new("Last seen").width(6)]).rows([["now"]]);
    table.set_sort(Some(Sort {
        column: 0,
        descending: true,
    }));
    assert_eq!(shown(&table, 20, 5)[0], "  Las… ↓");
}

#[test]
fn a_click_on_a_title_asks_for_a_sort_and_the_app_decides() {
    let mut table = machines();
    let click = |table: &mut Table, x: u16| {
        let block = table.render(&dark(), 60, 10);
        table.click(block.hit_at(x, 0))
    };
    let up = Sort {
        column: 1,
        descending: false,
    };
    assert_eq!(
        click(&mut table, 17),
        Handled::Action(TableAction::Sort(up))
    );
    assert_eq!(table.sort(), None, "nothing is sorted yet");
    table.set_sort(Some(up));
    let down = Sort {
        descending: true,
        ..up
    };
    assert_eq!(
        click(&mut table, 17),
        Handled::Action(TableAction::Sort(down))
    );
    let first = Sort {
        column: 0,
        descending: false,
    };
    assert_eq!(
        click(&mut table, 2),
        Handled::Action(TableAction::Sort(first))
    );
    assert_eq!(click(&mut table, 59), Handled::Ignored);
}

/// A title keeps its column's number when others have dropped.
#[test]
fn a_click_on_a_title_names_the_right_column_when_some_dropped() {
    let mut table = Table::new([Column::new("Id").rank(3), Column::new("Name").rank(1)])
        .rows([["8f14e45f", "kernel-bisect"]]);
    let block = table.render(&dark(), 18, 5);
    assert_eq!(drawn(&block)[0], "  Name");
    let asked = table.click(block.hit_at(3, 0));
    let sort = Sort {
        column: 1,
        descending: false,
    };
    assert_eq!(asked, Handled::Action(TableAction::Sort(sort)));
}

#[test]
fn a_click_on_a_row_selects_it() {
    let mut table = letters("abcdefgh");
    table.handle(press(KeyCode::End), 4);
    let block = table.render(&dark(), 20, 4);
    assert_eq!(drawn(&block)[1], "  f");
    assert_eq!(table.click(block.hit_at(15, 1)), Handled::Consumed);
    assert_eq!(table.selected_key(), Some("f"));
    assert_eq!(table.click(None), Handled::Ignored);
}

#[test]
fn an_app_can_give_a_table_every_input() {
    let mut table = letters("abc");
    let hit = table.render(&dark(), 20, 5).hit_at(0, 2);
    let mouse = |kind| {
        Input::Mouse(MouseEvent {
            kind,
            column: 0,
            row: 2,
            modifiers: KeyModifiers::NONE,
            hit,
        })
    };
    let up = mouse(MouseEventKind::Up(MouseButton::Left));
    assert_eq!(table.handle_input(&up, 5), Handled::Ignored);
    let down = mouse(MouseEventKind::Down(MouseButton::Left));
    assert_eq!(table.handle_input(&down, 5), Handled::Consumed);
    assert_eq!(table.selected(), Some(1));
    let enter = Input::Key(press(KeyCode::Enter));
    let chosen = Handled::Action(TableAction::Chosen(1));
    assert_eq!(table.handle_input(&enter, 5), chosen);
    let paste = Input::Paste("a".into());
    assert_eq!(table.handle_input(&paste, 5), Handled::Ignored);
}

// Printing.

#[test]
fn a_printed_table_shows_every_row_and_no_selection() {
    assert_eq!(
        printed(&machines(), 60),
        [
            "Name           State     Memory  Region",
            "api            running  812 MiB  Oregon",
            "docs-preview   stopped        0  Paris",
            "kernel-bisect  running   12 GiB  Tokyo",
        ]
    );
    let theme = dark();
    let lines = machines().lines(&theme, 60);
    assert!(
        lines
            .iter()
            .flat_map(|line| &line.spans)
            .all(|s| s.style.bg.is_none())
    );
    let many = Table::new(["Name"]).rows((0..300).map(|n| [n.to_string()]));
    assert_eq!(printed(&many, 60).len(), 301);
}

/// What is printed stays, so nothing in it is cut.
#[test]
fn a_printed_table_wraps_long_cells() {
    let table = Table::new(["Name", "Note"]).rows([
        ["api", "restarts at night and nobody knows why"],
        ["docs", "fine"],
    ]);
    assert_eq!(
        printed(&table, 30),
        [
            "Name  Note",
            "api   restarts at night and",
            "      nobody knows why",
            "docs  fine",
        ]
    );
}

#[test]
fn a_printed_table_too_wide_for_its_columns_becomes_one_part_for_each_row() {
    assert_eq!(
        printed(&machines(), 30)[..8],
        [
            "api",
            "  State   running",
            "  Memory  812 MiB",
            "  Region  Oregon",
            "docs-preview",
            "  State   stopped",
            "  Memory  0",
            "  Region  Paris",
        ]
    );
}

#[test]
fn a_piped_table_is_plain_text() {
    use std::io::Read;
    let (mut reader, writer) = std::io::pipe().unwrap();
    let theme = dark();
    let table = machines();
    termui::term::print(&writer, ColorDepth::TrueColor, |width| {
        table.lines(&theme, width)
    })
    .unwrap();
    drop(writer);
    let mut text = String::new();
    reader.read_to_string(&mut text).unwrap();
    assert!(!text.contains('\u{1b}'), "{text:?}");
    assert!(
        text.contains("api            running  812 MiB  Oregon"),
        "{text}"
    );
    assert!(text.lines().all(|line| line.trim_end() == line), "{text:?}");
}
