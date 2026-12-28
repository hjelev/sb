//! Asking what to do when a pasted item's name is taken in the target folder.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crossterm::event::KeyCode;

use crate::util::classify::display_name;
use crate::util::format::{format_mtime, format_size, truncate_with_ellipsis};
use crate::{App, AppMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConflictChoice {
    Skip,
    Overwrite,
}

/// The conflict being asked about.
#[derive(Clone, Debug)]
pub(crate) struct PasteConflict {
    src: PathBuf,
    dest: PathBuf,
    /// Pasted where it already is: overwriting would make no sense.
    same_item: bool,
    /// The name was taken by another item of this same paste.
    just_pasted: bool,
    /// The old item can go to the trash, else overwriting deletes it.
    to_trash: bool,
    old: fs::Metadata,
    new: fs::Metadata,
}

impl PasteConflict {
    /// Whether an answer given for all conflicts fits this one, too.
    fn covered_by(&self, choice: ConflictChoice) -> bool {
        match choice {
            ConflictChoice::Skip => true,
            // The items of one paste must not replace each other unasked.
            ConflictChoice::Overwrite => !self.same_item && !self.just_pasted,
        }
    }

    pub(crate) fn dialog_lines(&self) -> Vec<String> {
        const MAX_NAME: usize = 50;
        let short = |path: &Path| truncate_with_ellipsis(&display_name(path), MAX_NAME);
        let describe = |meta: &fs::Metadata| {
            let date = meta.modified().map(format_mtime).unwrap_or_default();
            if meta.is_dir() {
                format!("folder, {date}")
            } else if meta.is_symlink() {
                format!("link, {date}")
            } else {
                format!("{}, {date}", format_size(meta.len()))
            }
        };
        let mut lines = vec![
            format!("\"{}\" already exists in", short(&self.dest)),
            self.dest.parent().map(short).unwrap_or_default(),
            String::new(),
            format!("existing: {}", describe(&self.old)),
            format!("new:      {}", describe(&self.new)),
            String::new(),
        ];
        if self.same_item {
            lines.push("It is the item being pasted.".into());
        } else {
            if self.just_pasted {
                lines.push("The existing one was pasted just now, too.".into());
            }
            if self.old.is_dir() {
                lines.push("Overwriting replaces the whole folder, it doesn't merge.".into());
            }
            lines.push(if self.to_trash {
                "The existing one goes to the trash.".into()
            } else {
                "There is no trash here: the existing one is DELETED.".into()
            });
        }
        lines.push(String::new());
        if self.same_item {
            lines.push("s = skip    r = rename    Esc = stop pasting".into());
        } else {
            lines.push("o = overwrite    s = skip    r = rename".into());
            lines.push("O / S = the same for all    Esc = stop pasting".into());
        }
        lines
    }
}

impl App {
    /// Neither a server nor an archive should get a trash folder.
    pub(crate) fn is_without_trash(&self, path: &PathBuf) -> bool {
        self.is_path_inside_remote_mount(path)
            || self
                .archive_mounts
                .iter()
                .any(|m| path.starts_with(&m.mount_path))
    }

    /// Deal with `src` whose name is taken by `dest`, by asking or as answered
    /// before. Returns whether the queue has to wait.
    pub(crate) fn handle_paste_conflict(
        &mut self,
        src: PathBuf,
        dest: PathBuf,
        old: fs::Metadata,
    ) -> bool {
        let name = display_name(&dest);
        let new = match fs::symlink_metadata(&src) {
            Ok(meta) => meta,
            Err(e) => {
                self.record_transfer_failure(&name, e);
                return false;
            }
        };
        let conflict = PasteConflict {
            same_item: (old.dev(), old.ino()) == (new.dev(), new.ino()),
            just_pasted: self.transfer.paste_written.contains(&dest),
            to_trash: !self.is_without_trash(&dest),
            src,
            dest,
            old,
            new,
        };
        if let Some(choice) = self.transfer.paste_for_all
            && conflict.covered_by(choice)
        {
            return self.resolve_conflict(conflict, choice);
        }
        if self.mode != AppMode::Browsing {
            // Don't take over a dialog the user is typing in; see
            // `pump_copy_progress`.
            self.transfer.paste_queue.push_front(conflict.src);
            return true;
        }
        self.transfer.paste_current_src = Some(conflict.src.clone());
        let same_item = conflict.same_item;
        self.transfer.paste_conflict = Some(conflict);
        if same_item {
            // Duplicating an item in its folder: it only needs a new name.
            self.ask_paste_name();
        } else {
            self.mode = AppMode::PasteConflict;
            self.set_status("target exists");
        }
        true
    }

    fn ask_paste_name(&mut self) {
        let Some(conflict) = &self.transfer.paste_conflict else {
            return;
        };
        let name = display_name(&conflict.dest);
        self.begin_input_edit(AppMode::PasteRenaming, name);
        self.set_status("target exists: edit name and press Enter");
    }

    /// Returns whether the queue has to wait for a running job.
    fn resolve_conflict(&mut self, conflict: PasteConflict, choice: ConflictChoice) -> bool {
        match choice {
            ConflictChoice::Skip => {
                self.transfer.paste_skipped_items += 1;
                self.leave_out_of_copy_total(&conflict.src);
                false
            }
            ConflictChoice::Overwrite => {
                let name = display_name(&conflict.dest);
                self.start_replace_job(conflict.src, conflict.dest, name, conflict.to_trash);
                true
            }
        }
    }

    pub(crate) fn handle_paste_conflict_key(&mut self, key: KeyCode) {
        let Some(conflict) = self.transfer.paste_conflict.clone() else {
            self.mode = AppMode::Browsing;
            return;
        };
        let choice = match key {
            KeyCode::Char('s' | 'S') => ConflictChoice::Skip,
            KeyCode::Char('o' | 'O') if !conflict.same_item => ConflictChoice::Overwrite,
            KeyCode::Char('r') => return self.ask_paste_name(),
            KeyCode::Esc => return self.cancel_paste(),
            _ => return,
        };
        if matches!(key, KeyCode::Char('S' | 'O')) {
            self.transfer.paste_for_all = Some(choice);
        }
        self.transfer.paste_conflict = None;
        self.transfer.paste_current_src = None;
        self.mode = AppMode::Browsing;
        self.clear_status();
        if !self.resolve_conflict(conflict, choice) {
            self.advance_paste_queue();
        }
    }

    /// Esc while typing another name: back to the other options, if any.
    pub(crate) fn leave_paste_name(&mut self) {
        self.clear_input_edit();
        let nothing_else = self.transfer.paste_queue.is_empty()
            && (self.transfer.paste_conflict.as_ref()).is_none_or(|c| c.same_item);
        if nothing_else {
            self.cancel_paste();
        } else {
            self.mode = AppMode::PasteConflict;
            self.set_status("target exists");
        }
    }

    /// Drop the item asked about and all that would follow.
    fn cancel_paste(&mut self) {
        self.transfer.paste_queue.clear();
        self.transfer.paste_current_src = None;
        self.transfer.paste_conflict = None;
        self.transfer.paste_move_mode = false;
        self.transfer.paste_target_dir = None;
        self.mode = AppMode::Browsing;
        self.set_status("paste cancelled");
        // Items before the conflict may have been transferred already.
        self.refresh_entries_or_report();
        if self.is_dual_panel_mode() {
            self.refresh_right_panel_or_report();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overwriting_all_still_asks_where_it_could_lose_a_new_item() {
        let tmp = tempfile::tempdir().unwrap();
        let meta = fs::symlink_metadata(tmp.path()).unwrap();
        let conflict = |same_item, just_pasted, to_trash| PasteConflict {
            src: "/a/x".into(),
            dest: "/b/x".into(),
            same_item,
            just_pasted,
            to_trash,
            old: meta.clone(),
            new: meta.clone(),
        };
        for (same_item, just_pasted, overwrite) in [
            (false, false, true),
            (true, false, false),
            (false, true, false),
        ] {
            let c = conflict(same_item, just_pasted, true);
            assert_eq!(c.covered_by(ConflictChoice::Overwrite), overwrite);
            assert!(c.covered_by(ConflictChoice::Skip));
            let offered = c.dialog_lines().iter().any(|l| l.contains("o = overwrite"));
            assert_eq!(offered, !same_item);
        }
        let deletes = |to_trash| {
            let lines = conflict(false, false, to_trash).dialog_lines();
            lines.iter().any(|l| l.contains("DELETED"))
        };
        assert!(deletes(false) && !deletes(true));
    }
}
