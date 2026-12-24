use crate::ui;
use crate::util::background::{drain_channel, spawn_worker};
use crate::{App, DualPanelSide, EntryRenderConfig, PreviewPaneFocus, ViewMode};
use crate::{
    FilenameColorMode, PreviewBuildOptions, PreviewContentMsg, PreviewIconSpan, PreviewLineKind,
};
use crossterm::cursor::MoveTo;
use crossterm::execute;
use crossterm::terminal::{Clear as TermClear, ClearType};
use ratatui::prelude::*;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// Upper bound for one external preview tool run; a hung or very slow tool
/// falls through to the next renderer instead of pinning a worker forever.
const PREVIEW_TOOL_TIMEOUT: Duration = Duration::from_secs(10);
/// Ceiling on captured preview-tool stdout (ANSI-heavy output like timg's
/// can be large per line, so lines alone aren't a sufficient bound).
const PREVIEW_TOOL_MAX_BYTES: usize = 4 * 1024 * 1024;
/// Lines of text shown for a plain-text file preview (bat or built-in).
const TEXT_PREVIEW_MAX_LINES: usize = 220;
/// Pages pdftotext converts; the line limit normally cuts in first, this only
/// bounds the work on long PDFs with little or no text.
const PDF_PREVIEW_MAX_PAGES: &str = "50";
/// Bytes hexyl dumps for a binary file preview.
const HEX_PREVIEW_BYTES: u64 = 1024;
/// Folder-preview footer while the recursive total is still being computed;
/// the listing is shown right away and the total follows as a `Footer`.
const DIR_TOTAL_PENDING: &str = "Total: calculating…";
/// Entries listed in a folder preview; the rest are summarised as "+N more".
const DIR_PREVIEW_MAX_ENTRIES: usize = 500;
/// How long the selection must rest on an uncached entry before its preview
/// build starts. Short enough to feel instant, longer than key repeat.
const PREVIEW_DEBOUNCE: Duration = Duration::from_millis(60);

impl App {
    pub(crate) fn cycle_view_mode(&mut self) {
        match self.view_mode {
            ViewMode::Normal => {
                self.view_mode = ViewMode::Preview;
                self.preview.scroll_offset = 0;
                self.preview.pane_focus = PreviewPaneFocus::Folder;
                self.preview.lines = vec!["Loading preview...".to_string()];
                self.preview.footer = None;
                self.preview.image_rgb = None;
                self.preview.image_png = None;
                self.preview.native_last_key = None;
                self.request_preview_for_selected();
            }
            ViewMode::Preview => {
                self.clear_preview_state();
                // The folder filter (/) is not available in dual panel mode, so
                // dismiss any open filter box and drop its filter on the left panel.
                if self.folder_filter_visible {
                    self.folder_filter_visible = false;
                    if self.mode == crate::AppMode::FolderFilter {
                        self.mode = crate::AppMode::Browsing;
                    }
                    self.clear_input_edit();
                    if self.left.folder_filter.take().is_some() {
                        self.refresh_entries_or_report();
                    }
                }
                self.view_mode = ViewMode::DualPanel;
                self.right.dir = self.left.dir.clone();
                self.right.selected_index = 0;
                self.right.table_state = ratatui::widgets::TableState::default();
                self.right.sort_mode = self.left.sort_mode;
                self.right.show_hidden = self.left.show_hidden;
                self.active_panel = DualPanelSide::Left;
                self.refresh_right_panel_or_report();
            }
            ViewMode::DualPanel => {
                // Preserve the active panel's directory when returning to normal mode
                self.left.dir = self.active_panel_dir();
                self.view_mode = ViewMode::Normal;
                self.right.dir = std::path::PathBuf::new();
                self.right.entries.clear();
                self.right.tree_row_prefixes.clear();
                self.right.entry_render_cache.clear();
                self.right.selected_index = 0;
                self.right.marked_indices.clear();
                self.clear_selected_total_size_state_for(DualPanelSide::Right);
                self.right_status_message.clear();
                self.right.table_state = ratatui::widgets::TableState::default();
                self.active_panel = DualPanelSide::Left;
                // Refresh entries to match the new current_dir
                self.refresh_entries_or_report();
            }
        }
    }

    fn clear_preview_state(&mut self) {
        self.remember_preview_scroll();
        self.preview.start_at = None;
        self.discard_pane_video();
        if self.preview.native_last_key.is_some() {
            match Self::terminal_image_protocol().0 {
                crate::integration::probe::TerminalImageProtocol::Kitty => {
                    let _ = Self::clear_kitty_pane_image(crate::app_images::KITTY_IMAGE_ID_PREVIEW);
                }
                crate::integration::probe::TerminalImageProtocol::Iterm2Inline
                | crate::integration::probe::TerminalImageProtocol::Sixel => {
                    if let Some(area) = self.preview.native_area {
                        let _ = Self::clear_preview_pane_area(area);
                    }
                }
                _ => {}
            }
        }
        self.preview.target_path = None;
        self.preview.lines.clear();
        self.preview.line_kinds.clear();
        self.preview.footer = None;
        self.preview.pending = false;
        self.cancel_preview_job();
        self.preview.native_area = None;
        self.preview.native_last_key = None;
        self.preview.image_rgb = None;
        self.preview.image_png = None;
        self.preview.pane_focus = PreviewPaneFocus::Folder;
        self.preview.scroll_offset = 0;
        self.preview.h_offset = 0;
    }

    pub(crate) fn refresh_right_panel_entries(&mut self) -> std::io::Result<()> {
        let folder_size_cache = if self.size.folder_size_enabled {
            Some(&self.size.folder_size_cache)
        } else {
            None
        };
        let entries: Vec<_> = if !self.tree.expansion_levels.is_empty() {
            let rows = crate::ui::tree::collect_tree_rows_with_expansions(
                &self.right.dir,
                self.right.show_hidden,
                self.right.sort_mode,
                folder_size_cache,
                &self.tree.expansion_levels,
            )?;
            self.right.tree_row_prefixes = rows.iter().map(|row| row.prefix.clone()).collect();
            rows.into_iter().map(|row| row.entry).collect()
        } else {
            let mut direct_entries: Vec<_> = std::fs::read_dir(&self.right.dir)?
                .filter_map(|res| res.ok())
                .filter(|e| self.right.show_hidden || !crate::util::classify::is_hidden_entry(e))
                .collect();
            Self::sort_entries_by_mode(
                &mut direct_entries,
                self.right.sort_mode,
                folder_size_cache,
            );
            self.right.tree_row_prefixes = vec![String::new(); direct_entries.len()];
            direct_entries
        };
        let mut entries = entries;
        if let Some(filter) = self.right.folder_filter.as_ref() {
            let filter_regex = Self::build_path_filter_regex(filter)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
            let keep: Vec<bool> = entries
                .iter()
                .map(|entry| {
                    let name = crate::util::classify::entry_name(entry);
                    Self::entry_name_matches_path_filter(&name, &filter_regex)
                })
                .collect();
            let mut iter = keep.iter();
            entries.retain(|_| *iter.next().unwrap_or(&true));
            if self.right.tree_row_prefixes.len() == keep.len() {
                let mut iter = keep.iter();
                self.right
                    .tree_row_prefixes
                    .retain(|_| *iter.next().unwrap_or(&true));
            }
        }
        let config = EntryRenderConfig {
            nerd_font_active: self.nerd_font_active,
            show_icons: self.show_icons,
            theme_id: self.active_theme,
            filename_color_mode: self.filename_color_mode,
        };
        let uid_cache = App::build_uid_cache(&entries);
        let gid_cache = App::build_gid_cache(&entries);
        self.right.entry_render_cache = entries
            .iter()
            .map(|entry| App::build_entry_render_cache(entry, config, &uid_cache, &gid_cache))
            .collect();
        self.right.entries = entries;
        self.recompute_list_aggregates();
        if self.size.folder_size_enabled {
            self.apply_cached_folder_size_columns();
            self.start_folder_size_scan();
            self.refresh_current_dir_free_space();
            self.start_current_dir_total_size_scan();
        } else if self.disable_clock {
            // Disk pill follows the active panel even without folder sizes.
            self.refresh_current_dir_free_space();
        }
        self.right.marked_indices.clear();
        self.clear_selected_total_size_state_for(DualPanelSide::Right);
        if self.right.entries.is_empty() {
            self.right.selected_index = 0;
            self.right.table_state.select(None);
        } else {
            self.right.selected_index = self.right.selected_index.min(self.right.entries.len() - 1);
            self.right
                .table_state
                .select(Some(self.right.selected_index));
        }
        self.request_notes_for_right_panel_once();
        Ok(())
    }

    pub(crate) fn toggle_preview_mode(&mut self) {
        self.cycle_view_mode();
    }

    pub(crate) fn toggle_preview_pane_focus(&mut self) {
        self.preview.pane_focus = match self.preview.pane_focus {
            PreviewPaneFocus::Folder => PreviewPaneFocus::Preview,
            PreviewPaneFocus::Preview => PreviewPaneFocus::Folder,
        };
    }

    pub(crate) fn preview_focus_is_preview(&self) -> bool {
        self.is_preview_mode() && self.preview.pane_focus == PreviewPaneFocus::Preview
    }

    /// Furthest scroll offset that still fills the pane (last line at the
    /// bottom), rather than scrolling the text off the top.
    pub(crate) fn preview_max_scroll(&self) -> usize {
        let rows = if self.preview.wrap {
            // Wrapped row count is only known after a draw.
            self.preview.row_count.max(self.preview.lines.len())
        } else {
            self.preview.lines.len()
        };
        rows.saturating_sub(self.preview.page_rows.max(1))
    }

    /// Lines PageUp/PageDown move: one pane height, keeping a line of
    /// overlap for context; 8 before the pane has been drawn.
    pub(crate) fn preview_page_step(&self) -> usize {
        match self.preview.page_rows {
            0 => 8,
            rows => rows.saturating_sub(1).max(1),
        }
    }

    pub(crate) fn preview_scroll_up(&mut self, amount: usize) {
        self.preview.scroll_offset = self.preview.scroll_offset.saturating_sub(amount);
    }

    pub(crate) fn preview_scroll_down(&mut self, amount: usize) {
        let next = self.preview.scroll_offset.saturating_add(amount);
        self.preview.scroll_offset = next.min(self.preview_max_scroll());
    }

    /// Columns one Left/Right press (or horizontal wheel notch) scrolls.
    pub(crate) const PREVIEW_H_STEP: usize = 8;

    /// Furthest horizontal offset that still shows the end of the widest
    /// line; 0 when wrapping or when everything fits.
    fn preview_max_h_scroll(&self) -> usize {
        if self.preview.wrap {
            return 0;
        }
        self.preview
            .max_cols
            .saturating_sub(self.preview.text_cols.max(1))
    }

    pub(crate) fn preview_scroll_left(&mut self, cols: usize) {
        self.preview.h_offset = self.preview.h_offset.saturating_sub(cols);
    }

    pub(crate) fn preview_scroll_right(&mut self, cols: usize) {
        let next = self.preview.h_offset.saturating_add(cols);
        self.preview.h_offset = next.min(self.preview_max_h_scroll());
    }

    /// Toggle line wrapping in the preview pane and persist the choice. The
    /// line at the top of the pane stays at the top.
    pub(crate) fn toggle_preview_wrap(&mut self) {
        let top_line = if self.preview.wrap {
            // Rows -> source line: the last line starting at or above the top row.
            let starts = &self.preview.row_starts;
            starts
                .partition_point(|&start| start <= self.preview.scroll_offset)
                .saturating_sub(1)
        } else {
            self.preview.scroll_offset
        };
        self.preview.wrap = !self.preview.wrap;
        self.preview.h_offset = 0;
        self.preview.top_line_after_toggle = Some(top_line);
        let wrap = self.preview.wrap;
        self.set_status(if wrap {
            "preview wrap: on"
        } else {
            "preview wrap: off"
        });
        self.persist_setting(|cfg| cfg.preview_wrap = wrap);
    }

    /// Record the current preview's scroll offset under its path (dropping
    /// the entry at the top, the default).
    fn remember_preview_scroll(&mut self) {
        // Positions are only worth keeping for content the user scrolled;
        // the map is bounded so a long session can't grow it without limit.
        const MAX_REMEMBERED: usize = 1024;
        let Some(path) = self.preview.target_path.clone() else {
            return;
        };
        if self.preview.pending {
            return; // still showing "Loading preview...", nothing scrolled
        }
        let offset = self.preview.scroll_offset;
        if offset == 0 {
            self.preview.scroll_memory.remove(&path);
            return;
        }
        if self.preview.scroll_memory.len() >= MAX_REMEMBERED
            && !self.preview.scroll_memory.contains_key(&path)
        {
            self.preview.scroll_memory.clear();
        }
        self.preview.scroll_memory.insert(path, offset);
    }

    /// Scroll offset to restore for the current preview target.
    fn remembered_preview_scroll(&self) -> usize {
        self.preview
            .target_path
            .as_ref()
            .and_then(|path| self.preview.scroll_memory.get(path).copied())
            .unwrap_or(0)
    }

    /// Stop the in-flight preview build (its tools are killed, directory
    /// walks bail out) and forget its channel.
    pub(crate) fn cancel_preview_job(&mut self) {
        self.preview.cancel.store(true, Ordering::Relaxed);
        self.preview.rx = None;
    }

    /// Cancel the previous preview build and hand out a fresh flag for the
    /// next one.
    fn renew_preview_cancel(&mut self) -> Arc<AtomicBool> {
        self.preview.cancel.store(true, Ordering::Relaxed);
        self.preview.cancel = Arc::new(AtomicBool::new(false));
        Arc::clone(&self.preview.cancel)
    }

    pub(crate) fn request_preview_for_selected(&mut self) {
        if !self.is_preview_mode() {
            return;
        }
        let Some(path) = self
            .left
            .entries
            .get(self.left.selected_index)
            .map(|e| e.path())
        else {
            self.remember_preview_scroll();
            self.preview.start_at = None;
            self.preview.lines = vec!["No selection".to_string()];
            self.preview.line_kinds = vec![crate::PreviewLineKind::Plain];
            self.preview.footer = None;
            self.preview.target_path = None;
            self.preview.pending = false;
            self.cancel_preview_job();
            self.preview.image_rgb = None;
            self.preview.image_png = None;
            return;
        };

        // Folder previews follow the list's sort and hidden-file settings, and
        // every preview bakes in theme colors (bat/glow themes, folder name
        // colors): when any of these change, cached previews are stale.
        let view_key = (
            self.left.sort_mode,
            self.left.show_hidden,
            self.active_theme,
        );
        if self.preview.view_key != Some(view_key) {
            if self.preview.view_key.is_some() {
                self.preview.cache.clear();
                self.remember_preview_scroll();
                self.preview.target_path = None;
            }
            self.preview.view_key = Some(view_key);
        }

        let stamp = crate::app_model::FileStamp::of(&path);
        if self.preview.target_path.as_ref() == Some(&path)
            && self.preview.target_stamp == stamp
            && (self.preview.pending
                || !self.preview.lines.is_empty()
                || self.preview.image_rgb.is_some())
        {
            // The selection has rested here long enough: start the build.
            if self
                .preview
                .start_at
                .is_some_and(|at| std::time::Instant::now() >= at)
            {
                self.preview.start_at = None;
                self.start_preview_job(path);
            }
            return;
        }
        // Only debounce when moving between entries; the first preview (e.g.
        // on entering preview mode or after a settings change) starts at once.
        let debounce = self.preview.target_path.is_some();
        self.preview.start_at = None;

        // Leaving a file (or rebuilding it after an edit): remember where
        // its preview was scrolled to.
        self.remember_preview_scroll();

        self.preview.image_rgb = None;
        self.preview.image_png = None;

        // Image and video previews are never cached: their rendering depends
        // on the pane size (timg / in-process scaling), not just the path.
        if !Self::is_image_file(&path)
            && !Self::is_video_file(&path)
            && let Some(stamp) = stamp
            && let Some(cached) = self.preview.cache.get(&path, stamp)
        {
            // Drop any in-flight build: its result would carry the current
            // `request_id` (a cache hit doesn't bump it) and overwrite this.
            self.cancel_preview_job();
            self.preview.target_path = Some(path);
            self.preview.target_stamp = Some(stamp);
            self.preview.lines = cached.0;
            self.preview.line_kinds = cached.1;
            self.preview.footer = cached.2;
            self.preview.pending = false;
            self.preview.scroll_offset = self.remembered_preview_scroll();
            self.preview.h_offset = 0;
            return;
        }

        self.preview.request_id = self.preview.request_id.saturating_add(1);
        self.preview.target_path = Some(path.clone());
        self.preview.target_stamp = stamp;
        self.preview.pending = true;
        self.preview.scroll_offset = 0;
        self.preview.h_offset = 0;
        self.preview.lines = vec!["Loading preview...".to_string()];
        self.preview.line_kinds = vec![crate::PreviewLineKind::Plain];
        self.preview.footer = None;

        if debounce {
            // Stop the previous build now; this one starts from a later tick
            // (see the early return above) if the selection stays put.
            self.cancel_preview_job();
            self.preview.start_at = Some(std::time::Instant::now() + PREVIEW_DEBOUNCE);
            return;
        }
        self.start_preview_job(path);
    }

    /// How long the event loop may block waiting for input: shortened while
    /// a debounced preview build is due, so it starts on time.
    pub(crate) fn event_poll_timeout(&self, idle: Duration) -> Duration {
        match self.preview.start_at {
            Some(at) => at
                .saturating_duration_since(std::time::Instant::now())
                .min(idle),
            None => idle,
        }
    }

    /// Spawn the background build for the current request (`request_id`,
    /// already set up by `request_preview_for_selected`).
    fn start_preview_job(&mut self, path: PathBuf) {
        let request_id = self.preview.request_id;
        // Approximate the preview pane's inner cell size for tools that render
        // to a fixed geometry (timg); falls back to the 67% split of the
        // terminal when the pane layout is unavailable (e.g. overlay active).
        let (pane_cols, pane_rows) = {
            let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
            let area = ratatui::layout::Rect::new(0, 0, cols, rows);
            match self.preview_pane_frame_areas(area) {
                Some((_, preview)) => (
                    preview.width.saturating_sub(2).max(10),
                    preview.height.saturating_sub(2).max(5),
                ),
                None => (
                    (cols.saturating_mul(2) / 3).max(10),
                    rows.saturating_sub(4).max(5),
                ),
            }
        };
        let opts = crate::PreviewBuildOptions {
            use_bat: self.integration_active("bat"),
            use_file: Self::integration_availability_and_detail("file").0,
            use_resvg: self.integration_active("resvg"),
            use_timg: self.integration_active("timg"),
            use_chafa: self.integration_active("chafa"),
            pane_protocol: self.pane_image_protocol(),
            use_pdftotext: self.integration_active("pdftotext"),
            use_glow: self.integration_active("glow"),
            use_doxx: self.integration_active("doxx"),
            use_xleak: self.integration_active("xleak"),
            use_sqlite3: self.integration_active("sqlite3"),
            use_sox: self.integration_active("sox"),
            use_mmdflux: self.integration_active("mmdflux"),
            use_links: self.integration_active("links"),
            use_hexyl: self.integration_active("hexyl"),
            use_delta: self.integration_active("delta"),
            use_asciinema: self.integration_active("asciinema"),
            // Listing needs `unzip`; the "zip" integration is also active
            // with only `zip` installed.
            use_zip_list: self.integration_enabled("zip") && Self::integration_probe("unzip").0,
            use_tar_list: self.integration_active("tar"),
            use_7z_list: self.integration_active("7z"),
            use_rar_list: self.integration_active("rar"),
            pane_cols,
            pane_rows,
            // The folder-size scan doesn't follow symlinks; the preview does.
            known_dir_bytes: if self.size.folder_size_enabled && !path.is_symlink() {
                self.size.folder_size_cache.get(&path).copied()
            } else {
                None
            },
            sort_mode: self.left.sort_mode,
            show_hidden: self.left.show_hidden,
            show_icons: self.show_icons,
            nerd_font_active: self.nerd_font_active,
            theme_id: self.active_theme,
            filename_color_mode: self.filename_color_mode,
        };
        // Plugin previewer registrations are plain data (`Send`); the worker
        // instantiates its own Lua to run a matching plugin's `peek()`.
        let plugin_regs = self.plugins.previewer_regs();
        let cancel = self.renew_preview_cancel();
        self.preview.rx = Some(spawn_worker(move |tx| {
            let mut msg = App::build_preview_content_with_plugins(
                request_id,
                path,
                opts,
                &plugin_regs,
                &cancel,
            );
            // PNG-encode decoded images here rather than on the UI thread:
            // a 2048² encode takes long enough to stall input handling.
            if let PreviewContentMsg::Ready {
                image_rgb: Some((rgb, w, h)),
                image_png,
                ..
            } = &mut msg
            {
                *image_png = App::encode_rgb_to_png(rgb, *w, *h);
            }
            // Folder listings go out before their recursive total: summing a
            // big tree can take seconds, the listing itself is instant.
            let total_for = match &msg {
                PreviewContentMsg::Ready {
                    path,
                    footer: Some(footer),
                    ..
                } if footer == DIR_TOTAL_PENDING => Some(path.clone()),
                _ => None,
            };
            if tx.send(msg).is_err() {
                return;
            }
            if let Some(path) = total_for {
                // Follow a symlinked folder at the top level (its target is
                // what the listing shows); links inside it are not followed.
                let footer = App::compute_total_display_bytes_inner(&path, true, Some(&cancel))
                    .ok()
                    .filter(|_| !cancel.load(Ordering::Relaxed))
                    .map(|bytes| format!("Total: {}", App::format_size(bytes)));
                let _ = tx.send(PreviewContentMsg::Footer {
                    request_id,
                    path,
                    footer,
                });
            }
        }));
    }
}

impl App {
    pub(crate) fn pump_preview_progress(&mut self) {
        if self.preview.rx.is_none() {
            return;
        }
        // A folder preview streams two messages (listing, then its total);
        // everything else sends one. The receiver is dropped once the worker
        // finishes and its sender disconnects.
        for msg in drain_channel(&mut self.preview.rx) {
            self.apply_preview_msg(msg);
        }
        if self.preview.rx.is_none() {
            self.preview.pending = false;
        }
    }

    fn apply_preview_msg(&mut self, msg: PreviewContentMsg) {
        match msg {
            PreviewContentMsg::Ready {
                request_id,
                path,
                mut lines,
                mut line_kinds,
                footer,
                image_rgb,
                image_png,
            } => {
                if request_id != self.preview.request_id {
                    return;
                }
                // `request_preview_for_selected` treats "no lines, no image,
                // not pending" as "nothing loaded yet" and re-requests on
                // every tick; never leave a finished preview in that state
                // (e.g. a plugin `peek()` returning an empty string).
                if lines.is_empty() && image_rgb.is_none() {
                    lines = vec!["[no preview output]".to_string()];
                    line_kinds = vec![PreviewLineKind::Plain];
                }
                self.preview.target_path = Some(path.clone());
                // Cache under the stamp taken when the request was made: if
                // the file changed while building, the entry is already
                // stale and the next lookup rebuilds it. A folder whose total
                // is still being computed is cached once its `Footer` lands,
                // so an abandoned walk never leaves "calculating" cached.
                let footer_pending = footer.as_deref() == Some(DIR_TOTAL_PENDING);
                if image_rgb.is_none()
                    && !footer_pending
                    && !Self::is_image_file(&path)
                    && !Self::is_video_file(&path)
                    && let Some(stamp) = self.preview.target_stamp
                {
                    self.preview.cache.insert(
                        path.clone(),
                        stamp,
                        (lines.clone(), line_kinds.clone(), footer.clone()),
                    );
                }
                self.preview.lines = lines;
                self.preview.line_kinds = line_kinds;
                self.preview.footer = footer;
                // Encoded on the worker thread (see `request_preview_for_selected`).
                self.preview.image_png = image_png;
                self.preview.image_rgb = image_rgb;
                self.preview.pending = false;
                // The draw clamps this if the content got shorter.
                self.preview.scroll_offset = self.remembered_preview_scroll();
            }
            PreviewContentMsg::Footer {
                request_id,
                path,
                footer,
            } => {
                if request_id != self.preview.request_id
                    || self.preview.target_path.as_ref() != Some(&path)
                {
                    return;
                }
                self.preview.footer = footer.clone();
                if let Some(stamp) = self.preview.target_stamp {
                    self.preview.cache.insert(
                        path,
                        stamp,
                        (
                            self.preview.lines.clone(),
                            self.preview.line_kinds.clone(),
                            footer,
                        ),
                    );
                }
            }
            PreviewContentMsg::Failed {
                request_id,
                path,
                message,
            } => {
                if request_id == self.preview.request_id {
                    self.preview.target_path = Some(path);
                    self.preview.lines = vec![message];
                    self.preview.line_kinds = vec![PreviewLineKind::Plain];
                    self.preview.footer = None;
                    self.preview.image_rgb = None;
                    self.preview.image_png = None;
                    self.preview.pending = false;
                    self.preview.scroll_offset = 0;
                }
            }
        }
    }

    /// Preview dispatch entry for the worker thread: a matching plugin
    /// previewer wins over every built-in except directory listings; on
    /// plugin error the failure is shown (not silently swallowed) so broken
    /// plugins are debuggable.
    fn build_preview_content_with_plugins(
        request_id: u64,
        path: PathBuf,
        opts: PreviewBuildOptions,
        regs: &[crate::plugin::PreviewerReg],
        cancel: &AtomicBool,
    ) -> PreviewContentMsg {
        if !path.is_dir()
            && let Some(reg) = crate::plugin::preview::match_previewer(regs, &path)
        {
            return match crate::plugin::preview::run_peek(reg, &path, 1000) {
                Ok((lines, footer)) => PreviewContentMsg::Ready {
                    request_id,
                    path,
                    line_kinds: vec![PreviewLineKind::Plain; lines.len()],
                    lines,
                    footer: footer.or_else(|| Some(format!("{} preview", reg.plugin))),
                    image_rgb: None,
                    image_png: None,
                },
                Err(message) => PreviewContentMsg::Failed {
                    request_id,
                    path,
                    message: format!("[plugin {}: {}]", reg.plugin, message),
                },
            };
        }
        Self::build_preview_content(request_id, path, opts, cancel)
    }

    fn build_preview_content(
        request_id: u64,
        path: PathBuf,
        opts: PreviewBuildOptions,
        cancel: &AtomicBool,
    ) -> PreviewContentMsg {
        let PreviewBuildOptions {
            use_bat,
            use_file,
            use_resvg,
            use_timg,
            use_chafa,
            pane_protocol,
            use_pdftotext,
            use_glow,
            use_doxx,
            use_xleak,
            use_sqlite3,
            use_sox,
            use_mmdflux,
            use_links,
            use_hexyl,
            use_delta,
            use_asciinema,
            use_zip_list,
            use_tar_list,
            use_7z_list,
            use_rar_list,
            pane_cols,
            pane_rows,
            known_dir_bytes,
            sort_mode,
            show_hidden,
            show_icons,
            nerd_font_active,
            theme_id,
            filename_color_mode,
        } = opts;
        if path.is_dir() {
            let mut entries = Vec::new();
            let mut line_kinds = Vec::new();
            // Same order and hidden-file filter as the folder list, so the
            // preview matches what entering the folder will show.
            let mut dir_entries: Vec<fs::DirEntry> = fs::read_dir(&path)
                .map(|rd| {
                    rd.flatten()
                        .filter(|e| show_hidden || !crate::util::classify::is_hidden_entry(e))
                        .collect()
                })
                .unwrap_or_default();
            App::sort_entries_by_mode(&mut dir_entries, sort_mode, None);
            let total_entries = dir_entries.len();
            let names: Vec<PathBuf> = dir_entries
                .iter()
                .take(DIR_PREVIEW_MAX_ENTRIES)
                .map(|e| e.path())
                .collect();

            for entry_path in names {
                let file_name = crate::util::classify::display_name(entry_path.as_path());
                let is_symlink = entry_path
                    .symlink_metadata()
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false);
                let is_dir = entry_path.is_dir();
                #[cfg(unix)]
                let is_executable = {
                    use std::os::unix::fs::PermissionsExt;
                    !is_dir
                        && entry_path
                            .metadata()
                            .map(|m| m.permissions().mode() & 0o111 != 0)
                            .unwrap_or(false)
                };
                #[cfg(not(unix))]
                let is_executable = false;
                let is_hidden = crate::util::classify::is_hidden_name(&file_name);

                let (icon_glyph, icon_style) = App::icon_for_name(
                    &file_name,
                    is_dir,
                    show_icons,
                    nerd_font_active,
                    is_symlink,
                    theme_id,
                );
                let icon_prefix = if show_icons && !icon_glyph.is_empty() {
                    format!(" {} ", icon_glyph)
                } else {
                    String::new()
                };
                let suffix = if is_dir { "/" } else { "" };
                entries.push(format!("{}{}{}", icon_prefix, file_name, suffix));

                let spec = ui::theme::theme_spec(theme_id);
                let mut style = if is_symlink {
                    Style::default().fg(spec.text_symlink)
                } else if is_dir {
                    Style::default()
                        .fg(spec.icon_default_dir)
                        .add_modifier(Modifier::BOLD)
                } else if is_executable {
                    Style::default().fg(spec.text_executable)
                } else {
                    icon_style.fg.map_or_else(
                        || Style::default().fg(spec.text_normal),
                        |fg| Style::default().fg(fg),
                    )
                };

                // Honor the filename-color mode for regular files: the icon keeps
                // its color while the name uses the theme's normal text color.
                // Folders, symlinks, and executables keep their status colors.
                let mut icon = None;
                if !is_dir
                    && !is_symlink
                    && !is_executable
                    && !matches!(filename_color_mode, FilenameColorMode::Full)
                {
                    if show_icons && !icon_glyph.is_empty() {
                        icon = Some(PreviewIconSpan {
                            len: icon_prefix.len(),
                            fg: icon_style.fg,
                        });
                    }
                    style = style.fg(spec.text_normal);
                }

                if is_hidden {
                    style = style.add_modifier(Modifier::DIM);
                }

                line_kinds.push(PreviewLineKind::Styled {
                    fg: style.fg,
                    bold: style.add_modifier.contains(Modifier::BOLD),
                    dim: style.add_modifier.contains(Modifier::DIM),
                    icon,
                });
            }

            if entries.is_empty() {
                entries.push("[empty folder]".to_string());
                line_kinds.push(PreviewLineKind::Plain);
            } else if total_entries > DIR_PREVIEW_MAX_ENTRIES {
                entries.push(format!(
                    "… +{} more",
                    total_entries - DIR_PREVIEW_MAX_ENTRIES
                ));
                line_kinds.push(PreviewLineKind::Styled {
                    fg: None,
                    bold: false,
                    dim: true,
                    icon: None,
                });
            }

            // The recursive total is computed after this listing is sent
            // (see `request_preview_for_selected`) unless already known.
            let footer = Some(match known_dir_bytes {
                Some(bytes) => format!("Total: {}", App::format_size(bytes)),
                None => DIR_TOTAL_PENDING.to_string(),
            });
            return PreviewContentMsg::Ready {
                request_id,
                path,
                lines: entries,
                line_kinds,
                footer,
                image_rgb: None,
                image_png: None,
            };
        }

        if !path.exists() {
            return PreviewContentMsg::Failed {
                request_id,
                path,
                message: "[file not found]".to_string(),
            };
        }

        // An unreadable file (e.g. a root-only swap file) would otherwise look
        // like an empty text file: every tool and the built-in reader fail.
        if let Err(err) = fs::File::open(&path) {
            let reason = match err.kind() {
                io::ErrorKind::PermissionDenied => "permission denied".to_string(),
                _ => err.to_string(),
            };
            let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            return PreviewContentMsg::Ready {
                request_id,
                path,
                lines: vec![format!("[cannot read file: {reason}]")],
                line_kinds: vec![PreviewLineKind::Plain],
                footer: Some(format!("Size: {}", App::format_size(size))),
                image_rgb: None,
                image_png: None,
            };
        }

        let native_pane =
            pane_protocol != crate::integration::probe::TerminalImageProtocol::Unsupported;

        // Videos on kitty-protocol terminals play live in the pane (see
        // app_video.rs): return placeholder text only; the run loop starts
        // timg playback once this message lands and the selection settles.
        if use_timg
            && pane_protocol == crate::integration::probe::TerminalImageProtocol::Kitty
            && App::is_video_file(&path)
        {
            let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            let footer = Some(format!("Size: {}", App::format_size(size)));
            return PreviewContentMsg::Ready {
                request_id,
                path,
                lines: vec!["[video]".to_string()],
                line_kinds: vec![PreviewLineKind::Plain],
                footer,
                image_rgb: None,
                image_png: None,
            };
        }

        // timg renders images and video first-frames as capturable quarter-block
        // ANSI text, chafa images only; on any failure fall through to the
        // built-in renderers. Images are only routed here when no native pixel
        // protocol is available — otherwise the in-process decode below feeds
        // the sharper kitty/iterm2/sixel pane renderer.
        // viu is not used: its captured half-blocks match the built-in ones.
        let block_art = |path: &PathBuf| {
            let is_video = App::is_video_file(path);
            use_timg
                .then(|| App::render_preview_with_timg(path, pane_cols, pane_rows, cancel))
                .flatten()
                .or_else(|| {
                    (use_chafa && !is_video)
                        .then(|| App::render_preview_with_chafa(path, pane_cols, pane_rows, cancel))
                        .flatten()
                })
        };
        if (App::is_video_file(&path) || (!native_pane && App::is_image_file(&path)))
            && let Some(lines) = block_art(&path)
        {
            return Self::media_preview_ready(request_id, path, lines, None);
        }

        // Without resvg (or when it rejects the file) timg/chafa may still
        // rasterize the SVG; failing that, it is shown as XML text below.
        if App::is_svg_file(&path) {
            if use_resvg && let Some(rgb) = App::decode_svg_to_rgb_scaled(&path, cancel) {
                return Self::media_preview_ready(request_id, path, Vec::new(), Some(rgb));
            }
            if let Some(lines) = block_art(&path) {
                return Self::media_preview_ready(request_id, path, lines, None);
            }
        }

        if App::is_image_file(&path) {
            let image_rgb = App::decode_image_to_rgb_scaled(&path);
            let lines = if image_rgb.is_some() {
                Vec::new()
            } else {
                // Formats the `image` crate can't decode (HEIC, AVIF, ...):
                // the external renderers bring their own decoders. Already
                // tried above when there is no native protocol.
                native_pane
                    .then(|| block_art(&path))
                    .flatten()
                    .unwrap_or_else(|| vec!["[image could not be decoded]".to_string()])
            };
            return Self::media_preview_ready(request_id, path, lines, image_rgb);
        }

        // Integration-backed document/database/media/archive previews: each
        // tool emits capturable text or ANSI and returns early on success; a
        // missing, disabled, or failing tool falls through to the generic
        // binary/text handling below. The doxx/xleak branches must precede the
        // archive listing — .docx/.xlsx/.ods are zip-based.
        if use_pdftotext
            && App::is_pdf_file(&path)
            && let Some(lines) = App::capture_preview_tool(
                Command::new("pdftotext")
                    .args(["-l", PDF_PREVIEW_MAX_PAGES, "-layout", "-nopgbrk"])
                    .arg(&path)
                    .arg("-"),
                400,
                cancel,
            )
        {
            return Self::tool_preview_ready(request_id, path, lines, "pdftotext");
        }
        if use_doxx
            && App::is_docx_file(&path)
            && let Some(lines) = App::capture_preview_tool(
                Command::new("doxx")
                    .arg(&path)
                    .args(["--export", "ansi", "-w"])
                    .arg(pane_cols.to_string()),
                400,
                cancel,
            )
        {
            return Self::tool_preview_ready(request_id, path, lines, "doxx");
        }
        if use_xleak
            && App::is_excel_file(&path)
            && let Some(lines) = App::capture_preview_tool(
                Command::new("xleak").arg(&path).args(["-n", "100"]),
                400,
                cancel,
            )
        {
            return Self::tool_preview_ready(request_id, path, lines, "xleak");
        }
        if use_sqlite3
            && App::is_sqlite_db_file(&path)
            && let Some(lines) = App::render_sqlite_preview_lines(&path, cancel)
        {
            return Self::tool_preview_ready(request_id, path, lines, "sqlite3");
        }
        if use_sox
            && App::is_audio_file(&path)
            // Some packages ship only `sox`; `soxi` is a link to it.
            && let Some(lines) =
                App::capture_preview_tool(Command::new("soxi").arg(&path), 60, cancel).or_else(
                    || {
                        App::capture_preview_tool(
                            Command::new("sox").arg("--info").arg(&path),
                            60,
                            cancel,
                        )
                    },
                )
        {
            return Self::tool_preview_ready(request_id, path, lines, "soxi");
        }
        if use_mmdflux
            && App::is_mermaid_file(&path)
            && let Some(lines) = App::capture_preview_tool(
                // Explicit --color skips mmdflux's OSC 11 tty query, whose
                // reply sb's own event loop would swallow, hanging mmdflux.
                Command::new("mmdflux")
                    .args(["-f", "text", "--color", "always"])
                    .arg(&path),
                400,
                cancel,
            )
        {
            return Self::tool_preview_ready(request_id, path, lines, "mmdflux");
        }
        if use_links
            && App::is_html_file(&path)
            && let Some(lines) = App::capture_preview_tool(
                Command::new("links")
                    .args(["-dump", "-width"])
                    .arg(pane_cols.to_string())
                    .arg(&path),
                400,
                cancel,
            )
        {
            return Self::tool_preview_ready(request_id, path, lines, "links");
        }
        // An explicit style forces ANSI styling when stdout is a pipe (glow's
        // auto style degrades to plain text there).
        // The file goes in on stdin: a snap glow can't open paths under /tmp
        // or dot-dirs in $HOME.
        if use_glow
            && App::is_markdown_file(&path)
            && let Some(lines) = App::capture_preview_tool_with_stdin(
                Command::new("glow")
                    .arg("-s")
                    .arg(Self::glow_style_for(theme_id))
                    .arg("-w")
                    .arg(pane_cols.min(120).to_string())
                    .arg("-"),
                &path,
                400,
                cancel,
            )
        {
            return Self::tool_preview_ready(request_id, path, lines, "glow");
        }
        if use_delta
            && App::is_diff_file(&path)
            && let Some(lines) = App::capture_preview_tool_with_stdin(
                Command::new("delta")
                    .args(["--paging", "never", "--width"])
                    .arg(pane_cols.to_string())
                    // Detached from the tty, delta can't detect the background
                    // and assumes a dark one.
                    .args(
                        Self::theme_is_light(ui::theme::theme_spec(theme_id)).then_some("--light"),
                    ),
                &path,
                400,
                cancel,
            )
        {
            return Self::tool_preview_ready(request_id, path, lines, "delta");
        }
        if use_asciinema
            && App::is_cast_file(&path)
            && let Some(lines) = App::render_cast_preview_lines(&path, cancel)
        {
            return Self::tool_preview_ready(request_id, path, lines, "asciinema");
        }
        if App::is_delimited_text_file(&path)
            && let Some((lines, label)) = App::render_table_preview(&path)
        {
            return Self::tool_preview_ready(request_id, path, lines, &label);
        }
        if let Some(kind) = App::archive_kind(&path) {
            let listed = match kind {
                crate::ArchiveKind::Zip if use_zip_list => App::capture_preview_tool(
                    Command::new("unzip").arg("-l").arg(&path),
                    220,
                    cancel,
                ),
                crate::ArchiveKind::Tar if use_tar_list => App::capture_preview_tool(
                    Command::new("tar").arg("-tvf").arg(&path),
                    220,
                    cancel,
                ),
                crate::ArchiveKind::SevenZip if use_7z_list => {
                    Self::seven_zip_tool().and_then(|tool| {
                        App::capture_preview_tool(
                            Command::new(tool).arg("l").arg(&path),
                            220,
                            cancel,
                        )
                    })
                }
                crate::ArchiveKind::Rar if use_rar_list => Self::rar_tool().and_then(|tool| {
                    App::capture_preview_tool(Command::new(tool).arg("l").arg(&path), 220, cancel)
                }),
                _ => None,
            };
            if let Some(lines) = listed {
                return Self::tool_preview_ready(request_id, path, lines, "archive listing");
            }
        }

        let mut lines: Vec<String> = Vec::new();

        if App::is_binary_file(&path) {
            lines.push("[binary file]".to_string());
            if use_file
                && let Some(out) = Self::run_preview_tool(
                    Command::new("file").arg("-b").arg(&path),
                    Some(4),
                    cancel,
                )
            {
                let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !text.is_empty() {
                    lines.push(text);
                }
            }
            if use_hexyl
                && let Some(hex) = {
                    // `--terminal-width` fits the panels to the pane; older
                    // hexyl versions reject it.
                    let dump = |fit: Option<String>| {
                        App::capture_preview_tool(
                            Command::new("hexyl")
                                .arg("-n")
                                .arg(HEX_PREVIEW_BYTES.to_string())
                                .arg("--color=always")
                                .args(fit)
                                .arg(&path),
                            // A narrow pane gets one 8-byte panel per row.
                            HEX_PREVIEW_BYTES as usize / 8 + 2,
                            cancel,
                        )
                    };
                    dump(Some(format!("--terminal-width={pane_cols}"))).or_else(|| dump(None))
                }
            {
                lines.push(String::new());
                lines.extend(hex);
            }
            let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            if use_hexyl && size > HEX_PREVIEW_BYTES {
                lines.push(Self::truncation_marker(&format!(
                    "showing first {} of {}",
                    App::format_size(HEX_PREVIEW_BYTES),
                    App::format_size(size)
                )));
            }
            let footer = Some(format!("Size: {}", App::format_size(size)));
            let line_kinds = vec![PreviewLineKind::Plain; lines.len()];
            return PreviewContentMsg::Ready {
                request_id,
                path,
                lines,
                line_kinds,
                footer,
                image_rgb: None,
                image_png: None,
            };
        }

        let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        if size > 10 * 1024 * 1024 {
            lines.push("[preview truncated: file larger than 10MB]".to_string());
        }

        // Dense JSON goes through the same steps as an indented temp copy.
        let indented = App::is_json_file(&path)
            .then(|| App::indented_json(&path))
            .flatten()
            .and_then(|text| {
                let tmp = crate::util::tmp::private_file("sbrs_json_", ".json").ok()?;
                if fs::write(&tmp, text).is_err() {
                    let _ = fs::remove_file(&tmp);
                    return None;
                }
                Some(tmp)
            });
        let text_path = indented.clone().unwrap_or_else(|| path.clone());
        let text_size = fs::metadata(&text_path).map(|m| m.len()).unwrap_or(0);

        // Number of leading header lines (e.g. truncation notice) that should
        // not receive a line-number gutter.
        let header_len = lines.len();

        // One line past the limit is requested so a longer file can be told
        // apart from one that is exactly `TEXT_PREVIEW_MAX_LINES` long.
        let probe_lines = TEXT_PREVIEW_MAX_LINES + 1;
        let mut more_text = false;
        if use_bat
            && let Some(bat) = Self::bat_tool()
            && let Some(out) = Self::run_preview_tool(
                Command::new(bat)
                    .args([
                        "--paging=never",
                        "--style=numbers",
                        "--color=always",
                        "--line-range",
                    ])
                    .arg(format!("1:{probe_lines}"))
                    .args(
                        Self::bat_theme_for(theme_id)
                            .map(|theme| vec!["--theme".to_string(), theme])
                            .unwrap_or_default(),
                    )
                    .arg(&text_path),
                Some(probe_lines),
                cancel,
            )
            && out.status.success()
        {
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            let mut text_lines = text.lines();
            lines.extend(
                text_lines
                    .by_ref()
                    .take(TEXT_PREVIEW_MAX_LINES)
                    .map(|s| s.to_string()),
            );
            more_text = text_lines.next().is_some();
        }

        // Fall back to reading the file directly when bat is unavailable or
        // produced no content, prepending our own line-number gutter.
        if lines.len() == header_len {
            // Only the first lines are shown: cap the read so selecting a
            // multi-GB file doesn't pull it all into memory.
            const TEXT_PREVIEW_MAX_BYTES: u64 = 256 * 1024;
            let mut bytes = Vec::new();
            if let Ok(file) = fs::File::open(&text_path) {
                let _ = file.take(TEXT_PREVIEW_MAX_BYTES).read_to_end(&mut bytes);
            }
            let text = String::from_utf8_lossy(&bytes).into_owned();
            let mut text_lines = text.lines();
            lines.extend(
                text_lines
                    .by_ref()
                    .take(TEXT_PREVIEW_MAX_LINES)
                    .enumerate()
                    .map(|(idx, line)| {
                        format!(
                            "\x1b[38;5;240m{:>4} │\x1b[0m {}",
                            idx + 1,
                            ui::ansi::expand_tabs(line, 4)
                        )
                    }),
            );
            more_text = text_lines.next().is_some() || text_size > bytes.len() as u64;
        }

        if more_text {
            // Counting is a cheap byte scan; skipped for huge files, which
            // already carry the "larger than 10MB" header.
            let total = (size <= 10 * 1024 * 1024)
                .then(|| Self::count_lines(&text_path, cancel))
                .flatten();
            let detail = match total {
                Some(total) => format!("showing first {TEXT_PREVIEW_MAX_LINES} of {total} lines"),
                None => format!("showing first {TEXT_PREVIEW_MAX_LINES} lines"),
            };
            lines.push(Self::truncation_marker(&detail));
        }

        if let Some(tmp) = &indented {
            let _ = fs::remove_file(tmp);
        }

        if lines.is_empty() {
            lines.push("[no preview output]".to_string());
        }

        let label = if indented.is_some() {
            "JSON, indented · "
        } else {
            ""
        };
        let footer = Some(format!("{label}Size: {}", App::format_size(size)));
        let line_kinds = vec![PreviewLineKind::Plain; lines.len()];
        PreviewContentMsg::Ready {
            request_id,
            path,
            lines,
            line_kinds,
            footer,
            image_rgb: None,
            image_png: None,
        }
    }

    /// Runs a preview tool detached from the tty with bounded resources: a
    /// timeout, a cap on captured stdout (`max_lines`, plus a byte ceiling for
    /// ANSI-heavy output), and the request's cancel flag so a superseded
    /// preview stops its tool instead of running to completion.
    fn run_preview_tool(
        cmd: &mut Command,
        max_lines: Option<usize>,
        cancel: &AtomicBool,
    ) -> Option<std::process::Output> {
        Self::run_preview_tool_inner(cmd, max_lines, cancel, None)
    }

    fn run_preview_tool_inner(
        cmd: &mut Command,
        max_lines: Option<usize>,
        cancel: &AtomicBool,
        stdin_path: Option<&Path>,
    ) -> Option<std::process::Output> {
        let cmd = std::mem::replace(cmd, Command::new("true"));
        crate::util::command::output_with_limits(
            cmd,
            crate::util::command::CaptureLimits {
                timeout: PREVIEW_TOOL_TIMEOUT,
                max_lines,
                max_bytes: Some(PREVIEW_TOOL_MAX_BYTES),
                cancel: Some(cancel),
                stdin_path,
            },
        )
        .ok()
    }

    /// Runs a preview tool that prints capturable text/ANSI to stdout and
    /// returns up to `max_lines` lines; None on spawn failure, non-zero exit,
    /// or blank output so callers fall through to the next renderer.
    fn capture_preview_tool(
        cmd: &mut Command,
        max_lines: usize,
        cancel: &AtomicBool,
    ) -> Option<Vec<String>> {
        Self::capture_preview_tool_inner(cmd, None, max_lines, cancel)
    }

    /// [`Self::capture_preview_tool`] with `stdin_path` fed on stdin.
    fn capture_preview_tool_with_stdin(
        cmd: &mut Command,
        stdin_path: &Path,
        max_lines: usize,
        cancel: &AtomicBool,
    ) -> Option<Vec<String>> {
        Self::capture_preview_tool_inner(cmd, Some(stdin_path), max_lines, cancel)
    }

    fn capture_preview_tool_inner(
        cmd: &mut Command,
        stdin_path: Option<&Path>,
        max_lines: usize,
        cancel: &AtomicBool,
    ) -> Option<Vec<String>> {
        // Detached from the tty (inside `run_preview_tool`): even with stdin
        // null some tools (mmdflux) open /dev/tty for a terminal query whose
        // reply sb's event loop eats, stalling the tool.
        // One extra line is captured to tell whether the output was cut.
        let out = Self::run_preview_tool_inner(cmd, Some(max_lines + 1), cancel, stdin_path)?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let mut text_lines = text.lines();
        let mut lines: Vec<String> = text_lines
            .by_ref()
            .take(max_lines)
            .map(|s| s.to_string())
            .collect();
        if lines.iter().all(|l| l.trim().is_empty()) {
            return None;
        }
        if text_lines.next().is_some() {
            lines.push(Self::truncation_marker(&format!(
                "output cut after {max_lines} lines"
            )));
        }
        Some(lines)
    }

    /// bat theme matching the active sb theme: the first candidate that this
    /// bat knows (user-installed themes of the same name win over the
    /// closest built-in). None keeps bat's own choice: when the user set
    /// `BAT_THEME` or `--theme` in bat's config, or no close theme exists.
    fn bat_theme_for(theme_id: crate::ui::theme::ThemeId) -> Option<String> {
        static USER_CHOSE: OnceLock<bool> = OnceLock::new();
        static AVAILABLE: OnceLock<Vec<String>> = OnceLock::new();
        if *USER_CHOSE.get_or_init(Self::user_set_bat_theme) {
            return None;
        }
        let spec = ui::theme::theme_spec(theme_id);
        let candidates: &[&str] = match spec.name {
            "nord" => &["Nord"],
            "solarized" => &["Solarized (dark)"],
            "gruvbox" => &["gruvbox-dark"],
            "dracula" => &["Dracula"],
            "onedark" => &["OneHalfDark", "TwoDark"],
            "rose-pine" => &["rose-pine", "Rosé Pine", "Catppuccin Mocha"],
            "everforest" => &["everforest", "Everforest Dark", "gruvbox-dark"],
            "kanagawa" => &["kanagawa", "Kanagawa", "Catppuccin Macchiato"],
            _ if Self::theme_is_light(spec) => &["GitHub", "OneHalfLight"],
            _ => &[],
        };
        if candidates.is_empty() {
            return None;
        }
        let available = AVAILABLE.get_or_init(Self::list_bat_themes);
        candidates.iter().find_map(|want| {
            available
                .iter()
                .find(|have| have.eq_ignore_ascii_case(want))
                .cloned()
        })
    }

    /// Whether the user picked a bat theme themselves (env or config file).
    fn user_set_bat_theme() -> bool {
        if std::env::var_os("BAT_THEME").is_some_and(|v| !v.is_empty()) {
            return true;
        }
        let config = std::env::var_os("BAT_CONFIG_PATH")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("XDG_CONFIG_HOME")
                    .map(PathBuf::from)
                    .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
                    .map(|dir| dir.join("bat").join("config"))
            });
        config
            .and_then(|p| fs::read_to_string(p).ok())
            .is_some_and(|text| {
                text.lines()
                    .map(str::trim_start)
                    .any(|l| l.starts_with("--theme"))
            })
    }

    fn list_bat_themes() -> Vec<String> {
        // Debian/Ubuntu install the binary as `batcat`.
        let mut cmd = Command::new(Self::bat_tool().unwrap_or_else(|| "bat".to_string()));
        cmd.args(["--list-themes", "--color=never"]);
        crate::util::command::output_with_limits(
            cmd,
            crate::util::command::CaptureLimits {
                timeout: Duration::from_secs(5),
                ..Default::default()
            },
        )
        .map(|out| {
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect()
        })
        .unwrap_or_default()
    }

    /// glow style for the active sb theme; `GLAMOUR_STYLE` wins when set.
    fn glow_style_for(theme_id: crate::ui::theme::ThemeId) -> String {
        if let Some(style) = std::env::var("GLAMOUR_STYLE")
            .ok()
            .filter(|s| !s.trim().is_empty())
        {
            return style;
        }
        let spec = ui::theme::theme_spec(theme_id);
        if spec.name == "dracula" {
            "dracula".to_string()
        } else if Self::theme_is_light(spec) {
            "light".to_string()
        } else {
            "dark".to_string()
        }
    }

    /// A theme (e.g. a custom skin) whose panel background is light.
    fn theme_is_light(spec: &crate::ui::theme::ThemeSpec) -> bool {
        match spec.bg_panel {
            Color::Rgb(r, g, b) => {
                // Rec. 709 luma, 0-255.
                (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) > 140.0
            }
            Color::White | Color::Gray => true,
            _ => false,
        }
    }

    /// Footer for an image (or video) preview: pixel dimensions when the
    /// header can be read (no full decode), then the file size.
    fn media_footer(path: &std::path::Path) -> String {
        let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        let size = format!("Size: {}", App::format_size(size));
        match image::image_dimensions(path) {
            Ok((w, h)) => format!("{w}×{h} · {size}"),
            Err(_) => size,
        }
    }

    /// A dim closing line telling the user the preview stops short of the
    /// whole file, so the end of the scroll isn't mistaken for end of file.
    pub(crate) fn truncation_marker(detail: &str) -> String {
        format!("\x1b[2;3m… preview truncated: {detail}\x1b[0m")
    }

    /// Number of lines in a text file (a trailing line without a newline
    /// counts); None when unreadable or cancelled.
    fn count_lines(path: &std::path::Path, cancel: &AtomicBool) -> Option<usize> {
        let mut file = fs::File::open(path).ok()?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut count = 0usize;
        let mut last = b'\n';
        loop {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let n = file.read(&mut buf).ok()?;
            if n == 0 {
                break;
            }
            count += buf[..n].iter().filter(|&&b| b == b'\n').count();
            last = buf[n - 1];
        }
        if last != b'\n' {
            count += 1;
        }
        Some(count)
    }

    /// Wraps captured tool output into a Ready message with the standard size
    /// footer, tagging which integration produced the preview.
    fn tool_preview_ready(
        request_id: u64,
        path: PathBuf,
        lines: Vec<String>,
        tool: &str,
    ) -> PreviewContentMsg {
        let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let footer = Some(format!("{} · Size: {}", tool, App::format_size(size)));
        let line_kinds = vec![PreviewLineKind::Plain; lines.len()];
        PreviewContentMsg::Ready {
            request_id,
            path,
            lines,
            line_kinds,
            footer,
            image_rgb: None,
            image_png: None,
        }
    }

    /// Wraps an image/video preview: decoded pixels, or the text (block art or
    /// an error note) standing in for them.
    fn media_preview_ready(
        request_id: u64,
        path: PathBuf,
        lines: Vec<String>,
        image_rgb: Option<(Vec<u8>, u32, u32)>,
    ) -> PreviewContentMsg {
        PreviewContentMsg::Ready {
            request_id,
            footer: Some(Self::media_footer(&path)),
            path,
            line_kinds: vec![PreviewLineKind::Plain; lines.len()],
            lines,
            image_rgb,
            image_png: None,
        }
    }

    /// Text output of a terminal recording. asciinema 3 exports it with
    /// `convert`; 2.x has no such command and prints it with `cat` (which in
    /// 3.x joins recordings instead, hence the order).
    fn render_cast_preview_lines(path: &Path, cancel: &AtomicBool) -> Option<Vec<String>> {
        let mut lines = Self::capture_preview_tool(
            Command::new("asciinema")
                .args(["convert", "-f", "txt"])
                .arg(path)
                .arg("-"),
            400,
            cancel,
        )
        .or_else(|| {
            Self::capture_preview_tool(Command::new("asciinema").arg("cat").arg(path), 400, cancel)
        })?;
        for line in &mut lines {
            *line = Self::last_overwrite(line).to_string();
        }
        Some(lines)
    }

    /// What a terminal line shows after carriage returns: the text following
    /// the last one (progress bars redraw themselves this way).
    fn last_overwrite(line: &str) -> &str {
        let line = line.trim_end_matches('\r');
        line.rsplit('\r').next().unwrap_or(line)
    }

    /// Renders an image to ANSI symbol art sized to the preview pane; like
    /// [`Self::render_preview_with_timg`], but with chafa.
    fn render_preview_with_chafa(
        path: &PathBuf,
        cols: u16,
        rows: u16,
        cancel: &AtomicBool,
    ) -> Option<Vec<String>> {
        // Colors are explicit: chafa would guess from $TERM.
        Self::capture_preview_tool(
            Command::new("chafa")
                .args(["-f", "symbols", "-c", "full", "--animate", "off"])
                .arg("-s")
                .arg(format!("{}x{}", cols.max(4), rows.max(2)))
                .arg(path),
            usize::from(rows.max(2)) + 1,
            cancel,
        )
    }

    /// Renders an image or a video's first frame to ANSI quarter-block text
    /// sized to the preview pane. `-pq` keeps the output plain capturable text
    /// (never kitty/sixel escapes); returns None on any failure so callers can
    /// fall back to the built-in renderers.
    fn render_preview_with_timg(
        path: &PathBuf,
        cols: u16,
        rows: u16,
        cancel: &AtomicBool,
    ) -> Option<Vec<String>> {
        let out = Self::run_preview_tool(
            Command::new("timg")
                .arg(format!("-g{}x{}", cols.max(4), rows.max(2)))
                .args(["-pq", "--frames=1", "--loops=1"])
                .arg(path),
            None,
            cancel,
        )?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let lines: Vec<String> = text.lines().map(|s| s.to_string()).collect();
        if lines.iter().all(|l| l.trim().is_empty()) {
            return None;
        }
        Some(lines)
    }

    pub(crate) fn preview_json_with_jnv(path: &PathBuf) -> io::Result<()> {
        let mut child = Command::new("jnv").arg(path).spawn()?;
        println!("Viewing JSON: {}", path.display());
        println!("Press q, Esc, or Left to close preview.");
        crate::util::tui::wait_child_or_stop_key(&mut child)
    }

    pub(crate) fn preview_single_image_with_tool(path: &PathBuf, tool: &str) -> bool {
        // `$tool` is expanded unquoted on purpose: it is a trusted, hardcoded
        // invocation that may carry flags (e.g. "timg --loops=1").
        let script = r#"
tool="$1"
img="$2"
clear
$tool -- "$img"
# Drain stray terminal-query replies left by the viewer (cell size,
# background color) so they don't count as the dismissing keypress.
while IFS= read -rsn1 -t 0.05 _; do :; done
printf '\n[Press any key to return]\n'
IFS= read -rsn1 _
"#;

        Command::new("bash")
            .arg("-lc")
            .arg(script)
            .arg("--")
            .arg(tool)
            .arg(path)
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    pub(crate) fn preview_cast_with_asciinema(path: &PathBuf) -> io::Result<()> {
        execute!(io::stdout(), TermClear(ClearType::All), MoveTo(0, 0))?;
        let mut child = Command::new("asciinema")
            .arg("play")
            .arg(path)
            .stdin(Stdio::null())
            .spawn()?;
        println!("Playing cast: {}", path.display());
        println!("Press q, Esc, or Left to stop playback.");
        crate::util::tui::wait_child_or_stop_key(&mut child)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_overwrite_keeps_final_text() {
        assert_eq!(App::last_overwrite("plain"), "plain");
        assert_eq!(App::last_overwrite("hello\r"), "hello");
        assert_eq!(App::last_overwrite("10%\r50%\r100%\r"), "100%");
        assert_eq!(App::last_overwrite("\r"), "");
    }
}
