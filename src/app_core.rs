//! Core `App` methods (navigation, entries, input, confirm dialogs, bookmarks).
//! Extracted from main.rs to keep the entry-point file navigable.
use crate::ui::dialogs::DeleteChoice;
use crate::*;

impl App {
    /// `sb -e FILE`: open `path` in an editor on the plain terminal and
    /// return its exit code.
    pub(crate) fn open_path_in_editor_cli(path: &PathBuf) -> io::Result<i32> {
        use crate::util::command::run_cli;
        // Check if file is binary and use appropriate editor
        if Self::is_binary_file(path) {
            // Try hexedit first (interactive binary editor)
            if Self::integration_probe("hexedit").0 {
                return Ok(run_cli(Command::new("hexedit").arg(path)));
            }
            // Fall back to hexyl with less paging if hexedit is not available
            if Self::integration_probe("hexyl").0 {
                let mut cmd = Command::new("hexyl");
                cmd.arg(path);
                return Ok(if crate::util::command::pipe_to_pager(cmd) {
                    0
                } else {
                    1
                });
            }
        }

        // For text files or if no binary editors available, use regular editor
        Ok(run_cli(crate::util::command::editor().arg(path)))
    }

    pub(crate) fn new() -> io::Result<Self> {
        let current_dir = app_init::init_current_dir()?;
        let mut app = Self::with_defaults(current_dir);
        app.refresh_header_clock_if_needed();
        app.refresh_entries()?;
        app.request_notes_for_current_dir_once();
        app.request_notes_for_right_panel_once();
        app.request_git_info_for_current_dir_once();
        // Restore persisted view mode from ~/.config/sb/config
        let (mut persist, config_error) = match util::config::SbPersistConfig::try_load() {
            Ok(persist) => (persist, None),
            Err(e) => (util::config::SbPersistConfig::default(), Some(e)),
        };
        // Before the first preview, which may depend on the width of its pane.
        app.split_percent = persist.split_percent;
        for key in &persist.disabled_integrations {
            app.integration.overrides.insert(key.clone(), false);
        }
        app.places.shown.clone_from(&persist.places_show);
        match persist.view_mode.as_str() {
            "Preview" => app.cycle_view_mode(),
            "DualPanel" => {
                app.cycle_view_mode();
                app.cycle_view_mode();
            }
            "Places" => app.show_preview_pane(ViewMode::Places),
            _ => {}
        }
        // Persisted Nerd Font choice overrides the NERD_FONT_ACTIVE env var.
        // Applied before set_active_theme so the render-cache rebuild uses the
        // correct glyph mode.
        if let Some(nf) = persist.nerd_font {
            app.nerd_font_active = nf;
        }
        // Persisted "disable clock" choice: show the disk pill instead of the clock.
        if let Some(dc) = persist.disable_clock {
            app.disable_clock = dc;
        }
        app.hide_notes = persist.hide_notes;
        app.background = persist.background;
        ui::palette::set_background(persist.background);
        app.preview.wrap = persist.preview_wrap;
        // Persisted filename-color mode; applied before set_active_theme so the
        // first render-cache build uses it.
        app.filename_color_mode = persist.filename_color_mode;
        // Restore persisted AI commit-message settings (provider/model/key).
        app.ai.provider = persist.ai_provider.clone();
        app.ai.models = persist.ai_models.clone();
        app.ai.api_keys = persist.ai_api_keys.clone();
        // The live buffers show the active provider's model and key.
        app.ai.model = app
            .ai
            .models
            .get(&app.ai.provider)
            .cloned()
            .unwrap_or_default();
        app.ai.api_key = app
            .ai
            .api_keys
            .get(&app.ai.provider)
            .cloned()
            .unwrap_or_default();
        app.ai.auto_commit = persist.ai_auto_commit;
        // Restore custom keyboard shortcuts.
        app.keymap = util::keymap::KeyMap::from_overrides(&persist.shortcuts);
        app.set_active_theme(ui::theme::theme_by_name(&persist.current_theme));
        // Restore persisted folder-size calculation toggle (kicks off the scan).
        if persist.folder_size_enabled {
            app.set_folder_size_enabled(true);
        }
        // Load Lua plugins and fire their on_start hooks. Errors are
        // recorded per plugin and shown in the Plugins panel, those of hooks
        // also in the status line.
        let plugins_dir = plugin::discovery::plugins_dir();
        // With an unreadable config we don't know which plugins were already
        // seeded (or deleted by the user), so leave the directory alone.
        if config_error.is_none()
            && plugin::discovery::seed_bundled_plugins(&plugins_dir, &mut persist)
        {
            let _ = persist.save();
        }
        plugin::discovery::update_bundled_plugins(&plugins_dir);
        if config_error.is_none() {
            plugin::discovery::write_type_stubs(&crate::util::config::config_dir());
        }
        app.load_plugins(&persist);
        if let Some(e) = config_error {
            app.set_status(format!(
                "config not loaded, settings won't be saved: {e} ({})",
                util::config::persist_config_path().display()
            ));
        }
        Ok(app)
    }

    /// An `App` showing nothing yet, before the saved settings are applied.
    pub(crate) fn with_defaults(current_dir: PathBuf) -> Self {
        let internal_search_content_limits = Self::internal_search_content_limits();
        Self {
            left: PanelState {
                dir: current_dir,
                entries: Vec::new(),
                entry_render_cache: Vec::new(),
                list_aggregates: ListAggregates::default(),
                selected_index: 0,
                marked_indices: HashSet::new(),
                table_state: TableState::default(),
                sort_mode: SortMode::NameAsc,
                show_hidden: false,
                folder_filter: None,
                on_network: false,
                pending_listing: None,
                list_scroll_dragging: false,
                list_scroll_grab_offset: 0,
                list_last_click: None,
                marked_range: None,
                tree_row_prefixes: Vec::new(),
                selected_total_size: AsyncJobState::default(),
                selected_total_size_pending: false,
                selected_total_size_bytes: None,
                selected_total_size_items: 0,
            },
            directory_selection: HashMap::new(),
            archive_mounts: Vec::new(),
            mode: AppMode::Browsing,
            clipboard: Vec::new(),
            folder_filter_visible: false,
            input_buffer: String::new(),
            input_cursor: 0,
            status_message: String::new(),
            right_status_message: String::new(),
            page_size: 20,
            remote: RemoteState::default(),
            copy: CopyOperation::default(),
            transfer: TransferState::default(),
            archive: ArchiveOperation::default(),
            nerd_font_active: env::var("NERD_FONT_ACTIVE")
                .map(|v| v == "1")
                .unwrap_or(false),
            filename_color_mode: FilenameColorMode::Full,
            os_icon: ui::icons::os_nerd_icon().map(|(g, _)| {
                (
                    g,
                    ui::theme::theme_spec(ui::theme::ThemeId::original()).icon_os,
                )
            }),
            no_color: env_flag_true(&["NO_COLOR"]),
            show_icons: env::var("TERMINAL_ICONS").map(|v| v != "0").unwrap_or(true),
            bookmarks: BookmarkUiState {
                cache: Self::load_bookmarks(),
                ..Default::default()
            },
            integration: IntegrationUiState::default(),
            confirm_delete: ConfirmDeleteState::default(),
            delete: Default::default(),
            help: HelpState::default(),
            dialog_focus: None,
            git: GitInfoState::default(),
            disable_clock: false,
            hide_notes: false,
            split_percent: Default::default(),
            background: Default::default(),
            size: SizeState::default(),
            tree: TreeState::default(),
            sort_menu_selected: 0,
            panel_tab: 0,
            active_theme: ui::theme::ThemeId::original(),
            themes: ThemePanelState::default(),
            settings_selected: 0,
            keymap: util::keymap::KeyMap::default(),
            plugins: plugin::runtime::PluginRuntime::empty(),
            shortcuts_panel: ShortcutsPanelState::default(),
            plugins_panel: PluginsPanelState::default(),
            plugin_dialog: None,
            item_menu: None,
            jobs_cancel: Default::default(),
            ai: AiState {
                provider: "groq".to_string(),
                ..Default::default()
            },
            organize: OrganizeState::default(),
            search: SearchState {
                candidates: Vec::new(),
                candidate_symlinks: HashSet::new(),
                results: Vec::new(),
                selected: 0,
                scope: InternalSearchScope::Filename,
                candidates_rx: None,
                candidates_scan_id: 0,
                candidates_pending: false,
                candidates_truncated: false,
                content_rx: None,
                content_cancel: None,
                content_request_id: 0,
                content_pending: false,
                content_limit_note: None,
                content_limits: internal_search_content_limits,
                limits_menu_open: false,
                limits_selected: 0,
                regex_mode: false,
                regex: None,
                regex_error: None,
            },
            notes: NotesState::default(),
            meta: MetaState {
                group_width: 1,
                owner_width: 1,
            },
            header_clock: HeaderClockState::default(),
            needs_redraw: true,
            db_preview: DbPreviewState {
                row_limit: 8,
                ..Default::default()
            },
            view_mode: ViewMode::Normal,
            places: Default::default(),
            preview: PreviewState::default(),
            pane_video: None,
            pane_video_want_since: None,
            footer_shortcut_zones: Vec::new(),
            active_panel: DualPanelSide::Left,
            right: PanelState {
                dir: PathBuf::new(),
                entries: Vec::new(),
                entry_render_cache: Vec::new(),
                list_aggregates: ListAggregates::default(),
                selected_index: 0,
                marked_indices: HashSet::new(),
                table_state: TableState::default(),
                sort_mode: SortMode::NameAsc,
                show_hidden: false,
                folder_filter: None,
                on_network: false,
                pending_listing: None,
                list_scroll_dragging: false,
                list_scroll_grab_offset: 0,
                list_last_click: None,
                marked_range: None,
                tree_row_prefixes: Vec::new(),
                selected_total_size: AsyncJobState::default(),
                selected_total_size_pending: false,
                selected_total_size_bytes: None,
                selected_total_size_items: 0,
            },
        }
    }

    /// Refresh the cached header clock string. Returns `true` when the displayed
    /// minute changed (so the event loop knows it must repaint).
    pub(crate) fn refresh_header_clock_if_needed(&mut self) -> bool {
        let now = Local::now();
        let minute_key = now.timestamp().div_euclid(60);
        if self.header_clock.minute_key == Some(minute_key) {
            return false;
        }
        self.header_clock.minute_key = Some(minute_key);
        self.header_clock.text = now.format("%Y-%m-%d %H:%M").to_string();
        true
    }

    /// Whether any background job still has a live channel that a future `pump_*`
    /// call could deliver results on. The event loop uses this to decide whether
    /// an idle (event-less) iteration still needs to repaint.
    ///
    /// INVARIANT: every async `Receiver`/`AsyncJobState` field on `App`/`PanelState`
    /// must be listed here. Add new background sources to this list or their
    /// results may not appear until the next user input.
    pub(crate) fn has_active_async_work(&self) -> bool {
        self.copy.rx.is_some()
            || self.copy.total_rx.is_some()
            || !self.transfer.paste_queue.is_empty()
            || self.delete.rx.is_some()
            || self.archive.rx.is_some()
            || self.archive.extract_rx.is_some()
            || self.archive.mount_rx.is_some()
            || self.db_preview.job.rx.is_some()
            || self.remote.rclone_rx.is_some()
            || self.ai.unsaved_since.is_some()
            || self.left.pending_listing.is_some()
            || self.right.pending_listing.is_some()
            || self.size.free_space_rx.is_some()
            || self.search.candidates_rx.is_some()
            || self.search.content_rx.is_some()
            || self.transfer.download_rx.is_some()
            || self.git.info_rx.is_some()
            || self.size.folder_size.rx.is_some()
            || self.size.current_dir_total_size.rx.is_some()
            || self.left.selected_total_size.rx.is_some()
            || self.right.selected_total_size.rx.is_some()
            || self.notes.rx.is_some()
            || self.notes.right_rx.is_some()
            || self.preview.rx.is_some()
            || self.ai.commit_rx.is_some()
            || self.ai.key_check_rx.is_some()
            || self.ai.key_edit_at.is_some()
            || self.organize.rx.is_some()
            || self.remote.job.is_some()
            || self.remote.icon_rx.is_some()
            || self.plugins.has_pending_spawns()
    }

    pub(crate) fn search_spans_with_ranges(
        text: &str,
        ranges: &[(usize, usize)],
        base_style: Style,
        match_style: Style,
    ) -> Vec<Span<'static>> {
        ui::search::search_spans_with_ranges(text, ranges, base_style, match_style)
    }

    /// Refresh the left panel, reporting a failure on the active panel's
    /// status line. Never clears the status on success, so a message set
    /// before the refresh survives it; actions that should drop a stale
    /// message call [`Self::clear_status`] themselves.
    pub(crate) fn refresh_entries_or_status(&mut self) -> bool {
        if self.refresh_slow_panel(DualPanelSide::Left, false) {
            return true;
        }
        match self.refresh_entries() {
            Ok(()) => true,
            Err(e) => {
                self.set_status(format!("refresh failed: {}", e));
                false
            }
        }
    }

    /// Like [`Self::refresh_entries_or_status`], but a failure always goes to
    /// the left panel's own status line, even when the right panel is active.
    /// Used when something other than the user's own action changed the list,
    /// so the cursor and marks stay on the same items.
    pub(crate) fn refresh_entries_or_report(&mut self) -> bool {
        if self.refresh_slow_panel(DualPanelSide::Left, true) {
            return true;
        }
        let kept = self.left.cursor_and_marks();
        match self.refresh_entries() {
            Ok(()) => {
                self.left.restore_cursor_and_marks(kept);
                true
            }
            Err(e) => {
                self.status_message = format!("refresh failed: {e}");
                false
            }
        }
    }

    /// Right-panel counterpart of [`Self::refresh_entries_or_status`].
    pub(crate) fn refresh_right_panel_or_status(&mut self) -> bool {
        if self.refresh_slow_panel(DualPanelSide::Right, false) {
            return true;
        }
        match self.refresh_right_panel_entries() {
            Ok(()) => true,
            Err(e) => {
                self.set_status(format!("refresh failed: {e}"));
                false
            }
        }
    }

    /// Right-panel counterpart of [`Self::refresh_entries_or_report`].
    pub(crate) fn refresh_right_panel_or_report(&mut self) -> bool {
        if self.refresh_slow_panel(DualPanelSide::Right, true) {
            return true;
        }
        let kept = self.right.cursor_and_marks();
        match self.refresh_right_panel_entries() {
            Ok(()) => {
                self.right.restore_cursor_and_marks(kept);
                true
            }
            Err(e) => {
                self.right_status_message = format!("refresh failed: {e}");
                false
            }
        }
    }

    pub(crate) fn try_enter_dir(&mut self, target: PathBuf) {
        self.enter_dir(DualPanelSide::Left, target, None);
    }

    /// Whether actions apply to the right panel.
    pub(crate) fn right_panel_active(&self) -> bool {
        self.active_side() == DualPanelSide::Right
    }

    /// The panel actions apply to: the right one only while it is active in
    /// dual-panel mode.
    pub(crate) fn active_panel_state(&self) -> &PanelState {
        if self.right_panel_active() {
            &self.right
        } else {
            &self.left
        }
    }

    pub(crate) fn active_panel_state_mut(&mut self) -> &mut PanelState {
        if self.right_panel_active() {
            &mut self.right
        } else {
            &mut self.left
        }
    }

    pub(crate) fn active_panel_dir(&self) -> PathBuf {
        self.active_panel_state().dir.clone()
    }

    /// Refresh whichever panels show `dir`, e.g. when a background job that
    /// wrote there finishes (the active panel may have changed meanwhile), and
    /// put their cursor on `select`.
    pub(crate) fn refresh_panels_showing(&mut self, dir: &std::path::Path, select: Option<&str>) {
        if self.left.dir == dir
            && self.refresh_entries_or_report()
            && let Some(name) = select
        {
            self.select_entry_named(name);
        }
        if self.is_dual_panel_mode()
            && self.right.dir == dir
            && self.refresh_right_panel_or_report()
            && let Some(name) = select
        {
            self.select_right_entry_named(name);
        }
    }

    pub(crate) fn select_active_index(&mut self, index: usize) {
        let panel = self.active_panel_state_mut();
        panel.selected_index = index;
        panel.table_state.select(Some(index));
    }

    /// Open the rename dialog for `path`.
    pub(crate) fn begin_rename(&mut self, path: PathBuf) {
        let current_name = crate::util::classify::display_name(&path);
        self.transfer.rename_target = Some(ui::dialogs::DialogTarget::new(path));
        self.begin_input_edit(AppMode::Renaming, current_name);
    }

    /// Move any panel showing something under `mount` back to `return_dir`.
    /// Returns whether the (left, right) panel was moved.
    pub(crate) fn leave_mount_dirs(
        &mut self,
        mount: &std::path::Path,
        return_dir: &std::path::Path,
    ) -> (bool, bool) {
        let leave = |panel: &mut PanelState| {
            let inside = panel.dir.starts_with(mount);
            if inside {
                panel.dir = return_dir.to_path_buf();
            }
            inside
        };
        (leave(&mut self.left), leave(&mut self.right))
    }

    pub(crate) fn active_selected_entry_path(&self) -> Option<PathBuf> {
        self.active_panel_state().cursor_path()
    }

    pub(crate) fn active_entries_empty(&self) -> bool {
        self.active_panel_state().entries.is_empty()
    }

    pub(crate) fn try_enter_dir_on_active_panel(&mut self, target: PathBuf) {
        self.enter_dir(self.active_side(), target, None);
    }

    /// Whether the folder-filter box currently applies to the left/main panel.
    pub(crate) fn folder_filter_on_left(&self) -> bool {
        self.folder_filter_visible && !(self.right_panel_active())
    }

    /// Whether the folder-filter box currently applies to the right panel.
    pub(crate) fn folder_filter_on_right(&self) -> bool {
        self.folder_filter_visible && self.right_panel_active()
    }

    /// Open the folder-filter box on the active panel, seeding it with the
    /// current filter pattern (if any) so it can be edited in place.
    pub(crate) fn begin_folder_filter(&mut self) {
        let current = self
            .active_panel_state()
            .folder_filter
            .as_ref()
            .map(|f| f.pattern.clone())
            .unwrap_or_default();
        self.folder_filter_visible = true;
        // From the box, the keys lead to the list.
        self.preview.pane_focus = PreviewPaneFocus::Folder;
        self.begin_input_edit(AppMode::FolderFilter, current);
    }

    /// Re-derive and apply the folder filter from the current input buffer to
    /// the active panel, refreshing its listing live.
    pub(crate) fn apply_folder_filter_live(&mut self) {
        let pattern = self.input_buffer.trim().to_string();
        let new_filter = if pattern.is_empty() {
            None
        } else {
            let candidate = PathInputFilter {
                mode: PathFilterMode::Contains,
                pattern,
            };
            match Self::build_path_filter_regex(&candidate) {
                Ok(_) => Some(candidate),
                Err(err) => {
                    self.set_status(format!("invalid filter regex: {}", err));
                    None
                }
            }
        };
        if self.right_panel_active() {
            self.right.folder_filter = new_filter;
            self.refresh_active_filter();
        } else {
            self.left.folder_filter = new_filter;
            self.clear_status();
            self.refresh_active_filter();
        }
        // Park the cursor on the first match so leaving the box with
        // Down lands there instead of wherever the cursor was before.
        self.select_active_first_entry();
    }

    /// Hide the folder-filter box and clear the filter on the active panel.
    pub(crate) fn clear_folder_filter(&mut self) {
        self.folder_filter_visible = false;
        self.clear_input_edit();
        self.mode = AppMode::Browsing;
        if self.right_panel_active() {
            if self.right.folder_filter.take().is_some() {
                self.refresh_right_panel_or_report();
            }
        } else if self.left.folder_filter.take().is_some() {
            self.clear_status();
            self.refresh_entries_or_status();
        }
    }

    pub(crate) fn create_temp_selection_path(prefix: &str) -> io::Result<PathBuf> {
        crate::util::tmp::private_file(&format!("{prefix}_"), ".txt")
    }

    pub(crate) fn remote_mount_for_path(&self, path: &PathBuf) -> Option<&SshMount> {
        self.remote
            .ssh_mounts
            .iter()
            .filter(|mount| path == &mount.mount_path || path.starts_with(&mount.mount_path))
            .max_by_key(|mount| mount.mount_path.components().count())
    }

    pub(crate) fn display_path_for(&self, path: &PathBuf) -> String {
        let Some(mount) = self.remote_mount_for_path(path) else {
            let path_str = path.to_string_lossy().into_owned();
            if let Ok(home) = env::var("HOME") {
                if path_str == home {
                    return "~".to_string();
                }
                let home_prefix = format!("{}/", home);
                if let Some(rest) = path_str.strip_prefix(&home_prefix) {
                    return format!("~/{}", rest);
                }
            }
            return path_str;
        };

        let rel = path
            .strip_prefix(&mount.mount_path)
            .ok()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();

        if rel.is_empty() {
            return mount.remote_root.clone();
        }

        if mount.remote_root == "/" {
            format!("/{}", rel)
        } else if mount.remote_root.ends_with('/') {
            format!("{}{}", mount.remote_root, rel)
        } else {
            format!("{}/{}", mount.remote_root, rel)
        }
    }

    pub(crate) fn remember_current_selection(&mut self) {
        self.directory_selection
            .insert(self.left.dir.clone(), self.left.selected_index);
    }

    pub(crate) fn restore_selection_for_current_dir(&mut self) {
        if self.left.entries.is_empty() {
            self.left.selected_index = 0;
            self.left.table_state.select(None);
            return;
        }

        let index = self
            .directory_selection
            .get(&self.left.dir)
            .copied()
            .unwrap_or(0)
            .min(self.left.entries.len() - 1);
        self.left.selected_index = index;
        self.left.table_state.select(Some(index));
    }

    pub(crate) fn try_enter_parent_dir(&mut self) {
        let child_name = self
            .left
            .dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());

        if let Some(parent) = self.left.dir.parent() {
            self.try_enter_dir(parent.to_path_buf());
            if let Some(name) = child_name {
                self.select_entry_named(&name);
            }
        }
    }

    pub(crate) fn resolve_input_path(&self, raw: &str) -> PathBuf {
        let trimmed = raw.trim();
        if let Some(rest) = trimmed.strip_prefix("~/")
            && let Ok(home) = env::var("HOME")
        {
            return PathBuf::from(home).join(rest);
        }
        if trimmed == "~"
            && let Ok(home) = env::var("HOME")
        {
            return PathBuf::from(home);
        }

        let candidate = PathBuf::from(trimmed);
        if candidate.is_absolute() {
            candidate
        } else {
            self.left.dir.join(candidate)
        }
    }

    pub(crate) fn apply_path_input(&mut self) {
        let raw_input = self.input_buffer.trim().to_string();
        let target = self.resolve_input_path(&raw_input);
        if target.is_dir() {
            // No-op: same directory, no filter to clear — skip refresh to avoid timestamp flicker
            if target == self.left.dir && self.left.folder_filter.is_none() {
                self.mode = AppMode::Browsing;
                self.clear_input_edit();
                return;
            }
            self.left.folder_filter = None;
            self.try_enter_dir(target);
            self.mode = AppMode::Browsing;
            self.clear_input_edit();
            return;
        }

        let Some((base_raw, filter)) = Self::parse_path_filter_suffix(&raw_input) else {
            self.set_status("path is not a directory");
            return;
        };

        if let Err(err) = Self::build_path_filter_regex(&filter) {
            self.set_status(format!("invalid path filter regex: {}", err));
            return;
        }

        let base_target = self.resolve_input_path(&base_raw);
        if !base_target.is_dir() {
            self.set_status("path is not a directory");
            return;
        }

        self.enter_dir(DualPanelSide::Left, base_target, Some(filter));
        self.mode = AppMode::Browsing;
        self.clear_input_edit();
    }

    pub(crate) fn input_cursor_line_col(&self) -> (usize, usize) {
        let mut line = 0usize;
        let mut col = 0usize;
        for ch in self.input_buffer.chars().take(self.input_cursor) {
            if ch == '\n' {
                line += 1;
                col = 0;
            } else {
                col += 1;
            }
        }
        (line, col)
    }

    pub(crate) fn create_entries_from_input(&mut self, default_is_dir: bool) {
        let target_dir = self.active_panel_dir();
        let mut specs: Vec<(String, bool)> = Vec::new();
        for raw_line in self.input_buffer.lines() {
            let line = raw_line.trim();
            if line.is_empty() {
                continue;
            }
            let (name, is_dir) = if let Some(rest) = line.strip_prefix('/') {
                (rest.trim().to_string(), true)
            } else {
                (line.to_string(), default_is_dir)
            };
            if !name.is_empty() {
                specs.push((name, is_dir));
            }
        }

        if specs.is_empty() {
            self.set_status("name cannot be empty");
            return;
        }

        let mut created: Vec<String> = Vec::new();
        let mut failed = 0usize;
        let mut first_error: Option<String> = None;

        for (name, is_dir) in specs {
            let target = target_dir.join(&name);
            if target.exists() {
                failed += 1;
                if first_error.is_none() {
                    first_error = Some("target already exists".to_string());
                }
                continue;
            }

            let result = if is_dir {
                fs::create_dir(&target)
            } else {
                fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)
                    .map(|_| ())
            };
            match result {
                Ok(()) => created.push(name),
                Err(e) => {
                    failed += 1;
                    if first_error.is_none() {
                        first_error = Some(format!("create failed: {}", e));
                    }
                }
            }
        }

        if created.is_empty() {
            self.set_status(first_error.unwrap_or_else(|| "create failed".to_string()));
            return;
        }

        let last_created = created.last().cloned();
        self.mode = AppMode::Browsing;
        self.clear_input_edit();
        if self.right_panel_active() {
            if !self.refresh_right_panel_or_status() {
                return;
            }
            if let Some(name) = last_created {
                self.select_right_entry_named(&name);
            }
        } else {
            self.refresh_entries_or_status();
            if let Some(name) = last_created {
                self.select_entry_named(&name);
            }
        }
        self.sync_inactive_panel_if_same_dir();

        if failed == 0 {
            self.set_status(format!("created {} item(s)", created.len()));
        } else {
            self.set_status(format!(
                "created {} item(s), {} failed",
                created.len(),
                failed
            ));
        }
    }

    pub(crate) fn paste_clipboard_at_input_cursor(&mut self) {
        let Some((raw, _backend)) = self.read_system_clipboard_text() else {
            self.set_status("no clipboard backend available (wl-copy/xclip/xsel/pbcopy)");
            return;
        };
        let normalized: String = raw
            .trim_end()
            .replace('\r', "")
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        if normalized.is_empty() {
            self.set_status("clipboard is empty");
            return;
        }
        self.input_insert_str(&normalized);
    }

    pub(crate) fn refresh_entries(&mut self) -> io::Result<()> {
        self.refresh_panel_now(DualPanelSide::Left)
    }

    pub(crate) fn request_notes_for_right_panel_once(&mut self) {
        // No right-panel directory yet (e.g. before dual-panel mode is entered).
        if self.right.dir.as_os_str().is_empty() {
            return;
        }
        if self
            .notes
            .right_loaded_for
            .as_ref()
            .map(|p| p == &self.right.dir)
            .unwrap_or(false)
        {
            return;
        }
        let dir = self.right.dir.clone();
        self.notes.right_by_name.clear();
        self.notes.right_rx = Some(util::background::spawn_worker(move |tx| {
            let notes = App::load_notes_map_for_dir(&dir);
            let _ = tx.send(NotesLoadMsg::Finished(0, dir, notes));
        }));
    }

    pub(crate) fn pump_right_notes_progress(&mut self) {
        let Some(rx) = self.notes.right_rx.take() else {
            return;
        };
        let mut keep_rx = true;
        loop {
            match rx.try_recv() {
                Ok(NotesLoadMsg::Finished(_, path, notes)) => {
                    if path == self.right.dir {
                        self.notes.right_by_name = notes.unwrap_or_else(|e| {
                            self.right_status_message = format!("failed to read notes: {e}");
                            HashMap::new()
                        });
                        self.notes.right_loaded_for = Some(path);
                        keep_rx = false;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    keep_rx = false;
                    break;
                }
            }
        }
        if keep_rx {
            self.notes.right_rx = Some(rx);
        }
    }

    pub(crate) fn delete_targets(&self) -> Vec<PathBuf> {
        self.active_panel_state().marked_or_cursor_paths()
    }

    pub(crate) fn begin_confirm_delete(&mut self) {
        if self.delete.rx.is_some() {
            self.set_status("still deleting other items");
            return;
        }
        // Stat the targets once here; the dialog is redrawn every frame and
        // must not touch the filesystem while rendering.
        self.confirm_delete.targets = self
            .delete_targets()
            .into_iter()
            .map(ui::dialogs::DialogTarget::new)
            .collect();
        self.confirm_delete.scroll_offset = 0;
        self.confirm_delete.max_offset = 0;
        let mut targets = self.confirm_delete.targets.iter();
        let has_trash = !targets.any(|t| self.is_without_trash(&t.path));
        self.confirm_delete.has_trash = has_trash;
        self.confirm_delete.focus = DeleteChoice::initial(has_trash);
        self.mode = AppMode::ConfirmDelete;
    }

    pub(crate) fn cancel_integration_install_prompt(&mut self) {
        self.mode = AppMode::Integrations;
        self.clear_integration_install_prompt();
        self.set_status("integration install cancelled");
    }

    pub(crate) fn handle_confirm_integration_install_key(
        &mut self,
        key: KeyEvent,
    ) -> io::Result<bool> {
        match key.code {
            KeyCode::Char('y') => {
                self.confirm_integration_install(None)?;
                Ok(true)
            }
            KeyCode::Char('n') | KeyCode::Esc => {
                self.cancel_integration_install_prompt();
                Ok(false)
            }
            KeyCode::Char(c) => {
                let mut installers = self.integration.installers.iter();
                let chosen = installers.find(|i| i.manager.key().starts_with(c));
                let Some(manager) = chosen.map(|i| i.manager) else {
                    return Ok(false);
                };
                self.confirm_integration_install(Some(manager))?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    pub(crate) fn handle_confirm_delete_key(&mut self, key: KeyEvent) {
        let state = &mut self.confirm_delete;
        match key.code {
            KeyCode::Left | KeyCode::Right | KeyCode::Tab | KeyCode::BackTab => {
                let right = matches!(key.code, KeyCode::Right | KeyCode::Tab);
                state.focus = state.focus.neighbor(state.has_trash, right);
            }
            KeyCode::Up => {
                self.confirm_delete.scroll_offset =
                    self.confirm_delete.scroll_offset.saturating_sub(1);
            }
            KeyCode::Down => {
                self.confirm_delete.scroll_offset =
                    (self.confirm_delete.scroll_offset + 1).min(self.confirm_delete.max_offset);
            }
            KeyCode::PageUp => {
                self.confirm_delete.scroll_offset =
                    self.confirm_delete.scroll_offset.saturating_sub(8);
            }
            KeyCode::PageDown => {
                self.confirm_delete.scroll_offset =
                    (self.confirm_delete.scroll_offset + 8).min(self.confirm_delete.max_offset);
            }
            KeyCode::Char('t') => self.finish_confirm_delete(DeleteChoice::Trash),
            KeyCode::Char('y') => self.finish_confirm_delete(DeleteChoice::Forever),
            KeyCode::Char('n') | KeyCode::Esc => self.finish_confirm_delete(DeleteChoice::Cancel),
            KeyCode::Enter => self.finish_confirm_delete(self.confirm_delete.focus),
            _ => {}
        }
    }

    pub(crate) fn finish_confirm_delete(&mut self, choice: DeleteChoice) {
        match choice {
            DeleteChoice::Trash => self.trash_selected_targets(),
            DeleteChoice::Forever => self.confirm_delete_selected_targets(),
            DeleteChoice::Cancel => self.mode = AppMode::Browsing,
        }
    }

    pub(crate) fn handle_organize_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Up => {
                self.organize.scroll_offset = self.organize.scroll_offset.saturating_sub(1);
            }
            KeyCode::Down => {
                self.organize.scroll_offset =
                    (self.organize.scroll_offset + 1).min(self.organize.max_offset);
            }
            KeyCode::PageUp => {
                self.organize.scroll_offset = self.organize.scroll_offset.saturating_sub(8);
            }
            KeyCode::PageDown => {
                self.organize.scroll_offset =
                    (self.organize.scroll_offset + 8).min(self.organize.max_offset);
            }
            KeyCode::Char('y') => {
                if self.organize.plan.is_some() {
                    self.apply_organize_plan();
                }
            }
            KeyCode::Char('n') | KeyCode::Esc => {
                self.cancel_organize();
            }
            _ => {}
        }
    }

    pub(crate) fn handle_confirm_extract_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('y') => {
                self.mode = AppMode::Browsing;
                self.extract_archives_confirmed();
            }
            KeyCode::Char('n') | KeyCode::Esc => {
                self.archive.extract_targets.clear();
                self.mode = AppMode::Browsing;
                self.set_status("extract cancelled");
            }
            _ => {}
        }
    }

    pub(crate) fn panel_tab_bar_line(
        active: u8,
        theme_id: ui::theme::ThemeId,
        nerd_font: bool,
        avail_width: u16,
    ) -> Line<'static> {
        ui::panels::panel_tab_bar_line(active, theme_id, nerd_font, avail_width)
    }

    /// The two halves of `content` in the split views, whose border the user can
    /// move; `None` in the normal view. The places come before them.
    pub(crate) fn split(&self, content: Rect) -> Option<(Rect, Rect)> {
        let left = match self.view_mode {
            ViewMode::Normal => return None,
            ViewMode::Preview => self.split_percent.preview,
            ViewMode::DualPanel => self.split_percent.dual,
            ViewMode::Places => self.split_percent.places,
        };
        let [left, right] = Layout::horizontal([
            Constraint::Percentage(left),
            Constraint::Percentage(100 - left),
        ])
        .areas(self.beside_places(content));
        Some((left, right))
    }

    /// Move the border between the panels a step to the right or left.
    pub(crate) fn move_split(&mut self, right: bool) {
        const STEP: u16 = 5;
        let percent = match self.view_mode {
            ViewMode::Normal => {
                self.set_status("only the split views have a border to move");
                return;
            }
            ViewMode::Preview => &mut self.split_percent.preview,
            ViewMode::DualPanel => &mut self.split_percent.dual,
            ViewMode::Places => &mut self.split_percent.places,
        };
        let moved = if right {
            *percent + STEP
        } else {
            percent.saturating_sub(STEP)
        };
        *percent = SplitPercent::clamp(moved);
        let split = self.split_percent;
        if self.is_preview_mode() {
            // Some previews are made for the width of the pane.
            self.pause_pane_video_for_input();
            self.preview.cache.clear();
            self.preview.target_path = None;
            self.request_preview_for_selected();
        }
        self.persist_setting(|cfg| cfg.split_percent = split);
    }

    pub(crate) fn dual_panel_frame_areas(&self, area: Rect) -> Option<(Rect, Rect)> {
        if !self.is_dual_panel_mode() || self.mode != AppMode::Browsing {
            return None;
        }

        let footer_height = 1;
        let header_reserved_rows = 1;
        let chunks = Layout::default()
            .constraints([Constraint::Min(3), Constraint::Length(footer_height)])
            .split(area);

        let content_area = Rect::new(
            chunks[0].x,
            chunks[0].y + header_reserved_rows,
            chunks[0].width,
            chunks[0].height.saturating_sub(header_reserved_rows),
        );

        self.split(content_area)
    }

    pub(crate) fn update_list_double_click_state(
        last_click: &mut Option<(PathBuf, usize, Instant)>,
        current_dir: &PathBuf,
        target_idx: usize,
    ) -> bool {
        let now = Instant::now();
        let is_double_click = last_click
            .as_ref()
            .map(|(last_dir, last_idx, last_ts)| {
                *last_idx == target_idx
                    && *last_dir == *current_dir
                    && now.duration_since(*last_ts)
                        <= Duration::from_millis(MAIN_LIST_DOUBLE_CLICK_WINDOW_MS)
            })
            .unwrap_or(false);

        *last_click = if is_double_click {
            None
        } else {
            Some((current_dir.clone(), target_idx, now))
        };

        is_double_click
    }

    pub(crate) fn scrollbar_grab_offset_for_row(
        sb_area: Rect,
        total_rows: usize,
        offset: usize,
        row: u16,
    ) -> Option<u16> {
        let track_h = sb_area.height as usize;
        let visible_rows = sb_area.height.max(1) as usize;
        let max_scroll = total_rows.saturating_sub(visible_rows);
        if track_h == 0 || max_scroll == 0 {
            return None;
        }

        let (thumb_y, thumb_h) =
            ui::scrollbar::scrollbar_thumb(total_rows, visible_rows, offset, track_h);

        let row_rel = row.saturating_sub(sb_area.y) as usize;
        let in_thumb = row_rel >= thumb_y && row_rel < thumb_y + thumb_h;
        Some(if in_thumb {
            (row_rel.saturating_sub(thumb_y)) as u16
        } else {
            (thumb_h / 2) as u16
        })
    }

    /// Cached bookmark slots; cheap to call from render and input paths.
    pub(crate) fn bookmarks(&self) -> &[(usize, Option<PathBuf>)] {
        &self.bookmarks.cache
    }

    /// Re-read the bookmark slots from config/env. Called when the Bookmarks
    /// overlay opens and after any bookmark write. Also lists them in the
    /// sidebar of the places view, if they belong there.
    pub(crate) fn refresh_bookmarks_cache(&mut self) {
        self.bookmarks.cache = Self::load_bookmarks();
        self.list_places();
    }

    pub(crate) fn load_bookmarks() -> Vec<(usize, Option<PathBuf>)> {
        let cfg = crate::util::config::SbPersistConfig::load();
        (0..=9)
            .map(|i| {
                // Tombstone: config explicitly marks this slot deleted — overrides env var
                if cfg
                    .bookmarks
                    .get(&(i as u8))
                    .map(|v| v == "<deleted>")
                    .unwrap_or(false)
                {
                    return (i, None);
                }
                let path = env::var(format!("SB_BOOKMARK_{}", i))
                    .ok()
                    .or_else(|| cfg.bookmarks.get(&(i as u8)).cloned())
                    .map(PathBuf::from)
                    .filter(|p| crate::util::mounts::is_dir_or_slow(p));
                (i, path)
            })
            .collect()
    }

    pub(crate) fn delete_bookmark(&mut self, idx: usize) {
        let from_env = env::var(format!("SB_BOOKMARK_{}", idx)).is_ok();
        let result = crate::util::config::SbPersistConfig::update(|cfg| {
            if from_env {
                cfg.bookmarks.insert(idx as u8, "<deleted>".to_string());
            } else {
                cfg.bookmarks.remove(&(idx as u8));
            }
        });
        if let Err(e) = result {
            self.set_status(format!("failed to save bookmarks: {}", e));
        }
        self.refresh_bookmarks_cache();
    }

    pub(crate) fn handle_confirm_delete_bookmark_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('y') => {
                self.delete_bookmark(self.bookmarks.delete_idx);
                self.mode = AppMode::Bookmarks;
            }
            KeyCode::Char('n') | KeyCode::Esc => {
                self.mode = AppMode::Bookmarks;
            }
            _ => {}
        }
    }
}

impl PanelState {
    pub(crate) fn cursor_and_marks(&self) -> (Option<PathBuf>, HashSet<PathBuf>) {
        let path_at = |idx: &usize| self.entries.get(*idx).map(|e| e.path());
        (
            path_at(&self.selected_index),
            self.marked_indices.iter().filter_map(path_at).collect(),
        )
    }

    /// Scroll the list so that `offset` is its first row, moving the cursor
    /// only as far as needed to stay among the `visible` rows.
    pub(crate) fn scroll_list_to(&mut self, offset: usize, visible: usize) {
        *self.table_state.offset_mut() = offset;
        let last = offset + visible.saturating_sub(1);
        self.move_cursor_to(self.selected_index.clamp(offset, last));
    }

    /// Put the cursor on row `index`, or the last one if there are fewer.
    pub(crate) fn move_cursor_to(&mut self, index: usize) {
        if let Some(last) = self.entries.len().checked_sub(1) {
            self.selected_index = index.min(last);
            self.table_state.select(Some(self.selected_index));
        }
    }

    /// Mark the rows from the cursor to `index` and move the cursor there.
    /// Doing so again only changes where that range ends.
    pub(crate) fn mark_range_to(&mut self, index: usize) {
        let rows = |a: usize, b: usize| a.min(b)..=a.max(b);
        let mut start = self.selected_index;
        if let Some((dir, first, last)) = self.marked_range.take()
            && dir == self.dir
            && last == self.selected_index
            && rows(first, last).all(|row| self.marked_indices.contains(&row))
        {
            self.marked_indices
                .retain(|row| !rows(first, last).contains(row));
            start = first;
        }
        self.marked_indices.extend(rows(start, index));
        self.marked_range = Some((self.dir.clone(), start, index));
        self.list_last_click = None;
        self.move_cursor_to(index);
    }

    /// Mark or unmark row `index` and move the cursor there. An item selected
    /// by a plain click just before is marked as well, being part of what the
    /// user selects.
    pub(crate) fn toggle_mark_by_click(&mut self, index: usize) {
        if let Some((dir, clicked, _)) = self.list_last_click.take()
            && self.marked_indices.is_empty()
            && dir == self.dir
            && clicked == self.selected_index
            && clicked != index
        {
            self.marked_indices.insert(clicked);
        }
        if !self.marked_indices.remove(&index) {
            self.marked_indices.insert(index);
        }
        self.marked_range = None;
        self.move_cursor_to(index);
    }

    pub(crate) fn cursor_path(&self) -> Option<PathBuf> {
        self.entries.get(self.selected_index).map(|e| e.path())
    }

    /// The marked entries in list order.
    pub(crate) fn marked_entries(&self) -> impl Iterator<Item = &fs::DirEntry> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(i, _)| self.marked_indices.contains(i))
            .map(|(_, e)| e)
    }

    /// What actions apply to: the marked entries, or else the one under the
    /// cursor.
    pub(crate) fn marked_or_cursor_paths(&self) -> Vec<PathBuf> {
        if self.marked_indices.is_empty() {
            self.cursor_path().into_iter().collect()
        } else {
            self.marked_entries().map(|e| e.path()).collect()
        }
    }

    pub(crate) fn restore_cursor_and_marks(
        &mut self,
        (cursor, marks): (Option<PathBuf>, HashSet<PathBuf>),
    ) {
        for (idx, entry) in self.entries.iter().enumerate() {
            let path = entry.path();
            if marks.contains(&path) {
                self.marked_indices.insert(idx);
            }
            if cursor.as_ref() == Some(&path) {
                self.selected_index = idx;
                self.table_state.select(Some(idx));
            }
        }
    }
}
