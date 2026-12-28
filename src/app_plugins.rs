//! App-side plugin glue: the per-tick hook diff, the `sb.spawn` result pump,
//! and the Plugins panel state helpers.

use crossterm::event::{KeyCode, KeyEvent};

use std::time::{Duration, Instant};

use crate::plugin::runtime::{Hook, Setup};
use crate::plugin::{PluginMsg, discovery};
use crate::util::config::SbPersistConfig;
use crate::util::keymap::{KeyCombo, KeyMap};
use crate::{App, AppMode};

/// `on_select` fires once the cursor has rested this long, not for every row
/// passed while scrolling.
const SELECT_DEBOUNCE: Duration = Duration::from_millis(150);

impl App {
    /// Load all plugins from the plugins directory, replacing those loaded
    /// before, and fire their `on_start` hooks.
    pub(crate) fn load_plugins(&mut self, cfg: &SbPersistConfig) {
        let sources = discovery::discover(&discovery::plugins_dir());
        self.plugins.load_all(sources, Setup::from_config(cfg));
        if self.plugins.wants_hook(Hook::Start) {
            let ctx = self.plugin_ctx();
            let effects = self.plugins.run_hook(Hook::Start, &ctx);
            self.apply_plugin_effects(effects, false);
        }
    }

    /// Pick up new, changed and deleted plugins and edited settings.
    pub(crate) fn reload_plugins(&mut self) {
        let cfg = match SbPersistConfig::try_load() {
            Ok(cfg) => cfg,
            Err(e) => {
                self.set_status(format!(
                    "plugins not reloaded, can't read the config: {}",
                    e
                ));
                return;
            }
        };
        let selected = self.selected_plugin_command();
        self.load_plugins(&cfg);
        self.plugins_panel.selected = selected
            .and_then(|id| self.plugin_command_ids().iter().position(|i| *i == id))
            .unwrap_or(0);
        self.forget_previews();
        let plugins = &self.plugins.plugins;
        let failed: Vec<&str> = plugins
            .iter()
            .filter(|p| p.last_error.is_some())
            .map(|p| p.source.name.as_str())
            .collect();
        let mut msg = format!("{} plugin(s) reloaded", plugins.len());
        if !failed.is_empty() {
            msg.push_str(&format!(", with errors: {}", failed.join(", ")));
        }
        self.set_status(msg);
    }

    /// Have previews made anew: the previewers changed.
    fn forget_previews(&mut self) {
        self.preview.cache.clear();
        self.remember_preview_scroll();
        self.preview.target_path = None;
    }

    /// Fire `on_cd`/`on_select` hooks by diffing the active panel's dir and
    /// selection against the last observed values. Called once per event-loop
    /// iteration; there is no single choke point for directory changes, so a
    /// tick-diff catches every path (bookmarks, mounts, archives, `~`, ...).
    /// The first tick only records the baseline.
    pub(crate) fn plugin_tick(&mut self) {
        if self.plugins.hooks_running {
            return;
        }
        let wants_cd = self.plugins.wants_hook(Hook::Cd);
        let wants_select = self.plugins.wants_hook(Hook::Select);
        if !wants_cd && !wants_select {
            return;
        }
        let dir = self.active_panel_dir();
        let selected = self.active_selected_entry_path();
        let prev_dir = self.plugins.last_dir.replace(dir.clone());
        let prev_selected = std::mem::replace(&mut self.plugins.last_selected, selected.clone());
        let Some(prev_dir) = prev_dir else {
            return; // baseline tick
        };
        if prev_selected != selected {
            self.plugins.select_due = selected.map(|_| Instant::now() + SELECT_DEBOUNCE);
        }

        self.plugins.hooks_running = true;
        if wants_cd && prev_dir != dir {
            let mut ctx = self.plugin_ctx();
            ctx.prev_dir = Some(prev_dir);
            let effects = self.plugins.run_hook(Hook::Cd, &ctx);
            self.apply_plugin_effects(effects, false);
        }
        if wants_select
            && self
                .plugins
                .select_due
                .take_if(|due| Instant::now() >= *due)
                .is_some()
        {
            let ctx = self.plugin_ctx();
            let effects = self.plugins.run_hook(Hook::Select, &ctx);
            self.apply_plugin_effects(effects, false);
        }
        self.plugins.hooks_running = false;
        // Hook effects may have changed dir/selection again; refresh the
        // baseline so the next tick doesn't re-fire for our own changes.
        self.plugins.last_dir = Some(self.active_panel_dir());
        self.plugins.last_selected = self.active_selected_entry_path();
    }

    /// Drain finished `sb.spawn` jobs and run their Lua callbacks. Returns
    /// true when anything was processed (the event loop repaints then).
    pub(crate) fn pump_plugins(&mut self) -> bool {
        let mut had_work = false;
        while let Some(msg) = self.plugins.poll_spawn() {
            had_work = true;
            let PluginMsg::SpawnDone {
                token,
                plugin,
                status,
                stdout,
                stderr,
            } = msg;
            match self
                .plugins
                .run_spawn_callback(token, &plugin, status, &stdout, &stderr)
            {
                Ok(effects) => {
                    self.apply_plugin_effects(effects, false);
                }
                Err(msg) => self.set_status(format!("plugin {}: {}", plugin, msg)),
            }
        }
        if had_work {
            self.needs_redraw = true;
        }
        had_work
    }

    /// Open the Plugins panel (tab 9).
    pub(crate) fn open_plugins_panel(&mut self) {
        self.plugins_panel.selected = 0;
        self.plugins_panel.key_capture = false;
        self.panel_tab = 9;
        self.mode = AppMode::Plugins;
    }

    /// The commands on the Plugins panel's rows: each plugin (its `entry()`,
    /// if any), followed by its `commands`.
    pub(crate) fn plugin_command_ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        for p in &self.plugins.plugins {
            let name = &p.source.name;
            ids.push(name.clone());
            ids.extend(p.commands.iter().map(|c| format!("{}/{}", name, c.name)));
        }
        ids
    }

    /// Id of the command on the selected Plugins-panel row.
    pub(crate) fn selected_plugin_command(&self) -> Option<String> {
        let mut ids = self.plugin_command_ids();
        let row = self.plugins_panel.selected;
        (row < ids.len()).then(|| ids.swap_remove(row))
    }

    /// Wait for the key to bind to the selected row's command, if it has one.
    pub(crate) fn start_plugin_key_capture(&mut self) {
        let Some(id) = self.selected_plugin_command() else {
            return;
        };
        let has_no_entry = |p: &crate::plugin::LoadedPlugin| {
            p.source.name == id && p.module.is_some() && !p.has_entry
        };
        if self.plugins.plugins.iter().any(has_no_entry) {
            self.set_status(format!("{} has no command of its own to bind", id));
        } else {
            self.plugins_panel.key_capture = true;
        }
    }

    /// Toggle the selected plugin on/off. Enabling (re)loads its script;
    /// disabling drops its bindings/previewers/hooks. Persisted immediately.
    pub(crate) fn toggle_selected_plugin(&mut self) {
        let Some(id) = self.selected_plugin_command() else {
            return;
        };
        let plugin = id.split('/').next().unwrap_or(&id);
        let plugins = &mut self.plugins.plugins;
        let Some(idx) = plugins.iter().position(|p| p.source.name == plugin) else {
            return;
        };
        let p = &mut plugins[idx];
        p.enabled = !p.enabled;
        let (name, enabled) = (p.source.name.clone(), p.enabled);
        if enabled {
            self.plugins.load_plugin(idx);
        } else {
            self.plugins.unload_plugin(idx);
        }
        self.plugins.rebuild_indexes();
        self.plugins.reset_baseline();
        self.forget_previews();
        // The rows of its commands came or went.
        self.plugins_panel.selected = self
            .plugin_command_ids()
            .iter()
            .position(|i| *i == name)
            .unwrap_or(0);
        let result = SbPersistConfig::update(|cfg| {
            cfg.disabled_plugins.retain(|n| n != &name);
            if !enabled {
                cfg.disabled_plugins.push(name.clone());
            }
        });
        if let Err(e) = result {
            self.set_status(format!("failed to save plugin state: {}", e));
        } else {
            self.set_status(format!(
                "plugin {} {}",
                name,
                if enabled { "enabled" } else { "disabled" }
            ));
        }
    }

    /// Handle the key pressed while the Plugins panel captures a binding for
    /// the selected plugin's `entry()`. Mirrors `apply_shortcut_capture`:
    /// reserved keys and conflicts (built-in actions or other plugins) keep
    /// the capture open with an explanatory status.
    pub(crate) fn apply_plugin_key_capture(&mut self, key: KeyEvent) {
        if matches!(key.code, KeyCode::Modifier(_) | KeyCode::Null) {
            return;
        }
        let combo = KeyCombo::from_event(key);
        let Some(name) = self.selected_plugin_command() else {
            self.plugins_panel.key_capture = false;
            return;
        };
        if KeyMap::is_reserved(combo) {
            self.set_status(format!(
                "{} is reserved — press another key (Esc cancels)",
                combo.label()
            ));
            return;
        }
        if let Some(other) = self.keymap.conflict(combo, usize::MAX) {
            self.set_status(format!(
                "{} is already used by \"{}\" — press another key (Esc cancels)",
                combo.label(),
                other.label
            ));
            return;
        }
        if let Some(other) = self.plugins.key_conflict(combo, &name) {
            let msg = format!(
                "{} is already used by plugin \"{}\" — press another key (Esc cancels)",
                combo.label(),
                other
            );
            self.set_status(msg);
            return;
        }
        self.plugins_panel.key_capture = false;
        self.set_plugin_binding(&name, Some(combo));
        self.set_status(format!("{} bound to {}", name, combo.label()));
    }

    /// Remove the selected plugin's key binding.
    pub(crate) fn reset_selected_plugin_key(&mut self) {
        let Some(name) = self.selected_plugin_command() else {
            return;
        };
        if !self.plugins.setup.bindings.contains_key(&name) {
            return;
        }
        self.set_plugin_binding(&name, None);
        self.set_status(format!("{} key binding removed", name));
    }

    /// Build the display rows for the Plugins panel, in the order of
    /// [`Self::plugin_command_ids`].
    pub(crate) fn plugin_panel_rows(&self) -> Vec<crate::ui::panels::PluginRow> {
        let key = |id: &str| self.plugins.setup.bindings.get(id).map(|c| c.label());
        let mut rows = Vec::new();
        for p in &self.plugins.plugins {
            let (state, detail) = if !p.enabled {
                ("off", "disabled (Space to enable)".to_string())
            } else if let Some(err) = &p.last_error {
                ("error", err.clone())
            } else {
                let caps = plugin_capabilities(p);
                let detail = match p.description.as_str() {
                    "" => caps,
                    text => format!("{} ({})", text, caps),
                };
                ("active", detail)
            };
            rows.push(crate::ui::panels::PluginRow {
                name: p.source.name.clone(),
                key: key(&p.source.name),
                state,
                detail,
            });
            for command in &p.commands {
                rows.push(crate::ui::panels::PluginRow {
                    name: format!("  /{}", command.name),
                    key: key(&format!("{}/{}", p.source.name, command.name)),
                    state: "",
                    detail: match command.desc.as_str() {
                        "" => format!("command :{}/{}", p.source.name, command.name),
                        desc => desc.to_string(),
                    },
                });
            }
        }
        rows
    }

    /// Apply and persist a plugin key binding (removal stored as absence).
    fn set_plugin_binding(&mut self, name: &str, combo: Option<KeyCombo>) {
        let bindings = &mut self.plugins.setup.bindings;
        match combo {
            Some(combo) => bindings.insert(name.to_string(), combo),
            None => bindings.remove(name),
        };
        self.plugins.rebuild_indexes();
        let name = name.to_string();
        let result = SbPersistConfig::update(|cfg| match combo {
            Some(c) => {
                cfg.plugin_bindings
                    .insert(name.clone(), c.to_config_string());
            }
            None => {
                cfg.plugin_bindings.remove(&name);
            }
        });
        if let Err(e) = result {
            self.set_status(format!("failed to save plugin bindings: {}", e));
        }
    }
}

/// What a plugin offers, for the Plugins panel.
fn plugin_capabilities(p: &crate::plugin::LoadedPlugin) -> String {
    let mut caps = Vec::new();
    if p.has_entry {
        caps.push("command".to_string());
    }
    if !p.commands.is_empty() {
        caps.push(format!("{} named command(s)", p.commands.len()));
    }
    if !p.preview_exts.is_empty() || !p.preview_names.is_empty() {
        let files: Vec<&str> = p
            .preview_names
            .iter()
            .chain(&p.preview_exts)
            .map(String::as_str)
            .collect();
        caps.push(format!("previewer ({})", files.join(",")));
    }
    let hooks: Vec<&str> = [
        (p.hooks.start, "start"),
        (p.hooks.cd, "cd"),
        (p.hooks.select, "select"),
        (p.hooks.quit, "quit"),
    ]
    .into_iter()
    .filter_map(|(on, name)| on.then_some(name))
    .collect();
    if !hooks.is_empty() {
        caps.push(format!("hooks ({})", hooks.join(",")));
    }
    if caps.is_empty() {
        caps.push("no capabilities".to_string());
    }
    caps.join(", ")
}
