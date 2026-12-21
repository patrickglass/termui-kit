//! A card: a bordered box around any body, with an optional title. And a
//! dialog: a card drawn over other content, which is dimmed beneath it.

use crate::layout::{Block, Panel};
use crate::text::{Line, Modifier, Span};
use crate::theme::Theme;

/// A bordered box with an optional title in its top border.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Card {
    /// Drawn in the top border.
    pub title: Option<String>,
    /// Draws the border in the accent style.
    pub focused: bool,
    /// Blank columns between the border and the body.
    pub padding: u16,
}

impl Card {
    /// A card with no title and one column of padding.
    pub fn new() -> Self {
        Self {
            title: None,
            focused: false,
            padding: 1,
        }
    }

    /// Set the title.
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// The panel this card draws with.
    pub fn panel(&self, theme: &Theme) -> Panel {
        let border = if self.focused {
            theme.accent.clone()
        } else {
            theme.border.clone()
        };
        Panel {
            title: self
                .title
                .as_ref()
                .map(|title| Span::styled(format!(" {title} "), theme.accent.clone())),
            border,
            padding: self.padding,
            borders: theme.glyphs.border.clone(),
        }
    }

    /// The card `width` cells wide, with `body` laid out for the width inside
    /// the border. Its hits and cursor move inside with it.
    pub fn render(&self, theme: &Theme, width: u16, body: impl FnOnce(u16) -> Block) -> Block {
        self.panel(theme).block(width, body)
    }
}

/// How wide a dialog over `outer` cells is: at most 72 cells and two cells
/// short of each edge, but never under 20 (or the whole width when that is
/// less).
pub fn dialog_width(outer: u16) -> u16 {
    if outer <= 20 {
        return outer;
    }
    outer.saturating_sub(4).clamp(20, 72)
}

/// Draw `dialog` centered across `base` and a third of the way down,
/// dimming what is beneath. The base grows to fit the dialog when it is too
/// short. The dialog's hits go on top of the base's.
pub fn over(base: Block, dialog: Block) -> Block {
    let width = base.width();
    let dimmed = dim(base);
    let needed = dialog.height().saturating_add(2);
    let mut canvas = if dimmed.height() < needed {
        dimmed.with_height(needed)
    } else {
        dimmed
    };
    let x = width.saturating_sub(dialog.width()) / 2;
    let free = canvas.height().saturating_sub(dialog.height());
    let y = (free / 3).max(u16::from(free > 0));
    canvas.overlay(dialog, x, y);
    canvas
}

/// The block with every line dimmed. Hits stay, so a caller decides whether
/// clicks under a dialog count.
fn dim(block: Block) -> Block {
    let width = block.width();
    let hits = block.hits().to_vec();
    let cursor = block.cursor();
    let dimmed = block.into_lines().into_iter().map(|line| {
        let spans = line
            .spans
            .into_iter()
            .map(|span| {
                let style = span.style.clone().add_modifier(Modifier::DIM);
                Span::styled(span.content, style)
            })
            .collect::<Vec<_>>();
        Line::from(spans).style(line.style.add_modifier(Modifier::DIM))
    });
    let mut out = Block::from_lines(width, dimmed);
    for hit in hits {
        out.hit(hit.area, hit.id);
    }
    if let Some(cursor) = cursor {
        out.set_cursor(cursor.x, cursor.y);
    }
    out
}

/// A dialog card: a titled card for [`over`], its border in the accent style.
pub fn dialog(
    theme: &Theme,
    title: Option<&str>,
    width: u16,
    body: impl FnOnce(u16) -> Block,
) -> Block {
    let card = Card {
        title: title.map(str::to_owned),
        focused: true,
        padding: 1,
    };
    card.render(theme, width, body)
}

#[cfg(any(test, feature = "samples"))]
pub(crate) fn samples(theme: &Theme) -> Vec<super::Sample> {
    use crate::layout::wrap;
    use crate::text::Style;
    let (plain, modal) = (theme.clone(), theme.clone());
    vec![
        (
            "card: titled",
            Box::new(move |width| {
                Card::new().title("APP-142").render(&plain, width, |inner| {
                    Block::from_lines(
                        inner,
                        wrap(
                            &[Span::raw(
                                "Resolve sync conflicts when two agents edit one issue.",
                            )],
                            usize::from(inner),
                        ),
                    )
                })
            }),
        ),
        (
            "card: dialog over content",
            Box::new(move |width| {
                let base = Block::from_lines(
                    width,
                    (0..8).map(|n| Line::raw(format!("transcript line {n}"))),
                );
                let body = |inner: u16| {
                    let mut block = Block::from_lines(
                        inner,
                        wrap(
                            &[Span::raw("Discard the draft and close this session?")],
                            usize::from(inner),
                        ),
                    );
                    block.push(crate::widgets::styled_line(
                        "esc keep editing",
                        Style::new(),
                    ));
                    block
                };
                over(
                    base,
                    dialog(&modal, Some("Discard draft"), dialog_width(width), body),
                )
            }),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::HitId;
    use crate::testing::assert_fits;

    #[test]
    fn samples_fit_every_width() {
        for (name, render) in samples(&Theme::default()) {
            assert_fits(name, 1..=140, |width| render(width).into_lines());
        }
    }

    #[test]
    fn a_card_frames_its_body_with_the_title_in_the_border() {
        let block = Card::new()
            .title("T")
            .render(&Theme::default(), 9, |inner| {
                Block::from_lines(inner, [Line::raw("body")])
            });
        let text: Vec<String> = block.lines().iter().map(ToString::to_string).collect();
        assert_eq!(text, ["╭ T ────╮", "│ body  │", "╰───────╯"]);
    }

    #[test]
    fn a_dialog_sits_over_dimmed_content_and_its_hits_win() {
        let mut base = Block::from_lines(30, (0..10).map(|n| Line::raw(format!("row {n}"))));
        base.hit(
            crate::layout::Rect::new(0, 0, 30, 10),
            HitId::new("under", 0),
        );
        let top = dialog(&Theme::default(), None, 20, |inner| {
            let mut body = Block::new(inner);
            body.push_hit("ok", HitId::new("ok", 0));
            body
        });
        let drawn = over(base, top);
        assert_eq!(drawn.height(), 10);
        // Centered: (30 - 20) / 2 = 5; a third of the free 7 rows down: 2.
        assert!(drawn.lines()[2].to_string().starts_with("row 2╭"));
        assert_eq!(drawn.hit_at(7, 3), Some(HitId::new("ok", 0)));
        assert_eq!(drawn.hit_at(0, 3), Some(HitId::new("under", 0)));
        assert!(drawn.lines()[0].style.has_modifier(Modifier::DIM));
    }

    #[test]
    fn a_short_base_grows_to_hold_the_dialog() {
        let base = Block::from_lines(40, [Line::raw("one line")]);
        let top = dialog(&Theme::default(), Some("x"), 30, |inner| {
            Block::from_lines(inner, [Line::raw("a"), Line::raw("b")])
        });
        assert!(over(base, top).height() >= 6);
    }

    #[test]
    fn dialogs_leave_a_margin_but_stay_usable() {
        assert_eq!(dialog_width(100), 72);
        assert_eq!(dialog_width(40), 36);
        assert_eq!(dialog_width(22), 20);
        assert_eq!(dialog_width(12), 12);
    }
}
