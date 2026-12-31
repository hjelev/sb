use super::*;
use crate::ui::list_metrics::*;

pub(crate) fn render_table(f: &mut Frame, app: &mut App, ctx: &RenderCtx) -> TableLayout {
    let active_theme = ctx.theme;
    let chunks = [ctx.main, ctx.footer];
    let header_reserved_rows = ctx.header_rows;

    // --- Table ---
    let content_area = Rect::new(
        chunks[0].x,
        chunks[0].y + header_reserved_rows,
        chunks[0].width,
        chunks[0].height.saturating_sub(header_reserved_rows),
    );
    let (list_frame_area, preview_frame_area) = if let Some((left, right)) = app.split(content_area)
    {
        (left, Some(right))
    } else {
        (content_area, None)
    };

    if app.is_preview_mode() || app.is_dual_panel_mode() {
        let path_text = if app.mode == AppMode::PathEditing {
            app.input_buffer.clone()
        } else {
            app.current_dir_display_path_with_filter()
        };
        let left_title = build_panel_title(
            &app.left.dir,
            path_text,
            app.mode == AppMode::PathEditing,
            list_frame_area.width,
            &title_style(app, active_theme),
        );

        let title_width = left_title.width();
        let left_border_color = if app.is_dual_panel_mode() {
            if app.active_panel == crate::DualPanelSide::Left {
                active_theme.text_normal
            } else {
                active_theme.border
            }
        } else if app.preview_focus_is_preview() {
            active_theme.border
        } else {
            active_theme.text_normal
        };
        let left_block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .title(left_title)
            .border_style(Style::default().fg(left_border_color));
        let left_block = left_block.style(
            Style::default()
                .bg(active_theme.bg_panel)
                .fg(active_theme.text_normal),
        );
        f.render_widget(left_block, list_frame_area);
        render_panel_sort(
            f,
            list_frame_area,
            title_width,
            app.left.sort_mode,
            &active_theme,
        );
    }

    let term_w = if app.is_preview_mode() || app.is_dual_panel_mode() {
        list_frame_area.width.saturating_sub(2)
    } else {
        chunks[0].width
    };
    let (show_size, show_date) = metric_columns_shown(term_w);
    let show_meta = !app.is_preview_mode() && !app.is_dual_panel_mode() && term_w >= 90;
    let show_group = show_meta && app.left.list_aggregates.groups_differ;
    let show_owner = show_meta && app.left.list_aggregates.owners_differ;
    let show_pct = app.size.folder_size_enabled && show_size && term_w >= 60;
    let perms_width = 11usize;
    // At least as wide as their headers.
    let group_width = app.meta.group_width.max(5);
    let owner_width = app.meta.owner_width.max(5);
    let size_width = if show_size {
        app.left.list_aggregates.max_size_width.max(6)
    } else {
        1
    };
    let pct_width = 4usize;
    let date_width = DATE_WIDTH;
    let today = chrono::Local::now().date_naive();
    // Aggregates are precomputed when the render cache is (re)built; the render
    // path only gates them by the column-visibility flags here.
    let size_min_max = if show_size {
        app.left.list_aggregates.size_min_max
    } else {
        None
    };
    let left_total_for_pct = if show_pct {
        app.left.list_aggregates.percent_total
    } else {
        None
    };
    let date_rank_by_ts = &app.left.list_aggregates.date_rank_by_ts;
    let left_pill_color = if app.right_panel_active() {
        active_theme.bg_inactive_panel
    } else {
        active_theme.bg_selected
    };

    // While typing in the folder-filter box the list has no focus, so don't
    // highlight a row; Down then visibly lands on the first match.
    let hide_selection = app.mode == AppMode::FolderFilter && app.folder_filter_on_left();

    let table_area = if app.is_preview_mode() || app.is_dual_panel_mode() {
        Rect::new(
            list_frame_area.x + 1,
            list_frame_area.y + 1,
            list_frame_area.width.saturating_sub(2),
            list_frame_area.height.saturating_sub(2),
        )
    } else {
        content_area
    };
    let table_area = if app.folder_filter_on_left() {
        render_folder_filter_box(
            f,
            app,
            table_area,
            active_theme,
            app.mode == AppMode::FolderFilter,
        )
    } else {
        table_area
    };
    let needs_scroll = app.left.entries.len() > table_area.height as usize;
    let can_draw_scrollbar =
        app.mode_shows_main_scrollbar() && table_area.width > 2 && needs_scroll;
    let list_area = if can_draw_scrollbar {
        Rect::new(
            table_area.x,
            table_area.y,
            table_area.width.saturating_sub(1),
            table_area.height,
        )
    } else {
        table_area
    };
    // The last column is for the end of the cursor row.
    let table_render_area = Rect::new(
        list_area.x,
        list_area.y,
        list_area.width.saturating_sub(1),
        list_area.height,
    );
    let mut columns: Vec<usize> = Vec::new();
    columns.extend(show_meta.then_some(perms_width));
    columns.extend(show_group.then_some(group_width));
    columns.extend(show_owner.then_some(owner_width));
    columns.extend(show_size.then_some(size_width));
    columns.extend(show_pct.then_some(pct_width));
    columns.extend(show_date.then_some(date_width));
    let name_width = name_column_width(table_render_area.width, &columns);
    if !app.is_preview_mode() && !app.is_dual_panel_mode() {
        let mut headers: Vec<Column> = Vec::new();
        headers.extend(show_meta.then_some(("Permissions", perms_width, false, None)));
        headers.extend(show_group.then_some(("Group", group_width, true, None)));
        headers.extend(show_owner.then_some(("Owner", owner_width, false, None)));
        headers.extend(show_size.then_some(("Size", size_width, true, Some(SortColumn::Size))));
        headers.extend(show_pct.then_some(("%", pct_width, true, None)));
        headers.extend(show_date.then_some((
            "Modified",
            date_width,
            false,
            Some(SortColumn::Modified),
        )));
        let mode = app.left.sort_mode;
        let icon_width = match (app.show_icons, app.nerd_font_active) {
            (false, _) => 0,
            (true, true) => 2,
            (true, false) => 3,
        };
        let lead = 1 + if app.no_color { 3 } else { 0 } + icon_width;
        let line = content_area.y.saturating_sub(1);
        render_column_headers(
            f,
            table_render_area,
            line,
            lead,
            &headers,
            mode,
            &active_theme,
        );
    }
    app.page_size = (table_render_area.height as usize).saturating_sub(1).max(1);

    // Build `Row`s only for the rows the table will actually show: with
    // tens of thousands of entries, formatting every row on every frame
    // dominated render time. The scroll window mirrors ratatui's own.
    let entry_count = app.left.entry_render_cache.len();
    clamp_table_selection(&mut app.left.table_state, entry_count);
    let row_window = visible_row_window(
        entry_count,
        app.left.table_state.offset(),
        app.left.table_state.selected(),
        table_render_area.height as usize,
    );
    let (row_start, row_end) = row_window.unwrap_or((0, 0));

    let look = RowLook::new(app, active_theme, left_pill_color);
    let list_row = |idx: usize, entry| ListRow {
        entry,
        tree_prefix: app.left.tree_row_prefixes.get(idx).map_or("", |s| s),
        note: app
            .notes
            .by_name
            .get(&entry.raw_name)
            .filter(|_| !app.hide_notes)
            .map_or("", |s| s),
        selected: !hide_selection && idx == app.left.selected_index,
        marked: app.left.marked_indices.contains(&idx),
    };
    let rows: Vec<Row> = app
        .left
        .entry_render_cache
        .iter()
        .enumerate()
        .skip(row_start)
        .take(row_end - row_start)
        .map(|(idx, entry_cache)| {
            let row = list_row(idx, entry_cache);
            let on_light = look.on_light(&row);
            let mut cells = vec![Cell::from(look.name_cell(&row, name_width))];
            if show_meta {
                let perms_text = entry_cache.perms_col.trim();
                let perms_spans: Vec<Span> = ui::list_render::permission_gradient_segments(
                    perms_text,
                    perms_width,
                    on_light,
                )
                .into_iter()
                .map(|(text, color)| match color {
                    Some(color) => Span::styled(text, look.text(&row, color)),
                    None => Span::raw(text),
                })
                .collect();
                cells.push(Cell::from(Line::from(perms_spans)));
            }
            if show_group {
                cells.push(Cell::from(Span::styled(
                    format!("{:>width$}", entry_cache.group_name, width = group_width),
                    look.text(&row, active_theme.meta_group),
                )));
            }
            if show_owner {
                cells.push(Cell::from(Span::styled(
                    format!("{:<width$}", entry_cache.owner_name, width = owner_width),
                    look.text(&row, active_theme.meta_owner),
                )));
            }
            let size_color = ui::list_temperature::size_color_for(
                entry_cache.size_bytes,
                size_min_max,
                on_light,
            );
            let date_color = ui::list_temperature::date_color_for(
                entry_cache.modified_unix,
                date_rank_by_ts,
                on_light,
            );
            push_metric_cells(
                &mut cells,
                entry_cache,
                &MetricColumns {
                    size: show_size.then_some((size_width, look.text(&row, size_color))),
                    pct: show_pct.then_some((pct_width, left_total_for_pct)),
                    date: show_date.then_some((look.text(&row, date_color), today)),
                },
            );
            Row::new(cells).style(look.row_style(&row))
        })
        .collect();
    // A name too long for its column is shown across the whole cursor row, in
    // place of the other columns.
    let long_name = app
        .left
        .table_state
        .selected()
        .filter(|_| !hide_selection)
        .and_then(|idx| {
            let entry_cache = app.left.entry_render_cache.get(idx)?;
            let row = list_row(idx, entry_cache);
            if look.name_fits(&row, name_width) {
                return None;
            }
            let mut entry = entry_cache.clone();
            entry.icon_style = entry.icon_style.fg(active_theme.text_normal);
            entry.name_style = entry.name_style.fg(active_theme.text_normal);
            let row = ListRow {
                entry: &entry,
                ..row
            };
            let line = look.name_cell(&row, table_render_area.width as usize);
            Some((idx, line.style(look.row_style(&row))))
        });

    let mut col_constraints: Vec<Constraint> = vec![Constraint::Min(0)];
    if show_meta {
        col_constraints.push(Constraint::Length(perms_width as u16));
    }
    if show_group {
        col_constraints.push(Constraint::Length(group_width as u16));
    }
    if show_owner {
        col_constraints.push(Constraint::Length(owner_width as u16));
    }
    push_metric_constraints(
        &mut col_constraints,
        show_size,
        size_width,
        show_pct,
        pct_width,
        show_date,
        date_width,
    );
    let table = Table::new(rows, col_constraints)
        .row_highlight_style(Style::default())
        .highlight_symbol("");

    render_table_window(
        f,
        table,
        table_render_area,
        &mut app.left.table_state,
        row_window,
    );

    if app.left.entries.is_empty() {
        let message = if app.left.folder_filter.is_some() {
            "Nothing here matches the filter."
        } else {
            "No files or folders yet. Use the 'n' button to break the silence."
        };
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                message,
                Style::default()
                    .fg(active_theme.text_dim)
                    .add_modifier(Modifier::ITALIC),
            )))
            .alignment(Alignment::Left),
            table_render_area,
        );
    }

    if let Some((idx, line)) = long_name
        && let Some(row) = idx.checked_sub(app.left.table_state.offset())
        && row < table_render_area.height as usize
    {
        let row_area = Rect::new(
            table_render_area.x,
            table_render_area.y + row as u16,
            table_render_area.width,
            1,
        );
        let style = line.style;
        f.render_widget(Clear, row_area);
        f.render_widget(Paragraph::new(line).style(style), row_area);
    }

    if !hide_selection {
        look.render_cursor_end(f, table_render_area, &app.left.table_state);
    }

    TableLayout {
        list_frame_area,
        preview_frame_area,
        table_area,
        can_draw_scrollbar,
        list_area,
    }
}
