//! A spinner for work in progress. Its frames and timing come from the
//! theme's glyphs. It has no clock of its own: the caller passes the time,
//! and asks [`Spinner::next_frame_in`] when to draw again, so a runtime
//! sleeps exactly until the next frame. Under reduced motion it freezes on its
//! first frame and asks for no frames at all.

use std::time::Duration;

use crate::layout::Block;
use crate::text::{Line, Span};
use crate::theme::Theme;

/// The shortest frame interval. A theme's interval of zero becomes this.
pub const MIN_INTERVAL: Duration = Duration::from_millis(1);

/// Frames shown in turn, one per interval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spinner {
    frames: Vec<String>,
    interval: Duration,
    reduced_motion: bool,
}

impl Spinner {
    /// A spinner with the theme's frames and frame interval. An interval of
    /// zero is treated as [`MIN_INTERVAL`].
    pub fn new(theme: &Theme) -> Self {
        Self {
            frames: theme.glyphs.spinner.clone(),
            interval: Duration::from_millis(theme.glyphs.spinner_interval_ms).max(MIN_INTERVAL),
            reduced_motion: false,
        }
    }

    /// How long each frame shows.
    pub fn interval(&self) -> Duration {
        self.interval
    }

    /// Freeze on the first frame and ask for no frames, for users who ask for
    /// less motion.
    #[must_use]
    pub fn with_reduced_motion(mut self, reduced: bool) -> Self {
        self.reduced_motion = reduced;
        self
    }

    /// The frame to show at `now`, measured from any fixed start the caller
    /// chooses. Empty when the theme has no frames.
    pub fn frame(&self, now: Duration) -> &str {
        if self.frames.is_empty() {
            return "";
        }
        if self.reduced_motion {
            return &self.frames[0];
        }
        let ticks = now.as_nanos() / self.interval.as_nanos();
        let index = usize::try_from(ticks % self.frames.len() as u128).unwrap_or(0);
        &self.frames[index]
    }

    /// How long from `now` until the frame next changes, or `None` when it
    /// never needs to (reduced motion, or one frame or none). The answer is
    /// always positive: at an exact frame boundary it is one full interval.
    pub fn next_frame_in(&self, now: Duration) -> Option<Duration> {
        if self.reduced_motion || self.frames.len() <= 1 {
            return None;
        }
        let period = self.interval.as_nanos();
        let wait = period - now.as_nanos() % period;
        let secs = u64::try_from(wait / 1_000_000_000).unwrap_or(u64::MAX);
        let nanos = u32::try_from(wait % 1_000_000_000).unwrap_or(0);
        Some(Duration::new(secs, nanos))
    }

    /// The frame at `now`, drawn as one line in the theme's warning style
    /// (work that is running).
    pub fn line(&self, theme: &Theme, now: Duration) -> Line {
        Line::from(Span::styled(
            self.frame(now).to_owned(),
            theme.warning.clone(),
        ))
    }

    /// The frame at `now` as a one-line block `width` cells wide.
    pub fn block(&self, theme: &Theme, width: u16, now: Duration) -> Block {
        let mut block = Block::new(width);
        block.push(self.line(theme, now));
        block
    }
}

/// Representative states for the widget gallery and the fit test: a running
/// frame, and the frozen frame under reduced motion.
#[cfg(any(test, feature = "samples"))]
pub(crate) fn samples(theme: &Theme) -> Vec<super::Sample> {
    let running = Spinner::new(theme);
    let frozen = Spinner::new(theme).with_reduced_motion(true);
    let second_frame = running.interval();
    let (running_theme, frozen_theme) = (theme.clone(), theme.clone());
    vec![
        (
            "spinner: running, second frame",
            Box::new(move |width| running.block(&running_theme, width, second_frame)),
        ),
        (
            "spinner: reduced motion",
            Box::new(move |width| frozen.block(&frozen_theme, width, second_frame)),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::assert_fits;

    fn theme() -> Theme {
        Theme::default()
    }

    #[test]
    fn frames_follow_the_clock_through_the_theme_frames() {
        let spinner = Spinner::new(&theme());
        let step = spinner.interval();
        let frames = theme().glyphs.spinner;
        assert_eq!(frames.len(), 4, "the default theme has four frames");
        assert_eq!(spinner.frame(Duration::ZERO), frames[0]);
        assert_eq!(spinner.frame(step / 2), frames[0]);
        assert_eq!(spinner.frame(step), frames[1]);
        assert_eq!(spinner.frame(step * 3), frames[3]);
        assert_eq!(spinner.frame(step * 4), frames[0], "the frames wrap");
    }

    #[test]
    fn the_theme_sets_the_interval() {
        let default = Spinner::new(&theme()).interval();
        let mut theme = theme();
        theme.glyphs.spinner_interval_ms /= 2;
        let spinner = Spinner::new(&theme);
        let step = spinner.interval();
        assert_eq!(step, default / 2);
        assert_eq!(spinner.frame(step), theme.glyphs.spinner[1]);
        assert_eq!(spinner.next_frame_in(step), Some(step));
    }

    #[test]
    fn next_frame_in_is_the_time_to_the_next_change() {
        let spinner = Spinner::new(&theme());
        let step = spinner.interval();
        assert_eq!(spinner.next_frame_in(Duration::ZERO), Some(step));
        assert_eq!(spinner.next_frame_in(step / 4), Some(step - step / 4));
        assert_eq!(
            spinner.next_frame_in(step),
            Some(step),
            "at a boundary the next change is a full interval away"
        );
    }

    #[test]
    fn reduced_motion_freezes_on_the_first_frame_and_asks_for_no_frames() {
        let spinner = Spinner::new(&theme()).with_reduced_motion(true);
        let step = spinner.interval();
        let first = theme().glyphs.spinner[0].clone();
        assert_eq!(spinner.frame(Duration::ZERO), first);
        assert_eq!(spinner.frame(step * 5), first);
        assert_eq!(spinner.next_frame_in(Duration::ZERO), None);
    }

    #[test]
    fn a_single_frame_or_no_frames_never_asks_to_redraw() {
        let mut theme = theme();
        theme.glyphs.spinner = vec!["*".into()];
        let spinner = Spinner::new(&theme);
        let later = spinner.interval() / 2;
        assert_eq!(spinner.next_frame_in(later), None);
        theme.glyphs.spinner = Vec::new();
        let spinner = Spinner::new(&theme);
        assert_eq!(spinner.frame(later), "");
        assert_eq!(spinner.next_frame_in(later), None);
    }

    #[test]
    fn a_zero_interval_counts_as_the_shortest_one() {
        let mut theme = theme();
        theme.glyphs.spinner_interval_ms = 0;
        let spinner = Spinner::new(&theme);
        assert_eq!(spinner.interval(), MIN_INTERVAL);
        assert_eq!(spinner.next_frame_in(Duration::ZERO), Some(MIN_INTERVAL));
    }

    #[test]
    fn the_line_uses_the_warning_style_for_running_work() {
        let theme = theme();
        let line = Spinner::new(&theme).line(&theme, Duration::ZERO);
        assert_eq!(line.spans[0].style, theme.warning);
        assert_eq!(line.to_string(), theme.glyphs.spinner[0]);
    }

    #[test]
    fn samples_fit_every_width() {
        for (name, render) in samples(&theme()) {
            assert_fits(name, 1..=140, |width| render(width).into_lines());
        }
    }
}
