//! The plugin runtime: owns the main-thread Lua states, loads plugin module
//! tables, and runs `entry()`/hooks/spawn-callbacks with contained errors.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use mlua::{Lua, Table};

use crate::util::command::{CaptureLimits, output_with_limits};
use crate::util::config::SbPersistConfig;
use crate::util::keymap::KeyCombo;

use super::api::{self, ApiState, CallKind, SpawnReq};
use super::limit::{CPU_LIMIT, limited};
use super::{
    LoadedPlugin, PluginCommand, PluginCtx, PluginEffect, PluginHooks, PluginMsg, PluginSource,
    PreviewerReg,
};

/// Upper bound for one `sb.spawn` job. A hung command would otherwise hold
/// its worker thread (and the plugin's pending callback) forever.
const SPAWN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);

/// Prefix of the functions in the `commands` table for `call_module_fn`.
const COMMANDS: &str = "commands.";

/// Which event hook to fire (see [`PluginRuntime::run_hook`]).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hook {
    Start,
    Cd,
    Select,
    Quit,
}

/// A loaded plugin's own Lua state.
pub(crate) struct PluginLua {
    lua: Lua,
    /// The table the script returned.
    module: Table,
    api: Rc<ApiState>,
}

/// What the user configured for plugins.
#[derive(Default)]
pub(crate) struct Setup {
    pub disabled: Vec<String>,
    /// Command id (see [`split_id`]) → key.
    pub bindings: HashMap<String, KeyCombo>,
    /// `<plugin>/<setting>` → value.
    pub settings: HashMap<String, String>,
}

impl Setup {
    pub fn from_config(cfg: &SbPersistConfig) -> Self {
        Self {
            disabled: cfg.disabled_plugins.clone(),
            bindings: cfg
                .plugin_bindings
                .iter()
                .filter_map(|(id, combo)| Some((id.clone(), KeyCombo::parse(combo)?)))
                .collect(),
            settings: cfg.plugin_settings.clone(),
        }
    }

    /// Just the settings of `plugin`.
    fn settings_of(&self, plugin: &str) -> HashMap<String, String> {
        self.settings
            .iter()
            .filter_map(|(id, value)| match id.split_once('/')? {
                (name, key) if name == plugin => Some((key.to_string(), value.clone())),
                _ => None,
            })
            .collect()
    }
}

/// Split a command id: `<plugin>` is the plugin's `entry()`,
/// `<plugin>/<command>` one of its `commands`.
fn split_id(id: &str) -> (&str, Option<&str>) {
    match id.split_once('/') {
        Some((plugin, command)) => (plugin, Some(command)),
        None => (id, None),
    }
}

/// An `sb.spawn` job in flight.
struct Job {
    plugin: String,
    /// See [`SpawnReq::id`].
    id: Option<String>,
    cancel: Arc<AtomicBool>,
    callback: Option<PendingCallback>,
}

/// The Lua side of an `sb.spawn` job in flight.
struct PendingCallback {
    /// Kept alive even if the plugin is reloaded meanwhile.
    owner: Rc<PluginLua>,
    callback: mlua::Function,
    /// Where the job ran; jobs started by the callback run there too.
    cwd: PathBuf,
}

pub(crate) struct PluginRuntime {
    pub plugins: Vec<LoadedPlugin>,
    pub setup: Setup,
    /// Key → command id, resolved after the built-in keymap misses.
    pub keymap: HashMap<KeyCombo, String>,
    /// Last observed active-panel dir / selected path, for hook tick-diffing.
    pub last_dir: Option<PathBuf>,
    pub last_selected: Option<PathBuf>,
    /// When to fire `on_select` for the last cursor move.
    pub select_due: Option<std::time::Instant>,
    /// Re-entrancy guard: set while hook effects are being applied so a hook's
    /// own `sb.cd` cannot recurse within the same tick.
    pub hooks_running: bool,
    spawn_tx: Sender<PluginMsg>,
    pub spawn_rx: Receiver<PluginMsg>,
    /// In-flight `sb.spawn` jobs by token.
    jobs: HashMap<u64, Job>,
    next_token: u64,
    /// Cached previewer registrations (rebuilt on load/enable changes).
    previewer_cache: Vec<PreviewerReg>,
    /// Set when `sb.confirm`/`sb.input` suspended and resumed the terminal
    /// during the last `entry()` call; the caller must `terminal.clear()`.
    terminal_dirty: bool,
}

impl PluginRuntime {
    /// Discover nothing, load nothing — an inert runtime (used before init
    /// and in tests that don't touch plugins).
    pub fn empty() -> Self {
        let (spawn_tx, spawn_rx) = channel();
        Self {
            plugins: Vec::new(),
            setup: Setup::default(),
            keymap: HashMap::new(),
            last_dir: None,
            last_selected: None,
            select_due: None,
            hooks_running: false,
            spawn_tx,
            spawn_rx,
            jobs: HashMap::new(),
            next_token: 1,
            previewer_cache: Vec::new(),
            terminal_dirty: false,
        }
    }

    /// Take (and clear) whether `sb.confirm`/`sb.input` touched the terminal
    /// during the last `entry()` call.
    pub(crate) fn take_terminal_dirty(&mut self) -> bool {
        std::mem::take(&mut self.terminal_dirty)
    }

    /// Build a runtime from discovered sources, see [`Self::load_all`].
    #[cfg(test)]
    pub fn init(sources: Vec<PluginSource>, setup: Setup) -> Self {
        let mut rt = Self::empty();
        rt.load_all(sources, setup);
        rt
    }

    /// (Re)load everything: every enabled plugin with its `setup()`, key
    /// bindings and settings. Load errors are recorded per plugin, never
    /// fatal. Jobs in flight go on, and call back into the old code.
    pub fn load_all(&mut self, sources: Vec<PluginSource>, setup: Setup) {
        self.setup = setup;
        self.plugins.clear();
        for source in sources {
            let enabled = !self.setup.disabled.contains(&source.name);
            self.plugins.push(LoadedPlugin {
                source,
                enabled,
                description: String::new(),
                has_entry: false,
                commands: Vec::new(),
                preview_exts: Vec::new(),
                preview_names: Vec::new(),
                hooks: PluginHooks::default(),
                module: None,
                last_error: None,
                error_from: String::new(),
            });
        }
        for idx in 0..self.plugins.len() {
            if self.plugins[idx].enabled {
                self.load_plugin(idx);
            }
        }
        self.rebuild_indexes();
        self.reset_baseline();
    }

    /// Forget which dir and selection the hooks have seen, so that hooks
    /// loaded just now don't fire for earlier changes.
    pub fn reset_baseline(&mut self) {
        self.last_dir = None;
        self.last_selected = None;
        self.select_due = None;
    }

    /// Drop everything loaded from a plugin's script.
    pub fn unload_plugin(&mut self, idx: usize) {
        let p = &mut self.plugins[idx];
        p.module = None;
        p.last_error = None;
        p.description.clear();
        p.has_entry = false;
        p.commands.clear();
        p.preview_exts.clear();
        p.preview_names.clear();
        p.hooks = PluginHooks::default();
    }

    /// (Re)load one plugin's script: evaluate it to a module table in a fresh
    /// Lua state, inspect its capabilities, and run `setup()` if present.
    /// Clears any previous error/module. Call [`Self::rebuild_indexes`] after.
    pub fn load_plugin(&mut self, idx: usize) {
        self.unload_plugin(idx);
        let p = &mut self.plugins[idx];
        let settings = self.setup.settings_of(&p.source.name);
        let lua = Lua::new();
        let result = limited(&lua, CPU_LIMIT, None, || {
            Self::load_into(p, &lua, settings).map_err(|e| e.to_string())
        });
        p.record("load", &result);
    }

    fn load_into(
        p: &mut LoadedPlugin,
        lua: &Lua,
        settings: HashMap<String, String>,
    ) -> mlua::Result<()> {
        let code = std::fs::read_to_string(&p.source.script).map_err(mlua::Error::runtime)?;
        let api = Rc::new(ApiState::default());
        let dir = plugin_dir_of(&p.source);
        let sb = api::build_sb_table(lua, &p.source.name, dir, settings, &api)?;
        lua.globals().set("sb", sb)?;
        api::add_plugin_modules(lua, &p.source.script)?;
        let module: Table = lua
            .load(&code)
            .set_name(format!("@{}", p.source.name))
            .eval()?;
        let has = |name: &str| module.get::<mlua::Function>(name).is_ok();
        p.has_entry = has("entry");
        p.hooks = PluginHooks {
            start: has("on_start"),
            cd: has("on_cd"),
            select: has("on_select"),
            quit: has("on_quit"),
        };
        if has("peek")
            && let Ok(preview) = module.get::<Table>("preview")
        {
            let list = |key: &str| preview.get::<Vec<String>>(key).unwrap_or_default();
            p.preview_exts = list("exts")
                .into_iter()
                .map(|e| e.trim_start_matches('.').to_lowercase())
                .filter(|e| !e.is_empty())
                .collect();
            p.preview_names = list("names")
                .into_iter()
                .map(|n| n.to_lowercase())
                .collect();
        }
        if let Ok(text) = module.get::<String>("description") {
            p.description = text.split_whitespace().collect::<Vec<_>>().join(" ");
        }
        if let Ok(commands) = module.get::<Table>("commands") {
            for pair in commands.pairs::<String, mlua::Value>() {
                let (name, value) = pair?;
                // Must be fit for a config line and for `:<plugin>/<command>`.
                if name.is_empty() || name.contains(|c: char| c.is_whitespace() || c == '=') {
                    return Err(mlua::Error::runtime(format!("bad command name '{name}'")));
                }
                let desc = match &value {
                    mlua::Value::Function(_) => String::new(),
                    mlua::Value::Table(t) if t.get::<mlua::Function>("run").is_ok() => {
                        t.get::<Option<String>>("desc")?.unwrap_or_default()
                    }
                    _ => {
                        return Err(mlua::Error::runtime(format!(
                            "command '{name}' must be a function or have a `run` function"
                        )));
                    }
                };
                p.commands.push(PluginCommand { name, desc });
            }
            p.commands.sort_by(|a, b| a.name.cmp(&b.name));
        }
        let setup = module.get::<mlua::Function>("setup");
        p.module = Some(Rc::new(PluginLua {
            lua: lua.clone(),
            module,
            api,
        }));
        if let Ok(setup) = setup {
            setup.call::<()>(())?;
        }
        Ok(())
    }

    /// Rebuild the key-binding map and previewer cache from plugin state.
    /// Disabled or errored plugins contribute nothing.
    pub fn rebuild_indexes(&mut self) {
        self.keymap.clear();
        self.previewer_cache.clear();
        for p in &self.plugins {
            if !p.enabled || p.module.is_none() {
                continue;
            }
            let entry = p.has_entry.then(|| p.source.name.clone());
            let commands = p
                .commands
                .iter()
                .map(|c| format!("{}/{}", p.source.name, c.name));
            for id in entry.into_iter().chain(commands) {
                if let Some(combo) = self.setup.bindings.get(&id) {
                    self.keymap.entry(*combo).or_insert(id);
                }
            }
            if !p.preview_exts.is_empty() || !p.preview_names.is_empty() {
                self.previewer_cache.push(PreviewerReg {
                    plugin: p.source.name.clone(),
                    script: p.source.script.clone(),
                    exts: p.preview_exts.clone(),
                    names: p.preview_names.clone(),
                    settings: self.setup.settings_of(&p.source.name),
                });
            }
        }
    }

    pub fn resolve_key(&self, combo: KeyCombo) -> Option<&str> {
        self.keymap.get(&combo).map(String::as_str)
    }

    /// The command other than `id` that has the key `combo`. Counts disabled
    /// plugins, but not plugins and commands that no longer exist.
    pub fn key_conflict(&self, combo: KeyCombo, id: &str) -> Option<&str> {
        let exists = |other: &str| {
            let (name, command) = split_id(other);
            self.plugins.iter().any(|p| {
                p.source.name == name
                    && (p.module.is_none()
                        || match command {
                            Some(command) => p.commands.iter().any(|c| c.name == command),
                            None => p.has_entry,
                        })
            })
        };
        self.setup
            .bindings
            .iter()
            .find(|(other, key)| **key == combo && *other != id && exists(other))
            .map(|(other, _)| other.as_str())
    }

    pub fn previewer_regs(&self) -> Vec<PreviewerReg> {
        self.previewer_cache.clone()
    }

    /// Whether any plugin registered the given hook (lets the tick skip
    /// snapshot/diff work entirely when nothing listens).
    pub fn wants_hook(&self, hook: Hook) -> bool {
        self.plugins.iter().any(|p| {
            p.enabled
                && p.module.is_some()
                && match hook {
                    Hook::Start => p.hooks.start,
                    Hook::Cd => p.hooks.cd,
                    Hook::Select => p.hooks.select,
                    Hook::Quit => p.hooks.quit,
                }
        })
    }

    pub fn has_pending_spawns(&self) -> bool {
        !self.jobs.is_empty()
    }

    /// Run the command `id` (see [`split_id`]). Returns the queued effects, or
    /// the error message (also recorded on the plugin).
    pub fn run_entry(&mut self, id: &str, ctx: &PluginCtx) -> Result<Vec<PluginEffect>, String> {
        let (name, command) = split_id(id);
        let idx = self
            .plugins
            .iter()
            .position(|p| p.source.name == name)
            .ok_or_else(|| format!("no plugin named '{}'", name))?;
        {
            let p = &self.plugins[idx];
            if !p.enabled {
                return Err(format!("plugin '{}' is disabled", name));
            }
            if p.module.is_none() {
                return Err(p
                    .last_error
                    .clone()
                    .unwrap_or_else(|| format!("plugin '{}' failed to load", name)));
            }
            let known = || {
                let names: Vec<&str> = p.commands.iter().map(|c| c.name.as_str()).collect();
                match names.is_empty() {
                    true => String::new(),
                    false => format!("; its commands: {}", names.join(", ")),
                }
            };
            match command {
                None if !p.has_entry => return Err(format!("no entry(){}", known())),
                Some(command) if !p.commands.iter().any(|c| c.name == command) => {
                    return Err(format!("no command '{}'{}", command, known()));
                }
                _ => {}
            }
        }
        let function = match command {
            Some(command) => format!("{COMMANDS}{command}"),
            None => "entry".to_string(),
        };
        let result = self.call_module_fn(idx, &function, ctx, CallKind::Entry);
        self.plugins[idx].record(&function, &result);
        result
    }

    /// Fire a hook on every plugin that registered it; effects from all plugins
    /// are concatenated in plugin order. Per-plugin errors are recorded, and
    /// new ones reported: not each time, `on_select` runs all the time.
    pub fn run_hook(&mut self, hook: Hook, ctx: &PluginCtx) -> Vec<PluginEffect> {
        let fn_name = match hook {
            Hook::Start => "on_start",
            Hook::Cd => "on_cd",
            Hook::Select => "on_select",
            Hook::Quit => "on_quit",
        };
        let mut all = Vec::new();
        for idx in 0..self.plugins.len() {
            let wants = {
                let p = &self.plugins[idx];
                p.enabled
                    && p.module.is_some()
                    && match hook {
                        Hook::Start => p.hooks.start,
                        Hook::Cd => p.hooks.cd,
                        Hook::Select => p.hooks.select,
                        Hook::Quit => p.hooks.quit,
                    }
            };
            if !wants {
                continue;
            }
            let result = self.call_module_fn(idx, fn_name, ctx, CallKind::Background);
            let p = &mut self.plugins[idx];
            let is_new = p.record(fn_name, &result);
            match result {
                Ok(mut effects) => all.append(&mut effects),
                Err(msg) if is_new => all.push(PluginEffect::Status(format!(
                    "plugin {}: {}",
                    p.source.name, msg
                ))),
                Err(_) => {}
            }
        }
        all
    }

    /// Invoke `module.<fn_name>(ctx)`, or a command ([`COMMANDS`]); starts the queued spawn requests
    /// afterwards.
    fn call_module_fn(
        &mut self,
        idx: usize,
        fn_name: &str,
        ctx: &PluginCtx,
        kind: CallKind,
    ) -> Result<Vec<PluginEffect>, String> {
        let p = &self.plugins[idx];
        let name = p.source.name.clone();
        let Some(owner) = p.module.clone() else {
            return Err(format!("plugin '{}' is not loaded", name));
        };
        self.call_lua(&owner, &name, &ctx.cwd, kind, || {
            let func: mlua::Function = match fn_name.strip_prefix(COMMANDS) {
                None => owner.module.get(fn_name)?,
                Some(command) => match owner.module.get::<Table>("commands")?.get(command)? {
                    mlua::Value::Table(t) => t.get("run")?,
                    other => mlua::FromLua::from_lua(other, &owner.lua)?,
                },
            };
            func.call::<()>(api::ctx_table(&owner.lua, ctx)?)
        })
    }

    /// Run `call`, which calls into `owner`, and collect what it asked for
    /// through the `sb` table. Spawned jobs run in `cwd`.
    fn call_lua(
        &mut self,
        owner: &Rc<PluginLua>,
        plugin_name: &str,
        cwd: &Path,
        kind: CallKind,
        call: impl FnOnce() -> mlua::Result<()>,
    ) -> Result<Vec<PluginEffect>, String> {
        owner.api.kind.set(kind);
        let result = limited(&owner.lua, CPU_LIMIT, None, call).map_err(|e| e.to_string());
        for req in owner.api.spawns.take() {
            self.start_spawn(owner, plugin_name, cwd, req);
        }
        self.terminal_dirty |= owner.api.terminal_dirty.take();
        let effects = owner.api.effects.take();
        result.map(|()| effects)
    }

    /// Start one `sb.spawn` job on a worker thread; the result comes back
    /// through the shared channel drained by `poll_spawn`.
    fn start_spawn(&mut self, owner: &Rc<PluginLua>, plugin_name: &str, cwd: &Path, req: SpawnReq) {
        let token = self.next_token;
        self.next_token += 1;
        if req.id.is_some() {
            for job in self.jobs.values_mut() {
                if job.id == req.id && job.plugin == plugin_name {
                    job.cancel.store(true, Ordering::Relaxed);
                    // Its result may already be on the way.
                    job.callback = None;
                }
            }
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let callback = req.callback.map(|callback| PendingCallback {
            owner: Rc::clone(owner),
            callback,
            cwd: cwd.to_path_buf(),
        });
        self.jobs.insert(
            token,
            Job {
                plugin: plugin_name.to_string(),
                id: req.id,
                cancel: Arc::clone(&cancel),
                callback,
            },
        );
        let tx = self.spawn_tx.clone();
        let plugin = plugin_name.to_string();
        let mut command = req.cmd.to_command();
        command.current_dir(cwd);
        std::thread::spawn(move || {
            let limits = CaptureLimits {
                timeout: SPAWN_TIMEOUT,
                cancel: Some(&cancel),
                ..CaptureLimits::default()
            };
            let output = output_with_limits(command, limits);
            let msg = match output {
                Ok(out) => PluginMsg::SpawnDone {
                    token,
                    plugin,
                    status: out.status.code().unwrap_or(-1),
                    stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
                    stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
                },
                Err(e) => PluginMsg::SpawnDone {
                    token,
                    plugin,
                    status: -1,
                    stdout: String::new(),
                    stderr: e.to_string(),
                },
            };
            let _ = tx.send(msg);
        });
    }

    /// Non-blocking poll of finished `sb.spawn` jobs. Pass each on to
    /// [`Self::run_spawn_callback`].
    pub fn poll_spawn(&mut self) -> Option<PluginMsg> {
        self.spawn_rx.try_recv().ok()
    }

    /// Invoke the stored Lua callback for a finished spawn (if any) with a
    /// `{ status, stdout, stderr }` table; returns its queued effects.
    pub fn run_spawn_callback(
        &mut self,
        token: u64,
        plugin: &str,
        status: i32,
        stdout: &str,
        stderr: &str,
    ) -> Result<Vec<PluginEffect>, String> {
        let Some(pending) = self.jobs.remove(&token).and_then(|job| job.callback) else {
            return Ok(Vec::new());
        };
        let PendingCallback {
            owner,
            callback,
            cwd,
        } = pending;
        let result = self.call_lua(&owner, plugin, &cwd, CallKind::Background, || {
            let res = owner.lua.create_table()?;
            res.set("status", status)?;
            res.set("stdout", stdout)?;
            res.set("stderr", stderr)?;
            callback.call::<()>(res)
        });
        if let Some(p) = self.plugins.iter_mut().find(|p| p.source.name == plugin) {
            p.record("sb.spawn callback", &result);
        }
        result
    }
}

/// The directory `sb.plugin_dir()` reports: the plugin's own directory for
/// the `<name>/main.lua` form, or the plugins root for flat files.
fn plugin_dir_of(source: &PluginSource) -> PathBuf {
    source
        .script
        .parent()
        .map(PathBuf::from)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_plugin(dir: &std::path::Path, name: &str, body: &str) -> PluginSource {
        let script = dir.join(format!("{}.lua", name));
        std::fs::write(&script, body).unwrap();
        PluginSource {
            name: name.to_string(),
            script,
        }
    }

    fn bind(id: &str) -> Setup {
        Setup {
            bindings: [(id.to_string(), KeyCombo::parse("ctrl+t").unwrap())].into(),
            ..Setup::default()
        }
    }

    fn ctx() -> PluginCtx {
        PluginCtx {
            cwd: PathBuf::from("/tmp"),
            selected: Some(PathBuf::from("/tmp/file.txt")),
            files: vec![PathBuf::from("/tmp/file.txt")],
            panel: "left",
            ..PluginCtx::default()
        }
    }

    #[test]
    fn entry_effects_are_collected_in_order() {
        let tmp = tempfile::tempdir().unwrap();
        let src = write_plugin(
            tmp.path(),
            "demo",
            r#"
            local M = {}
            function M.entry(ctx)
                sb.notify("hi " .. ctx.name)
                sb.cd("/tmp")
                sb.refresh()
            end
            return M
            "#,
        );
        let mut rt = PluginRuntime::init(vec![src], Setup::default());
        let effects = rt.run_entry("demo", &ctx()).unwrap();
        assert_eq!(
            effects,
            vec![
                PluginEffect::Status("hi file.txt".to_string()),
                PluginEffect::Cd(PathBuf::from("/tmp")),
                PluginEffect::RefreshDir,
            ]
        );
    }

    #[test]
    fn lua_error_is_contained_and_recorded() {
        let tmp = tempfile::tempdir().unwrap();
        let src = write_plugin(
            tmp.path(),
            "boom",
            "local M = {}\nfunction M.entry(ctx) error('kaboom') end\nreturn M",
        );
        let mut rt = PluginRuntime::init(vec![src], Setup::default());
        let err = rt.run_entry("boom", &ctx()).unwrap_err();
        assert!(err.contains("kaboom"), "got: {err}");
        assert!(
            rt.plugins[0]
                .last_error
                .as_deref()
                .unwrap()
                .contains("kaboom")
        );
    }

    #[test]
    fn load_error_is_recorded_not_fatal() {
        let tmp = tempfile::tempdir().unwrap();
        let src = write_plugin(tmp.path(), "broken", "this is not lua ((");
        let rt = PluginRuntime::init(vec![src], Setup::default());
        assert!(rt.plugins[0].last_error.is_some());
        assert!(rt.plugins[0].module.is_none());
    }

    #[test]
    fn disabled_plugin_is_not_loaded_or_bound() {
        let tmp = tempfile::tempdir().unwrap();
        let src = write_plugin(
            tmp.path(),
            "off",
            "local M = {}\nfunction M.entry() end\nreturn M",
        );
        let setup = Setup {
            disabled: vec!["off".to_string()],
            ..bind("off")
        };
        let rt = PluginRuntime::init(vec![src], setup);
        assert!(rt.plugins[0].module.is_none());
        assert!(rt.plugins[0].last_error.is_none());
        assert!(rt.keymap.is_empty());
    }

    #[test]
    fn capabilities_and_bindings_are_inspected() {
        let tmp = tempfile::tempdir().unwrap();
        let src = write_plugin(
            tmp.path(),
            "caps",
            r#"
            local M = {}
            M.preview = { exts = { "TXT", ".md" } }
            function M.entry() end
            function M.peek() end
            function M.on_cd() end
            return M
            "#,
        );
        let rt = PluginRuntime::init(vec![src], bind("caps"));
        let p = &rt.plugins[0];
        assert!(p.has_entry);
        assert_eq!(p.preview_exts, ["txt", "md"]);
        assert!(p.hooks.cd && !p.hooks.start);
        let combo = KeyCombo::parse("ctrl+t").unwrap();
        assert_eq!(rt.resolve_key(combo), Some("caps"));
        assert_eq!(rt.previewer_regs().len(), 1);
    }

    #[test]
    fn setup_runs_once_at_load() {
        let tmp = tempfile::tempdir().unwrap();
        let marker = tmp.path().join("marker");
        let src = write_plugin(
            tmp.path(),
            "init",
            &format!(
                "local M = {{}}\nfunction M.setup() io.open('{}', 'w'):close() end\nreturn M",
                marker.display()
            ),
        );
        let _rt = PluginRuntime::init(vec![src], Setup::default());
        assert!(marker.exists());
    }

    #[test]
    fn hook_effects_concatenate_across_plugins() {
        let tmp = tempfile::tempdir().unwrap();
        let a = write_plugin(
            tmp.path(),
            "a",
            "local M = {}\nfunction M.on_cd(ctx) sb.notify('a:' .. ctx.cwd) end\nreturn M",
        );
        let b = write_plugin(
            tmp.path(),
            "b",
            "local M = {}\nfunction M.on_cd(ctx) sb.notify('b') end\nreturn M",
        );
        let mut rt = PluginRuntime::init(vec![a, b], Setup::default());
        assert!(rt.wants_hook(Hook::Cd));
        assert!(!rt.wants_hook(Hook::Quit));
        let effects = rt.run_hook(Hook::Cd, &ctx());
        assert_eq!(
            effects,
            vec![
                PluginEffect::Status("a:/tmp".to_string()),
                PluginEffect::Status("b".to_string()),
            ]
        );
    }

    #[test]
    fn spawn_delivers_result_and_callback_effects() {
        let tmp = tempfile::tempdir().unwrap();
        let src = write_plugin(
            tmp.path(),
            "bg",
            r#"
            local M = {}
            function M.entry(ctx)
                sb.spawn("echo hello", function(r)
                    sb.notify("got: " .. r.stdout)
                end)
            end
            return M
            "#,
        );
        let mut rt = PluginRuntime::init(vec![src], Setup::default());
        let effects = rt.run_entry("bg", &ctx()).unwrap();
        assert!(effects.is_empty());
        assert!(rt.has_pending_spawns());
        // Wait for the worker to report back.
        let msg = loop {
            if let Some(m) = rt.poll_spawn() {
                break m;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        let PluginMsg::SpawnDone {
            token,
            plugin,
            status,
            stdout,
            stderr,
        } = msg;
        assert_eq!(status, 0);
        let effects = rt
            .run_spawn_callback(token, &plugin, status, &stdout, &stderr)
            .unwrap();
        assert_eq!(
            effects,
            vec![PluginEffect::Status("got: hello\n".to_string())]
        );
        assert!(!rt.has_pending_spawns());
    }

    #[test]
    fn confirm_and_input_are_unavailable_from_hooks() {
        let tmp = tempfile::tempdir().unwrap();
        let src = write_plugin(
            tmp.path(),
            "asks_in_hook",
            "local M = {}\nfunction M.on_cd() sb.confirm('really?') end\nreturn M",
        );
        let mut rt = PluginRuntime::init(vec![src], Setup::default());
        assert!(rt.wants_hook(Hook::Cd));
        let _ = rt.run_hook(Hook::Cd, &ctx());
        let err = rt.plugins[0].last_error.as_deref().unwrap();
        assert!(
            err.contains("sb.confirm is not available here"),
            "got: {err}"
        );
    }

    #[test]
    fn example_git_commit_plugin_loads_cleanly() {
        let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("examples/plugins/git-commit.lua");
        let src = PluginSource {
            name: "git-commit".to_string(),
            script,
        };
        let rt = PluginRuntime::init(vec![src], Setup::default());
        let p = &rt.plugins[0];
        assert!(p.last_error.is_none(), "load error: {:?}", p.last_error);
        assert!(p.has_entry);
    }

    #[test]
    fn json_encode_decode_round_trips_and_is_available_everywhere() {
        let tmp = tempfile::tempdir().unwrap();
        let src = write_plugin(
            tmp.path(),
            "json",
            r#"
            local M = {}
            function M.entry(ctx)
                local encoded = sb.json_encode({ a = 1, b = "two", c = { 3, 4 } })
                local decoded = sb.json_decode(encoded)
                sb.notify(decoded.b .. ":" .. decoded.c[2])
            end
            function M.on_start(ctx)
                -- Pure helpers must also work from hooks (no terminal needed).
                sb.notify(sb.json_encode({ ok = true }))
            end
            return M
            "#,
        );
        let mut rt = PluginRuntime::init(vec![src], Setup::default());
        let effects = rt.run_entry("json", &ctx()).unwrap();
        assert_eq!(effects, vec![PluginEffect::Status("two:4".to_string())]);
        assert!(rt.wants_hook(Hook::Start));
        let effects = rt.run_hook(Hook::Start, &ctx());
        assert_eq!(
            effects,
            vec![PluginEffect::Status("{\"ok\":true}".to_string())]
        );
    }

    fn finish_spawn(rt: &mut PluginRuntime) -> Vec<PluginEffect> {
        let PluginMsg::SpawnDone {
            token,
            plugin,
            status,
            stdout,
            stderr,
        } = rt
            .spawn_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        rt.run_spawn_callback(token, &plugin, status, &stdout, &stderr)
            .unwrap()
    }

    fn status(msg: &str) -> Vec<PluginEffect> {
        vec![PluginEffect::Status(msg.to_string())]
    }

    #[test]
    fn plugins_do_not_share_globals() {
        let tmp = tempfile::tempdir().unwrap();
        let body = |name: &str| {
            format!(
                "function who() return '{name}' end\n\
                 return {{ entry = function() sb.notify(who()) end }}"
            )
        };
        let a = write_plugin(tmp.path(), "a", &body("a"));
        let b = write_plugin(tmp.path(), "b", &body("b"));
        let mut rt = PluginRuntime::init(vec![a, b], Setup::default());
        assert_eq!(rt.run_entry("a", &ctx()).unwrap(), status("a"));
        assert_eq!(rt.run_entry("b", &ctx()).unwrap(), status("b"));
    }

    #[test]
    fn sb_is_there_from_the_start_and_can_be_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let src = write_plugin(
            tmp.path(),
            "keeps",
            r#"
            local sb = sb
            local dir, err
            local M = {}
            function M.setup()
                dir = sb.plugin_dir()
                err = select(2, pcall(sb.cd, "/tmp"))
            end
            function M.entry() sb.notify(dir) end
            function M.on_cd() sb.notify(tostring(err)) end
            return M
            "#,
        );
        let mut rt = PluginRuntime::init(vec![src], Setup::default());
        assert_eq!(rt.plugins[0].last_error, None);
        let dir = tmp.path().to_string_lossy();
        for _ in 0..2 {
            assert_eq!(rt.run_entry("keeps", &ctx()).unwrap(), status(&dir));
        }
        let effects = rt.run_hook(Hook::Cd, &ctx());
        let [PluginEffect::Status(err)] = &effects[..] else {
            panic!("{effects:?}");
        };
        assert!(err.contains("while the plugin loads"), "{err}");
    }

    #[test]
    fn directory_plugins_can_require_their_files() {
        let tmp = tempfile::tempdir().unwrap();
        let mut sources = Vec::new();
        for name in ["one", "two"] {
            let dir = tmp.path().join(name);
            std::fs::create_dir(&dir).unwrap();
            let util = format!("return {{ show = function() sb.notify('{name}') end }}");
            std::fs::write(dir.join("util.lua"), util).unwrap();
            let script = dir.join("main.lua");
            std::fs::write(
                &script,
                "local util = require('util')\nreturn { entry = util.show, \
                 preview = { exts = { 'txt' } }, peek = function() return 'peeked' end }",
            )
            .unwrap();
            sources.push(PluginSource {
                name: name.to_string(),
                script,
            });
        }
        let mut rt = PluginRuntime::init(sources, Setup::default());
        assert_eq!(rt.run_entry("one", &ctx()).unwrap(), status("one"));
        assert_eq!(rt.run_entry("two", &ctx()).unwrap(), status("two"));
        let reg = &rt.previewer_regs()[0];
        let peeked =
            super::super::preview::run_peek(reg, Path::new("/x.txt"), 10, &Default::default());
        assert_eq!(peeked.unwrap().0, ["peeked"]);
    }

    #[test]
    fn spawn_runs_in_the_panel_dir_also_from_callbacks() {
        let tmp = tempfile::tempdir().unwrap();
        let src = write_plugin(
            tmp.path(),
            "pwd",
            "return { entry = function() sb.spawn('pwd', function(a) \
             sb.spawn({ 'pwd' }, function(b) sb.notify(a.stdout .. b.stdout) end) end) end }",
        );
        let cwd = tmp.path().canonicalize().unwrap();
        let mut ctx = ctx();
        ctx.cwd = cwd.clone();
        let mut rt = PluginRuntime::init(vec![src], Setup::default());
        rt.run_entry("pwd", &ctx).unwrap();
        assert!(finish_spawn(&mut rt).is_empty());
        let line = format!("{}\n", cwd.display());
        assert_eq!(finish_spawn(&mut rt), status(&line.repeat(2)));
    }

    #[test]
    fn names_are_not_run_as_code() {
        let tmp = tempfile::tempdir().unwrap();
        let src = write_plugin(
            tmp.path(),
            "echo",
            r#"
            local M = {}
            local function show(r) sb.notify(r.stdout) end
            function M.entry(ctx) sb.spawn({ "printf", "%s", ctx.name }, show) end
            function M.on_cd(ctx) sb.spawn("printf %s " .. sb.quote(ctx.name), show) end
            return M
            "#,
        );
        let name = "$(echo hi) `id` 'x' \"y\"";
        let mut ctx = ctx();
        ctx.cwd = tmp.path().to_path_buf();
        ctx.selected = Some(tmp.path().join(name));
        let mut rt = PluginRuntime::init(vec![src], Setup::default());
        rt.run_entry("echo", &ctx).unwrap();
        assert_eq!(finish_spawn(&mut rt), status(name));
        rt.run_hook(Hook::Cd, &ctx);
        assert_eq!(finish_spawn(&mut rt), status(name));
    }

    #[test]
    fn errors_are_reported_once_and_cleared_by_success() {
        let tmp = tempfile::tempdir().unwrap();
        let src = write_plugin(
            tmp.path(),
            "flaky",
            r#"
            local M, broken = {}, true
            function M.entry() broken = false end
            function M.on_cd() if broken then error("oops") end end
            return M
            "#,
        );
        let mut rt = PluginRuntime::init(vec![src], Setup::default());
        let effects = rt.run_hook(Hook::Cd, &ctx());
        assert!(
            matches!(&effects[..], [PluginEffect::Status(m)] if m.contains("oops")),
            "{effects:?}"
        );
        assert!(rt.run_hook(Hook::Cd, &ctx()).is_empty());
        rt.run_entry("flaky", &ctx()).unwrap();
        // Another function working says nothing about the hook.
        assert!(rt.plugins[0].last_error.is_some());
        rt.run_hook(Hook::Cd, &ctx());
        assert_eq!(rt.plugins[0].last_error, None);
    }

    #[test]
    fn commands_get_arguments_and_keys() {
        let tmp = tempfile::tempdir().unwrap();
        let src = write_plugin(
            tmp.path(),
            "git",
            r#"
            local M = { description = "Git\n things" }
            M.commands = {
                push = { desc = "Push it", run = function(ctx)
                    sb.notify("push " .. table.concat(ctx.args, "|"))
                end },
                pull = function() error("no pull") end,
            }
            return M
            "#,
        );
        let mut rt = PluginRuntime::init(vec![src], bind("git/push"));
        let p = &rt.plugins[0];
        assert_eq!(p.last_error, None);
        assert_eq!(p.description, "Git things");
        let commands: Vec<_> = p.commands.iter().map(|c| (&*c.name, &*c.desc)).collect();
        assert_eq!(commands, [("pull", ""), ("push", "Push it")]);

        let combo = KeyCombo::parse("ctrl+t").unwrap();
        assert_eq!(rt.resolve_key(combo), Some("git/push"));
        assert_eq!(rt.key_conflict(combo, "git/pull"), Some("git/push"));
        assert_eq!(rt.key_conflict(combo, "git/push"), None);
        rt.setup = bind("git/gone");
        assert_eq!(rt.key_conflict(combo, "git/pull"), None);

        let mut ctx = ctx();
        ctx.args = vec!["a b".to_string(), "c".to_string()];
        assert_eq!(
            rt.run_entry("git/push", &ctx).unwrap(),
            status("push a b|c")
        );
        assert!(rt.run_entry("git/pull", &ctx).is_err());
        assert_eq!(rt.plugins[0].error_from, "commands.pull");
        for id in ["git", "git/nope"] {
            let err = rt.run_entry(id, &ctx).unwrap_err();
            assert!(err.contains("pull, push"), "{err}");
        }
    }

    #[test]
    fn unusable_commands_are_load_errors() {
        let tmp = tempfile::tempdir().unwrap();
        for commands in ["{ x = 1 }", "{ ['a b'] = print }", "{ x = { desc = 'd' } }"] {
            let src = write_plugin(
                tmp.path(),
                "bad",
                &format!("return {{ commands = {commands} }}"),
            );
            let rt = PluginRuntime::init(vec![src], Setup::default());
            assert!(rt.plugins[0].last_error.is_some(), "{commands}");
        }
    }

    #[test]
    fn context_tells_marks_from_the_selection() {
        let tmp = tempfile::tempdir().unwrap();
        let src = write_plugin(
            tmp.path(),
            "c",
            "return { entry = function(c) sb.notify(#c.files .. #c.marked .. #c.args .. c.type \
             .. (c.other_cwd or '-')) end }",
        );
        let mut rt = PluginRuntime::init(vec![src], Setup::default());
        let mut ctx = ctx();
        ctx.selected_type = Some("file");
        assert_eq!(rt.run_entry("c", &ctx).unwrap(), status("100file-"));
        ctx.marked = ctx.files.clone();
        ctx.other_cwd = Some(PathBuf::from("/o"));
        assert_eq!(rt.run_entry("c", &ctx).unwrap(), status("110file/o"));
    }

    #[test]
    fn a_new_job_stops_the_one_of_the_same_id() {
        let tmp = tempfile::tempdir().unwrap();
        let src = write_plugin(
            tmp.path(),
            "j",
            r#"
            local function show(r) sb.notify(r.stdout) end
            return { commands = {
                slow = function() sb.spawn("sleep 30; echo old", show, { id = "x" }) end,
                other = function() sb.spawn("sleep 0.3; echo other", show, { id = "y" }) end,
                fast = function() sb.spawn("echo new", show, { id = "x" }) end,
            } }
            "#,
        );
        let mut rt = PluginRuntime::init(vec![src], Setup::default());
        let mut ctx = ctx();
        ctx.cwd = tmp.path().to_path_buf();
        for id in ["j/slow", "j/other", "j/fast"] {
            rt.run_entry(id, &ctx).unwrap();
        }
        // All three report within the 10 s that finish_spawn waits.
        let mut effects: Vec<_> = (0..3).flat_map(|_| finish_spawn(&mut rt)).collect();
        effects.sort_by_key(|e| format!("{e:?}"));
        assert_eq!(effects, [status("new\n"), status("other\n")].concat());
        assert!(!rt.has_pending_spawns());
    }

    #[test]
    fn reloading_picks_up_new_code_and_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let body = "return { entry = function() sb.notify(sb.setting('who', 'none')) end }";
        let src = write_plugin(tmp.path(), "a", body);
        let mut rt = PluginRuntime::init(vec![src.clone()], Setup::default());
        assert_eq!(rt.run_entry("a", &ctx()).unwrap(), status("none"));

        let b = write_plugin(tmp.path(), "b", body);
        let setup = || Setup {
            settings: [("a/who".to_string(), "me".to_string())].into(),
            ..Setup::default()
        };
        rt.load_all(vec![src, b.clone()], setup());
        assert_eq!(rt.run_entry("a", &ctx()).unwrap(), status("me"));
        assert_eq!(rt.run_entry("b", &ctx()).unwrap(), status("none"));

        rt.load_all(vec![b], setup());
        assert!(rt.run_entry("a", &ctx()).is_err());
    }
}
