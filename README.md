<p align="center">
  <img src="docs/images/logo.png" alt="shell buddy - terminal file manager" width="491">
</p>

<p align="center">
  <strong>A keyboard-driven terminal file manager with HD image previews, a built-in Git workflow and Lua plugins.</strong>
</p>

<p align="center">
  <a href="https://sb.masoko.net/">Website</a> ·
  <a href="https://sb.masoko.net/install.html">Install</a> ·
  <a href="https://sb.masoko.net/controls.html">Shortcuts</a> ·
  <a href="https://sb.masoko.net/screenshots.html">Screenshots</a> ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

<p align="center">
  <a href="https://crates.io/crates/shell-buddy"><img src="https://img.shields.io/crates/v/shell-buddy.svg?style=flat-square&color=orange" alt="Crates.io Version" /></a>
  <a href="https://github.com/hjelev/sb/actions/workflows/release.yml"><img src="https://github.com/hjelev/sb/actions/workflows/release.yml/badge.svg?branch=master&style=flat-square" alt="Build Status" /></a>
  <a href="https://github.com/hjelev/sb/blob/master/LICENSE"><img src="https://img.shields.io/github/license/hjelev/sb.svg?style=flat-square&color=purple" alt="License" /></a>
  <a href="https://cli.masoko.net/tools/sb/"><img src="https://cli.masoko.net/badge/sb.svg" alt="sb on The Terminal Index"></a>
</p>

![Shell Buddy demo: previews, search, two panels, tree view, Git and themes](docs/images/demo.gif)

## Install

```bash
# Cargo: compile it, or download the prebuilt binary
cargo install shell-buddy
cargo binstall shell-buddy

# Homebrew (macOS, Linux)
brew install hjelev/tap/sb

# Debian 12+, Ubuntu 22.04+, Raspberry Pi OS (32-bit: Debian 13+ and ARMv7)
curl -LO "https://github.com/hjelev/sb/releases/latest/download/shell-buddy-$(dpkg --print-architecture).deb"
sudo apt install ./shell-buddy-*.deb

# Nix (flake): run without installing
nix run github:hjelev/sb

# eget: prebuilt binary from GitHub Releases (on ARMv7 add --asset armv7)
eget hjelev/sb --to ~/.local/bin

# mise
mise use -g github:hjelev/sb
```

Other GitHub release installers, such as [ubi](https://github.com/houseabsolute/ubi), [dra](https://github.com/devmatteini/dra), [bin](https://github.com/marcosnils/bin) and [stew](https://github.com/marwanhawari/stew), work too.

Prebuilt binaries and an installer script are in [GitHub Releases](https://github.com/hjelev/sb/releases). To build from source, see [CONTRIBUTING.md](CONTRIBUTING.md).

Then run `sb`. Press `h` for help and `q` to quit.

## What sets sb apart

### Previews

- **HD images out of the box**: real pixels, not block art, with no extra tools. Works in Kitty, Ghostty, Konsole, Warp, iTerm2, WezTerm, Windows Terminal and foot
- **Tools you already have**: `bat`, `glow`, `delta` and others are used when installed. Press `I` to install missing ones with Homebrew, apt or Cargo

### Git and AI

- **Git workflow** (`G`): review the diff, commit, push and tag without leaving sb
- **AI commit messages** (`Ctrl+G` in the commit prompt): drafted from the diff, edited by you
- **AI folder organization** (`Ctrl+O`): proposes subfolders; nothing moves until you confirm

### Navigation and files

- **Path filters** (`Tab`): end the path with `^prefix`, `suffix$` or `~contains` to filter the folder
- **Notes** (`Ctrl+N`): attach a note to any file
- **Encryption** (`p`): protect and unlock files with `age`
- **Clipboard editing** (`Ctrl+E`): change the clipboard text in `$EDITOR`
- **Terminal splits** (`i`, `E`): a shell next to a preview or your editor, in tmux or zellij

### Make it yours

- **Lua plugins** (`P`): add commands, previews and event hooks
- **Custom shortcuts**: change the keys inside sb; help and footer follow
- **Themes** (`T`): Nord, Gruvbox, Dracula, Rosé Pine, Catppuccin and more
- **Works outside the TUI**: `sb -l` and `sb -t` print lists and trees, `sb <file>` opens a file in the best viewer

## Screenshots

<table>
  <tr>
    <td width="50%"><img src="docs/images/screenshot-2.png" alt="Dual-panel mode"></td>
    <td width="50%"><img src="docs/images/screenshot-3.png" alt="Full listing with tree view and folder sizes"></td>
  </tr>
  <tr>
    <td align="center">Dual panels</td>
    <td align="center">Tree view with folder sizes</td>
  </tr>
</table>

More screenshots and themes are [on the website](https://sb.masoko.net/screenshots.html).

## Quick start

| Key | Action |
| --- | --- |
| `↑` `↓` `←` `→` | Move, go to the parent folder, open |
| `` ` `` | Switch between list, preview, dual panels and places |
| `Space` | Mark or unmark |
| `c` / `v` / `m` | Copy / paste / move here |
| `r` / `d` | Rename / delete |
| `e` | Edit in `$EDITOR` |
| `f` / `g` | Find files by name / search inside files |
| `/` | Filter the folder |
| `G` | Git commit and push |
| `h` | Help, with every shortcut |

The mouse works too. See [all shortcuts](https://sb.masoko.net/controls.html).

## Stay in the folder you left

Add this to `~/.bashrc` or `~/.zshrc`, and your shell changes to the last folder when you quit sb:

```bash
sb() {
    command sb "$@"
    sb_last_path="${XDG_RUNTIME_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}}/sb/last_path"
    if [ -f "$sb_last_path" ]
    then
        cd "$(cat "$sb_last_path")"
        rm -f "$sb_last_path"
    fi
}
```

## Documentation

- [Usage details](docs/usage.md): search, filters, custom shortcuts, integrations
- [Git workflow and AI features](docs/git-and-ai.md): including how to get an API key
- [Lua plugins](docs/plugins.md): writing plugins and the `sb` API
- [Configuration](docs/configuration.md): environment variables and the config file
- [Command line](docs/cli.md): list and tree output, opening files directly
- [Contributing](CONTRIBUTING.md): building, checks and project structure

## License

[MIT](LICENSE)
