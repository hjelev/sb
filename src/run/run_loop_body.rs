use super::*;

pub(crate) fn run_tui_body(
    terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    app: &mut App,
) -> io::Result<()> {
    let mut deferred_key: Option<KeyEvent> = None;
    let hostname = hostname::get()
        .map(|h| h.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "host".to_string());
    let user = env::var("USER").unwrap_or_else(|_| "user".to_string());

    loop {
        // Capture in-flight async work *before* pumping: a pump may apply (and
        // then clear) a channel this iteration, so the frame that shows the
        // final result must still draw. One trailing idle frame is harmless.
        let had_async_work = app.has_active_async_work();
        let clock_changed = app.refresh_header_clock_if_needed();
        if crate::util::signals::quit_requested() {
            break;
        }
        app.pump_archive_progress();
        app.pump_extract_progress();
        app.pump_listings();
        app.pump_free_space();
        if app.pump_remote_mount()? {
            terminal.clear()?;
        }
        app.pump_copy_total_prescan();
        app.pump_copy_progress();
        app.pump_download_progress();
        app.pump_confirm_quit();
        app.pump_folder_size_progress();
        app.pump_recursive_mtime_progress();
        app.pump_current_dir_total_size_progress();
        app.pump_selected_total_size_progress();
        app.pump_git_info();
        app.request_git_info_for_current_dir_once();
        app.pump_notes_progress();
        app.pump_right_notes_progress();
        app.pump_internal_search_candidates_progress();
        app.pump_internal_search_content_progress();
        app.pump_preview_progress();
        app.pump_ai_commit();
        app.pump_ai_key_check();
        app.pump_ai_organize();
        app.pump_plugins();
        app.plugin_tick();
        app.request_preview_for_selected();
        crate::util::title::update(&app.active_panel_dir());
        let text_input_cursor = matches!(
            app.mode,
            AppMode::PathEditing
                | AppMode::FolderFilter
                | AppMode::DownloadInput
                | AppMode::DownloadNaming
                | AppMode::Renaming
                | AppMode::PasteRenaming
                | AppMode::NewFile
                | AppMode::NewFolder
                | AppMode::ArchiveCreate
                | AppMode::NoteEditing
                | AppMode::CommandInput
                | AppMode::GitCommitMessage
                | AppMode::GitTagInput
                | AppMode::InternalSearch
                | AppMode::BookmarkEditing
        );
        // Skip the whole render (cursor update + draw) on idle iterations where
        // nothing changed. `needs_redraw` is set by event handling (below) and by
        // init; `clock_changed`/`had_async_work` cover time- and channel-driven
        // updates that arrive without user input. While a pane video is playing,
        // the timg relay thread owns the terminal cursor: any draw here would
        // move it and derail the relative frame positioning, so rendering is
        // deferred until playback stops (any keypress stops it).
        let video_playing = app.pane_video_is_playing();
        let should_draw = (app.needs_redraw || clock_changed || had_async_work) && !video_playing;
        // Cells ratatui just drew under the on-screen help logo. When the logo
        // has to go away (sixel/iTerm2 have no delete command), these are
        // repainted over it instead of clearing the whole screen (which blinks).
        let mut logo_under_cells: Option<Vec<(u16, u16, ratatui::buffer::Cell)>> = None;
        if should_draw {
            if text_input_cursor {
                execute!(terminal.backend_mut(), SetCursorStyle::BlinkingBar)?;
            } else {
                execute!(terminal.backend_mut(), SetCursorStyle::DefaultUserShape)?;
            }
            let completed = terminal.draw(|f| {
                // Footer pill hit-zones are rebuilt every frame. Overlay footers
                // append during render_overlays and the main footer appends in
                // render_footer, so clear once here before any of them run.
                app.footer_shortcut_zones.clear();
                let theme = *ui::theme::theme_spec(app.active_theme);
                f.render_widget(
                    Block::default()
                        .style(Style::default().bg(theme.bg_panel).fg(theme.text_normal)),
                    f.area(),
                );
                let footer_height: u16 = if app.is_preview_mode() || app.is_dual_panel_mode() {
                    1
                } else {
                    2
                };
                let header_rows: u16 = if app.is_preview_mode() || app.is_dual_panel_mode() {
                    1
                } else {
                    2
                };
                let chunks = Layout::default()
                    .constraints([Constraint::Min(3), Constraint::Length(footer_height)])
                    .split(f.area());
                // Pre-calculate if scrollbar will be visible for header alignment
                let scrollbar_in_main = {
                    let table_area_height = chunks[0].height.saturating_sub(header_rows);
                    let needs_scroll = app.left.entries.len() > table_area_height as usize;
                    let table_area_width = if app.is_preview_mode() {
                        (chunks[0].width * 33 / 100).max(1)
                    } else if app.is_dual_panel_mode() {
                        (chunks[0].width * 50 / 100).max(1)
                    } else {
                        chunks[0].width
                    };
                    app.mode_shows_main_scrollbar() && table_area_width > 2 && needs_scroll
                };
                let ctx = RenderCtx {
                    theme,
                    main: chunks[0],
                    footer: chunks[1],
                    header_rows,
                    scrollbar_in_main,
                };
                render_header(f, app, &ctx, &user, &hostname);
                let tl = render_table(f, app, &ctx);
                render_scrollbar_and_preview(f, app, &ctx, &tl);
                render_overlays(f, app, &ctx);
                render_footer(f, app, &ctx);
            })?;
            if let Some(area) = app.help.logo_native_last_area {
                let buf = &completed.buffer;
                let area = area.intersection(buf.area);
                logo_under_cells = Some(
                    area.rows()
                        .flat_map(|row| row.columns())
                        .map(|p| (p.x, p.y, buf[(p.x, p.y)].clone()))
                        .collect(),
                );
            }
            app.needs_redraw = false;
        }

        // After ratatui has drawn, overlay native protocol image in the preview pane
        // for terminals that support in-pane rendering.
        let native_protocol = App::terminal_image_protocol().0;
        let native_pane_supported = matches!(
            app.pane_image_protocol(),
            crate::integration::probe::TerminalImageProtocol::Kitty
                | crate::integration::probe::TerminalImageProtocol::Iterm2Inline
                | crate::integration::probe::TerminalImageProtocol::Sixel
        );
        if native_pane_supported && app.is_preview_mode() {
            if let (Some(area), Some(png), Some((rgb, iw, ih))) = (
                app.preview.native_area,
                app.preview.image_png.as_ref(),
                app.preview.image_rgb.as_ref(),
            ) {
                let fit = App::fit_native_image_area(area, *iw, *ih);
                let path_key = app
                    .preview
                    .target_path
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "<no-path>".to_string());
                let draw_key = format!(
                    "{}|{}x{}|{}:{}:{}:{}",
                    path_key, iw, ih, fit.x, fit.y, fit.width, fit.height
                );

                if app.preview.native_last_key.as_deref() != Some(draw_key.as_str()) {
                    match native_protocol {
                        crate::integration::probe::TerminalImageProtocol::Kitty => {
                            let _ = App::clear_kitty_pane_image(
                                crate::app_images::KITTY_IMAGE_ID_PREVIEW,
                            );
                            let _ = App::emit_kitty_pane(
                                png,
                                *iw,
                                *ih,
                                fit,
                                crate::app_images::KITTY_IMAGE_ID_PREVIEW,
                            );
                        }
                        crate::integration::probe::TerminalImageProtocol::Iterm2Inline => {
                            // Use the full preview pane bounds so clearing removes
                            // remnants from previously larger images.
                            let _ = App::emit_iterm2_pane(png, area);
                        }
                        crate::integration::probe::TerminalImageProtocol::Sixel => {
                            // Pass the full pane area: emit_sixel_pane handles its
                            // own pixel-aware sizing and clears stale content first.
                            let _ = App::emit_sixel_pane(rgb, *iw, *ih, area);
                        }
                        _ => {}
                    }
                    app.preview.native_last_key = Some(draw_key);
                }
            } else if app.preview.native_last_key.is_some() {
                // Switched from image -> non-image (folder/text/etc.): clear once.
                match native_protocol {
                    crate::integration::probe::TerminalImageProtocol::Kitty => {
                        let _ =
                            App::clear_kitty_pane_image(crate::app_images::KITTY_IMAGE_ID_PREVIEW);
                    }
                    crate::integration::probe::TerminalImageProtocol::Iterm2Inline
                    | crate::integration::probe::TerminalImageProtocol::Sixel => {
                        if let Some(area) = app.preview.native_area {
                            let _ = App::clear_preview_pane_area(area);
                        }
                    }
                    _ => {}
                }
                app.preview.native_last_key = None;
            }
        } else if app.preview.native_last_key.is_some() {
            // Preview disabled (or no longer native pane): clear once and stop tracking.
            match native_protocol {
                crate::integration::probe::TerminalImageProtocol::Kitty => {
                    let _ = App::clear_kitty_pane_image(crate::app_images::KITTY_IMAGE_ID_PREVIEW);
                }
                crate::integration::probe::TerminalImageProtocol::Iterm2Inline
                | crate::integration::probe::TerminalImageProtocol::Sixel => {
                    if let Some(area) = app.preview.native_area {
                        let _ = App::clear_preview_pane_area(area);
                    }
                }
                _ => {}
            }
            app.preview.native_last_key = None;
        }

        // After ratatui has drawn, overlay the native-protocol help logo when
        // the Help overlay is open, unscrolled, and the terminal supports it.
        if app.mode == AppMode::Help && native_pane_supported {
            if let (Some(area), Some((png, iw, ih))) = (
                app.help.logo_native_area,
                ui::panels::help_logo_png_bytes_and_dims(),
            ) {
                let fit = App::fit_native_image_area(area, iw, ih);
                let draw_key = format!(
                    "{}x{}|{}:{}:{}:{}",
                    iw, ih, fit.x, fit.y, fit.width, fit.height
                );

                if app.help.logo_native_last_key.as_deref() != Some(draw_key.as_str()) {
                    match native_protocol {
                        crate::integration::probe::TerminalImageProtocol::Kitty => {
                            let _ = App::clear_kitty_pane_image(
                                crate::app_images::KITTY_IMAGE_ID_HELP_LOGO,
                            );
                            let _ = App::emit_kitty_pane(
                                png,
                                iw,
                                ih,
                                fit,
                                crate::app_images::KITTY_IMAGE_ID_HELP_LOGO,
                            );
                        }
                        crate::integration::probe::TerminalImageProtocol::Iterm2Inline => {
                            let _ = App::emit_iterm2_pane(png, fit);
                        }
                        crate::integration::probe::TerminalImageProtocol::Sixel => {
                            if let Some((rgb, rw, rh)) = ui::panels::help_logo_rgb_for_sixel(
                                ui::theme::theme_spec(app.active_theme).bg_panel,
                            ) {
                                let _ = App::emit_sixel_pane(&rgb, rw, rh, fit);
                            }
                        }
                        _ => {}
                    }
                    app.help.logo_native_last_key = Some(draw_key);
                }
                app.help.logo_native_last_area = Some(area);
            } else if app.help.logo_native_last_key.is_some() {
                // Logo no longer drawable (scrolled away, mode changed mid-frame): clear once.
                match native_protocol {
                    crate::integration::probe::TerminalImageProtocol::Kitty => {
                        let _ = App::clear_kitty_pane_image(
                            crate::app_images::KITTY_IMAGE_ID_HELP_LOGO,
                        );
                    }
                    crate::integration::probe::TerminalImageProtocol::Iterm2Inline
                    | crate::integration::probe::TerminalImageProtocol::Sixel => {
                        erase_help_logo(terminal, app, logo_under_cells.take())?;
                    }
                    _ => {}
                }
                app.help.logo_native_last_key = None;
                app.help.logo_native_last_area = None;
            }
        } else if app.help.logo_native_last_key.is_some() {
            // Left Help mode (or protocol unsupported): clear once and stop tracking.
            match native_protocol {
                crate::integration::probe::TerminalImageProtocol::Kitty => {
                    let _ =
                        App::clear_kitty_pane_image(crate::app_images::KITTY_IMAGE_ID_HELP_LOGO);
                }
                crate::integration::probe::TerminalImageProtocol::Iterm2Inline
                | crate::integration::probe::TerminalImageProtocol::Sixel => {
                    erase_help_logo(terminal, app, logo_under_cells.take())?;
                }
                _ => {}
            }
            app.help.logo_native_last_key = None;
            app.help.logo_native_last_area = None;
        }

        // Start/stop live video playback in the preview pane (kitty terminals
        // with timg): runs after the draw so `preview.native_area` is current.
        app.sync_pane_video();

        let mut next_key: Option<KeyEvent> = deferred_key.take();
        if next_key.is_none()
            && crate::util::signals::poll_event(app.event_poll_timeout(Duration::from_millis(80)))?
        {
            match event::read()? {
                Event::Key(key) => {
                    app.pause_pane_video_for_input();
                    next_key = Some(key);
                }
                Event::Mouse(mouse) => {
                    app.pause_pane_video_for_input();
                    let is_scroll = matches!(
                        mouse.kind,
                        crossterm::event::MouseEventKind::ScrollUp
                            | crossterm::event::MouseEventKind::ScrollDown
                    );
                    if is_scroll {
                        // Drain queued scroll events so one wheel tick = one move
                        while event::poll(Duration::from_millis(0))? {
                            match event::read()? {
                                Event::Mouse(m) if m.kind == mouse.kind => {}
                                other => {
                                    // Non-scroll event — put it back via deferred handling isn't
                                    // possible, so just process it immediately before the scroll.
                                    if let Event::Mouse(m2) = other {
                                        let area = Rect::from((
                                            ratatui::layout::Position::ORIGIN,
                                            terminal.size()?,
                                        ));
                                        if let Some(simulated_key) =
                                            app.handle_mouse_event(m2, area)
                                        {
                                            deferred_key = Some(simulated_key);
                                        }
                                    }
                                    break;
                                }
                            }
                        }
                    }
                    let area = Rect::from((ratatui::layout::Position::ORIGIN, terminal.size()?));
                    if let Some(simulated_key) = app.handle_mouse_event(mouse, area) {
                        deferred_key = Some(simulated_key);
                    }
                    app.needs_redraw = true;
                    continue;
                }
                _ => {}
            }
        }

        if let Some(key) = next_key {
            // Any dispatched key may mutate state; repaint on the next iteration.
            app.needs_redraw = true;
            match key_dispatch::handle_app_key_event(terminal, app, key, &mut deferred_key) {
                Ok(key_dispatch::KeyDispatchOutcome::Quit) => {
                    // The dialog itself answers with Quit as well.
                    if app.mode == AppMode::ConfirmQuit || app.running_jobs().is_empty() {
                        break;
                    }
                    app.mode = AppMode::ConfirmQuit;
                }
                Ok(key_dispatch::KeyDispatchOutcome::ContinueLoop) => continue,
                Ok(key_dispatch::KeyDispatchOutcome::Ok) => {}
                // A failed action (external tool, file I/O, ...) must not end
                // the session. Report it, make sure we're back in the TUI in
                // case the action bailed while suspended, and force a full
                // repaint. Genuinely broken terminals still surface through
                // the `?` on the next draw.
                Err(err) => {
                    if !crossterm::terminal::is_raw_mode_enabled().unwrap_or(true) {
                        crate::util::tui::resume_tui_cleared()?;
                        crossterm::terminal::enable_raw_mode()?;
                    }
                    terminal.clear()?;
                    app.set_status(format!("error: {err}"));
                }
            }
        }
    }

    app.discard_pane_video();

    Ok(())
}

/// Remove a sixel/iTerm2 help logo from the screen. Those protocols have no
/// delete command, so the image is overwritten with the cells ratatui drew
/// under it this frame — in sync with ratatui's back buffer, no full repaint.
/// Without a fresh frame to copy from, fall back to blanking the area and
/// forcing a full redraw (ratatui would otherwise never repaint those cells).
fn erase_help_logo<B: ratatui::backend::Backend>(
    terminal: &mut ratatui::Terminal<B>,
    app: &mut App,
    under: Option<Vec<(u16, u16, ratatui::buffer::Cell)>>,
) -> std::io::Result<()> {
    match under {
        Some(cells) if !cells.is_empty() => {
            let backend = terminal.backend_mut();
            backend.draw(cells.iter().map(|(x, y, c)| (*x, *y, c)))?;
            ratatui::backend::Backend::flush(backend)?;
        }
        _ => {
            if let Some(area) = app.help.logo_native_last_area {
                let _ = App::clear_preview_pane_area(area);
                terminal.clear()?;
                app.preview.native_last_key = None;
                app.needs_redraw = true;
            }
        }
    }
    Ok(())
}
