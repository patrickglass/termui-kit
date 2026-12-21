//! Escape sequences for one cell's look: SGR attributes and colors, the
//! underline color, and OSC 8 hyperlinks.
//!
//! Only escape sequences are written; no terminal library is used. [`set_pen`]
//! tracks the pen the terminal has now, so a run of cells with the same look
//! writes its escapes once, and it resets with `SGR 0` only when an attribute
//! has to be turned off (turning one on needs no reset).

use std::fmt::Write as _;

use crate::text::{Color, Line, Link, Modifier, Style, Underline, grapheme_width};
use crate::theme::{ColorDepth, Rgb};

/// The look a cell is drawn in, with colors already fitted to the terminal's
/// depth.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Look {
    pub(crate) fg: Color,
    pub(crate) bg: Color,
    pub(crate) underline_color: Color,
    /// The underline kind. `Some` exactly when `modifiers` has `UNDERLINED`.
    pub(crate) underline: Option<Underline>,
    pub(crate) modifiers: Modifier,
    pub(crate) link: Option<Link>,
}

impl Look {
    /// The look of `style` on a terminal showing `depth` colors.
    pub(crate) fn of(style: &Style, depth: ColorDepth) -> Self {
        let modifiers = style.add_modifier;
        let underline = modifiers
            .contains(Modifier::UNDERLINED)
            .then(|| style.underline.unwrap_or_default());
        Self {
            fg: shade(style.fg.unwrap_or_default(), depth),
            bg: shade(style.bg.unwrap_or_default(), depth),
            underline_color: shade(style.underline_color.unwrap_or_default(), depth),
            underline,
            modifiers,
            link: style.link.clone(),
        }
    }
}

/// The xterm default RGB values of the 16 ANSI slots. The nearest slot is
/// chosen against these.
const ANSI_RGB: [(u8, u8, u8); 16] = [
    (0, 0, 0),
    (205, 0, 0),
    (0, 205, 0),
    (205, 205, 0),
    (0, 0, 238),
    (205, 0, 205),
    (0, 205, 205),
    (229, 229, 229),
    (127, 127, 127),
    (255, 0, 0),
    (0, 255, 0),
    (255, 255, 0),
    (92, 92, 255),
    (255, 0, 255),
    (0, 255, 255),
    (255, 255, 255),
];

/// `color` as the terminal of `depth` can show it: truecolor is kept, 256
/// colors take the nearest palette entry, 16 colors take the nearest ANSI
/// slot, and no color drops every color.
pub(crate) fn shade(color: Color, depth: ColorDepth) -> Color {
    match (depth, color) {
        (ColorDepth::NoColor, _) => Color::Reset,
        (ColorDepth::TrueColor, _) | (_, Color::Reset) => color,
        (ColorDepth::Ansi256, Color::Rgb(r, g, b)) => Color::Indexed(Rgb(r, g, b).nearest_256()),
        (ColorDepth::Ansi16, Color::Rgb(r, g, b)) => {
            shade(Color::Indexed(Rgb(r, g, b).nearest_256()), depth)
        }
        (ColorDepth::Ansi16, Color::Indexed(index)) if index < 16 => {
            Color::from_ansi_index(index).unwrap_or_default()
        }
        (ColorDepth::Ansi16, Color::Indexed(index)) => nearest_slot(indexed_rgb(index)),
        _ => color,
    }
}

/// The RGB value of an xterm 256-color palette entry.
fn indexed_rgb(index: u8) -> (u8, u8, u8) {
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    match index {
        0..=15 => ANSI_RGB[usize::from(index)],
        16..=231 => {
            let cube = index - 16;
            (
                LEVELS[usize::from(cube / 36)],
                LEVELS[usize::from(cube / 6 % 6)],
                LEVELS[usize::from(cube % 6)],
            )
        }
        232..=255 => {
            let grey = 8 + 10 * (index - 232);
            (grey, grey, grey)
        }
    }
}

/// The ANSI slot whose default color is nearest to `target`.
fn nearest_slot(target: (u8, u8, u8)) -> Color {
    let distance = |slot: (u8, u8, u8)| {
        let d = |a: u8, b: u8| u32::from(a.abs_diff(b)).pow(2);
        d(slot.0, target.0) + d(slot.1, target.1) + d(slot.2, target.2)
    };
    let index = (0u8..16)
        .min_by_key(|&slot| distance(ANSI_RGB[usize::from(slot)]))
        .unwrap_or(0);
    Color::from_ansi_index(index).unwrap_or_default()
}

/// The SGR parameter for a foreground or background color.
pub(crate) fn color_code(color: Color, background: bool) -> String {
    let base: u16 = if background { 40 } else { 30 };
    if let Some(index) = color.ansi_index() {
        let index = u16::from(index);
        return if index < 8 {
            (base + index).to_string()
        } else {
            (base + 60 + index - 8).to_string()
        };
    }
    let mut code = String::new();
    match color {
        Color::Indexed(index) => {
            let _ = write!(code, "{};5;{index}", base + 8);
        }
        Color::Rgb(red, green, blue) => {
            let _ = write!(code, "{};2;{red};{green};{blue}", base + 8);
        }
        _ => code = (base + 9).to_string(),
    }
    code
}

/// The SGR parameters for an underline color (`58`), or `None` for the default.
fn underline_color_code(color: Color) -> Option<String> {
    match color {
        Color::Reset => None,
        Color::Rgb(red, green, blue) => Some(format!("58;2;{red};{green};{blue}")),
        Color::Indexed(index) => Some(format!("58;5;{index}")),
        named => named.ansi_index().map(|index| format!("58;5;{index}")),
    }
}

/// The SGR parameter for an underline kind. Kinds are subparameters of 4.
fn underline_code(kind: Underline) -> &'static str {
    match kind {
        Underline::Single => "4",
        Underline::Double => "4:2",
        Underline::Curly => "4:3",
        Underline::Dotted => "4:4",
        Underline::Dashed => "4:5",
    }
}

/// The modifiers with a plain SGR code on, in the order they are written.
/// Underline is written separately, with its kind.
const MODIFIER_CODES: [(Modifier, &str); 8] = [
    (Modifier::BOLD, "1"),
    (Modifier::DIM, "2"),
    (Modifier::ITALIC, "3"),
    (Modifier::SLOW_BLINK, "5"),
    (Modifier::RAPID_BLINK, "6"),
    (Modifier::REVERSED, "7"),
    (Modifier::HIDDEN, "8"),
    (Modifier::CROSSED_OUT, "9"),
];

/// Write what changes the terminal's pen from `pen` to `next`, then record
/// `next` as the pen. Links open and close with OSC 8.
pub(crate) fn set_pen(out: &mut Vec<u8>, pen: &mut Look, next: &Look) {
    if pen.link != next.link {
        if pen.link.is_some() {
            out.extend_from_slice(b"\x1b]8;;\x1b\\");
        }
        if let Some(link) = &next.link {
            let open = format!("\x1b]8;;{}\x1b\\", link.target());
            out.extend_from_slice(open.as_bytes());
        }
    }

    // An attribute that must turn off, or a color that goes back to the
    // default, is only undone by a full reset.
    let turns_off = !pen.modifiers.difference(next.modifiers).is_empty()
        || (pen.fg != Color::Reset && next.fg == Color::Reset)
        || (pen.bg != Color::Reset && next.bg == Color::Reset)
        || (pen.underline_color != Color::Reset && next.underline_color == Color::Reset);
    let base = if turns_off {
        Look::default()
    } else {
        pen.clone()
    };

    let mut codes: Vec<String> = Vec::new();
    if turns_off {
        codes.push("0".into());
    }
    for (flag, code) in MODIFIER_CODES {
        if next.modifiers.contains(flag) && !base.modifiers.contains(flag) {
            codes.push(code.into());
        }
    }
    if next.modifiers.contains(Modifier::UNDERLINED)
        && (!base.modifiers.contains(Modifier::UNDERLINED) || base.underline != next.underline)
    {
        codes.push(underline_code(next.underline.unwrap_or_default()).into());
    }
    if next.fg != base.fg {
        codes.push(color_code(next.fg, false));
    }
    if next.bg != base.bg {
        codes.push(color_code(next.bg, true));
    }
    if next.underline_color != base.underline_color {
        codes.extend(underline_color_code(next.underline_color));
    }
    if !codes.is_empty() {
        let sgr = format!("\x1b[{}m", codes.join(";"));
        out.extend_from_slice(sgr.as_bytes());
    }
    *pen = next.clone();
}

/// Write each line and a newline, with its styles. Characters that take no
/// cells, which include controls, are left out.
pub(crate) fn write_lines(out: &mut Vec<u8>, lines: &[Line], depth: ColorDepth) {
    let mut pen = Look::default();
    for line in lines {
        for grapheme in line.styled_graphemes(&Style::new()) {
            if grapheme_width(&grapheme.symbol) == 0 {
                continue;
            }
            set_pen(out, &mut pen, &Look::of(&grapheme.style, depth));
            out.extend_from_slice(grapheme.symbol.as_bytes());
        }
        set_pen(out, &mut pen, &Look::default());
        out.push(b'\n');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(pen: &mut Look, next: &Look) -> String {
        let mut out = Vec::new();
        set_pen(&mut out, pen, next);
        String::from_utf8(out).unwrap()
    }

    fn red_bold() -> Look {
        Look {
            fg: Color::Red,
            modifiers: Modifier::BOLD,
            ..Look::default()
        }
    }

    #[test]
    fn shade_keeps_truecolor_and_steps_down_on_lower_depths() {
        let red = Color::Rgb(255, 0, 0);
        assert_eq!(shade(red, ColorDepth::TrueColor), red);
        assert_eq!(shade(red, ColorDepth::Ansi256), Color::Indexed(196));
        assert_eq!(shade(red, ColorDepth::Ansi16), Color::LightRed);
        assert_eq!(shade(red, ColorDepth::NoColor), Color::Reset);
    }

    #[test]
    fn shade_maps_indexed_colors_to_the_nearest_ansi_slot_on_16_colors() {
        assert_eq!(
            shade(Color::Indexed(196), ColorDepth::Ansi16),
            Color::LightRed
        );
        assert_eq!(shade(Color::Indexed(16), ColorDepth::Ansi16), Color::Black);
        assert_eq!(shade(Color::Indexed(4), ColorDepth::Ansi16), Color::Blue);
        assert_eq!(
            shade(Color::Indexed(200), ColorDepth::Ansi256),
            Color::Indexed(200)
        );
    }

    #[test]
    fn named_colors_are_kept_unless_there_are_no_colors() {
        for depth in [
            ColorDepth::TrueColor,
            ColorDepth::Ansi256,
            ColorDepth::Ansi16,
        ] {
            assert_eq!(shade(Color::DarkGray, depth), Color::DarkGray);
        }
        assert_eq!(shade(Color::DarkGray, ColorDepth::NoColor), Color::Reset);
    }

    #[test]
    fn no_color_keeps_attributes_and_links_but_drops_colors() {
        let style = Style::new()
            .fg(Color::Red)
            .add_modifier(Modifier::BOLD)
            .link("https://example.com");
        let look = Look::of(&style, ColorDepth::NoColor);
        assert_eq!(look.fg, Color::Reset);
        assert!(look.modifiers.contains(Modifier::BOLD));
        assert!(look.link.is_some());
    }

    #[test]
    fn underline_kind_is_set_only_when_underlined() {
        let curly = Style::new().underlined(Underline::Curly);
        assert_eq!(
            Look::of(&curly, ColorDepth::TrueColor).underline,
            Some(Underline::Curly)
        );
        let plain = Style::new().fg(Color::Red);
        assert_eq!(Look::of(&plain, ColorDepth::TrueColor).underline, None);
    }

    #[test]
    fn attributes_and_colors_are_written_as_sgr_parameters() {
        let mut pen = Look::default();
        let next = Look {
            underline: Some(Underline::Curly),
            modifiers: Modifier::BOLD | Modifier::UNDERLINED,
            ..red_bold()
        };
        assert_eq!(written(&mut pen, &next), "\x1b[1;4:3;31m");
        assert_eq!(written(&mut pen, &Look::default()), "\x1b[0m");
        assert_eq!(written(&mut pen, &Look::default()), "");
    }

    #[test]
    fn every_underline_kind_has_its_own_subparameter() {
        for (kind, code) in [
            (Underline::Single, "4"),
            (Underline::Double, "4:2"),
            (Underline::Curly, "4:3"),
            (Underline::Dotted, "4:4"),
            (Underline::Dashed, "4:5"),
        ] {
            let mut pen = Look::default();
            let next = Look {
                underline: Some(kind),
                modifiers: Modifier::UNDERLINED,
                ..Look::default()
            };
            assert_eq!(written(&mut pen, &next), format!("\x1b[{code}m"));
        }
    }

    #[test]
    fn every_other_modifier_has_its_sgr_code() {
        let all = Modifier::BOLD
            | Modifier::DIM
            | Modifier::ITALIC
            | Modifier::SLOW_BLINK
            | Modifier::RAPID_BLINK
            | Modifier::REVERSED
            | Modifier::HIDDEN
            | Modifier::CROSSED_OUT;
        let mut pen = Look::default();
        let next = Look {
            modifiers: all,
            ..Look::default()
        };
        assert_eq!(written(&mut pen, &next), "\x1b[1;2;3;5;6;7;8;9m");
    }

    #[test]
    fn a_pen_change_that_only_adds_writes_only_the_addition() {
        let mut pen = red_bold();
        let next = Look {
            bg: Color::Blue,
            ..red_bold()
        };
        assert_eq!(written(&mut pen, &next), "\x1b[44m");
    }

    #[test]
    fn turning_an_attribute_off_resets_then_sets_what_remains() {
        let mut pen = red_bold();
        let next = Look {
            modifiers: Modifier::BOLD,
            ..Look::default()
        };
        assert_eq!(written(&mut pen, &next), "\x1b[0;1m");
    }

    #[test]
    fn underline_colors_use_the_58_forms() {
        let mut pen = Look::default();
        let rgb = Look {
            underline_color: Color::Rgb(1, 2, 3),
            ..Look::default()
        };
        assert_eq!(written(&mut pen, &rgb), "\x1b[58;2;1;2;3m");
        let indexed = Look {
            underline_color: Color::Indexed(200),
            ..Look::default()
        };
        assert_eq!(written(&mut pen, &indexed), "\x1b[58;5;200m");
    }

    #[test]
    fn a_link_opens_once_and_closes_when_it_ends() {
        let mut pen = Look::default();
        let linked = Look {
            link: Some(Link::new("https://example.com/docs")),
            ..Look::default()
        };
        assert_eq!(
            written(&mut pen, &linked),
            "\x1b]8;;https://example.com/docs\x1b\\"
        );
        assert_eq!(written(&mut pen, &linked), "");
        assert_eq!(written(&mut pen, &Look::default()), "\x1b]8;;\x1b\\");
    }

    #[test]
    fn a_link_switching_to_another_closes_the_first_and_opens_the_second() {
        let mut pen = Look {
            link: Some(Link::new("https://a.example")),
            ..Look::default()
        };
        let next = Look {
            link: Some(Link::new("https://b.example")),
            ..Look::default()
        };
        assert_eq!(
            written(&mut pen, &next),
            "\x1b]8;;\x1b\\\x1b]8;;https://b.example\x1b\\"
        );
    }
}
