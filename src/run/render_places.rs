//! The sidebar of the places view.
use super::*;
use crate::{EntryRenderCache, PreviewPaneFocus};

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
    let title = Span::styled(" Places ", Style::default().fg(theme.text_normal));
    let block = panel_block(title.into(), focused, &theme);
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
            let entry = place_entry(app, place.label, &theme);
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
}

/// A row like that of a folder in the list.
fn place_entry(app: &App, label: &str, theme: &crate::ui::theme::ThemeSpec) -> EntryRenderCache {
    let (mut icon_glyph, icon_style) = App::icon_for_name(
        label,
        true,
        app.show_icons,
        app.nerd_font_active,
        false,
        app.active_theme,
    );
    if label == "Root" && app.show_icons && app.nerd_font_active {
        icon_glyph = "\u{f02ca}".to_string(); // nf-md-harddisk
    }
    EntryRenderCache {
        raw_name: label.to_string(),
        icon_glyph,
        icon_style,
        name_style: Style::default()
            .fg(theme.icon_default_dir)
            .add_modifier(Modifier::BOLD),
        ..Default::default()
    }
}
