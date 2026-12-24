//! Structured-text previews rendered in-process: delimited files as an
//! aligned table, dense JSON re-indented. The external viewers for these
//! types (`csvlens`, `jnv`) are interactive only and can't feed the pane.

use std::fs;
use std::io::Read;
use std::path::Path;

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::App;
use crate::util::classify::has_ext;

/// Rows shown in a table preview, header included.
const TABLE_MAX_ROWS: usize = 220;
/// Bytes read from a delimited file; larger files show their first rows only.
const TABLE_MAX_BYTES: u64 = 4 * 1024 * 1024;
/// Widest a table column gets before its cells are cut with `…`.
const TABLE_MAX_COL_WIDTH: usize = 40;
/// Largest JSON file that is parsed for re-indenting.
const JSON_MAX_BYTES: u64 = 4 * 1024 * 1024;
/// A JSON file with a line longer than this counts as dense.
const JSON_DENSE_LINE: usize = 160;

/// Rows of a delimited file, of which only the first are kept.
struct Table {
    rows: Vec<Vec<String>>,
    total_rows: usize,
    /// The text ended inside a quoted field.
    unterminated: bool,
}

/// Splits RFC 4180 text: quoted fields may hold delimiters, newlines and
/// doubled quotes. Blank lines are skipped; at most `max_rows` rows are kept.
fn parse_delimited(text: &str, delim: char, max_rows: usize) -> Table {
    let mut table = Table {
        rows: Vec::new(),
        total_rows: 0,
        unterminated: false,
    };
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    // A quote only opens a quoted field at its start.
    let (mut quoted, mut was_quoted) = (false, false);
    let mut chars = text.chars().peekable();
    loop {
        let ch = chars.next();
        match ch {
            Some('"') if quoted => {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                }
            }
            Some(c) if quoted => field.push(c),
            Some('"') if field.is_empty() && !was_quoted => {
                quoted = true;
                was_quoted = true;
            }
            Some(c) if c == delim => {
                row.push(std::mem::take(&mut field));
                was_quoted = false;
            }
            Some('\r') if chars.peek() == Some(&'\n') => {}
            Some('\n') | None => {
                if !(row.is_empty() && field.is_empty() && !was_quoted) {
                    row.push(std::mem::take(&mut field));
                    table.total_rows += 1;
                    if table.rows.len() < max_rows {
                        table.rows.push(std::mem::take(&mut row));
                    } else {
                        row.clear();
                    }
                }
                was_quoted = false;
                if ch.is_none() {
                    table.unterminated = quoted;
                    return table;
                }
            }
            Some(c) => field.push(c),
        }
    }
}

/// The delimiter giving the most consistent split of the first rows, or None
/// when no candidate yields at least two columns.
fn sniff_delimiter(text: &str, candidates: &[char]) -> Option<char> {
    let sample: String = text.split_inclusive('\n').take(20).collect();
    let mut best: Option<(usize, usize, char)> = None;
    for &delim in candidates {
        let rows = parse_delimited(&sample, delim, 20).rows;
        let cols = rows.first().map_or(0, Vec::len);
        if cols < 2 {
            continue;
        }
        let consistent = rows.iter().filter(|r| r.len() == cols).count();
        if best.is_none_or(|(c, n, _)| (consistent, cols) > (c, n)) {
            best = Some((consistent, cols, delim));
        }
    }
    best.map(|(_, _, delim)| delim)
}

/// A cell as one printable line of at most `max` columns.
fn clean_cell(cell: &str, max: usize) -> String {
    let mut out = String::new();
    let mut width = 0;
    // Raw control characters would be read as terminal escapes further on.
    let flat = cell
        .trim()
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c });
    for ch in flat {
        let w = ch.width().unwrap_or(0);
        if width + w > max {
            while width + 1 > max {
                width -= out.pop().and_then(|c| c.width()).unwrap_or(0);
            }
            out.push('…');
            break;
        }
        out.push(ch);
        width += w;
    }
    out
}

fn is_number(cell: &str) -> bool {
    let digits = cell.trim_end_matches('%').replace([',', ' '], "");
    digits.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '+' | '.'))
        && digits.parse::<f64>().is_ok()
}

/// Aligned table lines: bold header, rule, rows; numeric columns to the right.
fn layout_table(rows: &[Vec<String>]) -> Vec<String> {
    let cells: Vec<Vec<String>> = rows
        .iter()
        .map(|r| {
            r.iter()
                .map(|c| clean_cell(c, TABLE_MAX_COL_WIDTH))
                .collect()
        })
        .collect();
    let cols = cells.iter().map(Vec::len).max().unwrap_or(0);
    let column = |i: usize| cells.iter().filter_map(move |r| r.get(i));
    let widths: Vec<usize> = (0..cols)
        .map(|i| column(i).map(|c| c.width()).max().unwrap_or(0).max(1))
        .collect();
    let numeric: Vec<bool> = (0..cols)
        .map(|i| {
            let mut body = column(i).skip(1).filter(|c| !c.is_empty()).peekable();
            body.peek().is_some() && body.all(|c| is_number(c))
        })
        .collect();

    let mut lines = Vec::with_capacity(cells.len() + 1);
    for (idx, row) in cells.iter().enumerate() {
        let mut line = String::new();
        for i in 0..cols {
            let cell = row.get(i).map(String::as_str).unwrap_or("");
            let pad = " ".repeat(widths[i] - cell.width());
            if i > 0 {
                line.push_str("\x1b[2m │ \x1b[22m");
            }
            let text = if numeric[i] {
                format!("{pad}{cell}")
            } else {
                format!("{cell}{pad}")
            };
            if idx == 0 {
                line.push_str(&format!("\x1b[1m{text}\x1b[22m"));
            } else {
                line.push_str(&text);
            }
        }
        lines.push(line);
        if idx == 0 {
            let rule: Vec<String> = widths.iter().map(|w| "─".repeat(*w)).collect();
            lines.push(format!("\x1b[2m{}\x1b[0m", rule.join("─┼─")));
        }
    }
    lines
}

/// Re-indents JSON by moving whitespace only: key order, duplicate keys and
/// number spelling stay as written. Expects valid input (one or more values).
fn indent_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    let mut depth = 0usize;
    let mut chars = text.chars().peekable();
    let newline = |out: &mut String, depth: usize| {
        out.push('\n');
        out.extend(std::iter::repeat_n("  ", depth));
    };
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                out.push('"');
                while let Some(c) = chars.next() {
                    out.push(c);
                    match c {
                        '\\' => out.extend(chars.next()),
                        '"' => break,
                        _ => {}
                    }
                }
            }
            '{' | '[' => {
                out.push(ch);
                while chars.next_if(|c| c.is_ascii_whitespace()).is_some() {}
                if let Some(close) = chars.next_if(|c| matches!(c, '}' | ']')) {
                    out.push(close);
                } else {
                    depth += 1;
                    newline(&mut out, depth);
                    continue;
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                newline(&mut out, depth);
                out.push(ch);
            }
            ',' => {
                out.push(',');
                newline(&mut out, depth);
                continue;
            }
            ':' => {
                out.push_str(": ");
                continue;
            }
            c if c.is_ascii_whitespace() => {
                // Between top-level values (JSON Lines) it separates records.
                if depth == 0 && !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                continue;
            }
            c => out.push(c),
        }
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// Indented form of a dense JSON text; None when it is already laid out over
/// lines or isn't valid JSON (e.g. JSONC comments), so it is shown as is.
fn indent_dense_json(text: &str, json_lines: bool) -> Option<String> {
    let text = text.trim_start_matches('\u{feff}').trim();
    let dense = text.lines().any(|l| l.chars().count() > JSON_DENSE_LINE)
        || (!json_lines && text.starts_with(['{', '[']) && !text.contains('\n'));
    if !dense {
        return None;
    }
    let mut values = serde_json::Deserializer::from_str(text).into_iter::<serde_json::Value>();
    values.all(|v| v.is_ok()).then(|| indent_json(text))
}

impl App {
    /// A delimited file as an aligned table plus a footer note; None when it
    /// doesn't look like one (single column, broken quoting, binary), so the
    /// caller shows it as plain text.
    pub(crate) fn render_table_preview(path: &Path) -> Option<(Vec<String>, String)> {
        let size = fs::metadata(path).ok()?.len();
        let mut bytes = Vec::new();
        fs::File::open(path)
            .ok()?
            .take(TABLE_MAX_BYTES)
            .read_to_end(&mut bytes)
            .ok()?;
        let partial = size > bytes.len() as u64;
        if partial {
            // Drop the line cut by the read limit.
            bytes.truncate(bytes.iter().rposition(|&b| b == b'\n')?);
        }
        if bytes.contains(&0) {
            return None;
        }
        let text = String::from_utf8_lossy(&bytes);
        let text = text.trim_start_matches('\u{feff}');
        let candidates: &[char] = if has_ext(path, &["tsv", "tab"]) {
            &['\t']
        } else if has_ext(path, &["psv"]) {
            &['|']
        } else if has_ext(path, &["ssv"]) {
            &[';', ' ']
        } else {
            &[',', ';', '\t', '|']
        };
        let delim = sniff_delimiter(text, candidates)?;
        let table = parse_delimited(text, delim, TABLE_MAX_ROWS);
        if table.unterminated && !partial {
            return None;
        }
        let mut lines = layout_table(&table.rows);
        let shown = table.rows.len();
        let cols = table.rows.iter().map(Vec::len).max().unwrap_or(0);
        // The header isn't counted as a row.
        let total = table.total_rows.saturating_sub(1);
        if partial {
            lines.push(Self::truncation_marker(&format!(
                "showing first {} rows",
                shown.saturating_sub(1)
            )));
        } else if table.total_rows > shown {
            lines.push(Self::truncation_marker(&format!(
                "showing first {} of {total} rows",
                shown.saturating_sub(1)
            )));
        }
        let more = if partial { "+" } else { "" };
        Some((lines, format!("table {total}{more}×{cols}")))
    }

    /// Indented copy of a dense JSON file, or None to show the file as is.
    pub(crate) fn indented_json(path: &Path) -> Option<String> {
        if fs::metadata(path).ok()?.len() > JSON_MAX_BYTES {
            return None;
        }
        let text = fs::read_to_string(path).ok()?;
        indent_dense_json(&text, has_ext(path, &["jsonl", "ndjson"]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_fields_hold_delimiters_newlines_and_quotes() {
        let t = parse_delimited("a,b\r\n\"x, y\",\"l1\nl2 \"\"q\"\"\"\n\n,\n", ',', 10);
        assert_eq!(
            t.rows,
            [vec!["a", "b"], vec!["x, y", "l1\nl2 \"q\""], vec!["", ""]]
        );
        assert!(!t.unterminated);
        assert!(parse_delimited("a,\"b\n", ',', 10).unterminated);
        let t = parse_delimited("a\nb\nc", ',', 2);
        assert_eq!((t.rows.len(), t.total_rows), (2, 3));
    }

    #[test]
    fn delimiter_is_sniffed() {
        let all = [',', ';', '\t', '|'];
        assert_eq!(sniff_delimiter("a;b\n1,5;2\n", &all), Some(';'));
        assert_eq!(sniff_delimiter("a,b\n\"x;y\",2\n", &all), Some(','));
        assert_eq!(sniff_delimiter("just text\n", &all), None);
    }

    #[test]
    fn cells_are_cut_and_sanitized() {
        assert_eq!(clean_cell("abcdef", 4), "abc…");
        assert_eq!(clean_cell("abcd", 4), "abcd");
        assert_eq!(clean_cell("漢字漢", 4), "漢…");
        assert_eq!(clean_cell("a\x1b[31mb\nc", 20), "a [31mb c");
    }

    #[test]
    fn columns_align_and_numbers_go_right() {
        let rows = parse_delimited("name,n\nx,5\nlong,1000\nshort\n", ',', 10).rows;
        let plain: Vec<String> = layout_table(&rows)
            .iter()
            .map(|l| {
                crate::ui::ansi::parse_ansi_line(l)
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect()
            })
            .collect();
        assert_eq!(
            plain,
            [
                "name  │    n",
                "──────┼─────",
                "x     │    5",
                "long  │ 1000",
                "short │     ",
            ]
        );
    }

    #[test]
    fn json_is_indented_without_changing_content() {
        let got = indent_dense_json(r#"{"b":1.0,"a":[1,{}, [ ]],"b":"x,{\"}"}"#, false).unwrap();
        assert_eq!(
            got,
            "{\n  \"b\": 1.0,\n  \"a\": [\n    1,\n    {},\n    []\n  ],\n  \"b\": \"x,{\\\"}\"\n}\n"
        );
    }

    #[test]
    fn json_left_alone_when_laid_out_or_invalid() {
        assert_eq!(indent_dense_json("{\n \"a\": 1\n}", false), None);
        assert_eq!(indent_dense_json("{\"a\":1} // note", false), None);
        assert_eq!(indent_dense_json("{\"a\":1}", true), None);
        let long = format!("{{\"a\":\"{}\"}}\n{{\"b\":2}}", "x".repeat(200));
        let got = indent_dense_json(&long, true).unwrap();
        assert!(got.ends_with("\"\n}\n{\n  \"b\": 2\n}\n"), "{got}");
    }
}
