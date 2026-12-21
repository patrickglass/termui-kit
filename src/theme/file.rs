//! Reading theme files. TOML text becomes a [`ThemeFile`], and every problem
//! is reported against the file's label and the place in the file.

use std::collections::BTreeMap;

use serde::Deserialize;
use toml::{Table, Value};

use super::error::ThemeError;
use super::spec::{
    ColorRef, Glyph, RoleSpec, ThemeFile, ThemeSpec, Underlining, ansi_color, core_glyph_problem,
    parse_slot, valid_name,
};
use super::{Gradient, Paint, Rgb};
use crate::layout::BorderSet;
use crate::text::{Color, Underline};

/// The top level of a theme file, as TOML sees it. Unknown top-level keys
/// are errors; the tables are read by hand so that errors name their place.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    name: String,
    extends: Option<String>,
    brand: Option<String>,
    #[serde(default)]
    palette: Table,
    #[serde(default)]
    roles: Table,
    #[serde(default)]
    gradients: Table,
    #[serde(default)]
    glyphs: Table,
}

const ROLE_KEYS: [&str; 9] = [
    "fg",
    "bg",
    "underline-color",
    "bold",
    "dim",
    "italic",
    "underline",
    "reversed",
    "crossed-out",
];
const PAINT_KEYS: [&str; 3] = ["dark", "light", "ansi"];
const BORDER_KEYS: [&str; 6] = [
    "top-left",
    "top-right",
    "bottom-left",
    "bottom-right",
    "horizontal",
    "vertical",
];
const NAME_MESSAGE: &str = "use lowercase letters, digits, and hyphens";

impl ThemeFile {
    /// Read a theme from TOML text. `label` names the source, such as a file
    /// name, in every error. The result is checked as far as one file can
    /// be: names, value types, and the kinds of core glyphs. Palette
    /// references and `extends` are checked when the theme is resolved.
    pub fn from_toml(source: &str, label: &str) -> Result<Self, ThemeError> {
        let raw: RawFile = toml::from_str(source).map_err(|error| ThemeError::Format {
            theme: label.to_owned(),
            message: error.to_string(),
        })?;
        let at = |place: &str, message: String| invalid(label, place, message);
        if !valid_name(&raw.name) {
            return Err(at(
                "name",
                format!("`{}` is not a valid name; {NAME_MESSAGE}", raw.name),
            ));
        }
        if let Some(parent) = &raw.extends
            && !valid_name(parent)
        {
            return Err(at("extends", format!("`{parent}` is not a valid name")));
        }

        // The brand first, so the file's own entries can replace what it sets.
        let mut spec = ThemeSpec {
            name: raw.name,
            ..ThemeSpec::default()
        };
        if let Some(brand) = &raw.brand {
            let Some(color) = Rgb::parse_hex(brand) else {
                return Err(at("brand", format!("`{brand}` is not a #rrggbb color")));
            };
            spec = spec.with_brand(color);
        }

        let mut palette = BTreeMap::new();
        for (name, value) in &raw.palette {
            let place = format!("palette.{name}");
            check_name(label, &place, name)?;
            if ansi_color(name).is_some() {
                return Err(at(
                    &place,
                    format!("`{name}` is an ANSI color name, so it cannot name a palette color"),
                ));
            }
            palette.insert(name.clone(), paint_value(label, &place, value)?);
        }

        let mut roles = BTreeMap::new();
        for (name, value) in &raw.roles {
            let place = format!("roles.{name}");
            check_name(label, &place, name)?;
            roles.insert(name.clone(), role_value(label, &place, value)?);
        }

        let mut gradients = BTreeMap::new();
        for (name, value) in &raw.gradients {
            let place = format!("gradients.{name}");
            check_name(label, &place, name)?;
            gradients.insert(name.clone(), gradient_value(label, &place, value)?);
        }

        let mut glyphs = BTreeMap::new();
        for (name, value) in &raw.glyphs {
            let place = format!("glyphs.{name}");
            check_name(label, &place, name)?;
            let glyph = glyph_value(label, &place, name, value)?;
            if let Some(problem) = core_glyph_problem(name, &glyph) {
                return Err(at(&place, problem));
            }
            glyphs.insert(name.clone(), glyph);
        }

        spec.palette.extend(palette);
        spec.roles.extend(roles);
        spec.gradients.extend(gradients);
        spec.glyphs.extend(glyphs);
        Ok(Self {
            extends: raw.extends,
            spec,
        })
    }
}

fn invalid(label: &str, place: &str, message: impl Into<String>) -> ThemeError {
    ThemeError::Invalid {
        theme: label.to_owned(),
        place: place.to_owned(),
        message: message.into(),
    }
}

fn check_name(label: &str, place: &str, name: &str) -> Result<(), ThemeError> {
    if valid_name(name) {
        Ok(())
    } else {
        Err(invalid(
            label,
            place,
            format!("`{name}` is not a valid name; {NAME_MESSAGE}"),
        ))
    }
}

/// A table of a theme file, or an error naming the place that should hold one.
fn as_table<'a>(value: &'a Value, label: &str, place: &str) -> Result<&'a Table, ThemeError> {
    value
        .as_table()
        .ok_or_else(|| invalid(label, place, "must be a table"))
}

/// Reject any key of `table` that is not in `allowed`, naming the key.
fn reject_unknown(
    table: &Table,
    label: &str,
    place: &str,
    allowed: &[&str],
) -> Result<(), ThemeError> {
    match table.keys().find(|key| !allowed.contains(&key.as_str())) {
        None => Ok(()),
        Some(key) => Err(invalid(
            label,
            place,
            format!(
                "unknown key `{key}`; expected one of {}",
                allowed.join(", ")
            ),
        )),
    }
}

/// A palette entry: a color written in place, not a palette name.
fn paint_value(label: &str, place: &str, value: &Value) -> Result<Paint, ThemeError> {
    match value {
        Value::String(text) => match ColorRef::parse(text) {
            Ok(ColorRef::Paint(paint)) => Ok(paint),
            Ok(ColorRef::Palette(_)) => Err(invalid(
                label,
                place,
                format!(
                    "`{text}` is not a color; a palette entry is #rrggbb, an ANSI color name, indexed:N, or a table"
                ),
            )),
            Err(message) => Err(invalid(label, place, message)),
        },
        Value::Table(table) => paint_table(table, label, place),
        _ => Err(invalid(label, place, "must be a color string or a table")),
    }
}

/// An inline `{ dark, light, ansi }` color.
fn paint_table(table: &Table, label: &str, place: &str) -> Result<Paint, ThemeError> {
    reject_unknown(table, label, place, &PAINT_KEYS)?;
    if table.is_empty() {
        return Err(invalid(label, place, "needs dark, light, or ansi"));
    }
    Ok(Paint {
        dark: hex_field(table, "dark", label, place)?,
        light: hex_field(table, "light", label, place)?,
        ansi: slot_field(table, "ansi", label, place)?.unwrap_or(Color::Reset),
    })
}

fn hex_field(
    table: &Table,
    key: &str,
    label: &str,
    place: &str,
) -> Result<Option<Rgb>, ThemeError> {
    match table.get(key) {
        None => Ok(None),
        Some(value) => hex(value).map(Some).ok_or_else(|| {
            invalid(
                label,
                &format!("{place}.{key}"),
                "must be a #rrggbb color string",
            )
        }),
    }
}

fn slot_field(
    table: &Table,
    key: &str,
    label: &str,
    place: &str,
) -> Result<Option<Color>, ThemeError> {
    match table.get(key) {
        None => Ok(None),
        Some(Value::String(text)) => parse_slot(text)
            .map(Some)
            .map_err(|message| invalid(label, &format!("{place}.{key}"), message)),
        Some(_) => Err(invalid(
            label,
            &format!("{place}.{key}"),
            "must be an ANSI color name or indexed:N",
        )),
    }
}

fn hex(value: &Value) -> Option<Rgb> {
    let text = value.as_str()?;
    text.starts_with('#')
        .then(|| Rgb::parse_hex(text))
        .flatten()
}

/// A role: its colors and attributes.
fn role_value(label: &str, place: &str, value: &Value) -> Result<RoleSpec, ThemeError> {
    let table = as_table(value, label, place)?;
    reject_unknown(table, label, place, &ROLE_KEYS)?;
    Ok(RoleSpec {
        fg: color_field(table, "fg", label, place)?,
        bg: color_field(table, "bg", label, place)?,
        underline_color: color_field(table, "underline-color", label, place)?,
        bold: flag(table, "bold", label, place)?,
        dim: flag(table, "dim", label, place)?,
        italic: flag(table, "italic", label, place)?,
        underline: underline_field(table, label, place)?,
        reversed: flag(table, "reversed", label, place)?,
        crossed_out: flag(table, "crossed-out", label, place)?,
    })
}

fn color_field(
    table: &Table,
    key: &str,
    label: &str,
    place: &str,
) -> Result<Option<ColorRef>, ThemeError> {
    let place = format!("{place}.{key}");
    match table.get(key) {
        None => Ok(None),
        Some(Value::String(text)) => ColorRef::parse(text)
            .map(Some)
            .map_err(|message| invalid(label, &place, message)),
        Some(Value::Table(inline)) => {
            paint_table(inline, label, &place).map(|paint| Some(ColorRef::Paint(paint)))
        }
        Some(_) => Err(invalid(
            label,
            &place,
            "must be a color name, #rrggbb, indexed:N, or a table",
        )),
    }
}

fn flag(table: &Table, key: &str, label: &str, place: &str) -> Result<bool, ThemeError> {
    match table.get(key) {
        None => Ok(false),
        Some(Value::Boolean(on)) => Ok(*on),
        Some(_) => Err(invalid(
            label,
            &format!("{place}.{key}"),
            "must be true or false",
        )),
    }
}

fn underline_field(table: &Table, label: &str, place: &str) -> Result<Underlining, ThemeError> {
    let place = format!("{place}.underline");
    match table.get("underline") {
        None | Some(Value::Boolean(false)) => Ok(Underlining::Off),
        Some(Value::Boolean(true)) => Ok(Underlining::Plain),
        Some(Value::String(kind)) => match kind.as_str() {
            "single" => Ok(Underlining::Styled(Underline::Single)),
            "double" => Ok(Underlining::Styled(Underline::Double)),
            "curly" => Ok(Underlining::Styled(Underline::Curly)),
            "dotted" => Ok(Underlining::Styled(Underline::Dotted)),
            "dashed" => Ok(Underlining::Styled(Underline::Dashed)),
            _ => Err(invalid(
                label,
                &place,
                format!(
                    "`{kind}` is not an underline kind; use single, double, curly, dotted, or dashed"
                ),
            )),
        },
        Some(_) => Err(invalid(
            label,
            &place,
            "must be true, false, or an underline kind",
        )),
    }
}

/// A gradient: dark and light stops, and one 16-color slot.
fn gradient_value(label: &str, place: &str, value: &Value) -> Result<Gradient, ThemeError> {
    let table = as_table(value, label, place)?;
    reject_unknown(table, label, place, &PAINT_KEYS)?;
    Ok(Gradient {
        dark: stops_field(table, "dark", label, place)?,
        light: stops_field(table, "light", label, place)?,
        ansi: slot_field(table, "ansi", label, place)?.unwrap_or(Color::Reset),
    })
}

fn stops_field(table: &Table, key: &str, label: &str, place: &str) -> Result<Vec<Rgb>, ThemeError> {
    let place = format!("{place}.{key}");
    match table.get(key) {
        None => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                hex(item).ok_or_else(|| {
                    invalid(label, &place, "each stop must be a #rrggbb color string")
                })
            })
            .collect(),
        Some(_) => Err(invalid(
            label,
            &place,
            "must be a list of #rrggbb color strings",
        )),
    }
}

/// A glyph. The kind comes from the value, except that the `border` glyph
/// takes a preset name as well as a table.
fn glyph_value(label: &str, place: &str, name: &str, value: &Value) -> Result<Glyph, ThemeError> {
    match value {
        Value::String(text) if name == "border" => border_preset(text)
            .map(Glyph::Border)
            .ok_or_else(|| {
                invalid(
                    label,
                    place,
                    format!(
                        "`{text}` is not a border preset; use rounded, square, heavy, double, ascii, or a table of six characters"
                    ),
                )
            }),
        Value::String(text) if text.is_empty() => Err(invalid(label, place, "must not be empty")),
        Value::String(text) => Ok(Glyph::Text(text.clone())),
        Value::Array(items) => {
            let frames = items
                .iter()
                .map(|item| match item {
                    Value::String(frame) if !frame.is_empty() => Ok(frame.clone()),
                    _ => Err(invalid(label, place, "each frame must be a non-empty string")),
                })
                .collect::<Result<Vec<_>, _>>()?;
            if frames.is_empty() {
                return Err(invalid(label, place, "needs at least one frame"));
            }
            Ok(Glyph::Frames(frames))
        }
        Value::Integer(number) => u64::try_from(*number)
            .map(Glyph::Number)
            .map_err(|_| invalid(label, place, "must not be negative")),
        Value::Table(table) => border_table(table, label, place).map(Glyph::Border),
        _ => Err(invalid(
            label,
            place,
            "must be a string, a list of strings, a whole number, or a table",
        )),
    }
}

fn border_preset(name: &str) -> Option<BorderSet> {
    match name {
        "rounded" => Some(BorderSet::rounded()),
        "square" => Some(BorderSet::square()),
        "heavy" => Some(BorderSet::heavy()),
        "double" => Some(BorderSet::double()),
        "ascii" => Some(BorderSet::ascii()),
        _ => None,
    }
}

fn border_table(table: &Table, label: &str, place: &str) -> Result<BorderSet, ThemeError> {
    reject_unknown(table, label, place, &BORDER_KEYS)?;
    let piece = |key: &str| match table.get(key) {
        Some(Value::String(text)) if !text.is_empty() => Ok(text.clone()),
        _ => Err(invalid(
            label,
            place,
            format!(
                "`{key}` must be a non-empty string; a border needs all six of {}",
                BORDER_KEYS.join(", ")
            ),
        )),
    };
    Ok(BorderSet {
        top_left: piece("top-left")?,
        top_right: piece("top-right")?,
        bottom_left: piece("bottom-left")?,
        bottom_right: piece("bottom-right")?,
        horizontal: piece("horizontal")?,
        vertical: piece("vertical")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Colors;

    /// Read `source` and return the error text, failing the test if it reads.
    fn rejected(source: &str) -> String {
        match ThemeFile::from_toml(source, "bad.toml") {
            Ok(file) => panic!("expected an error, got {file:?}"),
            Err(error) => error.to_string(),
        }
    }

    const EXAMPLE: &str = r##"
        name = "steel"
        extends = "default"

        [palette]
        graphite = { dark = "#84848f", light = "#71717a", ansi = "bright-black" }
        ember = "#ff6b35"

        [roles]
        accent = { bold = true }
        muted = { fg = "graphite" }
        link = { fg = "cyan", underline = "single", italic = true }
        glow = { fg = { dark = "#ffffff", light = "#000000", ansi = "white" }, bg = "indexed:236" }
        loud = { fg = "ember", underline-color = "#ff0000", crossed-out = true, reversed = true, dim = true }
        plain-line = { underline = true }

        [gradients]
        hero = { dark = ["#ffffff", "#b4b4bc", "#5c5c66"], light = ["#18181b", "#52525b", "#a1a1aa"], ansi = "white" }

        [glyphs]
        border = "rounded"
        spinner = ["✻", "✶", "✷", "✸"]
        spinner-interval-ms = 250
        pointer = "❯"
        tool-result = "⎿"
        frame = { top-left = "+", top-right = "+", bottom-left = "+", bottom-right = "+", horizontal = "-", vertical = "|" }
        count = 3
    "##;

    #[test]
    fn the_example_format_reads_into_typed_values() {
        let file = ThemeFile::from_toml(EXAMPLE, "steel.toml").unwrap();
        assert_eq!(file.extends.as_deref(), Some("default"));
        let spec = &file.spec;
        assert_eq!(spec.name, "steel");
        assert_eq!(
            spec.palette["graphite"],
            Paint {
                dark: Some(Rgb(132, 132, 143)),
                light: Some(Rgb(113, 113, 122)),
                ansi: Color::DarkGray,
            }
        );
        assert_eq!(
            spec.palette["ember"],
            Paint {
                dark: Some(Rgb(255, 107, 53)),
                light: Some(Rgb(255, 107, 53)),
                ansi: Color::Reset,
            }
        );
        assert_eq!(
            spec.roles["accent"],
            RoleSpec {
                bold: true,
                ..RoleSpec::default()
            }
        );
        assert_eq!(
            spec.roles["muted"],
            RoleSpec::fg(ColorRef::Palette("graphite".into()))
        );
        assert_eq!(
            spec.roles["link"].fg,
            Some(ColorRef::Paint(Paint::ansi(Color::Cyan)))
        );
        assert_eq!(
            spec.roles["link"].underline,
            Underlining::Styled(Underline::Single)
        );
        assert!(spec.roles["link"].italic);
        assert_eq!(spec.roles["plain-line"].underline, Underlining::Plain);
        assert_eq!(
            spec.roles["loud"].underline_color,
            Some(ColorRef::Paint(Paint {
                dark: Some(Rgb(255, 0, 0)),
                light: Some(Rgb(255, 0, 0)),
                ansi: Color::Reset,
            }))
        );
        assert!(
            spec.roles["loud"].crossed_out && spec.roles["loud"].reversed && spec.roles["loud"].dim
        );
        assert_eq!(
            spec.roles["glow"].bg,
            Some(ColorRef::Paint(Paint::ansi(Color::Indexed(236))))
        );
        assert_eq!(
            spec.gradients["hero"],
            Gradient {
                dark: vec![Rgb(255, 255, 255), Rgb(180, 180, 188), Rgb(92, 92, 102)],
                light: vec![Rgb(24, 24, 27), Rgb(82, 82, 91), Rgb(161, 161, 170)],
                ansi: Color::White,
            }
        );
        assert_eq!(spec.glyphs["border"], Glyph::Border(BorderSet::rounded()));
        assert_eq!(spec.glyphs["spinner-interval-ms"], Glyph::Number(250));
        assert_eq!(spec.glyphs["tool-result"], Glyph::Text("⎿".into()));
        assert_eq!(spec.glyphs["count"], Glyph::Number(3));
        assert!(matches!(spec.glyphs["frame"], Glyph::Border(ref b) if b.horizontal == "-"));
    }

    #[test]
    fn the_format_example_in_the_module_docs_parses_and_resolves() {
        // The same text as the example in `theme/mod.rs`.
        let source = r##"
            name = "steel"
            extends = "default"

            [palette]
            graphite = { dark = "#84848f", light = "#71717a", ansi = "bright-black" }

            [roles]
            accent = { bold = true }
            muted = { fg = "graphite" }
            link = { fg = "cyan", underline = "single" }

            [gradients]
            hero = { dark = ["#ffffff", "#b4b4bc", "#5c5c66"], light = ["#18181b", "#52525b", "#a1a1aa"], ansi = "white" }

            [glyphs]
            border = "rounded"
            spinner = ["✻", "✶", "✷", "✸"]
            spinner-interval-ms = 250
            pointer = "❯"
        "##;
        let mut set = crate::theme::ThemeSet::builtin();
        set.add_str(source, "steel.toml").unwrap();
        let spec = set.spec("steel").unwrap();
        let colors = Colors {
            depth: crate::theme::ColorDepth::TrueColor,
            background: crate::theme::Background::Light,
        };
        assert_eq!(
            spec.style("muted", colors).unwrap(),
            crate::text::Style::new().fg(crate::text::Color::Rgb(113, 113, 122))
        );
        assert!(
            spec.style("link", colors)
                .unwrap()
                .has_modifier(crate::text::Modifier::UNDERLINED)
        );
        assert!(spec.gradient("hero", colors).is_ok());
        assert_eq!(spec.theme(colors).unwrap().glyphs.pointer, "❯");
    }

    #[test]
    fn an_unknown_top_level_key_names_the_key_and_the_file() {
        let message = rejected("name = \"x\"\ncolour = \"red\"\n");
        assert!(message.contains("bad.toml"), "{message}");
        assert!(message.contains("colour"), "{message}");
    }

    #[test]
    fn a_missing_name_is_a_format_error() {
        let message = rejected("extends = \"default\"\n");
        assert!(
            message.contains("bad.toml") && message.contains("name"),
            "{message}"
        );
    }

    #[test]
    fn an_unknown_role_key_names_the_key_and_the_role() {
        let message = rejected("name = \"x\"\n[roles]\naccent = { boldd = true }\n");
        assert!(message.contains("roles.accent"), "{message}");
        assert!(message.contains("boldd"), "{message}");
        assert!(message.contains("bad.toml"), "{message}");
    }

    #[test]
    fn a_bad_hex_color_in_the_palette_names_the_entry() {
        let message = rejected("name = \"x\"\n[palette]\ngraphite = \"#fff\"\n");
        assert!(message.contains("palette.graphite"), "{message}");
        assert!(message.contains("#fff"), "{message}");
    }

    #[test]
    fn a_bad_hex_stop_in_an_inline_color_names_the_field() {
        let message = rejected("name = \"x\"\n[palette]\ng = { dark = \"#zz0000\" }\n");
        assert!(message.contains("palette.g.dark"), "{message}");
    }

    #[test]
    fn a_palette_entry_cannot_be_an_ansi_name_or_an_empty_table() {
        let message = rejected("name = \"x\"\n[palette]\nred = \"#ff0000\"\n");
        assert!(
            message.contains("palette.red") && message.contains("ANSI"),
            "{message}"
        );
        let message = rejected("name = \"x\"\n[palette]\nempty = {}\n");
        assert!(message.contains("palette.empty"), "{message}");
    }

    #[test]
    fn a_capitalized_color_name_is_rejected_at_once() {
        let message = rejected("name = \"x\"\n[roles]\nmuted = { fg = \"Red\" }\n");
        assert!(
            message.contains("roles.muted.fg") && message.contains("Red"),
            "{message}"
        );
    }

    #[test]
    fn an_undefined_looking_palette_name_is_left_for_the_theme_check() {
        let file = ThemeFile::from_toml(
            "name = \"x\"\n[roles]\nmuted = { fg = \"purple\" }\n",
            "x.toml",
        );
        assert!(
            file.is_ok(),
            "the palette is checked with the theme's parents"
        );
    }

    #[test]
    fn underline_accepts_true_false_and_the_five_kinds_only() {
        let underline = |value: &str| {
            let file = ThemeFile::from_toml(
                &format!("name = \"x\"\n[roles]\nr = {{ underline = {value} }}\n"),
                "x.toml",
            )
            .unwrap();
            file.spec.roles["r"].underline
        };
        assert_eq!(underline("true"), Underlining::Plain);
        assert_eq!(underline("false"), Underlining::Off);
        assert_eq!(
            underline("\"dashed\""),
            Underlining::Styled(Underline::Dashed)
        );
        let message = rejected("name = \"x\"\n[roles]\nr = { underline = \"wavy\" }\n");
        assert!(
            message.contains("roles.r.underline") && message.contains("wavy"),
            "{message}"
        );
        let message = rejected("name = \"x\"\n[roles]\nr = { bold = \"yes\" }\n");
        assert!(message.contains("roles.r.bold"), "{message}");
    }

    #[test]
    fn spinner_and_interval_must_have_their_kinds() {
        let message = rejected("name = \"x\"\n[glyphs]\nspinner = \"-\"\n");
        assert!(
            message.contains("glyphs.spinner") && message.contains("list"),
            "{message}"
        );
        let message = rejected("name = \"x\"\n[glyphs]\nspinner = []\n");
        assert!(message.contains("glyphs.spinner"), "{message}");
        let message = rejected("name = \"x\"\n[glyphs]\nspinner-interval-ms = 0\n");
        assert!(message.contains("glyphs.spinner-interval-ms"), "{message}");
        let message = rejected("name = \"x\"\n[glyphs]\npointer = [\"a\"]\n");
        assert!(
            message.contains("glyphs.pointer") && message.contains("string"),
            "{message}"
        );
    }

    #[test]
    fn border_takes_a_preset_or_six_characters() {
        let message = rejected("name = \"x\"\n[glyphs]\nborder = \"round\"\n");
        assert!(
            message.contains("glyphs.border") && message.contains("round"),
            "{message}"
        );
        let message = rejected("name = \"x\"\n[glyphs]\nborder = { top-left = \"+\" }\n");
        assert!(
            message.contains("glyphs.border") && message.contains("top-right"),
            "{message}"
        );
        let message = rejected(
            "name = \"x\"\n[glyphs]\nborder = { top-left = \"+\", top-right = \"+\", bottom-left = \"+\", bottom-right = \"+\", horizontal = \"-\", vertical = \"|\", corner = \"*\" }\n",
        );
        assert!(message.contains("corner"), "{message}");
        let file =
            ThemeFile::from_toml("name = \"x\"\n[glyphs]\nborder = \"ascii\"\n", "x.toml").unwrap();
        assert_eq!(
            file.spec.glyphs["border"],
            Glyph::Border(BorderSet::ascii())
        );
    }

    #[test]
    fn gradients_reject_unknown_keys_and_bad_stops() {
        let message =
            rejected("name = \"x\"\n[gradients]\nhero = { dark = [\"#ffffff\"], lite = [] }\n");
        assert!(
            message.contains("lite") && message.contains("gradients.hero"),
            "{message}"
        );
        let message = rejected("name = \"x\"\n[gradients]\nhero = { dark = [\"white\"] }\n");
        assert!(message.contains("gradients.hero.dark"), "{message}");
    }

    #[test]
    fn a_name_must_be_lowercase_words() {
        let message = rejected("name = \"Steel\"\n");
        assert!(
            message.contains("name") && message.contains("Steel"),
            "{message}"
        );
        let message = rejected("name = \"x\"\n[roles]\nBold_Role = { bold = true }\n");
        assert!(message.contains("roles.Bold_Role"), "{message}");
        let message = rejected("name = \"x\"\nextends = \"Default\"\n");
        assert!(message.contains("extends"), "{message}");
    }
}
