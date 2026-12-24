//! A renderer for Meneau scenes and shaped text.
//!
#![cfg_attr(
    feature = "gpu",
    doc = r#"
[`GpuRenderer`] turns a [`meneau_core::Scene`] (including in-scene text runs)
into draws on any caller-owned texture view. [`RenderLayer`] adds ordered
compositing: layers paint in slice order, so later layers cover earlier ones.
[`Renderer`] is the headless wrapper that adds an offscreen target and returns
an RGBA image. Window creation, surfaces, and DPI handling stay outside this
crate.

Rounded rectangles and inset rounded borders share one instanced pipeline;
each instance carries either a fill or an inside stroke width. Linear
gradients use their own instanced pipeline with a per-frame storage buffer
of normalized color stops and premultiplied interpolation. Images use a
textured pipeline with a per-renderer texture cache and bilinear sampling.
Drop shadows use another instanced pipeline with a distance-field soft edge.
Glyphs are
rasterized through [`meneau_text::GlyphRasterizer`] and packed into a texture atlas by
the renderer. Atlas entries are cached by font, glyph id, size, and weight.
The atlas starts at 2048 × 2048 pixels. When it runs out of room, entire
shelves unused by the current frame are evicted least-recently-used first.
If every remaining shelf has a current-frame glyph, the oldest cold glyph is
evicted individually so its padded cell can be reused without invalidating
live UVs. A frame that still cannot fit then discards the cache and rebuilds
it once. If the rebuilt frame does not fit either, the atlas doubles its
dimension — 2048, then 4096, then 8192, capped by the device's
`max_texture_dimension_2d` — and the frame is rebuilt again against the new
texture, with the glyph bind group rebuilt to match. Only when the atlas is
already at its largest size does the frame return
[`RenderError::AtlasFull`] instead of silently dropping glyphs. The largest
atlas is therefore 8192 × 8192 RGBA8, which is 256 MiB of texture memory and
sixteen times the 16 MiB of the first size.
[`Renderer::render_with_stats`] additionally reports rectangle, glyph,
draw-call, and atlas-upload counts for the submitted frame; GPU execution
time is not included. [`Renderer::new_with_device`] creates the same
headless target on a caller-provided device, so several
renderers can share one GPU context.

[`GpuRenderer::render_layers_damage`] repaints only caller-supplied
[`meneau_core::Damage`] regions. The target must retain its previous contents: each
partial region is scissored, cleared, and repainted. [`GpuRenderer::blit`]
copies a retained target to a swapchain image with `textureLoad`, which
avoids relying on surface preservation across frames.

"#
)]
//! # Rendering contract
//!
//! The crate follows the color and alpha contract of
//! [`meneau_core::Scene`]:
//!
//! - **Input is straight-alpha sRGB.** A [`meneau_core::Scene`] carries straight-alpha
//!   sRGB colors, an [`meneau_core::ImageData`] carries
//!   straight-alpha sRGB pixels, and a color glyph bitmap carries straight
//!   RGBA like an image. A renderer never receives a premultiplied value.
//! - **Compositing is premultiplied.** Both backends convert to
//!   premultiplied values before blending, because premultiplied
//!   compositing is exact for overlapping and translucent content. A
//!   translucent color glyph is therefore drawn as the color it was
//!   authored with, not as a brighter version of it.
//! - **Output is straight alpha.** An [`Image`] reports the color as
//!   authored together with the alpha it was composited with. Fully
//!   transparent pixels report zero color.
//! - **The blending space follows the target.** A renderer whose target
//!   format is sRGB composites in linear light, because it decodes scene
//!   colors first. A renderer whose target format is not sRGB composites in
//!   the encoded space. Meneau's window layer selects a non-sRGB surface
//!   format, so both backends composite in the encoded space by default and
//!   produce the same image for the same scene.
//!
//! The two backends are therefore interchangeable for a given scene, up to
//! the last bit of rasterization and UNORM conversion. An application that
//! asks the window layer for an sRGB surface leaves that agreement: the GPU
//! backend then composites in linear light, while the CPU backend keeps
//! compositing in the encoded space.
//!
//! The CPU backend is compiled only with the `software` feature. The
//! sentences about it are compiled with it as well.
#![cfg_attr(
    feature = "software",
    doc = "A CPU renderer that [`CpuRenderer::with_linear_colors`] switches to linear light reproduces the pixels of that sRGB frame instead of only its geometry."
)]
//!
//! # Example
//!
//! ```no_run
//! # #[cfg(feature = "gpu")]
//! # fn main() {
//! use meneau_core::{Color, Rect, Scene, SceneCommand};
//! use meneau_render::Renderer;
//! use meneau_text::CosmicTextEngine;
//!
//! let mut renderer = Renderer::new(128, 64).expect("GPU adapter");
//! let mut fonts = CosmicTextEngine::new();
//! let mut scene = Scene::new();
//! scene.push(SceneCommand::FillRect {
//!     rect: Rect::new(0.0, 0.0, 128.0, 64.0),
//!     color: Color::WHITE,
//!     radius: [0.0, 0.0],
//! });
//! let image = renderer.render(&scene, &mut fonts).expect("frame");
//! assert_eq!(image.pixel(0, 0), Some([255, 255, 255, 255]));
//! # }
//! # #[cfg(not(feature = "gpu"))]
//! # fn main() {}
//! ```
#![forbid(unsafe_code)]
#![warn(missing_docs)]

#[cfg(all(feature = "gpu", feature = "asset-reload"))]
mod shader_reload;
#[cfg(all(feature = "gpu", feature = "asset-reload"))]
pub use shader_reload::{ShaderCandidate, ShaderDevice, ShaderError, ShaderRequest, ShaderSlot};

#[cfg(feature = "software")]
pub mod software;

#[cfg(feature = "software")]
pub use software::CpuRenderer;

#[cfg(all(test, feature = "gpu", feature = "software"))]
mod golden_tests;

mod clip;
mod text_layout;
mod types;
#[cfg(any(feature = "gpu", feature = "software"))]
mod vector;

#[cfg(feature = "gpu")]
mod atlas;
#[cfg(feature = "gpu")]
mod gpu;

#[cfg(all(test, feature = "gpu"))]
mod tests;

pub use types::{Image, RenderError, RenderLayer, RenderStats, RepaintReason};
#[cfg(feature = "software")]
pub(crate) use types::{blend_scope, rotate_rect_about};

#[cfg(feature = "software")]
pub(crate) use clip::{ClipShape, ClipStack, EffectiveClip};

#[cfg(feature = "software")]
pub(crate) use text_layout::{
    SUBPIXEL_PHASES, scene_text_has_visible_color, scene_text_style, span_background_rects,
    subpixel_origin,
};

#[cfg(feature = "gpu")]
pub use gpu::{GpuRenderer, Renderer, viewport::*};
#[cfg(all(feature = "gpu", feature = "asset-reload"))]
pub(crate) use gpu::{TARGET_FORMAT, create_target, read_back};

#[cfg(feature = "software")]
mod reference;
#[cfg(feature = "software")]
pub use reference::{ReferenceError, reference_image, retained_image};
