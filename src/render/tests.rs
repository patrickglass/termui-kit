//! Renderer tests on an emulated terminal (vt100). They assert on the screen,
//! the scrollback, cell attributes, the cursor, and byte counts, never on a
//! stored output.

use super::Inline;
use crate::layout::{Block, Size};
use crate::text::{Color, Line, Modifier, Span, Style, Underline};
use crate::theme::ColorDepth;

/// An emulated terminal with a renderer drawing into it.
struct Term {
    parser: vt100::Parser,
    inline: Inline,
    screen: Size,
}

impl Term {
    fn new(width: u16, height: u16, depth: ColorDepth) -> Self {
        Self::with_inline(width, height, Inline::new(depth))
    }

    fn with_inline(width: u16, height: u16, inline: Inline) -> Self {
        Self {
            parser: vt100::Parser::new(
                height.try_into().expect("nonzero terminal height"),
                width.try_into().expect("nonzero terminal width"),
                200,
            ),
            inline,
            screen: Size::new(width, height),
        }
    }

    /// Draw a frame and feed the bytes to the emulator. Returns the byte count.
    fn draw(&mut self, scrollback: &[Line], live: &Block) -> usize {
        let mut out = Vec::new();
        self.inline
            .draw(&mut out, self.screen, scrollback, live)
            .unwrap();
        self.parser.process(&out);
        out.len()
    }

    /// Each screen row, without trailing spaces.
    fn rows(&self) -> Vec<String> {
        let width = self.screen.width;
        self.parser
            .screen()
            .rows(0, width)
            .map(|row| row.trim_end().to_owned())
            .collect()
    }

    /// The cursor as (row, column).
    fn cursor(&self) -> (u16, u16) {
        self.parser.screen().cursor_position()
    }

    fn cell(&self, row: u16, col: u16) -> &vt100::Cell {
        self.parser.screen().cell(row, col).unwrap()
    }
}

fn block(width: u16, lines: &[&str]) -> Block {
    Block::from_lines(
        width,
        lines.iter().map(|text| Line::raw((*text).to_owned())),
    )
}

fn lines(texts: &[&str]) -> Vec<Line> {
    texts
        .iter()
        .map(|text| Line::raw((*text).to_owned()))
        .collect()
}

#[test]
fn the_first_frame_draws_the_live_area_and_rests_on_its_last_row() {
    let mut term = Term::new(10, 5, ColorDepth::TrueColor);
    term.draw(&[], &block(10, &["hello", "world"]));
    assert_eq!(term.rows(), vec!["hello", "world", "", "", ""]);
    assert_eq!(term.cursor(), (1, 0));
}

#[test]
fn an_unchanged_frame_writes_no_bytes() {
    let mut term = Term::new(10, 5, ColorDepth::TrueColor);
    let frame = block(10, &["one", "two"]);
    assert!(term.draw(&[], &frame) > 0);
    assert_eq!(term.draw(&[], &frame), 0);
    assert_eq!(term.rows(), vec!["one", "two", "", "", ""]);
}

#[test]
fn a_one_cell_change_writes_far_fewer_bytes_than_a_repaint() {
    let texts: Vec<String> = (0..8).map(|i| format!("row {i} with some text")).collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let mut term = Term::new(30, 10, ColorDepth::TrueColor);
    let full = term.draw(&[], &block(30, &refs));

    let mut changed = refs.clone();
    changed[4] = "row 4 with some Text";
    let one_cell = term.draw(&[], &block(30, &changed));
    assert!(
        one_cell < full / 4,
        "one cell took {one_cell} of {full} bytes"
    );
    assert!(one_cell < 60, "one cell took {one_cell} bytes");
    assert_eq!(term.rows()[4], "row 4 with some Text");
    assert_eq!(term.rows()[3], "row 3 with some text");
}

#[test]
fn typing_grows_the_input_line_in_place() {
    let mut term = Term::new(20, 4, ColorDepth::TrueColor);
    term.draw(&[], &block(20, &["> "]));
    let mut typed = String::from("> ");
    for letter in "hello".chars() {
        typed.push(letter);
        let bytes = term.draw(&[], &block(20, &[&typed]));
        assert!(bytes < 40, "typing {letter} took {bytes} bytes");
        assert_eq!(term.rows()[0], typed);
    }
}

#[test]
fn a_spinner_cell_changes_without_touching_the_rest_of_the_line() {
    let mut term = Term::new(20, 3, ColorDepth::TrueColor);
    let mut bytes = Vec::new();
    for frame in ["|", "/", "-", "\\", "|"] {
        bytes.push(term.draw(&[], &block(20, &[&format!("{frame} working on it")])));
        assert_eq!(term.rows()[0], format!("{frame} working on it"));
    }
    assert!(bytes[1..].iter().all(|&count| count < 40), "{bytes:?}");
}

#[test]
fn growth_adds_rows_below_and_shrink_erases_the_rows_no_longer_used() {
    let mut term = Term::new(10, 6, ColorDepth::TrueColor);
    term.draw(&[], &block(10, &["a"]));
    term.draw(&[], &block(10, &["a", "b", "c"]));
    assert_eq!(term.rows(), vec!["a", "b", "c", "", "", ""]);
    assert_eq!(term.cursor(), (2, 0));

    term.draw(&[], &block(10, &["x"]));
    assert_eq!(term.rows(), vec!["x", "", "", "", "", ""]);
    assert_eq!(term.cursor(), (0, 0));
    assert_eq!(term.inline.rows(), 1);
}

#[test]
fn growing_past_the_bottom_scrolls_the_terminal_naturally() {
    let mut term = Term::new(10, 4, ColorDepth::TrueColor);
    term.draw(&[], &block(10, &["a", "b"]));
    term.draw(&[], &block(10, &["a", "b", "c", "d"]));
    // The live area keeps its last three rows, so the top row scrolls away.
    assert_eq!(term.rows(), vec!["b", "c", "d", ""]);
    assert_eq!(term.cursor(), (2, 0));
}

#[test]
fn a_live_area_taller_than_the_screen_keeps_its_last_rows() {
    let mut term = Term::new(10, 4, ColorDepth::TrueColor);
    term.draw(&[], &block(10, &["l0", "l1", "l2", "l3", "l4", "l5"]));
    assert_eq!(term.rows(), vec!["l3", "l4", "l5", ""]);
    assert_eq!(term.inline.rows(), 3);
}

#[test]
fn an_empty_live_area_erases_what_was_shown() {
    let mut term = Term::new(10, 5, ColorDepth::TrueColor);
    term.draw(&[], &block(10, &["one", "two"]));
    term.draw(&[], &Block::new(10));
    assert_eq!(term.rows(), vec!["", "", "", "", ""]);
    assert_eq!(term.inline.rows(), 0);
    assert_eq!(term.cursor(), (0, 0));
}

#[test]
fn scrollback_lands_in_history_in_order_and_the_live_area_stays_below_it() {
    let mut term = Term::new(10, 4, ColorDepth::TrueColor);
    term.draw(&lines(&["one", "two"]), &block(10, &["live"]));
    assert_eq!(term.rows(), vec!["one", "two", "live", ""]);

    term.draw(&lines(&["three"]), &block(10, &["live2"]));
    assert_eq!(term.rows(), vec!["one", "two", "three", "live2"]);

    term.draw(&lines(&["four"]), &block(10, &["live3"]));
    assert_eq!(term.rows(), vec!["two", "three", "four", "live3"]);

    // The history holds what scrolled off, newest last.
    term.parser.screen_mut().set_scrollback(1);
    assert_eq!(term.rows()[0], "one");
    term.parser.screen_mut().set_scrollback(0);
    assert_eq!(term.rows()[0], "two");
}

#[test]
fn the_real_cursor_is_hidden_by_default_and_shown_at_the_block_cursor_when_asked() {
    let mut hidden = Term::new(10, 4, ColorDepth::TrueColor);
    let mut frame = block(10, &["abc", "def"]);
    frame.set_cursor(2, 0);
    hidden.draw(&[], &frame);
    assert!(hidden.parser.screen().hide_cursor());

    let mut shown = Term::with_inline(10, 4, Inline::new(ColorDepth::TrueColor).with_cursor(true));
    shown.draw(&[], &frame);
    assert!(!shown.parser.screen().hide_cursor());
    assert_eq!(shown.cursor(), (0, 2));
}

#[test]
fn each_draw_hides_the_cursor_first_and_ends_with_the_pen_reset() {
    let mut out = Vec::new();
    let mut inline = Inline::new(ColorDepth::TrueColor);
    let styled = Line::styled("x", Style::new().add_modifier(Modifier::BOLD));
    let frame = Block::from_lines(4, [styled]);
    inline.draw(&mut out, Size::new(4, 3), &[], &frame).unwrap();
    let text = String::from_utf8_lossy(&out);
    assert!(text.starts_with("\x1b[?2026h\x1b[?25l"), "{text:?}");
    assert!(text.ends_with("\x1b[0m\x1b[?2026l"), "{text:?}");
}

#[test]
fn wide_characters_next_to_changing_cells_keep_their_columns() {
    let mut term = Term::new(10, 3, ColorDepth::TrueColor);
    term.draw(&[], &block(10, &["漢x"]));
    assert_eq!(term.rows()[0], "漢x");
    term.draw(&[], &block(10, &["漢y"]));
    assert_eq!(term.rows()[0], "漢y");
    term.draw(&[], &block(10, &["ab"]));
    assert_eq!(term.rows()[0], "ab");
    term.draw(&[], &block(10, &["漢"]));
    assert_eq!(term.rows()[0], "漢");
    assert_eq!(term.cell(0, 0).contents(), "漢");
    assert!(term.cell(0, 0).is_wide());
}

#[test]
fn a_zero_width_joined_emoji_does_not_shift_the_cells_after_it() {
    // The emulator does not join the family sequence the way a terminal does,
    // so the test checks the columns of the cells after it, which the renderer
    // re-syncs with an absolute column move.
    let family = "👨\u{200d}👩\u{200d}👧";
    let mut term = Term::new(12, 3, ColorDepth::TrueColor);
    term.draw(&[], &block(12, &[&format!("{family} end")]));
    assert_eq!(term.cell(0, 3).contents(), "e");
    assert_eq!(term.cell(0, 4).contents(), "n");
    term.draw(&[], &block(12, &[&format!("{family} END")]));
    assert_eq!(term.cell(0, 3).contents(), "E");
    term.draw(&[], &block(12, &[&format!("{family} ENDS")]));
    assert_eq!(term.cell(0, 6).contents(), "S");
    assert_eq!(term.cell(0, 5).contents(), "D");
}

#[test]
fn a_hyperlink_run_writes_one_open_and_one_close() {
    let mut out = Vec::new();
    let mut inline = Inline::new(ColorDepth::TrueColor);
    let link = Line::from(vec![
        Span::styled("see ", Style::new()),
        Span::styled("docs", Style::new().link("https://example.com/docs")),
        Span::styled(" now", Style::new()),
    ]);
    inline
        .draw(
            &mut out,
            Size::new(20, 3),
            &[],
            &Block::from_lines(20, [link]),
        )
        .unwrap();
    let bytes = String::from_utf8_lossy(&out).into_owned();
    let open = "\x1b]8;;https://example.com/docs\x1b\\";
    let close = "\x1b]8;;\x1b\\";
    assert_eq!(bytes.matches(open).count(), 1, "{bytes:?}");
    assert_eq!(bytes.matches(close).count(), 1, "{bytes:?}");
    assert!(bytes.find(open) < bytes.find("docs"));
    assert!(bytes.find("docs") < bytes.find(close));
    let mut term = Term::new(20, 3, ColorDepth::TrueColor);
    term.parser.process(&out);
    assert_eq!(term.rows()[0], "see docs now");
}

#[test]
fn no_color_drops_colors_and_keeps_attributes() {
    let mut term = Term::new(10, 3, ColorDepth::NoColor);
    let style = Style::new()
        .fg(Color::Red)
        .bg(Color::Blue)
        .add_modifier(Modifier::BOLD);
    term.draw(&[], &Block::from_lines(10, [Line::styled("hi", style)]));
    let cell = term.cell(0, 0);
    assert_eq!(cell.fgcolor(), vt100::Color::Default);
    assert_eq!(cell.bgcolor(), vt100::Color::Default);
    assert!(cell.bold());
}

#[test]
fn sixteen_colors_show_truecolor_as_the_nearest_slot() {
    let mut term = Term::new(10, 3, ColorDepth::Ansi16);
    let style = Style::new().fg(Color::Rgb(255, 0, 0));
    term.draw(&[], &Block::from_lines(10, [Line::styled("x", style)]));
    assert_eq!(term.cell(0, 0).fgcolor(), vt100::Color::Idx(9));
}

#[test]
fn two_hundred_fifty_six_colors_show_truecolor_as_the_nearest_palette_entry() {
    let mut term = Term::new(10, 3, ColorDepth::Ansi256);
    let style = Style::new().fg(Color::Rgb(255, 0, 0));
    term.draw(&[], &Block::from_lines(10, [Line::styled("x", style)]));
    assert_eq!(term.cell(0, 0).fgcolor(), vt100::Color::Idx(196));
}

#[test]
fn underline_kinds_are_written_as_subparameters() {
    let mut out = Vec::new();
    let mut inline = Inline::new(ColorDepth::TrueColor);
    let style = Style::new().underlined(Underline::Dashed);
    inline
        .draw(
            &mut out,
            Size::new(10, 3),
            &[],
            &Block::from_lines(10, [Line::styled("u", style)]),
        )
        .unwrap();
    assert!(String::from_utf8_lossy(&out).contains("\x1b[4:5m"));
}

#[test]
fn a_resize_counts_rows_after_the_rewrap_and_repaints() {
    // The live area is one 20-cell line and one short line: 2 rows at width 20.
    let mut term = Term::new(20, 8, ColorDepth::TrueColor);
    term.draw(&[], &block(20, &["abcdefghijklmnopqrst", "x"]));
    assert_eq!(term.inline.rows(), 2);

    // The terminal narrows to 10 columns and rewraps the long line, which takes
    // two rows, then the short line: 3 rows with the cursor on the last one.
    let mut narrowed = Term::with_inline(10, 8, Inline::new(ColorDepth::TrueColor));
    narrowed.parser.process(b"abcdefghijklmnopqrst\r\nx");
    term.inline.resized(Size::new(10, 8));
    assert_eq!(term.inline.rows(), 3);

    // The redraw starts from the first row of the rewrapped live area.
    term.parser = narrowed.parser;
    term.screen = Size::new(10, 8);
    term.draw(&[], &block(10, &["new one", "new two"]));
    assert_eq!(
        term.rows(),
        vec!["new one", "new two", "", "", "", "", "", ""]
    );
    assert_eq!(term.inline.rows(), 2);
}

#[test]
fn clear_erases_the_live_area_and_leaves_the_cursor_at_its_first_row() {
    let mut term = Term::new(10, 5, ColorDepth::TrueColor);
    term.draw(&lines(&["history"]), &block(10, &["live", "more"]));
    let mut out = Vec::new();
    term.inline.clear(&mut out).unwrap();
    term.parser.process(&out);
    assert_eq!(term.rows(), vec!["history", "", "", "", ""]);
    assert_eq!(term.cursor(), (1, 0));
    assert!(!term.parser.screen().hide_cursor());
    assert_eq!(term.inline.rows(), 0);

    let mut again = Vec::new();
    term.inline.clear(&mut again).unwrap();
    assert!(again.is_empty(), "clearing a cleared area writes nothing");
}

#[test]
fn scrollback_above_a_live_area_that_fills_the_screen_fits() {
    let mut term = Term::new(10, 3, ColorDepth::TrueColor);
    term.draw(&lines(&["h"]), &block(10, &["a", "b"]));
    assert_eq!(term.rows(), vec!["h", "a", "b"]);
}

/// A small deterministic generator for the randomized tests (xorshift64).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }
}

/// Graphemes for random lines, with the cells each takes, written out by hand
/// rather than measured. The emulator draws each of them as wide as listed.
const GRAPHEMES: [(&str, usize); 11] = [
    ("a", 1),
    ("b", 1),
    (" ", 1),
    ("漢", 2),
    ("字", 2),
    ("👍", 2),
    ("e\u{301}", 1),
    ("x", 1),
    ("🙂", 2),
    ("🇯🇵", 2),
    ("n\u{303}\u{301}", 1),
];

fn random_style(rng: &mut Rng) -> Style {
    match rng.below(7) {
        0 => Style::new(),
        1 => Style::new().fg(Color::Red),
        2 => Style::new().add_modifier(Modifier::BOLD),
        3 => Style::new().underlined(Underline::Curly),
        4 => Style::new()
            .fg(Color::Rgb(
                rng.below(256) as u8,
                rng.below(256) as u8,
                rng.below(256) as u8,
            ))
            .add_modifier(Modifier::REVERSED),
        5 => Style::new().bg(Color::Indexed(rng.below(256) as u8)),
        _ => Style::new().link("https://example.com/random"),
    }
}

/// A random line and the text a `width`-cell row shows of it. The line's text
/// is random graphemes cut into spans at random code points, so a grapheme
/// can start in one span and end in the next. The row ends before the first
/// grapheme that does not fit.
fn random_line(rng: &mut Rng, width: usize) -> (Line, String) {
    let graphemes: Vec<(&str, usize)> = (0..rng.below(12))
        .map(|_| GRAPHEMES[rng.below(GRAPHEMES.len())])
        .collect();
    let mut shown = String::new();
    let mut used = 0;
    for (grapheme, cells) in &graphemes {
        if used + cells > width {
            break;
        }
        used += cells;
        shown.push_str(grapheme);
    }
    let text: String = graphemes.iter().map(|(grapheme, _)| *grapheme).collect();
    let chars: Vec<char> = text.chars().collect();
    let mut spans = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let len = 1 + rng.below(chars.len() - at);
        let piece: String = chars[at..at + len].iter().collect();
        spans.push(Span::styled(piece, random_style(rng)));
        at += len;
    }
    (Line::from(spans), shown.trim_end().to_owned())
}

#[test]
fn random_frames_match_the_emulated_screen_after_every_draw() {
    const WIDTH: u16 = 20;
    const HEIGHT: u16 = 8;
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let mut term = Term::new(WIDTH, HEIGHT, ColorDepth::TrueColor);
    for step in 0..400 {
        let count = rng.below(11);
        let (all, texts): (Vec<Line>, Vec<String>) = (0..count)
            .map(|_| random_line(&mut rng, usize::from(WIDTH)))
            .unzip();
        let frame = Block::from_lines(WIDTH, all.clone());
        let scrollback: Vec<Line> = if rng.below(4) == 0 {
            (0..=rng.below(2))
                .map(|index| Line::raw(format!("s{step}-{index}")))
                .collect()
        } else {
            Vec::new()
        };
        term.draw(&scrollback, &frame);

        let keep = usize::from(HEIGHT - 1);
        let visible = &all[all.len().saturating_sub(keep)..];
        let expected = &texts[texts.len().saturating_sub(keep)..];
        let shown = term.rows();
        let (cursor_row, cursor_col) = term.cursor();
        let cursor_row = usize::from(cursor_row);
        // With no lines the cursor rests on the live area's (blank) first row.
        let live_top = cursor_row + 1 - visible.len().max(1);
        if visible.is_empty() {
            assert_eq!(shown[cursor_row], "", "step {step}");
        } else {
            assert_eq!(&shown[live_top..=cursor_row], expected, "step {step}");
            assert_eq!(cursor_col, 0, "step {step}");
        }
        assert!(
            shown[cursor_row + 1..].iter().all(String::is_empty),
            "rows below the live area must be blank at step {step}: {shown:?}"
        );
        for (back, text) in scrollback.iter().rev().enumerate() {
            if let Some(row) = live_top.checked_sub(1 + back) {
                assert_eq!(shown[row], text.to_string(), "scrollback at step {step}");
            }
        }
    }
}

#[test]
fn erasing_and_adding_rows_never_fill_them_with_the_last_cell_color() {
    let mut term = Term::new(10, 6, ColorDepth::TrueColor);
    let blue = Line::from(vec![
        Span::raw("ab"),
        Span::styled("X", Style::new().bg(Color::Blue)),
    ]);
    // The blue cell is the last one written before the second row is made.
    term.draw(&[], &Block::from_lines(10, [blue, Line::raw("c")]));
    assert_eq!(term.cell(1, 5).bgcolor(), vt100::Color::Default);
    assert_eq!(term.cell(0, 5).bgcolor(), vt100::Color::Default);
    // Shrinking erases the second row right after writing a red cell.
    let red = Line::from(Span::styled("Y", Style::new().bg(Color::Red)));
    term.draw(&[], &Block::from_lines(10, [red]));
    assert_eq!(term.cell(1, 0).bgcolor(), vt100::Color::Default);
    assert_eq!(term.cell(0, 3).bgcolor(), vt100::Color::Default);
    let reversed = Line::from(Span::styled(
        "Z",
        Style::new().add_modifier(Modifier::REVERSED),
    ));
    term.draw(&[], &Block::from_lines(10, [reversed, Line::raw("d")]));
    assert!(!term.cell(1, 4).inverse());
}

#[test]
fn a_resize_that_rewraps_the_last_line_rewinds_to_the_live_area_top_only() {
    // History, then a live area of a short line and a 20-cell last line.
    let mut term = Term::new(20, 8, ColorDepth::TrueColor);
    term.draw(
        &lines(&["hist"]),
        &block(20, &["x", "abcdefghijklmnopqrst"]),
    );

    // A reflowing terminal narrows to 10 columns: the last line takes two rows
    // and the cursor, which rested at its column 0, stays on the first of them.
    let mut narrowed = Term::with_inline(10, 8, Inline::new(ColorDepth::TrueColor));
    narrowed
        .parser
        .process(b"hist\r\nx\r\nabcdefghijklmnopqrst\x1b[3;1H");
    term.inline.resized(Size::new(10, 8));
    assert_eq!(term.inline.rows(), 3);

    term.parser = narrowed.parser;
    term.screen = Size::new(10, 8);
    term.draw(&[], &block(10, &["new one", "new two"]));
    assert_eq!(term.rows()[..3], ["hist", "new one", "new two"]);
}

#[test]
fn a_resize_with_a_shown_cursor_rewinds_from_the_cursor_row() {
    let mut term = Term::with_inline(20, 8, Inline::new(ColorDepth::TrueColor).with_cursor(true));
    let mut live = block(20, &["input", "status", "more"]);
    live.set_cursor(2, 0);
    term.draw(&lines(&["hist"]), &live);
    assert_eq!(term.cursor(), (1, 2));
    // The same width: nothing rewraps, and the cursor is on live row 0.
    term.inline.resized(Size::new(20, 8));
    term.draw(&[], &block(20, &["one", "two", "three"]));
    assert_eq!(term.rows()[..4], ["hist", "one", "two", "three"]);
}

#[test]
fn a_full_screen_view_covers_the_terminal_and_leaving_it_restores_the_live_area() {
    let mut term = Term::new(20, 5, ColorDepth::TrueColor);
    term.draw(&lines(&["earlier"]), &block(20, &["> ready"]));
    let before = term.rows();

    let mut out = Vec::new();
    let view = block(20, &["one", "two", "three", "four", "five", "six"]);
    term.inline
        .draw_screen(&mut out, term.screen, &view)
        .unwrap();
    term.parser.process(&out);
    assert!(term.parser.screen().alternate_screen());
    assert_eq!(term.rows(), ["one", "two", "three", "four", "five"]);

    // Unchanged, it writes nothing; a resize repaints without re-entering.
    let mut out = Vec::new();
    term.inline
        .draw_screen(&mut out, term.screen, &view)
        .unwrap();
    assert!(out.is_empty());
    term.inline.resized(term.screen);
    let mut out = Vec::new();
    term.inline
        .draw_screen(&mut out, term.screen, &view)
        .unwrap();
    assert!(!String::from_utf8_lossy(&out).contains("?1049h"));
    term.parser.process(&out);

    let mut out = Vec::new();
    term.inline.leave_screen(&mut out).unwrap();
    term.parser.process(&out);
    assert!(!term.parser.screen().alternate_screen());
    assert_eq!(term.rows(), before);
    term.draw(&[], &block(20, &["> again"]));
    assert!(
        term.rows().contains(&"> again".to_owned()),
        "{:?}",
        term.rows()
    );
    assert!(
        term.rows().contains(&"earlier".to_owned()),
        "{:?}",
        term.rows()
    );
}
