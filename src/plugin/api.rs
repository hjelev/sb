//! The `sb` API table exposed to plugin Lua code.
//!
//! Functions never touch `App` directly: immediate helpers answer from
//! captured data, everything else pushes a [`PluginEffect`] into a queue that
//! is applied after the Lua call returns. `sb.spawn` requests are likewise
//! collected and started by the runtime once the call completes.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use mlua::{FromLuaMulti, Lua, LuaSerdeExt, MultiValue, Table, Thread, Value};

use super::{Dialog, PluginCtx, PluginEffect, Wait};

/// What `sb.spawn` runs: a string goes to `sh -c`, a list is run as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SpawnCmd {
    Shell(String),
    Argv(Vec<String>),
}

impl SpawnCmd {
    /// `function` is for error messages.
    fn from_lua(function: &str, value: Value) -> mlua::Result<Self> {
        match value {
            Value::String(s) => Ok(Self::Shell(s.to_str()?.to_string())),
            Value::Table(t) => {
                let argv = t.sequence_values().collect::<mlua::Result<Vec<String>>>()?;
                if argv.is_empty() {
                    return Err(mlua::Error::runtime(format!(
                        "sb.{function}: the command list is empty"
                    )));
                }
                Ok(Self::Argv(argv))
            }
            other => Err(mlua::Error::runtime(format!(
                "sb.{function}: expected a string or a list, got {}",
                other.type_name()
            ))),
        }
    }

    pub fn to_command(&self) -> std::process::Command {
        match self {
            Self::Shell(cmd) => {
                let mut command = std::process::Command::new("sh");
                command.arg("-c").arg(cmd);
                command
            }
            Self::Argv(argv) => {
                let mut command = std::process::Command::new(&argv[0]);
                command.args(&argv[1..]);
                command
            }
        }
    }
}

/// A background command queued by `sb.spawn(cmd, on_done?, { id = ... }?)`.
pub(crate) struct SpawnReq {
    pub cmd: SpawnCmd,
    /// The plugin's running job of the same id is stopped.
    pub id: Option<String>,
    pub callback: Option<mlua::Function>,
}

/// What the plugin code now running was called for; decides which `sb`
/// functions work.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CallKind {
    /// Evaluating the script or running `setup()`: only the pure helpers.
    #[default]
    Loading,
    /// A hook or an `sb.spawn` callback: no prompts.
    Background,
    /// `entry()` and other commands, which run as a coroutine and where a real
    /// terminal handle is in scope: everything.
    Entry,
}

/// Shared between the runtime and a plugin's `sb` table. The table lives as
/// long as the plugin, so scripts may keep it (`local sb = sb`).
#[derive(Default)]
pub(crate) struct ApiState {
    pub kind: Cell<CallKind>,
    pub effects: RefCell<Vec<PluginEffect>>,
    pub spawns: RefCell<Vec<SpawnReq>>,
    /// The coroutine of the command now running.
    pub thread: RefCell<Option<mlua::Thread>>,
    /// What the command waits for, if it paused.
    pub asked: RefCell<Option<Wait>>,
    /// Set when a prompt suspended the TUI: the screen needs a clear.
    pub terminal_dirty: Cell<bool>,
}

impl ApiState {
    fn require(&self, name: &str, allowed: bool) -> mlua::Result<()> {
        if allowed {
            return Ok(());
        }
        Err(mlua::Error::runtime(match self.kind.get() {
            CallKind::Loading => format!("sb.{name} is not available while the plugin loads"),
            _ => format!("sb.{name} is not available here"),
        }))
    }

    fn require_loaded(&self, name: &str) -> mlua::Result<()> {
        self.require(name, self.kind.get() != CallKind::Loading)
    }

    fn require_entry(&self, name: &str) -> mlua::Result<()> {
        self.require(name, self.kind.get() == CallKind::Entry)
    }
}

/// Let `require` find the files next to a `<name>/main.lua`. Flat plugins
/// don't get this: their neighbours are other plugins.
pub(crate) fn add_plugin_modules(lua: &Lua, script: &Path) -> mlua::Result<()> {
    if script.file_name().is_none_or(|n| n != "main.lua") {
        return Ok(());
    }
    let Some(dir) = script.parent().map(Path::display) else {
        return Ok(());
    };
    let package: Table = lua.globals().get("package")?;
    let old: String = package.get("path")?;
    package.set("path", format!("{dir}/?.lua;{dir}/?/init.lua;{old}"))
}

/// Convert a [`PluginCtx`] snapshot into the `ctx` table passed to `entry()`
/// and hooks.
pub(crate) fn ctx_table(lua: &Lua, ctx: &PluginCtx) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("cwd", ctx.cwd.to_string_lossy().into_owned())?;
    if let Some(sel) = &ctx.selected {
        t.set("path", sel.to_string_lossy().into_owned())?;
        if let Some(name) = sel.file_name() {
            t.set("name", name.to_string_lossy().into_owned())?;
        }
    }
    t.set("type", ctx.selected_type)?;
    let list = |paths: &[PathBuf]| {
        lua.create_sequence_from(paths.iter().map(|p| p.to_string_lossy().into_owned()))
    };
    t.set("files", list(&ctx.files)?)?;
    t.set("marked", list(&ctx.marked)?)?;
    t.set("args", ctx.args.clone())?;
    if let Some(other) = &ctx.other_cwd {
        t.set("other_cwd", other.to_string_lossy().into_owned())?;
    }
    t.set("panel", ctx.panel)?;
    if let Some(prev) = &ctx.prev_dir {
        t.set("prev", prev.to_string_lossy().into_owned())?;
    }
    Ok(t)
}

/// `ctx.type` and the `type` of `sb.stat`.
pub(crate) fn type_name(t: std::fs::FileType) -> &'static str {
    if t.is_dir() {
        "dir"
    } else if t.is_file() {
        "file"
    } else if t.is_symlink() {
        "link"
    } else {
        "other"
    }
}

/// `sb.stat(path)`: follows links, except broken ones. `nil` if there is
/// nothing (readable) at `path`.
fn stat(lua: &Lua, path: &str) -> mlua::Result<Option<Table>> {
    let Ok(own) = std::fs::symlink_metadata(path) else {
        return Ok(None);
    };
    let is_link = own.file_type().is_symlink();
    let meta = std::fs::metadata(path).unwrap_or(own);
    let t = lua.create_table()?;
    t.set("type", type_name(meta.file_type()))?;
    t.set("is_link", is_link)?;
    t.set("size", meta.len())?;
    t.set("mtime", std::os::unix::fs::MetadataExt::mtime(&meta))?;
    Ok(Some(t))
}

/// `sb.setting(key, default)`: the value from the config file in the type of
/// `default`, which also stands in for a missing or unusable value.
fn setting(lua: &Lua, value: Option<&String>, default: Value) -> mlua::Result<Value> {
    let Some(text) = value else {
        return Ok(default);
    };
    Ok(match default {
        Value::Boolean(_) => match text.to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => Value::Boolean(true),
            "0" | "false" | "no" | "off" => Value::Boolean(false),
            _ => default,
        },
        Value::Integer(_) | Value::Number(_) => {
            if let Ok(n) = text.parse() {
                Value::Integer(n)
            } else if let Ok(n) = text.parse() {
                Value::Number(n)
            } else {
                default
            }
        }
        Value::Nil | Value::String(_) => Value::String(lua.create_string(text)?),
        other => {
            return Err(mlua::Error::runtime(format!(
                "sb.setting: the default can't be a {}",
                other.type_name()
            )));
        }
    })
}

/// The functions that pause a command. `ask` notes what for.
const PAUSING: &str = r#"
local ask = ...
local running, may_pause, yield = coroutine.running, coroutine.isyieldable, coroutine.yield
local function pausing(name)
    return function(...)
        ask(name, (running()), may_pause(), ...)
        return yield()
    end
end
local pick = pausing("pick")
return {
    confirm = pausing("confirm"),
    input = pausing("input"),
    exec = pausing("exec"),
    pick = function(title, items)
        local index = pick(title, items)
        if index then return items[index], index end
    end,
}
"#;

/// Check the arguments of a function in [`PAUSING`].
fn parse_wait(lua: &Lua, name: &str, args: MultiValue) -> mlua::Result<Wait> {
    Ok(match name {
        "exec" => Wait::Exec(SpawnCmd::from_lua(
            "exec",
            Value::from_lua_multi(args, lua)?,
        )?),
        "confirm" => Wait::Dialog(Dialog::Confirm {
            prompt: String::from_lua_multi(args, lua)?,
        }),
        "input" => {
            let (prompt, prefill) = <(String, Option<String>)>::from_lua_multi(args, lua)?;
            Wait::Dialog(Dialog::Input {
                prompt,
                prefill: prefill.unwrap_or_default(),
            })
        }
        _ => {
            let (title, list) = <(String, Table)>::from_lua_multi(args, lua)?;
            let label = |item: Value| match &item {
                Value::Table(t) => t.get::<String>("label"),
                _ => <String as mlua::FromLua>::from_lua(item, lua),
            };
            let items = list
                .sequence_values::<Value>()
                .map(|item| label(item?))
                .collect::<mlua::Result<Vec<String>>>()?;
            if items.is_empty() {
                return Err(mlua::Error::runtime("sb.pick: the list is empty"));
            }
            Wait::Dialog(Dialog::Pick { title, items })
        }
    })
}

/// Build the full `sb` table for the main-thread Lua of one plugin.
pub(crate) fn build_sb_table(
    lua: &Lua,
    plugin_name: &str,
    plugin_dir: PathBuf,
    settings: HashMap<String, String>,
    state: &Rc<ApiState>,
) -> mlua::Result<Table> {
    let t = build_pure_helpers(lua, plugin_name, plugin_dir, settings)?;

    macro_rules! effect_fn {
        ($lua_name:literal, |$($arg:ident : $ty:ty),*| $effect:expr) => {{
            let st = Rc::clone(state);
            t.set(
                $lua_name,
                lua.create_function(move |_, ($($arg,)*): ($($ty,)*)| {
                    st.require_loaded($lua_name)?;
                    st.effects.borrow_mut().push($effect);
                    Ok(())
                })?,
            )?;
        }};
    }

    effect_fn!("notify", |msg: String| PluginEffect::Status(msg));
    effect_fn!("cd", |path: String| PluginEffect::Cd(PathBuf::from(path)));
    effect_fn!("select", |name: String| PluginEffect::SelectName(name));
    effect_fn!("mark", |names: Vec<String>| PluginEffect::MarkNames(names));
    effect_fn!("clipboard_set", |paths: Vec<String>| {
        PluginEffect::ClipboardSet(paths.into_iter().map(PathBuf::from).collect())
    });
    effect_fn!("edit", |path: String| PluginEffect::EditPath(
        PathBuf::from(path)
    ));
    effect_fn!("view", |path: String| PluginEffect::ViewPath(
        PathBuf::from(path)
    ));
    effect_fn!("run", |cmd: String| PluginEffect::RunShellWait(cmd));
    // Zero-argument effect functions (the macro's arg list can't match `||`).
    for (name, effect) in [
        ("refresh", PluginEffect::RefreshDir),
        ("clear_marks", PluginEffect::ClearMarks),
    ] {
        let st = Rc::clone(state);
        t.set(
            name,
            lua.create_function(move |_, ()| {
                st.require_loaded(name)?;
                st.effects.borrow_mut().push(effect.clone());
                Ok(())
            })?,
        )?;
    }

    let st = Rc::clone(state);
    t.set(
        "spawn",
        lua.create_function(
            move |_, (cmd, callback, opts): (Value, Option<mlua::Function>, Option<Table>)| {
                st.require_loaded("spawn")?;
                let cmd = SpawnCmd::from_lua("spawn", cmd)?;
                let id = match opts {
                    Some(opts) => opts.get("id")?,
                    None => None,
                };
                st.spawns.borrow_mut().push(SpawnReq { cmd, id, callback });
                Ok(())
            },
        )?,
    )?;

    // Rust functions can't pause a coroutine, so a bit of Lua does.
    let st = Rc::clone(state);
    let ask = lua.create_function(
        move |lua, (name, thread, may_pause, args): (String, Thread, bool, MultiValue)| {
            st.require_entry(&name)?;
            if !may_pause || st.thread.borrow().as_ref() != Some(&thread) {
                return Err(mlua::Error::runtime(format!(
                    "sb.{name} can't be used here: not in a coroutine of your own, \
                     nor in a function called by table.sort or string.gsub"
                )));
            }
            let wait = parse_wait(lua, &name, args)?;
            *st.asked.borrow_mut() = Some(wait);
            Ok(())
        },
    )?;
    let functions: Table = lua.load(PAUSING).set_name("=sb").call(ask)?;
    for pair in functions.pairs::<String, mlua::Function>() {
        let (name, function) = pair?;
        t.set(name, function)?;
    }
    let st = Rc::clone(state);
    t.set(
        "confirm_shell",
        lua.create_function(
            move |_, (cmd, question): (String, String)| -> mlua::Result<bool> {
                st.require_entry("confirm_shell")?;
                let r =
                    super::prompt::confirm_shell(&cmd, &question).map_err(mlua::Error::runtime)?;
                st.terminal_dirty.set(true);
                Ok(r)
            },
        )?,
    )?;

    Ok(t)
}

/// Build the reduced `sb` table for previewer (`peek`) calls, which run on a
/// worker thread with a throwaway Lua: only the pure helpers exist; effect
/// functions raise a descriptive error.
pub(crate) fn build_sb_preview_table(
    lua: &Lua,
    plugin_name: &str,
    plugin_dir: PathBuf,
    settings: HashMap<String, String>,
) -> mlua::Result<Table> {
    let t = build_pure_helpers(lua, plugin_name, plugin_dir, settings)?;
    for name in [
        "notify",
        "cd",
        "refresh",
        "select",
        "mark",
        "clear_marks",
        "clipboard_set",
        "edit",
        "view",
        "run",
        "spawn",
        "confirm",
        "input",
        "pick",
        "exec",
        "confirm_shell",
    ] {
        t.set(
            name,
            lua.create_function(move |_, _: mlua::MultiValue| -> mlua::Result<Value> {
                Err(mlua::Error::runtime(format!(
                    "sb.{} is not available in previewers",
                    name
                )))
            })?,
        )?;
    }
    Ok(t)
}

/// Helpers that answer immediately from captured data (safe everywhere).
fn build_pure_helpers(
    lua: &Lua,
    plugin_name: &str,
    plugin_dir: PathBuf,
    settings: HashMap<String, String>,
) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set(
        "version",
        lua.create_function(|_, ()| Ok(env!("CARGO_PKG_VERSION")))?,
    )?;
    let dir_str = plugin_dir.to_string_lossy().into_owned();
    t.set(
        "plugin_dir",
        lua.create_function(move |_, ()| Ok(dir_str.clone()))?,
    )?;
    let name = plugin_name.to_string();
    t.set(
        "data_dir",
        lua.create_function(move |_, ()| {
            let dir = super::discovery::plugin_data_dir(&name);
            std::fs::create_dir_all(&dir).map_err(mlua::Error::runtime)?;
            Ok(dir.to_string_lossy().into_owned())
        })?,
    )?;
    t.set(
        "setting",
        lua.create_function(move |lua, (key, default): (String, Value)| {
            setting(lua, settings.get(&key), default)
        })?,
    )?;
    t.set(
        "stat",
        lua.create_function(|lua, path: String| stat(lua, &path))?,
    )?;
    t.set(
        "quote",
        lua.create_function(|_, text: String| Ok(crate::App::shell_single_quote(&text)))?,
    )?;
    t.set(
        "json_encode",
        lua.create_function(|lua, value: Value| -> mlua::Result<String> {
            let json: serde_json::Value = lua.from_value(value)?;
            serde_json::to_string(&json).map_err(mlua::Error::runtime)
        })?,
    )?;
    t.set(
        "json_decode",
        lua.create_function(|lua, text: String| -> mlua::Result<Value> {
            let json: serde_json::Value =
                serde_json::from_str(&text).map_err(mlua::Error::runtime)?;
            lua.to_value(&json)
        })?,
    )?;
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_stubs_describe_every_function() {
        let lua = Lua::new();
        let sb = build_sb_table(&lua, "x", PathBuf::new(), HashMap::new(), &Rc::default()).unwrap();
        let mut names: Vec<String> = sb
            .pairs::<String, Value>()
            .map(|pair| pair.unwrap().0)
            .collect();
        names.sort();
        let stubs = super::super::discovery::TYPE_STUBS;
        let mut described: Vec<&str> = stubs
            .lines()
            .filter_map(|l| l.strip_prefix("function sb."))
            .filter_map(|l| l.split('(').next())
            .collect();
        described.sort();
        assert_eq!(described, names);
        lua.load(stubs).exec().unwrap();
        // Previewers know the same functions, if only to say no.
        let preview = build_sb_preview_table(&lua, "x", PathBuf::new(), HashMap::new()).unwrap();
        for name in names {
            assert!(preview.contains_key(name.as_str()).unwrap(), "{name}");
        }
    }

    #[test]
    fn settings_take_the_type_of_the_default() {
        let lua = Lua::new();
        let settings = [
            ("n", "12"),
            ("f", "1.5"),
            ("b", "yes"),
            ("s", "7"),
            ("bad", "x"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .into();
        let sb = build_sb_preview_table(&lua, "x", PathBuf::new(), settings).unwrap();
        lua.globals().set("sb", sb).unwrap();
        lua.load(
            r#"
            assert(sb.setting("n", 1) == 12)
            assert(sb.setting("f", 1) == 1.5)
            assert(sb.setting("b", false) == true)
            assert(sb.setting("s", "x") == "7")
            assert(sb.setting("s") == "7")
            assert(sb.setting("bad", 3) == 3)
            assert(sb.setting("bad", true) == true)
            assert(sb.setting("missing") == nil)
            assert(sb.setting("missing", false) == false)
            assert(not pcall(sb.setting, "n", {}))
            "#,
        )
        .exec()
        .unwrap();
    }

    #[test]
    fn stat_follows_links() {
        let tmp = tempfile::tempdir().unwrap();
        let path = |name: &str| tmp.path().join(name);
        std::fs::write(path("file"), "abc").unwrap();
        std::os::unix::fs::symlink("file", path("link")).unwrap();
        std::os::unix::fs::symlink("gone", path("broken")).unwrap();
        let lua = Lua::new();
        let get = |name: &str| stat(&lua, path(name).to_str().unwrap()).unwrap();
        let link = get("link").unwrap();
        assert_eq!(link.get::<String>("type").unwrap(), "file");
        assert_eq!(link.get::<u64>("size").unwrap(), 3);
        assert!(link.get::<bool>("is_link").unwrap());
        assert_eq!(
            get("broken").unwrap().get::<String>("type").unwrap(),
            "link"
        );
        assert!(get("missing").is_none());
    }
}
