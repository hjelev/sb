//! Yazi-style Lua plugin system.
//!
//! Plugins live in `~/.config/sb/plugins/` as either `<name>/main.lua` or a
//! flat `<name>.lua` (the directory form shadows the flat form). Each script
//! must return a module table; the fields sbrs inspects are:
//!
//! - `description` — a line for the Plugins panel.
//! - `entry(ctx)` — a key-bindable command (bound via `plugin_key_<name>`
//!   config lines or run with `;` + `:<name> <args>`).
//! - `commands` — more of them by name, each a function or
//!   `{ desc = "...", run = function }`; their id is `<name>/<command>`.
//! - `peek(ctx)` + `preview = { exts = {...}, names = {...} }` — a custom
//!   previewer for the listed extensions and file names (`"*"` as extension
//!   matches any file, tried after exact matches).
//! - `setup()` — optional one-time init at load (main thread only; not
//!   re-run in preview workers).
//! - `on_start(ctx)` / `on_cd(ctx)` / `on_select(ctx)` / `on_quit(ctx)` —
//!   event hooks.
//!
//! Each plugin has its own Lua state, so globals and `require`d modules of one
//! can't get in the way of another.
//!
//! Commands run as coroutines: `sb.confirm`, `sb.input`, `sb.pick` and
//! `sb.exec` pause them, and the event loop goes on until there is an answer.
//!
//! Calls into Lua never borrow `App`: each call receives a read-only context
//! snapshot plus an `sb` API table whose functions queue [`PluginEffect`]s,
//! applied to `&mut App` after the call returns. Lua errors are contained
//! (recorded on the plugin, surfaced in the status line / Plugins panel) and
//! must never crash the TUI. Code that keeps computing is stopped (see [`limit`]).

pub(crate) mod api;
pub(crate) mod discovery;
pub(crate) mod effects;
pub(crate) mod limit;
pub(crate) mod preview;
pub(crate) mod prompt;
pub(crate) mod runtime;

use std::collections::HashMap;
use std::path::PathBuf;

/// A plugin script discovered on disk, before loading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PluginSource {
    /// Directory name or file stem; also the config/launcher identifier.
    pub name: String,
    /// Absolute path to the Lua script (`.../plugins/<name>/main.lua` or
    /// `.../plugins/<name>.lua`).
    pub script: PathBuf,
}

/// Which event hooks a plugin's module table defines.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct PluginHooks {
    pub start: bool,
    pub cd: bool,
    pub select: bool,
    pub quit: bool,
}

/// Post-load metadata and state for one plugin.
pub(crate) struct LoadedPlugin {
    pub source: PluginSource,
    /// Mirrors the persisted `disabled_plugins` list (default: enabled).
    pub enabled: bool,
    /// The script's `description`, or empty.
    pub description: String,
    pub has_entry: bool,
    /// From `M.commands`, sorted by name.
    pub commands: Vec<PluginCommand>,
    /// Lowercased extensions from `M.preview.exts`; `"*"` = catch-all.
    pub preview_exts: Vec<String>,
    /// Lowercased file name patterns from `M.preview.names`.
    pub preview_names: Vec<String>,
    pub hooks: PluginHooks,
    /// The plugin's own Lua state and module table.
    /// `None` when disabled or the load failed (see `last_error`).
    pub module: Option<std::rc::Rc<runtime::PluginLua>>,
    pub last_error: Option<String>,
    /// The function `last_error` comes from; its next success clears it.
    pub error_from: String,
}

/// One of a plugin's `commands`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PluginCommand {
    pub name: String,
    pub desc: String,
}

impl LoadedPlugin {
    /// Note how a call of the plugin's function `from` went. Returns whether
    /// it failed in a way that isn't shown yet.
    pub fn record<T>(&mut self, from: &str, result: &Result<T, String>) -> bool {
        match result {
            Ok(_) => {
                if self.error_from == from {
                    self.last_error = None;
                }
                false
            }
            Err(msg) => {
                let is_new = self.last_error.as_ref() != Some(msg);
                self.last_error = Some(msg.clone());
                self.error_from = from.to_string();
                is_new
            }
        }
    }
}

/// Side-effects a plugin call may request via the `sb` API; drained and
/// applied to `&mut App` after the Lua call returns. `EditPath`/`ViewPath`/
/// `RunShellWait` suspend the TUI and are only honored where a terminal
/// handle is in scope (entry dispatch), never from hooks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PluginEffect {
    Cd(PathBuf),
    Status(String),
    RefreshDir,
    SelectName(String),
    MarkNames(Vec<String>),
    ClearMarks,
    ClipboardSet(Vec<PathBuf>),
    EditPath(PathBuf),
    ViewPath(PathBuf),
    RunShellWait(String),
}

impl PluginEffect {
    /// Effects that suspend the TUI and therefore need the terminal handle.
    pub fn needs_terminal(&self) -> bool {
        matches!(
            self,
            Self::EditPath(_) | Self::ViewPath(_) | Self::RunShellWait(_)
        )
    }
}

/// What a plugin's command waits for while it is paused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Wait {
    /// `sb.exec`
    Exec(api::SpawnCmd),
    Dialog(Dialog),
}

/// A question to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Dialog {
    Confirm { prompt: String },
    Input { prompt: String, prefill: String },
    Pick { title: String, items: Vec<String> },
}

/// The user's answer to a [`Dialog`]; `None` if cancelled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Answer {
    Confirm(bool),
    Input(Option<String>),
    /// Index of the item.
    Pick(Option<usize>),
}

/// How far a call into a plugin got: to its end, or to where it waits.
#[derive(Debug, Default)]
pub(crate) struct Step {
    /// To be applied before the wait starts.
    pub effects: Vec<PluginEffect>,
    /// The paused command's token and what it waits for.
    pub wait: Option<(u64, Wait)>,
    /// A command, which may suspend the TUI, rather than a callback.
    pub is_command: bool,
}

/// Messages sent back from plugin worker threads (`sb.spawn`), drained by
/// `App::pump_plugins()` in the run loop.
pub(crate) enum PluginMsg {
    SpawnDone {
        /// Callback token issued by the runtime when the spawn was queued.
        token: u64,
        plugin: String,
        status: i32,
        stdout: String,
        stderr: String,
    },
}

/// Previewer registration handed to the preview worker thread. Plain data
/// (`Send`) — the worker instantiates its own Lua to run `peek()`.
#[derive(Debug, Clone)]
pub(crate) struct PreviewerReg {
    pub plugin: String,
    pub script: PathBuf,
    pub exts: Vec<String>,
    /// Lowercased file name patterns; `*` matches any text.
    pub names: Vec<String>,
    /// The plugin's settings (see [`runtime::Setup::settings`]).
    pub settings: HashMap<String, String>,
}

/// Read-only snapshot of app state passed into `entry()` and hooks.
#[derive(Debug, Clone, Default)]
pub(crate) struct PluginCtx {
    pub cwd: PathBuf,
    pub selected: Option<PathBuf>,
    /// `"file"`, `"dir"`, `"link"` or `"other"`.
    pub selected_type: Option<&'static str>,
    /// Marked entry paths only.
    pub marked: Vec<PathBuf>,
    /// Marked entry paths, or the selected path when nothing is marked.
    pub files: Vec<PathBuf>,
    /// `"left"` or `"right"`.
    pub panel: &'static str,
    /// Directory of the inactive panel in dual-panel mode.
    pub other_cwd: Option<PathBuf>,
    /// What was typed after the command's name.
    pub args: Vec<String>,
    /// Previous directory (for `on_cd`).
    pub prev_dir: Option<PathBuf>,
}
