//! A level against a limit, such as memory in use, or progress through work. The bar is in the app's
//! own color, and a level turns to the theme's warning style above
//! [`WARN_ABOVE`]. The words beside it say the amount, so color never carries
//! it alone.

use crate::layout::fit;
use crate::text::{Line, Span, width as cells_of};
use crate::theme::{Theme, Tone};

/// The share of the limit above which a meter warns.
pub const WARN_ABOVE: f64 = 0.85;

/// The widest and narrowest bar drawn, in cells.
const BAR: (usize, usize) = (28, 8);

/// One line: a label, a bar, and the amount in words.
#[derive(Debug, Clone, PartialEq)]
pub struct Meter {
    /// What is measured.
    pub label: String,
    /// Cells the label takes, so meters under each other line up.
    pub label_width: usize,
    /// The amount used.
    pub used: f64,
    /// The amount there is.
    pub total: f64,
    /// The amount in words, such as `5.1 of 8 GiB`.
    pub text: String,
    /// The share above which the bar warns, or `None` for never.
    pub warn_above: Option<f64>,
}

impl Meter {
    /// A meter with no words after the bar.
    pub fn new(label: impl Into<String>, used: f64, total: f64) -> Self {
        Self {
            label: label.into(),
            label_width: 0,
            used,
            total,
            text: String::new(),
            warn_above: Some(WARN_ABOVE),
        }
    }

    /// Work done out of the work there is. Nearly full is good news here, so it
    /// never warns.
    pub fn progress(label: impl Into<String>, done: f64, total: f64) -> Self {
        Self {
            warn_above: None,
            ..Self::new(label, done, total)
        }
    }

    /// Say the amount in words.
    #[must_use]
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }

    /// Pad the label to `cells`.
    #[must_use]
    pub fn label_width(mut self, cells: usize) -> Self {
        self.label_width = cells;
        self
    }

    /// The share used, from 0 to 1. A limit or an amount that makes no sense
    /// reads as empty.
    pub fn fraction(&self) -> f64 {
        let share = self.used / self.total;
        if share.is_finite() && self.total > 0.0 {
            share.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// The meter in at most `width` cells. Without room for a bar, the label
    /// and the amount stay.
    pub fn line(&self, theme: &Theme, width: u16) -> Line {
        let cells = usize::from(width);
        let gap = self.label_width.saturating_sub(cells_of(&self.label));
        let label = format!("{}{}  ", self.label, " ".repeat(gap));
        let mut line = Line::from(Span::styled(label, theme.muted.clone()));
        let words = if self.text.is_empty() {
            0
        } else {
            2 + cells_of(&self.text)
        };
        let (widest, narrowest) = BAR;
        let bar = cells.saturating_sub(line.width() + words).min(widest);
        if bar >= narrowest {
            let full = (self.fraction() * bar as f64).round() as usize;
            let style = if self.warn_above.is_some_and(|limit| self.fraction() > limit) {
                theme.warning.clone()
            } else {
                theme.band(Tone::Calm, 0.0)
            };
            line.push_span(Span::styled("━".repeat(full), style));
            line.push_span(Span::styled("─".repeat(bar - full), theme.border.clone()));
            if words > 0 {
                line.push_span(Span::raw("  "));
            }
        }
        line.push_span(Span::raw(self.text.clone()));
        fit(&line, cells)
    }
}

/// A calm meter and one near its limit, for the gallery and the fit test.
#[cfg(any(test, feature = "samples"))]
pub(crate) fn samples(theme: &Theme) -> Vec<super::Sample> {
    let theme = theme.clone();
    vec![(
        "meter: calm, near its limit",
        Box::new(move |width| {
            let meters = [
                Meter::new("CPU", 31.0, 100.0).text("31% of 4"),
                Meter::new("Memory", 7.4, 8.0).text("7.4 of 8 GiB"),
            ];
            let lines = meters.map(|meter| meter.label_width(7).line(&theme, width));
            crate::layout::Block::from_lines(width, lines)
        }),
    )]
}
