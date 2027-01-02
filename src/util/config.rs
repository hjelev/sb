//! Centralized application configuration.
//!
//! Parses environment variables and provides a singleton configuration struct
//! used throughout the application. This replaces scattered env reads throughout
//! the codebase.

use std::env;

use crate::FilenameColorMode;
use crate::app_model::{PlacesGroup, SplitPercent};
use crate::ui::palette::Background;

/// Application-wide configuration parsed from environment and defaults.
///
/// This struct should be created once at startup and stored in the `App` struct.
/// Access via `app.config` or pass `&config` to methods that need it.
#[derive(Debug, Clone)]
pub struct AppConfig {
    /// Enable Nerd Font icons (via NERD_FONT_ACTIVE=1 env var)
    pub nerd_font_active: bool,

    /// Disable colored output (via NO_COLOR env var)
    pub no_color: bool,

    /// Show file-type icons in list view (via TERMINAL_ICONS; defaults to true)
    pub show_icons: bool,
}

impl AppConfig {
    /// Parse configuration from environment variables.
    ///
    /// Called once during app initialization (in `app_init::init_app()`).
    /// Returns a config struct with values read from env or sensible defaults.
    pub fn from_env() -> Self {
        Self {
            nerd_font_active: env::var("NERD_FONT_ACTIVE")
                .map(|v| v == "1")
                .unwrap_or(false),
            no_color: env_flag_true(&["NO_COLOR"]),
            show_icons: env::var("TERMINAL_ICONS").map(|v| v != "0").unwrap_or(true),
        }
    }
}

/// Check if any of the given environment variable names is set to true.
///
/// Handles NO_COLOR specially: if NO_COLOR is set to a falsey value,
/// removes it from the environment to prevent downstream leakage.
fn env_flag_true(names: &[&str]) -> bool {
    for name in names {
        if let Ok(raw) = env::var(name) {
            let v = raw.trim();
            let is_true = v == "1" || v.eq_ignore_ascii_case("true");
            if !is_true && *name == "NO_COLOR" {
                // SAFETY: This runs during startup before any worker threads are spawned,
                // so mutating the process environment here avoids races while ensuring
                // falsey NO_COLOR values do not leak through.
                unsafe {
                    env::remove_var(name);
                }
            }
            return is_true;
        }
    }
    false
}

/// Returns the sb config directory: `$XDG_CONFIG_HOME/sb` or `~/.config/sb`
/// if the env var is unset.
pub fn config_dir() -> std::path::PathBuf {
    let base = env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            env::var("HOME")
                .ok()
                .map(|h| std::path::PathBuf::from(h).join(".config"))
        })
        .unwrap_or_else(|| std::path::PathBuf::from(".config"));
    base.join("sb")
}

/// Returns the sb runtime directory for transient state such as remote mount
/// points: `$XDG_RUNTIME_DIR/sb`, falling back to `$XDG_CACHE_HOME/sb` or
/// `~/.cache/sb`. Unlike a predictable `/tmp/...` path, these bases are
/// per-user and not world-writable, which avoids the symlink/TOCTOU exposure of
/// a shared, guessable mount path.
pub fn runtime_dir() -> std::path::PathBuf {
    let base = env::var("XDG_RUNTIME_DIR")
        .ok()
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            env::var("XDG_CACHE_HOME")
                .ok()
                .filter(|s| !s.is_empty())
                .map(std::path::PathBuf::from)
        })
        .or_else(|| {
            env::var("HOME")
                .ok()
                .map(|h| std::path::PathBuf::from(h).join(".cache"))
        })
        .unwrap_or_else(|| std::path::PathBuf::from(".cache"));
    base.join("sb")
}

/// Returns the path to the persistent config file: `$XDG_CONFIG_HOME/sb/config`
/// or `~/.config/sb/config` if the env var is unset.
pub fn persist_config_path() -> std::path::PathBuf {
    config_dir().join("config")
}

/// Returns the path used to hand the last-visited directory to the optional
/// shell `cd`-on-exit integration (see README). Lives under [`runtime_dir`]
/// (per-user, not world-writable) rather than a fixed `/tmp/...` name, to
/// avoid the symlink/TOCTOU and cross-user-visibility exposure of a shared,
/// guessable path.
pub fn last_path_file() -> std::path::PathBuf {
    runtime_dir().join("last_path")
}

/// Persistent (file-based) configuration stored in `~/.config/sb/config`.
///
/// This is separate from [`AppConfig`] (which is env-only / runtime flags).
/// Settings here survive across application restarts. Unknown settings are preserved
/// for forward compatibility (allowing new settings to be added without loss).
#[derive(Debug, Clone, PartialEq)]
pub struct SbPersistConfig {
    /// The view mode to restore on next launch: `"Normal"`, `"Preview"`, `"DualPanel"`
    /// or `"Places"`.
    pub view_mode: String,
    /// The active UI theme to restore on next launch.
    pub current_theme: String,
    /// Nerd Font glyph mode. `None` means unset (fall back to the
    /// `NERD_FONT_ACTIVE` env var); `Some` overrides the env var.
    pub nerd_font: Option<bool>,
    /// When `Some(true)`, the header clock is replaced by the disk-usage pill.
    /// `None` means unset (clock shown by default).
    pub disable_clock: Option<bool>,
    /// Hide per-file notes (the `.sb` notes) in the file list.
    pub hide_notes: bool,
    /// Wrap long lines in the preview pane instead of cutting them at the
    /// edge (toggled with `W`).
    pub preview_wrap: bool,
    /// Width of the left panel in the split views (`preview_split`,
    /// `dual_split` and `places_split`, in percent).
    pub(crate) split_percent: SplitPercent,
    /// What the sidebar of the places view lists (`places_show`, separated by
    /// commas).
    pub(crate) places_show: Vec<PlacesGroup>,
    /// Whether the terminal's background is light (`background`).
    pub background: Background,
    /// How file (not folder) names are colored in the list.
    pub(crate) filename_color_mode: FilenameColorMode,
    /// Whether folder size calculation (the `s` toggle) is enabled on launch.
    pub folder_size_enabled: bool,
    /// Integration keys that the user has explicitly disabled.
    pub disabled_integrations: Vec<String>,
    /// Persistent bookmarks (index 0–9 → path string). Env vars take precedence at runtime.
    pub bookmarks: std::collections::HashMap<u8, String>,
    /// AI commit-message provider key: `"groq"` or `"github"`.
    pub ai_provider: String,
    /// AI model ids, one per provider (keyed by provider key, e.g. `"groq"` /
    /// `"github"`). A missing/empty entry falls back to the provider's
    /// default model at call time.
    pub ai_models: std::collections::HashMap<String, String>,
    /// AI API keys/tokens, one per provider (keyed by provider key, e.g.
    /// `"groq"` / `"github"`). A missing/empty entry falls back to the
    /// provider's env var at call time.
    pub ai_api_keys: std::collections::HashMap<String, String>,
    /// When true, the commit prompt auto-generates an AI message on open
    /// (no Ctrl+G needed).
    pub ai_auto_commit: bool,
    /// Custom keyboard shortcuts (action id → combo string, e.g.
    /// `"rename" → "u"`). Only non-default bindings are stored; ids and
    /// combo syntax live in [`crate::util::keymap`].
    pub shortcuts: std::collections::HashMap<String, String>,
    /// Plugin names the user has explicitly disabled.
    pub disabled_plugins: Vec<String>,
    /// Bundled plugins already copied into the plugins dir once. Tracked so a
    /// plugin the user deletes is not re-seeded on the next start.
    pub seeded_plugins: Vec<String>,
    /// Key bindings for plugin commands (`<plugin>` or `<plugin>/<command>` →
    /// combo string, stored as `plugin_key_<id> = <combo>`). Combo syntax
    /// matches shortcuts.
    pub plugin_bindings: std::collections::HashMap<String, String>,
    /// Settings for plugins (`<plugin>/<setting>` → value, stored as
    /// `plugin_opt_<plugin>/<setting> = <value>`), read with `sb.setting`.
    pub plugin_settings: std::collections::HashMap<String, String>,
    /// Unknown settings (future-proofing: preserve any unrecognized key-value pairs).
    unknown: std::collections::HashMap<String, String>,
}

impl Default for SbPersistConfig {
    fn default() -> Self {
        Self {
            view_mode: "Normal".to_string(),
            current_theme: "original".to_string(),
            nerd_font: None,
            disable_clock: None,
            hide_notes: false,
            preview_wrap: false,
            split_percent: SplitPercent::default(),
            places_show: vec![PlacesGroup::Places],
            background: Background::Auto,
            filename_color_mode: FilenameColorMode::Full,
            folder_size_enabled: false,
            disabled_integrations: Vec::new(),
            bookmarks: std::collections::HashMap::new(),
            ai_provider: "groq".to_string(),
            ai_models: std::collections::HashMap::new(),
            ai_api_keys: std::collections::HashMap::new(),
            ai_auto_commit: false,
            shortcuts: std::collections::HashMap::new(),
            disabled_plugins: Vec::new(),
            seeded_plugins: Vec::new(),
            plugin_bindings: std::collections::HashMap::new(),
            plugin_settings: std::collections::HashMap::new(),
            unknown: std::collections::HashMap::new(),
        }
    }
}

/// Splits a comma-separated config value into trimmed, non-empty items.
fn split_list(val: &str) -> Vec<String> {
    val.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

impl SbPersistConfig {
    /// Load persistent config for reading only, falling back to defaults on any
    /// error. Never save the result: that would replace a config that merely
    /// couldn't be read. Use [`Self::update`] to change settings.
    pub fn load() -> Self {
        Self::try_load().unwrap_or_default()
    }

    /// Load persistent config from disk. A missing file yields the defaults;
    /// any other failure (permissions, I/O, invalid UTF-8) is an error.
    pub fn try_load() -> std::io::Result<Self> {
        Self::load_from(&persist_config_path())
    }

    fn load_from(path: &std::path::Path) -> std::io::Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(content) => Ok(Self::parse(&content)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    /// Parse the `key = value` config format. Unknown settings are preserved
    /// for forward compatibility.
    fn parse(content: &str) -> Self {
        let mut cfg = Self::default();
        // Legacy single `ai_api_key`/`ai_model` values, resolved to a provider
        // after the parse loop (so they are independent of line order
        // relative to `ai_provider`).
        let mut legacy_ai_api_key: Option<String> = None;
        let mut legacy_ai_model: Option<String> = None;
        for line in content.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((key, val)) = line.split_once('=') {
                let key = key.trim();
                let val = val.trim();
                match key {
                    "view_mode" => cfg.view_mode = val.to_string(),
                    "current_theme" => cfg.current_theme = val.to_string(),
                    "nerd_font" => {
                        cfg.nerd_font = match val.to_ascii_lowercase().as_str() {
                            "1" | "true" => Some(true),
                            "0" | "false" => Some(false),
                            _ => None,
                        };
                    }
                    "hide_notes" => {
                        cfg.hide_notes = matches!(val.to_ascii_lowercase().as_str(), "1" | "true");
                    }
                    "preview_wrap" => {
                        cfg.preview_wrap =
                            matches!(val.to_ascii_lowercase().as_str(), "1" | "true");
                    }
                    "preview_split" => {
                        if let Ok(percent) = val.parse() {
                            cfg.split_percent.preview = SplitPercent::clamp(percent);
                        }
                    }
                    "dual_split" => {
                        if let Ok(percent) = val.parse() {
                            cfg.split_percent.dual = SplitPercent::clamp(percent);
                        }
                    }
                    "places_split" => {
                        if let Ok(percent) = val.parse() {
                            cfg.split_percent.places = SplitPercent::clamp(percent);
                        }
                    }
                    "places_show" => {
                        let names = split_list(&val.to_ascii_lowercase());
                        let shown = |group: &PlacesGroup| names.iter().any(|n| n == group.key());
                        cfg.places_show = PlacesGroup::ALL.into_iter().filter(shown).collect();
                    }
                    "background" => cfg.background = Background::from_key(val),
                    "disable_clock" => {
                        cfg.disable_clock = match val.to_ascii_lowercase().as_str() {
                            "1" | "true" => Some(true),
                            "0" | "false" => Some(false),
                            _ => None,
                        };
                    }
                    "filename_colors" => {
                        cfg.filename_color_mode = FilenameColorMode::from_key(val);
                    }
                    "folder_size_enabled" => {
                        cfg.folder_size_enabled =
                            matches!(val.to_ascii_lowercase().as_str(), "1" | "true");
                    }
                    "disabled_integrations" => {
                        cfg.disabled_integrations = val
                            .split(',')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(String::from)
                            .collect();
                    }
                    "ai_provider" => cfg.ai_provider = val.to_string(),
                    "ai_model" => legacy_ai_model = Some(val.to_string()),
                    "ai_api_key" => legacy_ai_api_key = Some(val.to_string()),
                    k if k.starts_with("ai_model_") => {
                        let provider = &k["ai_model_".len()..];
                        if !provider.is_empty() && !val.is_empty() {
                            cfg.ai_models.insert(provider.to_string(), val.to_string());
                        }
                    }
                    k if k.starts_with("ai_api_key_") => {
                        let provider = &k["ai_api_key_".len()..];
                        if !provider.is_empty() && !val.is_empty() {
                            cfg.ai_api_keys
                                .insert(provider.to_string(), val.to_string());
                        }
                    }
                    "ai_auto_commit" => {
                        cfg.ai_auto_commit =
                            matches!(val.to_ascii_lowercase().as_str(), "1" | "true");
                    }
                    k if k.starts_with("shortcut_") => {
                        let id = &k["shortcut_".len()..];
                        if !id.is_empty() && !val.is_empty() {
                            cfg.shortcuts.insert(id.to_string(), val.to_string());
                        }
                    }
                    "disabled_plugins" => {
                        cfg.disabled_plugins = split_list(val);
                    }
                    "seeded_plugins" => {
                        cfg.seeded_plugins = split_list(val);
                    }
                    k if k.starts_with("plugin_key_") => {
                        let name = &k["plugin_key_".len()..];
                        if !name.is_empty() && !val.is_empty() {
                            cfg.plugin_bindings
                                .insert(name.to_string(), val.to_string());
                        }
                    }
                    k if k.starts_with("plugin_opt_") => {
                        let id = &k["plugin_opt_".len()..];
                        cfg.plugin_settings.insert(id.to_string(), val.to_string());
                    }
                    k if k.starts_with("bookmark_") => {
                        if let Ok(n) = k["bookmark_".len()..].parse::<u8>()
                            && n <= 9
                            && !val.is_empty()
                        {
                            cfg.bookmarks.insert(n, val.to_string());
                        }
                    }
                    _ => {
                        cfg.unknown.insert(key.to_string(), val.to_string());
                    }
                }
            }
        }
        // Migrate a legacy single key/model into the active provider's slot,
        // unless that provider already has a per-provider value.
        if let Some(key) = legacy_ai_api_key
            && !key.is_empty()
        {
            cfg.ai_api_keys
                .entry(cfg.ai_provider.clone())
                .or_insert(key);
        }
        if let Some(model) = legacy_ai_model
            && !model.is_empty()
        {
            cfg.ai_models
                .entry(cfg.ai_provider.clone())
                .or_insert(model);
        }
        cfg
    }

    /// Save persistent config to disk. Creates parent directories as needed.
    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(&persist_config_path())
    }

    fn save_to(&self, path: &std::path::Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut lines = vec!["# sb config".to_string()];
        lines.push(format!("view_mode = {}", self.view_mode));
        lines.push(format!("current_theme = {}", self.current_theme));
        if let Some(nf) = self.nerd_font {
            lines.push(format!("nerd_font = {}", nf));
        }
        if let Some(dc) = self.disable_clock {
            lines.push(format!("disable_clock = {}", dc));
        }
        if self.hide_notes {
            lines.push("hide_notes = true".to_string());
        }
        if self.preview_wrap {
            lines.push("preview_wrap = true".to_string());
        }
        let default_split = SplitPercent::default();
        if self.split_percent.preview != default_split.preview {
            lines.push(format!("preview_split = {}", self.split_percent.preview));
        }
        if self.split_percent.dual != default_split.dual {
            lines.push(format!("dual_split = {}", self.split_percent.dual));
        }
        if self.split_percent.places != default_split.places {
            lines.push(format!("places_split = {}", self.split_percent.places));
        }
        if self.places_show != [PlacesGroup::Places] {
            let names: Vec<&str> = self.places_show.iter().map(|group| group.key()).collect();
            lines.push(format!("places_show = {}", names.join(",")));
        }
        if self.background != Background::Auto {
            lines.push(format!("background = {}", self.background.key()));
        }
        lines.push(format!(
            "filename_colors = {}",
            self.filename_color_mode.as_key()
        ));
        lines.push(format!(
            "folder_size_enabled = {}",
            self.folder_size_enabled
        ));
        if !self.disabled_integrations.is_empty() {
            lines.push(format!(
                "disabled_integrations = {}",
                self.disabled_integrations.join(",")
            ));
        }
        lines.push(format!("ai_provider = {}", self.ai_provider));
        lines.push(format!("ai_auto_commit = {}", self.ai_auto_commit));
        let mut sorted_models: Vec<(&String, &String)> = self.ai_models.iter().collect();
        sorted_models.sort_by_key(|(k, _)| *k);
        for (provider, model) in sorted_models {
            if !model.is_empty() {
                lines.push(format!("ai_model_{} = {}", provider, model));
            }
        }
        let mut sorted_keys: Vec<(&String, &String)> = self.ai_api_keys.iter().collect();
        sorted_keys.sort_by_key(|(k, _)| *k);
        for (provider, key) in sorted_keys {
            if !key.is_empty() {
                lines.push(format!("ai_api_key_{} = {}", provider, key));
            }
        }
        let mut sorted_shortcuts: Vec<(&String, &String)> = self.shortcuts.iter().collect();
        sorted_shortcuts.sort_by_key(|(k, _)| *k);
        for (id, combo) in sorted_shortcuts {
            if !combo.is_empty() {
                lines.push(format!("shortcut_{} = {}", id, combo));
            }
        }
        if !self.disabled_plugins.is_empty() {
            lines.push(format!(
                "disabled_plugins = {}",
                self.disabled_plugins.join(",")
            ));
        }
        if !self.seeded_plugins.is_empty() {
            lines.push(format!(
                "seeded_plugins = {}",
                self.seeded_plugins.join(",")
            ));
        }
        let mut sorted_plugin_bindings: Vec<(&String, &String)> =
            self.plugin_bindings.iter().collect();
        sorted_plugin_bindings.sort_by_key(|(k, _)| *k);
        for (name, combo) in sorted_plugin_bindings {
            if !combo.is_empty() {
                lines.push(format!("plugin_key_{} = {}", name, combo));
            }
        }
        let mut sorted_settings: Vec<(&String, &String)> = self.plugin_settings.iter().collect();
        sorted_settings.sort();
        for (id, value) in sorted_settings {
            lines.push(format!("plugin_opt_{} = {}", id, value));
        }
        let mut sorted_bookmarks: Vec<(&u8, &String)> = self.bookmarks.iter().collect();
        sorted_bookmarks.sort_by_key(|(n, _)| *n);
        for (n, path) in sorted_bookmarks {
            lines.push(format!("bookmark_{} = {}", n, path));
        }
        let mut unknown: Vec<(&String, &String)> = self.unknown.iter().collect();
        unknown.sort();
        for (key, val) in unknown {
            lines.push(format!("{} = {}", key, val));
        }
        let content = lines.join("\n") + "\n";
        // Owner-only: the config may contain plaintext AI provider API keys.
        crate::util::fsops::write_private_atomic(path, content.as_bytes())
    }

    /// Load the persisted config, apply `f` to it, and save the result back to
    /// disk. Centralizes the common load → mutate → save dance so callers that
    /// only flip a single field don't have to repeat it. Returns the save
    /// result; callers persisting cosmetic state may ignore it, but anything
    /// the user typed (e.g. API keys) should surface a failure. If the existing
    /// config can't be read, nothing is written.
    pub fn update(f: impl FnOnce(&mut Self)) -> std::io::Result<()> {
        Self::update_at(&persist_config_path(), f)
    }

    fn update_at(path: &std::path::Path, f: impl FnOnce(&mut Self)) -> std::io::Result<()> {
        let mut cfg = Self::load_from(path)?;
        f(&mut cfg);
        cfg.save_to(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_update_leaves_unreadable_config_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config");
        let raw = b"ai_api_key_groq = secret\nbookmark_1 = /tmp/caf\xe9\n";
        std::fs::write(&path, raw).unwrap();

        let result = SbPersistConfig::update_at(&path, |cfg| cfg.view_mode = "Preview".to_string());
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(std::fs::read(&path).unwrap(), raw);
    }

    #[test]
    fn test_update_creates_and_preserves_config() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sb/config");
        SbPersistConfig::update_at(&path, |cfg| {
            cfg.ai_api_keys
                .insert("groq".to_string(), "secret".to_string());
        })
        .unwrap();
        SbPersistConfig::update_at(&path, |cfg| cfg.hide_notes = true).unwrap();
        let cfg = SbPersistConfig::load_from(&path).unwrap();
        assert!(cfg.hide_notes);
        assert_eq!(cfg.ai_api_keys["groq"], "secret");
    }

    #[test]
    fn test_filename_color_mode_key_round_trip() {
        for mode in [
            FilenameColorMode::Full,
            FilenameColorMode::Less,
            FilenameColorMode::White,
        ] {
            assert_eq!(FilenameColorMode::from_key(mode.as_key()), mode);
        }
        // Unknown / legacy values fall back to Full.
        assert_eq!(
            FilenameColorMode::from_key("bogus"),
            FilenameColorMode::Full
        );
        assert_eq!(FilenameColorMode::from_key(""), FilenameColorMode::Full);
        // Default config uses Full.
        assert_eq!(
            SbPersistConfig::default().filename_color_mode,
            FilenameColorMode::Full
        );
    }

    /// `cfg` after being saved and loaded again.
    fn saved_and_loaded(cfg: &SbPersistConfig) -> SbPersistConfig {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config");
        cfg.save_to(&path).unwrap();
        SbPersistConfig::load_from(&path).unwrap()
    }

    fn map(items: &[(&str, &str)]) -> std::collections::HashMap<String, String> {
        items
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn all_settings_survive_saving() {
        let cfg = SbPersistConfig {
            view_mode: "DualPanel".to_string(),
            current_theme: "nord".to_string(),
            nerd_font: Some(true),
            disable_clock: Some(false),
            hide_notes: true,
            preview_wrap: true,
            split_percent: SplitPercent {
                preview: 45,
                dual: 60,
                places: 40,
            },
            places_show: vec![PlacesGroup::Bookmarks, PlacesGroup::Remotes],
            background: Background::Light,
            filename_color_mode: FilenameColorMode::Less,
            folder_size_enabled: true,
            disabled_integrations: vec!["bat".to_string(), "timg".to_string()],
            bookmarks: [(0, "/tmp/test0"), (3, "/home/user/a = b"), (9, "/var/log")]
                .map(|(n, path)| (n, path.to_string()))
                .into(),
            ai_provider: "github".to_string(),
            ai_models: map(&[("groq", "llama-3.3"), ("github", "openai/gpt-4o-mini")]),
            ai_api_keys: map(&[("groq", "secret="), ("github", "other")]),
            ai_auto_commit: true,
            shortcuts: map(&[("rename", "u"), ("sort_menu", "ctrl+t")]),
            disabled_plugins: vec!["cdlog".to_string(), "linecount".to_string()],
            seeded_plugins: vec!["duh".to_string()],
            plugin_bindings: map(&[("touch-notify", "ctrl+t"), ("git/push", "ctrl+p")]),
            plugin_settings: map(&[("cdlog/file", "a = b"), ("x/empty", "")]),
            unknown: map(&[("from_the_future", "1")]),
        };
        // Compares all fields, also ones added later.
        assert_eq!(saved_and_loaded(&cfg), cfg);
        let defaults = SbPersistConfig::default();
        assert_eq!(saved_and_loaded(&defaults), defaults);
    }

    #[test]
    fn the_sidebar_lists_what_is_named_in_any_order_or_nothing() {
        use PlacesGroup::{Bookmarks, Places};
        for (content, shown) in [
            ("", vec![Places]),
            ("places_show = Bookmarks, places", vec![Places, Bookmarks]),
            ("places_show = bookmarks,unknown", vec![Bookmarks]),
            ("places_show =", vec![]),
        ] {
            let cfg = SbPersistConfig::parse(content);
            assert_eq!(cfg.places_show, shown, "{content}");
            assert_eq!(saved_and_loaded(&cfg), cfg);
        }
    }

    #[test]
    fn unusable_entries_are_ignored() {
        let cfg = SbPersistConfig::parse("bookmark_10 = /a\nbookmark_x = /b\nbookmark_1 =\n");
        assert_eq!(cfg, SbPersistConfig::default());
    }

    #[test]
    fn legacy_ai_settings_go_to_the_active_provider() {
        // Before the provider line, to show that the order doesn't matter.
        let legacy = "ai_api_key = old-token\nai_model = old-model\nai_provider = github\n";
        let cfg = SbPersistConfig::parse(legacy);
        assert_eq!(cfg.ai_api_keys, map(&[("github", "old-token")]));
        assert_eq!(cfg.ai_models, map(&[("github", "old-model")]));
        // A value of its own wins.
        let cfg = SbPersistConfig::parse(&format!("{legacy}ai_api_key_github = new\n"));
        assert_eq!(cfg.ai_api_keys, map(&[("github", "new")]));
    }
}
