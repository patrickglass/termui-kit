//! A row of tab titles over a rule, with the selected tab marked. When the
//! titles do not fit, the bar shows only the selected one with its position
//! and arrows: `‹ Logs 2/4 ›`.

use crate::input::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crate::layout::{Block, HitId, Rect};
use crate::text::{Line, Modifier, Span, width as cells_of};
use crate::theme::Theme;
use crate::widgets::Handled;
use crate::widgets::styled_line;

/// The hit key of each tab title. Its index is the tab's index.
pub const TAB_KEY: &str = "tab";

/// What the tabs report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TabsAction {
    /// The tab at this index became selected.
    Selected(usize),
}

/// Tab titles and which one is selected.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Tabs {
    /// The tabs, left to right.
    pub titles: Vec<String>,
    /// Index into `titles`; clamped when drawn.
    pub selected: usize,
    /// True when it has the keyboard.
    pub focused: bool,
}

impl Tabs {
    /// Tabs with the first one selected, without focus.
    pub fn new(titles: Vec<String>) -> Self {
        Self {
            titles,
            selected: 0,
            focused: false,
        }
    }

    /// The selected index, clamped to the titles.
    pub fn current(&self) -> usize {
        self.selected.min(self.titles.len().saturating_sub(1))
    }

    /// Select the tab at `index`. An index past the end is ignored.
    pub fn select(&mut self, index: usize) -> Handled<TabsAction> {
        if index >= self.titles.len() {
            return Handled::Ignored;
        }
        if index == self.current() {
            return Handled::Consumed;
        }
        self.selected = index;
        Handled::Action(TabsAction::Selected(index))
    }

    /// Left and Right move between tabs, wrapping around.
    pub fn handle(&mut self, key: KeyEvent) -> Handled<TabsAction> {
        let count = self.titles.len();
        if key.kind == KeyEventKind::Release || count == 0 {
            return Handled::Ignored;
        }
        let current = self.current();
        if key.is(KeyCode::Left, KeyModifiers::NONE) {
            return self.select((current + count - 1) % count);
        }
        if key.is(KeyCode::Right, KeyModifiers::NONE) {
            return self.select((current + 1) % count);
        }
        Handled::Ignored
    }

    /// Select the tab that was clicked.
    pub fn click(&mut self, hit: Option<HitId>) -> Handled<TabsAction> {
        match hit {
            Some(hit) if hit.key == TAB_KEY => self.select(hit.index as usize),
            _ => Handled::Ignored,
        }
    }

    /// The bar: titles on one line and a rule under them, the selected
    /// title's part of the rule drawn heavy.
    pub fn render(&self, theme: &Theme, width: u16) -> Block {
        let max = usize::from(width);
        let current = self.current();
        let full: usize = self
            .titles
            .iter()
            .map(|title| cells_of(title) + 2)
            .sum::<usize>()
            + self.titles.len().saturating_sub(1);
        let mut block = Block::new(width);
        if self.titles.is_empty() {
            block.push(styled_line("no tabs", theme.muted.clone()));
            return block;
        }
        if full <= max {
            let mut titles = Vec::new();
            let mut rule = Vec::new();
            let mut x = 0usize;
            for (index, title) in self.titles.iter().enumerate() {
                if index > 0 {
                    titles.push(Span::raw(" "));
                    rule.push(Span::styled("─", theme.border.clone()));
                    x += 1;
                }
                let cells = cells_of(title) + 2;
                let selected = index == current;
                let style = if selected {
                    let style = theme.accent.clone().add_modifier(Modifier::BOLD);
                    if self.focused {
                        style.add_modifier(Modifier::REVERSED)
                    } else {
                        style
                    }
                } else {
                    theme.muted.clone()
                };
                titles.push(Span::styled(format!(" {title} "), style));
                rule.push(if selected {
                    Span::styled("━".repeat(cells), theme.accent.clone())
                } else {
                    Span::styled("─".repeat(cells), theme.border.clone())
                });
                block.hit(
                    Rect::new(
                        u16::try_from(x).unwrap_or(u16::MAX),
                        0,
                        u16::try_from(cells).unwrap_or(u16::MAX),
                        2,
                    ),
                    hit(index),
                );
                x += cells;
            }
            rule.push(Span::styled("─".repeat(max - x), theme.border.clone()));
            block.push(Line::from(titles));
            block.push(Line::from(rule));
            return block;
        }
        // Compact: the selected title, its position, and arrows to move.
        let count = self.titles.len();
        let arrows = theme.muted.clone();
        let line = Line::from(vec![
            Span::styled("‹ ", arrows.clone()),
            Span::styled(
                self.titles[current].clone(),
                theme.accent.clone().add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!(" {}/{count} ›", current + 1), arrows),
        ]);
        block.push(line);
        block.push(styled_line("━".repeat(max), theme.accent.clone()));
        block.hit(Rect::new(0, 0, width, 2), hit(current));
        block
    }
}

fn hit(index: usize) -> HitId {
    HitId::new(TAB_KEY, u32::try_from(index).unwrap_or(u32::MAX))
}

#[cfg(any(test, feature = "samples"))]
pub(crate) fn samples(theme: &Theme) -> Vec<super::Sample> {
    let (plain, focused) = (theme.clone(), theme.clone());
    let titles = || {
        vec![
            "Summary".to_owned(),
            "Diff".into(),
            "Tests".into(),
            "Logs".into(),
        ]
    };
    vec![
        (
            "tabs: second selected",
            Box::new(move |width| {
                let mut tabs = Tabs::new(titles());
                tabs.selected = 1;
                tabs.render(&plain, width)
            }),
        ),
        (
            "tabs: focused",
            Box::new(move |width| {
                let mut tabs = Tabs::new(titles());
                tabs.focused = true;
                tabs.render(&focused, width)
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
    fn the_bar_marks_the_selected_tab_and_each_title_is_a_hit() {
        let mut tabs = Tabs::new(vec!["One".into(), "Two".into()]);
        tabs.selected = 1;
        let block = tabs.render(&Theme::default(), 14);
        assert_eq!(text(&block), [" One   Two ", "──────━━━━━───"]);
        assert_eq!(block.hit_at(7, 0), Some(hit(1)));
        assert_eq!(block.hit_at(1, 1), Some(hit(0)));
    }

    #[test]
    fn a_narrow_bar_shows_only_the_selected_title() {
        let mut tabs = Tabs::new(vec!["Summary".into(), "Diff".into(), "Logs".into()]);
        tabs.selected = 2;
        assert_eq!(text(&tabs.render(&Theme::default(), 14))[0], "‹ Logs 3/3 ›");
    }

    #[test]
    fn arrows_wrap_and_report_the_new_tab() {
        let mut tabs = Tabs::new(vec!["a".into(), "b".into()]);
        let left = tabs.handle(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
        assert_eq!(left, Handled::Action(TabsAction::Selected(1)));
        assert_eq!(tabs.select(1), Handled::Consumed);
        assert_eq!(tabs.select(5), Handled::Ignored);
    }
}
