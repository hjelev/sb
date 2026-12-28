use std::{
    collections::{HashMap, HashSet},
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use crate::util::background::{drain_channel, spawn_worker};
use crate::util::fsops::check_written;
use crate::util::tui::{self, ResumeMode};
use crate::{App, AppMode, NotesLoadMsg};

impl App {
    pub(crate) fn notes_file_path(dir: &Path) -> PathBuf {
        dir.join(".sb")
    }

    pub(crate) fn escape_note_field(input: &str) -> String {
        let mut out = String::with_capacity(input.len());
        for ch in input.chars() {
            match ch {
                '\\' => out.push_str("\\\\"),
                '\t' => out.push_str("\\t"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                _ => out.push(ch),
            }
        }
        out
    }

    pub(crate) fn unescape_note_field(input: &str) -> Option<String> {
        let mut out = String::with_capacity(input.len());
        let mut chars = input.chars();
        while let Some(ch) = chars.next() {
            if ch != '\\' {
                out.push(ch);
                continue;
            }

            let esc = chars.next()?;
            match esc {
                '\\' => out.push('\\'),
                't' => out.push('\t'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                _ => return None,
            }
        }
        Some(out)
    }

    /// Read the notes of `dir`. A missing notes file means no notes; any other
    /// failure is an error, so callers never mistake unreadable notes for none
    /// and overwrite them.
    pub(crate) fn load_notes_map_for_dir(dir: &Path) -> io::Result<HashMap<String, String>> {
        let raw = match fs::read_to_string(Self::notes_file_path(dir)) {
            Ok(raw) => raw,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(HashMap::new()),
            Err(e) => return Err(e),
        };

        let mut notes = HashMap::new();
        for line in raw.lines() {
            if line.is_empty() {
                continue;
            }
            let mut parts = line.splitn(2, '\t');
            let Some(name_raw) = parts.next() else {
                continue;
            };
            let Some(note_raw) = parts.next() else {
                continue;
            };
            let Some(name) = Self::unescape_note_field(name_raw) else {
                continue;
            };
            let Some(note) = Self::unescape_note_field(note_raw) else {
                continue;
            };
            if name.is_empty() || note.trim().is_empty() {
                continue;
            }
            notes.insert(name, note);
        }
        Ok(notes)
    }

    pub(crate) fn request_notes_for_current_dir_once(&mut self) {
        if self.notes.rx.is_some() {
            return;
        }
        if self
            .notes
            .loaded_for
            .as_ref()
            .map(|p| p == &self.left.dir)
            .unwrap_or(false)
        {
            return;
        }

        self.notes.scan_id = self.notes.scan_id.wrapping_add(1);
        let scan_id = self.notes.scan_id;
        let dir = self.left.dir.clone();
        self.notes.by_name.clear();
        self.notes.rx = Some(spawn_worker(move |tx| {
            let notes = App::load_notes_map_for_dir(&dir);
            let _ = tx.send(NotesLoadMsg::Finished(scan_id, dir, notes));
        }));
    }

    pub(crate) fn pump_notes_progress(&mut self) {
        for NotesLoadMsg::Finished(scan_id, path, notes) in drain_channel(&mut self.notes.rx) {
            if scan_id == self.notes.scan_id && path == self.left.dir {
                self.notes.by_name = notes.unwrap_or_else(|e| {
                    self.status_message = format!("failed to read notes: {e}");
                    HashMap::new()
                });
                self.notes.loaded_for = Some(path);
            }
        }
    }

    pub(crate) fn selected_note_targets(&self) -> Vec<String> {
        let panel = self.active_panel_state();
        let mut out: Vec<String> = if panel.marked_indices.is_empty() {
            let current = panel.entries.get(panel.selected_index);
            current
                .map(crate::util::classify::entry_name)
                .into_iter()
                .collect()
        } else {
            panel
                .marked_entries()
                .map(crate::util::classify::entry_name)
                .collect()
        };
        out.sort();
        out.dedup();
        out
    }

    pub(crate) fn begin_note_edit(&mut self) {
        let targets = self.selected_note_targets();
        if targets.is_empty() {
            self.set_status("no selected item");
            return;
        }

        let active_dir = self.active_panel_dir();
        // Notes are kept per folder by name; an item of an expanded subfolder
        // would be mistaken for one of the same name in this folder.
        if self
            .delete_targets()
            .iter()
            .any(|p| p.parent() != Some(active_dir.as_path()))
        {
            self.set_status("open the subfolder to add notes to its items");
            return;
        }
        // Read from disk rather than the panel's map, which may still be loading.
        let notes_map = match Self::load_notes_map_for_dir(&active_dir) {
            Ok(notes) => notes,
            Err(e) => {
                self.set_status(format!("failed to read notes: {e}"));
                return;
            }
        };

        let initial = if targets.len() == 1 {
            notes_map.get(&targets[0]).cloned().unwrap_or_default()
        } else {
            String::new()
        };

        self.notes.edit_dir = active_dir;
        self.notes.edit_targets = targets;
        self.begin_input_edit(AppMode::NoteEditing, initial);
    }

    pub(crate) fn entry_names_in_dir(dir: &Path) -> io::Result<HashSet<String>> {
        let mut names = HashSet::new();
        for entry in fs::read_dir(dir)? {
            let name = crate::util::classify::entry_name(&entry?);
            if name == ".sb" {
                continue;
            }
            names.insert(name);
        }
        Ok(names)
    }

    pub(crate) fn write_notes_map(dir: &Path, notes: &HashMap<String, String>) -> io::Result<()> {
        let notes_path = Self::notes_file_path(dir);
        if notes.is_empty() {
            return match fs::remove_file(&notes_path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        let mut keys: Vec<&String> = notes.keys().collect();
        keys.sort();
        let mut lines: Vec<String> = Vec::with_capacity(keys.len());
        for key in keys {
            if let Some(note) = notes.get(key) {
                lines.push(format!(
                    "{}\t{}",
                    Self::escape_note_field(key),
                    Self::escape_note_field(note)
                ));
            }
        }
        let mut payload = lines.join("\n");
        payload.push('\n');
        // A new file of a random name: a link planted in the folder under a name
        // known beforehand would have its target overwritten.
        let mut tmp = tempfile::Builder::new();
        tmp.prefix(".sb.tmp.");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Less the umask, as for any new file.
            tmp.permissions(fs::Permissions::from_mode(0o666));
        }
        let mut tmp = tmp.tempfile_in(dir)?;
        if let Ok(old) = fs::symlink_metadata(&notes_path)
            && old.is_file()
        {
            let _ = fs::set_permissions(tmp.path(), old.permissions());
        }
        tmp.write_all(payload.as_bytes())?;
        check_written(tmp.as_file())?;
        tmp.persist(&notes_path).map_err(|e| e.error)?;
        Ok(())
    }

    /// Set (or, when `note` is blank, clear) the note of each target in `dir`,
    /// dropping notes of entries that no longer exist. Works on a fresh copy
    /// from disk and writes nothing if the notes or the directory can't be
    /// read. Returns the saved notes.
    fn update_notes_in_dir(
        dir: &Path,
        targets: &[String],
        note: &str,
    ) -> io::Result<HashMap<String, String>> {
        let mut notes = Self::load_notes_map_for_dir(dir)?;
        let existing = Self::entry_names_in_dir(dir)?;
        for target in targets {
            notes.insert(target.clone(), note.to_string());
        }
        notes.retain(|name, n| existing.contains(name) && !n.trim().is_empty());
        Self::write_notes_map(dir, &notes)?;
        Ok(notes)
    }

    /// Take the note of an item along that was renamed or moved from `old` to
    /// `new`. Returns whether it had one.
    fn move_note(old: &Path, new: &Path) -> io::Result<bool> {
        let (Some(old_dir), Some(new_dir)) = (old.parent(), new.parent()) else {
            return Ok(false);
        };
        let old_name = crate::util::classify::display_name(old);
        let new_name = crate::util::classify::display_name(new);
        if old_dir == new_dir && old_name == new_name {
            return Ok(false);
        }
        let Some(note) = Self::load_notes_map_for_dir(old_dir)?.remove(&old_name) else {
            return Ok(false);
        };
        let mut notes = Self::load_notes_map_for_dir(new_dir)?;
        notes.insert(new_name, note);
        Self::write_notes_map(new_dir, &notes)?;
        // Read again: both may be the same folder, even under different paths.
        let mut notes = Self::load_notes_map_for_dir(old_dir)?;
        notes.remove(&old_name);
        Self::write_notes_map(old_dir, &notes)?;
        Ok(true)
    }

    /// [`Self::move_note`] for items renamed in one go, which may have swapped
    /// names: all notes are picked up before any is put down.
    fn move_notes(renames: &[(PathBuf, PathBuf)]) -> io::Result<bool> {
        let mut dirs: HashMap<PathBuf, HashMap<String, String>> = HashMap::new();
        let place = |path: &Path| -> io::Result<(PathBuf, String)> {
            // One entry per folder, even if reached under different paths.
            let dir = fs::canonicalize(path.parent().unwrap_or(Path::new(".")))?;
            Ok((dir, crate::util::classify::display_name(path)))
        };
        let mut moved = Vec::new();
        let mut losing = HashSet::new();
        for (old, new) in renames {
            let ((old_dir, old_name), new_place) = (place(old)?, place(new)?);
            for dir in [&old_dir, &new_place.0] {
                if !dirs.contains_key(dir) {
                    dirs.insert(dir.clone(), Self::load_notes_map_for_dir(dir)?);
                }
            }
            if let Some(note) = dirs.get_mut(&old_dir).and_then(|n| n.remove(&old_name)) {
                moved.push((new_place, note));
                losing.insert(old_dir);
            }
        }
        let mut gaining = HashSet::new();
        for ((dir, name), note) in moved {
            if let Some(notes) = dirs.get_mut(&dir) {
                notes.insert(name, note);
            }
            gaining.insert(dir);
        }
        // Where notes arrive first: a failure then can't lose any.
        for dir in gaining.iter().chain(losing.difference(&gaining)) {
            Self::write_notes_map(dir, &dirs[dir])?;
        }
        Ok(!gaining.is_empty())
    }

    /// The items next to `targets` by file identity, to recognise them after
    /// an external tool renamed them. Empty if there are no notes to carry.
    pub(crate) fn snapshot_for_bulk_rename(targets: &[PathBuf]) -> HashMap<PathBuf, (u64, u64)> {
        let dirs: HashSet<&Path> = targets.iter().filter_map(|t| t.parent()).collect();
        if !dirs.iter().any(|dir| Self::notes_file_path(dir).exists()) {
            return HashMap::new();
        }
        Self::entry_ids(&dirs)
    }

    fn entry_ids(dirs: &HashSet<&Path>) -> HashMap<PathBuf, (u64, u64)> {
        use std::os::unix::fs::MetadataExt;
        dirs.iter()
            .filter_map(|dir| fs::read_dir(dir).ok())
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let meta = entry.metadata().ok()?;
                Some((entry.path(), (meta.dev(), meta.ino())))
            })
            .collect()
    }

    /// Which of `targets` have another name than in the snapshot `before`.
    fn find_renames(
        targets: &[PathBuf],
        before: &HashMap<PathBuf, (u64, u64)>,
    ) -> Vec<(PathBuf, PathBuf)> {
        let dirs = targets.iter().filter_map(|t| t.parent()).collect();
        let after = Self::entry_ids(&dirs);
        // Names that now stand for another file than before.
        let mut new_names: HashMap<(u64, u64), Vec<PathBuf>> = HashMap::new();
        for (path, id) in after.iter().filter(|(p, id)| before.get(*p) != Some(*id)) {
            new_names.entry(*id).or_default().push(path.clone());
        }
        targets
            .iter()
            .filter_map(|old| {
                let id = before.get(old)?;
                if after.get(old) == Some(id) {
                    return None;
                }
                Some((old.clone(), new_names.get_mut(id)?.pop()?))
            })
            .collect()
    }

    /// Take the notes of `targets` along after an external tool renamed them.
    pub(crate) fn carry_notes_after_bulk_rename(
        &mut self,
        targets: &[PathBuf],
        before: &HashMap<PathBuf, (u64, u64)>,
    ) -> io::Result<()> {
        if !before.is_empty() && Self::move_notes(&Self::find_renames(targets, before))? {
            self.forget_loaded_notes();
        }
        Ok(())
    }

    /// Make the panels read their notes again with the next refresh.
    fn forget_loaded_notes(&mut self) {
        // Discards loads under way, too.
        self.notes.scan_id = self.notes.scan_id.wrapping_add(1);
        self.notes.rx = None;
        self.notes.loaded_for = None;
        self.notes.right_rx = None;
        self.notes.right_loaded_for = None;
    }

    /// [`Self::move_note`], also making the panels read their notes again with
    /// the next refresh.
    pub(crate) fn carry_note(&mut self, old: &Path, new: &Path) -> io::Result<()> {
        if Self::move_note(old, new)? {
            self.forget_loaded_notes();
        }
        Ok(())
    }

    pub(crate) fn commit_note_edit(&mut self) {
        if self.notes.edit_targets.is_empty() {
            self.clear_input_edit();
            self.mode = AppMode::Browsing;
            return;
        }

        let note = self.input_buffer.clone();
        let is_empty = note.trim().is_empty();
        let count = self.notes.edit_targets.len();
        let edit_dir = self.notes.edit_dir.clone();

        // Also discards any load still in flight: it may predate this save.
        self.notes.scan_id = self.notes.scan_id.wrapping_add(1);
        let save_result = Self::update_notes_in_dir(&edit_dir, &self.notes.edit_targets, &note);

        match save_result {
            Ok(saved) => {
                // Keep both panels consistent: in dual-panel mode the same
                // directory can be shown in both halves, so any panel whose dir
                // matches the edited dir must pick up the just-saved note.
                if self.left.dir == edit_dir {
                    self.notes.rx = None;
                    self.notes.by_name = saved.clone();
                    self.notes.loaded_for = Some(edit_dir.clone());
                }
                if self.is_dual_panel_mode() && self.right.dir == edit_dir {
                    self.notes.right_rx = None;
                    self.notes.right_by_name = saved;
                    self.notes.right_loaded_for = Some(edit_dir.clone());
                }
                if is_empty {
                    self.set_status(format!("cleared note for {} item(s)", count));
                } else if self.hide_notes {
                    self.set_status(format!(
                        "saved note for {} item(s) (notes are hidden: View tab)",
                        count
                    ));
                } else {
                    self.set_status(format!("saved note for {} item(s)", count));
                }
            }
            Err(e) => {
                // Keep the dialog open, so that the text isn't lost.
                self.set_status(format!("save note failed: {}", e));
                return;
            }
        }

        self.notes.edit_targets.clear();
        self.clear_input_edit();
        self.mode = AppMode::Browsing;
    }

    pub(crate) fn open_todo_file_in_editor(&mut self) -> io::Result<()> {
        let home = match env::var("HOME") {
            Ok(v) => v,
            Err(_) => {
                self.set_status("HOME is not set");
                return Ok(());
            }
        };

        let todo_path = PathBuf::from(home).join(".todo");
        if !todo_path.exists()
            && let Err(e) = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&todo_path)
        {
            self.set_status(format!("failed to create ~/.todo: {}", e));
            return Ok(());
        }

        let edited = {
            let _tui = tui::suspend_showing_cursor(ResumeMode::Plain)?;
            crate::util::command::run_interactive(crate::util::command::editor().arg(&todo_path))
        };
        self.refresh_active_panel_entries_or_status();
        match edited {
            Ok(()) => self.set_status("opened ~/.todo"),
            Err(msg) => self.set_status(msg),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(dir: &Path, name: &str, note: &str) -> io::Result<HashMap<String, String>> {
        App::update_notes_in_dir(dir, &[name.to_string()], note)
    }

    #[test]
    fn note_update_keeps_other_notes_and_drops_stale_ones() {
        let tmp = tempfile::tempdir().unwrap();
        for f in ["a", "b"] {
            fs::write(tmp.path().join(f), "").unwrap();
        }
        fs::write(tmp.path().join(".sb"), "b\tkeep\ngone\tstale\n").unwrap();

        set(tmp.path(), "a", "new").unwrap();
        let notes = App::load_notes_map_for_dir(tmp.path()).unwrap();
        assert_eq!(notes.len(), 2);
        assert_eq!((&*notes["a"], &*notes["b"]), ("new", "keep"));

        set(tmp.path(), "a", " ").unwrap();
        set(tmp.path(), "b", "").unwrap();
        assert!(!tmp.path().join(".sb").exists());
    }

    #[cfg(unix)]
    #[test]
    fn saving_notes_ignores_planted_links_and_keeps_the_mode() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let tmp = tempfile::tempdir().unwrap();
        let (dir, outside) = (tmp.path().join("cloned"), tmp.path().join("outside"));
        fs::create_dir(&dir).unwrap();
        fs::write(&outside, "important").unwrap();
        fs::write(dir.join("a"), "").unwrap();
        // The names used up to 0.14.2.
        for n in 0..3 {
            symlink(&outside, dir.join(format!(".sb.tmp.{n}"))).unwrap();
        }
        set(&dir, "a", "one").unwrap();
        assert_eq!(fs::read_to_string(&outside).unwrap(), "important");
        let saved = || fs::symlink_metadata(dir.join(".sb")).unwrap();
        assert!(saved().is_file());

        fs::set_permissions(dir.join(".sb"), fs::Permissions::from_mode(0o640)).unwrap();
        set(&dir, "a", "two").unwrap();
        assert_eq!(saved().permissions().mode() & 0o777, 0o640);
        assert_eq!(App::load_notes_map_for_dir(&dir).unwrap()["a"], "two");
        // a, .sb and the three links: no temp file stays behind.
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 5);
    }

    #[test]
    fn note_update_leaves_unreadable_notes_untouched() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("a"), "").unwrap();
        let raw = b"a\tcaf\xe9\n";
        fs::write(tmp.path().join(".sb"), raw).unwrap();
        assert!(set(tmp.path(), "a", "new").is_err());
        assert_eq!(fs::read(tmp.path().join(".sb")).unwrap(), raw);
    }

    #[test]
    fn notes_follow_items_renamed_in_bulk() {
        let tmp = tempfile::tempdir().unwrap();
        let at = |name: &str| tmp.path().join(name);
        for name in ["a", "b", "c", "d"] {
            fs::write(at(name), name).unwrap();
        }
        fs::write(at(".sb"), "a\tA\nb\tB\nc\tC\nd\tD\n").unwrap();
        let targets = [at("a"), at("b"), at("c")];
        let before = App::snapshot_for_bulk_rename(&targets);
        // Swap two and rename the third.
        for (old, new) in [("a", "t"), ("b", "a"), ("t", "b"), ("c", "x")] {
            fs::rename(at(old), at(new)).unwrap();
        }
        let renames = App::find_renames(&targets, &before);
        assert_eq!(renames.len(), 3);
        assert!(App::move_notes(&renames).unwrap());
        let notes = fs::read_to_string(at(".sb")).unwrap();
        assert_eq!(notes, "a\tB\nb\tA\nd\tD\nx\tC\n");
        let before = App::snapshot_for_bulk_rename(&targets);
        assert!(!App::move_notes(&App::find_renames(&targets, &before)).unwrap());
    }

    #[test]
    fn notes_follow_renamed_and_moved_items() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        fs::write(a.join(".sb"), "x\tnote x\ny\tnote y\n").unwrap();
        fs::write(b.join(".sb"), "other\tkept\n").unwrap();
        let raw = |dir: &Path| fs::read_to_string(dir.join(".sb")).unwrap_or_default();

        assert!(App::move_note(&a.join("x"), &a.join("z")).unwrap());
        assert_eq!(raw(&a), "y\tnote y\nz\tnote x\n");
        assert!(App::move_note(&a.join("z"), &b.join("z")).unwrap());
        assert_eq!(raw(&a), "y\tnote y\n");
        assert_eq!(raw(&b), "other\tkept\nz\tnote x\n");
        assert!(!App::move_note(&a.join("none"), &b.join("none")).unwrap());
        // The same folder under another path.
        std::os::unix::fs::symlink(&a, tmp.path().join("link")).unwrap();
        assert!(App::move_note(&a.join("y"), &tmp.path().join("link/w")).unwrap());
        assert_eq!(raw(&a), "w\tnote y\n");
    }
}
