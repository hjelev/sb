use crate::util::background::{drain_channel, pump_once, spawn_worker};
use std::{
    fs,
    io::{self, Read, Seek},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use crossterm::{
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};

use crate::util::command::{
    CommandBuilder, first_message_line, run_captured, run_captured_allowing,
};
use crate::{App, AppMode, ArchiveKind, ArchiveMount, ArchiveProgressMsg};

impl App {
    pub(crate) fn create_archive_mount_path(&self) -> io::Result<PathBuf> {
        crate::util::tmp::private_dir("sbrs_zip_")
    }

    pub(crate) fn try_mount_archive(&mut self, archive_path: PathBuf) -> bool {
        self.try_mount_archive_with(archive_path, "fuse-zip")
    }

    pub(crate) fn try_mount_archive_with(&mut self, archive_path: PathBuf, tool: &str) -> bool {
        if !self.integration_active(tool) {
            self.set_status(format!("{} not installed", tool));
            return false;
        }

        if let Some(existing_idx) = self
            .archive_mounts
            .iter()
            .position(|m| m.archive_path == archive_path && m.mount_path.is_dir())
        {
            let archive_name = crate::util::classify::display_name(&archive_path);
            let mount_path = self.archive_mounts[existing_idx].mount_path.clone();
            self.archive_mounts[existing_idx].return_dir = self.active_panel_dir();
            self.archive_mounts[existing_idx].archive_name = archive_name;
            self.try_enter_dir_on_active_panel(mount_path);
            return true;
        }

        let mount_path = match self.create_archive_mount_path() {
            Ok(path) => path,
            Err(e) => {
                self.set_status(format!("failed to create archive mount directory: {e}"));
                return false;
            }
        };

        // Captured: the TUI is on screen, so the tool must neither print over it
        // nor wait for a passphrase.
        match run_captured(Command::new(tool).arg(&archive_path).arg(&mount_path)) {
            Ok(()) => {
                let archive_name = crate::util::classify::display_name(&archive_path);
                let return_dir = self.active_panel_dir();
                crate::util::cleanup::register_mount(&mount_path);
                self.archive_mounts.push(ArchiveMount {
                    archive_path,
                    mount_path: mount_path.clone(),
                    return_dir,
                    archive_name,
                });
                self.try_enter_dir_on_active_panel(mount_path);
                true
            }
            Err(reason) => {
                // remove_dir, never recursive: the tool may have mounted anyway.
                let _ = fs::remove_dir(&mount_path);
                self.set_status(format!("failed to mount archive with {tool}: {reason}"));
                false
            }
        }
    }

    pub(crate) fn preview_archive_contents(&mut self, archive_path: &PathBuf) -> bool {
        let archive_name = crate::util::classify::display_name(archive_path);

        let cmd = match Self::archive_kind(archive_path) {
            Some(ArchiveKind::Zip)
                if self.integration_enabled("zip") && Self::integration_probe("unzip").0 =>
            {
                let mut c = Command::new("unzip");
                c.arg("-l").arg(archive_path);
                c
            }
            Some(ArchiveKind::Tar) if self.integration_active("tar") => {
                let mut c = Command::new("tar");
                c.arg("-tvf").arg(archive_path);
                c
            }
            Some(ArchiveKind::SevenZip)
                if self.integration_enabled("7z") && Self::seven_zip_tool().is_some() =>
            {
                let tool = Self::seven_zip_tool().unwrap_or_else(|| "7z".to_string());
                let mut c = Command::new(tool);
                c.arg("l").arg(archive_path);
                c
            }
            Some(ArchiveKind::Rar)
                if self.integration_enabled("rar") && Self::rar_tool().is_some() =>
            {
                let tool = Self::rar_tool().unwrap_or_else(|| "unrar".to_string());
                let mut c = Command::new(tool);
                c.arg("l").arg(archive_path);
                c
            }
            _ => {
                self.set_status(format!(
                    "no archive preview tool available for {}",
                    archive_name
                ));
                return false;
            }
        };

        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen);

        let shown = crate::util::command::pipe_to_pager(cmd);

        let _ = execute!(io::stdout(), EnterAlternateScreen);
        let _ = enable_raw_mode();

        if shown {
            self.set_status(format!("previewed archive listing: {}", archive_name));
        } else {
            self.set_status(format!("failed to preview archive: {}", archive_name));
        }

        shown
    }

    pub(crate) fn try_leave_archive(&mut self) -> bool {
        if self.is_dual_panel_mode() && self.active_panel == crate::DualPanelSide::Right {
            let Some(mount_idx) = self
                .archive_mounts
                .iter()
                .rposition(|mount| mount.mount_path == self.right.dir)
            else {
                return false;
            };

            let return_dir = self.archive_mounts[mount_idx].return_dir.clone();
            let archive_name = self.archive_mounts[mount_idx].archive_name.clone();
            self.right.dir = return_dir;
            if self.refresh_right_panel_entries().is_ok() {
                self.select_right_entry_named(&archive_name);
            }
            return true;
        }

        let Some(mount_idx) = self
            .archive_mounts
            .iter()
            .rposition(|mount| mount.mount_path == self.left.dir)
        else {
            return false;
        };

        self.remember_current_selection();
        let return_dir = self.archive_mounts[mount_idx].return_dir.clone();
        let archive_name = self.archive_mounts[mount_idx].archive_name.clone();
        self.left.dir = return_dir;
        self.clear_status();
        if self.refresh_entries_or_status() {
            self.select_entry_named(&archive_name);
        }
        true
    }

    pub(crate) fn cleanup_archive_mounts(&mut self) {
        // If current_dir is inside an archive mount, switch back to that mount's
        // return directory before unmounting so shell integration doesn't keep
        // a now-removed temp path.
        for idx in (0..self.archive_mounts.len()).rev() {
            let mount = &self.archive_mounts[idx];
            let (path, back) = (mount.mount_path.clone(), mount.return_dir.clone());
            self.leave_mount_dirs(&path, &back);
        }

        while let Some(mount) = self.archive_mounts.pop() {
            let _ = mount.archive_path;
            crate::util::cleanup::unregister_mount(&mount.mount_path);
            // remove_dir, never recursive: if the unmount failed, a recursive
            // delete would go through the live mount and empty the archive.
            let _ = CommandBuilder::unmount_archive(&mount.mount_path);
            let _ = fs::remove_dir(&mount.mount_path);
        }
    }

    /// Unmount the archive mounted at `mount_path`. On failure the mount stays
    /// tracked, so it can be retried and is cleaned up again on exit.
    pub(crate) fn unmount_archive_mount_by_path(&mut self, mount_path: &PathBuf) -> io::Result<()> {
        let idx = self
            .archive_mounts
            .iter()
            .rposition(|m| &m.mount_path == mount_path)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "not mounted"))?;

        let return_dir = self.archive_mounts[idx].return_dir.clone();
        let archive_name = self.archive_mounts[idx].archive_name.clone();
        let (left, right) = self.leave_mount_dirs(mount_path, &return_dir);
        if right && self.is_dual_panel_mode() && self.refresh_right_panel_or_report() {
            self.select_right_entry_named(&archive_name);
        }
        if left {
            self.clear_status();
            if self.refresh_entries_or_status() {
                self.select_entry_named(&archive_name);
            }
        }
        CommandBuilder::unmount_archive(mount_path)?;
        self.archive_mounts.remove(idx);
        crate::util::cleanup::unregister_mount(mount_path);
        // Unmounted, so only an empty mount point is left; never recursive.
        let _ = fs::remove_dir(mount_path);
        Ok(())
    }

    pub(crate) fn archive_targets(&self) -> Vec<PathBuf> {
        if self.is_dual_panel_mode() && self.active_panel == crate::DualPanelSide::Right {
            if !self.right.marked_indices.is_empty() {
                self.right
                    .entries
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| self.right.marked_indices.contains(i))
                    .map(|(_, e)| e.path())
                    .collect()
            } else {
                self.right
                    .entries
                    .get(self.right.selected_index)
                    .map(|e| e.path())
                    .into_iter()
                    .collect()
            }
        } else if !self.left.marked_indices.is_empty() {
            self.left
                .entries
                .iter()
                .enumerate()
                .filter(|(i, _)| self.left.marked_indices.contains(i))
                .map(|(_, e)| e.path())
                .collect()
        } else {
            self.left
                .entries
                .get(self.left.selected_index)
                .map(|e| e.path())
                .into_iter()
                .collect()
        }
    }

    pub(crate) fn run_zip_action(&mut self) {
        if self.archive.rx.is_some() {
            self.set_status("archive creation already in progress");
            return;
        }

        let targets = self.archive_targets();
        if targets.is_empty() {
            self.set_status("no selected item");
            return;
        }

        let all_archives = targets.iter().all(Self::is_supported_archive);

        if all_archives {
            if targets.iter().any(|p| !self.can_extract_archive(p)) {
                self.set_status("missing extractor for one or more selected archives");
                return;
            }

            self.archive.extract_targets = targets;
            self.mode = AppMode::ConfirmExtract;
            self.set_status("confirm extraction: press y to continue");
            return;
        }

        if !self.integration_enabled("zip") || !Self::integration_probe("zip").0 {
            self.status_tool_not_found("zip");
            return;
        }

        let base_name = if targets.len() == 1 {
            targets[0]
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "archive".to_string())
        } else {
            "archive".to_string()
        };
        let mut archive_name = format!("{}.zip", base_name);
        let mut n = 2usize;
        let dir = self.active_panel_dir();
        while dir.join(&archive_name).exists() {
            archive_name = format!("{}-{}.zip", base_name, n);
            n += 1;
        }

        self.archive.create_targets = targets;
        self.begin_input_edit(AppMode::ArchiveCreate, archive_name);
        self.set_status("confirm archive name and press Enter");
    }

    pub(crate) fn create_archive_from_input(&mut self) {
        if self.archive.rx.is_some() {
            self.set_status("archive creation already in progress");
            return;
        }

        let mut archive_name = self.input_buffer.trim().to_string();
        if archive_name.is_empty() {
            self.set_status("archive name cannot be empty");
            return;
        }
        if !archive_name.to_lowercase().ends_with(".zip") {
            archive_name.push_str(".zip");
        }

        let targets = self.archive.create_targets.clone();
        if targets.is_empty() {
            self.mode = AppMode::Browsing;
            self.clear_input_edit();
            self.set_status("nothing to archive");
            return;
        }

        if self.active_panel_dir().join(&archive_name).exists() {
            self.set_status("archive already exists: choose another name");
            return;
        }

        self.mode = AppMode::Browsing;
        let targets = std::mem::take(&mut self.archive.create_targets);
        self.clear_input_edit();
        self.start_archive_job(archive_name, targets);
    }

    /// Extract `archive` into the new directory `out_dir`.
    fn extract_archive(archive: &PathBuf, out_dir: &PathBuf) -> Result<(), String> {
        let mut cmd = match Self::archive_kind(archive) {
            Some(ArchiveKind::Zip) => {
                let mut c = Command::new("unzip");
                c.arg("-q").arg(archive).arg("-d").arg(out_dir);
                c
            }
            Some(ArchiveKind::Tar) => {
                let mut c = Command::new("tar");
                c.arg("-xf").arg(archive).arg("-C").arg(out_dir);
                c
            }
            Some(ArchiveKind::SevenZip) => {
                let mut c = Command::new(Self::seven_zip_tool().ok_or("7z not found in PATH")?);
                c.args(["x", "-y"])
                    .arg(format!("-o{}", out_dir.to_string_lossy()))
                    .arg(archive);
                c
            }
            Some(ArchiveKind::Rar) => {
                let mut c = Command::new(Self::rar_tool().ok_or("unrar not found in PATH")?);
                c.args(["x", "-o+"]).arg(archive).arg(out_dir);
                c
            }
            None => return Err("not a supported archive".to_string()),
        };
        fs::create_dir_all(out_dir).map_err(|e| format!("can't create folder: {e}"))?;
        // unzip exits with 1 when it extracted everything but had warnings.
        let ok_code = matches!(Self::archive_kind(archive), Some(ArchiveKind::Zip)).then_some(1);
        run_captured_allowing(&mut cmd, ok_code)
    }

    pub(crate) fn extract_archives_confirmed(&mut self) {
        let targets = std::mem::take(&mut self.archive.extract_targets);
        if targets.is_empty() {
            self.set_status("no archives selected");
            return;
        }

        if self.archive.extract_rx.is_some() {
            self.set_status("extraction already in progress");
            return;
        }

        let dir = self.active_panel_dir();
        self.archive.extract_dir = dir.clone();
        self.set_status(format!("extracting {} archive(s)...", targets.len()));
        self.archive.extract_rx = Some(spawn_worker(move |tx| {
            let _ = tx.send(Self::extract_archives(&dir, &targets));
        }));
    }

    /// Report a finished extraction and show its result.
    pub(crate) fn pump_extract_progress(&mut self) {
        if self.archive.extract_rx.is_none() {
            return;
        }
        let summary = match pump_once(&mut self.archive.extract_rx) {
            Some(summary) => summary,
            None if self.archive.extract_rx.is_none() => {
                "extract failed: worker stopped unexpectedly".to_string()
            }
            None => return,
        };
        let dir = std::mem::take(&mut self.archive.extract_dir);
        self.refresh_panels_showing(&dir, None);
        self.set_status(summary);
    }

    /// Extract each archive into its own new folder under `dir`; returns the
    /// summary for the status line. Runs on a worker thread.
    fn extract_archives(dir: &Path, targets: &[PathBuf]) -> String {
        let mut ok_count = 0usize;
        let mut fail_count = 0usize;
        let mut first_error: Option<String> = None;
        for archive in targets {
            let base = Self::archive_base_name(archive);

            let mut out_dir = dir.join(&base);
            let mut n = 2usize;
            while out_dir.exists() {
                out_dir = dir.join(format!("{}-{}", base, n));
                n += 1;
            }

            match Self::extract_archive(archive, &out_dir) {
                Ok(()) => ok_count += 1,
                Err(e) => {
                    fail_count += 1;
                    first_error.get_or_insert_with(|| {
                        format!("{}: {e}", crate::util::classify::display_name(archive))
                    });
                    // Only succeeds if nothing was extracted.
                    let _ = fs::remove_dir(&out_dir);
                }
            }
        }

        if fail_count == 0 {
            format!("extracted {} archive(s)", ok_count)
        } else {
            format!(
                "extract finished: {} ok, {} failed: {}",
                ok_count,
                fail_count,
                first_error.unwrap_or_default()
            )
        }
    }

    pub(crate) fn update_archive_status(&mut self) {
        if self.archive.name.is_empty() {
            return;
        }

        let total = self.archive.total_bytes;
        let done = self.archive.done_bytes;
        let scanning = total == 0 && done == 0;
        let display_total = total.max(done).max(1);
        let percent = if total == 0 {
            0.0
        } else {
            (done.min(display_total) as f64 * 100.0) / display_total as f64
        };

        let bar = crate::util::format::progress_bar(percent, 20);

        let elapsed = self
            .archive
            .started_at
            .map(|t| t.elapsed().as_secs_f64())
            .unwrap_or(0.0)
            .max(0.001);
        let speed = done as f64 / elapsed;
        let speed_str = if speed > 0.0 {
            format!("{}/s", Self::format_size(speed as u64))
        } else {
            "-".to_string()
        };

        let eta = if speed > 0.0 && display_total > done {
            let eta_secs = ((display_total - done) as f64 / speed).round() as u64;
            Self::format_eta(eta_secs)
        } else {
            "-".to_string()
        };
        let total_label = if scanning {
            "?".to_string()
        } else {
            Self::format_size(display_total)
        };
        let scan_suffix = if scanning { " scanning size..." } else { "" };

        self.set_status(format!(
            "archive [{}] {:>3.0}% {}/{} {} eta {} {}{}",
            bar,
            percent,
            Self::format_size(done),
            total_label,
            speed_str,
            eta,
            self.archive.name,
            scan_suffix
        ));
    }

    /// `targets` as `zip` arguments relative to `cwd`. The `./` (which zip
    /// drops from stored names) keeps names like `-m` from being read as
    /// options: that one deletes the files it archives.
    fn zip_item_args(cwd: &Path, targets: &[PathBuf]) -> Vec<PathBuf> {
        targets
            .iter()
            .filter_map(|t| t.strip_prefix(cwd).ok())
            .filter(|rel| !rel.as_os_str().is_empty())
            .map(|rel| Path::new(".").join(rel))
            .collect()
    }

    pub(crate) fn start_archive_job(&mut self, archive_name: String, targets: Vec<PathBuf>) {
        let cwd = self.active_panel_dir();
        let items = Self::zip_item_args(&cwd, &targets);
        if items.is_empty() {
            self.set_status("nothing to archive");
            return;
        }

        self.archive.dir = cwd.clone();
        let archive_path = cwd.join(&archive_name);
        self.archive.total_bytes = 0;
        self.archive.done_bytes = 0;
        self.archive.started_at = Some(Instant::now());
        self.archive.name = archive_name.clone();
        self.update_archive_status();

        self.archive.rx = Some(spawn_worker(move |tx| {
            let total_bytes = targets
                .iter()
                .filter_map(|p| Self::compute_total_bytes(p).ok())
                .fold(0u64, |acc, v| acc.saturating_add(v));
            let _ = tx.send(ArchiveProgressMsg::TotalBytes(total_bytes));

            let mut cmd = Command::new("zip");
            cmd.arg("-qr")
                .arg(&archive_path)
                .args(&items)
                .current_dir(&cwd)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            // zip reports errors on stdout or stderr depending on the error.
            // Collect both in a file: a pipe nobody reads could fill and hang it.
            let log = tempfile::tempfile().ok();
            if let Some(log) = &log
                && let (Ok(out), Ok(err)) = (log.try_clone(), log.try_clone())
            {
                cmd.stdout(out).stderr(err);
            }

            match cmd.spawn() {
                Ok(mut child) => loop {
                    let done = fs::metadata(&archive_path).map(|m| m.len()).unwrap_or(0);
                    let _ = tx.send(ArchiveProgressMsg::Progress(done));
                    match child.try_wait() {
                        Ok(Some(status)) => {
                            if status.success() {
                                let _ =
                                    tx.send(ArchiveProgressMsg::Finished(Ok(archive_name.clone())));
                            } else {
                                let mut output = Vec::new();
                                if let Some(mut log) = log {
                                    let _ = log.rewind();
                                    let _ = log.read_to_end(&mut output);
                                }
                                let reason = first_message_line(&output)
                                    .unwrap_or_else(|| format!("zip failed ({status})"));
                                let _ = tx.send(ArchiveProgressMsg::Finished(Err(reason)));
                            }
                            break;
                        }
                        Ok(None) => {
                            thread::sleep(Duration::from_millis(120));
                        }
                        Err(e) => {
                            let _ = tx.send(ArchiveProgressMsg::Finished(Err(e.to_string())));
                            break;
                        }
                    }
                },
                Err(e) => {
                    let _ = tx.send(ArchiveProgressMsg::Finished(Err(e.to_string())));
                }
            }
        }));
    }

    pub(crate) fn pump_archive_progress(&mut self) {
        let mut finished: Option<Result<String, String>> = None;
        for msg in drain_channel(&mut self.archive.rx) {
            match msg {
                ArchiveProgressMsg::TotalBytes(total) => self.archive.total_bytes = total,
                ArchiveProgressMsg::Progress(done) => self.archive.done_bytes = done,
                ArchiveProgressMsg::Finished(result) => {
                    finished = Some(result);
                    self.archive.rx = None;
                }
            }
        }

        if let Some(result) = finished {
            self.archive.started_at = None;
            self.archive.total_bytes = 0;
            self.archive.done_bytes = 0;
            self.archive.name.clear();
            match result {
                Ok(name) => {
                    let dir = std::mem::take(&mut self.archive.dir);
                    self.refresh_panels_showing(&dir, Some(&name));
                    self.set_status(format!("archive created: {}", name));
                }
                Err(e) => {
                    self.set_status(format!("archive create failed: {}", e));
                }
            }
        } else if self.archive.rx.is_some() {
            self.update_archive_status();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zip_items_are_relative_and_never_options() {
        let cwd = Path::new("/d");
        let targets = ["/d/-m", "/d/sub/a.txt", "/other/x"].map(PathBuf::from);
        assert_eq!(
            App::zip_item_args(cwd, &targets),
            [PathBuf::from("./-m"), PathBuf::from("./sub/a.txt")]
        );
    }
}
