//! Which shortcuts the footer offers: those that make sense right now.
use super::*;
use crate::util::keymap::Action;

pub(crate) struct FooterShortcut {
    pub(crate) event: KeyEvent,
    pub(crate) key: String,
    pub(crate) label: &'static str,
}

impl FooterShortcut {
    fn action(app: &App, action: Action, label: &'static str) -> Self {
        let combo = app.keymap.combo_for(action);
        Self {
            event: KeyEvent::new(combo.code, combo.mods),
            key: combo.label(),
            label,
        }
    }

    pub(crate) fn width(&self, nerd_font: bool) -> usize {
        ui::panels::shortcut_width(&self.key, self.label, nerd_font)
    }
}

/// The most shortcuts shown besides those that are always there.
const MAX_CONTEXT: usize = 6;

/// The shortcuts for what is on the screen, as far as they fit into `width`
/// columns, one space apart.
pub(crate) fn footer_shortcuts(app: &App, width: usize) -> Vec<FooterShortcut> {
    let nerd_font = app.nerd_font_active;
    let mut used = 0;
    let mut fits = |shortcut: &FooterShortcut| {
        let gap = usize::from(used > 0);
        let needed = used + gap + shortcut.width(nerd_font);
        if needed <= width {
            used = needed;
        }
        needed <= width
    };
    if app.mode != AppMode::Browsing {
        let mut keys = app.installer_choices();
        if keys.is_empty() {
            keys = dialog_keys(app).to_vec();
        } else {
            keys.push(("Esc", "Cancel"));
        }
        let keys = keys.into_iter().filter_map(|(key, label)| {
            Some(FooterShortcut {
                event: ui::panels::footer_key_label_to_event(key)?,
                key: key.to_string(),
                label,
            })
        });
        return keys.take_while(fits).collect();
    }
    // Help comes first, as it lists everything that isn't shown.
    let mut optional = |action, label| {
        let shortcut = FooterShortcut::action(app, action, label);
        fits(&shortcut).then_some(shortcut)
    };
    let help = optional(Action::Help, "Help");
    let mut shown: Vec<_> = context_actions(app)
        .into_iter()
        .take(MAX_CONTEXT)
        .map_while(|(action, label)| optional(action, label))
        .collect();
    let mode = optional(Action::TogglePreview, "Mode");
    let quit = optional(Action::Quit, "Quit");
    shown.extend([mode, help, quit].into_iter().flatten());
    shown
}

/// What to do with the copied, the marked or the selected items, the most
/// useful first.
fn context_actions(app: &App) -> Vec<(Action, &'static str)> {
    let panel = app.active_panel_state();
    let dual = app.is_dual_panel_mode();
    let marked = panel.marked_indices.len();
    let mut actions = Vec::new();
    if !app.clipboard.is_empty() {
        actions.push((Action::Paste, "Paste"));
        if !dual {
            actions.push((Action::Move, "Move here"));
        }
    }
    let Some(cursor) = panel.entry_render_cache.get(panel.selected_index) else {
        actions.extend([(Action::NewFile, "New"), (Action::FzfFind, "Find")]);
        return actions;
    };
    let is_archive = |name: &str| App::is_supported_archive(std::path::Path::new(name));
    if marked == 0 && !cursor.leads_to_dir {
        if is_archive(&cursor.raw_name) {
            actions.push((Action::Zip, "Extract"));
        } else {
            actions.push((Action::Edit, "Edit"));
        }
    }
    actions.push((Action::Copy, "Copy"));
    if dual {
        // Straight to the other panel; elsewhere items are copied first.
        actions.push((Action::Move, "Move"));
    }
    actions.push((Action::Delete, "Delete"));
    if marked < 2 || app.integration_active("vidir") {
        actions.push((Action::Rename, "Rename"));
    }
    if marked > 0 {
        let mut names = panel
            .marked_indices
            .iter()
            .filter_map(|&idx| panel.entry_render_cache.get(idx));
        if names.all(|entry| is_archive(&entry.raw_name)) {
            actions.push((Action::Zip, "Extract"));
        } else if app.integration_active("zip") {
            actions.push((Action::Zip, "Compress"));
        }
        actions.push((Action::CopyPaths, "Copy path"));
    } else {
        if cursor.leads_to_dir {
            actions.push((Action::NewFile, "New"));
        } else {
            actions.push((Action::OpenDefault, "Open"));
        }
        actions.push((Action::FzfFind, "Find"));
    }
    actions
}

/// The keys of the open dialog; none if it shows them all itself.
fn dialog_keys(app: &App) -> &'static [(&'static str, &'static str)] {
    use AppMode::*;
    match app.mode {
        PathEditing => &[("Enter", "Go"), ("Esc", "Cancel")],
        FolderFilter => &[("Enter", "To the list"), ("Esc", "Clear")],
        CommandInput => &[("Enter", "Run"), ("Esc", "Cancel")],
        GitCommitMessage => &[
            ("Enter", "Commit + push"),
            ("Ctrl+G", "Write with AI"),
            ("Esc", "Cancel"),
        ],
        GitTagInput => &[("Enter", "Create + push"), ("Esc", "Cancel")],
        DownloadInput | DownloadNaming => &[("Enter", "Download"), ("Esc", "Cancel")],
        NoteEditing | BookmarkEditing => &[("Enter", "Save"), ("Esc", "Cancel")],
        Renaming => &[("Enter", "Rename"), ("Esc", "Cancel")],
        PasteRenaming => &[("Enter", "Paste"), ("Esc", "Cancel")],
        NewFile | NewFolder | ArchiveCreate => &[("Enter", "Create"), ("Esc", "Cancel")],
        ConfirmDelete if app.confirm_delete.has_trash => {
            &[("t", "Trash"), ("y", "Delete forever"), ("Esc", "Cancel")]
        }
        ConfirmDelete => &[("y", "Delete forever"), ("Esc", "Cancel")],
        ConfirmDeleteBookmark => &[("y", "Delete"), ("Esc", "Cancel")],
        ConfirmExtract => &[("y", "Extract"), ("Esc", "Cancel")],
        ConfirmDownloadOverwrite => &[("y", "Overwrite"), ("Esc", "Cancel")],
        ConfirmIntegrationInstall => &[("y", "Install"), ("Esc", "Cancel")],
        ConfirmQuit => &[
            ("y", "Stop and quit"),
            ("s", "Stop, but stay"),
            ("Esc", "Keep going"),
        ],
        PasteConflict => match &app.transfer.paste_conflict {
            Some(conflict) if !conflict.can_overwrite() => &[
                ("s", "Skip"),
                ("r", "Rename"),
                ("Esc", "Stop"),
                ("S", "Skip all"),
            ],
            _ => &[
                ("o", "Overwrite"),
                ("s", "Skip"),
                ("r", "Rename"),
                ("Esc", "Stop"),
                ("O", "Overwrite all"),
                ("S", "Skip all"),
            ],
        },
        PluginDialog => app.plugin_dialog_keys(),
        ItemMenu => &[("Enter", "Choose"), ("Esc", "Close")],
        Organize if app.organize.plan.is_some() => &[("y", "Move files"), ("Esc", "Cancel")],
        Organize => &[("Esc", "Cancel")],
        _ => &[],
    }
}
