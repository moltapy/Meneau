//! Stateful drawing leaves that stage input and graphics as a single unit.
mod input;
mod resources;
pub use input::{HitRegion, SurfaceEvent};

use super::{
    AnyElement, AppContext, FocusId, InteractKey, IntoUiElement, Painter, TextInputClient,
    UiElement, WindowContext,
    canvas::{fixed_leaf, valid_size},
    painter::Recording,
};
use meneau_core::{Accessibility, Element, LayoutNode, Rect, Scene, Size};

/// A resource-backed drawing leaf. Use the state for caches and keep
/// application data in the owning view, updated through region actions.
pub trait Surface: 'static {
    /// Retained until this key, type or owner leaves the window.
    type State: Default + 'static;
    /// Temporary data for one drawing pass.
    type Prepared: 'static;

    /// Updates caches and declares input, IME and accessibility for this frame.
    fn prepare(
        &self,
        state: &mut Self::State,
        cx: &mut SurfaceContext<'_>,
    ) -> Result<Self::Prepared, SurfaceError>;

    /// Records a drawing. An error discards commands and all proposed registrations.
    fn draw(
        &self,
        prepared: &Self::Prepared,
        painter: &mut Painter<'_>,
    ) -> Result<(), SurfaceError>;
}

/// Recoverable extension failure, reported through the window's frame diagnostics.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SurfaceError {
    /// Invalid size or hit rectangle.
    #[error("invalid surface geometry")]
    InvalidGeometry,
    /// Repeated key or semantic registration.
    #[error("duplicate surface region")]
    DuplicateRegion,
    /// Duplicate or missing focus owner.
    #[error("invalid focus owner")]
    InvalidFocusOwner,
    /// The candidate position is not a valid logical rectangle.
    #[error("invalid IME caret")]
    InvalidCaret,
    /// A resource could not be prepared.
    #[error("surface resource failure: {0}")]
    Resource(String),
    /// Drawing failed before publication.
    #[error("surface draw failure: {0}")]
    Draw(String),
}

/// Logical geometry and pending registrations for the current prepare pass.
pub struct SurfaceContext<'a> {
    window: &'a WindowContext,
    bounds: Rect,
    text_scale: f32,
    regions: Vec<HitRegion>,
    ime: Option<(FocusId, TextInputClient)>,
    semantic: Option<Accessibility>,
}

impl SurfaceContext<'_> {
    /// Returns the resolved layout rectangle in logical pixels.
    pub fn bounds(&self) -> Rect {
        self.bounds
    }

    /// Visible part of the bounds, including ancestor and viewport clips.
    pub fn clip(&self) -> Rect {
        self.window.current_clip().intersect(self.bounds)
    }

    /// Device pixels per logical pixel.
    pub fn scale_factor(&self) -> f32 {
        self.window.scale_factor()
    }

    /// User text-size preference.
    pub fn text_scale(&self) -> f32 {
        self.text_scale
    }

    /// Whether the platform is currently interactively resizing this window.
    pub fn is_interactive_resizing(&self) -> bool {
        self.window.is_interactive_resizing()
    }

    /// Checks the current window focus.
    pub fn is_focused(&self, id: FocusId) -> bool {
        self.window.is_focused(id)
    }

    /// Registers a keyed region. Keys and focus owners must be unique.
    ///
    /// Hit-testing and visibility are clipped to the surface bounds, while
    /// routed pointer events retain `region.bounds` for listener-relative coordinates.
    pub fn register_region(&mut self, region: HitRegion) -> Result<(), SurfaceError> {
        if region.bounds.is_empty() {
            return Err(SurfaceError::InvalidGeometry);
        }
        if self.regions.iter().any(|old| old.key == region.key) {
            return Err(SurfaceError::DuplicateRegion);
        }
        if region.focus.is_some() && self.regions.iter().any(|old| old.focus == region.focus) {
            return Err(SurfaceError::InvalidFocusOwner);
        }
        self.regions.push(region);
        Ok(())
    }

    /// Supplies one IME client. Its focus must belong to this surface by
    /// the end of preparation. The host exposes only the focused client.
    pub fn set_ime_client(
        &mut self,
        focus: FocusId,
        client: TextInputClient,
    ) -> Result<(), SurfaceError> {
        if self.ime.is_some() {
            return Err(SurfaceError::InvalidFocusOwner);
        }
        if client.caret.is_some_and(|caret| caret.is_empty()) {
            return Err(SurfaceError::InvalidCaret);
        }
        self.ime = Some((focus, client));
        Ok(())
    }

    /// Sets metadata for the whole surface in addition to any region metadata.
    pub fn accessibility(&mut self, semantic: Accessibility) -> Result<(), SurfaceError> {
        if self.semantic.is_some() {
            return Err(SurfaceError::DuplicateRegion);
        }
        self.semantic = Some(semantic);
        Ok(())
    }
}

enum Sizing {
    Fixed(Size),
    Full,
    Absolute,
}

/// Creates a surface filling its parent in normal flow by default.
pub fn surface<S: Surface>(key: impl Into<InteractKey>, surface: S) -> SurfaceNode<S> {
    SurfaceNode {
        key: key.into(),
        surface,
        size: Sizing::Full,
        clip: false,
    }
}

/// Layout builder for a stateful surface.
#[must_use]
pub struct SurfaceNode<S: Surface> {
    key: InteractKey,
    surface: S,
    size: Sizing,
    clip: bool,
}

impl<S: Surface> SurfaceNode<S> {
    /// Assigns a fixed logical size.
    pub fn size(mut self, size: Size) -> Self {
        self.size = Sizing::Fixed(size);
        self
    }

    /// Fills the parent's content area in normal flow.
    pub fn size_full(mut self) -> Self {
        self.size = Sizing::Full;
        self
    }

    /// Covers the containing block without occupying a flex slot.
    pub fn absolute_fill(mut self) -> Self {
        self.size = Sizing::Absolute;
        self
    }

    /// Clips drawing to the layout bounds in addition to ancestor clips.
    pub fn clip(mut self) -> Self {
        self.clip = true;
        self
    }

    fn record(
        &self,
        bounds: Rect,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> Result<Recording, SurfaceError> {
        if matches!(self.size, Sizing::Fixed(size) if !valid_size(size)) {
            return Err(SurfaceError::InvalidGeometry);
        }
        let mut state = resources::state::<S>(window, &self.key)?;
        let mut context = SurfaceContext {
            window,
            bounds,
            text_scale: cx.text_scale(),
            regions: Vec::new(),
            ime: None,
            semantic: None,
        };
        let clip = if self.clip {
            context.clip()
        } else {
            window.current_clip()
        };
        let result = resources::prepare(&self.surface, &mut context, &mut state, clip);
        let SurfaceContext {
            regions,
            ime,
            semantic,
            ..
        } = context;
        window.put_surface_state::<S>(&self.key, state);
        let commands = result?;
        if let Some((focus, _)) = ime
            && !regions.iter().any(|region| region.focus == Some(focus))
        {
            return Err(SurfaceError::InvalidFocusOwner);
        }
        window.publish_surface::<S>(cx, regions, ime, semantic, bounds, &self.key)?;
        Ok(commands)
    }
}

impl<S: Surface> IntoUiElement for SurfaceNode<S> {
    fn into_any_element(self) -> AnyElement {
        AnyElement::new(Leaf(self))
    }
}

struct Leaf<S: Surface>(SurfaceNode<S>);

impl<S: Surface> UiElement for Leaf<S> {
    type RequestLayoutState = ();
    type PrepaintState = Recording;

    fn request_layout(&mut self, _: &mut WindowContext, _: &mut AppContext) -> (Element, ()) {
        let leaf = match self.0.size {
            Sizing::Fixed(size) => fixed_leaf(size),
            Sizing::Full => Element::column().width_percent(1.).height_percent(1.),
            Sizing::Absolute => Element::column().absolute().inset(0.),
        };
        (leaf, ())
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        _: &LayoutNode,
        _: &mut (),
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> Recording {
        self.0.record(bounds, window, cx).unwrap_or_else(|error| {
            window.report_surface_error(&self.0.key, error);
            Recording::default()
        })
    }

    fn paint(
        &mut self,
        _: Rect,
        _: &LayoutNode,
        _: &mut (),
        recording: &mut Recording,
        window: &mut WindowContext,
        _: &mut AppContext,
        scene: &mut Scene,
    ) {
        let scale = window.scale_factor();
        recording.play_with_cache(scene, window.path_cache(), scale);
    }
}
