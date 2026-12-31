//! The rows of the file lists, which look the same in both panels.
use super::*;
use crate::EntryRenderCache;
use crate::ui::palette::fg_on;
use crate::ui::theme::ThemeSpec;

/// What all rows of a list have in common.
pub(crate) struct RowLook {
    theme: ThemeSpec,
    /// Background of the row with the cursor.
    cursor_bg: Color,
    show_icons: bool,
    round_ends: bool,
    /// Then rows must have no colors at all: crossterm writes one it leaves
    /// out as `ESC[m`, which also ends bold and dim.
    no_color: bool,
}

pub(crate) struct ListRow<'a> {
    pub(crate) entry: &'a EntryRenderCache,
    pub(crate) tree_prefix: &'a str,
    pub(crate) note: &'a str,
    pub(crate) selected: bool,
    pub(crate) marked: bool,
}

impl RowLook {
    pub(crate) fn new(app: &App, theme: ThemeSpec, cursor_bg: Color) -> Self {
        Self {
            theme,
            cursor_bg,
            show_icons: app.show_icons,
            round_ends: app.nerd_font_active && !app.no_color,
            no_color: app.no_color,
        }
    }

    fn background(&self, row: &ListRow) -> Option<Color> {
        if row.selected {
            Some(self.cursor_bg)
        } else if row.marked {
            Some(self.theme.marked_bg)
        } else {
            None
        }
    }

    pub(crate) fn row_style(&self, row: &ListRow) -> Style {
        match self.background(row) {
            Some(bg) if !self.no_color => Style::default().bg(bg),
            _ => Style::default(),
        }
    }

    /// Whether colors for a light background are needed.
    pub(crate) fn on_light(&self, row: &ListRow) -> bool {
        let bg = self.background(row).unwrap_or(self.theme.bg_panel);
        self.theme.is_light_bg(bg)
    }

    /// The style for text in `color`. A light cursor row (e.g. cyberpunk neon's
    /// yellow) needs dark text instead, as the colors are made for the panel.
    pub(crate) fn text(&self, row: &ListRow, color: Color) -> Style {
        if self.no_color {
            Style::default()
        } else if row.selected && ui::palette::is_light_bg(self.cursor_bg) {
            Style::default().fg(Color::Black)
        } else {
            Style::default().fg(color)
        }
    }

    /// The first column: the mark, or the start of the cursor row.
    fn left_edge(&self, row: &ListRow) -> Span<'static> {
        match self.background(row) {
            Some(bg) if row.marked && !self.no_color => {
                Span::styled("▌", Style::default().fg(fg_on(bg, self.theme.marked_fg)))
            }
            Some(bg) if row.selected && self.round_ends => {
                Span::styled("\u{e0b6}", Style::default().fg(bg).bg(self.theme.bg_panel))
            }
            _ => Span::raw(" "),
        }
    }

    /// What comes before the name.
    fn lead(&self, row: &ListRow) -> Vec<Span<'static>> {
        let mut spans = vec![self.left_edge(row)];
        if self.no_color {
            let cursor = if row.selected { '>' } else { ' ' };
            let mark = if row.marked { '*' } else { ' ' };
            spans.push(Span::raw(format!("{cursor}{mark} ")));
        }
        if !row.tree_prefix.is_empty() {
            let style = self.text(row, self.theme.text_dim);
            spans.push(Span::styled(row.tree_prefix.to_string(), style));
        }
        if self.show_icons && !row.entry.icon_glyph.is_empty() {
            let icon = format!("{} ", row.entry.icon_glyph);
            spans.push(Span::styled(icon, self.patched(row, row.entry.icon_style)));
        }
        spans
    }

    /// `style` with its color changed as in [`Self::text`].
    fn patched(&self, row: &ListRow, style: Style) -> Style {
        let color = style.fg.unwrap_or(self.theme.text_normal);
        Style { fg: None, ..style }.patch(self.text(row, color))
    }

    /// Whether the whole name fits into `width` columns.
    pub(crate) fn name_fits(&self, row: &ListRow, width: usize) -> bool {
        let lead = ui::ansi::spans_width(&self.lead(row));
        lead + UnicodeWidthStr::width(row.entry.raw_name.as_str()) <= width
    }

    /// Icon, name and note in at most `width` columns.
    pub(crate) fn name_cell(&self, row: &ListRow, width: usize) -> Line<'static> {
        const NOTE_GAP: &str = "  ";
        let mut spans = self.lead(row);
        let room = width.saturating_sub(ui::ansi::spans_width(&spans)).max(1);
        let name = truncate_display_width(&row.entry.raw_name, room);
        let room = room.saturating_sub(UnicodeWidthStr::width(name.as_str()) + NOTE_GAP.len());
        let mut style = row.entry.name_style;
        if row.marked {
            let bg = self.background(row).unwrap_or(self.theme.bg_panel);
            style = style.fg(fg_on(bg, self.theme.marked_fg));
        }
        spans.push(Span::styled(name, self.patched(row, style)));
        if !row.note.is_empty() && room > 0 {
            let note = truncate_display_width(row.note, room);
            let style = self.text(row, self.theme.text_dim);
            spans.push(Span::styled(format!("{NOTE_GAP}{note}"), style));
        }
        Line::from(spans)
    }

    /// Round off the cursor row in the column next to the table, which `area`
    /// is the space of.
    pub(crate) fn render_cursor_end(&self, f: &mut Frame, area: Rect, state: &TableState) {
        let Some(row) = state
            .selected()
            .and_then(|selected| selected.checked_sub(state.offset()))
            .filter(|&row| row < area.height as usize)
        else {
            return;
        };
        let end = Rect::new(area.right(), area.y + row as u16, 1, 1).intersection(f.area());
        let span = if self.round_ends {
            let style = Style::default().fg(self.cursor_bg).bg(self.theme.bg_panel);
            Span::styled("\u{e0b4}", style)
        } else if self.no_color {
            Span::raw(" ")
        } else {
            Span::styled(" ", Style::default().bg(self.cursor_bg))
        };
        f.render_widget(Paragraph::new(span), end);
    }
}
