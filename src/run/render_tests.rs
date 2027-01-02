//! Whole frames drawn into a test screen, and clicks on what they show.

use super::run_loop_body::{PaneImageStep, draw_frame};
use super::*;
use crate::PlacesGroup;
use crate::app_item_menu::ItemCommand;
use crate::app_model::SshHost;
use crate::app_places::Place;
use crate::ui::dialogs::DialogTarget;
use crate::util::keymap::Action;
use crate::{DualPanelSide, PathFilterMode, PathInputFilter, PreviewPaneFocus, ViewMode};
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

/// A place for each label, all below `dir` in folders called like them.
fn places_in(dir: &Path, labels: &[&str]) -> Vec<Place> {
    let place = |label: &&str| Place::folder(*label, dir.join(label));
    labels.iter().map(place).collect()
}

/// The places view of a folder with `aa` and `bb`, and the folders of the
/// places `Music` and `Videos`.
fn places_view() -> (tempfile::TempDir, App) {
    let dir = dir_with(&["aa", "bb"]);
    for name in ["Music", "Videos"] {
        std::fs::create_dir(dir.path().join(name)).unwrap();
        std::fs::write(dir.path().join(name).join("inside"), "").unwrap();
    }
    let mut app = app_in(dir.path());
    app.view_mode = ViewMode::Places;
    app.places.list = places_in(dir.path(), &["Music", "Videos"]);
    (dir, app)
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
    find_below(buf, 0, text)
}

/// Like [`find`], for the names of files: skips the header, where the path of
/// the test's folder is. Its random name may contain any short text.
fn find_entry(buf: &Buffer, name: &str) -> Option<(u16, u16)> {
    find_below(buf, 2, name)
}

fn find_below(buf: &Buffer, first_row: u16, text: &str) -> Option<(u16, u16)> {
    (first_row..buf.area.height).find_map(|y| {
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
    app.places.list = places_in(dir.path(), &["Home", "Root"]);
    for view in [
        ViewMode::Normal,
        ViewMode::Preview,
        ViewMode::DualPanel,
        ViewMode::Places,
    ] {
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
        assert!(
            find_entry(&bottom, "f099").is_some(),
            "the last file is shown"
        );
        assert_eq!(bottom[(column, last_row)].symbol(), "┃");
        mouse(app, MouseEventKind::Drag(MouseButton::Left), column, 0);
        let (top, _) = draw(app, SCREEN);
        assert!(
            find_entry(&top, "f000").is_some(),
            "the first file is shown"
        );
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
    let row_of = |name: &str| row_text(&buf, find_entry(&buf, name).unwrap().1);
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
    let at = |name: &str| find_entry(&buf, name).unwrap();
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
    let at = |name: &str| find_entry(&buf, name).unwrap();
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
    let at = find_entry(&buf, "bb.txt").unwrap();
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
        let at = find_entry(&buf, name).unwrap();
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

fn dir_with_long_name() -> (tempfile::TempDir, String) {
    let long = "long".repeat(40);
    (dir_with(&["a", "b", &long]), long)
}

#[test]
fn shortened_names_say_so_in_every_layout() {
    let (dir, _) = dir_with_long_name();
    let mut app = app_in(dir.path());
    show_dual_panel(&mut app);
    for icons in [true, false] {
        app.show_icons = icons;
        app.refresh_entries().unwrap();
        app.refresh_right_panel_entries().unwrap();
        for sizes in [true, false] {
            app.size.folder_size_enabled = sizes;
            for width in [40, 60, 80, 100, 130, 160, 180] {
                let screen = Rect::new(0, 0, width, 24);
                app.view_mode = ViewMode::Normal;
                let (buf, _) = draw(&mut app, screen);
                let row = row_text(&buf, find_entry(&buf, "longlong").unwrap().1);
                assert_eq!(row.matches('…').count(), 1, "{width}: {row}");

                app.view_mode = ViewMode::DualPanel;
                let (buf, _) = draw(&mut app, screen);
                let row = row_text(&buf, find_entry(&buf, "long").unwrap().1);
                assert_eq!(row.matches('…').count(), 2, "{width}: {row}");
            }
        }
    }
}

#[test]
fn the_name_under_the_cursor_takes_the_whole_row_if_it_is_long() {
    let (dir, long) = dir_with_long_name();
    let mut app = app_in(dir.path());
    app.left.move_cursor_to(2);
    let (buf, _) = draw(&mut app, Rect::new(0, 0, 180, 24));
    assert!(find_entry(&buf, &long).is_some());
    let (buf, _) = draw(&mut app, SCREEN);
    let row = row_text(&buf, find_entry(&buf, "long").unwrap().1);
    assert!(row.trim_end().ends_with('…'), "{row}");
}

#[test]
fn marked_rows_stand_out_also_under_the_cursor() {
    let dir = dir_with(&["aa", "bb", "cc"]);
    let mut app = app_in(dir.path());
    show_dual_panel(&mut app);
    app.left.marked_indices = [0, 1].into();
    app.right.marked_indices = [0, 1].into();
    for theme in ["nord", "midnight commander", "cyberpunk-neon"] {
        app.set_active_theme(ui::theme::theme_by_name(theme));
        let spec = *ui::theme::theme_spec(app.active_theme);
        let (buf, _) = draw(&mut app, SCREEN);
        // The cursor is on the first row of both panels.
        let y = find_entry(&buf, "aa").unwrap().1;
        for x in [1, 41] {
            let edges: Vec<&str> = (y..y + 3).map(|y| buf[(x, y)].symbol()).collect();
            assert_eq!(edges, ["▌", "▌", " "], "{theme}");
            let marked = &buf[(x, y + 1)];
            assert_eq!((marked.fg, marked.bg), (spec.marked_fg, spec.marked_bg));
            assert_ne!(buf[(x, y)].bg, marked.bg, "{theme}");
        }
    }
}

#[test]
fn dialogs_have_the_background_of_the_theme() {
    use AppMode::*;
    let dir = dir_with(&["a"]);
    let mut app = app_in(dir.path());
    app.set_active_theme(ui::theme::theme_by_name("nord"));
    // The second cell of a wide icon, which nobody sees, has no color.
    app.nerd_font_active = true;
    app.refresh_entries().unwrap();
    app.begin_rename(dir.path().join("a"));
    app.open_item_menu(Position::new(5, 5));
    for mode in [
        CommandInput,
        GitCommitMessage,
        GitTagInput,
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
        ConfirmDelete,
        Organize,
        BookmarkEditing,
        ConfirmDeleteBookmark,
        ItemMenu,
    ] {
        app.mode = mode;
        let (buf, _) = draw(&mut app, SCREEN);
        let bare = buf
            .content()
            .iter()
            .position(|cell| cell.bg == Color::Reset);
        assert_eq!(bare.map(|i| buf.pos_of(i)), None, "{}", row_text(&buf, 12));
    }
}

#[test]
fn enter_in_the_delete_dialog_never_deletes_for_good() {
    use crate::ui::dialogs::DeleteChoice::*;
    let dir = dir_with(&["aa", "bb"]);
    let mut app = app_in(dir.path());
    app.begin_confirm_delete();
    assert!(app.confirm_delete.has_trash);
    assert_eq!(app.confirm_delete.focus, Trash);
    let press = |app: &mut App, code| app.handle_confirm_delete_key(KeyEvent::from(code));
    for (key, focus) in [
        (KeyCode::Left, Trash),
        (KeyCode::Right, Forever),
        (KeyCode::Right, Cancel),
        (KeyCode::Right, Cancel),
    ] {
        press(&mut app, key);
        assert_eq!(app.confirm_delete.focus, focus);
    }
    press(&mut app, KeyCode::Enter);
    assert!(app.mode == AppMode::Browsing);
    assert!(dir.path().join("aa").exists());

    // A click on what the button says.
    app.begin_confirm_delete();
    let (buf, _) = draw(&mut app, SCREEN);
    let at = find(&buf, "Delete forever  ").unwrap();
    click(&mut app, at);
    assert!(app.mode == AppMode::Browsing);
    assert!(!dir.path().join("aa").exists() && dir.path().join("bb").exists());

    // Where there is no trash, nothing is preselected that deletes.
    app.archive_mounts.push(crate::ArchiveMount {
        archive_path: "a.zip".into(),
        mount_path: dir.path().to_path_buf(),
        return_dir: dir.path().to_path_buf(),
        archive_name: "a.zip".into(),
    });
    app.begin_confirm_delete();
    assert_eq!(app.confirm_delete.focus, Cancel);
    let (buf, _) = draw(&mut app, Rect::new(0, 0, 36, 20));
    assert!(find(&buf, "Trash").is_none() && find(&buf, "Cancel").is_some());
}

#[test]
fn the_header_shows_the_folder_even_if_its_path_is_long() {
    let dir = tempfile::tempdir().unwrap();
    let deep = dir.path().join("one/two/three/four/five/six/seven/here");
    std::fs::create_dir_all(&deep).unwrap();
    let mut app = app_in(&deep);
    for view in [ViewMode::Normal, ViewMode::Preview] {
        app.view_mode = view;
        for width in [60, 80, 100] {
            let (buf, _) = draw(&mut app, Rect::new(0, 0, width, 24));
            let (_, y) = find(&buf, "/here").unwrap();
            assert!(y < 2);
            assert!(width > 60 || row_text(&buf, y).contains('…'));
        }
    }
}

#[test]
fn plain_fonts_get_plain_symbols() {
    let dir = dir_with(&["aa", "bb"]);
    std::os::unix::fs::symlink("aa", dir.path().join("link")).unwrap();
    let mut app = app_in(dir.path());
    let (buf, _) = draw(&mut app, SCREEN);
    let last = row_text(&buf, 23);
    assert!(
        last.starts_with("1/3 ") && last.contains("h Help"),
        "{last}"
    );
    let is_private = |c: char| matches!(c, '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..);
    for y in 0..24 {
        let row = row_text(&buf, y);
        assert!(!row.contains(is_private), "{row}");
    }
}

#[test]
fn folders_stay_bold_without_colors() {
    let dir = dir_with(&["file"]);
    std::fs::create_dir(dir.path().join("subdir")).unwrap();
    let mut app = app_in(dir.path());
    app.no_color = true;
    for cursor in [0, 1] {
        app.left.move_cursor_to(cursor);
        let (buf, _) = draw(&mut app, SCREEN);
        let cell = &buf[find_entry(&buf, "subdir").unwrap()];
        assert!(cell.modifier.contains(Modifier::BOLD));
        // Any color would end up as a reset of the bold in the terminal.
        assert_eq!((cell.fg, cell.bg), (Color::Reset, Color::Reset));
    }
}

/// The last row of the screen, with the shortcuts.
fn footer(app: &mut App, width: u16) -> String {
    let (buf, _) = draw(app, Rect::new(0, 0, width, 24));
    row_text(&buf, 23)
}

#[test]
fn the_footer_offers_what_makes_sense_now() {
    let dir = dir_with(&["a.txt", "b.zip"]);
    std::fs::create_dir(dir.path().join("folder")).unwrap();
    let mut app = app_in(dir.path());
    let has = |footer: &str, there: &[&str], missing: &[&str]| {
        for label in there {
            assert!(footer.contains(label), "{label}: {footer}");
        }
        for label in missing {
            assert!(!footer.contains(label), "{label}: {footer}");
        }
    };
    let at = |app: &mut App, name: &str| {
        let cache = &app.left.entry_render_cache;
        let idx = cache.iter().position(|e| e.raw_name == name).unwrap();
        app.left.move_cursor_to(idx);
    };
    at(&mut app, "folder");
    has(
        &footer(&mut app, 120),
        &["n New", "h Help"],
        &["Edit", "Move", "Paste"],
    );
    at(&mut app, "a.txt");
    has(&footer(&mut app, 120), &["e Edit", "o Open"], &["Extract"]);
    at(&mut app, "b.zip");
    has(&footer(&mut app, 120), &["Z Extract"], &["Edit"]);

    app.left.marked_indices = [0, 1].into();
    has(
        &footer(&mut app, 120),
        &["c Copy", "d Delete"],
        &["Edit", "Extract"],
    );
    app.clipboard = vec![dir.path().join("a.txt")];
    has(&footer(&mut app, 120), &["v Paste", "m Move here"], &[]);
    // The best stays if there is little room, and the way to find the rest.
    has(&footer(&mut app, 40), &["v Paste", "h Help"], &["Quit"]);

    app.clipboard.clear();
    app.left.marked_indices.clear();
    show_dual_panel(&mut app);
    has(&footer(&mut app, 120), &["m Move"], &["Move here"]);
}

#[test]
fn the_footer_shows_the_keys_of_the_dialog_and_they_can_be_clicked() {
    let dir = dir_with(&["aa"]);
    let mut app = app_in(dir.path());
    app.begin_confirm_delete();
    let (buf, _) = draw(&mut app, SCREEN);
    let last = row_text(&buf, 23);
    assert!(last.contains("t Trash") && !last.contains("Help"), "{last}");
    let x = UnicodeWidthStr::width(&last[..last.find("Esc Cancel").unwrap()]);
    let key = click(&mut app, (x as u16, 23)).unwrap();
    assert_eq!(key.code, KeyCode::Esc);
}

#[test]
fn headers_show_the_sort_order_and_stand_above_their_columns() {
    use crate::SortMode;
    let dir = dir_with(&["first", "second"]);
    let mut app = app_in(dir.path());
    for width in [30, 60, 80, 100, 160] {
        for (mode, label) in [
            (SortMode::NameAsc, "Name ↑"),
            (SortMode::ExtensionAsc, "Name, by extension ↑"),
            (SortMode::SizeDesc, "Size ↓"),
            (SortMode::ModifiedNewest, "Modified ↓"),
        ] {
            app.left.sort_mode = mode;
            let (buf, _) = draw(&mut app, Rect::new(0, 0, width, 24));
            let line = row_text(&buf, 1);
            let shown = match mode {
                SortMode::SizeDesc => width >= 36,
                SortMode::ModifiedNewest => width >= 48,
                _ => true,
            };
            assert_eq!(line.contains(label), shown, "{width}: {line}");
            assert_eq!(
                find(&buf, "Name").unwrap(),
                (find_entry(&buf, "first").unwrap().0, 1)
            );
            if width >= 50 {
                // The files are from today.
                let list = row_text(&buf, 2);
                let date = UnicodeWidthStr::width(&list[..list.rfind(':').unwrap() - 2]);
                assert_eq!(find(&buf, "Modified").unwrap().0 as usize, date);
            }
        }
    }
    // The panels are sorted on their own.
    show_dual_panel(&mut app);
    app.left.dir = "/".into();
    app.right.dir = "/".into();
    app.left.sort_mode = SortMode::SizeAsc;
    app.right.sort_mode = SortMode::NameDesc;
    let (buf, _) = draw(&mut app, SCREEN);
    let line = row_text(&buf, 1);
    assert!(line.contains("Size ↑") && line.contains("Name ↓"), "{line}");
}

#[test]
fn every_shortcut_in_the_footer_of_a_dialog_can_be_clicked() {
    use AppMode::*;
    let dir = dir_with(&["aa"]);
    let mut app = app_in(dir.path());
    for mode in [
        PathEditing,
        FolderFilter,
        CommandInput,
        GitCommitMessage,
        GitTagInput,
        DownloadInput,
        DownloadNaming,
        NoteEditing,
        BookmarkEditing,
        Renaming,
        PasteRenaming,
        NewFile,
        NewFolder,
        ArchiveCreate,
        ConfirmDelete,
        ConfirmDeleteBookmark,
        ConfirmExtract,
        ConfirmDownloadOverwrite,
        ConfirmIntegrationInstall,
        ItemMenu,
        Organize,
    ] {
        if mode == ItemMenu {
            app.open_item_menu(Position::new(1, 2));
        }
        app.mode = mode;
        draw(&mut app, SCREEN);
        let zones: Vec<_> = app
            .footer_shortcut_zones
            .iter()
            .copied()
            .filter(|zone| zone.3 == 23)
            .collect();
        assert!(!zones.is_empty(), "mode {}", mode as usize);
        for (event, x, _, y) in zones {
            app.mode = mode;
            let key = click(&mut app, (x, y)).map(|key| key.code);
            assert_eq!(key, Some(event.code), "mode {}", mode as usize);
        }
    }
}

#[test]
fn sizes_are_real_and_shown_in_the_split_views() {
    let dir = dir_with(&["file"]);
    std::fs::write(dir.path().join("file"), "x".repeat(45)).unwrap();
    let mut app = app_in(dir.path());
    let (buf, _) = draw(&mut app, SCREEN);
    assert!(row_text(&buf, 2).contains(" 45B "));
    show_dual_panel(&mut app);
    let (buf, _) = draw(&mut app, Rect::new(0, 0, 130, 24));
    let row = row_text(&buf, 2);
    assert_eq!(row.matches(" 45B ").count(), 2, "{row}");
    assert_eq!(row.matches(':').count(), 2, "the dates, too: {row}");
}

#[test]
fn group_and_owner_are_shown_only_if_they_differ() {
    let dir = dir_with(&["a", "b"]);
    let mut app = app_in(dir.path());
    let (buf, _) = draw(&mut app, Rect::new(0, 0, 120, 24));
    let header = row_text(&buf, 1);
    assert!(header.contains("Permissions"));
    assert!(!header.contains("Group") && !header.contains("Owner"));

    app.left.entry_render_cache[1].owner_name = "somebody".to_string();
    app.refresh_meta_identity_widths();
    app.recompute_list_aggregates();
    let (buf, _) = draw(&mut app, Rect::new(0, 0, 120, 24));
    let header = row_text(&buf, 1);
    assert!(!header.contains("Group") && header.contains("Owner"));
    let column = find(&buf, "Owner").unwrap().0;
    assert_eq!(find(&buf, "somebody"), Some((column, 3)));
}

#[test]
fn the_border_between_the_panels_can_be_moved_and_clicks_follow() {
    use crate::app_model::SplitPercent;
    let dir = dir_with(&["aa", "bb"]);
    let mut app = app_in(dir.path());
    show_dual_panel(&mut app);
    for dual in [20, 50, 80] {
        app.split_percent = SplitPercent {
            dual,
            ..Default::default()
        };
        let (buf, _) = draw(&mut app, SCREEN);
        let border = SCREEN.width * dual / 100;
        assert_eq!(buf[(border, 1)].symbol(), "╭");
        click(&mut app, (border + 5, 3));
        assert!(app.right_panel_active());
        assert_eq!(app.right.selected_index, 1);
        click(&mut app, (border - 3, 2));
        assert!(!app.right_panel_active());
        app.right.selected_index = 0;
    }
}

#[test]
fn the_sidebar_has_the_same_frame_as_the_other_panes() {
    let (_dir, mut app) = places_view();
    let theme = *ui::theme::theme_spec(app.active_theme);
    for focus in [
        PreviewPaneFocus::Places,
        PreviewPaneFocus::Folder,
        PreviewPaneFocus::Preview,
    ] {
        app.preview.pane_focus = focus;
        let (buf, _) = draw(&mut app, SCREEN);
        let sidebar = app.places.area.unwrap();
        let (list, preview) = app.preview_pane_frame_areas(SCREEN).unwrap();
        assert_eq!((sidebar.x, sidebar.right()), (0, list.x));
        assert_eq!((list.right(), preview.right()), (preview.x, 80));
        for (pane, its_focus) in [
            (sidebar, PreviewPaneFocus::Places),
            (list, PreviewPaneFocus::Folder),
            (preview, PreviewPaneFocus::Preview),
        ] {
            assert_eq!((pane.y, pane.bottom()), (1, 23));
            let (left, right, bottom) = (pane.x, pane.right() - 1, pane.bottom() - 1);
            let color = if focus == its_focus {
                theme.text_normal
            } else {
                theme.border
            };
            for (at, symbol) in [
                ((left, 1), "╭"),
                ((right, 1), "╮"),
                ((left, 12), "│"),
                ((right, 12), "│"),
                ((left, bottom), "╰"),
                ((right, bottom), "╯"),
            ] {
                assert_eq!((buf[at].symbol(), buf[at].fg), (symbol, color), "{at:?}");
            }
        }
        assert_eq!(find(&buf, "╭ Places ─"), Some((0, 1)));
    }
}

#[test]
fn a_click_on_a_place_opens_it_in_the_list() {
    let (dir, mut app) = places_view();
    let (buf, _) = draw(&mut app, SCREEN);
    // In the sidebar, which comes first, and not the folder in the list.
    let at = find_entry(&buf, "Videos").unwrap();
    assert!(app.places.area.unwrap().contains(at.into()));
    assert!(click(&mut app, at).is_none());
    assert_eq!(app.left.dir, dir.path().join("Videos"));
    assert!(app.preview.pane_focus == PreviewPaneFocus::Folder);

    // The place the list is at is highlighted, but like in an inactive panel.
    app.places.list = places_in(dir.path(), &["Music", "Videos"]);
    let (buf, _) = draw(&mut app, SCREEN);
    let theme = *ui::theme::theme_spec(app.active_theme);
    assert_eq!(buf[at].bg, theme.bg_inactive_panel);
    assert_eq!(buf[(at.0, at.1 - 1)].bg, theme.bg_panel);

    // The list next to the sidebar is still hit where it is drawn.
    let inside = find_entry(&buf, "inside").unwrap();
    assert!(inside.0 > app.places.area.unwrap().right());
    app.left.selected_index = 99;
    click(&mut app, inside);
    assert_eq!(app.left.selected_index, 0);
}

#[test]
fn the_keys_of_the_sidebar_move_its_cursor_only_while_it_has_the_focus() {
    let (dir, mut app) = places_view();
    draw(&mut app, SCREEN);
    let press = |app: &mut App, code| app.handle_places_key(KeyEvent::from(code));
    let sidebar = app.places.area.unwrap();
    let wheel_down = |app: &mut App| {
        mouse(app, MouseEventKind::ScrollDown, sidebar.x + 2, 5);
    };
    wheel_down(&mut app);
    assert_eq!((app.places.cursor, app.left.selected_index), (0, 0));

    app.preview.pane_focus = PreviewPaneFocus::Places;
    wheel_down(&mut app);
    assert_eq!((app.places.cursor, app.left.selected_index), (1, 0));
    assert!(press(&mut app, KeyCode::Down));
    assert_eq!(app.places.cursor, 1, "the last one");
    assert!(press(&mut app, KeyCode::Up));
    assert!(press(&mut app, KeyCode::Left));
    assert!(!press(&mut app, KeyCode::Char('h')), "works as in the list");
    let shift_right = KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT);
    assert!(!app.handle_places_key(shift_right), "scrolls the preview");
    assert_eq!(app.left.dir, dir.path());
    assert!(press(&mut app, KeyCode::Enter));
    assert_eq!(app.left.dir, dir.path().join("Music"));
    assert!(!app.places_focused());
}

#[test]
fn tab_goes_around_the_panes_that_are_shown() {
    use PreviewPaneFocus::{Folder, Places, Preview};
    let (_dir, mut app) = places_view();
    let narrow = Rect::new(0, 0, 50, 24);
    for (screen, panes) in [
        (SCREEN, vec![Folder, Preview, Places, Folder]),
        (narrow, vec![Folder, Preview, Folder]),
    ] {
        for forward in [true, false] {
            let mut panes = panes.clone();
            if !forward {
                panes.reverse();
            }
            for pair in panes.windows(2) {
                app.preview.pane_focus = pair[0];
                draw(&mut app, screen);
                app.cycle_pane_focus(forward);
                assert!(app.preview.pane_focus == pair[1]);
            }
        }
    }
    // Made narrower while the sidebar had the focus.
    app.preview.pane_focus = Places;
    let (buf, _) = draw(&mut app, narrow);
    assert!(find(&buf, "Places").is_none());
    assert!(app.preview.pane_focus == Folder);
    assert_eq!(app.preview_pane_frame_areas(narrow).unwrap().0.x, 0);
}

#[test]
fn from_the_filter_box_the_keys_lead_to_the_list() {
    let (_dir, mut app) = places_view();
    for focus in [PreviewPaneFocus::Places, PreviewPaneFocus::Preview] {
        app.mode = AppMode::Browsing;
        app.preview.pane_focus = focus;
        app.begin_folder_filter();
        assert!(app.mode == AppMode::FolderFilter);
        assert!(app.preview.pane_focus == PreviewPaneFocus::Folder);
    }
}

#[test]
fn a_sidebar_too_long_for_the_screen_scrolls_and_clicks_follow() {
    let (dir, mut app) = places_view();
    let labels = ["Home", "Desktop", "Pictures", "Music", "Videos"];
    app.places.list = places_in(dir.path(), &labels);
    app.places.cursor = 4;
    app.preview.pane_focus = PreviewPaneFocus::Places;
    let low = Rect::new(0, 0, 80, 7);
    let (buf, _) = draw(&mut app, low);
    let sidebar_row = |y| row_text(&buf, y).chars().take(15).collect::<String>();
    assert!(sidebar_row(2).contains("Pictures"), "{}", sidebar_row(2));
    assert!(sidebar_row(4).contains("Videos"));
    click(&mut app, (4, 3));
    assert_eq!(app.left.dir, dir.path().join("Music"));
}

/// `dir` as the folder an SSH host is mounted at.
fn mounted_host(entry: &RemoteEntry, dir: &Path) -> crate::SshMount {
    crate::SshMount {
        is_ssh: true,
        host_alias: entry.alias().to_string(),
        mount_path: dir.to_path_buf(),
        mounted_at: std::time::SystemTime::now(),
        return_dir: dir.parent().unwrap().to_path_buf(),
        remote_label: String::new(),
        remote_root: String::new(),
        remote_os_icon: None,
    }
}

/// The places view listing the folder `Music` as bookmark and as the files of
/// the SSH host `box00`, which is mounted there; `box01` is not mounted.
fn view_with_all_groups() -> (tempfile::TempDir, App) {
    let (dir, mut app) = places_view();
    let music = dir.path().join("Music");
    app.bookmarks.cache = vec![(0, None), (1, Some(music.clone()))];
    app.remote.entries = ssh_hosts(2);
    let mount = mounted_host(&app.remote.entries[0], &music);
    app.remote.ssh_mounts.push(mount);
    app.places.shown = PlacesGroup::ALL.to_vec();
    app.list_places();
    (dir, app)
}

#[test]
fn the_sidebar_lists_the_groups_that_are_chosen_and_not_empty() {
    use PlacesGroup::{Bookmarks, Places, Remotes};
    let (_dir, mut app) = view_with_all_groups();
    // Nothing was looked up for the places.
    for (shown, title, rows) in [
        (vec![Places], "Places", vec![]),
        (vec![], "Places", vec![]),
        (vec![Bookmarks], "Bookmarks", vec!["Music"]),
        (
            vec![Places, Remotes],
            "Remote mounts",
            vec!["box00", "box01"],
        ),
        (
            vec![Places, Bookmarks, Remotes],
            "Bookmarks",
            vec!["Music", "Remote mounts", "box00", "box01"],
        ),
    ] {
        app.places.shown = shown;
        app.list_places();
        let labels: Vec<&str> = app.places.list.iter().map(|p| p.label.as_str()).collect();
        assert_eq!(labels, rows);
        let (buf, _) = draw(&mut app, SCREEN);
        assert_eq!(find(&buf, &format!("╭ {title} ")), Some((0, 1)));
        assert_eq!(find(&buf, "(empty)").is_some(), rows.is_empty());
    }
}

#[test]
fn a_heading_joins_the_frame_and_cannot_be_opened() {
    let (dir, mut app) = view_with_all_groups();
    for no_color in [false, true] {
        app.no_color = no_color;
        for focus in [PreviewPaneFocus::Folder, PreviewPaneFocus::Places] {
            app.preview.pane_focus = focus;
            let (buf, _) = draw(&mut app, SCREEN);
            let right = app.places.area.unwrap().right() - 1;
            assert_eq!(find(&buf, "├ Remote mounts "), Some((0, 3)));
            assert_eq!(buf[(right, 3)].symbol(), "┤");
            assert_eq!(buf[(right, 3)].fg, buf[(right, 2)].fg);
        }
    }
    let press = |app: &mut App, code| assert!(app.handle_places_key(KeyEvent::from(code)));
    for (code, row) in [
        (KeyCode::Down, 2),
        (KeyCode::Down, 3),
        (KeyCode::Down, 3),
        (KeyCode::Up, 2),
        (KeyCode::Up, 0),
        (KeyCode::Up, 0),
        (KeyCode::End, 3),
    ] {
        press(&mut app, code);
        assert_eq!(app.places.cursor, row, "after {code:?}");
    }
    app.preview.pane_focus = PreviewPaneFocus::Folder;
    click(&mut app, (4, 3));
    assert_eq!(app.left.dir, dir.path());
    assert!(app.places_focused());
}

#[test]
fn a_mounted_remote_opens_from_the_sidebar_and_others_are_dim() {
    let (dir, mut app) = view_with_all_groups();
    let theme = *ui::theme::theme_spec(app.active_theme);
    let (buf, _) = draw(&mut app, SCREEN);
    let name_color = |label| buf[find_entry(&buf, label).unwrap()].fg;
    assert_eq!(name_color("box00"), theme.icon_default_dir);
    assert_eq!(name_color("box01"), theme.text_dim);

    click(&mut app, find_entry(&buf, "box00").unwrap());
    let music = dir.path().join("Music");
    assert_eq!(app.left.dir, music);
    assert_eq!(app.remote.ssh_mounts[0].return_dir, dir.path());

    // The folder is listed twice: the highlighted row is the one opened. Opening
    // it looked up everything anew, so set that again.
    app.places.shown = vec![PlacesGroup::Bookmarks, PlacesGroup::Remotes];
    app.bookmarks.cache = vec![(1, Some(music))];
    app.remote.entries = ssh_hosts(2);
    app.list_places();
    for cursor in [0, 2] {
        app.places.cursor = cursor;
        assert_eq!(app.current_place(), Some(cursor));
    }
    app.places.cursor = 3;
    assert_eq!(app.current_place(), Some(0));
}

#[test]
fn the_cursor_of_the_sidebar_stays_on_its_place_when_others_come_and_go() {
    let (dir, mut app) = view_with_all_groups();
    app.places.cursor = 3;
    app.remote.entries.insert(
        0,
        RemoteEntry::Rclone {
            name: "new".into(),
            rtype: "s3".into(),
        },
    );
    app.list_places();
    assert_eq!(app.places.list[app.places.cursor].label, "box01");
    app.bookmarks.cache.clear();
    app.list_places();
    assert_eq!(app.places.list[app.places.cursor].label, "box01");
    // What it was on is gone, and a heading took its row.
    app.places.cursor = 1;
    app.bookmarks.cache = vec![(1, Some(dir.path().to_path_buf()))];
    app.remote.entries.remove(1);
    app.list_places();
    assert_eq!(app.places.cursor, 2);
    app.places.shown.clear();
    app.list_places();
    assert_eq!(app.places.cursor, 0);
    assert!(app.handle_places_key(KeyEvent::from(KeyCode::Down)));
    assert!(app.handle_places_key(KeyEvent::from(KeyCode::Enter)));
}

#[test]
fn the_groups_of_the_sidebar_are_turned_on_and_off_in_the_settings() {
    use PlacesGroup::{Bookmarks, Places, Remotes};
    let dir = dir_with(&["a"]);
    let mut app = app_in(dir.path());
    app.panel_tab = 7;
    app.mode = AppMode::Settings;
    app.places.shown = vec![Places, Remotes];
    let rows = ["Places   ", "Bookmarks   ", "Remote mounts   "];
    for height in [24, 12] {
        for (i, label) in rows.iter().enumerate() {
            // Also scrolls there, if the panel is too long for the screen.
            app.select_settings_row(crate::app_ai::AI_SETTINGS_ROWS + i);
            let screen = Rect::new(0, 0, 80, height);
            let (buf, _) = draw(&mut app, screen);
            let at = find(&buf, label).unwrap();
            let on = row_text(&buf, at.1).contains(" On ");
            assert_eq!(on, *label != "Bookmarks   ", "{label} at {height}");
            assert!(find(&buf, "on/off").is_some());

            app.select_settings_row(99);
            draw(&mut app, screen);
            if height == 24 {
                let key = app.clickable_key_from_tabbed_row(at.0, at.1, screen);
                assert_eq!(key.unwrap().code, KeyCode::Enter);
                assert!(app.selected_places_group() == Some(PlacesGroup::ALL[i]));
                // A click on the blank line above the rows hits none.
                let blank = app.clickable_key_from_tabbed_row(at.0, at.1 - i as u16 - 1, screen);
                assert!(blank.is_none());
            }
        }
    }
    app.select_settings_row(3);
    assert!(app.selected_places_group().is_none());

    assert_eq!(Bookmarks.toggled_in(&[Remotes]), [Bookmarks, Remotes]);
    assert_eq!(Remotes.toggled_in(&[Places, Remotes]), [Places]);
    assert_eq!(Places.toggled_in(&[Places]), []);
}

#[test]
fn the_places_view_comes_after_the_dual_panels() {
    let dir = dir_with(&["aa"]);
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    let mut app = app_in(dir.path());
    app.cycle_view_mode();
    assert!(app.view_mode == ViewMode::Preview);
    app.cycle_view_mode();
    assert!(app.view_mode == ViewMode::DualPanel);
    app.active_panel = DualPanelSide::Right;
    app.try_enter_dir_on_active_panel(sub.clone());
    app.cycle_view_mode();
    assert!(app.view_mode == ViewMode::Places);
    assert_eq!(app.left.dir, sub, "the folder of the active panel");
    assert!(app.places.list.contains(&Place::folder("Root", "/".into())));
    draw(&mut app, SCREEN);
    assert!(app.places.area.is_some());

    app.cycle_pane_focus(false);
    app.cycle_view_mode();
    assert!(app.view_mode == ViewMode::Normal);
    draw(&mut app, SCREEN);
    assert!(app.places.area.is_none() && !app.places_focused());
    assert!(app.preview.target_path.is_none());
}

#[test]
fn the_border_next_to_the_sidebar_can_be_moved() {
    let (_dir, mut app) = places_view();
    for percent in [20, 50, 80] {
        app.split_percent.places = percent;
        let (buf, _) = draw(&mut app, SCREEN);
        let sidebar = app.places.area.unwrap();
        let (list, preview) = app.preview_pane_frame_areas(SCREEN).unwrap();
        assert_eq!(list.x, sidebar.right());
        assert_eq!(buf[(preview.x, 1)].symbol(), "╭");
        let share = preview.x - list.x;
        let expected = (80 - sidebar.width) * percent / 100;
        assert!(share.abs_diff(expected) <= 1, "{share} of {expected}");
    }
}

#[test]
fn the_install_dialog_offers_each_package_manager_there_is() {
    use crate::integration::installer::{Installer, PackageManager::*};
    use crossterm::event::KeyEvent;
    let dir = dir_with(&["aa"]);
    let mut app = app_in(dir.path());
    let installer = |manager| Installer {
        manager,
        runner: vec![format!("/usr/bin/{}", manager.command())],
        package: "git-delta",
    };
    let brew = "brew install git-delta";
    let apt = "apt-get install git-delta";
    let cargo = "cargo install --locked git-delta";
    for (managers, shown, keys) in [
        (
            vec![Homebrew, Apt, Cargo],
            vec![brew, apt, cargo],
            vec!['b', 'a', 'c'],
        ),
        (vec![Apt, Cargo], vec![apt, cargo], vec!['a', 'c']),
        (vec![Apt], vec![apt], vec!['y']),
        (vec![Homebrew], vec![brew], vec!['y']),
        (vec![Cargo], vec![cargo], vec!['y']),
        (vec![], vec!["Homebrew is not installed"], vec!['y']),
    ] {
        app.integration.install_key = Some("delta".to_string());
        app.integration.installers = managers.into_iter().map(installer).collect();
        app.mode = AppMode::ConfirmIntegrationInstall;
        let (buf, _) = draw(&mut app, SCREEN);
        let screen: String = (0..SCREEN.height).map(|y| row_text(&buf, y)).collect();
        for command in [brew, apt, cargo] {
            assert_eq!(screen.contains(command), shown.contains(&command));
        }
        assert!(shown.iter().all(|text| screen.contains(text)), "{screen}");
        for (i, key) in keys.iter().enumerate() {
            for _ in 0..i {
                app.dialog_button_key(KeyEvent::from(KeyCode::Tab));
            }
            let pressed = app.dialog_button_key(KeyEvent::from(KeyCode::Enter));
            assert_eq!(pressed.map(|k| k.code), Some(KeyCode::Char(*key)));
        }
    }
}

#[test]
fn dialogs_with_buttons_work_the_same() {
    use crossterm::event::KeyEvent;
    let dir = dir_with(&["aa"]);
    let mut app = app_in(dir.path());
    app.organize.plan = Some(crate::OrganizePlan {
        folders: Vec::new(),
        moves: Vec::new(),
    });
    let [confirm, ..] = plugin_dialogs();
    let press = |app: &mut App, code| app.dialog_button_key(KeyEvent::from(code)).map(|k| k.code);
    // What Enter does at first, and on the first and last button.
    for (mode, at_first, first, last, label) in [
        (
            AppMode::ConfirmDownloadOverwrite,
            'y',
            'y',
            None,
            "Overwrite",
        ),
        (AppMode::ConfirmExtract, 'y', 'y', None, "Extract"),
        (
            AppMode::ConfirmIntegrationInstall,
            'y',
            'y',
            None,
            "Install",
        ),
        (AppMode::ConfirmDeleteBookmark, 'y', 'y', None, "Delete"),
        (AppMode::Organize, 'y', 'y', None, "Move files"),
        (AppMode::ConfirmQuit, '\x1b', 'y', None, "Stop and quit"),
        (AppMode::PasteConflict, 's', 'o', None, "Overwrite"),
        (AppMode::PluginDialog, 'n', 'y', Some('n'), "Yes"),
    ] {
        if mode == AppMode::PluginDialog {
            app.open_plugin_dialog(1, "p".to_string(), confirm.clone(), false);
        }
        app.mode = mode;
        let code = |c| match c {
            '\x1b' => KeyCode::Esc,
            c => KeyCode::Char(c),
        };
        assert_eq!(press(&mut app, KeyCode::Enter), Some(code(at_first)));
        for _ in 0..5 {
            assert_eq!(press(&mut app, KeyCode::Left), None);
        }
        assert_eq!(press(&mut app, KeyCode::Enter), Some(code(first)));
        for _ in 0..5 {
            assert_eq!(press(&mut app, KeyCode::Tab), None);
        }
        let last = last.map_or(KeyCode::Esc, code);
        assert_eq!(press(&mut app, KeyCode::Enter), Some(last));
        // The focus is back where it was for the next dialog.
        assert_eq!(press(&mut app, KeyCode::Enter), Some(code(at_first)));

        for width in [30, 80] {
            let (buf, _) = draw(&mut app, Rect::new(0, 0, width, 24));
            let at = (0..23)
                .rev()
                .find_map(|y| {
                    let row = row_text(&buf, y);
                    let start = row.find(&format!(" {label} "))?;
                    Some((UnicodeWidthStr::width(&row[..start]) as u16 + 1, y))
                })
                .expect("a button, not in the footer");
            let screen = Rect::new(0, 0, width, 24);
            let event = crossterm::event::MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: at.0,
                row: at.1,
                modifiers: KeyModifiers::NONE,
            };
            let key = app.handle_mouse_event(event, screen).map(|key| key.code);
            assert_eq!(key, Some(code(first)), "{label} at {width}");
        }
    }
}

#[test]
fn search_rows_show_the_file_name_and_the_match() {
    let dir = dir_with(&[]);
    let mut app = app_in(dir.path());
    app.panel_tab = 1;
    app.mode = AppMode::InternalSearch;
    let folders = "projects/webapp/src/components/navigation/sidebar/internal/deeply/nested/";
    let line = format!("{}needle{}", "a ".repeat(100), " b".repeat(100));
    app.search.results = vec![
        crate::InternalSearchResult::Filename {
            rel_path: format!("{folders}main-controller.rs").into(),
            match_ranges: vec![(folders.len(), folders.len() + 4)],
        },
        crate::InternalSearchResult::Content {
            rel_path: format!("{folders}other-controller.rs").into(),
            line_number: 12,
            line_text: line,
            match_ranges: vec![(200, 206)],
        },
    ];
    for selected in 0..2 {
        app.search.selected = selected;
        let (buf, _) = draw(&mut app, SCREEN);
        for text in ["/nested/", "main-controller.rs", ".rs:12: ", "needle"] {
            assert!(find(&buf, text).is_some(), "{text}");
        }
    }
}

#[test]
fn the_footer_of_every_panel_shows_how_to_close_it() {
    let dir = dir_with(&["a"]);
    let mut app = app_in(dir.path());
    app.remote.entries = ssh_hosts(2);
    app.refresh_integration_rows_cache();
    for nerd_font in [false, true] {
        app.nerd_font_active = nerd_font;
        for (mode, tab) in [
            (AppMode::InternalSearch, 1),
            (AppMode::Bookmarks, 2),
            (AppMode::SshPicker, 3),
            (AppMode::SortMenu, 4),
            (AppMode::Themes, 4),
            (AppMode::Settings, 5),
            (AppMode::Integrations, 6),
            (AppMode::Plugins, 6),
            (AppMode::Shortcuts, 8),
            (AppMode::Help, 9),
        ] {
            app.mode = mode;
            app.panel_tab = tab;
            for width in [50, 80, 120] {
                let (buf, _) = draw(&mut app, Rect::new(0, 0, width, 24));
                assert!(find(&buf, "close").is_some(), "tab {tab} at {width}");
                let escape = |zone: &&(KeyEvent, u16, u16, u16)| zone.0.code == KeyCode::Esc;
                let zone = app.footer_shortcut_zones.iter().find(escape).unwrap();
                let text: String = (zone.1..zone.2)
                    .map(|x| buf[(x, zone.3)].symbol())
                    .collect();
                assert!(text.contains("Esc") && text.contains("close"), "{text}");
            }
        }
    }
}

#[test]
fn a_failed_mount_is_explained_in_the_picker() {
    let dir = dir_with(&["a"]);
    let mut app = app_in(dir.path());
    app.panel_tab = 3;
    app.mode = AppMode::SshPicker;
    for hosts in [3, 40] {
        app.remote.entries = ssh_hosts(hosts);
        app.remote.picker_selection = hosts - 1;
        let reason = "ssh: Could not resolve hostname example.org: \
            Temporary failure in name resolution";
        app.remote.failed = Some((app.remote.entries[hosts - 1].clone(), reason.into()));
        let (buf, _) = draw(&mut app, SCREEN);
        for text in ["failed", "Could not mount box", "resolution"] {
            assert!(find(&buf, text).is_some(), "{text}");
        }
        // Clicks still hit the rows seen, and none hits the message.
        let row = format!("box{:02}", hosts - 2);
        let message = find(&buf, "Could not mount box").unwrap();
        assert!(click(&mut app, message).is_none());
        assert!(click(&mut app, find(&buf, &row).unwrap()).is_some());
        assert_eq!(app.remote.picker_selection, hosts - 2);
    }
    app.close_tabbed_overlay();
    assert!(app.remote.failed.is_none() && app.mode == AppMode::Browsing);
}

#[test]
fn clicks_in_search_hit_the_result_seen_whatever_is_above_it() {
    let dir = dir_with(&["a"]);
    let mut app = app_in(dir.path());
    app.panel_tab = 1;
    app.mode = AppMode::InternalSearch;
    app.search.results = (0..60)
        .map(|i| crate::InternalSearchResult::Content {
            rel_path: format!("hit{i:02}").into(),
            line_number: 1,
            line_text: "text".into(),
            match_ranges: vec![(0, 4)],
        })
        .collect();
    app.search.scope = crate::InternalSearchScope::Content;
    for (truncated, note, menu) in [
        (false, None, false),
        (true, None, false),
        (true, Some("Incomplete: only the first 60 matches"), false),
        (false, None, true),
    ] {
        app.search.candidates_truncated = truncated;
        app.search.content_limit_note = note.map(str::to_string);
        app.search.limits_menu_open = menu;
        app.search.selected = 40;
        let (buf, _) = draw(&mut app, SCREEN);
        assert!(find(&buf, "41 of 60").is_some());
        // The selected result is in view, just above the footer.
        let at = find(&buf, "hit40").unwrap();
        assert!(click(&mut app, (at.0, at.1 - 2)).is_some());
        assert_eq!(app.search.selected, 38);
    }
}

#[test]
fn an_empty_search_says_why() {
    let dir = dir_with(&["a"]);
    let mut app = app_in(dir.path());
    app.panel_tab = 1;
    app.mode = AppMode::InternalSearch;
    app.search.candidates_pending = true;
    let shows = |app: &mut App, text: &str| {
        let (buf, _) = draw(app, SCREEN);
        assert!(find(&buf, text).is_some(), "{text}");
        assert_eq!(find(&buf, "No matches").is_some(), text == "No matches");
    };
    shows(&mut app, "Looking for files");
    shows(&mut app, "file name or /regex/");
    app.search.candidates_pending = false;
    shows(&mut app, "There are no files here");
    app.search.candidates = vec!["a".into()];
    app.input_buffer = "re:(".into();
    app.refresh_internal_search_results();
    shows(&mut app, "not a valid regular expression");
    app.input_buffer = "zzz".into();
    app.refresh_internal_search_results();
    shows(&mut app, "No matches");
    app.input_buffer.clear();
    app.toggle_internal_search_scope();
    shows(&mut app, "Type the text to look for");
}

#[test]
fn the_remotes_footer_fits_the_selected_row() {
    let dir = dir_with(&["a"]);
    let mut app = app_in(dir.path());
    app.panel_tab = 3;
    app.mode = AppMode::SshPicker;
    let long = "production-database-replica-eu-west";
    app.remote.entries = ssh_hosts(1);
    app.remote.entries.extend([
        RemoteEntry::Rclone {
            name: long.into(),
            rtype: "drive".into(),
        },
        RemoteEntry::ArchiveMount {
            archive_name: "a.zip".into(),
            mount_path: "/tmp/a".into(),
        },
        RemoteEntry::LocalMount {
            name: "usb".into(),
            mount_path: "/media/usb".into(),
            source: "media".into(),
        },
    ]);
    for (row, keys) in [
        "Enter mount  s ssh shell",
        "Enter mount",
        "Enter open  u unmount",
        "Enter open",
    ]
    .into_iter()
    .enumerate()
    {
        app.remote.picker_selection = row;
        let (buf, _) = draw(&mut app, Rect::new(0, 0, 100, 24));
        assert!(find(&buf, long).is_some(), "there is room for the name");
        let footer = row_text(&buf, find(&buf, "Esc close").unwrap().1);
        assert!(footer.contains(&format!("{keys}  ")), "{footer}");
        for other in ["ssh shell", "unmount"] {
            assert_eq!(footer.contains(other), keys.contains(other), "{footer}");
        }
    }
}

#[test]
fn the_plugins_panel_names_its_columns_and_marks_failures() {
    use crate::ui::panels::{OverlayChrome, PluginRow, render_plugins_overlay};
    let row = |i: usize| PluginRow {
        name: format!("plugin{i:02}"),
        key: (i == 1).then(|| "Ctrl+Y".to_string()),
        state: if i == 30 { "error" } else { "active" },
        detail: "detail".into(),
    };
    let rows: Vec<PluginRow> = (0..40).map(row).collect();
    let show = |selected: usize| {
        let mut terminal = Terminal::new(TestBackend::new(60, 20)).unwrap();
        let chrome = OverlayChrome {
            anchor: Rect::new(0, 0, 60, 20),
            panel_tab: 6,
            theme_id: ui::theme::theme_by_name("nord"),
            nerd_font: false,
        };
        terminal
            .draw(|f| render_plugins_overlay(f, chrome, &rows, selected, false, &mut Vec::new()))
            .unwrap();
        terminal.backend().buffer().clone()
    };
    let buf = show(1);
    let (key, state) = (find(&buf, "Key").unwrap(), find(&buf, "State").unwrap());
    assert_eq!(
        find(&buf, "Plugin").unwrap().0,
        find(&buf, "plugin01").unwrap().0
    );
    assert_eq!(find(&buf, "Ctrl+Y").unwrap(), (key.0, key.1 + 2));
    assert_eq!(buf[(state.0, state.1 + 1)].symbol(), "o");

    // The headers stay while the list scrolls, and a failure stands out.
    let buf = show(30);
    assert!(find(&buf, "State").is_some());
    let (name, error) = (
        find(&buf, "plugin30").unwrap(),
        find(&buf, "error").unwrap(),
    );
    assert_eq!(buf[error].bg, buf[name].bg);
    assert_ne!(buf[error].fg, buf[name].fg);
}
