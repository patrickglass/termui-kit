//! Small form controls drawn on one or two lines: a button, a checkbox, a
//! slider, and a divider. Each is plain data drawn for a width; focus is a
//! flag the caller sets, and each control marks its area with a hit region so
//! a click can find it.

use crate::input::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crate::layout::{Block, HitId, Rect, fit, gutter, wrap};
use crate::text::{Line, Modifier, Span, Style, width};
use crate::theme::Theme;
use crate::widgets::{Handled, styled_line};

/// The hit key of a button.
pub const BUTTON_KEY: &str = "button";
/// The hit key of a checkbox.
pub const CHECKBOX_KEY: &str = "checkbox";
/// The hit key of a slider's track. The index says where on it, from 0 at the
/// low end to 1000 at the high end.
pub const SLIDER_KEY: &str = "slider";
const SLIDER_END: u32 = 1000;

/// How a button stands out from the text around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ButtonVariant {
    /// Bracketed: `[ Save ]`.
    #[default]
    Default,
    /// The main action: in the accent style. Like every button, it is filled
    /// when it has the keyboard.
    Primary,
    /// No brackets: drawn like a link.
    Borderless,
}

/// A button with a text label.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Button {
    /// The text on the button.
    pub label: String,
    /// How much the button stands out.
    pub variant: ButtonVariant,
    /// True when it has the keyboard.
    pub focused: bool,
    /// True when it cannot be pressed.
    pub disabled: bool,
}

impl Button {
    /// An enabled button without focus.
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            ..Self::default()
        }
    }

    /// Set how much the button stands out.
    #[must_use]
    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    /// Enter or space presses it.
    pub fn handle(&mut self, key: KeyEvent) -> Handled<()> {
        let pressed = key.is(KeyCode::Enter, KeyModifiers::NONE)
            || key.is(KeyCode::Char(' '), KeyModifiers::NONE);
        if !pressed || self.disabled || key.kind == KeyEventKind::Release {
            return Handled::Ignored;
        }
        Handled::Action(())
    }

    /// A click presses it.
    pub fn click(&mut self, hit: Option<HitId>) -> Handled<()> {
        if self.disabled || hit.is_none_or(|hit| hit.key != BUTTON_KEY) {
            return Handled::Ignored;
        }
        Handled::Action(())
    }

    /// The cells the button needs to show its whole label.
    pub fn natural_width(&self) -> u16 {
        let label = width(&self.label);
        let chrome = match self.variant {
            ButtonVariant::Default | ButtonVariant::Primary => 4,
            ButtonVariant::Borderless => 0,
        };
        u16::try_from(label + chrome).unwrap_or(u16::MAX)
    }

    /// The button's spans, without a hit region, for a caller that places it
    /// in a line of its own.
    pub fn spans(&self, theme: &Theme) -> Vec<Span> {
        if self.focused && !self.disabled {
            let filled = theme.accent.clone().add_modifier(Modifier::REVERSED);
            let text = match self.variant {
                ButtonVariant::Borderless => self.label.clone(),
                ButtonVariant::Default | ButtonVariant::Primary => format!("  {}  ", self.label),
            };
            return vec![Span::styled(text, filled)];
        }
        let (label, edge) = match self.variant {
            _ if self.disabled => (theme.muted.clone(), theme.border.clone()),
            ButtonVariant::Default => (Style::new(), theme.border.clone()),
            ButtonVariant::Primary => (theme.accent.clone(), theme.accent.clone()),
            ButtonVariant::Borderless => {
                let link = theme.accent.clone().add_modifier(Modifier::UNDERLINED);
                (link, Style::new())
            }
        };
        let label = Span::styled(self.label.clone(), label);
        if self.variant == ButtonVariant::Borderless {
            return vec![label];
        }
        vec![
            Span::styled("[ ", edge.clone()),
            label,
            Span::styled(" ]", edge),
        ]
    }

    /// The button on one line, at most `width` cells and no wider than it
    /// needs; the hit region covers what is drawn.
    pub fn render(&self, theme: &Theme, width: u16) -> Block {
        let cells = width.min(self.natural_width().max(1));
        let line = fit(&Line::from(self.spans(theme)), usize::from(cells));
        let drawn = u16::try_from(line.width()).unwrap_or(cells);
        let mut block = Block::new(cells);
        block.push(line);
        block.hit(Rect::new(0, 0, drawn.max(1), 1), HitId::new(BUTTON_KEY, 0));
        block
    }
}

/// A checkbox and its label: `[✓] Remember me`. A long label wraps under
/// itself.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CheckBox {
    /// The text beside the box.
    pub label: String,
    /// True when the box is ticked.
    pub checked: bool,
    /// True when it has the keyboard.
    pub focused: bool,
}

impl CheckBox {
    /// A check box without focus.
    pub fn new(label: impl Into<String>, checked: bool) -> Self {
        Self {
            label: label.into(),
            checked,
            focused: false,
        }
    }

    /// Space ticks the box or clears it. Reports whether it is ticked now.
    pub fn handle(&mut self, key: KeyEvent) -> Handled<bool> {
        if !key.is(KeyCode::Char(' '), KeyModifiers::NONE) || key.kind == KeyEventKind::Release {
            return Handled::Ignored;
        }
        self.toggle();
        Handled::Action(self.checked)
    }

    /// A click ticks the box or clears it.
    pub fn click(&mut self, hit: Option<HitId>) -> Handled<bool> {
        if hit.is_none_or(|hit| hit.key != CHECKBOX_KEY) {
            return Handled::Ignored;
        }
        self.toggle();
        Handled::Action(self.checked)
    }

    /// Tick the box, or clear it.
    pub fn toggle(&mut self) {
        self.checked = !self.checked;
    }

    /// The box and its label, in `width` cells.
    pub fn render(&self, theme: &Theme, width: u16) -> Block {
        let (box_text, box_style) = check_box(theme, self.checked, self.focused);
        let label_style = if self.focused {
            theme.accent.clone()
        } else {
            Style::new()
        };
        let lines = gutter(
            Span::styled(box_text, box_style),
            Span::raw(""),
            usize::from(width),
            |inner| wrap(&[Span::styled(self.label.clone(), label_style)], inner),
        );
        let mut block = Block::from_lines(width, lines);
        let rows = block.height().max(1);
        block.hit(Rect::new(0, 0, width, rows), HitId::new(CHECKBOX_KEY, 0));
        block
    }
}

/// `[✓] ` or `[ ] `, and its style.
pub(crate) fn check_box(theme: &Theme, checked: bool, focused: bool) -> (String, Style) {
    let mark = if checked {
        theme.glyphs.check.as_str()
    } else {
        " "
    };
    let style = match (checked, focused) {
        (_, true) => theme.accent.clone(),
        (true, false) => theme.success.clone(),
        (false, false) => theme.border.clone(),
    };
    (format!("[{mark}] "), style)
}

/// A value on a range, drawn as a track with a knob: `Volume ━━━━●───── 40`.
/// The label and value share the track's line when there is room, and sit
/// above it otherwise.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Slider {
    /// The text beside the track.
    pub label: String,
    /// The low end of the range.
    pub min: f64,
    /// The high end of the range.
    pub max: f64,
    /// The value as set. [`shown_value`](Self::shown_value) is the one drawn.
    pub value: f64,
    /// Snap to this many divisions of the range, when set.
    pub steps: Option<u32>,
    /// True when it has the keyboard.
    pub focused: bool,
}

impl Slider {
    /// A slider that moves freely, without focus.
    pub fn new(label: impl Into<String>, min: f64, max: f64, value: f64) -> Self {
        Self {
            label: label.into(),
            min,
            max,
            value,
            steps: None,
            focused: false,
        }
    }

    /// Left and right move by one step, or by a twentieth of the range when it
    /// has no steps. Reports the new value.
    pub fn handle(&mut self, key: KeyEvent) -> Handled<f64> {
        let direction = if key.is(KeyCode::Left, KeyModifiers::NONE) {
            -1.0
        } else if key.is(KeyCode::Right, KeyModifiers::NONE) {
            1.0
        } else {
            return Handled::Ignored;
        };
        if key.kind == KeyEventKind::Release {
            return Handled::Ignored;
        }
        let steps = self.steps.filter(|steps| *steps > 0).unwrap_or(20);
        let step = (self.max - self.min) / f64::from(steps);
        self.set(self.shown_value() + direction * step)
    }

    /// A click moves the knob to where the track was clicked.
    pub fn click(&mut self, hit: Option<HitId>) -> Handled<f64> {
        let Some(hit) = hit.filter(|hit| hit.key == SLIDER_KEY) else {
            return Handled::Ignored;
        };
        let share = f64::from(hit.index) / f64::from(SLIDER_END);
        self.set(self.min + share * (self.max - self.min))
    }

    fn set(&mut self, value: f64) -> Handled<f64> {
        let before = self.shown_value();
        self.value = value;
        self.value = self.shown_value();
        if self.value == before {
            return Handled::Consumed;
        }
        Handled::Action(self.value)
    }

    /// One region for each cell of a track, which says how far along it is.
    fn hit_track(block: &mut Block, x: u16, y: u16, cells: u16) {
        let last = u32::from(cells.saturating_sub(1)).max(1);
        for cell in 0..cells {
            let index = u32::from(cell) * SLIDER_END / last;
            let area = Rect::new(x.saturating_add(cell), y, 1, 1);
            block.hit(area, HitId::new(SLIDER_KEY, index));
        }
    }

    /// The value clamped to the range and snapped to a step.
    pub fn shown_value(&self) -> f64 {
        let (low, high) = if self.min <= self.max {
            (self.min, self.max)
        } else {
            (self.max, self.min)
        };
        if !self.value.is_finite() || !low.is_finite() || !high.is_finite() {
            return low.max(0.0).min(high.max(0.0));
        }
        let value = self.value.clamp(low, high);
        match self.steps {
            Some(steps) if steps > 0 && high > low => {
                let size = (high - low) / f64::from(steps);
                low + ((value - low) / size).round() * size
            }
            _ => value,
        }
    }

    /// Where the value sits on the range, from 0 to 1.
    pub fn fraction(&self) -> f64 {
        let span = self.max - self.min;
        if span.abs() < f64::EPSILON || !span.is_finite() {
            return 0.0;
        }
        ((self.shown_value() - self.min) / span).clamp(0.0, 1.0)
    }

    /// The label, track, and value, in `width` cells.
    pub fn render(&self, theme: &Theme, width: u16) -> Block {
        let max = usize::from(width);
        let value = format_number(self.shown_value());
        let label_style = if self.focused {
            theme.accent.clone()
        } else {
            Style::new()
        };
        let label = Span::styled(self.label.clone(), label_style);
        let value_span = Span::styled(value.clone(), theme.muted.clone());
        let label_cells = width_of(&self.label);
        let value_cells = width_of(&value);
        let mut block = Block::new(width);
        // No label: the track and the value on one line.
        let bare_track = max.saturating_sub(value_cells + 1);
        if self.label.is_empty() && bare_track >= 4 {
            let mut spans = self.track(theme, bare_track);
            spans.push(Span::raw(" "));
            spans.push(value_span);
            block.push(Line::from(spans));
            let track = u16::try_from(bare_track).unwrap_or(0);
            Self::hit_track(&mut block, 0, 0, track);
            return block;
        }
        // One line: label, track of at least 8 cells, value.
        let inline_track = max.saturating_sub(label_cells + value_cells + 2);
        if !self.label.is_empty() && inline_track >= 8 {
            let mut spans = vec![label, Span::raw(" ")];
            spans.extend(self.track(theme, inline_track));
            spans.push(Span::raw(" "));
            spans.push(value_span);
            block.push(Line::from(spans));
            let x = u16::try_from(label_cells + 1).unwrap_or(0);
            let track = u16::try_from(inline_track).unwrap_or(0);
            Self::hit_track(&mut block, x, 0, track);
            return block;
        }
        // Two lines: label and value, then the track across the width.
        let mut top = vec![label];
        let gap = max.saturating_sub(label_cells + value_cells);
        if gap > 0 {
            top.push(Span::raw(" ".repeat(gap)));
        } else {
            top.push(Span::raw(" "));
        }
        top.push(value_span);
        if !self.label.is_empty() || max >= value_cells {
            block.push(Line::from(top));
        }
        block.push(Line::from(self.track(theme, max)));
        let y = block.height().saturating_sub(1);
        Self::hit_track(&mut block, 0, y, width);
        block
    }

    /// The track `cells` wide: filled up to the knob, empty after it.
    fn track(&self, theme: &Theme, cells: usize) -> Vec<Span> {
        if cells == 0 {
            return Vec::new();
        }
        let last = cells - 1;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the fraction is clamped to 0..=1, so the product fits the track"
        )]
        let knob = ((self.fraction() * last as f64).round() as usize).min(last);
        let fill = if self.focused {
            theme.accent.clone()
        } else {
            Style::new()
        };
        vec![
            Span::styled("━".repeat(knob), fill.clone()),
            Span::styled("●", fill.add_modifier(Modifier::BOLD)),
            Span::styled("─".repeat(last - knob), theme.border.clone()),
        ]
    }
}

/// A whole number without a decimal point; otherwise up to two places.
pub fn format_number(value: f64) -> String {
    if value.fract().abs() < 1e-9 && value.abs() < 1e15 {
        format!("{value:.0}")
    } else {
        let text = format!("{value:.2}");
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

fn width_of(text: &str) -> usize {
    width(text)
}

/// A line that divides sections, in the theme's rule glyph and border style.
pub fn divider(theme: &Theme, width: u16) -> Block {
    let glyph = &theme.glyphs.rule;
    let cells = width_of(glyph).max(1);
    let count = usize::from(width) / cells;
    Block::from_lines(
        width,
        [styled_line(
            glyph.repeat(count.max(1)),
            theme.border.clone(),
        )],
    )
}

/// A one-cell-wide vertical divider `height` rows tall.
pub fn vertical_divider(theme: &Theme, height: u16) -> Block {
    Block::from_lines(
        1,
        (0..height.max(1)).map(|_| styled_line("│", theme.border.clone())),
    )
}

#[cfg(any(test, feature = "samples"))]
pub(crate) fn samples(theme: &Theme) -> Vec<super::Sample> {
    let t = theme.clone();
    let row_theme = theme.clone();
    let check_theme = theme.clone();
    let slider_theme = theme.clone();
    let rule_theme = theme.clone();
    vec![
        (
            "controls: buttons",
            Box::new(move |width| {
                let buttons = [
                    Button::new("Cancel"),
                    Button::new("Save changes").variant(ButtonVariant::Primary),
                    Button::new("Learn more").variant(ButtonVariant::Borderless),
                    Button {
                        focused: true,
                        ..Button::new("Focused")
                    },
                    Button {
                        disabled: true,
                        ..Button::new("Disabled")
                    },
                ];
                Block::stack(width, buttons.iter().map(|button| button.render(&t, width)))
            }),
        ),
        (
            "controls: button row",
            Box::new(move |width| {
                let left = Button::new("Back").render(&row_theme, width / 2);
                let right = Button::new("Continue")
                    .variant(ButtonVariant::Primary)
                    .render(&row_theme, width.saturating_sub(left.width() + 2));
                let row = Block::row([left, right], 2);
                Block::stack(width, [row])
            }),
        ),
        (
            "controls: checkboxes",
            Box::new(move |width| {
                let mut focused = CheckBox::new("Email me when the agent needs a review", false);
                focused.focused = true;
                Block::stack(
                    width,
                    [
                        CheckBox::new("Run tests before committing", true)
                            .render(&check_theme, width),
                        focused.render(&check_theme, width),
                    ],
                )
            }),
        ),
        (
            "controls: sliders",
            Box::new(move |width| {
                let mut stepped = Slider::new("Budget (USD)", 0.0, 50.0, 12.4);
                stepped.steps = Some(10);
                stepped.focused = true;
                Block::stack(
                    width,
                    [
                        Slider::new("Temperature", 0.0, 1.0, 0.7).render(&slider_theme, width),
                        stepped.render(&slider_theme, width),
                        Slider::new("", 0.0, 100.0, 100.0).render(&slider_theme, width),
                    ],
                )
            }),
        ),
        (
            "controls: dividers",
            Box::new(move |width| {
                let mut block = divider(&rule_theme, width);
                let side = vertical_divider(&rule_theme, 2);
                let row = Block::row(
                    [
                        Block::from_lines(4, [Line::raw("left")]),
                        side,
                        Block::from_lines(5, [Line::raw("right")]),
                    ],
                    1,
                );
                block.append(Block::from_lines(width, row.into_lines()));
                block
            }),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::assert_fits;

    fn text(block: &Block) -> Vec<String> {
        block.lines().iter().map(ToString::to_string).collect()
    }

    #[test]
    fn samples_fit_every_width() {
        for (name, render) in samples(&Theme::default()) {
            assert_fits(name, 1..=140, |width| render(width).into_lines());
        }
    }

    #[test]
    fn buttons_draw_each_variant_and_cover_their_label_with_a_hit() {
        let theme = Theme::default();
        let block = Button::new("Save").render(&theme, 40);
        assert_eq!(text(&block), ["[ Save ]"]);
        assert_eq!(block.width(), 8);
        assert_eq!(block.hit_at(7, 0), Some(HitId::new(BUTTON_KEY, 0)));
        let mut primary = Button::new("Go").variant(ButtonVariant::Primary);
        assert_eq!(text(&primary.render(&theme, 40)), ["[ Go ]"]);
        // The keyboard fills it, without moving anything.
        primary.focused = true;
        let focused = primary.render(&theme, 40);
        assert_eq!(text(&focused), ["  Go  "]);
        let style = &focused.lines()[0].spans[0].style;
        assert!(style.has_modifier(Modifier::REVERSED));
        let link = Button::new("More")
            .variant(ButtonVariant::Borderless)
            .render(&theme, 40);
        assert_eq!(text(&link), ["More"]);
    }

    #[test]
    fn a_button_narrower_than_its_label_is_cut_not_wrapped() {
        let block = Button::new("Save changes").render(&Theme::default(), 6);
        assert_eq!(block.height(), 1);
        assert!(block.lines()[0].width() <= 6);
    }

    #[test]
    fn checkboxes_show_their_state_and_wrap_under_the_label() {
        let theme = Theme::default();
        let mut check = CheckBox::new("one two three", true);
        assert_eq!(text(&check.render(&theme, 40)), ["[✓] one two three"]);
        check.toggle();
        assert_eq!(
            text(&check.render(&theme, 11)),
            ["[ ] one two", "    three"]
        );
        assert_eq!(
            check.render(&theme, 11).hit_at(5, 1),
            Some(HitId::new(CHECKBOX_KEY, 0))
        );
    }

    #[test]
    fn a_slider_places_its_knob_by_value_and_snaps_to_steps() {
        let theme = Theme::default();
        let slider = Slider::new("Vol", 0.0, 10.0, 5.0);
        let line = &text(&slider.render(&theme, 20))[0];
        // "Vol " + a 14-cell track + " 5"; the knob at round(0.5 * 13) = 7.
        assert_eq!(line, "Vol ━━━━━━━●────── 5");
        let mut stepped = Slider::new("x", 0.0, 1.0, 0.34);
        stepped.steps = Some(4);
        assert!((stepped.shown_value() - 0.25).abs() < 1e-9);
        let out_of_range = Slider::new("x", 0.0, 1.0, 9.0);
        assert!((out_of_range.fraction() - 1.0).abs() < 1e-9);
        let broken = Slider::new("x", 1.0, 1.0, f64::NAN);
        assert!(broken.fraction().abs() < 1e-9);
    }

    #[test]
    fn a_narrow_slider_puts_its_label_above_the_track() {
        let block = Slider::new("Temperature", 0.0, 1.0, 0.5).render(&Theme::default(), 16);
        let lines = text(&block);
        assert_eq!(lines[0], "Temperature  0.5");
        // The hit says how far along the track it is, in thousandths.
        assert_eq!(block.hit_at(0, 1), Some(HitId::new(SLIDER_KEY, 0)));
        assert_eq!(block.hit_at(3, 1), Some(HitId::new(SLIDER_KEY, 200)));
        assert_eq!(block.hit_at(15, 1), Some(HitId::new(SLIDER_KEY, 1000)));
    }

    #[test]
    fn numbers_drop_needless_decimals() {
        assert_eq!(format_number(3.0), "3");
        assert_eq!(format_number(0.70), "0.7");
        assert_eq!(format_number(12.345), "12.35");
    }
}
