//! The parts a command-line program is built from: the band, the key line,
//! steps, meters, reports, questions, and filtered rows, in the shared theme.
//! These check what a person reads and what a key does, through the public API.

use std::time::Duration;

use termui::input::{KeyCode, KeyEvent, KeyModifiers};
use termui::keys::key_line;
use termui::layout::{Block, Size, columns};
use termui::testing::{assert_fits, to_text};
use termui::text::{Color, Line, Modifier, Style};
use termui::theme::{Background, ColorDepth, Colors, Rgb, Theme, ThemeSet, Tone};
use termui::widgets::Handled;
use termui::widgets::band::Band;
use termui::widgets::choice::{Choice, ChoiceAction};
use termui::widgets::filter_list::{FilterAction, FilterList};
use termui::widgets::grid::{CellDraw, Grid};
use termui::widgets::list::{Item, Row};
use termui::widgets::meter::Meter;
use termui::widgets::report::Report;
use termui::widgets::screen::Screen;
use termui::widgets::steps::Steps;

fn graphite(depth: ColorDepth, background: Background) -> Theme {
    let spec = ThemeSet::builtin().spec("graphite").unwrap();
    spec.theme(Colors { depth, background }).unwrap()
}

fn dark() -> Theme {
    graphite(ColorDepth::TrueColor, Background::Dark)
}

fn rows(block: &Block) -> Vec<String> {
    let text = to_text(block.lines(), block.width());
    text.lines().map(str::to_owned).collect()
}

fn text(lines: &[Line], width: u16) -> Vec<String> {
    to_text(lines, width).lines().map(str::to_owned).collect()
}

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

/// The style of the first span whose text contains `part`.
fn style_of(line: &Line, part: &str) -> Style {
    line.spans
        .iter()
        .find(|span| span.content.contains(part))
        .unwrap_or_else(|| panic!("no {part:?} in {line:?}"))
        .style
        .clone()
}

const fn secs(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

// The shared theme.

#[test]
fn graphite_fills_the_selected_row_only_where_a_quiet_fill_exists() {
    assert_eq!(dark().selected.bg, Some(Color::Rgb(0x25, 0x25, 0x2b)));
    let slots = graphite(ColorDepth::Ansi16, Background::Dark);
    assert_eq!(slots.selected.bg, Some(Color::Reset));
    let none = graphite(ColorDepth::NoColor, Background::Dark);
    assert_eq!(none.selected, Style::new());
}

#[test]
fn an_app_sets_its_own_band_and_inherits_everything_else() {
    let mut themes = ThemeSet::builtin();
    let brand = "name = \"brand\"\nextends = \"graphite\"\n[gradients]\n\
                 band = { dark = [\"#6c9eff\", \"#26262c\"], ansi = \"blue\" }\n";
    themes.add_str(brand, "brand.toml").unwrap();
    let colors = Colors {
        depth: ColorDepth::TrueColor,
        background: Background::Dark,
    };
    let theme = themes.spec("brand").unwrap().theme(colors).unwrap();
    assert_eq!(
        theme.band(Tone::Calm, 0.0),
        Style::new().fg(Color::Rgb(0x6c, 0x9e, 0xff))
    );
    assert_eq!(
        theme.band(Tone::Danger, 0.0),
        dark().band(Tone::Danger, 0.0)
    );
    assert_eq!(theme.muted, dark().muted);
}

// The band.

#[test]
fn the_band_fills_the_row_between_its_title_and_place() {
    let block = Band::new("remote ssh").meta("lab1").render(&dark(), 30);
    assert_eq!(rows(&block), ["remote ssh ╱╱╱╱╱╱╱╱╱╱╱╱╱╱ lab1"]);
}

#[test]
fn a_narrow_band_drops_its_place_before_its_title() {
    let block = Band::new("remote ssh").meta("lab1").render(&dark(), 18);
    assert_eq!(rows(&block), ["remote ssh ╱╱╱╱╱╱╱"]);
}

#[test]
fn a_dangerous_band_is_red_at_every_depth_that_has_color() {
    let band = Band::new("rm").tone(Tone::Danger);
    let first = |theme: &Theme| style_of(&band.render(theme, 20).lines()[0], "╱").fg;
    assert_eq!(first(&dark()), Some(Color::Rgb(0xf2, 0x55, 0x5a)));
    let slots = graphite(ColorDepth::Ansi16, Background::Dark);
    assert_eq!(first(&slots), Some(Color::Red));
    let none = graphite(ColorDepth::NoColor, Background::Dark);
    assert_eq!(first(&none), None);
}

// The key line.

#[test]
fn the_key_line_drops_whole_keys_and_keeps_the_last() {
    let keys = [("↑↓", "move"), ("enter", "connect"), ("esc", "cancel")];
    let at = |width| rows(&key_line(&dark(), width, keys));
    assert_eq!(at(60), ["↑↓ move · enter connect · esc cancel"]);
    // The way out is last, so it stays.
    assert_eq!(at(26), ["↑↓ move · esc cancel"]);
    assert!(key_line(&dark(), 3, keys).lines()[0].spans.is_empty());
}

// Steps.

#[test]
fn steps_show_what_is_done_running_and_to_come() {
    let mut steps = Steps::new(["Clone", "Start", "Wait for SSH"], secs(0));
    steps.complete(secs(8));
    assert_eq!(steps.current(), Some(1));
    let theme = dark();
    assert_eq!(
        rows(&steps.render(&theme, 40, secs(11))),
        ["✓ Clone  8s", "✻ Start  3s", "○ Wait for SSH"]
    );
    assert!(steps.next_frame_in(&theme, secs(11)).is_some());
}

#[test]
fn finished_or_failed_steps_ask_for_no_more_frames() {
    let theme = dark();
    let mut steps = Steps::new(["Clone"], secs(0));
    steps.complete(secs(75));
    assert_eq!(steps.current(), None);
    assert_eq!(
        rows(&steps.render(&theme, 40, secs(90))),
        ["✓ Clone  1m 15s"]
    );
    assert_eq!(steps.next_frame_in(&theme, secs(90)), None);

    let mut steps = Steps::new(["Clone", "Start"], secs(0));
    steps.fail(secs(4));
    assert_eq!(
        rows(&steps.render(&theme, 40, secs(90))),
        ["✗ Clone  4s", "○ Start"]
    );
    assert_eq!(steps.next_frame_in(&theme, secs(90)), None);
    steps.complete(secs(91));
    assert_eq!(steps.current(), Some(0), "a failed step stays failed");
}

// Meters.

#[test]
fn a_meter_turns_to_a_warning_near_its_limit() {
    let theme = dark();
    let line = |used| Meter::new("CPU", used, 100.0).text("load").line(&theme, 60);
    assert_eq!(
        text(&[line(50.0)], 60),
        ["CPU  ━━━━━━━━━━━━━━──────────────  load"]
    );
    assert_eq!(style_of(&line(85.0), "━"), theme.band(Tone::Calm, 0.0));
    assert_eq!(style_of(&line(86.0), "━"), theme.warning);
}

#[test]
fn a_meter_without_room_for_its_bar_keeps_its_words_and_bad_numbers_read_empty() {
    let theme = dark();
    let line = Meter::new("CPU", 50.0, 100.0)
        .text("50% of 4")
        .line(&theme, 18);
    assert_eq!(text(&[line], 18), ["CPU  50% of 4"]);
    for (used, total) in [(f64::NAN, 1.0), (1.0, 0.0), (-3.0, 5.0)] {
        let line = Meter::new("CPU", used, total).line(&theme, 40);
        assert!(!line.to_string().contains('━'), "{used} of {total}: {line}");
    }
}

// Reports.

#[test]
fn a_report_says_what_happened_and_what_to_run_next() {
    let theme = dark();
    let done = Report::done("Started docs-preview")
        .fact("10.0.4.37")
        .fact("21s")
        .next("remote ssh docs-preview");
    assert_eq!(
        text(&done.lines(&theme, 60), 60),
        [
            "✓ Started docs-preview · 10.0.4.37 · 21s",
            "  remote ssh docs-preview"
        ]
    );
    let failed = Report::failed("Could not connect")
        .why("Port 22 did not open in 2 minutes.")
        .next("remote restart api");
    assert_eq!(
        text(&failed.lines(&theme, 24), 24),
        [
            "✗ Could not connect",
            "  Port 22 did not open",
            "  in 2 minutes.",
            "  remote restart api"
        ]
    );
}

#[test]
fn every_outcome_has_its_own_mark_without_color() {
    let theme = graphite(ColorDepth::NoColor, Background::Dark);
    let marks: Vec<String> = [
        Report::done("x"),
        Report::stopped("x"),
        Report::failed("x"),
        Report::connected("x"),
    ]
    .iter()
    .map(|report| text(&report.lines(&theme, 20), 20).join("\n"))
    .collect();
    assert_eq!(marks, ["✓ x", "! x", "✗ x", "→ x"]);
}

// Questions.

#[test]
fn an_unnumbered_question_never_answers_on_a_digit() {
    let options = vec!["Keep it".to_owned(), "Delete it".to_owned()];
    let mut ask = Choice::new("Delete?", options).numbered(false);
    assert_eq!(ask.handle(press(KeyCode::Char('2'))), Handled::Ignored);
    assert_eq!(ask.selected, 0);
    assert_eq!(
        rows(&ask.render_options(&dark(), 20)),
        ["❯ Keep it", "  Delete it"]
    );
    assert_eq!(
        ask.handle(press(KeyCode::Enter)),
        Handled::Action(ChoiceAction::Chose(0))
    );
}

fn stop_question() -> Choice {
    let answers = ["Leave it running", "Power it off"];
    let ask = Choice::new("Stop docs?", answers.map(String::from).to_vec());
    ask.note(1, "unsaved work is lost")
}

#[test]
fn an_answer_can_carry_a_quiet_note() {
    let theme = dark();
    let mut ask = stop_question();
    ask.selected = 1;
    let block = ask.render_options(&theme, 50);
    assert_eq!(
        rows(&block),
        [
            "  1. Leave it running",
            "❯ 2. Power it off  unsaved work is lost",
        ]
    );
    let line = &block.lines()[1];
    assert_eq!(style_of(line, "Power it off"), theme.accent);
    assert_eq!(style_of(line, "unsaved"), theme.muted, "also when selected");
    assert_eq!(
        block.hit_at(30, 1),
        block.hit_at(0, 1),
        "the note is clicked too"
    );
    assert_eq!(
        rows(&ask.clone().numbered(false).render_options(&theme, 50)),
        ["  Leave it running", "❯ Power it off  unsaved work is lost"]
    );
    // The answer is still only the answer.
    assert_eq!(ask.options, ["Leave it running", "Power it off"]);
    assert!(
        rows(&ask.render(&theme, 60))
            .join("\n")
            .contains("Power it off  unsaved")
    );
}

/// Without color, only its place tells a note from the answer.
#[test]
fn a_note_that_does_not_fit_goes_under_its_answer_and_further_in() {
    let theme = graphite(ColorDepth::NoColor, Background::Dark);
    let ask = stop_question();
    let draw = |ask: &Choice, width| rows(&ask.render_options(&theme, width));
    // 39 cells hold it on one row, and 38 do not.
    assert_eq!(draw(&ask, 39)[1], "  2. Power it off  unsaved work is lost");
    assert_eq!(
        draw(&ask, 38),
        [
            "❯ 1. Leave it running",
            "  2. Power it off",
            "       unsaved work is lost",
        ]
    );
    let block = ask.clone().numbered(false).render_options(&theme, 16);
    assert_eq!(
        rows(&block),
        [
            "❯ Leave it",
            "  running",
            "  Power it off",
            "    unsaved work",
            "    is lost",
        ]
    );
    assert_eq!(
        block.hit_at(0, 4),
        block.hit_at(0, 2),
        "all of it is clicked"
    );
    assert_ne!(block.hit_at(0, 4), block.hit_at(0, 0));
}

#[test]
fn notes_that_say_nothing_or_have_no_answer_are_not_drawn() {
    let theme = dark();
    let plain = Choice::new("Go?", vec!["Yes".into(), "No".into()]);
    let noted = plain.clone().note(0, "").note(7, "no such answer");
    let draw = |ask: &Choice, width| ask.render_options(&theme, width);
    for width in 1..=140 {
        assert_eq!(draw(&noted, width), draw(&plain, width));
    }
    for ask in [
        stop_question(),
        stop_question().numbered(false),
        stop_question().note(0, "数据\n漢字 and a second line"),
    ] {
        assert_fits("notes", 1..=140, |width| {
            ask.render(&theme, width).into_lines()
        });
        assert_fits("notes", 1..=140, |width| draw(&ask, width).into_lines());
    }
}

// Filtered rows.

#[test]
fn an_app_draws_its_own_columns_in_a_filtered_list() {
    let states = ["running", "running", "stopped"];
    let names = ["api", "kernel-bisect", "docs"];
    let items = names.map(|name| Row::Item(Item::new(name)));
    let mut list = FilterList::new(items.to_vec());
    for ch in "krn".chars() {
        list.handle(press(KeyCode::Char(ch)), 10);
    }
    let theme = dark();
    let block = list.render_with(&theme, 32, 10, |row, _| {
        let mut spans = row.label(&theme);
        spans.push(format!("  {}", states[row.index]).into());
        Line::from(spans)
    });
    assert_eq!(rows(&block), ["Filter: krn", "❯ kernel-bisect  running"]);
    let line = &block.lines()[1];
    assert_eq!(line.width(), 32, "the fill reaches the edge");
    assert!(line.spans.iter().all(|s| s.style.bg == theme.selected.bg));
    assert!(
        style_of(line, "k").has_modifier(Modifier::UNDERLINED),
        "the match is marked"
    );
    assert_eq!(
        list.handle(press(KeyCode::Enter), 10),
        Handled::Action(FilterAction::Chosen(1))
    );
}

#[test]
fn every_part_fits_every_width() {
    let theme = dark();
    let mut steps = Steps::new(["Clone the template", "Wait for SSH"], secs(0));
    steps.complete(secs(3700));
    let list = FilterList::new(vec![Row::Item(Item::new("kernel-bisect"))]);
    let report = Report::failed("Could not connect to 漢字-machine")
        .why("Port 22 did not open.")
        .next("remote restart");
    assert_fits("band", 1..=140, |w| {
        Band::new("remote status")
            .meta("3 running")
            .render(&theme, w)
            .into_lines()
    });
    assert_fits("keys", 9..=140, |w| {
        key_line(&theme, w, [("↑↓", "move"), ("esc", "back")]).into_lines()
    });
    assert_fits("steps", 1..=140, |w| {
        steps.render(&theme, w, secs(3701)).into_lines()
    });
    assert_fits("meter", 1..=140, |w| {
        vec![
            Meter::new("Memory", 7.4, 8.0)
                .text("7.4 of 8 GiB")
                .line(&theme, w),
        ]
    });
    assert_fits("report", 1..=140, |w| report.lines(&theme, w));
    let long = "a long row that an app did not cut for the width";
    assert_fits("rows", 1..=140, |w| {
        list.render_with(&theme, w, 5, |_, _| Line::raw(long))
            .into_lines()
    });
}

/// The README and the guide tell people to depend on the version this is.
#[test]
fn the_documents_name_this_version() {
    let version = env!("CARGO_PKG_VERSION");
    for document in [
        include_str!("../README.md"),
        include_str!("../docs/start-a-cli.md"),
    ] {
        let mut found = 0;
        for before in ["tag = \"v", "--tag v", "termui-kit/v"] {
            for after in document.split(before).skip(1) {
                assert!(after.starts_with(version), "{before}{after:.20}");
                found += 1;
            }
        }
        assert!(found > 0);
    }
    assert!(include_str!("../CHANGELOG.md").contains(&format!("\n## {version} (")));
}

#[test]
fn a_brand_color_changes_what_people_see_and_stays_readable() {
    let mut themes = ThemeSet::builtin();
    let source = "name = \"app\"\nextends = \"graphite\"\nbrand = \"#ffe9a8\"";
    themes.add_str(source, "app.toml").unwrap();
    let spec = themes.spec("app").unwrap();
    for (background, page) in [
        (Background::Dark, Rgb(0x16, 0x16, 0x1a)),
        (Background::Light, Rgb(0xfa, 0xfa, 0xfa)),
    ] {
        let theme = spec
            .theme(Colors {
                depth: ColorDepth::TrueColor,
                background,
            })
            .unwrap();
        let Some(Color::Rgb(r, g, b)) = theme.accent.fg else {
            panic!("the accent is the brand: {:?}", theme.accent)
        };
        assert!(Rgb(r, g, b).contrast(page) >= 4.5, "{background:?}");
        assert_eq!(theme.band(Tone::Calm, 0.0).fg, theme.accent.fg);
        // State keeps its own colors.
        assert_ne!(theme.error.fg, theme.accent.fg);
    }
    let few = Colors {
        depth: ColorDepth::Ansi16,
        background: Background::Dark,
    };
    assert_eq!(spec.theme(few).unwrap().accent.fg, Some(Color::Yellow));
}

#[test]
fn a_file_with_a_brand_can_still_set_its_own_band() {
    let mut themes = ThemeSet::builtin();
    let source = "name = \"app\"\nextends = \"graphite\"\nbrand = \"#ff7a45\"\n\
                  [gradients]\nband = { dark = [\"#010203\"], ansi = \"red\" }";
    themes.add_str(source, "app.toml").unwrap();
    let colors = Colors {
        depth: ColorDepth::TrueColor,
        background: Background::Dark,
    };
    let theme = themes.spec("app").unwrap().theme(colors).unwrap();
    assert_eq!(theme.band(Tone::Calm, 0.0).fg, Some(Color::Rgb(1, 2, 3)));
    let error = themes
        .add_str("name = \"bad\"\nbrand = \"orange-ish\"", "bad.toml")
        .unwrap_err();
    assert!(error.to_string().contains("brand"), "{error}");
}

#[test]
fn a_color_is_written_as_it_is_read() {
    assert_eq!(Rgb(0xff, 0x7a, 0x05).to_string(), "#ff7a05");
}

#[test]
fn a_paragraph_wraps_and_a_filled_block_covers_its_width() {
    let page = Style::new().bg(Color::Blue);
    let block = Block::text(10, "one two three", Style::new().fg(Color::Red)).filled(&page);
    assert_eq!(rows(&block), ["one two", "three"]);
    for line in block.lines() {
        assert_eq!(line.width(), 10);
        for grapheme in line.styled_graphemes(&Style::new()) {
            assert_eq!(grapheme.style.bg, Some(Color::Blue));
        }
    }
}

#[test]
fn columns_line_up_and_say_when_they_cut() {
    let line = |name: &'static str| columns([(name.into(), 8), ("ok".into(), 4)]).to_string();
    assert_eq!(line("api"), "api       ok  ");
    assert_eq!(line("kernel-bisect"), "kernel-…  ok  ");
    // A wide character counts as two.
    assert_eq!(line("数据"), "数据      ok  ");
}

#[test]
fn a_screen_keeps_its_title_and_keys_when_the_body_is_too_tall() {
    let theme = dark();
    let body = Block::from_lines(40, (0..30).map(|row| Line::raw(format!("row {row}"))));
    let screen = Screen::new(Band::new("app"))
        .body(body)
        .keys([("esc", "back")])
        .render(&theme, Size::new(40, 12));
    let drawn = rows(&screen);
    assert_eq!(drawn.len(), 11);
    assert!(drawn[0].starts_with("app "));
    assert_eq!(drawn[10], "esc back");
    assert!(drawn.contains(&"row 0".to_owned()));
}

/// With a cursor, such as a form's focus, the body scrolls to it.
#[test]
fn a_tall_body_follows_its_cursor() {
    let mut body = Block::from_lines(40, (0..30).map(|row| Line::raw(format!("row {row}"))));
    body.set_cursor(0, 25);
    let screen = Screen::new(Band::new("app"))
        .body(body)
        .render(&dark(), Size::new(40, 12));
    assert!(rows(&screen).contains(&"row 25".to_owned()));
}

#[test]
fn a_screen_can_hold_its_keys_on_one_row() {
    let draw = |body: &str| {
        Screen::new(Band::new("app"))
            .body(Block::text(40, body, Style::new()))
            .rows(6)
            .keys([("esc", "back")])
            .render(&dark(), Size::new(40, 24))
            .height()
    };
    assert_eq!(draw("one"), draw("one\ntwo\nthree"));
}

#[test]
fn progress_never_turns_to_a_warning() {
    let theme = dark();
    let bar = |meter: Meter| meter.line(&theme, 60).spans[1].style.clone();
    assert_eq!(bar(Meter::new("Memory", 99.0, 100.0)), theme.warning);
    assert_eq!(
        bar(Meter::progress("Copied", 99.0, 100.0)),
        theme.band(Tone::Calm, 0.0)
    );
}

#[test]
fn a_focused_grid_fills_its_selected_cell() {
    let theme = dark();
    let mut grid = Grid::new(1, 2);
    grid.select(0, 1);
    let filled = |grid: &Grid| {
        let block = grid.render(&theme, 30, &["row".into()], &[], 6, |_, column| {
            CellDraw::new(format!("c{column}"), Style::new())
        });
        block.lines()[1]
            .spans
            .iter()
            .filter(|span| span.style.has_modifier(Modifier::REVERSED))
            .map(|span| span.content.trim().to_owned())
            .collect::<Vec<_>>()
    };
    assert!(filled(&grid).is_empty());
    grid.focused = true;
    assert_eq!(filled(&grid), ["c1"]);
}
