//! Signal handling for the TUI session.
//!
//! - `SIGINT` gets a handler that does nothing. In the TUI Ctrl+C is a plain
//!   key; while a viewer, shell or prompt runs on the suspended terminal it
//!   reaches the whole foreground group, and must stop only that child. sb
//!   dying there would skip its cleanup (mounts, decrypted `age` copies).
//!   Unlike an ignored signal, a handler is reset to the default by `exec`,
//!   so children still react to Ctrl+C.
//! - `SIGTERM` / `SIGHUP` (closed terminal) ask the event loop to quit
//!   normally, so the same cleanup runs. A second
//!   `SIGTERM` ends sb at once; `SIGHUP` often arrives twice, from the kernel
//!   and from the terminal program.
//!
//! crossterm never returns from reading a terminal that is gone (it retries
//! the failing read forever), so the event loop waits with [`poll_event`],
//! and a watchdog ends sb if some other prompt was reading at that moment.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crossterm::event;

static QUIT: AtomicBool = AtomicBool::new(false);
static SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);

/// Whether sb was asked to end by a signal.
pub fn quit_requested() -> bool {
    QUIT.load(Ordering::Relaxed)
}

/// The normal cleanup has started; the watchdog need not step in.
pub fn shutdown_started() {
    SHUTTING_DOWN.store(true, Ordering::Relaxed);
}

/// Like [`event::poll`], but a closed terminal requests a quit (and reports no
/// event) instead of hanging.
#[cfg(unix)]
pub fn poll_event(timeout: Duration) -> io::Result<bool> {
    if !STDIN_IS_TTY.load(Ordering::Relaxed) {
        // crossterm reads /dev/tty instead of stdin.
        return event::poll(timeout);
    }
    // crossterm may hold parsed events already, so ask it before waiting. A
    // resize or quit signal interrupts the wait.
    for wait in [Duration::ZERO, timeout] {
        if stdin_hung_up(wait) {
            QUIT.store(true, Ordering::Relaxed);
        }
        if quit_requested() {
            return Ok(false);
        }
        if event::poll(Duration::ZERO)? {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(not(unix))]
pub fn poll_event(timeout: Duration) -> io::Result<bool> {
    event::poll(timeout)
}

/// Wait until stdin has input, but at most `timeout`; whether its terminal
/// was found to be gone.
#[cfg(unix)]
fn stdin_hung_up(timeout: Duration) -> bool {
    let mut fd = libc::pollfd {
        fd: libc::STDIN_FILENO,
        events: libc::POLLIN,
        revents: 0,
    };
    let ms = libc::c_int::try_from(timeout.as_millis()).unwrap_or(libc::c_int::MAX);
    let ready = unsafe { libc::poll(&mut fd, 1, ms) };
    ready > 0 && fd.revents & libc::POLLHUP != 0
}

/// End sb some time after a hangup unless the event loop did so itself.
#[cfg(unix)]
fn spawn_hangup_watchdog() {
    std::thread::spawn(|| {
        while !HUNG_UP.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_secs(1));
        }
        std::thread::sleep(Duration::from_secs(2));
        if !SHUTTING_DOWN.load(Ordering::Relaxed) {
            super::cleanup::unmount_registered_on_crash();
            super::tmp::cleanup_session_cache();
            std::process::exit(128 + libc::SIGHUP);
        }
    });
}

#[cfg(unix)]
static TERMINATED: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
static HUNG_UP: AtomicBool = AtomicBool::new(false);

/// Recorded at startup: a terminal that is gone no longer counts as one.
#[cfg(unix)]
static STDIN_IS_TTY: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
pub fn install() {
    let is_tty = unsafe { libc::isatty(libc::STDIN_FILENO) } == 1;
    STDIN_IS_TTY.store(is_tty, Ordering::Relaxed);
    extern "C" fn keep_running(_: libc::c_int) {}
    // Only async-signal-safe calls: atomics, signal() and raise().
    extern "C" fn request_quit(signal: libc::c_int) {
        if signal == libc::SIGHUP {
            HUNG_UP.store(true, Ordering::Relaxed);
        }
        QUIT.store(true, Ordering::Relaxed);
        if signal == libc::SIGTERM && TERMINATED.swap(true, Ordering::Relaxed) {
            unsafe {
                libc::signal(signal, libc::SIG_DFL);
                libc::raise(signal);
            }
        }
    }
    let set = |signal: libc::c_int, handler: extern "C" fn(libc::c_int)| unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = handler as *const () as libc::sighandler_t;
        action.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(signal, &action, std::ptr::null_mut());
    };
    set(libc::SIGINT, keep_running);
    set(libc::SIGTERM, request_quit);
    set(libc::SIGHUP, request_quit);
    spawn_hangup_watchdog();
}

#[cfg(not(unix))]
pub fn install() {}
