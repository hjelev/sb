//! Whole frames drawn into a test screen, and clicks on what they show.

use super::run_loop_body::{PaneImageStep, draw_frame};
use super::*;
use crate::app_item_menu::ItemCommand;
use crate::app_model::SshHost;
use crate::ui::dialogs::DialogTarget;
use crate::util::keymap::Action;
use crate::{DualPanelSide, PathFilterMode, PathInputFilter, ViewMode};
use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{backend::TestBackend, buffer::Buffer};
use std::path::Path;

const SCREEN: Rect = Rect::new(0, 0, 80, 24);

/// An `App` in `dir`, independent of the settings of whoever runs the tests.
fn app_in(dir: &Path) -> App {
    let mut app = App::with_defaults(dir.to_path_buf());
    app.nerd_font_active = false;
    app.show_icons = true;
    app.no_color = false;
    app.refresh_entries().unwrap();
    app
}

fn dir_with(names: &[&str]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for name in names {
        std::fs::write(dir.path().join(name), "").unwrap();
    }
    dir
}

fn dir_with_100_files() -> tempfile::TempDir {
    let names: Vec<String> = (0..100).map(|i| format!("f{i:03}")).collect();
    dir_with(&names.iter().map(String::as_str).collect::<Vec<_>>())
}

fn show_dual_panel(app: &mut App) {
    app.right.dir = app.left.dir.clone();
    app.view_mode = ViewMode::DualPanel;
    app.refresh_right_panel_entries().unwrap();
}

/// Draw one frame; the screen and the cursor on it.
fn draw(app: &mut App, screen: Rect) -> (Buffer, (u16, u16)) {
    let mut terminal = Terminal::new(TestBackend::new(screen.width, screen.height)).unwrap();
    terminal
        .draw(|f| draw_frame(f, app, "user", "host"))
        .unwrap();
    let cursor = terminal.get_cursor_position().unwrap();
    (terminal.backend().buffer().clone(), (cursor.x, cursor.y))
}

fn row_text(buf: &Buffer, y: u16) -> String {
    let mut out = String::new();
    let mut x = 0;
    while x < buf.area.width {
        let symbol = buf[(x, y)].symbol();
        out.push_str(symbol);
        x += UnicodeWidthStr::width(symbol).max(1) as u16;
    }
    out
}

/// Column and row where `text` starts.
fn find(buf: &Buffer, text: &str) -> Option<(u16, u16)> {
    (0..buf.area.height).find_map(|y| {
        let row = row_text(buf, y);
        let at = row.find(text)?;
        Some((UnicodeWidthStr::width(&row[..at]) as u16, y))
    })
}

fn mouse(app: &mut App, kind: MouseEventKind, column: u16, row: u16) -> Option<KeyEvent> {
    let event = MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    app.handle_mouse_event(event, SCREEN)
}

fn click(app: &mut App, at: (u16, u16)) -> Option<KeyEvent> {
    mouse(app, MouseEventKind::Down(MouseButton::Left), at.0, at.1)
}

fn ssh_hosts(n: usize) -> Vec<RemoteEntry> {
    (0..n)
        .map(|i| {
            RemoteEntry::Ssh(SshHost {
                alias: format!("box{i:02}"),
                hostname: "example.org".into(),
                user: None,
                port: None,
            })
        })
        .collect()
}

#[test]
fn every_mode_draws_in_a_terminal_of_any_size() {
    use AppMode::*;
    let modes = [
        Browsing,
        PathEditing,
        FolderFilter,
        DbPreview,
        CommandInput,
        GitCommitMessage,
        GitTagInput,
        InternalSearch,
        NoteEditing,
        DownloadInput,
        DownloadNaming,
        Renaming,
        PasteRenaming,
        PasteConflict,
        NewFile,
        NewFolder,
        ArchiveCreate,
        ConfirmExtract,
        ConfirmQuit,
        ConfirmDownloadOverwrite,
        ConfirmIntegrationInstall,
        Help,
        ConfirmDelete,
        Organize,
        Bookmarks,
        BookmarkEditing,
        ConfirmDeleteBookmark,
        Integrations,
        Themes,
        SortMenu,
        SshPicker,
        Settings,
        Shortcuts,
        Plugins,
        PluginDialog,
        ItemMenu,
    ];
    let sizes = [
        (1, 1),
        (2, 2),
        (80, 1),
        (80, 2),
        (80, 3),
        (80, 4),
        (10, 3),
        (10, 6),
        (1, 24),
        (3, 24),
        (40, 8),
        (120, 40),
    ];
    let dir = dir_with(&["a", "b", "c", "漢字"]);
    let mut app = app_in(dir.path());
    show_dual_panel(&mut app);
    app.remote.entries = ssh_hosts(3);
    app.input_buffer = "漢字".into();
    app.input_cursor = 2;
    for view in [ViewMode::Normal, ViewMode::Preview, ViewMode::DualPanel] {
        for mode in modes {
            for (w, h) in sizes {
                app.view_mode = view;
                app.mode = mode;
                app.folder_filter_visible = mode == FolderFilter;
                draw(&mut app, Rect::new(0, 0, w, h));
            }
        }
    }
}

#[test]
fn clicking_a_scrolled_theme_list_picks_the_theme_under_the_pointer() {
    let dir = dir_with(&["a"]);
    let mut app = app_in(dir.path());
    let themes = ui::theme::themes();
    app.panel_tab = 6;
    app.mode = AppMode::Themes;
    app.themes.selected = themes.len() - 1;
    let (buf, _) = draw(&mut app, SCREEN);
    assert!(find(&buf, "Nerd Fonts").is_none(), "the list is scrolled");

    let wanted = themes.len() - 3;
    let at = find(&buf, themes[wanted].name).unwrap();
    assert!(click(&mut app, at).is_some());
    assert_eq!(app.themes.toggle_focus, None);
    assert_eq!(app.themes.selected, wanted);
}

#[test]
fn dragging_the_scrollbar_reaches_both_ends_of_the_list() {
    let dir = dir_with_100_files();
    let mut app = app_in(dir.path());
    let drag = |app: &mut App, column: u16, first_row: u16, last_row: u16| {
        draw(app, SCREEN);
        click(app, (column, first_row));
        mouse(app, MouseEventKind::Drag(MouseButton::Left), column, 23);
        let (bottom, _) = draw(app, SCREEN);
        assert!(find(&bottom, "f099").is_some(), "the last file is shown");
        assert_eq!(bottom[(column, last_row)].symbol(), "┃");
        mouse(app, MouseEventKind::Drag(MouseButton::Left), column, 0);
        let (top, _) = draw(app, SCREEN);
        assert!(find(&top, "f000").is_some(), "the first file is shown");
        assert_eq!(top[(column, first_row)].symbol(), "┃");
        mouse(app, MouseEventKind::Up(MouseButton::Left), column, 0);
    };
    drag(&mut app, 79, 2, 21);

    show_dual_panel(&mut app);
    let right = app.right_table_scrollbar_area(SCREEN).unwrap();
    app.left.entries.clear();
    app.left.entry_render_cache.clear();
    drag(&mut app, right.right() - 1, right.y, right.bottom() - 1);
}

#[test]
fn clicks_below_the_filter_box_hit_the_row_under_the_pointer() {
    let dir = dir_with(&["aa", "bb", "cc"]);
    let mut app = app_in(dir.path());
    show_dual_panel(&mut app);
    app.folder_filter_visible = true;
    for (view, side) in [
        (ViewMode::Normal, DualPanelSide::Left),
        (ViewMode::DualPanel, DualPanelSide::Left),
        (ViewMode::DualPanel, DualPanelSide::Right),
    ] {
        app.view_mode = view;
        app.active_panel = side;
        let (buf, _) = draw(&mut app, SCREEN);
        // Both panels list the same names, one row lower next to the box.
        let on_right = side == DualPanelSide::Right;
        let column = if on_right { 44 } else { 4 };
        let row = (0..24)
            .find(|&y| buf[(column, y)].symbol() == "b" || buf[(column + 1, y)].symbol() == "b")
            .unwrap();
        click(&mut app, (column, row));
        assert_eq!(app.active_panel_state().selected_index, 1);
    }
}

#[test]
fn the_remotes_list_scrolls_to_the_selection_and_clicks_follow() {
    let dir = dir_with(&["a"]);
    let mut app = app_in(dir.path());
    app.panel_tab = 3;
    app.mode = AppMode::SshPicker;
    app.remote.entries = ssh_hosts(40);
    app.remote.picker_selection = 25;
    let (buf, _) = draw(&mut app, SCREEN);
    assert!(find(&buf, "box25").is_some(), "the selected host is shown");

    let at = find(&buf, "box20").unwrap();
    assert!(click(&mut app, at).is_some());
    assert_eq!(app.remote.picker_selection, 20);
}

#[test]
fn the_pane_image_is_taken_away_while_a_dialog_is_open() {
    let dir = dir_with(&["a.png"]);
    let mut app = app_in(dir.path());
    app.view_mode = ViewMode::Preview;
    app.preview.target_path = Some(dir.path().join("a.png"));
    app.preview.image_rgb = Some((vec![0; 12], 2, 2));
    app.preview.image_png = Some(vec![0]);
    draw(&mut app, SCREEN);
    let PaneImageStep::Draw { key, .. } = app.pane_image_step(true) else {
        panic!("the image is to be drawn");
    };
    app.preview.native_last_key = Some(key);
    assert!(matches!(app.pane_image_step(true), PaneImageStep::Keep));

    for mode in [AppMode::Help, AppMode::ConfirmDelete, AppMode::Renaming] {
        app.mode = mode;
        draw(&mut app, SCREEN);
        assert!(matches!(app.pane_image_step(true), PaneImageStep::Erase));
    }
    app.preview.native_last_key = None;
    assert!(matches!(app.pane_image_step(true), PaneImageStep::Keep));

    app.mode = AppMode::Browsing;
    draw(&mut app, SCREEN);
    assert!(matches!(
        app.pane_image_step(true),
        PaneImageStep::Draw { .. }
    ));
}

#[test]
fn the_cursor_follows_wide_characters_in_every_input() {
    let dir = dir_with(&["a"]);
    let mut app = app_in(dir.path());
    app.begin_rename(dir.path().join("a"));
    for mode in [
        AppMode::PathEditing,
        AppMode::FolderFilter,
        AppMode::Renaming,
        AppMode::NoteEditing,
        AppMode::BookmarkEditing,
        AppMode::InternalSearch,
        AppMode::NewFile,
    ] {
        app.mode = mode;
        app.folder_filter_visible = mode == AppMode::FolderFilter;
        app.input_buffer = "漢字x".into();
        app.input_cursor = 2;
        let (buf, cursor) = draw(&mut app, SCREEN);
        assert_eq!(buf[cursor].symbol(), "x", "{}", row_text(&buf, cursor.1));

        // Too long for any box: the end, where the cursor is, stays visible.
        app.input_buffer = "漢".repeat(100) + "END";
        app.input_cursor = 103;
        let (buf, cursor) = draw(&mut app, SCREEN);
        let before: String = (cursor.0 - 3..cursor.0)
            .map(|x| buf[(x, cursor.1)].symbol())
            .collect();
        assert_eq!(before, "END", "{}", row_text(&buf, cursor.1));
    }
}

#[test]
fn a_long_wide_name_is_shortened_to_its_column() {
    let long = "漢".repeat(60);
    let dir = dir_with(&["a", &long]);
    let mut app = app_in(dir.path());
    let (buf, _) = draw(&mut app, SCREEN);
    assert!(find(&buf, "漢…").is_some());
}

#[test]
fn a_long_search_query_shows_its_end() {
    let dir = dir_with(&["a"]);
    let mut app = app_in(dir.path());
    app.mode = AppMode::InternalSearch;
    app.input_buffer = "a".repeat(100) + "TAIL";
    app.input_cursor = 104;
    let (buf, _) = draw(&mut app, SCREEN);
    assert!(find(&buf, "aTAIL").is_some());
}

#[test]
fn marks_are_visible_in_both_panels_without_colors() {
    let dir = dir_with(&["aa", "bb", "cc"]);
    let mut app = app_in(dir.path());
    show_dual_panel(&mut app);
    app.no_color = true;
    app.left.marked_indices.insert(1);
    app.right.marked_indices.insert(1);
    app.right.selected_index = 2;
    let (buf, _) = draw(&mut app, SCREEN);
    let row_of = |name: &str| row_text(&buf, find(&buf, name).unwrap().1);
    assert_eq!(row_of("bb").matches(" * ").count(), 2);
    assert_eq!(row_of("cc").matches(">  ").count(), 1);
    assert_eq!(row_of("aa").matches('*').count(), 0);
}

#[test]
fn an_empty_list_says_whether_a_filter_is_the_reason() {
    let dir = dir_with(&[]);
    let mut app = app_in(dir.path());
    let (buf, _) = draw(&mut app, SCREEN);
    assert!(find(&buf, "No files or folders yet").is_some());

    app.left.folder_filter = Some(PathInputFilter {
        mode: PathFilterMode::Contains,
        pattern: "zzz".into(),
    });
    let (buf, _) = draw(&mut app, SCREEN);
    assert!(find(&buf, "No files or folders yet").is_none());
    assert!(find(&buf, "matches the filter").is_some());
}

#[test]
fn selected_rows_use_the_text_color_of_the_skin() {
    let dir = dir_with(&["a"]);
    let mut app = app_in(dir.path());
    app.set_active_theme(ui::theme::theme_by_name("midnight commander"));
    app.remote.entries = ssh_hosts(2);
    app.refresh_integration_rows_cache();
    for (mode, tab, text) in [
        (AppMode::SortMenu, 4, "Name (A"),
        (AppMode::SshPicker, 3, "box00"),
        (AppMode::Shortcuts, 8, "Filter folder"),
    ] {
        app.mode = mode;
        app.panel_tab = tab;
        let (buf, _) = draw(&mut app, SCREEN);
        let cell = &buf[find(&buf, text).unwrap()];
        assert_eq!((cell.fg, cell.bg), (Color::Black, Color::Cyan), "{text}");
    }
}

/// On a slow network mount every look at the disk would freeze the screen.
#[test]
fn dialogs_do_not_look_at_the_disk_while_drawing() {
    let dir = dir_with(&[]);
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    let mut app = app_in(dir.path());
    let icon = App::icon_for_name("sub", true, true, false, false, app.active_theme).0;

    app.begin_rename(sub.clone());
    app.confirm_delete.targets = vec![DialogTarget::new(sub.clone())];
    // What is gone from the disk is still drawn as the folder it was.
    std::fs::remove_dir(&sub).unwrap();
    app.left.entries.clear();
    app.left.entry_render_cache.clear();
    for mode in [AppMode::Renaming, AppMode::ConfirmDelete] {
        app.mode = mode;
        let (buf, _) = draw(&mut app, SCREEN);
        assert!(find(&buf, &icon).is_some());
    }
}

fn plugin_dialogs() -> [crate::plugin::Dialog; 3] {
    use crate::plugin::Dialog;
    [
        Dialog::Confirm {
            prompt: "Really delete all of these many files?\nThere is no way back".to_string(),
        },
        Dialog::Input {
            prompt: "Name".to_string(),
            prefill: "漢字".to_string(),
        },
        Dialog::Pick {
            title: "Branch".to_string(),
            items: (0..30).map(|i| format!("branch{i}")).collect(),
        },
    ]
}

#[test]
fn plugin_dialogs_draw_in_a_terminal_of_any_size() {
    let dir = dir_with(&["a"]);
    let mut app = app_in(dir.path());
    for dialog in plugin_dialogs() {
        app.open_plugin_dialog(1, "p".to_string(), dialog, false);
        for size in [
            (1, 1),
            (3, 24),
            (10, 3),
            (30, 7),
            (80, 2),
            (80, 24),
            (300, 80),
        ] {
            draw(&mut app, Rect::new(0, 0, size.0, size.1));
        }
    }
}

#[test]
fn plugin_dialogs_answer_to_keys() {
    use crate::app_plugin_dialog::DialogKey;
    use crate::plugin::Answer;
    use crossterm::event::KeyEvent;

    let dir = dir_with(&["a"]);
    let mut app = app_in(dir.path());
    let [confirm, input, pick] = plugin_dialogs();
    let press = |app: &mut App, code: KeyCode| match app.plugin_dialog_key(KeyEvent::from(code)) {
        DialogKey::Answer { answer, .. } => Some(answer),
        DialogKey::Text => {
            if let KeyCode::Char(c) = code {
                app.input_insert_char(c);
            }
            None
        }
        DialogKey::Ignored => None,
    };
    let open = |app: &mut App, dialog: &crate::plugin::Dialog| {
        app.open_plugin_dialog(1, "p".to_string(), dialog.clone(), false);
    };

    // Yes takes the right key.
    for (code, yes) in [
        (KeyCode::Char('y'), true),
        (KeyCode::Char('n'), false),
        (KeyCode::Enter, false),
        (KeyCode::Esc, false),
    ] {
        open(&mut app, &confirm);
        assert_eq!(press(&mut app, KeyCode::Char('x')), None);
        assert!(app.mode == AppMode::PluginDialog);
        assert_eq!(press(&mut app, code), Some(Answer::Confirm(yes)));
        assert!(app.mode == AppMode::Browsing && app.plugin_dialog.is_none());
    }

    open(&mut app, &input);
    press(&mut app, KeyCode::Char('!'));
    let text = Some("漢字!".to_string());
    assert_eq!(press(&mut app, KeyCode::Enter), Some(Answer::Input(text)));

    open(&mut app, &pick);
    let (buf, _) = draw(&mut app, SCREEN);
    assert!(find(&buf, "branch29").is_none());
    for _ in 0..40 {
        press(&mut app, KeyCode::Down);
    }
    let (buf, _) = draw(&mut app, SCREEN);
    assert!(find(&buf, "branch29").is_some(), "scrolls to the selection");
    // branch1, branch10, ... of which this is the second
    "CH1".chars().for_each(|c| {
        press(&mut app, KeyCode::Char(c));
    });
    press(&mut app, KeyCode::Down);
    assert_eq!(
        press(&mut app, KeyCode::Enter),
        Some(Answer::Pick(Some(10)))
    );

    open(&mut app, &pick);
    press(&mut app, KeyCode::Char('?'));
    assert_eq!(press(&mut app, KeyCode::Enter), None, "nothing matches");
    assert_eq!(press(&mut app, KeyCode::Esc), Some(Answer::Pick(None)));

    // Keys meant for what was there before.
    app.open_plugin_dialog(1, "p".to_string(), confirm, true);
    assert_eq!(press(&mut app, KeyCode::Char('y')), None);
    assert!(app.mode == AppMode::PluginDialog);
    // The command is gone, e.g. because its plugin was disabled.
    app.check_plugin_dialog();
    assert!(app.mode == AppMode::Browsing && app.plugin_dialog.is_none());
}

fn press(app: &mut App, code: KeyCode) -> Option<ItemCommand> {
    app.item_menu_key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn click_with(app: &mut App, modifiers: KeyModifiers, at: (u16, u16)) {
    let event = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: at.0,
        row: at.1,
        modifiers,
    };
    assert_eq!(app.handle_mouse_event(event, SCREEN), None);
    assert!(app.mode == AppMode::Browsing);
}

/// The names of the marked items, in a string.
fn marked(app: &App) -> String {
    let names = app.active_panel_state().marked_entries();
    let names: Vec<_> = names.map(crate::util::classify::entry_name).collect();
    names.join(" ")
}

#[test]
fn ctrl_clicks_mark_single_items() {
    let dir = dir_with(&["a1", "b1", "c1", "d1"]);
    let mut app = app_in(dir.path());
    let (buf, _) = draw(&mut app, SCREEN);
    let at = |name: &str| find(&buf, name).unwrap();
    let ctrl = KeyModifiers::CONTROL;

    // The cursor starts on the first item, which nobody selected.
    click_with(&mut app, ctrl, at("c1"));
    assert_eq!(marked(&app), "c1");
    click_with(&mut app, ctrl, at("d1"));
    assert_eq!(marked(&app), "c1 d1");
    // Twice in a row is no double-click.
    click_with(&mut app, ctrl, at("d1"));
    click_with(&mut app, ctrl, at("c1"));
    assert_eq!(marked(&app), "");
    click_with(&mut app, ctrl, at("b1"));
    assert_eq!(marked(&app), "b1", "not what was unmarked");

    // A clicked item is part of the selection, also if its menu is open.
    for menu_open in [false, true] {
        app.left.marked_indices.clear();
        app.left.move_cursor_to(if menu_open { 0 } else { 1 });
        click(&mut app, at("a1"));
        assert_eq!(app.mode == AppMode::ItemMenu, menu_open);
        click_with(&mut app, ctrl, at("c1"));
        assert_eq!(marked(&app), "a1 c1");
    }
}

#[test]
fn shift_clicks_mark_everything_up_to_the_item() {
    let dir = dir_with(&["a1", "b1", "c1", "d1", "e1"]);
    let mut app = app_in(dir.path());
    let (buf, _) = draw(&mut app, SCREEN);
    let at = |name: &str| find(&buf, name).unwrap();
    for modifiers in [KeyModifiers::SHIFT, KeyModifiers::ALT] {
        app.left.marked_indices.clear();
        wait_after_click(&mut app);
        click(&mut app, at("c1"));
        click_with(&mut app, modifiers, at("e1"));
        assert_eq!(marked(&app), "c1 d1 e1");
        // Again: the range ends elsewhere, also on the other side.
        click_with(&mut app, modifiers, at("d1"));
        assert_eq!(marked(&app), "c1 d1");
        click_with(&mut app, modifiers, at("b1"));
        assert_eq!(marked(&app), "b1 c1");
        // What is marked otherwise stays.
        click_with(&mut app, KeyModifiers::CONTROL, at("e1"));
        assert_eq!(marked(&app), "b1 c1 e1");
        click_with(&mut app, modifiers, at("d1"));
        assert_eq!(marked(&app), "b1 c1 d1 e1");
    }
}

/// Forget the last click, as if it was long ago.
fn wait_after_click(app: &mut App) {
    app.left.list_last_click = None;
    app.right.list_last_click = None;
}

#[test]
fn clicking_the_selected_item_opens_a_menu_of_actions() {
    let dir = dir_with(&["aa.txt", "bb.txt"]);
    let mut app = app_in(dir.path());
    let (buf, _) = draw(&mut app, SCREEN);
    let at = find(&buf, "bb.txt").unwrap();
    assert_eq!(click(&mut app, at), None);
    assert!(app.mode == AppMode::Browsing, "it only selects");
    assert_eq!(app.left.selected_index, 1);

    wait_after_click(&mut app);
    assert_eq!(click(&mut app, at), None);
    assert!(app.mode == AppMode::ItemMenu);
    let (buf, _) = draw(&mut app, SCREEN);
    for label in ["Open", "View", "Edit", "Copy", "Rename", "Delete"] {
        assert!(find(&buf, &format!("│ {label}")).is_some(), "{label}");
    }

    // A click on a row chooses it, by way of Enter.
    let rename = find(&buf, "│ Rename").unwrap();
    let key = click(&mut app, (rename.0 + 3, rename.1)).unwrap();
    assert_eq!(
        app.item_menu_key(key),
        Some(ItemCommand::Action(Action::Rename))
    );
    assert!(app.mode == AppMode::Browsing && app.item_menu.is_none());

    // So does its key.
    app.open_item_menu(at.into());
    assert_eq!(press(&mut app, KeyCode::Char('?')), None);
    assert!(app.mode == AppMode::ItemMenu);
    assert_eq!(
        press(&mut app, KeyCode::Char('d')),
        Some(ItemCommand::Action(Action::Delete))
    );

    // Elsewhere, a click only closes the menu.
    app.open_item_menu(at.into());
    draw(&mut app, SCREEN);
    assert_eq!(click(&mut app, (0, 2)), None);
    assert!(app.mode == AppMode::Browsing);
    assert_eq!(app.left.selected_index, 1);

    app.open_item_menu(at.into());
    assert_eq!(press(&mut app, KeyCode::Esc), None);
    assert!(app.mode == AppMode::Browsing);
}

#[test]
fn double_clicks_open_the_item_whether_or_not_it_was_selected() {
    let dir = dir_with(&["aa.txt", "bb.txt"]);
    let mut app = app_in(dir.path());
    let (buf, _) = draw(&mut app, SCREEN);
    for name in ["aa.txt", "bb.txt"] {
        let at = find(&buf, name).unwrap();
        wait_after_click(&mut app);
        assert_eq!(click(&mut app, at), None);
        draw(&mut app, SCREEN);
        assert_eq!(click(&mut app, at).unwrap().code, KeyCode::Right);
        assert!(app.mode == AppMode::Browsing);
    }
}

#[test]
fn the_item_menu_is_for_the_panel_in_use() {
    let dir = dir_with(&["aa", "bb"]);
    let mut app = app_in(dir.path());
    show_dual_panel(&mut app);
    draw(&mut app, SCREEN);
    let right = app.right_table_and_list_areas(SCREEN).unwrap().1;
    let at = (right.x + 3, right.y);
    // The first item is selected there, but the click switches panels.
    click(&mut app, at);
    assert!(app.mode == AppMode::Browsing && app.right_panel_active());
    wait_after_click(&mut app);
    click(&mut app, at);
    assert!(app.mode == AppMode::ItemMenu && app.right_panel_active());
    let (buf, _) = draw(&mut app, SCREEN);
    assert!(find(&buf, "Move to other panel").is_some());
}

#[test]
fn the_item_menu_tells_what_applies_to_marked_items_and_fits_small_screens() {
    let dir = dir_with(&["aa", "bb", "cc"]);
    let mut app = app_in(dir.path());
    app.left.marked_indices = [1, 2].into();
    app.open_item_menu(Position::new(79, 23));
    let (buf, _) = draw(&mut app, SCREEN);
    assert!(find(&buf, "Delete (2 marked)").is_some());

    // The last row scrolls into view, and clicks follow.
    let small = Rect::new(0, 0, 40, 8);
    press(&mut app, KeyCode::End);
    let (buf, _) = draw(&mut app, small);
    let mark = find(&buf, "│ Mark").unwrap();
    let key = click(&mut app, (mark.0 + 3, mark.1)).unwrap();
    assert_eq!(
        app.item_menu_key(key),
        Some(ItemCommand::Key(KeyCode::Char(' ')))
    );

    // Not for whatever took the place of the item.
    app.open_item_menu(Position::new(5, 5));
    std::fs::remove_file(dir.path().join("aa")).unwrap();
    app.refresh_entries().unwrap();
    assert_eq!(press(&mut app, KeyCode::Char('d')), None);
    assert!(app.mode == AppMode::Browsing);
}
