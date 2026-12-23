//! A box for a whole number, like a number input on a web page: it takes only
//! digits, and small arrows step the value. Typing makes the big jumps.
//!
//! ```
//! use termui::input::{KeyCode, KeyEvent, KeyModifiers};
//! use termui::widgets::Handled;
//! use termui::widgets::number::NumberInput;
//!
//! let mut memory = NumberInput::new("Memory (GiB)", 1..=64).step(8);
//! memory.set_text("10");
//! let up = KeyEvent::new(KeyCode::Up, KeyModifiers::NONE);
//! assert_eq!(memory.handle(up), Handled::Action(Some(16)));
//! ```

use std::ops::RangeInclusive;

use crate::input::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crate::layout::{Block, HitId, Rect};
use crate::text::{Line, Span, width as cells_of};
use crate::theme::Theme;
use crate::widgets::Handled;
use crate::widgets::field::{Field, FieldKind};
use crate::widgets::text_input::TextInput;

/// The hit key of a number box. The index is [`NUMBER_BOX`], [`NUMBER_UP`], or
/// [`NUMBER_DOWN`].
pub const NUMBER_KEY: &str = "number";
/// The hit index of the whole box, under the arrows.
pub const NUMBER_BOX: u32 = 0;
/// The hit index of the arrow that steps up.
pub const NUMBER_UP: u32 = 1;
/// The hit index of the arrow that steps down.
pub const NUMBER_DOWN: u32 = 2;

/// Page Up and Page Down move by this many steps.
const PAGE: u32 = 10;
/// The border and padding on both sides of the box.
const FRAME: usize = 4;

/// A whole number in a box, or nothing. What is typed may be outside the range
/// until [`check`](Self::check) refuses it; the arrows stay inside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NumberInput {
    /// The name in the border.
    pub label: String,
    /// Shown while the box is empty.
    pub placeholder: String,
    /// What is wrong with the number, drawn under the box.
    pub error: Option<String>,
    /// True when it has the keyboard.
    pub focused: bool,
    input: TextInput,
    min: u32,
    max: u32,
    step: u32,
    /// The next digit or paste replaces the number instead of adding to it.
    replace: bool,
}

impl NumberInput {
    /// An empty box for a number in `range`, without focus. The arrows move by 1.
    pub fn new(label: impl Into<String>, range: RangeInclusive<u32>) -> Self {
        let (start, end) = range.into_inner();
        Self {
            label: label.into(),
            placeholder: String::new(),
            error: None,
            focused: false,
            input: TextInput::single_line(),
            min: start.min(end),
            max: start.max(end),
            step: 1,
            replace: true,
        }
    }

    /// Set how far an arrow goes: to the next multiple of `step`. 0 counts as 1.
    #[must_use]
    pub fn step(mut self, step: u32) -> Self {
        self.set_step(step);
        self
    }

    pub(crate) fn set_step(&mut self, step: u32) {
        self.step = step.max(1);
    }

    /// The digits as typed.
    pub fn text(&self) -> &str {
        self.input.text()
    }

    /// The number as typed, in the range or not. `None` when the box is empty,
    /// or when the number is larger than a `u32`.
    pub fn value(&self) -> Option<u32> {
        self.text().parse().ok()
    }

    /// Replace the number, or clear it with an empty string. Text that is not a
    /// whole number, or has more digits than the range's end, changes nothing.
    pub fn set_text(&mut self, text: &str) {
        let text = text.trim();
        if text.is_empty() || self.accepts(text, 0) {
            self.input.set_text(text);
            self.replace = true;
        }
    }

    /// Make the next digit or paste replace the number. Call it when the box
    /// gets the keyboard.
    pub fn replace_next(&mut self) {
        self.replace = true;
    }

    /// Say which numbers to use when the one typed is outside the range. An
    /// empty box is fine.
    ///
    /// # Errors
    ///
    /// The message to draw under the box.
    pub fn check(&self) -> Result<(), String> {
        let (min, max) = (self.min, self.max);
        match self.typed() {
            Some(value) if !(u64::from(min)..=u64::from(max)).contains(&value) => {
                Err(format!("Use {min}–{max}"))
            }
            _ => Ok(()),
        }
    }

    /// Digits type; Up and Down step; Page Up and Page Down go ten steps; the
    /// editing keys work as in a [`TextInput`]. Other characters are swallowed.
    /// Reports the new [`value`](Self::value) when the text changed.
    pub fn handle(&mut self, key: KeyEvent) -> Handled<Option<u32>> {
        if key.kind == KeyEventKind::Release {
            return Handled::Ignored;
        }
        for (code, up, steps) in [
            (KeyCode::Up, true, 1),
            (KeyCode::Down, false, 1),
            (KeyCode::PageUp, true, PAGE),
            (KeyCode::PageDown, false, PAGE),
        ] {
            if key.is(code, KeyModifiers::NONE) {
                return self.go(up, steps);
            }
        }
        if let KeyCode::Char(ch) = key.code
            && !key.modifiers.contains(KeyModifiers::CONTROL)
        {
            if key
                .modifiers
                .intersects(KeyModifiers::ALT | KeyModifiers::SUPER)
            {
                return Handled::Ignored;
            }
            return self.insert(ch.encode_utf8(&mut [0; 4]));
        }
        let before = self.text().to_owned();
        if self.input.handle(&key) != Handled::Consumed {
            return Handled::Ignored;
        }
        self.replace = false;
        self.report(self.text() != before)
    }

    /// Put in a pasted number. Anything that is not all digits is swallowed, and
    /// so is a number with too many of them.
    pub fn paste(&mut self, text: &str) -> Handled<Option<u32>> {
        self.insert(text.trim())
    }

    /// A click on an arrow steps the number. A click elsewhere in the box is
    /// used, for the caller to give it the keyboard.
    pub fn click(&mut self, hit: Option<HitId>) -> Handled<Option<u32>> {
        match hit.filter(|hit| hit.key == NUMBER_KEY).map(|hit| hit.index) {
            Some(NUMBER_UP) => self.go(true, 1),
            Some(NUMBER_DOWN) => self.go(false, 1),
            Some(_) => Handled::Consumed,
            None => Handled::Ignored,
        }
    }

    fn report(&self, changed: bool) -> Handled<Option<u32>> {
        if changed {
            Handled::Action(self.value())
        } else {
            Handled::Consumed
        }
    }

    /// The digits as a number. There are at most ten, so it always fits.
    fn typed(&self) -> Option<u64> {
        self.text().parse().ok()
    }

    /// Whether `text` is digits that fit beside `beside` others.
    fn accepts(&self, text: &str, beside: usize) -> bool {
        !text.is_empty()
            && text.bytes().all(|byte| byte.is_ascii_digit())
            && beside + text.len() <= self.digits()
    }

    /// How many digits the range's end has.
    fn digits(&self) -> usize {
        self.max.to_string().len()
    }

    fn insert(&mut self, text: &str) -> Handled<Option<u32>> {
        let beside = if self.replace { 0 } else { self.text().len() };
        if !self.accepts(text, beside) {
            return Handled::Consumed;
        }
        let before = self.text().to_owned();
        if self.replace {
            self.input.clear();
            self.replace = false;
        }
        self.input.insert(text);
        self.report(self.text() != before)
    }

    fn go(&mut self, up: bool, steps: u32) -> Handled<Option<u32>> {
        let target = self.target(up, u64::from(steps));
        let changed = self.typed() != Some(target);
        if changed {
            self.input.set_text(&target.to_string());
        }
        self.input.move_text_end();
        self.replace = true;
        self.report(changed)
    }

    /// The multiple of the step that is `steps` away, kept in the range. An
    /// empty box starts at the first multiple in the range, or at its start.
    fn target(&self, up: bool, steps: u64) -> u64 {
        let (min, max) = (u64::from(self.min), u64::from(self.max));
        let step = u64::from(self.step);
        let Some(value) = self.typed() else {
            let first = min.next_multiple_of(step);
            return if first <= max { first } else { min };
        };
        let next = if up {
            (value / step + steps).saturating_mul(step)
        } else {
            value.div_ceil(step).saturating_sub(steps) * step
        };
        next.clamp(min, max)
    }

    /// The box, and any error under it, in `width` cells. The arrows are left
    /// out when they would not fit beside the placeholder and the longest
    /// number, so they do not come and go while someone types.
    pub fn render(&self, theme: &Theme, width: u16) -> Block {
        let mut field = Field::new(self.label.clone(), "").kind(FieldKind::Number);
        field.focused = self.focused;
        field.error.clone_from(&self.error);
        let mut input = self.input.clone();
        input.placeholder.clone_from(&self.placeholder);
        let mut block = field
            .render_input(&input, theme, width)
            .clickable(HitId::new(NUMBER_KEY, NUMBER_BOX));

        let (up, down) = (&theme.glyphs.step_up, &theme.glyphs.step_down);
        let (up_cells, down_cells) = (cells_of(up) + 1, cells_of(down) + 1);
        let arrows = up_cells + down_cells;
        // One more than the digits, for the cursor after them.
        let text = cells_of(&self.placeholder).max(self.digits() + 1);
        if usize::from(width) < FRAME + text + arrows {
            return block;
        }
        let style = if self.focused {
            &theme.accent
        } else {
            &theme.muted
        };
        let line = Line::from(vec![
            Span::raw(" "),
            Span::styled(up.clone(), style.clone()),
            Span::raw(" "),
            Span::styled(down.clone(), style.clone()),
        ]);
        let cells = |count: usize| u16::try_from(count).unwrap_or(u16::MAX);
        let mut top = Block::from_lines(cells(arrows), [line]);
        for (x, wide, index) in [
            (0, up_cells, NUMBER_UP),
            (up_cells, down_cells, NUMBER_DOWN),
        ] {
            let area = Rect::new(cells(x), 0, cells(wide), 1);
            top.hit(area, HitId::new(NUMBER_KEY, index));
        }
        block.overlay(top, width - cells(FRAME / 2 + arrows), 1);
        block
    }
}

#[cfg(any(test, feature = "samples"))]
pub(crate) fn samples(theme: &Theme) -> Vec<super::Sample> {
    let theme = theme.clone();
    vec![(
        "number: empty, focused, out of range",
        Box::new(move |width| {
            let mut cores = NumberInput::new("Cores", 1..=64);
            cores.placeholder = "Default".into();
            let mut memory = NumberInput::new("Memory (GiB)", 1..=512).step(8);
            memory.set_text("16");
            memory.focused = true;
            let mut disk = NumberInput::new("Disk (GiB)", 8..=500);
            disk.set_text("4");
            disk.error = disk.check().err();
            Block::stack(
                width,
                [&cores, &memory, &disk].map(|number| number.render(&theme, width)),
            )
        }),
    )]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::assert_fits;

    #[test]
    fn samples_fit_every_width() {
        for (name, render) in samples(&Theme::default()) {
            assert_fits(name, 1..=140, |width| render(width).into_lines());
        }
    }

    #[test]
    fn it_works_without_a_form() {
        let mut number = NumberInput::new("Port", 1..=65535);
        assert_eq!(number.paste("8080"), Handled::Action(Some(8080)));
        let block = number.render(&Theme::default(), 20);
        assert_eq!(
            block.lines().iter().map(ToString::to_string).nth(1),
            Some("│ 8080         ▴ ▾ │".to_owned())
        );
        for (x, index) in [(5, NUMBER_BOX), (15, NUMBER_UP), (17, NUMBER_DOWN)] {
            assert_eq!(block.hit_at(x, 1), Some(HitId::new(NUMBER_KEY, index)));
        }
        assert_eq!(
            number.click(block.hit_at(17, 1)),
            Handled::Action(Some(8079))
        );
        assert_eq!(number.click(None), Handled::Ignored);
        for code in [KeyCode::Tab, KeyCode::Enter, KeyCode::Esc] {
            let key = KeyEvent::new(code, KeyModifiers::NONE);
            assert_eq!(number.handle(key), Handled::Ignored);
        }
    }
}
