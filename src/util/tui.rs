use crossterm::{
    cursor::{Hide, MoveTo, Show},
    event::{DisableMouseCapture, EnableMouseCapture},
    execute,
    style::Print,
    terminal::{
        Clear as TermClear, ClearType, EnterAlternateScreen, LeaveAlternateScreen,
        disable_raw_mode, enable_raw_mode,
    },
};
use std::io;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Leave the TUI (enter normal terminal mode) before running an external process.
pub fn suspend_tui() -> io::Result<()> {
    let mouse = stop_mouse_reports();
    disable_raw_mode()?;
    mouse?;
    execute!(io::stdout(), LeaveAlternateScreen)?;
    Ok(())
}

/// Turn mouse capture on, and ask the terminal (XTSHIFTESCAPE) to report clicks
/// with Shift, too, rather than select text. Not all of them do.
fn start_mouse_reports() -> io::Result<()> {
    execute!(io::stdout(), EnableMouseCapture, Print("\x1b[>1s"))
}

/// Turn mouse capture off and discard the reports already on their way, which
/// the shell or the next program would take for typed text. Has to run while
/// raw mode is still on, or the terminal echoes them.
fn stop_mouse_reports() -> io::Result<()> {
    execute!(io::stdout(), Print("\x1b[>0s"), DisableMouseCapture)?;
    #[cfg(unix)]
    discard_input_in_flight()?;
    Ok(())
}

/// Ask the terminal for its status and discard all input up to the answer.
/// The terminal handles what it is sent in order, so nothing that was caused
/// by an earlier mode follows the answer, however slow the connection is.
#[cfg(unix)]
fn discard_input_in_flight() -> io::Result<()> {
    use std::io::IsTerminal;
    use std::os::fd::AsRawFd;

    /// Set once the terminal didn't answer, not to wait for it every time.
    static NO_ANSWER: AtomicBool = AtomicBool::new(false);

    if !io::stdout().is_terminal() {
        return Ok(());
    }
    // Where crossterm reads from, too.
    let tty;
    let fd = if io::stdin().is_terminal() {
        libc::STDIN_FILENO
    } else {
        tty = std::fs::File::open("/dev/tty")?;
        tty.as_raw_fd()
    };
    if !NO_ANSWER.load(Ordering::Relaxed) {
        execute!(io::stdout(), Print("\x1b[5n"))?;
        if discard_until(fd, b"\x1b[0n", Duration::from_millis(500)) {
            return Ok(());
        }
        NO_ANSWER.store(true, Ordering::Relaxed);
    }
    // SAFETY: plain call on an open descriptor.
    unsafe { libc::tcflush(fd, libc::TCIFLUSH) };
    Ok(())
}

/// Read from `fd` until `answer` came; false if it didn't within `timeout` or
/// the terminal is gone.
#[cfg(unix)]
fn discard_until(fd: std::os::fd::RawFd, answer: &[u8], timeout: Duration) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    let mut seen: Vec<u8> = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return false;
        }
        let mut poll = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd.
        let ready = unsafe { libc::poll(&mut poll, 1, left.as_millis() as libc::c_int + 1) };
        if ready < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        }
        // Without POLLIN (hung up, or a device that can't be polled) the read
        // could block.
        if ready <= 0 || poll.revents & libc::POLLIN == 0 {
            return false;
        }
        let mut chunk = [0u8; 1024];
        // SAFETY: reads at most the size of the buffer.
        let n = unsafe { libc::read(fd, chunk.as_mut_ptr().cast(), chunk.len()) };
        if n <= 0 {
            return false;
        }
        seen.extend_from_slice(&chunk[..n as usize]);
        if seen.windows(answer.len()).any(|w| w == answer) {
            return true;
        }
        // The answer may be split between two reads.
        seen.drain(..seen.len().saturating_sub(answer.len()));
    }
}

/// Re-enter the TUI after an external process has finished.
pub fn resume_tui() -> io::Result<()> {
    super::title::invalidate();
    execute!(io::stdout(), EnterAlternateScreen)?;
    start_mouse_reports()?;
    enable_raw_mode()?;
    Ok(())
}

/// Re-enter the alternate screen and clear it, e.g. after a full-screen external
/// program (pager, editor) has scribbled over the terminal.
///
/// Centralizes the repeated pair:
/// `execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;`
/// `execute!(stdout, TermClear(ClearType::All), MoveTo(0, 0))?;`
///
/// Note: this does not toggle raw mode; callers that need it continue to call
/// `enable_raw_mode()` themselves (the surrounding sites vary in ordering).
pub fn resume_tui_cleared() -> io::Result<()> {
    super::title::invalidate();
    execute!(io::stdout(), EnterAlternateScreen)?;
    start_mouse_reports()?;
    execute!(io::stdout(), TermClear(ClearType::All), MoveTo(0, 0))?;
    Ok(())
}

/// Which resume routine a [`TuiGuard`] runs when it is dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResumeMode {
    /// [`resume_tui`] — re-enter the alt screen + mouse capture + raw mode.
    Plain,
    /// [`resume_tui_cleared`] followed by `enable_raw_mode()` — additionally
    /// clears the screen, for use after a full-screen external program.
    Cleared,
}

/// RAII guard returned by [`suspend`] / [`suspend_showing_cursor`].
///
/// Suspends the TUI when created and runs the matching resume **exactly once**
/// when dropped — on normal fall-through, on an early `?`/`return`, and during
/// panic unwinding. This centralizes the `suspend_tui()? … resume_tui()?` pairs
/// that were duplicated across ~20 call sites and closes the bug where an error
/// between the two left the terminal stuck in raw mode / the alternate screen.
///
/// Scope the guard to exactly the region that must run outside the TUI; anything
/// that must happen *after* the terminal is restored (e.g. `terminal.clear()`)
/// belongs after the guard's scope:
/// ```ignore
/// {
///     let _tui = tui::suspend(ResumeMode::Plain)?;
///     let _ = Command::new("less").arg(path).status();
/// } // <- resume happens here
/// terminal.clear()?;
/// ```
#[must_use = "bind the guard to a named variable; `let _ = suspend(..)` drops it immediately and resumes right away"]
pub struct TuiGuard {
    mode: ResumeMode,
    cursor: bool,
}

impl Drop for TuiGuard {
    fn drop(&mut self) {
        let _ = match self.mode {
            ResumeMode::Plain => resume_tui(),
            ResumeMode::Cleared => resume_tui_cleared().and_then(|()| enable_raw_mode()),
        };
        if self.cursor {
            let _ = execute!(io::stdout(), Hide);
        }
    }
}

/// Suspend the TUI, returning a [`TuiGuard`] that resumes with `mode` on drop.
pub fn suspend(mode: ResumeMode) -> io::Result<TuiGuard> {
    suspend_tui()?;
    Ok(TuiGuard {
        mode,
        cursor: false,
    })
}

/// Like [`suspend`], but shows the cursor while the TUI is suspended (for
/// interactive editors/shells) and hides it again when the guard resumes.
pub fn suspend_showing_cursor(mode: ResumeMode) -> io::Result<TuiGuard> {
    suspend_tui()?;
    execute!(io::stdout(), Show)?;
    Ok(TuiGuard { mode, cursor: true })
}

/// RAII guard for the whole TUI session, returned by [`enter_session`].
///
/// Restores the terminal (raw mode off, mouse capture off, main screen,
/// cursor shown, title restored) when dropped, so an early `?` anywhere
/// between setup and shutdown can't leave the user's shell unusable.
/// Call [`SessionGuard::leave`] on the normal exit path to see restore errors.
#[must_use = "dropping the guard immediately restores the terminal"]
pub struct SessionGuard(());

impl SessionGuard {
    /// Restore the terminal now, reporting any error.
    pub fn leave(self) -> io::Result<()> {
        // Drop then runs leave_session() again, which is a no-op.
        leave_session()
    }
}

impl Drop for SessionGuard {
    fn drop(&mut self) {
        let _ = leave_session();
    }
}

/// Whether the TUI session is currently entered. Makes [`leave_session`]
/// idempotent: the panic hook and the unwinding [`SessionGuard`] may both
/// call it, and restoring twice would pop the xterm title stack twice.
static SESSION_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Enter raw mode + the alternate screen with mouse capture, and save the
/// terminal title. The returned guard undoes all of it.
pub fn enter_session() -> io::Result<SessionGuard> {
    enable_raw_mode()?;
    // Construct the guard before the remaining steps so a failure below still
    // turns raw mode back off.
    SESSION_ACTIVE.store(true, Ordering::SeqCst);
    let guard = SessionGuard(());
    execute!(io::stdout(), EnterAlternateScreen)?;
    start_mouse_reports()?;
    super::title::save();
    Ok(guard)
}

/// Best-effort full terminal restore; every step runs even if one fails.
/// Does nothing if the session isn't active (already left, or never entered).
fn leave_session() -> io::Result<()> {
    if !SESSION_ACTIVE.swap(false, Ordering::SeqCst) {
        return Ok(());
    }
    let mouse = stop_mouse_reports();
    let raw = disable_raw_mode();
    let screen = execute!(io::stdout(), LeaveAlternateScreen, Show);
    super::title::restore();
    raw.and(mouse).and(screen)
}

/// Install a panic hook that restores the terminal before the panic message is
/// printed, then unmounts any FUSE mounts we own.
///
/// The release profile uses `panic = "abort"`, so no destructors (including
/// [`SessionGuard`]) run on panic — in any thread. Without this hook a panic
/// leaves the shell in raw mode on the alternate screen, with the message
/// printed where nobody can see it, and archive/remote mounts left behind.
///
/// The teardown only runs when the panic actually ends the session: always
/// under `panic = "abort"`, but with unwinding (dev builds) only for the
/// main thread. A panicking background worker there just drops its channel
/// sender — the app reports "worker stopped unexpectedly" and keeps running,
/// so tearing down the terminal and its mounts would break a live session.
pub fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    let main_thread = std::thread::current().id();
    std::panic::set_hook(Box::new(move |info| {
        let fatal = cfg!(panic = "abort") || std::thread::current().id() == main_thread;
        if fatal {
            let _ = leave_session();
        }
        default_hook(info);
        if fatal {
            super::cleanup::unmount_registered_on_crash();
        }
    }));
}

/// Enables raw mode for its lifetime; turns it off again when dropped, even
/// on an early `?` return.
#[must_use = "dropping the guard immediately disables raw mode"]
pub struct RawModeGuard(());

impl RawModeGuard {
    pub fn enable() -> io::Result<Self> {
        enable_raw_mode()?;
        Ok(Self(()))
    }
}

impl Drop for RawModeGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
    }
}

/// Wait for `child` (e.g. an audio player) to exit, stopping it early on
/// q / Esc / Left. Raw mode is on only while waiting. If polling fails the
/// child is killed rather than left playing in the background.
pub fn wait_child_or_stop_key(child: &mut Child) -> io::Result<()> {
    use crossterm::event::{self, Event, KeyCode};

    let _raw = RawModeGuard::enable()?;
    let result = (|| -> io::Result<()> {
        loop {
            if child.try_wait()?.is_some() {
                return Ok(());
            }
            if event::poll(Duration::from_millis(120))?
                && let Event::Key(k) = event::read()?
                && matches!(k.code, KeyCode::Char('q') | KeyCode::Esc | KeyCode::Left)
            {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(());
            }
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}
