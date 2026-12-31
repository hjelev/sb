use ratatui::style::Color;

use super::list_temperature::blend;

pub(crate) fn permission_gradient_segments(
    perms_text: &str,
    perms_width: usize,
    light: bool,
) -> Vec<(String, Option<Color>)> {
    let left_pad = perms_width.saturating_sub(perms_text.chars().count());
    let chars: Vec<char> = perms_text.chars().collect();
    let steps = chars.len().saturating_sub(1).max(1) as f64;
    let (first, last) = if light {
        ([40, 40, 40], [140, 95, 40])
    } else {
        ([255, 255, 255], [196, 150, 96])
    };

    let mut segments: Vec<(String, Option<Color>)> = Vec::new();
    if left_pad > 0 {
        segments.push((" ".repeat(left_pad), None));
    }
    for (i, ch) in chars.iter().enumerate() {
        segments.push((ch.to_string(), Some(blend(first, last, i as f64 / steps))));
    }

    segments
}
