use ratatui::{
    style::{Color, Modifier, Style},
    text::Span,
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Tab stop used for tabs left in captured tool output (terminal default).
const TAB_WIDTH: usize = 8;

/// Expand tab characters to spaces up to the next multiple of `width`
/// columns. Ratatui draws a raw tab as zero-width, collapsing indentation.
pub fn expand_tabs(line: &str, width: usize) -> String {
    if !line.contains('\t') {
        return line.to_string();
    }
    let width = width.max(1);
    let mut out = String::with_capacity(line.len() + 16);
    let mut col = 0usize;
    for ch in line.chars() {
        if ch == '\t' {
            let pad = width - col % width;
            out.extend(std::iter::repeat_n(' ', pad));
            col += pad;
        } else {
            out.push(ch);
            col += ch.width().unwrap_or(0);
        }
    }
    out
}

/// Basic ANSI color for an SGR color offset 0-7 (black..white).
fn basic_color(idx: u16, bright: bool) -> Color {
    match (idx, bright) {
        (0, false) => Color::Black,
        (1, false) => Color::Red,
        (2, false) => Color::Green,
        (3, false) => Color::Yellow,
        (4, false) => Color::Blue,
        (5, false) => Color::Magenta,
        (6, false) => Color::Cyan,
        (7, false) => Color::Gray,
        (0, true) => Color::DarkGray,
        (1, true) => Color::LightRed,
        (2, true) => Color::LightGreen,
        (3, true) => Color::LightYellow,
        (4, true) => Color::LightBlue,
        (5, true) => Color::LightMagenta,
        (6, true) => Color::LightCyan,
        _ => Color::White,
    }
}

/// Parse ANSI SGR escape codes in a line and return styled ratatui spans.
///
/// Supports reset (0), bold/dim/italic/underline/blink/reverse/hidden/strike
/// (1-9) and their resets (21-29), basic and bright colors (30-37, 90-97,
/// 40-47, 100-107), defaults (39/49), 256-color (38;5;N / 48;5;N) and
/// truecolor (38;2;R;G;B / 48;2;R;G;B, `:` separators accepted). Text with no
/// explicit color keeps the surrounding widget's (theme) foreground. Tabs are
/// expanded to 8-column stops. Non-SGR CSI sequences (cursor visibility,
/// erase, ...) are consumed and discarded instead of leaking into the text.
pub fn parse_ansi_line(line: &str) -> Vec<Span<'static>> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut current_text = String::new();
    let mut style = Style::default();
    // Visible column, for tab stops.
    let mut col = 0usize;

    let flush = |text: &mut String, spans: &mut Vec<Span<'static>>, style: Style| {
        if !text.is_empty() {
            spans.push(Span::styled(std::mem::take(text), style));
        }
    };

    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' && chars.peek() == Some(&'[') {
            chars.next(); // consume '['
            let mut code_str = String::new();
            let mut is_sgr = false;
            while let Some(&next_ch) = chars.peek() {
                if next_ch.is_ascii_digit() || next_ch == ';' || next_ch == ':' || next_ch == '?' {
                    code_str.push(next_ch);
                    chars.next();
                } else {
                    // CSI final byte: consume it; only SGR ('m') is interpreted.
                    is_sgr = next_ch == 'm';
                    chars.next();
                    break;
                }
            }

            if !is_sgr || code_str.starts_with('?') {
                continue;
            }

            flush(&mut current_text, &mut spans, style);
            style = apply_sgr(style, &code_str);
        } else if ch == '\t' {
            let pad = TAB_WIDTH - col % TAB_WIDTH;
            current_text.extend(std::iter::repeat_n(' ', pad));
            col += pad;
        } else if ch.is_control() {
            // Other control characters (CR, BEL, ...) have no cell to draw.
        } else {
            current_text.push(ch);
            col += ch.width().unwrap_or(0);
        }
    }

    // Flush remaining text
    flush(&mut current_text, &mut spans, style);

    if spans.is_empty() {
        spans.push(Span::raw(""));
    }

    spans
}

/// Apply one SGR parameter string (the part between `ESC[` and `m`).
fn apply_sgr(mut style: Style, code_str: &str) -> Style {
    // `ESC[m` is a reset; `:` sub-parameter separators (38:2::R:G:B) are
    // treated like `;`, with the empty color-space id dropped below.
    if code_str.is_empty() {
        return Style::default();
    }
    let normalized = code_str.replace("::", ":").replace(':', ";");
    let parts: Vec<&str> = normalized.split(';').collect();
    let num = |i: usize| parts.get(i).and_then(|p| p.parse::<u16>().ok());
    let mut i = 0;
    while i < parts.len() {
        let Some(code) = num(i).or(if parts[i].is_empty() { Some(0) } else { None }) else {
            i += 1;
            continue;
        };
        match code {
            0 => style = Style::default(),
            1 => style = style.add_modifier(Modifier::BOLD),
            2 => style = style.add_modifier(Modifier::DIM),
            3 => style = style.add_modifier(Modifier::ITALIC),
            4 => style = style.add_modifier(Modifier::UNDERLINED),
            5 | 6 => style = style.add_modifier(Modifier::SLOW_BLINK),
            7 => style = style.add_modifier(Modifier::REVERSED),
            8 => style = style.add_modifier(Modifier::HIDDEN),
            9 => style = style.add_modifier(Modifier::CROSSED_OUT),
            21 | 22 => style = style.remove_modifier(Modifier::BOLD | Modifier::DIM),
            23 => style = style.remove_modifier(Modifier::ITALIC),
            24 => style = style.remove_modifier(Modifier::UNDERLINED),
            25 => style = style.remove_modifier(Modifier::SLOW_BLINK),
            27 => style = style.remove_modifier(Modifier::REVERSED),
            28 => style = style.remove_modifier(Modifier::HIDDEN),
            29 => style = style.remove_modifier(Modifier::CROSSED_OUT),
            30..=37 => style.fg = Some(basic_color(code - 30, false)),
            90..=97 => style.fg = Some(basic_color(code - 90, true)),
            40..=47 => style.bg = Some(basic_color(code - 40, false)),
            100..=107 => style.bg = Some(basic_color(code - 100, true)),
            39 => style.fg = None,
            49 => style.bg = None,
            38 | 48 => {
                let color = match num(i + 1) {
                    Some(5) => {
                        let c = num(i + 2).and_then(|n| u8::try_from(n).ok());
                        i += 2;
                        c.map(Color::Indexed)
                    }
                    Some(2) => {
                        let rgb = (num(i + 2), num(i + 3), num(i + 4));
                        i += 4;
                        match rgb {
                            (Some(r), Some(g), Some(b)) => Some(Color::Rgb(
                                r.min(255) as u8,
                                g.min(255) as u8,
                                b.min(255) as u8,
                            )),
                            _ => None,
                        }
                    }
                    _ => None,
                };
                if let Some(color) = color {
                    if code == 38 {
                        style.fg = Some(color);
                    } else {
                        style.bg = Some(color);
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    style
}

/// Display width (terminal columns) of a run of spans.
pub fn spans_width(spans: &[Span<'_>]) -> usize {
    spans.iter().map(|s| s.content.width()).sum()
}

/// Drop the first `cols` display columns of `spans` (horizontal scroll). A
/// wide character cut in half by the edge is replaced with a space so the
/// remaining text stays in its columns.
pub fn skip_columns(spans: Vec<Span<'static>>, cols: usize) -> Vec<Span<'static>> {
    if cols == 0 {
        return spans;
    }
    let mut out = Vec::with_capacity(spans.len());
    let mut skipped = 0usize;
    for span in spans {
        if skipped >= cols {
            out.push(span);
            continue;
        }
        let mut kept = String::new();
        for ch in span.content.chars() {
            if skipped >= cols {
                kept.push(ch);
                continue;
            }
            let w = ch.width().unwrap_or(0);
            skipped += w;
            if skipped > cols {
                // Right half of a wide char is still visible.
                kept.push_str(&" ".repeat(skipped - cols));
            }
        }
        if !kept.is_empty() {
            out.push(Span::styled(kept, span.style));
        }
    }
    out
}

/// Split `spans` into rows at most `width` columns wide, keeping each
/// piece's style. Breaks between characters (no word wrap), so code and
/// logs keep every column; a wide char that doesn't fit moves to the next
/// row. Always returns at least one (possibly empty) row.
pub fn wrap_spans(spans: Vec<Span<'static>>, width: usize) -> Vec<Vec<Span<'static>>> {
    let width = width.max(1);
    let mut rows: Vec<Vec<Span<'static>>> = Vec::new();
    let mut row: Vec<Span<'static>> = Vec::new();
    let mut row_w = 0usize;
    for span in spans {
        let mut piece = String::new();
        for ch in span.content.chars() {
            let w = ch.width().unwrap_or(0);
            if w > 0 && row_w + w > width && row_w > 0 {
                if !piece.is_empty() {
                    row.push(Span::styled(std::mem::take(&mut piece), span.style));
                }
                rows.push(std::mem::take(&mut row));
                row_w = 0;
            }
            piece.push(ch);
            row_w += w;
        }
        if !piece.is_empty() {
            row.push(Span::styled(piece, span.style));
        }
    }
    rows.push(row);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(spans: &[Span]) -> String {
        spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn expands_tabs_to_stops() {
        assert_eq!(expand_tabs("a\tb", 4), "a   b");
        assert_eq!(expand_tabs("\tx", 4), "    x");
        assert_eq!(text(&parse_ansi_line("ab\tc")), "ab      c");
        // Escape sequences take no columns.
        assert_eq!(text(&parse_ansi_line("\x1b[31mab\x1b[0m\tc")), "ab      c");
    }

    #[test]
    fn plain_text_keeps_widget_color() {
        let spans = parse_ansi_line("hello");
        assert_eq!(spans[0].style.fg, None);
    }

    #[test]
    fn attributes_and_resets() {
        let spans = parse_ansi_line("\x1b[2;3mdim\x1b[22mitalic\x1b[23;4;7mur\x1b[0mplain");
        assert!(
            spans[0]
                .style
                .add_modifier
                .contains(Modifier::DIM | Modifier::ITALIC)
        );
        assert!(!spans[1].style.add_modifier.contains(Modifier::DIM));
        assert!(spans[1].style.add_modifier.contains(Modifier::ITALIC));
        assert!(
            spans[2]
                .style
                .add_modifier
                .contains(Modifier::UNDERLINED | Modifier::REVERSED)
        );
        assert!(!spans[2].style.add_modifier.contains(Modifier::ITALIC));
        assert_eq!(spans[3].style, Style::default());
    }

    #[test]
    fn bright_and_extended_colors() {
        let spans = parse_ansi_line("\x1b[91ma\x1b[38;5;200mb\x1b[38:2::1:2:3mc\x1b[102md");
        assert_eq!(spans[0].style.fg, Some(Color::LightRed));
        assert_eq!(spans[1].style.fg, Some(Color::Indexed(200)));
        assert_eq!(spans[2].style.fg, Some(Color::Rgb(1, 2, 3)));
        assert_eq!(spans[3].style.bg, Some(Color::LightGreen));
    }

    #[test]
    fn non_sgr_csi_is_dropped() {
        assert_eq!(text(&parse_ansi_line("\x1b[?25lhi\x1b[2K")), "hi");
    }

    #[test]
    fn wrap_splits_at_width_and_keeps_styles() {
        let spans = parse_ansi_line("abc\x1b[31mdefgh\x1b[0mij");
        let rows = wrap_spans(spans, 4);
        let texts: Vec<String> = rows.iter().map(|r| text(r)).collect();
        assert_eq!(texts, ["abcd", "efgh", "ij"]);
        assert_eq!(rows[1][0].style.fg, Some(Color::Red));
        assert_eq!(wrap_spans(Vec::new(), 4).len(), 1);
        // A wide char that doesn't fit moves to the next row.
        let rows = wrap_spans(parse_ansi_line("abc漢"), 4);
        let texts: Vec<String> = rows.iter().map(|r| text(r)).collect();
        assert_eq!(texts, ["abc", "漢"]);
    }

    #[test]
    fn skip_columns_scrolls_and_pads_split_wide_chars() {
        let spans = parse_ansi_line("ab\x1b[1mcdef");
        assert_eq!(text(&skip_columns(spans.clone(), 3)), "def");
        assert_eq!(text(&skip_columns(spans.clone(), 0)), "abcdef");
        assert_eq!(text(&skip_columns(spans, 10)), "");
        // Cutting through a 2-column char leaves a space for its right half.
        assert_eq!(text(&skip_columns(parse_ansi_line("a漢b"), 2)), " b");
        assert_eq!(spans_width(&parse_ansi_line("a漢b")), 4);
    }
}
