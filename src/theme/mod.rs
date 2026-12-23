//! Themes: colors with fallbacks, gradients, glyphs, and the styles widgets use.
//!
//! A theme is data. Colors are [`Paint`]s: a truecolor value for dark and for
//! light backgrounds plus the ANSI slot to use on 16-color terminals, chosen
//! by a person rather than computed, so status colors stay on the slots the
//! user's terminal theme recolors. A theme is resolved once for a terminal
//! ([`Colors`]: its color depth and background) into a [`Theme`] of concrete
//! [`Style`]s, which widgets read. Changing theme, or learning the terminal's
//! background, means resolving again; nothing global changes.
//!
//! # Theme files
//!
//! Themes are TOML (the `theme-files` feature, on by default). A file has a
//! `name`, an optional `extends`, and five tables. Each entry in a table
//! replaces the same entry of the theme it extends; entries the file does not
//! name are inherited. A theme that extends nothing gets the built-in
//! `default` for any core role or glyph it leaves out.
//!
//! ```toml
//! name = "steel"
//! extends = "default"
//!
//! [palette]                       # named colors, each with its own 16-color slot
//! graphite = { dark = "#84848f", light = "#71717a", ansi = "bright-black" }
//!
//! [roles]                         # text styles, core and app-defined
//! accent = { bold = true }
//! muted = { fg = "graphite" }
//! link = { fg = "cyan", underline = "single" }
//!
//! [gradients]                     # fades: dark and light stops, one ANSI slot
//! hero = { dark = ["#ffffff", "#b4b4bc", "#5c5c66"], light = ["#18181b", "#52525b", "#a1a1aa"], ansi = "white" }
//!
//! [glyphs]                        # characters and timings, core and app-defined
//! border = "rounded"
//! spinner = ["✻", "✶", "✷", "✸"]
//! spinner-interval-ms = 250
//! pointer = "❯"
//! ```
//!
//! Names use lowercase letters, digits, and hyphens. A color in a role is one
//! of: a palette name; an ANSI name (`black`, `red`, `green`, `yellow`,
//! `blue`, `magenta`, `cyan`, `gray`, `dark-gray`, `light-red`,
//! `light-green`, `light-yellow`, `light-blue`, `light-magenta`,
//! `light-cyan`, `white`, or `reset`; `grey`, `dark-grey`, and
//! `bright-*` are aliases, and `bright-black` is `dark-gray`); `indexed:N`
//! for entry N of the 256-color palette; `"#rrggbb"`, which has no 16-color
//! slot of its own and shows the terminal's default color there; or an inline
//! table `{ dark, light, ansi }`. The same forms work in `[palette]`.
//!
//! A role takes `fg`, `bg`, `underline-color`, and the attributes `bold`,
//! `dim`, `italic`, `reversed`, and `crossed-out` (true or false), and
//! `underline` (false, true for a plain underline, or one of `single`,
//! `double`, `curly`, `dotted`, `dashed`). A gradient takes `dark` and `light`
//! (lists of `#rrggbb` stops) and `ansi`. The `border` glyph is a preset
//! (`rounded`, `square`, `heavy`, `double`, `ascii`) or a table of six
//! characters (`top-left`, `top-right`, `bottom-left`, `bottom-right`,
//! `horizontal`, `vertical`). `spinner` is a list of strings,
//! `spinner-interval-ms` a whole number, and the other core glyphs
//! (`pointer`, `rule`, `bullet`, `check`, `cross`, `pending`, `separator`,
//! `step-up`, `step-down`) strings. An app glyph takes its kind from its value: a string, a list of strings, a
//! number, or a border table.
//!
//! Unknown keys, bad values, undefined palette names, and `extends` loops or
//! missing parents are errors that name the theme and the place.
//!
//! # Using a theme
//!
//! ```ignore
//! let mut themes = ThemeSet::builtin();
//! themes.add_dir(&config_dir.join("themes"))?;
//! let spec = themes.spec("steel")?;
//! let colors = Colors { depth: ColorDepth::TrueColor, background: Background::Dark };
//! let theme = spec.theme(colors)?;             // the core roles and glyphs
//! let live = spec.style("live", colors)?;      // an app-defined role
//! let hero = spec.gradient("hero", colors)?;   // a fade, for these colors
//! ```

mod builtin;
mod error;
#[cfg(feature = "theme-files")]
mod file;
mod set;
mod spec;

pub use error::ThemeError;
pub use set::ThemeSet;
pub use spec::{ColorRef, Glyph, RoleSpec, ThemeFile, ThemeSpec, Underlining};

use crate::layout::BorderSet;
use unicode_segmentation::UnicodeSegmentation;

use crate::text::{Color, Line, Span, Style, grapheme_width, width};

/// How many colors the terminal shows. Read from the environment by
/// [`crate::term`]; tests set it directly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ColorDepth {
    /// `NO_COLOR` is set: no colors at all. Attributes (bold, faint,
    /// underline, reversed) still show.
    NoColor,
    /// The 16 ANSI colors, which the user's terminal theme defines.
    #[default]
    Ansi16,
    /// The xterm 256-color palette.
    Ansi256,
    /// 24-bit color.
    TrueColor,
}

/// Whether the terminal's background is dark or light. Unknown means dark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Background {
    /// Light text on a dark background.
    #[default]
    Dark,
    /// Dark text on a light background.
    Light,
}

/// What the terminal can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Colors {
    /// How many colors the terminal draws.
    pub depth: ColorDepth,
    /// Whether its background is dark or light.
    pub background: Background,
}

/// A 24-bit color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// Parse `#rrggbb` or `rrggbb`.
    pub fn parse_hex(text: &str) -> Option<Self> {
        let hex = text.strip_prefix('#').unwrap_or(text);
        if hex.len() != 6 || !hex.is_ascii() {
            return None;
        }
        let channel = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
        Some(Self(channel(0)?, channel(2)?, channel(4)?))
    }

    /// How well one color reads on the other: the WCAG contrast ratio, from 1
    /// (the same) to 21 (black on white). Text needs 4.5.
    pub fn contrast(self, other: Rgb) -> f32 {
        let light = |Rgb(red, green, blue): Rgb| {
            let part = |value: u8| {
                let value = f32::from(value) / 255.0;
                if value <= 0.040_45 {
                    value / 12.92
                } else {
                    ((value + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * part(red) + 0.7152 * part(green) + 0.0722 * part(blue) + 0.05
        };
        let (one, two) = (light(self), light(other));
        one.max(two) / one.min(two)
    }

    /// The color moved toward `end` just far enough to read on `page`.
    fn readable_on(self, page: Rgb, end: Rgb) -> Rgb {
        (0..=20_u8)
            .map(|step| Rgb::along(&[self, end], f32::from(step) / 20.0))
            .find(|color| color.contrast(page) >= 4.5)
            .unwrap_or(end)
    }

    /// The ANSI color of the nearest hue, or grey for a color without one.
    fn ansi_hue(self) -> Color {
        let Rgb(red, green, blue) = self;
        let (low, high) = (red.min(green).min(blue), red.max(green).max(blue));
        if high - low < 32 {
            return Color::Reset;
        }
        let middle = low + (high - low) / 2;
        match (red > middle, green > middle, blue > middle) {
            (true, false, false) => Color::Red,
            (false, true, false) => Color::Green,
            (true, true, false) => Color::Yellow,
            (true, false, true) => Color::Magenta,
            (false, true, true) => Color::Cyan,
            _ => Color::Blue,
        }
    }

    /// The color `t` (0 to 1) along a gradient through `stops`.
    pub fn along(stops: &[Rgb], t: f32) -> Rgb {
        let Some(last) = stops.len().checked_sub(1) else {
            return Rgb(0, 0, 0);
        };
        if last == 0 {
            return stops[0];
        }
        let position = t.clamp(0.0, 1.0) * last as f32;
        let index = (position.floor() as usize).min(last - 1);
        let (from, to) = (stops[index], stops[index + 1]);
        let fraction = position - index as f32;
        let mix =
            |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * fraction).round() as u8;
        Rgb(mix(from.0, to.0), mix(from.1, to.1), mix(from.2, to.2))
    }

    /// The nearest entry in the xterm 256-color palette: the 6x6x6 cube or
    /// the 24-step grey ramp, whichever is closer.
    pub fn nearest_256(self) -> u8 {
        const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
        let level = |value: u8| {
            (0..LEVELS.len())
                .min_by_key(|&index| LEVELS[index].abs_diff(value))
                .unwrap_or(0)
        };
        let (r, g, b) = (level(self.0), level(self.1), level(self.2));
        let cube = Rgb(LEVELS[r], LEVELS[g], LEVELS[b]);
        let average = (u16::from(self.0) + u16::from(self.1) + u16::from(self.2)) / 3;
        let step = (average.saturating_sub(8) as f32 / 10.0).round().min(23.0) as u8;
        let grey_value = 8 + step * 10;
        let grey = Rgb(grey_value, grey_value, grey_value);
        if self.distance(cube) <= self.distance(grey) {
            16 + 36 * r as u8 + 6 * g as u8 + b as u8
        } else {
            232 + step
        }
    }

    fn distance(self, other: Rgb) -> u32 {
        let d = |a: u8, b: u8| u32::from(a.abs_diff(b)).pow(2);
        d(self.0, other.0) + d(self.1, other.1) + d(self.2, other.2)
    }
}

impl std::fmt::Display for Rgb {
    /// `#rrggbb`, which [`Rgb::parse_hex`] reads.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
}

impl Colors {
    /// `rgb` as this terminal can show it: itself in truecolor, the nearest
    /// 256-color entry, `ansi` on 16 colors, or no color with `NO_COLOR`.
    pub fn show(self, rgb: Rgb, ansi: Color) -> Option<Color> {
        match self.depth {
            ColorDepth::NoColor => None,
            ColorDepth::Ansi16 => Some(ansi),
            ColorDepth::Ansi256 => Some(Color::Indexed(rgb.nearest_256())),
            ColorDepth::TrueColor => Some(Color::Rgb(rgb.0, rgb.1, rgb.2)),
        }
    }

    /// A style with `rgb` as its foreground, or no color.
    pub fn fg(self, rgb: Rgb, ansi: Color) -> Style {
        match self.show(rgb, ansi) {
            Some(color) => Style::new().fg(color),
            None => Style::new(),
        }
    }
}

/// A themed color: truecolor values for dark and light backgrounds, and the
/// color to use on 16-color terminals. A paint with no truecolor values uses
/// its 16-color slot at every depth, which keeps the user's terminal colors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Paint {
    /// The color on a dark background.
    pub dark: Option<Rgb>,
    /// The color on a light background.
    pub light: Option<Rgb>,
    /// The color on 16-color terminals, and at every depth when there is no
    /// truecolor value. A named ANSI color, or an indexed one.
    pub ansi: Color,
}

impl Paint {
    /// A color that is always this ANSI slot.
    pub const fn ansi(color: Color) -> Self {
        Self {
            dark: None,
            light: None,
            ansi: color,
        }
    }

    /// A truecolor value on both backgrounds, falling back to `ansi`.
    pub const fn rgb(rgb: Rgb, ansi: Color) -> Self {
        Self {
            dark: Some(rgb),
            light: Some(rgb),
            ansi,
        }
    }

    /// The concrete color for a terminal, or none under `NO_COLOR`.
    pub fn resolve(&self, colors: Colors) -> Option<Color> {
        let rgb = match colors.background {
            Background::Dark => self.dark.or(self.light),
            Background::Light => self.light.or(self.dark),
        };
        match (colors.depth, rgb) {
            (ColorDepth::NoColor, _) => None,
            (ColorDepth::Ansi16, _) | (_, None) => Some(self.ansi),
            (ColorDepth::Ansi256, Some(rgb)) => Some(Color::Indexed(rgb.nearest_256())),
            (ColorDepth::TrueColor, Some(rgb)) => Some(Color::Rgb(rgb.0, rgb.1, rgb.2)),
        }
    }
}

/// A fade between colors, for each background, with one 16-color slot.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Gradient {
    /// The stops on a dark background, first to last.
    pub dark: Vec<Rgb>,
    /// The stops on a light background, first to last.
    pub light: Vec<Rgb>,
    /// The one color used on 16-color terminals.
    pub ansi: Color,
}

impl Gradient {
    /// The stops that apply to a terminal's background: the light stops on a
    /// light background when there are any, otherwise the dark ones.
    pub fn stops(&self, colors: Colors) -> &[Rgb] {
        match colors.background {
            Background::Dark if !self.dark.is_empty() => &self.dark,
            Background::Light if !self.light.is_empty() => &self.light,
            _ if self.dark.is_empty() => &self.light,
            _ => &self.dark,
        }
    }

    /// The color `t` (0 to 1) along the fade for a terminal: blended in
    /// truecolor, snapped to the 256-color palette, the 16-color slot, or none.
    pub fn at(&self, t: f32, colors: Colors) -> Option<Color> {
        let stops = self.stops(colors);
        if stops.is_empty() {
            return Paint::ansi(self.ansi).resolve(colors);
        }
        let rgb = Rgb::along(stops, t);
        colors.show(rgb, self.ansi)
    }
}

/// The characters a theme draws with. The core glyphs are the ones the
/// library's own widgets draw; an app adds its own names next to them in the
/// theme file.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Glyphs {
    /// The box border.
    pub border: BorderSet,
    /// The working spinner's frames, shown in turn.
    pub spinner: Vec<String>,
    /// Milliseconds per spinner frame.
    pub spinner_interval_ms: u64,
    /// Marks the selected row of a list or choice.
    pub pointer: String,
    /// A horizontal line that divides sections.
    pub rule: String,
    /// Starts a line that is one item among several, such as a tool event.
    pub bullet: String,
    /// Marks an item that finished or passed.
    pub check: String,
    /// Marks an item that failed.
    pub cross: String,
    /// Marks an item that has not started.
    pub pending: String,
    /// Separates fields that share one line, such as status fields.
    pub separator: String,
    /// The arrow that makes a number larger.
    pub step_up: String,
    /// The arrow that makes a number smaller.
    pub step_down: String,
}

impl Default for Glyphs {
    fn default() -> Self {
        Self {
            border: BorderSet::rounded(),
            spinner: ["✻", "✶", "✷", "✸"].map(str::to_owned).to_vec(),
            spinner_interval_ms: 250,
            pointer: "❯".to_owned(),
            rule: "─".to_owned(),
            bullet: "●".to_owned(),
            check: "✓".to_owned(),
            cross: "✗".to_owned(),
            pending: "○".to_owned(),
            separator: "·".to_owned(),
            step_up: "▴".to_owned(),
            step_down: "▾".to_owned(),
        }
    }
}

/// How much care a screen asks for. Its [`Theme::band`] shows this before
/// anyone reads a word.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Tone {
    /// Routine work, in the app's own color.
    #[default]
    Calm,
    /// Work that interrupts something.
    Warning,
    /// Work that destroys something.
    Danger,
}

/// The band's fade for each [`Tone`]: the gradients `band`, `band-warning`,
/// and `band-danger`. An app makes a theme its own by setting `band`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Bands {
    /// The fade for [`Tone::Calm`].
    pub calm: Gradient,
    /// The fade for [`Tone::Warning`].
    pub warning: Gradient,
    /// The fade for [`Tone::Danger`].
    pub danger: Gradient,
}

/// A theme resolved for one terminal: concrete styles for each role, and the
/// glyphs. Widgets take their styles from here.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Theme {
    /// The terminal's colors this theme was resolved for.
    pub colors: Colors,
    /// Primary emphasis: selection, focus, the active choice.
    pub accent: Style,
    /// Secondary text: hints, results, placeholders.
    pub muted: Style,
    /// Box borders and rules.
    pub border: Style,
    /// Finished work.
    pub success: Style,
    /// Attention without failure: running work, an active mode.
    pub warning: Style,
    /// Failure, and actions that destroy something.
    pub error: Style,
    /// Code in text: inline code and code blocks.
    pub code: Style,
    /// The characters of a filter query that matched, in a filtered list.
    pub matched: Style,
    /// Added and removed lines in a diff, and the changed words within them.
    pub diff_added: Style,
    /// Removed lines in a diff.
    pub diff_removed: Style,
    /// The changed words within added lines.
    pub diff_added_word: Style,
    /// The changed words within removed lines.
    pub diff_removed_word: Style,
    /// The fill behind the selected row of a list. The pointer marks the row
    /// too, so a theme may leave this empty, as `default` does.
    pub selected: Style,
    /// The fades behind a [`Band`](crate::widgets::band::Band).
    pub bands: Bands,
    /// The characters widgets draw with.
    pub glyphs: Glyphs,
}

impl Theme {
    /// The default theme (graphite and the terminal's own ANSI colors) for a
    /// terminal. This is the built-in default spec resolved for `colors`.
    pub fn default_for(colors: Colors) -> Self {
        ThemeSpec::default_spec().build(colors)
    }

    /// `text` along the band's fade for `tone`, such as a program's name in
    /// large letters. It stops before the fade reaches the background.
    pub fn faded(&self, tone: Tone, text: &str) -> Line {
        let cells = width(text).max(1) as f32;
        let mut at = 0;
        let spans = text.graphemes(true).map(|grapheme| {
            let style = self.band(tone, at as f32 / cells * 0.6);
            at += grapheme_width(grapheme);
            Span::styled(grapheme.to_owned(), style)
        });
        Line::from(spans.collect::<Vec<_>>())
    }

    /// The band's style for `tone`, `t` (0 to 1) along its fade. At 0 a calm
    /// band is the app's own color, which meters are drawn in too.
    pub fn band(&self, tone: Tone, t: f32) -> Style {
        let fade = match tone {
            Tone::Calm => &self.bands.calm,
            Tone::Warning => &self.bands.warning,
            Tone::Danger => &self.bands.danger,
        };
        match fade.at(t, self.colors) {
            Some(color) => Style::new().fg(color),
            None => Style::new(),
        }
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::default_for(Colors::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::Modifier;

    #[test]
    fn gradients_reach_their_stops_and_blend_between() {
        let stops = [Rgb(0, 0, 0), Rgb(200, 100, 50)];
        assert_eq!(Rgb::along(&stops, 0.0), Rgb(0, 0, 0));
        assert_eq!(Rgb::along(&stops, 1.0), Rgb(200, 100, 50));
        assert_eq!(Rgb::along(&stops, 0.5), Rgb(100, 50, 25));
        assert_eq!(Rgb::along(&stops, 7.0), Rgb(200, 100, 50));
    }

    #[test]
    fn the_256_color_fallback_picks_the_cube_or_the_grey_ramp() {
        assert_eq!(Rgb(255, 0, 0).nearest_256(), 196);
        assert_eq!(Rgb(255, 255, 255).nearest_256(), 231);
        assert_eq!(Rgb(128, 128, 128).nearest_256(), 244);
    }

    #[test]
    fn each_depth_shows_brand_colors_its_own_way() {
        let rgb = Rgb(255, 107, 53);
        let at = |depth| {
            Colors {
                depth,
                ..Default::default()
            }
            .show(rgb, Color::Yellow)
        };
        assert_eq!(at(ColorDepth::TrueColor), Some(Color::Rgb(255, 107, 53)));
        assert_eq!(at(ColorDepth::Ansi256), Some(Color::Indexed(203)));
        assert_eq!(at(ColorDepth::Ansi16), Some(Color::Yellow));
        assert_eq!(at(ColorDepth::NoColor), None);
    }

    #[test]
    fn paints_pick_the_background_variant_and_keep_ansi_only_slots() {
        let paint = Paint {
            dark: Some(Rgb(255, 255, 255)),
            light: Some(Rgb(0, 0, 0)),
            ansi: Color::White,
        };
        let colors = |depth, background| Colors { depth, background };
        assert_eq!(
            paint.resolve(colors(ColorDepth::TrueColor, Background::Light)),
            Some(Color::Rgb(0, 0, 0))
        );
        assert_eq!(
            paint.resolve(colors(ColorDepth::TrueColor, Background::Dark)),
            Some(Color::Rgb(255, 255, 255))
        );
        let slot = Paint::ansi(Color::DarkGray);
        assert_eq!(
            slot.resolve(colors(ColorDepth::TrueColor, Background::Dark)),
            Some(Color::DarkGray)
        );
        assert_eq!(
            slot.resolve(colors(ColorDepth::NoColor, Background::Dark)),
            None
        );
    }

    #[test]
    fn hex_colors_parse_with_or_without_the_hash() {
        assert_eq!(Rgb::parse_hex("#ff6b35"), Some(Rgb(255, 107, 53)));
        assert_eq!(Rgb::parse_hex("000000"), Some(Rgb(0, 0, 0)));
        assert_eq!(Rgb::parse_hex("#fff"), None);
        assert_eq!(Rgb::parse_hex("#gg0000"), None);
    }

    #[test]
    fn the_default_theme_matches_the_original_look_and_drops_color_for_no_color() {
        let theme = Theme::default();
        assert_eq!(theme.muted, Style::new().fg(Color::DarkGray));
        assert_eq!(theme.accent, Style::new().add_modifier(Modifier::BOLD));
        let plain = Theme::default_for(Colors {
            depth: ColorDepth::NoColor,
            ..Default::default()
        });
        assert_eq!(plain.error, Style::new());
        assert_eq!(plain.accent, Style::new().add_modifier(Modifier::BOLD));
    }

    #[test]
    fn gradients_fade_in_truecolor_and_hold_their_slot_on_16_colors() {
        let fade = Gradient {
            dark: vec![Rgb(0, 0, 0), Rgb(200, 100, 50)],
            light: vec![],
            ansi: Color::Yellow,
        };
        let true_color = Colors {
            depth: ColorDepth::TrueColor,
            background: Background::Light,
        };
        assert_eq!(fade.at(0.5, true_color), Some(Color::Rgb(100, 50, 25)));
        assert_eq!(fade.at(0.5, Colors::default()), Some(Color::Yellow));
    }
}
