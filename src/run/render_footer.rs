use super::*;

pub(crate) fn render_footer(f: &mut Frame, app: &mut App, ctx: &RenderCtx) {
    let active_theme = ctx.theme;
    let chunks = [ctx.main, ctx.footer];
    let header_reserved_rows = ctx.header_rows;

    let spec = ui::theme::theme_spec(app.active_theme);
    let nf = app.nerd_font_active;

    // --- Footer ---
    let panel = app.active_panel_state();
    let total_entries = panel.entries.len();
    let selected_ordinal = total_entries.min(panel.selected_index + 1);
    let ordinal_str = selected_ordinal.to_string();
    let total_str = total_entries.to_string();

    let width = chunks[1].width as usize;

    // Counter rendered as a two-tone pill matching the footer shortcuts: the
    // current index is the (lighter) key segment, the total is the (darker)
    // label segment. A `/` separates them only without the rounded shapes.
    let mut left_spans: Vec<Span> = ui::panels::counter_spans(&ordinal_str, &total_str, nf, spec);
    let mut left_len = ui::ansi::spans_width(&left_spans);
    if !app.clipboard.is_empty() {
        left_len += format!(" │ Clipboard:{}", app.clipboard.len())
            .chars()
            .count();
        left_spans.push(Span::styled(
            " │ ",
            Style::default().fg(active_theme.text_dim),
        ));
        left_spans.push(Span::styled(
            "Clipboard",
            Style::default().fg(active_theme.text_dim),
        ));
        left_spans.push(Span::styled(
            ":",
            Style::default().fg(active_theme.text_dim),
        ));
        left_spans.push(Span::styled(
            app.clipboard.len().to_string(),
            Style::default().fg(active_theme.text_normal),
        ));
    }

    // Key labels (and the click events they synthesize) come from the active
    // keymap so custom bindings stay accurate.
    let sep_w = 1usize; // single space between shortcuts
    let shortcuts = footer_shortcuts(app, width.saturating_sub(left_len + 1));
    let right_len = shortcuts.iter().map(|s| s.width(nf) + sep_w).sum::<usize>();
    let right_len = right_len.saturating_sub(sep_w);

    // Register clickable hit-zones for the footer pills. The vec is cleared
    // once per frame in the draw closure (overlay footers append earlier), so
    // here we only append.
    // The shortcut text sits below the optional top border (normal mode) or on
    // the single footer row (preview/dual panel mode).
    let zone_y = if app.is_preview_mode() || app.is_dual_panel_mode() {
        chunks[1].y
    } else {
        chunks[1].y + 1
    };
    // The right-aligned block begins after the left segment and gap fill.
    let mut zone_x = (chunks[1].x as usize + width.saturating_sub(right_len)) as u16;

    let mut right_spans: Vec<Span> = Vec::new();
    for (idx, shortcut) in shortcuts.iter().enumerate() {
        if idx > 0 {
            right_spans.push(Span::raw(" "));
            zone_x = zone_x.saturating_add(sep_w as u16);
        }
        let pill_w = shortcut.width(nf) as u16;
        app.footer_shortcut_zones
            .push((shortcut.event, zone_x, zone_x + pill_w, zone_y));
        zone_x = zone_x.saturating_add(pill_w);
        right_spans.extend(ui::panels::shortcut_spans(
            &shortcut.key,
            shortcut.label,
            nf,
            spec,
        ));
    }

    let gap = " ".repeat(width.saturating_sub(left_len + right_len));

    let mut status_spans: Vec<Span> = left_spans;
    status_spans.push(Span::raw(gap));
    status_spans.extend(right_spans);
    let status = Line::from(status_spans);
    let footer_block = if app.is_preview_mode() || app.is_dual_panel_mode() {
        Block::default().borders(Borders::NONE)
    } else {
        Block::default()
            .borders(Borders::TOP)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(active_theme.border))
    };
    f.render_widget(Paragraph::new(status).block(footer_block), chunks[1]);
    if !app.is_preview_mode() && !app.is_dual_panel_mode() {
        let selected_total_status = if app.copy.rx.is_none() && app.archive.rx.is_none() {
            app.selected_total_size_status()
        } else {
            None
        };

        let selected_total_is_shown = selected_total_status.is_some();
        let status_line_message = selected_total_status.or_else(|| {
            if app.status_message.is_empty() {
                None
            } else {
                Some(app.status_message.clone())
            }
        });

        if let Some(status_text) = status_line_message {
            let msg_area = Rect::new(chunks[1].x, chunks[1].y, chunks[1].width, 1);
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
            let decorated = app.decorate_footer_message(&status_text);
            let message = decorated.as_str();
            let core = format!("─── {} ", message);
            let core_len = core.chars().count();
            let width = msg_area.width as usize;
            let line_msg = if core_len >= width {
                core.chars().take(width).collect::<String>()
            } else {
                let remaining = width - core_len;
                format!("{}{}", core, "─".repeat(remaining))
            };
            f.render_widget(Paragraph::new(line_msg).style(msg_style), msg_area);
        }
    }

    // Render scrollbar corners on top of all other elements only if no overlay is active
    if app.mode_shows_main_scrollbar() && !app.left.entries.is_empty() {
        let table_area = Rect::new(
            chunks[0].x,
            chunks[0].y + header_reserved_rows,
            chunks[0].width,
            chunks[0].height.saturating_sub(header_reserved_rows),
        );
        if app.is_preview_mode() || app.is_dual_panel_mode() {
            // In split preview mode, extra corner overlays can clash with the
            // rounded pane border; skip the synthetic scrollbar corners.
        } else {
            let can_draw_scrollbar =
                table_area.width > 2 && app.left.entries.len() > table_area.height as usize;
            ui::scrollbar::render_scrollbar_corners(
                f,
                table_area,
                can_draw_scrollbar,
                active_theme.border,
            );
        }
    }
}
