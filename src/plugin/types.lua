---@meta
-- Describes sb's plugin API to the Lua language server (LuaLS). Written by sb,
-- which overwrites changes. To use it, create ~/.config/sb/plugins/.luarc.json:
--
--   { "workspace.library": ["../plugin-types"] }

---What `entry()`, commands and hooks receive.
---@class sb.Context
---@field cwd string Directory of the active panel
---@field path? string Path of the selected entry
---@field name? string Name of the selected entry
---@field type? "file"|"dir"|"link"|"other" Type of the selected entry
---@field files string[] The marked paths, or else the selected one
---@field marked string[] The marked paths only
---@field panel "left"|"right" The active panel
---@field other_cwd? string Directory of the other panel, in dual-panel mode
---@field args string[] What was typed after the command's name
---@field prev? string The previous directory, in `on_cd`

---What `peek()` receives.
---@class sb.PeekContext
---@field path string
---@field ext string Lowercase extension without the dot, or ""
---@field max_lines integer Lines beyond this are cut off

---@class sb.Peek
---@field lines string[]
---@field footer? string

---@class sb.Previewer
---@field exts? string[] Extensions; "*" is any file
---@field names? string[] File names; `*` in them stands for any text

---@class sb.Command
---@field desc? string Shown in the Plugins panel
---@field run fun(ctx: sb.Context)

---The table a plugin returns.
---@class sb.Plugin
---@field description? string Shown in the Plugins panel
---@field preview? sb.Previewer
---@field commands? table<string, sb.Command|fun(ctx: sb.Context)>
---@field setup? fun()
---@field entry? fun(ctx: sb.Context)
---@field peek? fun(ctx: sb.PeekContext): sb.Peek|string|nil
---@field on_start? fun(ctx: sb.Context)
---@field on_cd? fun(ctx: sb.Context)
---@field on_select? fun(ctx: sb.Context)
---@field on_quit? fun(ctx: sb.Context)

---@class sb.SpawnResult
---@field status integer Exit code, or -1
---@field stdout string
---@field stderr string

---@class sb.SpawnOptions
---@field id? string Stops this plugin's running job of the same id

---@class sb.Stat
---@field type "file"|"dir"|"link"|"other" "link" only if it is broken
---@field is_link boolean
---@field size integer In bytes
---@field mtime integer As `os.time()`

sb = {}

---Show a message in the status line.
---@param msg string
function sb.notify(msg) end

---Change the active panel's directory.
---@param path string
function sb.cd(path) end

---Reload the active panel's listing.
function sb.refresh() end

---Move the cursor to an entry.
---@param name string
function sb.select(name) end

---Mark entries.
---@param names string[]
function sb.mark(names) end

---Unmark all entries.
function sb.clear_marks() end

---Fill sb's clipboard, for pasting.
---@param paths string[]
function sb.clipboard_set(paths) end

---Open a file in `$EDITOR`. Not in hooks.
---@param path string
function sb.edit(path) end

---Open a file in the pager. Not in hooks.
---@param path string
function sb.view(path) end

---Run a shell command in the foreground. Not in hooks.
---@param cmd string
function sb.run(cmd) end

---Run a command in the background: a string by `sh`, a list without a shell.
---@param cmd string|string[]
---@param on_done? fun(result: sb.SpawnResult)
---@param opts? sb.SpawnOptions
function sb.spawn(cmd, on_done, opts) end

---Run a command in the background and wait for its result, while sb goes on.
---Only in `entry()` and commands.
---@param cmd string|string[]
---@return sb.SpawnResult
function sb.exec(cmd) end

---Ask a yes/no question. Only in `entry()` and commands.
---@param prompt string
---@return boolean
function sb.confirm(prompt) end

---Ask for a line of text; `nil` if cancelled. Only in `entry()` and commands.
---@param prompt string
---@param prefill? string
---@return string?
function sb.input(prompt, prefill) end

---Let the user choose from a list: strings, or tables with a `label`. Returns
---the chosen item and its index; `nil` if cancelled. Only in `entry()` and
---commands.
---@generic T: string|number|{ label: string }
---@param title string
---@param items T[]
---@return T?
---@return integer?
function sb.pick(title, items) end

---Run a shell command, then ask a yes/no question below its output.
---Only in `entry()` and commands.
---@param cmd string
---@param question string
---@return boolean
function sb.confirm_shell(cmd, question) end

---The line `plugin_opt_<plugin>/<key> = <value>` of sb's config, in the type
---of `default`, which is returned if there is none.
---@generic T: string|number|boolean|nil
---@param key string
---@param default? T
---@return T
function sb.setting(key, default) end

---Look at a file, following links; `nil` if it doesn't exist.
---@param path string
---@return sb.Stat?
function sb.stat(path) end

---Quote text for the shell.
---@param text string
---@return string
function sb.quote(text) end

---@param value any
---@return string
function sb.json_encode(value) end

---@param text string
---@return any
function sb.json_decode(text) end

---sb's version.
---@return string
function sb.version() end

---The plugin's directory.
---@return string
function sb.plugin_dir() end

---A directory for the plugin's own files, created if needed.
---@return string
function sb.data_dir() end
