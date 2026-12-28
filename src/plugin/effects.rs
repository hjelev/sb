//! Applying queued [`PluginEffect`]s to the live `App`.
//!
//! Non-terminal effects are applied here in push order. Effects that suspend
//! the TUI (`EditPath`/`ViewPath`/`RunShellWait`) are returned to the caller,
//! because only the key-dispatch layer holds the terminal handle (see
//! `run_plugin_entry` in `run/key_dispatch/browsing.rs`).

use std::path::PathBuf;

use crate::{App, DualPanelSide};

use super::{PluginCtx, PluginEffect};

impl App {
    /// Snapshot the state handed to plugin `entry()` calls and hooks.
    pub(crate) fn plugin_ctx(&self) -> PluginCtx {
        let cwd = self.active_panel_dir();
        let selected = self.active_selected_entry_path();
        let panel = self.active_panel_state();
        // As listed, without asking a possibly slow file system again.
        let selected_type = panel
            .entries
            .get(panel.selected_index)
            .and_then(|e| e.file_type().ok())
            .map(super::api::type_name);
        let other_cwd = self.is_dual_panel_mode().then(|| match self.active_side() {
            DualPanelSide::Left => self.right.dir.clone(),
            DualPanelSide::Right => self.left.dir.clone(),
        });
        PluginCtx {
            cwd,
            selected,
            selected_type,
            marked: panel.marked_entries().map(|e| e.path()).collect(),
            files: panel.marked_or_cursor_paths(),
            panel: match self.active_side() {
                DualPanelSide::Left => "left",
                DualPanelSide::Right => "right",
            },
            other_cwd,
            args: Vec::new(),
            prev_dir: None,
        }
    }

    /// Apply the non-terminal effects in order; returns the TUI-suspending
    /// ones (in order) for the dispatch layer to run, or drops them with a
    /// warning when `allow_terminal` is false (hooks must not suspend the TUI).
    pub(crate) fn apply_plugin_effects(
        &mut self,
        effects: Vec<PluginEffect>,
        allow_terminal: bool,
    ) -> Vec<PluginEffect> {
        let mut terminal_effects = Vec::new();
        for effect in effects {
            if effect.needs_terminal() {
                if allow_terminal {
                    terminal_effects.push(effect);
                } else {
                    self.set_status("plugin: TUI-suspending calls are ignored in hooks");
                }
                continue;
            }
            self.apply_one(effect);
        }
        self.needs_redraw = true;
        terminal_effects
    }

    fn apply_one(&mut self, effect: PluginEffect) {
        match effect {
            PluginEffect::Status(msg) => self.set_status(msg),
            PluginEffect::Cd(path) => {
                let target = self.resolve_plugin_path(path);
                if target.is_dir() {
                    self.try_enter_dir_on_active_panel(target);
                } else {
                    self.set_status(format!("plugin cd: not a directory: {}", target.display()));
                }
            }
            PluginEffect::RefreshDir => {
                if self.right_panel_active() {
                    self.refresh_right_panel_or_report();
                } else {
                    self.refresh_entries_or_status();
                }
            }
            PluginEffect::SelectName(name) => {
                if self.right_panel_active() {
                    self.select_right_entry_named(&name);
                } else {
                    self.select_entry_named(&name);
                }
            }
            PluginEffect::MarkNames(names) => {
                let panel = self.active_panel_state_mut();
                for name in names {
                    if let Some(index) = panel
                        .entries
                        .iter()
                        .position(|e| e.file_name().to_string_lossy() == name)
                    {
                        panel.marked_indices.insert(index);
                    }
                }
                self.start_selected_total_size_scan();
            }
            PluginEffect::ClearMarks => {
                let panel = self.active_panel_state_mut();
                panel.marked_indices.clear();
            }
            PluginEffect::ClipboardSet(paths) => {
                let count = paths.len();
                let resolved: Vec<PathBuf> = paths
                    .into_iter()
                    .map(|p| self.resolve_plugin_path(p))
                    .collect();
                self.clipboard = resolved;
                self.set_status(format!("plugin: {} item(s) in clipboard", count));
            }
            // Terminal effects are filtered out by apply_plugin_effects.
            PluginEffect::EditPath(_)
            | PluginEffect::ViewPath(_)
            | PluginEffect::RunShellWait(_) => {}
        }
    }

    /// Plugin-supplied paths may be relative; resolve them against the active
    /// panel's directory.
    pub(crate) fn resolve_plugin_path(&self, path: PathBuf) -> PathBuf {
        if path.is_absolute() {
            path
        } else {
            self.active_panel_dir().join(path)
        }
    }
}
