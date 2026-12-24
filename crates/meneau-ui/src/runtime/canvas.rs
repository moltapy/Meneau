//! A fixed-size, non-interactive drawing leaf.

use super::{AppContext, IntoNode, Node, Painter, UiElement, WindowContext, painter::Recording};
use meneau_core::{Element, LayoutNode, Rect, Scene, Size};

/// Logical geometry and scale of a canvas at final layout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasInfo {
    /// Full layout bounds in logical window pixels.
    pub bounds: Rect,
    /// Visible bounds after viewport and ancestor clipping.
    pub clip: Rect,
    /// Device pixels per logical pixel.
    pub scale_factor: f32,
    /// User text-size preference.
    pub text_scale: f32,
}

/// Creates a fixed-size drawing leaf without a hit, focus or semantic target.
pub fn canvas(size: Size, draw: impl Fn(&CanvasInfo, &mut Painter<'_>) + 'static) -> Node {
    Canvas { size, draw }.into_node()
}

struct Canvas<F> {
    size: Size,
    draw: F,
}

pub(super) fn valid_size(size: Size) -> bool {
    !Rect::new(0., 0., size.width, size.height).is_empty()
}

pub(super) fn fixed_leaf(size: Size) -> Element {
    let size = if valid_size(size) {
        size
    } else {
        Size::new(0., 0.)
    };
    Element::column()
        .size(size.width, size.height)
        .flex_shrink(0.)
}

impl<F: Fn(&CanvasInfo, &mut Painter<'_>) + 'static> UiElement for Canvas<F> {
    type RequestLayoutState = ();
    type PrepaintState = CanvasInfo;

    fn request_layout(&mut self, _: &mut WindowContext, _: &mut AppContext) -> (Element, ()) {
        (fixed_leaf(self.size), ())
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        _: &LayoutNode,
        _: &mut (),
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> CanvasInfo {
        CanvasInfo {
            bounds,
            clip: bounds.intersect(window.current_clip()),
            scale_factor: window.scale_factor(),
            text_scale: cx.text_scale(),
        }
    }

    fn paint(
        &mut self,
        _: Rect,
        _: &LayoutNode,
        _: &mut (),
        info: &mut CanvasInfo,
        window: &mut WindowContext,
        _: &mut AppContext,
        scene: &mut Scene,
    ) {
        let mut commands = Recording::default();
        commands
            .painter_with_scale(info.clip, info.scale_factor)
            .with_clip(info.clip, |p| (self.draw)(info, p));
        commands.play_with_cache(scene, window.path_cache(), info.scale_factor);
    }
}
