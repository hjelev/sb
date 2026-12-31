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
