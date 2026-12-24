//! Borrowed, page-bounded projections. Sorting and selection stay application-owned.
use super::{Node, Role, ViewBuilder, WidgetExt};
use meneau_kernel::{CollectionInfo as Info, accesskit::SortDirection};

/// Column and direction requested by a header click.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GridSort {
    /// Zero-based column.
    pub column: usize,
    /// True for highest values first.
    pub descending: bool,
}
/// User intent. Resolve the index against the application's sorted view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GridAction {
    /// Change the sort order.
    Sort(GridSort),
    /// Select a stable item key.
    Select(u64),
    /// Start the visible range at this zero-based row.
    Page(usize),
}
/// Build a header and one fixed-size page without storing the source or its permutation.
#[must_use]
pub struct DataGrid<'u, 'v, 'a, A> {
    ui: &'u ViewBuilder<'v, A>,
    headers: &'a [&'a str],
    count: usize,
    first: usize,
    limit: usize,
    sort: Option<GridSort>,
    selected: Option<u64>,
}
impl<'u, 'v, 'a, A> DataGrid<'u, 'v, 'a, A> {
    pub(super) fn new(ui: &'u ViewBuilder<'v, A>, headers: &'a [&'a str], count: usize) -> Self {
        Self {
            ui,
            headers,
            count,
            first: 0,
            limit: 20,
            sort: None,
            selected: None,
        }
    }
    /// Show the page containing the requested row, clamped to the last available page.
    pub fn page(mut self, first: usize, size: usize) -> Self {
        self.limit = size.max(1);
        self.first = first.min(self.count.saturating_sub(1)) / self.limit * self.limit;
        self
    }
    /// Reflect the application's current sort direction.
    pub fn sorted(mut self, sort: GridSort) -> Self {
        self.sort = Some(sort);
        self
    }
    /// Reflect the application selection across sorting or paging.
    pub fn selected(mut self, key: Option<u64>) -> Self {
        self.selected = key;
        self
    }
    /// Build only visible rows. The key and cell callbacks receive absolute row indices.
    pub fn build(
        self,
        mut key: impl FnMut(usize) -> u64,
        mut cell: impl FnMut(usize, usize) -> Node,
        mut dispatch: impl FnMut(GridAction) -> A,
    ) -> Node {
        let ui = self.ui;
        let t = ui.theme();
        let columns = self.headers.len().min(u16::MAX as usize);
        if columns == 0 {
            return ui.panel().role(Role::Grid).build();
        }
        let headers = self
            .headers
            .iter()
            .take(columns)
            .enumerate()
            .map(|(i, label)| {
                let sort = self.sort.filter(|s| s.column == i);
                let reverse = sort.is_some_and(|s| !s.descending);
                let dir = sort.map(|s| {
                    if s.descending {
                        SortDirection::Descending
                    } else {
                        SortDirection::Ascending
                    }
                });
                let mark = match dir {
                    Some(SortDirection::Descending) => " ↓",
                    Some(_) => " ↑",
                    _ => "",
                };
                let mut header = ui
                    .button(&format!("{label}{mark}"))
                    .role(Role::ColumnHeader)
                    .key(i as u64)
                    .padding_x(4)
                    .height(32)
                    .fill(t.panel_active);
                header.d.props.collection = Some(Info::Header(i, dir));
                header.on_click(dispatch(GridAction::Sort(GridSort {
                    column: i,
                    descending: reverse,
                })))
            });
        let mut header = ui.grid(columns as u16, headers).role(Role::Row);
        header.d.props.collection = Some(Info::Row(0));
        let mut rows = vec![header.build()];
        let end = self.first.saturating_add(self.limit).min(self.count);
        for r in self.first..end {
            let id = key(r);
            let selected = self.selected == Some(id);
            let cells = (0..columns).map(|c| {
                let mut cell = ui
                    .row([cell(r, c)])
                    .align_center()
                    .justify_center()
                    .role(Role::Cell);
                cell.d.props.collection = Some(Info::Cell(c));
                cell.build()
            });
            let mut row = ui
                .grid(columns as u16, cells)
                .key(id)
                .role(Role::Row)
                .selected(selected)
                .height(30)
                .rounded(5)
                .ink(t.focus)
                .hover_bg(t.hover);
            if selected {
                row = row.background(t.selected);
            }
            row.d.props.collection = Some(Info::Row(r.saturating_add(1)));
            rows.push(row.on_click(dispatch(GridAction::Select(id))));
        }
        let mut grid = ui.column(rows).role(Role::Grid);
        grid.d.props.collection = Some(Info::Grid {
            rows: self.count.saturating_add(1),
            columns,
        });
        if self.count <= self.limit {
            return grid.build();
        }
        let pager = ui
            .row([
                ui.button("‹")
                    .name("Previous page")
                    .height(30)
                    .disabled(self.first == 0)
                    .on_click(dispatch(GridAction::Page(
                        self.first.saturating_sub(self.limit),
                    ))),
                ui.text(&format!("{}–{} / {}", self.first + 1, end, self.count))
                    .color(t.muted)
                    .build(),
                ui.button("›")
                    .name("Next page")
                    .height(30)
                    .disabled(end == self.count)
                    .on_click(dispatch(GridAction::Page(end))),
            ])
            .space_between()
            .align_center()
            .build();
        ui.column([grid.build(), pager]).gap(8).build()
    }
}
