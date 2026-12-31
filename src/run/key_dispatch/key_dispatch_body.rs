use super::*;
use crate::app_item_menu::ItemCommand;
use crate::app_plugin_dialog::DialogKey;
use crate::ui::theme;
use crate::util::list::{cursor_down, cursor_up};
use crate::util::tui::{self, ResumeMode};

/// Shared editing keys for every single-line text-input mode: cursor movement,
/// deletion, and plain character insertion. Ctrl/Alt chords are not consumed,
/// leaving them to each mode's specific bindings (Ctrl+G, Ctrl+V, ...).
/// Returns true if the key was consumed.
fn handle_text_input_key(app: &mut App, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Backspace => app.input_backspace(),
        KeyCode::Delete => app.input_delete(),
        KeyCode::Left => app.input_move_left(),
        KeyCode::Right => app.input_move_right(),
        KeyCode::Home => app.input_move_home(),
        KeyCode::End => app.input_move_end(),
        KeyCode::Char(c)
            if !key.modifiers.contains(KeyModifiers::CONTROL)
                && !key.modifiers.contains(KeyModifiers::ALT) =>
        {
            app.input_insert_char(c)
        }
        _ => return false,
    }
    true
}

pub(crate) fn handle_app_key_event_body(
    terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    app: &mut App,
    key: KeyEvent,
    deferred: &mut VecDeque<Event>,
) -> io::Result<KeyDispatchOutcome> {
    // F1 toggles the tabbed overlay: pressing it again on any of its screens
    // closes it (unless a key-binding capture is waiting for input).
    if key.code == KeyCode::F(1)
        && matches!(
            app.mode,
            AppMode::Help
                | AppMode::InternalSearch
                | AppMode::Bookmarks
                | AppMode::SshPicker
                | AppMode::SortMenu
                | AppMode::Integrations
                | AppMode::Themes
                | AppMode::Settings
                | AppMode::Shortcuts
                | AppMode::Plugins
        )
        && !app.shortcuts_panel.capture
        && !app.plugins_panel.key_capture
    {
        app.close_tabbed_overlay();
        return Ok(KeyDispatchOutcome::ContinueLoop);
    }
    let Some(key) = app.dialog_button_key(key) else {
        return Ok(KeyDispatchOutcome::Ok);
    };
    match app.mode {
        AppMode::Browsing => return handle_browsing_key(terminal, app, key, deferred),
        AppMode::PathEditing => match key.code {
            KeyCode::Enter | KeyCode::Tab => {
                app.apply_path_input();
            }
            KeyCode::Esc => {
                let had_filter = app.left.folder_filter.take().is_some();
                if had_filter && app.refresh_entries_or_status() {
                    app.set_status("path filter cleared");
                }
                app.clear_input_edit();
                app.mode = AppMode::Browsing;
            }
            _ => {
                handle_text_input_key(app, key);
            }
        },
        AppMode::FolderFilter => match key.code {
            KeyCode::Esc => app.clear_folder_filter(),
            // Leave the box focused but keep it visible + filter applied, so the
            // filtered list can be navigated. Up at the top row re-enters the box.
            KeyCode::Down | KeyCode::Enter => app.mode = AppMode::Browsing,
            _ => {
                let edited = matches!(
                    key.code,
                    KeyCode::Backspace | KeyCode::Delete | KeyCode::Char(_)
                );
                if handle_text_input_key(app, key) && edited {
                    app.apply_folder_filter_live();
                }
            }
        },
        AppMode::DbPreview => match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                app.close_sqlite_preview();
            }
            KeyCode::Left => {
                app.switch_sqlite_preview_table(-1);
            }
            KeyCode::Right => {
                app.switch_sqlite_preview_table(1);
            }
            KeyCode::Home if !app.db_preview.tables.is_empty() => {
                app.db_preview.selected = 0;
                app.refresh_sqlite_preview_rows();
            }
            KeyCode::End if !app.db_preview.tables.is_empty() => {
                app.db_preview.selected = app.db_preview.tables.len() - 1;
                app.refresh_sqlite_preview_rows();
            }
            _ => {}
        },
        AppMode::CommandInput => match key.code {
            KeyCode::Enter => {
                let command = app.input_buffer.clone();
                app.clear_input_edit();
                app.mode = AppMode::Browsing;
                // Input starting with ':' runs a plugin's entry() instead of
                // a shell command (e.g. `:touch-notify`).
                if let Some(name) = command.trim().strip_prefix(':') {
                    let Some(mut args) = crate::util::command::split_shell_words(name) else {
                        app.set_status("missing closing quote");
                        return Ok(KeyDispatchOutcome::Ok);
                    };
                    if args.is_empty() {
                        app.set_status("which plugin? type its name after the ':'");
                        return Ok(KeyDispatchOutcome::Ok);
                    }
                    let id = args.remove(0);
                    return run_plugin_entry(terminal, app, &id, args);
                }
                app.run_shell_command_and_wait_key(&command)?;
                terminal.clear()?;
            }
            KeyCode::Esc => {
                app.clear_input_edit();
                app.mode = AppMode::Browsing;
                app.set_status("command cancelled");
            }
            _ => {
                handle_text_input_key(app, key);
            }
        },
        AppMode::DownloadInput | AppMode::DownloadNaming => match key.code {
            KeyCode::Enter => {
                if app.mode == AppMode::DownloadInput {
                    app.submit_download_input();
                } else {
                    app.submit_download_name();
                }
            }
            KeyCode::Esc => {
                app.transfer.download_pending_url = None;
                app.transfer.download_pending_name = None;
                app.transfer.download_resume_input = None;
                app.clear_input_edit();
                app.mode = AppMode::Browsing;
                app.set_status("download cancelled");
            }
            KeyCode::Char('v') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                app.paste_clipboard_at_input_cursor();
            }
            _ => {
                handle_text_input_key(app, key);
            }
        },
        AppMode::GitCommitMessage => match key.code {
            KeyCode::Enter => {
                let raw = app.input_buffer.clone();
                let (commit_message, amend) = App::parse_git_commit_message(&raw);
                if commit_message.is_empty() {
                    app.set_status("commit message cannot be empty");
                } else {
                    app.clear_input_edit();
                    app.mode = AppMode::Browsing;
                    app.run_git_commit_and_push(&commit_message, amend)?;
                    terminal.clear()?;
                }
            }
            KeyCode::Esc => {
                app.clear_input_edit();
                app.mode = AppMode::Browsing;
                app.set_status("git commit cancelled");
                terminal.clear()?;
            }
            KeyCode::Char('g') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                app.request_commit_message();
            }
            _ => {
                handle_text_input_key(app, key);
            }
        },
        AppMode::GitTagInput => match key.code {
            KeyCode::Enter => {
                let tag = app.input_buffer.trim().to_string();
                if tag.is_empty() {
                    app.set_status("tag cannot be empty");
                } else {
                    app.clear_input_edit();
                    app.mode = AppMode::Browsing;
                    app.run_git_tag_and_push(&tag)?;
                    terminal.clear()?;
                }
            }
            KeyCode::Esc => {
                app.clear_input_edit();
                app.mode = AppMode::Browsing;
                app.set_status("tag creation cancelled");
                terminal.clear()?;
            }
            _ => {
                handle_text_input_key(app, key);
            }
        },
        AppMode::NoteEditing => match key.code {
            KeyCode::Enter => {
                app.commit_note_edit();
            }
            KeyCode::Esc => {
                app.notes.edit_targets.clear();
                app.clear_input_edit();
                app.mode = AppMode::Browsing;
            }
            _ => {
                handle_text_input_key(app, key);
            }
        },
        AppMode::InternalSearch => return handle_internal_search_key(app, key),
        AppMode::Renaming => match key.code {
            KeyCode::Enter => {
                if app.input_buffer.is_empty() {
                    app.set_status("name cannot be empty");
                    return Ok(KeyDispatchOutcome::ContinueLoop);
                }
                app.clear_status();
                let mut renamed = None;
                if let Some(old_path) = app.transfer.rename_target.as_ref().map(|t| t.path.clone())
                {
                    // The item may sit in an expanded subfolder: keep it there.
                    let new_path = old_path.with_file_name("").join(&app.input_buffer);
                    match crate::util::fsops::rename_noreplace(&old_path, &new_path) {
                        Ok(()) => {
                            app.follow_moved_in_clipboard(&old_path, &new_path);
                            if let Err(e) = app.carry_note(&old_path, &new_path) {
                                app.set_status(format!("renamed, but its note was not kept: {e}"));
                            }
                            renamed = Some(new_path);
                        }
                        // Keep the dialog open so the name can be corrected.
                        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                            app.set_status("target exists: choose another name");
                            return Ok(KeyDispatchOutcome::ContinueLoop);
                        }
                        Err(e) => app.set_status(format!("rename failed: {}", e)),
                    }
                }
                app.transfer.rename_target = None;
                app.clear_input_edit();
                app.mode = AppMode::Browsing;
                app.refresh_active_panel_entries_or_status();
                if let Some(path) = renamed {
                    app.select_active_entry_path(&path);
                }
                app.sync_inactive_panel_if_same_dir();
            }
            KeyCode::Esc => {
                app.clear_input_edit();
                app.mode = AppMode::Browsing;
            }
            _ => {
                handle_text_input_key(app, key);
            }
        },
        AppMode::PasteRenaming => match key.code {
            KeyCode::Enter => {
                let new_name = app.input_buffer.trim().to_string();
                if new_name.is_empty() {
                    app.set_status("name cannot be empty");
                } else if let Some(src) = app.transfer.paste_current_src.clone() {
                    let target_dir = app
                        .transfer
                        .paste_target_dir
                        .as_ref()
                        .cloned()
                        .unwrap_or_else(|| app.left.dir.clone());
                    let dest = target_dir.join(&new_name);
                    if fs::symlink_metadata(&dest).is_ok() {
                        app.set_status("target still exists: choose another name");
                    } else {
                        app.transfer.paste_current_src = None;
                        app.transfer.paste_conflict = None;
                        app.clear_input_edit();
                        app.mode = AppMode::Browsing;
                        if !app.start_transfer_item(src, dest, new_name) {
                            app.advance_paste_queue();
                            return Ok(KeyDispatchOutcome::ContinueLoop);
                        }
                    }
                } else {
                    app.mode = AppMode::Browsing;
                }
            }
            KeyCode::Esc => {
                app.leave_paste_name();
            }
            _ => {
                handle_text_input_key(app, key);
            }
        },
        AppMode::NewFile | AppMode::NewFolder => match key.code {
            KeyCode::Enter => {
                if key.modifiers.contains(KeyModifiers::SHIFT)
                    || key.modifiers.contains(KeyModifiers::ALT)
                {
                    app.input_insert_char('\n');
                } else {
                    let default_is_dir = app.mode == AppMode::NewFolder;
                    app.create_entries_from_input(default_is_dir);
                }
            }

            KeyCode::Esc => {
                app.clear_input_edit();
                app.mode = AppMode::Browsing;
            }
            _ => {
                handle_text_input_key(app, key);
            }
        },
        AppMode::ArchiveCreate => match key.code {
            KeyCode::Enter => {
                app.create_archive_from_input();
            }
            KeyCode::Esc => {
                app.archive.create_targets.clear();
                app.clear_input_edit();
                app.mode = AppMode::Browsing;
                app.set_status("archive creation cancelled");
            }
            _ => {
                handle_text_input_key(app, key);
            }
        },
        AppMode::Help => match key.code {
            KeyCode::Esc | KeyCode::Char('h') | KeyCode::Char('q') => {
                app.mode = AppMode::Browsing;
            }
            KeyCode::BackTab => app.cycle_panel_tab(false),
            KeyCode::Up => {
                app.help.scroll_offset = app.help.scroll_offset.saturating_sub(1);
            }
            KeyCode::Down => {
                app.help.scroll_offset = (app.help.scroll_offset + 1).min(app.help.max_offset);
            }
            KeyCode::PageUp => {
                app.help.scroll_offset = app.help.scroll_offset.saturating_sub(10);
            }
            KeyCode::PageDown => {
                app.help.scroll_offset = (app.help.scroll_offset + 10).min(app.help.max_offset);
            }
            KeyCode::Home => {
                app.help.scroll_offset = 0;
            }
            KeyCode::End => {
                app.help.scroll_offset = app.help.max_offset;
            }
            KeyCode::Tab => app.cycle_panel_tab(true),
            KeyCode::Char('c') => {
                let config_path = std::env::var("XDG_CONFIG_HOME")
                    .ok()
                    .filter(|s| !s.is_empty())
                    .map(std::path::PathBuf::from)
                    .or_else(|| {
                        std::env::var("HOME")
                            .ok()
                            .map(|h| std::path::PathBuf::from(h).join(".config"))
                    })
                    .unwrap_or_else(|| std::path::PathBuf::from(".config"))
                    .join("sb")
                    .join("config");
                app.mode = AppMode::Browsing;
                {
                    let _tui = tui::suspend_showing_cursor(ResumeMode::Plain)?;
                    if let Err(msg) = crate::util::command::run_interactive(
                        crate::util::command::editor().arg(&config_path),
                    ) {
                        app.set_status(msg);
                    }
                }
                terminal.clear()?;
            }
            _ => {}
        },
        AppMode::Integrations => {
            // While the search bar is focused, printable keys edit the filter.
            if app.integration.search_active {
                match key.code {
                    KeyCode::Esc => {
                        app.reset_integration_search();
                        app.refresh_integration_rows_cache();
                        return Ok(KeyDispatchOutcome::ContinueLoop);
                    }
                    KeyCode::Backspace => {
                        app.integration.search_query.pop();
                        app.integration.selected = 0;
                        app.refresh_integration_rows_cache();
                        return Ok(KeyDispatchOutcome::ContinueLoop);
                    }
                    // Space toggles the selected integration even while the
                    // search bar is focused; integration names never contain
                    // spaces, so this is safe to fall through to the handler below.
                    KeyCode::Char(c)
                        if c != ' '
                            && !key.modifiers.contains(KeyModifiers::CONTROL)
                            && !key.modifiers.contains(KeyModifiers::ALT) =>
                    {
                        app.integration.search_query.push(c);
                        app.integration.selected = 0;
                        app.refresh_integration_rows_cache();
                        return Ok(KeyDispatchOutcome::ContinueLoop);
                    }
                    _ => {}
                }
            }
            match key.code {
                KeyCode::Esc | KeyCode::Char('I') | KeyCode::Char('q') => {
                    app.reset_integration_search();
                    app.mode = AppMode::Browsing;
                }
                KeyCode::Char('/') => {
                    app.integration.search_active = true;
                }
                KeyCode::BackTab => app.cycle_panel_tab(false),
                KeyCode::Left => {
                    app.cycle_panel_subtab(false);
                }
                KeyCode::Right => {
                    app.cycle_panel_subtab(true);
                }
                KeyCode::Up => {
                    cursor_up(&mut app.integration.selected);
                }
                KeyCode::Down => {
                    cursor_down(
                        &mut app.integration.selected,
                        app.integration.rows_cache.len(),
                    );
                }
                KeyCode::Char(' ') => {
                    let row = app
                        .integration
                        .rows_cache
                        .get(app.integration.selected)
                        .cloned();
                    if let Some(row) = row {
                        if row.key == "__all_optional__" {
                            let all_on = app.all_optional_integrations_enabled();
                            app.set_all_optional_integrations(!all_on);
                        } else {
                            let (available, partially_supported, _) =
                                App::integration_support_and_detail(&row.key);
                            if !available && !partially_supported {
                                app.set_status(format!(
                                    "{} is missing and cannot be toggled",
                                    row.key
                                ));
                                app.refresh_integration_rows_cache();
                                return Ok(KeyDispatchOutcome::ContinueLoop);
                            }
                            let current = app.integration_enabled(&row.key);
                            app.set_integration_enabled(&row.key, !current);
                        }
                    }
                    app.refresh_integration_rows_cache();
                }
                KeyCode::Enter => {
                    app.begin_integration_install_prompt_for_selected();
                }
                KeyCode::Tab => app.cycle_panel_tab(true),
                _ => {}
            }
        }
        AppMode::Themes => match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                app.mode = AppMode::Browsing;
            }
            KeyCode::BackTab => app.cycle_panel_tab(false),
            KeyCode::Tab => app.cycle_panel_tab(true),
            KeyCode::Left => {
                app.cycle_panel_subtab(false);
            }
            KeyCode::Right => {
                app.cycle_panel_subtab(true);
            }
            KeyCode::Up => app.themes.focus_up(),
            KeyCode::Down => app.themes.focus_down(theme::themes().len()),
            KeyCode::Enter | KeyCode::Char(' ') => match app.themes.toggle_focus {
                Some(0) => app.toggle_nerd_font(),
                Some(1) => app.cycle_filename_color_mode(),
                Some(2) => app.toggle_disable_clock(),
                Some(3) => app.toggle_hide_notes(),
                Some(4) => app.cycle_background(),
                _ => app.apply_selected_theme(),
            },
            _ => {}
        },
        AppMode::SortMenu => match key.code {
            KeyCode::BackTab => app.cycle_panel_tab(false),
            KeyCode::Tab => app.cycle_panel_tab(true),
            KeyCode::Left => {
                app.cycle_panel_subtab(false);
            }
            KeyCode::Right => {
                app.cycle_panel_subtab(true);
            }
            KeyCode::Esc | KeyCode::Char('q') => {
                app.mode = AppMode::Browsing;
            }
            KeyCode::Up => {
                cursor_up(&mut app.sort_menu_selected);
            }
            KeyCode::Down => {
                cursor_down(&mut app.sort_menu_selected, App::sort_mode_options().len());
            }
            KeyCode::Enter => {
                app.commit_sort_menu_choice();
            }
            _ => {}
        },
        AppMode::Settings => match key.code {
            KeyCode::Esc => {
                app.maybe_check_api_key();
                app.mode = AppMode::Browsing;
            }
            KeyCode::BackTab => app.cycle_panel_tab(false),
            KeyCode::Tab => app.cycle_panel_tab(true),
            KeyCode::Up => {
                let was_key = app.settings_selected == 2;
                cursor_up(&mut app.settings_selected);
                if was_key && app.settings_selected != 2 {
                    app.maybe_check_api_key();
                }
            }
            KeyCode::Down => {
                let was_key = app.settings_selected == 2;
                cursor_down(&mut app.settings_selected, 4);
                if was_key && app.settings_selected != 2 {
                    app.maybe_check_api_key();
                }
            }
            KeyCode::Left => {
                if app.settings_selected == 0 {
                    app.settings_cycle_provider(false);
                }
            }
            KeyCode::Right => {
                if app.settings_selected == 0 {
                    app.settings_cycle_provider(true);
                }
            }
            KeyCode::Enter | KeyCode::Char(' ') if app.settings_selected == 0 => {
                app.settings_cycle_provider(true);
            }
            KeyCode::Enter | KeyCode::Char(' ') if app.settings_selected == 3 => {
                app.settings_toggle_auto_commit();
            }
            KeyCode::Backspace => app.settings_input_backspace(),
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                app.settings_input_char(c)
            }
            _ => {}
        },
        AppMode::Shortcuts => {
            // While capturing, every key is a rebind attempt except Esc.
            if app.shortcuts_panel.capture {
                match key.code {
                    KeyCode::Esc => {
                        app.shortcuts_panel.capture = false;
                        app.set_status("rebind cancelled");
                    }
                    _ => app.apply_shortcut_capture(key),
                }
            } else {
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => {
                        app.mode = AppMode::Browsing;
                    }
                    KeyCode::BackTab => app.cycle_panel_tab(false),
                    KeyCode::Tab => app.cycle_panel_tab(true),
                    KeyCode::Up => {
                        cursor_up(&mut app.shortcuts_panel.selected);
                    }
                    KeyCode::Down => {
                        cursor_down(
                            &mut app.shortcuts_panel.selected,
                            crate::util::keymap::ACTIONS.len(),
                        );
                    }
                    KeyCode::PageUp => {
                        app.shortcuts_panel.selected =
                            app.shortcuts_panel.selected.saturating_sub(10);
                    }
                    KeyCode::PageDown => {
                        let max = crate::util::keymap::ACTIONS.len().saturating_sub(1);
                        app.shortcuts_panel.selected = (app.shortcuts_panel.selected + 10).min(max);
                    }
                    KeyCode::Home => {
                        app.shortcuts_panel.selected = 0;
                    }
                    KeyCode::End => {
                        app.shortcuts_panel.selected =
                            crate::util::keymap::ACTIONS.len().saturating_sub(1);
                    }
                    KeyCode::Enter | KeyCode::Char(' ') => {
                        app.shortcuts_panel.capture = true;
                    }
                    KeyCode::Backspace | KeyCode::Delete => {
                        app.reset_selected_shortcut();
                    }
                    _ => {}
                }
            }
        }
        AppMode::Plugins => {
            // While capturing, every key is a bind attempt except Esc.
            if app.plugins_panel.key_capture {
                match key.code {
                    KeyCode::Esc => {
                        app.plugins_panel.key_capture = false;
                        app.set_status("bind cancelled");
                    }
                    _ => app.apply_plugin_key_capture(key),
                }
            } else {
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => {
                        app.mode = AppMode::Browsing;
                    }
                    KeyCode::BackTab => app.cycle_panel_tab(false),
                    KeyCode::Tab => app.cycle_panel_tab(true),
                    KeyCode::Left => {
                        app.cycle_panel_subtab(false);
                    }
                    KeyCode::Right => {
                        app.cycle_panel_subtab(true);
                    }
                    KeyCode::Up => {
                        cursor_up(&mut app.plugins_panel.selected);
                    }
                    KeyCode::Down => {
                        let rows = app.plugin_command_ids().len();
                        cursor_down(&mut app.plugins_panel.selected, rows);
                    }
                    KeyCode::Home => {
                        app.plugins_panel.selected = 0;
                    }
                    KeyCode::End => {
                        app.plugins_panel.selected =
                            app.plugin_command_ids().len().saturating_sub(1);
                    }
                    KeyCode::Enter => {
                        if let Some(name) = app.selected_plugin_command() {
                            app.mode = AppMode::Browsing;
                            return run_plugin_entry(terminal, app, &name, Vec::new());
                        }
                    }
                    KeyCode::Char(' ') => {
                        app.toggle_selected_plugin();
                    }
                    KeyCode::Char('b') => {
                        app.start_plugin_key_capture();
                    }
                    KeyCode::Char('r') => {
                        app.reload_plugins();
                    }
                    KeyCode::Backspace | KeyCode::Delete => {
                        app.reset_selected_plugin_key();
                    }
                    _ => {}
                }
            }
        }
        AppMode::SshPicker => return handle_ssh_picker_key(terminal, app, key),
        AppMode::Bookmarks => match key.code {
            KeyCode::Esc | KeyCode::Char('b') | KeyCode::Char('q') => {
                app.mode = AppMode::Browsing;
            }
            KeyCode::BackTab => app.cycle_panel_tab(false),
            KeyCode::Tab => app.cycle_panel_tab(true),
            KeyCode::Up => {
                cursor_up(&mut app.bookmarks.selected);
            }
            KeyCode::Down => {
                let len = app.bookmarks().len();
                cursor_down(&mut app.bookmarks.selected, len);
            }
            KeyCode::Enter | KeyCode::Right => {
                let idx = app.bookmarks.selected;
                let target = app.bookmarks().get(idx).and_then(|(_, p)| p.clone());
                if let Some(path) = target {
                    app.try_enter_dir_on_active_panel(path);
                    app.mode = AppMode::Browsing;
                } else {
                    let current = app.active_panel_dir().to_string_lossy().to_string();
                    app.bookmarks.edit_idx = idx;
                    app.begin_input_edit(AppMode::BookmarkEditing, current);
                }
            }
            KeyCode::Char(c @ '0'..='9') => {
                let idx = (c as u8 - b'0') as usize;
                let target = app.bookmarks().get(idx).and_then(|(_, p)| p.clone());
                if let Some(path) = target {
                    app.try_enter_dir_on_active_panel(path);
                }
                app.mode = AppMode::Browsing;
            }
            KeyCode::Char('d') => {
                let idx = app.bookmarks.selected;
                if app
                    .bookmarks()
                    .get(idx)
                    .map(|(_, p)| p.is_some())
                    .unwrap_or(false)
                {
                    app.bookmarks.delete_idx = idx;
                    app.mode = AppMode::ConfirmDeleteBookmark;
                }
            }
            _ => {}
        },
        AppMode::BookmarkEditing => match key.code {
            KeyCode::Enter => {
                let path = app.input_buffer.trim().to_string();
                if !path.is_empty() {
                    let idx = app.bookmarks.edit_idx;
                    let result = crate::util::config::SbPersistConfig::update(|cfg| {
                        cfg.bookmarks.insert(idx as u8, path);
                    });
                    if let Err(e) = result {
                        app.set_status(format!("failed to save bookmarks: {}", e));
                    }
                    app.refresh_bookmarks_cache();
                }
                app.clear_input_edit();
                app.mode = AppMode::Bookmarks;
            }
            KeyCode::Esc => {
                app.clear_input_edit();
                app.mode = AppMode::Bookmarks;
            }
            _ => {
                handle_text_input_key(app, key);
            }
        },
        AppMode::ConfirmDelete => {
            app.handle_confirm_delete_key(key);
        }
        AppMode::Organize => {
            app.handle_organize_key(key);
        }
        AppMode::ConfirmQuit => {
            if app.handle_confirm_quit_key(key.code) {
                return Ok(KeyDispatchOutcome::Quit);
            }
        }
        AppMode::PluginDialog => match app.plugin_dialog_key(key) {
            DialogKey::Answer {
                token,
                plugin,
                answer,
            } => {
                let result = app.plugins.answer(token, answer);
                finish_plugin_step(terminal, app, &plugin, result, false)?;
            }
            DialogKey::Text => {
                handle_text_input_key(app, key);
            }
            DialogKey::Ignored => {}
        },
        AppMode::ItemMenu => match app.item_menu_key(key) {
            Some(ItemCommand::Key(code)) => {
                let key = KeyEvent::new(code, KeyModifiers::NONE);
                return handle_browsing_key(terminal, app, key, deferred);
            }
            Some(ItemCommand::Action(action)) => return dispatch_action(terminal, app, action),
            None => {}
        },
        AppMode::PasteConflict => {
            app.handle_paste_conflict_key(key.code);
        }
        AppMode::ConfirmExtract => {
            app.handle_confirm_extract_key(key);
        }
        AppMode::ConfirmDeleteBookmark => {
            app.handle_confirm_delete_bookmark_key(key);
        }
        AppMode::ConfirmDownloadOverwrite => match key.code {
            KeyCode::Char('y') => {
                if let (Some(url), Some(file_name)) = (
                    app.transfer.download_pending_url.clone(),
                    app.transfer.download_pending_name.clone(),
                ) {
                    app.start_download_job(url, file_name);
                } else {
                    app.mode = AppMode::Browsing;
                    app.set_status("download cancelled");
                }
            }
            KeyCode::Esc | KeyCode::Char('n') => {
                app.cancel_download_overwrite();
            }
            _ => {}
        },
        AppMode::ConfirmIntegrationInstall => {
            if app.handle_confirm_integration_install_key(key)? {
                terminal.clear()?;
            }
        }
    }

    Ok(KeyDispatchOutcome::Ok)
}
