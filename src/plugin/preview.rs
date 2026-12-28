//! Plugin previewers: match a file to a registered plugin and run its
//! `peek()` on the preview worker thread.
//!
//! The main-thread Lua is `!Send`, so the worker builds a throwaway Lua per
//! call, re-evaluates the plugin script, and calls `peek(ctx)` on the module
//! table it returns. `setup()` is intentionally not run here — previewers
//! must be self-contained.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use mlua::{Lua, Table, Value};

use super::PreviewerReg;
use super::limit::{CPU_LIMIT, limited};

/// Pick the previewer for `path`: a registration of its name wins over one of
/// its (lowercased) extension, `"*"` catch-alls come last.
pub(crate) fn match_previewer<'a>(
    regs: &'a [PreviewerReg],
    path: &Path,
) -> Option<&'a PreviewerReg> {
    let lower = |s: &std::ffi::OsStr| s.to_string_lossy().to_lowercase();
    let name = lower(path.file_name()?);
    let ext = path.extension().map(lower);
    let has_ext = |r: &PreviewerReg, ext: &str| r.exts.iter().any(|e| e == ext);
    regs.iter()
        .find(|r| r.names.iter().any(|pattern| name_matches(pattern, &name)))
        .or_else(|| {
            let ext = ext?;
            regs.iter().find(|r| has_ext(r, &ext))
        })
        .or_else(|| regs.iter().find(|r| has_ext(r, "*")))
}

/// Whether `name` is `pattern`, in which `*` stands for any text.
fn name_matches(pattern: &str, name: &str) -> bool {
    let Some((start, rest)) = pattern.split_once('*') else {
        return pattern == name;
    };
    let Some(mut name) = name.strip_prefix(start) else {
        return false;
    };
    let (middle, end) = rest.rsplit_once('*').unwrap_or(("", rest));
    // The first match of each part leaves the most for the others.
    for part in middle.split('*') {
        match name.find(part) {
            Some(at) => name = &name[at + part.len()..],
            None => return false,
        }
    }
    name.ends_with(end)
}

/// Run `peek()` in a fresh Lua. Returns the preview lines and optional
/// footer. `peek` may return a `{ lines = {...}, footer = str }` table or a
/// plain string (split on newlines). Setting `cancel` stops it.
pub(crate) fn run_peek(
    reg: &PreviewerReg,
    path: &Path,
    max_lines: usize,
    cancel: &Arc<AtomicBool>,
) -> Result<(Vec<String>, Option<String>), String> {
    let lua = Lua::new();
    let run = || -> mlua::Result<(Vec<String>, Option<String>)> {
        let code = std::fs::read_to_string(&reg.script)
            .map_err(|e| mlua::Error::runtime(e.to_string()))?;
        let plugin_dir = reg
            .script
            .parent()
            .map(std::path::PathBuf::from)
            .unwrap_or_default();
        let sb = super::api::build_sb_preview_table(
            &lua,
            &reg.plugin,
            plugin_dir,
            reg.settings.clone(),
        )?;
        lua.globals().set("sb", sb)?;
        super::api::add_plugin_modules(&lua, &reg.script)?;
        let module: Table = lua
            .load(&code)
            .set_name(format!("@{}", reg.plugin))
            .eval()?;
        let peek: mlua::Function = module.get("peek")?;
        let ctx = lua.create_table()?;
        ctx.set("path", path.to_string_lossy().into_owned())?;
        ctx.set(
            "ext",
            path.extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default(),
        )?;
        ctx.set("max_lines", max_lines)?;
        let result: Value = peek.call(ctx)?;
        coerce_peek_result(result, max_lines)
    };
    limited(&lua, CPU_LIMIT, Some(Arc::clone(cancel)), run).map_err(|e| e.to_string())
}

fn coerce_peek_result(
    value: Value,
    max_lines: usize,
) -> mlua::Result<(Vec<String>, Option<String>)> {
    match value {
        Value::String(s) => {
            let text = s.to_string_lossy();
            let lines = text.lines().take(max_lines).map(str::to_string).collect();
            Ok((lines, None))
        }
        Value::Table(t) => {
            let mut lines: Vec<String> = t.get::<Option<Vec<String>>>("lines")?.unwrap_or_default();
            lines.truncate(max_lines);
            let footer: Option<String> = t.get("footer")?;
            Ok((lines, footer))
        }
        Value::Nil => Ok((Vec::new(), None)),
        other => Err(mlua::Error::runtime(format!(
            "peek() must return a string or a table, got {}",
            other.type_name()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn reg(plugin: &str, exts: &[&str], script: PathBuf) -> PreviewerReg {
        PreviewerReg {
            plugin: plugin.to_string(),
            script,
            exts: exts.iter().map(|s| s.to_string()).collect(),
            names: Vec::new(),
            settings: Default::default(),
        }
    }

    #[test]
    fn exact_extension_beats_catch_all_regardless_of_order() {
        let regs = vec![
            reg("any", &["*"], PathBuf::new()),
            reg("txt", &["txt"], PathBuf::new()),
        ];
        let hit = match_previewer(&regs, Path::new("/a/file.TXT")).unwrap();
        assert_eq!(hit.plugin, "txt");
        let hit = match_previewer(&regs, Path::new("/a/file.bin")).unwrap();
        assert_eq!(hit.plugin, "any");
        let hit = match_previewer(&regs, Path::new("/a/noext")).unwrap();
        assert_eq!(hit.plugin, "any");
        assert!(match_previewer(&regs[1..], Path::new("/a/noext")).is_none());
    }

    #[test]
    fn names_beat_extensions() {
        let mut named = reg("named", &[], PathBuf::new());
        named.names = vec!["makefile".to_string(), "*.config.js".to_string()];
        let regs = vec![reg("js", &["js"], PathBuf::new()), named];
        let hit = |path: &str| match_previewer(&regs, Path::new(path)).map(|r| r.plugin.as_str());
        assert_eq!(hit("/a/Makefile"), Some("named"));
        assert_eq!(hit("/a/vite.config.js"), Some("named"));
        assert_eq!(hit("/a/vite.js"), Some("js"));
        assert_eq!(hit("/a/Makefile.in"), None);
    }

    #[test]
    fn name_patterns() {
        for (pattern, name, expected) in [
            ("a", "a", true),
            ("a", "ab", false),
            ("*", "", true),
            ("a*", "abc", true),
            ("*c", "abc", true),
            ("a*c", "abc", true),
            ("ab*ba", "aba", false),
            ("a*b*c", "axbxbc", true),
            ("a*b*c", "axc", false),
            ("a**c", "ac", true),
        ] {
            assert_eq!(name_matches(pattern, name), expected, "{pattern} {name}");
        }
    }

    #[test]
    fn run_peek_table_and_string_results() {
        let tmp = tempfile::tempdir().unwrap();
        let script = tmp.path().join("count.lua");
        std::fs::write(
            &script,
            r#"
            local M = {}
            M.preview = { exts = { "txt" } }
            function M.peek(ctx)
                local n = 0
                for _ in io.lines(ctx.path) do n = n + 1 end
                return { lines = { "first" }, footer = n .. " lines" }
            end
            return M
            "#,
        )
        .unwrap();
        let target = tmp.path().join("data.txt");
        std::fs::write(&target, "a\nb\nc\n").unwrap();
        let r = reg("count", &["txt"], script);
        let (lines, footer) = run_peek(&r, &target, 100, &Arc::default()).unwrap();
        assert_eq!(lines, ["first"]);
        assert_eq!(footer.as_deref(), Some("3 lines"));
    }

    #[test]
    fn run_peek_error_is_contained() {
        let tmp = tempfile::tempdir().unwrap();
        let script = tmp.path().join("bad.lua");
        std::fs::write(
            &script,
            "local M = {}\nfunction M.peek() error('nope') end\nreturn M",
        )
        .unwrap();
        let r = reg("bad", &["txt"], script);
        let err = run_peek(&r, Path::new("/tmp/x.txt"), 10, &Arc::default()).unwrap_err();
        assert!(err.contains("nope"), "got: {err}");
    }

    #[test]
    fn effect_api_is_rejected_in_previewers() {
        let tmp = tempfile::tempdir().unwrap();
        let script = tmp.path().join("naughty.lua");
        std::fs::write(
            &script,
            "local M = {}\nfunction M.peek(ctx) sb.cd('/tmp') end\nreturn M",
        )
        .unwrap();
        let r = reg("naughty", &["txt"], script);
        let err = run_peek(&r, Path::new("/tmp/x.txt"), 10, &Arc::default()).unwrap_err();
        assert!(err.contains("not available in previewers"), "got: {err}");
    }
}
