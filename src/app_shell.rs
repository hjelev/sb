use std::{
    env,
    io::{self, Write},
    path::PathBuf,
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::App;
use crate::util::tui::{self, ResumeMode};

impl App {
    /// The user's login shell from `$SHELL`, falling back to `/bin/sh`.
    fn login_shell() -> String {
        env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string())
    }

    pub(crate) fn shell_single_quote(value: &str) -> String {
        format!("'{}'", value.replace('\'', "'\"'\"'"))
    }

    /// Pick the terminal multiplexer to drive split shells: tmux is preferred,
    /// zellij is the fallback when tmux isn't available.
    fn split_shell_multiplexer(&self) -> Option<&'static str> {
        if self.integration_active("tmux") {
            Some("tmux")
        } else if self.integration_active("zellij") {
            Some("zellij")
        } else {
            None
        }
    }

    /// Command line that draws a still image as block characters, which show in
    /// any multiplexer pane (pixel protocols need passthrough support).
    fn split_image_viewer(&self) -> Option<&'static str> {
        [
            ("chafa", "chafa --format symbols --animate off"),
            ("viu", "viu -b -s"),
            ("timg", "timg -pq --frames=1"),
        ]
        .into_iter()
        .find(|(tool, _)| self.integration_active(tool))
        .map(|(_, viewer)| viewer)
    }

    /// Shell command that shows `file` with `viewer` until q, Esc or Enter is
    /// pressed. The image is drawn again when the pane changes size, which
    /// also happens when the multiplexer attaches to the new session.
    fn split_image_command(viewer: &str, file: &str) -> String {
        let script = r#"
while true; do
  size=$(stty size)
  clear
  __VIEWER__ -- "$1"
  # Drop replies to queries the viewer sent to the terminal.
  while IFS= read -rsn1 -t 0.05 _; do :; done
  while [[ "$(stty size)" == "$size" ]]; do
    if IFS= read -rsn1 -t 0.5 key; then
      case "$key" in
        q|""|$'\x1b') exit 0 ;;
      esac
    elif (( $? <= 128 )); then
      exit 0 # the terminal is gone
    fi
  done
done
"#
        .replace("__VIEWER__", viewer);
        format!(
            "bash -c {} -- {}",
            Self::shell_single_quote(&script),
            Self::shell_single_quote(file)
        )
    }

    pub(crate) fn open_split_shell_with_less(&mut self) -> io::Result<()> {
        let Some(mux) = self.split_shell_multiplexer() else {
            self.status_tool_not_found("tmux/zellij");
            return Ok(());
        };

        let Some(selected_path) = self.active_selected_entry_path() else {
            self.set_status("no selected item");
            return Ok(());
        };

        if selected_path.is_dir() {
            self.set_status("split shell preview works on files only");
            return Ok(());
        }

        let shell = Self::login_shell();
        let current_dir = self.active_panel_dir().to_string_lossy().into_owned();
        let selected_file = selected_path.to_string_lossy().into_owned();
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let session_name = format!("sbrs_i_{}_{}", std::process::id(), stamp % 1_000_000_000);
        let right_cmd = if Self::is_image_file(&selected_path) {
            let Some(viewer) = self.split_image_viewer() else {
                self.status_tool_not_found("chafa/viu/timg");
                return Ok(());
            };
            Self::split_image_command(viewer, &selected_file)
        } else {
            // -f: less would otherwise ask before showing a binary file, and
            // quit when the multiplexer resizes the pane during the question.
            format!("less -R -f -- {}", Self::shell_single_quote(&selected_file))
        };

        self.exec_split(mux, &session_name, &shell, &current_dir, &right_cmd)
    }

    pub(crate) fn open_split_shell_with_editor(&mut self) -> io::Result<()> {
        let Some(mux) = self.split_shell_multiplexer() else {
            self.status_tool_not_found("tmux/zellij");
            return Ok(());
        };

        let Some(selected_path) = self.active_selected_entry_path() else {
            self.set_status("no selected item");
            return Ok(());
        };

        if selected_path.is_dir() {
            self.set_status("split shell edit works on files only");
            return Ok(());
        }

        let shell = Self::login_shell();
        let editor = crate::util::command::editor_command();
        let current_dir = self.active_panel_dir().to_string_lossy().into_owned();
        let selected_file = selected_path.to_string_lossy().into_owned();
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let session_name = format!("sbrs_E_{}_{}", std::process::id(), stamp % 1_000_000_000);
        let right_cmd = format!("{} -- {}", editor, Self::shell_single_quote(&selected_file));

        self.exec_split(mux, &session_name, &shell, &current_dir, &right_cmd)
    }

    /// Suspend the TUI, drive the chosen multiplexer to show a shell on the
    /// left and `right_cmd` on the right, then resume the TUI.
    fn exec_split(
        &mut self,
        mux: &str,
        session_name: &str,
        shell: &str,
        current_dir: &str,
        right_cmd: &str,
    ) -> io::Result<()> {
        let result = {
            let _tui = tui::suspend_showing_cursor(ResumeMode::Cleared)?;
            match mux {
                "zellij" => Self::run_zellij_split(session_name, shell, current_dir, right_cmd),
                _ => Self::run_tmux_split(session_name, shell, current_dir, right_cmd),
            }
        };

        match result {
            Ok(()) => self.set_status("returned from split shell"),
            Err(e) => self.set_status(format!("split shell failed: {}", e)),
        }
        self.refresh_active_panel_entries_or_status();
        self.sync_inactive_panel_if_same_dir();
        Ok(())
    }

    fn run_tmux_split(
        session_name: &str,
        shell: &str,
        current_dir: &str,
        right_cmd: &str,
    ) -> io::Result<()> {
        let left_cmd = format!(
            "{} -i; tmux kill-session -t {} >/dev/null 2>&1",
            Self::shell_single_quote(shell),
            Self::shell_single_quote(session_name)
        );
        // sb may run in tmux itself, which refuses to nest unless `TMUX` is
        // unset. Unset for all commands, so that they use the same server.
        let tmux = || {
            let mut cmd = Command::new("tmux");
            cmd.env_remove("TMUX").env_remove("TMUX_PANE");
            cmd
        };
        let kill_session = || {
            let _ = tmux()
                .args(["kill-session", "-t", session_name])
                .stderr(Stdio::null())
                .status();
        };

        // The pane's id: window and pane numbers depend on the user's settings.
        let created = tmux()
            .args(["new-session", "-d", "-P", "-F", "#{pane_id}"])
            .args(["-s", session_name, "-c", current_dir, &left_cmd])
            .stderr(Stdio::inherit())
            .output()?;
        if !created.status.success() {
            return Err(io::Error::other("tmux new-session failed"));
        }
        let left_pane = String::from_utf8_lossy(&created.stdout).trim().to_string();

        let split = tmux()
            .args(["split-window", "-h", "-p", "30", "-t", &left_pane])
            .args(["-c", current_dir, right_cmd])
            .status()?;
        if !split.success() {
            kill_session();
            return Err(io::Error::other("tmux split-window failed"));
        }
        let _ = tmux().args(["select-pane", "-t", &left_pane]).status();

        let attached = tmux().args(["attach-session", "-t", session_name]).status();
        kill_session();
        if attached?.success() {
            Ok(())
        } else {
            Err(io::Error::other("tmux attach-session failed"))
        }
    }

    fn run_zellij_split(
        session_name: &str,
        shell: &str,
        current_dir: &str,
        right_cmd: &str,
    ) -> io::Result<()> {
        // zellij has no scriptable session/split API like tmux, so describe the
        // split as a temporary KDL layout. Both panes close on exit so quitting
        // the viewer/editor and exiting the shell returns to sb.
        let layout = format!(
            "layout {{\n    \
                 pane split_direction=\"vertical\" {{\n        \
                     pane {{\n            \
                         command \"{shell}\"\n            \
                         args \"-i\"\n            \
                         cwd \"{cwd}\"\n            \
                         close_on_exit true\n        \
                     }}\n        \
                     pane size=\"30%\" {{\n            \
                         command \"{shell}\"\n            \
                         args \"-c\" \"{right}\"\n            \
                         cwd \"{cwd}\"\n            \
                         close_on_exit true\n        \
                     }}\n    \
                 }}\n    \
                 pane size=2 borderless=true {{\n        \
                     plugin location=\"zellij:status-bar\"\n    \
                 }}\n}}\n",
            shell = Self::kdl_escape(shell),
            cwd = Self::kdl_escape(current_dir),
            right = Self::kdl_escape(right_cmd),
        );

        let layout_path = crate::util::tmp::private_file(&format!("{session_name}_"), ".kdl")?;
        std::fs::write(&layout_path, layout)?;

        // `--session NAME --layout FILE` would try to add a tab to an existing
        // session; `--new-session-with-layout` always starts a fresh session.
        let status = Command::new("zellij")
            .args(["--session", session_name, "--new-session-with-layout"])
            .arg(&layout_path)
            .status();

        let _ = Command::new("zellij")
            .args(["delete-session", session_name, "--force"])
            .status();
        let _ = std::fs::remove_file(&layout_path);

        match status {
            Ok(s) if s.success() => Ok(()),
            Ok(_) => Err(io::Error::other("zellij exited with failure")),
            Err(e) => Err(e),
        }
    }

    /// Escape a string for embedding inside a KDL double-quoted value.
    fn kdl_escape(value: &str) -> String {
        value.replace('\\', "\\\\").replace('"', "\\\"")
    }

    pub(crate) fn run_shell_command_and_wait_key(&mut self, command: &str) -> io::Result<()> {
        let trimmed = command.trim();
        if trimmed.is_empty() {
            self.set_status("command cancelled");
            return Ok(());
        }

        {
            let _tui = tui::suspend(ResumeMode::Cleared)?;

            println!("$ {}", trimmed);
            let shell = Self::login_shell();
            let mut cmd = Command::new(&shell);
            // Non-interactive mode avoids shell job-control side effects that can
            // suspend sb when returning from the command runner.
            cmd.args(["-c", trimmed]);

            let status = cmd.current_dir(self.active_panel_dir()).status();

            match status {
                Ok(s) => {
                    if let Some(code) = s.code() {
                        println!("\n[exit code: {}]", code);
                    } else {
                        println!("\n[process terminated by signal]");
                    }
                }
                Err(e) => {
                    println!("\n[failed to execute command: {}]", e);
                }
            }

            println!("\nPress Enter to return to shell buddy...");
            let _ = io::stdout().flush();
            let mut line = String::new();
            let _ = io::stdin().read_line(&mut line);
        }

        self.set_status(format!("ran command: {}", trimmed));
        self.refresh_active_panel_entries_or_status();
        self.sync_inactive_panel_if_same_dir();
        Ok(())
    }

    pub(crate) fn drop_to_shell(&mut self) -> io::Result<()> {
        let shell = Self::login_shell();
        let status = {
            let _tui = tui::suspend_showing_cursor(ResumeMode::Cleared)?;
            Command::new(&shell)
                .current_dir(self.active_panel_dir())
                .status()
        };
        // Its exit code is just that of the last command typed.
        match status {
            Ok(_) => self.set_status("returned from shell"),
            Err(e) => self.set_status(format!("failed to start {shell}: {e}")),
        }
        self.refresh_active_panel_entries_or_status();
        self.sync_inactive_panel_if_same_dir();
        Ok(())
    }

    /// Show `path` with the best available viewer on the plain terminal (the
    /// `sb FILE` / `sb -l FILE` modes). Returns the viewer's exit code so the
    /// CLI can pass failures on to scripts; launch errors go to stderr.
    pub(crate) fn open_path_in_view_mode(path: &PathBuf, use_pager: bool) -> io::Result<i32> {
        Ok(Self::view_path_with(
            path,
            use_pager,
            &mut crate::util::command::run_cli,
        ))
    }

    /// TUI counterpart of [`Self::open_path_in_view_mode`] (plugin `view`
    /// effects), always paged. stderr is wiped when the TUI resumes, so a
    /// failure comes back as a status-line message naming the tool instead.
    pub(crate) fn view_path_in_tui(path: &PathBuf) -> Result<(), String> {
        let mut failure: Option<String> = None;
        let code =
            Self::view_path_with(
                path,
                true,
                &mut |cmd| match crate::util::command::run_interactive(cmd) {
                    Ok(()) => 0,
                    Err(msg) => {
                        failure = Some(msg);
                        1
                    }
                },
            );
        match (code, failure) {
            (0, _) => Ok(()),
            (_, Some(msg)) => Err(msg),
            (_, None) => Err("viewer failed".to_string()),
        }
    }

    /// Pick the best viewer for `path` and launch it through `run`, which
    /// returns a shell-style exit code.
    fn view_path_with(
        path: &PathBuf,
        use_pager: bool,
        run: &mut dyn FnMut(&mut Command) -> i32,
    ) -> i32 {
        use crate::util::command::pipe_to_pager;
        let pager_code = |shown: bool| if shown { 0 } else { 1 };

        if (Self::is_image_file(path) || Self::is_video_file(path))
            && Self::integration_probe("timg").0
        {
            // --loops=1: a lone animated gif would otherwise loop forever.
            return run(Command::new("timg").args(["-C", "--loops=1"]).arg(path));
        }

        if Self::is_image_file(path) {
            if Self::integration_probe("viu").0 {
                return run(Command::new("viu").arg(path));
            }
            if Self::integration_probe("chafa").0 {
                return run(Command::new("chafa").arg(path));
            }
        }

        if Self::is_markdown_file(path) && Self::integration_probe("glow").0 {
            let mut cmd = Command::new("glow");
            if use_pager {
                cmd.arg("-p");
            }
            return match crate::util::command::stdin_from_file(&mut cmd, path) {
                Ok(cmd) => run(cmd),
                Err(e) => {
                    eprintln!("sb: {}: {e}", path.display());
                    1
                }
            };
        }

        if Self::is_mermaid_file(path) && Self::integration_probe("mmdflux").0 {
            // Explicit --color skips mmdflux's OSC 11 background query on
            // /dev/tty; under `auto` it blocks forever when another reader
            // (the pager, sb's event loop) consumes the terminal's reply.
            let mut cmd = Command::new("mmdflux");
            cmd.args(["--color", "always"]).arg(path);
            return if use_pager {
                pager_code(pipe_to_pager(cmd))
            } else {
                run(&mut cmd)
            };
        }

        if Self::is_html_file(path) && Self::integration_probe("links").0 {
            return run(Command::new("links").arg(path));
        }

        if Self::is_json_file(path) && Self::integration_probe("jnv").0 {
            return run(Command::new("jnv").arg(path));
        }

        if Self::is_delimited_text_file(path) && Self::integration_probe("csvlens").0 {
            return run(Command::new("csvlens").arg(path));
        }

        if Self::is_excel_file(path) && Self::integration_probe("xleak").0 {
            return run(Command::new("xleak").arg("-i").arg(path));
        }

        if Self::is_docx_file(path) && Self::integration_probe("doxx").0 {
            return run(Command::new("doxx").arg(path));
        }

        if Self::is_audio_file(path) && Self::integration_probe("sox").0 {
            let mut cmd = if Self::integration_probe("play").0 {
                let mut c = Command::new("play");
                c.arg(path);
                c
            } else {
                let mut c = Command::new("sox");
                c.arg(path).arg("-d");
                c
            };
            cmd.stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            return run(&mut cmd);
        }

        if Self::is_pdf_file(path) && Self::integration_probe("pdftotext").0 {
            let mut cmd = Command::new("pdftotext");
            cmd.args(["-layout", "-nopgbrk"]).arg(path).arg("-");
            if !use_pager {
                return run(&mut cmd);
            }
            if pipe_to_pager(cmd) {
                return 0;
            }
            return run(Command::new("less").arg("-R").arg(path));
        }

        if Self::is_cast_file(path) && Self::integration_probe("asciinema").0 {
            return run(Command::new("asciinema").args(["play", "-i"]).arg(path));
        }

        if Self::is_binary_file(path) && Self::integration_probe("hexyl").0 {
            let mut cmd = Command::new("hexyl");
            cmd.arg(path);
            return if use_pager {
                pager_code(pipe_to_pager(cmd))
            } else {
                run(&mut cmd)
            };
        }

        if Self::integration_probe("bat").0 {
            let bat_cmd = Self::bat_tool().unwrap_or_else(|| "bat".to_string());
            let paging = if use_pager { "always" } else { "never" };
            return run(Command::new(bat_cmd)
                .args([
                    &format!("--paging={}", paging),
                    "--style=full",
                    "--color=always",
                ])
                .arg(path));
        }

        if use_pager {
            run(Command::new("less").arg("-R").arg(path))
        } else {
            run(Command::new("cat").arg(path))
        }
    }

    pub(crate) fn run_delta_compare(&mut self) -> io::Result<()> {
        if !self.integration_active("delta") {
            self.status_tool_not_found("delta");
            return Ok(());
        }

        let panel = self.active_panel_state();
        let marked = panel.marked_indices.iter().next().copied();
        let (Some(marked_idx), 1) = (marked, panel.marked_indices.len()) else {
            self.set_status("mark exactly one file, then move cursor to another file and press C");
            return Ok(());
        };
        let Some(marked_entry) = panel.entries.get(marked_idx) else {
            self.set_status("marked file not found");
            return Ok(());
        };
        let Some(cursor_entry) = panel.entries.get(panel.selected_index) else {
            self.set_status("cursor file not found");
            return Ok(());
        };

        let marked_path = marked_entry.path();
        let cursor_path = cursor_entry.path();

        if marked_path == cursor_path {
            self.set_status("choose a different cursor file to compare");
            return Ok(());
        }
        if marked_path.is_dir() || cursor_path.is_dir() {
            self.set_status("delta compare works on files only");
            return Ok(());
        }

        {
            let _tui = tui::suspend(ResumeMode::Plain)?;
            let _ = Command::new("delta")
                .arg("--side-by-side")
                .arg("--paging=always")
                .arg(&marked_path)
                .arg(&cursor_path)
                .status();
        }

        let left = crate::util::classify::display_name(marked_path.as_path());
        let right = crate::util::classify::display_name(cursor_path.as_path());
        self.set_status(format!("delta compared: {} vs {}", left, right));
        Ok(())
    }

    pub(crate) fn open_selected_with_default_app(&mut self) -> io::Result<()> {
        let Some(path) = self.active_selected_entry_path() else {
            self.set_status("no selected item");
            return Ok(());
        };
        let display_name = crate::util::classify::display_name(path.as_path());

        #[cfg(target_os = "macos")]
        let opened = if Self::integration_probe("open").0 {
            Command::new("open")
                .arg(&path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .is_ok()
        } else {
            false
        };

        #[cfg(not(target_os = "macos"))]
        let opened = if Self::integration_probe("xdg-open").0 {
            Command::new("xdg-open")
                .arg(&path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .is_ok()
        } else if Self::integration_probe("gio").0 {
            Command::new("gio")
                .arg("open")
                .arg(&path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .is_ok()
        } else {
            false
        };

        if opened {
            self.set_status(format!("opened with default app: {}", display_name));
        } else {
            #[cfg(target_os = "macos")]
            self.set_status("no default opener found (tried open)");

            #[cfg(not(target_os = "macos"))]
            self.set_status("no default opener found (tried xdg-open, gio open)");
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_image_command_passes_the_file_and_ends_without_a_terminal() {
        let file = "/tmp/it's a \"$HOME\" b.png";
        let out = Command::new("sh")
            .arg("-c")
            .arg(App::split_image_command("printf '%s|'", file))
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(out.status.success());
        let shown = String::from_utf8_lossy(&out.stdout);
        assert!(shown.contains(&format!("{file}|")), "{shown:?}");
    }
}
