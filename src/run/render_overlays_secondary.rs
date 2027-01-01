//! Secondary overlay renderers (internal search, db preview, new entry, ssh picker).
//! Split from render_overlays.rs; the `render_overlays` dispatcher there calls these.
use super::*;
use crate::ui::palette::ensure_contrast;
use crate::util::format::{
    excerpt_around_match, project_ranges, truncate_display_width, truncate_path_start,
    truncate_path_start_with_ranges,
};

pub(crate) fn render_internal_search_overlay(
    f: &mut Frame,
    app: &mut App,
    ctx: &RenderCtx,
    tab_overlay_anchor: Rect,
) {
    let active_theme = ctx.theme;
    let popup_area = Rect::new(
        tab_overlay_anchor.x,
        tab_overlay_anchor.y,
        tab_overlay_anchor.width,
        tab_overlay_anchor.height,
    );

    f.render_widget(Clear, popup_area);
    let popup_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(App::panel_tab_bar_line(
            app.panel_tab,
            app.active_theme,
            app.nerd_font_active,
            popup_area.width.saturating_sub(3),
        ))
        .title_style(Style::default().fg(active_theme.text_normal))
        .style(
            Style::default()
                .bg(active_theme.bg_panel)
                .fg(active_theme.text_normal),
        )
        .border_style(Style::default().fg(active_theme.divider));
    let popup_inner = popup_block.inner(popup_area);
    f.render_widget(popup_block, popup_area);
    f.render_widget(
        Paragraph::new(Span::styled(
            "x",
            Style::default().fg(active_theme.text_normal),
        )),
        App::tabbed_overlay_close_area(popup_area),
    );

    let search_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(1),
            Constraint::Length(2),
        ])
        .split(popup_inner);
    let query_box_area = search_layout[0];
    let body_area = search_layout[1];
    let footer_area = search_layout[2];

    let query_box_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(active_theme.border));
    let query_inner = query_box_block.inner(query_box_area);
    f.render_widget(query_box_block, query_box_area);

    let (mode_text, mode_style) = if app.search.scope == InternalSearchScope::Content {
        (
            "Scope: Content".to_string(),
            Style::default().fg(active_theme.success),
        )
    } else {
        (
            "Scope: Filename".to_string(),
            Style::default().fg(active_theme.accent_primary),
        )
    };
    let mode_width = UnicodeWidthStr::width(mode_text.as_str()) as u16;
    let query_row = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(1), Constraint::Length(mode_width + 1)])
        .split(query_inner);
    let query_input_area = query_row[0];
    let query_mode_area = query_row[1];

    let query_icon = if app.show_icons && app.nerd_font_active {
        "\u{f002}"
    } else {
        "/"
    };
    let query_icon_prefix = format!(" {}  ", query_icon);
    app.clamp_input_cursor();
    let query_prefix_w = UnicodeWidthStr::width(query_icon_prefix.as_str()) as u16;
    let (visible_query, query_cursor_col) = input_view(
        &app.input_buffer,
        app.input_cursor,
        query_input_area.width.saturating_sub(query_prefix_w) as usize,
    );
    let query_line = Line::from(vec![
        Span::styled(
            query_icon_prefix,
            Style::default().fg(active_theme.accent_primary),
        ),
        if app.input_buffer.is_empty() {
            let hint = match app.search.scope {
                InternalSearchScope::Filename => "file name or /regex/",
                InternalSearchScope::Content => "text or /regex/",
            };
            Span::styled(hint, Style::default().fg(active_theme.text_dim))
        } else {
            Span::styled(visible_query, Style::default().fg(active_theme.key_label))
        },
    ]);
    f.render_widget(Paragraph::new(query_line), query_input_area);
    f.render_widget(
        Paragraph::new(Line::from(Span::styled(mode_text.clone(), mode_style)))
            .alignment(Alignment::Right),
        query_mode_area,
    );

    let mut lines = app.internal_search_header_lines(body_area.width as usize);
    let selected = app.search.selected;
    let body_content_w = body_area.width as usize;
    let visible_rows = body_area.height as usize;
    let header_rows = lines.len();
    let max_rows = visible_rows.saturating_sub(header_rows).max(1);
    let offset = if selected >= max_rows {
        selected + 1 - max_rows
    } else {
        0
    };
    let search_total_rows = app.search.results.len();
    let search_max_scroll = search_total_rows.saturating_sub(max_rows);
    let search_scroll_offset = offset.min(search_max_scroll);
    let can_draw_search_scrollbar = body_area.width > 2 && search_total_rows > max_rows;

    if app.search.results.is_empty() {
        let (text, is_error) = app.internal_search_empty_text();
        let color = if is_error {
            active_theme.error
        } else {
            active_theme.text_dim
        };
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            format!(" {text}"),
            Style::default().fg(color),
        )));
    } else {
        for (display_idx, result_idx) in app
            .search
            .results
            .iter()
            .skip(offset)
            .take(max_rows)
            .enumerate()
        {
            let absolute_idx = offset + display_idx;
            // While the limits are edited, the cursor is there.
            let is_selected = absolute_idx == selected && !app.search.limits_menu_open;
            let row_inner_w = body_content_w.saturating_sub(2);
            let (left_cap, right_cap) =
                ui::panels::selector_edge_spans(is_selected, &active_theme, app.nerd_font_active);
            let base_style = if is_selected {
                Style::default()
                    .fg(active_theme.selection_fg())
                    .bg(active_theme.bg_selected)
            } else {
                Style::default().fg(active_theme.text_normal)
            };
            let match_style = if is_selected {
                Style::default()
                    .fg(active_theme.warning)
                    .bg(active_theme.bg_selected)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
                    .fg(active_theme.key_label)
                    .add_modifier(Modifier::BOLD)
            };
            let mut spans: Vec<Span> = vec![left_cap];

            let rel_path_for_icon = match result_idx {
                InternalSearchResult::Filename { rel_path, .. } => rel_path,
                InternalSearchResult::Content { rel_path, .. } => rel_path,
            };
            // Candidates are collected with `is_file()` (dirs are traversed,
            // not listed), so results are never directories; the symlink flag
            // was captured during the walk. No stat calls while drawing.
            let is_symlink = app
                .search
                .candidate_symlinks
                .contains(rel_path_for_icon.as_path());
            let is_dir = false;
            let icon_name = rel_path_for_icon
                .file_name()
                .and_then(|n| n.to_str())
                .map(|name| name.to_string())
                .unwrap_or_else(|| rel_path_for_icon.to_string_lossy().into_owned());
            let (icon_glyph, icon_style) = App::icon_for_name(
                icon_name.as_str(),
                is_dir,
                app.show_icons,
                app.nerd_font_active,
                is_symlink,
                app.active_theme,
            );
            let icon_span = if app.show_icons && !icon_glyph.is_empty() {
                let adjusted_icon_style = if is_selected {
                    icon_style.bg(active_theme.bg_selected)
                } else {
                    icon_style
                };
                Some(Span::styled(
                    format!("{} ", icon_glyph),
                    adjusted_icon_style,
                ))
            } else {
                None
            };

            let icon_w = icon_span.as_ref().map_or(0, Span::width);
            let room = row_inner_w.saturating_sub(icon_w);
            let path = rel_path_for_icon.to_string_lossy();
            let base_start = path.rfind('/').map_or(0, |idx| idx + 1);
            let (dir_part, base_part) = path.split_at(base_start);
            let dir_w = UnicodeWidthStr::width(dir_part);
            match result_idx {
                InternalSearchResult::Filename { match_ranges, .. } => {
                    // The name matters most, but some of the folder stays.
                    let base_room = room - dir_w.min(room / 4);
                    let (base, base_ranges) = excerpt_around_match(
                        base_part,
                        &project_ranges(match_ranges, base_start, path.len(), 0),
                        base_room,
                    );
                    let (dir, dir_ranges) = truncate_path_start_with_ranges(
                        dir_part,
                        &project_ranges(match_ranges, 0, base_start, 0),
                        room.saturating_sub(UnicodeWidthStr::width(base.as_str())),
                    );
                    if !dir.is_empty() {
                        spans.extend(App::search_spans_with_ranges(
                            &dir,
                            &dir_ranges,
                            base_style,
                            match_style,
                        ));
                    }
                    spans.extend(icon_span);
                    spans.extend(App::search_spans_with_ranges(
                        &base,
                        &base_ranges,
                        base_style,
                        match_style,
                    ));
                }
                InternalSearchResult::Content {
                    line_number,
                    line_text,
                    match_ranges,
                    ..
                } => {
                    // At least half of the row is for the text found.
                    let place = format!(":{line_number}: ");
                    let place_w = UnicodeWidthStr::width(place.as_str());
                    let path_room = (room / 2).saturating_sub(place_w);
                    let base = truncate_display_width(base_part, path_room);
                    let base_w = UnicodeWidthStr::width(base.as_str());
                    let dir = truncate_path_start(dir_part, path_room.saturating_sub(base_w));
                    let path_style = base_style.fg(active_theme.accent_primary);
                    let text_room = room
                        .saturating_sub(UnicodeWidthStr::width(dir.as_str()) + base_w + place_w);
                    let (text, text_ranges) =
                        excerpt_around_match(line_text, match_ranges, text_room);
                    if !dir.is_empty() {
                        spans.push(Span::styled(dir, path_style));
                    }
                    spans.extend(icon_span);
                    spans.push(Span::styled(format!("{base}{place}"), path_style));
                    spans.extend(App::search_spans_with_ranges(
                        &text,
                        &text_ranges,
                        base_style,
                        match_style,
                    ));
                }
            }

            if is_selected {
                let used_w: usize = spans
                    .iter()
                    .map(|s| UnicodeWidthStr::width(s.content.as_ref()))
                    .sum();
                if row_inner_w > used_w {
                    spans.push(Span::styled(" ".repeat(row_inner_w - used_w), base_style));
                }
            }
            spans.push(right_cap);

            lines.push(Line::from(spans));
        }
    }

    f.render_widget(Paragraph::new(lines), body_area);
    if can_draw_search_scrollbar {
        let sb_area = Rect::new(
            popup_area.x + popup_area.width.saturating_sub(1),
            body_area.y,
            1,
            body_area.height,
        );
        ui::scrollbar::render_scrollbar_track(
            f,
            sb_area,
            search_total_rows,
            max_rows,
            search_scroll_offset,
            active_theme.accent_primary,
            active_theme.divider,
        );
    }
    let search_footer_entries: &[(&'static str, &'static str)] = if app.search.limits_menu_open {
        &[
            ("↑↓", "select"),
            ("←→", "change"),
            ("Shift+←→", "by 10x"),
            ("r", "reset"),
            ("Esc", "done"),
        ]
    } else if app.search.scope == InternalSearchScope::Content {
        &[
            ("↑↓", "navigate"),
            ("Enter", "go to file"),
            ("Ctrl+T", "names"),
            ("Ctrl+L", "limit"),
            ("Tab", "switch tabs"),
            ("Esc", "close"),
        ]
    } else {
        &[
            ("↑↓", "navigate"),
            ("Enter", "go to file"),
            ("Ctrl+T", "content"),
            ("Tab", "switch tabs"),
            ("Esc", "close"),
        ]
    };
    ui::panels::render_shortcut_footer(
        f,
        footer_area,
        search_footer_entries,
        app.active_theme,
        app.nerd_font_active,
        &mut app.footer_shortcut_zones,
    );

    // In the blank line above the shortcuts.
    f.render_widget(
        Paragraph::new(Span::styled(
            format!("{} ", app.internal_search_position()),
            Style::default().fg(active_theme.text_dim),
        ))
        .alignment(Alignment::Right),
        Rect::new(footer_area.x, footer_area.y, footer_area.width, 1).intersection(footer_area),
    );

    let cursor_x = query_input_area.x + query_prefix_w + query_cursor_col;
    let cursor_y = query_input_area.y;
    f.set_cursor_position((
        cursor_x.min(query_input_area.x + query_input_area.width.saturating_sub(1)),
        cursor_y,
    ));
}

pub(crate) fn render_db_preview_overlay(
    f: &mut Frame,
    app: &mut App,
    ctx: &RenderCtx,
    tab_overlay_anchor: Rect,
) {
    let active_theme = ctx.theme;
    let popup_area = Rect::new(
        tab_overlay_anchor.x,
        tab_overlay_anchor.y,
        tab_overlay_anchor.width,
        tab_overlay_anchor.height,
    );

    let db_title = app
        .db_preview
        .path
        .as_ref()
        .and_then(|p| crate::util::classify::path_file_name(p))
        .unwrap_or_else(|| "SQLite Preview".to_string());

    let mut lines: Vec<Line> = vec![Line::from(Span::styled(
        "←→:switch table  Home/End:jump  Esc:close",
        Style::default().fg(active_theme.text_dim),
    ))];

    let mut table_spans: Vec<Span> = vec![Span::styled(
        "Tables: ",
        Style::default().fg(active_theme.text_dim),
    )];
    let loading = app.db_preview.job.rx.is_some();
    if app.db_preview.tables.is_empty() {
        table_spans.push(Span::styled(
            if loading { "…" } else { "(none)" },
            Style::default().fg(if loading {
                active_theme.text_dim
            } else {
                active_theme.error
            }),
        ));
    } else {
        for (idx, table_name) in app.db_preview.tables.iter().enumerate() {
            if idx > 0 {
                table_spans.push(Span::styled(
                    "  ",
                    Style::default().fg(active_theme.text_dim),
                ));
            }
            let display = if table_name.chars().count() > 20 {
                let mut t = table_name.chars().take(19).collect::<String>();
                t.push('…');
                t
            } else {
                table_name.clone()
            };
            let style = if idx == app.db_preview.selected {
                Style::default()
                    .fg(Color::Rgb(20, 20, 20))
                    .bg(active_theme.success)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(active_theme.accent_primary)
            };
            table_spans.push(Span::styled(display, style));
        }
    }
    lines.push(Line::from(table_spans));

    if let Some(err) = &app.db_preview.error {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            err.clone(),
            Style::default().fg(active_theme.error),
        )));
    } else {
        lines.push(Line::from(""));
        if app.db_preview.output_lines.is_empty() {
            lines.push(Line::from(Span::styled(
                if loading { "loading…" } else { "(no rows)" },
                Style::default().fg(active_theme.text_dim),
            )));
        } else {
            let visible_w = popup_area.width.saturating_sub(4) as usize;
            for row in &app.db_preview.output_lines {
                lines.push(Line::from(Span::styled(
                    truncate_with_ellipsis(row, visible_w),
                    Style::default().fg(active_theme.text_normal),
                )));
            }
        }
    }

    f.render_widget(Clear, popup_area);
    f.render_widget(
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(format!(" SQLite: {} ", db_title))
                    .title_style(Style::default().fg(active_theme.text_normal))
                    .border_style(Style::default().fg(active_theme.success)),
            )
            .wrap(Wrap { trim: true }),
        popup_area,
    );
}

pub(crate) fn render_new_entry_overlay(f: &mut Frame, app: &mut App, ctx: &RenderCtx) {
    let active_theme = ctx.theme;
    let area = f.area();
    let title = " Create ";
    let dialog_w = (area.width * 2 / 3)
        .max(40)
        .min(area.width.saturating_sub(4).max(1));

    let lines: Vec<&str> = if app.input_buffer.is_empty() {
        vec![""]
    } else {
        app.input_buffer.split('\n').collect()
    };
    let (cursor_line, cursor_col) = app.input_cursor_line_col();
    let max_content_lines = area.height.saturating_sub(7).max(1) as usize;
    let content_lines = lines.len().max(1).min(max_content_lines);
    let window_start = cursor_line.saturating_sub(content_lines.saturating_sub(1));
    let window_end = (window_start + content_lines).min(lines.len().max(1));
    let shown_lines = &lines[window_start..window_end];

    let dialog_h = (shown_lines.len() as u16 + 3)
        .max(4)
        .min(area.height.saturating_sub(2).max(1));
    let create_area = Rect::new(
        (area.width.saturating_sub(dialog_w)) / 2,
        (area.height.saturating_sub(dialog_h)) / 2,
        dialog_w,
        dialog_h,
    );

    ui::panels::clear_for_dialog(f, create_area, &active_theme);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(title)
        .title_style(Style::default().fg(active_theme.text_normal))
        .border_style(Style::default().fg(active_theme.border));
    let input_area = block.inner(create_area);
    f.render_widget(block, create_area);

    let create_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(1)])
        .split(input_area);
    let list_area = create_chunks[0];
    let help_area = create_chunks[1];

    let mut rendered_lines: Vec<Line> = Vec::new();
    let mut cursor_x = list_area.x;
    for (idx, line) in shown_lines.iter().enumerate() {
        let is_dir = if app.mode == AppMode::NewFolder {
            true
        } else {
            line.trim_start().starts_with('/')
        };
        let icon_name = if is_dir {
            line.trim_start().trim_start_matches('/').trim()
        } else {
            line.trim()
        };
        let (icon_glyph, icon_style) = App::icon_for_name(
            icon_name,
            is_dir,
            app.show_icons,
            app.nerd_font_active,
            false,
            app.active_theme,
        );
        let mut spans = Vec::new();
        if app.show_icons && !icon_glyph.is_empty() {
            spans.push(Span::styled(format!("{} ", icon_glyph), icon_style));
        }
        let mut text = line.to_string();
        if window_start + idx == cursor_line {
            let icon_w = ui::ansi::spans_width(&spans) as u16;
            let avail_w = list_area.width.saturating_sub(icon_w) as usize;
            let (visible, column) = input_view(line, cursor_col, avail_w);
            text = visible;
            cursor_x += icon_w + column;
        }
        spans.push(Span::styled(
            text,
            Style::default().fg(active_theme.text_normal),
        ));
        rendered_lines.push(Line::from(spans));
    }
    f.render_widget(Paragraph::new(rendered_lines), list_area);
    f.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "(/name = folder, name = file)  Alt+Enter: new line",
            Style::default().fg(active_theme.text_dim),
        ))),
        help_area,
    );

    app.clamp_input_cursor();
    let visible_cursor_line = cursor_line.saturating_sub(window_start);
    let cursor_y = list_area.y + visible_cursor_line as u16;
    f.set_cursor_position((
        cursor_x.min(list_area.x + list_area.width.saturating_sub(1)),
        cursor_y.min(list_area.y + list_area.height.saturating_sub(1)),
    ));
}

/// What kind of remote `entry` is, and where it leads.
fn remote_details(entry: &RemoteEntry) -> (&'static str, String) {
    match entry {
        RemoteEntry::Ssh(h) => {
            let user_at_host = match &h.user {
                Some(u) => format!("{}@{}", u, h.hostname),
                None => h.hostname.clone(),
            };
            let port_str = h.port.map(|p| format!(":{}", p)).unwrap_or_default();
            ("ssh", format!("{}{}", user_at_host, port_str))
        }
        RemoteEntry::Rclone { rtype, .. } => ("rclone", rtype.clone()),
        RemoteEntry::ArchiveMount { mount_path, .. } => {
            ("zip", mount_path.to_string_lossy().into_owned())
        }
        RemoteEntry::LocalMount {
            mount_path, source, ..
        } => (
            "mount",
            format!("{}: {}", source, mount_path.to_string_lossy()),
        ),
    }
}

pub(crate) fn render_ssh_picker_overlay(
    f: &mut Frame,
    app: &mut App,
    ctx: &RenderCtx,
    tab_overlay_anchor: Rect,
) {
    let active_theme = ctx.theme;
    let ssh_popup_w = tab_overlay_anchor.width;
    let ssh_content_w = ssh_popup_w.saturating_sub(2) as usize;
    let ssh_row_inner_w = ssh_content_w.saturating_sub(2);
    let type_w = 6usize;
    let details: Vec<(&str, String)> = app.remote.entries.iter().map(remote_details).collect();
    let widest = |widths: &mut dyn Iterator<Item = usize>| widths.max().unwrap_or(0);
    let names = &mut app.remote.entries.iter().map(|e| e.alias().width());
    // A space before each column and room for the "mounted" mark. Names get what
    // they need, but leave a third for the details if those need it.
    let room = ssh_row_inner_w.saturating_sub(type_w + 3 + 11);
    let detail_need = widest(&mut details.iter().map(|(_, detail)| detail.width()));
    let alias_w = widest(names).min(room - detail_need.min(room / 3));

    let mut lines: Vec<Line> = vec![Line::from("")];
    if app.remote.entries.is_empty() {
        lines.push(Line::from(if app.remote.rclone_rx.is_some() {
            Span::styled(
                " looking for rclone remotes…",
                Style::default().fg(active_theme.text_dim),
            )
        } else {
            Span::styled(
                " No SSH/rclone/media mounts or mounted archives found",
                Style::default().fg(active_theme.error),
            )
        }));
    } else {
        for (i, (entry, (type_tag, detail))) in app.remote.entries.iter().zip(details).enumerate() {
            let is_selected = i == app.remote.picker_selection;
            let is_mounted = app.is_remote_mounted(entry);
            let is_connecting = app.is_remote_connecting(entry);
            let has_failed = app.remote.has_failed(entry);
            let mount_tag = if is_mounted {
                "  \u{25cf} mounted"
            } else if is_connecting {
                "  connecting…"
            } else if has_failed {
                "  \u{d7} failed"
            } else {
                ""
            };
            let type_col = format!("{:<width$}", type_tag, width = type_w);
            let alias = truncate_display_width(entry.alias(), alias_w);
            let alias_pad = alias_w.saturating_sub(UnicodeWidthStr::width(alias.as_str()));
            let alias_col = format!("{alias}{}", " ".repeat(alias_pad));
            // Three spaces between the columns, then the tag.
            let taken = type_w + alias_w + 3 + UnicodeWidthStr::width(mount_tag);
            let detail_col = truncate_display_width(&detail, ssh_row_inner_w.saturating_sub(taken));
            let label = format!(" {type_col} {alias_col} {detail_col}");
            let style = if is_selected {
                Style::default()
                    .fg(active_theme.selection_fg())
                    .bg(active_theme.bg_selected)
                    .add_modifier(Modifier::BOLD)
            } else if is_mounted {
                Style::default().fg(active_theme.success)
            } else if has_failed {
                Style::default().fg(active_theme.error)
            } else {
                Style::default().fg(active_theme.text_normal)
            };
            let (left_cap, right_cap) =
                ui::panels::selector_edge_spans(is_selected, &active_theme, app.nerd_font_active);
            let tag_style = match (is_selected, has_failed) {
                (true, true) => style.fg(ensure_contrast(
                    active_theme.error,
                    active_theme.bg_selected,
                )),
                _ => style,
            };
            let used_w = label.width() + mount_tag.width();
            lines.push(Line::from(vec![
                left_cap,
                Span::styled(label, style),
                Span::styled(mount_tag, tag_style),
                Span::styled(" ".repeat(ssh_row_inner_w.saturating_sub(used_w)), style),
                right_cap,
            ]));
        }
    }
    let (layout, note) = app.remote_picker_layout(tab_overlay_anchor);
    let ssh_area = layout.area;
    f.render_widget(Clear, ssh_area);
    let ssh_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(App::panel_tab_bar_line(
            app.panel_tab,
            app.active_theme,
            app.nerd_font_active,
            ssh_area.width.saturating_sub(3),
        ))
        .title_style(Style::default().fg(active_theme.text_normal))
        .style(
            Style::default()
                .bg(active_theme.bg_panel)
                .fg(active_theme.text_normal),
        )
        .border_style(Style::default().fg(active_theme.divider));
    f.render_widget(ssh_block, ssh_area);
    f.render_widget(
        Paragraph::new(Span::styled(
            "x",
            Style::default().fg(active_theme.text_normal),
        )),
        App::tabbed_overlay_close_area(ssh_area),
    );
    let total_rows = lines.len();
    f.render_widget(
        Paragraph::new(lines).scroll((layout.offset as u16, 0)),
        layout.content,
    );
    if total_rows > layout.content.height as usize {
        ui::scrollbar::render_scrollbar_track(
            f,
            layout.scrollbar(),
            total_rows,
            layout.content.height as usize,
            layout.offset,
            active_theme.accent_primary,
            active_theme.divider,
        );
    }
    let note_lines = std::iter::once(Line::from("")).chain(note.into_iter().map(|line| {
        Line::from(Span::styled(
            format!(" {line}"),
            Style::default().fg(active_theme.error),
        ))
    }));
    f.render_widget(Paragraph::new(note_lines.collect::<Vec<_>>()), layout.note);
    let ssh_footer_entries = app.remote_picker_keys();
    ui::panels::render_shortcut_footer(
        f,
        layout.footer,
        &ssh_footer_entries,
        app.active_theme,
        app.nerd_font_active,
        &mut app.footer_shortcut_zones,
    );
}
