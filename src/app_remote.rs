use std::{
    collections::HashSet,
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::TryRecvError,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

use ratatui::layout::Rect;

use crate::ui;
use crate::util::background::{drain_channel, pump_once, spawn_worker};
use crate::util::command::{CommandBuilder, detach_from_tty, first_message_line};
use crate::util::format::wrap_words;
use crate::util::tui::{self, ResumeMode};
use crate::{
    App, AppMode, PathFilterMode, RemoteEntry, RemoteMountError, RemoteMountJob, RemoteMountMsg,
    SshHost, SshMount,
};

/// How long a background connection may take. rclone itself waits up to a
/// minute for its daemon.
const REMOTE_MOUNT_TIMEOUT: Duration = Duration::from_secs(75);

/// The command mounting `mount`; unless `interactive`, one that fails instead
/// of asking anything. ssh logs its errors to `log`, as sshfs discards them.
fn remote_mount_command(mount: &SshMount, interactive: bool, log: &Path) -> Command {
    let is_ssh = mount.is_ssh;
    let mut cmd = Command::new(if is_ssh { "sshfs" } else { "rclone" });
    // The alias, not the parsed host name: ssh then applies everything
    // configured for the host (user, port, keys, jump hosts, ...).
    let remote = format!("{}:", mount.host_alias);
    if is_ssh {
        let log = log
            .to_string_lossy()
            .replace('\\', "\\\\")
            .replace(' ', "\\ ");
        cmd.args(["-o", &format!("ssh_command=ssh -E {log}")]);
        // Give up on a dead connection instead of blocking every access to it.
        cmd.args(["-o", "ServerAliveInterval=15"]);
        if !interactive {
            cmd.args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=15"]);
        }
        cmd.arg(remote).arg(&mount.mount_path);
    } else {
        cmd.arg("mount").arg(remote).arg(&mount.mount_path);
        cmd.args(["--daemon", "--vfs-cache-mode", "writes"]);
        if !interactive {
            cmd.arg("--ask-password=false");
        }
    }
    cmd
}

/// Run a mount command that puts itself in the background when ready.
/// Its output is added to `log`, a file rather than a pipe because the process
/// left behind keeps it open.
fn run_mount_tool(
    mut cmd: Command,
    log: &Path,
    cancel: &AtomicBool,
) -> Result<(), RemoteMountError> {
    let failed = |e: io::Error| RemoteMountError::Failed(e.to_string());
    let log_file = fs::OpenOptions::new()
        .append(true)
        .open(log)
        .map_err(failed)?;
    detach_from_tty(&mut cmd);
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log_file)
        .spawn()
        .map_err(failed)?;
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(failed)? {
            break status;
        }
        let cancelled = cancel.load(Ordering::Relaxed);
        if cancelled || started.elapsed() > REMOTE_MOUNT_TIMEOUT {
            // The whole group (see `detach_from_tty`): sshfs runs ssh.
            unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
            let _ = child.wait();
            let reason = if cancelled { "cancelled" } else { "timed out" };
            return Err(RemoteMountError::Failed(reason.to_string()));
        }
        thread::sleep(Duration::from_millis(50));
    };
    if status.success() {
        return Ok(());
    }
    let output = fs::read(log).unwrap_or_default();
    Err(mount_error(&output).unwrap_or_else(|| RemoteMountError::Failed(status.to_string())))
}

/// Run `f` with an empty log file that is deleted afterwards.
fn with_mount_log<T>(f: impl FnOnce(&Path) -> T) -> io::Result<T> {
    let log = crate::util::tmp::private_file("sbrs_mount_", ".log")?;
    let result = f(&log);
    let _ = fs::remove_file(&log);
    Ok(result)
}

/// Interpret what a failed mount command printed.
fn mount_error(output: &[u8]) -> Option<RemoteMountError> {
    let text = String::from_utf8_lossy(output);
    let login_needed = ["Permission denied (", "Host key verification failed"]
        .iter()
        .any(|m| text.contains(m));
    if login_needed {
        return Some(RemoteMountError::LoginNeeded);
    }
    let errors: Vec<&str> = text
        .lines()
        .filter(|l| !l.starts_with("Warning:"))
        .collect();
    first_message_line(errors.join("\n").as_bytes()).map(RemoteMountError::Failed)
}

/// `dir`, or what is left of its path if it was removed meanwhile.
fn nearest_readable_dir(dir: &Path) -> PathBuf {
    // Such a folder may be fine, but slow to answer.
    let usable = |d: &&Path| crate::util::mounts::may_wait_for_server(d) || fs::read_dir(d).is_ok();
    dir.ancestors()
        .find(usable)
        .unwrap_or(Path::new("/"))
        .to_path_buf()
}

/// Where rclone describes the files in its cache, or None if it can't tell.
fn rclone_cache_meta_dir() -> Option<&'static Path> {
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let mut cmd = Command::new("rclone");
        cmd.args(["config", "paths"]);
        let out = crate::util::command::output_with_timeout(cmd, Duration::from_secs(5)).ok()?;
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .find_map(|line| line.strip_prefix("Cache dir:"))
            .map(|dir| Path::new(dir.trim()).join("vfsMeta"))
    })
    .as_deref()
}

/// How many files changed after `since` rclone has not uploaded yet, going by
/// the descriptions below `meta_dir`. Its remote control would tell too, but
/// doesn't work together with `--daemon`.
fn pending_uploads(meta_dir: &Path, since: SystemTime) -> usize {
    let Ok(entries) = fs::read_dir(meta_dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.metadata() {
            Ok(meta) if meta.is_dir() => pending_uploads(&entry.path(), since),
            Ok(meta) if meta.is_file() && meta.modified().is_ok_and(|t| t >= since) => {
                let dirty = fs::read(entry.path())
                    .ok()
                    .and_then(|raw| serde_json::from_slice::<serde_json::Value>(&raw).ok())
                    .is_some_and(|meta| meta["Dirty"] == true);
                usize::from(dirty)
            }
            _ => 0,
        })
        .sum()
}

/// Whether a file system is mounted at `path`.
fn is_mounted(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::metadata(path), path.parent().map(fs::metadata)) {
        (Ok(dir), Some(Ok(parent))) => dir.dev() != parent.dev(),
        // A mount whose connection broke can't be read.
        (Err(e), _) => e.kind() != io::ErrorKind::NotFound,
        _ => false,
    }
}

/// Wait until the mount answers. Reading its top folder here means a slow
/// server delays this thread and not the UI.
fn check_mount(path: &Path, cancel: &AtomicBool) -> Result<(), RemoteMountError> {
    let started = Instant::now();
    while !is_mounted(path) {
        if cancel.load(Ordering::Relaxed) || started.elapsed() > Duration::from_secs(5) {
            return Err(RemoteMountError::Failed("nothing was mounted".to_string()));
        }
        thread::sleep(Duration::from_millis(100));
    }
    let entries = fs::read_dir(path).map_err(|e| RemoteMountError::Failed(e.to_string()))?;
    for entry in entries.flatten() {
        let _ = entry.metadata();
    }
    Ok(())
}

fn discard_mount_dir(path: &Path) {
    crate::util::cleanup::unregister_mount(path);
    let _ = fs::remove_dir(path);
}

/// Ask the host itself for its distro; only its home folder is mounted.
fn ssh_remote_os_icon(alias: &str) -> Option<(&'static str, (u8, u8, u8))> {
    let mut cmd = Command::new("ssh");
    detach_from_tty(&mut cmd);
    let output = cmd
        .args(["-o", "ConnectTimeout=5", "-o", "BatchMode=yes"])
        .args([alias, "cat", "/etc/os-release"])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    ui::icons::os_nerd_icon_from_os_release_content(&String::from_utf8_lossy(&output.stdout))
}

impl App {
    pub(crate) fn parse_ssh_config() -> Vec<SshHost> {
        let config_path = match env::var("HOME") {
            Ok(h) => PathBuf::from(h).join(".ssh/config"),
            Err(_) => return Vec::new(),
        };
        let content = match fs::read_to_string(&config_path) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let mut hosts: Vec<SshHost> = Vec::new();
        let mut current: Option<SshHost> = None;
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let sep = trimmed.find(|c: char| c.is_ascii_whitespace() || c == '=');
            let (raw_key, raw_val) = match sep {
                Some(pos) => (
                    &trimmed[..pos],
                    trimmed[pos + 1..]
                        .trim_start_matches(|c: char| c == '=' || c.is_ascii_whitespace()),
                ),
                None => (trimmed, ""),
            };
            let key = raw_key.to_lowercase();
            let val = raw_val.to_string();
            if key == "host" || key == "match" {
                if let Some(h) = current.take()
                    && !h.alias.contains('*')
                    && !h.alias.contains('?')
                {
                    hosts.push(h);
                }
                if key == "host"
                    && let Some(alias) = val
                        .split_whitespace()
                        .find(|s| !s.contains('*') && !s.contains('?'))
                        .map(|s| s.to_string())
                {
                    current = Some(SshHost {
                        hostname: alias.clone(),
                        alias,
                        user: None,
                        port: None,
                    });
                }
            } else if let Some(ref mut h) = current {
                match key.as_str() {
                    "hostname" => h.hostname = val,
                    "user" => h.user = Some(val),
                    "port" => h.port = val.parse().ok(),
                    _ => {}
                }
            }
        }
        if let Some(h) = current
            && !h.alias.contains('*')
            && !h.alias.contains('?')
        {
            hosts.push(h);
        }
        hosts
    }

    pub(crate) fn parse_rclone_remotes() -> Vec<RemoteEntry> {
        let mut cmd = Command::new("rclone");
        // Never ask for the config password over the TUI.
        cmd.args(["listremotes", "--long", "--ask-password=false"]);
        let out = match crate::util::command::output_with_timeout(cmd, Duration::from_secs(20)) {
            Ok(o) if o.status.success() => o,
            _ => return Vec::new(),
        };
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| {
                // format: "name:   type"
                let mut parts = line.splitn(2, ':');
                let name = parts.next()?.trim().to_string();
                let rtype = parts.next().unwrap_or("").trim().to_string();
                if name.is_empty() {
                    return None;
                }
                Some(RemoteEntry::Rclone { name, rtype })
            })
            .collect()
    }

    pub(crate) fn parse_local_mount_dirs() -> Vec<RemoteEntry> {
        let user = env::var("USER").unwrap_or_default();
        let uid = uzers::get_current_uid();
        let candidates: Vec<(&str, PathBuf)> = vec![
            ("media", PathBuf::from(format!("/media/{}", user))),
            ("run-media", PathBuf::from(format!("/run/media/{}", user))),
            ("mnt", PathBuf::from("/mnt")),
            ("gvfs", PathBuf::from(format!("/run/user/{}/gvfs", uid))),
        ];

        let mut seen: HashSet<PathBuf> = HashSet::new();
        let mut mounts: Vec<RemoteEntry> = Vec::new();

        for (source, root) in candidates {
            let entries = match fs::read_dir(&root) {
                Ok(rd) => rd,
                Err(_) => continue,
            };

            for entry in entries.flatten() {
                let path = entry.path();
                if !crate::util::mounts::is_dir_or_slow(&path) || !seen.insert(path.clone()) {
                    continue;
                }

                let child_name = crate::util::classify::entry_name(&entry);
                let name = format!("{}:{}", source, child_name);
                mounts.push(RemoteEntry::LocalMount {
                    name,
                    mount_path: path,
                    source: source.to_string(),
                });
            }
        }

        mounts.sort_by(|a, b| a.alias().cmp(b.alias()));
        mounts
    }

    /// List the remotes, those of rclone as known so far.
    pub(crate) fn refresh_remote_entries(&mut self) {
        self.request_rclone_remotes();
        self.collect_remote_entries();
    }

    /// Ask rclone for its remotes anew. That may take a while (or for good, with
    /// a `password_command` that hangs), so it runs on a worker thread.
    pub(crate) fn request_rclone_remotes(&mut self) {
        if self.integration_active("rclone") && self.remote.rclone_rx.is_none() {
            self.remote.rclone_rx = Some(spawn_worker(|tx| {
                let _ = tx.send(App::parse_rclone_remotes());
            }));
        }
    }

    pub(crate) fn pump_rclone_remotes(&mut self) {
        let Some(remotes) = pump_once(&mut self.remote.rclone_rx) else {
            return;
        };
        self.remote.rclone = remotes;
        self.collect_remote_entries();
    }

    /// Also lists them in the sidebar of the places view, if they belong there.
    pub(crate) fn collect_remote_entries(&mut self) {
        let has_sshfs = self.integration_active("sshfs");
        let has_rclone = self.integration_active("rclone");
        let mut entries: Vec<RemoteEntry> = Vec::new();
        if has_sshfs {
            entries.extend(App::parse_ssh_config().into_iter().map(RemoteEntry::Ssh));
        }
        if has_rclone {
            entries.extend(self.remote.rclone.iter().cloned());
        }
        entries.extend(
            self.archive_mounts
                .iter()
                .map(|m| RemoteEntry::ArchiveMount {
                    archive_name: m.archive_name.clone(),
                    mount_path: m.mount_path.clone(),
                }),
        );
        entries.extend(App::parse_local_mount_dirs());
        // What is in use comes first, else in the order of the config files.
        entries.sort_by_key(|entry| !self.is_remote_mounted(entry));
        // Rows may shift: keep the same one selected.
        let same = |a: &RemoteEntry, b: &RemoteEntry| {
            std::mem::discriminant(a) == std::mem::discriminant(b) && a.alias() == b.alias()
        };
        if let Some(selected) = self.remote.entries.get(self.remote.picker_selection)
            && let Some(row) = entries.iter().position(|e| same(e, selected))
        {
            self.remote.picker_selection = row;
        }
        self.remote.entries = entries;
        if self.remote.entries.is_empty() {
            self.remote.picker_selection = 0;
        } else {
            self.remote.picker_selection = self
                .remote
                .picker_selection
                .min(self.remote.entries.len() - 1);
        }
        self.list_places();
    }

    pub(crate) fn current_remote_mount(&self) -> Option<&SshMount> {
        self.remote_mount_for_path(&self.left.dir)
    }

    pub(crate) fn current_header_identity(&self, local_user: &str, local_host: &str) -> String {
        self.current_remote_mount()
            .map(|mount| mount.remote_label.clone())
            .unwrap_or_else(|| format!("{}@{}", local_user, local_host))
    }

    pub(crate) fn current_dir_display_path(&self) -> String {
        self.display_path_for(&self.left.dir)
    }

    pub(crate) fn path_filter_suffix_text(&self) -> Option<String> {
        let filter = self.left.folder_filter.as_ref()?;
        let suffix = match filter.mode {
            PathFilterMode::Prefix => format!("^{}", filter.pattern),
            PathFilterMode::Suffix => format!("{}$", filter.pattern),
            PathFilterMode::Contains => format!("~{}", filter.pattern),
        };
        Some(suffix)
    }

    pub(crate) fn path_with_filter_suffix(base: String, suffix: Option<String>) -> String {
        let Some(suffix) = suffix else {
            return base;
        };

        if base == "/" {
            format!("/{}", suffix)
        } else {
            format!("{}/{}", base, suffix)
        }
    }

    pub(crate) fn current_dir_display_path_with_filter(&self) -> String {
        Self::path_with_filter_suffix(
            self.current_dir_display_path(),
            self.path_filter_suffix_text(),
        )
    }

    pub(crate) fn current_path_edit_value(&self) -> String {
        let base = self.left.dir.to_string_lossy().into_owned();
        Self::path_with_filter_suffix(base, self.path_filter_suffix_text())
    }

    /// Whether the files of `entry` can be reached right now.
    pub(crate) fn is_remote_mounted(&self, entry: &RemoteEntry) -> bool {
        self.remote_mount_path(entry).is_some()
    }

    /// The folder with the files of `entry`, if it is mounted.
    pub(crate) fn remote_mount_path<'a>(&'a self, entry: &'a RemoteEntry) -> Option<&'a Path> {
        match entry {
            RemoteEntry::ArchiveMount { mount_path, .. }
            | RemoteEntry::LocalMount { mount_path, .. } => Some(mount_path),
            _ => {
                let mut mounts = self.remote.ssh_mounts.iter();
                mounts
                    .find(|m| m.is_of(entry))
                    .map(|m| m.mount_path.as_path())
            }
        }
    }

    pub(crate) fn is_remote_connecting(&self, entry: &RemoteEntry) -> bool {
        (self.remote.job.as_ref()).is_some_and(|job| job.mount.is_of(entry))
    }

    /// The shortcuts of the picker: those that work on the selected row.
    pub(crate) fn remote_picker_keys(&self) -> Vec<(&'static str, &'static str)> {
        let mut keys = vec![("↑↓", "navigate")];
        if let Some(entry) = self.remote.entries.get(self.remote.picker_selection) {
            let mounted = self.is_remote_mounted(entry);
            let connecting = self.is_remote_connecting(entry);
            if !connecting {
                keys.push(("Enter", if mounted { "open" } else { "mount" }));
            }
            if matches!(entry, RemoteEntry::Ssh(_)) {
                keys.push(("s", "ssh shell"));
            }
            if connecting {
                keys.push(("u", "cancel"));
            } else if mounted && !matches!(entry, RemoteEntry::LocalMount { .. }) {
                keys.push(("u", "unmount"));
            }
        }
        keys.extend([("Tab", "switch tabs"), ("Esc", "close")]);
        keys
    }

    /// How the picker is laid out below `anchor`, and the lines of the message
    /// about a remote that could not be mounted.
    pub(crate) fn remote_picker_layout(
        &self,
        anchor: Rect,
    ) -> (ui::panels::ListLayout, Vec<String>) {
        let note = self
            .remote
            .failed
            .as_ref()
            .map_or(Vec::new(), |(entry, e)| {
                wrap_words(
                    &format!("Could not mount {}: {e}", entry.alias()),
                    anchor.width.saturating_sub(4) as usize,
                    4,
                )
            });
        let note_height = if note.is_empty() { 0 } else { 1 + note.len() };
        let layout = ui::panels::ssh_picker_layout(
            anchor,
            1 + self.remote.entries.len().max(1),
            self.remote.picker_selection,
            note_height,
        );
        (layout, note)
    }

    /// Say that `entry` could not be mounted: in the picker if it is still
    /// open, so that another try is at hand.
    fn remote_failed(&mut self, entry: RemoteEntry, reason: String) {
        if self.mode == AppMode::SshPicker {
            self.clear_status();
        } else {
            self.set_status(format!("failed to mount {}: {reason}", entry.alias()));
        }
        self.remote.failed = Some((entry, reason));
    }

    /// Open `entry`, connecting first if needed. Returns whether the terminal
    /// was handed out and needs a full repaint.
    pub(crate) fn open_remote_entry(&mut self, entry: &RemoteEntry) -> bool {
        match entry {
            RemoteEntry::Ssh(_) | RemoteEntry::Rclone { .. } => {
                self.open_remote(entry).unwrap_or_else(|e| {
                    self.set_status(format!("failed to mount {}: {e}", entry.alias()));
                    false
                })
            }
            RemoteEntry::ArchiveMount { mount_path, .. }
            | RemoteEntry::LocalMount { mount_path, .. } => {
                self.mode = AppMode::Browsing;
                if crate::util::mounts::is_dir_or_slow(mount_path) {
                    self.try_enter_dir_on_active_panel(mount_path.clone());
                } else {
                    self.set_status(format!("mount not available: {}", entry.alias()));
                }
                false
            }
        }
    }

    /// Open the mount of an SSH host or rclone remote, connecting first if
    /// needed. Connecting runs in the background without prompts, while the
    /// picker stays open; see [`Self::pump_remote_mount`] for how it ends. Returns whether the
    /// terminal was handed out and needs a full repaint.
    fn open_remote(&mut self, entry: &RemoteEntry) -> io::Result<bool> {
        let alias = entry.alias().to_string();
        let return_dir = self.active_panel_dir();
        if let Some(mount) = self.remote.ssh_mounts.iter_mut().find(|m| m.is_of(entry)) {
            if !return_dir.starts_with(&mount.mount_path) {
                mount.return_dir = return_dir;
            }
            let mount_path = mount.mount_path.clone();
            self.close_tabbed_overlay();
            self.try_enter_dir_on_active_panel(mount_path);
            return Ok(false);
        }
        if let Some(job) = &self.remote.job {
            let busy = job.mount.host_alias.clone();
            self.set_status(format!("still connecting to {busy}, u on its row cancels"));
            return Ok(false);
        }

        self.remote.failed = None;
        let (is_ssh, remote_label, remote_root) = match entry {
            RemoteEntry::Ssh(host) => (
                true,
                match &host.user {
                    Some(user) => format!("{}@{}", user, host.hostname),
                    None => host.hostname.clone(),
                },
                "~",
            ),
            _ => (false, alias.clone(), "/"),
        };
        let mount_path = crate::util::tmp::private_dir("sbrs_remote_")?;
        // From here on every way out of sb unmounts it.
        crate::util::cleanup::register_mount(&mount_path);
        let mount = SshMount {
            is_ssh,
            host_alias: alias,
            mount_path,
            mounted_at: SystemTime::now(),
            return_dir,
            remote_label,
            remote_root: remote_root.to_string(),
            remote_os_icon: None,
        };
        let login_needed = self.remote.login_needed.take();
        if login_needed.is_some_and(|needed| mount.is_of(&needed)) {
            self.login_to_remote(mount, entry.clone())?;
            return Ok(true);
        }
        self.start_remote_job(mount, entry.clone(), false);
        Ok(false)
    }

    /// Mount (unless `already_mounted`) and check the mount on a worker thread.
    fn start_remote_job(&mut self, mount: SshMount, entry: RemoteEntry, already_mounted: bool) {
        self.set_status(format!("connecting to {}...", mount.host_alias));
        let cancel = Arc::new(AtomicBool::new(false));
        let icon_color = ui::theme::theme_spec(self.active_theme).icon_os;
        let target = mount.clone();
        let worker_cancel = Arc::clone(&cancel);
        let rx = spawn_worker(move |tx| {
            let path = target.mount_path.clone();
            let mounting = if already_mounted {
                Ok(())
            } else {
                with_mount_log(|log| {
                    let cmd = remote_mount_command(&target, false, log);
                    run_mount_tool(cmd, log, &worker_cancel)
                })
                .unwrap_or_else(|e| Err(RemoteMountError::Failed(e.to_string())))
            };
            let result = mounting.and_then(|()| check_mount(&path, &worker_cancel));
            let mounted = result.is_ok();
            if !mounted && is_mounted(&path) {
                let _ = CommandBuilder::unmount_archive(&path);
            }
            let _ = tx.send(RemoteMountMsg::Finished(result));
            if mounted {
                let icon = ui::icons::remote_os_nerd_icon(&path).or_else(|| {
                    target
                        .is_ssh
                        .then(|| ssh_remote_os_icon(&target.host_alias))
                        .flatten()
                });
                if let Some((glyph, _)) = icon {
                    let _ = tx.send(RemoteMountMsg::OsIcon(path, (glyph, icon_color)));
                }
            }
        });
        self.remote.job = Some(RemoteMountJob {
            mount,
            entry,
            cancel,
            rx,
        });
    }

    /// Mount on the plain terminal, where ssh can ask for a password or about
    /// an unknown host key.
    fn login_to_remote(&mut self, mount: SshMount, entry: RemoteEntry) -> io::Result<()> {
        // Not println!, which panics if the terminal is closed meanwhile.
        let say = |text: &str| {
            let _ = io::stdout().write_all(text.as_bytes());
            let _ = io::stdout().flush();
        };
        let result = {
            let _tui = tui::suspend(ResumeMode::Plain)?;
            say(&format!("Connecting to {}...\n", mount.host_alias));
            let result = with_mount_log(|log| {
                let result = match remote_mount_command(&mount, true, log).status() {
                    Ok(status) if status.success() => Ok(()),
                    Ok(_) => Err("login failed".to_string()),
                    Err(e) => Err(e.to_string()),
                };
                if result.is_err() {
                    say(&fs::read_to_string(log).unwrap_or_default());
                }
                result
            })
            .unwrap_or_else(|e| Err(e.to_string()));
            if let Err(e) = &result {
                // Let the explanation be read before the TUI covers it.
                say(&format!("\n{e}\nPress Enter to return to shell buddy...\n"));
                let _ = io::stdin().read_line(&mut String::new());
            }
            result
        };
        match result {
            Ok(()) => self.start_remote_job(mount, entry, true),
            Err(e) => {
                discard_mount_dir(&mount.mount_path);
                self.remote_failed(entry, e);
            }
        }
        Ok(())
    }

    /// Handle a finished background connection. The user may have moved on in
    /// the meantime, so the panel and the terminal are only taken over when
    /// they are still where they started it. Returns whether the terminal was
    /// handed out, also by something else before, and needs a full repaint.
    pub(crate) fn pump_remote_mount(&mut self) -> io::Result<bool> {
        if std::mem::take(&mut self.remote.needs_repaint) {
            return Ok(true);
        }
        for msg in drain_channel(&mut self.remote.icon_rx) {
            if let RemoteMountMsg::OsIcon(path, icon) = msg
                && let Some(m) = self
                    .remote
                    .ssh_mounts
                    .iter_mut()
                    .find(|m| m.mount_path == path)
            {
                m.remote_os_icon = Some(icon);
            }
        }

        let Some(job) = &self.remote.job else {
            return Ok(false);
        };
        let result = match job.rx.try_recv() {
            Ok(RemoteMountMsg::Finished(result)) => result,
            Ok(RemoteMountMsg::OsIcon(..)) | Err(TryRecvError::Empty) => return Ok(false),
            Err(TryRecvError::Disconnected) => Err(RemoteMountError::Failed(
                "worker stopped unexpectedly".to_string(),
            )),
        };
        let Some(job) = self.remote.job.take() else {
            return Ok(false);
        };
        let alias = job.mount.host_alias.clone();
        let user_waits = matches!(self.mode, AppMode::Browsing | AppMode::SshPicker)
            && self.active_panel_dir() == job.mount.return_dir;
        match result {
            Ok(()) => {
                let path = job.mount.mount_path.clone();
                self.remote.ssh_mounts.push(job.mount);
                self.collect_remote_entries();
                self.remote.icon_rx = Some(job.rx);
                if user_waits {
                    self.clear_status();
                    self.close_tabbed_overlay();
                    self.try_enter_dir_on_active_panel(path);
                } else {
                    self.set_status(format!("mounted {alias}, open it with S"));
                }
            }
            Err(RemoteMountError::LoginNeeded) if user_waits => {
                self.login_to_remote(job.mount, job.entry)?;
                return Ok(true);
            }
            Err(RemoteMountError::LoginNeeded) => {
                discard_mount_dir(&job.mount.mount_path);
                self.set_status(format!("{alias} asks for a login, open it again with S"));
                self.remote.login_needed = Some(job.entry);
            }
            Err(RemoteMountError::Failed(e)) => {
                discard_mount_dir(&job.mount.mount_path);
                self.remote_failed(job.entry, e);
            }
        }
        Ok(false)
    }

    /// Stop connecting, if that is under way, and undo what it did.
    fn cancel_remote_job(&mut self) {
        let Some(job) = self.remote.job.take() else {
            return;
        };
        job.cancel.store(true, Ordering::Relaxed);
        // It normally stops at once; a server that hangs is left behind.
        let _ = job.rx.recv_timeout(Duration::from_secs(1));
        if is_mounted(&job.mount.mount_path) {
            let _ = CommandBuilder::unmount_archive(&job.mount.mount_path);
        }
        discard_mount_dir(&job.mount.mount_path);
    }

    /// Go back from the top folder of a mount to where it was opened. The
    /// mount stays, shown as mounted in the S picker.
    pub(crate) fn try_leave_ssh_mount(&mut self) -> bool {
        let dir = self.active_panel_dir();
        let Some(mount) = self.remote.ssh_mounts.iter().find(|m| m.mount_path == dir) else {
            return false;
        };
        let return_dir = nearest_readable_dir(&mount.return_dir);
        self.try_enter_dir_on_active_panel(return_dir);
        true
    }

    /// Files written to rclone mounts that exist only in rclone's cache so far.
    fn pending_rclone_uploads(&self, is_wanted: impl Fn(&SshMount) -> bool) -> usize {
        let mounts = self.remote.ssh_mounts.iter();
        let since = mounts
            .filter(|m| !m.is_ssh && is_wanted(m))
            .map(|m| m.mounted_at)
            .min();
        since
            .zip(rclone_cache_meta_dir())
            .map_or(0, |(since, dir)| pending_uploads(dir, since))
    }

    /// Before the mounts go away on exit, let rclone finish uploading: it
    /// starts seconds after a file was written, and stops when unmounted. The
    /// user can skip this; a signal to quit does as well.
    fn wait_for_uploads(&self) {
        use crossterm::{cursor::MoveTo, event, execute, style::Print, terminal};
        let mut shown = 0;
        loop {
            let pending = self.pending_rclone_uploads(|_| true);
            if pending == 0 || crate::util::signals::quit_requested() {
                return;
            }
            if pending != shown {
                shown = pending;
                let _ = execute!(
                    io::stdout(),
                    terminal::Clear(terminal::ClearType::All),
                    MoveTo(0, 0),
                    Print(format!("Uploading {pending} file(s) to the remote...")),
                    MoveTo(0, 2),
                    Print("q: quit now. They stay in rclone's cache and are"),
                    MoveTo(0, 3),
                    Print("uploaded when you open the remote again."),
                );
            }
            match crate::util::signals::poll_event(Duration::from_millis(300)) {
                Ok(false) => {}
                Ok(true) => {
                    if let Ok(event::Event::Key(key)) = event::read()
                        && matches!(key.code, event::KeyCode::Char('q') | event::KeyCode::Esc)
                    {
                        return;
                    }
                }
                Err(_) => return,
            }
        }
    }

    pub(crate) fn cleanup_ssh_mounts(&mut self) {
        self.cancel_remote_job();
        // If current_dir is inside any ssh mount, set it to the return dir first
        // so the shell cd integration lands on a local path
        for idx in 0..self.remote.ssh_mounts.len() {
            let mount = &self.remote.ssh_mounts[idx];
            let path = mount.mount_path.clone();
            let back = nearest_readable_dir(&mount.return_dir);
            self.leave_mount_dirs(&path, &back);
        }
        self.wait_for_uploads();
        while let Some(mount) = self.remote.ssh_mounts.pop() {
            crate::util::cleanup::unregister_mount(&mount.mount_path);
            // Best-effort unmount via fusermount/umount fallback variants; proceed regardless.
            let _ = CommandBuilder::unmount_archive(&mount.mount_path);
            let _ = fs::remove_dir(&mount.mount_path);
        }
    }

    /// Also cancels a connection still being made.
    pub(crate) fn unmount_remote(&mut self, entry: &RemoteEntry) -> io::Result<()> {
        if self
            .remote
            .job
            .as_ref()
            .is_some_and(|job| job.mount.is_of(entry))
        {
            self.cancel_remote_job();
            return Ok(());
        }
        let idx = self
            .remote
            .ssh_mounts
            .iter()
            .rposition(|m| m.is_of(entry))
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "not mounted"))?;
        let pending = self.pending_rclone_uploads(|m| m.is_of(entry));
        if pending > 0 {
            return Err(io::Error::other(format!(
                "still uploading {pending} file(s), try again later"
            )));
        }

        let mount_path = self.remote.ssh_mounts[idx].mount_path.clone();
        let return_dir = nearest_readable_dir(&self.remote.ssh_mounts[idx].return_dir);
        let (left, right) = self.leave_mount_dirs(&mount_path, &return_dir);
        if right && self.is_dual_panel_mode() {
            self.refresh_right_panel_or_report();
        }
        if left {
            self.clear_status();
            self.refresh_entries_or_status();
        }

        // On failure the mount stays tracked, so it can be retried.
        CommandBuilder::unmount_archive(&mount_path)?;
        self.remote.ssh_mounts.remove(idx);
        crate::util::cleanup::unregister_mount(&mount_path);
        let _ = fs::remove_dir(&mount_path);
        Ok(())
    }

    pub(crate) fn open_ssh_shell_session(&mut self, host: &SshHost) -> io::Result<()> {
        let status = {
            let _tui = tui::suspend_showing_cursor(ResumeMode::Cleared)?;

            // Match normal terminal behavior exactly: rely on OpenSSH host alias resolution
            // and config processing instead of overriding with parsed options.
            let mut cmd = Command::new("ssh");
            cmd.arg(&host.alias);

            cmd.status()
        };

        match status {
            Ok(exit_status) => {
                if exit_status.success() {
                    self.set_status(format!("SSH session closed: {}", host.alias));
                } else if let Some(code) = exit_status.code() {
                    self.set_status(format!("ssh exited with code {} for {}", code, host.alias));
                } else {
                    self.set_status(format!("ssh session ended for {}", host.alias));
                }
            }
            Err(e) => {
                self.set_status(format!(
                    "failed to start ssh session for {}: {}",
                    host.alias, e
                ));
            }
        }

        self.refresh_entries_or_status();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mount(is_ssh: bool) -> SshMount {
        SshMount {
            is_ssh,
            host_alias: "box".to_string(),
            mount_path: PathBuf::from("/m"),
            mounted_at: SystemTime::UNIX_EPOCH,
            return_dir: PathBuf::from("/"),
            remote_label: String::new(),
            remote_root: String::new(),
            remote_os_icon: None,
        }
    }

    #[test]
    fn pending_uploads_are_the_dirty_files_since_mounting() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("remote/sub");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("new"), r#"{"Size": 3, "Dirty": true}"#).unwrap();
        fs::write(tmp.path().join("done"), r#"{"Size": 3, "Dirty": false}"#).unwrap();
        fs::write(dir.join("broken"), "{").unwrap();
        fs::write(dir.join("old"), r#"{"Dirty": true}"#).unwrap();
        let old = fs::File::options()
            .write(true)
            .open(dir.join("old"))
            .unwrap();
        old.set_modified(SystemTime::UNIX_EPOCH).unwrap();
        let since = SystemTime::now() - Duration::from_secs(60);
        assert_eq!(pending_uploads(tmp.path(), since), 1);
        assert_eq!(pending_uploads(&tmp.path().join("none"), since), 0);
    }

    #[test]
    fn leaving_a_mount_falls_back_to_an_existing_folder() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(nearest_readable_dir(&tmp.path().join("gone/x")), tmp.path());
        assert_eq!(nearest_readable_dir(tmp.path()), tmp.path());
    }

    #[test]
    fn same_named_remotes_are_told_apart() {
        let ssh = RemoteEntry::Ssh(SshHost {
            alias: "box".to_string(),
            hostname: String::new(),
            user: None,
            port: None,
        });
        let rclone = RemoteEntry::Rclone {
            name: "box".to_string(),
            rtype: String::new(),
        };
        assert!(mount(true).is_of(&ssh) && !mount(true).is_of(&rclone));
        assert!(mount(false).is_of(&rclone) && !mount(false).is_of(&ssh));
    }

    #[test]
    fn only_background_mounts_refuse_prompts() {
        let args = |is_ssh, interactive| {
            format!(
                "{:?}",
                remote_mount_command(&mount(is_ssh), interactive, Path::new("/t/a b"))
            )
        };
        assert!(args(true, false).contains("BatchMode=yes"));
        assert!(!args(true, true).contains("BatchMode"));
        assert!(args(true, true).contains("\"box:\" \"/m\""));
        assert!(args(true, false).contains(r"ssh -E /t/a\\ b"));
        assert!(args(false, false).contains("--ask-password=false"));
    }

    #[test]
    fn mount_errors_tell_logins_from_failures() {
        let login = b"me@box: Permission denied (publickey,password).\r\nread: Connection reset";
        assert!(matches!(
            mount_error(login),
            Some(RemoteMountError::LoginNeeded)
        ));
        let down = b"Warning: x\nssh: connect to host box port 22: No route to host\nread: Connection reset";
        assert!(matches!(
            mount_error(down),
            Some(RemoteMountError::Failed(e)) if e.ends_with("No route to host")
        ));
        assert!(mount_error(b"").is_none());
    }

    #[test]
    fn mount_tool_can_be_cancelled_and_leaves_no_helper_waiting() {
        let sh = |script: &str| {
            let mut cmd = Command::new("sh");
            cmd.args(["-c", script]);
            cmd
        };
        let file = tempfile::NamedTempFile::new().unwrap();
        let log = file.path();
        let started = Instant::now();
        assert!(run_mount_tool(sh("sleep 30"), log, &AtomicBool::new(true)).is_err());
        // A helper that stays around holding stderr must not delay the result.
        assert!(run_mount_tool(sh("sleep 6 & exit 0"), log, &AtomicBool::new(false)).is_ok());
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
