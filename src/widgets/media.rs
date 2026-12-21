//! Icons by name, and stand-ins for media a terminal cannot show inline:
//! images, video, and audio are drawn as labeled frames or lines that name
//! what they are and link to where they live. The link text is the address
//! itself, so it cannot disguise where it goes.

use crate::layout::{Block, HitId, Panel, Rect, wrap};
use crate::text::{Line, Span, Style, width};
use crate::theme::Theme;

/// The hit key of a media item; a click may open its address.
pub const MEDIA_KEY: &str = "media";

/// One-cell characters for common icon names (Material-style names, as
/// agents use them), or `None` for a name this table does not know.
pub fn icon(name: &str) -> Option<&'static str> {
    Some(match name {
        "accountCircle" | "person" => "◉",
        "add" => "+",
        "arrowBack" => "←",
        "arrowForward" => "→",
        "attachFile" => "⎘",
        "calendarToday" | "event" => "▦",
        "call" | "phone" => "☎",
        "camera" | "photo" => "▣",
        "check" => "✓",
        "close" => "✕",
        "delete" => "⌫",
        "download" => "⇩",
        "upload" => "⇧",
        "edit" => "✎",
        "error" => "⊘",
        "warning" => "⚠",
        "info" => "ⓘ",
        "help" => "?",
        "fastForward" => "»",
        "rewind" => "«",
        "favorite" => "♥",
        "favoriteOff" => "♡",
        "folder" => "▭",
        "home" => "⌂",
        "locationOn" => "⌖",
        "lock" => "⊡",
        "lockOpen" => "⊟",
        "mail" => "✉",
        "menu" => "≡",
        "moreVert" => "⋮",
        "moreHoriz" => "⋯",
        "notifications" => "♪",
        "notificationsOff" => "♩",
        "pause" => "‖",
        "play" => "▶",
        "stop" => "■",
        "skipNext" => "⏭",
        "skipPrevious" => "⏮",
        "payment" => "▤",
        "print" => "⎙",
        "refresh" => "↻",
        "search" => "⌕",
        "send" => "➤",
        "settings" => "⚙",
        "share" => "⇪",
        "shoppingCart" => "⊻",
        "star" => "★",
        "starHalf" => "⯪",
        "starOff" => "☆",
        "visibility" => "◎",
        "visibilityOff" => "◌",
        "volumeUp" => "◢",
        "volumeDown" => "◿",
        "volumeMute" | "volumeOff" => "◸",
        _ => return None,
    })
}

/// How large an image would be drawn, as agents ask for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImageSize {
    /// Inline with text, one cell.
    Icon,
    /// A small round picture of a person, one cell.
    Avatar,
    /// One row in the frame.
    Small,
    /// Three rows in the frame.
    #[default]
    Medium,
    /// Five rows in the frame.
    Large,
    /// A wide banner across the top of a view.
    Header,
}

impl ImageSize {
    /// Rows inside the frame for the larger sizes.
    fn rows(self) -> u16 {
        match self {
            Self::Icon | Self::Avatar => 0,
            Self::Small | Self::Header => 1,
            Self::Medium => 3,
            Self::Large => 5,
        }
    }
}

/// A picture the terminal does not draw: its description and address.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Image {
    /// Where the picture is.
    pub url: String,
    /// What it shows, in words.
    pub description: String,
    /// How large it would be drawn.
    pub size: ImageSize,
}

impl Image {
    /// The picture's stand-in, in `width` cells.
    pub fn render(&self, theme: &Theme, width: u16) -> Block {
        let label = if self.description.is_empty() {
            "image".to_owned()
        } else {
            self.description.clone()
        };
        match self.size {
            ImageSize::Icon | ImageSize::Avatar => {
                let glyph = if self.size == ImageSize::Avatar {
                    "◉ "
                } else {
                    "▣ "
                };
                let mut block = Block::from_lines(
                    width,
                    [Line::from(vec![
                        Span::styled(glyph, theme.muted.clone()),
                        Span::styled(label, theme.muted.clone()),
                    ])],
                );
                block.hit(Rect::new(0, 0, width, 1), HitId::new(MEDIA_KEY, 0));
                block
            }
            size => framed(theme, width, "▣", &label, &self.url, size.rows()),
        }
    }
}

/// A video: a frame with a play mark, its description, and address.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Video {
    /// Where the video is.
    pub url: String,
    /// What it shows, in words.
    pub description: String,
}

impl Video {
    /// The video's stand-in, in `width` cells.
    pub fn render(&self, theme: &Theme, width: u16) -> Block {
        let label = if self.description.is_empty() {
            "video"
        } else {
            &self.description
        };
        framed(theme, width, "▶", label, &self.url, 3)
    }
}

/// An audio clip: a play mark, an empty track, and its description.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Audio {
    /// Where the clip is.
    pub url: String,
    /// What it holds, in words.
    pub description: String,
}

impl Audio {
    /// The clip's stand-in, in `width` cells.
    pub fn render(&self, theme: &Theme, width: u16) -> Block {
        let max = usize::from(width);
        let mut block = Block::new(width);
        let track = max.saturating_sub(4).min(24);
        let mut spans = vec![Span::styled("▶ ", theme.accent.clone())];
        if track >= 4 {
            spans.push(Span::styled("─".repeat(track), theme.border.clone()));
            spans.push(Span::raw(" "));
        }
        spans.push(Span::styled(
            if self.description.is_empty() {
                "audio".to_owned()
            } else {
                self.description.clone()
            },
            Style::new(),
        ));
        for line in wrap(&spans, max) {
            block.push(line);
        }
        if !self.url.is_empty() {
            for line in link_lines(theme, &self.url, max) {
                block.push(line);
            }
        }
        let rows = block.height();
        block.hit(Rect::new(0, 0, width, rows), HitId::new(MEDIA_KEY, 0));
        block
    }
}

/// A frame with `mark label` centered in `rows` rows, the address under it.
fn framed(theme: &Theme, width: u16, mark: &str, label: &str, url: &str, rows: u16) -> Block {
    let panel = Panel {
        title: None,
        border: theme.border.clone(),
        padding: 1,
        borders: theme.glyphs.border.clone(),
    };
    let mut block = panel.block(width, |inner| {
        let cells = usize::from(inner);
        let caption = wrap(
            &[
                Span::styled(format!("{mark} "), theme.accent.clone()),
                Span::styled(label.to_owned(), theme.muted.clone()),
            ],
            cells,
        );
        let total = rows.max(u16::try_from(caption.len()).unwrap_or(u16::MAX));
        let top = (total - u16::try_from(caption.len()).unwrap_or(0)) / 2;
        let mut body = Block::new(inner);
        for _ in 0..top {
            body.push(Line::default());
        }
        for line in caption {
            let pad = cells.saturating_sub(line.width()) / 2;
            let mut spans = vec![Span::raw(" ".repeat(pad))];
            spans.extend(line.spans);
            body.push(Line::from(spans));
        }
        body.with_height(total)
    });
    for line in link_lines(theme, url, usize::from(width)) {
        block.push(line);
    }
    let height = block.height();
    block.hit(Rect::new(0, 0, width, height), HitId::new(MEDIA_KEY, 0));
    block
}

/// The address as a link whose text is the address, cut to fit.
fn link_lines(theme: &Theme, url: &str, max: usize) -> Vec<Line> {
    if url.is_empty() || max == 0 {
        return Vec::new();
    }
    let style = theme.muted.clone().link(url);
    let shown = if width(url) > max {
        let mut cut = String::new();
        for ch in url.chars() {
            if width(&cut) + 2 > max {
                break;
            }
            cut.push(ch);
        }
        cut.push('…');
        cut
    } else {
        url.to_owned()
    };
    vec![Line::from(Span::styled(shown, style))]
}

#[cfg(any(test, feature = "samples"))]
pub(crate) fn samples(theme: &Theme) -> Vec<super::Sample> {
    let (images, others, icons) = (theme.clone(), theme.clone(), theme.clone());
    vec![
        (
            "media: images",
            Box::new(move |width| {
                let image = |size| Image {
                    url: "https://example.com/screens/board.png".into(),
                    description: "The issues board after the move".into(),
                    size,
                };
                Block::stack(
                    width,
                    [
                        image(ImageSize::Avatar).render(&images, width),
                        image(ImageSize::Medium).render(&images, width),
                    ],
                )
            }),
        ),
        (
            "media: video and audio",
            Box::new(move |width| {
                Block::stack(
                    width,
                    [
                        Video {
                            url: "https://example.com/demo.mp4".into(),
                            description: "Demo: switching worktrees".into(),
                        }
                        .render(&others, width),
                        Audio {
                            url: "https://example.com/note.m4a".into(),
                            description: "Voice note, 0:42".into(),
                        }
                        .render(&others, width),
                    ],
                )
            }),
        ),
        (
            "media: icons",
            Box::new(move |width| {
                let names = [
                    "check", "close", "warning", "info", "search", "settings", "star", "mail",
                ];
                let spans: Vec<Span> = names
                    .iter()
                    .flat_map(|name| {
                        [
                            Span::styled(icon(name).unwrap_or("?"), icons.accent.clone()),
                            // A no-break space keeps each name with its icon.
                            Span::raw(format!("\u{a0}{name}  ")),
                        ]
                    })
                    .collect();
                Block::from_lines(width, wrap(&spans, usize::from(width)))
            }),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::assert_fits;

    #[test]
    fn samples_fit_every_width() {
        for (name, render) in samples(&Theme::default()) {
            assert_fits(name, 1..=140, |width| render(width).into_lines());
        }
    }

    #[test]
    fn every_icon_is_one_cell() {
        for name in [
            "accountCircle",
            "add",
            "check",
            "close",
            "warning",
            "play",
            "skipNext",
            "star",
            "starHalf",
            "volumeUp",
            "settings",
            "send",
        ] {
            let glyph = icon(name).unwrap();
            assert_eq!(width(glyph), 1, "{name}: {glyph}");
        }
        assert_eq!(icon("unknown-name"), None);
    }

    #[test]
    fn an_image_names_itself_and_links_its_address_as_text() {
        let image = Image {
            url: "https://example.com/a.png".into(),
            description: "Chart".into(),
            size: ImageSize::Small,
        };
        let block = image.render(&Theme::default(), 30);
        let text: Vec<String> = block.lines().iter().map(ToString::to_string).collect();
        assert!(text[1].contains("▣ Chart"));
        assert_eq!(text.last().unwrap(), "https://example.com/a.png");
        let link = block.lines().last().unwrap().spans[0].style.link.clone();
        assert_eq!(link.unwrap().target(), "https://example.com/a.png");
    }
}
