//! The synchronous `sb.confirm_shell`: suspend the TUI, run a live shell
//! command, ask, resume. Only callable from commands, where the caller holds
//! the real terminal handle (see `run_plugin_entry`).

use std::io::{self, Write};
use std::process::Command;

use crossterm::{
    cursor::MoveTo,
    execute,
    terminal::{Clear as TermClear, ClearType},
};

use crate::util::tui::{self, ResumeMode};

/// Run `cmd` with the terminal's real, inherited stdio (so pagers/colorizers
/// like `delta` render exactly as they would from a plain shell), then ask a
/// yes/no question on the same still-suspended screen and return the answer.
pub(crate) fn confirm_shell(cmd: &str, question: &str) -> io::Result<bool> {
    let _tui = tui::suspend(ResumeMode::Plain)?;
    execute!(io::stdout(), TermClear(ClearType::All), MoveTo(0, 0))?;
    println!("$ {}", cmd);
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string());
    let _ = Command::new(&shell).args(["-c", cmd]).status();
    print!("\n{}\n[y/N]: ", question);
    io::stdout().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    let confirmed = matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes");
    drop(_tui);
    execute!(io::stdout(), TermClear(ClearType::All), MoveTo(0, 0))?;
    Ok(confirmed)
}
