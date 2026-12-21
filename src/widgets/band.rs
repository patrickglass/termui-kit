//! The band that heads a screen: what is running, a line of slashes, and
//! where. Its color is the first thing seen, so it carries the screen's
//! [`Tone`]: the app's own color for routine work, amber for work that
//! interrupts something, red for work that destroys something.

use crate::layout::{Block, fit};
use crate::text::{Line, Span};
use crate::theme::{Theme, Tone};

/// The fewest slashes worth drawing between the title and the place.
const MIN_SLASHES: usize = 3;

/// One line: `title ╱╱╱╱ meta`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Band {
    /// What the program is doing, or its name.
    pub title: String,
    /// Where it runs, or what it found. Dropped when there is no room.
    pub meta: Option<String>,
    /// How much care the screen asks for.
    pub tone: Tone,
}

impl Band {
    /// A calm band with only a title.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }

    /// Say where it runs, or what it found, at the right end.
    #[must_use]
    pub fn meta(mut self, meta: impl Into<String>) -> Self {
        self.meta = Some(meta.into());
        self
    }

    /// Set the tone, which picks the fade.
    #[must_use]
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    /// The band across `width` cells.
    pub fn render(&self, theme: &Theme, width: u16) -> Block {
        let cells = usize::from(width);
        let title = Span::styled(format!("{} ", self.title), theme.accent.clone());
        let used = title.width();
        let meta = self
            .meta
            .as_ref()
            .map(|meta| Span::styled(format!(" {meta}"), theme.muted.clone()))
            .filter(|meta| used + MIN_SLASHES + meta.width() <= cells);
        let slashes = cells.saturating_sub(used + meta.as_ref().map_or(0, Span::width));
        let mut line = Line::from(title);
        for index in 0..slashes {
            let along = index as f32 / slashes.saturating_sub(1).max(1) as f32;
            line.push_span(Span::styled("╱", theme.band(self.tone, along)));
        }
        if let Some(meta) = meta {
            line.push_span(meta);
        }
        Block::from_lines(width, [fit(&line, cells)])
    }
}

/// Each tone, for the widget gallery and the fit test.
#[cfg(any(test, feature = "samples"))]
pub(crate) fn samples(theme: &Theme) -> Vec<super::Sample> {
    let theme = theme.clone();
    vec![(
        "band: calm, warning, danger",
        Box::new(move |width| {
            let bands = [
                Band::new("demo status").meta("nas · 3 running"),
                Band::new("demo stop").meta("nas").tone(Tone::Warning),
                Band::new("demo delete").meta("nas").tone(Tone::Danger),
            ];
            Block::stack(width, bands.map(|band| band.render(&theme, width)))
        }),
    )]
}
