//! Bounded row projection shared by large list and tree surfaces.
#![forbid(unsafe_code)]
#![deny(missing_docs)]
mod controlled;
pub use controlled::ControlledTextArea;
mod cache;
pub use cache::ImageCache;
mod code;
mod controls;
mod markdown;
mod rich;
pub use rich::{RichText, SpanStyle};
mod drag;
pub use drag::*;
mod field;
mod split;
mod workspace;
pub use code::*;
pub use split::*;
pub use workspace::*;
mod heights;
pub use controls::*;
pub use field::*;
pub use heights::*;
pub use meneau_kernel::PopupAnchor;
use meneau_view::{Node, ViewBuilder};
use std::ops::Range;

/// Visible rows plus a fixed amount of prefetch on either side.
pub fn visible_rows(total: usize, first: usize, visible: usize, prefetch: usize) -> Range<usize> {
    let start = first.min(total);
    start.saturating_sub(prefetch)
        ..start
            .saturating_add(visible)
            .saturating_add(prefetch)
            .min(total)
}
/// Applications provide item data. No row data is retained by the control.
pub trait VirtualListSource<A> {
    /// Current projection length.
    fn row_count(&self) -> usize;
    /// Stable application key for a visible row.
    fn item_key(&self, index: usize) -> u64;
    /// Read-only on-demand accessibility summary.
    fn summary(&self, index: usize) -> Option<String>;
    /// Produce only one mounted row.
    fn project_item(&self, index: usize, ui: &mut ViewBuilder<'_, A>) -> Node;
}
/// Build a bounded row set. The source must keep its keys stable during projection.
pub fn project_rows<A>(
    source: &impl VirtualListSource<A>,
    ui: &mut ViewBuilder<'_, A>,
    first: usize,
    visible: usize,
    prefetch: usize,
) -> Vec<Node> {
    visible_rows(source.row_count(), first, visible, prefetch)
        .map(|i| {
            let row = source.project_item(i, ui);
            ui.list_item_at(row, Some(source.item_key(i)), i)
        })
        .collect()
}
