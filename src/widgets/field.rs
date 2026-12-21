//! A labeled input field shown as a box with its label in the border: text,
//! long text, a number, a secret, or a date and time. It draws a value, or an
//! input being typed in with [`Field::render_input`]. A
//! [`Form`](super::form::Form) does both, and moves between fields.

use crate::layout::{Block, Panel, wrap};
use crate::text::{Line, Modifier, Span, Style};
use crate::theme::Theme;
use crate::widgets::text_input::TextInput;

/// What a field holds, which decides how its value is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FieldKind {
    /// One line of text.
    #[default]
    Text,
    /// Wraps, and keeps room for at least three lines.
    LongText,
    /// A number, drawn as typed.
    Number,
    /// Drawn as one bullet per character.
    Secret,
    /// An ISO 8601 date, drawn as `Sat 28 Nov 2026`.
    Date,
    /// An ISO 8601 time, drawn as `14:30`.
    Time,
    /// An ISO 8601 date and time, drawn as `Sat 28 Nov 2026 · 14:30`.
    DateTime,
}

/// A field's label, value, and state.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Field {
    /// The name above the value.
    pub label: String,
    /// The value as entered.
    pub value: String,
    /// Shown while the value is empty.
    pub placeholder: String,
    /// What the field holds.
    pub kind: FieldKind,
    /// True when it has the keyboard.
    pub focused: bool,
    /// Highlight the whole value; the next edit replaces it.
    pub select_all: bool,
    /// A validation message drawn under the box in the error style.
    pub error: Option<String>,
}

impl Field {
    /// A text field without focus.
    pub fn new(label: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            ..Self::default()
        }
    }

    /// Set what the field holds.
    #[must_use]
    pub fn kind(mut self, kind: FieldKind) -> Self {
        self.kind = kind;
        self
    }

    /// The value as the field shows it.
    pub fn display_value(&self) -> String {
        match self.kind {
            FieldKind::Secret => "•".repeat(self.value.chars().count()),
            FieldKind::Date | FieldKind::Time | FieldKind::DateTime => {
                format_iso(&self.value).unwrap_or_else(|| self.value.clone())
            }
            FieldKind::Text | FieldKind::LongText | FieldKind::Number => self.value.clone(),
        }
    }

    /// The field around an input that is typed in, in place of
    /// [`value`](Self::value): the input with its cursor when the field is
    /// focused, and only its text when it is not.
    pub fn render_input(&self, input: &TextInput, theme: &Theme, width: u16) -> Block {
        if self.focused {
            return self.frame(theme, width, |inner| input.render(theme, inner));
        }
        Self {
            value: input.text().to_owned(),
            placeholder: input.placeholder.clone(),
            ..self.clone()
        }
        .render(theme, width)
    }

    /// The label, the box, and any error, in `width` cells.
    pub fn render(&self, theme: &Theme, width: u16) -> Block {
        self.frame(theme, width, |inner| self.body(theme, inner))
    }

    fn frame(&self, theme: &Theme, width: u16, body: impl FnOnce(u16) -> Block) -> Block {
        let border = if self.error.is_some() {
            theme.error.clone()
        } else if self.focused {
            theme.accent.clone()
        } else {
            theme.border.clone()
        };
        let label_style = if self.focused {
            theme.accent.clone()
        } else {
            theme.muted.clone()
        };
        let panel = Panel {
            title: (!self.label.is_empty())
                .then(|| Span::styled(format!(" {} ", self.label), label_style)),
            border,
            padding: 1,
            borders: theme.glyphs.border.clone(),
        };
        let mut block = panel.block(width, body);
        if let Some(error) = &self.error {
            let lead = format!("{} ", theme.glyphs.cross);
            for line in wrap(
                &[Span::styled(lead + error, theme.error.clone())],
                usize::from(width),
            ) {
                block.push(line);
            }
        }
        block
    }

    fn body(&self, theme: &Theme, inner: u16) -> Block {
        let cells = usize::from(inner);
        let shown = self.display_value();
        let (text, mut style) = if shown.is_empty() {
            (self.placeholder.clone(), theme.muted.clone())
        } else {
            (shown, Style::new())
        };
        if self.focused && self.select_all && !self.value.is_empty() {
            style = style.add_modifier(Modifier::REVERSED);
        }
        let mut lines = match self.kind {
            FieldKind::LongText => wrap(&[Span::styled(text, style)], cells),
            _ => vec![Line::from(Span::styled(text, style))],
        };
        if self.kind == FieldKind::LongText && lines.len() < 3 {
            lines.resize(3, Line::default());
        }
        Block::from_lines(inner, lines)
    }
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// An ISO 8601 date (`2026-11-28`), time (`14:30`, `14:30:05`), or both
/// (`2026-11-28T14:30`, with any seconds, fraction, or zone after) in a
/// readable form, or `None` when it is not one of those. Seconds and zones
/// are not shown.
pub fn format_iso(value: &str) -> Option<String> {
    let value = value.trim();
    if let Some((date, time)) = value.split_once(['T', ' ']) {
        return Some(format!("{} · {}", format_date(date)?, format_time(time)?));
    }
    format_date(value).or_else(|| format_time(value))
}

fn format_date(text: &str) -> Option<String> {
    let mut parts = text.splitn(3, '-');
    let year: i64 = parse_digits(parts.next()?, 4)?;
    let month: u32 = parse_digits(parts.next()?, 2)?;
    let day: u32 = parse_digits(parts.next()?, 2)?;
    if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
        return None;
    }
    let weekday = WEEKDAYS[weekday_index(year, month, day)];
    Some(format!(
        "{weekday} {day} {} {year}",
        MONTHS[month as usize - 1]
    ))
}

fn format_time(text: &str) -> Option<String> {
    let hours: u32 = parse_digits(text.get(0..2)?, 2)?;
    if text.get(2..3)? != ":" {
        return None;
    }
    let minutes: u32 = parse_digits(text.get(3..5)?, 2)?;
    if hours > 23 || minutes > 59 {
        return None;
    }
    Some(format!("{hours:02}:{minutes:02}"))
}

fn parse_digits<T: std::str::FromStr>(text: &str, len: usize) -> Option<T> {
    (text.len() == len && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// 0 for Monday, by days since the civil epoch (Howard Hinnant's algorithm).
fn weekday_index(year: i64, month: u32, day: u32) -> usize {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month = i64::from(month);
    let day_of_year =
        (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    // 1970-01-01 was a Thursday (index 3).
    usize::try_from((days + 3).rem_euclid(7)).unwrap_or(0)
}

#[cfg(any(test, feature = "samples"))]
pub(crate) fn samples(theme: &Theme) -> Vec<super::Sample> {
    let (text, date, long) = (theme.clone(), theme.clone(), theme.clone());
    vec![
        (
            "field: text, secret, error",
            Box::new(move |width| {
                let mut email = Field::new("Email", "ada@example");
                email.error = Some("Enter a valid email address".into());
                let mut focused = Field::new("Password", "hunter22").kind(FieldKind::Secret);
                focused.focused = true;
                let empty = Field {
                    placeholder: "Search issues".into(),
                    ..Field::new("Search", "")
                };
                Block::stack(
                    width,
                    [
                        empty.render(&text, width),
                        focused.render(&text, width),
                        email.render(&text, width),
                    ],
                )
            }),
        ),
        (
            "field: date and time",
            Box::new(move |width| {
                Block::stack(
                    width,
                    [
                        Field::new("Due", "2026-12-04")
                            .kind(FieldKind::Date)
                            .render(&date, width),
                        Field::new("Starts", "2026-11-28T14:30:00Z")
                            .kind(FieldKind::DateTime)
                            .render(&date, width),
                    ],
                )
            }),
        ),
        (
            "field: long text",
            Box::new(move |width| {
                Field::new(
                    "Notes for the reviewer",
                    "The conflict path is covered by the new integration test.",
                )
                .kind(FieldKind::LongText)
                .render(&long, width)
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
    fn a_field_is_a_box_with_its_label_in_the_border() {
        let block = Field::new("Name", "Ada").render(&Theme::default(), 14);
        assert_eq!(
            text(&block),
            ["╭ Name ──────╮", "│ Ada        │", "╰────────────╯"]
        );
    }

    #[test]
    fn secrets_placeholders_and_errors_draw_as_such() {
        let theme = Theme::default();
        let secret = Field::new("", "abc").kind(FieldKind::Secret);
        assert_eq!(text(&secret.render(&theme, 9))[1], "│ •••   │");
        let empty = Field {
            placeholder: "type".into(),
            ..Field::new("x", "")
        };
        let block = empty.render(&theme, 10);
        assert_eq!(block.lines()[1].spans[2].style, theme.muted);
        let mut bad = Field::new("x", "y");
        bad.error = Some("Required".into());
        assert_eq!(text(&bad.render(&theme, 20)).last().unwrap(), "✗ Required");
    }

    #[test]
    fn a_selected_value_is_highlighted_only_while_focused() {
        let mut field = Field::new("Rate", "4.05").kind(FieldKind::Number);
        field.select_all = true;
        for focused in [false, true] {
            field.focused = focused;
            let block = field.render(&Theme::default(), 20);
            let value = block.lines()[1]
                .spans
                .iter()
                .find(|span| span.content == "4.05")
                .unwrap();
            assert_eq!(
                value.style.add_modifier.contains(Modifier::REVERSED),
                focused
            );
        }
    }

    #[test]
    fn long_text_keeps_room_for_three_lines() {
        let block = Field::new("Notes", "hi")
            .kind(FieldKind::LongText)
            .render(&Theme::default(), 20);
        assert_eq!(block.height(), 5);
    }

    #[test]
    fn iso_dates_and_times_read_naturally_and_bad_ones_stay_raw() {
        assert_eq!(format_iso("2026-11-28").as_deref(), Some("Sat 28 Nov 2026"));
        assert_eq!(format_iso("2000-02-29").as_deref(), Some("Tue 29 Feb 2000"));
        assert_eq!(format_iso("14:30:59").as_deref(), Some("14:30"));
        assert_eq!(
            format_iso("2026-11-28T09:05:00.000Z").as_deref(),
            Some("Sat 28 Nov 2026 · 09:05")
        );
        assert_eq!(format_iso("2026-02-30"), None);
        assert_eq!(format_iso("25:00"), None);
        assert_eq!(format_iso("tomorrow"), None);
        let field = Field::new("When", "soon").kind(FieldKind::Date);
        assert_eq!(field.display_value(), "soon");
    }
}
