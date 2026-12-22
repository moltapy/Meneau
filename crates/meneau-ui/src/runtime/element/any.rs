//! Type-erased [`AnyView`], [`UiElement`] trait, [`AnyElement`], and [`IntoUiElement`] conversions.

use std::sync::Arc;

use meneau_core::{Element, LayoutNode, Rect, Scene};

use crate::runtime::store::{AppContext, Entity, SharedString, SlotId};
use crate::runtime::{View, view};

use super::div::div;
use super::extensions::ViewMountId;
use super::{WindowContext, text};

pub(super) type ViewRenderFn =
    Arc<dyn Fn(ViewMountId, &mut WindowContext, &mut AppContext) -> Option<AnyElement>>;

/// Type-erased handle to a [read-only view](View).
#[derive(Clone)]
pub struct AnyView {
    slot_id: SlotId,
    render_fn: ViewRenderFn,
}

impl PartialEq for AnyView {
    fn eq(&self, other: &Self) -> bool {
        self.slot_id == other.slot_id
    }
}
impl Eq for AnyView {}
impl std::hash::Hash for AnyView {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::hash::Hash::hash(&self.slot_id, state);
    }
}
impl AnyView {
    // Fault injection at the frame boundary for overflow and recovery tests.
    #[cfg(test)]
    pub(crate) fn instrument<T: 'static>(
        owner: Entity<T>,
        build: impl Fn(&mut WindowContext, &T) -> AnyElement + 'static,
    ) -> Self {
        Self {
            slot_id: owner.id(),
            render_fn: Arc::new(move |mount, window, cx| {
                let (element, reads) =
                    cx.track_reads(|cx| owner.read(cx).map(|v| build(window, v)));
                window.stage_structure(mount, reads);
                element
            }),
        }
    }

    /// Adapts a read-only [View](View).
    pub fn from_view<V: View>(entity: Entity<V>) -> Self {
        Self {
            slot_id: entity.id(),
            render_fn: Arc::new(move |mount, window, cx| {
                entity.read(cx)?;
                Some(view::build(&entity, mount, window, cx))
            }),
        }
    }

    /// Returns the underlying entity slot id.
    pub const fn entity_id(&self) -> SlotId {
        self.slot_id
    }

    pub(super) fn render_element(
        &self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (ViewMountId, AnyElement) {
        let mount = window.mount_view(self.slot_id);
        let element = (self.render_fn)(mount, window, cx);
        window.views_rebuilt += u64::from(element.is_some());
        (mount, element.unwrap_or_else(|| div().into_any_element()))
    }
}

/// Low-level three-phase extension trait for custom layout and painting.
///
/// Most interactive custom widgets should compose [`Div`](super::Div),
/// [`canvas`](crate::runtime::canvas),
/// [`observe_bounds`](crate::runtime::observe_bounds), or
/// [`Surface`](crate::runtime::Surface) instead of implementing this trait
/// directly.
///
/// Implementations participate in the frame pipeline across three phases:
/// 1. [`UiElement::request_layout`] declares Taffy style and child structure.
/// 2. [`UiElement::prepaint`] receives resolved logical `bounds` and prepares
///    hit testing, focus, and paint state.
/// 3. [`UiElement::paint`] emits backend-neutral commands into [`Scene`].
pub trait UiElement: 'static {
    /// State produced in `request_layout` and carried into `prepaint` and `paint`.
    type RequestLayoutState: 'static;
    /// State produced in `prepaint` and carried into `paint`.
    type PrepaintState: 'static;

    /// Phase 1: builds the Taffy layout description for this element and its children.
    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState);

    /// Phase 2: runs with resolved logical bounds before painting.
    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> Self::PrepaintState;

    /// Phase 3: emits drawing commands into `scene` in painter's order.
    #[allow(clippy::too_many_arguments)]
    fn paint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut Scene,
    );
}

pub(super) trait ErasedElement {
    fn request_layout(&mut self, window: &mut WindowContext, cx: &mut AppContext) -> Element;
    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        window: &mut WindowContext,
        cx: &mut AppContext,
    );
    fn paint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut Scene,
    );
}

pub(super) struct ElementWrapper<E: UiElement> {
    element: E,
    layout_state: Option<E::RequestLayoutState>,
    prepaint_state: Option<E::PrepaintState>,
}

impl<E: UiElement> ErasedElement for ElementWrapper<E> {
    fn request_layout(&mut self, window: &mut WindowContext, cx: &mut AppContext) -> Element {
        let (el, state) = self.element.request_layout(window, cx);
        self.layout_state = Some(state);
        el
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        if let Some(layout_state) = self.layout_state.as_mut() {
            let prepaint = self
                .element
                .prepaint(bounds, node, layout_state, window, cx);
            self.prepaint_state = Some(prepaint);
        }
    }

    fn paint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut Scene,
    ) {
        if let (Some(layout_state), Some(prepaint_state)) =
            (self.layout_state.as_mut(), self.prepaint_state.as_mut())
        {
            self.element.paint(
                bounds,
                node,
                layout_state,
                prepaint_state,
                window,
                cx,
                scene,
            );
        }
    }
}

/// Type-erased [`UiElement`].
#[must_use]
pub struct AnyElement {
    pub(super) anchor: bool,
    inner: Box<dyn ErasedElement>,
}

impl AnyElement {
    pub(crate) fn is_anchor(&self) -> bool {
        self.anchor
    }

    pub(crate) fn into_anchor(mut self) -> Self {
        self.anchor = true;
        self
    }

    /// Wraps any concrete [`UiElement`] into an [`AnyElement`].
    pub fn new<E: UiElement>(element: E) -> Self {
        Self {
            anchor: false,
            inner: Box::new(ElementWrapper {
                element,
                layout_state: None,
                prepaint_state: None,
            }),
        }
    }

    pub(crate) fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> Element {
        self.inner.request_layout(window, cx)
    }

    pub(crate) fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        self.inner.prepaint(bounds, node, window, cx);
    }

    pub(crate) fn paint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut Scene,
    ) {
        self.inner.paint(bounds, node, window, cx, scene);
    }
}

/// Conversion into [`AnyElement`].
pub trait IntoUiElement {
    /// Converts `self` into a type-erased [`AnyElement`].
    fn into_any_element(self) -> AnyElement;
}

impl IntoUiElement for AnyElement {
    fn into_any_element(self) -> AnyElement {
        self
    }
}

impl<E: UiElement> IntoUiElement for E {
    fn into_any_element(self) -> AnyElement {
        AnyElement::new(self)
    }
}

impl IntoUiElement for AnyView {
    fn into_any_element(self) -> AnyElement {
        AnyElement::new(ViewElement {
            view: self,
            child: None,
        })
    }
}

impl<V: View> IntoUiElement for Entity<V> {
    fn into_any_element(self) -> AnyElement {
        AnyView::from_view(self).into_any_element()
    }
}

impl IntoUiElement for &str {
    fn into_any_element(self) -> AnyElement {
        text(self).into_any_element()
    }
}

impl IntoUiElement for String {
    fn into_any_element(self) -> AnyElement {
        text(self).into_any_element()
    }
}

impl IntoUiElement for SharedString {
    fn into_any_element(self) -> AnyElement {
        text(self).into_any_element()
    }
}

pub(super) struct ViewElement {
    view: AnyView,
    child: Option<AnyElement>,
}

impl UiElement for ViewElement {
    type RequestLayoutState = ViewMountId;
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let (mount, mut child) = self.view.render_element(window, cx);
        let previous = window.enter_view(mount);
        let el = child.request_layout(window, cx);
        window.restore_view(previous);
        self.child = Some(child);
        (el, mount)
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        mount: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        if let Some(child) = self.child.as_mut() {
            let previous = window.enter_view(*mount);
            child.prepaint(bounds, node, window, cx);
            window.restore_view(previous);
        }
    }

    fn paint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        mount: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut Scene,
    ) {
        if let Some(child) = self.child.as_mut() {
            let previous = window.enter_view(*mount);
            child.paint(bounds, node, window, cx, scene);
            window.restore_view(previous);
        }
    }
}
