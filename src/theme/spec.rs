//! The theme model: the palette, roles, gradients, and glyphs a theme names,
//! and how they resolve for one terminal.
//!
//! A [`ThemeFile`] is one theme as written: its name, what it extends, and its
//! tables. A [`ThemeSpec`] is a theme with `extends` applied and checked, so
//! every name it uses is defined. Widgets and apps read a spec.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use super::error::ThemeError;
use super::{Bands, Colors, Glyphs, Gradient, Paint, Rgb, Theme};
use crate::layout::BorderSet;
use crate::text::{Color, Modifier, Style, Underline};

/// A color as a role or a palette entry names it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ColorRef {
    /// A name from the theme's `[palette]`.
    Palette(String),
    /// A color written in place: `#rrggbb`, an ANSI color name, `indexed:N`,
    /// or an inline table with `dark`, `light`, and `ansi`.
    Paint(Paint),
}

impl ColorRef {
    /// Parse a color written as text: `#rrggbb`, an ANSI color name
    /// such as `red` or `bright-red`, `indexed:N` for an entry of the 256-color palette, or
    /// a palette name. A `#rrggbb` color has no 16-color slot of its own, so
    /// on 16-color terminals it shows the terminal's default color.
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.starts_with('#') {
            return match Rgb::parse_hex(text) {
                Some(rgb) => Ok(Self::Paint(Paint {
                    dark: Some(rgb),
                    light: Some(rgb),
                    ansi: Color::Reset,
                })),
                None => Err(format!("`{text}` is not a #rrggbb color")),
            };
        }
        if text.starts_with("indexed:") || ansi_color(text).is_some() {
            return parse_slot(text).map(|color| Self::Paint(Paint::ansi(color)));
        }
        if valid_name(text) {
            return Ok(Self::Palette(text.to_owned()));
        }
        Err(format!(
            "`{text}` is not a palette name, an ANSI color name, #rrggbb, or indexed:N"
        ))
    }
}

/// The ANSI color names, with their aliases. The canonical names are the
/// names of [`Color`] in kebab case. `bright-*` and `grey` are aliases.
/// `reset` is the terminal's own default color, not a numbered slot.
const ANSI_NAMES: [(&str, Color); 27] = [
    ("black", Color::Black),
    ("red", Color::Red),
    ("green", Color::Green),
    ("yellow", Color::Yellow),
    ("blue", Color::Blue),
    ("magenta", Color::Magenta),
    ("cyan", Color::Cyan),
    ("gray", Color::Gray),
    ("dark-gray", Color::DarkGray),
    ("light-red", Color::LightRed),
    ("light-green", Color::LightGreen),
    ("light-yellow", Color::LightYellow),
    ("light-blue", Color::LightBlue),
    ("light-magenta", Color::LightMagenta),
    ("light-cyan", Color::LightCyan),
    ("white", Color::White),
    ("grey", Color::Gray),
    ("dark-grey", Color::DarkGray),
    ("bright-black", Color::DarkGray),
    ("bright-red", Color::LightRed),
    ("bright-green", Color::LightGreen),
    ("bright-yellow", Color::LightYellow),
    ("bright-blue", Color::LightBlue),
    ("bright-magenta", Color::LightMagenta),
    ("bright-cyan", Color::LightCyan),
    ("bright-white", Color::White),
    ("reset", Color::Reset),
];

/// The color a name stands for, if it is one of [`ANSI_NAMES`].
pub(crate) fn ansi_color(name: &str) -> Option<Color> {
    ANSI_NAMES
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, color)| *color)
}

/// An ANSI color name or `indexed:N`: the 16-color slot of a paint.
pub(crate) fn parse_slot(text: &str) -> Result<Color, String> {
    if let Some(index) = text.strip_prefix("indexed:") {
        return index
            .parse::<u8>()
            .map(Color::Indexed)
            .map_err(|_| format!("`{text}` needs an index from 0 to 255"));
    }
    ansi_color(text).ok_or_else(|| format!("`{text}` is not an ANSI color name or indexed:N"))
}

/// True for names of palette entries, roles, gradients, and glyphs:
/// lowercase letters, digits, and single hyphens between them.
pub(crate) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// What a role draws its underline with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Underlining {
    /// No underline.
    #[default]
    Off,
    /// An underline in the terminal's own style.
    Plain,
    /// An underline of one kind. Terminals without styled underlines show a
    /// single one.
    Styled(Underline),
}

/// A text style for one role: colors and attributes. A color or attribute
/// left out is not set.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct RoleSpec {
    /// The text color.
    pub fg: Option<ColorRef>,
    /// The background color.
    pub bg: Option<ColorRef>,
    /// The color of the underline.
    pub underline_color: Option<ColorRef>,
    /// Bold text.
    pub bold: bool,
    /// Faint text.
    pub dim: bool,
    /// Italic text.
    pub italic: bool,
    /// The underline, if any.
    pub underline: Underlining,
    /// Swaps the foreground and background.
    pub reversed: bool,
    /// Text with a line through it.
    pub crossed_out: bool,
}

impl RoleSpec {
    /// A role with only a foreground color.
    pub fn fg(color: ColorRef) -> Self {
        Self {
            fg: Some(color),
            ..Self::default()
        }
    }
}

/// A named glyph: a string, a list of frames, a number, or a box border.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Glyph {
    /// One string, drawn as it is.
    Text(String),
    /// Strings shown one after another, such as spinner frames.
    Frames(Vec<String>),
    /// A whole number, such as a time in milliseconds.
    Number(u64),
    /// Six characters that draw a box.
    Border(BorderSet),
}

/// The names the library reads for its own widgets, with the kind of glyph
/// each one must be.
pub(crate) fn core_glyph_problem(name: &str, glyph: &Glyph) -> Option<String> {
    let (expected, ok) = match name {
        "border" => ("a border", matches!(glyph, Glyph::Border(_))),
        "spinner" => (
            "a list of at least one string",
            matches!(glyph, Glyph::Frames(frames) if !frames.is_empty()),
        ),
        "spinner-interval-ms" => (
            "a whole number of milliseconds, at least 1",
            matches!(glyph, Glyph::Number(ms) if *ms >= 1),
        ),
        "pointer" | "rule" | "bullet" | "check" | "cross" | "pending" | "separator" | "step-up"
        | "step-down" => (
            "a string",
            matches!(glyph, Glyph::Text(text) if !text.is_empty()),
        ),
        _ => return None,
    };
    (!ok).then(|| format!("glyph `{name}` must be {expected}"))
}

/// One theme as written: its name, what it extends, and its tables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeFile {
    /// The theme this one builds on. Its entries apply first, and this
    /// theme's entries replace them one by one.
    pub extends: Option<String>,
    /// The theme's own name and tables, before `extends` is applied.
    pub spec: ThemeSpec,
}

/// A theme with its `extends` chain applied. Every name a role or gradient
/// uses is defined, or [`ThemeSpec::check`] fails.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ThemeSpec {
    /// The theme's name.
    pub name: String,
    /// Named colors, each with its truecolor values and 16-color slot.
    pub palette: BTreeMap<String, Paint>,
    /// Text styles by role name.
    pub roles: BTreeMap<String, RoleSpec>,
    /// Fades by name.
    pub gradients: BTreeMap<String, Gradient>,
    /// Characters, frames, numbers, and borders by name.
    pub glyphs: BTreeMap<String, Glyph>,
}

impl ThemeSpec {
    /// The built-in default theme: graphite and the terminal's own ANSI
    /// colors. [`Theme::default_for`] resolves this spec.
    pub fn default_spec() -> &'static ThemeSpec {
        static DEFAULT: OnceLock<ThemeSpec> = OnceLock::new();
        DEFAULT.get_or_init(|| {
            let slot = |color: Color| ColorRef::Paint(Paint::ansi(color));
            let roles = [
                (
                    "accent",
                    RoleSpec {
                        bold: true,
                        ..RoleSpec::default()
                    },
                ),
                ("muted", RoleSpec::fg(slot(Color::DarkGray))),
                ("border", RoleSpec::fg(slot(Color::DarkGray))),
                ("success", RoleSpec::fg(slot(Color::Green))),
                ("warning", RoleSpec::fg(slot(Color::Yellow))),
                ("error", RoleSpec::fg(slot(Color::Red))),
                ("code", RoleSpec::fg(slot(Color::Cyan))),
                (
                    "matched",
                    RoleSpec {
                        bold: true,
                        underline: Underlining::Plain,
                        ..RoleSpec::default()
                    },
                ),
                ("diff-added", RoleSpec::fg(slot(Color::Green))),
                ("diff-removed", RoleSpec::fg(slot(Color::Red))),
                (
                    "diff-added-word",
                    RoleSpec {
                        bg: Some(slot(Color::Green)),
                        ..RoleSpec::default()
                    },
                ),
                (
                    "diff-removed-word",
                    RoleSpec {
                        bg: Some(slot(Color::Red)),
                        ..RoleSpec::default()
                    },
                ),
                ("selected", RoleSpec::default()),
            ]
            .into_iter()
            .map(|(name, role)| (name.to_owned(), role))
            .collect();
            let Glyphs {
                border,
                spinner,
                spinner_interval_ms,
                pointer,
                rule,
                bullet,
                check,
                cross,
                pending,
                separator,
                step_up,
                step_down,
            } = Glyphs::default();
            let glyphs = [
                ("border", Glyph::Border(border)),
                ("spinner", Glyph::Frames(spinner)),
                ("spinner-interval-ms", Glyph::Number(spinner_interval_ms)),
                ("pointer", Glyph::Text(pointer)),
                ("rule", Glyph::Text(rule)),
                ("bullet", Glyph::Text(bullet)),
                ("check", Glyph::Text(check)),
                ("cross", Glyph::Text(cross)),
                ("pending", Glyph::Text(pending)),
                ("separator", Glyph::Text(separator)),
                ("step-up", Glyph::Text(step_up)),
                ("step-down", Glyph::Text(step_down)),
            ]
            .into_iter()
            .map(|(name, glyph)| (name.to_owned(), glyph))
            .collect();
            // Each fades into a dark or a light background.
            let fade = |dark, light, ansi| Gradient {
                dark: vec![dark, Rgb(38, 38, 44)],
                light: vec![light, Rgb(228, 228, 231)],
                ansi,
            };
            let (grey, amber, red) = (
                fade(Rgb(132, 132, 143), Rgb(113, 113, 122), Color::DarkGray),
                fade(Rgb(242, 193, 78), Rgb(181, 127, 0), Color::Yellow),
                fade(Rgb(242, 85, 90), Rgb(200, 35, 47), Color::Red),
            );
            let gradients = [
                ("band", grey),
                ("band-warning", amber),
                ("band-danger", red),
            ]
            .into_iter()
            .map(|(name, fade)| (name.to_owned(), fade))
            .collect();
            ThemeSpec {
                name: "default".to_owned(),
                palette: BTreeMap::new(),
                roles,
                gradients,
                glyphs,
            }
        })
    }

    /// The spec in an app's own color: its band, its accent (titles, keys, what
    /// is selected), and a palette color named `brand`. The color is made
    /// lighter for dark terminals or darker for light ones where it would be
    /// hard to read, and gets the 16-color slot of its hue. Success, warnings,
    /// and errors keep their colors.
    ///
    /// In a theme file this is `brand = "#ff7a45"`.
    #[must_use]
    pub fn with_brand(mut self, color: Rgb) -> Self {
        let dark = color.readable_on(Rgb(0x16, 0x16, 0x1a), Rgb(255, 255, 255));
        let light = color.readable_on(Rgb(0xfa, 0xfa, 0xfa), Rgb(0, 0, 0));
        let paint = Paint {
            dark: Some(dark),
            light: Some(light),
            ansi: color.ansi_hue(),
        };
        self.palette.insert("brand".to_owned(), paint);
        let accent = RoleSpec {
            bold: true,
            ..RoleSpec::fg(ColorRef::Palette("brand".to_owned()))
        };
        self.roles.insert("accent".to_owned(), accent);
        let band = Gradient {
            dark: vec![dark, Rgb(38, 38, 44)],
            light: vec![light, Rgb(228, 228, 231)],
            ansi: paint.ansi,
        };
        self.gradients.insert("band".to_owned(), band);
        self
    }

    /// The role `name`. A core role the theme leaves out comes from the
    /// built-in default. The core roles are the ones in
    /// [`ThemeSpec::default_spec`].
    fn role_entry(&self, name: &str) -> Option<&RoleSpec> {
        self.roles
            .get(name)
            .or_else(|| Self::default_spec().roles.get(name))
    }

    /// The glyph `name`. A core glyph the theme leaves out comes from the
    /// built-in default.
    fn glyph_entry(&self, name: &str) -> Option<&Glyph> {
        self.glyphs
            .get(name)
            .or_else(|| Self::default_spec().glyphs.get(name))
    }

    fn invalid(&self, place: String, message: impl Into<String>) -> ThemeError {
        ThemeError::Invalid {
            theme: self.name.clone(),
            place,
            message: message.into(),
        }
    }

    fn not_defined(&self, kind: &'static str, name: &str) -> ThemeError {
        ThemeError::NotDefined {
            theme: self.name.clone(),
            kind,
            name: name.to_owned(),
        }
    }

    /// Check every name and value in this spec: names are well formed, no
    /// palette entry shadows an ANSI name, every palette reference is
    /// defined, and core glyphs have the right kind.
    pub fn check(&self) -> Result<(), ThemeError> {
        for name in self.palette.keys() {
            if !valid_name(name) {
                return Err(self.invalid(
                    format!("palette.{name}"),
                    "use lowercase letters, digits, and hyphens in names",
                ));
            }
            if ansi_color(name).is_some() {
                return Err(self.invalid(
                    format!("palette.{name}"),
                    format!("`{name}` is an ANSI color name, so it cannot name a palette color"),
                ));
            }
        }
        for (name, role) in &self.roles {
            if !valid_name(name) {
                return Err(self.invalid(
                    format!("roles.{name}"),
                    "use lowercase letters, digits, and hyphens in names",
                ));
            }
            self.check_role(name, role)?;
        }
        for name in self.gradients.keys() {
            if !valid_name(name) {
                return Err(self.invalid(
                    format!("gradients.{name}"),
                    "use lowercase letters, digits, and hyphens in names",
                ));
            }
        }
        for (name, glyph) in &self.glyphs {
            if !valid_name(name) {
                return Err(self.invalid(
                    format!("glyphs.{name}"),
                    "use lowercase letters, digits, and hyphens in names",
                ));
            }
            if let Some(problem) = core_glyph_problem(name, glyph) {
                return Err(self.invalid(format!("glyphs.{name}"), problem));
            }
        }
        Ok(())
    }

    fn check_role(&self, name: &str, role: &RoleSpec) -> Result<(), ThemeError> {
        let colors = [
            ("fg", &role.fg),
            ("bg", &role.bg),
            ("underline-color", &role.underline_color),
        ];
        for (field, color) in colors {
            if let Some(ColorRef::Palette(palette_name)) = color
                && !self.palette.contains_key(palette_name)
            {
                return Err(self.invalid(
                    format!("roles.{name}.{field}"),
                    format!("`{palette_name}` is not in [palette] and is not an ANSI color name"),
                ));
            }
        }
        Ok(())
    }

    /// The style of role `name` for a terminal. Fails if the theme has no
    /// such role, or if the role uses an undefined palette color.
    pub fn style(&self, name: &str, colors: Colors) -> Result<Style, ThemeError> {
        let role = self
            .role_entry(name)
            .ok_or_else(|| self.not_defined("role", name))?;
        self.check_role(name, role)?;
        Ok(self.paint(role, colors))
    }

    /// The fade `name` for a terminal: a gradient holding only the stops for
    /// this background, so that [`Gradient::at`] gives the same colors as the
    /// theme's own fade. Fails if the theme has no such gradient.
    pub fn gradient(&self, name: &str, colors: Colors) -> Result<Gradient, ThemeError> {
        let gradient = self
            .gradients
            .get(name)
            .ok_or_else(|| self.not_defined("gradient", name))?;
        Ok(Gradient {
            dark: gradient.stops(colors).to_vec(),
            light: Vec::new(),
            ansi: gradient.ansi,
        })
    }

    /// The glyph `name`. Glyphs do not depend on the terminal's colors, so
    /// there is no `Colors` argument. Fails if the theme has no such glyph.
    pub fn glyph(&self, name: &str) -> Result<&Glyph, ThemeError> {
        self.glyph_entry(name)
            .ok_or_else(|| self.not_defined("glyph", name))
    }

    /// The whole theme for a terminal. Checks the spec first.
    pub fn theme(&self, colors: Colors) -> Result<Theme, ThemeError> {
        self.check()?;
        Ok(self.build(colors))
    }

    /// Resolve the theme. The caller has checked the spec, so every palette
    /// reference resolves; a reference that does not would show no color.
    pub(crate) fn build(&self, colors: Colors) -> Theme {
        let role_style = |name: &str| {
            self.role_entry(name)
                .map_or_else(Style::new, |role| self.paint(role, colors))
        };
        // The built-in default names every core gradient, so the lookup finds
        // one; without it a band would draw in the terminal's own color.
        let fade = |name: &str| {
            self.gradients
                .get(name)
                .or_else(|| Self::default_spec().gradients.get(name))
                .cloned()
                .unwrap_or(Gradient {
                    dark: Vec::new(),
                    light: Vec::new(),
                    ansi: Color::Reset,
                })
        };
        let fallback = Glyphs::default();
        let text = |name: &str, fallback: String| match self.glyph_entry(name) {
            Some(Glyph::Text(text)) => text.clone(),
            _ => fallback,
        };
        let border = match self.glyph_entry("border") {
            Some(Glyph::Border(border)) => border.clone(),
            _ => fallback.border,
        };
        let spinner = match self.glyph_entry("spinner") {
            Some(Glyph::Frames(frames)) => frames.clone(),
            _ => fallback.spinner,
        };
        let spinner_interval_ms = match self.glyph_entry("spinner-interval-ms") {
            Some(Glyph::Number(ms)) => *ms,
            _ => fallback.spinner_interval_ms,
        };
        Theme {
            colors,
            accent: role_style("accent"),
            muted: role_style("muted"),
            border: role_style("border"),
            success: role_style("success"),
            warning: role_style("warning"),
            error: role_style("error"),
            code: role_style("code"),
            matched: role_style("matched"),
            diff_added: role_style("diff-added"),
            diff_removed: role_style("diff-removed"),
            diff_added_word: role_style("diff-added-word"),
            diff_removed_word: role_style("diff-removed-word"),
            selected: role_style("selected"),
            bands: Bands {
                calm: fade("band"),
                warning: fade("band-warning"),
                danger: fade("band-danger"),
            },
            glyphs: Glyphs {
                border,
                spinner,
                spinner_interval_ms,
                pointer: text("pointer", fallback.pointer),
                rule: text("rule", fallback.rule),
                bullet: text("bullet", fallback.bullet),
                check: text("check", fallback.check),
                cross: text("cross", fallback.cross),
                pending: text("pending", fallback.pending),
                separator: text("separator", fallback.separator),
                step_up: text("step-up", fallback.step_up),
                step_down: text("step-down", fallback.step_down),
            },
        }
    }

    /// A role as a style. Under `NO_COLOR` colors drop and every attribute
    /// stays: underline still marks links and reversed still marks a cursor.
    fn paint(&self, role: &RoleSpec, colors: Colors) -> Style {
        let color = |reference: &ColorRef| match reference {
            ColorRef::Palette(name) => self
                .palette
                .get(name)
                .and_then(|paint| paint.resolve(colors)),
            ColorRef::Paint(paint) => paint.resolve(colors),
        };
        let mut style = Style::new();
        if let Some(fg) = role.fg.as_ref().and_then(color) {
            style = style.fg(fg);
        }
        if let Some(bg) = role.bg.as_ref().and_then(color) {
            style = style.bg(bg);
        }
        if let Some(underline) = role.underline_color.as_ref().and_then(color) {
            style = style.underline_color(underline);
        }
        if role.bold {
            style = style.add_modifier(Modifier::BOLD);
        }
        if role.dim {
            style = style.add_modifier(Modifier::DIM);
        }
        if role.italic {
            style = style.add_modifier(Modifier::ITALIC);
        }
        match role.underline {
            Underlining::Off => {}
            Underlining::Plain => style = style.add_modifier(Modifier::UNDERLINED),
            Underlining::Styled(kind) => style = style.underlined(kind),
        }
        if role.reversed {
            style = style.add_modifier(Modifier::REVERSED);
        }
        if role.crossed_out {
            style = style.add_modifier(Modifier::CROSSED_OUT);
        }
        style
    }
}

#[cfg(test)]
mod tests {
    use super::super::Background;
    use super::*;
    use crate::theme::ColorDepth;

    fn colors(depth: ColorDepth, background: Background) -> Colors {
        Colors { depth, background }
    }

    fn graphite() -> Paint {
        Paint {
            dark: Some(Rgb(132, 132, 143)),
            light: Some(Rgb(113, 113, 122)),
            ansi: Color::DarkGray,
        }
    }

    fn spec_with_graphite() -> ThemeSpec {
        ThemeSpec {
            name: "test".into(),
            palette: BTreeMap::from([("graphite".to_owned(), graphite())]),
            roles: BTreeMap::from([(
                "muted".to_owned(),
                RoleSpec::fg(ColorRef::Palette("graphite".into())),
            )]),
            ..ThemeSpec::default()
        }
    }

    #[test]
    fn ansi_names_map_to_their_numbered_slots_and_aliases_agree() {
        let index = |name: &str| ansi_color(name).and_then(|color| color.ansi_index());
        assert_eq!(index("black"), Some(0));
        assert_eq!(index("gray"), Some(7));
        assert_eq!(index("dark-gray"), Some(8));
        assert_eq!(index("bright-black"), Some(8));
        assert_eq!(index("grey"), Some(7));
        assert_eq!(index("light-cyan"), Some(14));
        assert_eq!(index("bright-cyan"), Some(14));
        assert_eq!(index("white"), Some(15));
        assert_eq!(index("bright-white"), Some(15));
        assert_eq!(ansi_color("reset"), Some(Color::Reset));
        assert_eq!(ansi_color("purple"), None);
    }

    #[test]
    fn color_text_parses_as_hex_slot_or_palette_name() {
        assert_eq!(
            ColorRef::parse("#ff6b35"),
            Ok(ColorRef::Paint(Paint {
                dark: Some(Rgb(255, 107, 53)),
                light: Some(Rgb(255, 107, 53)),
                ansi: Color::Reset,
            }))
        );
        assert_eq!(
            ColorRef::parse("indexed:208"),
            Ok(ColorRef::Paint(Paint::ansi(Color::Indexed(208))))
        );
        assert_eq!(
            ColorRef::parse("dark-gray"),
            Ok(ColorRef::Paint(Paint::ansi(Color::DarkGray)))
        );
        assert_eq!(
            ColorRef::parse("graphite"),
            Ok(ColorRef::Palette("graphite".into()))
        );
    }

    #[test]
    fn bad_color_text_is_rejected_with_the_text_in_the_message() {
        assert!(ColorRef::parse("#fff").unwrap_err().contains("#fff"));
        assert!(ColorRef::parse("#gg0000").unwrap_err().contains("#gg0000"));
        assert!(
            ColorRef::parse("indexed:256")
                .unwrap_err()
                .contains("0 to 255")
        );
        assert!(ColorRef::parse("Red").unwrap_err().contains("Red"));
        assert!(ColorRef::parse("").is_err());
    }

    #[test]
    fn names_are_lowercase_words_with_inner_hyphens() {
        assert!(valid_name("dark-gray"));
        assert!(valid_name("spinner-interval-ms"));
        assert!(!valid_name(""));
        assert!(!valid_name("-edge"));
        assert!(!valid_name("edge-"));
        assert!(!valid_name("Mixed"));
        assert!(!valid_name("under_score"));
    }

    #[test]
    fn a_palette_role_resolves_for_every_depth_and_background() {
        let spec = spec_with_graphite();
        let style = |depth, background| spec.style("muted", colors(depth, background)).unwrap();
        assert_eq!(
            style(ColorDepth::TrueColor, Background::Dark),
            Style::new().fg(Color::Rgb(132, 132, 143))
        );
        assert_eq!(
            style(ColorDepth::TrueColor, Background::Light),
            Style::new().fg(Color::Rgb(113, 113, 122))
        );
        assert_eq!(
            style(ColorDepth::Ansi256, Background::Dark),
            Style::new().fg(Color::Indexed(Rgb(132, 132, 143).nearest_256()))
        );
        assert_eq!(
            style(ColorDepth::Ansi16, Background::Light),
            Style::new().fg(Color::DarkGray)
        );
        assert_eq!(style(ColorDepth::NoColor, Background::Dark), Style::new());
    }

    #[test]
    fn no_color_drops_colors_and_keeps_every_attribute() {
        let role = RoleSpec {
            fg: Some(ColorRef::Paint(Paint::ansi(Color::Red))),
            bold: true,
            dim: true,
            italic: true,
            underline: Underlining::Styled(Underline::Curly),
            reversed: true,
            crossed_out: true,
            ..RoleSpec::default()
        };
        let spec = ThemeSpec {
            roles: BTreeMap::from([("loud".to_owned(), role)]),
            ..ThemeSpec::default()
        };
        let plain = spec
            .style("loud", colors(ColorDepth::NoColor, Background::Dark))
            .unwrap();
        assert_eq!(
            plain,
            Style::new()
                .add_modifier(
                    Modifier::BOLD
                        | Modifier::DIM
                        | Modifier::ITALIC
                        | Modifier::REVERSED
                        | Modifier::CROSSED_OUT
                )
                .underlined(Underline::Curly)
        );
    }

    #[test]
    fn color_keeps_every_attribute_and_styled_underlines_differ_from_plain() {
        let role = |underline| RoleSpec {
            underline,
            italic: true,
            reversed: true,
            crossed_out: true,
            ..RoleSpec::default()
        };
        let styled = ThemeSpec {
            roles: BTreeMap::from([(
                "line".to_owned(),
                role(Underlining::Styled(Underline::Curly)),
            )]),
            ..ThemeSpec::default()
        };
        let on = colors(ColorDepth::TrueColor, Background::Dark);
        let style = styled.style("line", on).unwrap();
        assert_eq!(style.underline, Some(Underline::Curly));
        assert!(style.has_modifier(Modifier::UNDERLINED));
        assert!(style.has_modifier(Modifier::ITALIC | Modifier::REVERSED | Modifier::CROSSED_OUT));

        let plain = ThemeSpec {
            roles: BTreeMap::from([("line".to_owned(), role(Underlining::Plain))]),
            ..ThemeSpec::default()
        };
        let style = plain.style("line", on).unwrap();
        assert_eq!(style.underline, None);
        assert!(style.has_modifier(Modifier::UNDERLINED));
    }

    #[test]
    fn gradients_follow_the_background_and_hold_their_slot_on_16_colors() {
        let fade = Gradient {
            dark: vec![Rgb(0, 0, 0), Rgb(200, 100, 50)],
            light: vec![Rgb(255, 255, 255), Rgb(0, 0, 0)],
            ansi: Color::Yellow,
        };
        let spec = ThemeSpec {
            gradients: BTreeMap::from([("hero".to_owned(), fade)]),
            ..ThemeSpec::default()
        };
        let at = |depth, background, t| {
            let c = colors(depth, background);
            spec.gradient("hero", c).unwrap().at(t, c)
        };
        assert_eq!(
            at(ColorDepth::TrueColor, Background::Dark, 0.5),
            Some(Color::Rgb(100, 50, 25))
        );
        assert_eq!(
            at(ColorDepth::TrueColor, Background::Light, 0.5),
            Some(Color::Rgb(128, 128, 128))
        );
        assert_eq!(
            at(ColorDepth::Ansi256, Background::Dark, 0.5),
            Some(Color::Indexed(Rgb(100, 50, 25).nearest_256()))
        );
        assert_eq!(
            at(ColorDepth::Ansi16, Background::Dark, 0.5),
            Some(Color::Yellow)
        );
        assert_eq!(at(ColorDepth::NoColor, Background::Dark, 0.5), None);
    }

    #[test]
    fn a_light_background_without_light_stops_uses_the_dark_ones() {
        let fade = Gradient {
            dark: vec![Rgb(0, 0, 0), Rgb(200, 100, 50)],
            light: vec![],
            ansi: Color::Yellow,
        };
        let c = colors(ColorDepth::TrueColor, Background::Light);
        assert_eq!(fade.at(1.0, c), Some(Color::Rgb(200, 100, 50)));
        let spec = ThemeSpec {
            gradients: BTreeMap::from([("hero".to_owned(), fade)]),
            ..ThemeSpec::default()
        };
        assert_eq!(
            spec.gradient("hero", c).unwrap().at(1.0, c),
            Some(Color::Rgb(200, 100, 50))
        );
    }

    #[test]
    fn lookups_fail_fast_on_missing_names_and_name_the_theme() {
        let spec = ThemeSpec {
            name: "steel".into(),
            ..ThemeSpec::default()
        };
        let c = Colors::default();
        assert_eq!(
            spec.style("live", c),
            Err(ThemeError::NotDefined {
                theme: "steel".into(),
                kind: "role",
                name: "live".into(),
            })
        );
        assert!(matches!(
            spec.gradient("hero", c),
            Err(ThemeError::NotDefined {
                kind: "gradient",
                ..
            })
        ));
        assert!(matches!(
            spec.glyph("tool-result"),
            Err(ThemeError::NotDefined { kind: "glyph", .. })
        ));
        assert!(spec.style("accent", c).is_ok(), "core roles always exist");
    }

    #[test]
    fn an_undefined_palette_color_fails_the_check_and_names_the_role() {
        let spec = ThemeSpec {
            name: "steel".into(),
            roles: BTreeMap::from([(
                "link".to_owned(),
                RoleSpec::fg(ColorRef::Palette("purple".into())),
            )]),
            ..ThemeSpec::default()
        };
        let error = spec.theme(Colors::default()).unwrap_err();
        let message = error.to_string();
        assert!(message.contains("roles.link.fg"), "{message}");
        assert!(message.contains("purple"), "{message}");
        assert!(spec.style("link", Colors::default()).is_err());
    }

    #[test]
    fn check_rejects_a_palette_name_that_is_an_ansi_name() {
        let spec = ThemeSpec {
            name: "steel".into(),
            palette: BTreeMap::from([("red".to_owned(), graphite())]),
            ..ThemeSpec::default()
        };
        let message = spec.check().unwrap_err().to_string();
        assert!(message.contains("palette.red"), "{message}");
    }

    #[test]
    fn core_glyphs_must_have_their_kind() {
        assert!(core_glyph_problem("pointer", &Glyph::Text("❯".into())).is_none());
        assert!(core_glyph_problem("custom", &Glyph::Frames(vec![])).is_none());
        let problem = core_glyph_problem("spinner", &Glyph::Text("x".into())).unwrap();
        assert!(problem.contains("spinner"), "{problem}");
        assert!(core_glyph_problem("spinner", &Glyph::Frames(vec![])).is_some());
        assert!(core_glyph_problem("spinner-interval-ms", &Glyph::Number(0)).is_some());
        assert!(core_glyph_problem("pointer", &Glyph::Text(String::new())).is_some());
    }

    #[test]
    fn a_theme_with_nothing_in_it_resolves_to_the_default() {
        let empty = ThemeSpec::default();
        for depth in [
            ColorDepth::NoColor,
            ColorDepth::Ansi16,
            ColorDepth::Ansi256,
            ColorDepth::TrueColor,
        ] {
            for background in [Background::Dark, Background::Light] {
                let c = colors(depth, background);
                assert_eq!(
                    empty.theme(c).unwrap(),
                    Theme::default_for(c),
                    "{depth:?} {background:?}"
                );
            }
        }
    }
}
