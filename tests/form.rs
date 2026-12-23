//! A form as an app uses it: keys, clicks, checks, and how it draws.
#![cfg(feature = "testing")]

use termui::input::{Input, KeyCode, KeyEvent, KeyModifiers};
use termui::layout::Size;
use termui::testing::{assert_fits, to_text};
use termui::text::Modifier;
use termui::theme::{Colors, Theme};
use termui::widgets::Handled;
use termui::widgets::band::Band;
use termui::widgets::form::{Form, FormAction};
use termui::widgets::screen::Screen;

fn sample() -> Form {
    Form::new()
        .text_field("reason", "Reason")
        .placeholder("Optional")
        .pick_one("from", "Go back to", ["an hour ago", "yesterday"])
        .check_box("copy", "Keep a copy", true)
        .slider("workers", "Workers", 1..=8, 4)
        .submit("Restore")
}

fn press(form: &mut Form, code: KeyCode) -> Handled<FormAction> {
    form.handle(KeyEvent::new(code, KeyModifiers::NONE))
}

fn type_in(form: &mut Form, text: &str) {
    for ch in text.chars() {
        press(form, KeyCode::Char(ch));
    }
}

fn text(form: &Form, width: u16) -> String {
    to_text(
        form.render(&Theme::default_for(Colors::default()), width)
            .lines(),
        width,
    )
}

#[test]
fn a_form_is_filled_in_and_submitted_with_the_keyboard_alone() {
    let mut form = sample();
    type_in(&mut form, "bad deploy");
    press(&mut form, KeyCode::Enter);
    assert_eq!(form.focused(), "from");
    // Moving along a single choice makes it.
    assert_eq!(
        press(&mut form, KeyCode::Right),
        Handled::Action(FormAction::Changed("from"))
    );
    press(&mut form, KeyCode::Tab);
    press(&mut form, KeyCode::Char(' '));
    press(&mut form, KeyCode::Enter);
    press(&mut form, KeyCode::Right);
    press(&mut form, KeyCode::Right);
    press(&mut form, KeyCode::Enter);
    assert_eq!(
        press(&mut form, KeyCode::Enter),
        Handled::Action(FormAction::Submitted)
    );
    assert_eq!(form.text("reason"), "bad deploy");
    assert_eq!(form.picked("from"), 1);
    assert!(!form.checked("copy"));
    assert_eq!(form.number("workers"), 6);
}

#[test]
fn tab_goes_around_and_shift_tab_goes_back() {
    let mut form = sample();
    press(&mut form, KeyCode::BackTab);
    assert_eq!(form.focused(), "submit");
    press(&mut form, KeyCode::Tab);
    assert_eq!(form.focused(), "reason");
    press(&mut form, KeyCode::Down);
    assert_eq!(form.focused(), "from");
}

#[test]
fn a_rule_stops_the_form_and_says_why_until_the_text_changes() {
    fn named(text: &str) -> Result<(), String> {
        if text.is_empty() {
            return Err("Give it a name".into());
        }
        Ok(())
    }
    let mut form = Form::new()
        .text_field("name", "Name")
        .valid(named)
        .check_box("public", "Public", false)
        .submit("Create");
    press(&mut form, KeyCode::BackTab);
    assert_eq!(press(&mut form, KeyCode::Enter), Handled::Consumed);
    assert_eq!(form.focused(), "name");
    assert!(
        text(&form, 40).contains("✗ Give it a name"),
        "{}",
        text(&form, 40)
    );
    type_in(&mut form, "x");
    assert!(!text(&form, 40).contains("Give it a name"));
}

#[test]
fn esc_and_shortcuts_are_left_to_the_app() {
    let mut form = sample();
    type_in(&mut form, "x");
    assert_eq!(press(&mut form, KeyCode::Esc), Handled::Ignored);
    let save = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert_eq!(form.handle(save), Handled::Ignored);
    assert_eq!(form.text("reason"), "x");
}

#[test]
fn a_paste_goes_into_the_text_field_on_one_line() {
    let mut form = sample();
    form.handle_input(&Input::Paste("two\nlines".into()));
    assert_eq!(form.text("reason"), "two lines");
}

/// Click the first cell of `label` where the form draws it.
fn click(form: &mut Form, label: &str) -> Handled<FormAction> {
    let block = form.render(&Theme::default_for(Colors::default()), 60);
    let rows = to_text(block.lines(), 60);
    let (y, x) = rows
        .lines()
        .enumerate()
        .find_map(|(y, row)| Some((y, row.find(label)?)))
        .unwrap_or_else(|| panic!("{label} in\n{rows}"));
    let x = rows.lines().nth(y).unwrap()[..x].chars().count();
    form.click(block.hit_at(x as u16, y as u16))
}

#[test]
fn a_click_acts_on_what_it_lands_on() {
    let mut form = sample();
    click(&mut form, "yesterday");
    assert_eq!((form.picked("from"), form.focused()), (1, "from"));
    click(&mut form, "Keep a copy");
    assert!(!form.checked("copy"));
    // The track's last cell is the top of the range.
    let block = form.render(&Theme::default_for(Colors::default()), 60);
    let rows = to_text(block.lines(), 60);
    let (y, row) = rows
        .lines()
        .enumerate()
        .find(|(_, row)| row.contains("Workers"))
        .unwrap();
    let end = row.chars().collect::<Vec<_>>();
    let end = end.iter().rposition(|ch| "━─●".contains(*ch)).unwrap();
    form.click(block.hit_at(end as u16, y as u16));
    assert_eq!(form.number("workers"), 8);
    assert_eq!(
        click(&mut form, "Restore"),
        Handled::Action(FormAction::Submitted)
    );
}

#[test]
fn a_secret_is_never_drawn() {
    let mut form = Form::new().secret_field("token", "Token").submit("Save");
    type_in(&mut form, "hunter2");
    assert!(text(&form, 40).contains("•••••••"));
    press(&mut form, KeyCode::Tab);
    assert!(text(&form, 40).contains("•••••••"));
    assert!(!text(&form, 40).contains("hunter2"));
    assert_eq!(form.text("token"), "hunter2");
    assert!(!format!("{form:?}").contains("hunter2"));
}

#[test]
fn a_form_fits_every_width() {
    let theme = Theme::default_for(Colors::default());
    let mut form = sample();
    type_in(
        &mut form,
        "a reason that is longer than a narrow terminal has room for",
    );
    form.set_error("reason", "Too long for the people who read it");
    assert_fits("form", 1..=140, |width| {
        form.render(&theme, width).into_lines()
    });
}

/// The end being typed stays in view.
#[test]
fn long_text_scrolls_sideways_in_one_row() {
    let mut form = Form::new().text_field("path", "Path");
    type_in(&mut form, "/a/long/path/that/goes/on/to/the/end");
    let drawn = text(&form, 20);
    assert_eq!(drawn.lines().count(), 3, "{drawn}");
    assert!(drawn.contains("the/end"), "{drawn}");
}

#[test]
fn a_focused_button_is_filled_and_an_unfocused_one_is_not() {
    let theme = Theme::default_for(Colors::default());
    let filled = |form: &Form| {
        let block = form.render(&theme, 40);
        let last = block.lines().last().unwrap().clone();
        last.spans
            .iter()
            .any(|span| span.style.has_modifier(Modifier::REVERSED))
    };
    let mut form = sample();
    assert!(!filled(&form));
    press(&mut form, KeyCode::BackTab);
    assert!(filled(&form));
}

/// Only text takes the terminal's cursor; a short screen still follows the rest.
#[test]
fn a_short_screen_follows_the_field_with_the_keyboard() {
    let theme = Theme::default_for(Colors::default());
    let mut form = sample();
    let size = Size::new(40, 10);
    let draw = |form: &Form| {
        Screen::new(Band::new("app"))
            .body(form.render(&theme, 40))
            .keys([("esc", "back")])
            .render(&theme, size)
    };
    assert!(draw(&form).cursor().is_some());
    press(&mut form, KeyCode::BackTab);
    let screen = draw(&form);
    assert_eq!(screen.cursor(), None);
    let shown = to_text(screen.lines(), 40);
    assert!(
        shown.contains("Restore") && shown.contains("esc back"),
        "{shown}"
    );
}

fn sized() -> Form {
    Form::new()
        .text_field("name", "Name")
        .number_field("cores", "Cores", 1..=64)
        .placeholder("Default")
        .number_field("memory", "Memory (GiB)", 1..=60)
        .step(8)
        .value("10")
        .submit("Create")
}

const CHANGED: Handled<FormAction> = Handled::Action(FormAction::Changed("n"));

/// One number field with the keyboard.
fn number(range: std::ops::RangeInclusive<u32>, step: u32, value: &str) -> Form {
    Form::new()
        .number_field("n", "Number", range)
        .step(step)
        .value(value)
}

#[test]
fn a_number_field_takes_digits_and_nothing_else() {
    let mut form = number(1..=500, 1, "");
    assert_eq!((form.text("n"), form.amount("n")), ("", None));
    assert_eq!(press(&mut form, KeyCode::Char('4')), CHANGED);
    for ch in ['x', '-', '.', ' ', '٣'] {
        assert_eq!(press(&mut form, KeyCode::Char(ch)), Handled::Consumed);
    }
    assert_eq!(press(&mut form, KeyCode::Char('2')), CHANGED);
    assert_eq!((form.text("n"), form.amount("n")), ("42", Some(42)));
    for modifiers in [KeyModifiers::ALT, KeyModifiers::CONTROL] {
        let key = KeyEvent::new(KeyCode::Char('7'), modifiers);
        assert_eq!(form.handle(key), Handled::Ignored);
    }
    assert_eq!(press(&mut form, KeyCode::Esc), Handled::Ignored);
    // No more digits than the range's end has.
    press(&mut form, KeyCode::Char('0'));
    assert_eq!(press(&mut form, KeyCode::Char('0')), Handled::Consumed);
    assert_eq!(form.text("n"), "420");
}

#[test]
fn a_number_field_takes_a_paste_only_when_all_of_it_is_a_number() {
    let mut form = number(0..=500, 1, "7");
    for text in ["", " \n", "12 GB", "-5", "1.5", "1 2", "1234"] {
        assert_eq!(form.paste(text), Handled::Consumed, "{text:?}");
        assert_eq!(form.text("n"), "7");
    }
    assert_eq!(form.paste(" 12\n"), CHANGED);
    assert_eq!(form.text("n"), "12");
    assert_eq!(form.paste("3"), CHANGED);
    assert_eq!(form.text("n"), "123");
    assert_eq!(form.paste("4"), Handled::Consumed);
}

#[test]
fn arrows_step_a_number_and_stop_at_the_ends_of_its_range() {
    let mut form = number(1..=3, 0, "2");
    assert_eq!(press(&mut form, KeyCode::Up), CHANGED);
    assert_eq!(press(&mut form, KeyCode::Up), Handled::Consumed);
    assert_eq!(form.amount("n"), Some(3));
    press(&mut form, KeyCode::Down);
    press(&mut form, KeyCode::Down);
    assert_eq!(press(&mut form, KeyCode::Down), Handled::Consumed);
    assert_eq!((form.amount("n"), form.focused()), (Some(1), "n"));
}

#[test]
fn a_bigger_step_goes_to_its_next_multiple() {
    for (from, key, to) in [
        ("10", KeyCode::Up, 16),
        ("10", KeyCode::Down, 8),
        ("16", KeyCode::Up, 24),
        ("16", KeyCode::Down, 8),
        ("8", KeyCode::Down, 4),
        ("4", KeyCode::Up, 8),
        ("96", KeyCode::Up, 100),
        ("100", KeyCode::Down, 96),
        ("10", KeyCode::PageUp, 88),
        ("90", KeyCode::PageDown, 16),
        ("50", KeyCode::PageUp, 100),
        ("50", KeyCode::PageDown, 4),
        // Typed past the end, an arrow brings it back.
        ("999", KeyCode::Down, 100),
        ("1", KeyCode::Up, 8),
    ] {
        let mut form = number(4..=100, 8, from);
        assert_eq!(press(&mut form, key), CHANGED, "{from} {key:?}");
        assert_eq!(form.amount("n"), Some(to), "{from} {key:?}");
    }
}

#[test]
fn an_empty_number_starts_at_the_first_value_the_arrows_reach() {
    for (range, step, first) in [
        (1..=64, 1, 1),
        (0..=64, 8, 0),
        (4..=64, 8, 8),
        (8..=64, 8, 8),
        (3..=5, 8, 3),
    ] {
        for key in [KeyCode::Up, KeyCode::Down, KeyCode::PageUp] {
            let mut form = number(range.clone(), step, "");
            assert_eq!(press(&mut form, key), CHANGED);
            assert_eq!(form.amount("n"), Some(first), "{range:?} by {step}");
        }
    }
}

#[test]
fn the_widest_range_never_overflows() {
    let mut form = number(0..=u32::MAX, u32::MAX, "4294967295");
    for key in [KeyCode::Up, KeyCode::PageUp] {
        assert_eq!(press(&mut form, key), Handled::Consumed);
    }
    type_in(&mut form, "99999999999999999999");
    assert_eq!((form.text("n"), form.amount("n")), ("9999999999", None));
    assert_eq!(press(&mut form, KeyCode::Enter), Handled::Consumed);
    assert!(text(&form, 40).contains("✗ Use 0–4294967295"));
    press(&mut form, KeyCode::PageUp);
    assert_eq!(form.amount("n"), Some(u32::MAX));
    press(&mut form, KeyCode::PageDown);
    assert_eq!(form.amount("n"), Some(0));
    // A backward range is read forward rather than panicking.
    #[expect(clippy::reversed_empty_ranges, reason = "the mistake under test")]
    let mut form = number(9..=2, 1, "");
    press(&mut form, KeyCode::Up);
    assert_eq!(form.amount("n"), Some(2));
}

#[test]
fn typing_replaces_a_number_that_just_took_the_keyboard_or_was_stepped() {
    let mut form = sized();
    for code in [KeyCode::Enter, KeyCode::Tab] {
        press(&mut form, code);
    }
    assert_eq!(form.focused(), "memory");
    type_in(&mut form, "24");
    assert_eq!(form.text("memory"), "24");
    press(&mut form, KeyCode::Up);
    type_in(&mut form, "5");
    assert_eq!(form.text("memory"), "5");

    form.focus_on("cores");
    form.focus_on("memory");
    form.paste("6");
    assert_eq!(form.text("memory"), "6");
    form.focus_on("cores");
    click(&mut form, "6 ");
    type_in(&mut form, "7");
    assert_eq!((form.text("memory"), form.focused()), ("7", "memory"));
}

#[test]
fn editing_or_moving_the_cursor_first_keeps_the_number() {
    for (keys, then) in [
        (vec![KeyCode::Left], "192"),
        (vec![KeyCode::Right], "129"),
        (vec![KeyCode::End], "129"),
        (vec![KeyCode::Home], "912"),
        (vec![KeyCode::Backspace], "19"),
        (vec![KeyCode::Home, KeyCode::Delete], "92"),
    ] {
        let mut form = number(1..=999, 1, "12");
        for key in &keys {
            press(&mut form, *key);
        }
        type_in(&mut form, "9");
        assert_eq!(form.text("n"), then, "{keys:?}");
    }
}

#[test]
fn a_stepped_number_keeps_the_cursor_at_its_end() {
    let theme = Theme::default_for(Colors::default());
    let mut form = number(1..=64, 1, "9");
    press(&mut form, KeyCode::Home);
    press(&mut form, KeyCode::Up);
    let cursor = form.render(&theme, 24).cursor().unwrap();
    assert_eq!((cursor.x, cursor.y), (4, 1));
}

#[test]
fn a_number_outside_its_range_is_refused_when_the_form_is_submitted() {
    fn even(text: &str) -> Result<(), String> {
        if text.is_empty() {
            return Err("Say how many".into());
        }
        if text.ends_with(['1', '3', '5', '7', '9']) {
            return Err("Use an even number".into());
        }
        Ok(())
    }
    let mut form = Form::new()
        .number_field("cores", "Cores", 2..=64)
        .valid(even)
        .number_field("disk", "Disk", 1..=9)
        .submit("Create");
    let submit = |form: &mut Form| {
        form.focus_on("submit");
        press(form, KeyCode::Enter)
    };
    assert_eq!(submit(&mut form), Handled::Consumed);
    assert_eq!(form.focused(), "cores");
    assert!(text(&form, 30).contains("✗ Say how many"));
    for (typed, error) in [("99", "✗ Use 2–64"), ("7", "✗ Use an even number")] {
        form.set_text("cores", typed);
        assert_eq!(submit(&mut form), Handled::Consumed);
        assert!(text(&form, 30).contains(error), "{}", text(&form, 30));
    }
    // The error goes when the number changes, and an empty one is fine
    // without a rule.
    press(&mut form, KeyCode::Up);
    assert!(!text(&form, 30).contains('✗'));
    assert_eq!(
        submit(&mut form),
        Handled::Action(FormAction::Submitted),
        "{}",
        text(&form, 30)
    );
}

#[test]
fn an_app_can_set_a_number_but_only_to_one() {
    let mut form = number(1..=64, 1, "8");
    form.set_text("n", " 12 ");
    assert_eq!(form.amount("n"), Some(12));
    for refused in ["lots", "1234"] {
        form.set_text("n", refused);
        assert_eq!(form.amount("n"), Some(12));
    }
    form.set_text("n", "");
    assert_eq!(form.amount("n"), None);
}

#[test]
fn a_number_field_is_a_box_with_arrows_at_its_right_edge() {
    let theme = Theme::default_for(Colors::default());
    let mut form = sized();
    assert_eq!(
        text(&form, 24).lines().skip(4).take(7).collect::<Vec<_>>(),
        [
            "╭ Cores ───────────────╮",
            "│ Default          ▴ ▾ │",
            "╰──────────────────────╯",
            "",
            "╭ Memory (GiB) ────────╮",
            "│ 10               ▴ ▾ │",
            "╰──────────────────────╯",
        ]
    );
    let style = |form: &Form, glyph: &str| {
        let block = form.render(&theme, 24);
        let spans = &block.lines()[5].spans;
        let span = spans.iter().find(|span| span.content.contains(glyph));
        span.unwrap().style.clone()
    };
    assert_eq!(style(&form, "▴"), theme.muted);
    assert_eq!(style(&form, "Default"), theme.muted);
    form.focus_on("cores");
    assert_eq!(style(&form, "▴"), theme.accent);
    assert_eq!(style(&form, "▾"), theme.accent);
    assert_eq!(form.keys(), [("↑↓", "change"), ("tab", "next")]);
}

#[test]
fn a_narrow_number_field_drops_its_arrows_before_it_cuts_anything() {
    let form = |placeholder: &str| {
        Form::new()
            .number_field("n", "CPU", 1..=64)
            .placeholder(placeholder)
    };
    let row = |form: &Form, width| text(form, width).lines().nth(1).unwrap().to_owned();
    for (placeholder, width, drawn) in [
        ("Standard", 12, "│ Standard │"),
        ("Standard", 15, "│ Standard    │"),
        ("Standard", 16, "│ Standard ▴ ▾ │"),
        ("", 12, "│      ▴ ▾ │"),
        ("", 10, "│        │"),
    ] {
        let mut form = form(placeholder);
        assert_eq!(row(&form, width), drawn);
        // Room for two digits and the cursor, so a value moves nothing.
        type_in(&mut form, "64");
        assert_eq!(row(&form, width).contains('▴'), drawn.contains('▴'));
        assert!(row(&form, width).starts_with("│ 64"));
    }
}

/// An app finds a box by the region that covers all of it.
#[test]
fn the_whole_number_box_and_each_arrow_can_be_clicked() {
    let theme = Theme::default_for(Colors::default());
    let mut form = sized();
    let block = form.render(&theme, 24);
    let boxes: Vec<_> = block
        .hits()
        .iter()
        .map(|hit| hit.area)
        .filter(|area| area.width == 24 && area.height == 3)
        .map(|area| (area.x, area.y))
        .collect();
    assert_eq!(boxes, [(0, 0), (0, 4), (0, 8)]);
    let corner = block.hit_at(0, 8);
    for (x, y) in [(23, 10), (10, 9), (22, 9), (19, 8)] {
        assert_eq!(block.hit_at(x, y), corner, "{x},{y}");
    }

    let up = block.hit_at(19, 9);
    let down = block.hit_at(21, 9);
    let memory = || Handled::Action(FormAction::Changed("memory"));
    assert_eq!(form.click(up), memory());
    assert_eq!(
        (form.amount("memory"), form.focused()),
        (Some(16), "memory")
    );
    form.focus_on("name");
    assert_eq!(form.click(down), memory());
    assert_eq!((form.amount("memory"), form.focused()), (Some(8), "memory"));
    form.focus_on("name");
    assert_eq!(form.click(corner), Handled::Consumed);
    assert_eq!((form.amount("memory"), form.focused()), (Some(8), "memory"));
    form.set_text("memory", "60");
    assert_eq!(form.click(up), Handled::Consumed);
}

#[test]
fn number_fields_fit_every_width() {
    let theme = Theme::default_for(Colors::default());
    for name in ["cores", "memory", "submit"] {
        let mut form = sized();
        form.set_error("memory", "Use 1–60");
        form.focus_on(name);
        assert_fits("number fields", 1..=140, |width| {
            form.render(&theme, width).into_lines()
        });
    }
    let form = number(0..=u32::MAX, 1, "4294967295");
    assert_fits("a long number", 1..=140, |width| {
        form.render(&theme, width).into_lines()
    });
}
