//! Geometry is collected during prepaint but only published at successful frame commit.
use super::{
    AnchorPosition, AnyElement, AppContext, InteractKey, IntoNode, IntoUiElement, Node, UiAction,
    UiElement, WindowContext, element::ViewMountId,
};
use meneau_core::{Element, LayoutNode, Rect, Scene};
use std::collections::HashMap;

/// Final geometry in logical window coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct BoundsSnapshot {
    /// The observed node's layout rectangle.
    pub bounds: Rect,
    /// Visible intersection with the enclosing clip.
    pub clip: Rect,
    /// Physical pixels per logical pixel.
    pub scale_factor: f32,
    /// Application text scale.
    pub text_scale: f32,
    /// Direct child rectangles in layout order, including clipped children.
    pub children: Vec<Rect>,
}

/// Observe a child's geometry without inserting an extra layout node.
/// Use a stable sibling key. Changes are delivered after a successful paint,
/// and any mutations in the action are visible on the next frame.
pub fn observe_bounds(
    key: impl Into<InteractKey>,
    child: impl IntoUiElement,
    action: UiAction<BoundsSnapshot>,
) -> Node {
    let child = child.into_any_element();
    let anchor = child.is_anchor();
    let wrapped = Observed {
        key: key.into(),
        child,
        action,
    }
    .into_any_element();
    if anchor {
        wrapped.into_anchor()
    } else {
        wrapped
    }
    .into_node()
}

struct Observed {
    key: InteractKey,
    child: AnyElement,
    action: UiAction<BoundsSnapshot>,
}

impl UiElement for Observed {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn request_layout(&mut self, window: &mut WindowContext, cx: &mut AppContext) -> (Element, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        _: &mut (),
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        let snapshot = BoundsSnapshot {
            bounds,
            clip: window.current_clip().intersect(bounds),
            scale_factor: window.scale_factor(),
            text_scale: cx.text_scale(),
            children: node.children.iter().map(|child| child.rect).collect(),
        };
        window.observations().record(
            (self.action.mount, self.key.clone(), Kind::Bounds),
            Delivery::Bounds(snapshot, self.action.clone()),
        );
        self.child.prepaint(bounds, node, window, cx);
    }

    fn paint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        _: &mut (),
        _: &mut (),
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut Scene,
    ) {
        self.child.paint(bounds, node, window, cx, scene);
    }
}

#[derive(Clone, Debug, Hash, Eq, PartialEq)]
enum Kind {
    Bounds,
    Anchor,
}
type Identity = (ViewMountId, InteractKey, Kind);

enum Delivery {
    Bounds(BoundsSnapshot, UiAction<BoundsSnapshot>),
    Anchor(AnchorPosition, UiAction<AnchorPosition>),
}

enum Snapshot {
    Bounds(BoundsSnapshot),
    Anchor(AnchorPosition),
}

#[derive(Default)]
pub(crate) struct Observations {
    committed: HashMap<Identity, Snapshot>,
    pending: HashMap<Identity, Delivery>,
    order: Vec<Identity>,
}

impl Observations {
    pub(super) fn has_committed(&self) -> bool {
        !self.committed.is_empty()
    }
    pub(super) fn anchor(
        &mut self,
        key: InteractKey,
        position: AnchorPosition,
        action: UiAction<AnchorPosition>,
    ) {
        self.record(
            (action.mount, key, Kind::Anchor),
            Delivery::Anchor(position, action),
        );
    }

    fn record(&mut self, id: Identity, delivery: Delivery) {
        if self.pending.insert(id.clone(), delivery).is_none() {
            self.order.push(id);
        }
    }

    pub(crate) fn discard(&mut self) {
        self.pending.clear();
        self.order.clear();
    }
}

pub(crate) fn commit(window: &mut WindowContext, cx: &mut AppContext) {
    // End the frame borrow before running any user code. Retain only
    // successful snapshots, never the actions or their captured resources.
    let mut frame = std::mem::take(window.observations());
    let mut committed = HashMap::with_capacity(frame.order.len());
    if !frame.order.is_empty() {
        cx.action_batch(|cx| {
            for id in frame.order.drain(..) {
                if !window.is_mounted(id.0) {
                    continue;
                }
                let previous = frame.committed.get(&id);
                let snapshot = match frame.pending.remove(&id) {
                    Some(Delivery::Bounds(value, action)) => {
                        if !matches!(previous, Some(Snapshot::Bounds(old)) if old == &value)
                            && action.observe(&value, window, cx).is_err()
                        {
                            continue;
                        }
                        Snapshot::Bounds(value)
                    }
                    Some(Delivery::Anchor(value, action)) => {
                        if !matches!(previous, Some(Snapshot::Anchor(old)) if old == &value)
                            && action.observe(&value, window, cx).is_err()
                        {
                            continue;
                        }
                        Snapshot::Anchor(value)
                    }
                    None => continue,
                };
                committed.insert(id, snapshot);
            }
        });
    }
    frame.committed = committed;
    *window.observations() = frame;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{AnyView, MonospaceEstimateMeasurer, Ui, View, div, layout_anchor};
    use meneau_core::{Color, Size};

    #[derive(Default)]
    struct Child {
        bounds: usize,
        anchors: usize,
    }

    impl View for Child {
        fn view(&self, ui: &Ui<Self>) -> Node {
            observe_bounds(
                "same",
                div().size_full().bg(Color::WHITE).child(layout_anchor(
                    "same",
                    ui.action_with(|m, _, _| m.anchors += 1),
                )),
                ui.action_with(|m, _, _| m.bounds += 1),
            )
        }
    }

    struct Parent {
        child: AnyView,
        fail: bool,
    }

    fn overflow(w: &mut WindowContext, _: &mut AppContext, _: &mut Scene) {
        w.defer_paint(1, overflow);
    }
    #[test]
    fn failed_deferred_paint_discards_observations_and_retry_delivers_both_kinds() {
        let mut w = WindowContext::new(Size::new(100., 100.), 1.);
        let mut cx = AppContext::new();
        let child = cx.new_entity(|_| Child::default());
        let parent = cx.new_entity(|_| Parent {
            child: AnyView::from_view(child.clone()),
            fail: true,
        });
        let root = AnyView::instrument(parent.clone(), |window, parent| {
            if parent.fail {
                window.defer_paint(1, overflow);
            }
            parent.child.clone().into_any_element()
        });
        assert!(
            w.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer)
                .is_empty()
        );
        let v = child.read(&cx).unwrap();
        assert_eq!((v.bounds, v.anchors), (0, 0));
        parent.update(&mut cx, |p, _| p.fail = false);
        assert!(
            !w.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer)
                .is_empty()
        );
        let v = child.read(&cx).unwrap();
        assert_eq!((v.bounds, v.anchors), (1, 1));
    }
}
