use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::{App, AppMode, DualPanelSide, PathFilterMode, PathInputFilter};

const TREE_DOUBLE_TAP_WINDOW_MS: u64 = 320;

impl App {
    fn active_panel_show_hidden(&self) -> bool {
        if self.is_dual_panel_mode() && self.active_panel == DualPanelSide::Right {
            self.right.show_hidden
        } else {
            self.left.show_hidden
        }
    }

    pub(crate) fn refresh_active_panel_entries_or_status(&mut self) -> bool {
        if self.is_dual_panel_mode() && self.active_panel == DualPanelSide::Right {
            match self.refresh_right_panel_entries() {
                Ok(()) => true,
                Err(e) => {
                    self.set_status(format!("refresh failed: {}", e));
                    false
                }
            }
        } else {
            self.refresh_entries_or_status()
        }
    }

    /// In dual-panel mode, refresh the *inactive* panel when it shows the same
    /// directory as the active one, so a filesystem mutation made through the
    /// active panel doesn't leave stale entries in the other panel. No-op in
    /// single-panel mode or when the two panels point at different directories.
    pub(crate) fn sync_inactive_panel_if_same_dir(&mut self) {
        if !self.is_dual_panel_mode() || self.left.dir != self.right.dir {
            return;
        }
        // The active panel was just refreshed by the caller; refresh the other.
        // Use the non-status-setting refreshers so the mutation's own status
        // message (e.g. a delete-failure notice) is preserved.
        if self.active_panel == DualPanelSide::Right {
            self.refresh_entries_or_report();
        } else {
            self.refresh_right_panel_or_report();
        }
    }

    pub(crate) fn consume_quick_tree_double_tap(&mut self, key: char) -> bool {
        let now = Instant::now();
        let is_double = self
            .tree
            .last_tap
            .map(|(last_key, last_ts)| {
                last_key == key
                    && now.duration_since(last_ts)
                        <= Duration::from_millis(TREE_DOUBLE_TAP_WINDOW_MS)
            })
            .unwrap_or(false);

        self.tree.last_tap = if is_double { None } else { Some((key, now)) };
        is_double
    }

    fn dir_has_visible_children(&self, path: &PathBuf) -> bool {
        let Ok(read_dir) = fs::read_dir(path) else {
            return false;
        };

        read_dir.filter_map(|entry| entry.ok()).any(|entry| {
            if self.active_panel_show_hidden() {
                true
            } else {
                !crate::util::classify::is_hidden_entry(&entry)
            }
        })
    }

    fn visible_child_dirs(&self, path: &PathBuf) -> Vec<PathBuf> {
        let Ok(read_dir) = fs::read_dir(path) else {
            return Vec::new();
        };

        read_dir
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                self.active_panel_show_hidden() || !crate::util::classify::is_hidden_entry(entry)
            })
            .map(|entry| entry.path())
            .filter(|p| p.is_dir() && !crate::util::classify::is_symlink(p))
            .collect()
    }

    /// How many levels `path` can be expanded, looking no deeper than `limit`.
    fn max_expand_level_for_dir(&self, path: &PathBuf, limit: usize) -> usize {
        fn walk(app: &App, dir: &PathBuf, level: usize, limit: usize, max_level: &mut usize) {
            *max_level = (*max_level).max(level);
            if level >= limit {
                return;
            }
            for child in app.visible_child_dirs(dir) {
                walk(app, &child, level + 1, limit, max_level);
                if *max_level >= limit {
                    return;
                }
            }
        }

        let mut max_level = 1usize;
        walk(self, path, 1, limit, &mut max_level);
        max_level
    }

    fn selected_or_marked_dir_paths(&self) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        let is_right_panel = self.is_dual_panel_mode() && self.active_panel == DualPanelSide::Right;

        if is_right_panel {
            if !self.right.marked_indices.is_empty() {
                for idx in &self.right.marked_indices {
                    if let Some(entry) = self.right.entries.get(*idx) {
                        let path = entry.path();
                        if path.is_dir() && self.dir_has_visible_children(&path) {
                            dirs.push(path);
                        }
                    }
                }
            } else if let Some(entry) = self.right.entries.get(self.right.selected_index) {
                let path = entry.path();
                if path.is_dir() && self.dir_has_visible_children(&path) {
                    dirs.push(path);
                }
            }
        } else if !self.left.marked_indices.is_empty() {
            for idx in &self.left.marked_indices {
                if let Some(entry) = self.left.entries.get(*idx) {
                    let path = entry.path();
                    if path.is_dir() && self.dir_has_visible_children(&path) {
                        dirs.push(path);
                    }
                }
            }
        } else if let Some(entry) = self.left.entries.get(self.left.selected_index) {
            let path = entry.path();
            if path.is_dir() && self.dir_has_visible_children(&path) {
                dirs.push(path);
            }
        }
        dirs.sort();
        dirs.dedup();
        dirs
    }

    pub(crate) fn expand_tree_on_selected_dirs(&mut self, levels: usize) {
        let targets = self.selected_or_marked_dir_paths();
        if targets.is_empty() {
            self.set_status("tree expand: no non-empty selected folders");
            return;
        }
        let step = levels.max(1);
        for path in targets {
            let current = self.tree.expansion_levels.get(&path).copied().unwrap_or(0);
            let wanted = current.saturating_add(step);
            let level = self.max_expand_level_for_dir(&path, wanted).min(wanted);
            self.tree.expansion_levels.insert(path, level);
        }
        self.clear_status();
        self.refresh_active_panel_entries_or_status();
    }

    pub(crate) fn contract_tree_on_selected_dirs(&mut self, levels: usize) {
        let targets = self.selected_or_marked_dir_paths();
        if targets.is_empty() {
            self.set_status("tree contract: no selected folders");
            return;
        }
        for path in targets {
            let current = self.tree.expansion_levels.get(&path).copied().unwrap_or(0);
            let next = current.saturating_sub(levels.max(1));
            if next == 0 {
                self.tree.expansion_levels.remove(&path);
            } else {
                self.tree.expansion_levels.insert(path, next);
            }
        }
        self.clear_status();
        self.refresh_active_panel_entries_or_status();
    }

    pub(crate) fn collapse_all_tree_expansions(&mut self) {
        self.tree.expansion_levels.clear();
        self.clear_status();
        self.refresh_active_panel_entries_or_status();
    }

    pub(crate) fn expand_tree_to_max_on_selected_dirs(&mut self) {
        let targets = self.selected_or_marked_dir_paths();
        if targets.is_empty() {
            self.set_status("tree expand: no non-empty selected folders");
            return;
        }
        for path in targets {
            let max_expand = self.max_expand_level_for_dir(&path, usize::MAX);
            self.tree.expansion_levels.insert(path, max_expand);
        }
        self.clear_status();
        self.refresh_active_panel_entries_or_status();
    }

    pub(crate) fn parse_path_filter_suffix(raw: &str) -> Option<(String, PathInputFilter)> {
        let trimmed = raw.trim();
        let (base, tail) = trimmed.rsplit_once('/')?;
        if tail.is_empty() {
            return None;
        }

        let base_path = if base.is_empty() && trimmed.starts_with('/') {
            "/".to_string()
        } else {
            base.to_string()
        };

        if let Some(pattern) = tail.strip_prefix('^') {
            return Some((
                base_path,
                PathInputFilter {
                    mode: PathFilterMode::Prefix,
                    pattern: pattern.to_string(),
                },
            ));
        }

        if let Some(pattern) = tail.strip_suffix('$') {
            return Some((
                base_path,
                PathInputFilter {
                    mode: PathFilterMode::Suffix,
                    pattern: pattern.to_string(),
                },
            ));
        }

        if let Some(pattern) = tail.strip_prefix('~') {
            return Some((
                base_path,
                PathInputFilter {
                    mode: PathFilterMode::Contains,
                    pattern: pattern.to_string(),
                },
            ));
        }

        None
    }

    pub(crate) fn begin_input_edit(&mut self, mode: AppMode, initial: String) {
        self.mode = mode;
        self.input_buffer = initial;
        self.input_cursor = self.input_buffer.chars().count();
    }

    pub(crate) fn clear_input_edit(&mut self) {
        self.input_buffer.clear();
        self.input_cursor = 0;
    }

    pub(crate) fn clamp_input_cursor(&mut self) {
        let len = self.input_buffer.chars().count();
        self.input_cursor = self.input_cursor.min(len);
    }

    pub(crate) fn move_selection_delta(&mut self, delta: isize) {
        if self.left.entries.is_empty() {
            return;
        }
        let max_idx = (self.left.entries.len() - 1) as isize;
        let next = ((self.left.selected_index as isize) + delta).clamp(0, max_idx) as usize;
        self.left.selected_index = next;
        self.left.table_state.select(Some(next));
    }

    fn byte_index_for_char(s: &str, char_index: usize) -> usize {
        if char_index == 0 {
            return 0;
        }
        s.char_indices()
            .nth(char_index)
            .map(|(idx, _)| idx)
            .unwrap_or_else(|| s.len())
    }

    pub(crate) fn input_insert_char(&mut self, c: char) {
        self.clamp_input_cursor();
        let insert_at = Self::byte_index_for_char(&self.input_buffer, self.input_cursor);
        self.input_buffer.insert(insert_at, c);
        self.input_cursor = self.input_cursor.saturating_add(1);
    }

    pub(crate) fn input_insert_str(&mut self, s: &str) {
        self.clamp_input_cursor();
        let insert_at = Self::byte_index_for_char(&self.input_buffer, self.input_cursor);
        self.input_buffer.insert_str(insert_at, s);
        self.input_cursor = self.input_cursor.saturating_add(s.chars().count());
    }

    pub(crate) fn input_backspace(&mut self) {
        self.clamp_input_cursor();
        if self.input_cursor == 0 {
            return;
        }
        let start = Self::byte_index_for_char(&self.input_buffer, self.input_cursor - 1);
        let end = Self::byte_index_for_char(&self.input_buffer, self.input_cursor);
        self.input_buffer.drain(start..end);
        self.input_cursor -= 1;
    }

    pub(crate) fn input_delete(&mut self) {
        self.clamp_input_cursor();
        let len = self.input_buffer.chars().count();
        if self.input_cursor >= len {
            return;
        }
        let start = Self::byte_index_for_char(&self.input_buffer, self.input_cursor);
        let end = Self::byte_index_for_char(&self.input_buffer, self.input_cursor + 1);
        self.input_buffer.drain(start..end);
    }

    pub(crate) fn input_move_left(&mut self) {
        self.input_cursor = self.input_cursor.saturating_sub(1);
    }

    pub(crate) fn input_move_right(&mut self) {
        let len = self.input_buffer.chars().count();
        self.input_cursor = (self.input_cursor + 1).min(len);
    }

    pub(crate) fn input_move_home(&mut self) {
        self.input_cursor = 0;
    }

    pub(crate) fn input_move_end(&mut self) {
        self.input_cursor = self.input_buffer.chars().count();
    }
}
