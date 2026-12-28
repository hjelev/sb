use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

use crate::util::background::{drain_channel, pump_once, spawn_worker};
use crate::util::fsops;
use crate::util::trash;
use crate::util::tui::{self, ResumeMode};
use crate::{App, AppMode, CopyProgressMsg, DualPanelSide, util};

/// How long moves may hold up the UI before the next key is handled.
const MOVE_SLICE: Duration = Duration::from_millis(40);
/// How often the panels are read again during a transfer.
const TRANSFER_REFRESH_INTERVAL: Duration = Duration::from_secs(1);

/// Where `path` is after `old` became `new`; `None` if it wasn't affected.
fn path_after_move(path: &Path, old: &Path, new: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(old).ok()?;
    // Joining an empty path would add a trailing slash.
    Some(if rest.as_os_str().is_empty() {
        new.to_path_buf()
    } else {
        new.join(rest)
    })
}

impl App {
    pub(crate) fn is_path_inside_remote_mount(&self, path: &PathBuf) -> bool {
        self.remote
            .ssh_mounts
            .iter()
            .any(|m| path == &m.mount_path || path.starts_with(&m.mount_path))
    }

    pub(crate) fn begin_transfer_from_sources(
        &mut self,
        mut sources: Vec<PathBuf>,
        target_dir: PathBuf,
        move_mode: bool,
    ) {
        if sources.is_empty() {
            self.set_status("no selected item");
            return;
        }
        if self.archive.rx.is_some() {
            self.set_status("archive creation in progress");
            return;
        }
        // paste_target_dir stays set while an item waits to be renamed.
        if self.copy.rx.is_some() || self.transfer.paste_target_dir.is_some() {
            self.set_status("copy already in progress");
            return;
        }
        if move_mode {
            // The notes file first: notes carried along with other items would
            // create one in the target folder, which is then in its way.
            sources.sort_by_key(|p| p.file_name() != Some(".sb".as_ref()));
        }
        self.transfer.paste_queue = sources.iter().cloned().collect();
        self.transfer.paste_current_src = None;
        self.transfer.paste_move_mode = move_mode;
        self.transfer.paste_target_dir = Some(target_dir);
        self.transfer.paste_total_items = sources.len();
        self.transfer.paste_ok_items = 0;
        self.transfer.paste_failed_items = 0;
        self.transfer.paste_skipped_items = 0;
        self.transfer.paste_conflict = None;
        self.transfer.paste_for_all = None;
        self.transfer.paste_written.clear();
        self.transfer.paste_first_error = None;
        self.transfer.paste_note_error = None;
        self.transfer.paste_stopped = false;
        self.transfer.paste_refreshed_at = Some(Instant::now());
        self.copy.total_rx = Some(spawn_worker(move |tx_total| {
            let size = |src: PathBuf| {
                let bytes = App::compute_total_bytes(&src).unwrap_or(0);
                (src, bytes)
            };
            let _ = tx_total.send(sources.into_iter().map(size).collect());
        }));
        self.copy.item_sizes.clear();
        self.copy.skipped_unsized.clear();
        self.copy.total_bytes = 0;
        self.copy.done_bytes = 0;
        self.copy.done_before_job = 0;
        self.copy.job_total_bytes = 0;
        self.copy.started_at = Some(Instant::now());
        self.copy.current_src = None;
        self.advance_paste_queue();
    }

    pub(crate) fn begin_transfer(&mut self, move_mode: bool) {
        if self.clipboard.is_empty() {
            self.set_status("clipboard is empty");
            return;
        }
        self.begin_transfer_from_sources(
            self.clipboard.clone(),
            self.active_panel_dir(),
            move_mode,
        );
    }

    pub(crate) fn begin_dual_panel_transfer(&mut self, move_mode: bool) {
        if !self.is_dual_panel_mode() {
            self.set_status("dual panel mode is not active");
            return;
        }

        let sources = self.active_panel_state().marked_or_cursor_paths();
        let target_dir = match self.active_panel {
            DualPanelSide::Left => self.right.dir.clone(),
            DualPanelSide::Right => self.left.dir.clone(),
        };

        // Refreshes during the transfer keep marks, so drop the used ones now.
        self.active_panel_state_mut().marked_indices.clear();
        self.begin_transfer_from_sources(sources, target_dir, move_mode);
    }

    pub(crate) fn pump_copy_total_prescan(&mut self) {
        if let Some(sizes) = pump_once(&mut self.copy.total_rx) {
            self.copy.total_bytes = sizes.values().fold(0, |acc, v| acc.saturating_add(*v));
            self.copy.item_sizes = sizes;
            for src in std::mem::take(&mut self.copy.skipped_unsized) {
                self.leave_out_of_copy_total(&src);
            }
        }
    }

    /// `src` is not transferred after all: don't wait for it in the progress.
    pub(crate) fn leave_out_of_copy_total(&mut self, src: &Path) {
        if self.copy.total_rx.is_some() {
            self.copy.skipped_unsized.push(src.to_path_buf());
        } else if let Some(bytes) = self.copy.item_sizes.remove(src) {
            self.copy.total_bytes = self.copy.total_bytes.saturating_sub(bytes);
        }
    }

    /// Keep the clipboard pointing at an item that moved from `old` to `new`,
    /// so that it can be pasted again.
    pub(crate) fn follow_moved_in_clipboard(&mut self, old: &Path, new: &Path) {
        for path in &mut self.clipboard {
            if let Some(moved) = path_after_move(path, old, new) {
                *path = moved;
            }
        }
    }

    pub(crate) fn begin_paste(&mut self) {
        self.begin_transfer(false);
    }

    pub(crate) fn begin_move(&mut self) {
        self.begin_transfer(true);
    }

    pub(crate) fn copy_full_paths_to_system_clipboard(&mut self) {
        let targets = self.delete_targets();
        if targets.is_empty() {
            self.set_status("no selected item");
            return;
        }

        let payload = targets
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("\n");

        match self.write_system_clipboard_text(&payload) {
            Some(backend) => self.set_status(format!(
                "copied {} full path(s) to system clipboard via {}",
                targets.len(),
                backend
            )),
            None => self.set_status("no clipboard backend available (wl-copy/xclip/xsel/pbcopy)"),
        }
    }

    pub(crate) fn read_system_clipboard_text(&self) -> Option<(String, &'static str)> {
        for backend in ["wl-copy", "xclip", "xsel", "pbcopy"] {
            if !self.integration_active(backend) {
                continue;
            }

            let output = match backend {
                "wl-copy" => {
                    if !Self::integration_probe("wl-paste").0 {
                        continue;
                    }
                    Command::new("wl-paste")
                        .stdout(Stdio::piped())
                        .stderr(Stdio::null())
                        .output()
                }
                "xclip" => Command::new("xclip")
                    .args(["-selection", "clipboard", "-out"])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .output(),
                "xsel" => Command::new("xsel")
                    .args(["--clipboard", "--output"])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .output(),
                "pbcopy" => {
                    if !Self::integration_probe("pbpaste").0 {
                        continue;
                    }
                    Command::new("pbpaste")
                        .stdout(Stdio::piped())
                        .stderr(Stdio::null())
                        .output()
                }
                _ => continue,
            };

            if let Ok(out) = output
                && out.status.success()
            {
                return Some((String::from_utf8_lossy(&out.stdout).into_owned(), backend));
            }
        }

        None
    }

    pub(crate) fn write_system_clipboard_text(&self, payload: &str) -> Option<&'static str> {
        for backend in ["wl-copy", "xclip", "xsel", "pbcopy"] {
            if !self.integration_active(backend) {
                continue;
            }

            let mut cmd = match backend {
                "wl-copy" => Command::new("wl-copy"),
                "xclip" => {
                    let mut cmd = Command::new("xclip");
                    cmd.args(["-selection", "clipboard"]);
                    cmd
                }
                "xsel" => {
                    let mut cmd = Command::new("xsel");
                    cmd.args(["--clipboard", "--input"]);
                    cmd
                }
                "pbcopy" => Command::new("pbcopy"),
                _ => continue,
            };

            let mut child = match cmd
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(c) => c,
                Err(_) => continue,
            };

            let write_ok = child
                .stdin
                .take()
                .map(|mut stdin| stdin.write_all(payload.as_bytes()).is_ok())
                .unwrap_or(false);
            if !write_ok {
                let _ = child.kill();
                let _ = child.wait();
                continue;
            }

            if child.wait().map(|s| s.success()).unwrap_or(false) {
                return Some(backend);
            }
        }

        None
    }

    pub(crate) fn edit_system_clipboard_via_temp_file(&mut self) -> io::Result<()> {
        let Some((clipboard_text, read_backend)) = self.read_system_clipboard_text() else {
            self.set_status("no clipboard backend available (wl-copy/xclip/xsel/pbcopy)");
            return Ok(());
        };

        let tmp = match Self::create_temp_selection_path("sbrs_clipboard_edit") {
            Ok(tmp) => tmp,
            Err(e) => {
                self.set_status(format!("failed to create temporary clipboard file: {e}"));
                return Ok(());
            }
        };
        if let Err(e) = fs::write(&tmp, clipboard_text.as_bytes()) {
            let _ = fs::remove_file(&tmp);
            self.set_status(format!("failed to create temporary clipboard file: {e}"));
            return Ok(());
        }

        let edit_result = {
            let _tui = tui::suspend_showing_cursor(ResumeMode::Plain)?;
            crate::util::command::run_interactive(crate::util::command::editor().arg(&tmp))
                .map(|()| fs::read_to_string(&tmp))
        };

        let _ = fs::remove_file(&tmp);
        // Don't overwrite the clipboard if the editor failed to run/exited non-zero.
        let edit_result = match edit_result {
            Ok(read) => read,
            Err(msg) => {
                self.set_status(msg);
                return Ok(());
            }
        };

        match edit_result {
            Ok(updated_text) => {
                if let Some(write_backend) = self.write_system_clipboard_text(&updated_text) {
                    self.set_status(format!(
                        "clipboard updated via {} (read via {})",
                        write_backend, read_backend
                    ));
                } else {
                    self.set_status("failed to write updated clipboard content");
                }
            }
            Err(e) => {
                self.set_status(format!("clipboard edit failed: {}", e));
            }
        }

        Ok(())
    }

    pub(crate) fn update_copy_status(&mut self) {
        if self.copy.item_name.is_empty() {
            return;
        }
        let total = self.copy.total_bytes;
        let scanning = total == 0 && self.copy.total_rx.is_some();
        let done = if total == 0 {
            self.copy.done_bytes
        } else {
            self.copy.done_bytes.min(total)
        };
        let effective_total = if total == 0 {
            done.saturating_add(self.copy.job_total_bytes).max(1)
        } else {
            total.max(1)
        };
        let percent = if total == 0 {
            if self.copy.total_rx.is_some() {
                0.0
            } else {
                100.0
            }
        } else {
            (done as f64 * 100.0) / effective_total as f64
        };
        let elapsed_secs = self
            .copy
            .started_at
            .map(|t| t.elapsed().as_secs_f64())
            .unwrap_or(0.0)
            .max(0.001);
        let bytes_per_sec = done as f64 / elapsed_secs;
        let remaining = if total == 0 {
            0
        } else {
            total.saturating_sub(done)
        };
        let eta_secs = if bytes_per_sec > 0.0 {
            (remaining as f64 / bytes_per_sec) as u64
        } else {
            0
        };
        let bar = crate::util::format::progress_bar(percent, 14);
        let total_label = if total == 0 && self.copy.total_rx.is_some() {
            "?".to_string()
        } else {
            Self::format_size(effective_total)
        };
        let eta_label = if total == 0 {
            "-".to_string()
        } else {
            Self::format_eta(eta_secs)
        };
        let scan_suffix = if scanning { " scanning size..." } else { "" };
        let current_idx =
            (self.handled_paste_items() + 1).min(self.transfer.paste_total_items.max(1));
        let scope = if self.copy.from_remote { "remote " } else { "" };
        self.set_status(format!(
            "{}copy [{}] {:>3.0}% {}/{} {}/s eta {} ({}/{}) {}{}",
            scope,
            bar,
            percent,
            Self::format_size(done),
            total_label,
            Self::format_size(bytes_per_sec as u64),
            eta_label,
            current_idx,
            self.transfer.paste_total_items,
            self.copy.item_name,
            scan_suffix
        ));
    }

    fn start_copy_job(&mut self, src: PathBuf, dest: PathBuf, display_name: String) {
        let move_mode = self.transfer.paste_move_mode;
        let cancel = Arc::clone(&self.jobs_cancel);
        let (from, to) = (src.clone(), dest.clone());
        self.start_transfer_job(src, dest, display_name, move |on_progress| {
            fsops::copy_tree_cancellable(&from, &to, move_mode, &cancel, on_progress)
                .map_err(|e| e.to_string())?;
            if move_mode {
                fsops::remove_entry(&from)
                    .map_err(|e| format!("copied, but the original could not be removed: {e}"))?;
            }
            Ok(())
        });
    }

    /// Transfer `src` to `dest`, putting what is there into the trash or, if
    /// not `to_trash`, deleting it.
    pub(crate) fn start_replace_job(
        &mut self,
        src: PathBuf,
        dest: PathBuf,
        display_name: String,
        to_trash: bool,
    ) {
        let move_mode = self.transfer.paste_move_mode;
        let cancel = Arc::clone(&self.jobs_cancel);
        let (from, to) = (src.clone(), dest.clone());
        self.start_transfer_job(src, dest, display_name, move |on_progress| {
            let discard: Option<fsops::PutAway> = if to_trash {
                // Now rather than after a long copy.
                trash::check_trash_for(&to).map_err(|e| e.to_string())?;
                Some(&trash::move_to_trash)
            } else {
                None
            };
            fsops::replace(&from, &to, move_mode, discard, &cancel, on_progress)
                .map_err(|e| e.to_string())
        });
    }

    /// Run `transfer`, which is given a callback for the bytes done so far, on
    /// a worker thread.
    fn start_transfer_job(
        &mut self,
        src: PathBuf,
        dest: PathBuf,
        display_name: String,
        transfer: impl FnOnce(&mut dyn FnMut(u64)) -> Result<(), String> + Send + 'static,
    ) {
        self.copy.done_before_job = self.copy.done_bytes;
        self.copy.job_total_bytes = 0;
        self.copy.item_name = display_name;
        self.copy.current_src = Some(src.clone());
        self.copy.current_dest = Some(dest);
        self.copy.from_remote = self.is_path_inside_remote_mount(&src);
        self.update_copy_status();

        self.copy.rx = Some(spawn_worker(move |tx| {
            // Symlinks are copied as links, so don't count what they point to.
            let total = Self::compute_total_bytes(&src).unwrap_or(0);
            let _ = tx.send(CopyProgressMsg::TotalBytes(total));
            let result = transfer(&mut |n| {
                let _ = tx.send(CopyProgressMsg::CopiedBytes(n));
            });
            let _ = tx.send(CopyProgressMsg::Finished(result));
        }));
    }

    pub(crate) fn pump_copy_progress(&mut self) {
        if self.copy.rx.is_none() {
            // More to move, or a name conflict that came up while another
            // dialog was open and can be asked about now.
            if self.transfer.paste_current_src.is_none() && !self.transfer.paste_queue.is_empty() {
                self.advance_paste_queue();
            }
            return;
        }

        let mut done_result: Option<Result<(), String>> = None;
        for msg in drain_channel(&mut self.copy.rx) {
            match msg {
                CopyProgressMsg::TotalBytes(total) => {
                    self.copy.job_total_bytes = total;
                }
                CopyProgressMsg::CopiedBytes(done) => {
                    self.copy.done_bytes = self.copy.done_before_job.saturating_add(done);
                }
                CopyProgressMsg::Finished(result) => {
                    done_result = Some(result);
                }
            }
        }
        // Sender dropped without a `Finished` message: the worker died.
        if done_result.is_none() && self.copy.rx.is_none() {
            done_result = Some(Err("copy worker disconnected".to_string()));
        }

        if let Some(result) = done_result {
            self.copy.rx = None;
            let name = std::mem::take(&mut self.copy.item_name);
            let paths = self
                .copy
                .current_src
                .take()
                .zip(self.copy.current_dest.take());
            match result {
                Ok(()) => {
                    if let Some((src, dest)) = paths {
                        if self.transfer.paste_move_mode {
                            self.item_moved(&name, &src, &dest);
                        }
                        self.transfer.paste_written.insert(dest);
                    }
                    self.transfer.paste_ok_items += 1;
                    self.copy.done_bytes = self
                        .copy
                        .done_before_job
                        .saturating_add(self.copy.job_total_bytes);
                }
                Err(e) => self.record_transfer_failure(&name, e),
            }
            self.copy.job_total_bytes = 0;
            self.copy.done_before_job = self.copy.done_bytes;
            self.copy.from_remote = false;
            self.show_transfer_progress();
            self.advance_paste_queue();
        } else {
            self.update_copy_status();
        }
    }

    pub(crate) fn format_eta(total_seconds: u64) -> String {
        util::format::format_eta(total_seconds)
    }

    /// Count a failed item, keeping the first reason for the final summary
    /// (progress and later items would overwrite a status message set here).
    pub(crate) fn record_transfer_failure(&mut self, name: &str, error: impl std::fmt::Display) {
        self.transfer.paste_failed_items += 1;
        self.transfer.paste_first_error.get_or_insert_with(|| {
            let error = error.to_string();
            // Copy errors may already start with the item's own name.
            if error.starts_with(&format!("{name}: ")) {
                error
            } else {
                format!("{name}: {error}")
            }
        });
    }

    /// Transfer one queued item: rename it when moving within a filesystem,
    /// otherwise start a background copy. Returns whether a copy was started;
    /// if not, the item is finished and the queue should advance.
    pub(crate) fn start_transfer_item(
        &mut self,
        src: PathBuf,
        dest: PathBuf,
        name: String,
    ) -> bool {
        if self.transfer.paste_move_mode {
            match fsops::try_move(&src, &dest) {
                Ok(true) => {
                    self.item_moved(&name, &src, &dest);
                    self.transfer.paste_ok_items += 1;
                    self.transfer.paste_written.insert(dest);
                    return false;
                }
                Ok(false) => {}
                Err(e) => {
                    self.record_transfer_failure(&name, e);
                    return false;
                }
            }
        }
        self.start_copy_job(src, dest, name);
        true
    }

    fn handled_paste_items(&self) -> usize {
        self.transfer.paste_ok_items
            + self.transfer.paste_failed_items
            + self.transfer.paste_skipped_items
    }

    /// Whether more items can be moved right away.
    pub(crate) fn has_moves_to_continue(&self) -> bool {
        self.mode == AppMode::Browsing
            && self.copy.rx.is_none()
            && !self.transfer.paste_queue.is_empty()
    }

    /// Update what refers to an item that was moved.
    fn item_moved(&mut self, name: &str, src: &Path, dest: &Path) {
        self.follow_moved_in_clipboard(src, dest);
        if let Err(e) = self.carry_note(src, dest) {
            self.transfer
                .paste_note_error
                .get_or_insert_with(|| format!("{name}: {e}"));
        }
    }

    /// Show the items transferred so far, now and then: reading the folders
    /// again for each one takes far longer than moving it.
    fn show_transfer_progress(&mut self) {
        let recent = self
            .transfer
            .paste_refreshed_at
            .is_some_and(|at| at.elapsed() < TRANSFER_REFRESH_INTERVAL);
        if recent {
            return;
        }
        self.refresh_entries_or_report();
        if self.is_dual_panel_mode() {
            self.refresh_right_panel_or_report();
        }
        self.transfer.paste_refreshed_at = Some(Instant::now());
    }

    pub(crate) fn advance_paste_queue(&mut self) {
        if self.copy.rx.is_some() {
            return;
        }
        let started = Instant::now();
        while let Some(src) = self.transfer.paste_queue.pop_front() {
            let name = src
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "pasted_item".to_string());
            let target_dir = self
                .transfer
                .paste_target_dir
                .as_ref()
                .cloned()
                .unwrap_or_else(|| self.left.dir.clone());
            let dest = target_dir.join(&name);
            // symlink_metadata: a dangling symlink occupies the name too.
            if let Ok(existing) = fs::symlink_metadata(&dest) {
                if self.handle_paste_conflict(src, dest, existing) {
                    return;
                }
                continue;
            }

            if self.start_transfer_item(src, dest, name) {
                return;
            }
            if started.elapsed() > MOVE_SLICE && !self.transfer.paste_queue.is_empty() {
                self.show_transfer_progress();
                self.set_status(format!(
                    "moving {}/{}",
                    self.handled_paste_items(),
                    self.transfer.paste_total_items
                ));
                return; // continued by `pump_copy_progress`
            }
        }

        self.transfer.paste_current_src = None;
        self.transfer.paste_move_mode = false;
        self.transfer.paste_target_dir = None;
        self.copy.started_at = None;
        self.copy.total_rx = None;
        self.copy.current_src = None;
        self.refresh_entries_or_report();
        if self.is_dual_panel_mode() {
            self.refresh_right_panel_or_report();
        }
        let skipped = match self.transfer.paste_skipped_items {
            0 => String::new(),
            n => format!(", {n} skipped"),
        };
        let note_error = self.transfer.paste_note_error.take();
        if std::mem::take(&mut self.transfer.paste_stopped)
            && self.handled_paste_items() < self.transfer.paste_total_items
        {
            self.set_status(format!(
                "transfer stopped: {} of {} items done",
                self.transfer.paste_ok_items, self.transfer.paste_total_items
            ));
        } else if self.transfer.paste_failed_items == 0
            && let Some(e) = note_error
        {
            self.set_status(format!("transfer complete, but a note stayed behind: {e}"));
        } else if self.transfer.paste_failed_items == 0 && self.transfer.paste_ok_items > 0 {
            self.set_status(format!(
                "transfer complete: {} item{skipped}",
                self.transfer.paste_ok_items
            ));
        } else if self.transfer.paste_failed_items == 0 {
            self.set_status(format!("nothing to transfer{skipped}"));
        } else {
            let reason = self
                .transfer
                .paste_first_error
                .take()
                .unwrap_or_else(|| "unknown error".to_string());
            self.set_status(format!(
                "transfer finished: {} ok{skipped}, {} failed: {}",
                self.transfer.paste_ok_items, self.transfer.paste_failed_items, reason
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_after_move_follows_the_item_and_its_contents() {
        let moved = |p: &str| path_after_move(Path::new(p), Path::new("/a/dir"), Path::new("/b/x"));
        assert_eq!(moved("/a/dir").unwrap().as_os_str(), "/b/x");
        assert_eq!(moved("/a/dir/in/f").unwrap().as_os_str(), "/b/x/in/f");
        assert_eq!(moved("/a/dir2"), None);
        assert_eq!(moved("/a"), None);
    }
}
