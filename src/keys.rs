//! Key chords, key bindings, and the help text generated from them.
//!
//! A [`Binding`] is data: one or more [`KeyChord`]s, an optional help pair
//! (keys and what they do), and an enabled flag. Widgets keep a [`Bindings`]
//! table so the app can read it for help text and rebind it later. The help
//! functions ([`help_line`], [`help_table`]) render any bindings in theme
//! styles, so `/help`, the landing screen, and hint lines share one source.

use std::fmt;
use std::str::FromStr;

use crate::input::{KeyCode, KeyEvent, KeyModifiers};
use crate::layout::{Block, wrap};
use crate::text::{Line, Span, width as cells};
use crate::theme::Theme;

/// One key with its modifiers, such as `ctrl+n`, `shift+enter`, or `?`.
///
/// Chords print the way help text writes them ([`KeyEvent`]'s display), and
/// parse from the same words. Matching follows [`KeyEvent::is`]: Shift is
/// ignored on characters unless the chord names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyChord {
    /// The key without its modifiers.
    pub code: KeyCode,
    /// The modifiers that must be held.
    pub modifiers: KeyModifiers,
}

impl KeyChord {
    /// A chord for `code` with exactly `modifiers` held.
    pub const fn new(code: KeyCode, modifiers: KeyModifiers) -> Self {
        Self { code, modifiers }
    }

    /// True when `key` is this chord's key with the same modifiers.
    pub fn matches(&self, key: &KeyEvent) -> bool {
        key.is(self.code, self.modifiers)
    }
}

impl fmt::Display for KeyChord {
    /// `ctrl+n`, `shift+enter`, `esc`, `↑`, `space`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", KeyEvent::new(self.code, self.modifiers))
    }
}

/// A chord text that names no key, such as `ctrl+` or `hyper+a`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseKeyError {
    text: String,
}

impl fmt::Display for ParseKeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown key `{}`", self.text)
    }
}

impl std::error::Error for ParseKeyError {}

impl FromStr for KeyChord {
    type Err = ParseKeyError;

    /// Parses `ctrl+n`, `alt+left`, `shift+tab`, `F5`, `?`, or `ctrl++`.
    /// Modifier and key names are case-insensitive; characters keep their case.
    fn from_str(text: &str) -> Result<Self, ParseKeyError> {
        let error = || ParseKeyError {
            text: text.to_owned(),
        };
        let text = text.trim();
        let (modifier_part, key_part) = if text == "+" {
            ("", "+")
        } else if let Some(rest) = text.strip_suffix("++") {
            (rest, "+")
        } else if let Some((modifiers, key)) = text.rsplit_once('+') {
            (modifiers, key)
        } else {
            ("", text)
        };
        let mut modifiers = KeyModifiers::NONE;
        if !modifier_part.is_empty() {
            for name in modifier_part.split('+') {
                modifiers |= match name.to_ascii_lowercase().as_str() {
                    "ctrl" | "control" => KeyModifiers::CONTROL,
                    "alt" | "option" => KeyModifiers::ALT,
                    "shift" => KeyModifiers::SHIFT,
                    "super" => KeyModifiers::SUPER,
                    _ => return Err(error()),
                };
            }
        }
        let lower = key_part.to_ascii_lowercase();
        let named = match lower.as_str() {
            "enter" | "return" => Some(KeyCode::Enter),
            "esc" | "escape" => Some(KeyCode::Esc),
            "backspace" => Some(KeyCode::Backspace),
            "delete" | "del" => Some(KeyCode::Delete),
            "tab" => Some(KeyCode::Tab),
            "backtab" => Some(KeyCode::BackTab),
            "up" | "↑" => Some(KeyCode::Up),
            "down" | "↓" => Some(KeyCode::Down),
            "left" | "←" => Some(KeyCode::Left),
            "right" | "→" => Some(KeyCode::Right),
            "home" => Some(KeyCode::Home),
            "end" => Some(KeyCode::End),
            "pgup" | "pageup" => Some(KeyCode::PageUp),
            "pgdn" | "pagedown" => Some(KeyCode::PageDown),
            "insert" => Some(KeyCode::Insert),
            "space" => Some(KeyCode::Char(' ')),
            _ => None,
        };
        let code = if let Some(code) = named {
            code
        } else if let Some(number) = lower.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
            if !(1..=24).contains(&number) {
                return Err(error());
            }
            KeyCode::F(number)
        } else {
            let mut chars = key_part.chars();
            match (chars.next(), chars.next()) {
                (Some(ch), None) => KeyCode::Char(ch),
                _ => return Err(error()),
            }
        };
        // Help text writes Shift+Tab as `shift+tab`, the back-tab key.
        if code == KeyCode::Tab && modifiers.contains(KeyModifiers::SHIFT) {
            let mut rest = modifiers;
            rest.remove(KeyModifiers::SHIFT);
            return Ok(Self::new(KeyCode::BackTab, rest));
        }
        Ok(Self::new(code, modifiers))
    }
}

/// What a binding does and how help text describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    /// Any of these keys triggers the binding.
    pub chords: Vec<KeyChord>,
    /// The keys and the description shown in help, such as
    /// `("ctrl+n", "new worktree")`. Bindings without one stay out of help.
    pub help: Option<(&'static str, &'static str)>,
    /// A disabled binding matches nothing and shows in no help.
    pub enabled: bool,
}

impl Binding {
    /// An enabled binding for `chords`, with no help text.
    pub fn new(chords: impl IntoIterator<Item = KeyChord>) -> Self {
        Self {
            chords: chords.into_iter().collect(),
            help: None,
            enabled: true,
        }
    }

    /// The same binding with help text: the keys to show and what they do.
    pub fn with_help(mut self, keys: &'static str, text: &'static str) -> Self {
        self.help = Some((keys, text));
        self
    }

    /// True when the binding is enabled and `key` is one of its chords.
    pub fn matches(&self, key: &KeyEvent) -> bool {
        self.enabled && self.chords.iter().any(|chord| chord.matches(key))
    }
}

/// Bindings for one widget's commands, in priority order: the first enabled
/// binding that matches a key wins. Apps read it for help and rebind by command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bindings<A> {
    entries: Vec<(A, Binding)>,
}

impl<A: PartialEq> Bindings<A> {
    /// A table with `entries` in priority order.
    pub fn new(entries: impl IntoIterator<Item = (A, Binding)>) -> Self {
        Self {
            entries: entries.into_iter().collect(),
        }
    }

    /// The command for `key`: the first enabled binding that matches it.
    pub fn command(&self, key: &KeyEvent) -> Option<&A> {
        self.entries
            .iter()
            .find(|(_, binding)| binding.matches(key))
            .map(|(command, _)| command)
    }

    /// The binding for `command`, enabled or not.
    pub fn get(&self, command: &A) -> Option<&Binding> {
        self.entries
            .iter()
            .find(|(entry, _)| entry == command)
            .map(|(_, binding)| binding)
    }

    /// Give `command` the binding `binding`, replacing its old one in place.
    /// A command not yet in the table is added last.
    pub fn bind(&mut self, command: A, binding: Binding) {
        match self.entries.iter_mut().find(|(entry, _)| *entry == command) {
            Some(entry) => entry.1 = binding,
            None => self.entries.push((command, binding)),
        }
    }

    /// Every command with its binding, in priority order.
    pub fn iter(&self) -> impl Iterator<Item = (&A, &Binding)> {
        self.entries
            .iter()
            .map(|(command, binding)| (command, binding))
    }
}

/// The help pairs (keys, what they do) of the enabled bindings that have
/// help text, in order. The help renderers below use them; an app can use
/// them to write help as plain text.
pub fn help_pairs<'a>(
    bindings: impl IntoIterator<Item = &'a Binding>,
) -> Vec<(&'static str, &'static str)> {
    bindings
        .into_iter()
        .filter(|binding| binding.enabled)
        .filter_map(|binding| binding.help)
        .collect()
}

/// The bindings as one line of help, `key text · key text`, word-wrapped to
/// `width`. Keys use the accent style and descriptions the muted one.
pub fn help_line<'a>(
    theme: &Theme,
    width: u16,
    bindings: impl IntoIterator<Item = &'a Binding>,
) -> Block {
    if width == 0 {
        return Block::new(0);
    }
    let mut spans = Vec::new();
    for (index, (keys, text)) in help_pairs(bindings).into_iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled(" · ", theme.muted.clone()));
        }
        spans.push(Span::styled(keys, theme.accent.clone()));
        spans.push(Span::styled(format!(" {text}"), theme.muted.clone()));
    }
    Block::from_lines(width, wrap(&spans, usize::from(width)))
}

/// `(keys, text)` pairs as exactly one line, `key text · key text`. When they
/// do not fit, whole pairs drop from the right, except the last, so put the most
/// useful first and the way out last. Use it
/// under a screen whose keys change with what is selected; [`help_line`] takes
/// bindings, and wraps instead.
pub fn key_line<'a>(
    theme: &Theme,
    width: u16,
    pairs: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Block {
    let pairs: Vec<_> = pairs.into_iter().collect();
    let line = |shown: &[(&str, &str)]| {
        let mut line = Line::default();
        for (keys, text) in shown {
            if !line.spans.is_empty() {
                line.push_span(Span::styled(" · ", theme.muted.clone()));
            }
            line.push_span(Span::styled((*keys).to_owned(), theme.accent.clone()));
            line.push_span(Span::styled(format!(" {text}"), theme.muted.clone()));
        }
        line
    };
    let Some((last, first)) = pairs.split_last() else {
        return Block::from_lines(width, [Line::default()]);
    };
    let fitting = (0..=first.len()).rev().find_map(|kept| {
        let shown = [&first[..kept], &[*last]].concat();
        let line = line(&shown);
        (line.width() <= usize::from(width)).then_some(line)
    });
    Block::from_lines(width, [fitting.unwrap_or_default()])
}

/// The bindings as a table: keys in a column as wide as the widest key, then
/// the descriptions, word-wrapped to the rest of `width`.
pub fn help_table<'a>(
    theme: &Theme,
    width: u16,
    bindings: impl IntoIterator<Item = &'a Binding>,
) -> Block {
    const GAP: usize = 2;
    let rows = help_pairs(bindings);
    let key_width = rows.iter().map(|(keys, _)| cells(keys)).max().unwrap_or(0);
    let inner = usize::from(width).saturating_sub(key_width + GAP).max(1);
    let mut block = Block::new(width);
    for (keys, text) in rows {
        let body = wrap(&[Span::styled(text, theme.muted.clone())], inner);
        for (row, line) in body.into_iter().enumerate() {
            let key = if row == 0 {
                Line::from(Span::styled(keys, theme.accent.clone()))
            } else {
                Line::default()
            };
            let mut spans = crate::layout::pad(&key, key_width).spans;
            spans.push(Span::raw(" ".repeat(GAP)));
            spans.extend(line.spans);
            block.push(Line::from(spans));
        }
    }
    block
}

/// Help drawn from sample bindings, for the gallery and the layout checks.
#[cfg(any(test, feature = "samples"))]
pub(crate) fn samples(theme: &Theme) -> Vec<crate::widgets::Sample> {
    let bindings = vec![
        Binding::new([KeyChord::new(KeyCode::Char('n'), KeyModifiers::CONTROL)])
            .with_help("ctrl+n", "new worktree"),
        Binding::new([KeyChord::new(KeyCode::Esc, KeyModifiers::NONE)]).with_help("esc", "clear"),
        Binding::new([KeyChord::new(KeyCode::Char('?'), KeyModifiers::NONE)])
            .with_help("?", "show keys"),
        Binding::new([KeyChord::new(KeyCode::Char('x'), KeyModifiers::CONTROL)]),
    ];
    let line_theme = theme.clone();
    let line_bindings = bindings.clone();
    let table_theme = theme.clone();
    vec![
        (
            "keys: help line",
            Box::new(move |width| help_line(&line_theme, width, &line_bindings)),
        ),
        (
            "keys: help table",
            Box::new(move |width| help_table(&table_theme, width, &bindings)),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{KeyCode, KeyEvent, KeyModifiers};
    use crate::testing::{assert_fits, to_text};
    use crate::theme::Theme;

    fn chord(text: &str) -> KeyChord {
        text.parse()
            .unwrap_or_else(|error| panic!("{text}: {error}"))
    }

    fn press(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    #[test]
    fn chords_parse_and_print_the_way_help_text_writes_them() {
        for text in [
            "ctrl+n",
            "shift+enter",
            "esc",
            "alt+←",
            "?",
            "ctrl+alt+↑",
            "space",
            "enter",
            "f5",
            "shift+tab",
            "ctrl++",
            "pgdn",
            "home",
            "backspace",
            "delete",
            "tab",
            "A",
        ] {
            assert_eq!(chord(text).to_string(), text, "round trip of {text}");
        }
    }

    #[test]
    fn chords_accept_word_names_for_arrows_and_modifier_aliases() {
        assert_eq!(chord("up"), chord("↑"));
        assert_eq!(chord("Control+n"), chord("ctrl+n"));
        assert_eq!(chord("return"), chord("enter"));
        assert_eq!(
            chord("+"),
            KeyChord::new(KeyCode::Char('+'), KeyModifiers::NONE)
        );
    }

    #[test]
    fn chords_reject_unknown_keys_and_modifiers() {
        for text in ["", "ctrl+", "bogus", "hyper+a", "ctrl+nope", "f99"] {
            assert!(text.parse::<KeyChord>().is_err(), "{text} should not parse");
        }
    }

    #[test]
    fn a_chord_matches_the_key_it_names_with_exact_modifiers() {
        let shift_enter = chord("shift+enter");
        assert!(shift_enter.matches(&press(KeyCode::Enter, KeyModifiers::SHIFT)));
        assert!(!shift_enter.matches(&press(KeyCode::Enter, KeyModifiers::NONE)));
        assert!(!chord("enter").matches(&press(KeyCode::Enter, KeyModifiers::SHIFT)));
    }

    #[test]
    fn shift_on_characters_is_ignored_unless_the_chord_names_it() {
        assert!(chord("?").matches(&press(KeyCode::Char('?'), KeyModifiers::SHIFT)));
        assert!(!chord("shift+?").matches(&press(KeyCode::Char('?'), KeyModifiers::NONE)));
    }

    #[test]
    fn a_disabled_binding_matches_nothing() {
        let mut binding = Binding::new([chord("ctrl+n")]);
        let key = press(KeyCode::Char('n'), KeyModifiers::CONTROL);
        assert!(binding.matches(&key));
        binding.enabled = false;
        assert!(!binding.matches(&key));
    }

    #[test]
    fn a_table_finds_the_first_enabled_command_for_a_key_and_can_rebind() {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum Cmd {
            Send,
            Save,
        }
        let mut table = Bindings::new([
            (Cmd::Send, Binding::new([chord("enter")])),
            (Cmd::Save, Binding::new([chord("ctrl+s")])),
        ]);
        let enter = press(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(table.command(&enter), Some(&Cmd::Send));
        table.bind(Cmd::Send, Binding::new([chord("ctrl+enter")]));
        assert_eq!(table.command(&enter), None);
        assert_eq!(
            table.command(&press(KeyCode::Enter, KeyModifiers::CONTROL)),
            Some(&Cmd::Send)
        );
        assert_eq!(table.iter().count(), 2);
    }

    fn help_bindings() -> Vec<Binding> {
        vec![
            Binding::new([chord("ctrl+n")]).with_help("ctrl+n", "new worktree"),
            Binding::new([chord("esc")]).with_help("esc", "clear"),
            Binding::new([chord("ctrl+x")]),
            Binding {
                enabled: false,
                ..Binding::new([chord("ctrl+y")]).with_help("ctrl+y", "hidden")
            },
        ]
    }

    #[test]
    fn help_pairs_are_the_enabled_bindings_with_help_in_order() {
        assert_eq!(
            help_pairs(&help_bindings()),
            [("ctrl+n", "new worktree"), ("esc", "clear")]
        );
    }

    #[test]
    fn help_line_lists_enabled_bindings_that_have_help_text() {
        let theme = Theme::default();
        let block = help_line(&theme, 80, &help_bindings());
        assert_eq!(
            to_text(block.lines(), 80).trim_end(),
            "ctrl+n new worktree · esc clear"
        );
    }

    #[test]
    fn help_line_wraps_at_the_width_without_losing_words() {
        let theme = Theme::default();
        let block = help_line(&theme, 16, &help_bindings());
        assert!(block.height() > 1, "{}", to_text(block.lines(), 16));
        let joined = to_text(block.lines(), 16)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(joined, "ctrl+n new worktree · esc clear");
    }

    #[test]
    fn help_table_measures_the_key_column() {
        let theme = Theme::default();
        let block = help_table(&theme, 40, &help_bindings());
        let text = to_text(block.lines(), 40);
        let rows: Vec<&str> = text.lines().map(str::trim_end).collect();
        assert_eq!(rows, ["ctrl+n  new worktree", "esc     clear"]);
    }

    #[test]
    fn help_keys_are_styled_as_accent_and_text_as_muted() {
        let theme = Theme::default();
        let block = help_table(&theme, 40, &help_bindings()[..1]);
        let first = &block.lines()[0];
        assert_eq!(first.spans[0].style, theme.accent);
        assert_eq!(first.spans[2].style, theme.muted);
    }

    #[test]
    fn every_sample_fits_every_width() {
        for (name, render) in samples(&Theme::default()) {
            assert_fits(name, 1..=140, |width| render(width).into_lines());
        }
    }

    #[test]
    fn help_renders_fit_every_width() {
        every_sample_fits_every_width();
        let theme = Theme::default();
        assert_fits("help table", 1..=140, |width| {
            help_table(&theme, width, &help_bindings()).into_lines()
        });
    }
}
