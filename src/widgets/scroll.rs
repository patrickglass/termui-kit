//! A scrolled view of a block that is taller than the space it is shown in.
//! It keeps an offset from the top. Pinned to the bottom, it follows the
//! newest rows as content grows, and scrolling up lets go of that. Keys and
//! the mouse wheel move it; the offset is clamped to the content.

use crate::input::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEventKind};
use crate::layout::Block;
use crate::widgets::Handled;

/// Lines a wheel notch moves.
const WHEEL_LINES: u16 = 3;

/// The scroll position of a view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Scroll {
    /// First row shown, before clamping to the content.
    offset: u16,
    /// Stay at the newest rows as content grows.
    pinned: bool,
}

impl Scroll {
    /// A view starting at the top of the content.
    pub fn top() -> Self {
        Self::default()
    }

    /// A view that starts at the bottom and follows new rows, as a transcript
    /// does.
    pub fn bottom() -> Self {
        Self {
            offset: 0,
            pinned: true,
        }
    }

    /// The most a view of `viewport` rows can scroll over `content` rows.
    pub fn max_offset(content: u16, viewport: u16) -> u16 {
        content.saturating_sub(viewport)
    }

    /// The first row shown for `content` rows in `viewport` rows: the offset,
    /// clamped to the content, or the bottom when pinned.
    pub fn offset(&self, content: u16, viewport: u16) -> u16 {
        let max = Self::max_offset(content, viewport);
        if self.pinned {
            max
        } else {
            self.offset.min(max)
        }
    }

    /// True when the view shows the last rows.
    pub fn at_bottom(&self, content: u16, viewport: u16) -> bool {
        self.offset(content, viewport) == Self::max_offset(content, viewport)
    }

    /// Scroll for a key: Up and Down move a row, PageUp and PageDown a view,
    /// Home and End go to the top and bottom. Other keys are ignored.
    pub fn handle(&mut self, key: KeyEvent, content: u16, viewport: u16) -> Handled<()> {
        if key.kind == KeyEventKind::Release {
            return Handled::Ignored;
        }
        let current = self.offset(content, viewport);
        let page = viewport.max(1);
        let target = if key.is(KeyCode::Up, KeyModifiers::NONE) {
            current.saturating_sub(1)
        } else if key.is(KeyCode::Down, KeyModifiers::NONE) {
            current.saturating_add(1)
        } else if key.is(KeyCode::PageUp, KeyModifiers::NONE) {
            current.saturating_sub(page)
        } else if key.is(KeyCode::PageDown, KeyModifiers::NONE) {
            current.saturating_add(page)
        } else if key.is(KeyCode::Home, KeyModifiers::NONE) {
            0
        } else if key.is(KeyCode::End, KeyModifiers::NONE) {
            u16::MAX
        } else {
            return Handled::Ignored;
        };
        self.scroll_to(target, content, viewport);
        Handled::Consumed
    }

    /// Scroll for a mouse wheel notch. Other mouse events are ignored.
    pub fn wheel(&mut self, kind: MouseEventKind, content: u16, viewport: u16) -> Handled<()> {
        let current = self.offset(content, viewport);
        let target = match kind {
            MouseEventKind::ScrollUp => current.saturating_sub(WHEEL_LINES),
            MouseEventKind::ScrollDown => current.saturating_add(WHEEL_LINES),
            _ => return Handled::Ignored,
        };
        self.scroll_to(target, content, viewport);
        Handled::Consumed
    }

    /// The rows of `block` that the view shows, `viewport` rows at most.
    /// Hits and the cursor are kept where they fall inside the view.
    pub fn view(&self, block: Block, viewport: u16) -> Block {
        let start = self.offset(block.height(), viewport);
        block.window(start, viewport)
    }

    /// Move to `target`, clamped. Reaching the bottom pins the view there.
    fn scroll_to(&mut self, target: u16, content: u16, viewport: u16) {
        let max = Self::max_offset(content, viewport);
        let target = target.min(max);
        self.offset = target;
        self.pinned = target == max;
    }
}

/// Representative states for the widget gallery and the fit test: a view
/// pinned to the bottom of a long transcript, and one scrolled to the top.
#[cfg(any(test, feature = "samples"))]
pub(crate) fn samples(_theme: &crate::theme::Theme) -> Vec<super::Sample> {
    let transcript = |width: u16| {
        Block::from_lines(
            width,
            (0..30).map(|index| crate::text::Line::raw(format!("message {index}"))),
        )
    };
    vec![
        (
            "scroll: pinned to the newest rows",
            Box::new(move |width| Scroll::bottom().view(transcript(width), 6)),
        ),
        (
            "scroll: top of the content",
            Box::new(move |width| Scroll::top().view(transcript(width), 6)),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{HitId, Rect};
    use crate::testing::assert_fits;
    use crate::text::Line;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn content(rows: usize) -> Block {
        Block::from_lines(20, (0..rows).map(|index| Line::raw(format!("row {index}"))))
    }

    fn first_row(block: &Block) -> String {
        block.lines()[0].to_string()
    }

    #[test]
    fn the_top_shows_the_first_rows_and_page_down_moves_a_view() {
        let mut scroll = Scroll::top();
        let view = scroll.view(content(30), 5);
        assert_eq!(view.height(), 5);
        assert_eq!(first_row(&view), "row 0");
        assert_eq!(
            scroll.handle(key(KeyCode::PageDown), 30, 5),
            Handled::Consumed
        );
        assert_eq!(first_row(&scroll.view(content(30), 5)), "row 5");
    }

    #[test]
    fn the_bottom_follows_new_rows_as_the_content_grows() {
        let scroll = Scroll::bottom();
        assert_eq!(first_row(&scroll.view(content(30), 5)), "row 25");
        assert_eq!(first_row(&scroll.view(content(35), 5)), "row 30");
    }

    #[test]
    fn scrolling_up_lets_go_of_the_bottom() {
        let mut scroll = Scroll::bottom();
        scroll.handle(key(KeyCode::Up), 30, 5);
        assert_eq!(first_row(&scroll.view(content(30), 5)), "row 24");
        assert_eq!(
            first_row(&scroll.view(content(35), 5)),
            "row 24",
            "no longer pinned, so new rows do not move the view"
        );
        assert!(!scroll.at_bottom(35, 5));
        scroll.handle(key(KeyCode::End), 35, 5);
        assert!(
            scroll.at_bottom(35, 5),
            "End goes to the bottom and pins it again"
        );
        assert_eq!(
            first_row(&scroll.view(content(36), 5)),
            "row 31",
            "and follows new rows"
        );
    }

    #[test]
    fn home_and_end_go_to_the_top_and_bottom() {
        let mut scroll = Scroll::top();
        scroll.handle(key(KeyCode::End), 30, 5);
        assert_eq!(first_row(&scroll.view(content(30), 5)), "row 25");
        scroll.handle(key(KeyCode::Home), 30, 5);
        assert_eq!(first_row(&scroll.view(content(30), 5)), "row 0");
    }

    #[test]
    fn the_offset_is_clamped_when_the_content_shrinks() {
        let mut scroll = Scroll::top();
        for _ in 0..20 {
            scroll.handle(key(KeyCode::Down), 30, 5);
        }
        assert_eq!(scroll.offset(30, 5), 20);
        assert_eq!(first_row(&scroll.view(content(12), 5)), "row 7");
    }

    #[test]
    fn max_offset_is_the_content_beyond_the_viewport() {
        assert_eq!(Scroll::max_offset(30, 5), 25);
        assert_eq!(Scroll::max_offset(3, 5), 0);
        assert_eq!(Scroll::max_offset(0, 0), 0);
    }

    #[test]
    fn the_wheel_moves_three_rows_and_other_mouse_events_are_ignored() {
        let mut scroll = Scroll::top();
        assert_eq!(
            scroll.wheel(MouseEventKind::ScrollDown, 30, 5),
            Handled::Consumed
        );
        assert_eq!(scroll.offset(30, 5), 3);
        scroll.wheel(MouseEventKind::ScrollUp, 30, 5);
        assert_eq!(scroll.offset(30, 5), 0);
        assert_eq!(scroll.wheel(MouseEventKind::Moved, 30, 5), Handled::Ignored);
    }

    #[test]
    fn keys_the_view_does_not_use_are_ignored() {
        let mut scroll = Scroll::top();
        assert_eq!(
            scroll.handle(key(KeyCode::Char('x')), 30, 5),
            Handled::Ignored
        );
        assert_eq!(scroll.offset(30, 5), 0);
    }

    #[test]
    fn hits_move_with_the_window_and_leave_when_scrolled_out() {
        let mut block = Block::new(10);
        for index in 0..10u32 {
            block.push_hit(Line::raw(format!("row {index}")), HitId::new("row", index));
        }
        let mut scroll = Scroll::top();
        scroll.handle(key(KeyCode::PageDown), 10, 4);
        let view = scroll.view(block, 4);
        assert_eq!(view.hit_at(0, 0), Some(HitId::new("row", 4)));
        assert_eq!(view.hit_at(0, 3), Some(HitId::new("row", 7)));
        assert_eq!(view.hit_at(0, 4), None, "outside the view");
        assert_eq!(view.hits()[0].area, Rect::new(0, 0, 10, 1));
    }

    #[test]
    fn samples_fit_every_width() {
        for (name, render) in samples(&crate::theme::Theme::default()) {
            assert_fits(name, 1..=140, |width| render(width).into_lines());
        }
    }
}
