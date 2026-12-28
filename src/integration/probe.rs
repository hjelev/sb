use std::{
    collections::HashMap,
    env,
    process::{Command, Stdio},
    sync::{Mutex, OnceLock},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalImageProtocol {
    Kitty,
    Iterm2Inline,
    Sixel,
    Unsupported,
}

impl TerminalImageProtocol {
    pub fn label(self) -> &'static str {
        match self {
            TerminalImageProtocol::Kitty => "kitty",
            TerminalImageProtocol::Iterm2Inline => "iterm2-inline",
            TerminalImageProtocol::Sixel => "sixel",
            TerminalImageProtocol::Unsupported => "unsupported",
        }
    }
}

/// Image protocol of the hosting terminal, detected from the environment.
/// Memoised: the environment doesn't change while sb runs, and this is
/// consulted on every event-loop tick.
pub fn terminal_image_protocol() -> (TerminalImageProtocol, &'static str) {
    static DETECTED: OnceLock<(TerminalImageProtocol, &'static str)> = OnceLock::new();
    *DETECTED.get_or_init(detect_terminal_image_protocol)
}

fn detect_terminal_image_protocol() -> (TerminalImageProtocol, &'static str) {
    image_protocol_from_env(|name| env::var_os(name).map(|v| v.to_string_lossy().into_owned()))
}

fn image_protocol_from_env(
    var: impl Fn(&str) -> Option<String>,
) -> (TerminalImageProtocol, &'static str) {
    let is_set = |name: &str| var(name).is_some();
    let term = var("TERM").unwrap_or_default().to_ascii_lowercase();
    let term_program = var("TERM_PROGRAM").unwrap_or_default().to_ascii_lowercase();

    // Multiplexers hand on the variables of the terminal they were started
    // from but swallow kitty graphics. A terminal opened from inside tmux
    // inherits `TMUX` in turn, but sets its own `TERM`.
    let own_term = ["kitty", "ghostty", "konsole"]
        .iter()
        .any(|name| term.contains(name));
    let in_multiplexer = term.starts_with("tmux")
        || term.starts_with("screen")
        || is_set("ZELLIJ")
        || (!own_term && (is_set("TMUX") || is_set("STY")));

    if !in_multiplexer
        && (is_set("KITTY_WINDOW_ID")
            || is_set("KONSOLE_VERSION")
            || is_set("GHOSTTY_RESOURCES_DIR")
            || term.contains("kitty")
            || term.contains("konsole")
            || term_program.contains("warp"))
    {
        return (TerminalImageProtocol::Kitty, "env-detected kitty protocol");
    }

    if term_program.contains("iterm") || term_program.contains("wezterm") {
        return (
            TerminalImageProtocol::Iterm2Inline,
            "env-detected iTerm2 inline protocol",
        );
    }

    if is_set("WT_SESSION") || term.contains("foot") {
        return (TerminalImageProtocol::Sixel, "env-detected sixel protocol");
    }

    (
        TerminalImageProtocol::Unsupported,
        "no known image protocol detected",
    )
}

/// Probe results keyed by command name. Probing spawns `which` (and, for a
/// missing tool, a `--version` attempt), and callers hit this on every
/// preview request and file open, so results are memoised until
/// [`invalidate_probe_cache`] is called (Integrations panel open / install).
fn probe_cache() -> &'static Mutex<HashMap<String, (bool, String)>> {
    static CACHE: OnceLock<Mutex<HashMap<String, (bool, String)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Forget cached probe results so tools installed (or removed) since the
/// last probe are picked up.
pub fn invalidate_probe_cache() {
    probe_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

pub fn integration_probe(cmd: &str) -> (bool, String) {
    if let Some(hit) = probe_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(cmd)
    {
        return hit.clone();
    }
    // Probe without holding the lock: spawning can take a while and other
    // threads (preview workers) may probe concurrently.
    let result = probe_uncached(cmd);
    probe_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(cmd.to_string(), result.clone());
    result
}

fn probe_uncached(cmd: &str) -> (bool, String) {
    if let Ok(out) = Command::new("which").arg(cmd).output()
        && out.status.success()
    {
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !path.is_empty() {
            return (true, path);
        }
    }

    // Fallback for environments where `which` is unavailable or shell setup differs.
    match Command::new(cmd)
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        Ok(_) => (true, cmd.to_string()),
        Err(_) => (false, String::new()),
    }
}

pub fn seven_zip_tool() -> Option<String> {
    for cmd in ["7z", "7zz", "7zr"] {
        if let (true, path) = integration_probe(cmd) {
            return Some(path);
        }
    }
    None
}

pub fn rar_tool() -> Option<String> {
    if let (true, path) = integration_probe("unrar") {
        return Some(path);
    }
    if let (true, path) = integration_probe("rar") {
        return Some(path);
    }
    None
}

pub fn bat_tool() -> Option<String> {
    if let (true, path) = integration_probe("bat") {
        return Some(path);
    }
    if let (true, path) = integration_probe("batcat") {
        return Some(path);
    }
    None
}

pub fn integration_availability_and_detail(key: &str) -> (bool, String) {
    let (available, _, detail) = integration_support_and_detail(key);
    (available, detail)
}

pub fn integration_support_and_detail(key: &str) -> (bool, bool, String) {
    match key {
        "$EDITOR" => {
            let editor_var = env::var("EDITOR").unwrap_or_else(|_| "(not set)".to_string());
            let editor_cmd = crate::util::command::editor_program();
            let (ok, path) = integration_probe(&editor_cmd);
            if ok {
                (true, false, path)
            } else {
                (false, false, format!("$EDITOR={}", editor_var))
            }
        }
        "age" => {
            let (age_ok, age_path) = integration_probe("age");
            (age_ok, false, age_path)
        }
        "zip" => {
            let (zip_ok, zip_path) = integration_probe("zip");
            let (unzip_ok, unzip_path) = integration_probe("unzip");
            let detail = if zip_ok && unzip_ok {
                format!("{} | {}", zip_path, unzip_path)
            } else if zip_ok {
                zip_path
            } else if unzip_ok {
                unzip_path
            } else {
                String::new()
            };
            (zip_ok || unzip_ok, false, detail)
        }
        "sox" => {
            let (play_ok, play_path) = integration_probe("play");
            let (sox_ok, sox_path) = integration_probe("sox");
            let detail = if play_ok {
                play_path
            } else if sox_ok {
                sox_path
            } else {
                String::new()
            };
            (play_ok || sox_ok, false, detail)
        }
        "bat" => {
            if let Some(path) = bat_tool() {
                (true, false, path)
            } else {
                (false, false, String::new())
            }
        }
        "tar" => {
            let (ok, detail) = integration_probe("tar");
            (ok, false, detail)
        }
        "7z" => {
            if let Some(path) = seven_zip_tool() {
                (true, false, path)
            } else {
                (false, false, String::new())
            }
        }
        "rar" => {
            if let Some(path) = rar_tool() {
                (true, false, path)
            } else {
                (false, false, String::new())
            }
        }
        "image-native" => {
            let (protocol, detail) = terminal_image_protocol();
            if protocol != TerminalImageProtocol::Unsupported {
                (true, false, detail.to_string())
            } else {
                (
                    false,
                    true,
                    "no native protocol detected (halfblock fallback available)".to_string(),
                )
            }
        }
        other => {
            let (ok, detail) = integration_probe(other);
            (ok, false, detail)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kitty_graphics_are_not_used_inside_a_multiplexer() {
        let detect = |vars: &[(&str, &str)]| {
            image_protocol_from_env(|name| {
                vars.iter()
                    .find(|(n, _)| *n == name)
                    .map(|(_, v)| v.to_string())
            })
            .0
        };
        use TerminalImageProtocol::{Kitty, Unsupported};
        let kitty = ("KITTY_WINDOW_ID", "1");
        let tmux = ("TMUX", "/tmp/tmux-1000/default,1,0");
        assert_eq!(detect(&[kitty, ("TERM", "xterm-kitty")]), Kitty);
        assert_eq!(
            detect(&[kitty, tmux, ("TERM", "tmux-256color")]),
            Unsupported
        );
        assert_eq!(
            detect(&[kitty, tmux, ("TERM", "xterm-256color")]),
            Unsupported
        );
        assert_eq!(
            detect(&[kitty, ("STY", "1.x"), ("TERM", "screen")]),
            Unsupported
        );
        assert_eq!(
            detect(&[kitty, ("ZELLIJ", "0"), ("TERM", "xterm-kitty")]),
            Unsupported
        );
        // A kitty window opened from a shell inside tmux is not in tmux.
        assert_eq!(detect(&[kitty, tmux, ("TERM", "xterm-kitty")]), Kitty);
    }

    #[test]
    fn probe_results_are_cached_until_invalidated() {
        let cmd = "sb-definitely-not-a-real-tool-xyz";
        assert_eq!(integration_probe(cmd), (false, String::new()));
        assert!(
            probe_cache()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains_key(cmd)
        );
        invalidate_probe_cache();
        assert!(
            !probe_cache()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains_key(cmd)
        );
    }
}
