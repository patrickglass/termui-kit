//! A form: named fields in tab order, with the keyboard on one of them. It
//! moves the focus, routes keys, pastes, and clicks, checks the text, and draws
//! everything, so an app only says what the fields are and reads them at the
//! end.
//!
//! ```
//! use termui::widgets::Handled;
//! use termui::widgets::form::{Form, FormAction};
//! # use termui::input::{KeyCode, KeyEvent, KeyModifiers};
//!
//! let mut form = Form::new()
//!     .text_field("name", "Name")
//!     .placeholder("my-service")
//!     .pick_one("region", "Region", ["Oregon", "Frankfurt"])
//!     .number_field("memory", "Memory (GiB)", 1..=64)
//!     .placeholder("Default")
//!     .check_box("public", "Reachable from the internet", false)
//!     .slider("copies", "Copies", 1..=5, 2)
//!     .submit("Create");
//! # let key = KeyEvent::new(KeyCode::BackTab, KeyModifiers::NONE);
//! # form.handle(key);
//! # let key = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
//! if form.handle(key) == Handled::Action(FormAction::Submitted) {
//!     let (name, region) = (form.text("name"), form.picked("region"));
//!     let memory = form.amount("memory"); // None when left empty
//!     # assert_eq!((name, region, memory), ("", 0, None));
//! }
//! ```
//!
//! Enter goes to the next field and presses the button. Up and Down step a
//! number field, and leave a field that has no use for them. Esc and anything
//! else a field has no use for are [`Handled::Ignored`], for the app.

use std::ops::RangeInclusive;

use crate::input::{Input, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crate::input::{MouseButton, MouseEventKind};
use crate::layout::{Block, HitId};
use crate::theme::Theme;
use crate::widgets::Handled;
use crate::widgets::controls::{Button, ButtonVariant, CheckBox, Slider};
use crate::widgets::field::{Field, FieldKind};
use crate::widgets::number::{NUMBER_KEY, NumberInput};
use crate::widgets::picker::Picker;
use crate::widgets::text_input::TextInput;

/// The hit key of a field. Pass the hit to [`Form::click`].
pub const FORM_KEY: &str = "form";
/// The name of the button, for [`Form::focused`] and [`Form::focus_on`].
pub const SUBMIT: &str = "submit";

/// Checks a text or number field. The error says what to type, and is drawn
/// under it.
pub type Rule = fn(&str) -> Result<(), String>;

/// What a form reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormAction {
    /// The field with this name has a new value.
    Changed(&'static str),
    /// The button was pressed and every rule passed.
    Submitted,
}

/// Named fields in tab order. Builders add a field after the last one.
///
/// Reading or setting a field panics when the form has no field of that name
/// and kind, since that is a mistake in the program.
#[derive(Debug, Clone, Default)]
pub struct Form {
    fields: Vec<Entry>,
    focus: usize,
}

#[derive(Debug, Clone)]
struct Entry {
    name: &'static str,
    control: Control,
    error: Option<String>,
}

#[derive(Debug, Clone)]
enum Control {
    Text {
        label: String,
        kind: FieldKind,
        input: Box<TextInput>,
        rule: Option<Rule>,
    },
    Number {
        input: Box<NumberInput>,
        rule: Option<Rule>,
    },
    Pick(Picker),
    Check(CheckBox),
    Slider(Slider),
    Submit(Button),
}

/// Sliders stop here; a longer track is not easier to set.
const SLIDER_WIDTH: u16 = 56;

impl Form {
    /// A form with no fields.
    pub fn new() -> Self {
        Self::default()
    }

    fn with(mut self, name: &'static str, control: Control) -> Self {
        self.fields.push(Entry {
            name,
            control,
            error: None,
        });
        self
    }

    /// Add one line of text.
    #[must_use]
    pub fn text_field(self, name: &'static str, label: impl Into<String>) -> Self {
        let control = Control::Text {
            label: label.into(),
            kind: FieldKind::Text,
            input: Box::new(TextInput::single_line()),
            rule: None,
        };
        self.with(name, control)
    }

    /// Add one line of text that is drawn as bullets, such as a password.
    #[must_use]
    pub fn secret_field(self, name: &'static str, label: impl Into<String>) -> Self {
        let control = Control::Text {
            label: label.into(),
            kind: FieldKind::Secret,
            input: Box::new(TextInput::secret()),
            rule: None,
        };
        self.with(name, control)
    }

    /// Add a whole number in `range`, empty at first. It takes only digits, and
    /// Up and Down step it. A number outside the range is refused when the form
    /// is submitted; an empty field is not, unless a rule says so.
    #[must_use]
    pub fn number_field(
        self,
        name: &'static str,
        label: impl Into<String>,
        range: RangeInclusive<u32>,
    ) -> Self {
        let control = Control::Number {
            input: Box::new(NumberInput::new(label, range)),
            rule: None,
        };
        self.with(name, control)
    }

    /// Add a choice of one option, the first to begin with. Moving along the
    /// options chooses.
    #[must_use]
    pub fn pick_one<O: Into<String>>(
        self,
        name: &'static str,
        label: impl Into<String>,
        options: impl IntoIterator<Item = O>,
    ) -> Self {
        let options = options.into_iter().map(Into::into).collect();
        let picker = Picker::new(label, options, false).with_chosen(&[0]);
        self.with(name, Control::Pick(picker))
    }

    /// Add a choice of any number of options, none to begin with. Space
    /// chooses.
    #[must_use]
    pub fn pick_many<O: Into<String>>(
        self,
        name: &'static str,
        label: impl Into<String>,
        options: impl IntoIterator<Item = O>,
    ) -> Self {
        let options = options.into_iter().map(Into::into).collect();
        self.with(name, Control::Pick(Picker::new(label, options, true)))
    }

    /// Add a check box.
    #[must_use]
    pub fn check_box(self, name: &'static str, label: impl Into<String>, checked: bool) -> Self {
        self.with(name, Control::Check(CheckBox::new(label, checked)))
    }

    /// Add a slider over whole numbers.
    #[must_use]
    pub fn slider(
        self,
        name: &'static str,
        label: impl Into<String>,
        range: RangeInclusive<i32>,
        value: i32,
    ) -> Self {
        let (low, high) = (f64::from(*range.start()), f64::from(*range.end()));
        let mut slider = Slider::new(label, low, high, f64::from(value));
        slider.steps = Some(range.start().abs_diff(*range.end()));
        self.with(name, Control::Slider(slider))
    }

    /// Add the button that submits the form, last. A form without one is
    /// submitted by Enter in its last field.
    #[must_use]
    pub fn submit(self, label: impl Into<String>) -> Self {
        let button = Button::new(label).variant(ButtonVariant::Primary);
        self.with(SUBMIT, Control::Submit(button))
    }

    /// Shown in the text or number field just added while it is empty.
    #[must_use]
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        match self.last() {
            Some(Control::Text { input, .. }) => input.placeholder = text.into(),
            Some(Control::Number { input, .. }) => input.placeholder = text.into(),
            _ => {}
        }
        self
    }

    /// Start the text or number field just added with `text`.
    #[must_use]
    pub fn value(mut self, text: &str) -> Self {
        match self.last() {
            Some(Control::Text { input, .. }) => input.set_text(text),
            Some(Control::Number { input, .. }) => input.set_text(text),
            _ => {}
        }
        self
    }

    /// Set how far an arrow moves the number field just added: to the next
    /// multiple of `n`. It is 1 to begin with, and 0 counts as 1.
    #[must_use]
    pub fn step(mut self, n: u32) -> Self {
        if let Some(Control::Number { input, .. }) = self.last() {
            input.set_step(n);
        }
        self
    }

    /// Check the text or number field just added when the form is submitted. A
    /// number is checked against its range first.
    #[must_use]
    pub fn valid(mut self, check: Rule) -> Self {
        if let Some(Control::Text { rule, .. } | Control::Number { rule, .. }) = self.last() {
            *rule = Some(check);
        }
        self
    }

    fn last(&mut self) -> Option<&mut Control> {
        self.fields.last_mut().map(|entry| &mut entry.control)
    }

    /// The text in a text or secret field, or the digits in a number field.
    pub fn text(&self, name: &str) -> &str {
        match self.control(name) {
            Control::Text { input, .. } => input.text(),
            Control::Number { input, .. } => input.text(),
            _ => panic!("the form field {name:?} holds no text"),
        }
    }

    /// The index of the chosen option of a `pick_one`.
    pub fn picked(&self, name: &str) -> usize {
        self.picked_all(name).first().copied().unwrap_or(0)
    }

    /// The indexes of the chosen options of a `pick_many`.
    pub fn picked_all(&self, name: &str) -> Vec<usize> {
        match self.control(name) {
            Control::Pick(picker) => picker.chosen_indexes(),
            _ => panic!("the form field {name:?} has no options"),
        }
    }

    /// Whether a check box is ticked.
    pub fn checked(&self, name: &str) -> bool {
        match self.control(name) {
            Control::Check(check) => check.checked,
            _ => panic!("the form field {name:?} is not a check box"),
        }
    }

    /// The number in a number field, or `None` when it is empty. Until the form
    /// is submitted it may be outside the range, and is `None` when it is too
    /// large for a `u32`.
    pub fn amount(&self, name: &str) -> Option<u32> {
        match self.control(name) {
            Control::Number { input, .. } => input.value(),
            _ => panic!("the form field {name:?} is not a number field"),
        }
    }

    /// Where a slider is. [`amount`](Self::amount) reads a number field.
    pub fn number(&self, name: &str) -> i32 {
        match self.control(name) {
            Control::Slider(slider) => slider.shown_value().round() as i32,
            _ => panic!("the form field {name:?} is not a slider"),
        }
    }

    /// Replace the text in a text or secret field, or the number in a number
    /// field, which ignores text that is not a whole number.
    pub fn set_text(&mut self, name: &str, text: &str) {
        let entry = self.entry(name);
        entry.error = None;
        match &mut entry.control {
            Control::Text { input, .. } => input.set_text(text),
            Control::Number { input, .. } => input.set_text(text),
            _ => panic!("the form field {name:?} holds no text"),
        }
    }

    /// Choose only the option at `index`, or none when there is no such
    /// option.
    pub fn set_picked(&mut self, name: &str, index: Option<usize>) {
        match &mut self.entry(name).control {
            Control::Pick(picker) => {
                for (at, chosen) in picker.chosen.iter_mut().enumerate() {
                    *chosen = Some(at) == index;
                }
                picker.cursor = index.unwrap_or(0);
            }
            _ => panic!("the form field {name:?} has no options"),
        }
    }

    /// Say what is wrong with a field, such as an answer from a server. It goes
    /// away when the field changes.
    pub fn set_error(&mut self, name: &str, error: impl Into<String>) {
        self.entry(name).error = Some(error.into());
    }

    fn position(&self, name: &str) -> usize {
        self.fields
            .iter()
            .position(|entry| entry.name == name)
            .unwrap_or_else(|| panic!("the form has no field {name:?}"))
    }

    fn control(&self, name: &str) -> &Control {
        &self.fields[self.position(name)].control
    }

    fn entry(&mut self, name: &str) -> &mut Entry {
        let at = self.position(name);
        &mut self.fields[at]
    }

    /// The name of the field with the keyboard, or an empty string when the
    /// form has no fields.
    pub fn focused(&self) -> &'static str {
        self.fields.get(self.focus).map_or("", |entry| entry.name)
    }

    /// Give the keyboard to a field.
    pub fn focus_on(&mut self, name: &str) {
        self.focus_at(self.position(name));
    }

    fn focus_at(&mut self, at: usize) {
        if at == self.focus {
            return;
        }
        self.focus = at;
        if let Some(Control::Number { input, .. }) =
            self.fields.get_mut(at).map(|entry| &mut entry.control)
        {
            input.replace_next();
        }
    }

    /// Handle whatever arrived: a key, a paste, or a click.
    pub fn handle_input(&mut self, input: &Input) -> Handled<FormAction> {
        match input {
            Input::Key(key) => self.handle(*key),
            Input::Paste(text) => self.paste(text),
            Input::Mouse(mouse) if mouse.kind == MouseEventKind::Down(MouseButton::Left) => {
                self.click(mouse.hit)
            }
            _ => Handled::Ignored,
        }
    }

    /// Handle a key. Tab and Shift+Tab go around the fields; Up and Down do too
    /// where a field has no use for them.
    pub fn handle(&mut self, key: KeyEvent) -> Handled<FormAction> {
        let Some(entry) = self.fields.get_mut(self.focus) else {
            return Handled::Ignored;
        };
        if key.kind == KeyEventKind::Release {
            return Handled::Ignored;
        }
        let name = entry.name;
        let plain = |code| key.is(code, KeyModifiers::NONE);
        if key.code == KeyCode::Tab {
            return self.move_focus(1);
        }
        if key.code == KeyCode::BackTab {
            return self.move_focus(-1);
        }
        if plain(KeyCode::Enter) {
            let last = self.focus + 1 == self.fields.len();
            return if last {
                self.finish()
            } else {
                self.move_focus(1)
            };
        }
        let handled = match &mut entry.control {
            Control::Text { input, .. } => {
                let before = input.text().to_owned();
                match input.handle(&key) {
                    Handled::Ignored => Handled::Ignored,
                    _ if input.text() == before => Handled::Consumed,
                    _ => Handled::Action(()),
                }
            }
            Control::Number { input, .. } => input.handle(key).map(|_| ()),
            Control::Pick(picker) => match picker.handle(key) {
                Handled::Consumed if !picker.multiple => picker.pick(picker.cursor).map(|_| ()),
                other => other.map(|_| ()),
            },
            Control::Check(check) => check.handle(key).map(|_| ()),
            Control::Slider(slider) => slider.handle(key).map(|_| ()),
            Control::Submit(button) => {
                if button.handle(key).used() {
                    return self.finish();
                }
                Handled::Ignored
            }
        };
        match handled {
            Handled::Action(()) => self.changed(name),
            Handled::Consumed => Handled::Consumed,
            Handled::Ignored if plain(KeyCode::Down) => self.move_focus(1),
            Handled::Ignored if plain(KeyCode::Up) => self.move_focus(-1),
            Handled::Ignored => Handled::Ignored,
        }
    }

    /// Put pasted text in the text or number field with the keyboard. A number
    /// field takes only a whole number.
    pub fn paste(&mut self, text: &str) -> Handled<FormAction> {
        let Some(entry) = self.fields.get_mut(self.focus) else {
            return Handled::Ignored;
        };
        let name = entry.name;
        match &mut entry.control {
            Control::Text { input, .. } => input.insert(text),
            Control::Number { input, .. } => {
                if !matches!(input.paste(text), Handled::Action(_)) {
                    return Handled::Consumed;
                }
            }
            _ => return Handled::Ignored,
        }
        self.changed(name)
    }

    /// Handle a click on what the form drew: it takes the keyboard there, and
    /// does what the thing under it does.
    pub fn click(&mut self, hit: Option<HitId>) -> Handled<FormAction> {
        let Some((at, inner)) = hit.and_then(split) else {
            return Handled::Ignored;
        };
        if at >= self.fields.len() {
            return Handled::Ignored;
        }
        self.focus_at(at);
        let entry = &mut self.fields[at];
        let name = entry.name;
        let hit = |key| Some(HitId::new(key, inner));
        let handled = match &mut entry.control {
            Control::Text { .. } => Handled::Consumed,
            Control::Number { input, .. } => input.click(hit(NUMBER_KEY)).map(|_| ()),
            Control::Pick(picker) => picker
                .click(hit(crate::widgets::picker::PICKER_OPTION_KEY))
                .map(|_| ()),
            Control::Check(check) => check
                .click(hit(crate::widgets::controls::CHECKBOX_KEY))
                .map(|_| ()),
            Control::Slider(slider) => slider
                .click(hit(crate::widgets::controls::SLIDER_KEY))
                .map(|_| ()),
            Control::Submit(_) => return self.finish(),
        };
        match handled {
            Handled::Action(()) => self.changed(name),
            _ => Handled::Consumed,
        }
    }

    fn move_focus(&mut self, by: isize) -> Handled<FormAction> {
        let count = self.fields.len() as isize;
        self.focus_at((self.focus as isize + by).rem_euclid(count) as usize);
        Handled::Consumed
    }

    fn changed(&mut self, name: &'static str) -> Handled<FormAction> {
        self.entry(name).error = None;
        Handled::Action(FormAction::Changed(name))
    }

    /// Check every number's range and every rule. The first field that fails one gets the keyboard.
    fn finish(&mut self) -> Handled<FormAction> {
        let mut failed = None;
        for (at, entry) in self.fields.iter_mut().enumerate() {
            let checked = match &entry.control {
                Control::Text {
                    input,
                    rule: Some(rule),
                    ..
                } => rule(input.text()),
                Control::Number { input, rule } => input
                    .check()
                    .and_then(|()| rule.map_or(Ok(()), |rule| rule(input.text()))),
                _ => continue,
            };
            entry.error = checked.err();
            if entry.error.is_some() && failed.is_none() {
                failed = Some(at);
            }
        }
        if let Some(at) = failed {
            self.focus_at(at);
            return Handled::Consumed;
        }
        Handled::Action(FormAction::Submitted)
    }

    /// The keys that work in the field with the keyboard, for a key line.
    pub fn keys(&self) -> Vec<(&'static str, &'static str)> {
        let next = ("tab", "next");
        match self.fields.get(self.focus).map(|entry| &entry.control) {
            Some(Control::Text { .. }) => vec![next],
            Some(Control::Number { .. }) => vec![("↑↓", "change"), next],
            Some(Control::Pick(picker)) if picker.multiple => {
                vec![("←→", "move"), ("space", "choose"), next]
            }
            Some(Control::Pick(_)) => vec![("←→", "choose"), next],
            Some(Control::Check(_)) => vec![("space", "switch"), next],
            Some(Control::Slider(_)) => vec![("←→", "change"), next],
            Some(Control::Submit(_)) => vec![("enter", "go"), next],
            None => Vec::new(),
        }
    }

    /// The fields one under another, in `width` cells. The block marks
    /// the field with the keyboard, so a [`Screen`](crate::widgets::screen::Screen)
    /// that is too short scrolls to it.
    pub fn render(&self, theme: &Theme, width: u16) -> Block {
        let mut form = Block::new(width);
        let mut compact = false;
        for (at, entry) in self.fields.iter().enumerate() {
            // Check boxes and sliders are single rows and sit together.
            let single = matches!(entry.control, Control::Check(_) | Control::Slider(_));
            if at > 0 && !(single && compact) {
                form.push("");
            }
            compact = single;
            let focused = at == self.focus;
            let mut block = entry.render(theme, width, focused);
            if focused && block.cursor().is_none() {
                block.set_focus_row(block.height().saturating_sub(1));
            }
            form.append(block.map_hits(|hit| join(at, hit.index)));
        }
        form
    }
}

impl Entry {
    fn render(&self, theme: &Theme, width: u16, focused: bool) -> Block {
        let mut block = match &self.control {
            Control::Text {
                label, kind, input, ..
            } => {
                let mut field = Field::new(label.clone(), "").kind(*kind);
                field.focused = focused;
                field.error.clone_from(&self.error);
                return field
                    .render_input(input, theme, width)
                    .clickable(HitId::new(FORM_KEY, 0));
            }
            Control::Number { input, .. } => {
                let mut input = input.clone();
                input.focused = focused;
                input.error.clone_from(&self.error);
                return input.render(theme, width);
            }
            Control::Pick(picker) => {
                let mut picker = picker.clone();
                picker.focused = focused;
                picker.render(theme, width)
            }
            Control::Check(check) => {
                let mut check = check.clone();
                check.focused = focused;
                check.render(theme, width)
            }
            Control::Slider(slider) => {
                let mut slider = slider.clone();
                slider.focused = focused;
                slider.render(theme, width.min(SLIDER_WIDTH))
            }
            Control::Submit(button) => {
                let mut button = button.clone();
                button.focused = focused;
                button.render(theme, width)
            }
        };
        if let Some(error) = &self.error {
            let mut below = Block::new(width);
            below.append(block);
            below.append(Block::text(
                width,
                format!("{} {error}", theme.glyphs.cross),
                &theme.error,
            ));
            block = below;
        }
        block
    }
}

/// A region's index holds the field and the region's own index inside it. A
/// slider's goes up to 1000, so 16 bits are plenty.
fn join(field: usize, inner: u32) -> HitId {
    let field = u32::try_from(field).unwrap_or(u32::MAX) & 0xffff;
    HitId::new(FORM_KEY, field << 16 | (inner & 0xffff))
}

fn split(hit: HitId) -> Option<(usize, u32)> {
    (hit.key == FORM_KEY).then_some(((hit.index >> 16) as usize, hit.index & 0xffff))
}

#[cfg(any(test, feature = "samples"))]
pub(crate) fn samples(theme: &Theme) -> Vec<super::Sample> {
    let theme = theme.clone();
    vec![(
        "form: every kind of field",
        Box::new(move |width| {
            let mut form = Form::new()
                .text_field("name", "Name")
                .value("billing api")
                .secret_field("token", "Deploy token")
                .value("hunter22")
                .number_field("memory", "Memory (GiB)", 1..=64)
                .placeholder("Default")
                .pick_one("region", "Region", ["Oregon", "Frankfurt", "Tokyo"])
                .check_box("public", "Reachable from the internet", true)
                .slider("copies", "Copies", 1..=5, 2)
                .submit("Create");
            form.set_error("name", "Use hyphens instead of spaces");
            form.focus_on("region");
            form.render(&theme, width)
        }),
    )]
}
