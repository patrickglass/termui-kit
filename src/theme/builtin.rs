//! The built-in themes, which ship with the library as TOML.
//!
//! The `default` theme is written twice on purpose: as TOML in
//! `themes/default.toml`, which users can read and copy, and as Rust in
//! [`ThemeSpec::default_spec`], which [`Theme::default_for`] resolves without
//! the `theme-files` feature. A test keeps the two equal.

#[cfg(feature = "theme-files")]
use super::set::ThemeSet;
#[cfg(feature = "theme-files")]
use super::spec::ThemeFile;

#[cfg(feature = "theme-files")]
const BUILT_IN: [(&str, &str); 2] = [
    ("default.toml", include_str!("../../themes/default.toml")),
    ("graphite.toml", include_str!("../../themes/graphite.toml")),
];

#[cfg(feature = "theme-files")]
impl ThemeSet {
    /// A set holding the built-in themes: `default`, which uses only the
    /// terminal's own colors for text, and `graphite`, the shared look for
    /// command-line programs, which an app extends with its own `band`.
    pub fn builtin() -> Self {
        let mut set = Self::new();
        // The built-in TOML is part of the crate and a test parses it, so a
        // failure here is a bug in the library, not in the caller's input.
        for (label, source) in BUILT_IN {
            let file = ThemeFile::from_toml(source, label).expect("a built-in theme parses");
            set.insert(file)
                .expect("the built-in set has no duplicates");
        }
        set
    }
}

#[cfg(all(test, feature = "theme-files"))]
mod tests {
    use super::*;
    use crate::theme::{Background, ColorDepth, Colors, Theme, ThemeSpec};

    const DEPTHS: [ColorDepth; 4] = [
        ColorDepth::NoColor,
        ColorDepth::Ansi16,
        ColorDepth::Ansi256,
        ColorDepth::TrueColor,
    ];
    const BACKGROUNDS: [Background; 2] = [Background::Dark, Background::Light];

    #[test]
    fn every_built_in_theme_resolves_for_every_terminal() {
        let themes = ThemeSet::builtin();
        let names: Vec<_> = themes.names().collect();
        assert_eq!(names, ["default", "graphite"]);
        for name in names {
            for depth in DEPTHS {
                for background in BACKGROUNDS {
                    let colors = Colors { depth, background };
                    themes.spec(name).unwrap().theme(colors).unwrap();
                }
            }
        }
    }

    #[test]
    fn the_toml_default_is_the_rust_default_spec() {
        let spec = ThemeSet::builtin().spec("default").unwrap();
        assert_eq!(&spec, ThemeSpec::default_spec());
    }

    #[test]
    fn the_toml_default_resolves_to_theme_default_for_every_depth_and_background() {
        let spec = ThemeSet::builtin().spec("default").unwrap();
        for depth in DEPTHS {
            for background in BACKGROUNDS {
                let colors = Colors { depth, background };
                assert_eq!(
                    spec.theme(colors).unwrap(),
                    Theme::default_for(colors),
                    "{depth:?} {background:?}"
                );
            }
        }
    }
}
