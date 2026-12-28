use crossterm::{
    cursor::MoveTo,
    event::{self, Event, KeyCode},
    execute,
    terminal::{Clear as TermClear, ClearType, disable_raw_mode, enable_raw_mode},
};
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use crate::util::background::{pump_once, spawn_worker};
use crate::util::command::{CommandBuilder, pipe_git_to_tool};
use crate::util::tui::{self, ResumeMode};
use crate::{App, AppMode, GitInfo, GitInfoCache, GitInfoRef};

/// Options for a `git status` nobody asked for: just looking at a folder must
/// not run commands that its repository configures (it may come from an
/// archive). Those are the file system monitor and content filters; filters
/// from the user's own configuration stay active.
fn repo_command_overrides(dir: &Path) -> Vec<String> {
    let mut args = vec!["-c".to_string(), "core.fsmonitor=false".to_string()];
    let filters = CommandBuilder::git_command(
        dir,
        &[
            "config",
            "--includes",
            "--show-scope",
            "--name-only",
            "-z",
            "--get-regexp",
            r"^filter\..*\.(clean|process|required)$",
        ],
    );
    let output = filters.map(|out| out.stdout).unwrap_or_default();
    let output = String::from_utf8_lossy(&output);
    let mut fields = output.split('\0');
    while let (Some(scope), Some(key)) = (fields.next(), fields.next()) {
        if matches!(scope, "local" | "worktree") {
            let value = if key.ends_with(".required") {
                "false"
            } else {
                ""
            };
            args.extend(["-c".to_string(), format!("{key}={value}")]);
        }
    }
    args
}

/// Run one step of the commit/tag flow with the TUI suspended, echoing git's
/// output so hook and push messages can be read. On failure returns the line
/// that best states the cause.
fn git_step(dir: &Path, args: &[&str]) -> Result<(), String> {
    let out = CommandBuilder::git_command(dir, args).map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    print!("{stdout}{stderr}");
    if out.status.success() {
        Ok(())
    } else {
        Err(git_failure_reason(&stdout, &stderr))
    }
}

fn git_failure_reason(stdout: &str, stderr: &str) -> String {
    let starting_with = |prefixes: &[&str]| {
        stderr
            .lines()
            .map(str::trim)
            .find(|l| prefixes.iter().any(|p| l.starts_with(p)))
            .map(str::to_string)
    };
    // A rejected push names the ref and cause in "! [rejected] …"; the
    // "error: failed to push some refs" after it says less.
    starting_with(&["! ["])
        .or_else(|| starting_with(&["fatal:", "error:"]))
        // Hooks print free-form text.
        .or_else(|| {
            stderr
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty() && !l.starts_with("hint:"))
                .map(str::to_string)
        })
        // "nothing to commit, working tree clean" goes to stdout, last.
        .or_else(|| {
            stdout
                .lines()
                .map(str::trim)
                .rfind(|l| !l.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "no reason given".to_string())
}

/// Push an amended commit, unless that would overwrite somebody else's.
const AMEND_PUSH_ARGS: &[&str] = &[
    "-c",
    "push.useForceIfIncludes=true",
    "push",
    "--force-with-lease",
    "origin",
    "HEAD",
];

impl App {
    pub(crate) fn pump_git_info(&mut self) {
        if let Some((path, info)) = pump_once(&mut self.git.info_rx) {
            self.git.info_cache = Some(GitInfoCache { path, info });
        }
    }

    pub(crate) fn request_git_info_for_current_dir_once(&mut self) {
        if !self.integration_enabled("git") {
            self.git.info_rx = None;
            self.git.info_cache = None;
            return;
        }
        if self.git.info_rx.is_some() {
            return;
        }
        let cache_is_current = self
            .git
            .info_cache
            .as_ref()
            .map(|cache| cache.path == self.left.dir)
            .unwrap_or(false);

        let is_fresh = self
            .git
            .last_check_at
            .map(|t| t.elapsed() < Duration::from_secs(8))
            .unwrap_or(false);

        if cache_is_current && is_fresh {
            return;
        }

        if !cache_is_current {
            // Clear stale data from a previously visited path until the new result arrives.
            self.git.info_cache = None;
        }

        let path = self.left.dir.clone();
        self.git.last_check_at = Some(Instant::now());
        self.git.info_rx = Some(spawn_worker(move |tx| {
            let info = App::get_git_info(&path);
            let _ = tx.send((path, info));
        }));
    }

    pub(crate) fn cached_git_info_for_current_dir(&self) -> Option<GitInfoRef<'_>> {
        let cache = self.git.info_cache.as_ref()?;
        if cache.path != self.left.dir {
            return None;
        }
        cache.info.as_ref().map(|(branch, dirty, tag)| {
            let tag_info = tag.as_ref().map(|(name, ahead)| (name.as_str(), *ahead));
            (branch.as_str(), *dirty, tag_info)
        })
    }

    /// Whether `path` is in a git repository. Quick, however big that is.
    pub(crate) fn is_in_git_repo(path: &Path) -> bool {
        CommandBuilder::git_command(path, &["rev-parse", "--git-dir"])
            .is_ok_and(|out| out.status.success())
    }

    /// Whether anything is changed, failing with `TimedOut` after `timeout`.
    pub(crate) fn git_is_dirty(path: &Path, timeout: Duration) -> io::Result<bool> {
        // Only "is there any change?" matters: stop git at the first byte of
        // output instead of buffering the full list. Unlike `diff-index HEAD`
        // this works before the first commit, and doesn't take a file that was
        // merely touched for a changed one. This runs every few seconds while
        // idle, so it must not lock the index against the user's own git.
        let mut cmd = std::process::Command::new("git");
        cmd.current_dir(path)
            .arg("--no-optional-locks")
            .args(repo_command_overrides(path))
            .args([
                "status",
                "--porcelain",
                "--untracked-files=normal",
                // Looking into submodules would obey their settings.
                "--ignore-submodules=dirty",
            ]);
        let out = crate::util::command::output_with_limits(
            cmd,
            crate::util::command::CaptureLimits {
                timeout,
                max_bytes: Some(1),
                ..Default::default()
            },
        )?;
        if !out.status.success() {
            let reason = crate::util::command::first_message_line(&out.stderr);
            return Err(io::Error::other(
                reason.unwrap_or_else(|| out.status.to_string()),
            ));
        }
        Ok(!out.stdout.is_empty())
    }

    pub(crate) fn get_git_info(path: &PathBuf) -> Option<GitInfo> {
        let branch = CommandBuilder::git_command(path, &["symbolic-ref", "--short", "-q", "HEAD"])
            .ok()
            .and_then(|out| {
                if out.status.success() {
                    let value = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    if value.is_empty() { None } else { Some(value) }
                } else {
                    None
                }
            })
            .or_else(|| {
                CommandBuilder::git_command(path, &["rev-parse", "--short", "HEAD"])
                    .ok()
                    .and_then(|out| {
                        if out.status.success() {
                            let value = String::from_utf8_lossy(&out.stdout).trim().to_string();
                            if value.is_empty() { None } else { Some(value) }
                        } else {
                            None
                        }
                    })
            })?;

        let is_dirty = App::git_is_dirty(path, Duration::from_secs(600)).ok()?;

        let latest_tag = CommandBuilder::git_command(
            path,
            &[
                "for-each-ref",
                "refs/tags",
                "--sort=-v:refname",
                "--count=1",
                "--format=%(refname:short)",
            ],
        )
        .ok()
        .and_then(|out| {
            if out.status.success() {
                let value = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if value.is_empty() { None } else { Some(value) }
            } else {
                None
            }
        });

        let tag_info = latest_tag.map(|tag| {
            let ahead = CommandBuilder::git_command(
                path,
                &["rev-list", "--count", &format!("{}..HEAD", tag)],
            )
            .ok()
            .and_then(|out| {
                if out.status.success() {
                    String::from_utf8_lossy(&out.stdout)
                        .trim()
                        .parse::<u64>()
                        .ok()
                } else {
                    None
                }
            })
            .unwrap_or(0);
            (tag, ahead)
        });

        Some((branch, is_dirty, tag_info))
    }

    /// Capture the working-tree diff (tracked changes vs HEAD plus a list of
    /// untracked files) for AI commit-message generation. Bounded via
    /// [`crate::app_ai::truncate_diff`] so a huge changeset stays request-sized.
    pub(crate) fn collect_commit_diff(&self) -> String {
        let dir = self.active_panel_dir();
        let diff_of = |args: &[&str]| {
            CommandBuilder::git_command(&dir, args)
                .ok()
                .filter(|out| out.status.success())
        };
        // Before the first commit there is no HEAD, only what is staged.
        let mut diff = diff_of(&["diff", "HEAD"])
            .or_else(|| diff_of(&["diff", "--cached"]))
            .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
            .unwrap_or_default();

        if let Ok(out) =
            CommandBuilder::git_command(&dir, &["ls-files", "--others", "--exclude-standard"])
        {
            let untracked = String::from_utf8_lossy(&out.stdout);
            let untracked = untracked.trim();
            if !untracked.is_empty() {
                diff.push_str("\n\n# Untracked files:\n");
                for name in untracked.lines() {
                    diff.push_str("# ");
                    diff.push_str(name);
                    diff.push('\n');
                }
            }
        }

        crate::app_ai::truncate_diff(&diff)
    }

    pub(crate) fn parse_git_commit_message(raw: &str) -> (String, bool) {
        let is_amend = |token: &str| token == "--amend";
        let amend = raw.split_whitespace().any(is_amend);
        // Only lines with the option are put together anew.
        let lines: Vec<String> = raw
            .lines()
            .map(|line| {
                let tokens: Vec<&str> = line.split_whitespace().collect();
                if tokens.contains(&"--amend") {
                    let kept: Vec<&str> = tokens.into_iter().filter(|t| !is_amend(t)).collect();
                    kept.join(" ")
                } else {
                    line.trim_end().to_string()
                }
            })
            .collect();
        (lines.join("\n").trim().to_string(), amend)
    }

    pub(crate) fn latest_git_tag(&self) -> Option<String> {
        let dir = self.active_panel_dir();
        let out = CommandBuilder::git_command(&dir, &["describe", "--tags", "--abbrev=0"]).ok()?;

        if !out.status.success() {
            return None;
        }

        let tag = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if tag.is_empty() { None } else { Some(tag) }
    }

    pub(crate) fn preview_git_diff_and_confirm_commit(&mut self) -> io::Result<bool> {
        let dir = self.active_panel_dir();
        let _tui = tui::suspend(ResumeMode::Plain)?;
        execute!(io::stdout(), TermClear(ClearType::All), MoveTo(0, 0))?;

        // diffnav reads the diff on stdin and opens its own full-screen UI, so
        // only hand off to it when `git diff` actually has output; otherwise it
        // would open an empty navigator the user has to quit manually.
        let has_unstaged_diff = CommandBuilder::git_command(&dir, &["diff", "--quiet"])
            .map(|out| !out.status.success())
            .unwrap_or(false);
        let mut shown = false;
        if has_unstaged_diff && self.integration_active("diffnav") {
            println!("$ git diff | diffnav   (press q to close the diff and continue)");
            shown = pipe_git_to_tool(&dir, &["diff"], "diffnav", &[]);
        }

        if !shown {
            if self.integration_active("delta") {
                println!(
                    "$ git -c core.pager=delta -c delta.side-by-side=true -c delta.features=side-by-side diff"
                );
                CommandBuilder::git_interactive(
                    &dir,
                    &[
                        "-c",
                        "core.pager=delta",
                        "-c",
                        "delta.side-by-side=true",
                        "-c",
                        "delta.features=side-by-side",
                        "diff",
                    ],
                );
            } else {
                println!("$ git -c color.ui=always diff");
                CommandBuilder::git_interactive(&dir, &["-c", "color.ui=always", "diff"]);
                println!("\nTip: install diffnav or delta for a nicer diff preview.");
            }
        }

        println!("\n$ git status");
        CommandBuilder::git_interactive(&dir, &["status"]);

        print!("\nDo you really want to commit these changes? [y/N]: ");
        let _ = io::stdout().flush();
        let mut answer = String::new();
        let _ = io::stdin().read_line(&mut answer);
        let confirmed = matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes");

        drop(_tui);
        execute!(io::stdout(), TermClear(ClearType::All), MoveTo(0, 0))?;

        Ok(confirmed)
    }

    pub(crate) fn run_git_commit_and_push(
        &mut self,
        commit_message: &str,
        amend: bool,
    ) -> io::Result<()> {
        let dir = self.active_panel_dir();
        let _tui = tui::suspend(ResumeMode::Cleared)?;

        let mut failed_step: Option<String> = None;
        let mut push_forced = false;
        println!("$ git add --all");
        if let Err(e) = git_step(&dir, &["add", "--all"]) {
            failed_step = Some(format!("git add --all failed: {e}"));
        }

        if failed_step.is_none() {
            if amend {
                println!("$ git commit -m \"{}\" --amend", commit_message);
                if let Err(e) = git_step(&dir, &["commit", "-m", commit_message, "--amend"]) {
                    failed_step = Some(format!("git commit --amend failed: {e}"));
                }
            } else {
                println!("$ git commit -m \"{}\"", commit_message);
                if let Err(e) = git_step(&dir, &["commit", "-m", commit_message]) {
                    failed_step = Some(format!("git commit failed: {e}"));
                }
            }
        }

        if failed_step.is_none() {
            if amend {
                // Refuses to overwrite commits others pushed meanwhile. The
                // setting covers those already fetched; old gits ignore it.
                println!("$ git push --force-with-lease origin HEAD");
                push_forced = true;
                if let Err(e) = git_step(&dir, AMEND_PUSH_ARGS) {
                    failed_step = Some(format!(
                        "commit amended, but the remote has changed or refused the push: {e}"
                    ));
                }
            } else {
                println!("$ git push origin HEAD");
                if let Err(push_error) = git_step(&dir, &["push", "origin", "HEAD"]) {
                    println!("git push failed, pulling with --rebase and retrying...");
                    println!("$ git pull --rebase");
                    if let Err(e) = git_step(&dir, &["pull", "--rebase"]) {
                        failed_step = Some(format!(
                            "git push failed: {push_error}; pull --rebase failed (resolve conflicts manually): {e}"
                        ));
                    } else {
                        println!("$ git push origin HEAD");
                        if let Err(e) = git_step(&dir, &["push", "origin", "HEAD"]) {
                            failed_step = Some(format!("git push failed: {e}"));
                        }
                    }
                }
            }
        }

        let mut tag_requested = false;
        if failed_step.is_none() {
            println!(
                "\nPress any key to return to shell buddy, or press 't' to create+push a tag..."
            );
            let _ = io::stdout().flush();
            enable_raw_mode()?;
            loop {
                if let Event::Key(key) = event::read()? {
                    tag_requested = matches!(key.code, KeyCode::Char('t') | KeyCode::Char('T'));
                    break;
                }
            }
            disable_raw_mode()?;
        } else {
            println!("\nPress any key to return to shell buddy...");
            let _ = io::stdout().flush();
            enable_raw_mode()?;
            loop {
                if let Event::Key(_) = event::read()? {
                    break;
                }
            }
            disable_raw_mode()?;
        }

        drop(_tui);

        if let Some(step) = failed_step {
            self.set_status(step);
        } else if push_forced {
            self.set_status("amended commit pushed");
            if tag_requested {
                let prefill = self
                    .latest_git_tag()
                    .unwrap_or_else(|| "v0.1.0".to_string());
                self.begin_input_edit(AppMode::GitTagInput, prefill);
                self.set_status("edit tag and press Enter to create+push (Esc=cancel)");
            }
        } else {
            self.set_status("commit pushed");
            if tag_requested {
                let prefill = self
                    .latest_git_tag()
                    .unwrap_or_else(|| "v0.1.0".to_string());
                self.begin_input_edit(AppMode::GitTagInput, prefill);
                self.set_status("edit tag and press Enter to create+push (Esc=cancel)");
            }
        }

        self.refresh_active_panel_entries_or_status();
        self.sync_inactive_panel_if_same_dir();
        self.git.info_cache = None;
        self.request_git_info_for_current_dir_once();
        Ok(())
    }

    pub(crate) fn run_git_tag_and_push(&mut self, tag: &str) -> io::Result<()> {
        let dir = self.active_panel_dir();
        let _tui = tui::suspend(ResumeMode::Plain)?;

        let mut failed_step: Option<String> = None;

        println!("$ git tag {}", tag);
        if let Err(e) = git_step(&dir, &["tag", tag]) {
            failed_step = Some(format!("git tag failed: {e}"));
        }

        if failed_step.is_none() {
            println!("$ git push origin {}", tag);
            if let Err(e) = git_step(&dir, &["push", "origin", tag]) {
                failed_step = Some(format!("git push tag failed: {e}"));
            }
        }

        println!("\nPress Enter to return to shell buddy...");
        let _ = io::stdout().flush();
        let mut line = String::new();
        let _ = io::stdin().read_line(&mut line);

        drop(_tui);
        execute!(io::stdout(), TermClear(ClearType::All), MoveTo(0, 0))?;

        if let Some(step) = failed_step {
            self.set_status(step);
        } else {
            self.set_status(format!("tag pushed: {}", tag));
        }

        self.refresh_active_panel_entries_or_status();
        self.sync_inactive_panel_if_same_dir();
        self.git.info_cache = None;
        self.request_git_info_for_current_dir_once();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::git_failure_reason;
    use crate::App;
    use crate::util::command::CommandBuilder;

    #[test]
    fn amend_push_keeps_commits_of_others() {
        let tmp = tempfile::tempdir().unwrap();
        let git = |dir: &str, args: &[&str]| {
            let mut all = vec!["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
            all.extend(["-c", "commit.gpgsign=false"]);
            all.extend(args);
            let dir = tmp.path().join(dir);
            CommandBuilder::git_command(&dir, &all)
                .unwrap()
                .status
                .success()
        };
        let commit = |dir: &str, args: &[&str]| {
            assert!(git(
                dir,
                &[&["commit", "-q", "--allow-empty", "-m", "x"], args].concat()
            ));
        };
        assert!(git(".", &["init", "-q", "--bare", "-b", "main", "remote"]));
        assert!(git(".", &["clone", "-q", "remote", "mine"]));
        commit("mine", &[]);
        // Also for a branch the remote doesn't have yet.
        assert!(git("mine", super::AMEND_PUSH_ARGS));
        commit("mine", &["--amend"]);
        assert!(git("mine", super::AMEND_PUSH_ARGS));

        assert!(git(".", &["clone", "-q", "remote", "other"]));
        commit("other", &[]);
        assert!(git("other", &["push", "-q", "origin", "HEAD"]));
        commit("mine", &["--amend"]);
        assert!(!git("mine", super::AMEND_PUSH_ARGS));
        // Having fetched the other commit doesn't mean it may go.
        assert!(git("mine", &["fetch", "-q"]));
        assert!(!git("mine", super::AMEND_PUSH_ARGS));
    }

    #[test]
    fn commit_message_keeps_its_layout() {
        let parse = App::parse_git_commit_message;
        assert_eq!(
            parse("Fix  it\n\n  - a\n  - b\n"),
            ("Fix  it\n\n  - a\n  - b".to_string(), false)
        );
        assert_eq!(parse("--amend Fix it"), ("Fix it".to_string(), true));
        assert_eq!(
            parse("Fix it --amend\n\nwhy"),
            ("Fix it\n\nwhy".to_string(), true)
        );
        assert_eq!(parse(" --amend "), (String::new(), true));
    }

    #[test]
    fn git_info_runs_no_commands_of_the_repository() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("repo");
        std::fs::create_dir(&dir).unwrap();
        let ran = tmp.path().join("ran");
        let git = |args: &[&str]| {
            let out = CommandBuilder::git_command(&dir, args).unwrap();
            assert!(out.status.success(), "{args:?}");
        };
        git(&["init", "-q"]);
        std::fs::write(dir.join("a"), "x").unwrap();
        std::fs::write(dir.join(".gitattributes"), "a filter=evil\n").unwrap();
        git(&["add", "."]);
        let command = format!("touch '{}'; cat", ran.display());
        git(&["config", "core.fsmonitor", &command]);
        git(&["config", "filter.evil.clean", &command]);
        git(&["config", "filter.evil.required", "true"]);
        // Same size, other time: git has to compare the contents.
        let file = std::fs::File::options()
            .write(true)
            .open(dir.join("a"))
            .unwrap();
        file.set_modified(std::time::SystemTime::UNIX_EPOCH)
            .unwrap();
        assert!(App::get_git_info(&dir).is_some());
        assert!(!ran.exists());
        // The setup does run them when git is asked directly.
        git(&["status"]);
        assert!(ran.exists());
    }

    #[test]
    fn git_info_before_first_commit_and_after_touch() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let git = |args: &[&str]| {
            let out = CommandBuilder::git_command(&dir, args).unwrap();
            assert!(out.status.success(), "{args:?}");
        };
        let dirty = || App::get_git_info(&dir).map(|(_, dirty, _)| dirty);
        git(&["init", "-q"]);
        assert_eq!(dirty(), Some(false));
        let file = dir.join("a");
        std::fs::write(&file, "x").unwrap();
        assert_eq!(dirty(), Some(true));
        git(&["add", "a"]);
        assert_eq!(dirty(), Some(true));
        git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "i",
        ]);
        assert_eq!(dirty(), Some(false));
        let old = std::time::SystemTime::UNIX_EPOCH;
        let touched = std::fs::File::options().write(true).open(&file).unwrap();
        touched.set_modified(old).unwrap();
        assert_eq!(dirty(), Some(false));
        std::fs::write(&file, "y").unwrap();
        assert_eq!(dirty(), Some(true));
    }

    #[test]
    fn git_failure_reason_picks_the_cause() {
        let push = "To /srv/r.git\n ! [rejected]  HEAD -> master (fetch first)\n\
                    error: failed to push some refs\nhint: Updates were rejected\n";
        assert_eq!(
            git_failure_reason("", push),
            "! [rejected]  HEAD -> master (fetch first)"
        );
        assert_eq!(
            git_failure_reason("", "warning: x\nfatal: no remote\n"),
            "fatal: no remote"
        );
        assert_eq!(
            git_failure_reason("checked\n", "\nlint failed\n"),
            "lint failed"
        );
        assert_eq!(
            git_failure_reason("On branch master\nnothing to commit\n", ""),
            "nothing to commit"
        );
        assert_eq!(git_failure_reason("", ""), "no reason given");
    }
}
