# Configuration

[← Back to the README](https://github.com/hjelev/sb#readme)

Everything works without configuration. Most settings can be changed inside sb; the rest are environment variables.

## Environment variables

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

## Config file

`~/.config/sb/config` holds `key = value` lines. sb writes most of them itself when you change a setting. It supports, among others:

- `disable_clock = true`: replace the header clock with a disk-usage pill
- `ai_provider = groq`: AI commit message provider (`groq` or `github`; default `groq`)
- `ai_model = ...`: model for AI commit messages (leave empty to use the provider default)
- `ai_api_key = ...`: API key for AI commit messages (overrides the provider environment variable; usually set via the Settings panel)
- `view_mode = Normal|Preview|DualPanel|Places`: the view sb starts in; set to the last one on quitting
- `preview_split`, `dual_split`, `places_split`: width of the left panel in the split views, in percent (20 to 80; usually set with `<` and `>`). With places, of the room next to the sidebar
- `places_show = places,bookmarks,remotes`: what the sidebar of the places view lists, one or more of these (default `places`; usually set via the Settings panel)
- `background = light|dark`: background of the terminal, if it doesn't tell (usually set in Themes)
- `shortcut_<id> = <combo>`: custom key binding for a browsing command (e.g. `shortcut_rename = u`, `shortcut_sort_menu = ctrl+t`; usually set via the Shortcuts panel)
- Nerd Fonts and file name colors can be toggled live from the Themes menu (the choice is persisted here alongside the active theme and view mode)
- `plugin_opt_<name>/<key>`, `plugin_key_<name>`, `disabled_plugins`: see [Lua plugins](plugins.md)
