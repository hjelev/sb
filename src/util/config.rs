//! Centralized application configuration.
//!
//! Parses environment variables and provides a singleton configuration struct
//! used throughout the application. This replaces scattered env reads throughout
//! the codebase.
#![allow(dead_code)]

use std::env;

use crate::FilenameColorMode;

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

    /// Editor command for opening files (via EDITOR; fallback: "nano")
    pub editor: String,

    /// Maximum preview lines to render (default: 1000)
    pub preview_line_limit: usize,

    /// Maximum files to list in a directory (default: 10000)
    pub dir_list_limit: usize,

    /// File size threshold for binary detection (default: 10*1024*1024 bytes = 10 MB)
    pub binary_threshold: u64,

    /// Search candidate limit (default: 5000)
    pub search_candidate_limit: usize,

    /// Search content lines limit (default: 500)
    pub search_content_line_limit: usize,

    /// Database preview row limit (default: 1000)
    pub db_preview_row_limit: usize,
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
            editor: crate::util::command::editor_command(),
            preview_line_limit: 1000,
            dir_list_limit: 10000,
            binary_threshold: 10 * 1024 * 1024,
            search_candidate_limit: 5000,
            search_content_line_limit: 500,
            db_preview_row_limit: 1000,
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
#[derive(Debug, Clone)]
pub struct SbPersistConfig {
    /// The view mode to restore on next launch: `"Normal"`, `"Preview"`, or `"DualPanel"`.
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
    /// Key bindings for plugin commands (plugin name → combo string, stored
    /// as `plugin_key_<name> = <combo>`). Combo syntax matches shortcuts.
    pub plugin_bindings: std::collections::HashMap<String, String>,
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
        let mut sorted_bookmarks: Vec<(&u8, &String)> = self.bookmarks.iter().collect();
        sorted_bookmarks.sort_by_key(|(n, _)| *n);
        for (n, path) in sorted_bookmarks {
            lines.push(format!("bookmark_{} = {}", n, path));
        }
        for (key, val) in &self.unknown {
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
    fn test_config_from_env_defaults() {
        let config = AppConfig::from_env();
        // These values should always be present even if env vars are unset
        assert_eq!(config.preview_line_limit, 1000);
        assert_eq!(config.dir_list_limit, 10000);
        assert_eq!(config.binary_threshold, 10 * 1024 * 1024);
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

    #[test]
    fn test_bookmark_serialization_round_trip() {
        let mut cfg = SbPersistConfig::default();
        cfg.bookmarks.insert(0, "/tmp/test0".to_string());
        cfg.bookmarks.insert(3, "/home/user/projects".to_string());
        cfg.bookmarks.insert(9, "/var/log".to_string());

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();

        // Simulate what save() would write
        let mut lines = vec!["# sb config".to_string()];
        lines.push(format!("view_mode = {}", cfg.view_mode));
        lines.push(format!("current_theme = {}", cfg.current_theme));
        let mut sorted: Vec<(&u8, &String)> = cfg.bookmarks.iter().collect();
        sorted.sort_by_key(|(n, _)| *n);
        for (n, bpath) in &sorted {
            lines.push(format!("bookmark_{} = {}", n, bpath));
        }
        let content = lines.join("\n") + "\n";
        std::fs::write(&path, &content).unwrap();

        // Parse it back
        let loaded = content
            .lines()
            .fold(SbPersistConfig::default(), |mut c, line| {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    return c;
                }
                if let Some((k, v)) = line.split_once('=') {
                    let k = k.trim();
                    let v = v.trim();
                    if k.starts_with("bookmark_")
                        && let Ok(n) = k["bookmark_".len()..].parse::<u8>()
                        && n <= 9
                        && !v.is_empty()
                    {
                        c.bookmarks.insert(n, v.to_string());
                    }
                }
                c
            });

        assert_eq!(loaded.bookmarks.get(&0), Some(&"/tmp/test0".to_string()));
        assert_eq!(
            loaded.bookmarks.get(&3),
            Some(&"/home/user/projects".to_string())
        );
        assert_eq!(loaded.bookmarks.get(&9), Some(&"/var/log".to_string()));
    }

    #[test]
    fn test_shortcut_serialization_round_trip() {
        let mut cfg = SbPersistConfig::default();
        cfg.shortcuts.insert("rename".to_string(), "u".to_string());
        cfg.shortcuts
            .insert("sort_menu".to_string(), "ctrl+t".to_string());

        // Simulate what save() writes for shortcuts (sorted by id).
        let mut sorted: Vec<(&String, &String)> = cfg.shortcuts.iter().collect();
        sorted.sort_by_key(|(k, _)| *k);
        let content = sorted
            .iter()
            .map(|(id, combo)| format!("shortcut_{} = {}", id, combo))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(content, "shortcut_rename = u\nshortcut_sort_menu = ctrl+t");

        // Parse it back with load()'s prefix logic.
        let loaded = content
            .lines()
            .fold(SbPersistConfig::default(), |mut c, line| {
                if let Some((k, v)) = line.split_once('=') {
                    let (k, v) = (k.trim(), v.trim());
                    if let Some(id) = k.strip_prefix("shortcut_")
                        && !id.is_empty()
                        && !v.is_empty()
                    {
                        c.shortcuts.insert(id.to_string(), v.to_string());
                    }
                }
                c
            });
        assert_eq!(loaded.shortcuts.get("rename"), Some(&"u".to_string()));
        assert_eq!(
            loaded.shortcuts.get("sort_menu"),
            Some(&"ctrl+t".to_string())
        );
    }

    #[test]
    fn test_plugin_settings_round_trip() {
        let mut cfg = SbPersistConfig {
            disabled_plugins: vec!["cdlog".to_string(), "linecount".to_string()],
            ..Default::default()
        };
        cfg.plugin_bindings
            .insert("touch-notify".to_string(), "ctrl+t".to_string());

        // Simulate what save() writes for plugin settings.
        let mut lines = Vec::new();
        lines.push(format!(
            "disabled_plugins = {}",
            cfg.disabled_plugins.join(",")
        ));
        let mut sorted: Vec<(&String, &String)> = cfg.plugin_bindings.iter().collect();
        sorted.sort_by_key(|(k, _)| *k);
        for (name, combo) in sorted {
            lines.push(format!("plugin_key_{} = {}", name, combo));
        }
        let content = lines.join("\n");
        assert_eq!(
            content,
            "disabled_plugins = cdlog,linecount\nplugin_key_touch-notify = ctrl+t"
        );

        // Parse it back with load()'s prefix logic.
        let loaded = content
            .lines()
            .fold(SbPersistConfig::default(), |mut c, line| {
                if let Some((k, v)) = line.split_once('=') {
                    let (k, v) = (k.trim(), v.trim());
                    if k == "disabled_plugins" {
                        c.disabled_plugins = v
                            .split(',')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(String::from)
                            .collect();
                    } else if let Some(name) = k.strip_prefix("plugin_key_")
                        && !name.is_empty()
                        && !v.is_empty()
                    {
                        c.plugin_bindings.insert(name.to_string(), v.to_string());
                    }
                }
                c
            });
        assert_eq!(loaded.disabled_plugins, vec!["cdlog", "linecount"]);
        assert_eq!(
            loaded.plugin_bindings.get("touch-notify"),
            Some(&"ctrl+t".to_string())
        );
    }

    /// Reproduce `load()`'s parse of one config line into `cfg`, including the
    /// per-provider `ai_model_*`/`ai_api_key_*` and legacy `ai_model`/
    /// `ai_api_key` handling. Legacy migration is applied by the caller after
    /// all lines are folded.
    fn parse_line_into(
        mut c: SbPersistConfig,
        line: &str,
        legacy_key: &mut Option<String>,
        legacy_model: &mut Option<String>,
    ) -> SbPersistConfig {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return c;
        }
        if let Some((k, v)) = line.split_once('=') {
            let (k, v) = (k.trim(), v.trim());
            match k {
                "ai_provider" => c.ai_provider = v.to_string(),
                "ai_model" => *legacy_model = Some(v.to_string()),
                "ai_api_key" => *legacy_key = Some(v.to_string()),
                k if k.starts_with("ai_model_") => {
                    let provider = &k["ai_model_".len()..];
                    if !provider.is_empty() && !v.is_empty() {
                        c.ai_models.insert(provider.to_string(), v.to_string());
                    }
                }
                k if k.starts_with("ai_api_key_") => {
                    let provider = &k["ai_api_key_".len()..];
                    if !provider.is_empty() && !v.is_empty() {
                        c.ai_api_keys.insert(provider.to_string(), v.to_string());
                    }
                }
                "ai_auto_commit" => {
                    c.ai_auto_commit = matches!(v.to_ascii_lowercase().as_str(), "1" | "true");
                }
                _ => {}
            }
        }
        c
    }

    #[test]
    fn test_ai_settings_round_trip() {
        // Default provider is groq; models/keys empty so they fall back at runtime.
        let def = SbPersistConfig::default();
        assert_eq!(def.ai_provider, "groq");
        assert!(def.ai_models.is_empty() && def.ai_api_keys.is_empty());
        assert!(!def.ai_auto_commit);

        // Separate per-provider models/keys are written as `ai_model_<provider>`
        // / `ai_api_key_<provider>` and parsed back into their maps.
        let mut cfg = SbPersistConfig {
            ai_provider: "github".to_string(),
            ..Default::default()
        };
        cfg.ai_models
            .insert("groq".to_string(), "llama-3.3-70b-versatile".to_string());
        cfg.ai_models
            .insert("github".to_string(), "openai/gpt-4o-mini".to_string());
        cfg.ai_api_keys
            .insert("groq".to_string(), "groq-secret".to_string());
        cfg.ai_api_keys
            .insert("github".to_string(), "github-secret".to_string());
        cfg.ai_auto_commit = true;

        let content = {
            let mut lines = vec!["# sb config".to_string()];
            lines.push(format!("ai_provider = {}", cfg.ai_provider));
            lines.push(format!("ai_auto_commit = {}", cfg.ai_auto_commit));
            let mut sorted_models: Vec<(&String, &String)> = cfg.ai_models.iter().collect();
            sorted_models.sort_by_key(|(k, _)| *k);
            for (provider, model) in sorted_models {
                lines.push(format!("ai_model_{} = {}", provider, model));
            }
            let mut sorted: Vec<(&String, &String)> = cfg.ai_api_keys.iter().collect();
            sorted.sort_by_key(|(k, _)| *k);
            for (provider, key) in sorted {
                lines.push(format!("ai_api_key_{} = {}", provider, key));
            }
            lines.join("\n") + "\n"
        };

        let mut legacy_key = None;
        let mut legacy_model = None;
        let loaded = content.lines().fold(SbPersistConfig::default(), |c, line| {
            parse_line_into(c, line, &mut legacy_key, &mut legacy_model)
        });

        assert_eq!(loaded.ai_provider, "github");
        assert_eq!(
            loaded.ai_models.get("groq"),
            Some(&"llama-3.3-70b-versatile".to_string())
        );
        assert_eq!(
            loaded.ai_models.get("github"),
            Some(&"openai/gpt-4o-mini".to_string())
        );
        assert_eq!(
            loaded.ai_api_keys.get("groq"),
            Some(&"groq-secret".to_string())
        );
        assert_eq!(
            loaded.ai_api_keys.get("github"),
            Some(&"github-secret".to_string())
        );
        assert!(loaded.ai_auto_commit);
    }

    #[test]
    fn test_legacy_ai_api_key_migrates_to_active_provider() {
        // An old config with a single `ai_api_key` line should migrate that key
        // into the active provider's slot on load.
        let content = "ai_provider = github\nai_api_key = old-token\n";
        let mut legacy_key = None;
        let mut legacy_model = None;
        let mut loaded = content.lines().fold(SbPersistConfig::default(), |c, line| {
            parse_line_into(c, line, &mut legacy_key, &mut legacy_model)
        });
        // Apply the same post-loop migration as load().
        if let Some(key) = legacy_key
            && !key.is_empty()
        {
            loaded
                .ai_api_keys
                .entry(loaded.ai_provider.clone())
                .or_insert(key);
        }
        assert_eq!(
            loaded.ai_api_keys.get("github"),
            Some(&"old-token".to_string())
        );
    }

    #[test]
    fn test_legacy_ai_model_migrates_to_active_provider() {
        // An old config with a single `ai_model` line should migrate that model
        // into the active provider's slot on load.
        let content = "ai_provider = github\nai_model = openai/gpt-4o-mini\n";
        let mut legacy_key = None;
        let mut legacy_model = None;
        let mut loaded = content.lines().fold(SbPersistConfig::default(), |c, line| {
            parse_line_into(c, line, &mut legacy_key, &mut legacy_model)
        });
        // Apply the same post-loop migration as load().
        if let Some(model) = legacy_model
            && !model.is_empty()
        {
            loaded
                .ai_models
                .entry(loaded.ai_provider.clone())
                .or_insert(model);
        }
        assert_eq!(
            loaded.ai_models.get("github"),
            Some(&"openai/gpt-4o-mini".to_string())
        );
    }
}
