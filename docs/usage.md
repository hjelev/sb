# Usage details

[← Back to the README](https://github.com/hjelev/sb#readme)

Every key is listed on the [shortcuts page](https://sb.masoko.net/controls.html) and in sb itself (`h`). This page explains what needs more than a line.

## Deleting, pasting and quitting

- `d` asks first: `Enter` or `t` moves to the trash, `y` deletes forever. Remotes and archives have no trash; there, only `y` or the `Delete forever` button deletes.
- `v` offers to overwrite, skip or rename if a name is taken, also for all conflicts at once. What is overwritten goes to the trash, except on remotes and in archives, where it is deleted.
- `q` asks first while files are being copied, moved, zipped, extracted, downloaded or deleted. `s` in that dialog stops the job without quitting.

## Opening and viewing

- `e` opens binary files in `hexedit`, if available; `l` shows them in `hexyl`.
- `i` splits the terminal into a shell (left) and a preview (right 30%): `less`, or `chafa`/`viu`/`timg` for images.
- `i` and `E` use `tmux`, or `zellij` if tmux isn't installed.
- `o` uses `open` on macOS and `xdg-open`/`gio open` elsewhere.
- `s` calculates folder sizes and also shows each folder's newest modification time from anywhere inside it.

## Views

`` ` `` goes through the views; sb starts in the one you quit it in.

- **List**: with all columns.
- **Preview**: the list and a preview of the selected item.
- **Dual panels**: two folders side by side, to copy and move between them.
- **Places**: the preview view with a sidebar of your home folder, Desktop, Documents, Downloads, Pictures, Music, Videos, the root folder and the trash. Only those that exist are listed. Folders with other names are found through `~/.config/user-dirs.dirs`.

`Tab` and `Shift+Tab` switch between the panes. In the sidebar, `Enter` or `→` opens the selected place in the list; a click does the same.

The sidebar can also list your bookmarks and what is in the Remote Mounts tab. Choose any combination in the **Settings** panel (`h`, then `Tab`). Remotes that are not mounted are dim; opening one connects to it first. In terminals narrower than 60 columns, the sidebar is hidden.

## Path bar and filters

Press `Tab` in the list view to edit the current path in place.

- Enter a directory path and press `Enter` to jump there.
- Add a suffix filter to keep the current directory but narrow visible entries:
    - `/some/path/^foo`: names starting with `foo`
    - `/some/path/bar$`: names ending with `bar`
    - `/some/path/~baz`: names containing `baz`
- `Esc` from path-edit mode clears the active filter and returns to browsing.

The active filter remains visible in the header until you change directories.

## Search

When Search is open (`f` or fallback from `g`):

- `Up` / `Down`: move result selection
- `Enter`: go to the file of the selected match
- `Esc`: close Search
- `Ctrl+t`: toggle scope between `Filename` and `Content`
- File names that contain the query come first, then folders, then names with its letters spread out
- Query supports regex forms: `re:pattern` or `/pattern/i`
- Content-mode results render as `path:line` with highlighted matching snippets
- Content-mode scanning runs asynchronously (UI remains responsive)

### Content limits

- `Ctrl+l` (content scope): open/close limits editor
- `Up` / `Down`: select which limit to edit
- `Left` / `Right` or `-` / `+`: decrease/increase selected limit
- `Shift` + adjust: 10x step
- `r`: reset limits from environment/default values
- `Enter` / `Esc`: close limits editor

## Custom shortcuts

Open the help overlay (`h`), then press `Shift+Tab` to get to the **Shortcuts** tab. Select a command, press `Enter`, then the new key. `Backspace` resets it to the default.

- Reserved structural keys (arrows, `Enter`, `Esc`, `Tab`, `Space`, `PageUp`/`PageDown`, `Home`/`End`, digits, and the fixed `F2`/`F4`/`F5`/`Del` alternates) cannot be assigned.
- A key already used by another command is rejected with a warning naming the conflicting command — rebind that one first if you want to swap keys.
- Changes apply immediately and persist as `shortcut_<id> = <combo>` lines in `~/.config/sb/config` (e.g. `shortcut_rename = u`, `shortcut_sort_menu = ctrl+t`). You can edit these lines by hand; invalid, reserved, or conflicting entries fall back to defaults on load.
- The help screen and the footer shortcut pills always reflect the active bindings.
- The footer only shows the shortcuts that suit the moment: for the selected, marked or copied items, or for the open dialog. They can be clicked.

## Integrations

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
