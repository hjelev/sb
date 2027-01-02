use super::*;
pub(crate) fn handle_ssh_picker_key(
    terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    app: &mut App,
    key: KeyEvent,
) -> io::Result<KeyDispatchOutcome> {
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => app.close_tabbed_overlay(),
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
            if let Some(entry) = app.remote.entries.get(app.remote.picker_selection).cloned()
                && app.open_remote_entry(&entry)
            {
                terminal.clear()?;
            }
        }
        KeyCode::Char('u') | KeyCode::Delete => {
            if let Some(entry) = app.remote.entries.get(app.remote.picker_selection).cloned() {
                match entry {
                    entry @ (RemoteEntry::Ssh(_) | RemoteEntry::Rclone { .. }) => {
                        let alias = entry.alias();
                        let done = if app.is_remote_connecting(&entry) {
                            "stopped connecting to"
                        } else {
                            "unmounted"
                        };
                        match app.unmount_remote(&entry) {
                            Ok(()) => app.set_status(format!("{done} {alias}")),
                            Err(e) => app.set_status(format!("unmount failed for {alias}: {e}")),
                        }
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
