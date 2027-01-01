# Lua plugins

[← Back to the README](https://github.com/hjelev/sb#readme)

sb has a yazi-style Lua plugin system. Drop a script into `~/.config/sb/plugins/` as either `<name>.lua` or `<name>/main.lua` (the directory form wins when both exist) and it is loaded at startup. The script must return a module table:

```lua
local M = {}

M.description = "Says hello"            -- optional: shown in the Plugins panel

-- optional: previewer registration. exts: "*" = any file; names: * = any text
M.preview = { exts = { "txt", "log" }, names = { "Makefile", "*.config.js" } }

function M.setup() end                  -- optional: one-time init at load

function M.entry(ctx)                   -- a runnable command
    sb.notify("hello " .. (ctx.name or ctx.cwd))
end

M.commands = {                          -- optional: more commands, by name
    greet = { desc = "Greet somebody", run = function(ctx)
        sb.notify("hello " .. (ctx.args[1] or "you"))
    end },
}

function M.peek(ctx)                    -- previewer for the listed files
    return { lines = { "..." }, footer = "my preview" }  -- or a plain string
end

function M.on_start(ctx) end            -- event hooks; also after reloading
function M.on_cd(ctx) end               -- ctx.prev holds the previous dir
function M.on_select(ctx) end           -- once the cursor rests on an entry
function M.on_quit(ctx) end

return M
```

`ctx` carries `cwd`, `path`/`name`/`type` (selected entry; `type` is `"file"`, `"dir"`, `"link"` or `"other"`), `files` (marked paths, or the selection), `marked` (marked paths only), `panel` (`"left"`/`"right"`), `other_cwd` (the other panel's directory, in dual-panel mode) and `args` (what was typed after the command).

## Running commands

- `;` then `:<name>` runs a plugin's `entry()` by name, `:<name>/<command>` one of its `commands`. Words after it are passed as `ctx.args`; quote those with spaces (`:hello/greet "Ann Lee"`).
- Open the **Plugins** panel with `P` to run (`Enter`), enable/disable (`Space`), bind a key (`b`), or unbind (`Backspace`) each plugin and command. `r` reloads all plugins, including new files and changed settings, without restarting sb. Load errors show inline — a broken plugin never crashes sb, and one that keeps computing for 5 seconds is stopped.
- Bindings persist as `plugin_key_<name> = <combo>` (or `plugin_key_<name>/<command>`) in `~/.config/sb/config`; disabled plugins as `disabled_plugins = a,b`. Built-in shortcuts always take precedence.
- `Ctrl+g` is hardwired to always run a plugin literally named `git-commit` (see [`examples/plugins/git-commit.lua`](https://github.com/hjelev/sb/blob/master/examples/plugins/git-commit.lua)) — independent of the `plugin_key_*` binding system above. If no such plugin is installed/enabled, it just shows a status-line error. The rebindable `G` key runs sb's own built-in git commit+push workflow instead, unaffected by whether the plugin exists.

## The `sb` API

Available to `entry()`, hooks, and `sb.spawn` callbacks:

| Function | Effect |
| --- | --- |
| `sb.notify(msg)` | show a status-line message |
| `sb.cd(path)` | change the active panel's directory |
| `sb.refresh()` | reload the active panel's listing |
| `sb.select(name)` / `sb.mark(names)` / `sb.clear_marks()` | move the cursor / mark entries by name |
| `sb.clipboard_set(paths)` | fill the app clipboard (for `v`/`m` paste) |
| `sb.edit(path)` / `sb.view(path)` | open in `$EDITOR` / the pager (suspends the TUI) |
| `sb.run(cmd)` | run a shell command in the foreground (suspends the TUI) |
| `sb.spawn(cmd, on_done?, { id = "..." }?)` | run a command in the background, in the active panel's directory. A string is run by `sh`; a list like `{ "du", "-sh", ctx.path }` runs without a shell, so file names need no quoting; `on_done({status, stdout, stderr})` fires when the command ends, without blocking the UI (output of processes it leaves in the background is not awaited). Jobs are killed after 10 minutes (`status = -1`). With an `id`, the plugin's running job of the same id is killed first, without calling its `on_done`: use this in `on_select`, where older results are no longer of interest. Plugins run with your full user permissions — only install ones you trust |
| `sb.setting(key, default?) -> value` | a setting from sb's config, see below |
| `sb.stat(path) -> table\|nil` | `{ type, is_link, size, mtime }` of a file (following links), or `nil` if it doesn't exist |
| `sb.quote(text) -> string` | quote a file name or other text for use in a shell command (Lua's `%q` is not safe for this) |
| `sb.exec(cmd) -> result` | like `sb.spawn`, but waits for the end and returns `{ status, stdout, stderr }`. sb goes on meanwhile (commands only) |
| `sb.confirm(prompt) -> bool` | ask a yes/no question in a dialog; anything but `y` is no (commands only) |
| `sb.input(prompt, prefill?) -> string\|nil` | ask for a line of text in a dialog; `nil` if cancelled (commands only) |
| `sb.pick(title, items) -> item, index` | let the user choose from a list, which typing filters. Items are strings, or tables with a `label`; `nil` if cancelled (commands only) |
| `sb.confirm_shell(cmd, question) -> bool` | suspend the TUI, run `cmd` with a real inherited terminal (so pagers/colorizers like `delta` work), then ask a yes/no question on the same screen and return the answer (commands only) |
| `sb.json_encode(value) -> string` / `sb.json_decode(str) -> value` | convert between Lua tables and JSON strings (e.g. for calling an HTTP API via `curl`/`sb.spawn`); errors on invalid input |
| `sb.version()` / `sb.plugin_dir()` / `sb.data_dir()` | version string / the plugin's directory / a per-plugin state dir (`~/.config/sb/plugin-data/<name>`) |

## Settings

Users configure a plugin with lines like `plugin_opt_<name>/<key> = <value>` in `~/.config/sb/config`; press `r` in the Plugins panel to apply them. `sb.setting("limit", 20)` returns the value of `plugin_opt_<name>/limit` as a number, like the default, or `20` if there is no such line or it is not a number. This works in previewers, too.

## Editor support

For completion and checks in editors with the [Lua language server](https://luals.github.io), sb keeps a description of the API in `~/.config/sb/plugin-types/sb.lua`. To use it, create `~/.config/sb/plugins/.luarc.json` with `{ "workspace.library": ["../plugin-types"] }` and put `---@type sb.Plugin` above `local M = {}`.

## Hooks and Lua state

Hooks run in the UI thread: a slow `io.popen` there freezes sb, `sb.spawn` doesn't.

Each plugin has its own Lua state, so globals are not shared between plugins. A `<name>/main.lua` plugin can `require` the files next to it (`require("util")` loads `<name>/util.lua`). While the script loads and in `setup()` only the helpers `sb.setting`, `sb.stat`, `sb.quote`, `sb.json_*`, `sb.version`, `sb.plugin_dir` and `sb.data_dir` work; use `on_start` for the rest.

## Commands that wait

Commands, i.e. `entry()` and those in `M.commands`, can wait for the user or for another program:

```lua
function M.entry(ctx)
    local r = sb.exec({ "git", "branch", "--format=%(refname:short)" })
    local branches = {}
    for name in r.stdout:gmatch("[^\n]+") do branches[#branches + 1] = name end
    if #branches == 0 then return sb.notify("no branches") end
    local branch = sb.pick("Switch to", branches)
    if branch and sb.confirm("Switch to " .. branch .. "?") then
        sb.exec({ "git", "switch", branch })
        sb.refresh()
    end
end
```

- Effects such as `sb.cd` are applied when the command waits or ends, in that order; `ctx` stays as it was at the start.
- During `sb.exec` the user can go on working, also in another directory. `sb.exec` and `sb.spawn` keep to the one the command was started in, but `sb.run` uses the active panel's: start it with `cd` if that matters.
- A command goes on only when no other dialog or menu is open. It can't be started again before it ends. Reloading or disabling the plugin gives it up.
- Waiting doesn't work in a coroutine of the plugin's own or in functions called by `table.sort` or `string.gsub`; that raises an error.

Hooks and `sb.spawn` callbacks can't wait, ask or suspend the TUI. `peek()` runs on a worker thread in a fresh Lua state where only the pure helpers exist (`setup()` is not re-run there). Plugins are ordinary user code with full `io`/`os` access — install only scripts you trust.

## Sample plugins

Ready-to-copy samples live in [`examples/plugins/`](https://github.com/hjelev/sb/tree/master/examples/plugins): `touch-notify` (command), `linecount` (previewer), `cdlog` (hooks + data dir), `duh` (background `sb.spawn`), and `git-commit` (dialogs, `sb.exec` and `sb.run`).

These samples are built into the binary and copied into `~/.config/sb/plugins/` the first time sb starts, whether you installed it with Homebrew, `cargo install` or the shell installer. `cdlog` and `linecount` start out disabled because they act on their own (logging every `cd`, taking over `.txt`/`.log` previews); turn them on in the Plugins panel (`P`). A plugin you delete stays deleted. New versions of sb update the samples you haven't changed; a file you edited or wrote yourself is never overwritten.
