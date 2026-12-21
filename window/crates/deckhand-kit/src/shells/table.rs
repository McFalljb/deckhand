use std::cmp::Ordering;

use gpui_kit::{
    App, Context, Entity, IntoElement, ParentElement, Pixels, RenderOnce, SharedString, Styled, Window,
    base::SelectionKey,
    component::{
        Sizable as _, Size,
        table::{self, Column, ColumnSort, TableDelegate, TableState},
    },
    div,
    prelude::*,
    px,
};

use crate::{primitives::EmptyState, theme::KitThemeExt as _};

#[derive(Clone, Debug)]
pub struct TableColumn {
    name: SharedString,
    width: Pixels,
    sortable: bool,
    numeric: bool,
}

impl TableColumn {
    pub fn new(name: impl Into<SharedString>, width: Pixels) -> Self {
        Self { name: name.into(), width, sortable: true, numeric: false }
    }

    /// Aligns its cells and header to the right.
    pub fn numeric(mut self) -> Self {
        self.numeric = true;
        self
    }

    /// For a column whose order means nothing.
    pub fn unsortable(mut self) -> Self {
        self.sortable = false;
        self
    }
}

/// What a cell shows, and the number it sorts by when it is one ("1.2k", "3 min ago").
#[derive(Clone, PartialEq, Debug)]
pub struct TableCell {
    text: SharedString,
    number: Option<f64>,
}

impl TableCell {
    pub fn number(value: f64, text: impl Into<SharedString>) -> Self {
        Self { text: text.into(), number: Some(value) }
    }

    /// Numbers before text, and text without regard to case.
    fn order(&self, other: &Self) -> Ordering {
        match (self.number, other.number) {
            (Some(a), Some(b)) => a.total_cmp(&b),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => self.text.to_lowercase().cmp(&other.text.to_lowercase()),
        }
    }
}

impl<T: Into<SharedString>> From<T> for TableCell {
    fn from(text: T) -> Self {
        Self { text: text.into(), number: None }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct TableRow {
    /// Stable: the selection follows it through sorting and new rows.
    pub id: SharedString,
    pub cells: Vec<TableCell>,
}

impl TableRow {
    pub fn new(id: impl Into<SharedString>, cells: impl IntoIterator<Item = TableCell>) -> Self {
        Self { id: id.into(), cells: cells.into_iter().collect() }
    }
}

/// A table's rows and the order they are shown in.
pub struct TableRows {
    columns: Vec<TableColumn>,
    rows: Vec<TableRow>,
    /// Indices into `rows`, as shown.
    order: Vec<usize>,
    sort: Option<(usize, bool)>,
    empty: SharedString,
}

impl TableRows {
    fn new(columns: Vec<TableColumn>, rows: Vec<TableRow>) -> Self {
        let mut this = Self { columns, rows, order: Vec::new(), sort: None, empty: "Nothing to show".into() };
        this.reorder();
        this
    }

    /// The row shown at `index`.
    pub fn row(&self, index: usize) -> Option<&TableRow> {
        self.order.get(index).map(|&i| &self.rows[i])
    }

    /// Sorts by a column, keeping the given order between equal rows; `None` is the given order.
    fn sort_by(&mut self, sort: Option<(usize, bool)>) {
        self.sort = sort;
        self.reorder();
    }

    fn reorder(&mut self) {
        self.order = (0..self.rows.len()).collect();
        if let Some((column, descending)) = self.sort {
            let rows = &self.rows;
            self.order.sort_by(|&a, &b| match (rows[a].cells.get(column), rows[b].cells.get(column)) {
                (Some(a), Some(b)) if descending => b.order(a),
                (Some(a), Some(b)) => a.order(b),
                // A row without that cell is last either way round.
                (a, b) => b.is_some().cmp(&a.is_some()),
            });
        }
    }

    fn cell(&self, row: usize, column: usize) -> Option<&TableCell> {
        self.row(row)?.cells.get(column)
    }
}

impl TableDelegate for TableRows {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, index: usize, _: &App) -> Column {
        let c = &self.columns[index];
        let column = Column::new(c.name.clone(), c.name.clone()).width(c.width).min_width(px(48.)).movable(false);
        // The library asks again when the rows change, so it has to be told the sort it is showing.
        let column = match self.sort {
            _ if !c.sortable => column,
            Some((sorted, false)) if sorted == index => column.ascending(),
            Some((sorted, true)) if sorted == index => column.descending(),
            _ => column.sortable(),
        };
        if c.numeric { column.text_right() } else { column }
    }

    fn perform_sort(&mut self, index: usize, sort: ColumnSort, _: &mut Window, _: &mut Context<TableState<Self>>) {
        self.sort_by(match sort {
            ColumnSort::Default => None,
            ColumnSort::Ascending => Some((index, false)),
            ColumnSort::Descending => Some((index, true)),
        });
    }

    fn render_td(&mut self, row: usize, column: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        div().w_full().truncate().children(self.cell(row, column).map(|c| c.text.clone()))
    }

    fn cell_label(&self, row: usize, column: usize, _: &App) -> Option<SharedString> {
        self.cell(row, column).map(|c| c.text.clone())
    }

    fn cell_text(&self, row: usize, column: usize, _: &App) -> String {
        self.cell(row, column).map(|c| c.text.to_string()).unwrap_or_default()
    }

    fn row_key(&self, row: usize, _: &App) -> Option<SelectionKey> {
        self.row(row).map(|r| r.id.clone().into())
    }

    fn render_empty(&mut self, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        EmptyState::new(self.empty.clone())
    }
}

pub type DataTableState = TableState<TableRows>;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Density {
    Compact,
    #[default]
    Regular,
    Comfortable,
}

/// Rows and columns: click a header to sort, arrows to move the selection. The header stays while
/// the rows scroll. Its state emits the library's `TableEvent`.
#[derive(IntoElement)]
pub struct DataTable {
    state: Entity<DataTableState>,
    label: SharedString,
    density: Density,
}

impl DataTable {
    /// `label` is what a screen reader calls the table.
    pub fn new(state: &Entity<DataTableState>, label: impl Into<SharedString>) -> Self {
        Self { state: state.clone(), label: label.into(), density: Density::default() }
    }

    pub fn state(columns: Vec<TableColumn>, rows: Vec<TableRow>, window: &mut Window, cx: &mut App) -> Entity<DataTableState> {
        cx.new(|cx| TableState::new(TableRows::new(columns, rows), window, cx).col_selectable(false))
    }

    /// Replaces the rows. The sort, the column widths and the selected row stay.
    pub fn set_rows(state: &Entity<DataTableState>, rows: Vec<TableRow>, cx: &mut App) {
        state.update(cx, |state, cx| {
            // `refresh` takes the widths from the columns again: put the ones on screen there.
            let widths: Vec<_> = (0..state.delegate().columns.len()).map(|i| state.col_width(i)).collect();
            let table = state.delegate_mut();
            for (column, width) in table.columns.iter_mut().zip(widths) {
                column.width = width.unwrap_or(column.width);
            }
            table.rows = rows;
            table.reorder();
            state.refresh(cx);
            cx.notify();
        });
    }

    /// What it says without rows.
    pub fn set_empty(state: &Entity<DataTableState>, text: impl Into<SharedString>, cx: &mut App) {
        state.update(cx, |state, cx| {
            state.delegate_mut().empty = text.into();
            cx.notify();
        });
    }

    pub fn density(mut self, density: Density) -> Self {
        self.density = density;
        self
    }
}

impl RenderOnce for DataTable {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let size = match self.density {
            Density::Compact => Size::XSmall,
            Density::Regular => Size::Small,
            Density::Comfortable => Size::Large,
        };
        let text = cx.kit().typography().md;
        div().size_full().text_size(px(text)).child(table::DataTable::new(&self.state).with_size(size).bordered(false).accessibility_label(self.label))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> TableRows {
        let row = |id: &str, name: &str, cost: Option<f64>| {
            let cost = cost.map_or(TableCell::from("—"), |c| TableCell::number(c, format!("${c}")));
            TableRow::new(id.to_string(), [TableCell::from(name.to_string()), cost])
        };
        let rows = vec![row("a", "zeta", Some(10.)), row("b", "Alpha", Some(9.)), row("c", "beta", None), row("d", "alpha", Some(10.))];
        TableRows::new(vec![TableColumn::new("Name", px(100.)), TableColumn::new("Cost", px(80.)).numeric()], rows)
    }

    fn ids(t: &TableRows) -> String {
        (0..t.rows.len()).map(|i| t.row(i).unwrap().id.to_string()).collect()
    }

    #[test]
    fn sorts_by_value_and_back_to_the_given_order() {
        let mut t = table();
        assert_eq!(ids(&t), "abcd");
        t.sort_by(Some((0, false)));
        assert_eq!(ids(&t), "bdca"); // case does not matter, equal names keep their order
        t.sort_by(Some((1, false)));
        assert_eq!(ids(&t), "badc"); // 9 before 10, by number and not as text
        t.sort_by(Some((1, true)));
        assert_eq!(ids(&t), "cadb");
        t.sort_by(None);
        assert_eq!(ids(&t), "abcd");
    }

    #[test]
    fn new_rows_keep_the_sort() {
        let mut t = table();
        t.sort_by(Some((0, false)));
        t.rows.push(TableRow::new("e", [TableCell::from("aardvark")]));
        t.reorder();
        assert_eq!(ids(&t), "ebdca");
    }
}
