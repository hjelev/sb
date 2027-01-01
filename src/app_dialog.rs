//! The dialogs that ask for a decision: a text above a row of buttons. All
//! work the same: arrows or Tab move the focus, Enter presses the button in
//! focus, and each button has a key (shown in the footer) and can be clicked.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{prelude::*, widgets::*};

use crate::ui::dialogs::{button_width, dialog_button_spans};
use crate::{App, AppMode, ui};

/// Between two buttons.
const GAP: u16 = 2;

#[derive(Clone, Copy)]
pub(crate) struct DialogButton {
    label: &'static str,
    /// What pressing the button stands for.
    key: KeyCode,
    /// It takes away something for good.
    danger: bool,
}

const fn button(label: &'static str, key: char) -> DialogButton {
    DialogButton {
        label,
        key: KeyCode::Char(key),
        danger: false,
    }
}

const fn danger(label: &'static str, key: char) -> DialogButton {
    DialogButton {
        label,
        key: KeyCode::Char(key),
        danger: true,
    }
}

const fn escape(label: &'static str) -> DialogButton {
    DialogButton {
        label,
        key: KeyCode::Esc,
        danger: false,
    }
}

impl App {
    /// The buttons of the open dialog, and which has the focus at first.
    fn dialog_buttons(&self) -> (Vec<DialogButton>, usize) {
        let choices = self.installer_choices();
        if !choices.is_empty() {
            let managers = choices
                .iter()
                .flat_map(|&(key, label)| key.chars().map(move |key| button(label, key)));
            return (managers.chain([escape("Cancel")]).collect(), 0);
        }
        let (buttons, first) = self.fixed_dialog_buttons();
        (buttons.to_vec(), first)
    }

    fn fixed_dialog_buttons(&self) -> (&'static [DialogButton], usize) {
        match self.mode {
            AppMode::ConfirmDownloadOverwrite => {
                (const { &[danger("Overwrite", 'y'), escape("Cancel")] }, 0)
            }
            AppMode::ConfirmExtract => (const { &[button("Extract", 'y'), escape("Cancel")] }, 0),
            AppMode::ConfirmIntegrationInstall => {
                (const { &[button("Install", 'y'), escape("Cancel")] }, 0)
            }
            AppMode::ConfirmDeleteBookmark => {
                (const { &[danger("Delete", 'y'), escape("Cancel")] }, 0)
            }
            AppMode::Organize if self.organize.plan.is_some() => {
                (const { &[button("Move files", 'y'), escape("Cancel")] }, 0)
            }
            AppMode::ConfirmQuit => (
                const {
                    &[
                        danger("Stop and quit", 'y'),
                        danger("Stop, but stay", 's'),
                        escape("Keep going"),
                    ]
                },
                2,
            ),
            AppMode::PasteConflict => match &self.transfer.paste_conflict {
                Some(conflict) if !conflict.can_overwrite() => (
                    const { &[button("Skip", 's'), button("Rename", 'r'), escape("Stop")] },
                    0,
                ),
                _ => (
                    const {
                        &[
                            danger("Overwrite", 'o'),
                            button("Skip", 's'),
                            button("Rename", 'r'),
                            escape("Stop"),
                        ]
                    },
                    1,
                ),
            },
            AppMode::PluginDialog if self.plugin_asks_yes_or_no() => {
                (const { &[button("Yes", 'y'), button("No", 'n')] }, 1)
            }
            _ => (&[], 0),
        }
    }

    /// Handle the keys all dialogs with buttons share. Returns the key the
    /// dialog has to deal with, if any.
    pub(crate) fn dialog_button_key(&mut self, key: KeyEvent) -> Option<KeyEvent> {
        let (buttons, first) = self.dialog_buttons();
        if buttons.is_empty() {
            self.dialog_focus = None;
            return Some(key);
        }
        let focus = self.dialog_focus.unwrap_or(first).min(buttons.len() - 1);
        match key.code {
            KeyCode::Left | KeyCode::BackTab => {
                self.dialog_focus = Some(focus.saturating_sub(1));
                None
            }
            KeyCode::Right | KeyCode::Tab => {
                self.dialog_focus = Some((focus + 1).min(buttons.len() - 1));
                None
            }
            KeyCode::Enter => {
                // The next dialog may be of the same kind.
                self.dialog_focus = None;
                Some(KeyEvent::from(buttons[focus].key))
            }
            code => {
                if code == KeyCode::Esc || matches!(code, KeyCode::Char(_)) {
                    self.dialog_focus = None;
                }
                Some(key)
            }
        }
    }

    /// Draw the buttons of the open dialog into `area`, in as many rows as
    /// they need, and make them clickable.
    pub(crate) fn render_dialog_buttons(&mut self, f: &mut Frame, area: Rect) {
        let theme = ui::theme::theme_spec(self.active_theme);
        let (buttons, first) = self.dialog_buttons();
        let focus = self.dialog_focus.unwrap_or(first);
        let mut index = 0;
        for (y, row) in (area.y..area.bottom()).zip(button_rows(&buttons, area.width)) {
            let mut x = area.x + area.width.saturating_sub(row_width(row)) / 2;
            for button in row {
                let width = button_width(button.label);
                let place = Rect::new(x, y, width, 1).intersection(area);
                let spans = dialog_button_spans(
                    button.label,
                    index == focus,
                    if button.danger {
                        theme.error
                    } else {
                        theme.accent_primary
                    },
                    theme.text_dim,
                    self.nerd_font_active,
                    theme,
                );
                f.render_widget(Paragraph::new(Line::from(spans)), place);
                let key = KeyEvent::from(button.key);
                self.footer_shortcut_zones
                    .push((key, place.x, place.right(), y));
                x = x.saturating_add(width + GAP);
                index += 1;
            }
        }
    }

    /// Draw the open dialog: `lines` above its buttons, in the middle of the
    /// screen.
    pub(crate) fn render_button_dialog(&mut self, f: &mut Frame, title: &str, lines: Vec<Line>) {
        // The borders and a space next to them.
        const FRAME: u16 = 4;
        const MIN_WIDTH: u16 = 40;
        let theme = ui::theme::theme_spec(self.active_theme);
        let screen = f.area();
        let (buttons, _) = self.dialog_buttons();
        let text_width = lines.iter().map(Line::width).max().unwrap_or(0);
        let width = u16::try_from(text_width)
            .unwrap_or(u16::MAX)
            .max(row_width(&buttons))
            .saturating_add(FRAME)
            .max(MIN_WIDTH)
            .min(screen.width.saturating_sub(2).max(1));
        let inner_width = width.saturating_sub(FRAME).max(1);
        // Wrapping at words takes at most a row more than at characters for
        // texts of a few rows.
        let text_rows: usize = lines
            .iter()
            .map(|line| match line.width() {
                w if w <= inner_width as usize => 1,
                w => w.div_ceil(inner_width as usize) + 1,
            })
            .sum();
        let button_rows = button_rows(&buttons, inner_width).len() as u16;
        let height = u16::try_from(text_rows)
            .unwrap_or(u16::MAX)
            .saturating_add(button_rows + 3)
            .min(screen.height);
        let area = Rect::new(
            screen.x + (screen.width - width.min(screen.width)) / 2,
            screen.y + (screen.height - height) / 2,
            width.min(screen.width),
            height,
        );
        ui::panels::clear_for_dialog(f, area, theme);
        // Clicks must not reach a panel behind the dialog.
        self.footer_shortcut_zones.clear();
        let border = if buttons.iter().any(|b| b.danger) {
            theme.error
        } else {
            theme.accent_primary
        };
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(border))
            .padding(Padding::horizontal(1))
            .title(format!(" {title} "))
            .title_style(Style::default().fg(theme.text_normal));
        // The buttons matter more than the text if there is little room.
        let [text, _, button_area] = Layout::vertical([
            Constraint::Fill(1),
            Constraint::Max(1),
            Constraint::Length(button_rows),
        ])
        .areas(block.inner(area));
        f.render_widget(block, area);
        f.render_widget(
            Paragraph::new(lines)
                .wrap(Wrap { trim: false })
                .style(Style::default().fg(theme.text_normal)),
            text,
        );
        self.render_dialog_buttons(f, button_area);
    }
}

fn row_width(buttons: &[DialogButton]) -> u16 {
    let widths: u16 = buttons.iter().map(|b| button_width(b.label) + GAP).sum();
    widths.saturating_sub(GAP)
}

/// Break `buttons` into rows of at most `width` columns.
fn button_rows(buttons: &[DialogButton], width: u16) -> Vec<&[DialogButton]> {
    let mut rows = Vec::new();
    let mut rest = buttons;
    while !rest.is_empty() {
        let fitting = (1..=rest.len())
            .rev()
            .find(|&n| row_width(&rest[..n]) <= width);
        let (row, after) = rest.split_at(fitting.unwrap_or(1));
        rows.push(row);
        rest = after;
    }
    rows
}
