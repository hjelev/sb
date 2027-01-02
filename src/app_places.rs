//! The places view: a sidebar with the user's folders, and if wanted bookmarks
//! and remote mounts, left of the list and the preview.

use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Position, Rect};
use ratatui::widgets::TableState;

use crate::util::classify::display_name;
use crate::{App, PlacesGroup, PreviewPaneFocus, RemoteEntry, ViewMode};

/// Fits the longest label of the places with its icon and the frame.
const WIDTH: u16 = 17;
/// What the cursor and mark signs take, which replace the colors.
const NO_COLOR_EXTRA_WIDTH: u16 = 3;
/// In a narrower terminal the list and the preview need all the room.
const MIN_SCREEN_WIDTH: u16 = 60;

#[derive(Clone, PartialEq)]
pub(crate) enum PlaceTarget {
    /// The line above a further group, with its name; nothing to open.
    Heading,
    Folder(PathBuf),
    Remote(RemoteEntry),
}

/// A row of the sidebar.
#[derive(Clone, PartialEq)]
pub(crate) struct Place {
    pub(crate) label: String,
    pub(crate) target: PlaceTarget,
}

impl Place {
    pub(crate) fn folder(label: impl Into<String>, path: PathBuf) -> Self {
        Self {
            label: label.into(),
            target: PlaceTarget::Folder(path),
        }
    }

    fn remote(entry: &RemoteEntry) -> Self {
        let label = match entry {
            // Its alias starts with where it was found, which takes the room.
            RemoteEntry::LocalMount { mount_path, .. } => display_name(mount_path),
            _ => entry.alias().to_string(),
        };
        Self {
            label,
            target: PlaceTarget::Remote(entry.clone()),
        }
    }

    fn heading(group: PlacesGroup) -> Self {
        Self {
            label: group.label().to_string(),
            target: PlaceTarget::Heading,
        }
    }

    pub(crate) fn is_heading(&self) -> bool {
        self.target == PlaceTarget::Heading
    }
}

pub(crate) struct PlacesState {
    /// Which groups to list; changed in the Settings panel.
    pub(crate) shown: Vec<PlacesGroup>,
    /// The folders of the first group, as last looked up.
    folders: Vec<Place>,
    /// The name of the group at the top; the others have a heading.
    pub(crate) title: &'static str,
    /// The rows. The first is never a heading, and a place follows each one.
    pub(crate) list: Vec<Place>,
    /// The row the keys act on while the sidebar has the focus.
    pub(crate) cursor: usize,
    /// The highlighted row and how far the sidebar is scrolled, as last drawn.
    pub(crate) table: TableState,
    /// Where the sidebar was last drawn, if it was.
    pub(crate) area: Option<Rect>,
}

impl Default for PlacesState {
    fn default() -> Self {
        Self {
            shown: vec![PlacesGroup::Places],
            folders: Vec::new(),
            title: PlacesGroup::Places.label(),
            list: Vec::new(),
            cursor: 0,
            table: TableState::default(),
            area: None,
        }
    }
}

impl PlacesState {
    /// Rows may shift: keep the cursor on the same one.
    fn set_list(&mut self, list: Vec<Place>) {
        let old = std::mem::replace(&mut self.list, list);
        let selected = old.get(self.cursor);
        if selected.is_some() && self.list.get(self.cursor) == selected {
            return;
        }
        let same = self.list.iter().position(|place| Some(place) == selected);
        let row = same.unwrap_or(self.cursor.min(self.list.len().saturating_sub(1)));
        let on_heading = self.list.get(row).is_some_and(Place::is_heading);
        self.cursor = row + usize::from(on_heading);
    }
}

fn look_up_folders() -> Vec<Place> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    // Next to our own folder, in the same place for all programs.
    let user_dirs = crate::util::config::config_dir().with_file_name("user-dirs.dirs");
    let user_dirs = std::fs::read_to_string(user_dirs).unwrap_or_default();
    let trash = crate::util::trash::home_trash_files();
    existing_places(home.as_deref(), &user_dirs, trash)
}

/// The places that exist. `user_dirs` is the content of the `user-dirs.dirs`
/// file of xdg-user-dirs, which tells what the folders in `home` are called.
fn existing_places(home: Option<&Path>, user_dirs: &str, trash: Option<PathBuf>) -> Vec<Place> {
    let videos = if cfg!(target_os = "macos") {
        "Movies"
    } else {
        "Videos"
    };
    let mut places = Vec::new();
    if let Some(home) = home {
        places.push(("Home", home.to_path_buf()));
        for (label, key, default) in [
            ("Desktop", "XDG_DESKTOP_DIR", "Desktop"),
            ("Documents", "XDG_DOCUMENTS_DIR", "Documents"),
            ("Downloads", "XDG_DOWNLOAD_DIR", "Downloads"),
            ("Pictures", "XDG_PICTURES_DIR", "Pictures"),
            ("Music", "XDG_MUSIC_DIR", "Music"),
            ("Videos", "XDG_VIDEOS_DIR", videos),
        ] {
            let path = user_dir(user_dirs, key, home).unwrap_or_else(|| home.join(default));
            // Set to the home folder is how one is turned off.
            if path != home {
                places.push((label, path));
            }
        }
    }
    places.push(("Root", PathBuf::from("/")));
    places.extend(trash.map(|path| ("Trash", path)));
    places
        .into_iter()
        .filter(|(_, path)| path.is_dir())
        .map(|(label, path)| Place::folder(label, path))
        .collect()
}

/// The folder a line like `XDG_MUSIC_DIR="$HOME/Music"` sets for `key`.
fn user_dir(user_dirs: &str, key: &str, home: &Path) -> Option<PathBuf> {
    user_dirs.lines().find_map(|line| {
        let (name, value) = line.trim().split_once('=')?;
        if name.trim_end() != key {
            return None;
        }
        let value = value.trim_start().strip_prefix('"')?.strip_suffix('"')?;
        match value.strip_prefix("$HOME") {
            Some("") => Some(home.to_path_buf()),
            Some(below) => Some(home.join(below.strip_prefix('/')?)),
            None => value.starts_with('/').then(|| PathBuf::from(value)),
        }
    })
}

impl App {
    pub(crate) fn is_places_mode(&self) -> bool {
        self.view_mode == ViewMode::Places
    }

    /// The part of `content` the sidebar takes, if it is shown.
    pub(crate) fn places_area(&self, content: Rect) -> Option<Rect> {
        if !self.is_places_mode() || content.width < MIN_SCREEN_WIDTH {
            return None;
        }
        let extra = if self.no_color {
            NO_COLOR_EXTRA_WIDTH
        } else {
            0
        };
        Some(Rect {
            width: WIDTH + extra,
            ..content
        })
    }

    /// What the sidebar leaves of `content`.
    pub(crate) fn beside_places(&self, content: Rect) -> Rect {
        let taken = self.places_area(content).map_or(0, |area| area.width);
        Rect {
            x: content.x + taken,
            width: content.width - taken,
            ..content
        }
    }

    pub(crate) fn places_focused(&self) -> bool {
        self.is_places_mode() && self.preview.pane_focus == PreviewPaneFocus::Places
    }

    /// Put the rows together from what was last looked up.
    pub(crate) fn list_places(&mut self) {
        let mut title = None;
        let mut list = Vec::new();
        for &group in &self.places.shown {
            let places: Vec<Place> = match group {
                PlacesGroup::Places => self.places.folders.clone(),
                PlacesGroup::Bookmarks => self
                    .bookmarks()
                    .iter()
                    .filter_map(|(_, path)| path.clone())
                    .map(|path| Place::folder(display_name(&path), path))
                    .collect(),
                PlacesGroup::Remotes => self.remote.entries.iter().map(Place::remote).collect(),
            };
            if places.is_empty() {
                continue;
            }
            if title.is_some() {
                list.push(Place::heading(group));
            }
            title = title.or(Some(group));
            list.extend(places);
        }
        self.places.title = title
            .or(self.places.shown.first().copied())
            .unwrap_or(PlacesGroup::Places)
            .label();
        self.places.set_list(list);
    }

    /// Look up which places there are now. Not for drawing: it reads the disk.
    pub(crate) fn reload_places(&mut self) {
        let shown = |group| self.places.shown.contains(&group);
        let (bookmarks, remotes) = (shown(PlacesGroup::Bookmarks), shown(PlacesGroup::Remotes));
        if shown(PlacesGroup::Places) {
            self.places.folders = look_up_folders();
        }
        if bookmarks {
            self.refresh_bookmarks_cache();
        }
        if remotes {
            self.collect_remote_entries();
        }
        self.list_places();
    }

    /// As [`Self::reload_places`], and ask rclone for its remotes: for when the
    /// sidebar appears or is to list something else.
    pub(crate) fn load_places(&mut self) {
        if self.places.shown.contains(&PlacesGroup::Remotes) {
            self.request_rclone_remotes();
        }
        self.reload_places();
    }

    /// The group of the selected row of the Settings panel, if it is for one.
    pub(crate) fn selected_places_group(&self) -> Option<PlacesGroup> {
        let row = self
            .settings_selected
            .checked_sub(crate::app_ai::AI_SETTINGS_ROWS)?;
        PlacesGroup::ALL.get(row).copied()
    }

    /// List `group` in the sidebar, or no longer.
    pub(crate) fn toggle_places_group(&mut self, group: PlacesGroup) {
        let shown = group.toggled_in(&self.places.shown);
        self.places.shown.clone_from(&shown);
        if self.is_places_mode() {
            self.load_places();
        }
        self.persist_setting(move |cfg| cfg.places_show = shown);
    }

    /// The folder that opening `place` leads to. None for a remote that is not
    /// mounted.
    pub(crate) fn place_dir<'a>(&'a self, place: &'a Place) -> Option<&'a Path> {
        match &place.target {
            PlaceTarget::Heading => None,
            PlaceTarget::Folder(path) => Some(path),
            PlaceTarget::Remote(entry) => self.remote_mount_path(entry),
        }
    }

    /// The place the list shows; not one it is merely somewhere below.
    pub(crate) fn current_place(&self) -> Option<usize> {
        let is_shown = |place: &Place| self.place_dir(place) == Some(&self.left.dir);
        let places = &self.places;
        // A folder can be listed twice, as a bookmark, too: then the one opened.
        if places.list.get(places.cursor).is_some_and(is_shown) {
            return Some(places.cursor);
        }
        places.list.iter().position(is_shown)
    }

    pub(crate) fn focus_places(&mut self) {
        self.reload_places();
        if let Some(current) = self.current_place() {
            self.places.cursor = current;
        }
        self.preview.pane_focus = PreviewPaneFocus::Places;
    }

    fn open_place(&mut self, index: usize) {
        let Some(place) = self.places.list.get(index) else {
            return;
        };
        let target = place.target.clone();
        self.places.cursor = index;
        self.preview.pane_focus = PreviewPaneFocus::Folder;
        match target {
            PlaceTarget::Heading => {}
            PlaceTarget::Folder(path) => self.try_enter_dir_on_active_panel(path),
            PlaceTarget::Remote(entry) => {
                if self.open_remote_entry(&entry) {
                    self.remote.needs_repaint = true;
                }
            }
        }
        // If it is gone, take it off the list.
        self.reload_places();
    }

    /// To the next row that is not a heading, if there is one.
    fn move_places_cursor(&mut self, down: bool) {
        let places = &self.places;
        let is_place = |row: &usize| !places.list[*row].is_heading();
        let next = if down {
            (places.cursor + 1..places.list.len()).find(is_place)
        } else {
            (0..places.cursor).rev().find(is_place)
        };
        self.places.cursor = next.unwrap_or(places.cursor);
    }

    /// Handle a key while the sidebar has the focus. Returns false for those
    /// that do the same as in the list.
    pub(crate) fn handle_places_key(&mut self, key: KeyEvent) -> bool {
        // Scrolls the preview from any pane.
        let sideways = key.modifiers.contains(KeyModifiers::SHIFT);
        match key.code {
            KeyCode::Up => self.move_places_cursor(false),
            KeyCode::Down => self.move_places_cursor(true),
            KeyCode::Home | KeyCode::PageUp => self.places.cursor = 0,
            KeyCode::End | KeyCode::PageDown => {
                self.places.cursor = self.places.list.len().saturating_sub(1);
            }
            KeyCode::Enter => self.open_place(self.places.cursor),
            KeyCode::Right if !sideways => self.open_place(self.places.cursor),
            // There is nothing further left.
            KeyCode::Left if !sideways => {}
            _ => return false,
        }
        true
    }

    /// Open the clicked place, or focus the sidebar if it was clicked elsewhere.
    /// Returns whether the click was on the sidebar.
    pub(crate) fn handle_places_click(&mut self, at: Position) -> bool {
        let Some(area) = self.places_area_at(at) else {
            return false;
        };
        let rows = Self::inner_with_borders(area);
        let index = rows
            .contains(at)
            .then(|| self.places.table.offset() + (at.y - rows.y) as usize)
            .filter(|&index| {
                let place = self.places.list.get(index);
                place.is_some_and(|place| !place.is_heading())
            });
        match index {
            Some(index) => self.open_place(index),
            None => self.focus_places(),
        }
        true
    }

    /// Returns whether the wheel was turned over the sidebar. The cursor is only
    /// visible, and thus moved, while it has the focus.
    pub(crate) fn handle_places_wheel(&mut self, at: Position, down: bool) -> bool {
        if self.places_area_at(at).is_none() {
            return false;
        }
        if self.places_focused() {
            self.move_places_cursor(down);
        }
        true
    }

    /// The sidebar, if `at` is on it and no dialog is open.
    fn places_area_at(&self, at: Position) -> Option<Rect> {
        self.places
            .area
            .filter(|area| self.mode == crate::AppMode::Browsing && area.contains(at))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home_with(names: &[&str]) -> tempfile::TempDir {
        let home = tempfile::tempdir().unwrap();
        for name in names {
            std::fs::create_dir(home.path().join(name)).unwrap();
        }
        home
    }

    /// Labels of the places and their paths below `home`.
    fn listed(home: &Path, user_dirs: &str, trash: Option<PathBuf>) -> Vec<(String, String)> {
        existing_places(Some(home), user_dirs, trash)
            .into_iter()
            .map(|place| {
                let PlaceTarget::Folder(path) = &place.target else {
                    panic!("{} is no folder", place.label);
                };
                let path = path.strip_prefix(home).unwrap_or(path);
                (place.label, path.to_string_lossy().into_owned())
            })
            .collect()
    }

    fn strings(places: &[(&str, &str)]) -> Vec<(String, String)> {
        let owned = |(label, path): &(&str, &str)| (label.to_string(), path.to_string());
        places.iter().map(owned).collect()
    }

    #[test]
    fn only_places_that_exist_are_listed() {
        let home = home_with(&["Music", "Desktop", "trash"]);
        let home = home.path();
        assert_eq!(
            listed(home, "", Some(home.join("trash"))),
            strings(&[
                ("Home", ""),
                ("Desktop", "Desktop"),
                ("Music", "Music"),
                ("Root", "/"),
                ("Trash", "trash"),
            ])
        );
        assert_eq!(
            listed(home, "", Some(home.join("none"))).last().unwrap().0,
            "Root"
        );
    }

    #[test]
    fn user_folders_may_have_other_names_or_be_turned_off() {
        let home = home_with(&["Музика", "Music", "Desktop", "Pictures"]);
        let elsewhere = tempfile::tempdir().unwrap();
        let user_dirs = format!(
            "# comment\n\
             #XDG_PICTURES_DIR=\"$HOME/none\"\n\
             XDG_MUSIC_DIR=\"$HOME/Музика\"\n\
             XDG_DESKTOP_DIR=\"$HOME/\"\n\
             XDG_VIDEOS_DIR=\"{}\"\n\
             XDG_DOCUMENTS_DIR=\"relative\"\n",
            elsewhere.path().display()
        );
        assert_eq!(
            listed(home.path(), &user_dirs, None),
            strings(&[
                ("Home", ""),
                ("Pictures", "Pictures"),
                ("Music", "Музика"),
                ("Videos", &elsewhere.path().to_string_lossy()),
                ("Root", "/"),
            ])
        );
    }

    #[test]
    fn without_a_home_folder_there_still_is_the_root() {
        let places = existing_places(None, "", None);
        assert_eq!(places.len(), 1);
        assert!(places[0] == Place::folder("Root", "/".into()));
    }
}
