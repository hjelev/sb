use crate::OrganizeMove;
use crate::integration::installer::{Installer, PackageManager};
use crate::ui::palette::{fg_on, no_color};
use crate::ui::panels::{clear_for_dialog, round_ends};
use crate::ui::theme::ThemeSpec;
use ratatui::{
    prelude::*,
    widgets::{Block, BorderType, Borders, Paragraph},
};
use std::path::PathBuf;

/// Columns a button takes.
pub(crate) fn button_width(label: &str) -> u16 {
    label.len() as u16 + 4
}

/// Build the spans for a single dialog button.
///
/// When a Nerd Font is active the button is drawn as a rounded "pill" using
/// Powerline half-circle caps (``/``); otherwise it falls back to the plain
/// space-padded label. Both variants occupy the same number of cells
/// (`label_len + 4`) so the button hit-test layout is identical either way.
pub(crate) fn dialog_button_spans(
    label: &str,
    focused: bool,
    focus_bg: Color,
    unfocused_fg: Color,
    nerd_font: bool,
    theme: &ThemeSpec,
) -> Vec<Span<'static>> {
    let focus_fg = fg_on(focus_bg, Color::Rgb(20, 20, 30));
    if round_ends(nerd_font) {
        let (text_fg, bg) = if focused {
            (focus_fg, focus_bg)
        } else {
            (unfocused_fg, theme.dialog_unfocus_bg)
        };
        let mut body = Style::default().fg(text_fg).bg(bg);
        if focused {
            body = body.add_modifier(Modifier::BOLD);
        }
        let cap = Style::default().fg(bg);
        vec![
            Span::styled("\u{e0b6}", cap),
            Span::styled(format!(" {} ", label), body),
            Span::styled("\u{e0b4}", cap),
        ]
    } else {
        let style = if focused {
            Style::default()
                .fg(focus_fg)
                .bg(focus_bg)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(unfocused_fg)
        };
        let text = if focused && no_color() {
            format!("[ {label} ]")
        } else {
            format!("  {label}  ")
        };
        vec![Span::styled(text, style)]
    }
}

pub fn confirm_integration_install_msg_lines(key: &str, installers: &[Installer]) -> Vec<String> {
    let mut msg_lines = vec![format!("Integration: {key}")];
    match installers {
        [] => {
            msg_lines.push(String::new());
            msg_lines
                .push("Homebrew is not installed; setup guidance will be shown first.".to_string());
        }
        [only] => {
            msg_lines.push(format!("Package:     {}", only.package));
            msg_lines.push(format!("Command:     {}", only.command_line()));
        }
        several => msg_lines.extend(several.iter().map(|installer| {
            let label = format!("{}:", installer.manager.label());
            format!("{label:<12} {}", installer.command_line())
        })),
    }
    if installers
        .iter()
        .any(|i| i.manager == PackageManager::Cargo)
    {
        msg_lines.push(String::new());
        msg_lines.push("Cargo builds from source, which can take minutes.".to_string());
    }
    msg_lines
}

pub fn confirm_delete_title(file_count: usize, folder_count: usize) -> String {
    let plural = |count: usize, singular: &str, plural: &str| -> String {
        if count == 1 {
            singular.to_string()
        } else {
            plural.to_string()
        }
    };

    if file_count > 0 && folder_count > 0 {
        format!(
            " Delete {} {} and {} {}? ",
            file_count,
            plural(file_count, "file", "files"),
            folder_count,
            plural(folder_count, "folder", "folders")
        )
    } else if folder_count > 0 {
        format!(
            " Delete {} {}? ",
            folder_count,
            plural(folder_count, "folder", "folders")
        )
    } else {
        format!(
            " Delete {} {}? ",
            file_count,
            plural(file_count, "file", "files")
        )
    }
}

pub fn confirm_delete_dialog_area(area: Rect, title: &str) -> Rect {
    let content_w = title.chars().count().max(42) as u16;
    let content_h = area.height.saturating_sub(8).max(7);
    let max_w = area.width.saturating_sub(4).max(1);
    let max_h = area.height.saturating_sub(4).max(1);
    let dialog_w = (content_w + 2).max(48).min(max_w);
    let full_dialog_h = (content_h + 2).max(10).min(max_h);
    let dialog_h = (full_dialog_h / 2).max(8).min(max_h);
    Rect::new(
        (area.width.saturating_sub(dialog_w)) / 2,
        (area.height.saturating_sub(dialog_h)) / 2,
        dialog_w,
        dialog_h,
    )
}

/// What to do with the items listed in the delete dialog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeleteChoice {
    #[default]
    Trash,
    Forever,
    Cancel,
}

impl DeleteChoice {
    /// The buttons of the dialog, from left to right.
    pub fn buttons(has_trash: bool) -> &'static [DeleteChoice] {
        use DeleteChoice::*;
        if has_trash {
            &[Trash, Forever, Cancel]
        } else {
            &[Forever, Cancel]
        }
    }

    /// The button that is focused at first: never the one without a way back.
    pub fn initial(has_trash: bool) -> Self {
        if has_trash { Self::Trash } else { Self::Cancel }
    }

    /// The button to the right of this one, or to the left; the same at the end.
    pub fn neighbor(self, has_trash: bool, right: bool) -> Self {
        let buttons = Self::buttons(has_trash);
        let at = buttons.iter().position(|&b| b == self).unwrap_or(0);
        let next = if right { at + 1 } else { at.saturating_sub(1) };
        buttons.get(next).copied().unwrap_or(self)
    }

    fn label(self, short: bool) -> &'static str {
        match self {
            Self::Trash => "Trash",
            Self::Forever if short => "Delete",
            Self::Forever => "Delete forever",
            Self::Cancel => "Cancel",
        }
    }
}

/// The buttons of the delete dialog at `dialog`: label and place of each.
pub fn delete_button_layout(
    dialog: Rect,
    has_trash: bool,
) -> Vec<(DeleteChoice, &'static str, Rect)> {
    const GAP: u16 = 2;
    let inner = Block::bordered().inner(dialog);
    let row = Rect::new(
        inner.x,
        inner.bottom().saturating_sub(1),
        inner.width,
        inner.height.min(1),
    );
    let buttons = DeleteChoice::buttons(has_trash);
    let total = |short: bool| -> u16 {
        let widths = buttons.iter().map(|b| button_width(b.label(short)) + GAP);
        widths.sum::<u16>() - GAP
    };
    let short = total(false) > row.width;
    let mut x = row.x + row.width.saturating_sub(total(short)) / 2;
    buttons
        .iter()
        .map(|&button| {
            let label = button.label(short);
            let area = Rect::new(x, row.y, button_width(label), row.height).intersection(row);
            x += button_width(label) + GAP;
            (button, label, area)
        })
        .collect()
}

pub struct ConfirmDeleteRenderState {
    pub max_offset: u16,
    pub clamped_offset: u16,
    /// Where the buttons go.
    pub buttons: Rect,
}

/// An item to delete or rename with its stat flags, captured once when the
/// dialog opens so rendering never stats paths per frame.
pub struct DialogTarget {
    pub path: PathBuf,
    pub is_dir: bool,
    pub is_symlink: bool,
}

impl DialogTarget {
    pub fn new(path: PathBuf) -> Self {
        Self {
            is_dir: path.is_dir(),
            is_symlink: crate::util::classify::is_symlink(&path),
            path,
        }
    }
}

/// The inputs to [`render_confirm_delete_dialog`] (everything except the frame,
/// the target area, and the per-row icon callback).
pub struct ConfirmDeleteView<'a> {
    pub title: &'a str,
    pub to_delete: &'a [DialogTarget],
    pub scroll_offset: u16,
    pub focus: DeleteChoice,
    pub has_trash: bool,
    pub show_icons: bool,
    pub nerd_font_active: bool,
    pub theme: &'a ThemeSpec,
}

pub fn render_confirm_delete_dialog<F>(
    f: &mut Frame,
    area: Rect,
    view: &ConfirmDeleteView,
    mut icon_for: F,
) -> ConfirmDeleteRenderState
where
    F: FnMut(&DialogTarget) -> (String, Style),
{
    let &ConfirmDeleteView {
        title,
        to_delete,
        scroll_offset,
        focus,
        has_trash,
        show_icons,
        nerd_font_active,
        theme,
    } = view;

    let confirm_area = confirm_delete_dialog_area(area, title);
    clear_for_dialog(f, confirm_area, theme);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(title)
        .title_style(Style::default().fg(theme.text_normal))
        .border_style(Style::default().fg(theme.error));
    let inner = block.inner(confirm_area);
    f.render_widget(block, confirm_area);

    if inner.width <= 2 || inner.height <= 2 {
        return ConfirmDeleteRenderState {
            max_offset: 0,
            clamped_offset: 0,
            buttons: Rect::default(),
        };
    }

    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(1)])
        .split(inner);

    let list_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.border));
    let list_frame_area = sections[0];
    let list_inner = list_block.inner(list_frame_area);
    f.render_widget(list_block, list_frame_area);

    let needs_scroll = to_delete.len() > list_inner.height as usize;
    let can_draw_scrollbar = list_inner.width > 2 && needs_scroll;
    let list_area = list_inner;
    let visible_rows = list_area.height.max(1) as usize;
    let max_scroll = to_delete.len().saturating_sub(visible_rows);
    let offset = (scroll_offset as usize).min(max_scroll);

    let mut list_lines: Vec<Line> = Vec::new();
    if to_delete.is_empty() {
        list_lines.push(Line::from(Span::styled(
            "No selected item",
            Style::default().fg(theme.text_dim),
        )));
    } else {
        let row_name_max = list_area.width.saturating_sub(2) as usize;
        for target in to_delete.iter().skip(offset).take(visible_rows) {
            let name = crate::util::classify::display_name(target.path.as_path());
            let (icon_glyph, icon_style) = icon_for(target);
            let mut spans: Vec<Span> = Vec::new();
            if show_icons && !icon_glyph.is_empty() {
                spans.push(Span::styled(format!("{} ", icon_glyph), icon_style));
            }
            spans.push(Span::styled(
                crate::util::format::truncate_with_ellipsis(&name, row_name_max.max(1)),
                Style::default().fg(theme.text_normal),
            ));
            list_lines.push(Line::from(spans));
        }
    }
    f.render_widget(Paragraph::new(list_lines), list_area);

    if can_draw_scrollbar {
        let sb_area = Rect::new(
            list_frame_area.x + list_frame_area.width.saturating_sub(1),
            list_inner.y,
            1,
            list_inner.height,
        );
        crate::ui::scrollbar::render_scrollbar_track(
            f,
            sb_area,
            to_delete.len(),
            visible_rows,
            offset,
            theme.divider,
            theme.border,
        );
    }

    for (button, label, area) in delete_button_layout(confirm_area, has_trash) {
        let focus_bg = match button {
            DeleteChoice::Forever => theme.error,
            DeleteChoice::Trash | DeleteChoice::Cancel => theme.accent_primary,
        };
        let spans = dialog_button_spans(
            label,
            button == focus,
            focus_bg,
            theme.text_dim,
            nerd_font_active,
            theme,
        );
        f.render_widget(Paragraph::new(Line::from(spans)), area);
    }

    ConfirmDeleteRenderState {
        max_offset: max_scroll as u16,
        clamped_offset: offset as u16,
        buttons: sections[1],
    }
}

/// The text of the dialog for deleting a bookmark.
pub fn delete_bookmark_lines(
    index: usize,
    path: &str,
    from_env: bool,
    theme: &ThemeSpec,
) -> Vec<Line<'static>> {
    let label = Style::default().fg(theme.accent_primary);
    let dim = Style::default().fg(theme.text_dim);
    let mut lines = vec![Line::from(vec![
        Span::styled("Bookmark: ", label),
        Span::raw(format!("[{index}]  {path}")),
    ])];
    if from_env {
        lines.push(Line::from(vec![
            Span::styled("Source:   ", label),
            Span::styled(
                format!("$SB_BOOKMARK_{index} (environment variable)"),
                Style::default().fg(theme.warning),
            ),
        ]));
        lines.push(Line::default());
        lines.push(Line::styled(
            "A deleted marker will be saved to config so this",
            dim,
        ));
        lines.push(Line::styled(
            "bookmark stays hidden while the env var is set.",
            dim,
        ));
    } else {
        lines.push(Line::default());
        lines.push(Line::styled(
            "This bookmark will be removed from your config.",
            dim,
        ));
    }
    lines
}

/// The inputs to [`render_organize_plan_dialog`] (everything except the frame
/// and target area).
pub struct OrganizePlanView<'a> {
    pub title: &'a str,
    pub folders: &'a [String],
    pub moves: &'a [OrganizeMove],
    pub scroll_offset: u16,
    pub theme: &'a ThemeSpec,
}

/// Renders the AI-proposed organize plan for review: a bordered box with a
/// scrollable list (new folders as headers, moved entries indented beneath)
/// with room for the buttons below. Mirrors
/// [`render_confirm_delete_dialog`]'s layout and scrolling.
pub fn render_organize_plan_dialog(
    f: &mut Frame,
    area: Rect,
    view: &OrganizePlanView,
) -> ConfirmDeleteRenderState {
    let &OrganizePlanView {
        title,
        folders,
        moves,
        scroll_offset,
        theme,
    } = view;

    let confirm_area = confirm_delete_dialog_area(area, title);
    clear_for_dialog(f, confirm_area, theme);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(title)
        .title_style(Style::default().fg(theme.text_normal))
        .border_style(Style::default().fg(theme.accent_primary));
    let inner = block.inner(confirm_area);
    f.render_widget(block, confirm_area);

    if inner.width <= 2 || inner.height <= 2 {
        return ConfirmDeleteRenderState {
            max_offset: 0,
            clamped_offset: 0,
            buttons: Rect::default(),
        };
    }

    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(1)])
        .split(inner);

    let list_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.border));
    let list_frame_area = sections[0];
    let list_inner = list_block.inner(list_frame_area);
    f.render_widget(list_block, list_frame_area);

    let mut rows: Vec<Line> = Vec::new();
    if moves.is_empty() {
        rows.push(Line::from(Span::styled(
            "No changes proposed",
            Style::default().fg(theme.text_dim),
        )));
    } else {
        let folder_style = Style::default()
            .fg(theme.accent_primary)
            .add_modifier(Modifier::BOLD);
        let name_style = Style::default().fg(theme.text_normal);
        for folder in folders {
            rows.push(Line::from(Span::styled(
                format!("📁 {}/", folder),
                folder_style,
            )));
            for mv in moves.iter().filter(|m| &m.folder == folder) {
                rows.push(Line::from(Span::styled(
                    format!("   {}", mv.name),
                    name_style,
                )));
            }
        }
        let orphaned: Vec<&OrganizeMove> = moves
            .iter()
            .filter(|m| !folders.iter().any(|f| f == &m.folder))
            .collect();
        if !orphaned.is_empty() {
            rows.push(Line::from(Span::styled("📁 (other)/", folder_style)));
            for mv in orphaned {
                rows.push(Line::from(Span::styled(
                    format!("   {}", mv.name),
                    name_style,
                )));
            }
        }
    }

    let total_rows = rows.len();
    let needs_scroll = total_rows > list_inner.height as usize;
    let can_draw_scrollbar = list_inner.width > 2 && needs_scroll;
    let list_area = list_inner;
    let visible_rows = list_area.height.max(1) as usize;
    let max_scroll = total_rows.saturating_sub(visible_rows);
    let offset = (scroll_offset as usize).min(max_scroll);

    let visible: Vec<Line> = rows.into_iter().skip(offset).take(visible_rows).collect();
    f.render_widget(Paragraph::new(visible), list_area);

    if can_draw_scrollbar {
        let sb_area = Rect::new(
            list_frame_area.x + list_frame_area.width.saturating_sub(1),
            list_inner.y,
            1,
            list_inner.height,
        );
        crate::ui::scrollbar::render_scrollbar_track(
            f,
            sb_area,
            total_rows,
            visible_rows,
            offset,
            theme.divider,
            theme.border,
        );
    }

    ConfirmDeleteRenderState {
        max_offset: max_scroll as u16,
        clamped_offset: offset as u16,
        buttons: sections[1],
    }
}
