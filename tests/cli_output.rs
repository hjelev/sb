//! What the modes that print and exit write to a pipe.
#![cfg(unix)]

use std::process::{Command, Output};

fn sb(dir: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sb"))
        .args(args)
        .current_dir(dir)
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env_remove("NO_COLOR")
        .output()
        .unwrap()
}

#[test]
fn piped_lists_have_no_escape_codes() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join("folder")).unwrap();
    std::fs::write(tmp.path().join("file.rs"), "x").unwrap();
    for args in [&["-l", "."][..], &["-t", "."], &["-l", "--total-size"]] {
        let out = sb(tmp.path(), args);
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(
            text.contains("folder") && text.contains("file.rs"),
            "{text}"
        );
        assert!(!text.contains('\x1b'), "{args:?}: {text:?}");
    }
}

#[test]
fn a_missing_path_is_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    for args in [&["missing"][..], &["-l", "missing"], &["-e", "missing"]] {
        let out = sb(tmp.path(), args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        let error = String::from_utf8_lossy(&out.stderr);
        assert_eq!(error, "Error: missing: no such file or directory\n");
    }
}
