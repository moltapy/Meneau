//! Interactive, theme-aware [`DataGrid`] built on [`UiElement`],
//! [`Entity<DataGridModel>`], and semantic grid accessibility roles.
//!
//! Features:
//! - Fixed/minimum-width column headers with click-to-sort indicators (`▲`/`▼`)
//! - Stable case-insensitive column sorting via [`DataGridModel::visible_row_indices`]
//! - Click and double-click row selection/activation
//! - Full keyboard navigation (`ArrowDown`/`ArrowUp`, `Home`/`End`, `Enter`)
//! - `Grid`, `Row`, `ColumnHeader`, and `GridCell` accessibility semantics

use std::collections::HashMap;
use std::sync::Arc;

use meneau_core::{
    Accessibility, AccessibilityRole, Color, CursorIcon, Edges, Element, InputKey, LayoutNode,
    Pixels, PointerButton, Rect, Scene, px,
};

use super::scroll_view::{ScrollViewModel, scroll_view, snapped_offset};
use crate::runtime::element::{
    AnyElement, FocusId, InteractKey, IntoUiElement, KeyDownEvent, UiElement, WindowContext, div,
    offset_layout_node, text,
};
use crate::runtime::store::{
    AppContext, Entity, EntityContext, EventEmitter, SharedString, Subscription,
};
use crate::runtime::transaction::UiAction;

const DEFAULT_COLUMN_WIDTH: f32 = 140.0;
const DEFAULT_MIN_COLUMN_WIDTH: f32 = 48.0;
const DEFAULT_ROW_HEIGHT: f32 = 32.0;
const VIRTUAL_OVERSCAN_ROWS: usize = 4;

/// Ordering direction for a sorted [`DataGrid`] column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[must_use]
pub enum SortDirection {
    /// Values ordered from smallest to largest.
    Ascending,
    /// Values ordered from largest to smallest.
    Descending,
}

impl SortDirection {
    /// Returns the opposite sort direction.
    pub const fn toggled(self) -> Self {
        match self {
            Self::Ascending => Self::Descending,
            Self::Descending => Self::Ascending,
        }
    }

    /// Returns `true` when ordered ascending.
    pub const fn is_ascending(self) -> bool {
        matches!(self, Self::Ascending)
    }

    /// Returns `true` when ordered descending.
    pub const fn is_descending(self) -> bool {
        matches!(self, Self::Descending)
    }
}

/// Active sort specification for a [`DataGridModel`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[must_use]
pub struct DataGridSort {
    /// Zero-based column index being sorted.
    pub column: usize,
    /// Ordering direction for `column`.
    pub direction: SortDirection,
}

impl DataGridSort {
    /// Creates a sort specification for `column` in `direction`.
    pub const fn new(column: usize, direction: SortDirection) -> Self {
        Self { column, direction }
    }
}

/// Column definition inside a [`DataGridModel`].
#[derive(Clone, Debug, PartialEq)]
#[must_use]
pub struct DataGridColumn {
    label: SharedString,
    width: f32,
    min_width: f32,
    sortable: bool,
}

impl DataGridColumn {
    /// Creates a new sortable column with `label` and default width.
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            width: DEFAULT_COLUMN_WIDTH,
            min_width: DEFAULT_MIN_COLUMN_WIDTH,
            sortable: true,
        }
    }

    /// Sets the preferred logical column width in pixels.
    pub fn width(mut self, width: f32) -> Self {
        self.width = sanitize_non_negative(width);
        self
    }

    /// Sets the minimum logical column width in pixels.
    pub fn min_width(mut self, min_width: f32) -> Self {
        self.min_width = sanitize_non_negative(min_width);
        self
    }

    /// Sets whether clicking this column's header toggles sorting.
    pub fn sortable(mut self, sortable: bool) -> Self {
        self.sortable = sortable;
        self
    }

    /// Returns the column header label.
    pub fn label(&self) -> &SharedString {
        &self.label
    }

    /// Returns the effective logical column width (at least `min_width`).
    pub fn effective_width(&self) -> f32 {
        self.width.max(self.min_width)
    }

    /// Returns the minimum logical column width.
    pub const fn column_min_width(&self) -> f32 {
        self.min_width
    }

    /// Returns whether this column can be sorted by clicking its header.
    pub const fn is_sortable(&self) -> bool {
        self.sortable
    }
}

/// One data row inside a [`DataGridModel`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub struct DataGridRow {
    id: SharedString,
    cells: Vec<SharedString>,
}

impl DataGridRow {
    /// Creates a row with stable identifier `id` and text `cells` in column order.
    pub fn new(id: impl Into<SharedString>, cells: Vec<SharedString>) -> Self {
        Self {
            id: id.into(),
            cells,
        }
    }

    /// Returns the stable row identifier.
    pub fn id(&self) -> &SharedString {
        &self.id
    }

    /// Returns the cell values in column order.
    pub fn cells(&self) -> &[SharedString] {
        &self.cells
    }
}

/// Typed events emitted by [`DataGridModel`] via [`EventEmitter`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DataGridEvent {
    /// The selected row index (in the original row slice) changed.
    Selected(usize),
    /// The row at the given index (in the original row slice) was activated via
    /// `Enter` or double-click.
    Activated(usize),
    /// The grid sort specification changed.
    Sorted(DataGridSort),
}

/// Stateful model for a [`DataGrid`], owned by an [`Entity<DataGridModel>`].
pub struct DataGridModel {
    columns: Arc<[DataGridColumn]>,
    rows: Arc<[DataGridRow]>,
    sorted_indices: Arc<[usize]>,
    original_to_visual: Vec<usize>,
    row_indices_by_id: HashMap<SharedString, Vec<usize>>,
    row_occurrence_rank: Arc<[usize]>,
    selected: Option<usize>,
    sort: Option<DataGridSort>,
    focus: FocusId,
    scroll: Entity<ScrollViewModel>,
    _scroll_sub: Option<Subscription>,
    last_row_height: f32,
}

impl EventEmitter<DataGridEvent> for DataGridModel {}

impl DataGridModel {
    /// Creates a new grid model with `columns` and `rows` and no initial selection or sort.
    pub fn new(
        columns: Vec<DataGridColumn>,
        rows: Vec<DataGridRow>,
        cx: &mut EntityContext<'_, Self>,
    ) -> Self {
        let scroll = cx.new_entity(ScrollViewModel::new);
        let scroll_sub = cx.observe(&scroll, |_this, _observed, cx| {
            cx.notify();
        });
        let mut model = Self {
            columns: Arc::from(columns),
            rows: Arc::from(rows),
            sorted_indices: Arc::from([]),
            original_to_visual: Vec::new(),
            row_indices_by_id: HashMap::new(),
            row_occurrence_rank: Arc::from([]),
            selected: None,
            sort: None,
            focus: FocusId::new(),
            scroll,
            _scroll_sub: scroll_sub,
            last_row_height: DEFAULT_ROW_HEIGHT,
        };
        model.rebuild_sorted_indices();
        model
    }

    /// Returns the stable [`FocusId`] used for keyboard navigation.
    pub const fn focus_id(&self) -> FocusId {
        self.focus
    }

    /// Returns the internal [`ScrollViewModel`] managing grid body scrolling.
    pub const fn scroll_model(&self) -> &Entity<ScrollViewModel> {
        &self.scroll
    }

    /// Returns the column definitions.
    pub fn columns(&self) -> &[DataGridColumn] {
        &self.columns
    }

    /// Returns the raw rows in their original order.
    pub fn rows(&self) -> &[DataGridRow] {
        &self.rows
    }

    /// Replaces the grid rows and preserves selection by row ID when still present.
    pub fn set_rows(&mut self, rows: Vec<DataGridRow>, cx: &mut EntityContext<'_, Self>) {
        let selected_key = self.selected.and_then(|i| {
            let id = self.rows.get(i)?.id.clone();
            let rank = self.row_occurrence_rank.get(i).copied().unwrap_or(0);
            Some((id, rank))
        });
        self.rows = Arc::from(rows);
        self.rebuild_sorted_indices();
        self.selected = selected_key.and_then(|(id, rank)| self.resolve_row_index(&id, rank));
        if let Some(&pos) = self.selected.and_then(|i| self.original_to_visual.get(i)) {
            self.ensure_visual_pos_visible(pos, cx);
        }
        cx.notify();
    }

    /// Replaces the column definitions and clears sort if its column index is out of range.
    pub fn set_columns(&mut self, columns: Vec<DataGridColumn>, cx: &mut EntityContext<'_, Self>) {
        let sort_cleared = self.sort.is_some_and(|s| s.column >= columns.len());
        self.columns = Arc::from(columns);
        if sort_cleared {
            self.sort = None;
        }
        self.rebuild_sorted_indices();
        if sort_cleared
            && let Some(&pos) = self.selected.and_then(|i| self.original_to_visual.get(i))
        {
            self.ensure_visual_pos_visible(pos, cx);
        }
        cx.notify();
    }

    /// Returns the currently selected original row index, if any.
    pub const fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// Returns the active sort specification, if any.
    pub const fn sort(&self) -> Option<DataGridSort> {
        self.sort
    }

    /// Selects the row at original index `row`, emitting [`DataGridEvent::Selected`].
    ///
    /// Returns `false` if `row` is out of range or already selected.
    pub fn select(&mut self, row: usize, cx: &mut EntityContext<'_, Self>) -> bool {
        if row >= self.rows.len() || self.selected == Some(row) {
            return false;
        }
        self.selected = Some(row);
        cx.emit(DataGridEvent::Selected(row));
        cx.notify();
        true
    }

    /// Clears the current selection.
    pub fn clear_selection(&mut self, cx: &mut EntityContext<'_, Self>) {
        if self.selected.is_some() {
            self.selected = None;
            cx.notify();
        }
    }

    /// Activates the row at original index `row`, selecting it first if needed.
    pub fn activate(&mut self, row: usize, cx: &mut EntityContext<'_, Self>) {
        if row >= self.rows.len() {
            return;
        }
        if self.selected != Some(row) {
            self.selected = Some(row);
            cx.emit(DataGridEvent::Selected(row));
        }
        cx.emit(DataGridEvent::Activated(row));
        cx.notify();
    }

    /// Moves selection to the next row in visual (sorted) order and scrolls it into view.
    pub fn select_next(&mut self, cx: &mut EntityContext<'_, Self>) {
        let len = self.sorted_indices.len();
        if len == 0 {
            return;
        }
        let next_pos = match self
            .selected
            .and_then(|sel| self.original_to_visual.get(sel).copied())
        {
            Some(pos) => (pos + 1).min(len.saturating_sub(1)),
            None => 0,
        };
        if let Some(&row_idx) = self.sorted_indices.get(next_pos) {
            self.select(row_idx, cx);
            self.ensure_visual_pos_visible(next_pos, cx);
        }
    }

    /// Moves selection to the previous row in visual (sorted) order and scrolls it into view.
    pub fn select_prev(&mut self, cx: &mut EntityContext<'_, Self>) {
        let len = self.sorted_indices.len();
        if len == 0 {
            return;
        }
        let prev_pos = match self
            .selected
            .and_then(|sel| self.original_to_visual.get(sel).copied())
        {
            Some(pos) => pos.saturating_sub(1),
            None => len.saturating_sub(1),
        };
        if let Some(&row_idx) = self.sorted_indices.get(prev_pos) {
            self.select(row_idx, cx);
            self.ensure_visual_pos_visible(prev_pos, cx);
        }
    }

    /// Moves selection forward by one viewport page in visual order and scrolls it into view.
    pub fn select_page_down(&mut self, cx: &mut EntityContext<'_, Self>) {
        let len = self.sorted_indices.len();
        if len == 0 {
            return;
        }
        let page_rows = self.page_row_count(cx.app());
        let next_pos = match self
            .selected
            .and_then(|sel| self.original_to_visual.get(sel).copied())
        {
            Some(pos) => pos.saturating_add(page_rows).min(len.saturating_sub(1)),
            None => 0,
        };
        if let Some(&row_idx) = self.sorted_indices.get(next_pos) {
            self.select(row_idx, cx);
            self.ensure_visual_pos_visible(next_pos, cx);
        }
    }

    /// Moves selection backward by one viewport page in visual order and scrolls it into view.
    pub fn select_page_up(&mut self, cx: &mut EntityContext<'_, Self>) {
        if self.sorted_indices.is_empty() {
            return;
        }
        let page_rows = self.page_row_count(cx.app());
        let prev_pos = match self
            .selected
            .and_then(|sel| self.original_to_visual.get(sel).copied())
        {
            Some(pos) => pos.saturating_sub(page_rows),
            None => 0,
        };
        if let Some(&row_idx) = self.sorted_indices.get(prev_pos) {
            self.select(row_idx, cx);
            self.ensure_visual_pos_visible(prev_pos, cx);
        }
    }

    /// Selects the first row in visual (sorted) order and scrolls it into view.
    pub fn select_first(&mut self, cx: &mut EntityContext<'_, Self>) {
        if let Some(&first) = self.sorted_indices.first() {
            self.select(first, cx);
            self.ensure_visual_pos_visible(0, cx);
        }
    }

    /// Selects the last row in visual (sorted) order and scrolls it into view.
    pub fn select_last(&mut self, cx: &mut EntityContext<'_, Self>) {
        if let Some(&last) = self.sorted_indices.last() {
            let last_pos = self.sorted_indices.len().saturating_sub(1);
            self.select(last, cx);
            self.ensure_visual_pos_visible(last_pos, cx);
        }
    }

    fn page_row_count(&self, cx: &AppContext) -> usize {
        let row_h = self.last_row_height.max(1.0);
        let vp_h = self
            .scroll
            .read(cx)
            .map(ScrollViewModel::viewport_height)
            .unwrap_or(0.0);
        if vp_h > row_h {
            (vp_h / row_h).floor().max(1.0) as usize
        } else {
            1
        }
    }

    fn ensure_visual_pos_visible(&mut self, visual_pos: usize, cx: &mut EntityContext<'_, Self>) {
        let row_h = self.last_row_height.max(1.0);
        let row_top = (visual_pos as f32) * row_h;
        let row_bottom = row_top + row_h;
        let Some((offset_y, viewport_h)) = self
            .scroll
            .read(cx.app())
            .map(|s| (s.offset_y(), s.viewport_height()))
        else {
            return;
        };
        if viewport_h <= 0.0 || row_top < offset_y {
            self.scroll.update(cx.app(), |s, scx| {
                s.scroll_to(row_top, scx);
            });
        } else if row_bottom > offset_y + viewport_h {
            let target = (row_bottom - viewport_h).max(0.0);
            self.scroll.update(cx.app(), |s, scx| {
                s.scroll_to(target, scx);
            });
        }
    }

    /// Sets or clears the active sort specification and rebuilds the cached row order.
    ///
    /// Ignores specifications referencing out-of-range or non-sortable columns.
    pub fn set_sort(&mut self, sort: Option<DataGridSort>, cx: &mut EntityContext<'_, Self>) {
        let validated = match sort {
            Some(spec) => match self.columns.get(spec.column) {
                Some(col) if col.sortable => Some(spec),
                _ => return,
            },
            None => None,
        };
        if self.sort == validated {
            return;
        }
        self.sort = validated;
        self.rebuild_sorted_indices();
        if let Some(&pos) = self.selected.and_then(|i| self.original_to_visual.get(i)) {
            self.ensure_visual_pos_visible(pos, cx);
        }
        if let Some(spec) = validated {
            cx.emit(DataGridEvent::Sorted(spec));
        }
        cx.notify();
    }

    /// Toggles sorting on `column`, flipping direction when already sorted by `column`.
    ///
    /// Ignores out-of-range or non-sortable columns.
    pub fn toggle_sort(&mut self, column: usize, cx: &mut EntityContext<'_, Self>) {
        let Some(col) = self.columns.get(column) else {
            return;
        };
        if !col.sortable {
            return;
        }
        let next_dir = match self.sort {
            Some(current) if current.column == column => current.direction.toggled(),
            _ => SortDirection::Ascending,
        };
        let next_sort = DataGridSort::new(column, next_dir);
        self.set_sort(Some(next_sort), cx);
    }

    /// Returns cached original row indices ordered according to the active sort specification.
    pub fn visible_row_indices(&self) -> Vec<usize> {
        self.sorted_indices.to_vec()
    }

    fn resolve_row_index(&self, id: &SharedString, occurrence_rank: usize) -> Option<usize> {
        self.row_indices_by_id
            .get(id)
            .and_then(|indices| indices.get(occurrence_rank).copied())
    }

    fn rebuild_sorted_indices(&mut self) {
        self.sort_rows();
        self.original_to_visual.resize(self.rows.len(), 0);
        self.row_indices_by_id.clear();
        let mut ranks = Vec::with_capacity(self.rows.len());
        for (original, row) in self.rows.iter().enumerate() {
            let entry = self.row_indices_by_id.entry(row.id.clone()).or_default();
            let rank = entry.len();
            entry.push(original);
            ranks.push(rank);
        }
        self.row_occurrence_rank = Arc::from(ranks);
        for (visual, &original) in self.sorted_indices.iter().enumerate() {
            if let Some(slot) = self.original_to_visual.get_mut(original) {
                *slot = visual;
            }
        }
    }

    fn sort_rows(&mut self) {
        let len = self.rows.len();
        let Some(sort) = self.sort.filter(|s| s.column < self.columns.len()) else {
            self.sorted_indices = Arc::from((0..len).collect::<Vec<_>>());
            return;
        };
        let col = sort.column;
        let dir = sort.direction;
        // Precompute lowercase sort keys once per row instead of allocating per comparison.
        let mut keyed: Vec<(usize, String)> = (0..len)
            .map(|idx| {
                let raw = self
                    .rows
                    .get(idx)
                    .and_then(|r| r.cells.get(col))
                    .map_or("", SharedString::as_str);
                (idx, raw.to_lowercase())
            })
            .collect();
        let rows = &self.rows;
        keyed.sort_by(|(a_idx, a_lower), (b_idx, b_lower)| {
            let a_raw = rows
                .get(*a_idx)
                .and_then(|r| r.cells.get(col))
                .map_or("", SharedString::as_str);
            let b_raw = rows
                .get(*b_idx)
                .and_then(|r| r.cells.get(col))
                .map_or("", SharedString::as_str);
            let ord = a_lower.cmp(b_lower).then_with(|| a_raw.cmp(b_raw));
            match dir {
                SortDirection::Ascending => ord,
                SortDirection::Descending => ord.reverse(),
            }
        });
        self.sorted_indices = Arc::from(keyed.into_iter().map(|(idx, _)| idx).collect::<Vec<_>>());
    }
}

/// Creates a theme-aware, keyboard-navigable [`DataGrid`] bound to `model`.
pub fn data_grid(model: &Entity<DataGridModel>) -> DataGrid {
    DataGrid::new(model.clone())
}

/// Interactive tabular data grid element (`UiElement`).
#[must_use]
pub struct DataGrid {
    key: Option<InteractKey>,
    label: Option<SharedString>,
    model: Entity<DataGridModel>,
    row_height: f32,
    width: Option<Pixels>,
    height: Option<Pixels>,
    width_full: bool,
    height_full: bool,
}

impl DataGrid {
    /// Creates a new data grid bound to `model`.
    pub fn new(model: Entity<DataGridModel>) -> Self {
        Self {
            key: None,
            label: None,
            model,
            row_height: DEFAULT_ROW_HEIGHT,
            width: None,
            height: None,
            width_full: false,
            height_full: false,
        }
    }

    /// Sets a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Sets the accessible name of the grid.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Sets the logical height of each data row in pixels (defaults to `32.0`).
    pub fn row_height(mut self, height: f32) -> Self {
        let sanitized = sanitize_non_negative(height);
        if sanitized > 0.0 {
            self.row_height = sanitized;
        }
        self
    }

    /// Sets a fixed logical width for the grid.
    pub fn w(mut self, width: impl Into<Pixels>) -> Self {
        self.width = Some(width.into());
        self.width_full = false;
        self
    }

    /// Sets a fixed logical height for the grid.
    pub fn h(mut self, height: impl Into<Pixels>) -> Self {
        self.height = Some(height.into());
        self.height_full = false;
        self
    }

    /// Stretches grid width to 100% of parent.
    pub fn w_full(mut self) -> Self {
        self.width = None;
        self.width_full = true;
        self
    }

    /// Stretches grid height to 100% of parent.
    pub fn h_full(mut self) -> Self {
        self.height = None;
        self.height_full = true;
        self
    }

    /// Stretches grid width and height to 100% of parent.
    pub fn size_full(self) -> Self {
        self.w_full().h_full()
    }

    /// Binds a view-scoped [`UiAction`] receiving [`DataGridEvent`] emissions from the underlying [`DataGridModel`].
    pub fn on_event(self, action: UiAction<DataGridEvent>) -> BoundDataGrid {
        BoundDataGrid {
            inner: self,
            on_event: action,
        }
    }

    fn build_grid(&self, window: &WindowContext, cx: &mut AppContext) -> AnyElement {
        let theme = cx.theme();
        let header_h = (self.row_height.max(30.0) * cx.text_scale().clamp(1.0, 1.4))
            .round()
            .max(1.0);
        let row_h = (self.row_height * cx.text_scale().clamp(1.0, 1.4))
            .round()
            .max(1.0);

        self.model.update(cx, |m, _cx| {
            m.last_row_height = row_h;
        });

        let Some(snapshot) = self.model.read(cx).map(|m| {
            (
                Arc::clone(&m.columns),
                Arc::clone(&m.rows),
                m.selected,
                m.sort,
                m.focus,
                m.scroll.clone(),
                Arc::clone(&m.sorted_indices),
                Arc::clone(&m.row_occurrence_rank),
            )
        }) else {
            return div().into_any_element();
        };
        let (
            columns,
            rows,
            selected,
            sort,
            focus_id,
            scroll_model,
            visible_indices,
            row_occurrence_rank,
        ) = snapshot;

        let total_width: f32 = columns.iter().map(DataGridColumn::effective_width).sum();
        // Advance both axes before choosing the virtual window. Prepaint only
        // reconciles these offsets against this frame's final body dimensions.
        scroll_model.update(cx, |s, cx| s.advance_scroll(cx));
        let measured_viewport_h = scroll_model
            .read(cx)
            .map_or(0., ScrollViewModel::viewport_height);

        let mut header_cells: Vec<AnyElement> = Vec::with_capacity(columns.len());
        for (col_idx, col) in columns.iter().enumerate() {
            let col_sort = sort.filter(|s| s.column == col_idx).map(|s| s.direction);
            let mut semantic =
                Accessibility::new(AccessibilityRole::ColumnHeader).label(col.label.as_str());
            if let Some(dir) = col_sort {
                semantic = semantic.description(match dir {
                    SortDirection::Ascending => "sorted ascending",
                    SortDirection::Descending => "sorted descending",
                });
            }

            let indicator = match col_sort {
                Some(SortDirection::Ascending) => " ▲",
                Some(SortDirection::Descending) => " ▼",
                None => "",
            };
            let title_text = if indicator.is_empty() {
                col.label.clone()
            } else {
                SharedString::from(format!("{}{}", col.label, indicator))
            };

            let mut cell = div()
                .accessibility(semantic)
                .w(px(col.effective_width()))
                .min_w(px(col.min_width))
                .flex_shrink(0.0)
                .h_full()
                .flex_row()
                .items_center()
                .px(10.0)
                .clip()
                .border_widths(Edges::new(0.0, 1.0, 0.0, 0.0), theme.border)
                .child(text(title_text).size(12.5).semibold().truncate().color(
                    if col_sort.is_some() {
                        theme.text
                    } else {
                        theme.muted
                    },
                ));

            if col.sortable {
                let sort_model = self.model.clone();
                cell = cell
                    .hover_bg(theme.hover)
                    .cursor(CursorIcon::Pointer)
                    .on_raw_click(move |ev, control, window, cx| {
                        if ev.button != PointerButton::Left {
                            return;
                        }
                        window.focus(focus_id);
                        sort_model.update(cx, |m, cx| m.toggle_sort(col_idx, cx));
                        control.stop_propagation();
                    });
            }

            header_cells.push(cell.into_any_element());
        }

        let header_inner = div()
            .accessibility(Accessibility::new(AccessibilityRole::Row))
            .flex_row()
            .items_center()
            .flex_shrink(0.0)
            .h_full()
            .min_w(px(total_width))
            .children(header_cells);

        let header_row = div()
            .flex_row()
            .items_center()
            .flex_shrink(0.0)
            .h(px(header_h))
            .w_full()
            .bg(theme.header)
            .border_widths(Edges::new(0.0, 0.0, 1.0, 0.0), theme.border)
            .clip()
            .child(HorizontalOffsetHeader {
                scroll: scroll_model.clone(),
                inner: header_inner.into_any_element(),
            });

        // Virtualize body rows around the current vertical scroll offset while
        // preserving exact content height via top and bottom spacer boxes.
        let total_rows = visible_indices.len();
        let effective_viewport_h = if measured_viewport_h > 0.0 {
            measured_viewport_h
        } else if let Some(h) = self.height {
            (h.get() - header_h).max(row_h)
        } else {
            (window.viewport().height - header_h).max(row_h)
        };
        let max_y = (total_rows as f32 * row_h - effective_viewport_h).max(0.);
        let scroll_y = scroll_model
            .read(cx)
            .map_or(0., |s| s.virtual_offset_y(max_y));
        let first_visible = if scroll_y.is_finite() && scroll_y > 0.0 {
            ((scroll_y / row_h).floor() as usize).min(total_rows)
        } else {
            0
        };
        let visible_count =
            ((effective_viewport_h / row_h).ceil().max(1.0) as usize).min(total_rows);
        let start = first_visible.saturating_sub(VIRTUAL_OVERSCAN_ROWS);
        let end = first_visible
            .saturating_add(visible_count)
            .saturating_add(VIRTUAL_OVERSCAN_ROWS)
            .min(total_rows);

        let mut row_elements: Vec<AnyElement> =
            Vec::with_capacity(end.saturating_sub(start).saturating_add(2));
        if start > 0 {
            let top_h = (start as f32) * row_h;
            row_elements.push(
                div()
                    .h(px(top_h))
                    .min_w(px(total_width))
                    .flex_shrink(0.0)
                    .into_any_element(),
            );
        }

        for visual_pos in start..end {
            let Some(&row_idx) = visible_indices.get(visual_pos) else {
                continue;
            };
            let Some(row) = rows.get(row_idx) else {
                continue;
            };
            let is_selected = selected == Some(row_idx);
            let row_bg = if is_selected {
                theme.selected
            } else if visual_pos % 2 == 1 {
                theme.panel
            } else {
                Color::TRANSPARENT
            };
            let text_color = if is_selected {
                theme.on_selected
            } else {
                theme.text
            };

            let mut cells: Vec<AnyElement> = Vec::with_capacity(columns.len());
            for (col_idx, col) in columns.iter().enumerate() {
                let cell_value = row
                    .cells
                    .get(col_idx)
                    .cloned()
                    .unwrap_or_else(SharedString::empty);
                let cell = div()
                    .accessibility(
                        Accessibility::new(AccessibilityRole::GridCell).label(cell_value.as_str()),
                    )
                    .w(px(col.effective_width()))
                    .min_w(px(col.min_width))
                    .flex_shrink(0.0)
                    .h_full()
                    .flex_row()
                    .items_center()
                    .px(10.0)
                    .clip()
                    .child(text(cell_value).size(13.0).truncate().color(text_color));
                cells.push(cell.into_any_element());
            }

            let click_model = self.model.clone();
            let row_id = row.id.clone();
            let row_rank = row_occurrence_rank.get(row_idx).copied().unwrap_or(0);
            let mut row_div = div()
                .interact_key(row.id.as_str())
                .accessibility(
                    Accessibility::new(AccessibilityRole::Row)
                        .label(row.id.as_str())
                        .selected(is_selected),
                )
                .flex_row()
                .items_center()
                .flex_shrink(0.0)
                .h(px(row_h))
                .min_w(px(total_width))
                .bg(row_bg)
                .border_widths(Edges::new(0.0, 0.0, 1.0, 0.0), theme.border)
                .cursor(CursorIcon::Pointer)
                .on_raw_click(move |ev, control, window, cx| {
                    if ev.button != PointerButton::Left {
                        return;
                    }
                    window.focus(focus_id);
                    click_model.update(cx, |m, cx| {
                        let Some(index) = m.resolve_row_index(&row_id, row_rank) else {
                            return;
                        };
                        if ev.click_count.is_double() {
                            m.activate(index, cx);
                        } else {
                            m.select(index, cx);
                        }
                    });
                    control.stop_propagation();
                })
                .children(cells);

            if !is_selected {
                row_div = row_div.hover_bg(theme.hover);
            }

            row_elements.push(row_div.into_any_element());
        }

        if end < total_rows {
            let bottom_h = ((total_rows - end) as f32) * row_h;
            row_elements.push(
                div()
                    .h(px(bottom_h))
                    .min_w(px(total_width))
                    .flex_shrink(0.0)
                    .into_any_element(),
            );
        }

        let key_model = self.model.clone();
        let mut grid_semantic = Accessibility::new(AccessibilityRole::Grid);
        if let Some(ref label) = self.label {
            grid_semantic = grid_semantic.label(label.as_str());
        }

        let mut root = div()
            .flex_col()
            .bg(theme.background)
            .border(1.0, theme.border)
            .rounded(6.0)
            .clip()
            .track_focus(focus_id)
            .key_context("DataGrid")
            .accessibility(grid_semantic)
            .on_raw_key_down(
                move |ev: &KeyDownEvent, control, _window, cx| match ev.key {
                    InputKey::ArrowDown => {
                        key_model.update(cx, |m, cx| m.select_next(cx));
                        control.stop_propagation();
                        control.prevent_default();
                    }
                    InputKey::ArrowUp => {
                        key_model.update(cx, |m, cx| m.select_prev(cx));
                        control.stop_propagation();
                        control.prevent_default();
                    }
                    InputKey::PageDown => {
                        key_model.update(cx, |m, cx| m.select_page_down(cx));
                        control.stop_propagation();
                        control.prevent_default();
                    }
                    InputKey::PageUp => {
                        key_model.update(cx, |m, cx| m.select_page_up(cx));
                        control.stop_propagation();
                        control.prevent_default();
                    }
                    InputKey::Home => {
                        key_model.update(cx, |m, cx| m.select_first(cx));
                        control.stop_propagation();
                        control.prevent_default();
                    }
                    InputKey::End => {
                        key_model.update(cx, |m, cx| m.select_last(cx));
                        control.stop_propagation();
                        control.prevent_default();
                    }
                    InputKey::Enter => {
                        let sel = key_model.read(cx).and_then(|m| m.selected);
                        if let Some(row_idx) = sel {
                            key_model.update(cx, |m, cx| m.activate(row_idx, cx));
                            control.stop_propagation();
                            control.prevent_default();
                        }
                    }
                    _ => {}
                },
            )
            .child(header_row)
            .child({
                let mut body = scroll_view(&scroll_model)
                    .parent_synced()
                    .allow_horizontal(true)
                    .w_full()
                    .children(row_elements);
                if self.height.is_some() || self.height_full {
                    body = body.flex_1();
                }
                body
            });

        if let Some(key) = self.key.clone() {
            root = root.key(key);
        }
        if let Some(w) = self.width {
            root = root.w(w);
        } else if self.width_full {
            root = root.w_full();
        }
        if let Some(h) = self.height {
            root = root.h(h);
        } else if self.height_full {
            root = root.h_full();
        }

        root.into_any_element()
    }
}

/// Shifts the sticky header row horizontally by `-scroll_model.offset_x()`
/// during `prepaint`/`paint` so header columns stay pixel-aligned with the
/// horizontally scrolled body rows.
struct HorizontalOffsetHeader {
    scroll: Entity<ScrollViewModel>,
    inner: AnyElement,
}

struct HorizontalOffsetPrepaint {
    shifted: Option<LayoutNode>,
}

impl UiElement for HorizontalOffsetHeader {
    type RequestLayoutState = ();
    type PrepaintState = HorizontalOffsetPrepaint;

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let mut wrapper = Element::row();
        wrapper.style.width = meneau_core::Length::Percent(1.0);
        wrapper.style.height = meneau_core::Length::Percent(1.0);
        wrapper.children.push(self.inner.request_layout(window, cx));
        (wrapper, ())
    }

    fn prepaint(
        &mut self,
        _bounds: Rect,
        node: &LayoutNode,
        _layout: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> Self::PrepaintState {
        let offset_x = self
            .scroll
            .read(cx)
            .map(ScrollViewModel::offset_x)
            .unwrap_or(0.0);
        let render_offset_x = snapped_offset(offset_x, window.scale_factor());
        let shifted = node
            .children
            .first()
            .map(|child| offset_layout_node(child, -render_offset_x, 0.0));
        if let Some(ref shifted_node) = shifted {
            self.inner
                .prepaint(shifted_node.rect, shifted_node, window, cx);
        }
        HorizontalOffsetPrepaint { shifted }
    }

    fn paint(
        &mut self,
        _bounds: Rect,
        _node: &LayoutNode,
        _layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut Scene,
    ) {
        if let Some(ref shifted_node) = prepaint.shifted {
            self.inner
                .paint(shifted_node.rect, shifted_node, window, cx, scene);
        }
    }
}

/// Layout state carried by [`DataGrid`].
pub struct DataGridLayoutState {
    inner: AnyElement,
}

impl UiElement for DataGrid {
    type RequestLayoutState = DataGridLayoutState;
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let mut inner = self.build_grid(window, cx);
        let el = inner.request_layout(window, cx);
        (el, DataGridLayoutState { inner })
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        // The body is the last child, following the sticky header. Resolve
        // resize clamps before either sibling snaps its translation to pixels.
        if let Some(body) = node.children.last()
            && let Some(scroll) = self.model.read(cx).map(|m| m.scroll.clone())
        {
            scroll.update(cx, |s, cx| s.sync_layout(body, Edges::ZERO, true, cx));
        }
        layout.inner.prepaint(bounds, node, window, cx);
    }

    fn paint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut Scene,
    ) {
        layout.inner.paint(bounds, node, window, cx, scene);
    }
}

/// Action-bound [`DataGrid`] element returned by [`DataGrid::on_event`].
#[must_use]
pub struct BoundDataGrid {
    inner: DataGrid,
    on_event: UiAction<DataGridEvent>,
}

impl BoundDataGrid {
    /// Sets a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<InteractKey>) -> Self {
        self.inner = self.inner.key(key);
        self
    }

    /// Sets the accessible name of the grid.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.inner = self.inner.label(label);
        self
    }

    /// Sets the logical height of each data row in pixels (defaults to `32.0`).
    pub fn row_height(mut self, height: f32) -> Self {
        self.inner = self.inner.row_height(height);
        self
    }

    /// Sets a fixed logical width for the grid.
    pub fn w(mut self, width: impl Into<Pixels>) -> Self {
        self.inner = self.inner.w(width);
        self
    }

    /// Sets a fixed logical height for the grid.
    pub fn h(mut self, height: impl Into<Pixels>) -> Self {
        self.inner = self.inner.h(height);
        self
    }

    /// Stretches grid width to 100% of parent.
    pub fn w_full(mut self) -> Self {
        self.inner = self.inner.w_full();
        self
    }

    /// Stretches grid height to 100% of parent.
    pub fn h_full(mut self) -> Self {
        self.inner = self.inner.h_full();
        self
    }

    /// Stretches grid width and height to 100% of parent.
    pub fn size_full(mut self) -> Self {
        self.inner = self.inner.size_full();
        self
    }

    /// Replaces the view-scoped [`UiAction`] receiving [`DataGridEvent`] emissions.
    pub fn on_event(mut self, action: UiAction<DataGridEvent>) -> Self {
        self.on_event = action;
        self
    }
}

impl UiElement for BoundDataGrid {
    type RequestLayoutState = DataGridLayoutState;
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        self.inner.request_layout(window, cx)
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        window.bind_model_event(
            &self.inner.model,
            self.inner.key.clone(),
            self.on_event.clone(),
            cx,
        );
        self.inner.prepaint(bounds, node, layout, window, cx);
    }

    fn paint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut Scene,
    ) {
        self.inner
            .paint(bounds, node, layout, prepaint, window, cx, scene);
    }
}

fn sanitize_non_negative(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meneau_core::Size;

    fn sample_model(cx: &mut AppContext) -> Entity<DataGridModel> {
        let cols = vec![
            DataGridColumn::new("Name").width(160.0),
            DataGridColumn::new("Role").width(120.0).sortable(false),
        ];
        let rows = vec![
            DataGridRow::new("r1", vec!["Charlie".into(), "Lead".into()]),
            DataGridRow::new("r2", vec!["alice".into(), "Engineer".into()]),
            DataGridRow::new("r3", vec!["Bob".into(), "Designer".into()]),
        ];
        cx.new_entity(|cx| DataGridModel::new(cols, rows, cx))
    }

    #[test]
    fn sorting_and_navigation_follow_visible_order() {
        let mut cx = AppContext::new();
        let model = sample_model(&mut cx);

        model.update(&mut cx, |m, cx| m.toggle_sort(0, cx));
        let asc = model
            .read(&cx)
            .map(DataGridModel::visible_row_indices)
            .unwrap_or_default();
        assert_eq!(asc, vec![1, 2, 0]);

        // Non-sortable column leaves sort unchanged.
        model.update(&mut cx, |m, cx| m.toggle_sort(1, cx));
        assert_eq!(
            model.read(&cx).and_then(DataGridModel::sort),
            Some(DataGridSort::new(0, SortDirection::Ascending))
        );

        // Next/prev traverse sorted order.
        model.update(&mut cx, |m, cx| m.select_next(cx));
        assert_eq!(model.read(&cx).and_then(DataGridModel::selected), Some(1));
        model.update(&mut cx, |m, cx| m.select_next(cx));
        assert_eq!(model.read(&cx).and_then(DataGridModel::selected), Some(2));
        model.update(&mut cx, |m, cx| m.select_prev(cx));
        assert_eq!(model.read(&cx).and_then(DataGridModel::selected), Some(1));

        // Second toggle flips to descending.
        model.update(&mut cx, |m, cx| m.toggle_sort(0, cx));
        let desc = model
            .read(&cx)
            .map(DataGridModel::visible_row_indices)
            .unwrap_or_default();
        assert_eq!(desc, vec![0, 2, 1]);
    }

    #[test]
    fn data_grid_lays_out_with_grid_and_cell_semantics() {
        let mut cx = AppContext::new();
        let mut window = WindowContext::new(Size::new(400.0, 240.0), 1.0);
        let model = sample_model(&mut cx);
        let mut grid = data_grid(&model)
            .key("files")
            .label("Files")
            .row_height(28.0);
        let (el, _state) = grid.request_layout(&mut window, &mut cx);
        // Header row + scrollable body container holding 3 data rows.
        assert_eq!(el.children.len(), 2);
        assert_eq!(el.children[1].children[0].children.len(), 3);
    }

    #[test]
    fn keyboard_navigation_scrolls_selected_row_into_view() {
        use crate::runtime::element::{AnyView, MonospaceEstimateMeasurer};
        use crate::runtime::view::{IntoNode, Node, Ui, View};
        use meneau_core::{InputEvent, KeyState, Modifiers};

        struct GridHost {
            model: Entity<DataGridModel>,
        }
        impl View for GridHost {
            fn view(&self, _ui: &Ui<'_, Self>) -> Node {
                data_grid(&self.model)
                    .w(320.0)
                    .h(160.0)
                    .row_height(30.0)
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let cols = vec![DataGridColumn::new("Item").width(200.0)];
        let rows: Vec<_> = (0..20)
            .map(|i| DataGridRow::new(format!("row-{i}"), vec![format!("Row {i}").into()]))
            .collect();
        let model = cx.new_entity(|cx| DataGridModel::new(cols, rows, cx));
        let focus = model.read(&cx).expect("model").focus_id();
        let scroll = model.read(&cx).expect("model").scroll_model().clone();

        let host = cx.new_entity(|_| GridHost {
            model: model.clone(),
        });
        let root = AnyView::from_view(host);
        let mut window = WindowContext::new(Size::new(360.0, 200.0), 1.0);
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        assert_eq!(scroll.read(&cx).map(ScrollViewModel::offset_y), Some(0.0));
        assert!(
            scroll
                .read(&cx)
                .map(ScrollViewModel::max_scroll_y)
                .unwrap_or(0.0)
                > 0.0
        );

        window.focus(focus);
        // PageDown / End moves selection past the viewport and scrolls it into view.
        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::PageDown,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::End,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        assert_eq!(model.read(&cx).and_then(DataGridModel::selected), Some(19));
        let scrolled_bottom = scroll
            .read(&cx)
            .map(ScrollViewModel::offset_y)
            .unwrap_or(0.0);
        assert!(
            scrolled_bottom > 0.0,
            "expected body to scroll down for row 19, got {scrolled_bottom}"
        );

        // Home returns to row 0 and scrolls back to top.
        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::Home,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        assert_eq!(model.read(&cx).and_then(DataGridModel::selected), Some(0));
        assert_eq!(scroll.read(&cx).map(ScrollViewModel::offset_y), Some(0.0));
    }

    #[test]
    fn set_rows_clears_out_of_bounds_selection() {
        let mut cx = AppContext::new();
        let model = sample_model(&mut cx);
        model.update(&mut cx, |m, cx| {
            m.select(2, cx);
            m.set_rows(vec![DataGridRow::new("only", vec!["Solo".into()])], cx);
        });
        assert_eq!(model.read(&cx).and_then(DataGridModel::selected), None);
    }

    #[test]
    fn wide_table_horizontal_scroll_aligns_sticky_header_with_body_columns() {
        use crate::runtime::element::{AnyView, MonospaceEstimateMeasurer};
        use crate::runtime::view::{IntoNode, Node, Ui, View};

        struct WideGridHost {
            model: Entity<DataGridModel>,
        }
        impl View for WideGridHost {
            fn view(&self, _ui: &Ui<'_, Self>) -> Node {
                data_grid(&self.model)
                    .w_full()
                    .h(160.0)
                    .row_height(30.0)
                    .into_node()
            }
        }

        let clock = crate::runtime::VirtualClock::new(std::time::Instant::now());
        let mut cx = AppContext::with_clock(clock.clone());
        let cols = vec![
            DataGridColumn::new("ColA").width(160.0),
            DataGridColumn::new("ColB").width(160.0),
            DataGridColumn::new("ColC").width(160.0),
            DataGridColumn::new("ColD").width(160.0),
        ];
        let rows = vec![DataGridRow::new(
            "r0",
            vec!["ValA".into(), "ValB".into(), "ValC".into(), "ValD".into()],
        )];
        let model = cx.new_entity(|cx| DataGridModel::new(cols, rows, cx));
        let scroll = model.read(&cx).expect("model").scroll_model().clone();
        let host = cx.new_entity(|_| WideGridHost {
            model: model.clone(),
        });
        let root = AnyView::from_view(host);
        let mut window = WindowContext::new(Size::new(240.0, 200.0), 1.5);
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let max_x = scroll
            .read(&cx)
            .map(ScrollViewModel::max_scroll_x)
            .unwrap_or(0.0);
        assert!(
            max_x > 300.0,
            "expected wide table to allow horizontal scroll, got max_scroll_x={max_x}"
        );

        scroll.update(&mut cx, |s, scx| {
            assert!(s.scroll_to_x(240.0, scx));
        });
        let scrolled_scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let header_c = scrolled_scene
            .texts()
            .iter()
            .find(|r| r.text.as_ref() == "ColC")
            .expect("ColC header text");
        let cell_c = scrolled_scene
            .texts()
            .iter()
            .find(|r| r.text.as_ref() == "ValC")
            .expect("ValC cell text");
        assert_eq!(header_c.bounds.x, cell_c.bounds.x);
        scroll.update(&mut cx, |s, cx| assert!(s.smooth_scroll_by_x(92.5, cx)));
        let mut prev = 240.;
        for width in [240., 248., 251., 280., 265., 382.] {
            clock.advance(std::time::Duration::from_millis(16));
            window.set_viewport(Size::new(width, 200.), 1.5);
            let scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
            let x = |label: &str| {
                scene
                    .texts()
                    .iter()
                    .find(|r| r.text.as_ref() == label)
                    .unwrap()
                    .bounds
                    .x
            };
            assert_eq!(x("ColC"), x("ValC"));
            let current = scroll.read(&cx).unwrap().offset_x();
            assert_ne!(current, prev);
            prev = current;
        }
    }

    #[test]
    fn cached_sort_and_large_grid_virtualization_keep_row_builds_bounded() {
        use crate::runtime::element::{AnyView, MonospaceEstimateMeasurer};
        use crate::runtime::view::{IntoNode, Node, Ui, View};
        use meneau_core::{InputEvent, KeyState, Modifiers};

        struct LargeGridHost {
            model: Entity<DataGridModel>,
        }
        impl View for LargeGridHost {
            fn view(&self, _ui: &Ui<'_, Self>) -> Node {
                data_grid(&self.model)
                    .w(360.0)
                    .h(220.0)
                    .row_height(30.0)
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let cols = vec![
            DataGridColumn::new("Key").width(180.0),
            DataGridColumn::new("Index").width(120.0),
        ];
        let row_count = if cfg!(miri) { 120usize } else { 2000usize };
        let last_row = row_count - 1;
        let expected_h = row_count as f32 * 30.0;
        let last_key = format!("item-{last_row:04}");
        let rows: Vec<_> = (0..row_count)
            .map(|i| {
                // Reverse lexicographical keys so sorting reorders every row.
                let rev = last_row - i;
                DataGridRow::new(
                    format!("row-{i}"),
                    vec![format!("item-{rev:04}").into(), format!("{i}").into()],
                )
            })
            .collect();
        let model = cx.new_entity(|cx| DataGridModel::new(cols, rows, cx));

        // Sort ascending by Key -> last row ("item-0000") becomes first, row 0 last.
        model.update(&mut cx, |m, cx| {
            m.set_sort(Some(DataGridSort::new(0, SortDirection::Ascending)), cx);
        });
        let sorted = model
            .read(&cx)
            .map(DataGridModel::visible_row_indices)
            .unwrap_or_default();
        assert_eq!(sorted.len(), row_count);
        assert_eq!(sorted.first(), Some(&last_row));
        assert_eq!(sorted.last(), Some(&0));

        // Check that `request_layout` builds only a bounded virtualized slice of rows.
        let mut window = WindowContext::new(Size::new(400.0, 260.0), 1.0);
        let mut grid_el = data_grid(&model).w(360.0).h(220.0).row_height(30.0);
        let (el, _state) = grid_el.request_layout(&mut window, &mut cx);
        let built_children = el.children[1].children[0].children.len();
        assert!(
            built_children < 50,
            "2,000-row DataGrid must virtualize body rows, built {built_children}"
        );

        // Render full host and verify keyboard End jumps to the bottom row and updates scroll.
        let focus = model.read(&cx).expect("model").focus_id();
        let scroll = model.read(&cx).expect("model").scroll_model().clone();
        let host = cx.new_entity(|_| LargeGridHost {
            model: model.clone(),
        });
        let root = AnyView::from_view(host);
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        let total_content_h = scroll
            .read(&cx)
            .map(ScrollViewModel::content_height)
            .unwrap_or(0.0);
        assert!(
            (total_content_h - expected_h).abs() < 1.0,
            "virtualized spacer geometry must preserve exact {expected_h}px content height, got {total_content_h}"
        );

        window.focus(focus);
        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::End,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        assert_eq!(model.read(&cx).and_then(DataGridModel::selected), Some(0));
        let bottom_scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        assert!(
            scroll
                .read(&cx)
                .map(ScrollViewModel::offset_y)
                .unwrap_or(0.0)
                > expected_h - 400.0
        );
        assert!(
            bottom_scene
                .texts()
                .iter()
                .any(|r| r.text.as_ref() == last_key),
            "virtualized bottom row must render after End navigation"
        );

        model.update(&mut cx, |m, cx| m.toggle_sort(0, cx));
        let top = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        assert_eq!(scroll.read(&cx).unwrap().offset_y(), 0.);
        assert!(
            top.texts()
                .iter()
                .any(|r| r.text.as_ref() == last_key && r.bounds.y < 65.)
        );
        model.update(&mut cx, |m, cx| {
            m.set_sort(Some(DataGridSort::new(0, SortDirection::Ascending)), cx);
            for (pos, &idx) in m.sorted_indices.iter().enumerate() {
                assert_eq!(m.original_to_visual[idx], pos);
            }
            m.select_page_up(cx);
            assert_ne!(m.selected, Some(0));
            m.select_page_down(cx);
            assert_eq!(m.selected, Some(0));
        });
        let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        assert!(scroll.read(&cx).unwrap().offset_y() > expected_h - 400.0);
        model.update(&mut cx, |m, cx| m.set_rows(m.rows[..20].to_vec(), cx));
        let small = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        let sc = scroll.read(&cx).unwrap();
        assert_eq!(sc.content_height(), 600.);
        assert_eq!(sc.offset_y(), sc.max_scroll_y());
        let fifth_from_end = format!("item-{:04}", last_row - 5);
        assert!(
            small
                .texts()
                .iter()
                .any(|r| r.text.as_ref() == fifth_from_end
                    && r.bounds.y >= 30.
                    && r.bounds.y < 100.)
        );
    }

    #[test]
    fn stale_clicks_follow_row_ids_after_reorder() {
        use crate::runtime::{AnyView, IntoNode, MonospaceEstimateMeasurer, Node, Ui, View};
        use meneau_core::{ClickCount, InputEvent, Point, PointerEvent};
        struct Host(Entity<DataGridModel>);
        impl View for Host {
            fn view(&self, _: &Ui<Self>) -> Node {
                data_grid(&self.0).w(320.).h(180.).into_node()
            }
        }
        let mut cx = AppContext::new();
        let model = sample_model(&mut cx);
        let root = AnyView::from_view(cx.new_entity(|_| Host(model.clone())));
        let mut win = WindowContext::new(Size::new(360., 200.), 1.);
        let _ = win.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        let r = win
            .accessibility()
            .unwrap()
            .iter()
            .find(|n| n.role == AccessibilityRole::Row && n.label.as_deref() == Some("r1"))
            .unwrap()
            .rect;
        let position = Point::new(r.x + 8., r.y + 8.);
        model.update(&mut cx, |m, cx| {
            m.set_rows(m.rows.iter().rev().cloned().collect(), cx)
        });
        let activated = std::rc::Rc::new(std::cell::Cell::new(None));
        let log = activated.clone();
        let _sub = cx.subscribe(&model, move |event: &DataGridEvent, _| {
            if let DataGridEvent::Activated(index) = event {
                log.set(Some(*index));
            }
        });
        for click_count in [ClickCount::SINGLE, ClickCount::DOUBLE] {
            model.update(&mut cx, |m, cx| m.clear_selection(cx));
            for event in [
                PointerEvent::Pressed {
                    pointer_id: Default::default(),
                    position,
                    button: PointerButton::Left,
                    click_count,
                    contact: Default::default(),
                },
                PointerEvent::Released {
                    pointer_id: Default::default(),
                    position,
                    button: PointerButton::Left,
                    click_count,
                    contact: Default::default(),
                },
            ] {
                win.dispatch_input(InputEvent::Pointer(event), &mut cx);
            }
            cx.flush_effects();
            assert_eq!(model.read(&cx).unwrap().selected(), Some(2));
            assert_eq!(activated.get(), click_count.is_double().then_some(2));
        }
    }

    #[test]
    fn duplicate_and_empty_row_ids_click_exact_row_and_set_rows_reveals_selection() {
        use crate::runtime::{AnyView, IntoNode, MonospaceEstimateMeasurer, Node, Ui, View};
        use meneau_core::{ClickCount, InputEvent, Point, PointerEvent};

        struct Host(Entity<DataGridModel>);
        impl View for Host {
            fn view(&self, _: &Ui<Self>) -> Node {
                data_grid(&self.0)
                    .w(320.0)
                    .h(160.0)
                    .row_height(30.0)
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let cols = vec![DataGridColumn::new("Name").width(200.0)];
        let rows = vec![
            DataGridRow::new("dup", vec!["FirstDup".into()]),
            DataGridRow::new("dup", vec!["SecondDup".into()]),
            DataGridRow::new("", vec!["FirstEmpty".into()]),
            DataGridRow::new("", vec!["SecondEmpty".into()]),
        ];
        let model = cx.new_entity(|cx| DataGridModel::new(cols.clone(), rows, cx));
        let root = AnyView::from_view(cx.new_entity(|_| Host(model.clone())));
        let mut win = WindowContext::new(Size::new(360.0, 200.0), 1.0);
        let _ = win.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let row_rects: Vec<Rect> = win
            .accessibility()
            .expect("a11y")
            .iter()
            .filter(|n| n.role == AccessibilityRole::Row && n.label.is_some())
            .map(|n| n.rect)
            .collect();
        assert_eq!(row_rects.len(), 4);

        // Clicking row 0 ("dup") must select 0, not hijack row 1; same for empty IDs.
        for expected_idx in [0usize, 1, 2, 3, 0] {
            let rect = row_rects[expected_idx];
            let pos = Point::new(rect.x + 8.0, rect.y + 8.0);
            for event in [
                PointerEvent::Pressed {
                    pointer_id: Default::default(),
                    position: pos,
                    button: PointerButton::Left,
                    click_count: ClickCount::SINGLE,
                    contact: Default::default(),
                },
                PointerEvent::Released {
                    pointer_id: Default::default(),
                    position: pos,
                    button: PointerButton::Left,
                    click_count: ClickCount::SINGLE,
                    contact: Default::default(),
                },
            ] {
                win.dispatch_input(InputEvent::Pointer(event), &mut cx);
            }
            assert_eq!(
                model.read(&cx).and_then(DataGridModel::selected),
                Some(expected_idx),
                "click on row {expected_idx} must select exact row"
            );
        }

        // Now test that `set_rows` re-reveals the selected row when it moves far off-screen.
        let many_rows: Vec<_> = (0..40)
            .map(|i| DataGridRow::new(format!("id-{i}"), vec![format!("Item {i}").into()]))
            .collect();
        model.update(&mut cx, |m, cx| {
            m.set_rows(many_rows, cx);
            m.select(0, cx);
        });
        let _ = win.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        let scroll = model.read(&cx).expect("model").scroll_model().clone();
        assert_eq!(scroll.read(&cx).map(ScrollViewModel::offset_y), Some(0.0));

        // Reorder so selected row "id-0" moves to the very end (index 39).
        let mut moved_rows: Vec<_> = (1..40)
            .map(|i| DataGridRow::new(format!("id-{i}"), vec![format!("Item {i}").into()]))
            .collect();
        moved_rows.push(DataGridRow::new("id-0", vec!["Item 0".into()]));
        model.update(&mut cx, |m, cx| m.set_rows(moved_rows, cx));
        let scene = win.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        assert_eq!(model.read(&cx).and_then(DataGridModel::selected), Some(39));
        assert!(
            scroll
                .read(&cx)
                .map(ScrollViewModel::offset_y)
                .unwrap_or(0.0)
                > 900.0,
            "set_rows must scroll to reveal moved selected row"
        );
        assert!(
            scene.texts().iter().any(|r| r.text.as_ref() == "Item 0"),
            "moved selected row must be rendered in viewport"
        );

        // Sorting descending moves "id-0" to the top; clearing sort via `set_columns`
        // moves "id-0" back to index 39 and must scroll to reveal it again.
        model.update(&mut cx, |m, cx| {
            m.set_sort(Some(DataGridSort::new(0, SortDirection::Descending)), cx);
        });
        let _ = win.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        model.update(&mut cx, |m, cx| {
            m.set_columns(Vec::new(), cx);
        });
        let _ = win.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        assert!(
            scroll
                .read(&cx)
                .map(ScrollViewModel::offset_y)
                .unwrap_or(0.0)
                > 900.0,
            "clearing sort via set_columns must re-reveal selected row at its unsorted position"
        );
    }
}
