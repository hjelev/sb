//! Scrollbar + preview-pane rendering. Split from render_table.rs.
use super::*;
use crate::ui::list_metrics::*;

pub(crate) fn render_scrollbar_and_preview(
    f: &mut Frame,
    app: &mut App,
    ctx: &RenderCtx,
    tl: &TableLayout,
) {
    let active_theme = ctx.theme;
    let chunks = [ctx.main, ctx.footer];
    let list_frame_area = tl.list_frame_area;
    let preview_frame_area = tl.preview_frame_area;
    let table_area = tl.table_area;
    let can_draw_scrollbar = tl.can_draw_scrollbar;
    let list_area = tl.list_area;
    // --- Bottom divider border ---
    let bottom_border_y = table_area.y + table_area.height;
    if !app.is_preview_mode()
        && !app.is_dual_panel_mode()
        && app.mode_shows_main_scrollbar()
        && bottom_border_y < chunks[0].y + chunks[0].height
    {
        f.render_widget(
            Block::default()
                .borders(Borders::TOP)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(active_theme.border)),
            Rect::new(chunks[0].x, bottom_border_y, chunks[0].width, 1),
        );
    }

    if can_draw_scrollbar {
        let sb_area = Rect::new(
            if app.is_preview_mode() || app.is_dual_panel_mode() {
                list_frame_area.x + list_frame_area.width.saturating_sub(1)
            } else {
                table_area.x + table_area.width.saturating_sub(1)
            },
            table_area.y,
            1,
            table_area.height,
        );
        let visible_rows = list_area.height.max(1) as usize;
        ui::scrollbar::render_scrollbar_track(
            f,
            sb_area,
            app.left.entries.len(),
            visible_rows,
            app.left.table_state.offset(),
            active_theme.divider,
            active_theme.border,
        );
    }

    app.preview.native_area = None;
    if let Some(preview_area) = preview_frame_area {
        if app.is_preview_mode() {
            let title_path = app.preview.target_path.clone().or_else(|| {
                app.left
                    .entries
                    .get(app.left.selected_index)
                    .map(|e| e.path())
            });
            let preview_title = if let Some(path) = title_path {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .filter(|n| !n.is_empty())
                    .unwrap_or("Preview")
                    .to_string();
                // From the list row: drawing must not touch the filesystem.
                let (icon_glyph, icon_style) = app
                    .left
                    .entry_render_cache
                    .get(app.left.selected_index)
                    .map(|row| (row.icon_glyph.clone(), row.icon_style))
                    .unwrap_or_default();
                let title_width = preview_area.width.saturating_sub(2) as usize;
                let icon_width = if icon_glyph.is_empty() {
                    0
                } else {
                    UnicodeWidthStr::width(icon_glyph.as_str()) + 1
                };
                let prefix_width = 1 + icon_width;
                let name_max_width = title_width.saturating_sub(prefix_width).max(1);
                let display_name = truncate_display_width(&name, name_max_width);

                let mut spans = Vec::new();
                spans.push(Span::raw(" "));
                if !icon_glyph.is_empty() {
                    spans.push(Span::styled(icon_glyph, icon_style));
                    spans.push(Span::raw(" "));
                }
                spans.push(Span::styled(
                    display_name.clone(),
                    Style::default().fg(active_theme.text_normal),
                ));

                let used_width = prefix_width + UnicodeWidthStr::width(display_name.as_str());
                if used_width < title_width {
                    spans.push(Span::raw(" "));
                }
                Line::from(spans)
            } else {
                Line::from(Span::raw(" Preview "))
            };

            let preview_block = Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .title(preview_title)
                .border_style(Style::default().fg(if app.preview_focus_is_preview() {
                    active_theme.text_normal
                } else {
                    active_theme.border
                }))
                .style(
                    Style::default()
                        .bg(active_theme.bg_panel)
                        .fg(active_theme.text_normal),
                );
            let preview_inner = preview_block.inner(preview_area);
            f.render_widget(preview_block, preview_area);

            let preview_chunks = if app.preview.footer.is_some() && preview_inner.height > 1 {
                Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([Constraint::Min(1), Constraint::Length(1)])
                    .split(preview_inner)
            } else {
                Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([Constraint::Min(1), Constraint::Length(0)])
                    .split(preview_inner)
            };
            let preview_body = preview_chunks[0];
            let preview_footer_area = preview_chunks[1];

            let is_image = app.preview.image_rgb.is_some();
            let wrap = app.preview.wrap && !is_image;
            let is_directory_preview = app.preview.target_is_dir;
            // Every content line as styled spans; previews are capped at a
            // few hundred lines, so laying them all out per draw is cheap and
            // gives exact wrapped-row counts and the widest line.
            let content: Vec<Vec<Span<'static>>> = if is_image {
                Vec::new()
            } else {
                app.preview
                    .lines
                    .iter()
                    .enumerate()
                    .map(|(idx, line)| {
                        if is_directory_preview {
                            ui::preview::render_directory_preview_line(
                                line,
                                app.preview.line_kinds.get(idx).copied(),
                            )
                            .spans
                        } else {
                            ui::ansi::parse_ansi_line(line)
                        }
                    })
                    .collect()
            };
            let body_rows = preview_body.height as usize;
            // Display rows plus the first row of each source line. Wrapping
            // at full width first; if that needs a scrollbar, re-wrap one
            // column narrower to make room for it.
            let (rows, row_starts) = if wrap {
                let full = wrap_preview_content(&content, preview_body.width as usize);
                if full.0.len() > body_rows && preview_body.width > 2 {
                    wrap_preview_content(&content, preview_body.width as usize - 1)
                } else {
                    full
                }
            } else {
                let starts = (0..content.len()).collect();
                (content, starts)
            };
            let total_rows = if is_image {
                app.preview.lines.len()
            } else {
                rows.len()
            };

            let preview_needs_scroll = total_rows > body_rows;
            let preview_can_draw_scrollbar = preview_body.width > 2 && preview_needs_scroll;
            let preview_text_area = if preview_can_draw_scrollbar {
                Rect::new(
                    preview_body.x,
                    preview_body.y,
                    preview_body.width.saturating_sub(1),
                    preview_body.height,
                )
            } else {
                preview_body
            };

            app.preview.native_area = Some(preview_text_area);

            let visible_rows = preview_text_area.height.max(1) as usize;
            app.preview.page_rows = visible_rows;
            app.preview.row_count = total_rows;
            app.preview.text_cols = preview_text_area.width as usize;
            app.preview.max_cols = if wrap {
                0
            } else {
                rows.iter()
                    .map(|r| ui::ansi::spans_width(r))
                    .max()
                    .unwrap_or(0)
            };
            if wrap {
                app.preview.row_starts.clone_from(&row_starts);
            }
            if let Some(line) = app.preview.top_line_after_toggle.take() {
                app.preview.scroll_offset = row_starts.get(line).copied().unwrap_or(0);
            }
            let max_scroll = total_rows.saturating_sub(visible_rows);
            let offset = app.preview.scroll_offset.min(max_scroll);
            app.preview.scroll_offset = offset;
            let h_offset = app
                .preview
                .h_offset
                .min(app.preview.max_cols.saturating_sub(app.preview.text_cols));
            app.preview.h_offset = h_offset;

            let preview_protocol = app.pane_image_protocol();
            let native_pane_image = app.is_preview_mode()
                && matches!(
                    preview_protocol,
                    crate::integration::probe::TerminalImageProtocol::Kitty
                        | crate::integration::probe::TerminalImageProtocol::Iterm2Inline
                        | crate::integration::probe::TerminalImageProtocol::Sixel
                )
                && app.preview.image_rgb.is_some();

            let rendered_lines: Vec<Line> = if let Some((ref rgb, iw, ih)) = app.preview.image_rgb {
                if native_pane_image {
                    vec![
                        Line::from(Span::raw(" ".repeat(preview_text_area.width as usize)));
                        preview_text_area.height as usize
                    ]
                } else {
                    App::halfblock_lines(
                        rgb,
                        iw,
                        ih,
                        preview_text_area.width,
                        preview_text_area.height,
                    )
                }
            } else {
                let mut tlines: Vec<Line> = rows
                    .into_iter()
                    .skip(offset)
                    .take(visible_rows)
                    .map(|row| Line::from(ui::ansi::skip_columns(row, h_offset)))
                    .collect();
                if tlines.is_empty() {
                    tlines.push(Line::from(Span::styled(
                        "No preview",
                        Style::default().fg(active_theme.text_dim),
                    )));
                }
                tlines
            };
            f.render_widget(Paragraph::new(rendered_lines), preview_text_area);

            // Position in the text, left of the footer: source lines shown
            // ("41–80/220", the same with wrap on) and the first visible
            // column when scrolled sideways.
            if (preview_needs_scroll || h_offset > 0) && !is_image && preview_footer_area.height > 0
            {
                let line_of_row = |row: usize| {
                    row_starts
                        .partition_point(|&start| start <= row)
                        .saturating_sub(1)
                };
                let total = app.preview.lines.len();
                let first = line_of_row(offset) + 1;
                let last = (line_of_row((offset + visible_rows).min(total_rows).saturating_sub(1))
                    + 1)
                .min(total);
                let mut label = format!("{}–{}/{}", first, last, total);
                if h_offset > 0 {
                    label.push_str(&format!(" · col {}", h_offset + 1));
                }
                f.render_widget(
                    Paragraph::new(Line::from(Span::styled(
                        label,
                        Style::default().fg(active_theme.text_dim),
                    ))),
                    preview_footer_area,
                );
            }
            if let Some(footer_text) = app.preview.footer.as_ref()
                && preview_footer_area.height > 0
            {
                f.render_widget(
                    Paragraph::new(Line::from(Span::styled(
                        footer_text.as_str(),
                        Style::default().fg(active_theme.divider),
                    )))
                    .alignment(Alignment::Right),
                    preview_footer_area,
                );
            }

            if preview_can_draw_scrollbar {
                let sb_area = Rect::new(
                    preview_area.x + preview_area.width.saturating_sub(1),
                    preview_body.y,
                    1,
                    preview_body.height,
                );
                ui::scrollbar::render_scrollbar_track(
                    f,
                    sb_area,
                    total_rows,
                    visible_rows,
                    offset,
                    active_theme.divider,
                    active_theme.border,
                );
            }
        } else if app.is_dual_panel_mode() {
            let right_path: &std::path::PathBuf = if app.right.dir.as_os_str().is_empty() {
                &app.left.dir
            } else {
                &app.right.dir
            };
            let right_title = build_panel_title(
                right_path,
                app.display_path_for(right_path),
                false,
                preview_area.width,
                &title_style(app, active_theme),
            );

            let title_width = right_title.width();
            let right_block = Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .title(right_title)
                .border_style(Style::default().fg(
                    if app.active_panel == crate::DualPanelSide::Right {
                        active_theme.text_normal
                    } else {
                        active_theme.border
                    },
                ))
                .style(
                    Style::default()
                        .bg(active_theme.bg_panel)
                        .fg(active_theme.text_normal),
                );
            f.render_widget(right_block, preview_area);
            render_panel_sort(
                f,
                preview_area,
                title_width,
                app.right.sort_mode,
                &active_theme,
            );
            let right_body_area = Rect::new(
                preview_area.x + 1,
                preview_area.y + 1,
                preview_area.width.saturating_sub(2),
                preview_area.height.saturating_sub(2),
            );
            let right_body_area = if app.folder_filter_on_right() {
                render_folder_filter_box(
                    f,
                    app,
                    right_body_area,
                    active_theme,
                    app.mode == AppMode::FolderFilter,
                )
            } else {
                right_body_area
            };

            let right_term_w = right_body_area.width.max(1);
            let (right_show_size, right_show_date) = metric_columns_shown(right_term_w);
            let right_show_pct =
                app.size.folder_size_enabled && right_show_size && right_term_w >= 60;
            let right_size_min_max = if right_show_size {
                app.right.list_aggregates.size_min_max
            } else {
                None
            };
            let right_date_rank_by_ts = &app.right.list_aggregates.date_rank_by_ts;
            let right_size_width = if right_show_size {
                app.right.list_aggregates.max_size_width.max(6)
            } else {
                1
            };
            let right_pct_width = 4usize;
            let right_date_width = DATE_WIDTH;
            let today = chrono::Local::now().date_naive();
            let right_total_for_pct = if right_show_pct {
                app.right.list_aggregates.percent_total
            } else {
                None
            };
            let right_table_render_area = Rect::new(
                right_body_area.x,
                right_body_area.y,
                right_body_area.width.saturating_sub(1),
                right_body_area.height,
            );
            let mut right_columns: Vec<usize> = Vec::new();
            right_columns.extend(right_show_size.then_some(right_size_width));
            right_columns.extend(right_show_pct.then_some(right_pct_width));
            right_columns.extend(right_show_date.then_some(right_date_width));
            let right_name_width = name_column_width(right_table_render_area.width, &right_columns);
            let right_pill_color = if app.active_panel == crate::DualPanelSide::Right {
                active_theme.bg_selected
            } else {
                active_theme.bg_inactive_panel
            };

            // Only the visible rows are built (see `visible_row_window`).
            app.right.table_state.select(Some(app.right.selected_index));
            let right_count = app.right.entry_render_cache.len();
            clamp_table_selection(&mut app.right.table_state, right_count);
            let right_window = visible_row_window(
                right_count,
                app.right.table_state.offset(),
                app.right.table_state.selected(),
                right_table_render_area.height as usize,
            );
            let (right_start, right_end) = right_window.unwrap_or((0, 0));
            let look = RowLook::new(app, active_theme, right_pill_color);
            let right_rows: Vec<Row> = app
                .right
                .entry_render_cache
                .iter()
                .enumerate()
                .skip(right_start)
                .take(right_end - right_start)
                .map(|(idx, entry_cache)| {
                    let row = ListRow {
                        entry: entry_cache,
                        tree_prefix: app.right.tree_row_prefixes.get(idx).map_or("", |s| s),
                        note: app
                            .notes
                            .right_by_name
                            .get(&entry_cache.raw_name)
                            .filter(|_| !app.hide_notes)
                            .map_or("", |s| s),
                        selected: idx == app.right.selected_index,
                        marked: app.right.marked_indices.contains(&idx),
                    };
                    let on_light = look.on_light(&row);
                    let mut cells = vec![Cell::from(look.name_cell(&row, right_name_width))];
                    let size_color = ui::list_temperature::size_color_for(
                        entry_cache.size_bytes,
                        right_size_min_max,
                        on_light,
                    );
                    let date_color = ui::list_temperature::date_color_for(
                        entry_cache.modified_unix,
                        right_date_rank_by_ts,
                        on_light,
                    );
                    push_metric_cells(
                        &mut cells,
                        entry_cache,
                        &MetricColumns {
                            size: right_show_size
                                .then_some((right_size_width, look.text(&row, size_color))),
                            pct: right_show_pct.then_some((right_pct_width, right_total_for_pct)),
                            date: right_show_date.then_some((look.text(&row, date_color), today)),
                        },
                    );
                    Row::new(cells).style(look.row_style(&row))
                })
                .collect();

            let mut right_constraints: Vec<Constraint> = vec![Constraint::Min(0)];
            push_metric_constraints(
                &mut right_constraints,
                right_show_size,
                right_size_width,
                right_show_pct,
                right_pct_width,
                right_show_date,
                right_date_width,
            );
            let right_table = Table::new(right_rows, right_constraints)
                .row_highlight_style(Style::default())
                .highlight_symbol("");
            render_table_window(
                f,
                right_table,
                right_table_render_area,
                &mut app.right.table_state,
                right_window,
            );

            look.render_cursor_end(f, right_table_render_area, &app.right.table_state);

            // Render right panel scrollbar
            let right_needs_scroll = app.right.entries.len() > right_body_area.height as usize;
            let right_can_draw_scrollbar = right_body_area.width > 2 && right_needs_scroll;
            if right_can_draw_scrollbar {
                let right_sb_area = Rect::new(
                    preview_area.x + preview_area.width.saturating_sub(1),
                    right_body_area.y,
                    1,
                    right_body_area.height,
                );
                let right_visible_rows = right_body_area.height.max(1) as usize;
                ui::scrollbar::render_scrollbar_track(
                    f,
                    right_sb_area,
                    app.right.entries.len(),
                    right_visible_rows,
                    app.right.table_state.offset(),
                    active_theme.divider,
                    active_theme.border,
                );
            }
        }
    }

    if app.is_preview_mode() || app.is_dual_panel_mode() {
        let active_side = if app.is_dual_panel_mode() {
            app.active_panel
        } else {
            crate::DualPanelSide::Left
        };
        let active_status = if app.copy.rx.is_none() && app.archive.rx.is_none() {
            app.selected_total_size_status_for(active_side)
        } else {
            None
        }
        .or_else(|| app.panel_status_message(active_side).map(|s| s.to_string()));

        let use_preview_frame = (app.is_dual_panel_mode()
            && active_side == crate::DualPanelSide::Right)
            || (app.is_preview_mode() && app.preview_focus_is_preview());
        let active_frame_area = if use_preview_frame {
            preview_frame_area
        } else {
            Some(list_frame_area)
        };

        if let (Some(status_text), Some(frame_area)) = (active_status, active_frame_area) {
            let lower_msg = status_text.to_ascii_lowercase();
            let selected_total_is_shown = lower_msg.starts_with("selected:");
            let is_error = crate::ui::status::is_error_message(&status_text);
            let msg_style = if selected_total_is_shown {
                Style::default().fg(active_theme.git_added)
            } else if app.copy.rx.is_some() || app.archive.rx.is_some() {
                Style::default().fg(active_theme.git_modified)
            } else if is_error {
                Style::default().fg(active_theme.git_deleted)
            } else {
                Style::default().fg(active_theme.text_normal)
            };
            let msg_area = Rect::new(
                frame_area.x.saturating_add(1),
                frame_area.y + frame_area.height.saturating_sub(1),
                frame_area.width.saturating_sub(2),
                1,
            );
            if msg_area.width > 0 {
                let decorated = app.decorate_footer_message(&status_text);
                let core = format!("─── {} ", decorated);
                let width = msg_area.width as usize;
                let core_len = core.chars().count();
                let line_msg = if core_len >= width {
                    core.chars().take(width).collect::<String>()
                } else {
                    format!("{}{}", core, "─".repeat(width - core_len))
                };
                f.render_widget(Paragraph::new(line_msg).style(msg_style), msg_area);
            }
        }
    }
}

/// Wrap every content line to `width` columns: the display rows, and the
/// index of the first row of each source line.
fn wrap_preview_content(
    content: &[Vec<Span<'static>>],
    width: usize,
) -> (Vec<Vec<Span<'static>>>, Vec<usize>) {
    let mut rows = Vec::with_capacity(content.len());
    let mut starts = Vec::with_capacity(content.len());
    for spans in content {
        starts.push(rows.len());
        rows.extend(ui::ansi::wrap_spans(spans.clone(), width));
    }
    (rows, starts)
}
