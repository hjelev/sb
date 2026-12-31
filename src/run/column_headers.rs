//! The names of the list's columns and by which it is sorted.
use super::*;
use crate::SortMode;

/// The column a list is sorted by, with the direction.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SortColumn {
    Name,
    Extension,
    Size,
    Modified,
}

pub(crate) fn sort_column(mode: SortMode) -> (SortColumn, &'static str) {
    match mode {
        SortMode::NameAsc => (SortColumn::Name, "↑"),
        SortMode::NameDesc => (SortColumn::Name, "↓"),
        SortMode::ExtensionAsc => (SortColumn::Extension, "↑"),
        SortMode::SizeAsc => (SortColumn::Size, "↑"),
        SortMode::SizeDesc => (SortColumn::Size, "↓"),
        SortMode::ModifiedOldest => (SortColumn::Modified, "↑"),
        SortMode::ModifiedNewest => (SortColumn::Modified, "↓"),
    }
}

/// "Size ↓", for the frame of a panel, which has no column headers.
pub(crate) fn sort_label(mode: SortMode) -> String {
    let (column, arrow) = sort_column(mode);
    let name = match column {
        SortColumn::Name => "Name",
        SortColumn::Extension => "Extension",
        SortColumn::Size => "Size",
        SortColumn::Modified => "Modified",
    };
    format!("{name} {arrow}")
}

/// Header of one column: its name, width, whether it is right-aligned, and
/// what sorting by it is called.
pub(crate) type Column = (&'static str, usize, bool, Option<SortColumn>);

/// Write the headers onto the line above the list at `table`. `lead` is how far
/// the names are indented; `columns` are those after the names.
pub(crate) fn render_column_headers(
    f: &mut Frame,
    table: Rect,
    y: u16,
    lead: usize,
    columns: &[Column],
    mode: SortMode,
    theme: &crate::ui::theme::ThemeSpec,
) {
    let (sorted, arrow) = sort_column(mode);
    let mut put = |x: usize, width: usize, right: bool, name: &str, active: bool| {
        let name = if active {
            format!("{name} {arrow}")
        } else {
            name.to_string()
        };
        let name_width = UnicodeWidthStr::width(name.as_str());
        if name_width > width {
            return;
        }
        let x = if right { x + width - name_width } else { x };
        // With a space on either side, in the gaps between the columns.
        let area = Rect::new(
            table.x + (x as u16).saturating_sub(1),
            y,
            name_width as u16 + 2,
            1,
        );
        let style = if active {
            Style::default()
                .fg(theme.text_normal)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.text_dim)
        };
        let area = area.intersection(f.area());
        f.render_widget(Paragraph::new(format!(" {name} ")).style(style), area);
    };
    let widths: Vec<usize> = columns.iter().map(|column| column.1).collect();
    let names = ui::list_metrics::name_column_width(table.width, &widths);
    let name = if sorted == SortColumn::Extension {
        "Name, by extension"
    } else {
        "Name"
    };
    let by_name = matches!(sorted, SortColumn::Name | SortColumn::Extension);
    put(lead, names.saturating_sub(lead), false, name, by_name);
    let mut x = names + 1;
    for &(name, width, right, column) in columns {
        put(x, width, right, name, column == Some(sorted));
        x += width + 1;
    }
}
