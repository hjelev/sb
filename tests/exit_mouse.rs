//! Mouse reports still on their way when sb ends must not reach the shell.
#![cfg(unix)]

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::process::Command;
use std::time::{Duration, Instant};

const MOUSE: &[u8] = b"\x1b[<35;40;12M";

fn open_pty() -> (File, File) {
    let (mut master, mut slave) = (0, 0);
    let mut size = libc::winsize {
        ws_row: 24,
        ws_col: 80,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: valid pointers; the new descriptors are owned by the files.
    unsafe {
        let done = libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &raw mut size,
        );
        assert_eq!(done, 0);
        (File::from_raw_fd(master), File::from_raw_fd(slave))
    }
}

fn readable(file: &File, wait_ms: i32) -> bool {
    let mut poll = libc::pollfd {
        fd: file.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid pollfd.
    unsafe { libc::poll(&mut poll, 1, wait_ms) > 0 }
}

fn termios(tty: &File) -> libc::termios {
    // SAFETY: filled in by tcgetattr on an open terminal.
    unsafe {
        let mut term = std::mem::zeroed();
        assert_eq!(libc::tcgetattr(tty.as_raw_fd(), &mut term), 0);
        term
    }
}

/// Read the screen output until `text` shows up; returns all of it.
fn read_until(master: &mut File, text: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut out = Vec::new();
    while !String::from_utf8_lossy(&out).contains(text) {
        assert!(Instant::now() < deadline, "no {text:?} from sb");
        if readable(master, 100) {
            let mut chunk = [0u8; 4096];
            let n = master.read(&mut chunk).unwrap();
            out.extend_from_slice(&chunk[..n]);
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[test]
fn mouse_reports_in_flight_are_not_left_for_the_shell() {
    let home = tempfile::tempdir().unwrap();
    let (mut master, slave) = open_pty();
    let mut sb = Command::new(env!("CARGO_BIN_EXE_sb"))
        .current_dir(home.path())
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path())
        .env("XDG_CACHE_HOME", home.path())
        .env("XDG_RUNTIME_DIR", home.path())
        .env("TERM", "xterm-256color")
        .stdin(slave.try_clone().unwrap())
        .stdout(slave.try_clone().unwrap())
        .stderr(slave.try_clone().unwrap())
        .spawn()
        .unwrap();

    read_until(&mut master, "\x1b[?1003h");
    std::thread::sleep(Duration::from_millis(500));
    master.write_all(b"q").unwrap();
    master.write_all(MOUSE).unwrap();

    // sb asks for the status after turning the mouse off, still without echo.
    let out = read_until(&mut master, "\x1b[5n");
    assert!(out.contains("\x1b[?1003l"), "the mouse is off by then");
    assert_eq!(termios(&slave).c_lflag & libc::ECHO, 0);
    for _ in 0..20 {
        master.write_all(MOUSE).unwrap();
    }
    master.write_all(b"\x1b[0").unwrap();
    std::thread::sleep(Duration::from_millis(50));
    master.write_all(b"n").unwrap();

    let rest = read_until(&mut master, "\x1b[?1049l");
    assert!(!rest.contains("35;40"), "echoed: {rest:?}");
    assert!(sb.wait().unwrap().success());

    // What the shell would read, without waiting for a whole line.
    let mut term = termios(&slave);
    term.c_lflag &= !(libc::ICANON | libc::ECHO);
    // SAFETY: a termios from tcgetattr.
    unsafe { libc::tcsetattr(slave.as_raw_fd(), libc::TCSANOW, &term) };
    assert!(!readable(&slave, 100), "input is left for the shell");
}
