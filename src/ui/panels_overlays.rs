//! Overlay-panel renderers (integrations, help, bookmarks, sort, settings, shortcuts,
//! plugins, themes). Split from panels.rs; re-exported there so `ui::panels::*` paths hold.
use super::panels::*;
use crate::SortMode;
use crate::ui::palette::ensure_contrast;
use crate::ui::theme::{ThemeId, theme_spec, themes};
use crate::util::format::wrap_words;
use crossterm::event::KeyEvent;
use ratatui::{prelude::*, widgets::*};
use std::path::PathBuf;
use std::sync::OnceLock;
use unicode_width::UnicodeWidthStr;

pub fn render_integrations_overlay(
    f: &mut Frame,
    area: Rect,
    chrome: OverlayChrome,
    state: IntegrationsOverlayState,
    footer_zones: &mut Vec<(KeyEvent, u16, u16, u16)>,
) {
    let OverlayChrome {
        anchor: tab_overlay_anchor,
        panel_tab,
        theme_id,
        nerd_font,
    } = chrome;
    let IntegrationsOverlayState {
        integrations,
        integration_selected,
        search_active,
        search_query,
        show_icons,
    } = state;
    let spec = theme_spec(theme_id);
    let int_w = (area.width * 5 / 6).max(70).min(tab_overlay_anchor.width);
    let int_content_w = int_w.saturating_sub(2) as usize;
    let int_row_inner_w = int_content_w.saturating_sub(2);

    // The first line is either a blank spacer or the live search bar. Keeping it as
    // a single leading line preserves the row indexing used by mouse click handling.
    let first_line = if search_active {
        let query_icon = if show_icons && nerd_font {
            "\u{f002}"
        } else {
            "/"
        };
        Line::from(vec![
            Span::styled(
                format!("  {}  ", query_icon),
                Style::default().fg(spec.key_label),
            ),
            Span::styled(
                search_query.to_string(),
                Style::default().fg(spec.text_normal),
            ),
            Span::styled("▏", Style::default().fg(spec.key_label)),
        ])
    } else {
        Line::from("")
    };
    let mut lines: Vec<Line> = vec![first_line];
    for (i, row) in integrations.iter().enumerate() {
        let is_selected = i == integration_selected;
        let is_enabled = matches!(
            row.state.as_str(),
            "[required]" | "[active]" | "[partial]" | "[on]"
        );
        let is_ok = row.required || (is_enabled && (row.available || row.partially_supported));
        let status_text = if is_ok {
            " ✓ ".to_string()
        } else {
            " ✕ ".to_string()
        };
        let status_style = if row.required || (is_enabled && row.available) {
            Style::default().fg(spec.success)
        } else if is_enabled && row.partially_supported {
            Style::default().fg(spec.warning)
        } else {
            Style::default().fg(spec.error)
        };
        let base_style = if is_selected {
            Style::default()
                .bg(spec.bg_selected)
                .fg(spec.selection_fg())
        } else {
            Style::default().fg(spec.text_normal)
        };
        let name_text = format!("  {:<12}", row.label);
        let state_text = format!(" {:<10}", row.state);
        let category_text = format!(" {:<9}", row.category);
        let purpose_text = format!(" {}", row.description);

        let name_span = Span::styled(name_text.clone(), base_style);
        let state_span = Span::styled(
            state_text.clone(),
            if row.required {
                base_style
            } else if !row.available && !row.partially_supported {
                base_style.fg(spec.error)
            } else if is_enabled && row.partially_supported {
                base_style.fg(spec.warning)
            } else if is_enabled {
                base_style.fg(spec.key_label)
            } else {
                base_style.fg(spec.text_dim)
            },
        );
        let category_span = Span::styled(category_text.clone(), base_style);
        let purpose_span = Span::styled(purpose_text.clone(), base_style);
        let (left_cap, right_cap) = selector_edge_spans(is_selected, spec, nerd_font);
        let mut spans = vec![
            left_cap,
            Span::styled(status_text.clone(), base_style.patch(status_style)),
            name_span,
            state_span,
            category_span,
            purpose_span,
        ];

        if is_selected {
            let used_w = UnicodeWidthStr::width(status_text.as_str())
                + UnicodeWidthStr::width(name_text.as_str())
                + UnicodeWidthStr::width(state_text.as_str())
                + UnicodeWidthStr::width(category_text.as_str())
                + UnicodeWidthStr::width(purpose_text.as_str());
            if int_row_inner_w > used_w {
                spans.push(Span::styled(
                    " ".repeat(int_row_inner_w - used_w),
                    base_style,
                ));
            }
        }

        spans.push(right_cap);

        lines.push(Line::from(spans));
    }
    let int_h = (lines.len() as u16 + 4).min(tab_overlay_anchor.height);
    let int_area = Rect::new(tab_overlay_anchor.x, tab_overlay_anchor.y, int_w, int_h);
    f.render_widget(Clear, int_area);
    let int_inner = render_overlay_block(f, int_area, panel_tab, theme_id, nerd_font);
    let int_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(2)])
        .split(int_inner);
    let visible_rows = int_chunks[0].height as usize;
    let total_rows = lines.len();
    let max_scroll = total_rows.saturating_sub(visible_rows);
    let selected_line = integration_selected + 1;
    let int_scroll = (selected_line + 1)
        .saturating_sub(visible_rows)
        .min(max_scroll);
    let can_draw_scrollbar = int_chunks[0].width > 2 && total_rows > visible_rows;

    f.render_widget(
        Paragraph::new(indent_lines(&lines)).scroll((int_scroll as u16, 0)),
        int_chunks[0],
    );
    if can_draw_scrollbar {
        let sb_area = Rect::new(
            int_area.x + int_area.width.saturating_sub(1),
            int_chunks[0].y,
            1,
            int_chunks[0].height,
        );
        render_scrollbar_track(f, sb_area, total_rows, visible_rows, int_scroll, spec);
    }
    let footer_entries: &[(&'static str, &'static str)] = &[
        ("↑↓", "navigate"),
        ("Space", "toggle"),
        ("Enter", "install missing"),
        ("/", "search"),
        ("←→", "plugins"),
        ("Tab", "switch tabs"),
        ("Esc", "close"),
    ];
    render_shortcut_footer(
        f,
        int_chunks[1],
        footer_entries,
        theme_id,
        nerd_font,
        footer_zones,
    );
}

const HELP_LOGO_BYTES: &[u8] = include_bytes!("../../docs/images/favicon.png");
static HELP_LOGO_RGBA: OnceLock<Option<(Vec<u8>, u32, u32)>> = OnceLock::new();

fn help_logo_rgba() -> Option<&'static (Vec<u8>, u32, u32)> {
    HELP_LOGO_RGBA
        .get_or_init(|| {
            image::load_from_memory(HELP_LOGO_BYTES).ok().map(|img| {
                let rgba = img.to_rgba8();
                let (w, h) = (rgba.width(), rgba.height());
                (rgba.into_raw(), w, h)
            })
        })
        .as_ref()
}

/// Alpha-blend the embedded logo's RGBA pixels against `bg` (the PNG has
/// transparent corners, so this avoids a black/white box around the glyph
/// when composited at low resolution or via Sixel, which has no alpha channel).
fn help_logo_rgb_blend(bg: Color) -> Option<(Vec<u8>, u32, u32)> {
    let (rgba, w, h) = help_logo_rgba()?;
    let (bg_r, bg_g, bg_b) = match bg {
        Color::Rgb(r, g, b) => (r, g, b),
        _ => (0, 0, 0),
    };
    let mut rgb = Vec::with_capacity(rgba.len() / 4 * 3);
    for px in rgba.as_chunks::<4>().0 {
        let af = px[3] as f32 / 255.0;
        rgb.push((px[0] as f32 * af + bg_r as f32 * (1.0 - af)).round() as u8);
        rgb.push((px[1] as f32 * af + bg_g as f32 * (1.0 - af)).round() as u8);
        rgb.push((px[2] as f32 * af + bg_b as f32 * (1.0 - af)).round() as u8);
    }
    Some((rgb, *w, *h))
}

/// Render the embedded logo as `cols`×`rows` halfblock terminal cells (fallback
/// path for terminals without a native image protocol).
fn help_logo_lines(cols: u16, rows: u16, bg: Color) -> Vec<Line<'static>> {
    if cols == 0 || rows == 0 {
        return Vec::new();
    }
    let Some((rgb, w, h)) = help_logo_rgb_blend(bg) else {
        return Vec::new();
    };
    crate::App::halfblock_lines(&rgb, w, h, cols, rows)
}

/// Raw PNG bytes + native pixel dimensions of the embedded logo, for Kitty/iTerm2
/// transmission (these protocols composite PNG alpha themselves, so no pre-blend
/// is needed — unlike the halfblock/Sixel paths).
pub(crate) fn help_logo_png_bytes_and_dims() -> Option<(&'static [u8], u32, u32)> {
    let (_, w, h) = help_logo_rgba()?;
    Some((HELP_LOGO_BYTES, *w, *h))
}

/// Full-resolution RGB pixels of the embedded logo, alpha-blended against `bg`,
/// for Sixel transmission (Sixel has no alpha channel).
pub(crate) fn help_logo_rgb_for_sixel(bg: Color) -> Option<(Vec<u8>, u32, u32)> {
    help_logo_rgb_blend(bg)
}

// Plain render inputs; bundling them into a one-off struct would only move the list.
#[allow(clippy::too_many_arguments)]
pub fn render_help_overlay(
    f: &mut Frame,
    tab_overlay_anchor: Rect,
    panel_tab: u8,
    theme_id: ThemeId,
    help_scroll_offset: u16,
    nerd_font: bool,
    keymap: &crate::util::keymap::KeyMap,
    footer_zones: &mut Vec<(KeyEvent, u16, u16, u16)>,
) -> (u16, u16, Option<Rect>) {
    let spec = theme_spec(theme_id);
    let help_w = tab_overlay_anchor.width;
    let inner_w = help_w.saturating_sub(4) as usize;
    let shortcut_w = inner_w.clamp(10, 18);
    let section_style = Style::default()
        .fg(spec.overlay_section)
        .add_modifier(Modifier::BOLD);
    let shortcut_style = Style::default()
        .fg(spec.key_label)
        .add_modifier(Modifier::BOLD);
    let desc_style = Style::default().fg(spec.text_normal);

    let config_path = {
        let base = std::env::var("XDG_CONFIG_HOME")
            .ok()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var("HOME")
                    .ok()
                    .map(|h| PathBuf::from(h).join(".config"))
            })
            .unwrap_or_else(|| PathBuf::from(".config"));
        base.join("sb").join("config")
    };

    let title_style = Style::default()
        .fg(spec.text_normal)
        .add_modifier(Modifier::BOLD);
    let subtitle_style = Style::default().fg(spec.text_dim);

    let title_text = format!("Shell Buddy  v{}", env!("CARGO_PKG_VERSION"));
    let subtitle_text = config_path.display().to_string();
    let title_line = Line::from(Span::styled(title_text.clone(), title_style));
    let subtitle_line = Line::from(Span::styled(subtitle_text.clone(), subtitle_style));

    // The title/subtitle rows are always `lines[LOGO_TITLE_IDX]` /
    // `lines[LOGO_SUBTITLE_IDX]` below — used both to embed the logo and to
    // compute where it lands on screen for native-protocol overlay placement.
    const LOGO_TITLE_IDX: usize = 1;
    const LOGO_SUBTITLE_IDX: usize = 2;
    // favicon.png is square (1:1); at 2 text rows (4 pixel rows in halfblock
    // terms) that fits in 4 columns without letterboxing.
    const LOGO_COLS: u16 = 4;
    const LOGO_ROWS: u16 = 2;

    let mut lines: Vec<Line> = vec![
        Line::from(""),
        title_line,
        subtitle_line,
        Line::from(""),
        Line::from(vec![
            Span::styled(
                format!("{:<width$}", "Shortcut", width = shortcut_w),
                Style::default()
                    .fg(spec.text_dim)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "Description",
                Style::default()
                    .fg(spec.text_dim)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
    ];

    // Key labels for rebindable commands come from the active keymap so the
    // Help panel stays truthful after shortcuts are customized; structural
    // keys (arrows, Enter, Tab, ...) are fixed and stay literal.
    use crate::util::keymap::Action;
    let k = |a: Action| keymap.label_for(a);
    let sections: [(&str, Vec<(String, String)>); 5] = [
        (
            "Navigation & View",
            vec![
                ("Up / Down".to_string(), "Move selection".to_string()),
                (
                    "PgUp / PgDn".to_string(),
                    "Jump by visible page".to_string(),
                ),
                (
                    "Home / End".to_string(),
                    "Jump to first or last item".to_string(),
                ),
                (
                    "Enter / Right".to_string(),
                    "Open folder/file or preview".to_string(),
                ),
                (
                    "Left / Bksps".to_string(),
                    "Go to parent folder".to_string(),
                ),
                (
                    "Mouse Click".to_string(),
                    "L: Select (again: menu) | Double L: Open | R: Parent folder".to_string(),
                ),
                (
                    "Ctrl/Shift+Click".to_string(),
                    "Mark item | Mark all up to it (or Alt+Click)".to_string(),
                ),
                (
                    format!("Tab / {}", k(Action::GoHome)),
                    "Edit path (split views: next pane) | Go home".to_string(),
                ),
                (
                    format!(
                        "{} / {}",
                        k(Action::TogglePreview),
                        k(Action::ToggleFolderSizes)
                    ),
                    "Switch view | Toggle folder size calc".to_string(),
                ),
                (
                    k(Action::TogglePreviewWrap),
                    "Preview: toggle line wrap".to_string(),
                ),
                (
                    format!("{} / {}", k(Action::SplitLeft), k(Action::SplitRight)),
                    "Split views: move the border".to_string(),
                ),
                (
                    "Shift+Left/Right".to_string(),
                    "Preview: scroll sideways (plain arrows when focused)".to_string(),
                ),
                (k(Action::SortMenu), "Open sorting menu".to_string()),
                (k(Action::ToggleHidden), "Toggle hidden files".to_string()),
            ],
        ),
        (
            "Selection & Metadata",
            vec![
                (
                    "Space / Ins".to_string(),
                    "Toggle mark for selected item".to_string(),
                ),
                (
                    k(Action::MarkAll),
                    "Toggle all marks in directory".to_string(),
                ),
                (
                    k(Action::NoteEdit),
                    "Add/edit note for selected item".to_string(),
                ),
                (
                    k(Action::CopyPaths),
                    "Copy full path(s) to system clipboard".to_string(),
                ),
                (
                    k(Action::EditClipboard),
                    "Edit system clipboard via temp file".to_string(),
                ),
            ],
        ),
        (
            "File Operations",
            vec![
                (k(Action::NewFile), "New 'file' or '/folder'".to_string()),
                (
                    format!("{} / F5", k(Action::Copy)),
                    "Copy marked to app clipboard".to_string(),
                ),
                (
                    format!("{} / {}", k(Action::Paste), k(Action::Move)),
                    "Paste / Move clipboard to folder".to_string(),
                ),
                (
                    format!("{} / F2", k(Action::Rename)),
                    "Rename or bulk rename".to_string(),
                ),
                (
                    format!("{} / F4", k(Action::Edit)),
                    "Edit file (or rename folder)".to_string(),
                ),
                (
                    format!("{} / Del", k(Action::Delete)),
                    "Delete selected item(s), or move them to the trash".to_string(),
                ),
                (k(Action::ToggleExec), "Toggle executable flag".to_string()),
                (k(Action::Zip), "Create or extract archive".to_string()),
                (
                    k(Action::OpenDefault),
                    "Open with default GUI app".to_string(),
                ),
                (k(Action::AgeProtect), "protect file with age".to_string()),
                (k(Action::ViewFile), "View file in pager".to_string()),
            ],
        ),
        (
            "Search & External",
            vec![
                (
                    format!("{} / {}", k(Action::FzfFind), k(Action::Grep)),
                    "Fuzzy search | Content search".to_string(),
                ),
                (
                    k(Action::FolderFilter),
                    "Filter folder by name/regex (↓ list, ↑ box, Esc clear)".to_string(),
                ),
                (
                    k(Action::Download),
                    "Download URL (prompt: Ctrl+V or right-click pastes from system clipboard)"
                        .to_string(),
                ),
                (
                    k(Action::RemoteMounts),
                    "Open SSH/rclone mount picker".to_string(),
                ),
                (
                    k(Action::DeltaCompare),
                    "Delta compare (marked vs cursor)".to_string(),
                ),
                (
                    format!("{} / {}", k(Action::SplitLess), k(Action::SplitEditor)),
                    "Split shell (L) + preview/edit (R)".to_string(),
                ),
                (
                    k(Action::Integrations),
                    "Open integrations panel".to_string(),
                ),
                (k(Action::Themes), "Open themes panel".to_string()),
                (
                    format!("{} / 0-9", k(Action::Bookmarks)),
                    "Open bookmarks | Jump to bookmark".to_string(),
                ),
            ],
        ),
        (
            "System & Git",
            vec![
                (
                    k(Action::GitCommit),
                    "Git: Commit + Push (dirty repos, built-in)".to_string(),
                ),
                (
                    "Ctrl+g".to_string(),
                    "Git: Commit + Push (external 'git-commit' plugin, if installed)".to_string(),
                ),
                (k(Action::GitLog), "Git: View pretty log graph".to_string()),
                (
                    k(Action::DropShell),
                    "Drop to shell in current directory".to_string(),
                ),
                (k(Action::TodoFile), "Open ~/.todo in $EDITOR".to_string()),
                (k(Action::CommandInput), "Run shell command".to_string()),
                (k(Action::Help), "Open this help screen".to_string()),
                (
                    format!("{} / Esc", k(Action::Quit)),
                    "Quit Shell Buddy".to_string(),
                ),
                (
                    k(Action::Organize),
                    "AI: organize current folder".to_string(),
                ),
            ],
        ),
    ];
    for (section_title, rows) in sections {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            section_title.to_string(),
            section_style,
        )));
        for (shortcut, description) in rows {
            lines.push(Line::from(vec![
                Span::styled(
                    format!("{:<width$}", shortcut, width = shortcut_w),
                    shortcut_style,
                ),
                Span::styled(description, desc_style),
            ]));
        }
    }

    let desired_h = (lines.len() as u16 + 4).max(18);
    let help_h = desired_h.min(tab_overlay_anchor.height);
    let help_area = Rect::new(tab_overlay_anchor.x, tab_overlay_anchor.y, help_w, help_h);
    f.render_widget(Clear, help_area);

    let help_inner = render_overlay_block(f, help_area, panel_tab, theme_id, nerd_font);
    let help_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(2)])
        .split(help_inner);
    let help_content_area = help_chunks[0];
    let help_footer_area = help_chunks[1];

    let needs_scroll = lines.len() > help_content_area.height as usize;
    let can_draw_scrollbar = help_content_area.width > 2 && needs_scroll;
    let help_text_area = help_content_area;

    let visible_lines = help_text_area.height as usize;
    let total_lines = lines.len();
    let max_scroll = total_lines.saturating_sub(visible_lines);
    let max_offset = max_scroll as u16;
    let clamped_offset = (help_scroll_offset as usize).min(max_scroll) as u16;

    // The title/subtitle rows only sit at a known, stable screen position when
    // unscrolled (offset 0); once the list scrolls, those logical lines move
    // off-screen and `indent_lines`' single-row-per-`Line` assumption (no wrap)
    // must hold for the math below, so also require both rows fit unwrapped.
    let indent_w = 1usize;
    let needed_w = indent_w
        + LOGO_COLS as usize
        + 1
        + UnicodeWidthStr::width(title_text.as_str())
            .max(UnicodeWidthStr::width(subtitle_text.as_str()));
    let logo_rows_visible = clamped_offset == 0
        && help_text_area.height as usize > LOGO_SUBTITLE_IDX
        && needed_w <= help_text_area.width as usize;

    let native_protocol = crate::App::terminal_image_protocol().0;
    let native_supported = logo_rows_visible
        && matches!(
            native_protocol,
            crate::integration::probe::TerminalImageProtocol::Kitty
                | crate::integration::probe::TerminalImageProtocol::Iterm2Inline
                | crate::integration::probe::TerminalImageProtocol::Sixel
        )
        && help_logo_rgba().is_some();

    let logo_native_area = if native_supported {
        // Leave a blank hole the width of the logo; the real pixels are drawn
        // via the native protocol after ratatui's frame is flushed.
        let hole = Span::raw(" ".repeat(LOGO_COLS as usize));
        lines[LOGO_TITLE_IDX] = Line::from(vec![
            hole.clone(),
            Span::raw(" "),
            Span::styled(title_text.clone(), title_style),
        ]);
        lines[LOGO_SUBTITLE_IDX] = Line::from(vec![
            hole,
            Span::raw(" "),
            Span::styled(subtitle_text.clone(), subtitle_style),
        ]);
        Some(Rect::new(
            help_text_area.x + indent_w as u16,
            help_text_area.y + LOGO_TITLE_IDX as u16,
            LOGO_COLS,
            LOGO_ROWS,
        ))
    } else {
        if logo_rows_visible {
            let logo_lines = help_logo_lines(LOGO_COLS, LOGO_ROWS, spec.bg_panel);
            if logo_lines.len() == 2 {
                let mut top: Vec<Span> = logo_lines[0].spans.clone();
                top.push(Span::raw(" "));
                top.push(Span::styled(title_text.clone(), title_style));
                let mut bottom: Vec<Span> = logo_lines[1].spans.clone();
                bottom.push(Span::raw(" "));
                bottom.push(Span::styled(subtitle_text.clone(), subtitle_style));
                lines[LOGO_TITLE_IDX] = Line::from(top);
                lines[LOGO_SUBTITLE_IDX] = Line::from(bottom);
            }
        }
        None
    };

    f.render_widget(
        Paragraph::new(indent_lines(&lines))
            .wrap(Wrap { trim: false })
            .scroll((clamped_offset, 0)),
        help_text_area,
    );
    if can_draw_scrollbar {
        let sb_area = Rect::new(
            help_area.x + help_area.width.saturating_sub(1),
            help_content_area.y,
            1,
            help_content_area.height,
        );
        render_scrollbar_track(
            f,
            sb_area,
            total_lines,
            visible_lines,
            clamped_offset as usize,
            spec,
        );
    }
    let footer_entries: &[(&'static str, &'static str)] = &[
        ("↑↓", "navigate"),
        ("Tab", "switch tabs"),
        ("c", "open config"),
        ("Esc", "close"),
    ];
    render_shortcut_footer(
        f,
        help_footer_area,
        footer_entries,
        theme_id,
        nerd_font,
        footer_zones,
    );

    (max_offset, clamped_offset, logo_native_area)
}

pub fn render_bookmarks_overlay(
    f: &mut Frame,
    chrome: OverlayChrome,
    bookmarks: &[(usize, Option<PathBuf>)],
    bookmark_selected: usize,
    footer_zones: &mut Vec<(KeyEvent, u16, u16, u16)>,
) {
    let OverlayChrome {
        anchor: tab_overlay_anchor,
        panel_tab,
        theme_id,
        nerd_font,
    } = chrome;
    let spec = theme_spec(theme_id);
    let mut lines: Vec<Line> = vec![Line::from("")];
    let bm_w = tab_overlay_anchor.width;
    let bm_content_w = bm_w.saturating_sub(2) as usize;
    let bm_row_inner_w = bm_content_w.saturating_sub(2);
    for (row_idx, (i, path)) in bookmarks.iter().enumerate() {
        let is_selected = row_idx == bookmark_selected;
        let base_style = if is_selected {
            Style::default()
                .bg(spec.bg_selected)
                .fg(spec.selection_fg())
        } else {
            Style::default()
        };

        let (label, style) = match path {
            Some(p) => (
                format!(" [{}]  {}", i, p.display()),
                Style::default().fg(spec.success).patch(base_style),
            ),
            None => (
                format!(" [{}]  (not set)", i),
                Style::default().fg(spec.text_dim).patch(base_style),
            ),
        };

        let padded_label = if is_selected {
            let used_w = UnicodeWidthStr::width(label.as_str());
            if bm_row_inner_w > used_w {
                format!("{}{}", label, " ".repeat(bm_row_inner_w - used_w))
            } else {
                label
            }
        } else {
            label
        };
        let (left_cap, right_cap) = selector_edge_spans(is_selected, spec, nerd_font);
        lines.push(Line::from(vec![
            left_cap,
            Span::styled(padded_label, style),
            right_cap,
        ]));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        " Add to your shell config to set bookmarks:",
        Style::default().fg(spec.warning),
    )));
    lines.push(Line::from(Span::styled(
        "  export SB_BOOKMARK_1=\"$HOME/.config\"",
        Style::default().fg(spec.text_dim),
    )));
    lines.push(Line::from(Span::styled(
        "  export SB_BOOKMARK_2=\"/var/log\"",
        Style::default().fg(spec.text_dim),
    )));
    let bm_h = (lines.len() as u16 + 4)
        .max(17)
        .min(tab_overlay_anchor.height);
    let bm_area = Rect::new(tab_overlay_anchor.x, tab_overlay_anchor.y, bm_w, bm_h);
    f.render_widget(Clear, bm_area);
    let bm_inner = render_overlay_block(f, bm_area, panel_tab, theme_id, nerd_font);
    let bm_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(2)])
        .split(bm_inner);
    f.render_widget(Paragraph::new(lines), bm_chunks[0]);
    let footer_entries: &[(&'static str, &'static str)] = &[
        ("↑↓", "navigate"),
        ("Enter/0-9", "jump"),
        ("d", "delete"),
        ("Tab", "switch tabs"),
        ("Esc", "close"),
    ];
    render_shortcut_footer(
        f,
        bm_chunks[1],
        footer_entries,
        theme_id,
        nerd_font,
        footer_zones,
    );
}

pub fn render_sort_overlay(
    f: &mut Frame,
    chrome: OverlayChrome,
    options: &[SortMode],
    sort_menu_selected: usize,
    current_sort_mode: SortMode,
    footer_zones: &mut Vec<(KeyEvent, u16, u16, u16)>,
) {
    let OverlayChrome {
        anchor: tab_overlay_anchor,
        panel_tab,
        theme_id,
        nerd_font: nerd_font_active,
    } = chrome;
    let spec = theme_spec(theme_id);
    let sort_w = tab_overlay_anchor.width;
    let sort_content_w = sort_w.saturating_sub(2) as usize;
    let sort_row_inner_w = sort_content_w.saturating_sub(2);
    let mut lines: Vec<Line> = vec![Line::from("")];
    for (idx, mode) in options.iter().enumerate() {
        let is_selected = idx == sort_menu_selected;
        let is_current = *mode == current_sort_mode;
        let (nerd_icon, fallback_icon) = match mode {
            SortMode::NameAsc => ("\u{f15d}", "[A-Z]"),
            SortMode::NameDesc => ("\u{f15e}", "[Z-A]"),
            SortMode::ExtensionAsc => ("\u{f1c9}", "[EXT]"),
            SortMode::SizeAsc => ("\u{f161}", "[SZ+]"),
            SortMode::SizeDesc => ("\u{f160}", "[SZ-]"),
            SortMode::ModifiedNewest => ("\u{f017}", "[NEW]"),
            SortMode::ModifiedOldest => ("\u{f1da}", "[OLD]"),
        };
        let sort_icon = if nerd_font_active {
            nerd_icon
        } else {
            fallback_icon
        };
        let row_text = format!(" {}  {}", sort_icon, mode.label());
        let row_text = if is_selected {
            let used_w = UnicodeWidthStr::width(row_text.as_str());
            if sort_row_inner_w > used_w {
                format!("{}{}", row_text, " ".repeat(sort_row_inner_w - used_w))
            } else {
                row_text
            }
        } else {
            row_text
        };
        let style = if is_selected {
            Style::default()
                .bg(spec.bg_selected)
                .fg(spec.selection_fg())
        } else if is_current {
            Style::default().fg(spec.warning)
        } else {
            Style::default().fg(spec.text_normal)
        };
        let (left_cap, right_cap) = selector_edge_spans(is_selected, spec, nerd_font_active);
        lines.push(Line::from(vec![
            left_cap,
            Span::styled(row_text, style),
            right_cap,
        ]));
    }

    let sort_h = (lines.len() as u16 + 4)
        .max(10)
        .min(tab_overlay_anchor.height);
    let sort_area = Rect::new(tab_overlay_anchor.x, tab_overlay_anchor.y, sort_w, sort_h);
    f.render_widget(Clear, sort_area);
    let sort_inner = render_overlay_block(f, sort_area, panel_tab, theme_id, nerd_font_active);
    let sort_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(2)])
        .split(sort_inner);
    f.render_widget(Paragraph::new(lines), sort_chunks[0]);
    let footer_entries: &[(&'static str, &'static str)] = &[
        ("↑↓", "navigate"),
        ("Enter", "apply"),
        ("←→", "themes"),
        ("Tab", "switch tabs"),
        ("Esc", "close"),
    ];
    render_shortcut_footer(
        f,
        sort_chunks[1],
        footer_entries,
        theme_id,
        nerd_font_active,
        footer_zones,
    );
}

/// Validation indicator shown at the end of a Settings row (used for the API
/// key: ✓ when the provider accepted it, ✗ when rejected, … while checking).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SettingsRowStatus {
    None,
    Checking,
    Valid,
    Invalid,
}

/// One editable/selectable row in the Settings panel.
pub struct SettingsRow<'a> {
    pub label: &'a str,
    pub value: &'a str,
    /// When true, the value is rendered dim (e.g. a placeholder / fallback hint).
    pub dim_value: bool,
    /// Optional validation glyph rendered at the right edge of the row.
    pub status: SettingsRowStatus,
}

/// What the rows of the Settings panel are about, and how many there are on it.
const SETTINGS_SECTIONS: [(&str, usize); 2] = [
    (
        "AI commit messages — press Ctrl+G in the commit prompt (G) to generate.",
        crate::app_ai::AI_SETTINGS_ROWS,
    ),
    (
        "Places view — what its sidebar lists.",
        crate::PlacesGroup::ALL.len(),
    ),
];

pub(crate) const SETTINGS_ROWS: usize = SETTINGS_SECTIONS[0].1 + SETTINGS_SECTIONS[1].1;

/// The line of a row: each section starts with a blank, its heading and a blank.
pub(crate) fn settings_line(row: usize) -> usize {
    let first_rows = [0, SETTINGS_SECTIONS[0].1];
    let sections = first_rows.iter().filter(|&&first| first <= row).count();
    row + 3 * sections
}

pub(crate) fn settings_layout(anchor: Rect, selected: usize) -> ListLayout {
    let lines = settings_line(SETTINGS_ROWS - 1) + 1;
    ListLayout::new(anchor, lines + 4, lines, settings_line(selected), 0)
}

/// Render the Settings panel. Mirrors [`render_sort_overlay`]: a list of rows
/// with the selected one highlighted, the shared tab-bar chrome, and a shortcut
/// footer. `rows` are those of all sections.
pub fn render_settings_overlay(
    f: &mut Frame,
    chrome: OverlayChrome,
    rows: &[SettingsRow],
    selected: usize,
    footer_zones: &mut Vec<(KeyEvent, u16, u16, u16)>,
) {
    let OverlayChrome {
        anchor: tab_overlay_anchor,
        panel_tab,
        theme_id,
        nerd_font: nerd_font_active,
    } = chrome;
    let spec = theme_spec(theme_id);
    let set_w = tab_overlay_anchor.width;
    let set_content_w = set_w.saturating_sub(2) as usize;
    let set_row_inner_w = set_content_w.saturating_sub(2);
    let label_w = rows
        .iter()
        .map(|r| UnicodeWidthStr::width(r.label))
        .max()
        .unwrap_or(0);

    let mut lines: Vec<Line> = Vec::new();
    let mut headings = SETTINGS_SECTIONS.iter().map(|(heading, _)| heading);
    for (idx, row) in rows.iter().enumerate() {
        if lines.len() < settings_line(idx) {
            let heading = headings.next().copied().unwrap_or_default();
            lines.extend([
                Line::from(""),
                Line::from(Span::styled(
                    format!("  {heading}"),
                    Style::default().fg(spec.text_dim),
                )),
                Line::from(""),
            ]);
        }
        let is_selected = idx == selected;
        let label_padded = format!("{:<width$}", row.label, width = label_w);
        let base_text = format!(" {}   {}", label_padded, row.value);
        // The validation glyph (with a leading space) sits at the row's right
        // edge; reserve room for it when padding the selected-row highlight.
        let glyph: Option<(&str, Color)> = match row.status {
            SettingsRowStatus::Valid => Some(("✓", Color::Green)),
            SettingsRowStatus::Invalid => Some(("✗", Color::Red)),
            SettingsRowStatus::Checking => Some(("…", spec.text_dim)),
            SettingsRowStatus::None => None,
        };
        let glyph_w = glyph
            .map(|(g, _)| UnicodeWidthStr::width(g) + 1)
            .unwrap_or(0);
        let row_text = if is_selected {
            let used_w = UnicodeWidthStr::width(base_text.as_str()) + glyph_w;
            if set_row_inner_w > used_w {
                format!("{}{}", base_text, " ".repeat(set_row_inner_w - used_w))
            } else {
                base_text
            }
        } else {
            base_text
        };
        let value_fg = if row.dim_value {
            spec.text_dim
        } else {
            spec.text_normal
        };
        let style = if is_selected {
            Style::default()
                .bg(spec.bg_selected)
                .fg(spec.selection_fg())
        } else {
            Style::default().fg(value_fg)
        };
        let (left_cap, right_cap) = selector_edge_spans(is_selected, spec, nerd_font_active);
        let mut spans = vec![left_cap, Span::styled(row_text, style)];
        if let Some((g, fg)) = glyph {
            let mut glyph_style = Style::default().fg(fg);
            if is_selected {
                glyph_style = glyph_style.bg(spec.bg_selected);
            }
            spans.push(Span::styled(format!(" {}", g), glyph_style));
        }
        spans.push(right_cap);
        lines.push(Line::from(spans));
    }

    let layout = settings_layout(tab_overlay_anchor, selected);
    f.render_widget(Clear, layout.area);
    render_overlay_block(f, layout.area, panel_tab, theme_id, nerd_font_active);
    let total_lines = lines.len();
    let content_h = layout.content.height as usize;
    f.render_widget(
        Paragraph::new(lines).scroll((layout.offset as u16, 0)),
        layout.content,
    );
    if total_lines > content_h {
        render_scrollbar_track(
            f,
            layout.scrollbar(),
            total_lines,
            content_h,
            layout.offset,
            spec,
        );
    }
    let mut footer_entries = vec![("↑↓", "navigate")];
    // Rows 0 to 2 are the provider, its model and the key.
    if selected < 3 {
        footer_entries.extend([("←→", "switch provider"), ("Type", "edit model/key")]);
    } else {
        footer_entries.push(("Enter/Space", "on/off"));
    }
    footer_entries.extend([("Tab", "switch tabs"), ("Esc", "close")]);
    render_shortcut_footer(
        f,
        layout.footer,
        &footer_entries,
        theme_id,
        nerd_font_active,
        footer_zones,
    );
}

/// Render the Shortcuts panel: every rebindable Browsing-mode command grouped
/// by category, with its current key and a marker when customized. Mirrors
/// [`render_settings_overlay`]'s row styling; scrolls to keep the selected
/// action visible.
pub fn render_shortcuts_overlay(
    f: &mut Frame,
    chrome: OverlayChrome,
    keymap: &crate::util::keymap::KeyMap,
    selected: usize,
    capturing: bool,
    footer_zones: &mut Vec<(KeyEvent, u16, u16, u16)>,
) {
    use crate::util::keymap::ACTIONS;
    let OverlayChrome {
        anchor: tab_overlay_anchor,
        panel_tab,
        theme_id,
        nerd_font: nerd_font_active,
    } = chrome;
    let spec = theme_spec(theme_id);
    let sc_w = tab_overlay_anchor.width;
    let sc_content_w = sc_w.saturating_sub(2) as usize;
    let sc_row_inner_w = sc_content_w.saturating_sub(2);
    let label_w = ACTIONS
        .iter()
        .map(|a| UnicodeWidthStr::width(a.label))
        .max()
        .unwrap_or(0);
    let section_style = Style::default()
        .fg(spec.overlay_section)
        .add_modifier(Modifier::BOLD);

    let mut lines: Vec<Line> = Vec::new();
    let mut selected_line = 0usize;
    let mut last_category = "";
    for (idx, action) in ACTIONS.iter().enumerate() {
        if action.category != last_category {
            if !last_category.is_empty() {
                lines.push(Line::from(""));
            }
            lines.push(Line::from(Span::styled(
                format!(" {}", action.category),
                section_style,
            )));
            last_category = action.category;
        }
        let is_selected = idx == selected;
        if is_selected {
            selected_line = lines.len();
        }
        let key_text = if capturing && is_selected {
            "press key… (Esc cancels)".to_string()
        } else {
            let mut k = keymap.combo_at(idx).label();
            if let Some(alt) = action.fixed_alt {
                k.push_str(" / ");
                k.push_str(alt);
            }
            k
        };
        let is_custom = keymap.is_custom_at(idx);
        let marker = if is_custom { "  •" } else { "" };
        let label_padded = format!("{:<width$}", action.label, width = label_w);
        let base_text = format!(" {}   {}{}", label_padded, key_text, marker);
        let row_text = if is_selected {
            let used_w = UnicodeWidthStr::width(base_text.as_str());
            if sc_row_inner_w > used_w {
                format!("{}{}", base_text, " ".repeat(sc_row_inner_w - used_w))
            } else {
                base_text
            }
        } else {
            base_text
        };
        let style = if is_selected {
            Style::default()
                .bg(spec.bg_selected)
                .fg(spec.selection_fg())
        } else if is_custom {
            Style::default().fg(spec.key_label)
        } else {
            Style::default().fg(spec.text_normal)
        };
        let (left_cap, right_cap) = selector_edge_spans(is_selected, spec, nerd_font_active);
        lines.push(Line::from(vec![
            left_cap,
            Span::styled(row_text, style),
            right_cap,
        ]));
    }

    let sc_area = Rect::new(
        tab_overlay_anchor.x,
        tab_overlay_anchor.y,
        sc_w,
        tab_overlay_anchor.height,
    );
    f.render_widget(Clear, sc_area);
    let sc_inner = render_overlay_block(f, sc_area, panel_tab, theme_id, nerd_font_active);
    let sc_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(2)])
        .split(sc_inner);
    let content_area = sc_chunks[0];

    // Keep the selected row visible.
    let visible_rows = content_area.height as usize;
    let total_rows = lines.len();
    let max_scroll = total_rows.saturating_sub(visible_rows);
    let scroll = if visible_rows > 0 && selected_line + 1 > visible_rows {
        (selected_line + 1 - visible_rows).min(max_scroll)
    } else {
        0
    };
    f.render_widget(
        Paragraph::new(lines).scroll((scroll as u16, 0)),
        content_area,
    );
    if content_area.width > 2 && total_rows > visible_rows {
        let sb_area = Rect::new(
            sc_area.x + sc_area.width.saturating_sub(1),
            content_area.y,
            1,
            content_area.height,
        );
        render_scrollbar_track(f, sb_area, total_rows, visible_rows, scroll, spec);
    }
    let footer_entries: &[(&'static str, &'static str)] = &[
        ("↑↓", "navigate"),
        ("Enter", "rebind"),
        ("Bksp", "reset default"),
        ("Tab", "switch tabs"),
        ("Esc", "close"),
    ];
    render_shortcut_footer(
        f,
        sc_chunks[1],
        footer_entries,
        theme_id,
        nerd_font_active,
        footer_zones,
    );
}

/// One row of the Plugins panel (built by the render caller from the
/// plugin runtime's state).
pub struct PluginRow {
    pub name: String,
    /// Label of the bound key, if any.
    pub key: Option<String>,
    /// `active` / `off` / `error`; empty for one of a plugin's commands.
    pub state: &'static str,
    /// Capabilities summary, or the load/run error for `error` rows.
    pub detail: String,
}

/// Render the Plugins panel: discovered Lua plugins with their bound key,
/// enabled/error state, and a detail line for the selected row. Mirrors
/// [`render_shortcuts_overlay`]'s row styling.
pub fn render_plugins_overlay(
    f: &mut Frame,
    chrome: OverlayChrome,
    rows: &[PluginRow],
    selected: usize,
    capturing: bool,
    footer_zones: &mut Vec<(KeyEvent, u16, u16, u16)>,
) {
    let OverlayChrome {
        anchor: tab_overlay_anchor,
        panel_tab,
        theme_id,
        nerd_font: nerd_font_active,
    } = chrome;
    let spec = theme_spec(theme_id);
    let pl_w = tab_overlay_anchor.width;
    let pl_content_w = pl_w.saturating_sub(2) as usize;
    let pl_row_inner_w = pl_content_w.saturating_sub(2);
    let name_w = rows
        .iter()
        .map(|r| UnicodeWidthStr::width(r.name.as_str()))
        .max()
        .unwrap_or(0)
        .max(12);

    let key_texts: Vec<&str> = rows
        .iter()
        .enumerate()
        .map(|(idx, row)| match &row.key {
            _ if capturing && idx == selected => "press key… (Esc cancels)",
            Some(key) => key,
            None => "-",
        })
        .collect();
    let key_w = (key_texts.iter())
        .map(|key| UnicodeWidthStr::width(*key))
        .fold("Key".len(), usize::max);
    let columns = |name: &str, key: &str| {
        let pad = |text: &str, width: usize| {
            " ".repeat(width.saturating_sub(UnicodeWidthStr::width(text)))
        };
        format!(" {name}{}   {key}{}   ", pad(name, name_w), pad(key, key_w))
    };

    let mut lines: Vec<Line> = Vec::new();
    if rows.is_empty() {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            " No plugins found.",
            Style::default().fg(spec.text_normal),
        )));
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            " Drop Lua plugins into ~/.config/sb/plugins/ as",
            Style::default().fg(spec.text_dim),
        )));
        lines.push(Line::from(Span::styled(
            " <name>.lua or <name>/main.lua (see docs/plugins.md).",
            Style::default().fg(spec.text_dim),
        )));
    }
    for (idx, row) in rows.iter().enumerate() {
        let is_selected = idx == selected;
        let row_text = columns(&row.name, key_texts[idx]);
        let state = match row.state {
            "active" => "on",
            state => state,
        };
        let used_w = UnicodeWidthStr::width(row_text.as_str()) + state.len();
        let style = if is_selected {
            Style::default()
                .bg(spec.bg_selected)
                .fg(spec.selection_fg())
        } else if row.state == "error" {
            Style::default().fg(spec.error)
        } else if row.state == "off" {
            Style::default().fg(spec.text_dim)
        } else {
            Style::default().fg(spec.text_normal)
        };
        let state_style = if is_selected && row.state == "error" {
            style.fg(ensure_contrast(spec.error, spec.bg_selected))
        } else {
            style
        };
        let (left_cap, right_cap) = selector_edge_spans(is_selected, spec, nerd_font_active);
        lines.push(Line::from(vec![
            left_cap,
            Span::styled(row_text, style),
            Span::styled(state, state_style),
            Span::styled(" ".repeat(pl_row_inner_w.saturating_sub(used_w)), style),
            right_cap,
        ]));
    }

    let pl_area = Rect::new(
        tab_overlay_anchor.x,
        tab_overlay_anchor.y,
        pl_w,
        tab_overlay_anchor.height,
    );
    f.render_widget(Clear, pl_area);
    let pl_inner = render_overlay_block(f, pl_area, panel_tab, theme_id, nerd_font_active);
    // Details of the selected plugin (capabilities or error).
    let detail_w = pl_inner.width.saturating_sub(2) as usize;
    let detail_max = (pl_inner.height as usize / 3).clamp(1, 4);
    let detail = rows.get(selected).map_or(Vec::new(), |row| {
        wrap_words(&row.detail, detail_w, detail_max)
    });
    let pl_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(if rows.is_empty() { 0 } else { 2 }),
            Constraint::Min(1),
            Constraint::Length(detail.len().max(1) as u16),
            Constraint::Length(2),
        ])
        .split(pl_inner);
    let content_area = pl_chunks[1];
    // Stays in place while the list scrolls. One more space for the caps.
    let headers = Line::from(Span::styled(
        format!(" {}State", columns("Plugin", "Key")),
        Style::default().fg(spec.text_dim),
    ));
    f.render_widget(Paragraph::new(vec![Line::from(""), headers]), pl_chunks[0]);

    // Keep the selected row visible.
    let visible_rows = content_area.height as usize;
    let total_rows = lines.len();
    let max_scroll = total_rows.saturating_sub(visible_rows);
    let scroll = if visible_rows > 0 && selected + 1 > visible_rows {
        (selected + 1 - visible_rows).min(max_scroll)
    } else {
        0
    };
    f.render_widget(
        Paragraph::new(lines).scroll((scroll as u16, 0)),
        content_area,
    );
    if content_area.width > 2 && total_rows > visible_rows {
        let sb_area = Rect::new(
            pl_area.x + pl_area.width.saturating_sub(1),
            content_area.y,
            1,
            content_area.height,
        );
        render_scrollbar_track(f, sb_area, total_rows, visible_rows, scroll, spec);
    }

    if let Some(row) = rows.get(selected) {
        let detail_style = if row.state == "error" {
            Style::default().fg(spec.error)
        } else {
            Style::default().fg(spec.text_dim)
        };
        f.render_widget(
            Paragraph::new(
                detail
                    .iter()
                    .map(|line| Line::from(Span::styled(format!(" {line}"), detail_style)))
                    .collect::<Vec<_>>(),
            ),
            pl_chunks[2],
        );
    }

    let mut footer_entries = vec![
        ("↑↓", "navigate"),
        ("Enter", "run"),
        ("Space", "on/off"),
        ("b", "bind"),
        ("r", "reload"),
        ("←→", "integrations"),
        ("Esc", "close"),
    ];
    if rows.get(selected).is_some_and(|row| row.key.is_some()) {
        footer_entries.insert(4, ("Bksp", "unbind"));
    }
    render_shortcut_footer(
        f,
        pl_chunks[3],
        &footer_entries,
        theme_id,
        nerd_font_active,
        footer_zones,
    );
}

/// Toggle rows shown above the theme list, in focus order. Indices are what
/// `ThemePanelState::toggle_focus` stores (and what Enter dispatches on).
pub const THEME_TOGGLES: &[&str] = &[
    "Nerd Fonts",
    "Filename colors",
    "Disable clock",
    "Hide notes",
    "Terminal background",
];

pub struct ThemesOverlayState {
    pub selected: usize,
    pub toggle_focus: Option<usize>,
    pub color_mode: crate::FilenameColorMode,
    pub disable_clock: bool,
    pub hide_notes: bool,
    pub background: crate::ui::palette::Background,
}

/// Where a scrolling list panel puts its parts. Drawing and mouse clicks share
/// it, so that a click hits the row seen under the pointer.
pub(crate) struct ListLayout {
    pub(crate) area: Rect,
    pub(crate) content: Rect,
    /// For a message below the list; empty if there is none.
    pub(crate) note: Rect,
    pub(crate) footer: Rect,
    /// First line shown.
    pub(crate) offset: usize,
}

impl ListLayout {
    fn new(anchor: Rect, height: usize, lines: usize, cursor_line: usize, note: usize) -> Self {
        let height = ((height + note) as u16).min(anchor.height);
        let area = Rect::new(anchor.x, anchor.y, anchor.width, height);
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Min(1),
                Constraint::Length(note as u16),
                Constraint::Length(2),
            ])
            .split(Block::bordered().inner(area));
        let visible = chunks[0].height as usize;
        Self {
            area,
            content: chunks[0],
            note: chunks[1],
            footer: chunks[2],
            offset: (cursor_line + 1)
                .saturating_sub(visible)
                .min(lines.saturating_sub(visible)),
        }
    }

    /// The right border next to the content.
    pub(crate) fn scrollbar(&self) -> Rect {
        Rect::new(
            self.area.right().saturating_sub(1),
            self.content.y,
            1,
            self.content.height,
        )
    }

    /// The line under a click on the content.
    pub(crate) fn line_at(&self, column: u16, row: u16) -> Option<usize> {
        self.content
            .contains(Position::new(column, row))
            .then(|| self.offset + (row - self.content.y) as usize)
    }
}

/// Lines: a blank, the toggles, a blank, the themes.
pub(crate) fn themes_layout(
    anchor: Rect,
    toggle_focus: Option<usize>,
    selected: usize,
) -> ListLayout {
    let list_start = THEME_TOGGLES.len() + 2;
    let lines = list_start + themes().len();
    let cursor_line = match toggle_focus {
        Some(i) => 1 + i,
        None => list_start + selected,
    };
    ListLayout::new(anchor, (lines + 7).max(12), lines, cursor_line, 0)
}

/// `lines`: a blank, then the remotes (or a message if there are none).
/// `note`: the lines of the message below them.
pub(crate) fn ssh_picker_layout(
    anchor: Rect,
    lines: usize,
    selected: usize,
    note: usize,
) -> ListLayout {
    ListLayout::new(anchor, (lines + 4).max(8), lines, 1 + selected, note)
}

pub fn render_themes_overlay(
    f: &mut Frame,
    chrome: OverlayChrome,
    state: ThemesOverlayState,
    footer_zones: &mut Vec<(KeyEvent, u16, u16, u16)>,
) {
    let OverlayChrome {
        anchor: tab_overlay_anchor,
        panel_tab,
        theme_id,
        nerd_font,
    } = chrome;
    let ThemesOverlayState {
        selected,
        toggle_focus,
        color_mode,
        disable_clock,
        hide_notes,
        background,
    } = state;
    let current = theme_spec(theme_id);
    let theme_w = tab_overlay_anchor.width;
    let theme_content_w = theme_w.saturating_sub(2) as usize;
    let theme_row_inner_w = theme_content_w.saturating_sub(2);
    // Width of the name column = longest theme name / toggle label (display
    // width), so the checkboxes line up regardless of custom skin names.
    let name_col_w = themes()
        .iter()
        .map(|t| UnicodeWidthStr::width(t.name))
        .chain(THEME_TOGGLES.iter().map(|l| UnicodeWidthStr::width(*l)))
        .max()
        .unwrap_or(0)
        .max(8);

    let checkbox = |on: bool| if on { "[x]" } else { "[ ]" }.to_string();
    let toggle_values = [
        checkbox(nerd_font),
        format!("[{}]", color_mode.label()),
        checkbox(disable_clock),
        checkbox(hide_notes),
        format!("[{}]", background.key()),
    ];

    let mut lines: Vec<Line> = vec![Line::from("")];
    // Toggle rows (all persisted to config); the focused one gets the
    // full-width selection pill.
    for (i, (label, value)) in THEME_TOGGLES.iter().zip(toggle_values.iter()).enumerate() {
        let focused = toggle_focus == Some(i);
        let base_style = if focused {
            Style::default()
                .bg(current.bg_selected)
                .fg(current.selection_fg())
        } else {
            Style::default().fg(current.text_normal)
        };
        let pad = name_col_w.saturating_sub(UnicodeWidthStr::width(*label));
        let text = format!(" {}{} {}", label, " ".repeat(pad), value);
        let (left_cap, right_cap) = selector_edge_spans(focused, current, nerd_font);
        let mut row = vec![left_cap, Span::styled(text.clone(), base_style)];
        if focused {
            let used_w = UnicodeWidthStr::width(text.as_str());
            if theme_row_inner_w > used_w {
                row.push(Span::styled(
                    " ".repeat(theme_row_inner_w - used_w),
                    Style::default().bg(current.bg_selected),
                ));
            }
        }
        row.push(right_cap);
        lines.push(Line::from(row));
    }
    lines.push(Line::from(""));
    // When a toggle row holds focus, the theme list shows no cursor highlight
    // (so the selection fully moves to the toggle, not duplicated in the list).
    let theme_list_focus = toggle_focus.is_none();
    for (idx, theme) in themes().iter().enumerate() {
        let is_selected = theme_list_focus && idx == selected;
        let is_applied = theme.id == theme_id;
        let spec = theme_spec(theme.id);
        let base_style = if is_selected {
            Style::default()
                .bg(current.bg_selected)
                .fg(current.selection_fg())
        } else {
            Style::default().fg(current.text_normal)
        };
        let name_pad = name_col_w.saturating_sub(UnicodeWidthStr::width(theme.name));
        let row_text = format!(
            " {}{} {}",
            theme.name,
            " ".repeat(name_pad),
            if is_applied { "[x]" } else { "[ ]" }
        );
        let row_text_w = UnicodeWidthStr::width(row_text.as_str());
        let swatch_bg = if is_selected {
            Style::default().bg(current.bg_selected)
        } else {
            Style::default()
        };
        let (left_cap, right_cap) = selector_edge_spans(is_selected, current, nerd_font);
        let mut row = vec![
            left_cap,
            Span::styled(row_text, base_style),
            Span::styled("  ", swatch_bg),
            Span::styled(
                "bg",
                Style::default().bg(spec.bg_panel).fg(spec.text_normal),
            ),
            Span::styled(" ", swatch_bg),
            Span::styled("██", swatch_bg.fg(spec.text_normal)),
            Span::styled(" ", swatch_bg),
            Span::styled("██", swatch_bg.fg(spec.accent_primary)),
            Span::styled(" ", swatch_bg),
            Span::styled("██", swatch_bg.fg(spec.success)),
            Span::styled(" ", swatch_bg),
            Span::styled("██", swatch_bg.fg(spec.warning)),
            Span::styled(" ", swatch_bg),
            Span::styled("██", swatch_bg.fg(spec.error)),
        ];
        if is_selected {
            let used_w = row_text_w + 19;
            if theme_row_inner_w > used_w {
                row.push(Span::styled(
                    " ".repeat(theme_row_inner_w - used_w),
                    swatch_bg,
                ));
            }
        }
        row.push(right_cap);
        lines.push(Line::from(row));
    }

    let layout = themes_layout(tab_overlay_anchor, toggle_focus, selected);
    let theme_area = layout.area;
    f.render_widget(Clear, theme_area);
    render_overlay_block(f, theme_area, panel_tab, theme_id, nerd_font);
    let total_lines = lines.len();
    let content_h = layout.content.height as usize;
    let offset = layout.offset;
    let needs_scroll = total_lines > content_h && layout.content.width > 1;
    f.render_widget(
        Paragraph::new(lines).scroll((offset as u16, 0)),
        layout.content,
    );
    if needs_scroll {
        // Draw the scrollbar on the box's right border column (matching the
        // Integrations panel) so its track blends into the frame line.
        render_scrollbar_track(
            f,
            layout.scrollbar(),
            total_lines,
            content_h,
            offset,
            current,
        );
    }
    let footer_entries: &[(&'static str, &'static str)] = &[
        ("↑↓", "select"),
        ("Enter/Space", "apply/toggle"),
        ("←→", "sorting"),
        ("Esc", "close"),
    ];
    render_shortcut_footer(
        f,
        layout.footer,
        footer_entries,
        theme_id,
        nerd_font,
        footer_zones,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyModifiers};

    // Screen ids (what `App::panel_tab` stores) used by these tests.
    const SEARCH: u8 = 1;
    const SORTING: u8 = 4;
    const INTEGRATIONS: u8 = 5;
    const THEMES: u8 = 6;
    const PLUGINS: u8 = 9;
    const HELP: u8 = 0;

    // Full padded width of all tabs plus single-column separators between them.
    fn full_width(active: u8) -> usize {
        (0..PANEL_TABS.len())
            .map(|i| tab_label_width(i, active))
            .sum::<usize>()
            + PANEL_TABS.len()
            - 1
    }

    #[test]
    fn window_shows_all_tabs_when_space_is_ample() {
        let last = PANEL_TABS.len() - 1;
        assert_eq!(
            visible_tab_window(THEMES, full_width(THEMES)),
            (0, last, false, false)
        );
        assert_eq!(
            visible_tab_window(SEARCH, full_width(SEARCH) + 50),
            (0, last, false, false)
        );
    }

    #[test]
    fn window_keeps_active_visible_and_flags_hidden_edges() {
        let last = PANEL_TABS.len() - 1;
        // Narrow bar: active at the far right (Help) must stay in view.
        let (lo, hi, more_left, more_right) = visible_tab_window(HELP, 30);
        assert!(
            lo <= last && hi == last,
            "active {last} must be visible: {lo}..={hi}"
        );
        assert!(more_left, "tabs are hidden to the left");
        assert!(!more_right, "nothing hidden past the last tab");

        // Active at the far left (Search).
        let (lo, hi, more_left, more_right) = visible_tab_window(SEARCH, 30);
        assert_eq!(lo, 0);
        assert!(hi < last);
        assert!(!more_left);
        assert!(more_right);
    }

    #[test]
    fn hit_test_maps_visible_tabs_and_chevrons() {
        // Wide: behaves like a plain, fully-rendered bar.
        let avail = full_width(SEARCH) as u16;
        assert_eq!(panel_tab_hit_test(0, SEARCH, avail), Some(SEARCH)); // " Search "
        assert_eq!(panel_tab_hit_test(8, SEARCH, avail), None); // separator
        assert_eq!(panel_tab_hit_test(9, SEARCH, avail), Some(2)); // " Bookmarks "

        // Narrow + active=Help (last) → a left chevron at x0, then the trailing tabs.
        let (lo, hi, more_left, more_right) = visible_tab_window(HELP, 30);
        assert!(more_left && !more_right && hi == PANEL_TABS.len() - 1 && lo > 0);
        assert_eq!(
            panel_tab_hit_test(0, HELP, 30),
            Some(PANEL_TABS[lo - 1].1[0])
        ); // left chevron
        assert_eq!(panel_tab_hit_test(1, HELP, 30), Some(PANEL_TABS[lo].1[0])); // first visible tab
    }

    #[test]
    fn grouped_tabs_cycle_and_label_active_screen() {
        // Tab order: Search, Bookmarks, Remote, View, Settings, Extensions, Shortcuts, Help.
        assert_eq!(cycle_tab_screen(HELP, true), SEARCH);
        assert_eq!(cycle_tab_screen(SEARCH, false), HELP);
        // Leaving a group from any of its screens goes to the neighbouring tab.
        assert_eq!(cycle_tab_screen(SORTING, true), 7); // Settings
        assert_eq!(cycle_tab_screen(7, true), PLUGINS); // Extensions opens on Plugins
        assert_eq!(cycle_tab_screen(INTEGRATIONS, false), 7);
        // Left/Right switch inside a group; single-screen tabs have no sub-tabs.
        assert_eq!(cycle_subtab_screen(THEMES, true), Some(SORTING));
        assert_eq!(cycle_subtab_screen(SORTING, true), Some(THEMES));
        assert_eq!(cycle_subtab_screen(PLUGINS, false), Some(INTEGRATIONS));
        assert_eq!(cycle_subtab_screen(SEARCH, true), None);
        // The active group's pill names its screen; inactive groups don't.
        let view = tab_index_of_screen(THEMES);
        assert_eq!(tab_label(view, SORTING), " View: Sorting ");
        assert_eq!(tab_label(view, SEARCH), " View ");
        // Clicking the active group's tab moves to its next screen.
        let x = (0..view)
            .map(|i| tab_label_width(i, THEMES) + 1)
            .sum::<usize>() as u16;
        assert_eq!(
            panel_tab_hit_test(x, THEMES, full_width(THEMES) as u16),
            Some(SORTING)
        );
    }

    #[test]
    fn footer_key_labels_map_to_events() {
        let code = |label| footer_key_label_to_event(label).map(|e| e.code);
        assert_eq!(code("Space"), Some(KeyCode::Char(' ')));
        assert_eq!(code("Tab"), Some(KeyCode::Tab));
        assert_eq!(code("Esc"), Some(KeyCode::Esc));
        assert_eq!(code("Enter"), Some(KeyCode::Enter));
        assert_eq!(code("Enter/0-9"), Some(KeyCode::Enter)); // combined label → primary key
        assert_eq!(code("Enter/Space"), Some(KeyCode::Enter));
        assert_eq!(code("Enter/→"), Some(KeyCode::Enter));
        assert_eq!(code("u/Delete"), Some(KeyCode::Char('u'))); // first segment wins
        assert_eq!(code("/"), Some(KeyCode::Char('/'))); // lone slash stays a key
        assert_eq!(code("c"), Some(KeyCode::Char('c')));
        assert_eq!(code("T"), Some(KeyCode::Char('T')));
        assert_eq!(code("↑↓"), None); // pure navigation hint is not clickable

        // Ctrl-prefixed labels map to the lowercase char with CONTROL set.
        let ctrl_t = footer_key_label_to_event("Ctrl+T").unwrap();
        assert_eq!(ctrl_t.code, KeyCode::Char('t'));
        assert!(ctrl_t.modifiers.contains(KeyModifiers::CONTROL));
        assert_eq!(code("Regex"), None); // informational label, not a key
    }

    #[test]
    fn footer_zones_track_pill_positions() {
        // Square (non-nerd) widths: key.width + 1 + desc.width, leading space, and
        // two-space separators. The blank first line pushes pills to y + 1.
        let entries: &[(&'static str, &'static str)] = &[
            ("Space", "toggle"), // width 12, x 1..13
            ("Enter", "apply"),  // sep → x 15..26
            ("↑↓", "nav"),       // width 6, skipped but still consumes layout
            ("Esc", "close"),    // sep → x 36..45
        ];
        let area = ratatui::layout::Rect::new(0, 0, 80, 2);
        let zones = footer_shortcut_zones(entries, area, false);
        let mapped: Vec<(KeyCode, u16, u16, u16)> = zones
            .iter()
            .map(|(e, a, b, y)| (e.code, *a, *b, *y))
            .collect();
        assert_eq!(
            mapped,
            vec![
                (KeyCode::Char(' '), 1, 13, 1),
                (KeyCode::Enter, 15, 26, 1),
                (KeyCode::Esc, 36, 45, 1),
            ]
        );
    }
}

#[cfg(test)]
mod help_layout_tests {
    use ratatui::{Terminal, backend::TestBackend, layout::Rect};

    /// The native-protocol logo is placed assuming each help `Line` occupies
    /// exactly one row; the title must land on the row the logo rect targets
    /// (inner top + 1), i.e. blank lines must not render as two rows.
    #[test]
    fn help_title_row_matches_logo_row() {
        let mut t = Terminal::new(TestBackend::new(120, 40)).unwrap();
        let km = crate::util::keymap::KeyMap::default();
        let mut zones = Vec::new();
        let anchor = Rect::new(10, 3, 100, 31);
        t.draw(|f| {
            super::render_help_overlay(
                f,
                anchor,
                0,
                crate::ui::theme::THEMES[0].id,
                0,
                true,
                &km,
                &mut zones,
            );
        })
        .unwrap();
        let buf = t.backend().buffer().clone();
        let row_text = |y: u16| -> String {
            (anchor.x..anchor.x + anchor.width)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect()
        };
        // Border at anchor.y, blank line at +1, title at +2.
        assert!(
            row_text(anchor.y + 2).contains("Shell Buddy"),
            "title row: {:?}",
            row_text(anchor.y + 2)
        );
    }
}
