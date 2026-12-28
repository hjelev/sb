//! `sb -l | head`: output nobody reads any more ends sb without a panic.
#![cfg(unix)]

use std::os::unix::process::ExitStatusExt;
use std::process::Command;

#[test]
fn printing_modes_end_quietly_when_the_reader_is_gone() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("f"), "").unwrap();
    for args in [
        &["-l", "."][..],
        &["-t", "."],
        &["."],
        &["--help"],
        &["--version"],
    ] {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let out = Command::new(env!("CARGO_BIN_EXE_sb"))
            .args(args)
            .current_dir(tmp.path())
            .env("XDG_CONFIG_HOME", tmp.path())
            .stdout(writer)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(stderr, "", "{args:?}");
        assert_eq!(out.status.signal(), Some(libc::SIGPIPE), "{args:?}");
    }
}
