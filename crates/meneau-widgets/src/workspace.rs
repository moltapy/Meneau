//! Workspaces and line windows borrow their document and topology.
use crate::WidgetExt;
use meneau_editor::{DocumentSnapshot, RawByteOffset};
use meneau_kernel::{Rect, core::identity::PaneId};
use meneau_view::{DockOp, InvalidDock, Node, PaneGraph, TabId, ViewBuilder};
use std::ops::Range;

/// Render one tab strip and only the active body of each visible pane.
pub fn dock<A>(
    ui: &ViewBuilder<'_, A>,
    graph: &PaneGraph,
    bounds: Rect,
    mut title: impl FnMut(TabId) -> String,
    mut dispatch: impl FnMut(DockOp) -> A,
    mut body: impl FnMut(PaneId, TabId) -> Node,
) -> Result<Node, InvalidDock> {
    let mut groups = Vec::new();
    graph.layout(
        Rect::new(0., 0., bounds.width, bounds.height),
        |id, b, tabs, active| {
            let strip = ui
                .tabs(tabs.iter().map(|&tab| {
                    ui.tab(&title(tab), tab == active)
                        .key(tab.0)
                        .on_click(dispatch(DockOp::ActivateTab(id, tab)))
                }))
                .build();
            groups.push(
                ui.column([strip, body(id, active)])
                    .key(id.0)
                    .clip()
                    .at(b)
                    .build(),
            );
        },
    )?;
    Ok(ui.row(groups).at(bounds).build())
}

/// Visible numbered lines. Selection, history and IME remain with the editor owner.
pub struct CodeEditor<'a, S> {
    snapshot: &'a S,
    lines: Range<usize>,
    line_height: f32,
    byte_limit: usize,
}
impl<'a, S: DocumentSnapshot> CodeEditor<'a, S> {
    /// Use an explicit line viewport and a bounded prefix per line.
    pub fn new(snapshot: &'a S, visible: Range<usize>) -> Self {
        Self {
            snapshot,
            lines: visible,
            line_height: 22.,
            byte_limit: 4096,
        }
    }
    /// Configure display density and a maximum number of UTF-8 bytes per row.
    pub fn metrics(mut self, line_height: f32, bytes: usize) -> Self {
        self.line_height = line_height.max(1.);
        self.byte_limit = bytes;
        self
    }
    /// Invoke the syntax renderer on bounded lines with absolute byte origins.
    /// The caller can use rich_text and highlight for tokens and selection.
    pub fn build<A>(
        &self,
        ui: &ViewBuilder<'_, A>,
        mut render: impl FnMut(usize, RawByteOffset, &str) -> Node,
    ) -> Node {
        let doc = self.snapshot;
        let rows = self
            .lines
            .clone()
            .take_while(|i| *i < doc.line_count())
            .filter_map(|i| {
                let start = doc.line_start(i)?;
                let limit = doc.line_start(i + 1).unwrap_or_else(|| doc.byte_len());
                let mut end = start.0.saturating_add(self.byte_limit).min(limit.0);
                let slice = loop {
                    if let Some(slice) = doc.read(start..RawByteOffset(end)) {
                        break slice;
                    }
                    if end <= start.0
                        || start.0.saturating_add(self.byte_limit).saturating_sub(end) >= 4
                    {
                        return None;
                    }
                    end -= 1;
                };
                let number = ui
                    .text(&(i + 1).to_string())
                    .width(56)
                    .color(ui.theme().muted)
                    .decorative()
                    .build();
                let content = render(i, start, slice.text.trim_end_matches(['\r', '\n']));
                Some(
                    ui.row([number, content])
                        .key(i as u64)
                        .height(self.line_height)
                        .align_center()
                        .build(),
                )
            });
        ui.column(rows).editor().ink(ui.theme().focus).build()
    }
}
