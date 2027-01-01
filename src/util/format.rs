use chrono::{DateTime, Datelike, Local, NaiveDate};
use std::time::SystemTime;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Truncate `s` to at most `max_width` terminal columns, appending `…` when
/// anything was cut. Width-aware (CJK/emoji count as 2 columns); use this when
/// the result must fit a fixed-width cell. The single source of truth for the
/// clip-with-ellipsis logic previously reimplemented across the render code.
pub fn truncate_display_width(s: &str, max_width: usize) -> String {
    if max_width == 0 {
        return String::new();
    }
    let full_width = UnicodeWidthStr::width(s);
    if full_width <= max_width {
        return s.to_string();
    }
    if max_width == 1 {
        return "…".to_string();
    }
    let mut out = String::new();
    let mut used = 0usize;
    for ch in s.chars() {
        let ch_s = ch.to_string();
        let ch_width = UnicodeWidthStr::width(ch_s.as_str());
        if used + ch_width >= max_width {
            break;
        }
        out.push(ch);
        used += ch_width;
    }
    out.push('…');
    out
}

/// The part of a one-line text input to show in `width` columns so that the
/// cursor (a character index) stays in view, and the cursor's column in it.
pub fn input_view(text: &str, cursor: usize, width: usize) -> (String, u16) {
    let char_width = |c: char| UnicodeWidthChar::width(c).unwrap_or(0);
    let before = text.chars().take(cursor).collect::<Vec<char>>();
    let mut column: usize = before.iter().map(|&c| char_width(c)).sum();
    let mut skip = 0;
    while column >= width && skip < before.len() {
        column -= char_width(before[skip]);
        skip += 1;
    }
    let visible = text.chars().skip(skip).collect();
    (visible, u16::try_from(column).unwrap_or(u16::MAX))
}

/// Truncate `s` to at most `max` characters, appending `…` when anything was
/// cut. Char-count based — cheaper than [`truncate_display_width`] but only
/// correct for content that is effectively single-column.
pub fn truncate_with_ellipsis(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    if max == 0 {
        return String::new();
    }
    if max == 1 {
        return "…".to_string();
    }
    let mut out = String::new();
    for ch in s.chars().take(max - 1) {
        out.push(ch);
    }
    out.push('…');
    out
}

/// Shorten a path to `max_width` columns from its start, as its end tells more:
/// `…/webapp/src`. Cut between folders, unless the last one alone is too long.
pub fn truncate_path_start(path: &str, max_width: usize) -> String {
    if UnicodeWidthStr::width(path) <= max_width {
        return path.to_string();
    }
    let Some(room) = max_width.checked_sub(1) else {
        return String::new();
    };
    let fits = |&(start, _): &(usize, char)| UnicodeWidthStr::width(&path[start..]) <= room;
    let start = path
        .char_indices()
        .filter(|&(_, ch)| ch == '/')
        .find(fits)
        // A bare "/" at the end is no folder name.
        .filter(|&(start, _)| start + 1 < path.len())
        .or_else(|| path.char_indices().find(fits))
        .map_or(path.len(), |(start, _)| start);
    format!("…{}", &path[start..])
}

/// Byte ranges within a text, such as the matches of a search.
type Ranges = Vec<(usize, usize)>;

/// The parts of `ranges` within `from..to`, moved to start at `offset`.
pub fn project_ranges(ranges: &[(usize, usize)], from: usize, to: usize, offset: usize) -> Ranges {
    ranges
        .iter()
        .map(|&(start, end)| (start.max(from), end.min(to)))
        .filter(|(start, end)| start < end)
        .map(|(start, end)| (start - from + offset, end - from + offset))
        .collect()
}

/// [`truncate_path_start`] for a path with matches in it.
pub fn truncate_path_start_with_ranges(
    path: &str,
    ranges: &[(usize, usize)],
    max_width: usize,
) -> (String, Ranges) {
    let shown = truncate_path_start(path, max_width);
    if shown == path {
        return (shown, ranges.to_vec());
    }
    let mark = '…'.len_utf8().min(shown.len());
    let cut = path.len() - (shown.len() - mark);
    let ranges = project_ranges(ranges, cut, path.len(), mark);
    (shown, ranges)
}

/// Cut `text` to `max_width` columns so that the first of the matches `ranges`
/// is seen, with some of the text around it. `…` stands for what is left out.
pub fn excerpt_around_match(
    text: &str,
    ranges: &[(usize, usize)],
    max_width: usize,
) -> (String, Ranges) {
    if UnicodeWidthStr::width(text) <= max_width {
        return (text.to_string(), ranges.to_vec());
    }
    let char_width = |c: char| UnicodeWidthChar::width(c).unwrap_or(0);
    let width = |s: &str| s.chars().map(char_width).sum::<usize>();
    // Where the longest end of `s` that fits into `room` columns starts.
    let tail_start = |s: &str, room: usize| {
        let mut used = 0;
        s.char_indices()
            .rev()
            .take_while(|&(_, c)| {
                used += char_width(c);
                used <= room
            })
            .last()
            .map_or(s.len(), |(i, _)| i)
    };
    let (from, to) = ranges.first().copied().unwrap_or((0, 0));
    let start = if max_width < 3 || width(&text[..to]) < max_width {
        0
    } else {
        let lead = (max_width - 2).saturating_sub(width(&text[from..to])) / 2;
        // No further than needed to show the end of the text.
        tail_start(&text[..from], lead).min(tail_start(text, max_width - 1))
    };
    let mark = if start > 0 { "…" } else { "" };
    let shown = truncate_display_width(&text[start..], max_width - usize::from(start > 0));
    let end = if shown.len() == text.len() - start && text.ends_with(&shown) {
        text.len()
    } else {
        start + shown.len().saturating_sub('…'.len_utf8())
    };
    let ranges = project_ranges(ranges, start, end, mark.len());
    (format!("{mark}{shown}"), ranges)
}

/// Break `text` between words into lines of `width` columns. What does not fit
/// into `max_lines` is left out, with `…` in its place.
pub fn wrap_words(text: &str, width: usize, max_lines: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    for mut word in text.split_whitespace() {
        loop {
            let used = UnicodeWidthStr::width(line.as_str());
            let gap = usize::from(used > 0);
            if used + gap + UnicodeWidthStr::width(word) <= width {
                line.push_str(&" "[..gap]);
                line.push_str(word);
                break;
            }
            if used > 0 {
                lines.push(std::mem::take(&mut line));
                continue;
            }
            // Longer than a whole line, like many a path.
            let mut used = 0;
            let cut = word
                .char_indices()
                .find(|&(i, c)| {
                    used += UnicodeWidthChar::width(c).unwrap_or(0);
                    i > 0 && used > width
                })
                .map_or(word.len(), |(i, _)| i);
            lines.push(word[..cut].to_string());
            word = &word[cut..];
            if word.is_empty() {
                break;
            }
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
            *last = truncate_display_width(&format!("{last} …"), width);
        }
    }
    lines
}

/// Formats a `SystemTime` as `"YYYY-MM-DD HH:MM"` in local time.
pub fn format_mtime(t: SystemTime) -> String {
    DateTime::<Local>::from(t)
        .format("%Y-%m-%d %H:%M")
        .to_string()
}

/// A date for a narrow column, as exact as is of interest on the day `today`:
/// `18:48` for that day, `1 Jun` for its year, else `Jun 2024`.
pub fn format_date_short(date: DateTime<Local>, today: NaiveDate) -> String {
    let format = if date.date_naive() == today {
        "%H:%M"
    } else if date.year() == today.year() {
        "%-d %b"
    } else {
        "%b %Y"
    };
    date.format(format).to_string()
}

pub fn format_eta(total_seconds: u64) -> String {
    let mins = total_seconds / 60;
    let secs = total_seconds % 60;
    if mins > 0 {
        format!("{}m{:02}s", mins, secs)
    } else {
        format!("{}s", secs)
    }
}

/// Renders a textual progress bar of `width` characters: `#` for the filled
/// portion (`percent`% of `width`, rounded and clamped) and `-` for the rest.
///
/// Centralizes the identical bar-building used by the copy and archive progress
/// status lines.
pub fn progress_bar(percent: f64, width: usize) -> String {
    let filled = (((percent / 100.0) * width as f64).round() as usize).min(width);
    format!(
        "{}{}",
        "#".repeat(filled),
        "-".repeat(width.saturating_sub(filled))
    )
}

pub fn format_size(bytes: u64) -> String {
    let units = ["B", "K", "M", "G", "T"];
    let mut size = bytes as f64;
    let mut unit_idx = 0usize;
    while size >= 1024.0 && unit_idx < units.len() - 1 {
        size /= 1024.0;
        unit_idx += 1;
    }
    if unit_idx == 0 {
        format!("{}{}", bytes, units[unit_idx])
    } else if size >= 10.0 {
        format!("{:.0}{}", size, units[unit_idx])
    } else {
        format!("{:.1}{}", size, units[unit_idx])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_dates_are_as_exact_as_needed() {
        use chrono::TimeZone;
        let today = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        for ((year, month, day), text) in [
            ((2026, 12, 31), "18:48"),
            ((2026, 6, 1), "1 Jun"),
            ((2024, 9, 30), "Sep 2024"),
            ((2027, 1, 1), "Jan 2027"),
        ] {
            let date = Local.with_ymd_and_hms(year, month, day, 18, 48, 0).unwrap();
            assert_eq!(format_date_short(date, today), text);
        }
    }

    #[test]
    fn excerpts_show_the_first_match() {
        let text = format!("{}hello{}", "a".repeat(50), "b".repeat(50));
        for width in 7..110 {
            let (shown, ranges) = excerpt_around_match(&text, &[(50, 55)], width);
            assert!(UnicodeWidthStr::width(shown.as_str()) <= width, "{shown}");
            let (from, to) = ranges[0];
            assert_eq!(&shown[from..to], "hello", "{width}: {shown}");
        }
        // Text next to the match is shown up to the end, not cut early.
        let (shown, _) = excerpt_around_match("0123456789 hello", &[(11, 16)], 10);
        assert_eq!(shown, "…789 hello");
        // A match near the start needs no cut before it.
        let (shown, ranges) = excerpt_around_match("a hello and more", &[(2, 7)], 10);
        assert_eq!((shown.as_str(), ranges), ("a hello a…", vec![(2, 7)]));
        for width in 0..12 {
            let (shown, ranges) = excerpt_around_match("漢字漢字漢字", &[(6, 12)], width);
            assert!(UnicodeWidthStr::width(shown.as_str()) <= width);
            assert!(ranges.iter().all(|&(a, b)| shown.get(a..b).is_some()));
        }
    }

    #[test]
    fn matches_move_along_with_a_shortened_path() {
        let (shown, ranges) =
            truncate_path_start_with_ranges("projects/webapp/src/", &[(0, 3), (9, 12)], 13);
        assert_eq!(shown, "…/webapp/src/");
        assert_eq!(ranges.len(), 1);
        assert_eq!(&shown[ranges[0].0..ranges[0].1], "web");
    }

    #[test]
    fn words_wrap_and_say_when_text_is_missing() {
        assert_eq!(wrap_words("one two\nthree", 8, 3), ["one two", "three"]);
        assert_eq!(
            wrap_words("one two three four", 8, 2),
            ["one two", "three …"]
        );
        assert_eq!(
            wrap_words("/a/long/path x", 5, 9),
            ["/a/lo", "ng/pa", "th x"]
        );
        assert_eq!(wrap_words("漢字", 1, 9), ["漢", "字"]);
        assert!(wrap_words("one", 8, 0).is_empty() && wrap_words("", 8, 2).is_empty());
    }

    #[test]
    fn input_view_keeps_the_cursor_visible_in_display_columns() {
        assert_eq!(input_view("abc", 3, 10), ("abc".into(), 3));
        assert_eq!(input_view("漢字.txt", 2, 20), ("漢字.txt".into(), 4));
        // Scrolled so that the cursor behind the last character still fits.
        assert_eq!(input_view("abcdef", 6, 4), ("def".into(), 3));
        assert_eq!(input_view("漢字漢字", 4, 5), ("漢字".into(), 4));
        assert_eq!(input_view("abc", 3, 0), (String::new(), 0));
    }

    #[test]
    fn long_paths_keep_their_end() {
        let path = "~/projects/webapp/src";
        assert_eq!(truncate_path_start(path, 21), path);
        assert_eq!(truncate_path_start(path, 20), "…/webapp/src");
        assert_eq!(truncate_path_start(path, 11), "…/src");
        // Even the last folder is too long.
        assert_eq!(truncate_path_start(path, 4), "…src");
        assert_eq!(truncate_path_start("/漢字/漢字漢字/", 6), "…漢字/");
        assert_eq!(truncate_path_start(path, 1), "…");
        assert_eq!(truncate_path_start(path, 0), "");
    }

    #[test]
    fn test_progress_bar() {
        assert_eq!(progress_bar(0.0, 4), "----");
        assert_eq!(progress_bar(50.0, 4), "##--");
        assert_eq!(progress_bar(100.0, 4), "####");
        // Over 100% is clamped to the bar width.
        assert_eq!(progress_bar(150.0, 4), "####");
    }
}
