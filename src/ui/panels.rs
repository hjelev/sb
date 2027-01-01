use crate::integration::rows::IntegrationRow;
use crate::ui::theme::{ThemeId, theme_spec};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    prelude::*,
    widgets::{Block, BorderType, Borders, Clear, Paragraph},
};
use unicode_width::UnicodeWidthStr;

/// Visible tabs of the tabbed overlay, each listing the screens it groups.
/// Screens keep their historical ids (what `App::panel_tab` stores):
/// 0 Help, 1 Search, 2 Bookmarks, 3 Remote Mounts, 4 Sorting,
/// 5 Integrations, 6 Themes, 7 Settings, 8 Shortcuts, 9 Plugins.
/// A tab grouping several screens shows the active one in its pill
/// (" View: Themes ") and switches between them with Left/Right.
pub(crate) const PANEL_TABS: &[(&str, &[u8])] = &[
    (" Search ", &[1]),
    (" Bookmarks ", &[2]),
    (" Remote Mounts ", &[3]),
    (" View ", &[6, 4]),
    (" Settings ", &[7]),
    (" Extensions ", &[9, 5]),
    (" Shortcuts ", &[8]),
    (" Help ", &[0]),
];

// Scroll indicators shown when the tab bar is wider than the available space.
const TAB_MORE_LEFT: &str = "‹";
const TAB_MORE_RIGHT: &str = "›";

/// Display name of a screen inside a grouped tab.
pub(crate) fn panel_screen_name(screen: u8) -> &'static str {
    match screen {
        4 => "Sorting",
        5 => "Integrations",
        6 => "Themes",
        9 => "Plugins",
        _ => "",
    }
}

/// Index into `PANEL_TABS` of the tab that contains `screen`.
pub(crate) fn tab_index_of_screen(screen: u8) -> usize {
    PANEL_TABS
        .iter()
        .position(|(_, screens)| screens.contains(&screen))
        .unwrap_or(0)
}

/// First screen of the next (or previous) tab, wrapping around: Tab/BackTab.
pub(crate) fn cycle_tab_screen(screen: u8, forward: bool) -> u8 {
    let n = PANEL_TABS.len();
    let i = tab_index_of_screen(screen);
    let next = if forward {
        (i + 1) % n
    } else {
        (i + n - 1) % n
    };
    PANEL_TABS[next].1[0]
}

/// Next (or previous) screen within the active tab's group, wrapping around:
/// Left/Right. `None` when the tab holds a single screen.
pub(crate) fn cycle_subtab_screen(screen: u8, forward: bool) -> Option<u8> {
    let screens = PANEL_TABS[tab_index_of_screen(screen)].1;
    if screens.len() < 2 {
        return None;
    }
    let n = screens.len();
    let j = screens.iter().position(|&s| s == screen).unwrap_or(0);
    let next = if forward {
        (j + 1) % n
    } else {
        (j + n - 1) % n
    };
    Some(screens[next])
}

/// Label of tab `index` (padded). The active grouped tab names its screen.
pub(crate) fn tab_label(index: usize, active_screen: u8) -> String {
    let (label, screens) = PANEL_TABS[index];
    if screens.len() > 1 && screens.contains(&active_screen) {
        format!(" {}: {} ", label.trim(), panel_screen_name(active_screen))
    } else {
        label.to_string()
    }
}

/// Rendered width of a single tab label (its full padded text).
pub(crate) fn tab_label_width(index: usize, active_screen: u8) -> usize {
    tab_label(index, active_screen).chars().count()
}

/// Decide which contiguous run of tabs is visible for the given `active` tab and
/// available title `avail` width. Returns `(lo, hi, more_left, more_right)` where
/// `lo..=hi` is the visible range (always including `active`) and the booleans
/// indicate hidden tabs beyond each edge (drawn as `‹` / `›`). When everything
/// fits, the full range is returned and no indicators are shown.
pub(crate) fn visible_tab_window(active_screen: u8, avail: usize) -> (usize, usize, bool, bool) {
    let n = PANEL_TABS.len();
    let active = tab_index_of_screen(active_screen);
    let width = |i: usize| tab_label_width(i, active_screen);

    let full: usize = (0..n).map(width).sum::<usize>() + n.saturating_sub(1);
    if full <= avail {
        return (0, n - 1, false, false);
    }

    // Brute-force the widest contiguous window containing `active` that fits.
    let mut best = (active, active);
    let mut best_count = 0usize;
    for lo in 0..=active {
        for hi in active..n {
            let mut w: usize = (lo..=hi).map(width).sum::<usize>() + (hi - lo);
            if lo > 0 {
                w += TAB_MORE_LEFT.chars().count();
            }
            if hi < n - 1 {
                w += TAB_MORE_RIGHT.chars().count();
            }
            if w <= avail && (hi - lo + 1) > best_count {
                best_count = hi - lo + 1;
                best = (lo, hi);
            }
        }
    }
    let (lo, hi) = best;
    (lo, hi, lo > 0, hi < n - 1)
}

pub fn panel_tab_bar_line(
    active: u8,
    theme_id: ThemeId,
    nerd_font: bool,
    avail_width: u16,
) -> Line<'static> {
    let spec = theme_spec(theme_id);
    let inactive_style = Style::default().fg(spec.text_dim);
    let sep_style = Style::default().fg(spec.divider);
    let indicator_style = Style::default()
        .fg(spec.divider)
        .add_modifier(Modifier::BOLD);
    let pill_bg = spec.divider;
    // Dividers are bright across all themes, so a dark foreground keeps the
    // active tab label readable on the pill.
    let pill_text = Style::default()
        .fg(Color::Rgb(20, 20, 20))
        .bg(pill_bg)
        .add_modifier(Modifier::BOLD);

    let (lo, hi, more_left, more_right) = visible_tab_window(active, avail_width as usize);
    let active_idx = tab_index_of_screen(active);

    let mut spans: Vec<Span<'static>> = Vec::new();
    if more_left {
        spans.push(Span::styled(TAB_MORE_LEFT, indicator_style));
    }
    for i in lo..=hi {
        let label = tab_label(i, active);
        if i > lo {
            spans.push(Span::styled("─", sep_style));
        }
        if i == active_idx {
            // Active tab: a rounded pill with the selected background. The cap
            // glyphs replace the label's existing padding spaces so the rendered
            // width is unchanged — keeping `panel_tab_hit_test` aligned.
            if round_ends(nerd_font) {
                let cap_style = Style::default().fg(pill_bg);
                spans.push(Span::styled(PILL_LEFT_CAP, cap_style));
                spans.push(Span::styled(label.trim().to_string(), pill_text));
                spans.push(Span::styled(PILL_RIGHT_CAP, cap_style));
            } else if crate::ui::palette::no_color() {
                spans.push(Span::styled(format!("[{}]", label.trim()), pill_text));
            } else {
                spans.push(Span::styled(label, pill_text));
            }
        } else {
            spans.push(Span::styled(label, inactive_style));
        }
    }
    if more_right {
        spans.push(Span::styled(TAB_MORE_RIGHT, indicator_style));
    }
    Line::from(spans)
}

/// Render a rounded overlay block with title and a close `x` button.
/// Returns the inner `Rect` for content placement.
pub(crate) fn render_overlay_block(
    f: &mut Frame,
    area: Rect,
    panel_tab: u8,
    theme_id: ThemeId,
    nerd_font: bool,
) -> Rect {
    use crate::ui::theme::theme_spec;
    let spec = theme_spec(theme_id);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(panel_tab_bar_line(
            panel_tab,
            theme_id,
            nerd_font,
            area.width.saturating_sub(3),
        ))
        .title_style(Style::default().fg(spec.text_normal))
        .style(Style::default().bg(spec.bg_panel).fg(spec.text_normal))
        .border_style(Style::default().fg(spec.divider));
    let inner = block.inner(area);
    f.render_widget(block, area);
    f.render_widget(
        Paragraph::new(Span::styled("x", Style::default().fg(spec.text_normal))),
        Rect::new(area.x + area.width.saturating_sub(2), area.y, 1, 1),
    );
    inner
}

/// Render a vertical scrollbar track into `sb_area` with the overlay-panel
/// colors (shared geometry lives in [`crate::ui::scrollbar`]).
pub(crate) fn render_scrollbar_track(
    f: &mut Frame,
    sb_area: Rect,
    total_rows: usize,
    visible_rows: usize,
    scroll_offset: usize,
    spec: &crate::ui::theme::ThemeSpec,
) {
    crate::ui::scrollbar::render_scrollbar_track(
        f,
        sb_area,
        total_rows,
        visible_rows,
        scroll_offset,
        spec.accent_primary,
        spec.divider,
    );
}

/// Clear `area` for a dialog, in the panel colors of the theme.
pub(crate) fn clear_for_dialog(f: &mut Frame, area: Rect, theme: &crate::ui::theme::ThemeSpec) {
    f.render_widget(Clear, area);
    let colors = Style::default().bg(theme.bg_panel).fg(theme.text_normal);
    f.render_widget(Block::default().style(colors), area);
}

/// Prepend a single space to each line (for left-padding inside overlay panels).
pub(crate) fn indent_lines<'a>(lines: &[Line<'a>]) -> Vec<Line<'a>> {
    lines
        .iter()
        .map(|line| {
            // Leave blank lines empty: ratatui's word wrapper (`trim: false`)
            // renders a whitespace-only line as two rows, which desyncs the
            // one-row-per-`Line` math (help logo placement, scroll bounds).
            if line.width() == 0 {
                return line.clone();
            }
            let mut spans: Vec<Span> = Vec::with_capacity(line.spans.len() + 1);
            spans.push(Span::raw(" "));
            spans.extend(line.spans.iter().cloned());
            Line::from(spans)
        })
        .collect()
}

/// Map a click at `relative_x` on the tab bar to the screen to open. Clicking
/// the active grouped tab cycles to its next screen; other tabs open their
/// first screen; chevrons open the first hidden tab beyond them.
pub fn panel_tab_hit_test(relative_x: u16, active: u8, avail_width: u16) -> Option<u8> {
    let (lo, hi, more_left, more_right) = visible_tab_window(active, avail_width as usize);
    let active_idx = tab_index_of_screen(active);
    let screen_for = |i: usize| -> u8 {
        if i == active_idx {
            cycle_subtab_screen(active, true).unwrap_or(active)
        } else {
            PANEL_TABS[i].1[0]
        }
    };

    let mut cursor = 0u16;

    // Clicking the left chevron scrolls by selecting the tab just before the window.
    if more_left {
        if relative_x == cursor {
            return Some(screen_for(lo - 1));
        }
        cursor = cursor.saturating_add(1);
    }

    for i in lo..=hi {
        if i > lo {
            if relative_x == cursor {
                return None;
            }
            cursor = cursor.saturating_add(1);
        }

        let width = tab_label_width(i, active) as u16;
        if relative_x >= cursor && relative_x < cursor.saturating_add(width) {
            return Some(screen_for(i));
        }
        cursor = cursor.saturating_add(width);
    }

    // Clicking the right chevron scrolls by selecting the tab just after the window.
    if more_right && relative_x == cursor {
        return Some(screen_for(hi + 1));
    }

    None
}

/// Powerline rounded caps used to render shortcut keys as pills.
const PILL_LEFT_CAP: &str = "\u{e0b6}";
const PILL_RIGHT_CAP: &str = "\u{e0b4}";

/// Darken a color toward black for the label pill background.
/// Named colors (e.g. the Original theme's `DarkGray`) fall back to a fixed
/// near-black so the label pill always reads darker than the key pill.
fn darken(color: Color, factor: f32) -> Color {
    match color {
        Color::Rgb(r, g, b) => Color::Rgb(
            (r as f32 * factor) as u8,
            (g as f32 * factor) as u8,
            (b as f32 * factor) as u8,
        ),
        _ => Color::Rgb(24, 24, 30),
    }
}

/// Whether to draw pills with round ends. These are glyphs of Nerd Fonts, and
/// mere half circles if there are no colors.
pub(crate) fn round_ends(nerd_font: bool) -> bool {
    nerd_font && !crate::ui::palette::no_color()
}

/// Spans for a single footer shortcut: a single two-tone pill. The key segment
/// (lighter `bg_selected`) flows straight into the darker label segment, sharing
/// one rounded outline — rounded caps only on the outer left/right ends. With
/// nerd fonts the ends are Powerline caps; without, it degrades to a square
/// two-tone background block, with a space between the two.
pub fn shortcut_spans(
    key: &str,
    description: &str,
    nerd_font: bool,
    spec: &crate::ui::theme::ThemeSpec,
) -> Vec<Span<'static>> {
    pill_spans(key, " ", description, round_ends(nerd_font), spec)
}

/// The position in the list, as a pill like those of the shortcuts.
pub(crate) fn counter_spans(
    position: &str,
    total: &str,
    nerd_font: bool,
    spec: &crate::ui::theme::ThemeSpec,
) -> Vec<Span<'static>> {
    pill_spans(position, "/", total, round_ends(nerd_font), spec)
}

/// `separator` is only needed for a pill that isn't `round`.
fn pill_spans(
    key: &str,
    separator: &str,
    label: &str,
    round: bool,
    spec: &crate::ui::theme::ThemeSpec,
) -> Vec<Span<'static>> {
    let key_bg = spec.bg_selected;
    let label_bg = if spec.is_light() {
        spec.bg_inactive_panel
    } else {
        darken(key_bg, 0.45)
    };
    let key_fg = spec.selection_fg();
    let label_fg = crate::ui::palette::fg_on(label_bg, spec.text_normal);
    let key_style = Style::default()
        .fg(key_fg)
        .bg(key_bg)
        .add_modifier(Modifier::BOLD);
    let label_style = Style::default().fg(label_fg).bg(label_bg);
    if !round {
        return vec![
            Span::styled(key.to_string(), key_style),
            Span::styled(format!("{separator}{label}"), label_style),
        ];
    }
    vec![
        // Outer left cap: gray rounding out of the footer background.
        Span::styled(PILL_LEFT_CAP, Style::default().fg(key_bg)),
        Span::styled(key.to_string(), key_style),
        // Junction cap: gray rounded edge drawn over the dark label background,
        // so the key segment appears to round into the darker area.
        Span::styled(PILL_RIGHT_CAP, Style::default().fg(key_bg).bg(label_bg)),
        Span::styled(label.to_string(), label_style),
        // Outer right cap: dark rounding back into the footer background.
        Span::styled(PILL_RIGHT_CAP, Style::default().fg(label_bg)),
    ]
}

/// Rendered display width of a shortcut produced by [`shortcut_spans`].
///
/// Compact: no inner padding. Nerd fonts add three rounded caps (left,
/// junction, right) around the key and label text; the square fallback is the
/// two text segments and a space.
pub fn shortcut_width(key: &str, description: &str, nerd_font: bool) -> usize {
    let extra = if round_ends(nerd_font) { 3 } else { 1 };
    key.width() + description.width() + extra
}

pub fn shortcut_footer_line(
    entries: &[(&'static str, &'static str)],
    theme_id: ThemeId,
    nerd_font: bool,
) -> Line<'static> {
    let spec = theme_spec(theme_id);
    let sep_style = Style::default().fg(spec.divider);
    let mut spans: Vec<Span<'static>> = vec![Span::raw(" ")];

    for (idx, (shortcut, description)) in entries.iter().enumerate() {
        if idx > 0 {
            spans.push(Span::styled("  ", sep_style));
        }
        spans.extend(shortcut_spans(shortcut, description, nerd_font, spec));
    }

    Line::from(spans)
}

/// Space between two shortcuts of a panel's footer.
const FOOTER_GAP: usize = 2;

/// The shortcuts that fit into `width` columns, in the given order. Those that
/// work in every panel give way first, except Esc, which always stays.
fn fit_footer_entries(
    entries: &[(&'static str, &'static str)],
    width: usize,
    nerd_font: bool,
) -> Vec<(&'static str, &'static str)> {
    let rank = |key: &str| match key {
        "Esc" => 0,
        "Tab" => 2,
        "↑↓" => 3,
        _ => 1,
    };
    let mut by_rank: Vec<usize> = (0..entries.len()).collect();
    by_rank.sort_by_key(|&i| rank(entries[i].0));
    // A leading space; the first shortcut has no gap before it.
    let mut room = (width + FOOTER_GAP).saturating_sub(1);
    let mut kept: Vec<usize> = Vec::new();
    for i in by_rank {
        let (key, label) = entries[i];
        let needed = FOOTER_GAP + shortcut_width(key, label, nerd_font);
        if needed <= room {
            room -= needed;
            kept.push(i);
        }
    }
    kept.sort_unstable();
    kept.into_iter().map(|i| entries[i]).collect()
}

/// Draw the shortcuts of a panel into its two-line footer, as far as they fit,
/// and note where they can be clicked.
pub fn render_shortcut_footer(
    f: &mut Frame,
    area: Rect,
    entries: &[(&'static str, &'static str)],
    theme_id: ThemeId,
    nerd_font: bool,
    zones: &mut Vec<(KeyEvent, u16, u16, u16)>,
) {
    let entries = fit_footer_entries(entries, area.width as usize, nerd_font);
    f.render_widget(
        Paragraph::new(vec![
            Line::from(""),
            shortcut_footer_line(&entries, theme_id, nerd_font),
        ]),
        area,
    );
    zones.extend(footer_shortcut_zones(&entries, area, nerd_font));
}

/// Map a footer key label (as shown in the pill) to the key event a click
/// should synthesize. Pure navigation labels like the arrow pair are not
/// actionable and return `None`; combined labels (e.g. "Enter/0-9",
/// "Enter/Space") map to their primary key.
pub(crate) fn footer_key_label_to_event(label: &str) -> Option<KeyEvent> {
    // Modifier-prefixed labels like "Ctrl+T". Crossterm delivers Ctrl+<letter>
    // as the lowercase char with the CONTROL modifier, so normalize to that.
    if let Some(rest) = label.strip_prefix("Ctrl+") {
        let mut chars = rest.chars();
        let c = chars.next()?;
        if chars.next().is_some() {
            return None;
        }
        return Some(KeyEvent::new(
            KeyCode::Char(c.to_ascii_lowercase()),
            KeyModifiers::CONTROL,
        ));
    }
    // Combined "X/Y" labels (e.g. "Enter/0-9", "Enter/→", "u/Delete") use the
    // first segment as the primary key. The lone "/" search key has no leading
    // segment, so fall back to the whole label in that case.
    let primary = match label.split('/').next() {
        Some(seg) if !seg.is_empty() => seg,
        _ => label,
    };
    let code = if primary == "Space" {
        KeyCode::Char(' ')
    } else if primary == "Tab" {
        KeyCode::Tab
    } else if primary == "Esc" {
        KeyCode::Esc
    } else if primary == "Enter" {
        KeyCode::Enter
    } else {
        let mut chars = primary.chars();
        let c = chars.next()?;
        if chars.next().is_some() {
            return None; // multi-char, non-keyword label (e.g. "↑↓", "Regex")
        }
        KeyCode::Char(c)
    };
    Some(KeyEvent::new(code, KeyModifiers::NONE))
}

/// Compute clickable hit-zones for a shortcut footer produced by
/// [`render_shortcut_footer`] when rendered into `footer_area`. The layout
/// mirrors [`shortcut_footer_line`]: a blank first row, then a leading space
/// followed by pills separated by two spaces. Each returned tuple is
/// `(event, x_start, x_end_exclusive, y)` in terminal cells.
pub fn footer_shortcut_zones(
    entries: &[(&'static str, &'static str)],
    footer_area: Rect,
    nerd_font: bool,
) -> Vec<(KeyEvent, u16, u16, u16)> {
    let y = footer_area.y + 1; // blank Line::from("") precedes the shortcut line
    let mut x = footer_area.x + 1; // leading Span::raw(" ")
    let mut zones = Vec::new();
    for (idx, (key, desc)) in entries.iter().enumerate() {
        if idx > 0 {
            x = x.saturating_add(2); // two-space separator between pills
        }
        let w = shortcut_width(key, desc, nerd_font) as u16;
        if let Some(event) = footer_key_label_to_event(key) {
            zones.push((event, x, x.saturating_add(w), y));
        }
        x = x.saturating_add(w);
    }
    zones
}

pub(crate) fn selector_edge_spans(
    is_selected: bool,
    spec: &crate::ui::theme::ThemeSpec,
    nerd_font: bool,
) -> (Span<'static>, Span<'static>) {
    if is_selected {
        if crate::ui::palette::no_color() {
            (Span::raw(">"), Span::raw(" "))
        } else if nerd_font {
            (
                Span::styled("", Style::default().fg(spec.bg_selected).bg(spec.bg_panel)),
                Span::styled("", Style::default().fg(spec.bg_selected).bg(spec.bg_panel)),
            )
        } else {
            (
                Span::styled(" ", Style::default().bg(spec.bg_selected)),
                Span::styled(" ", Style::default().bg(spec.bg_selected)),
            )
        }
    } else {
        (
            Span::styled(" ", Style::default().bg(spec.bg_panel)),
            Span::styled(" ", Style::default().bg(spec.bg_panel)),
        )
    }
}

/// Shared chrome for the tab-anchored overlays (integrations, sort): where the
/// overlay is anchored, which tab opened it, and the active theme / font mode.
#[derive(Clone, Copy)]
pub struct OverlayChrome {
    pub anchor: Rect,
    pub panel_tab: u8,
    pub theme_id: ThemeId,
    pub nerd_font: bool,
}

pub struct IntegrationsOverlayState<'a> {
    pub integrations: &'a [IntegrationRow],
    pub integration_selected: usize,
    pub search_active: bool,
    pub search_query: &'a str,
    pub show_icons: bool,
}

// Overlay renderers live in panels_overlays.rs; re-exported so `ui::panels::*` paths hold.
pub use super::panels_overlays::*;
