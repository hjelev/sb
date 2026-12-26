//! Deleting the confirmed items on a worker thread, as large or remote
//! folders can take long.

use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use crate::util::background::spawn_worker;
use crate::util::fsops::remove_entry_cancellable;
use crate::util::trash::move_to_trash;
use crate::{App, AppMode};

/// Deletions done within this time finish before the next key is handled, so
/// that keys typed ahead apply to the updated list.
const DELETE_GRACE: Duration = Duration::from_millis(150);

pub(crate) enum DeleteMsg {
    /// This many items have been handled so far.
    Progress(usize),
    Finished(DeleteSummary),
}

#[derive(Default)]
pub(crate) struct DeleteSummary {
    deleted: usize,
    failed: usize,
    /// "name: reason" of the first failure.
    first_error: Option<String>,
    stopped: bool,
}

/// The running deletion.
#[derive(Default)]
pub(crate) struct DeleteOperation {
    pub(crate) rx: Option<Receiver<DeleteMsg>>,
    done: usize,
    total: usize,
    to_trash: bool,
}

impl App {
    /// Move the items to the trash instead of deleting them.
    pub(crate) fn trash_selected_targets(&mut self) {
        // Neither the server nor the archive should get a trash folder.
        let in_mount = self.confirm_delete.targets.iter().any(|t| {
            self.is_path_inside_remote_mount(&t.path)
                || self
                    .archive_mounts
                    .iter()
                    .any(|m| t.path.starts_with(&m.mount_path))
        });
        if in_mount {
            self.set_status("no trash on remotes and in archives, only deleting works");
            return;
        }
        self.start_delete(true);
    }

    pub(crate) fn confirm_delete_selected_targets(&mut self) {
        self.start_delete(false);
    }

    fn start_delete(&mut self, to_trash: bool) {
        // Delete exactly what the dialog listed, not the current selection.
        let targets: Vec<PathBuf> = std::mem::take(&mut self.confirm_delete.targets)
            .into_iter()
            .map(|target| target.path)
            .collect();
        self.mode = AppMode::Browsing;
        self.clear_status();
        self.delete.to_trash = to_trash;
        self.delete.done = 0;
        self.delete.total = targets.len();
        let cancel = Arc::clone(&self.jobs_cancel);
        self.delete.rx = Some(spawn_worker(move |tx| {
            let mut summary = DeleteSummary::default();
            for (idx, path) in targets.iter().enumerate() {
                let result = if !to_trash {
                    remove_entry_cancellable(path, &cancel)
                } else if cancel.load(Ordering::Relaxed) {
                    Err(ErrorKind::Interrupted.into())
                } else {
                    move_to_trash(path)
                };
                if result.is_err() && cancel.load(Ordering::Relaxed) {
                    summary.stopped = true;
                    break;
                }
                match result {
                    Ok(()) => summary.deleted += 1,
                    Err(e) => {
                        summary.failed += 1;
                        summary.first_error.get_or_insert_with(|| {
                            format!("{}: {e}", crate::util::classify::display_name(path))
                        });
                    }
                }
                let _ = tx.send(DeleteMsg::Progress(idx + 1));
            }
            let _ = tx.send(DeleteMsg::Finished(summary));
        }));

        let deadline = Instant::now() + DELETE_GRACE;
        while Instant::now() < deadline {
            if let Some(summary) = self.poll_delete() {
                self.refresh_active_panel_entries_or_status();
                self.sync_inactive_panel_if_same_dir();
                if to_trash {
                    self.set_status(format!("moved {} item(s) to the trash", summary.deleted));
                }
                self.report_delete_problems(&summary);
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        self.show_delete_progress();
    }

    pub(crate) fn pump_delete_progress(&mut self) {
        if self.delete.rx.is_none() {
            return;
        }
        let Some(summary) = self.poll_delete() else {
            self.show_delete_progress();
            return;
        };
        // The user may have moved on, so keep the cursor and marks.
        self.set_status(if self.delete.to_trash {
            format!("moved {} item(s) to the trash", summary.deleted)
        } else {
            format!("deleted {} item(s)", summary.deleted)
        });
        self.refresh_entries_or_report();
        if self.is_dual_panel_mode() {
            self.refresh_right_panel_or_report();
        }
        self.report_delete_problems(&summary);
    }

    /// The summary, once the running deletion has ended.
    fn poll_delete(&mut self) -> Option<DeleteSummary> {
        loop {
            let summary = match self.delete.rx.as_ref()?.try_recv() {
                Ok(DeleteMsg::Progress(done)) => {
                    self.delete.done = done;
                    continue;
                }
                Ok(DeleteMsg::Finished(summary)) => summary,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => DeleteSummary {
                    failed: self.delete.total - self.delete.done,
                    first_error: Some("worker stopped unexpectedly".to_string()),
                    ..Default::default()
                },
            };
            self.delete.rx = None;
            return Some(summary);
        }
    }

    fn show_delete_progress(&mut self) {
        let current = (self.delete.done + 1).min(self.delete.total);
        let doing = if self.delete.to_trash {
            "moving to the trash"
        } else {
            "deleting"
        };
        self.set_status(format!("{doing} {current}/{}...", self.delete.total));
    }

    /// Surface failures (e.g. permission denied) instead of silently leaving
    /// the item in place; this takes priority over the refresh's status.
    fn report_delete_problems(&mut self, summary: &DeleteSummary) {
        if summary.stopped {
            self.set_status(format!(
                "stopped: {} of {} items {}",
                summary.deleted,
                self.delete.total,
                if self.delete.to_trash {
                    "moved to the trash"
                } else {
                    "deleted"
                }
            ));
        } else if let Some(err) = &summary.first_error {
            let what = if self.delete.to_trash {
                "moving to the trash"
            } else {
                "delete"
            };
            self.set_status(format!(
                "{what} failed for {} item(s): {err}",
                summary.failed
            ));
        }
    }
}
