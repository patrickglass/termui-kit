//! A terminal as an SVG: one picture, or a film of several. The examples use
//! it to draw the figures in `docs/images`.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::time::Duration;

use termui::layout::Block;
use termui::text::{Color, Line, Modifier, Style, grapheme_width};
use termui::theme::Background;

/// The size of one cell, and the space around the text, in pixels.
const CELL: (f32, f32) = (8.4, 17.0);
const MARGIN: f32 = 16.0;

/// The paper and the ink of a terminal.
fn page(background: Background) -> (&'static str, &'static str) {
    match background {
        Background::Dark => ("#0e0e10", "#e8e8ed"),
        Background::Light => ("#fbfbfd", "#1d1d1f"),
    }
}

fn open(width: u16, height: u16, paper: &str) -> String {
    let width = f32::from(width) * CELL.0 + 2.0 * MARGIN;
    let height = f32::from(height) * CELL.1 + 2.0 * MARGIN;
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width:.1}\" height=\"{height:.1}\" \
         viewBox=\"0 0 {width:.1} {height:.1}\" \
         font-family=\"ui-monospace,SFMono-Regular,Menlo,Consolas,monospace\" font-size=\"14\">\n\
         <rect width=\"100%\" height=\"100%\" rx=\"8\" fill=\"{paper}\"/>\n"
    )
}

/// Where row `row` starts.
fn top(row: usize) -> f32 {
    MARGIN + row as f32 * CELL.1
}

/// The block as one picture.
pub(crate) fn still(block: &Block, background: Background) -> String {
    let mut out = open(block.width(), block.height(), page(background).0);
    for (index, line) in block.lines().iter().enumerate() {
        let drawn = row(line, background);
        if !drawn.is_empty() {
            let y = top(index);
            let _ = writeln!(out, "<g transform=\"translate(0 {y:.0})\">\n{drawn}</g>");
        }
    }
    out.push_str("</svg>\n");
    out
}

/// Each block for its time, over and over. Someone who asked for less motion
/// sees only `still_at`. A row that comes back is drawn once and reused.
#[allow(dead_code, reason = "only the showcase makes a film")]
pub(crate) fn film(
    frames: &[(Block, Duration)],
    still_at: usize,
    background: Background,
) -> String {
    let width = frames.iter().map(|(block, _)| block.width()).max();
    let height = frames.iter().map(|(block, _)| block.height()).max();
    let mut out = open(width.unwrap_or(0), height.unwrap_or(0), page(background).0);
    let total: f32 = frames.iter().map(|(_, time)| time.as_secs_f32()).sum();
    let mut style = format!(".f{{visibility:hidden;animation:{total:.2}s step-end infinite}}\n");
    let mut rows: HashMap<String, usize> = HashMap::new();
    let (mut drawn_rows, mut drawn_frames) = (String::new(), String::new());
    let mut at = 0.0;
    for (number, (block, time)) in frames.iter().enumerate() {
        let start = at / total * 100.0;
        at += time.as_secs_f32();
        let end = at / total * 100.0;
        // `step-end` holds each value until the next keyframe.
        let before = if number == 0 {
            ""
        } else {
            "0%{visibility:hidden}"
        };
        let _ = writeln!(
            style,
            "@keyframes k{number}{{{before}{start:.3}%{{visibility:visible}}\
             {end:.3}%,100%{{visibility:hidden}}}}\n.k{number}{{animation-name:k{number}}}"
        );
        let _ = writeln!(drawn_frames, "<g class=\"f k{number}\">");
        for (index, line) in block.lines().iter().enumerate() {
            let drawn = row(line, background);
            if drawn.is_empty() {
                continue;
            }
            let next = rows.len();
            let id = *rows.entry(drawn).or_insert_with_key(|drawn| {
                let _ = writeln!(drawn_rows, "<g id=\"r{next}\">\n{drawn}</g>");
                next
            });
            let y = top(index);
            let _ = writeln!(drawn_frames, "<use href=\"#r{id}\" y=\"{y:.0}\"/>");
        }
        drawn_frames.push_str("</g>\n");
    }
    let _ = writeln!(
        style,
        "@media (prefers-reduced-motion:reduce){{.f{{animation:none}}\
         .k{still_at}{{visibility:visible}}}}"
    );
    let _ = write!(
        out,
        "<style>\n{style}</style>\n<defs>\n{drawn_rows}</defs>\n{drawn_frames}</svg>\n"
    );
    out
}

/// One row at the top of the picture. Each run of one style is placed at its
/// column, apart from any glyphs a viewer's font may draw at another width, so
/// rows stay aligned.
fn row(line: &Line, background: Background) -> String {
    let (paper, ink) = page(background);
    let mut out = String::new();
    let mut column = 0;
    let mut runs: Vec<(usize, usize, Style, String)> = Vec::new();
    for grapheme in line.styled_graphemes(&Style::new()) {
        let cells = grapheme_width(&grapheme.symbol);
        match runs.last_mut() {
            Some((_, run, style, text))
                if *style == grapheme.style && text.is_ascii() == grapheme.symbol.is_ascii() =>
            {
                *run += cells;
                text.push_str(&grapheme.symbol);
            }
            _ => {
                let text = grapheme.symbol.to_string();
                runs.push((column, cells, grapheme.style.clone(), text));
            }
        }
        column += cells;
    }
    for (start, cells, style, text) in runs {
        let left = MARGIN + start as f32 * CELL.0;
        let length = cells as f32 * CELL.0;
        let mut fg = style.fg.and_then(css).unwrap_or_else(|| ink.to_owned());
        let mut bg = style.bg.and_then(css);
        if style.has_modifier(Modifier::REVERSED) {
            let behind = bg.unwrap_or_else(|| paper.to_owned());
            bg = Some(std::mem::replace(&mut fg, behind));
        }
        if let Some(bg) = bg {
            let _ = writeln!(
                out,
                "<rect x=\"{left:.1}\" width=\"{length:.1}\" height=\"{:.1}\" fill=\"{bg}\" \
                 shape-rendering=\"crispEdges\"/>",
                CELL.1
            );
        }
        if text.trim().is_empty() {
            continue;
        }
        let mut attributes = String::new();
        for (modifier, attribute) in [
            (Modifier::BOLD, " font-weight=\"700\""),
            (Modifier::ITALIC, " font-style=\"italic\""),
            (Modifier::UNDERLINED, " text-decoration=\"underline\""),
            (Modifier::DIM, " opacity=\"0.6\""),
        ] {
            if style.has_modifier(modifier) {
                attributes.push_str(attribute);
            }
        }
        let _ = writeln!(
            out,
            "<text x=\"{left:.1}\" y=\"13\" textLength=\"{length:.1}\" lengthAdjust=\"spacingAndGlyphs\" \
             xml:space=\"preserve\" fill=\"{fg}\"{attributes}>{}</text>",
            text.replace('&', "&amp;").replace('<', "&lt;")
        );
    }
    out
}

/// A color the theme resolved to, for the web. Figures use a theme with its
/// own 24-bit colors, so the 16 slots only stand in here.
fn css(color: Color) -> Option<String> {
    let name = match color {
        Color::Rgb(red, green, blue) => return Some(format!("#{red:02x}{green:02x}{blue:02x}")),
        Color::Reset | Color::Indexed(_) => return None,
        Color::Black => "#1d1d1f",
        Color::Red | Color::LightRed => "#f2555a",
        Color::Green | Color::LightGreen => "#4cc38a",
        Color::Yellow | Color::LightYellow => "#f2c14e",
        Color::Blue | Color::LightBlue => "#6c9eff",
        Color::Magenta | Color::LightMagenta => "#c45cff",
        Color::Cyan | Color::LightCyan => "#3dc1c1",
        Color::DarkGray => "#8b8b93",
        Color::Gray | Color::White => "#e8e8ed",
    };
    Some(name.to_owned())
}
