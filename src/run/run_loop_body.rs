use super::*;

pub(crate) fn run_tui_body(
    terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    app: &mut App,
) -> io::Result<()> {
    // Events read while looking for others, handled before new ones.
    let mut deferred: VecDeque<Event> = VecDeque::new();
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
        app.pump_archive_mount();
        app.pump_sqlite_preview();
        app.pump_rclone_remotes();
        app.pump_listings();
        app.pump_free_space();
        if app.pump_remote_mount()? {
            terminal.clear()?;
        }
        app.pump_copy_total_prescan();
        app.pump_copy_progress();
        app.pump_download_progress();
        app.pump_delete_progress();
        app.pump_confirm_quit();
        app.pump_folder_size_progress();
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
        key_dispatch::pump_plugins(terminal, app);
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
                | AppMode::PluginDialog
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
        let mut logo_under_cells: Option<CellsUnderImage> = None;
        // The same for the image in the preview pane.
        let mut preview_under_cells: Option<CellsUnderImage> = None;
        if should_draw {
            if text_input_cursor {
                execute!(terminal.backend_mut(), SetCursorStyle::BlinkingBar)?;
            } else {
                execute!(terminal.backend_mut(), SetCursorStyle::DefaultUserShape)?;
            }
            let completed = terminal.draw(|f| draw_frame(f, app, &user, &hostname))?;
            let cells_in = |area: Rect| -> CellsUnderImage {
                let buf = &completed.buffer;
                area.intersection(buf.area)
                    .positions()
                    .map(|p| (p.x, p.y, buf[p].clone()))
                    .collect()
            };
            logo_under_cells = app.help.logo_native_last_area.map(cells_in);
            if app.preview.native_last_key.is_some() {
                preview_under_cells = app.preview.native_last_area.map(cells_in);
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
        let image_step = app.pane_image_step(native_pane_supported);
        // Removed before, but drawn after the help logo is updated, whose
        // removal repaints cells that may lie in the pane.
        if matches!(image_step, PaneImageStep::Erase) {
            if native_protocol == crate::integration::probe::TerminalImageProtocol::Kitty {
                let _ = App::clear_kitty_pane_image(crate::app_images::KITTY_IMAGE_ID_PREVIEW);
            } else {
                let area = app.preview.native_last_area;
                erase_image(terminal, app, preview_under_cells.take(), area)?;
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
                            let _ = App::emit_iterm2_pane(png, iw, ih, fit);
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
                        let area = app.help.logo_native_last_area;
                        erase_image(terminal, app, logo_under_cells.take(), area)?;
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
                    let area = app.help.logo_native_last_area;
                    erase_image(terminal, app, logo_under_cells.take(), area)?;
                }
                _ => {}
            }
            app.help.logo_native_last_key = None;
            app.help.logo_native_last_area = None;
        }

        // Drawing erases the pane as it is now: if it was elsewhere or larger
        // before, take the old image away first.
        if let PaneImageStep::Draw { area, .. } = &image_step
            && native_protocol != crate::integration::probe::TerminalImageProtocol::Kitty
            && app.preview.native_last_key.is_some()
            && app.preview.native_last_area != Some(*area)
        {
            let last_area = app.preview.native_last_area;
            erase_image(terminal, app, preview_under_cells.take(), last_area)?;
        }

        if let PaneImageStep::Draw { area, fit, key } = image_step
            && let Some(png) = app.preview.image_png.as_ref()
            && let Some((rgb, iw, ih)) = app.preview.image_rgb.as_ref()
        {
            match native_protocol {
                crate::integration::probe::TerminalImageProtocol::Kitty => {
                    let _ = App::clear_kitty_pane_image(crate::app_images::KITTY_IMAGE_ID_PREVIEW);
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
                    let _ = App::emit_iterm2_pane(png, *iw, *ih, area);
                }
                crate::integration::probe::TerminalImageProtocol::Sixel => {
                    // Pass the full pane area: emit_sixel_pane handles its
                    // own pixel-aware sizing and clears stale content first.
                    let _ = App::emit_sixel_pane(rgb, *iw, *ih, area);
                }
                _ => {}
            }
            app.preview.native_last_key = Some(key);
            app.preview.native_last_area = Some(area);
        }

        // Start/stop live video playback in the preview pane (kitty terminals
        // with timg): runs after the draw so `preview.native_area` is current.
        app.sync_pane_video();

        let mut next_key: Option<KeyEvent> = None;
        let mut next_event = deferred.pop_front();
        if next_event.is_none()
            && crate::util::signals::poll_event(app.event_poll_timeout(Duration::from_millis(80)))?
        {
            next_event = Some(event::read()?);
        }
        if let Some(event) = next_event {
            match event {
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
                    let mut other = None;
                    if is_scroll && deferred.is_empty() {
                        // Drain queued scroll events so one wheel tick = one move
                        while other.is_none() && event::poll(Duration::from_millis(0))? {
                            other = match event::read()? {
                                Event::Mouse(m) if m.kind == mouse.kind => None,
                                event => Some(event),
                            };
                        }
                    }
                    let area = Rect::from((ratatui::layout::Position::ORIGIN, terminal.size()?));
                    if let Some(simulated_key) = app.handle_mouse_event(mouse, area) {
                        deferred.push_front(Event::Key(simulated_key));
                    }
                    deferred.extend(other);
                    app.needs_redraw = true;
                    continue;
                }
                Event::Resize(..) => {
                    // A playing video would hold the redraw back.
                    app.pause_pane_video_for_input();
                    app.needs_redraw = true;
                }
                _ => {}
            }
        }

        if let Some(key) = next_key {
            // Any dispatched key may mutate state; repaint on the next iteration.
            app.needs_redraw = true;
            match key_dispatch::handle_app_key_event(terminal, app, key, &mut deferred) {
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

/// Draw one frame of the whole screen.
pub(crate) fn draw_frame(f: &mut Frame, app: &mut App, user: &str, hostname: &str) {
    // Footer pill hit-zones are rebuilt every frame. Overlay footers
    // append during render_overlays and the main footer appends in
    // render_footer, so clear once here before any of them run.
    app.footer_shortcut_zones.clear();
    let theme = *ui::theme::theme_spec(app.active_theme);
    f.render_widget(
        Block::default().style(Style::default().bg(theme.bg_panel).fg(theme.text_normal)),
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
        let table_area_width = app
            .split(chunks[0])
            .map_or(chunks[0].width, |(left, _)| left.width);
        app.mode_shows_main_scrollbar() && table_area_width > 2 && needs_scroll
    };
    let ctx = RenderCtx {
        theme,
        main: chunks[0],
        footer: chunks[1],
        header_rows,
        scrollbar_in_main,
    };
    render_header(f, app, &ctx, user, hostname);
    render_places(f, app, &ctx);
    let tl = render_table(f, app, &ctx);
    render_scrollbar_and_preview(f, app, &ctx, &tl);
    render_overlays(f, app, &ctx);
    render_footer(f, app, &ctx);
}

/// The cells ratatui drew where the terminal shows an image.
type CellsUnderImage = Vec<(u16, u16, ratatui::buffer::Cell)>;

/// What to do about the image in the preview pane after a frame.
pub(crate) enum PaneImageStep {
    Keep,
    Erase,
    Draw { area: Rect, fit: Rect, key: String },
}

impl App {
    /// The image is taken off the screen while a dialog or panel is open: the
    /// terminal would show it on top of that, or lose the part covered by it.
    pub(crate) fn pane_image_step(&self, native_pane_supported: bool) -> PaneImageStep {
        let pane_uncovered = matches!(
            self.mode,
            AppMode::Browsing | AppMode::PathEditing | AppMode::FolderFilter
        );
        let shown = self.preview.native_last_key.as_deref();
        if native_pane_supported
            && self.is_preview_mode()
            && pane_uncovered
            && let Some(area) = self.preview.native_area
            && let Some((_, iw, ih)) = self.preview.image_rgb.as_ref()
            && self.preview.image_png.is_some()
        {
            let fit = Self::fit_native_image_area(area, *iw, *ih);
            let path = self
                .preview
                .target_path
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| "<no-path>".to_string());
            let key = format!(
                "{path}|{iw}x{ih}|{}:{}:{}:{}",
                fit.x, fit.y, fit.width, fit.height
            );
            if shown == Some(key.as_str()) {
                return PaneImageStep::Keep;
            }
            return PaneImageStep::Draw { area, fit, key };
        }
        if shown.is_some() {
            PaneImageStep::Erase
        } else {
            PaneImageStep::Keep
        }
    }
}

/// Remove a sixel/iTerm2 image from the screen. Those protocols have no
/// delete command, so the image is overwritten with the cells ratatui drew
/// under it this frame — in sync with ratatui's back buffer, no full repaint.
/// Without a fresh frame to copy from, fall back to blanking the area and
/// forcing a full redraw (ratatui would otherwise never repaint those cells).
fn erase_image<B: ratatui::backend::Backend>(
    terminal: &mut ratatui::Terminal<B>,
    app: &mut App,
    under: Option<CellsUnderImage>,
    area: Option<Rect>,
) -> std::io::Result<()> {
    match under {
        Some(cells) if !cells.is_empty() => {
            let backend = terminal.backend_mut();
            backend.draw(cells.iter().map(|(x, y, c)| (*x, *y, c)))?;
            ratatui::backend::Backend::flush(backend)?;
        }
        _ => {
            if let Some(area) = area {
                let _ = App::clear_preview_pane_area(area);
                terminal.clear()?;
                app.preview.native_last_key = None;
                app.needs_redraw = true;
            }
        }
    }
    Ok(())
}
