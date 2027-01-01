<p align="center">
  <img src="docs/images/logo.png" alt="shell buddy - terminal file manager" width="491">
</p>

<p align="center">
  <a href="https://crates.io/crates/shell-buddy"><img src="https://img.shields.io/crates/v/shell-buddy.svg?style=flat-square&color=orange" alt="Crates.io Version" /></a>
  <a href="https://crates.io/crates/shell-buddy"><img src="https://img.shields.io/crates/d/shell-buddy.svg?style=flat-square&color=blue&label=crates%20downloads" alt="Crates.io Downloads" /></a>
  <a href="https://github.com/hjelev/sb/releases"><img src="https://img.shields.io/github/downloads/hjelev/sb/total.svg?style=flat-square&color=brightgreen&label=github%20downloads&kill_cache=1" alt="GitHub Downloads" /></a>
  <a href="https://github.com/hjelev/sb/actions/workflows/release.yml"><img src="https://github.com/hjelev/sb/actions/workflows/release.yml/badge.svg?branch=master&style=flat-square" alt="Build Status" /></a>
  <a href="https://github.com/hjelev/sb/blob/master/LICENSE"><img src="https://img.shields.io/github/license/hjelev/sb.svg?style=flat-square&color=purple" alt="License" /></a>
  <a href="https://github.com/hjelev/sb/stargazers"><img src="https://img.shields.io/github/stars/hjelev/sb.svg?style=flat-square&color=gold" alt="GitHub Stars" /></a>
  <a href="https://cli.masoko.net/tools/sb/"><img src="https://cli.masoko.net/badge/sb.svg" alt="sb on The Terminal Index"></a>
</p>


![Shell Buddy demo: previews, search, two panels, tree view, Git and themes](docs/images/demo.gif)

<details>
  <summary>Show screenshots</summary>
  <img src="docs/images/screenshot-2.png" alt="Dual-panel mode" width="926"/>
  <img src="docs/images/screenshot-3.png" alt="Full listing with tree view and folder sizes" width="926"/>
  <img src="docs/images/screenshot-4.png" alt="Help overlay" width="926"/>
  <img src="docs/images/screenshot-5.png" alt="Themes panel" width="926"/>
  <img src="docs/images/screenshot-12.png" alt="CLI list and tree output (sb -l, sb -t)" width="926"/>
</details>

<details>
  <summary>Show themes</summary>
  <img src="docs/images/screenshot-6.png" alt="Nord theme" width="926"/>
  <img src="docs/images/screenshot-7.png" alt="Gruvbox theme" width="926"/>
  <img src="docs/images/screenshot-8.png" alt="Dracula theme" width="926"/>
  <img src="docs/images/screenshot-9.png" alt="Rosé Pine theme" width="926"/>
  <img src="docs/images/screenshot-10.png" alt="Catppuccin theme" width="926"/>
  <img src="docs/images/screenshot-11.png" alt="Synthwave theme" width="926"/>
</details>

A terminal file manager (TUI) written in Rust using `ratatui` + `crossterm`.

`sb` (Shell Buddy) is a keyboard-driven explorer focused on fast local navigation with optional integrations for previews, archive handling, searching, remote mounts, and lightweight Git workflows.

## What sets sb apart

- **In-TUI Git workflow** — diff preview → status review → commit → push → optional tag, all without leaving the file manager (`G`)
- **AI commit messages** — draft a commit message from the diff with one keypress (Groq or GitHub Models), then edit before committing (`Ctrl+G` in the commit prompt)
- **AI folder organization** — propose grouping the current folder's files into new or existing subfolders, review the plan, then confirm before anything moves (`Ctrl+O`)
- **Custom shortcuts** — rebind any of the 44 browsing commands from the built-in Shortcuts panel; changes persist in the config and the help screen and footer pills update to match
- **Inline path filters** — type `^prefix`, `suffix$`, or `~contains` directly in the path bar to live-filter the listing (`Tab`)
- **Integration manager with one-key install** — see which optional tools are missing and install them via Homebrew, apt or Cargo without leaving the TUI (`I`)
- **Age encryption** — protect or decrypt `.age` files in-place with a single keypress (`p`)
- **Per-file notes** — attach notes to any file, stored in a hidden `.sb` file per directory (`Ctrl+n`)
- **tmux-aware splits** — `i` opens a shell + preview pane; `E` opens a shell + editor pane (falls back to `zellij` when tmux isn't installed)
- **Clipboard edit** — `Ctrl+e` opens the current clipboard contents in `$EDITOR` for quick manipulation
- **CLI list/tree modes** — `sb -l`, `sb -t`, `sb -l2` produce TUI-consistent column output; `sb <file>` skips the TUI and opens with the best available viewer

---

<details>
<summary><strong>Build and Run</strong></summary>

```bash
cargo build
cargo run
```

Release build:

```bash
cargo build --release
```

Release binary path:

```text
target/release/sb
```

List mode examples:

```bash
# Current directory
sb -l

# Include hidden entries
sb -a
sb -la

# Recursive display size + percent share columns
sb -l --total-size

# Full tree output
sb -t

# Tree output limited to depth 2
sb -l2
sb -l 2

# Path can appear before or after --total-size
sb -la /var/log --total-size
sb --total-size -l /var/log

# Open a file directly with the best available previewer/viewer
sb README.md
sb diagram.mmd

# Open a file with pager mode enabled
sb -l README.md

# Open a file in $EDITOR (fallback: nano)
sb -e README.md
```

</details>

<details>
<summary><strong>CLI List Mode</strong></summary>

- `-l [PATH]`: list directory entries and exit.
- `-a [PATH]`: same as `-l`, but includes hidden files.
- `-la [PATH]`: same as `-l`, but includes hidden files.
- `-e [FILE]`: open file in `$EDITOR` (fallback: `nano`) and exit.
- `-t [PATH]`: tree-list recursively (full depth) and exit.
- `-lN [PATH]` / `-l N [PATH]`: tree-list to depth `N` and exit. If something named `N` exists, `-l N` lists that instead; `-lN` is always a depth.
- `--total-size`: when used with `-l`, `-a`, or `-la`, shows recursive display size for each entry and a `%` column with that entry's share of the listed total.

Notes:

- `PATH` is optional and can be placed after `-l`/`-a`/`-la` or after `--total-size`.
- The list output reuses the file manager's auto-calculated owner/group column widths for consistent alignment.
- When invoked as `sb <FILE>`, the app skips the TUI and opens the file directly with best-available viewer output (no pager).
- When invoked as `sb -l <FILE>`, direct file mode uses pager-enabled output.

</details>

<details>
<summary><strong>Installation</strong></summary>

### From crates.io

```bash
cargo install shell-buddy
```

### From Homebrew

```bash
brew install hjelev/tap/sb
```

### From Source

```bash
git clone https://github.com/hjelev/sb.git
cd sb
cargo install --path .
```

### From Releases

Prebuilt binaries and the auto-installer script are available in [GitHub Releases](https://github.com/hjelev/sb/releases).
Use the installer there if you want the fastest setup without building from source.

</details>

<details>
<summary><strong>Core Controls</strong></summary>

The keys below are the defaults — most browsing commands can be rebound from the **Shortcuts** panel (see *Custom Shortcuts* below). Structural keys (arrows, `Enter`, `Esc`, `Tab`, `Space`, `PageUp`/`PageDown`, `Home`/`End`, digit bookmarks, and the fixed F-key/`Del` alternates) are not rebindable.

- `q` / `Esc`: quit (asks first while files are being copied, moved, zipped, extracted, downloaded or deleted; `s` in that dialog stops the job without quitting)
- `\``: toggle modes
- `Enter` / `Right`: open entry / preview file
- `Left` / `Backspace`: go to parent / leave mounted view
- mouse left-click: select clicked entry; on the already selected entry: open a menu of the actions for it (open, edit, copy, rename, delete, ...), chosen by click, by `Up`/`Down` + `Enter`, or by the key shown next to them
- mouse `Ctrl`+left-click: mark/unmark clicked entry, in addition to those already marked and the one clicked before
- mouse `Shift`+left-click or `Alt`+left-click: mark everything from the current to the clicked entry; again: change where the range ends. Many terminals (GNOME Terminal, Ptyxis, ...) keep `Shift`+click for selecting text; use `Alt` there.
- mouse double left-click: open clicked entry (same behavior as `Right`)
- mouse right-click: go to parent / leave mounted view (same behavior as `Left`)
- `Up`/`Down`/`PageUp`/`PageDown`/`Home`/`End`: navigation
- `Space` / `Insert`: mark/unmark current entry
- `*`: toggle all marks
- `c` or `F5`: copy to internal clipboard
- `Ctrl+c`: copy selected full path(s) to system clipboard
- `Ctrl+e`: edit system clipboard text in `$EDITOR`
- `v`: paste. If a name is taken, a dialog offers to overwrite, skip or rename, also for all conflicts at once. What is overwritten goes to the trash, except on remotes and in archives, where it is deleted.
- `m`: move (cut+paste behavior) from internal clipboard
- `d`: delete, after asking: `Enter` or `t` moves to the trash, `y` deletes forever. Remotes and archives have no trash; there, only `y` or the `Delete forever` button deletes.
- `x`: toggle executable bit on selected file(s)
- `p`: protect/unprotect file with `age` (`.age`)
- `F2` or `r`: rename (or bulk rename with `vidir` when multiple are marked)
- `e` or `F4`: open in `$EDITOR` (or `hexedit` for binary if available)
- `l`: view file in the pager (`less`, or `hexyl` for binary files)
- `E`: split tmux (or zellij) session with shell on the left and `$EDITOR` on the right (`Ctrl+e` is clipboard edit)
- `n`: new file or folder (folder starts with `/`)
- `Ctrl+n`: add/edit note for selected item(s)
- `t`: open `~/.todo` in `$EDITOR` (creates it if missing)
- `Z`: archive create/extract flow
- `C`: compare marked file vs cursor file with `delta`
- `G`: Git commit workflow with diff preview, `git status`, commit/push, and optional post-push tag creation
- `H`: Git log as a graph
- `Ctrl+g`: run the `git-commit` plugin, if installed
- `Ctrl+o`: let AI propose how to organize the current folder
- `o`: open with system GUI opener (`open` on macOS, `xdg-open`/`gio open` elsewhere)
- `f`: open Search overlay (filename search; uses built-in search if `fzf` is missing)
- `g`: content search (`rg`, optional `fzf` handoff; falls back to built-in Search content mode when `rg` is missing)
- `;`: open command prompt, run shell command, then wait for keypress before returning to TUI
- `S`: SSH/rclone remote picker
- `i`: split shell (left) + preview (right 30%): `less`, or `chafa`/`viu`/`timg` for images
- `I`: integrations panel
- `b`: bookmarks panel
- `T`: themes panel
- `P`: plugins panel
- `w`: download a URL into the current folder
- `Ctrl+z`: drop to interactive shell in current directory
- `/` (in browsing): quick-filter the current folder listing (not available in dual panel mode)
- `Tab` (in the full list): edit current path inline; supports `/path/^prefix`, `/path/suffix$`, and `/path/~contains` filters
- `Tab` / `Shift+Tab` in Help/Search/Bookmarks/Remote Mounts/Sorting/Integrations: cycle tabs forward/backward
- `s`: toggle folder size calculation in listing (also shows each folder's newest modification time from anywhere inside it)
- `Ctrl+s`: open sort mode menu
- `Tab` (in preview mode): switch between the list and the preview; in dual panel mode: switch panels
- arrows / `PageUp` / `PageDown` / `Home` / `End` (in the focused preview): scroll it; `Shift+Left` / `Shift+Right` scroll it sideways from the list, too
- `W`: wrap long lines in the preview
- `<` / `>`: move the border between the panels in the split views
- `+`: expand selected/marked non-empty folder(s) by one tree level
- `-`: contract selected/marked folder(s) by one tree level
- quick `++`: expand selected/marked non-empty folder(s) to max depth
- quick `--`: collapse all opened folders in tree view
- `0-9`: jump to bookmark (`SB_BOOKMARK_0..9`)
- `.`: toggle hidden files
- `~`: jump to home
- `h` / `F1`: help overlay (reopens the panel closed last)

</details>

<details>
<summary><strong>Custom Shortcuts</strong></summary>

Open the help overlay (`h`) and cycle with `Tab`/`Shift+Tab` to the **Shortcuts** tab (it is the last tab, so `h` followed by `Shift+Tab` gets there directly).

The panel lists every rebindable browsing command grouped by category, showing the current key and the default:

- `Up`/`Down`/`PageUp`/`PageDown`/`Home`/`End`: move the selection
- `Enter` (or `Space`): capture a new key — the next key you press becomes the binding; `Esc` cancels the capture
- `Backspace` / `Del`: reset the selected command to its default key
- `Esc` / `q`: close the panel

Rules:

- Reserved structural keys (arrows, `Enter`, `Esc`, `Tab`, `Space`, `PageUp`/`PageDown`, `Home`/`End`, digits, and the fixed `F2`/`F4`/`F5`/`Del` alternates) cannot be assigned.
- A key already used by another command is rejected with a warning naming the conflicting command — rebind that one first if you want to swap keys.
- Changes apply immediately and persist as `shortcut_<id> = <combo>` lines in `~/.config/sb/config` (e.g. `shortcut_rename = u`, `shortcut_sort_menu = ctrl+t`). You can edit these lines by hand; invalid, reserved, or conflicting entries fall back to defaults on load.
- The help screen and the footer shortcut pills always reflect the active bindings.
- The footer only shows the shortcuts that suit the moment: for the selected, marked or copied items, or for the open dialog. They can be clicked.

</details>

<details>
<summary><strong>Search Overlay Functions</strong></summary>

When Search is open (`f` or fallback from `g`):

- `Up` / `Down`: move result selection
- `Enter`: go to the file of the selected match
- `Esc`: close Search
- `Ctrl+t`: toggle scope between `Filename` and `Content`
- File names that contain the query come first, then folders, then names with its letters spread out
- Query supports regex forms: `re:pattern` or `/pattern/i`
- Content-mode results render as `path:line` with highlighted matching snippets
- Content-mode scanning runs asynchronously (UI remains responsive)

Content limits editor (content scope):

- `Ctrl+l`: open/close limits editor
- `Up` / `Down`: select which limit to edit
- `Left` / `Right` or `-` / `+`: decrease/increase selected limit
- `Shift` + adjust: 10x step
- `r`: reset limits from environment/default values
- `Enter` / `Esc`: close limits editor

</details>

<details>
<summary><strong>Path Editing and Filters</strong></summary>

Press `Tab` while browsing to edit the current path in place.

- Enter a directory path and press `Enter` to jump there.
- Add a suffix filter to keep the current directory but narrow visible entries:
    - `/some/path/^foo`: names starting with `foo`
    - `/some/path/bar$`: names ending with `bar`
    - `/some/path/~baz`: names containing `baz`
- `Esc` from path-edit mode clears the active filter and returns to browsing.

The active filter remains visible in the header until you change directories.

</details>

<details>
<summary><strong>Git Workflow</strong></summary>

Press `G` (or `Ctrl+G`) in a Git working tree to:

- preview the current diff (`delta` side-by-side when available)
- view `git status`
- confirm whether to continue
- enter a commit message inside the TUI — or, once in the commit prompt, press `Ctrl+G` again to generate one with AI from the current diff (the draft stays editable; `Ctrl+G` again retries)
- auto-run `git add --all`, `git commit`, and `git push origin HEAD`
- optionally press `t` immediately after a successful push to create and push a tag

When tagging, the tag input box is prefilled from the latest reachable Git tag when one exists.

AI commit messages use an OpenAI-compatible chat-completions API (Groq or GitHub Models). Pick the provider, model, and API key in the **Settings** panel (open the help overlay with `h`, then `Tab`/`Shift+Tab` to reach Settings). If no key is stored there, the provider's environment variable is used as a fallback (`GROQ_API_KEY` or `GITHUB_TOKEN`).

**Getting an API token:**

- **Groq**: sign up at [console.groq.com](https://console.groq.com), then create a key on the [API Keys page](https://console.groq.com/keys). Groq has a free tier. Paste the key into the Settings panel, or export it as `GROQ_API_KEY`.
- **GitHub Models**: create a [fine-grained personal access token](https://github.com/settings/personal-access-tokens/new) (or a classic token) — no extra scopes are required, just a valid token from a GitHub account with access to [GitHub Models](https://github.com/marketplace/models). Paste it into the Settings panel, or export it as `GITHUB_TOKEN`.

</details>

<details>
<summary><strong>AI Organize</strong></summary>

Press `Ctrl+O` on the active pane's current folder to:

- send the folder's top-level entry names to the same AI provider configured for commit messages (see **Settings** above)
- review the proposed plan — new or reused subfolders and which entries would move into each
- press **Confirm** to create the folders and move the entries, or **Cancel**/`Esc` to discard the plan with no filesystem changes

Nothing is applied until you explicitly confirm. Hidden (dot) entries are never included, and any AI-proposed name that doesn't match a real entry, or any folder name containing a path separator, is dropped before the plan is even shown.

</details>

<details>
<summary><strong>Integrations</strong></summary>

Required behavior:

- `less`: file viewing fallback
- `$EDITOR`: file editing command (defaults to `nano` if unset)

Optional integrations (auto-detected, toggle in `I` panel):

- In the Integrations panel, pressing `Enter` on a missing integration asks for confirmation and installs it with Homebrew (macOS and Linux), apt (Debian, Ubuntu and derivatives; asks for your password through `sudo`) or, for tools published on crates.io, Cargo. If several have the tool, you choose.
- Cargo can install `asciinema`, `bat`, `csvlens`, `delta`, `doxx`, `hexyl`, `jnv`, `mmdflux`, `resvg`, `rg`, `viu`, `xleak` and `zellij`. It builds them from source, which can take minutes.
- Press `/` inside the Integrations panel to search/filter the integration list.

- VCS: `git`
- Viewers/previews: `bat`, `glow`, `mmdflux`, `jnv`, `csvlens`, `hexyl`, `chafa`, `viu`, `sox`, `pdftotext`, `asciinema`, `links`
- Diff/edit helpers: `delta`, `hexedit`, `vidir`, `tmux`, `zellij`
- Archives: `zip`/`unzip`, `tar`, `7z` family (`7z`/`7zz`/`7zr`), `rar`/`unrar`, `fuse-zip`, `archivemount`
- Security: `age`
- Remote mounts: `sshfs`, `rclone`
- Search: `rg`, `fzf`
- Clipboard backends: `wl-copy`/`wl-paste`, `xclip`, `xsel`, `pbcopy`/`pbpaste`

Remote picker (`S`) also lists existing local mounted folders discovered under:

- `/media/$USER`
- `/run/media/$USER`
- `/mnt`
- `/run/user/$UID/gvfs`

If an optional tool is not available, the feature is skipped or falls back gracefully.

</details>

<details>
<summary><strong>Lua Plugins</strong></summary>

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

Running commands:

- `;` then `:<name>` runs a plugin's `entry()` by name, `:<name>/<command>` one of its `commands`. Words after it are passed as `ctx.args`; quote those with spaces (`:hello/greet "Ann Lee"`).
- Open the **Plugins** panel with `P` to run (`Enter`), enable/disable (`Space`), bind a key (`b`), or unbind (`Backspace`) each plugin and command. `r` reloads all plugins, including new files and changed settings, without restarting sb. Load errors show inline — a broken plugin never crashes sb, and one that keeps computing for 5 seconds is stopped.
- Bindings persist as `plugin_key_<name> = <combo>` (or `plugin_key_<name>/<command>`) in `~/.config/sb/config`; disabled plugins as `disabled_plugins = a,b`. Built-in shortcuts always take precedence.
- `Ctrl+g` is hardwired to always run a plugin literally named `git-commit` (see [`examples/plugins/git-commit.lua`](examples/plugins/git-commit.lua)) — independent of the `plugin_key_*` binding system above. If no such plugin is installed/enabled, it just shows a status-line error. The rebindable `G` key runs sb's own built-in git commit+push workflow instead, unaffected by whether the plugin exists.

The `sb` API available to `entry()`, hooks, and `sb.spawn` callbacks:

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

Users configure a plugin with lines like `plugin_opt_<name>/<key> = <value>` in `~/.config/sb/config`; press `r` in the Plugins panel to apply them. `sb.setting("limit", 20)` returns the value of `plugin_opt_<name>/limit` as a number, like the default, or `20` if there is no such line or it is not a number. This works in previewers, too.

For completion and checks in editors with the [Lua language server](https://luals.github.io), sb keeps a description of the API in `~/.config/sb/plugin-types/sb.lua`. To use it, create `~/.config/sb/plugins/.luarc.json` with `{ "workspace.library": ["../plugin-types"] }` and put `---@type sb.Plugin` above `local M = {}`.

Hooks run in the UI thread: a slow `io.popen` there freezes sb, `sb.spawn` doesn't.

Each plugin has its own Lua state, so globals are not shared between plugins. A `<name>/main.lua` plugin can `require` the files next to it (`require("util")` loads `<name>/util.lua`). While the script loads and in `setup()` only the helpers `sb.setting`, `sb.stat`, `sb.quote`, `sb.json_*`, `sb.version`, `sb.plugin_dir` and `sb.data_dir` work; use `on_start` for the rest.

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

Ready-to-copy samples live in [`examples/plugins/`](examples/plugins): `touch-notify` (command), `linecount` (previewer), `cdlog` (hooks + data dir), `duh` (background `sb.spawn`), and `git-commit` (dialogs, `sb.exec` and `sb.run`).

These samples are built into the binary and copied into `~/.config/sb/plugins/` the first time sb starts, whether you installed it with Homebrew, `cargo install` or the shell installer. `cdlog` and `linecount` start out disabled because they act on their own (logging every `cd`, taking over `.txt`/`.log` previews); turn them on in the Plugins panel (`P`). A plugin you delete stays deleted. New versions of sb update the samples you haven't changed; a file you edited or wrote yourself is never overwritten.

</details>

<details>
<summary><strong>Environment Notes</strong></summary>

- `NERD_FONT_ACTIVE=1`: enable Nerd Font icons
- `NO_COLOR=1`: disable file name colors (modifiers like bold/dim still apply)
- `TERMINAL_ICONS=0`: hide all file icons (Nerd Font glyphs and emoji)
- `EDITOR`: editor command used by `e`/`F4`, `E`, `Ctrl+e`, and `t`
- `SB_TITLE_ICON`: glyph shown before the terminal tab/window title (default: `📂`; empty for none)
- `COLORFGBG`: set by some terminals (e.g. Konsole, iTerm2, rxvt) to tell their colors; sb uses it to pick colors for a light background. If yours is light but doesn't set it, choose so in Themes (`Terminal background`)
- `SB_TERM_TITLE=0`: don't set the terminal tab/window title
- `SB_BOOKMARK_0` ... `SB_BOOKMARK_9`: bookmark directories
- `SB_SEARCH_CONTENT_MAX_FILES`: built-in Search content-mode max files scanned (default: `20000`)
- `SB_SEARCH_CONTENT_MAX_HITS`: built-in Search content-mode max matches returned (default: `2000`)
- `SB_SEARCH_CONTENT_MAX_FILE_BYTES`: built-in Search content-mode per-file byte cap (default: `2097152` / 2 MiB)
- `GROQ_API_KEY`: API key fallback for AI commit messages when the Groq provider is selected and no key is stored in config
- `GITHUB_TOKEN`: API key fallback for AI commit messages when the GitHub Models provider is selected and no key is stored in config

Persistent config (`~/.config/sb/config`, `key = value`) also supports:

- `disable_clock = true`: replace the header clock with a disk-usage pill
- `ai_provider = groq`: AI commit message provider (`groq` or `github`; default `groq`)
- `ai_model = ...`: model for AI commit messages (leave empty to use the provider default)
- `ai_api_key = ...`: API key for AI commit messages (overrides the provider environment variable; usually set via the Settings panel)
- `preview_split`, `dual_split`: width of the left panel in the split views, in percent (20 to 80; usually set with `<` and `>`)
- `background = light|dark`: background of the terminal, if it doesn't tell (usually set in Themes)
- `shortcut_<id> = <combo>`: custom key binding for a browsing command (e.g. `shortcut_rename = u`, `shortcut_sort_menu = ctrl+t`; usually set via the Shortcuts panel)
- Nerd Fonts and file name colors can be toggled live from the Themes menu (the choice is persisted here alongside the active theme and view mode)

</details>

<details>
<summary><strong>Shell Integration</strong></summary>

To enable automatic directory change on exit, add the following function to your shell configuration file (e.g., `~/.bashrc`, `~/.zshrc`):

```bash
sb() {
    "$HOME/.cargo/bin/sb" "$@"
    sb_last_path="${XDG_RUNTIME_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}}/sb/last_path"
    if [ -f "$sb_last_path" ]
    then
        cd "$(cat "$sb_last_path")"
        rm -i -f "$sb_last_path"
    fi
}
```

After adding the function, reload your shell configuration:

```bash
source ~/.bashrc  # or source ~/.zshrc
```

</details>

<details>
<summary><strong>Project Structure</strong></summary>

Current code layout is modular:

- `src/main.rs`: app state, event loop, orchestration, and top-level workflows
- `src/app_input.rs`: input editing helpers
- `src/app_meta.rs`: permissions/owner/group metadata helpers
- `src/app_render_cache.rs`: entry render-cache generation
- `src/app_search.rs`: built-in search and path-filter matching helpers
- `src/app_files.rs`: file-type classification helpers
- `src/app_sizes.rs`: folder-size and aggregate-size scanning helpers
- `src/app_git.rs`: Git status/background cache helpers
- `src/app_archive.rs`: archive mount and preview lifecycle helpers
- `src/integration/`: integration catalog, probing, rows, and install flow
- `src/ui/`: CLI output, icons, panels, search spans, and status rendering
- `src/util/`: shared formatting helpers
- `Cargo.toml`: dependencies and release profile settings

</details>

<details>
<summary><strong>Dependencies</strong></summary>

From `Cargo.toml`:

- `ratatui` (UI)
- `crossterm` (terminal events/raw mode)
- `chrono` (timestamps)
- `devicons` (file icons)
- `hostname` (header prompt)
- `users` (owner metadata)
- `clap` (present as dependency)
- `regex` (search regex mode)
- `rayon` (parallel entry render-cache build)
- `unicode-width` (display-width-aware list-mode alignment)

</details>
