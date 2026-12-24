use super::*;
use crate::util::tui::{self, ResumeMode};

/// The mount tool explains a failure on the plain screen, which resuming the
/// TUI wipes; wait for Enter so it can be read. (Its stderr isn't captured:
/// that could hide passphrase and security-key prompts.)
fn hold_screen_on_error(result: &io::Result<()>) {
    if let Err(e) = result {
        println!("\n{e}\nPress Enter to return to shell buddy...");
        let _ = io::stdin().read_line(&mut String::new());
    }
}

fn unmount_remote(app: &mut App, alias: &str) {
    match app.unmount_ssh_mount_by_alias(alias) {
        Ok(()) => app.set_status(format!("unmounted {alias}")),
        Err(e) => app.set_status(format!("unmount failed for {alias}: {e}")),
    }
}

pub(crate) fn handle_ssh_picker_key(
    terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    app: &mut App,
    key: KeyEvent,
) -> io::Result<KeyDispatchOutcome> {
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => {
            app.mode = AppMode::Browsing;
        }
        KeyCode::BackTab => app.cycle_panel_tab(false),
        KeyCode::Tab => app.cycle_panel_tab(true),
        KeyCode::Up => {
            if app.remote.picker_selection > 0 {
                app.remote.picker_selection -= 1;
            }
        }
        KeyCode::Down => {
            if !app.remote.entries.is_empty()
                && app.remote.picker_selection < app.remote.entries.len() - 1
            {
                app.remote.picker_selection += 1;
            }
        }
        KeyCode::Enter | KeyCode::Right => {
            if let Some(entry) = app.remote.entries.get(app.remote.picker_selection).cloned() {
                let alias = entry.alias().to_string();
                match entry {
                    RemoteEntry::Ssh(host) => {
                        let already_mounted =
                            app.remote.ssh_mounts.iter().any(|m| m.host_alias == alias);
                        if already_mounted {
                            app.mount_ssh_host(&host)?;
                        } else {
                            let result = {
                                let _tui = tui::suspend(ResumeMode::Plain)?;
                                let result = app.mount_ssh_host(&host);
                                hold_screen_on_error(&result);
                                result
                            };
                            terminal.clear()?;
                            if let Err(e) = result {
                                app.set_status(format!("failed to mount {alias}: {e}"));
                                app.mode = AppMode::Browsing;
                            }
                        }
                    }
                    RemoteEntry::Rclone { name, rtype } => {
                        let already_mounted =
                            app.remote.ssh_mounts.iter().any(|m| m.host_alias == alias);
                        if already_mounted {
                            app.mount_rclone_remote(&name, &rtype)?;
                        } else {
                            let result = {
                                let _tui = tui::suspend(ResumeMode::Plain)?;
                                println!("Connecting to rclone remote: {}…", name);
                                let result = app.mount_rclone_remote(&name, &rtype);
                                hold_screen_on_error(&result);
                                result
                            };
                            terminal.clear()?;
                            if let Err(e) = result {
                                app.set_status(format!(
                                    "failed to mount rclone remote {name}: {e}"
                                ));
                                app.mode = AppMode::Browsing;
                            }
                        }
                    }
                    RemoteEntry::ArchiveMount {
                        mount_path,
                        archive_name,
                    } => {
                        if mount_path.is_dir() {
                            app.mode = AppMode::Browsing;
                            app.try_enter_dir_on_active_panel(mount_path);
                        } else {
                            app.set_status(format!("mount not available: {}", archive_name));
                            app.mode = AppMode::Browsing;
                        }
                    }
                    RemoteEntry::LocalMount {
                        mount_path, name, ..
                    } => {
                        if mount_path.is_dir() {
                            app.mode = AppMode::Browsing;
                            app.try_enter_dir_on_active_panel(mount_path);
                        } else {
                            app.set_status(format!("mount not available: {}", name));
                            app.mode = AppMode::Browsing;
                        }
                    }
                }
            }
        }
        KeyCode::Char('u') | KeyCode::Delete => {
            if let Some(entry) = app.remote.entries.get(app.remote.picker_selection).cloned() {
                match entry {
                    RemoteEntry::Ssh(host) => {
                        unmount_remote(app, &host.alias);
                    }
                    RemoteEntry::Rclone { name, .. } => {
                        unmount_remote(app, &name);
                    }
                    RemoteEntry::ArchiveMount {
                        mount_path,
                        archive_name,
                    } => match app.unmount_archive_mount_by_path(&mount_path) {
                        Ok(()) => app.set_status(format!("unmounted {}", archive_name)),
                        Err(e) => {
                            app.set_status(format!("unmount failed for {}: {}", archive_name, e))
                        }
                    },
                    RemoteEntry::LocalMount { name, .. } => {
                        app.set_status(format!("external mount: {} (unmount outside sb)", name));
                    }
                }

                app.refresh_remote_entries();
            }
        }
        KeyCode::Char('s') | KeyCode::Char('S') => {
            if let Some(entry) = app.remote.entries.get(app.remote.picker_selection).cloned() {
                match entry {
                    RemoteEntry::Ssh(host) => {
                        app.open_ssh_shell_session(&host)?;
                        terminal.clear()?;
                    }
                    _ => {
                        app.set_status("'s' is available only for SSH hosts");
                    }
                }
            }
        }
        _ => {}
    }
    Ok(KeyDispatchOutcome::Ok)
}
