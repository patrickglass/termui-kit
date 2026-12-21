//! Work done in order: what is finished and how long it took, what is running
//! now, and what is still to come. Like [`Spinner`], it has no clock: the
//! caller passes the time and asks when to draw again.

use std::time::Duration;

use crate::layout::{Block, truncate};
use crate::text::{Line, Modifier, Span, Style};
use crate::theme::Theme;
use crate::widgets::spinner::Spinner;

/// Named steps, run one after another from the first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Steps {
    labels: Vec<String>,
    /// How long each finished step took.
    took: Vec<Duration>,
    /// When the current step started.
    since: Duration,
    /// How long the current step ran before it failed.
    failed: Option<Duration>,
}

impl Steps {
    /// `labels` in order, with the first one running from `now`.
    pub fn new<L: Into<String>>(labels: impl IntoIterator<Item = L>, now: Duration) -> Self {
        Self {
            labels: labels.into_iter().map(Into::into).collect(),
            took: Vec::new(),
            since: now,
            failed: None,
        }
    }

    /// The step that is running or failed, or `None` when all are done.
    pub fn current(&self) -> Option<usize> {
        (self.took.len() < self.labels.len()).then_some(self.took.len())
    }

    /// Finish the current step and start the next. Does nothing once a step
    /// failed or all are done.
    pub fn complete(&mut self, now: Duration) {
        if self.current().is_some() && self.failed.is_none() {
            self.took.push(now.saturating_sub(self.since));
            self.since = now;
        }
    }

    /// Stop at the current step, which failed. The rest never start.
    pub fn fail(&mut self, now: Duration) {
        if self.current().is_some() && self.failed.is_none() {
            self.failed = Some(now.saturating_sub(self.since));
        }
    }

    /// How long until the drawing next changes, or `None` when nothing runs.
    /// Pass it to [`Cx::frame_in`](crate::runtime::Cx::frame_in).
    pub fn next_frame_in(&self, theme: &Theme, now: Duration) -> Option<Duration> {
        if self.current().is_none() || self.failed.is_some() {
            return None;
        }
        let nanos = now.saturating_sub(self.since).subsec_nanos();
        let second = Duration::from_secs(1) - Duration::from_nanos(u64::from(nanos));
        let frame = Spinner::new(theme).next_frame_in(now);
        Some(frame.map_or(second, |frame| frame.min(second)))
    }

    /// One line per step, `width` cells wide.
    pub fn render(&self, theme: &Theme, width: u16, now: Duration) -> Block {
        let glyphs = &theme.glyphs;
        let line = |mark: &str, style: &Style, label: &str, text: &Style, time| {
            let mut line = Line::from(vec![
                Span::styled(format!("{mark} "), style.clone()),
                Span::styled(label.to_owned(), text.clone()),
            ]);
            if let Some(time) = time {
                let time = format!("  {}", format_elapsed(time));
                line.push_span(Span::styled(time, theme.muted.clone()));
            }
            truncate(&line, usize::from(width))
        };
        let current = self.current();
        let bold = Style::new().add_modifier(Modifier::BOLD);
        let lines = self.labels.iter().enumerate().map(|(index, label)| {
            if let Some(took) = self.took.get(index) {
                line(
                    &glyphs.check,
                    &theme.success,
                    label,
                    &Style::new(),
                    Some(*took),
                )
            } else if current != Some(index) {
                line(&glyphs.pending, &theme.muted, label, &theme.muted, None)
            } else if let Some(ran) = self.failed {
                line(&glyphs.cross, &theme.error, label, &bold, Some(ran))
            } else {
                let spinner = Spinner::new(theme);
                let ran = now.saturating_sub(self.since);
                line(
                    spinner.frame(now),
                    &theme.warning,
                    label,
                    &theme.accent,
                    Some(ran),
                )
            }
        });
        Block::from_lines(width, lines)
    }
}

/// A duration as people read it, in its two largest units: `8s`, `1m 05s`,
/// `2h 14m`, `3d 02h`.
pub fn format_elapsed(time: Duration) -> String {
    let seconds = time.as_secs();
    let (minutes, hours, days) = (seconds / 60, seconds / 3600, seconds / 86_400);
    if days > 0 {
        format!("{days}d {:02}h", hours % 24)
    } else if hours > 0 {
        format!("{hours}h {:02}m", minutes % 60)
    } else if minutes > 0 {
        format!("{minutes}m {:02}s", seconds % 60)
    } else {
        format!("{seconds}s")
    }
}

/// Running and failed work, for the widget gallery and the fit test.
#[cfg(any(test, feature = "samples"))]
pub(crate) fn samples(theme: &Theme) -> Vec<super::Sample> {
    let at = Duration::from_secs;
    let mut running = Steps::new(["Clone the template", "Start", "Wait for SSH"], at(0));
    running.complete(at(8));
    let mut failed = running.clone();
    failed.complete(at(20));
    failed.fail(at(140));
    let (running_theme, failed_theme) = (theme.clone(), theme.clone());
    vec![
        (
            "steps: running",
            Box::new(move |width| running.render(&running_theme, width, at(11))),
        ),
        (
            "steps: failed",
            Box::new(move |width| failed.render(&failed_theme, width, at(140))),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_times_keep_their_two_largest_units() {
        let shown = [0, 59, 65, 8_040, 266_400].map(|s| format_elapsed(Duration::from_secs(s)));
        assert_eq!(shown, ["0s", "59s", "1m 05s", "2h 14m", "3d 02h"]);
    }
}
