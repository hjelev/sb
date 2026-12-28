//! Stopping background jobs that change files: copies and moves, zipping,
//! extracting, downloads and deletions. Each watches [`App::jobs_cancel`], and removes
//! what it left unfinished once that is set.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use crossterm::event::KeyCode;

use crate::{App, AppMode, CopyProgressMsg};

/// How long quitting waits for stopped jobs to clean up. A server that hangs
/// must not keep sb from ending.
const STOP_TIMEOUT: Duration = Duration::from_secs(5);

/// Wait until the worker behind `rx` has ended; returns its last message.
fn wait_for_worker<T>(rx: Option<Receiver<T>>, deadline: Instant) -> Option<T> {
    let rx = rx?;
    let mut last = None;
    while let Ok(msg) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        last = Some(msg);
    }
    last
}

impl App {
    /// The running jobs that quitting would interrupt, for the user.
    pub(crate) fn running_jobs(&self) -> Vec<&'static str> {
        let transferring = self.copy.rx.is_some() || self.transfer.paste_target_dir.is_some();
        [
            (transferring && !self.transfer.paste_move_mode, "copying"),
            (transferring && self.transfer.paste_move_mode, "moving"),
            (self.archive.rx.is_some(), "creating an archive"),
            (self.archive.extract_rx.is_some(), "extracting"),
            (self.transfer.download_rx.is_some(), "downloading"),
            (self.delete.rx.is_some(), "deleting"),
        ]
        .into_iter()
        .filter_map(|(running, what)| running.then_some(what))
        .collect()
    }

    /// Signal all jobs to stop. Jobs started from now on are not affected.
    fn signal_jobs_to_stop(&mut self) {
        self.jobs_cancel.store(true, Ordering::Relaxed);
        self.jobs_cancel = Arc::new(AtomicBool::new(false));
        self.transfer.paste_queue.clear();
        self.transfer.paste_stopped = self.transfer.paste_target_dir.is_some();
    }

    /// Stop all jobs and stay in sb; each reports its end as usual.
    fn stop_jobs(&mut self) {
        self.signal_jobs_to_stop();
        if self.copy.rx.is_none() && self.transfer.paste_target_dir.is_some() {
            // Between two items: nothing else would end the transfer.
            self.advance_paste_queue();
        }
    }

    /// Stop all jobs before sb exits, giving them time to clean up.
    pub(crate) fn stop_jobs_for_exit(&mut self) {
        self.signal_jobs_to_stop();
        let deadline = Instant::now() + STOP_TIMEOUT;
        let copied = wait_for_worker(self.copy.rx.take(), deadline);
        // A move that was past the point of stopping: its note goes along.
        if let Some(CopyProgressMsg::Finished(Ok(()))) = copied
            && self.transfer.paste_move_mode
            && let (Some(src), Some(dest)) =
                (self.copy.current_src.take(), self.copy.current_dest.take())
        {
            let _ = self.carry_note(&src, &dest);
        }
        wait_for_worker(self.archive.rx.take(), deadline);
        wait_for_worker(self.archive.extract_rx.take(), deadline);
        // Mounted before it could be stopped: to be unmounted with the others.
        if let Some((mount, Ok(()))) = wait_for_worker(self.archive.mount_rx.take(), deadline) {
            self.archive_mounts.push(mount);
        }
        wait_for_worker(self.transfer.download_rx.take(), deadline);
        wait_for_worker(self.delete.rx.take(), deadline);
    }

    /// Close the quit dialog once there is nothing left to ask about.
    pub(crate) fn pump_confirm_quit(&mut self) {
        if self.mode == AppMode::ConfirmQuit && self.running_jobs().is_empty() {
            self.mode = AppMode::Browsing;
            self.needs_redraw = true;
        }
    }

    /// Handle a key of the quit dialog; returns whether to quit.
    pub(crate) fn handle_confirm_quit_key(&mut self, key: KeyCode) -> bool {
        match key {
            KeyCode::Char('y') => return true,
            KeyCode::Char('s') => {
                self.mode = AppMode::Browsing;
                self.stop_jobs();
            }
            KeyCode::Char('n') | KeyCode::Esc => self.mode = AppMode::Browsing,
            _ => {}
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::background::spawn_worker;

    #[test]
    fn waiting_for_a_worker_ends_with_it_or_at_the_deadline() {
        let started = Instant::now();
        let quick = spawn_worker(|tx| {
            let _ = tx.send(1);
        });
        let last = wait_for_worker(Some(quick), started + Duration::from_secs(20));
        assert_eq!(last, Some(1));
        assert!(started.elapsed() < Duration::from_secs(10));
        let stuck = spawn_worker::<u8, _>(|_tx| std::thread::sleep(Duration::from_secs(20)));
        wait_for_worker(Some(stuck), Instant::now() + Duration::from_millis(50));
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}
