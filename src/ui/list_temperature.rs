use std::collections::HashMap;

use ratatui::style::Color;

/// The color `t` (0 to 1) of the way from `from` to `to`.
pub(crate) fn blend(from: [u8; 3], to: [u8; 3], t: f64) -> Color {
    let t = t.clamp(0.0, 1.0);
    let mix = |i: usize| (from[i] as f64 + (to[i] as f64 - from[i] as f64) * t).round() as u8;
    Color::Rgb(mix(0), mix(1), mix(2))
}

pub(crate) fn size_min_max_from_sizes<I>(sizes: I) -> Option<(u64, u64)>
where
    I: IntoIterator<Item = Option<u64>>,
{
    let mut min_size: Option<u64> = None;
    let mut max_size: u64 = 0;
    for size in sizes.into_iter().flatten() {
        min_size = Some(min_size.map_or(size, |current| current.min(size)));
        max_size = max_size.max(size);
    }
    min_size.map(|min| (min, max_size))
}

/// Green for the smallest size of the list, up to white for the largest; black
/// on a `light` background.
pub(crate) fn size_color_for(
    entry_bytes: Option<u64>,
    min_max: Option<(u64, u64)>,
    light: bool,
) -> Color {
    let shade_color = |t: f64| {
        if light {
            blend([0, 130, 0], [20, 20, 20], t)
        } else {
            blend([0, 255, 0], [255, 255, 255], t)
        }
    };

    match (min_max, entry_bytes) {
        (Some((min_size, max_size)), Some(bytes)) if max_size > min_size => {
            let min_log = (min_size as f64 + 1.0).ln();
            let max_log = (max_size as f64 + 1.0).ln();
            let entry_log = (bytes as f64 + 1.0).ln();
            let t = ((entry_log - min_log) / (max_log - min_log)).clamp(0.0, 1.0);
            shade_color(t)
        }
        (Some(_), Some(_)) => shade_color(0.0),
        _ => Color::Green,
    }
}

pub(crate) fn date_rank_map_from_unix<I>(timestamps: I) -> HashMap<u64, f64>
where
    I: IntoIterator<Item = Option<u64>>,
{
    let mut values: Vec<u64> = timestamps.into_iter().flatten().collect();
    values.sort_unstable();
    values.dedup();

    if values.len() <= 1 {
        values.into_iter().map(|ts| (ts, 1.0)).collect()
    } else {
        let denom = (values.len() - 1) as f64;
        values
            .into_iter()
            .enumerate()
            .map(|(idx, ts)| (ts, idx as f64 / denom))
            .collect()
    }
}

/// White for the newest item of the list, fading to blue for the oldest; from
/// black on a `light` background.
pub(crate) fn date_color_for(
    modified_unix: Option<u64>,
    rank_map: &HashMap<u64, f64>,
    light: bool,
) -> Color {
    let rank = modified_unix.and_then(|ts| rank_map.get(&ts).copied());
    let (old, new) = if light {
        ([60, 115, 145], [20, 20, 20])
    } else {
        ([116, 178, 205], [255, 255, 255])
    };
    blend(old, new, rank.unwrap_or(0.0))
}
