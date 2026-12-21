//! A set of themes: the built-in ones and any that were loaded, and how a
//! theme resolves through `extends`.

use std::collections::BTreeMap;
#[cfg(feature = "theme-files")]
use std::{fs, io, path::Path};

use super::error::ThemeError;
use super::spec::{ThemeFile, ThemeSpec};

/// The themes a program can choose from.
#[derive(Debug, Clone, Default)]
pub struct ThemeSet {
    files: BTreeMap<String, ThemeFile>,
}

impl ThemeSet {
    /// An empty set. [`ThemeSet::builtin`] adds the built-in themes.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a theme. Fails if a theme with the same name is already here.
    pub fn insert(&mut self, file: ThemeFile) -> Result<(), ThemeError> {
        let name = file.spec.name.clone();
        if self.files.contains_key(&name) {
            return Err(ThemeError::Duplicate { name });
        }
        self.files.insert(name, file);
        Ok(())
    }

    /// The names of the themes in this set, in sorted order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    /// Read a theme from TOML text and add it. `label` names the source, such
    /// as a file name, in error messages.
    #[cfg(feature = "theme-files")]
    pub fn add_str(&mut self, source: &str, label: &str) -> Result<(), ThemeError> {
        self.insert(ThemeFile::from_toml(source, label)?)
    }

    /// Read every `*.toml` file in `dir` and add its theme. The first file
    /// that does not read is the error, and its message names the file. After
    /// all the files load, each new theme is checked, so a missing parent or a
    /// loop in `extends` is an error too.
    #[cfg(feature = "theme-files")]
    pub fn add_dir(&mut self, dir: &Path) -> Result<(), ThemeError> {
        let unreadable = |path: &Path, error: io::Error| ThemeError::Read {
            file: path.display().to_string(),
            message: error.to_string(),
        };
        let mut paths = Vec::new();
        let entries = fs::read_dir(dir).map_err(|error| unreadable(dir, error))?;
        for entry in entries {
            let path = entry.map_err(|error| unreadable(dir, error))?.path();
            if path.is_file() && path.extension().is_some_and(|ext| ext == "toml") {
                paths.push(path);
            }
        }
        paths.sort();
        let mut names = Vec::new();
        for path in &paths {
            let label = path.file_name().map_or_else(
                || path.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            );
            let source = fs::read_to_string(path).map_err(|error| ThemeError::Read {
                file: label.clone(),
                message: error.to_string(),
            })?;
            let file = ThemeFile::from_toml(&source, &label)?;
            names.push(file.spec.name.clone());
            self.insert(file)?;
        }
        for name in &names {
            self.spec(name)?;
        }
        Ok(())
    }

    /// The theme `name` with its `extends` chain applied. Each entry of a
    /// child replaces the parent's entry of the same name. The result is
    /// checked, so it is ready to resolve for a terminal.
    pub fn spec(&self, name: &str) -> Result<ThemeSpec, ThemeError> {
        let mut chain: Vec<&str> = Vec::new();
        let mut current = name;
        loop {
            if chain.contains(&current) {
                chain.push(current);
                return Err(ThemeError::Cycle {
                    chain: chain.iter().map(|theme| (*theme).to_owned()).collect(),
                });
            }
            let Some(file) = self.files.get(current) else {
                return Err(match chain.last() {
                    None => ThemeError::NoSuchTheme {
                        name: current.to_owned(),
                    },
                    Some(child) => ThemeError::MissingParent {
                        theme: (*child).to_owned(),
                        parent: current.to_owned(),
                    },
                });
            };
            chain.push(current);
            match file.extends.as_deref() {
                Some(parent) => current = parent,
                None => break,
            }
        }
        let mut spec = ThemeSpec {
            name: name.to_owned(),
            ..ThemeSpec::default()
        };
        // The root comes first, so each child's entries replace its parent's.
        for theme in chain
            .iter()
            .rev()
            .filter_map(|theme| self.files.get(*theme))
        {
            let layer = &theme.spec;
            spec.palette.extend(layer.palette.clone());
            spec.roles.extend(layer.roles.clone());
            spec.gradients.extend(layer.gradients.clone());
            spec.glyphs.extend(layer.glyphs.clone());
        }
        spec.check()?;
        Ok(spec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{Color, Modifier, Style};
    #[cfg(feature = "theme-files")]
    use crate::theme::Theme;
    use crate::theme::{
        Background, ColorDepth, ColorRef, Colors, Glyph, Gradient, Paint, Rgb, RoleSpec, ThemeFile,
        ThemeSpec,
    };
    fn file(name: &str, extends: Option<&str>, roles: &[(&str, RoleSpec)]) -> ThemeFile {
        ThemeFile {
            extends: extends.map(str::to_owned),
            spec: ThemeSpec {
                name: name.to_owned(),
                roles: roles
                    .iter()
                    .map(|(role, style)| ((*role).to_owned(), style.clone()))
                    .collect(),
                ..ThemeSpec::default()
            },
        }
    }

    fn red() -> RoleSpec {
        RoleSpec::fg(ColorRef::Paint(Paint::ansi(Color::Red)))
    }

    fn base_set() -> ThemeSet {
        let mut set = ThemeSet::new();
        let mut base = file(
            "base",
            None,
            &[
                (
                    "accent",
                    RoleSpec {
                        bold: true,
                        ..RoleSpec::default()
                    },
                ),
                (
                    "muted",
                    RoleSpec::fg(ColorRef::Paint(Paint::ansi(Color::Gray))),
                ),
            ],
        );
        base.spec.palette.insert(
            "graphite".into(),
            Paint {
                dark: Some(Rgb(132, 132, 143)),
                light: None,
                ansi: Color::DarkGray,
            },
        );
        base.spec
            .glyphs
            .insert("pointer".into(), Glyph::Text(">".into()));
        set.insert(base).unwrap();
        set
    }

    fn colors(depth: ColorDepth, background: Background) -> Colors {
        Colors { depth, background }
    }

    #[test]
    fn a_child_replaces_each_entry_of_its_parent_and_inherits_the_rest() {
        let mut set = base_set();
        let mut child = file("child", Some("base"), &[("accent", red())]);
        child
            .spec
            .palette
            .insert("graphite".into(), Paint::ansi(Color::Blue));
        set.insert(child).unwrap();
        let spec = set.spec("child").unwrap();
        // The child's accent replaces the whole entry, so it is no longer bold.
        assert_eq!(spec.roles["accent"], red());
        // Entries the child does not name are inherited.
        assert_eq!(
            spec.roles["muted"],
            base_set().spec("base").unwrap().roles["muted"]
        );
        assert_eq!(spec.glyphs["pointer"], Glyph::Text(">".into()));
        // A palette entry the child names replaces the parent's.
        assert_eq!(spec.palette["graphite"], Paint::ansi(Color::Blue));
        assert_eq!(spec.name, "child");
    }

    #[test]
    fn extends_chains_apply_from_the_root_down() {
        let mut set = base_set();
        set.insert(file("middle", Some("base"), &[("muted", red())]))
            .unwrap();
        set.insert(file("leaf", Some("middle"), &[])).unwrap();
        let spec = set.spec("leaf").unwrap();
        assert_eq!(spec.roles["muted"], red(), "middle's entry");
        assert!(spec.roles.contains_key("accent"), "root's entry");
    }

    #[test]
    fn a_missing_parent_names_the_child_and_the_parent() {
        let mut set = ThemeSet::new();
        set.insert(file("child", Some("ghost"), &[])).unwrap();
        assert_eq!(
            set.spec("child"),
            Err(ThemeError::MissingParent {
                theme: "child".into(),
                parent: "ghost".into(),
            })
        );
    }

    #[test]
    fn an_extends_loop_reports_the_chain_and_a_self_extends_is_a_loop() {
        let mut set = ThemeSet::new();
        set.insert(file("a", Some("b"), &[])).unwrap();
        set.insert(file("b", Some("a"), &[])).unwrap();
        assert_eq!(
            set.spec("a"),
            Err(ThemeError::Cycle {
                chain: vec!["a".into(), "b".into(), "a".into()],
            })
        );
        let mut set = ThemeSet::new();
        set.insert(file("self", Some("self"), &[])).unwrap();
        assert_eq!(
            set.spec("self"),
            Err(ThemeError::Cycle {
                chain: vec!["self".into(), "self".into()],
            })
        );
    }

    #[test]
    fn an_unknown_theme_name_is_no_such_theme() {
        assert_eq!(
            ThemeSet::new().spec("nope"),
            Err(ThemeError::NoSuchTheme {
                name: "nope".into()
            })
        );
    }

    #[test]
    fn inserting_a_name_twice_is_a_duplicate() {
        let mut set = base_set();
        assert_eq!(
            set.insert(file("base", None, &[])),
            Err(ThemeError::Duplicate {
                name: "base".into()
            })
        );
        assert_eq!(set.names().collect::<Vec<_>>(), ["base"]);
    }

    #[test]
    fn a_child_with_an_undefined_palette_color_fails_to_resolve() {
        let mut set = ThemeSet::new();
        set.insert(file(
            "loose",
            None,
            &[("link", RoleSpec::fg(ColorRef::Palette("purple".into())))],
        ))
        .unwrap();
        let message = set.spec("loose").unwrap_err().to_string();
        assert!(message.contains("loose"), "{message}");
        assert!(message.contains("roles.link.fg"), "{message}");
        assert!(message.contains("purple"), "{message}");
    }

    #[test]
    fn a_theme_resolves_for_every_depth_and_background() {
        let spec = base_set().spec("base").unwrap();
        let theme = spec
            .theme(colors(ColorDepth::TrueColor, Background::Dark))
            .unwrap();
        assert_eq!(theme.accent, Style::new().add_modifier(Modifier::BOLD));
        assert_eq!(theme.muted, Style::new().fg(Color::Gray));
        let light = spec
            .theme(colors(ColorDepth::Ansi16, Background::Light))
            .unwrap();
        assert_eq!(light.muted, Style::new().fg(Color::Gray));
    }

    #[test]
    fn a_theme_that_extends_nothing_takes_missing_core_parts_from_the_default() {
        let mut set = ThemeSet::new();
        set.insert(file("solo", None, &[("muted", red())])).unwrap();
        let spec = set.spec("solo").unwrap();
        let theme = spec
            .theme(colors(ColorDepth::Ansi16, Background::Dark))
            .unwrap();
        assert_eq!(theme.accent, Style::new().add_modifier(Modifier::BOLD));
        assert_eq!(theme.muted, Style::new().fg(Color::Red));
        assert_eq!(theme.glyphs.pointer, "❯");
    }

    /// An app's own theme: built from one resolved spec, failing on any
    /// name the theme does not define.
    struct AppTheme {
        live: Style,
        hero: Gradient,
        tool_result: String,
    }

    impl AppTheme {
        fn from_spec(spec: &ThemeSpec, colors: Colors) -> Result<Self, ThemeError> {
            let tool_result = match spec.glyph("tool-result")? {
                Glyph::Text(text) => text.clone(),
                _ => {
                    return Err(ThemeError::Invalid {
                        theme: spec.name.clone(),
                        place: "glyphs.tool-result".into(),
                        message: "must be a string".into(),
                    });
                }
            };
            Ok(Self {
                live: spec.style("live", colors)?,
                hero: spec.gradient("hero", colors)?,
                tool_result,
            })
        }
    }

    #[test]
    fn an_app_builds_its_own_theme_and_fails_fast_on_a_missing_name() {
        let mut set = ThemeSet::new();
        let mut app = file(
            "app",
            None,
            &[(
                "live",
                RoleSpec {
                    italic: true,
                    ..RoleSpec::default()
                },
            )],
        );
        app.spec.gradients.insert(
            "hero".into(),
            Gradient {
                dark: vec![Rgb(0, 0, 0), Rgb(255, 255, 255)],
                light: vec![],
                ansi: Color::White,
            },
        );
        app.spec
            .glyphs
            .insert("tool-result".into(), Glyph::Text("⎿".into()));
        set.insert(app).unwrap();
        let c = colors(ColorDepth::TrueColor, Background::Dark);
        let built = AppTheme::from_spec(&set.spec("app").unwrap(), c).unwrap();
        assert!(built.live.has_modifier(Modifier::ITALIC));
        assert_eq!(built.hero.at(1.0, c), Some(Color::Rgb(255, 255, 255)));
        assert_eq!(built.tool_result, "⎿");

        let mut bare = ThemeSet::new();
        bare.insert(file("bare", None, &[])).unwrap();
        let error = AppTheme::from_spec(&bare.spec("bare").unwrap(), c)
            .err()
            .unwrap();
        assert_eq!(
            error,
            ThemeError::NotDefined {
                theme: "bare".into(),
                kind: "glyph",
                name: "tool-result".into(),
            }
        );
    }

    #[test]
    fn names_come_back_sorted() {
        let mut set = ThemeSet::new();
        set.insert(file("zeta", None, &[])).unwrap();
        set.insert(file("alpha", None, &[])).unwrap();
        assert_eq!(set.names().collect::<Vec<_>>(), ["alpha", "zeta"]);
    }

    #[cfg(feature = "theme-files")]
    mod files {
        use super::*;

        /// A fresh, uniquely named directory for one test, removed on drop.
        fn scratch_dir(tag: &str) -> tempfile::TempDir {
            tempfile::Builder::new()
                .prefix(&format!("termui-theme-test-{tag}-"))
                .tempdir()
                .unwrap()
        }

        #[test]
        fn a_directory_loads_every_theme_and_resolves_extends_across_files() {
            let scratch = scratch_dir("loads");
            let dir = scratch.path();
            // `child.toml` sorts before `parent.toml`, so order must not matter.
            fs::write(
                dir.join("child.toml"),
                "name = \"child\"\nextends = \"parent\"\n[roles]\nmuted = { fg = \"red\" }\n",
            )
            .unwrap();
            fs::write(
                dir.join("parent.toml"),
                "name = \"parent\"\n[roles]\naccent = { italic = true }\n",
            )
            .unwrap();
            fs::write(dir.join("notes.txt"), "not a theme").unwrap();
            let mut set = ThemeSet::builtin();
            set.add_dir(dir).unwrap();
            assert_eq!(
                set.names().collect::<Vec<_>>(),
                ["child", "default", "graphite", "parent"]
            );
            let spec = set.spec("child").unwrap();
            assert_eq!(spec.roles["muted"], red());
            assert!(spec.roles["accent"].italic);
        }

        #[test]
        fn one_bad_file_in_a_directory_is_reported_by_its_name() {
            let scratch = scratch_dir("bad");
            let dir = scratch.path();
            fs::write(dir.join("fine.toml"), "name = \"fine\"\n").unwrap();
            fs::write(
                dir.join("broken.toml"),
                "name = \"broken\"\n[roles]\naccent = { boldd = true }\n",
            )
            .unwrap();
            let mut set = ThemeSet::new();
            let message = set.add_dir(dir).unwrap_err().to_string();
            assert!(message.contains("broken.toml"), "{message}");
            assert!(message.contains("boldd"), "{message}");
        }

        #[test]
        fn a_directory_theme_with_a_missing_parent_is_an_error() {
            let scratch = scratch_dir("parent");
            let dir = scratch.path();
            fs::write(
                dir.join("orphan.toml"),
                "name = \"orphan\"\nextends = \"ghost\"\n",
            )
            .unwrap();
            let mut set = ThemeSet::new();
            assert_eq!(
                set.add_dir(dir),
                Err(ThemeError::MissingParent {
                    theme: "orphan".into(),
                    parent: "ghost".into(),
                })
            );
        }

        #[test]
        fn a_missing_directory_is_a_read_error_that_names_it() {
            let scratch = scratch_dir("missing");
            let dir = scratch.path().join("absent");
            let message = ThemeSet::new().add_dir(&dir).unwrap_err().to_string();
            assert!(message.contains("termui-theme-test"), "{message}");
        }

        #[test]
        fn a_user_theme_extending_the_builtin_default_keeps_its_parts() {
            let mut set = ThemeSet::builtin();
            set.add_str(
                "name = \"steel\"\nextends = \"default\"\n[roles]\naccent = { fg = \"light-blue\", bold = true }\n",
                "steel.toml",
            )
            .unwrap();
            let c = colors(ColorDepth::Ansi16, Background::Dark);
            let steel = set.spec("steel").unwrap().theme(c).unwrap();
            assert_eq!(
                steel.accent,
                Style::new()
                    .fg(Color::LightBlue)
                    .add_modifier(Modifier::BOLD)
            );
            let default = Theme::default_for(c);
            assert_eq!(steel.error, default.error);
            assert_eq!(steel.glyphs, default.glyphs);
        }

        #[test]
        fn add_str_names_its_label_in_errors_and_rejects_duplicates_of_the_builtin() {
            let mut set = ThemeSet::builtin();
            let message = set
                .add_str("name = \"x\"\nnope = 1\n", "x.toml")
                .unwrap_err()
                .to_string();
            assert!(
                message.contains("x.toml") && message.contains("nope"),
                "{message}"
            );
            assert!(matches!(
                set.add_str("name = \"default\"\n", "again.toml"),
                Err(ThemeError::Duplicate { .. })
            ));
        }
    }
}
