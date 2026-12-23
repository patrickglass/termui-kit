//! Every widget in sample states, printed in this terminal's colors, or drawn
//! as the figures in `docs/images`.
//!
//! ```sh
//! cargo run --example gallery --features samples             # graphite
//! cargo run --example gallery --features samples -- default  # another theme
//! cargo run --example gallery --features samples -- --figures docs/images
//! ```

use std::error::Error;
use std::path::Path;

use termui::layout::Block;
use termui::term::{detect_colors, size};
use termui::testing::to_ansi;
use termui::theme::{Background, ColorDepth, Colors, Theme, ThemeSet};
use termui::widgets::samples;

#[path = "support/svg.rs"]
mod svg;

/// Each figure and the samples it shows, by the start of their names.
const FIGURES: [(&str, &[&str]); 5] = [
    ("screen", &["band", "list: groups", "keys: help line"]),
    ("tables", &["table: sorted", "table: scrolled"]),
    ("feedback", &["steps", "meter", "report"]),
    ("questions", &["choice", "form", "grid", "tabs"]),
    (
        "content",
        &["markdown", "card: titled", "controls", "field", "number"],
    ),
];
const COLUMNS: u16 = 72;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [flag, dir] = args.as_slice()
        && flag == "--figures"
    {
        return figures(Path::new(dir));
    }
    let name = args.first().map_or("graphite", String::as_str);
    let theme = ThemeSet::builtin().spec(name)?.theme(detect_colors())?;
    let width = size().width;
    for (name, draw) in samples(&theme) {
        println!("── {name}\n{}\n", to_ansi(draw(width).lines(), width));
    }
    Ok(())
}

/// Draw each figure on a dark and a light terminal, and without color.
fn figures(dir: &Path) -> Result<(), Box<dyn Error>> {
    std::fs::create_dir_all(dir)?;
    let looks = [
        ("dark", ColorDepth::TrueColor, Background::Dark),
        ("light", ColorDepth::TrueColor, Background::Light),
        ("no-color", ColorDepth::NoColor, Background::Dark),
    ];
    let graphite = ThemeSet::builtin().spec("graphite")?;
    for (look, depth, background) in looks {
        let theme = graphite.theme(Colors { depth, background })?;
        for (figure, wanted) in FIGURES {
            let block = figure_block(&theme, wanted);
            let file = dir.join(format!("{figure}-{look}.svg"));
            std::fs::write(file, svg::still(&block, background))?;
        }
    }
    Ok(())
}

/// The samples whose names start with one of `wanted`, in that order, with a
/// blank row between them.
fn figure_block(theme: &Theme, wanted: &[&str]) -> Block {
    let all = samples(theme);
    let mut block = Block::new(COLUMNS);
    for start in wanted {
        for (_, draw) in all.iter().filter(|(name, _)| name.starts_with(start)) {
            if !block.is_empty() {
                block.push("");
            }
            block.append(draw(COLUMNS));
        }
    }
    block
}
