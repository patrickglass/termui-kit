//! What the terminal can show, read from environment variables.
//!
//! The decision is a pure function over the variables' values, so tests pass a
//! map instead of touching the process environment.

use crate::theme::{Background, ColorDepth, Colors};

/// Colors and background from the process environment.
///
/// Windows consoles show 24-bit color but do not set `TERM` or `COLORTERM` to
/// say so. On Windows, colors are 24-bit when neither is set.
pub fn detect_colors() -> Colors {
    let get = |name: &str| std::env::var(name).ok();
    if cfg!(windows) {
        colors_from_env(as_a_console(get))
    } else {
        colors_from_env(get)
    }
}

/// `get`, with 24-bit color where neither `TERM` nor `COLORTERM` is set.
fn as_a_console(get: impl Fn(&str) -> Option<String>) -> impl Fn(&str) -> Option<String> {
    move |name| {
        let unsaid = name == "COLORTERM" && get("TERM").is_none();
        get(name).or_else(|| unsaid.then(|| "truecolor".into()))
    }
}

/// Colors and background from `get`, which returns a variable's value when it
/// is set.
///
/// - `NO_COLOR` (set and not empty): no color. It wins over everything.
/// - `TERM=dumb`: no color; the terminal cannot show escapes.
/// - `COLORTERM` of `truecolor` or `24bit`, or a `TERM` ending in `-direct`:
///   24-bit color.
/// - `TERM` ending in `256color`: the 256-color palette.
/// - Anything else: the 16 ANSI colors.
///
/// `COLORFGBG` (`fg;bg` or `fg;default;bg`, set by some terminals) gives the
/// background: a light one (white, or ANSI 7) means a light background.
/// Without it the background is dark.
pub fn colors_from_env(get: impl Fn(&str) -> Option<String>) -> Colors {
    let var = |name: &str| get(name).unwrap_or_default();
    let term = var("TERM");
    let depth = if !var("NO_COLOR").is_empty() || term == "dumb" {
        ColorDepth::NoColor
    } else if matches!(var("COLORTERM").as_str(), "truecolor" | "24bit")
        || term.ends_with("-direct")
    {
        ColorDepth::TrueColor
    } else if term.ends_with("256color") {
        ColorDepth::Ansi256
    } else {
        ColorDepth::Ansi16
    };
    let background = match background_slot(&var("COLORFGBG")) {
        Some(7 | 15) => Background::Light,
        _ => Background::Dark,
    };
    Colors { depth, background }
}

/// The background color slot named last in `COLORFGBG`.
fn background_slot(colorfgbg: &str) -> Option<u8> {
    colorfgbg.rsplit(';').next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        move |name| map.get(name).cloned()
    }

    #[test]
    fn an_empty_environment_is_sixteen_colors_on_a_dark_background() {
        assert_eq!(colors_from_env(env(&[])), Colors::default());
    }

    #[test]
    fn no_color_wins_when_set_to_anything_but_empty() {
        let colors = colors_from_env(env(&[("NO_COLOR", "1"), ("COLORTERM", "truecolor")]));
        assert_eq!(colors.depth, ColorDepth::NoColor);
        let empty = colors_from_env(env(&[("NO_COLOR", ""), ("COLORTERM", "truecolor")]));
        assert_eq!(empty.depth, ColorDepth::TrueColor);
    }

    #[test]
    fn a_dumb_terminal_gets_no_color() {
        let colors = colors_from_env(env(&[("TERM", "dumb"), ("COLORTERM", "truecolor")]));
        assert_eq!(colors.depth, ColorDepth::NoColor);
    }

    #[test]
    fn colorterm_reports_twenty_four_bit_color() {
        for value in ["truecolor", "24bit"] {
            let colors = colors_from_env(env(&[("COLORTERM", value)]));
            assert_eq!(colors.depth, ColorDepth::TrueColor, "{value}");
        }
        let unknown = colors_from_env(env(&[("COLORTERM", "yes")]));
        assert_eq!(unknown.depth, ColorDepth::Ansi16);
    }

    #[test]
    fn direct_color_terminfo_entries_are_twenty_four_bit() {
        let colors = colors_from_env(env(&[("TERM", "xterm-direct")]));
        assert_eq!(colors.depth, ColorDepth::TrueColor);
    }

    #[test]
    fn a_256color_term_gets_the_palette() {
        for term in ["xterm-256color", "screen-256color"] {
            let colors = colors_from_env(env(&[("TERM", term)]));
            assert_eq!(colors.depth, ColorDepth::Ansi256, "{term}");
        }
        let plain = colors_from_env(env(&[("TERM", "xterm")]));
        assert_eq!(plain.depth, ColorDepth::Ansi16);
    }

    #[test]
    fn a_windows_console_is_twenty_four_bit_unless_it_says_otherwise() {
        let depth = |pairs| colors_from_env(as_a_console(env(pairs))).depth;
        assert_eq!(depth(&[]), ColorDepth::TrueColor);
        assert_eq!(depth(&[("TERM", "xterm-256color")]), ColorDepth::Ansi256);
        assert_eq!(depth(&[("COLORTERM", "yes")]), ColorDepth::Ansi16);
        assert_eq!(depth(&[("TERM", "dumb")]), ColorDepth::NoColor);
        assert_eq!(depth(&[("NO_COLOR", "1")]), ColorDepth::NoColor);
    }

    #[test]
    fn colorfgbg_names_a_light_background_by_its_last_slot() {
        let light = |value| colors_from_env(env(&[("COLORFGBG", value)])).background;
        assert_eq!(light("0;15"), Background::Light);
        assert_eq!(light("0;7"), Background::Light);
        assert_eq!(light("0;default;15"), Background::Light);
        assert_eq!(light("15;0"), Background::Dark);
        assert_eq!(light("0;8"), Background::Dark);
        assert_eq!(light("nonsense"), Background::Dark);
        assert_eq!(light(""), Background::Dark);
    }
}
