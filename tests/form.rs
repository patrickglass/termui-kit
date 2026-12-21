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
