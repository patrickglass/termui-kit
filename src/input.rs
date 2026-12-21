//! Input events: keys, the mouse, pasted text, resizes, and focus.
//!
//! These are termui's own types, so widgets and tests never depend on the
//! terminal backend. `term` decodes the terminal's input bytes into them.

use std::fmt;
use std::ops::{BitOr, BitOrAssign};

use crate::layout::{HitId, Size};

/// A key, without its modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum KeyCode {
    /// A character, as typed: Shift is already applied to letters.
    Char(char),
    /// Enter or Return.
    Enter,
    /// Escape.
    Esc,
    /// Backspace, which deletes before the cursor.
    Backspace,
    /// Forward delete.
    Delete,
    /// Tab.
    Tab,
    /// Shift+Tab.
    BackTab,
    /// Up arrow.
    Up,
    /// Down arrow.
    Down,
    /// Left arrow.
    Left,
    /// Right arrow.
    Right,
    /// Home.
    Home,
    /// End.
    End,
    /// Page Up.
    PageUp,
    /// Page Down.
    PageDown,
    /// Insert.
    Insert,
    /// A function key, F1 to F24.
    F(u8),
}

/// Modifier keys held with a key, combined with `|`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct KeyModifiers(u8);

impl KeyModifiers {
    /// No modifiers.
    pub const NONE: Self = Self(0);
    /// Shift.
    pub const SHIFT: Self = Self(1);
    /// Control.
    pub const CONTROL: Self = Self(1 << 1);
    /// Alt, or Option on a Mac.
    pub const ALT: Self = Self(1 << 2);
    /// Super: Command on a Mac, the Windows key elsewhere.
    pub const SUPER: Self = Self(1 << 3);

    /// True when no modifier is held.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// True when every modifier in `other` is held.
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// True when any modifier in `other` is held.
    pub const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    /// Add the modifiers in `other`.
    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    /// Take away the modifiers in `other`.
    pub fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }
}

impl BitOr for KeyModifiers {
    type Output = Self;
    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl BitOrAssign for KeyModifiers {
    fn bitor_assign(&mut self, other: Self) {
        self.insert(other);
    }
}

/// Whether a key went down, repeats, or came up. Only terminals with the
/// keyboard protocol report repeats and releases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum KeyEventKind {
    /// The key went down.
    #[default]
    Press,
    /// The key is held and repeating.
    Repeat,
    /// The key came up. Only some terminals report it.
    Release,
}

/// A key, the modifiers held with it, and whether it went down or up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyEvent {
    /// The key.
    pub code: KeyCode,
    /// The modifiers held with it.
    pub modifiers: KeyModifiers,
    /// Whether it was pressed, repeated, or released.
    pub kind: KeyEventKind,
}

impl KeyEvent {
    /// A key press.
    pub const fn new(code: KeyCode, modifiers: KeyModifiers) -> Self {
        Self {
            code,
            modifiers,
            kind: KeyEventKind::Press,
        }
    }

    /// True for `code` with exactly `modifiers` held. Shift is ignored for
    /// characters, which already carry it (`A`, `?`).
    pub fn is(&self, code: KeyCode, modifiers: KeyModifiers) -> bool {
        let mut held = self.modifiers;
        if matches!(self.code, KeyCode::Char(_)) && !modifiers.contains(KeyModifiers::SHIFT) {
            held.remove(KeyModifiers::SHIFT);
        }
        self.code == code && held == modifiers
    }
}

impl fmt::Display for KeyEvent {
    /// The key as people write it: `ctrl+n`, `shift+enter`, `esc`, `a`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (modifier, name) in [
            (KeyModifiers::CONTROL, "ctrl+"),
            (KeyModifiers::ALT, "alt+"),
            (KeyModifiers::SUPER, "super+"),
            (KeyModifiers::SHIFT, "shift+"),
        ] {
            let shift_in_char =
                modifier == KeyModifiers::SHIFT && matches!(self.code, KeyCode::Char(_));
            if self.modifiers.contains(modifier) && !shift_in_char {
                f.write_str(name)?;
            }
        }
        match self.code {
            KeyCode::Char(' ') => f.write_str("space"),
            KeyCode::Char(ch) => write!(f, "{ch}"),
            KeyCode::Enter => f.write_str("enter"),
            KeyCode::Esc => f.write_str("esc"),
            KeyCode::Backspace => f.write_str("backspace"),
            KeyCode::Delete => f.write_str("delete"),
            KeyCode::Tab => f.write_str("tab"),
            KeyCode::BackTab => f.write_str("shift+tab"),
            KeyCode::Up => f.write_str("↑"),
            KeyCode::Down => f.write_str("↓"),
            KeyCode::Left => f.write_str("←"),
            KeyCode::Right => f.write_str("→"),
            KeyCode::Home => f.write_str("home"),
            KeyCode::End => f.write_str("end"),
            KeyCode::PageUp => f.write_str("pgup"),
            KeyCode::PageDown => f.write_str("pgdn"),
            KeyCode::Insert => f.write_str("insert"),
            KeyCode::F(n) => write!(f, "f{n}"),
        }
    }
}

/// A mouse button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MouseButton {
    /// The main button.
    Left,
    /// The secondary button.
    Right,
    /// The middle button, or a pressed wheel.
    Middle,
}

/// What the mouse did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MouseEventKind {
    /// A button went down.
    Down(MouseButton),
    /// A button came up.
    Up(MouseButton),
    /// The mouse moved with a button held.
    Drag(MouseButton),
    /// The mouse moved with no button held.
    Moved,
    /// The wheel turned one tick up.
    ScrollUp,
    /// The wheel turned one tick down.
    ScrollDown,
    /// The wheel turned one tick left.
    ScrollLeft,
    /// The wheel turned one tick right.
    ScrollRight,
}

/// A mouse event at a cell, counted from the top-left of the drawn area.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MouseEvent {
    /// What the mouse did.
    pub kind: MouseEventKind,
    /// The column, counted from 0 at the left.
    pub column: u16,
    /// The row, counted from 0 at the top.
    pub row: u16,
    /// The modifiers held with it.
    pub modifiers: KeyModifiers,
    /// What the last frame drew under the pointer, when it recorded a hit
    /// region there. The runtime fills this in.
    pub hit: Option<HitId>,
}

/// Something the user or the terminal did.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Input {
    /// The terminal's answer to where its cursor is: a row, counted from 0.
    /// The runtime uses it to place clicks, and a model never sees it.
    CursorRow(u16),
    /// A key.
    Key(KeyEvent),
    /// The mouse.
    Mouse(MouseEvent),
    /// Text pasted with bracketed paste.
    Paste(String),
    /// The terminal's new size.
    Resize(Size),
    /// The terminal gained (`true`) or lost focus.
    Focus(bool),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_print_the_way_help_text_writes_them() {
        let key = |code, modifiers| KeyEvent::new(code, modifiers).to_string();
        assert_eq!(key(KeyCode::Char('n'), KeyModifiers::CONTROL), "ctrl+n");
        assert_eq!(key(KeyCode::Enter, KeyModifiers::SHIFT), "shift+enter");
        assert_eq!(key(KeyCode::Char('A'), KeyModifiers::SHIFT), "A");
        assert_eq!(
            key(KeyCode::Up, KeyModifiers::CONTROL | KeyModifiers::ALT),
            "ctrl+alt+↑"
        );
        assert_eq!(key(KeyCode::Char(' '), KeyModifiers::NONE), "space");
    }

    #[test]
    fn matching_ignores_shift_on_characters_only() {
        let upper = KeyEvent::new(KeyCode::Char('?'), KeyModifiers::SHIFT);
        assert!(upper.is(KeyCode::Char('?'), KeyModifiers::NONE));
        let shift_enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT);
        assert!(!shift_enter.is(KeyCode::Enter, KeyModifiers::NONE));
        assert!(shift_enter.is(KeyCode::Enter, KeyModifiers::SHIFT));
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert!(ctrl_c.modifiers.contains(KeyModifiers::CONTROL));
        assert!(!ctrl_c.is(KeyCode::Char('c'), KeyModifiers::NONE));
    }
}
