use crate::util::background::{drain_channel, pump_once, spawn_worker};
use std::{
    ffi::{OsStr, OsString},
    fs, io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use crossterm::{
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};

use crate::util::command::{CommandBuilder, JobOptions, run_job};
use crate::util::fsops::rename_noreplace;
use crate::{App, AppMode, ArchiveKind, ArchiveMount, ArchiveProgressMsg};

/// `archive` as an argument for `unzip`, which takes a file name as a wildcard
/// pattern: `a[1].zip` would open `a1.zip`. It takes the folder literally.
pub(crate) fn unzip_archive_arg(archive: &Path) -> OsString {
    let name = archive.file_name().unwrap_or_default().as_bytes();
    let mut pattern = Vec::with_capacity(name.len());
    for &byte in name {
        match byte {
            b'[' | b'*' | b'?' => pattern.extend([b'[', byte, b']']),
            b'\\' => pattern.extend(br"[\\]"),
            _ => pattern.push(byte),
        }
    }
    archive
        .with_file_name(OsStr::from_bytes(&pattern))
        .into_os_string()
}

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

        if self.archive.mount_rx.is_some() {
            self.set_status("still opening another archive");
            return false;
        }

        let mount_path = match self.create_archive_mount_path() {
            Ok(path) => path,
            Err(e) => {
                self.set_status(format!("failed to create archive mount directory: {e}"));
                return false;
            }
        };

        // On a worker thread: reading a big archive's index takes a while.
        let mount = ArchiveMount {
            archive_name: crate::util::classify::display_name(&archive_path),
            archive_path,
            mount_path,
            return_dir: self.active_panel_dir(),
        };
        self.set_status(format!("opening {}...", mount.archive_name));
        let tool = tool.to_string();
        let cancel = Arc::clone(&self.jobs_cancel);
        self.archive.mount_rx = Some(spawn_worker(move |tx| {
            // Captured: the TUI is on screen, so the tool must neither print
            // over it nor wait for a passphrase.
            let mut cmd = Command::new(&tool);
            cmd.arg(&mount.archive_path).arg(&mount.mount_path);
            let result = run_job(&mut cmd, JobOptions::default(), &cancel, &mut || {});
            match &result {
                Ok(()) => crate::util::cleanup::register_mount(&mount.mount_path),
                // remove_dir, never recursive: the tool may have mounted anyway.
                Err(_) => {
                    let _ = fs::remove_dir(&mount.mount_path);
                }
            }
            let result =
                result.map_err(|reason| format!("failed to mount archive with {tool}: {reason}"));
            let _ = tx.send((mount, result));
        }));
        true
    }

    /// Enter an archive once it is mounted, unless the user went on to
    /// something else.
    pub(crate) fn pump_archive_mount(&mut self) {
        let Some((mount, result)) = pump_once(&mut self.archive.mount_rx) else {
            return;
        };
        if let Err(reason) = result {
            self.set_status(reason);
            return;
        }
        let (mount_path, name) = (mount.mount_path.clone(), mount.archive_name.clone());
        let still_there =
            self.mode == AppMode::Browsing && self.active_panel_dir() == mount.return_dir;
        self.archive_mounts.push(mount);
        if still_there {
            self.clear_status();
            self.try_enter_dir_on_active_panel(mount_path);
        } else {
            self.set_status(format!("{name} is mounted: open it from the Remote tab"));
        }
    }

    pub(crate) fn preview_archive_contents(&mut self, archive_path: &PathBuf) -> bool {
        let archive_name = crate::util::classify::display_name(archive_path);

        let cmd = match Self::archive_kind(archive_path) {
            Some(ArchiveKind::Zip)
                if self.integration_enabled("zip") && Self::integration_probe("unzip").0 =>
            {
                let mut c = Command::new("unzip");
                c.arg("-l").arg(unzip_archive_arg(archive_path));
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
        if self.right_panel_active() {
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
        self.active_panel_state().marked_or_cursor_paths()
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

        let all_archives = targets.iter().all(|t| Self::is_supported_archive(t));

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

    /// Extract `archive` into the empty directory `out_dir`.
    fn extract_archive(
        archive: &PathBuf,
        out_dir: &PathBuf,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let mut cmd = match Self::archive_kind(archive) {
            Some(ArchiveKind::Zip) => {
                let mut c = Command::new("unzip");
                c.arg("-q")
                    .arg(unzip_archive_arg(archive))
                    .arg("-d")
                    .arg(out_dir);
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
        // unzip exits with 1 when it extracted everything but had warnings.
        let ok_code = matches!(Self::archive_kind(archive), Some(ArchiveKind::Zip)).then_some(1);
        let options = JobOptions {
            ok_code,
            ..Default::default()
        };
        run_job(&mut cmd, options, cancel, &mut || {})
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
        let cancel = Arc::clone(&self.jobs_cancel);
        self.archive.extract_rx = Some(spawn_worker(move |tx| {
            let _ = tx.send(Self::extract_archives(&dir, &targets, &cancel));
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
    fn extract_archives(dir: &Path, targets: &[PathBuf], cancel: &AtomicBool) -> String {
        let mut ok_count = 0usize;
        let mut fail_count = 0usize;
        let mut first_error: Option<String> = None;
        for archive in targets {
            let result = Self::extract_to_new_folder(dir, archive, cancel);
            if cancel.load(Ordering::Relaxed) {
                ok_count += usize::from(result.is_ok());
                return format!("extraction stopped: {ok_count} archive(s) extracted");
            }
            match result {
                Ok(()) => ok_count += 1,
                Err(e) => {
                    fail_count += 1;
                    first_error.get_or_insert_with(|| {
                        format!("{}: {e}", crate::util::classify::display_name(archive))
                    });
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

    /// Extract `archive` into a folder of its name under `dir`. The folder is
    /// hidden until the tool is done, so that an interrupted extraction isn't
    /// mistaken for a whole one. What a failing tool did extract is kept.
    fn extract_to_new_folder(
        dir: &Path,
        archive: &PathBuf,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let folder_error = |e: io::Error| format!("can't create folder: {e}");
        let staging = tempfile::Builder::new()
            .prefix(".sbrs_extract_")
            .tempdir_in(dir)
            .map_err(folder_error)?;
        let result = Self::extract_archive(archive, &staging.path().to_path_buf(), cancel);
        if result.is_err() {
            let empty = fs::read_dir(staging.path()).is_ok_and(|mut d| d.next().is_none());
            if empty || cancel.load(Ordering::Relaxed) {
                return result; // drops, and so removes, the folder
            }
        }
        let staging = staging.keep();
        let base = Self::archive_base_name(archive);
        let mut out_dir = dir.join(&base);
        let mut n = 2usize;
        loop {
            match rename_noreplace(&staging, &out_dir) {
                Ok(()) => return result,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    out_dir = dir.join(format!("{}-{}", base, n));
                    n += 1;
                }
                Err(e) => {
                    return Err(format!("extracted to {}: {e}", staging.display()));
                }
            }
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

    /// Pack `items` of `cwd` into the new file `archive`. Links are stored as
    /// links: what they lead to was not selected, and following them would
    /// leave dangling ones out. Returns zip's message if it had to skip items.
    fn create_zip(
        cwd: &Path,
        archive: &Path,
        items: &[PathBuf],
        cancel: &AtomicBool,
        on_progress: &mut dyn FnMut(u64),
    ) -> Result<Option<String>, String> {
        /// Size of a zip file without any entries.
        const EMPTY_ZIP_BYTES: u64 = 22;
        let archive_size = || fs::metadata(archive).map(|m| m.len()).unwrap_or(0);
        let mut cmd = Command::new("zip");
        cmd.arg("-qry").arg(archive).args(items).current_dir(cwd);
        // zip reports errors on stdout or stderr depending on the error.
        let options = JobOptions {
            errors_on_stdout: true,
            ..Default::default()
        };
        match run_job(&mut cmd, options, cancel, &mut || {
            on_progress(archive_size())
        }) {
            Ok(()) => Ok(None),
            // zip writes to a temporary file, so an archive under its final
            // name is finished, only without the items it couldn't read.
            Err(e) if archive_size() > EMPTY_ZIP_BYTES => Ok(Some(e)),
            Err(e) => {
                if archive_size() == EMPTY_ZIP_BYTES {
                    let _ = fs::remove_file(archive);
                }
                Err(e)
            }
        }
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

        let cancel = Arc::clone(&self.jobs_cancel);
        self.archive.rx = Some(spawn_worker(move |tx| {
            let total_bytes = targets
                .iter()
                .filter_map(|p| Self::compute_total_bytes(p).ok())
                .fold(0u64, |acc, v| acc.saturating_add(v));
            let _ = tx.send(ArchiveProgressMsg::TotalBytes(total_bytes));

            let result = Self::create_zip(&cwd, &archive_path, &items, &cancel, &mut |done| {
                let _ = tx.send(ArchiveProgressMsg::Progress(done));
            });
            let result = result.map(|skipped| (archive_name, skipped));
            let _ = tx.send(ArchiveProgressMsg::Finished(result));
        }));
    }

    pub(crate) fn pump_archive_progress(&mut self) {
        let mut finished: Option<Result<_, String>> = None;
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
                Ok((name, skipped)) => {
                    let dir = std::mem::take(&mut self.archive.dir);
                    self.refresh_panels_showing(&dir, Some(&name));
                    self.set_status(match skipped {
                        None => format!("archive created: {name}"),
                        Some(e) => format!("{name} is incomplete, items were skipped: {e}"),
                    });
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
    fn zip_stores_links_and_tells_about_skipped_items() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        if !Command::new("zip")
            .arg("-v")
            .output()
            .is_ok_and(|o| o.status.success())
        {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        fs::create_dir_all(dir.join("d")).unwrap();
        fs::write(dir.join("outside-secret"), "x").unwrap();
        fs::write(dir.join("d/ok"), "x").unwrap();
        symlink("nowhere", dir.join("d/dangling")).unwrap();
        symlink("../outside-secret", dir.join("d/link")).unwrap();
        let zip = |name: &str, item: &str| {
            let go = AtomicBool::new(false);
            App::create_zip(dir, &dir.join(name), &[item.into()], &go, &mut |_| {})
        };
        assert_eq!(zip("a.zip", "./d"), Ok(None));
        let raw = fs::read(dir.join("a.zip")).unwrap();
        let has = |text: &str| raw.windows(text.len()).any(|w| w == text.as_bytes());
        assert!(has("d/dangling") && has("d/link") && has("../outside-secret"));

        let locked = dir.join("d/locked");
        fs::write(&locked, "x").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::File::open(&locked).is_ok() {
            return; // running as root
        }
        assert!(matches!(zip("b.zip", "./d"), Ok(Some(_))));
        assert!(dir.join("b.zip").exists());
        assert!(zip("c.zip", "./d/locked").is_err());
        assert!(!dir.join("c.zip").exists());
    }

    #[test]
    fn extraction_gets_its_name_when_done_and_leaves_nothing_when_stopped() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join("f"), "x").unwrap();
        let mut tar = Command::new("tar");
        tar.args(["-cf", "a.tar", "f"]).current_dir(dir);
        assert!(tar.status().unwrap().success());
        fs::write(dir.join("bad.tar"), "not a tar file").unwrap();
        fs::create_dir(dir.join("a")).unwrap();
        let extract = |name: &str, stop: bool| {
            App::extract_to_new_folder(dir, &dir.join(name), &AtomicBool::new(stop))
        };
        extract("a.tar", false).unwrap();
        assert_eq!(fs::read_to_string(dir.join("a-2/f")).unwrap(), "x");
        let entries = || fs::read_dir(dir).unwrap().count();
        let before = entries();
        assert!(extract("bad.tar", false).is_err());
        assert_eq!(entries(), before);
        // A tool that is already done when asked to stop has succeeded.
        if extract("a.tar", true).is_err() {
            assert_eq!(entries(), before);
        }
    }

    #[test]
    fn unzip_opens_the_archive_of_exactly_that_name() {
        let has = |tool: &str| {
            let out = Command::new(tool).arg("-v").output();
            out.is_ok_and(|o| o.status.success())
        };
        if !has("zip") || !has("unzip") {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        // Brackets in the folder's name must not be escaped.
        let dir = tmp.path().join("d[1]");
        fs::create_dir(&dir).unwrap();
        let archives = [
            "a[1].zip",
            "a1.zip",
            "b*.zip",
            "bb.zip",
            "c?.zip",
            "cc.zip",
            r"d\e.zip",
            r"f\[1].zip",
        ];
        for name in archives {
            // Each holds its own name. zip gets a plain one: it has rules too.
            fs::write(dir.join("f"), name).unwrap();
            let mut zip = Command::new("zip");
            zip.args(["-q", "tmp.zip", "f"]).current_dir(&dir);
            assert!(zip.status().unwrap().success());
            fs::rename(dir.join("tmp.zip"), dir.join(name)).unwrap();
        }
        for name in archives {
            let out = tempfile::tempdir().unwrap();
            let go = AtomicBool::new(false);
            App::extract_archive(&dir.join(name), &out.path().to_path_buf(), &go).unwrap();
            assert_eq!(fs::read_to_string(out.path().join("f")).unwrap(), name);
        }
    }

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
