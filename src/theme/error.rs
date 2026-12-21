//! The errors of reading, checking, and resolving themes.

use std::fmt;

/// A theme that could not be read, checked, or resolved. Each message names
/// the theme, or the file while the file is being read, and says where the
/// problem is.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ThemeError {
    /// No loaded theme has this name.
    NoSuchTheme {
        /// The name asked for.
        name: String,
    },
    /// `theme` extends `parent`, which is not loaded.
    MissingParent {
        /// The theme that extends it.
        theme: String,
        /// The theme that is not loaded.
        parent: String,
    },
    /// Themes extend each other in a loop. `chain` lists the loop from its
    /// first theme back to that same theme.
    Cycle {
        /// The themes in the loop.
        chain: Vec<String>,
    },
    /// A theme with this name is already loaded. The built-in `default` counts.
    Duplicate {
        /// The name both have.
        name: String,
    },
    /// A theme file or a theme directory could not be read.
    Read {
        /// The path.
        file: String,
        /// What the system reported.
        message: String,
    },
    /// The source is not valid TOML, has an unknown top-level key, or lacks
    /// a name.
    Format {
        /// The theme, or its file while that is being read.
        theme: String,
        /// What is wrong, with the line.
        message: String,
    },
    /// A value is wrong. `place` says where, for example `roles.accent.fg`.
    Invalid {
        /// The theme, or its file while that is being read.
        theme: String,
        /// The key that holds the value.
        place: String,
        /// What is wrong with it.
        message: String,
    },
    /// The theme has no role, gradient, or glyph with this name.
    NotDefined {
        /// The theme that was asked.
        theme: String,
        /// `role`, `gradient`, or `glyph`.
        kind: &'static str,
        /// The name asked for.
        name: String,
    },
}

impl fmt::Display for ThemeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSuchTheme { name } => write!(f, "no theme named `{name}` is loaded"),
            Self::MissingParent { theme, parent } => {
                write!(f, "theme `{theme}` extends `{parent}`, which is not loaded")
            }
            Self::Cycle { chain } => {
                write!(
                    f,
                    "themes extend each other in a loop: {}",
                    chain.join(" -> ")
                )
            }
            Self::Duplicate { name } => write!(f, "a theme named `{name}` is already loaded"),
            Self::Read { file, message } => write!(f, "cannot read `{file}`: {message}"),
            Self::Format { theme, message } => write!(f, "theme `{theme}`: {message}"),
            Self::Invalid {
                theme,
                place,
                message,
            } => write!(f, "theme `{theme}`: {place}: {message}"),
            Self::NotDefined { theme, kind, name } => {
                write!(f, "theme `{theme}` has no {kind} named `{name}`")
            }
        }
    }
}

impl std::error::Error for ThemeError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_name_the_theme_and_the_place() {
        let invalid = ThemeError::Invalid {
            theme: "steel.toml".into(),
            place: "roles.muted.fg".into(),
            message: "`purple` is undefined".into(),
        };
        assert_eq!(
            invalid.to_string(),
            "theme `steel.toml`: roles.muted.fg: `purple` is undefined"
        );
        let cycle = ThemeError::Cycle {
            chain: vec!["a".into(), "b".into(), "a".into()],
        };
        assert_eq!(
            cycle.to_string(),
            "themes extend each other in a loop: a -> b -> a"
        );
    }
}
