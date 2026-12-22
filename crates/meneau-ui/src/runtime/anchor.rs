//! Zero-size named positions in the layout flow.
use super::{
    AppContext, InteractKey, IntoNode, IntoUiElement, Node, UiAction, UiElement, WindowContext,
};
use meneau_core::{Element, LayoutNode, Point, Rect, Scene};

/// The resolved location of a layout anchor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnchorPosition {
    /// Top-left point in logical window coordinates.
    pub origin: Point,
}

/// Observe a zero-size position. Anchors participate in the same ordered
/// commit as bounds observations, without registering hits or drawing.
pub fn layout_anchor(key: impl Into<InteractKey>, action: UiAction<AnchorPosition>) -> Node {
    Anchor {
        key: key.into(),
        action,
    }
    .into_any_element()
    .into_anchor()
    .into_node()
}

struct Anchor {
    key: InteractKey,
    action: UiAction<AnchorPosition>,
}
impl UiElement for Anchor {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn request_layout(&mut self, _: &mut WindowContext, _: &mut AppContext) -> (Element, ()) {
        (Element::container().size(0., 0.).flex_shrink(0.), ())
    }
    fn prepaint(
        &mut self,
        bounds: Rect,
        _: &LayoutNode,
        _: &mut (),
        window: &mut WindowContext,
        _: &mut AppContext,
    ) {
        window.observations().anchor(
            self.key.clone(),
            AnchorPosition {
                origin: Point::new(bounds.x, bounds.y),
            },
            self.action.clone(),
        );
    }
    fn paint(
        &mut self,
        _: Rect,
        _: &LayoutNode,
        _: &mut (),
        _: &mut (),
        _: &mut WindowContext,
        _: &mut AppContext,
        _: &mut Scene,
    ) {
    }
}
