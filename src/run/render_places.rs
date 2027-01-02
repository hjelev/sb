//! The sidebar of the places view.
use super::*;
use crate::app_places::{Place, PlaceTarget};
use crate::{EntryRenderCache, PreviewPaneFocus};
use std::path::Path;

pub(crate) fn render_places(f: &mut Frame, app: &mut App, ctx: &RenderCtx) {
    let theme = ctx.theme;
    app.places.area = app.places_area(ctx.content());
    let Some(area) = app.places.area else {
        // The terminal became too narrow: don't leave the focus out of sight.
        if app.preview.pane_focus == PreviewPaneFocus::Places {
            app.preview.pane_focus = PreviewPaneFocus::Folder;
        }
        return;
    };
    let focused = app.places_focused();
    let title = |name: &str| Span::styled(format!(" {name} "), theme.text_normal);
    let block = panel_block(title(app.places.title).into(), focused, &theme);
    let rows_area = block.inner(area);
    f.render_widget(block, area);

    // Without the focus there is no cursor; show where the list is instead.
    let (highlighted, highlight_bg) = if focused {
        (Some(app.places.cursor), theme.bg_selected)
    } else {
        (app.current_place(), theme.bg_inactive_panel)
    };
    app.places.table.select(highlighted);

    // The last column is for the end of the cursor row.
    let rows_area = Rect {
        width: rows_area.width.saturating_sub(1),
        ..rows_area
    };
    let look = RowLook::new(app, theme, highlight_bg);
    let rows: Vec<Row> = app
        .places
        .list
        .iter()
        .enumerate()
        .map(|(idx, place)| {
            if place.is_heading() {
                return Row::new([""]); // drawn below, as it joins the frame
            }
            let entry = place_entry(app, place, &theme);
            let row = ListRow {
                entry: &entry,
                tree_prefix: "",
                note: "",
                selected: highlighted == Some(idx),
                marked: false,
            };
            let name = look.name_cell(&row, rows_area.width as usize);
            Row::new([name]).style(look.row_style(&row))
        })
        .collect();
    let table = Table::new(rows, [Constraint::Min(0)]);
    f.render_stateful_widget(table, rows_area, &mut app.places.table);
    look.render_cursor_end(f, rows_area, &app.places.table);

    let border = Style::default().fg(panel_border_color(focused, &theme));
    let places = app.places.list.iter().skip(app.places.table.offset());
    for (place, y) in places.zip(rows_area.top()..rows_area.bottom()) {
        if place.is_heading() {
            let name = title(&place.label);
            let rest = (area.width as usize).saturating_sub(name.width() + 2);
            let line = Line::from(vec![
                Span::styled("├", border),
                name,
                Span::styled("─".repeat(rest), border),
                Span::styled("┤", border),
            ]);
            f.render_widget(Paragraph::new(line), Rect::new(area.x, y, area.width, 1));
        }
    }
    if app.places.list.is_empty() {
        let note = Span::styled(" (empty)", Style::default().fg(theme.text_dim));
        f.render_widget(Paragraph::new(note), rows_area);
    }
}

/// A row like that of a folder in the list, or dim for a remote that is not
/// mounted.
fn place_entry(app: &App, place: &Place, theme: &crate::ui::theme::ThemeSpec) -> EntryRenderCache {
    let (mut icon_glyph, mut icon_style) = App::icon_for_name(
        &place.label,
        true,
        app.show_icons,
        app.nerd_font_active,
        false,
        app.active_theme,
    );
    if let Some((nerd_font, emoji)) = special_icon(&place.target)
        && app.show_icons
    {
        let glyph = if app.nerd_font_active {
            nerd_font
        } else {
            emoji
        };
        icon_glyph = glyph.to_string();
    }
    let mut name_style = Style::default()
        .fg(theme.icon_default_dir)
        .add_modifier(Modifier::BOLD);
    if app.place_dir(place).is_none() {
        name_style = Style::default().fg(theme.text_dim);
        icon_style = name_style;
    }
    EntryRenderCache {
        raw_name: place.label.clone(),
        icon_glyph,
        icon_style,
        name_style,
        ..Default::default()
    }
}

/// The Nerd Font and the emoji icon of what is no ordinary folder.
fn special_icon(target: &PlaceTarget) -> Option<(&'static str, &'static str)> {
    const HARD_DISK: (&str, &str) = ("\u{f02ca}", "📁"); // nf-md-harddisk
    match target {
        PlaceTarget::Folder(path) => (path == Path::new("/")).then_some(HARD_DISK),
        PlaceTarget::Remote(RemoteEntry::LocalMount { .. }) => Some(HARD_DISK),
        PlaceTarget::Remote(RemoteEntry::Ssh(_)) => Some(("\u{f048b}", "🌐")), // nf-md-server
        PlaceTarget::Remote(RemoteEntry::Rclone { .. }) => Some(("\u{f015f}", "🌐")), // nf-md-cloud
        // nf-md-folder_zip
        PlaceTarget::Remote(RemoteEntry::ArchiveMount { .. }) => Some(("\u{f06eb}", "📦")),
        PlaceTarget::Heading => None,
    }
}
