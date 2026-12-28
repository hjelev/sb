use crate::util::background::{drain_channel, pump_once, spawn_worker};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    str::FromStr,
    sync::atomic::{AtomicBool, Ordering},
    time::UNIX_EPOCH,
};

use rayon::prelude::*;

use crate::{App, CurrentDirTotalSizeMsg, FolderSizeMsg, RecursiveMtimeMsg, SelectedTotalSizeMsg};

impl App {
    fn active_size_context_dir(&self) -> PathBuf {
        if self.right_panel_active() && !self.right.dir.as_os_str().is_empty() {
            self.right.dir.clone()
        } else {
            self.left.dir.clone()
        }
    }

    /// Replace each folder's date with the newest modification time found
    /// anywhere beneath it. This walks the whole tree under every subfolder,
    /// so it only runs while folder size calculation is on (same cost class).
    pub(crate) fn start_recursive_mtime_scan(&mut self) {
        if !self.size.folder_size_enabled {
            self.size.recursive_mtime.next_scan_id();
            self.size.recursive_mtime.abort_cancel();
            self.size.recursive_mtime.clear_rx();
            return;
        }
        let scan_id = self.size.recursive_mtime.next_scan_id();
        let cancel = self.size.recursive_mtime.renew_cancel();

        let mut unique_dirs: HashSet<PathBuf> =
            self.left.entries.iter().map(|e| e.path()).collect();
        if self.is_dual_panel_mode() {
            for path in self.right.entries.iter().map(|e| e.path()) {
                unique_dirs.insert(path);
            }
        }
        let dir_paths: Vec<PathBuf> = unique_dirs.into_iter().collect();

        if dir_paths.is_empty() {
            self.size.recursive_mtime.clear_rx();
            return;
        }

        self.size.recursive_mtime.rx = Some(spawn_worker(move |tx| {
            // `is_dir` stats (and follows symlinks); done here, not on the UI thread.
            let updated: Vec<(PathBuf, u64)> = dir_paths
                .par_iter()
                .filter(|p| p.is_dir())
                .map(|dir| {
                    (
                        dir.clone(),
                        App::compute_latest_modified_unix_recursive(dir, Some(&cancel))
                            .unwrap_or(0),
                    )
                })
                .collect();

            if cancel.load(Ordering::Relaxed) {
                return;
            }
            for (dir, latest_unix) in updated {
                let _ = tx.send(RecursiveMtimeMsg::EntryMtime(scan_id, dir, latest_unix));
            }
            let _ = tx.send(RecursiveMtimeMsg::Finished(scan_id));
        }));
    }

    pub(crate) fn pump_recursive_mtime_progress(&mut self) {
        let msgs = drain_channel(&mut self.size.recursive_mtime.rx);
        if msgs.is_empty() {
            return;
        }
        let left_index = entry_index_by_path(&self.left.entries);
        let right_index = entry_index_by_path(&self.right.entries);
        for msg in msgs {
            match msg {
                RecursiveMtimeMsg::EntryMtime(scan_id, dir_path, unix_secs) => {
                    if !self.size.recursive_mtime.is_current(scan_id) {
                        continue;
                    }
                    for (panel, index) in [
                        (&mut self.left, &left_index),
                        (&mut self.right, &right_index),
                    ] {
                        let Some(&idx) = index.get(&dir_path) else {
                            continue;
                        };
                        let row = &mut panel.entry_render_cache[idx];
                        row.modified_unix = Some(unix_secs);
                        row.date_col = format!(
                            "{:>width$}",
                            crate::util::format::format_mtime(
                                UNIX_EPOCH + std::time::Duration::from_secs(unix_secs)
                            ),
                            width = 16
                        );
                    }
                }
                RecursiveMtimeMsg::Finished(scan_id) => {
                    if self.size.recursive_mtime.is_current(scan_id) {
                        self.size.recursive_mtime.clear_rx();
                    }
                }
            }
        }
        // Dates are colored by their rank in the list.
        self.recompute_list_aggregates();
    }

    pub(crate) fn compute_latest_modified_unix_recursive(
        path: &Path,
        cancel: Option<&AtomicBool>,
    ) -> io::Result<u64> {
        let modified = |meta: &fs::Metadata| {
            meta.modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs())
        };
        let Ok(meta) = fs::symlink_metadata(path) else {
            return Ok(0);
        };
        let latest = modified(&meta);
        if !meta.is_dir() {
            return Ok(latest);
        }
        Ok(latest.max(fold_tree(path, cancel, &modified, u64::max)))
    }

    pub(crate) fn clear_selected_total_size_state_for(&mut self, side: crate::DualPanelSide) {
        let panel = self.panel_mut(side);
        panel.selected_total_size.next_scan_id();
        panel.selected_total_size.abort_cancel();
        panel.selected_total_size.clear_rx();
        panel.selected_total_size_pending = false;
        panel.selected_total_size_bytes = None;
        panel.selected_total_size_items = 0;
    }

    pub(crate) fn clear_selected_total_size_state(&mut self) {
        let side = self.active_side();
        self.clear_selected_total_size_state_for(side);
    }

    pub(crate) fn start_selected_total_size_scan(&mut self) {
        let side = self.active_side();

        let panel = self.panel(side);
        let targets: Vec<PathBuf> = if self.size.folder_size_enabled {
            panel.marked_entries().map(|e| e.path()).collect()
        } else {
            Vec::new()
        };
        if targets.len() < 2 {
            self.clear_selected_total_size_state_for(side);
            return;
        }

        let panel = self.panel_mut(side);
        panel.selected_total_size_items = targets.len();
        panel.selected_total_size_pending = true;
        panel.selected_total_size_bytes = None;
        let scan_id = panel.selected_total_size.next_scan_id();
        let cancel = panel.selected_total_size.renew_cancel();

        let rx = spawn_worker(move |tx| {
            let total = targets
                .par_iter()
                .map(|p| App::compute_total_display_bytes(p, Some(&cancel)).unwrap_or(0))
                .reduce(|| 0u64, |acc, v| acc.saturating_add(v));
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let _ = tx.send(SelectedTotalSizeMsg::Finished(scan_id, total));
        });
        self.panel_mut(side).selected_total_size.rx = Some(rx);
    }

    pub(crate) fn pump_selected_total_size_progress(&mut self) {
        let enabled = self.size.folder_size_enabled;
        for panel in [&mut self.left, &mut self.right] {
            for msg in drain_channel(&mut panel.selected_total_size.rx) {
                let SelectedTotalSizeMsg::Finished(scan_id, bytes) = msg;
                if panel.selected_total_size.is_current(scan_id) {
                    panel.selected_total_size_bytes = Some(bytes);
                    panel.selected_total_size_pending = false;
                    panel.selected_total_size.clear_rx();
                }
            }
            if !enabled {
                panel.selected_total_size.clear_rx();
            }
        }
    }

    pub(crate) fn selected_total_size_status(&self) -> Option<String> {
        let side = self.active_side();
        self.selected_total_size_status_for(side)
    }

    pub(crate) fn selected_total_size_status_for(
        &self,
        side: crate::DualPanelSide,
    ) -> Option<String> {
        let panel = self.panel(side);
        let (selected_count, pending, bytes, items) = (
            panel.marked_indices.len(),
            panel.selected_total_size_pending,
            panel.selected_total_size_bytes,
            panel.selected_total_size_items,
        );

        if selected_count == 0 {
            return None;
        }

        let noun = if selected_count == 1 { "item" } else { "items" };
        if !self.size.folder_size_enabled || selected_count < 2 {
            return Some(format!("selected: {} {}", selected_count, noun));
        }

        if pending {
            return Some(format!(
                "selected: {} {} | total size: scanning...",
                items.max(selected_count),
                noun
            ));
        }

        Some(match bytes {
            Some(bytes) => format!(
                "selected: {} {} | total size: {}",
                items.max(selected_count),
                noun,
                Self::format_size(bytes)
            ),
            None => format!("selected: {} {}", selected_count, noun),
        })
    }

    pub(crate) fn start_folder_size_scan(&mut self) {
        if !self.size.folder_size_enabled {
            return;
        }

        let scan_id = self.size.folder_size.next_scan_id();
        let cancel = self.size.folder_size.renew_cancel();

        let mut unique_dirs: HashSet<PathBuf> =
            self.left.entries.iter().map(|e| e.path()).collect();
        if self.is_dual_panel_mode() {
            for path in self.right.entries.iter().map(|e| e.path()) {
                unique_dirs.insert(path);
            }
        }
        let dir_paths: Vec<PathBuf> = unique_dirs.into_iter().collect();

        if dir_paths.is_empty() {
            self.size.folder_size.clear_rx();
            return;
        }

        self.size.folder_size.rx = Some(spawn_worker(move |tx| {
            // `is_dir` stats (and follows symlinks); done here, not on the UI thread.
            let sized: Vec<(PathBuf, u64)> = dir_paths
                .par_iter()
                .filter(|p| p.is_dir())
                .map(|dir| {
                    (
                        dir.clone(),
                        App::compute_total_display_bytes(dir, Some(&cancel)).unwrap_or(0),
                    )
                })
                .collect();
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            for (dir, size) in sized {
                let _ = tx.send(FolderSizeMsg::EntrySize(scan_id, dir, size));
            }
            let _ = tx.send(FolderSizeMsg::Finished(scan_id));
        }));
    }

    pub(crate) fn clear_current_dir_total_size_state(&mut self) {
        self.size.current_dir_total_size.next_scan_id();
        self.size.current_dir_total_size.abort_cancel();
        self.size.current_dir_total_size.clear_rx();
        self.size.current_dir_total_size_pending = false;
        self.size.current_dir_total_size_bytes = None;
    }

    pub(crate) fn filesystem_space_info(path: &PathBuf) -> Option<(u64, u64)> {
        let output = Command::new("df").args(["-kP"]).arg(path).output().ok()?;
        if !output.status.success() {
            return None;
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        let line = stdout.lines().rev().find(|line| !line.trim().is_empty())?;
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 4 {
            return None;
        }

        let total_kb = u64::from_str(cols[1]).ok()?;
        let available_kb = u64::from_str(cols[3]).ok()?;
        Some((
            total_kb.saturating_mul(1024),
            available_kb.saturating_mul(1024),
        ))
    }

    /// Look up the free space in the background; asking a server may take
    /// long. The previous figures stay until then.
    pub(crate) fn refresh_current_dir_free_space(&mut self) {
        let context_dir = self.active_size_context_dir();
        self.size.free_space_rx = Some(spawn_worker(move |tx| {
            let _ = tx.send(Self::filesystem_space_info(&context_dir));
        }));
    }

    pub(crate) fn pump_free_space(&mut self) {
        if let Some(space) = pump_once(&mut self.size.free_space_rx) {
            self.size.current_dir_total_space_bytes = space.map(|(total, _)| total);
            self.size.current_dir_free_bytes = space.map(|(_, free)| free);
        }
    }

    pub(crate) fn start_current_dir_total_size_scan(&mut self) {
        if !self.size.folder_size_enabled {
            return;
        }

        let scan_id = self.size.current_dir_total_size.next_scan_id();
        let cancel = self.size.current_dir_total_size.renew_cancel();
        let current_dir = self.active_size_context_dir();
        self.size.current_dir_total_size_pending = true;
        self.size.current_dir_total_size_bytes = None;

        self.size.current_dir_total_size.rx = Some(spawn_worker(move |tx| {
            let total = App::compute_total_display_bytes(&current_dir, Some(&cancel)).unwrap_or(0);
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let _ = tx.send(CurrentDirTotalSizeMsg::Finished(scan_id, total));
        }));
    }

    pub(crate) fn pump_current_dir_total_size_progress(&mut self) {
        for msg in drain_channel(&mut self.size.current_dir_total_size.rx) {
            let CurrentDirTotalSizeMsg::Finished(scan_id, bytes) = msg;
            if self.size.current_dir_total_size.is_current(scan_id) {
                self.size.current_dir_total_size_bytes = Some(bytes);
                self.size.current_dir_total_size_pending = false;
                self.size.current_dir_total_size.clear_rx();
            }
        }
        if !self.size.folder_size_enabled {
            self.size.current_dir_total_size.clear_rx();
        }
    }

    pub(crate) fn current_dir_total_size_header_info(&self) -> Option<crate::DiskHeaderInfo> {
        // Shown when folder-size mode is on, or when the clock is disabled (in
        // which case the disk pill replaces it, without the folder-size prefix).
        if !self.size.folder_size_enabled && !self.disable_clock {
            return None;
        }
        let (folder_label, disk_label) = if self.nerd_font_active {
            ("\u{f10b7}", "\u{f02ca}")
        } else {
            ("folder:", "disk:")
        };
        let total_raw = self.size.current_dir_total_space_bytes;
        let free_raw = self.size.current_dir_free_bytes;
        let used_raw = match (total_raw, free_raw) {
            (Some(total), Some(free)) => Some(total.saturating_sub(free)),
            _ => None,
        };
        let used_fraction = match (total_raw, used_raw) {
            (Some(total), Some(used)) if total > 0 => {
                Some((used as f64 / total as f64).clamp(0.0, 1.0))
            }
            _ => None,
        };

        let total_space = total_raw.map(Self::format_size);
        let disk_segment = match (used_raw, total_space) {
            (Some(used), Some(total)) => {
                format!("{} {} / {}", disk_label, Self::format_size(used), total)
            }
            (Some(used), None) => format!("{} {} / ?", disk_label, Self::format_size(used)),
            (None, Some(total)) => format!("{} ? / {}", disk_label, total),
            (None, None) => format!("{} ? / ?", disk_label),
        };

        // Recursive folder-size prefix: only shown when folder-size mode is on.
        // When the pill is shown solely because the clock is disabled, there is
        // no prefix. Trailing space leaves one uncolored gap before the bar.
        let folder_segment = if !self.size.folder_size_enabled {
            String::new()
        } else if self.size.current_dir_total_size_pending {
            format!("{} scanning... ", folder_label)
        } else {
            match self.size.current_dir_total_size_bytes {
                Some(bytes) => format!("{} {} ", folder_label, Self::format_size(bytes)),
                None => format!("{} ? ", folder_label),
            }
        };

        Some(crate::DiskHeaderInfo {
            folder_segment,
            disk_segment,
            used_fraction,
        })
    }

    /// Recompute both panels' cached [`ListAggregates`] from their current render
    /// caches. Called whenever the cache (notably `size_bytes`) changes — on
    /// directory load, sort, and folder-size arrival — so the render path can
    /// read the aggregates instead of rescanning every frame.
    pub(crate) fn recompute_list_aggregates(&mut self) {
        self.left.list_aggregates =
            crate::ListAggregates::from_cache(&self.left.entry_render_cache);
        self.right.list_aggregates =
            crate::ListAggregates::from_cache(&self.right.entry_render_cache);
    }

    pub(crate) fn reset_folder_size_columns(&mut self) {
        let size_width = 6usize;
        for (idx, entry) in self.left.entries.iter().enumerate() {
            if entry.path().is_dir() {
                self.left.entry_render_cache[idx].size_col =
                    format!("{:>width$}", "-", width = size_width);
                self.left.entry_render_cache[idx].size_bytes = None;
            }
        }
        for (idx, entry) in self.right.entries.iter().enumerate() {
            if entry.path().is_dir() {
                self.right.entry_render_cache[idx].size_col =
                    format!("{:>width$}", "-", width = size_width);
                self.right.entry_render_cache[idx].size_bytes = None;
            }
        }
        self.recompute_list_aggregates();
    }

    pub(crate) fn apply_cached_folder_size_columns(&mut self) {
        let sizes = &self.size.folder_size_cache;
        for panel in [&mut self.left, &mut self.right] {
            for (entry, row) in panel.entries.iter().zip(&mut panel.entry_render_cache) {
                if row.leads_to_dir
                    && let Some(size) = sizes.get(&entry.path()).copied()
                {
                    row.size_col = format!("{:>width$}", Self::format_size(size), width = 6);
                    row.size_bytes = Some(size);
                }
            }
        }
        self.recompute_list_aggregates();
    }

    pub(crate) fn set_folder_size_enabled(&mut self, enabled: bool) {
        if enabled == self.size.folder_size_enabled {
            return;
        }

        self.size.folder_size_enabled = enabled;
        self.size.folder_size.next_scan_id();
        self.size.folder_size.abort_cancel();
        self.size.folder_size.clear_rx();
        self.reset_folder_size_columns();

        if enabled {
            self.apply_cached_folder_size_columns();
            self.set_status("folder size calculation: on");
            self.start_folder_size_scan();
            self.start_current_dir_total_size_scan();
            self.start_selected_total_size_scan();
            self.start_recursive_mtime_scan();
        } else {
            self.set_status("folder size calculation: off");
            self.clear_current_dir_total_size_state();
            self.clear_selected_total_size_state();
            // Stops the scan; folders show their own dates again.
            self.start_recursive_mtime_scan();
            self.restore_own_folder_dates();
        }

        // Persist the choice so it is restored on next launch.
        self.persist_setting(|cfg| cfg.folder_size_enabled = enabled);
    }

    /// Undo the recursive-mtime scan's results: rewrite each folder's date
    /// column from its own metadata, as `build_entry_render_cache` does.
    fn restore_own_folder_dates(&mut self) {
        for panel in [&mut self.left, &mut self.right] {
            for (entry, cache) in panel
                .entries
                .iter()
                .zip(panel.entry_render_cache.iter_mut())
            {
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                if !meta.is_dir() {
                    continue;
                }
                let modified = meta.modified().ok();
                cache.date_col = format!(
                    "{:>width$}",
                    modified
                        .map(crate::util::format::format_mtime)
                        .unwrap_or_default(),
                    width = 16
                );
                cache.modified_unix = modified
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs());
            }
        }
        self.recompute_list_aggregates();
    }

    pub(crate) fn pump_folder_size_progress(&mut self) {
        let mut any_size_changed = false;
        let msgs = drain_channel(&mut self.size.folder_size.rx);
        // One O(n) map per batch instead of a linear scan (allocating a
        // PathBuf per entry) for every message. Skipped on idle ticks.
        let (left_index, right_index) = if msgs.is_empty() {
            Default::default()
        } else {
            (
                entry_index_by_path(&self.left.entries),
                entry_index_by_path(&self.right.entries),
            )
        };
        for msg in msgs {
            match msg {
                FolderSizeMsg::EntrySize(scan_id, dir_path, size) => {
                    if !self.size.folder_size_enabled || !self.size.folder_size.is_current(scan_id)
                    {
                        continue;
                    }
                    let previous = self.size.folder_size_cache.insert(dir_path.clone(), size);
                    if previous != Some(size) {
                        any_size_changed = true;
                    }
                    if let Some(&idx) = left_index.get(&dir_path) {
                        self.left.entry_render_cache[idx].size_col =
                            format!("{:>width$}", Self::format_size(size), width = 6);
                        self.left.entry_render_cache[idx].size_bytes = Some(size);
                    }
                    if let Some(&idx) = right_index.get(&dir_path) {
                        self.right.entry_render_cache[idx].size_col =
                            format!("{:>width$}", Self::format_size(size), width = 6);
                        self.right.entry_render_cache[idx].size_bytes = Some(size);
                    }
                }
                FolderSizeMsg::Finished(scan_id) => {
                    if self.size.folder_size.is_current(scan_id) {
                        self.size.folder_size.clear_rx();
                    }
                }
            }
        }
        if any_size_changed {
            if matches!(
                self.left.sort_mode,
                crate::SortMode::SizeAsc | crate::SortMode::SizeDesc
            ) {
                // Re-sort rebuilds the cache and refreshes aggregates itself.
                self.apply_sort_to_current_entries();
            } else {
                self.recompute_list_aggregates();
            }
        }
        if !self.size.folder_size_enabled {
            self.size.folder_size.clear_rx();
        }
    }

    pub(crate) fn compute_total_display_bytes(
        src: &PathBuf,
        cancel: Option<&AtomicBool>,
    ) -> io::Result<u64> {
        Self::compute_total_display_bytes_inner(src, false, cancel)
    }

    /// Bytes `src` takes to copy or archive; links count as links.
    pub(crate) fn compute_total_bytes(src: &PathBuf) -> io::Result<u64> {
        // Best-effort size walk: skip unreadable nodes instead of failing the whole tree.
        let metadata = match fs::symlink_metadata(src) {
            Ok(m) => m,
            Err(_) => return Ok(0),
        };
        if metadata.is_dir() {
            let len = |meta: &fs::Metadata| if meta.is_dir() { 0 } else { meta.len() };
            return Ok(fold_tree(src, None, &len, u64::saturating_add));
        }
        Ok(metadata.len())
    }

    pub(crate) fn compute_total_display_bytes_inner(
        src: &PathBuf,
        follow_symlink_dir: bool,
        cancel: Option<&AtomicBool>,
    ) -> io::Result<u64> {
        // Best-effort size walk for display: uses disk-usage bytes on Unix to avoid
        // huge apparent sizes from virtual files (for example /proc/kcore).
        let metadata = match fs::symlink_metadata(src) {
            Ok(m) => m,
            Err(_) => return Ok(0),
        };

        let file_type = metadata.file_type();
        if file_type.is_symlink() {
            if follow_symlink_dir
                && let Ok(target_meta) = fs::metadata(src)
                && target_meta.is_dir()
            {
                return Self::compute_dir_total_display_bytes(src, cancel);
            }
            return Ok(Self::display_leaf_size(&metadata));
        }

        if file_type.is_dir() {
            return Self::compute_dir_total_display_bytes(src, cancel);
        }

        Ok(Self::display_leaf_size(&metadata))
    }

    fn compute_dir_total_display_bytes(dir: &Path, cancel: Option<&AtomicBool>) -> io::Result<u64> {
        let size = |meta: &fs::Metadata| {
            if meta.is_dir() {
                0
            } else {
                Self::display_leaf_size(meta)
            }
        };
        Ok(fold_tree(dir, cancel, &size, u64::saturating_add))
    }

    pub(crate) fn display_leaf_size(metadata: &fs::Metadata) -> u64 {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            metadata.blocks().saturating_mul(512)
        }
        #[cfg(not(unix))]
        {
            metadata.len()
        }
    }
}

/// Combine the `value` of everything under the folder `root`, skipping what
/// can't be read. Links are not followed, except `root` itself.
///
/// Goes level by level instead of recursively: on deep trees recursion
/// overflowed the stack, which ends sb.
fn fold_tree(
    root: &Path,
    cancel: Option<&AtomicBool>,
    value: &(impl Fn(&fs::Metadata) -> u64 + Sync),
    combine: fn(u64, u64) -> u64,
) -> u64 {
    /// With fewer items, spreading them over threads costs more than it saves.
    const PARALLEL_MIN: usize = 32;
    type Found = (u64, Vec<PathBuf>);

    let merge = |mut a: Found, mut b: Found| -> Found {
        if a.1.len() < b.1.len() {
            std::mem::swap(&mut a.1, &mut b.1);
        }
        a.1.append(&mut b.1);
        (combine(a.0, b.0), a.1)
    };
    let of_entry = |entry: &fs::DirEntry| -> Found {
        let Ok(meta) = entry.metadata() else {
            return Found::default();
        };
        let folder = meta.is_dir().then(|| entry.path());
        (value(&meta), folder.into_iter().collect())
    };
    let of_folder = |dir: &PathBuf| -> Found {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Found::default();
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return Found::default();
        };
        let entries: Vec<fs::DirEntry> = entries.flatten().collect();
        if entries.len() < PARALLEL_MIN {
            entries.iter().map(of_entry).fold(Found::default(), merge)
        } else {
            entries
                .par_iter()
                .map(of_entry)
                .reduce(Found::default, merge)
        }
    };

    let mut total = 0;
    let mut level = vec![root.to_path_buf()];
    while !level.is_empty() {
        let found = if level.len() < PARALLEL_MIN {
            level.iter().map(of_folder).fold(Found::default(), merge)
        } else {
            level
                .par_iter()
                .map(of_folder)
                .reduce(Found::default, merge)
        };
        total = combine(total, found.0);
        level = found.1;
    }
    total
}

/// Map each entry's path to its index, for applying batched scan results.
fn entry_index_by_path(entries: &[fs::DirEntry]) -> std::collections::HashMap<PathBuf, usize> {
    entries
        .iter()
        .enumerate()
        .map(|(idx, e)| (e.path(), idx))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_dates_cover_the_tree_without_following_links() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        fs::create_dir_all(root.join("a/b")).unwrap();
        fs::write(tmp.path().join("outside"), vec![1; 100_000]).unwrap();
        std::os::unix::fs::symlink("../outside", root.join("link")).unwrap();
        fs::write(root.join("a/b/f"), vec![1; 5000]).unwrap();
        for i in 0..100 {
            fs::write(root.join("a").join(i.to_string()), [1; 10]).unwrap();
        }
        let link_len = "../outside".len() as u64;
        assert_eq!(App::compute_total_bytes(&root).unwrap(), 6000 + link_len);
        let shown = App::compute_total_display_bytes(&root, None).unwrap();
        assert!((5000..100_000 * 512).contains(&shown), "{shown}");

        let newest = UNIX_EPOCH + std::time::Duration::from_secs(4_000_000_000);
        let file = fs::File::open(root.join("a/b/f")).unwrap();
        file.set_modified(newest).unwrap();
        let latest = App::compute_latest_modified_unix_recursive(&root, None);
        assert_eq!(latest.unwrap(), 4_000_000_000);
        let stop = AtomicBool::new(true);
        let stopped = App::compute_total_display_bytes(&root, Some(&stop));
        assert_eq!(stopped.unwrap(), 0);
    }

    #[test]
    fn deep_trees_do_not_overflow_the_stack() {
        const DEPTH: usize = 800;
        let tmp = tempfile::tempdir().unwrap();
        let mut dir = tmp.path().join("root");
        let root = dir.clone();
        for _ in 0..DEPTH {
            fs::create_dir(&dir).unwrap();
            // Enough items to have them spread over threads.
            for i in 0..33 {
                fs::write(dir.join(i.to_string()), "x").unwrap();
            }
            dir.push("d");
        }
        assert_eq!(App::compute_total_bytes(&root).unwrap(), 33 * DEPTH as u64);
        App::compute_total_display_bytes(&root, None).unwrap();
        App::compute_latest_modified_unix_recursive(&root, None).unwrap();
        crate::util::fsops::remove_entry(&root).unwrap();
    }
}
