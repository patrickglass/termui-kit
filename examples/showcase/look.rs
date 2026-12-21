//! How the showcase looks right now, and the theme file that would give a
//! program the same look. The file shown is the file used.

use termui::keys::{Binding, Bindings};
use termui::text::{Color, Style};
use termui::theme::{Background, ColorDepth, Colors, Rgb, Theme, ThemeError, ThemeSet};

/// The commands that work on every screen.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum LookKey {
    Theme,
    Brand,
    Background,
    Depth,
    Mouse,
}

pub(crate) fn look_keys() -> Bindings<LookKey> {
    let bind = |key: &'static str, text| {
        Binding::new([key.parse().expect("a key name")]).with_help(key, text)
    };
    Bindings::new([
        (LookKey::Theme, bind("ctrl+t", "next theme")),
        (LookKey::Brand, bind("ctrl+r", "next brand color")),
        (LookKey::Background, bind("ctrl+l", "light or dark")),
        (LookKey::Depth, bind("ctrl+d", "fewer colors")),
        (LookKey::Mouse, bind("ctrl+o", "mouse clicks on or off")),
    ])
}

const ASCII: &str = r#"
[glyphs]
border = "ascii"
pointer = ">"
spinner = ["|", "/", "-", "\\"]
"#;

pub(crate) struct Look {
    /// Index into [`Look::THEMES`].
    pub(crate) theme: usize,
    pub(crate) brand: Rgb,
    pub(crate) colors: Colors,
    /// What the terminal can really show.
    pub(crate) terminal: Colors,
}

impl Look {
    /// A name, what it extends, and what else it sets.
    pub(crate) const THEMES: [(&str, &str, &str); 3] = [
        ("graphite", "graphite", ""),
        ("ascii", "graphite", ASCII),
        ("terminal", "default", ""),
    ];
    pub(crate) const BRANDS: [(&str, Rgb); 4] = [
        ("ocean", Rgb(0x6c, 0x9e, 0xff)),
        ("ember", Rgb(0xff, 0x7a, 0x45)),
        ("moss", Rgb(0x5f, 0xb8, 0x6a)),
        ("plum", Rgb(0xc0, 0x7a, 0xf0)),
    ];
    const DEPTHS: [(&str, ColorDepth); 4] = [
        ("24-bit", ColorDepth::TrueColor),
        ("256-color", ColorDepth::Ansi256),
        ("16-color", ColorDepth::Ansi16),
        ("no color", ColorDepth::NoColor),
    ];

    pub(crate) fn new(terminal: Colors) -> Self {
        Self {
            theme: 0,
            brand: Self::BRANDS[0].1,
            colors: terminal,
            terminal,
        }
    }

    /// The depths this terminal can show, from most colors to none.
    pub(crate) fn depths(&self) -> &'static [(&'static str, ColorDepth)] {
        let most = |(_, depth): &(&str, ColorDepth)| *depth == self.terminal.depth;
        &Self::DEPTHS[Self::DEPTHS.iter().position(most).unwrap_or(0)..]
    }

    /// Index into [`Look::depths`].
    pub(crate) fn depth_index(&self) -> usize {
        let now = |(_, depth): &(&str, ColorDepth)| *depth == self.colors.depth;
        self.depths().iter().position(now).unwrap_or(0)
    }

    pub(crate) fn brand_index(&self) -> Option<usize> {
        Self::BRANDS.iter().position(|(_, rgb)| *rgb == self.brand)
    }

    pub(crate) fn change(&mut self, key: LookKey) {
        match key {
            LookKey::Theme => self.theme = (self.theme + 1) % Self::THEMES.len(),
            LookKey::Brand => {
                let next = self.brand_index().map_or(0, |at| at + 1);
                self.brand = Self::BRANDS[next % Self::BRANDS.len()].1;
            }
            LookKey::Background => {
                self.colors.background = match self.colors.background {
                    Background::Dark => Background::Light,
                    Background::Light => Background::Dark,
                };
            }
            LookKey::Depth => {
                let depths = self.depths();
                self.colors.depth = depths[(self.depth_index() + 1) % depths.len()].1;
            }
            LookKey::Mouse => {}
        }
    }

    /// Each look key with the setting it changes, for the line under a screen.
    pub(crate) fn settings(&self, mouse: bool) -> [(&'static str, String); 5] {
        let brand = self
            .brand_index()
            .map_or_else(|| self.brand.to_string(), |at| Self::BRANDS[at].0.into());
        let background = match self.colors.background {
            Background::Dark => "dark",
            Background::Light => "light",
        };
        let mouse = if mouse { "mouse on" } else { "mouse" };
        [
            ("ctrl+t", Self::THEMES[self.theme].0.into()),
            ("ctrl+r", brand),
            ("ctrl+l", background.into()),
            ("ctrl+d", self.depths()[self.depth_index()].0.into()),
            ("ctrl+o", mouse.into()),
        ]
    }

    /// The theme file a program would ship to look like this.
    pub(crate) fn toml(&self) -> String {
        let (_, extends, extra) = Self::THEMES[self.theme];
        let brand = self.brand;
        format!("name = \"my-cli\"\nextends = \"{extends}\"\nbrand = \"{brand}\"\n{extra}")
    }

    pub(crate) fn resolve(&self) -> Result<Theme, ThemeError> {
        let mut themes = ThemeSet::builtin();
        themes.add_str(&self.toml(), "my-cli.toml")?;
        themes.spec("my-cli")?.theme(self.colors)
    }

    /// The text and background to paint when the preview is for the other
    /// kind of terminal than this one.
    pub(crate) fn page(&self) -> Option<Style> {
        if self.colors.background == self.terminal.background {
            return None;
        }
        let (ink, paper) = match self.colors.background {
            Background::Light => (
                (Rgb(0x1f, 0x1f, 0x24), Color::Black),
                (Rgb(0xfa, 0xfa, 0xfa), Color::White),
            ),
            Background::Dark => (
                (Rgb(0xe6, 0xe6, 0xea), Color::White),
                (Rgb(0x16, 0x16, 0x1a), Color::Black),
            ),
        };
        let style = self.colors.fg(ink.0, ink.1);
        Some(match self.colors.show(paper.0, paper.1) {
            Some(paper) => style.bg(paper),
            None => style,
        })
    }
}
