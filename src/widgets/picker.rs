//! A labeled group of options to pick one or several from: radio marks
//! `(•)` for one, checkboxes `[✓]` for several. The options sit on one line
//! when they fit, and one per line otherwise.

use crate::input::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crate::layout::{Block, HitId, Rect, gutter, wrap};
use crate::text::{Line, Modifier, Span, Style, width as cells_of};
use crate::theme::Theme;
use crate::widgets::Handled;
use crate::widgets::controls::check_box;
use crate::widgets::styled_line;

/// The hit key of each option. Its index is the option's index.
pub const PICKER_OPTION_KEY: &str = "picker-option";

/// What a picker reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickerAction {
    /// The chosen options changed; read them from the picker.
    Changed,
}

/// Options with a selection and, when focused, a cursor.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Picker {
    /// The text above the options.
    pub label: String,
    /// The options to choose from.
    pub options: Vec<String>,
    /// One flag per option. A single-choice picker keeps at most one set.
    pub chosen: Vec<bool>,
    /// Several options may be chosen.
    pub multiple: bool,
    /// The option the cursor is on, shown only when focused.
    pub cursor: usize,
    /// True when it has the keyboard.
    pub focused: bool,
}

impl Picker {
    /// A picker with nothing chosen and no focus.
    pub fn new(label: impl Into<String>, options: Vec<String>, multiple: bool) -> Self {
        let chosen = vec![false; options.len()];
        Self {
            label: label.into(),
            options,
            chosen,
            multiple,
            cursor: 0,
            focused: false,
        }
    }

    /// Choose the options at `indexes`. A single-choice picker keeps only the
    /// first; out-of-range indexes are ignored.
    #[must_use]
    pub fn with_chosen(mut self, indexes: &[usize]) -> Self {
        self.chosen = vec![false; self.options.len()];
        for &index in indexes {
            if let Some(flag) = self.chosen.get_mut(index) {
                *flag = true;
                if !self.multiple {
                    break;
                }
            }
        }
        self
    }

    /// The indexes of the chosen options.
    pub fn chosen_indexes(&self) -> Vec<usize> {
        self.chosen
            .iter()
            .enumerate()
            .filter_map(|(index, &on)| on.then_some(index))
            .collect()
    }

    /// Choose the option at `index`, or toggle it in a multiple picker.
    pub fn pick(&mut self, index: usize) -> Handled<PickerAction> {
        if index >= self.options.len() {
            return Handled::Ignored;
        }
        self.chosen.resize(self.options.len(), false);
        self.cursor = index;
        if self.multiple {
            self.chosen[index] = !self.chosen[index];
        } else {
            if self.chosen[index] {
                return Handled::Consumed;
            }
            self.chosen.iter_mut().for_each(|flag| *flag = false);
            self.chosen[index] = true;
        }
        Handled::Action(PickerAction::Changed)
    }

    /// Left/Up and Right/Down move the cursor (wrapping); Space or Enter picks.
    pub fn handle(&mut self, key: KeyEvent) -> Handled<PickerAction> {
        let count = self.options.len();
        if key.kind == KeyEventKind::Release || count == 0 {
            return Handled::Ignored;
        }
        let back =
            key.is(KeyCode::Up, KeyModifiers::NONE) || key.is(KeyCode::Left, KeyModifiers::NONE);
        let forward =
            key.is(KeyCode::Down, KeyModifiers::NONE) || key.is(KeyCode::Right, KeyModifiers::NONE);
        if back {
            self.cursor = (self.cursor.min(count - 1) + count - 1) % count;
            return Handled::Consumed;
        }
        if forward {
            self.cursor = (self.cursor.min(count - 1) + 1) % count;
            return Handled::Consumed;
        }
        if key.is(KeyCode::Char(' '), KeyModifiers::NONE)
            || key.is(KeyCode::Enter, KeyModifiers::NONE)
        {
            return self.pick(self.cursor);
        }
        Handled::Ignored
    }

    /// A click on an option picks it.
    pub fn click(&mut self, hit: Option<HitId>) -> Handled<PickerAction> {
        match hit {
            Some(hit) if hit.key == PICKER_OPTION_KEY => self.pick(hit.index as usize),
            _ => Handled::Ignored,
        }
    }

    /// The label and options, in `width` cells.
    pub fn render(&self, theme: &Theme, width: u16) -> Block {
        let max = usize::from(width);
        let mut block = Block::new(width);
        if !self.label.is_empty() {
            let style = if self.focused {
                theme.accent.clone()
            } else {
                Style::new().add_modifier(Modifier::BOLD)
            };
            for line in wrap(&[Span::styled(self.label.clone(), style)], max) {
                block.push(line);
            }
        }
        let marks: Vec<(String, Style)> = (0..self.options.len())
            .map(|index| self.mark(theme, index))
            .collect();
        let inline: usize = self
            .options
            .iter()
            .zip(&marks)
            .map(|(option, (mark, _))| cells_of(mark) + cells_of(option))
            .sum::<usize>()
            + 2 * self.options.len().saturating_sub(1);
        if inline <= max {
            self.render_inline(theme, &marks, &mut block);
        } else {
            for (index, (option, (mark, mark_style))) in self.options.iter().zip(&marks).enumerate()
            {
                let y = block.height();
                let lines = gutter(
                    Span::styled(mark.clone(), mark_style.clone()),
                    Span::raw(""),
                    max,
                    |inner| {
                        wrap(
                            &[Span::styled(
                                option.clone(),
                                self.option_style(theme, index),
                            )],
                            inner,
                        )
                    },
                );
                let rows = u16::try_from(lines.len()).unwrap_or(1);
                for line in lines {
                    block.push(line);
                }
                block.hit(Rect::new(0, y, width, rows), hit(index));
            }
        }
        if self.options.is_empty() {
            block.push(styled_line("no options", theme.muted.clone()));
        }
        block
    }

    fn render_inline(&self, theme: &Theme, marks: &[(String, Style)], block: &mut Block) {
        let mut spans = Vec::new();
        let mut x: u16 = 0;
        let y = block.height();
        let mut areas = Vec::new();
        for (index, (option, (mark, mark_style))) in self.options.iter().zip(marks).enumerate() {
            if index > 0 {
                spans.push(Span::raw("  "));
                x = x.saturating_add(2);
            }
            let cells = u16::try_from(cells_of(mark) + cells_of(option)).unwrap_or(u16::MAX);
            spans.push(Span::styled(mark.clone(), mark_style.clone()));
            spans.push(Span::styled(
                option.clone(),
                self.option_style(theme, index),
            ));
            areas.push((Rect::new(x, y, cells, 1), hit(index)));
            x = x.saturating_add(cells);
        }
        if !spans.is_empty() {
            block.push(Line::from(spans));
        }
        for (area, id) in areas {
            block.hit(area, id);
        }
    }

    fn mark(&self, theme: &Theme, index: usize) -> (String, Style) {
        let on = self.chosen.get(index).copied().unwrap_or(false);
        let at_cursor = self.focused && index == self.cursor;
        if self.multiple {
            return check_box(theme, on, at_cursor);
        }
        let style = match (on, at_cursor) {
            (_, true) => theme.accent.clone(),
            (true, false) => theme.success.clone(),
            (false, false) => theme.border.clone(),
        };
        (if on { "(•) " } else { "( ) " }.to_owned(), style)
    }

    fn option_style(&self, theme: &Theme, index: usize) -> Style {
        if self.focused && index == self.cursor {
            theme.accent.clone().add_modifier(Modifier::UNDERLINED)
        } else {
            Style::new()
        }
    }
}

fn hit(index: usize) -> HitId {
    HitId::new(PICKER_OPTION_KEY, u32::try_from(index).unwrap_or(u32::MAX))
}

#[cfg(any(test, feature = "samples"))]
pub(crate) fn samples(theme: &Theme) -> Vec<super::Sample> {
    let (one, many) = (theme.clone(), theme.clone());
    vec![
        (
            "picker: one of several",
            Box::new(move |width| {
                Picker::new(
                    "Size",
                    vec!["Small".into(), "Medium".into(), "Large".into()],
                    false,
                )
                .with_chosen(&[1])
                .render(&one, width)
            }),
        ),
        (
            "picker: several, focused",
            Box::new(move |width| {
                let mut picker = Picker::new(
                    "Run these checks before review",
                    vec![
                        "cargo clippy".into(),
                        "cargo test for the crates that changed".into(),
                        "Browser tests in headless Chromium".into(),
                    ],
                    true,
                )
                .with_chosen(&[0, 2]);
                picker.focused = true;
                picker.cursor = 1;
                picker.render(&many, width)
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

    fn sizes() -> Picker {
        Picker::new("Size", vec!["S".into(), "M".into(), "L".into()], false)
    }

    #[test]
    fn samples_fit_every_width() {
        for (name, render) in samples(&Theme::default()) {
            assert_fits(name, 1..=140, |width| render(width).into_lines());
        }
    }

    #[test]
    fn options_share_a_line_when_they_fit_and_stack_when_not() {
        let theme = Theme::default();
        let picker = sizes().with_chosen(&[1]);
        assert_eq!(
            text(&picker.render(&theme, 40)),
            ["Size", "( ) S  (•) M  ( ) L"]
        );
        assert_eq!(
            text(&picker.render(&theme, 10)),
            ["Size", "( ) S", "(•) M", "( ) L"]
        );
        let block = picker.render(&theme, 40);
        assert_eq!(block.hit_at(7, 1), Some(hit(1)));
        assert_eq!(block.hit_at(5, 1), None);
    }

    #[test]
    fn a_single_picker_keeps_one_choice_and_a_multiple_one_toggles() {
        let mut single = sizes().with_chosen(&[0, 2]);
        assert_eq!(single.chosen_indexes(), [0]);
        assert_eq!(single.pick(2), Handled::Action(PickerAction::Changed));
        assert_eq!(single.chosen_indexes(), [2]);
        assert_eq!(single.pick(2), Handled::Consumed);
        let mut multiple = Picker {
            multiple: true,
            ..sizes()
        };
        multiple.pick(0);
        multiple.pick(2);
        multiple.pick(0);
        assert_eq!(multiple.chosen_indexes(), [2]);
        assert_eq!(multiple.pick(9), Handled::Ignored);
    }

    #[test]
    fn keys_move_the_cursor_and_space_picks() {
        let mut picker = sizes();
        picker.handle(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
        assert_eq!(picker.cursor, 2);
        picker.handle(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
        assert_eq!(picker.chosen_indexes(), [2]);
    }
}
