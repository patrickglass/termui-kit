//! A question with numbered options, such as an agent's question or a
//! permission prompt: a bordered question, an optional detail line, numbered
//! options with the selected one marked by the pointer, and a key hint under
//! the box.

use std::collections::BTreeMap;

use crate::input::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crate::layout::{Block, HitId, Lines, Panel, gutter, wrap};
use crate::text::{Line, Span, Style};
use crate::theme::Theme;
use crate::widgets::Handled;

/// The hit key of each option. Its index is the option's index.
pub const OPTION_KEY: &str = "choice-option";

const HINT: &str = "↑↓ select · enter confirm · esc cancel";

/// What a choice reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChoiceAction {
    /// The option at this index was chosen.
    Chose(usize),
    /// Esc: the question was dismissed without an answer.
    Dismissed,
}

/// A question, its options, and which option the pointer is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// The question.
    pub title: String,
    /// A line under the question, such as what an answer changes.
    pub detail: Option<String>,
    /// The answers to choose from.
    pub options: Vec<String>,
    /// Muted text after an option, by the option's index. It is not part of the
    /// answer.
    pub notes: BTreeMap<usize, String>,
    /// Index into `options`. An out-of-range value selects nothing.
    pub selected: usize,
    /// Number the options, and choose one when its digit is pressed. Turn it
    /// off when an answer destroys something, so no single key gives it.
    pub numbered: bool,
}

impl Choice {
    /// A question with options, the first one selected.
    pub fn new(title: impl Into<String>, options: Vec<String>) -> Self {
        Self {
            title: title.into(),
            detail: None,
            options,
            notes: BTreeMap::new(),
            selected: 0,
            numbered: true,
        }
    }

    /// Whether the options are numbered and chosen by digit. The default is
    /// true.
    #[must_use]
    pub fn numbered(mut self, numbered: bool) -> Self {
        self.numbered = numbered;
        self
    }

    /// Add a few muted words after the option at index `option`, such as what it
    /// costs. They go under the option where they do not fit beside it.
    ///
    /// ```
    /// use termui::widgets::choice::Choice;
    ///
    /// let options = vec!["Leave it running".into(), "Power it off".into()];
    /// let ask = Choice::new("Stop docs?", options).note(1, "unsaved work is lost");
    /// assert_eq!(ask.options[1], "Power it off");
    /// ```
    #[must_use]
    pub fn note(mut self, option: usize, note: impl Into<String>) -> Self {
        self.notes.insert(option, note.into());
        self
    }

    /// Handle a key. Up, Down, and Tab wrap around the options. A digit from
    /// 1 to 9 chooses that option directly when the options are numbered, and
    /// is ignored beyond the count.
    /// Enter chooses the selected option, and Esc dismisses.
    pub fn handle(&mut self, key: KeyEvent) -> Handled<ChoiceAction> {
        if key.kind == KeyEventKind::Release {
            return Handled::Ignored;
        }
        let count = self.options.len();
        let plain = key.modifiers.is_empty();
        if key.is(KeyCode::Esc, KeyModifiers::NONE) {
            return Handled::Action(ChoiceAction::Dismissed);
        }
        if key.is(KeyCode::Enter, KeyModifiers::NONE) {
            return if self.selected < count {
                Handled::Action(ChoiceAction::Chose(self.selected))
            } else {
                Handled::Consumed
            };
        }
        if count == 0 {
            return Handled::Ignored;
        }
        if key.is(KeyCode::Up, KeyModifiers::NONE) {
            self.selected = if self.selected == 0 || self.selected >= count {
                count - 1
            } else {
                self.selected - 1
            };
            return Handled::Consumed;
        }
        if key.is(KeyCode::Down, KeyModifiers::NONE) || key.is(KeyCode::Tab, KeyModifiers::NONE) {
            self.selected = if self.selected < count {
                (self.selected + 1) % count
            } else {
                0
            };
            return Handled::Consumed;
        }
        if let KeyCode::Char(digit @ '1'..='9') = key.code
            && plain
            && self.numbered
        {
            let index = usize::from(digit as u8 - b'1');
            if index < count {
                return Handled::Action(ChoiceAction::Chose(index));
            }
        }
        Handled::Ignored
    }

    /// A click on an option chooses it, as Enter would after moving to it.
    /// Clicks anywhere else are ignored, so the caller can decide what they
    /// mean.
    pub fn click(&mut self, hit: Option<HitId>) -> Handled<ChoiceAction> {
        match hit {
            Some(hit) if hit.key == OPTION_KEY && (hit.index as usize) < self.options.len() => {
                self.selected = hit.index as usize;
                Handled::Action(ChoiceAction::Chose(self.selected))
            }
            _ => Handled::Ignored,
        }
    }

    /// The question in a bordered box `width` cells wide, the options inside
    /// it, and the key hint under the box. Each option is a hit region keyed
    /// by [`OPTION_KEY`]. The hint's style is its line's style, so a caller
    /// that keeps only a line's spans draws it plain.
    pub fn render(&self, theme: &Theme, width: u16) -> Block {
        let panel = Panel {
            title: None,
            border: theme.border.clone(),
            padding: 1,
            borders: theme.glyphs.border.clone(),
        };
        let mut block = panel.block(width, |inner| self.body(theme, inner));
        block.push(Line::styled(format!("  {HINT}"), theme.muted.clone()));
        block
    }

    /// The question, detail, and options laid out for `inner` cells.
    fn body(&self, theme: &Theme, inner: u16) -> Block {
        let cells = usize::from(inner);
        let mut body = Block::new(inner);
        for line in wrap(
            &[Span::styled(self.title.clone(), theme.accent.clone())],
            cells,
        ) {
            body.push(line);
        }
        if let Some(detail) = &self.detail {
            for line in wrap(&[Span::styled(detail.clone(), theme.muted.clone())], cells) {
                body.push(line);
            }
        }
        body.push(Line::default());
        body.append(self.render_options(theme, inner));
        body
    }

    /// The options alone, `width` cells wide, for a caller that frames the
    /// question itself, such as in a [`Card`](crate::widgets::card::Card).
    /// Each is a hit region keyed by [`OPTION_KEY`].
    pub fn render_options(&self, theme: &Theme, width: u16) -> Block {
        let cells = usize::from(width);
        let mut body = Block::new(width);
        let digits = self.options.len().max(1).to_string().len();
        let pointer = crate::text::width(&theme.glyphs.pointer);
        for (index, option) in self.options.iter().enumerate() {
            let selected = index == self.selected;
            let style = if selected {
                theme.accent.clone()
            } else {
                Style::new()
            };
            let marker = if selected {
                format!("{} ", theme.glyphs.pointer)
            } else {
                " ".repeat(pointer + 1)
            };
            let number = if self.numbered {
                format!("{:>digits$}. ", index + 1)
            } else {
                String::new()
            };
            let lead = Span::styled(format!("{marker}{number}"), style.clone());
            let lines = gutter(lead, Span::raw(""), cells, |rest| {
                let option = Span::styled(option.clone(), style.clone());
                match self.notes.get(&index).filter(|note| !note.is_empty()) {
                    Some(note) => with_note(option, note, &theme.muted, rest),
                    None => wrap(&[option], rest),
                }
            });
            let id = HitId::new(OPTION_KEY, u32::try_from(index).unwrap_or(u32::MAX));
            for line in lines {
                body.push_hit(line, id);
            }
        }
        body
    }
}

/// An option and its note: on one row when they fit, and otherwise the note
/// under the option and further in, so that it is not read as more of it.
fn with_note(option: Span, note: &str, muted: &Style, cells: usize) -> Lines {
    let note = Span::styled(note.to_owned(), muted.clone());
    let gap = Span::raw("  ");
    let beside = wrap(&[option.clone(), gap.clone(), note.clone()], cells);
    if beside.len() == 1 {
        return beside;
    }
    let mut lines = wrap(&[option], cells);
    lines.extend(gutter(gap.clone(), gap, cells, |rest| wrap(&[note], rest)));
    lines
}

/// Representative states for the widget gallery and the fit test: the
/// question with a detail line, a short permission prompt, and a note.
#[cfg(any(test, feature = "samples"))]
pub(crate) fn samples(theme: &Theme) -> Vec<super::Sample> {
    let (question, prompt) = (
        sample_question(),
        Choice::new("Run cargo test?", vec!["Yes".into(), "No".into()]),
    );
    let answers = vec!["Leave it running".into(), "Power it off".into()];
    let noted = Choice::new("Stop docs-preview?", answers)
        .numbered(false)
        .note(1, "unsaved work is lost");
    let (question_theme, prompt_theme) = (theme.clone(), theme.clone());
    let noted_theme = theme.clone();
    vec![
        (
            "choice: question with a detail line",
            Box::new(move |width| question.render(&question_theme, width)),
        ),
        (
            "choice: short permission prompt",
            Box::new(move |width| prompt.render(&prompt_theme, width)),
        ),
        (
            "choice: an answer with a note",
            Box::new(move |width| noted.render(&noted_theme, width)),
        ),
    ]
}

#[cfg(any(test, feature = "samples"))]
fn sample_question() -> Choice {
    Choice {
        title: "Create 3 sub-issues under APP-142?".into(),
        detail: Some("Conflict resolution · Lease expiry · Clock skew".into()),
        options: vec![
            "Yes".into(),
            "Yes, and don't ask again for issues in Sync v2".into(),
            "No, tell the agent what to do differently".into(),
        ],
        selected: 1,
        ..Choice::new("", Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{assert_fits, to_text};

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn rows(choice: &Choice, width: u16) -> Vec<String> {
        let text = to_text(&choice.render(&Theme::default(), width).into_lines(), width);
        text.lines().map(str::to_owned).collect()
    }

    /// One row inside the box at width 60: `│ ` then 56 cells then ` │`.
    fn boxed(content: &str) -> String {
        format!("│ {content:<56} │")
    }

    #[test]
    fn draws_the_same_rows_as_the_selection_box_did() {
        let expected = vec![
            format!("╭{}╮", "─".repeat(58)),
            boxed("Create 3 sub-issues under APP-142?"),
            boxed("Conflict resolution · Lease expiry · Clock skew"),
            boxed(""),
            boxed("  1. Yes"),
            boxed("❯ 2. Yes, and don't ask again for issues in Sync v2"),
            boxed("  3. No, tell the agent what to do differently"),
            format!("╰{}╯", "─".repeat(58)),
            "  ↑↓ select · enter confirm · esc cancel".to_owned(),
        ];
        let mut question = sample_question();
        question.detail = Some("Conflict resolution · Lease expiry · Clock skew".into());
        assert_eq!(rows(&question, 60), expected);
    }

    #[test]
    fn only_the_selected_option_has_the_pointer_and_every_option_is_numbered() {
        let text = rows(&sample_question(), 60).join("\n");
        assert_eq!(text.matches('❯').count(), 1, "{text}");
        assert!(text.contains("❯ 2. Yes, and don't ask again"), "{text}");
        for number in ["1. Yes", "3. No, tell"] {
            assert!(text.contains(number), "{text}");
        }
    }

    #[test]
    fn an_out_of_range_selection_marks_nothing() {
        let mut question = sample_question();
        question.selected = 7;
        assert_eq!(rows(&question, 60).join("\n").matches('❯').count(), 0);
    }

    #[test]
    fn long_options_wrap_under_their_text_and_the_box_grows() {
        let question = sample_question();
        assert!(rows(&question, 30).len() > rows(&question, 80).len());
        let text = rows(&question, 30);
        let first = text.iter().position(|row| row.contains("2. ")).unwrap();
        // A wrapped continuation starts under the option text, not the number.
        assert!(text[first + 1].starts_with("│      "), "{text:?}");
    }

    #[test]
    fn two_digit_numbers_keep_the_options_aligned() {
        let question = Choice::new("Pick", (1..=12).map(|n| format!("option {n}")).collect());
        let text = rows(&question, 40).join("\n");
        assert!(text.contains("│ ❯  1. option 1"), "{text}");
        assert!(text.contains("│    2. option 2"), "{text}");
        assert!(text.contains("│   10. option 10"), "{text}");
    }

    #[test]
    fn up_and_down_and_tab_wrap_around_the_options() {
        let mut question = sample_question();
        question.selected = 0;
        assert_eq!(question.handle(key(KeyCode::Up)), Handled::Consumed);
        assert_eq!(question.selected, 2, "Up wraps to the last option");
        question.handle(key(KeyCode::Down));
        assert_eq!(question.selected, 0, "Down wraps to the first");
        question.handle(key(KeyCode::Tab));
        assert_eq!(question.selected, 1, "Tab moves down");
    }

    #[test]
    fn digits_choose_directly_and_are_ignored_beyond_the_count() {
        let mut question = sample_question();
        assert_eq!(
            question.handle(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE)),
            Handled::Action(ChoiceAction::Chose(1))
        );
        assert_eq!(
            question.handle(KeyEvent::new(KeyCode::Char('9'), KeyModifiers::NONE)),
            Handled::Ignored
        );
        assert_eq!(
            question.handle(KeyEvent::new(KeyCode::Char('0'), KeyModifiers::NONE)),
            Handled::Ignored
        );
    }

    #[test]
    fn enter_chooses_the_selected_option_and_esc_dismisses() {
        let mut question = sample_question();
        question.selected = 2;
        assert_eq!(
            question.handle(key(KeyCode::Enter)),
            Handled::Action(ChoiceAction::Chose(2))
        );
        assert_eq!(
            question.handle(key(KeyCode::Esc)),
            Handled::Action(ChoiceAction::Dismissed)
        );
    }

    #[test]
    fn other_keys_are_ignored_and_an_empty_choice_only_dismisses() {
        let mut question = sample_question();
        assert_eq!(question.handle(key(KeyCode::Char('x'))), Handled::Ignored);
        let mut empty = Choice::new("Nothing to pick", Vec::new());
        assert_eq!(empty.handle(key(KeyCode::Down)), Handled::Ignored);
        assert_eq!(empty.handle(key(KeyCode::Enter)), Handled::Consumed);
        assert_eq!(
            empty.handle(key(KeyCode::Esc)),
            Handled::Action(ChoiceAction::Dismissed)
        );
        let text = rows(&empty, 30).join("\n");
        assert!(text.contains("Nothing to pick"), "{text}");
    }

    #[test]
    fn each_option_is_a_hit_region_so_a_click_chooses_it() {
        let mut question = sample_question();
        let block = question.render(&Theme::default(), 60);
        let row_of = |needle: &str| {
            block
                .lines()
                .iter()
                .position(|line| line.to_string().contains(needle))
                .unwrap()
        };
        let hit = |y: usize| block.hit_at(10, u16::try_from(y).unwrap());
        assert_eq!(
            hit(row_of("Create 3")),
            None,
            "the question is not an option"
        );
        assert_eq!(
            hit(row_of("3. No")),
            Some(HitId::new(OPTION_KEY, 2)),
            "the option's own row"
        );
        assert_eq!(
            question.click(hit(row_of("3. No"))),
            Handled::Action(ChoiceAction::Chose(2))
        );
        assert_eq!(question.selected, 2);
        assert_eq!(question.click(None), Handled::Ignored);
        assert_eq!(hit(row_of("select")), None, "the hint is not a hit");
    }

    #[test]
    fn a_wrapped_option_is_a_hit_on_every_row_it_takes() {
        let question = sample_question();
        let block = question.render(&Theme::default(), 30);
        let rows_of_option_2 = block
            .hits()
            .iter()
            .filter(|hit| hit.id == HitId::new(OPTION_KEY, 1))
            .count();
        assert!(rows_of_option_2 > 1, "option 2 wraps onto several rows");
    }

    #[test]
    fn the_hint_is_muted_as_its_line_style() {
        // A panel or a dialog that keeps only spans drops it.
        let theme = Theme::default();
        let block = sample_question().render(&theme, 60);
        let hint = block.lines().last().expect("a hint row");
        assert_eq!(hint.style, theme.muted);
        assert!(hint.spans.iter().all(|span| span.style == Style::new()));
    }

    #[test]
    fn samples_fit_every_width() {
        for (name, render) in samples(&Theme::default()) {
            assert_fits(name, 1..=140, |width| render(width).into_lines());
        }
    }
}
