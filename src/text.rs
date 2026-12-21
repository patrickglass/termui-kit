//! Styled text: colors, styles, spans, and lines, measured in terminal cells.
//!
//! The names follow the common Rust terminal UI vocabulary (`Span::styled`,
//! `Line::from`, `Style::new().fg(..)`) so code reads the same as elsewhere.
//! Two things go further: a [`Style`] can carry a hyperlink and an underline
//! kind, and text is measured by grapheme cluster, so an emoji sequence or a
//! letter with combining marks counts as one character of the width a terminal
//! gives it.

use std::borrow::Cow;
use std::fmt;
use std::ops::{BitOr, BitOrAssign};
use std::sync::Arc;

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// A terminal color. The sixteen named colors are the ANSI slots, which the
/// user's terminal theme defines: `Gray` is ANSI 7, `DarkGray` is ANSI 8, and
/// `White` is ANSI 15.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Color {
    /// The terminal's default foreground or background.
    #[default]
    Reset,
    /// ANSI color 0: black.
    Black,
    /// ANSI color 1: red.
    Red,
    /// ANSI color 2: green.
    Green,
    /// ANSI color 3: yellow.
    Yellow,
    /// ANSI color 4: blue.
    Blue,
    /// ANSI color 5: magenta.
    Magenta,
    /// ANSI color 6: cyan.
    Cyan,
    /// ANSI color 7: white, a light grey.
    Gray,
    /// ANSI color 8: bright black, a dark grey.
    DarkGray,
    /// ANSI color 9: bright red.
    LightRed,
    /// ANSI color 10: bright green.
    LightGreen,
    /// ANSI color 11: bright yellow.
    LightYellow,
    /// ANSI color 12: bright blue.
    LightBlue,
    /// ANSI color 13: bright magenta.
    LightMagenta,
    /// ANSI color 14: bright cyan.
    LightCyan,
    /// ANSI color 15: bright white.
    White,
    /// An entry of the xterm 256-color palette.
    Indexed(u8),
    /// A 24-bit color.
    Rgb(u8, u8, u8),
}

impl Color {
    /// The ANSI slot (0 to 15) of a named color.
    pub fn ansi_index(self) -> Option<u8> {
        Some(match self {
            Self::Black => 0,
            Self::Red => 1,
            Self::Green => 2,
            Self::Yellow => 3,
            Self::Blue => 4,
            Self::Magenta => 5,
            Self::Cyan => 6,
            Self::Gray => 7,
            Self::DarkGray => 8,
            Self::LightRed => 9,
            Self::LightGreen => 10,
            Self::LightYellow => 11,
            Self::LightBlue => 12,
            Self::LightMagenta => 13,
            Self::LightCyan => 14,
            Self::White => 15,
            Self::Reset | Self::Indexed(_) | Self::Rgb(..) => return None,
        })
    }

    /// The named color in ANSI slot `index` (0 to 15).
    pub fn from_ansi_index(index: u8) -> Option<Self> {
        const NAMED: [Color; 16] = [
            Color::Black,
            Color::Red,
            Color::Green,
            Color::Yellow,
            Color::Blue,
            Color::Magenta,
            Color::Cyan,
            Color::Gray,
            Color::DarkGray,
            Color::LightRed,
            Color::LightGreen,
            Color::LightYellow,
            Color::LightBlue,
            Color::LightMagenta,
            Color::LightCyan,
            Color::White,
        ];
        NAMED.get(usize::from(index)).copied()
    }
}

/// Text attributes, combined with `|`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Modifier(u16);

impl Modifier {
    /// Bold.
    pub const BOLD: Self = Self(1);
    /// Dim.
    pub const DIM: Self = Self(1 << 1);
    /// Italic.
    pub const ITALIC: Self = Self(1 << 2);
    /// Underlined. [`Style::underline`] says which kind.
    pub const UNDERLINED: Self = Self(1 << 3);
    /// Blinks slowly.
    pub const SLOW_BLINK: Self = Self(1 << 4);
    /// Blinks fast.
    pub const RAPID_BLINK: Self = Self(1 << 5);
    /// Foreground and background swapped.
    pub const REVERSED: Self = Self(1 << 6);
    /// Hidden, but still taking its cells.
    pub const HIDDEN: Self = Self(1 << 7);
    /// Struck through.
    pub const CROSSED_OUT: Self = Self(1 << 8);
    /// Every attribute, for clearing all of them.
    pub const ALL: Self = Self((1 << 9) - 1);

    /// No attributes.
    pub const fn empty() -> Self {
        Self(0)
    }

    /// True when no attribute is set.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// True when every attribute in `other` is set here.
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// True when any attribute in `other` is set here.
    pub const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    /// The attributes in either set.
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// The attributes in this set that are not in `other`.
    pub const fn difference(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    /// Add the attributes in `other`.
    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    /// Take away the attributes in `other`.
    pub fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }
}

impl BitOr for Modifier {
    type Output = Self;
    fn bitor(self, other: Self) -> Self {
        self.union(other)
    }
}

impl BitOrAssign for Modifier {
    fn bitor_assign(&mut self, other: Self) {
        self.insert(other);
    }
}

/// How text is underlined. Terminals without styled underlines show a single
/// underline for every kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Underline {
    /// One straight line.
    #[default]
    Single,
    /// Two straight lines.
    Double,
    /// A wavy line.
    Curly,
    /// Dots.
    Dotted,
    /// Dashes.
    Dashed,
}

/// A hyperlink target, written as an OSC 8 link by terminals that support it.
/// The target never contains control characters: they are removed when the
/// link is made, so a link cannot smuggle escape sequences.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Link(Arc<str>);

impl Link {
    /// A link to `target`, a URL.
    pub fn new(target: &str) -> Self {
        let clean: String = target.chars().filter(|ch| !ch.is_control()).collect();
        Self(clean.into())
    }

    /// The URL.
    pub fn target(&self) -> &str {
        &self.0
    }
}

/// How text looks. Every field is optional: `None` means "not set here", so
/// [`Style::patch`] lays one style over another and keeps what the top leaves
/// unset.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Style {
    /// The text color.
    pub fg: Option<Color>,
    /// The background color.
    pub bg: Option<Color>,
    /// The underline's color. `None` leaves it the text's color.
    pub underline_color: Option<Color>,
    /// The underline's kind; underlining itself is [`Modifier::UNDERLINED`].
    pub underline: Option<Underline>,
    /// Attributes this style turns on.
    pub add_modifier: Modifier,
    /// Attributes this style turns off when laid over another.
    pub sub_modifier: Modifier,
    /// The link the text opens.
    pub link: Option<Link>,
}

impl AsRef<Style> for Style {
    fn as_ref(&self) -> &Style {
        self
    }
}

impl Style {
    /// A style that sets nothing.
    pub const fn new() -> Self {
        Self {
            fg: None,
            bg: None,
            underline_color: None,
            underline: None,
            add_modifier: Modifier::empty(),
            sub_modifier: Modifier::empty(),
            link: None,
        }
    }

    /// A style that resets everything: default colors and no attributes.
    pub const fn reset() -> Self {
        Self {
            fg: Some(Color::Reset),
            bg: Some(Color::Reset),
            underline_color: Some(Color::Reset),
            underline: None,
            add_modifier: Modifier::empty(),
            sub_modifier: Modifier::ALL,
            link: None,
        }
    }

    /// Set the text color.
    #[must_use]
    pub fn fg(mut self, color: Color) -> Self {
        self.fg = Some(color);
        self
    }

    /// Set the background color.
    #[must_use]
    pub fn bg(mut self, color: Color) -> Self {
        self.bg = Some(color);
        self
    }

    /// Set the underline's color.
    #[must_use]
    pub fn underline_color(mut self, color: Color) -> Self {
        self.underline_color = Some(color);
        self
    }

    /// Underline with `kind`.
    #[must_use]
    pub fn underlined(mut self, kind: Underline) -> Self {
        self.underline = Some(kind);
        self.add_modifier(Modifier::UNDERLINED)
    }

    /// Turn attributes on.
    #[must_use]
    pub fn add_modifier(mut self, modifier: Modifier) -> Self {
        self.sub_modifier.remove(modifier);
        self.add_modifier.insert(modifier);
        self
    }

    /// Turn attributes off, also when this style is laid over another.
    #[must_use]
    pub fn remove_modifier(mut self, modifier: Modifier) -> Self {
        self.add_modifier.remove(modifier);
        self.sub_modifier.insert(modifier);
        self
    }

    /// Make the text a link to `target`.
    #[must_use]
    pub fn link(mut self, target: &str) -> Self {
        self.link = Some(Link::new(target));
        self
    }

    /// True when this style turns on every attribute in `modifier`.
    pub fn has_modifier(&self, modifier: Modifier) -> bool {
        self.add_modifier.contains(modifier)
    }

    /// `other` laid over this style: what `other` sets wins, the rest stays.
    /// Takes a style or a reference to one.
    #[must_use]
    pub fn patch(mut self, other: impl AsRef<Style>) -> Self {
        let other = other.as_ref();
        self.fg = other.fg.or(self.fg);
        self.bg = other.bg.or(self.bg);
        self.underline_color = other.underline_color.or(self.underline_color);
        self.underline = other.underline.or(self.underline);
        self.add_modifier = self
            .add_modifier
            .difference(other.sub_modifier)
            .union(other.add_modifier);
        self.sub_modifier = self
            .sub_modifier
            .difference(other.add_modifier)
            .union(other.sub_modifier);
        if other.link.is_some() {
            self.link.clone_from(&other.link);
        }
        self
    }
}

/// Escape characters that can control a terminal or change text direction, so
/// untrusted text is shown, never executed. Newlines are kept. Escaping is
/// idempotent: escaped text contains no further controls.
pub fn safe_text(text: &str) -> Cow<'_, str> {
    let unsafe_char = |ch: char| {
        (ch.is_control() && ch != '\n')
            || matches!(ch as u32, 0x061c | 0x200e..=0x200f | 0x202a..=0x202e | 0x2066..=0x2069)
    };
    if !text.chars().any(unsafe_char) {
        return Cow::Borrowed(text);
    }
    let mut safe = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        if unsafe_char(ch) {
            safe.push_str(&format!("\\u{{{:x}}}", ch as u32));
        } else {
            safe.push(ch);
        }
    }
    Cow::Owned(safe)
}

/// The cells one grapheme takes: 0, 1, or 2.
///
/// The width is unicode-width's width of the whole grapheme, so an emoji
/// sequence (a ZWJ sequence, a flag, a character with VS16) takes the 2 cells
/// of its presentation and a letter with combining marks takes 1. Anything
/// wider is capped at 2: a cell holds one grapheme, wide characters cover one
/// more cell, and terminals draw a grapheme in one or two columns. The few
/// graphemes unicode-width measures wider, such as U+17D8 (3, the width of
/// the sequence it stands for), take 2. A terminal that draws a grapheme
/// narrower than this does not shift the rest of the row, because the
/// renderer moves the cursor explicitly after any wide or multi-code-point
/// grapheme. A grapheme of only control characters takes no cells (controls
/// are escaped before drawing; see [`safe_text`]), and so does a mark with no
/// character before it to join.
pub fn grapheme_width(grapheme: &str) -> usize {
    if grapheme.chars().all(char::is_control) {
        return 0;
    }
    grapheme.width().min(2)
}

/// Width of `text` in terminal cells, by grapheme. Newlines count as nothing.
pub fn width(text: &str) -> usize {
    text.graphemes(true).map(grapheme_width).sum()
}

/// A piece of text in one style.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Span {
    /// The text.
    pub content: Cow<'static, str>,
    /// Its style, laid over its line's style.
    pub style: Style,
}

impl Span {
    /// Text with no style of its own.
    pub fn raw(content: impl Into<Cow<'static, str>>) -> Self {
        Self {
            content: content.into(),
            style: Style::new(),
        }
    }

    /// Text in `style`.
    pub fn styled(content: impl Into<Cow<'static, str>>, style: Style) -> Self {
        Self {
            content: content.into(),
            style,
        }
    }

    /// The same text in `style`.
    #[must_use]
    pub fn style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }

    /// `style` laid over this span's style.
    #[must_use]
    pub fn patch_style(mut self, style: &Style) -> Self {
        self.style = self.style.patch(style);
        self
    }

    /// Width in terminal cells.
    pub fn width(&self) -> usize {
        width(&self.content)
    }
}

impl From<&'static str> for Span {
    fn from(content: &'static str) -> Self {
        Self::raw(content)
    }
}

impl From<String> for Span {
    fn from(content: String) -> Self {
        Self::raw(content)
    }
}

/// One grapheme and the style it is drawn in. `symbol` borrows from the
/// line when the grapheme lies inside one span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyledGrapheme<'a> {
    /// The grapheme.
    pub symbol: Cow<'a, str>,
    /// Its style, with the line's style under it.
    pub style: Style,
}

/// One row of styled text. The line's own style sits under each span's.
///
/// Graphemes are found in the line's whole text, not span by span: a
/// combining mark, a variation selector, or a joiner at the start of a span
/// joins the grapheme before it, as it does in the text the terminal shows.
/// A grapheme that crosses spans takes the style of the span it starts in.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Line {
    /// The styled runs, in order.
    pub spans: Vec<Span>,
    /// The style under every span.
    pub style: Style,
}

impl Line {
    /// A line of text with no style of its own.
    pub fn raw(content: impl Into<Cow<'static, str>>) -> Self {
        Self::from(Span::raw(content))
    }

    /// Text in `style`, as the line's style.
    pub fn styled(content: impl Into<Cow<'static, str>>, style: Style) -> Self {
        Self {
            spans: vec![Span::raw(content)],
            style,
        }
    }

    /// Width in terminal cells of the line's whole text, so a grapheme that
    /// crosses spans counts once.
    pub fn width(&self) -> usize {
        width(&self.text())
    }

    /// The text of every span, borrowed when there is at most one.
    pub(crate) fn text(&self) -> Cow<'_, str> {
        match self.spans.as_slice() {
            [] => Cow::Borrowed(""),
            [span] => Cow::Borrowed(&span.content),
            spans => Cow::Owned(spans.iter().map(|span| &*span.content).collect()),
        }
    }

    /// Add a span at the end.
    pub fn push_span(&mut self, span: impl Into<Span>) {
        self.spans.push(span.into());
    }

    /// The same line with `style` as its style.
    #[must_use]
    pub fn style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }

    /// Every grapheme of the line's whole text with its style: `base`, then
    /// the line's style, then the style of the span the grapheme starts in.
    pub fn styled_graphemes<'a>(
        &'a self,
        base: &Style,
    ) -> impl Iterator<Item = StyledGrapheme<'a>> + 'a {
        StyledGraphemes {
            spans: &self.spans,
            line_style: base.clone().patch(&self.style),
            text: self.text(),
            at: 0,
            span: 0,
            span_start: 0,
            style: None,
        }
    }
}

/// The iterator behind [`Line::styled_graphemes`].
struct StyledGraphemes<'a> {
    spans: &'a [Span],
    line_style: Style,
    /// The line's whole text, which grapheme boundaries are found in.
    text: Cow<'a, str>,
    /// Byte offset in `text` of the next grapheme.
    at: usize,
    /// The span the next grapheme starts in, and its byte offset in `text`.
    span: usize,
    span_start: usize,
    /// The style of `span`, once worked out.
    style: Option<Style>,
}

impl<'a> Iterator for StyledGraphemes<'a> {
    type Item = StyledGrapheme<'a>;

    fn next(&mut self) -> Option<StyledGrapheme<'a>> {
        let start = self.at;
        let len = self.text[start..].graphemes(true).next()?.len();
        let end = start + len;
        self.at = end;
        let spans = self.spans;
        while self.span_start + spans[self.span].content.len() <= start {
            self.span_start += spans[self.span].content.len();
            self.span += 1;
            self.style = None;
        }
        let span = &spans[self.span];
        let symbol = if end - self.span_start <= span.content.len() {
            Cow::Borrowed(&span.content[start - self.span_start..end - self.span_start])
        } else {
            Cow::Owned(self.text[start..end].to_owned())
        };
        let style = self
            .style
            .get_or_insert_with(|| self.line_style.clone().patch(&span.style))
            .clone();
        Some(StyledGrapheme { symbol, style })
    }
}

impl From<Span> for Line {
    fn from(span: Span) -> Self {
        Self {
            spans: vec![span],
            style: Style::new(),
        }
    }
}

impl From<Vec<Span>> for Line {
    fn from(spans: Vec<Span>) -> Self {
        Self {
            spans,
            style: Style::new(),
        }
    }
}

impl From<&'static str> for Line {
    fn from(content: &'static str) -> Self {
        Self::raw(content)
    }
}

impl From<String> for Line {
    fn from(content: String) -> Self {
        Self::raw(content)
    }
}

impl fmt::Display for Line {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for span in &self.spans {
            f.write_str(&span.content)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_count_graphemes_not_code_points() {
        assert_eq!(width("abc"), 3);
        assert_eq!(width("漢字"), 4);
        // e + combining acute accent is one cell.
        assert_eq!(width("e\u{301}"), 1);
        // A family emoji joined by zero-width joiners is one wide character.
        assert_eq!(width("👨\u{200d}👩\u{200d}👧"), 2);
        // Face palm with skin tone, ZWJ, male sign, VS16: one wide character.
        assert_eq!(width("🤦🏼\u{200d}♂\u{fe0f}"), 2);
        assert_eq!(width("a\nb"), 2);
        assert_eq!(width("\x1b"), 0);
    }

    #[test]
    fn patch_keeps_what_the_top_style_leaves_unset() {
        let base = Style::new()
            .fg(Color::Red)
            .bg(Color::Blue)
            .add_modifier(Modifier::BOLD);
        let top = Style::new()
            .fg(Color::Green)
            .remove_modifier(Modifier::BOLD)
            .add_modifier(Modifier::ITALIC);
        let patched = base.patch(&top);
        assert_eq!(patched.fg, Some(Color::Green));
        assert_eq!(patched.bg, Some(Color::Blue));
        assert!(patched.has_modifier(Modifier::ITALIC));
        assert!(!patched.has_modifier(Modifier::BOLD));
        assert!(patched.sub_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn reset_clears_colors_and_every_attribute() {
        let patched = Style::new()
            .fg(Color::Red)
            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
            .patch(Style::reset());
        assert_eq!(patched.fg, Some(Color::Reset));
        assert!(patched.add_modifier.is_empty());
    }

    #[test]
    fn links_drop_control_characters_and_survive_patching() {
        let link = Link::new("https://example.com/\x1b]8;;evil\x07");
        assert_eq!(link.target(), "https://example.com/]8;;evil");
        let linked = Style::new().link("https://a.example");
        assert_eq!(
            Style::new()
                .fg(Color::Red)
                .patch(&linked)
                .link
                .map(|l| l.target().to_owned()),
            Some("https://a.example".into())
        );
        assert!(linked.clone().patch(Style::new()).link.is_some());
    }

    #[test]
    fn styled_underlines_set_the_kind_and_the_attribute() {
        let style = Style::new().underlined(Underline::Curly);
        assert_eq!(style.underline, Some(Underline::Curly));
        assert!(style.has_modifier(Modifier::UNDERLINED));
    }

    #[test]
    fn safe_text_escapes_controls_and_direction_marks_once() {
        assert_eq!(
            safe_text("hello\x1b\x07\r\u{009b}\u{202e}\n\tworld"),
            "hello\\u{1b}\\u{7}\\u{d}\\u{9b}\\u{202e}\n\\u{9}world"
        );
        assert!(matches!(safe_text("plain"), Cow::Borrowed(_)));
        assert_eq!(safe_text(&safe_text("\x1b")), safe_text("\x1b"));
    }

    #[test]
    fn styled_graphemes_layer_base_line_and_span_styles() {
        let line = Line::from(vec![
            Span::styled("a", Style::new().fg(Color::Red)),
            Span::raw("e\u{301}"),
        ])
        .style(Style::new().bg(Color::Blue));
        let graphemes: Vec<_> = line
            .styled_graphemes(&Style::new().add_modifier(Modifier::BOLD))
            .collect();
        assert_eq!(graphemes.len(), 2);
        assert_eq!(graphemes[1].symbol, "e\u{301}");
        assert_eq!(graphemes[0].style.fg, Some(Color::Red));
        assert_eq!(graphemes[0].style.bg, Some(Color::Blue));
        assert!(graphemes[1].style.has_modifier(Modifier::BOLD));
        assert_eq!(line.to_string(), "ae\u{301}");
        assert_eq!(line.width(), 2);
    }

    /// Graphemes and the cells each takes, written out by hand: CJK, combining
    /// marks, a ZWJ sequence with a skin tone, VS16, flags, Hangul jamo, and
    /// U+17D8, which unicode-width measures as 3.
    const CASES: [(&str, &[(&str, usize)]); 10] = [
        ("漢字", &[("漢", 2), ("字", 2)]),
        ("e\u{301}x", &[("e\u{301}", 1), ("x", 1)]),
        ("n\u{303}\u{301}", &[("n\u{303}\u{301}", 1)]),
        ("👩🏽\u{200d}💻!", &[("👩🏽\u{200d}💻", 2), ("!", 1)]),
        ("✈\u{fe0f}a", &[("✈\u{fe0f}", 2), ("a", 1)]),
        ("✈a", &[("✈", 1), ("a", 1)]),
        ("🇯🇵🇺🇸", &[("🇯🇵", 2), ("🇺🇸", 2)]),
        ("\u{1100}\u{1161}", &[("\u{1100}\u{1161}", 2)]),
        ("\u{17d8}", &[("\u{17d8}", 2)]),
        ("a\u{301}\u{200d}", &[("a\u{301}\u{200d}", 1)]),
    ];

    /// `text` cut into spans at the byte offsets in `cuts`, all in `style`.
    fn split(text: &str, cuts: &[usize], styles: &[Style]) -> Line {
        let mut bounds = vec![0];
        bounds.extend_from_slice(cuts);
        bounds.push(text.len());
        Line::from(
            bounds
                .windows(2)
                .enumerate()
                .map(|(index, pair)| {
                    Span::styled(
                        text[pair[0]..pair[1]].to_owned(),
                        styles[index % styles.len()].clone(),
                    )
                })
                .collect::<Vec<_>>(),
        )
    }

    fn symbols(line: &Line) -> Vec<(String, usize)> {
        line.styled_graphemes(&Style::new())
            .map(|g| (g.symbol.to_string(), grapheme_width(&g.symbol)))
            .collect()
    }

    #[test]
    fn grapheme_widths_follow_the_width_policy() {
        for (text, graphemes) in CASES {
            for (grapheme, cells) in graphemes {
                assert_eq!(grapheme_width(grapheme), *cells, "{grapheme:?}");
            }
            let total: usize = graphemes.iter().map(|(_, cells)| cells).sum();
            assert_eq!(width(text), total, "{text:?}");
        }
        // Controls and a mark with nothing to join take no cells.
        assert_eq!(grapheme_width("\x1b"), 0);
        assert_eq!(grapheme_width("\r\n"), 0);
        assert_eq!(grapheme_width("\u{301}"), 0);
        assert_eq!(grapheme_width(" "), 1);
    }

    #[test]
    fn a_line_split_at_any_code_point_keeps_its_graphemes_and_width() {
        let plain = Style::new();
        for (text, graphemes) in CASES {
            let expected: Vec<(String, usize)> = graphemes
                .iter()
                .map(|(grapheme, cells)| ((*grapheme).to_owned(), *cells))
                .collect();
            let total: usize = graphemes.iter().map(|(_, cells)| cells).sum();
            let cuts: Vec<usize> = text.char_indices().map(|(at, _)| at).skip(1).collect();
            for &cut in &cuts {
                let line = split(text, &[cut], std::slice::from_ref(&plain));
                assert_eq!(symbols(&line), expected, "{text:?} cut at {cut}");
                assert_eq!(line.width(), total, "{text:?} cut at {cut}");
                assert_eq!(line.to_string(), text);
            }
            // One span per code point.
            let line = split(text, &cuts, std::slice::from_ref(&plain));
            assert_eq!(symbols(&line), expected, "{text:?} cut everywhere");
            assert_eq!(line.width(), total, "{text:?} cut everywhere");
        }
    }

    #[test]
    fn a_grapheme_across_spans_takes_the_style_of_the_span_it_starts_in() {
        let red = Style::new().fg(Color::Red);
        let blue = Style::new().fg(Color::Blue);
        let line = Line::from(vec![
            Span::styled("ae", red.clone()),
            Span::styled("\u{301}b", blue.clone()),
            Span::raw(""),
            Span::styled("🇯", red.clone()),
            Span::styled("🇵", blue.clone()),
        ]);
        let graphemes: Vec<_> = line.styled_graphemes(&Style::new()).collect();
        let shown: Vec<(&str, Option<Color>)> =
            graphemes.iter().map(|g| (&*g.symbol, g.style.fg)).collect();
        assert_eq!(
            shown,
            [
                ("a", Some(Color::Red)),
                ("e\u{301}", Some(Color::Red)),
                ("b", Some(Color::Blue)),
                ("🇯🇵", Some(Color::Red)),
            ]
        );
        // Graphemes inside one span borrow from it; one that crosses is owned.
        let owned: Vec<bool> = graphemes
            .iter()
            .map(|g| matches!(g.symbol, Cow::Owned(_)))
            .collect();
        assert_eq!(owned, [false, true, false, true]);
        assert_eq!(line.width(), 5);
    }

    #[test]
    fn named_colors_round_trip_through_their_ansi_slots() {
        for index in 0..16 {
            let color = Color::from_ansi_index(index).unwrap();
            assert_eq!(color.ansi_index(), Some(index));
        }
        assert_eq!(Color::Rgb(1, 2, 3).ansi_index(), None);
        assert_eq!(Color::from_ansi_index(16), None);
    }
}
