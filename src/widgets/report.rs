//! How a command ended, for the scrollback: what happened, why when it went
//! wrong, and the next command to run. It wraps rather than cutting, since
//! people come back to it, and each [`Outcome`] has its own mark, so it reads
//! without color.

use crate::layout::{Block, Lines, gutter, wrap};
use crate::text::{Modifier, Span, Style};
use crate::theme::{Theme, Tone};

/// How it ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// `✓` It finished.
    Done,
    /// `!` It was stopped early, or finished with something to look at.
    Stopped,
    /// `✗` It failed.
    Failed,
    /// `→` It handed over to something else, such as a remote shell.
    Connected,
}

/// What happened, and what to do next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// How it ended, which picks the mark and its style.
    pub outcome: Outcome,
    /// What happened, in a few words.
    pub what: String,
    /// Short facts after it, such as an address and how long it took.
    pub facts: Vec<String>,
    /// Why, as far as the program knows.
    pub why: Option<String>,
    /// The next command to run.
    pub next: Option<String>,
}

impl Report {
    /// A report with no facts, reason, or next command.
    pub fn new(outcome: Outcome, what: impl Into<String>) -> Self {
        Self {
            outcome,
            what: what.into(),
            facts: Vec::new(),
            why: None,
            next: None,
        }
    }

    /// It finished.
    pub fn done(what: impl Into<String>) -> Self {
        Self::new(Outcome::Done, what)
    }

    /// It was stopped early, or finished with something to look at.
    pub fn stopped(what: impl Into<String>) -> Self {
        Self::new(Outcome::Stopped, what)
    }

    /// It failed.
    pub fn failed(what: impl Into<String>) -> Self {
        Self::new(Outcome::Failed, what)
    }

    /// It handed over to something else.
    pub fn connected(what: impl Into<String>) -> Self {
        Self::new(Outcome::Connected, what)
    }

    /// Add a short fact.
    #[must_use]
    pub fn fact(mut self, fact: impl Into<String>) -> Self {
        self.facts.push(fact.into());
        self
    }

    /// Say why.
    #[must_use]
    pub fn why(mut self, why: impl Into<String>) -> Self {
        self.why = Some(why.into());
        self
    }

    /// Name the next command to run.
    #[must_use]
    pub fn next(mut self, command: impl Into<String>) -> Self {
        self.next = Some(command.into());
        self
    }

    /// The report as a block, to draw in a view.
    pub fn render(&self, theme: &Theme, width: u16) -> Block {
        Block::from_lines(width, self.lines(theme, width))
    }

    /// The report wrapped to `width` cells, to pass to
    /// [`Cx::print`](crate::runtime::Cx::print).
    pub fn lines(&self, theme: &Theme, width: u16) -> Lines {
        let cells = usize::from(width);
        let (mark, style) = match self.outcome {
            Outcome::Done => (theme.glyphs.check.as_str(), theme.success.clone()),
            Outcome::Stopped => ("!", theme.warning.clone()),
            Outcome::Failed => (theme.glyphs.cross.as_str(), theme.error.clone()),
            Outcome::Connected => ("→", theme.band(Tone::Calm, 0.0)),
        };
        let mark = Span::styled(format!("{mark} "), style);
        let indent = Span::raw(" ".repeat(mark.width()));
        // Bold, not the accent: how it ended is the mark's color alone.
        let bold = Style::new().add_modifier(Modifier::BOLD);
        let mut what = vec![Span::styled(self.what.clone(), bold)];
        for fact in &self.facts {
            let separator = format!(" {} ", theme.glyphs.separator);
            what.push(Span::styled(separator, theme.muted.clone()));
            what.push(Span::styled(fact.clone(), Style::new()));
        }
        let mut lines = gutter(mark, indent.clone(), cells, |rest| wrap(&what, rest));
        let more = [(&self.why, &theme.muted), (&self.next, &theme.code)];
        for (text, style) in more {
            if let Some(text) = text {
                let body = [Span::styled(text.clone(), style.clone())];
                lines.extend(gutter(indent.clone(), indent.clone(), cells, |rest| {
                    wrap(&body, rest)
                }));
            }
        }
        lines
    }
}

/// A receipt and a failure, for the widget gallery and the fit test.
#[cfg(any(test, feature = "samples"))]
pub(crate) fn samples(theme: &Theme) -> Vec<super::Sample> {
    let done = Report::done("Started docs-preview")
        .fact("10.0.4.37")
        .fact("21s")
        .next("demo ssh docs-preview");
    let failed = Report::failed("Could not connect to docs-preview")
        .why("It is running, but port 22 did not open in 2 minutes.")
        .next("demo restart docs-preview");
    [("report: done", done), ("report: failed", failed)]
        .into_iter()
        .map(|(name, report)| {
            let theme = theme.clone();
            let draw =
                move |width| crate::layout::Block::from_lines(width, report.lines(&theme, width));
            (
                name,
                Box::new(draw) as Box<dyn Fn(u16) -> crate::layout::Block>,
            )
        })
        .collect()
}
