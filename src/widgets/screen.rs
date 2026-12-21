//! The frame every screen shares: a band, a body, and a line of keys, with
//! room between them. When the terminal is short, the body gives way and the
//! band and the keys stay.

use crate::keys::key_line;
use crate::layout::{Block, Size};
use crate::theme::Theme;
use crate::widgets::band::Band;

/// A band over a body over the keys.
#[derive(Debug, Clone, Default)]
pub struct Screen {
    band: Band,
    body: Block,
    rows: Option<u16>,
    footer: Block,
    keys: Vec<(String, String)>,
}

impl Screen {
    /// A screen under `band`, with nothing else yet.
    pub fn new(band: Band) -> Self {
        Self {
            band,
            ..Self::default()
        }
    }

    /// What the screen shows. When it is taller than the room there is, the
    /// rows around [`Block::focus_row`] are shown, or the first ones without it.
    #[must_use]
    pub fn body(mut self, body: Block) -> Self {
        self.body = body;
        self
    }

    /// Give the body exactly `rows` rows where they fit, so the keys stay in
    /// place from one screen to the next.
    #[must_use]
    pub fn rows(mut self, rows: u16) -> Self {
        self.rows = Some(rows);
        self
    }

    /// Rows between the body and the keys, such as a status line.
    #[must_use]
    pub fn footer(mut self, footer: Block) -> Self {
        self.footer = footer;
        self
    }

    /// The keys that work here and what they do, the way out last. See
    /// [`key_line`].
    #[must_use]
    pub fn keys<K: Into<String>, T: Into<String>>(
        mut self,
        keys: impl IntoIterator<Item = (K, T)>,
    ) -> Self {
        self.keys = keys
            .into_iter()
            .map(|(key, text)| (key.into(), text.into()))
            .collect();
        self
    }

    /// The screen for a terminal of `size`, at most one row less than it, which
    /// is what the inline renderer can show.
    pub fn render(self, theme: &Theme, size: Size) -> Block {
        let keys = u16::from(!self.keys.is_empty());
        let fixed = 1 + self.footer.height() + keys;
        let room = size.height.saturating_sub(1).saturating_sub(fixed);
        let wanted = self.rows.unwrap_or_else(|| self.body.height());
        // The space around the body goes first.
        let below = keys.max(u16::from(!self.footer.is_empty()));
        let gaps = room.saturating_sub(wanted.max(1)).min(1 + below);
        let rows = wanted.min(room - gaps);

        let blank = |show: bool| Block::new(size.width).with_height(u16::from(show));
        let follow = self.body.focus_row().unwrap_or(0);
        let start = if self.body.height() > rows {
            // Keep a row below the focus in view, such as a field's border.
            (follow + 2)
                .saturating_sub(rows)
                .min(self.body.height() - rows)
        } else {
            0
        };
        let mut screen = self.band.render(theme, size.width);
        screen.append(blank(gaps > 0));
        screen.append(self.body.window(start, rows).with_height(rows));
        screen.append(blank(gaps > 1));
        screen.append(self.footer);
        if keys > 0 {
            let pairs = self.keys.iter().map(|(key, text)| (&**key, &**text));
            screen.append(key_line(theme, size.width, pairs));
        }
        screen
    }
}

#[cfg(any(test, feature = "samples"))]
pub(crate) fn samples(theme: &Theme) -> Vec<super::Sample> {
    let theme = theme.clone();
    vec![(
        "screen: band, body, keys",
        Box::new(move |width| {
            let text = "Restore orders from an hour ago?";
            Screen::new(Band::new("backups").meta("orders"))
                .body(Block::text(width, text, crate::text::Style::new()))
                .keys([("enter", "restore"), ("esc", "back")])
                .render(&theme, Size::new(width, 24))
        }),
    )]
}
