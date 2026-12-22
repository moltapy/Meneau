//! Pod GPU instance and gradient stop vertex/storage layouts.

use std::mem::size_of;

use bytemuck::{Pod, Zeroable};

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
pub(crate) struct RectInstance {
    pub(crate) rect: [f32; 4],
    pub(crate) color: [f32; 4],
    pub(crate) clip: [f32; 4],
    pub(crate) clip_head: [f32; 4],
    pub(crate) radii: [f32; 4],
    pub(crate) stroke: [f32; 4],
    pub(crate) flags: [f32; 4],
}

impl RectInstance {
    const ATTRIBUTES: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![
        0 => Float32x4,
        1 => Float32x4,
        2 => Float32x4,
        3 => Float32x4,
        4 => Float32x4,
        5 => Float32x4,
        6 => Float32x4
    ];

    pub(crate) fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: size_of::<Self>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
pub(crate) struct ImageInstance {
    pub(crate) rect: [f32; 4],
    pub(crate) clip: [f32; 4],
    pub(crate) clip_head: [f32; 4],
    pub(crate) radius: [f32; 2],
    pub(crate) uv_origin: [f32; 2],
    pub(crate) uv_x: [f32; 2],
    pub(crate) uv_y: [f32; 2],
}

impl ImageInstance {
    const ATTRIBUTES: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![
        0 => Float32x4,
        1 => Float32x4,
        2 => Float32x4,
        3 => Float32x2,
        4 => Float32x2,
        5 => Float32x2,
        6 => Float32x2
    ];

    pub(crate) fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: size_of::<Self>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
pub(crate) struct GradientInstance {
    pub(crate) rect: [f32; 4],
    pub(crate) clip: [f32; 4],
    pub(crate) clip_head: [f32; 4],
    /// The axis of a linear gradient, or the center of a radial and a conic
    /// gradient.
    pub(crate) start: [f32; 2],
    /// The end of a linear axis, or the radii of a radial gradient.
    pub(crate) end: [f32; 2],
    pub(crate) radius: [f32; 2],
    /// The start of a conic sweep, in degrees clockwise from the top.
    pub(crate) angle: f32,
    /// How the pixel is placed along the gradient.
    pub(crate) kind: u32,
    pub(crate) first_stop: u32,
    pub(crate) stop_count: u32,
}

/// How a gradient places a pixel along its stops.
///
/// The values match the constants of the gradient shader.
#[repr(u32)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum GradientKind {
    /// Along a straight axis.
    Linear = 0,
    /// Around an ellipse.
    Radial = 1,
    /// Around a center.
    Conic = 2,
}

impl GradientInstance {
    const ATTRIBUTES: [wgpu::VertexAttribute; 10] = wgpu::vertex_attr_array![
        0 => Float32x4,
        1 => Float32x4,
        2 => Float32x4,
        3 => Float32x2,
        4 => Float32x2,
        5 => Float32x2,
        6 => Float32,
        7 => Uint32,
        8 => Uint32,
        9 => Uint32
    ];

    pub(crate) fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: size_of::<Self>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

/// GPU storage entry. Each vec4 is 16-byte aligned; `offset.x` is the stop
/// position and the remaining components are padding for a fixed stride.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GradientStopRaw {
    pub(crate) color: [f32; 4],
    pub(crate) offset: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
pub(crate) struct ShadowInstance {
    /// Painted quad, including the blur margin.
    pub(crate) rect: [f32; 4],
    /// Shadow rectangle after offset and spread.
    pub(crate) shape: [f32; 4],
    pub(crate) color: [f32; 4],
    pub(crate) clip: [f32; 4],
    pub(crate) clip_head: [f32; 4],
    pub(crate) radius: [f32; 2],
    pub(crate) blur: f32,
    pub(crate) _padding: f32,
}

impl ShadowInstance {
    const ATTRIBUTES: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![
        0 => Float32x4,
        1 => Float32x4,
        2 => Float32x4,
        3 => Float32x4,
        4 => Float32x4,
        5 => Float32x2,
        6 => Float32
    ];

    pub(crate) fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: size_of::<Self>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
pub(crate) struct GlyphInstance {
    pub(crate) rect: [f32; 4],
    pub(crate) uv: [f32; 4],
    pub(crate) color: [f32; 4],
    pub(crate) params: [f32; 4],
    pub(crate) clip: [f32; 4],
    pub(crate) clip_head: [f32; 4],
}

impl GlyphInstance {
    const ATTRIBUTES: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
        0 => Float32x4,
        1 => Float32x4,
        2 => Float32x4,
        3 => Float32x4,
        4 => Float32x4,
        5 => Float32x4
    ];

    pub(crate) fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: size_of::<Self>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRIBUTES,
        }
    }
}
