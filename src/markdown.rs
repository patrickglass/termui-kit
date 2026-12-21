//! Markdown laid out as terminal lines.
//!
//! This covers what people and models write in messages, not all of CommonMark: ATX
//! headings, bullet and numbered lists (nested by indentation), block quotes,
//! rules, fenced code, pipe tables, and inline code, bold, italic, and links.
//! Each source line stays a line, so single newlines are kept.
//! Text is streamed, so an unclosed fence or emphasis renders as far as it
//! goes. Every line fits `width`, and control characters are made visible
//! (see [`crate::text::safe_text`]).

use crate::layout::{Lines, fit, gutter, hard_wrap, pad, wrap};
use crate::text::{Line, Modifier, Span, Style, safe_text, width as cells_of};
use crate::theme::Theme;

/// Lay out `text` as Markdown in `width` cells.
pub fn render(theme: &Theme, text: &str, width: usize) -> Lines {
    let width = width.max(1);
    let source: Vec<&str> = text.split('\n').collect();
    let mut lines = Lines::new();
    let mut index = 0;
    while index < source.len() {
        let line = source[index];
        let trimmed = line.trim_start();
        if let Some(fence) = fence_marker(trimmed) {
            index += 1;
            while index < source.len() && fence_marker(source[index].trim_start()) != Some(fence) {
                lines.extend(code_line(theme, source[index], width));
                index += 1;
            }
            index += 1; // the closing fence, if any
            continue;
        }
        if is_table_row(trimmed) {
            let start = index;
            while index < source.len() && is_table_row(source[index].trim_start()) {
                index += 1;
            }
            lines.extend(table(theme, &source[start..index], width));
            continue;
        }
        lines.extend(block_line(theme, line, width));
        index += 1;
    }
    if lines.is_empty() {
        lines.push(Line::default());
    }
    // A last guarantee for wide characters in very narrow widths.
    lines.iter().map(|line| fit(line, width)).collect()
}

/// The fence character of a code fence line (```` ``` ```` or `~~~`).
fn fence_marker(trimmed: &str) -> Option<char> {
    ['`', '~']
        .into_iter()
        .find(|marker| trimmed.starts_with(&marker.to_string().repeat(3)))
}

fn code_line(theme: &Theme, line: &str, width: usize) -> Lines {
    let lead = Span::styled("│ ", theme.border.clone());
    gutter(lead.clone(), lead, width, |inner| {
        hard_wrap(line, inner, theme.code.clone())
    })
}

/// One line outside code and tables: heading, list item, quote, rule, or text.
fn block_line(theme: &Theme, line: &str, width: usize) -> Lines {
    let trimmed = line.trim_start();
    if trimmed.is_empty() {
        return vec![Line::default()];
    }
    if let Some((level, title)) = heading(trimmed) {
        let mut style = theme.accent.clone();
        if level <= 2 {
            style = style.add_modifier(Modifier::UNDERLINED);
        }
        return wrap(&inline(theme, title, style), width);
    }
    if is_rule(trimmed) {
        return vec![Line::styled("─".repeat(width), theme.border.clone())];
    }
    if let Some(rest) = trimmed.strip_prefix('>') {
        // A bar unlike the code gutter, so a quote after code reads as a quote.
        let lead = Span::styled("▌ ", theme.border.clone());
        let quote = theme.muted.clone().add_modifier(Modifier::ITALIC);
        return gutter(lead.clone(), lead, width, |inner| {
            wrap(&inline(theme, rest.trim_start(), quote), inner)
        });
    }
    let indent = (line.len() - trimmed.len()) / 2 * 2;
    if let Some((marker, item)) = list_marker(trimmed) {
        let first = Span::styled(
            format!("{}{marker}", " ".repeat(indent)),
            theme.muted.clone(),
        );
        let rest = Span::raw(" ".repeat(cells_of(&first.content)));
        return gutter(first, rest, width, |inner| {
            wrap(&inline(theme, item, Style::default()), inner)
        });
    }
    wrap(&inline(theme, trimmed, Style::default()), width)
}

fn heading(trimmed: &str) -> Option<(usize, &str)> {
    let level = trimmed.chars().take_while(|ch| *ch == '#').count();
    let rest = &trimmed[level..];
    ((1..=6).contains(&level) && (rest.is_empty() || rest.starts_with(' ')))
        .then(|| (level, rest.trim()))
}

fn is_rule(trimmed: &str) -> bool {
    let compact: String = trimmed.chars().filter(|ch| *ch != ' ').collect();
    compact.len() >= 3
        && ['-', '*', '_']
            .iter()
            .any(|marker| compact.chars().all(|ch| ch == *marker))
}

/// The marker shown for a list item (`• ` or `1. `) and the item text.
fn list_marker(trimmed: &str) -> Option<(String, &str)> {
    for bullet in ["- ", "* ", "+ "] {
        if let Some(item) = trimmed.strip_prefix(bullet) {
            // Task list boxes read better as the todo glyphs.
            if let Some(done) = item.strip_prefix("[x] ").or(item.strip_prefix("[X] ")) {
                return Some(("☒ ".into(), done));
            }
            if let Some(open) = item.strip_prefix("[ ] ") {
                return Some(("☐ ".into(), open));
            }
            return Some(("• ".into(), item));
        }
    }
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
    if (1..=9).contains(&digits) {
        let rest = &trimmed[digits..];
        for separator in [". ", ") "] {
            if let Some(item) = rest.strip_prefix(separator) {
                return Some((format!("{}{separator}", &trimmed[..digits]), item));
            }
        }
    }
    None
}

fn is_table_row(trimmed: &str) -> bool {
    trimmed.starts_with('|') && trimmed.len() > 1
}

fn cells(row: &str) -> Vec<String> {
    let row = row.trim().trim_start_matches('|').trim_end_matches('|');
    row.split('|').map(|cell| cell.trim().to_owned()).collect()
}

fn is_separator_row(cells: &[String]) -> bool {
    cells
        .iter()
        .all(|cell| !cell.is_empty() && cell.chars().all(|ch| matches!(ch, '-' | ':' | ' ')))
}

/// A pipe table with aligned columns when it fits, else its rows as text.
fn table(theme: &Theme, rows: &[&str], width: usize) -> Lines {
    let parsed: Vec<Vec<String>> = rows.iter().map(|row| cells(row)).collect();
    let header_separator = parsed.get(1).is_some_and(|row| is_separator_row(row));
    let body: Vec<&Vec<String>> = parsed
        .iter()
        .enumerate()
        .filter(|(index, row)| !(*index == 1 && header_separator) && !is_separator_row(row))
        .map(|(_, row)| row)
        .collect();
    let columns = body.iter().map(|row| row.len()).max().unwrap_or(0);
    let plain = |cell: &str| -> String {
        inline(theme, cell, Style::default())
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    };
    let mut widths = vec![0; columns];
    for row in &body {
        for (column, cell) in row.iter().enumerate() {
            widths[column] = widths[column].max(cells_of(&safe_text(&plain(cell))));
        }
    }
    let total = widths.iter().sum::<usize>() + 3 * columns.saturating_sub(1);
    if columns == 0 || total > width {
        return rows
            .iter()
            .flat_map(|row| wrap(&[Span::raw(row.trim().to_owned())], width))
            .collect();
    }
    let mut lines = Lines::new();
    for (index, row) in body.iter().enumerate() {
        let header = index == 0 && header_separator;
        let mut spans = Vec::new();
        for (column, cell_width) in widths.iter().enumerate() {
            if column > 0 {
                spans.push(Span::styled(" │ ", theme.border.clone()));
            }
            let base = if header {
                theme.accent.clone()
            } else {
                Style::default()
            };
            let cell = row.get(column).map_or("", String::as_str);
            let content = Line::from(inline(theme, cell, base));
            spans.extend(pad(&fit(&content, *cell_width), *cell_width).spans);
        }
        lines.push(fit(&Line::from(spans), width));
        if header {
            let rule: Vec<String> = widths.iter().map(|cells| "─".repeat(*cells)).collect();
            lines.push(Line::styled(rule.join("─┼─"), theme.border.clone()));
        }
    }
    lines
}

/// Inline Markdown as styled spans over `base`: `code`, **bold**, *italic*
/// (or _italic_ between non-word characters), and `[text](url)`.
pub fn inline(theme: &Theme, text: &str, base: Style) -> Vec<Span> {
    let chars: Vec<char> = text.chars().collect();
    let mut spans = Vec::new();
    let mut plain = String::new();
    let flush = |plain: &mut String, spans: &mut Vec<Span>| {
        if !plain.is_empty() {
            spans.push(Span::styled(std::mem::take(plain), base.clone()));
        }
    };
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        let rest = &chars[index..];
        if ch == '`'
            && let Some(end) = find(&chars, index + 1, &['`'])
        {
            flush(&mut plain, &mut spans);
            let code: String = chars[index + 1..end].iter().collect();
            spans.push(Span::styled(code, base.clone().patch(theme.code.clone())));
            index = end + 1;
            continue;
        }
        if (rest.starts_with(&['*', '*']) || rest.starts_with(&['_', '_']))
            && let Some(end) = find(&chars, index + 2, &rest[..2])
            && end > index + 2
        {
            flush(&mut plain, &mut spans);
            let inner: String = chars[index + 2..end].iter().collect();
            spans.extend(inline(
                theme,
                &inner,
                base.clone().add_modifier(Modifier::BOLD),
            ));
            index = end + 2;
            continue;
        }
        if (ch == '*' || ch == '_')
            && emphasis_opens(&chars, index)
            && let Some(end) = emphasis_close(&chars, index)
        {
            flush(&mut plain, &mut spans);
            let inner: String = chars[index + 1..end].iter().collect();
            spans.extend(inline(
                theme,
                &inner,
                base.clone().add_modifier(Modifier::ITALIC),
            ));
            index = end + 1;
            continue;
        }
        if ch == '['
            && let Some(close) = find(&chars, index + 1, &[']'])
            && chars.get(close + 1) == Some(&'(')
            && let Some(paren) = find(&chars, close + 2, &[')'])
        {
            flush(&mut plain, &mut spans);
            let label: String = chars[index + 1..close].iter().collect();
            let url: String = chars[close + 2..paren].iter().collect();
            spans.extend(inline(
                theme,
                &label,
                base.clone().add_modifier(Modifier::UNDERLINED),
            ));
            if url != label {
                spans.push(Span::styled(
                    format!(" ({url})"),
                    base.clone().patch(theme.muted.clone()),
                ));
            }
            index = paren + 1;
            continue;
        }
        plain.push(ch);
        index += 1;
    }
    flush(&mut plain, &mut spans);
    if spans.is_empty() {
        spans.push(Span::styled(String::new(), base));
    }
    spans
}

/// The index of the next `needle` at or after `from`.
fn find(chars: &[char], from: usize, needle: &[char]) -> Option<usize> {
    (from..chars.len().saturating_sub(needle.len() - 1)).find(|&at| chars[at..].starts_with(needle))
}

fn is_word(ch: Option<&char>) -> bool {
    ch.is_some_and(|ch| ch.is_alphanumeric())
}

/// A single `*` or `_` opens emphasis when text follows it, and `_` only
/// outside a word, so `snake_case` stays as it is.
fn emphasis_opens(chars: &[char], at: usize) -> bool {
    let next = chars.get(at + 1);
    let opens = next.is_some_and(|ch| !ch.is_whitespace() && *ch != chars[at]);
    opens && (chars[at] == '*' || !is_word(at.checked_sub(1).and_then(|before| chars.get(before))))
}

fn emphasis_close(chars: &[char], at: usize) -> Option<usize> {
    let marker = chars[at];
    (at + 2..chars.len()).find(|&end| {
        chars[end] == marker
            && !chars[end - 1].is_whitespace()
            && chars.get(end + 1) != Some(&marker)
            && (marker == '*' || !is_word(chars.get(end + 1)))
    })
}

/// A short message, for the widget gallery and the fit test.
#[cfg(any(test, feature = "samples"))]
pub(crate) fn samples(theme: &Theme) -> Vec<crate::widgets::Sample> {
    const SOURCE: &str = "## Plan\n- run **all** tests\n- [x] update `Cargo.toml`\n\n```sh\ncargo test\n```\n> Keep it small.";
    let theme = theme.clone();
    vec![(
        "markdown: a short message",
        Box::new(move |width| {
            crate::layout::Block::from_lines(width, render(&theme, SOURCE, usize::from(width)))
        }),
    )]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(lines: &Lines) -> Vec<String> {
        lines
            .iter()
            .map(|line| line.to_string().trim_end().to_owned())
            .collect()
    }

    fn styled<'a>(spans: &'a [Span], content: &str) -> &'a Span {
        spans
            .iter()
            .find(|span| span.content == content)
            .unwrap_or_else(|| panic!("no span {content:?} in {spans:?}"))
    }

    #[test]
    fn headings_lists_quotes_and_rules_lose_their_markup() {
        let lines = text(&render(
            &Theme::default(),
            "## Workspace members\n\n- `crates/agent`\n  - nested item\n2. second\n- [x] done\n> quoted\n---",
            40,
        ));
        assert_eq!(
            lines,
            [
                "Workspace members",
                "",
                "• crates/agent",
                "  • nested item",
                "2. second",
                "☒ done",
                "▌ quoted",
                &"─".repeat(40),
            ]
        );
    }

    #[test]
    fn list_items_wrap_under_their_text() {
        let lines = text(&render(
            &Theme::default(),
            "- one two three four five six",
            12,
        ));
        assert_eq!(lines[0], "• one two");
        assert!(
            lines[1..].iter().all(|line| line.starts_with("  ")),
            "{lines:?}"
        );
    }

    #[test]
    fn code_fences_keep_indentation_and_markup_and_wrap_hard() {
        let lines = text(&render(
            &Theme::default(),
            "```rust\nfn main() {\n    let **x** = 1;\n}\n```\nafter",
            30,
        ));
        assert_eq!(
            lines,
            ["│ fn main() {", "│     let **x** = 1;", "│ }", "after"]
        );
        let long = text(&render(&Theme::default(), "```\nabcdefghij\n```", 6));
        assert_eq!(long, ["│ abcd", "│ efgh", "│ ij"]);
    }

    #[test]
    fn fenced_code_keeps_graphemes_whole_at_wrap_boundaries() {
        for grapheme in ["👨‍👩", "👩🏽‍💻", "🇨🇦", "✈️", "e\u{301}", "界"]
        {
            let cells = cells_of(grapheme);
            let source = format!("```\n{grapheme}{grapheme}\n```");
            let lines = text(&render(&Theme::default(), &source, cells + 2));
            assert_eq!(lines, [format!("│ {grapheme}"), format!("│ {grapheme}")]);
        }
    }

    #[test]
    fn an_unclosed_fence_while_streaming_is_still_code() {
        assert_eq!(
            text(&render(&Theme::default(), "```\nlet a = 1;", 30)),
            ["│ let a = 1;"]
        );
    }

    #[test]
    fn tables_align_when_they_fit_and_fall_back_to_rows() {
        let source = "| Crate | Role |\n|---|---|\n| `cli` | binary |\n| proto | types |";
        assert_eq!(
            text(&render(&Theme::default(), source, 40)),
            [
                "Crate │ Role",
                "──────┼───────",
                "cli   │ binary",
                "proto │ types"
            ]
        );
        let narrow = text(&render(&Theme::default(), source, 10));
        assert!(
            narrow.iter().any(|line| line.starts_with("| Crate")),
            "{narrow:?}"
        );
    }

    #[test]
    fn inline_styles_apply_and_snake_case_is_left_alone() {
        let spans = inline(
            &Theme::default(),
            "a **bold** and *it* and `code` and snake_case_name",
            Style::default(),
        );
        assert!(
            styled(&spans, "bold")
                .style
                .add_modifier
                .contains(Modifier::BOLD)
        );
        assert!(
            styled(&spans, "it")
                .style
                .add_modifier
                .contains(Modifier::ITALIC)
        );
        assert_eq!(styled(&spans, "code").style.fg, Theme::default().code.fg);
        let joined: String = spans.iter().map(|span| span.content.as_ref()).collect();
        assert!(joined.ends_with("snake_case_name"), "{joined}");
        let link = inline(
            &Theme::default(),
            "see [docs](https://example.com/x)",
            Style::default(),
        );
        let joined: String = link.iter().map(|span| span.content.as_ref()).collect();
        assert_eq!(joined, "see docs (https://example.com/x)");
    }

    #[test]
    fn every_line_fits_at_every_width() {
        let source = "# Title\n- item with `code` and **bold** words that wrap\n| a | b |\n|---|---|\n| long cell text | 漢字🦀 |\n```\n    indented code line that is long\n```\n> quote that wraps around\n1. numbered";
        for width in 1..=80 {
            for line in render(&Theme::default(), source, width) {
                assert!(line.width() <= width, "{width}: {line}");
            }
        }
    }
}
