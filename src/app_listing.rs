//! Reading folders into a panel.
//!
//! A [`Listing`] holds everything a panel shows and is built without `App`.
//! For folders on a network (see `util::mounts`) that happens on a worker
//! thread, so a slow server never blocks the UI: until it is done the panel
//! keeps its rows and stays usable.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant, UNIX_EPOCH};
use std::{fs, io};

use crate::app_model::{FileStamp, PathInputFilter};
use crate::util::background::spawn_worker;
use crate::util::classify::{display_name, entry_name, is_hidden_entry};
use crate::{
    App, AppMode, DualPanelSide, EntryRenderCache, EntryRenderConfig, PanelState, SortMode, ui,
};

/// How long to wait for a network folder before carrying on without it. Most
/// come from a cache and appear at once, without passing through old rows.
const LISTING_GRACE: Duration = Duration::from_millis(50);
/// When to tell the user that a folder is still being opened.
const LISTING_ANNOUNCE: Duration = Duration::from_millis(300);

/// Everything that determines the rows of a panel.
struct ListingRequest {
    dir: PathBuf,
    show_hidden: bool,
    sort_mode: SortMode,
    folder_sizes: Option<HashMap<PathBuf, u64>>,
    expansion_levels: HashMap<PathBuf, usize>,
    filter: Option<PathInputFilter>,
    config: EntryRenderConfig,
}

struct Listing {
    entries: Vec<fs::DirEntry>,
    prefixes: Vec<String>,
    render_cache: Vec<EntryRenderCache>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ListingPurpose {
    /// Go to the folder once it could be read.
    Enter,
    /// Update the folder shown, with the cursor staying on its item.
    Refresh { keep_marks: bool },
}

/// Row to put the cursor on when a listing arrives.
enum ListingPick {
    Name(String),
    Path(PathBuf),
    First,
}

/// A listing being read in the background.
pub(crate) struct PendingListing {
    purpose: ListingPurpose,
    request: Arc<ListingRequest>,
    /// Folder shown when this began; if that changed, the result is obsolete.
    from_dir: PathBuf,
    from_index: usize,
    pick: Option<ListingPick>,
    started: Instant,
    announced: bool,
    rx: Receiver<io::Result<Listing>>,
}

impl ListingRequest {
    fn load(&self) -> io::Result<Listing> {
        let rows: Vec<(fs::DirEntry, String)> = if self.expansion_levels.is_empty() {
            let mut entries: Vec<_> = fs::read_dir(&self.dir)?
                .filter_map(|res| res.ok())
                .filter(|e| self.show_hidden || !is_hidden_entry(e))
                .collect();
            App::sort_entries_by_mode(&mut entries, self.sort_mode, self.folder_sizes.as_ref());
            entries.into_iter().map(|e| (e, String::new())).collect()
        } else {
            ui::tree::collect_tree_rows_with_expansions(
                &self.dir,
                self.show_hidden,
                self.sort_mode,
                self.folder_sizes.as_ref(),
                &self.expansion_levels,
            )?
            .into_iter()
            .map(|row| (row.entry, row.prefix))
            .collect()
        };
        let (entries, prefixes): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
        let uid_cache = App::build_uid_cache(&entries);
        let gid_cache = App::build_gid_cache(&entries);
        let render_cache = entries
            .iter()
            .map(|e| App::build_entry_render_cache(e, self.config, &uid_cache, &gid_cache))
            .collect();
        Ok(Listing {
            entries,
            prefixes,
            render_cache,
        })
    }
}

impl Listing {
    /// Keep only the rows matching `filter`.
    fn filtered(mut self, filter: Option<&PathInputFilter>) -> io::Result<Self> {
        let Some(filter) = filter else {
            return Ok(self);
        };
        let regex = App::build_path_filter_regex(filter)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        let keep: Vec<bool> = self
            .entries
            .iter()
            .map(|e| App::entry_name_matches_path_filter(&entry_name(e), &regex))
            .collect();
        fn retain<T>(rows: &mut Vec<T>, keep: &[bool]) {
            let mut keep = keep.iter();
            rows.retain(|_| *keep.next().unwrap_or(&true));
        }
        retain(&mut self.entries, &keep);
        retain(&mut self.prefixes, &keep);
        retain(&mut self.render_cache, &keep);
        Ok(self)
    }
}

impl PanelState {
    /// Whether the row under the cursor is a folder or a link to one, as of
    /// when it was listed. Unlike `is_dir()` this never waits for a server.
    pub(crate) fn cursor_on_dir(&self) -> bool {
        self.entry_render_cache
            .get(self.selected_index)
            .is_some_and(|row| row.leads_to_dir)
    }

    /// Size and date of the row under the cursor, as of when it was listed.
    pub(crate) fn cursor_stamp(&self) -> Option<FileStamp> {
        let row = self.entry_render_cache.get(self.selected_index)?;
        Some(FileStamp {
            modified: row
                .modified_unix
                .map(|secs| UNIX_EPOCH + Duration::from_secs(secs)),
            len: row.size_bytes.unwrap_or(0),
        })
    }

    fn select_row(&mut self, index: usize) {
        self.selected_index = index;
        self.table_state.select(Some(index));
    }

    fn clamp_cursor(&mut self) {
        if self.entries.is_empty() {
            self.selected_index = 0;
            self.table_state.select(None);
        } else {
            self.select_row(self.selected_index.min(self.entries.len() - 1));
        }
    }

    fn pick_row(&mut self, pick: &ListingPick) {
        let index = match pick {
            ListingPick::Name(name) => self
                .entries
                .iter()
                .position(|e| e.file_name().to_string_lossy() == *name),
            ListingPick::Path(path) => self.entries.iter().position(|e| e.path() == *path),
            ListingPick::First => (!self.entries.is_empty()).then_some(0),
        };
        if let Some(index) = index {
            self.select_row(index);
        }
    }

    /// Put the cursor on `pick`, now or when the listing under way arrives.
    fn pick_row_when_listed(&mut self, pick: ListingPick) {
        let entering = self
            .pending_listing
            .as_ref()
            .is_some_and(|p| p.purpose == ListingPurpose::Enter);
        // The rows of the folder being left have nothing to do with it.
        if !entering {
            self.pick_row(&pick);
        }
        if let Some(pending) = &mut self.pending_listing {
            pending.pick = Some(pick);
        }
    }
}

impl App {
    pub(crate) fn active_side(&self) -> DualPanelSide {
        if self.is_dual_panel_mode() {
            self.active_panel
        } else {
            DualPanelSide::Left
        }
    }

    pub(crate) fn panel(&self, side: DualPanelSide) -> &PanelState {
        match side {
            DualPanelSide::Left => &self.left,
            DualPanelSide::Right => &self.right,
        }
    }

    pub(crate) fn panel_mut(&mut self, side: DualPanelSide) -> &mut PanelState {
        match side {
            DualPanelSide::Left => &mut self.left,
            DualPanelSide::Right => &mut self.right,
        }
    }

    /// Whether reading `dir` may have to wait for a server. Archives sb
    /// mounted are FUSE file systems too, but local.
    pub(crate) fn is_slow_dir(&self, dir: &Path) -> bool {
        self.remote
            .ssh_mounts
            .iter()
            .any(|m| dir.starts_with(&m.mount_path))
            || (crate::util::mounts::may_wait_for_server(dir)
                && !self
                    .archive_mounts
                    .iter()
                    .any(|m| dir.starts_with(&m.mount_path)))
    }

    pub(crate) fn left_is_slow(&self) -> bool {
        self.left.on_network
    }

    fn listing_request(
        &self,
        side: DualPanelSide,
        dir: PathBuf,
        filter: Option<PathInputFilter>,
    ) -> ListingRequest {
        let panel = self.panel(side);
        let by_size = matches!(panel.sort_mode, SortMode::SizeAsc | SortMode::SizeDesc);
        ListingRequest {
            dir,
            show_hidden: panel.show_hidden,
            sort_mode: panel.sort_mode,
            folder_sizes: (by_size && self.size.folder_size_enabled)
                .then(|| self.size.folder_size_cache.clone()),
            expansion_levels: self.tree.expansion_levels.clone(),
            filter,
            config: EntryRenderConfig {
                nerd_font_active: self.nerd_font_active,
                show_icons: self.show_icons,
                theme_id: self.active_theme,
                filename_color_mode: self.filename_color_mode,
            },
        }
    }

    /// Re-read the panel's folder right here, even from a slow server.
    pub(crate) fn refresh_panel_now(&mut self, side: DualPanelSide) -> io::Result<()> {
        let panel = self.panel(side);
        let request = self.listing_request(side, panel.dir.clone(), panel.folder_filter.clone());
        let listing = request.load()?.filtered(request.filter.as_ref())?;
        self.show_listing(side, listing);
        Ok(())
    }

    /// Refresh a panel whose folder is on a network, in the background if it
    /// takes a while. Returns false, doing nothing, for a local folder.
    pub(crate) fn refresh_slow_panel(&mut self, side: DualPanelSide, keep_marks: bool) -> bool {
        let panel = self.panel(side);
        if !self.is_slow_dir(&panel.dir) {
            return false;
        }
        let mut keep_marks = keep_marks;
        let mut pick = None;
        match &panel.pending_listing {
            // About to leave this folder anyway.
            Some(p) if p.purpose == ListingPurpose::Enter && p.from_dir == panel.dir => {
                return true;
            }
            Some(p) if p.from_dir == panel.dir => {
                keep_marks &= p.purpose == ListingPurpose::Refresh { keep_marks: true };
                pick = self
                    .panel_mut(side)
                    .pending_listing
                    .take()
                    .and_then(|p| p.pick);
            }
            _ => {}
        }
        let panel = self.panel(side);
        let request = self.listing_request(side, panel.dir.clone(), panel.folder_filter.clone());
        self.start_listing(side, ListingPurpose::Refresh { keep_marks }, request, pick);

        // Still waiting: don't show another folder's rows under this name.
        let panel = self.panel_mut(side);
        let foreign_rows = panel
            .entries
            .first()
            .is_some_and(|e| e.path().parent() != Some(panel.dir.as_path()));
        if panel.pending_listing.is_some() && foreign_rows {
            panel.entries.clear();
            panel.entry_render_cache.clear();
            panel.tree_row_prefixes.clear();
            panel.marked_indices.clear();
            panel.clamp_cursor();
            self.recompute_list_aggregates();
        }
        true
    }

    /// Apply a changed folder filter to the active panel. Typing it must not
    /// read a slow folder again for every letter.
    pub(crate) fn refresh_active_filter(&mut self) -> bool {
        let panel = self.active_panel_state();
        let being_read = panel.pending_listing.as_ref().is_some_and(|p| {
            p.from_dir == panel.dir && matches!(p.purpose, ListingPurpose::Refresh { .. })
        });
        being_read || self.refresh_active_panel_entries_or_status()
    }

    /// Show `target` in a panel, with `filter` applied. If it can't be read,
    /// the panel stays where it is.
    pub(crate) fn enter_dir(
        &mut self,
        side: DualPanelSide,
        target: PathBuf,
        filter: Option<PathInputFilter>,
    ) {
        let panel = self.panel(side);
        if let Some(p) = &panel.pending_listing
            && p.purpose == ListingPurpose::Enter
            && p.request.dir == target
            && p.from_dir == panel.dir
        {
            return;
        }
        let filter = match filter {
            None if target == panel.dir => panel.folder_filter.clone(),
            filter => filter,
        };
        self.clear_status();
        self.panel_mut(side).pending_listing = None;
        let request = self.listing_request(side, target, filter);
        if self.is_slow_dir(&request.dir) {
            self.start_listing(side, ListingPurpose::Enter, request, None);
        } else {
            let from_index = self.panel(side).selected_index;
            let listing = request
                .load()
                .and_then(|l| l.filtered(request.filter.as_ref()));
            match listing {
                Ok(listing) => self.show_entered(side, &request, from_index, listing),
                Err(e) => self.set_status(format!("refresh failed: {e}")),
            }
        }
    }

    fn start_listing(
        &mut self,
        side: DualPanelSide,
        purpose: ListingPurpose,
        request: ListingRequest,
        pick: Option<ListingPick>,
    ) {
        let panel = self.panel(side);
        let (from_dir, from_index) = (panel.dir.clone(), panel.selected_index);
        let request = Arc::new(request);
        let worker_request = Arc::clone(&request);
        let rx = spawn_worker(move |tx| {
            let _ = tx.send(worker_request.load());
        });
        let early = rx.recv_timeout(LISTING_GRACE);
        let pending = PendingListing {
            purpose,
            request,
            from_dir,
            from_index,
            pick,
            started: Instant::now(),
            announced: false,
            rx,
        };
        match early {
            Ok(result) => self.finish_listing(side, pending, result),
            Err(RecvTimeoutError::Timeout) => self.panel_mut(side).pending_listing = Some(pending),
            Err(RecvTimeoutError::Disconnected) => {
                self.finish_listing(side, pending, Err(worker_died()));
            }
        }
    }

    /// Show the listings that have arrived.
    pub(crate) fn pump_listings(&mut self) {
        for side in [DualPanelSide::Left, DualPanelSide::Right] {
            let browsing = self.mode == AppMode::Browsing;
            let Some(mut pending) = self.panel_mut(side).pending_listing.take() else {
                continue;
            };
            if pending.from_dir != self.panel(side).dir {
                continue;
            }
            let entering = pending.purpose == ListingPurpose::Enter;
            // An open dialog refers to the current folder: don't swap it.
            if entering && !browsing {
                self.panel_mut(side).pending_listing = Some(pending);
                continue;
            }
            let result = match pending.rx.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Disconnected) => Err(worker_died()),
                Err(TryRecvError::Empty) => {
                    if entering
                        && !pending.announced
                        && pending.started.elapsed() > LISTING_ANNOUNCE
                    {
                        pending.announced = true;
                        let name = display_name(&pending.request.dir);
                        self.set_status(format!("opening {name}..."));
                    }
                    self.panel_mut(side).pending_listing = Some(pending);
                    continue;
                }
            };
            self.finish_listing(side, pending, result);
        }
    }

    fn finish_listing(
        &mut self,
        side: DualPanelSide,
        pending: PendingListing,
        result: io::Result<Listing>,
    ) {
        // A refresh takes the filter of now: it may have been typed meanwhile.
        let filter = match pending.purpose {
            ListingPurpose::Enter => pending.request.filter.clone(),
            ListingPurpose::Refresh { .. } => self.panel(side).folder_filter.clone(),
        };
        let listing = match result.and_then(|l| l.filtered(filter.as_ref())) {
            Ok(listing) => listing,
            Err(e) => {
                self.set_status(format!("refresh failed: {e}"));
                return;
            }
        };
        let PendingListing {
            purpose, request, ..
        } = pending;
        let panel = self.panel(side);
        if request.show_hidden != panel.show_hidden || request.sort_mode != panel.sort_mode {
            // Changed while it was being read.
            let request = self.listing_request(side, request.dir.clone(), request.filter.clone());
            self.start_listing(side, purpose, request, pending.pick);
            return;
        }
        match purpose {
            ListingPurpose::Enter => {
                if pending.announced {
                    self.clear_status();
                }
                self.show_entered(side, &request, pending.from_index, listing);
            }
            ListingPurpose::Refresh { keep_marks } => {
                let mut kept = self.panel(side).cursor_and_marks();
                if !keep_marks {
                    kept.1.clear();
                }
                self.show_listing(side, listing);
                self.panel_mut(side).restore_cursor_and_marks(kept);
            }
        }
        if let Some(pick) = &pending.pick {
            self.panel_mut(side).pick_row(pick);
        }
    }

    fn show_entered(
        &mut self,
        side: DualPanelSide,
        request: &ListingRequest,
        from_index: usize,
        listing: Listing,
    ) {
        let changed = self.panel(side).dir != request.dir;
        if side == DualPanelSide::Left {
            self.directory_selection
                .insert(self.left.dir.clone(), from_index);
        }
        let panel = self.panel_mut(side);
        panel.dir = request.dir.clone();
        panel.folder_filter = request.filter.clone();
        if changed {
            self.folder_filter_visible = false;
        }
        self.show_listing(side, listing);
        if side == DualPanelSide::Left {
            self.restore_selection_for_current_dir();
            self.request_git_info_for_current_dir_once();
        }
    }

    /// Replace the rows of a panel and restart what depends on them.
    fn show_listing(&mut self, side: DualPanelSide, listing: Listing) {
        let on_network = self.is_slow_dir(&self.panel(side).dir);
        let panel = self.panel_mut(side);
        panel.on_network = on_network;
        panel.entries = listing.entries;
        panel.tree_row_prefixes = listing.prefixes;
        panel.entry_render_cache = listing.render_cache;
        panel.marked_indices.clear();
        panel.clamp_cursor();
        self.apply_cached_folder_size_columns();
        self.clear_selected_total_size_state_for(side);
        match side {
            DualPanelSide::Left => {
                self.refresh_meta_identity_widths();
                self.refresh_current_dir_free_space();
                self.size.folder_size.next_scan_id();
                self.size.folder_size.clear_rx();
                self.size.recursive_mtime.clear_rx();
                self.clear_current_dir_total_size_state();
                if self.size.folder_size_enabled {
                    self.start_folder_size_scan();
                    self.start_current_dir_total_size_scan();
                }
                self.start_recursive_mtime_scan();
                self.request_notes_for_current_dir_once();
            }
            DualPanelSide::Right => {
                if self.size.folder_size_enabled {
                    self.start_folder_size_scan();
                    self.refresh_current_dir_free_space();
                    self.start_current_dir_total_size_scan();
                    self.start_recursive_mtime_scan();
                } else if self.disable_clock {
                    // Disk pill follows the active panel even without folder sizes.
                    self.refresh_current_dir_free_space();
                }
            }
        }
        self.request_notes_for_right_panel_once();
    }

    pub(crate) fn select_entry_named(&mut self, name: &str) {
        self.left
            .pick_row_when_listed(ListingPick::Name(name.to_string()));
    }

    pub(crate) fn select_right_entry_named(&mut self, name: &str) {
        self.right
            .pick_row_when_listed(ListingPick::Name(name.to_string()));
    }

    pub(crate) fn select_active_entry_named(&mut self, name: &str) {
        self.active_panel_state_mut()
            .pick_row_when_listed(ListingPick::Name(name.to_string()));
    }

    /// Put the active panel's cursor on `path`. Unlike a name, this is exact
    /// for items inside expanded folders.
    pub(crate) fn select_active_entry_path(&mut self, path: &Path) {
        self.active_panel_state_mut()
            .pick_row_when_listed(ListingPick::Path(path.to_path_buf()));
    }

    pub(crate) fn select_left_entry_path(&mut self, path: &Path) {
        self.left
            .pick_row_when_listed(ListingPick::Path(path.to_path_buf()));
    }

    pub(crate) fn select_active_first_entry(&mut self) {
        self.active_panel_state_mut()
            .pick_row_when_listed(ListingPick::First);
    }
}

fn worker_died() -> io::Error {
    io::Error::other("worker stopped unexpectedly")
}
