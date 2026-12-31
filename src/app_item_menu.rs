//! The menu of actions for an item, opened by clicking the selected row.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Position;
use ratatui::{prelude::*, widgets::*};
use unicode_width::UnicodeWidthStr;

use crate::util::format::truncate_display_width;
use crate::util::keymap::{Action, KeyCombo};
use crate::util::list::{cursor_down, cursor_up};
use crate::{App, AppMode, MAIN_LIST_DOUBLE_CLICK_WINDOW_MS};

/// What a row of the menu does, as if done without the menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ItemCommand {
    /// Press one of the keys that can't be rebound.
    Key(KeyCode),
    Action(Action),
}

struct Row {
    label: String,
    combo: KeyCombo,
    command: ItemCommand,
}

pub(crate) struct ItemMenu {
    /// The item the menu was opened for.
    path: PathBuf,
    title: String,
    rows: Vec<Row>,
    selected: usize,
    /// Where and when the click was that opened the menu.
    clicked: Position,
    opened: Instant,
    /// Where the rows were drawn, and the first one shown.
    list: Rect,
    first: usize,
}

impl App {
    /// Open the menu for the item under the cursor, next to `clicked`.
    pub(crate) fn open_item_menu(&mut self, clicked: Position) {
        let Some(path) = self.active_selected_entry_path() else {
            return;
        };
        self.item_menu = Some(ItemMenu {
            title: crate::util::classify::display_name(&path),
            rows: self.item_menu_rows(&path),
            path,
            selected: 0,
            clicked,
            opened: Instant::now(),
            list: Rect::default(),
            first: 0,
        });
        self.mode = AppMode::ItemMenu;
    }

    /// The actions that make sense for the item at `path`, which the cursor is
    /// on. Those that apply to the marked items instead say so.
    fn item_menu_rows(&self, path: &std::path::Path) -> Vec<Row> {
        let panel = self.active_panel_state();
        let is_dir = panel.cursor_on_dir();
        let is_file = !is_dir && !crate::util::classify::is_special_file(path);
        let marked = panel.marked_indices.len();
        let on_marked = |verb: &str| match marked {
            0 => verb.to_string(),
            n => format!("{verb} ({n} marked)"),
        };

        let mut rows = vec![Row {
            label: "Open".to_string(),
            combo: KeyCombo::new(KeyCode::Enter, KeyModifiers::NONE),
            command: ItemCommand::Key(KeyCode::Enter),
        }];
        let mut add = |label: String, action: Action| {
            rows.push(Row {
                label,
                combo: self.keymap.combo_for(action),
                command: ItemCommand::Action(action),
            });
        };

        if is_file {
            add("View".into(), Action::ViewFile);
            add("Edit".into(), Action::Edit);
        }
        add("Open with default app".into(), Action::OpenDefault);
        if is_dir {
            add(on_marked("Expand tree"), Action::TreeExpand);
            if self.tree.expansion_levels.contains_key(path) {
                add(on_marked("Collapse tree"), Action::TreeCollapse);
            }
        }

        if self.is_dual_panel_mode() {
            add(on_marked("Copy to other panel"), Action::Copy);
            add(on_marked("Move to other panel"), Action::Move);
        } else {
            add(on_marked("Copy"), Action::Copy);
        }
        if !self.clipboard.is_empty() {
            let n = self.clipboard.len();
            add(format!("Paste {n} copied here"), Action::Paste);
            if !self.is_dual_panel_mode() {
                add(format!("Move {n} copied here"), Action::Move);
            }
        }
        if marked < 2 || self.integration_active("vidir") {
            add(on_marked("Rename"), Action::Rename);
        }
        add(on_marked("Delete"), Action::Delete);

        let targets = panel.marked_or_cursor_paths();
        if targets.iter().all(|t| Self::is_supported_archive(t)) {
            add(on_marked("Extract"), Action::Zip);
        } else if self.integration_active("zip") {
            add(on_marked("Compress"), Action::Zip);
        }
        if marked > 0 || is_file {
            add(on_marked("Toggle executable"), Action::ToggleExec);
        }
        if is_file && self.integration_active("age") {
            let verb = if Self::is_age_protected_file(path) {
                "Decrypt"
            } else {
                "Encrypt"
            };
            add(format!("{verb} with age"), Action::AgeProtect);
        }

        add(on_marked("Copy path"), Action::CopyPaths);
        add(on_marked("Edit note"), Action::NoteEdit);
        let is_marked = panel.marked_indices.contains(&panel.selected_index);
        if is_file && marked == 1 && !is_marked && self.integration_active("delta") {
            add("Compare with marked".into(), Action::DeltaCompare);
        }
        if is_file && (self.integration_active("tmux") || self.integration_active("zellij")) {
            add("Split shell + preview".into(), Action::SplitLess);
            add("Split shell + edit".into(), Action::SplitEditor);
        }
        rows.push(Row {
            label: if is_marked { "Unmark" } else { "Mark" }.to_string(),
            combo: KeyCombo::char(' '),
            command: ItemCommand::Key(KeyCode::Char(' ')),
        });
        rows
    }

    fn close_item_menu(&mut self) {
        self.item_menu = None;
        self.mode = AppMode::Browsing;
    }

    /// The command to run for `key`, if it chose one; the menu is closed then.
    pub(crate) fn item_menu_key(&mut self, key: KeyEvent) -> Option<ItemCommand> {
        let Some(menu) = &mut self.item_menu else {
            self.mode = AppMode::Browsing;
            return None;
        };
        let chosen = match key.code {
            KeyCode::Up | KeyCode::BackTab => {
                cursor_up(&mut menu.selected);
                return None;
            }
            KeyCode::Down | KeyCode::Tab => {
                cursor_down(&mut menu.selected, menu.rows.len());
                return None;
            }
            KeyCode::Home | KeyCode::PageUp => {
                menu.selected = 0;
                return None;
            }
            KeyCode::End | KeyCode::PageDown => {
                menu.selected = menu.rows.len().saturating_sub(1);
                return None;
            }
            KeyCode::Esc | KeyCode::Left => {
                self.close_item_menu();
                return None;
            }
            KeyCode::Enter => menu.selected,
            // The keys shown in the menu.
            _ => {
                let combo = KeyCombo::from_event(key);
                menu.rows.iter().position(|row| row.combo == combo)?
            }
        };
        let command = menu.rows.get(chosen)?.command;
        let path = menu.path.clone();
        // The list may have been refreshed meanwhile, and the item be gone.
        let same_item = self.active_selected_entry_path() == Some(path);
        self.close_item_menu();
        if !same_item {
            self.set_status("the item is no longer there");
            return None;
        }
        Some(command)
    }

    /// Mouse events while the menu is open. Clicking a row chooses it, by way
    /// of the returned key; clicking elsewhere closes the menu.
    pub(crate) fn item_menu_mouse(&mut self, mouse: MouseEvent) -> Option<KeyEvent> {
        let menu = self.item_menu.as_mut()?;
        match mouse.kind {
            MouseEventKind::ScrollUp => cursor_up(&mut menu.selected),
            MouseEventKind::ScrollDown => cursor_down(&mut menu.selected, menu.rows.len()),
            MouseEventKind::Down(MouseButton::Left) => {
                let at = Position::new(mouse.column, mouse.row);
                // The second click of a double-click, which opens the item.
                if at == menu.clicked
                    && menu.opened.elapsed()
                        <= Duration::from_millis(MAIN_LIST_DOUBLE_CLICK_WINDOW_MS)
                {
                    self.close_item_menu();
                    self.active_panel_state_mut().list_last_click = None;
                    return Some(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
                }
                let row = menu.first + mouse.row.saturating_sub(menu.list.y) as usize;
                if menu.list.contains(at) && row < menu.rows.len() {
                    menu.selected = row;
                    return Some(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
                }
                self.close_item_menu();
            }
            MouseEventKind::Down(_) => self.close_item_menu(),
            _ => {}
        }
        None
    }
}

/// Draw the menu within `screen`, which excludes the footer: that is drawn
/// later and would cover it.
pub(crate) fn render_item_menu(f: &mut Frame, app: &mut App, screen: Rect) {
    let theme = crate::ui::theme::theme_spec(app.active_theme);
    let Some(menu) = &mut app.item_menu else {
        return;
    };
    let normal = Style::default().fg(theme.text_normal);
    let dim = Style::default().fg(theme.text_dim);

    let keys: Vec<String> = menu.rows.iter().map(|row| row.combo.label()).collect();
    let label_width = menu.rows.iter().map(|row| row.label.width()).max();
    let key_width = keys.iter().map(|key| key.width()).max();
    // Two columns between label and key; borders and padding around them.
    let width = (label_width.unwrap_or(0) + 2 + key_width.unwrap_or(0) + 4) as u16;
    let width = width.min(screen.width);
    let height = (menu.rows.len() as u16 + 2).min(screen.height);
    // Beside the pointer, or as close to it as fits.
    let area = Rect::new(
        (menu.clicked.x + 1).min(screen.right() - width),
        (menu.clicked.y + 1).min(screen.bottom() - height),
        width,
        height,
    );
    let title = truncate_display_width(&menu.title, (width as usize).saturating_sub(4));
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.border))
        .title(format!(" {title} "))
        .title_style(normal);
    menu.list = block.inner(area);
    crate::ui::panels::clear_for_dialog(f, area, theme);
    f.render_widget(block, area);

    let shown = menu.list.height as usize;
    menu.first = (menu.selected + 1).saturating_sub(shown);
    let lines: Vec<Line> = menu
        .rows
        .iter()
        .zip(&keys)
        .enumerate()
        .skip(menu.first)
        .take(shown)
        .map(|(i, (row, key))| {
            let gap = (menu.list.width as usize)
                .saturating_sub(row.label.width() + key.width() + 2)
                .max(1);
            let line = Line::from(vec![
                Span::styled(format!(" {}{}", row.label, " ".repeat(gap)), normal),
                Span::styled(format!("{key} "), dim),
            ]);
            if i == menu.selected {
                let selected = Style::default()
                    .bg(theme.bg_selected)
                    .fg(theme.selection_fg());
                line.spans
                    .into_iter()
                    .map(|span| span.patch_style(selected))
                    .collect()
            } else {
                line
            }
        })
        .collect();
    f.render_widget(Paragraph::new(lines), menu.list);
}
