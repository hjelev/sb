//! The dialogs plugins open with `sb.confirm`, `sb.input` and `sb.pick`. The
//! plugin's command is paused meanwhile (see `plugin::runtime`).

use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{prelude::*, widgets::*};
use unicode_width::UnicodeWidthStr;

use crate::plugin::{Answer, Dialog};
use crate::util::format::input_view;
use crate::util::list::{cursor_down, cursor_up};
use crate::{App, AppMode};

/// Keys are ignored this long after a dialog opened out of the blue: they were
/// meant for what was there before.
const GRACE: Duration = Duration::from_millis(400);

pub(crate) struct PluginDialog {
    /// Of the paused command.
    token: u64,
    plugin: String,
    dialog: Dialog,
    /// Row among the matches of a `Pick`.
    selected: usize,
    keys_from: Instant,
}

/// What a key did in a dialog.
pub(crate) enum DialogKey {
    /// Resume the plugin's command `token`.
    Answer {
        token: u64,
        plugin: String,
        answer: Answer,
    },
    /// The key is for the text field.
    Text,
    Ignored,
}

/// Indices of the items that contain `filter`, ignoring case.
fn matches(items: &[String], filter: &str) -> Vec<usize> {
    let filter = filter.to_lowercase();
    (0..items.len())
        .filter(|&i| items[i].to_lowercase().contains(&filter))
        .collect()
}

impl App {
    /// `unexpected`: not in direct response to a key.
    pub(crate) fn open_plugin_dialog(
        &mut self,
        token: u64,
        plugin: String,
        dialog: Dialog,
        unexpected: bool,
    ) {
        let text = match &dialog {
            Dialog::Input { prefill, .. } => prefill.clone(),
            _ => String::new(),
        };
        self.begin_input_edit(AppMode::PluginDialog, text);
        let now = Instant::now();
        self.plugin_dialog = Some(PluginDialog {
            token,
            plugin,
            dialog,
            selected: 0,
            keys_from: if unexpected { now + GRACE } else { now },
        });
    }

    /// Bring back a dialog that another one (like that for quitting) replaced,
    /// and drop one whose command is gone.
    pub(crate) fn check_plugin_dialog(&mut self) {
        let Some(open) = &self.plugin_dialog else {
            return;
        };
        if !self.plugins.is_paused(open.token) {
            self.close_plugin_dialog();
        } else if self.mode == AppMode::Browsing {
            self.mode = AppMode::PluginDialog;
        }
    }

    fn close_plugin_dialog(&mut self) {
        self.plugin_dialog = None;
        if self.mode == AppMode::PluginDialog {
            self.clear_input_edit();
            self.mode = AppMode::Browsing;
        }
    }

    pub(crate) fn plugin_dialog_key(&mut self, key: KeyEvent) -> DialogKey {
        let Some(open) = &mut self.plugin_dialog else {
            self.mode = AppMode::Browsing;
            return DialogKey::Ignored;
        };
        if Instant::now() < open.keys_from {
            return DialogKey::Ignored;
        }
        let answer = match (&open.dialog, key.code) {
            (Dialog::Confirm { .. }, KeyCode::Char('y' | 'Y')) => Answer::Confirm(true),
            (Dialog::Confirm { .. }, KeyCode::Char('n' | 'N') | KeyCode::Enter | KeyCode::Esc) => {
                Answer::Confirm(false)
            }
            (Dialog::Confirm { .. }, _) => return DialogKey::Ignored,
            (Dialog::Input { .. }, KeyCode::Enter) => {
                Answer::Input(Some(self.input_buffer.clone()))
            }
            (Dialog::Input { .. }, KeyCode::Esc) => Answer::Input(None),
            (Dialog::Input { .. }, _) => return DialogKey::Text,
            (Dialog::Pick { .. }, KeyCode::Esc) => Answer::Pick(None),
            (Dialog::Pick { items, .. }, code) => {
                let found = matches(items, &self.input_buffer);
                match code {
                    KeyCode::Enter => match found.get(open.selected) {
                        Some(&item) => Answer::Pick(Some(item)),
                        None => return DialogKey::Ignored,
                    },
                    KeyCode::Up | KeyCode::BackTab => {
                        cursor_up(&mut open.selected);
                        return DialogKey::Ignored;
                    }
                    KeyCode::Down | KeyCode::Tab => {
                        cursor_down(&mut open.selected, found.len());
                        return DialogKey::Ignored;
                    }
                    KeyCode::PageUp => {
                        open.selected = open.selected.saturating_sub(10);
                        return DialogKey::Ignored;
                    }
                    KeyCode::PageDown => {
                        open.selected = (open.selected + 10).min(found.len().saturating_sub(1));
                        return DialogKey::Ignored;
                    }
                    KeyCode::Char(_) | KeyCode::Backspace | KeyCode::Delete => {
                        // The matches change.
                        open.selected = 0;
                        return DialogKey::Text;
                    }
                    _ => return DialogKey::Text,
                }
            }
        };
        let (token, plugin) = (open.token, open.plugin.clone());
        self.close_plugin_dialog();
        DialogKey::Answer {
            token,
            plugin,
            answer,
        }
    }

    pub(crate) fn scroll_plugin_dialog(&mut self, up: bool) {
        if let Some(PluginDialog {
            dialog: Dialog::Pick { items, .. },
            selected,
            ..
        }) = &mut self.plugin_dialog
        {
            if up {
                cursor_up(selected);
            } else {
                cursor_down(selected, matches(items, &self.input_buffer).len());
            }
        }
    }
}

/// `width` x `height`, or what fits, in the middle of `screen`.
fn centered(screen: Rect, width: usize, height: usize) -> Rect {
    let width = (width.min(u16::MAX as usize) as u16).min(screen.width);
    let height = (height.min(u16::MAX as usize) as u16).min(screen.height);
    Rect::new(
        (screen.width - width) / 2,
        (screen.height - height) / 2,
        width,
        height,
    )
}

pub(crate) fn render_plugin_dialog(f: &mut Frame, app: &mut App) {
    let theme = crate::ui::theme::theme_spec(app.active_theme);
    let screen = f.area();
    app.clamp_input_cursor();
    let Some(open) = &app.plugin_dialog else {
        return;
    };
    let normal = Style::default().fg(theme.text_normal);
    let dim = Style::default().fg(theme.text_dim);
    let block = |title: &str| {
        Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme.border))
            .padding(Padding::horizontal(1))
            .title(format!(" {title} "))
            .title_style(normal)
    };
    // Room for the borders and the padding.
    const FRAME: usize = 4;
    let max_width = (screen.width as usize).saturating_sub(4).max(1);
    let field = |f: &mut Frame, area: Rect, prefix: &str| {
        let prefix_width = prefix.width() as u16;
        let width = area.width.saturating_sub(prefix_width);
        let (text, column) = input_view(&app.input_buffer, app.input_cursor, width as usize);
        let line = Line::from(vec![
            Span::styled(prefix.to_string(), dim),
            Span::styled(text, normal),
        ]);
        f.render_widget(Paragraph::new(line), area);
        if !area.is_empty() {
            let x = area.x + (prefix_width + column).min(area.width - 1);
            f.set_cursor_position((x, area.y));
        }
    };
    match &open.dialog {
        Dialog::Confirm { prompt } => {
            const KEYS: &str = "y = yes    n / Enter / Esc = no";
            let widest = prompt.lines().map(str::width).max().unwrap_or(0);
            let width = (widest.max(KEYS.len()) + FRAME).min(max_width);
            let inner = width.saturating_sub(FRAME).max(1);
            // Wrapping at words takes at most a row more than at characters
            // for texts of a few rows.
            let rows: usize = prompt
                .lines()
                .map(|line| match line.width() {
                    w if w <= inner => 1,
                    w => w.div_ceil(inner) + 1,
                })
                .sum();
            let area = centered(screen, width, rows + 4);
            f.render_widget(Clear, area);
            let block = block(&open.plugin);
            let [text, _, keys] = Layout::vertical([
                Constraint::Min(0),
                Constraint::Length(1),
                Constraint::Length(1),
            ])
            .areas(block.inner(area));
            f.render_widget(block, area);
            f.render_widget(
                Paragraph::new(prompt.as_str())
                    .wrap(Wrap { trim: false })
                    .style(normal),
                text,
            );
            f.render_widget(Paragraph::new(KEYS).style(dim), keys);
        }
        Dialog::Input { prompt, .. } => {
            let title = format!("{prompt} (Enter=OK, Esc=Cancel)");
            let width = (title.width() + FRAME)
                .max(screen.width as usize / 2)
                .min(max_width);
            let area = centered(screen, width, 3);
            f.render_widget(Clear, area);
            let block = block(&title);
            let inner = block.inner(area);
            f.render_widget(block, area);
            field(f, inner, "");
        }
        Dialog::Pick { title, items } => {
            const KEYS: &str = "↑↓ = select    Enter = choose    Esc = cancel";
            let widest = items.iter().map(|i| i.width()).max().unwrap_or(0);
            let width = widest.max(title.width()).max(KEYS.width()) + FRAME;
            let height = (items.len() + 4).min((screen.height as usize * 2 / 3).max(8));
            let area = centered(screen, width.min(max_width), height);
            f.render_widget(Clear, area);
            let block = block(title);
            let [filter, list, keys] = Layout::vertical([
                Constraint::Length(1),
                Constraint::Min(0),
                Constraint::Length(1),
            ])
            .areas(block.inner(area));
            f.render_widget(block, area);
            field(f, filter, "> ");
            let found = matches(items, &app.input_buffer);
            if found.is_empty() {
                f.render_widget(Paragraph::new("no match").style(dim), list);
            }
            let rows = list.height as usize;
            let first = (open.selected + 1).saturating_sub(rows);
            let lines: Vec<Line> = found
                .iter()
                .enumerate()
                .skip(first)
                .take(rows)
                .map(|(row, &item)| {
                    let style = if row == open.selected {
                        Style::default()
                            .bg(theme.bg_selected)
                            .fg(theme.selection_fg())
                    } else {
                        normal
                    };
                    let pad = (list.width as usize).saturating_sub(items[item].width());
                    Line::styled(format!("{}{}", items[item], " ".repeat(pad)), style)
                })
                .collect();
            f.render_widget(Paragraph::new(lines), list);
            f.render_widget(Paragraph::new(KEYS).style(dim), keys);
        }
    }
}
