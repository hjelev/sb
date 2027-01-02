# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- A fourth view, after the dual panels (`` ` ``): the list and the preview with a sidebar of places, which are your home, its folders like Documents and Downloads, the root folder and the trash. Click a place, or go there with `Tab` or `Shift+Tab` and press `Enter`
- The Settings panel has switches for what the sidebar lists: places, bookmarks, remote mounts or any combination of them. Remotes that are not mounted are dim; opening one connects to it
- The rows of the Settings panel can be clicked
- `Shift+Tab` switches panes in the preview, too

### Fixed
- After filtering the folder while the preview had the focus, the arrow keys move in the list
- In a low terminal, the Settings panel scrolls to the selected row
- A moved border of the preview is taken into account for the first preview after the start

## [0.15.5] - 2027-01-02

### Added
- `.deb` packages for Debian, Ubuntu and Raspberry Pi OS (amd64, arm64, armhf) in every release
- Nix flake: `nix run github:hjelev/sb`

## [0.15.4] - 2027-01-01

### Added
- The Integrations panel can install tools with apt (on Debian, Ubuntu and derivatives) and, if they are published on crates.io, with Cargo. If several package managers have the tool, the install dialog lets you choose

### Changed
- `Ctrl+C` stops an install started from the Integrations panel without closing sb

### Fixed
- Split shell + preview (`i`) shows images with `chafa`, `viu` or `timg`; before, the preview pane closed at once for images and other binary files

## [0.15.3] - 2027-01-01

### Changed

- Image previews load faster: images are scaled to the size of the preview pane rather than up to 2048 pixels.

### Fixed

- Parts of tall images stayed on the screen below the preview pane in WezTerm.

## [0.15.2] - 2027-01-01

### Changed

- Search shortens the folders of a long path instead of cutting off the file name, and shows the part of a long line that matches.
- Search lists files whose name contains the query first, and highlights it there instead of single letters all over the path.
- Search shows which of how many results is selected, and says why the list is empty: still looking, nothing typed yet, an invalid regular expression or no matches.
- Content search mentions its limits only when one was reached. `Ctrl+L`, which changes them, is in the footer.
- `Enter` in Search is labelled "go to file", which is what it does; for a match in a file's content the status line names the line.
- The Remote Mounts panel stays open while connecting. If that fails, it says why, so another try or another host is at hand.
- The Remote Mounts panel lists what is mounted first, gives long names more room and offers only the keys that work on the selected row.
- The Plugins panel has column headers, and a plugin that failed stays marked while selected.
- The Plugins panel shows long errors and descriptions over several lines.

### Fixed

- The scrollbar of the search results shows the position in the list.
- Panels no longer cut off their footer in a narrow terminal: shortcuts that don't fit are left out, and `Esc` always stays.

## [0.15.1] - 2026-12-31

### Added

- Plugins: `sb.pick(title, items)` lets the user choose from a list, which typing filters.
- Plugins: `sb.exec(cmd)` runs a command and returns its result, while sb stays usable.
- Clicking the already selected item opens a menu of the actions for it, like edit, copy, rename and delete.
- `Ctrl`+click marks single items, and `Shift`+click everything between the current and the clicked item. `Alt`+click does the same as `Shift`+click, for terminals that keep that for selecting text.
- The list has column headers, which show how it is sorted. The split views show that at the top of each panel, if there is room.
- `<` and `>` move the border between the panels in the split views. Each view remembers its own.
- Setting for the terminal's background (`Terminal background` in Themes), for light terminals that don't tell by `COLORFGBG`.

### Changed

- Plugins: `sb.confirm` and `sb.input` open a dialog instead of clearing the screen. What a command did before asking, like `sb.cd`, is now visible behind it.
- The `git-commit` plugin no longer blocks sb while the AI writes the commit message.
- The footer offers the shortcuts for the selected, marked or copied items, or the keys of the open dialog, instead of always the same ones. All shortcuts are in the help (`h`).
- `Enter` in the delete dialog moves to the trash instead of deleting for good, which now has a button of its own (or `y`). On remotes and in archives, which have no trash, `Cancel` is preselected.
- Files show their real size instead of the disk space they take (`45B`, not `4.0K`), also in `sb -l` and the totals.
- The list only shows group and owner if not all items have the same, and dates are shorter: `18:48` for today, `1 Jun` for this year, else `Jun 2024`. `sb -l` still shows them in full.
- The split views show sizes in narrower panels, before giving room to the date.
- All dialogs that ask for a decision have buttons, which work with the arrow keys or `Tab`, `Enter` and the mouse. The keys are in the footer.
- Marked items have a bar at their left, also under the cursor, and the `marked` colors of the theme or skin.
- A path too long for the header or a panel title is shortened at its start, so that the current folder stays visible.
- The original theme has colors for light terminals, if the terminal tells by `COLORFGBG` that it is one.

### Fixed

- Marked items looked like the one under the cursor in most themes, and the `marked` colors of skins were ignored.
- Dialogs had the background of the terminal instead of that of the theme.
- File names were hard to read in the solarized theme, as were some file types in other themes.
- The `…` of shortened names was cut off in wide lists and in the right panel.
- Without a Nerd Font, links had an icon that needs one, and the position in the list lacked a separator (`320` for 3 of 20).
- With `NO_COLOR`, there were half circles around keys and buttons, and nothing showed which button or tab was selected.
- The `git-commit` plugin uses the AI model chosen in the settings instead of always the default one.

## [0.15.0] - 2026-12-29

### Added

- Plugins: `sb.quote(text)` quotes text for the shell, and `sb.spawn` also takes a list (`{ "du", "-sh", path }`) that runs without a shell.
- Plugins: `<name>/main.lua` can `require` the files next to it.
- Plugins: `r` in the Plugins panel reloads all plugins, without restarting sb.
- Plugins can have several commands (`M.commands`), each with its own key, and take arguments: `:<plugin>/<command> <args>`.
- Plugins can have settings (`plugin_opt_<plugin>/<key> = <value>` in the config, read with `sb.setting`) and a description for the Plugins panel.
- Plugins: previewers can be registered for file names like `Makefile` or `*.config.js`.
- Plugins: `ctx` also has the selected entry's `type`, the `marked` files, the other panel's directory and the arguments; `sb.stat` tells a file's type, size and date.
- Plugins: `sb.spawn` with an `id` stops the plugin's older job of that id.
- A description of the plugin API for the Lua language server, in `~/.config/sb/plugin-types/`.

### Changed

- The bundled plugins in `~/.config/sb/plugins/` are updated along with sb, unless you edited them.
- Plugins: `sb.spawn` runs commands in the active panel's directory, like `sb.run`, instead of the one sb was started in.
- Plugins: `on_select` is called once the cursor rests on an entry for a moment, not for each one passed.
- Plugins: a previewer for `"*"` also gets files without an extension.

### Fixed

- Security: the bundled `duh` plugin ran shell commands contained in the name of the selected file, e.g. `$(command)`. Installed copies are updated automatically; if you edited yours, take over the `sb.spawn` line from `examples/plugins/duh.lua`.
- Plugins no longer overwrite each other's global variables and functions.
- Plugins: `sb` is available while a script loads and in `setup()`, and can be kept in a local variable.
- Plugins: an error disappears from the Plugins panel once the failed function works again, a disabled plugin is shown as off even if it had failed, and errors in hooks are shown in the status line.
- Moving the mouse while leaving sb, or while it opens an editor or pager, no longer leaves strange characters like `35;40;12M` in the terminal.

## [0.14.3] - 2026-12-28

### Added

- Pasting or moving an item whose name is taken now offers to overwrite it or skip it, besides renaming, also for all further conflicts. The old item goes to the trash, once the new one is complete. On remotes and in archives, which have no trash, it is deleted; the dialog says so. Folders are replaced as a whole, not merged.

### Fixed

- Moving a file to a network mount no longer deletes the original when the server fails to store the end of it, e.g. because its disk is full. Such copies are now reported as failed, too.
- Extracting or previewing a zip file with `[`, `*` or `?` in its name no longer opens another one that matches it as a pattern (`a1.zip` for `a[1].zip`).
- Saving a note no longer overwrites the target of a link planted in the folder under the name of sb's temp file, and keeps the permissions of the `.sb` file.
- `sb -l | head` no longer ends with a panic message when the reader closes the pipe; `--help` and `--version` neither.
- Content search no longer keeps whole lines of minified files in memory: of a long line only the text around the match is stored and shown. Searching for plain text is also several times faster.
- Adding up the sizes of very deeply nested folders no longer crashes sb.
- Protecting a file with age, or removing the protection, keeps its note.
- When a note can't be saved, its dialog stays open instead of dropping the text.
- Opening an archive or a SQLite database, switching between its tables and listing rclone remotes no longer freeze sb while the tool is working. The commit key waits for a slow `git status` for 3 seconds at most, then shows the diff.
- A Lua plugin stuck in an endless loop is stopped after 5 seconds of computing. Waiting, e.g. for a command or an answer, doesn't count.
- With folder sizes on, sorting no longer puts back the folders' own dates in place of the newest date inside them. With them off, folders no longer show sizes looked up before.
- A very small terminal, e.g. a tmux pane of three rows, no longer crashes sb.
- Clicking in a scrolled Themes panel no longer changes another setting than the one under the pointer. Clicks in a filtered list hit the right row, too, and in the Bookmarks and Remote Mounts panels the whole row reacts.
- Dragging the scrollbar of a file list reaches the end of the list, and the bar follows the pointer. In the preview and dual panel views it can be grabbed where it is drawn.
- Image previews are shown as blocks inside tmux, screen and Zellij started from kitty, instead of staying blank.
- The Remote Mounts panel scrolls when there are more remotes than rows.
- Image previews no longer cover dialogs in kitty, or lose a part to them in iTerm2 and WezTerm.
- The cursor is in the right place after wide characters (CJK, emoji) in text inputs, and long search queries and paths scroll with it. Long names with such characters are shortened with `…`.
- With `NO_COLOR` the right panel marks the cursor row and marked items like the left one.
- A list left empty by a filter says so.
- Selected rows in panels use the text color of the skin, e.g. black on cyan in Midnight Commander.
- Installing sshfs, fuse-zip and archivemount from the Integrations panel uses packages that exist for macOS. On Linux, where Homebrew has no rar, it is no longer offered.
- The rename and delete dialogs no longer freeze on slow network mounts by looking at the disk for every frame.

### Changed

- `sb -l` and the other lists print no colors when the output is not a terminal, as `ls` does.
- `sb PATH`, `sb -l PATH` and `sb -e PATH` report a path that doesn't exist instead of opening the file manager.
- Copying is left to the kernel on Linux: on filesystems such as Btrfs and XFS copies share the disk space of the original. Sparse files, such as disk images, stay sparse.
- With folder sizes on, sizes and dates are read in one pass instead of three, and marking items no longer reads their folders again.
- `sb -l 2024` lists a file or folder named `2024` if there is one, instead of a tree of that depth. `sb -l2024` always means the depth.
- The AI settings are saved when you pause typing, not on every key.

## [0.14.2] - 2026-12-26

### Added

- Quitting while files are being copied, moved, zipped, extracted, downloaded or deleted asks first. The dialog can also stop the job without quitting.
- `t` in the delete dialog moves the items to the trash, from where a file manager can restore them. Not available on remotes and in archives.

### Changed

- Git: pushing an amended commit no longer overwrites commits somebody else pushed meanwhile (`--force-with-lease` instead of `-f`). A `git-commit` plugin already installed keeps its own code: delete `git-commit.lua` from the plugins folder and copy the new one from `examples/plugins` to get this there.
- Files being copied and archives being extracted get their name only once complete. Stopping a job, or closing the terminal, removes what is unfinished instead of leaving a cut-off file that looks whole.
- Large files moved to another filesystem are removed from the source in the background.

### Fixed

- Renaming or moving an item (also with Organize) takes its note along; it used to be lost. This includes bulk renaming through `vidir`, and quitting during a move.
- Protecting a link with `age` is refused. It replaced only the link, reported success and left the file it points to readable.
- Moving many items no longer freezes sb.
- Git: a repository without commits is no longer reported as "not a git repository", so the first commit can be made from sb, and a file that was only touched no longer shows the repository as changed.
- Deleting large or remote folders no longer freezes sb.
- An SSH host and an rclone remote with the same name are no longer mixed up when opening or unmounting one of them.
- Dual panel: going up from the top folder of an SSH/rclone mount in the right panel returns to where the mount was opened.
- Plugins: `sb.spawn` calls back when the command ends, even if it left a process running in the background. It used to wait for that too, ignoring the timeout.
- Keys pressed and clicks made while scrolling are no longer lost.
- Built-in search ignores case for all letters, not only English ones.
- Browsing a repository no longer runs commands set in its own git config (`core.fsmonitor`, filters).
- Named pipes, sockets and devices are no longer opened, which could freeze sb.
- Creating a zip keeps links as links, and reports files that could not be read.
- Quitting waits for rclone to finish uploading, and unmounting is refused until then.
- Deleting tolerates files that vanish meanwhile, and never follows a folder that is swapped for a link.
- Copying works on mounts that can't rename files.
- Leaving a mount works if the folder it was opened from is gone.
- A server that doesn't answer no longer freezes sb through a bookmark or a folder in `/mnt`.
- The split view works with tmux's `base-index` set, and from inside tmux.
- `sb -l`, `sb -t` and the terminal title no longer pass on escape sequences in file names.
- Organize no longer fails on larger folders because the AI's reply was cut off.
- The trash is refused on btrfs subvolumes that are not mounted themselves, where file managers would not find it.
- Content search with `rg` and `fzf` works on file names with colons, downloads get readable names instead of `%20`, and commit messages keep their spacing.

## [0.14.1] - 2026-12-25

### Added

- Preview pane: `.diff`/`.patch` files through `delta`, and the text of `.cast` recordings through `asciinema` (2.x and 3.x).
- Preview pane: `chafa` renders images when `timg` is missing, including formats sb can't decode itself. SVGs fall back to `timg`/`chafa`, then to their source, when `resvg` is missing or fails.
- Preview pane: delimited files (`.csv`, `.tsv`, `.psv`, ...) show as an aligned table; the delimiter is detected.
- Preview pane: minified JSON is shown indented. Files already spread over lines are shown as they are.
- `.mermaid` files are recognized as Mermaid diagrams.

### Changed

- Copying a symlink now creates a symlink instead of a copy of what it points to, so a relative link pasted into another folder may point nowhere (as with `cp -a`). On filesystems without symlinks the contents are copied.
- Copying a named pipe, socket or device reports an error; copying a pipe used to hang.
- Closing the editor on an `age` file without changes no longer asks for a new passphrase.

### Fixed

- Renaming to a name that already exists no longer silently replaces the other file.
- A config file that can't be read is no longer overwritten with defaults on exit (losing API keys, bookmarks and shortcuts); saves are now atomic.
- Notes that can't be read are no longer overwritten when another note is saved.
- A failed archive unmount can no longer delete files inside the mounted archive.
- Protecting a file with `age` reports when the unencrypted original could not be removed.
- Mistyping the passphrase after editing an `age` file no longer discards the edits: you can retry, or keep the edited copy. An interrupted re-encryption can't damage the original.
- Copying a deeply nested folder, or a folder into itself, no longer crashes.
- Copies and moves across filesystems keep permissions and symlinks; moves also keep modification times.
- Failed transfers, extractions, archive creation and organize runs say why they failed.
- Failing to save a setting is reported.
- Error messages such as "rename failed" are no longer cleared by the directory refresh that follows.
- Git commit, push and tag failures show git's own output and the reason.
- Deleting removes exactly the items listed in the confirmation, and a failure names the item.
- A failed SSH/rclone unmount is reported and can be retried; a failed mount leaves the tool's message on screen until Enter is pressed.
- The decrypted copy of a previewed `.age` file is removed even if the viewer fails.
- Failures to start a shell or viewer, or to toggle the executable bit, are reported with the reason.
- Dual-panel mode: with the right panel active, git commit/tag, the command runner, shells, rename, zip, extract, paste, download, `delta` compare, image slideshows, search, sorting and the hidden-files toggle act on the right panel instead of the left one.
- Preview pane: `bat` is used when installed as `batcat` (Debian/Ubuntu), and follows its switch in the Integrations panel.
- Preview pane: switching off `image-native` now applies to the pane, and switching any integration rebuilds previews already shown.
- Preview pane: HTML (`links`) and hex dumps (`hexyl`) fit the width of the pane.
- Preview pane: audio info works when only `sox` is installed without `soxi`.
- PDF previews no longer stop after 8 pages without saying so.
- A slow or locked SQLite database, or an SVG `resvg` can't finish, no longer holds up sb indefinitely.
- Zipping a selection that contains a file named `-m` no longer deletes the zipped files, and other names starting with `-` are no longer taken as `zip` options.
- Items inside a folder expanded with `+` can be zipped, and renaming one keeps it in its folder instead of moving it up. Adding a note to one is refused instead of being saved for an item of the same name in the current folder.
- Closing the terminal, or ending sb with `SIGTERM`, now unmounts archives and remotes, removes temporary files and saves settings.
- Ctrl+C in a viewer, shell or prompt started from sb stops only that program. It used to end sb too, leaving mounts and decrypted `age` files behind.
- Protecting or unprotecting a file with `age` keeps its permissions; a private file used to become readable by others.
- A failed download no longer leaves a partial file or destroys the file it was meant to replace. `curl` downloads work for URLs with brackets.
- Extracting archives no longer freezes sb. `unzip` warnings are not reported as failures, and `app.tar.gz` is extracted to `app` instead of `app.tar`.
- Errors and passphrase prompts of archive mount tools no longer garble or block the screen; the reason is shown on the status line.
- A name conflict or the end of a copy no longer closes a dialog you are typing in, and background refreshes keep the cursor and marks on the same items.
- Dual panel: fuzzy and content search select the result in the active panel, the rename dialog names the right file, unmounting also leaves the mount in the right panel, and a folder that can't be opened there no longer changes the panel's path.
- Connecting to an SSH host or rclone remote no longer blocks sb: it runs in the background and can be cancelled with `u` in the Remote Mounts list. The terminal is handed over only when the server asks for a password or about its host key, and failures show ssh's own reason.
- Browsing a slow remote folder (SSH, rclone, NFS, SMB, ...) no longer blocks sb. The folder is read in the background while the current one stays usable, and you can go elsewhere instead of waiting. Disk space is looked up in the background too.
- SSH hosts are mounted by their alias, so all their settings in `~/.ssh/config` apply (e.g. `ProxyJump`). A mount whose connection died reports errors after about a minute instead of hanging forever.
- Items stay in the clipboard after being moved or renamed and can be pasted again; the second paste used to fail because it looked for them in the old place.
- Content search (`g`) without `fzf` opens the built-in search instead of jumping to an arbitrary file.
- Links to parent folders no longer repeat endlessly in the tree or fill the search index, and typing in content search stops the previous query.

## [0.14.0] - 2026-12-20

### Fixed

- Markdown previews and the `glow` pager work with a snap-installed `glow`: the file is fed on stdin, so paths under `/tmp` or in hidden directories in `$HOME` no longer fail with "no such file or directory"

## [0.13.0] - 2026-12-16

### Added

- Preview line wrap toggle (`W`, persisted as `preview_wrap` in `~/.config/sb/config`); with wrap off, long lines scroll sideways with `Left`/`Right` while the preview has focus, `Shift+Left`/`Shift+Right` from either pane, or the horizontal / `Shift`+mouse wheel
- Preview position indicator in the footer ("41–80/220", plus the first visible column when scrolled sideways)
- Preview scroll position is remembered per file and restored when you come back to it
- Folder previews follow the list's sort order and hidden-file setting, show the listing immediately and fill in the recursive total once it is computed
- Truncated previews end with a dim "output cut" marker so the end of the scroll isn't mistaken for the end of the file
- `F1` toggles the tabbed overlay

### Changed

- Digit bookmark keys (`0`–`9`) resolve bookmarks the same way as the Bookmarks panel: slots saved in `~/.config/sb/config` now work, and a slot deleted in the panel no longer opens its `SB_BOOKMARK_N` path
- Preview builds are debounced while the selection is moving, so holding an arrow key no longer starts a preview for every entry passed
- `PageUp`/`PageDown` in the preview move one pane height with a line of overlap, and scrolling stops with the last line at the bottom
- Mouse wheel in preview mode scrolls the pane under the pointer, whichever pane has keyboard focus
- Folder dates showing the newest modification time inside each folder now follow the folder size setting (`s`); with it off, folders show their own date and no recursive scan runs on every directory load.

### Performance

- Tool availability checks are cached instead of spawning `which` on every preview.
- Previews: bounded LRU cache, capped reads of large text files, superseded previews cancel their external tools, preview tools have a timeout and output cap, image PNG encoding moved off the UI thread.
- File lists build table rows only for the visible window.

### Fixed

- Preview ANSI parsing: tabs keep their indentation, 256-color/truecolor (including `:` separators) and attribute resets render correctly, and non-color escape sequences no longer leak into the text
- Unreadable files (e.g. root-only) show an error instead of looking like empty text files
- Cached previews are invalidated when the theme, sort mode or hidden-file setting changes
- A plugin previewer returning empty output no longer makes the preview re-request on every tick

## [0.12.3] - 2026-11-17

### Added
- Bundle the example Lua plugins into the binary and copy them to `~/.config/sb/plugins/` on first start, so Homebrew and `cargo install` users get them too (`cdlog` and `linecount` start disabled)
- "Hide notes" toggle in the View tab hides per-file notes in the file list (persisted as `hide_notes` in `~/.config/sb/config`)

### Changed
- Tabbed overlay reorganized into Search, Bookmarks, Remote Mounts, View (Themes + Sorting), Settings, Extensions (Plugins + Integrations), Shortcuts and Help; `Tab`/`Shift+Tab` cycle tabs and `Left`/`Right` switch between screens inside a grouped tab
- Theme panel toggles (Nerd Fonts, Filename colors, Disable clock, Hide notes) are navigated with `Up`/`Down` above the theme list
- Folder filter resets the selection to the first match and hides the highlight while typing

### Fixed
- Closing help no longer blinks the screen on sixel/iTerm2 terminals: the logo area is repainted from the last frame instead of clearing the whole terminal

### Removed
- Unused `clap` dependency

## [0.12.2] - 2026-10-31

### Fixed
- Overlapping external commands no longer race on the process-wide SIGINT disposition: the ignore is reference-counted, so one command finishing can't re-arm `Ctrl+C` against sb while another is still running (this caused intermittent CI test failures)
- Release builds for `aarch64-apple-darwin` now run on the `macos-15` runner; GitHub is retiring macOS 14 images, which cancelled the 0.12.1 release build (0.12.1 was tagged but never published)

## [0.12.1] - 2026-10-31

### Fixed
- macOS build: `openpty` is called with pointer types that match both the macOS and Linux `libc` signatures (the 0.12.0 release failed to compile on macOS, so 0.12.0 was tagged but never published)
- Removed an import that was unused on macOS
- `Cargo.lock` is now tracked so CI's `--locked` checks work and release builds use pinned dependencies

## [0.12.0] - 2026-10-31

### Added
- Terminal tab/window title shows `📂 sb: <dir>` and updates as you navigate; the previous title is saved and restored on exit (`SB_TITLE_ICON` changes the glyph, `SB_TERM_TITLE=0` disables it)

### Changed
- AI commit messages: models are stored per provider, requests retry on a 404 model error, and the max token limit is raised
- Preview cache is invalidated when a file's size or modification time changes, so edited files no longer show stale previews
- Clearer error messages, e.g. a missing viewer now says whether the command is not on `PATH` or the absolute path does not exist
- Large internal rework of error handling, image rendering errors, viewer launching and session cleanup

### Fixed
- `Ctrl+C` inside an external viewer (`less`, `bat`, `glow`, `links`, ...) no longer kills sb
- Terminal state, title and archive mounts are restored exactly once on exit or panic, and a panic in a background worker no longer tears down the session
- The last-directory file for shell integration is written even if leaving the TUI session reports an error

## [0.11] - 2026-07-19

### Added
- New integrations: `diffnav` (file-tree diff navigator for the `G` git diff preview), `xleak` (`.xlsx`/`.xls`/`.ods` spreadsheets), `doxx` (`.docx` documents) and `timg` (image/video preview, preferred when installed)
- Video playback in the preview pane via `timg` (kitty graphics protocol)
- Integration-backed previews now render in the preview pane as well as on `Enter`: Markdown (`glow`), Mermaid (`mmdflux`), HTML (`links`), PDF (`pdftotext`), SQLite (`sqlite3`), hex (`hexyl`) and audio tag info (`soxi`)

### Fixed
- Mermaid previews (`mmdflux`) no longer hang the app on terminal queries

## [0.10] - 2026-07-18

### Added
- Yazi-style Lua plugin system: drop `<name>.lua` or `<name>/main.lua` into `~/.config/sb/plugins/`; plugins can register commands, previewers and hooks, run background jobs with `sb.spawn`, and prompt with `sb.confirm`/`sb.input`
- **Plugins** panel (`P`) to run, enable/disable and bind keys to plugins (persisted as `plugin_key_<name>` / `disabled_plugins`); `;` then `:<name>` runs a plugin by name
- `Ctrl+G` runs a plugin named `git-commit`; ready-to-copy examples in `examples/plugins/` (`git-commit`, `touch-notify`, `linecount`, `cdlog`, `duh`)

### Fixed
- Kitty graphics commands send `q=2` so terminal acknowledgements no longer leak in as stray key presses

### Changed
- Internal code structure improvements

## [0.9] - 2026-07-04

### Added
- Custom keyboard shortcuts: a new **Shortcuts** panel tab lists all 42 rebindable browsing commands grouped by category — press `Enter` on a command to capture a new key, `Backspace` to reset it to the default; reserved structural keys (arrows, Enter, Esc, Tab, Space, etc.) and combos already used by another command are rejected with a warning; overrides persist as `shortcut_<id> = <combo>` in `~/.config/sb/config`, and the Help tab plus the footer pills automatically show the custom bindings
- AI-generated commit messages: press `Ctrl+G` in the commit prompt (`G`) to draft a one-line message from the working-tree diff (Groq or GitHub Models), with a new Settings panel to configure provider/model/API key (live key validation), persisted to `~/.config/sb/config`; per-provider API keys and an optional auto-commit mode
- AI folder organization (`Ctrl+O`): propose grouping the current folder's files into new or existing subfolders, review the plan, then confirm before anything moves
- Four new colorful bundled theme skins: Synthwave, Coral Reef, Cyberpunk Neon, and Bubblegum Pop

### Changed
- Improved theme handling

## [0.8] - 2026-06-25

### Added
- Seven new themes: AIberto, Dracula, Rosé Pine, Everforest, Kanagawa, One Dark, Bannana
- Option to disable the header clock and show a disk-usage pill instead (`disable_clock` in `~/.config/sb/config`)

### Changed
- Improve free disk space display in the header
- Improve mouse support
- Make CLI list/tree output follow the GUI configs
- Redesign shortcut pills (rounding suppressed when Nerd Fonts are disabled)
- Performance improvements
- Large internal refactors: render submodules, key-dispatch modules, `SizeState` grouping, centralized TUI colors via `ThemeSpec`

### Fixed
- Dual panel refresh bug

## [0.7] - 2026-06-18

### Added
- Press `/` to quick-filter the current folder listing
- Search (`/`) inside the Integrations panel
- `zellij` support as a tmux-split fallback
- Toggle Nerd Fonts and file name colors directly from the Themes menu
- Delete env-defined bookmarks with `d`
- Deploy all theme skins during installation
- Auto dark/light mode for the HTML docs site

### Changed
- Git workflow now pulls before pushing
- Improve release pipeline
- Code de-duplication and restructuring across modules

### Fixed
- Bug in git integration
- Integrations search no longer blocked toggling with `Space`
- Homebrew install notes in release output
- Assorted docs fixes

## [0.6] - 2026-05-17

### Added
- Dual panel mode with independent navigation
- SSH/rclone remote host picker
- Persistent config: saves view mode and theme across sessions
- Themes support: Nord, Solarized, Gruvbox with pill selector
- Direct SSH connection option to remote hosts

### Changed
- Improve git status detection
- Add line numbers for text file preview
- Adjust header spacing and footer shortcut design
- Make folder names change color with the active theme
- Improve pills design and dual panel tree view bugs

### Fixed
- Multiple dual panel mode bugs
- Fix `o` shortcut in dual panel mode

## [0.5] - 2026-04-26

### Added
- Directory tree view (expand/collapse with `+`/`-`)
- Mouse support (click navigation, scroll)
- Preview mode (`` ` `` key) with image preview via sixel/`chafa`
- File download functionality with progress bar
- Scrollbar in large folders
- OS icon in header
- `resvg` integration for SVG image preview
- Rounded corners to menus and redesigned delete dialog

### Changed
- Improve `bat` integration in preview and tab behaviour
- Improve image preview rendering
- Improve header and footer look and feel
- Improve CLI parameters handling and size sorting
- Rework integrations screen scrolling
- Code restructure across multiple modules

### Fixed
- Bug in mouse support
- Shortcut bug fixes

## [0.4] - 2026-04-21

### Added
- SQLite database preview via `sqlite3`
- Git tag creation after `G` commit workflow
- `mmdflux` integration for `.mmd` file preview
- Filter support for path in header via Tab
- Press `t` to edit `~/.todo` text file
- Press `B` to edit clipboard contents
- Press `H` to view git history
- Press `E` to open file in editor with split terminal
- Open a file from CLI — launches associated viewer directly
- `--total-size` option in list mode
- Homebrew installer integration for macOS
- Display current time and date in header

### Changed
- Improve git integration in header (branch, status, commit workflow)
- Improve UI coloring and disk space display
- Update Nerd Font icons for folders and status messages
- Improve help screen and README with screenshots
- Restructure project layout

## [0.3] - 2026-04-21

### Added
- Investigation mode (`I` key) for detailed file metadata
- Group info displayed in metadata view

### Fixed
- Bug fix and improved column spacing

## [0.2] - 2026-04-15

### Added
- Internal file search (similar to `fzf`)
- Note system that saves notes per folder in a `.sb` file
- HTML preview with `links`
- Plain preview with `l`
- Drop to Shell feature
- Execute arbitrary bash command from within the app
- `.cast` file preview via `asciinema`
- `pdftotext` integration for PDF preview
- `NO_COLOR` and `TERMINAL_ICONS` environment variable support
- `ctrl+s` shortcut for sorting menu
- Press `s` for recursive folder size calculation
- Raspberry Pi armv7 support
- Improved `-l` / `-la` list mode with path argument support

### Changed
- Non-blocking recursive folder size scanning
- Improve macOS compatibility
- Speed up disk size calculation
- Improve folder icons and scrolling behaviour
- Improve git integration
- Improve integrations menu (scrolling, design)
- Make Help, Bookmarks, SSH mounts, and Integrations menus tab-style
- Add `%` to folder size display
- Beautify help screen

### Fixed
- Bug in `-l` display
- Bug in multi-file copy/move
- `fzf` integration fix for Raspberry Pi
- Fix `no_color` mode and mount exit behaviour
- Fix permissions alignment when user differs

## [0.1] - 2026-04-15

### Added
- Initial release: Shell Buddy rewritten in Rust
- Terminal UI built with `ratatui` + `crossterm`
- Keyboard-driven file manager with no runtime config files
- CI setup with `cargo-dist`

[Unreleased]: https://github.com/hjelev/sb/compare/v0.15.5...HEAD
[0.15.5]: https://github.com/hjelev/sb/compare/v0.15.4...v0.15.5
[0.15.4]: https://github.com/hjelev/sb/compare/v0.15.3...v0.15.4
[0.15.3]: https://github.com/hjelev/sb/compare/v0.15.2...v0.15.3
[0.15.2]: https://github.com/hjelev/sb/compare/v0.15.1...v0.15.2
[0.15.1]: https://github.com/hjelev/sb/compare/v0.15.0...v0.15.1
[0.15.0]: https://github.com/hjelev/sb/compare/v0.14.3...v0.15.0
[0.14.3]: https://github.com/hjelev/sb/compare/v0.14.2...v0.14.3
[0.14.2]: https://github.com/hjelev/sb/compare/v0.14.1...v0.14.2
[0.14.1]: https://github.com/hjelev/sb/compare/v0.14.0...v0.14.1
[0.14.0]: https://github.com/hjelev/sb/compare/v0.13.0...v0.14.0
[0.13.0]: https://github.com/hjelev/sb/compare/v0.12.3...v0.13.0
[0.12.3]: https://github.com/hjelev/sb/compare/v0.12.2...v0.12.3
[0.12.2]: https://github.com/hjelev/sb/compare/v0.12.1...v0.12.2
[0.12.1]: https://github.com/hjelev/sb/compare/v0.12.0...v0.12.1
[0.12.0]: https://github.com/hjelev/sb/compare/v0.11.1...v0.12.0
[0.11]: https://github.com/hjelev/sb/compare/v0.10.3...v0.11.1
[0.10]: https://github.com/hjelev/sb/compare/v0.9.1...v0.10.3
[0.9]: https://github.com/hjelev/sb/compare/v0.8.3...v0.9.1
[0.8]: https://github.com/hjelev/sb/compare/v0.7.6...v0.8.3
[0.7]: https://github.com/hjelev/sb/compare/v0.6.14...v0.7.6
[0.6]: https://github.com/hjelev/sb/compare/v0.5.19...v0.6.14
[0.5]: https://github.com/hjelev/sb/compare/v0.4.19...v0.5.19
[0.4]: https://github.com/hjelev/sb/compare/v0.3.2...v0.4.19
[0.3]: https://github.com/hjelev/sb/compare/v0.2.39...v0.3.2
[0.2]: https://github.com/hjelev/sb/compare/v0.1.0...v0.2.39
[0.1]: https://github.com/hjelev/sb/releases/tag/v0.1.0
