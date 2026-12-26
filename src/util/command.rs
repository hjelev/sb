//! Command execution builder pattern.
//!
//! Replaces scattered `Command::new()` patterns with a builder that:
//! - Captures stderr for better error messages
//! - Returns consistent Result types (no silent failures)
//! - Provides high-level methods for common commands (git, archive, preview)

use std::io::{self, Read, Seek};
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Spawn `cmd` with its stdout piped into `less -R`, returning whether the pager
/// exited successfully. The spawned child is reaped after the pager closes.
///
/// Centralizes the repeated "spawn preview tool → pipe into `less -R`" blocks
/// (mermaid/`mmdflux`, `pdftotext`, `hexyl`, …). Callers that don't care about
/// success use `let _ = pipe_to_pager(cmd);`.
///
/// The producer runs detached from the tty ([`detach_from_tty`]): tools like
/// `mmdflux` otherwise open `/dev/tty`, flip it into raw mode for a terminal
/// query, and later restore the termios *they* saw at startup — clobbering the
/// pager's cbreak state so its keys (`q`) sit unread in a canonical buffer.
///
/// The pager runs via [`status_ignoring_sigint`]: raw mode is suspended here,
/// so a Ctrl+C must kill only the children, not sb. A producer still alive
/// after the pager closes is killed rather than waited on — nothing will read
/// its output anymore, and a tool blocked on e.g. a terminal query it will
/// never get an answer to (the pager consumed it) would wedge sb forever.
pub fn pipe_to_pager(mut cmd: Command) -> bool {
    detach_from_tty(&mut cmd);
    let Ok(mut child) = cmd.stdout(Stdio::piped()).spawn() else {
        return false;
    };
    let mut shown = false;
    if let Some(out) = child.stdout.take() {
        let mut pager = Command::new("less");
        pager.args(["-R"]).stdin(out);
        shown = status_ignoring_sigint(&mut pager)
            .map(|s| s.success())
            .unwrap_or(false);
    }
    let _ = child.kill();
    let _ = child.wait();
    shown
}

/// Spawn `git <args>` in `cwd` with its stdout piped into `tool`'s stdin,
/// leaving the terminal otherwise inherited so stdin-fed diff pagers like
/// `diffnav` can take over the screen. Returns whether the pager ran and
/// exited successfully, so callers can fall back to another diff viewer.
pub fn pipe_git_to_tool<P: AsRef<Path>>(
    cwd: P,
    git_args: &[&str],
    tool: &str,
    tool_args: &[&str],
) -> bool {
    let Ok(mut git) = Command::new("git")
        .args(git_args)
        .current_dir(cwd.as_ref())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
    else {
        return false;
    };
    let mut shown = false;
    if let Some(out) = git.stdout.take() {
        shown = Command::new(tool)
            .args(tool_args)
            .stdin(out)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
    }
    let _ = git.wait();
    shown
}

/// Page `cmd`'s output through `less -R`, falling back to paging `path` directly
/// when the tool can't be spawned.
///
/// Centralizes the "run viewer → pipe into less → otherwise just `less` the
/// file" idiom repeated by the hexyl / pdftotext viewers.
pub fn pipe_to_pager_or_less(cmd: Command, path: &Path) {
    if !pipe_to_pager(cmd) {
        let _ = Command::new("less").arg("-R").arg(path).status();
    }
}

/// Make `cmd` run in its own session with no controlling terminal (`setsid`
/// in the child), so tools that open `/dev/tty` for terminal-appearance
/// queries or termios tweaks fail fast (`ENXIO`) instead of blocking on a
/// reply another tty reader will consume, or corrupting that reader's
/// terminal state. Use for non-interactive producers whose output is
/// captured or piped; never for tools that must own the terminal.
pub fn detach_from_tty(cmd: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
}

/// Signal dispositions are process-wide, so overlapping callers (e.g. from
/// different threads) must not each save/restore independently: a caller
/// restoring `SIG_DFL` while another child is still running would leave sb
/// killable by that child's Ctrl+C. The first acquirer saves the previous
/// handler and installs `SIG_IGN`; the last one to drop restores it.
#[cfg(unix)]
struct SigintIgnoreGuard;

#[cfg(unix)]
static SIGINT_IGNORE: std::sync::Mutex<(usize, libc::sighandler_t)> =
    std::sync::Mutex::new((0, libc::SIG_DFL));

#[cfg(unix)]
impl SigintIgnoreGuard {
    fn acquire() -> Self {
        let mut state = SIGINT_IGNORE.lock().unwrap_or_else(|e| e.into_inner());
        if state.0 == 0 {
            state.1 = unsafe { libc::signal(libc::SIGINT, libc::SIG_IGN) };
        }
        state.0 += 1;
        SigintIgnoreGuard
    }
}

#[cfg(unix)]
impl Drop for SigintIgnoreGuard {
    fn drop(&mut self) {
        let mut state = SIGINT_IGNORE.lock().unwrap_or_else(|e| e.into_inner());
        state.0 -= 1;
        if state.0 == 0 {
            unsafe {
                libc::signal(libc::SIGINT, state.1);
            }
        }
    }
}

/// Run `cmd` to completion while this process ignores SIGINT, so a Ctrl+C
/// aimed at a full-screen child (image slideshow, video playback) kills only
/// the child and not sb, whose raw mode is suspended while the child runs.
/// The child is reset to the default SIGINT disposition via `pre_exec` — an
/// ignored disposition is inherited across exec and would otherwise make the
/// child itself immune to Ctrl+C.
pub fn status_ignoring_sigint(cmd: &mut Command) -> io::Result<std::process::ExitStatus> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                libc::signal(libc::SIGINT, libc::SIG_DFL);
                Ok(())
            });
        }
        let _guard = SigintIgnoreGuard::acquire();
        cmd.status()
    }
    #[cfg(not(unix))]
    {
        cmd.status()
    }
}

/// Give `cmd` the contents of `path` on stdin and pass `-` in place of the
/// path. For tools that may be sandboxed and unable to open the path sb sees:
/// a snap-installed `glow` gets a private /tmp and no access to dot-dirs in
/// $HOME, so `glow /tmp/x.md` fails with "no such file or directory".
pub fn stdin_from_file<'c>(cmd: &'c mut Command, path: &Path) -> io::Result<&'c mut Command> {
    let file = std::fs::File::open(path)?;
    Ok(cmd.arg("-").stdin(file))
}

/// Run `cmd` detached from the tty with stdout/stderr captured, killing it
/// (and everything it spawned) if it hasn't exited within `timeout`.
///
/// The child leads its own session ([`detach_from_tty`]), so on timeout the
/// whole process group is killed — otherwise a `sh -c` grandchild would keep
/// the pipes open and the reader threads would never finish.
pub fn output_with_timeout(cmd: Command, timeout: Duration) -> io::Result<Output> {
    output_with_limits(
        cmd,
        CaptureLimits {
            timeout,
            ..CaptureLimits::default()
        },
    )
}

/// Bounds for [`output_with_limits`].
#[derive(Clone, Copy)]
pub struct CaptureLimits<'a> {
    /// Kill the process group and fail with `TimedOut` after this long.
    pub timeout: Duration,
    /// Stop once stdout holds this many newlines (`None` = unbounded).
    pub max_lines: Option<usize>,
    /// Stop once stdout holds this many bytes (`None` = unbounded).
    pub max_bytes: Option<usize>,
    /// Kill the process group and fail with `Interrupted` once this is set.
    pub cancel: Option<&'a AtomicBool>,
    /// Feed this file on stdin instead of null (see [`stdin_from_file`]).
    pub stdin_path: Option<&'a Path>,
}

impl Default for CaptureLimits<'_> {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(600),
            max_lines: None,
            max_bytes: None,
            cancel: None,
            stdin_path: None,
        }
    }
}

/// Read `pipe` to the end, or until `max_lines` newlines / `max_bytes` bytes
/// have arrived, setting `full` when a limit cut the read short. Once `ended`
/// is set, only what is still arriving is read: a process the tool left in the
/// background may hold the pipe open for good.
fn read_capped<P: Read + std::os::fd::AsRawFd>(
    pipe: Option<P>,
    max_lines: Option<usize>,
    max_bytes: Option<usize>,
    full: &AtomicBool,
    ended: &AtomicBool,
) -> Vec<u8> {
    /// Without output for this long after the end, nothing more is expected.
    const QUIET: Duration = Duration::from_millis(50);
    /// Reading stops this long after the end, even from a busy pipe.
    const MAX_LINGER: Duration = Duration::from_secs(1);
    let mut buf = Vec::new();
    let Some(mut p) = pipe else {
        return buf;
    };
    let mut ended_at: Option<Instant> = None;
    let mut chunk = [0u8; 8192];
    let mut lines = 0usize;
    loop {
        if ended.load(Ordering::Acquire)
            && ended_at.get_or_insert_with(Instant::now).elapsed() > MAX_LINGER
        {
            return buf;
        }
        if !wait_readable(&p, QUIET) {
            if ended_at.is_some() {
                return buf;
            }
            continue;
        }
        let n = match p.read(&mut chunk) {
            Ok(0) | Err(_) => return buf,
            Ok(n) => n,
        };
        let mut take = n;
        if let Some(max) = max_lines {
            for (i, b) in chunk[..n].iter().enumerate() {
                if *b == b'\n' {
                    lines += 1;
                    if lines >= max {
                        take = i + 1;
                        break;
                    }
                }
            }
        }
        if let Some(max) = max_bytes {
            take = take.min(max.saturating_sub(buf.len()));
        }
        buf.extend_from_slice(&chunk[..take]);
        let hit_lines = max_lines.is_some_and(|m| lines >= m);
        let hit_bytes = max_bytes.is_some_and(|m| buf.len() >= m);
        if hit_lines || hit_bytes {
            // Dropping the pipe here makes further writes fail with EPIPE;
            // the poll loop also kills the group so a blocked tool can't linger.
            full.store(true, Ordering::Release);
            return buf;
        }
    }
}

/// Run `cmd` detached from the tty with stdout/stderr captured, bounded by
/// `limits`: a timeout, optional caps on captured stdout, and an optional
/// cancel flag. When a stdout cap is reached the process group is killed and
/// the truncated output is returned as a *successful* run, so callers that
/// only want the first N lines of e.g. `tar -tvf` don't wait for (or buffer)
/// the whole listing.
///
/// The child leads its own session ([`detach_from_tty`]), so on kill the
/// whole process group goes — otherwise a `sh -c` grandchild would keep the
/// pipes open and the reader threads would never finish.
pub fn output_with_limits(mut cmd: Command, limits: CaptureLimits<'_>) -> io::Result<Output> {
    detach_from_tty(&mut cmd);
    let stdin = match limits.stdin_path {
        Some(path) => Stdio::from(std::fs::File::open(path)?),
        None => Stdio::null(),
    };
    let mut child = cmd
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout_full = Arc::new(AtomicBool::new(false));
    let ended = Arc::new(AtomicBool::new(false));
    let stdout_pipe = child.stdout.take();
    let stdout = {
        let full = Arc::clone(&stdout_full);
        let ended = Arc::clone(&ended);
        let (max_lines, max_bytes) = (limits.max_lines, limits.max_bytes);
        std::thread::spawn(move || read_capped(stdout_pipe, max_lines, max_bytes, &full, &ended))
    };
    let stderr_pipe = child.stderr.take();
    let stderr_ended = Arc::clone(&ended);
    // stderr is diagnostics only: cap it so a chatty tool can't grow memory.
    let stderr = std::thread::spawn(move || {
        read_capped(
            stderr_pipe,
            None,
            Some(64 * 1024),
            &AtomicBool::new(false),
            &stderr_ended,
        )
    });

    let kill_group = |child: &mut Child| {
        #[cfg(unix)]
        unsafe {
            libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
        }
        let _ = child.kill();
        let _ = child.wait();
    };

    enum End {
        Exited(std::process::ExitStatus),
        Truncated,
        TimedOut,
        Cancelled,
    }
    let deadline = Instant::now() + limits.timeout;
    let end = loop {
        if let Some(status) = child.try_wait()? {
            break End::Exited(status);
        }
        if stdout_full.load(Ordering::Acquire) {
            kill_group(&mut child);
            break End::Truncated;
        }
        if limits.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            kill_group(&mut child);
            break End::Cancelled;
        }
        if Instant::now() >= deadline {
            kill_group(&mut child);
            break End::TimedOut;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    ended.store(true, Ordering::Release);
    let stdout = stdout.join().unwrap_or_default();
    let stderr = stderr.join().unwrap_or_default();
    let ok = |status| {
        Ok(Output {
            status,
            stdout,
            stderr,
        })
    };
    match end {
        // A tool that exited on its own after we stopped reading (EPIPE) still
        // produced everything we wanted.
        End::Exited(status) if !stdout_full.load(Ordering::Acquire) => ok(status),
        End::Exited(_) | End::Truncated => ok(success_status()),
        End::TimedOut => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!("timed out after {}s", limits.timeout.as_secs()),
        )),
        End::Cancelled => Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled")),
    }
}

#[cfg(unix)]
fn success_status() -> std::process::ExitStatus {
    use std::os::unix::process::ExitStatusExt;
    std::process::ExitStatus::from_raw(0)
}

#[cfg(not(unix))]
fn success_status() -> std::process::ExitStatus {
    use std::os::windows::process::ExitStatusExt;
    std::process::ExitStatus::from_raw(0)
}

/// Spawn `program path [args…]` fully detached (all stdio set to null) and
/// return the [`Child`] so the caller can wait on or kill it.
///
/// Centralizes the duplicated null-stdio spawn used by the audio players
/// (`play` / `sox`).
pub fn spawn_detached(program: &str, path: &Path, args: &[&str]) -> io::Result<Child> {
    Command::new(program)
        .arg(path)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}

/// The user's preferred terminal editor program.
///
/// Reads `$EDITOR`, falling back to `nano`. Centralizes the
/// `env::var("EDITOR").unwrap_or_else(|_| "nano".to_string())` pattern that was
/// duplicated across the editor/notes/transfer launch sites.
pub fn editor_command() -> String {
    std::env::var("EDITOR").unwrap_or_else(|_| "nano".to_string())
}

/// A `Command` that launches `$EDITOR`. Like git, the variable may carry
/// arguments (`EDITOR="code -w"`, `EDITOR="nvim -u NONE"`); a bare
/// `Command::new("code -w")` would look for a binary literally named that.
pub fn editor() -> Command {
    let mut words = editor_argv().into_iter();
    let mut cmd = Command::new(words.next().unwrap_or_else(|| "nano".to_string()));
    cmd.args(words);
    cmd
}

/// Program name of `$EDITOR` (its first word), for PATH probing.
pub fn editor_program() -> String {
    editor_argv()
        .into_iter()
        .next()
        .unwrap_or_else(|| "nano".to_string())
}

fn editor_argv() -> Vec<String> {
    let raw = editor_command();
    split_shell_words(&raw).unwrap_or_else(|| vec![raw])
}

/// Minimal POSIX-ish word splitting: whitespace separates words, single
/// quotes are literal, double quotes allow `\"`/`\\` escapes, and a bare
/// backslash escapes the next char. Returns `None` on an unterminated quote.
fn split_shell_words(s: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            '\'' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '\'' => break,
                        c => cur.push(c),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => match chars.next()? {
                            c @ ('"' | '\\' | '$' | '`') => cur.push(c),
                            c => {
                                cur.push('\\');
                                cur.push(c);
                            }
                        },
                        c => cur.push(c),
                    }
                }
            }
            '\\' => {
                in_word = true;
                cur.push(chars.next()?);
            }
            c => {
                in_word = true;
                cur.push(c);
            }
        }
    }
    if in_word {
        words.push(cur);
    }
    Some(words)
}

/// Run an interactive program (viewer, pager, editor) to completion on the
/// inherited terminal.
///
/// The program's own stderr is wiped when the TUI resumes, so failures are
/// returned as a short message for the status line instead: missing binary,
/// spawn error, or non-zero exit.
///
/// Runs via [`status_ignoring_sigint`]: raw mode is off while the program
/// owns the terminal, so a Ctrl+C (e.g. in `less` or `glow -p`) would
/// otherwise also reach sb and kill it without unmounting or restoring state.
pub fn run_interactive(cmd: &mut Command) -> Result<(), String> {
    let tool = program_name(cmd);
    let via_path = searched_in_path(cmd);
    describe_exit(&tool, via_path, status_ignoring_sigint(cmd))
}

/// Run `cmd` on the inherited terminal for the non-TUI CLI modes (`sb FILE`,
/// `sb -l FILE`, `sb -e FILE`) and return a shell-style exit code for sb to
/// exit with.
/// Launch failures are reported on stderr the way shells do: 127 when the
/// program isn't found, 126 for other spawn errors.
pub fn run_cli(cmd: &mut Command) -> i32 {
    let tool = program_name(cmd);
    let via_path = searched_in_path(cmd);
    cli_exit_code(&tool, via_path, cmd.status())
}

fn cli_exit_code(tool: &str, via_path: bool, status: io::Result<std::process::ExitStatus>) -> i32 {
    match status {
        Ok(s) => exit_status_code(s),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if via_path {
                eprintln!("sb: {tool}: command not found");
            } else {
                eprintln!("sb: {tool}: No such file or directory");
            }
            127
        }
        Err(e) => {
            eprintln!("sb: {tool}: {e}");
            126
        }
    }
}

/// The exit code a shell would report: the code itself, or 128+signal.
fn exit_status_code(status: std::process::ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() {
            return 128 + sig;
        }
    }
    status.code().unwrap_or(1)
}

fn program_name(cmd: &Command) -> String {
    Path::new(cmd.get_program())
        .file_name()
        .unwrap_or(cmd.get_program())
        .to_string_lossy()
        .into_owned()
}

/// Whether the OS will look the program up in `PATH` (no `/` in its name),
/// so "not found" can say where it looked.
fn searched_in_path(cmd: &Command) -> bool {
    !cmd.get_program().to_string_lossy().contains('/')
}

/// Run a non-interactive `cmd` with its output captured, returning on failure
/// the reason the tool itself gave rather than just its exit status.
///
/// Detached from the tty, so a tool that wants to ask something (e.g. `unzip`
/// for a password) fails instead of prompting over the TUI.
pub fn run_captured(cmd: &mut Command) -> Result<(), String> {
    detach_from_tty(cmd);
    let tool = program_name(cmd);
    let via_path = searched_in_path(cmd);
    match cmd.stdin(Stdio::null()).stdout(Stdio::null()).output() {
        Ok(out) => describe_exit(&tool, via_path, Ok(out.status))
            .map_err(|exit| first_message_line(&out.stderr).unwrap_or(exit)),
        Err(e) => describe_exit(&tool, via_path, Err(e)),
    }
}

/// How [`run_job`] judges and reports a tool's result.
#[derive(Clone, Copy, Default)]
pub struct JobOptions {
    /// Exit code that counts as success besides 0.
    pub ok_code: Option<i32>,
    /// The tool may print its errors on stdout too.
    pub errors_on_stdout: bool,
}

/// [`run_captured`] for long jobs on a worker thread: calls `on_tick` while
/// the tool runs, and stops it once `cancel` is set.
pub fn run_job(
    cmd: &mut Command,
    options: JobOptions,
    cancel: &AtomicBool,
    on_tick: &mut dyn FnMut(),
) -> Result<(), String> {
    detach_from_tty(cmd);
    let tool = program_name(cmd);
    let via_path = searched_in_path(cmd);
    // A file, as a pipe nobody reads could fill and hang the tool.
    let mut log = tempfile::tempfile().map_err(|e| e.to_string())?;
    let log_handle = || log.try_clone().map_err(|e| e.to_string());
    cmd.stdin(Stdio::null()).stderr(log_handle()?);
    if options.errors_on_stdout {
        cmd.stdout(log_handle()?);
    } else {
        cmd.stdout(Stdio::null());
    }
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => return describe_exit(&tool, via_path, Err(e)),
    };
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if cancel.load(Ordering::Relaxed) {
            terminate_group(&mut child);
            return Err("cancelled".to_string());
        }
        on_tick();
        std::thread::sleep(Duration::from_millis(50));
    };
    if options.ok_code.is_some() && status.code() == options.ok_code {
        return Ok(());
    }
    describe_exit(&tool, via_path, Ok(status)).map_err(|exit| {
        let mut output = Vec::new();
        let _ = log.rewind();
        let _ = log.read_to_end(&mut output);
        first_message_line(&output).unwrap_or(exit)
    })
}

/// End a child started with [`detach_from_tty`] and what it spawned. It is
/// asked first: `zip`, for one, then removes its temporary file.
fn terminate_group(child: &mut Child) {
    let group = -(child.id() as libc::pid_t);
    unsafe { libc::kill(group, libc::SIGTERM) };
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    unsafe { libc::kill(group, libc::SIGKILL) };
    let _ = child.wait();
}

/// Wait up to `timeout` for `pipe` to have data or be closed.
fn wait_readable(pipe: &impl std::os::fd::AsRawFd, timeout: Duration) -> bool {
    let mut fd = libc::pollfd {
        fd: pipe.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    unsafe { libc::poll(&mut fd, 1, timeout.as_millis() as libc::c_int) > 0 }
}

/// First informative line of a tool's error output. Tools tend to state the
/// cause first and end with boilerplate ("exiting now"); `unzip` puts an
/// `[archive]` header before it.
pub fn first_message_line(output: &[u8]) -> Option<String> {
    String::from_utf8_lossy(output)
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('['))
        .map(str::to_string)
}

fn describe_exit(
    tool: &str,
    via_path: bool,
    status: io::Result<std::process::ExitStatus>,
) -> Result<(), String> {
    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(match s.code() {
            Some(code) => format!("{tool} exited with status {code}"),
            None => format!("{tool} was terminated by a signal"),
        }),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err(if via_path {
            format!("{tool} not found in PATH")
        } else {
            format!("{tool} not found")
        }),
        Err(e) => Err(format!("{tool} failed to start: {e}")),
    }
}

/// Builder for executing external commands with consistent error handling.
pub struct CommandBuilder;

impl CommandBuilder {
    /// Run a git command in the given directory.
    ///
    /// # Arguments
    /// * `cwd` - Working directory for the command
    /// * `args` - Git arguments (e.g., ["status", "--porcelain"])
    ///
    /// # Returns
    /// * `Ok(Output)` with stdout/stderr captured
    /// * `Err` if git command fails
    ///
    /// # Example
    /// ```ignore
    /// let output = CommandBuilder::git_command(&repo_path, &["status", "--porcelain"])?;
    /// let stdout = String::from_utf8(output.stdout)?;
    /// ```
    pub fn git_command<P: AsRef<Path>>(cwd: P, args: &[&str]) -> io::Result<Output> {
        let cwd = cwd.as_ref();
        let mut cmd = Command::new("git");
        cmd.current_dir(cwd)
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        cmd.output()
    }

    /// Run a `git` subcommand with inherited stdio so it streams straight to the
    /// user's terminal (e.g. an interactive `git diff` / `git status` / `git log`
    /// the user reads on screen). Unlike [`git_command`], output is not captured.
    /// Spawn errors and non-zero exits are ignored, matching the call sites.
    pub fn git_interactive<P: AsRef<Path>>(cwd: P, args: &[&str]) {
        let _ = Command::new("git")
            .args(args)
            .current_dir(cwd.as_ref())
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status();
    }

    /// Run fusermount/umount in multiple fallback variants to unmount a FUSE filesystem.
    ///
    /// Tries all common unmount methods in order until one succeeds. This is a best-effort
    /// operation — succeeds if any variant returns success.
    ///
    /// # Arguments
    /// * `mount_point` - Path to unmount
    ///
    /// # Returns
    /// * `Ok(())` if any unmount variant succeeded
    /// * `Err` if all variants failed
    pub fn unmount_archive<P: AsRef<Path>>(mount_point: P) -> io::Result<()> {
        let mount_point = mount_point.as_ref();
        let path_str = mount_point.to_string_lossy();

        let variants: &[(&str, &[&str])] = &[
            ("fusermount", &["-u", &path_str]),
            ("fusermount3", &["-u", &path_str]),
            ("fusermount", &["-uz", &path_str]),
            ("fusermount3", &["-uz", &path_str]),
            ("umount", &[&path_str]),
            ("umount", &["-l", &path_str]),
        ];

        for (tool, args) in variants {
            if let Ok(status) = Command::new(tool)
                .args(*args)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                && status.success()
            {
                return Ok(());
            }
        }

        Err(io::Error::other(format!("failed to unmount {}", path_str)))
    }

    /// Append the `wget`/`curl` arguments that download `url` to `output_path`,
    /// requesting a progress bar on stderr. Returns an error for tools other
    /// than `wget`/`curl`.
    fn apply_download_args(
        cmd: &mut Command,
        tool: &str,
        url: &str,
        output_path: &Path,
    ) -> Result<(), String> {
        match tool {
            "wget" => {
                cmd.arg("--progress=bar:force")
                    .arg("--output-document")
                    .arg(output_path)
                    .arg("--")
                    .arg(url);
            }
            "curl" => {
                // --globoff: brackets in a URL are part of it, not a range.
                cmd.args(["--location", "--fail", "--globoff", "--output"])
                    .arg(output_path)
                    .arg("--progress-bar")
                    .arg("--url")
                    .arg(url);
            }
            other => return Err(format!("unsupported download tool: {}", other)),
        }
        Ok(())
    }

    /// Download `url` and put it at `output_path` once complete, so a failed
    /// download neither leaves a partial file nor destroys an existing one.
    pub fn download_with_progress<F>(
        tool: &str,
        url: &str,
        output_path: &Path,
        cancel: &AtomicBool,
        on_progress: F,
    ) -> Result<(), String>
    where
        F: FnMut(&str),
    {
        let dir = output_path.parent().ok_or("no target folder")?;
        let mut builder = tempfile::Builder::new();
        builder.prefix(".sbrs_download_");
        // Normal new-file permissions (the umask still applies), not 0600.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o666));
        }
        let tmp = builder
            .tempfile_in(dir)
            .map_err(|e| e.to_string())?
            .into_temp_path();
        Self::download_to(tool, url, &tmp, cancel, on_progress)?;
        tmp.persist(output_path).map_err(|e| e.error.to_string())
    }

    /// Download from `url` to `output_path` using `wget` or `curl`, streaming stderr for progress.
    ///
    /// `on_progress` receives a short snippet suitable for a status/footer line. Callbacks are
    /// throttled and coalesced so callers can forward them to a UI without flooding.
    fn download_to<F>(
        tool: &str,
        url: &str,
        output_path: &Path,
        cancel: &AtomicBool,
        mut on_progress: F,
    ) -> Result<(), String>
    where
        F: FnMut(&str),
    {
        fn stderr_progress_tail(buf: &[u8]) -> Option<String> {
            let s = String::from_utf8_lossy(buf);
            let piece = s
                .rsplit('\r')
                .next()
                .unwrap_or("")
                .rsplit('\n')
                .next()
                .unwrap_or("")
                .trim();
            if piece.is_empty() {
                return None;
            }
            const MAX: usize = 160;
            let count = piece.chars().count();
            let out: String = if count <= MAX {
                piece.to_string()
            } else {
                piece.chars().skip(count.saturating_sub(MAX)).collect()
            };
            Some(out)
        }

        let mut cmd = Command::new(tool);
        Self::apply_download_args(&mut cmd, tool, url, output_path)?;

        cmd.stdin(Stdio::null());
        cmd.stdout(Stdio::null());
        cmd.stderr(Stdio::piped());
        // Its own process group, so that it can be stopped as a whole.
        detach_from_tty(&mut cmd);

        let mut child = cmd.spawn().map_err(|e| e.to_string())?;
        let mut stderr = child
            .stderr
            .take()
            .ok_or_else(|| "no stderr pipe".to_string())?;

        let mut raw_buf = Vec::new();
        let mut err_accum = String::new();
        let mut read_buf = [0u8; 4096];
        let mut last_emit = Instant::now()
            .checked_sub(Duration::from_secs(1))
            .unwrap_or_else(Instant::now);
        let throttle = Duration::from_millis(200);
        let mut last_hint: Option<String> = None;

        loop {
            if cancel.load(Ordering::Relaxed) {
                terminate_group(&mut child);
                return Err("cancelled".to_string());
            }
            if !wait_readable(&stderr, Duration::from_millis(100)) {
                continue;
            }
            match stderr.read(&mut read_buf) {
                Ok(0) => break,
                Ok(n) => {
                    raw_buf.extend_from_slice(&read_buf[..n]);
                    if raw_buf.len() > 16 * 1024 {
                        let drain = raw_buf.len().saturating_sub(16 * 1024);
                        raw_buf.drain(..drain);
                    }
                    let chunk = String::from_utf8_lossy(&read_buf[..n]);
                    err_accum.push_str(&chunk);
                    if err_accum.len() > 48 * 1024 {
                        let mut cut = err_accum.len().saturating_sub(48 * 1024);
                        while !err_accum.is_char_boundary(cut) {
                            cut += 1;
                        }
                        err_accum.drain(..cut);
                    }

                    if let Some(s) = stderr_progress_tail(&raw_buf) {
                        let elapsed_ok = last_emit.elapsed() >= throttle;
                        let changed = last_hint.as_deref() != Some(s.as_str());
                        if elapsed_ok || changed {
                            on_progress(&s);
                            last_emit = Instant::now();
                            last_hint = Some(s);
                        }
                    }
                }
                Err(e) => return Err(e.to_string()),
            }
        }

        let status = child.wait().map_err(|e| e.to_string())?;
        if status.success() {
            Ok(())
        } else {
            let tail = err_accum.trim();
            let detail = if tail.is_empty() {
                format!("{} exited with status {}", tool, status)
            } else {
                let t = tail
                    .rsplit('\r')
                    .next()
                    .unwrap_or("")
                    .rsplit('\n')
                    .next()
                    .unwrap_or("")
                    .trim();
                let tc = t.chars().count();
                let t = if tc > 512 {
                    t.chars().skip(tc.saturating_sub(512)).collect::<String>()
                } else {
                    t.to_string()
                };
                format!("{}: {}", tool, t)
            };
            Err(detail)
        }
    }
}

#[cfg(all(test, unix))]
mod timeout_tests {
    use super::*;

    #[test]
    fn output_with_timeout_captures_and_kills() {
        let mut ok = Command::new("sh");
        ok.args(["-c", "echo out; echo err >&2"]);
        let out = output_with_timeout(ok, Duration::from_secs(5)).unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "out\n");
        assert_eq!(String::from_utf8_lossy(&out.stderr), "err\n");

        // The grandchild `sleep` inherits the pipes; it must die too or this hangs.
        let mut slow = Command::new("sh");
        slow.args(["-c", "sleep 30 | cat"]);
        let start = Instant::now();
        let err = output_with_timeout(slow, Duration::from_millis(200)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_shell_words_handles_args_and_quotes() {
        let w = |s: &str| split_shell_words(s).unwrap();
        assert_eq!(w("nano"), ["nano"]);
        assert_eq!(w("  code   -w "), ["code", "-w"]);
        assert_eq!(w("nvim -u 'my init.lua'"), ["nvim", "-u", "my init.lua"]);
        assert_eq!(
            w(r#""/opt/My Editor/ed" --wait"#),
            ["/opt/My Editor/ed", "--wait"]
        );
        assert_eq!(w(r"/opt/My\ Editor/ed"), ["/opt/My Editor/ed"]);
        assert_eq!(split_shell_words("vim 'oops"), None);
    }

    #[test]
    fn run_interactive_reports_missing_binary() {
        let err = run_interactive(&mut Command::new("/nonexistent/sbrs-no-such-tool")).unwrap_err();
        assert_eq!(err, "sbrs-no-such-tool not found");
        let err = run_interactive(&mut Command::new("sbrs-no-such-tool")).unwrap_err();
        assert_eq!(err, "sbrs-no-such-tool not found in PATH");
    }

    #[cfg(unix)]
    #[test]
    fn run_captured_reports_the_tools_own_message() {
        let sh = |script: &str| run_captured(Command::new("sh").args(["-c", script]));
        assert_eq!(sh("echo noise; exit 0"), Ok(()));
        assert_eq!(
            sh("printf '[x.zip]\\n\\n  no such entry\\nexiting\\n' >&2; exit 9"),
            Err("no such entry".to_string())
        );
        assert_eq!(sh("exit 3"), Err("sh exited with status 3".to_string()));
        assert_eq!(
            run_captured(&mut Command::new("sbrs-no-such-tool")),
            Err("sbrs-no-such-tool not found in PATH".to_string())
        );
    }

    #[cfg(unix)]
    #[test]
    fn run_interactive_reports_exit_status() {
        assert!(run_interactive(&mut Command::new("true")).is_ok());
        let err = run_interactive(Command::new("sh").args(["-c", "exit 3"])).unwrap_err();
        assert_eq!(err, "sh exited with status 3");
    }

    /// A Ctrl+C while an interactive tool runs reaches sb too (same process
    /// group, raw mode off); sb must survive it. If this regresses, the
    /// SIGINT kills the test binary itself.
    #[cfg(unix)]
    #[test]
    fn run_interactive_survives_sigint_to_parent() {
        let err = run_interactive(Command::new("sh").args(["-c", "kill -INT $PPID; exit 4"]))
            .unwrap_err();
        assert_eq!(err, "sh exited with status 4");
    }

    #[test]
    fn output_with_limits_stops_endless_producer_at_line_cap() {
        let start = Instant::now();
        let out = output_with_limits(
            {
                let mut c = Command::new("sh");
                c.args(["-c", "while :; do echo line; done"]);
                c
            },
            CaptureLimits {
                timeout: Duration::from_secs(10),
                max_lines: Some(5),
                ..CaptureLimits::default()
            },
        )
        .expect("truncated run counts as success");
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout), "line\n".repeat(5));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn run_job_reports_errors_and_can_be_cancelled() {
        let sh = |script: &str| {
            let mut c = Command::new("sh");
            c.args(["-c", script]);
            c
        };
        let go = AtomicBool::new(false);
        let run = |script: &str, options, cancel: &AtomicBool| {
            run_job(&mut sh(script), options, cancel, &mut || {})
        };
        let plain = JobOptions::default();
        assert_eq!(run("echo why >&2; exit 3", plain, &go), Err("why".into()));
        let lenient = JobOptions {
            ok_code: Some(1),
            errors_on_stdout: true,
        };
        assert_eq!(run("exit 1", lenient, &go), Ok(()));
        assert_eq!(run("echo why; exit 2", lenient, &go), Err("why".into()));
        let started = Instant::now();
        let stop = AtomicBool::new(true);
        assert_eq!(run("sleep 30 | cat", plain, &stop), Err("cancelled".into()));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn output_with_limits_does_not_wait_for_background_processes() {
        let run = |script: &str| {
            let mut c = Command::new("sh");
            c.args(["-c", script]);
            let start = Instant::now();
            let out = output_with_timeout(c, Duration::from_secs(20)).unwrap();
            assert!(start.elapsed() < Duration::from_secs(5), "{script}");
            out.stdout
        };
        assert_eq!(run("sleep 9 & echo hi"), b"hi\n");
        // `yes` ends as soon as its output is no longer read.
        assert!(run("yes & sleep 0.1").starts_with(b"y\n"));
        // Output that needs several reads arrives in full.
        assert_eq!(run("head -c 1000000 /dev/zero").len(), 1_000_000);
    }

    #[test]
    fn output_with_limits_honours_cancel_and_timeout() {
        let cancel = AtomicBool::new(true);
        let err = output_with_limits(
            {
                let mut c = Command::new("sleep");
                c.arg("30");
                c
            },
            CaptureLimits {
                cancel: Some(&cancel),
                ..CaptureLimits::default()
            },
        )
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Interrupted);

        let start = Instant::now();
        let err = output_with_limits(
            {
                let mut c = Command::new("sleep");
                c.arg("30");
                c
            },
            CaptureLimits {
                timeout: Duration::from_millis(200),
                ..CaptureLimits::default()
            },
        )
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
