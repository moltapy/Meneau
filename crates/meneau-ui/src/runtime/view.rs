//! Immutable structural views and the bridge into the existing element tree.

use super::{
    AnyElement, AnyView, AppContext, Entity, FocusId, IntoUiElement, Memo, ReadSignal,
    SharedString, Signal, WeakEntity, WindowContext, div, element::ViewMountId,
};
use meneau_core::{Size, TextDirection};
use meneau_theme::Theme;

/// A model that describes its UI without leasing the model for mutation.
pub trait View: Sized + 'static {
    /// Describe the current structure. Bind updates with [`Ui::action`].
    fn view(&self, ui: &Ui<'_, Self>) -> Node;
}

/// An owned UI subtree, independent of the build-time [`Ui`] borrow.
#[must_use]
pub struct Node(AnyElement);

/// Convert any existing element into a structural node.
pub trait IntoNode {
    /// Erase the element type while preserving its layout and interaction behavior.
    fn into_node(self) -> Node;
}

impl<E: IntoUiElement> IntoNode for E {
    fn into_node(self) -> Node {
        Node(self.into_any_element())
    }
}

impl IntoUiElement for Node {
    fn into_any_element(self) -> AnyElement {
        self.0
    }
}

/// Read-only capabilities scoped to one invocation of [`View::view`].
pub struct Ui<'a, V: View> {
    app: &'a AppContext,
    viewport: Size,
    scale_factor: f32,
    focused: Option<FocusId>,
    pub(super) owner: WeakEntity<V>,
    pub(super) mount: ViewMountId,
}

impl<V: View> Ui<'_, V> {
    /// A weak reference for lower-level event callbacks that receive an app context.
    pub fn weak_entity(&self) -> WeakEntity<V> {
        self.owner.clone()
    }
    /// Shorthand alias for [`Self::weak_entity`].
    pub fn weak(&self) -> WeakEntity<V> {
        self.weak_entity()
    }
    /// Reads an application global singleton and tracks a structural dependency on `G`.
    pub fn global<G: 'static>(&self) -> Option<&G> {
        self.app.global::<G>()
    }
    /// Currently focused [`FocusId`] in this window, if any.
    pub fn focused(&self) -> Option<FocusId> {
        self.focused
    }
    /// Current application [`MotionPreference`](crate::MotionPreference), tracked as a structural dependency.
    pub fn motion_preference(&self) -> crate::MotionPreference {
        self.app.motion_preference()
    }
    /// Current theme.
    pub fn theme(&self) -> Theme {
        self.app.theme()
    }
    /// Available logical window size.
    pub fn viewport(&self) -> Size {
        self.viewport
    }
    /// Available logical window size (alias for [`Self::viewport`]).
    pub fn viewport_size(&self) -> Size {
        self.viewport
    }
    /// Current application BCP-47 locale tag, tracked as a structural dependency.
    pub fn locale(&self) -> SharedString {
        self.app.locale()
    }
    /// Current application [`TextDirection`], tracked as a structural dependency.
    pub fn text_direction(&self) -> TextDirection {
        self.app.text_direction()
    }
    /// Physical pixels per logical pixel.
    pub fn scale_factor(&self) -> f32 {
        self.scale_factor
    }
    /// Current text scaling preference.
    pub fn text_scale(&self) -> f32 {
        self.app.text_scale()
    }
    /// Whether the specified focus handle currently owns keyboard focus.
    pub fn is_focused(&self, id: FocusId) -> bool {
        self.focused == Some(id)
    }
    /// Borrow a model and subscribe this mount to its notifications. Foreign
    /// or currently leased models are unavailable and add no dependency.
    pub fn read<T: 'static>(&self, entity: &Entity<T>) -> Option<&T> {
        entity.read(self.app)
    }
    /// Read and track a signal.
    pub fn get<T: Clone + 'static>(&self, signal: &Signal<T>) -> Option<T> {
        signal.get(self.app)
    }
    /// Read and track a read-only signal.
    pub fn read_signal<T: Clone + 'static>(&self, signal: &ReadSignal<T>) -> Option<T> {
        signal.get(self.app)
    }
    /// Track the cached output of a memo.
    pub fn memo<T: Clone + PartialEq + 'static>(&self, memo: &Memo<T>) -> Option<T> {
        memo.get(self.app)
    }
    /// Compose a separately mounted child view.
    pub fn child<C: View>(&self, child: &Entity<C>) -> Node {
        AnyView::from_view(child.clone()).into_node()
    }
}

pub(super) fn build<V: View>(
    entity: &Entity<V>,
    mount: ViewMountId,
    window: &mut WindowContext,
    cx: &mut AppContext,
) -> AnyElement {
    let Some(model) = entity.read(cx) else {
        return div().into_any_element();
    };
    let (node, reads) = cx.track_reads(|app| {
        let ui = Ui {
            app,
            viewport: window.viewport(),
            scale_factor: window.scale_factor(),
            focused: window.focused(),
            owner: entity.downgrade(),
            mount,
        };
        model.view(&ui)
    });
    window.stage_structure(mount, reads);
    node.0
}
