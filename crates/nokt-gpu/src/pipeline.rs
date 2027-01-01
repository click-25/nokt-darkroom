//! Immutable 16-bit scene-linear `wgpu` rendering pipeline and zero-alloc viewport session.
//!
//! Design invariants:
//! - [`DevelopPipeline`] is strictly immutable and holds ONLY compiled shaders, layouts, and
//!   pipelines — zero mutable buffers — so it can be shared via `Arc` across foreground preview,
//!   split-screen before/after comparisons, and background full-resolution exports concurrently.
//! - Each viewport owns and reuses its GPU buffers, bind groups and optional correction
//!   target. Variable mask storage grows on demand. Interactive rendering never reads back.

mod compile;
mod correction;
mod passes;
pub use correction::DevelopBindings;
mod resources;
mod viewport;
pub use viewport::{ViewportFrame, ViewportSession};

use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use half::f16;
use nokt_color::DevelopUniforms;
use nokt_color::lut::CubeLut;
use nokt_types::{CompareBaseline, CompareMode, EditParams, ImageDimensions};

use crate::{GpuContext, GpuError};

/// Internal working texture format — 16-bit floating point scene-linear RGBA.
pub const LINEAR_WORKING_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// Final display presentation texture format compatible with Slint zero-copy import.
pub const DISPLAY_TEXTURE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Total `u32` bins in the GPU compute histogram buffer (4 channels x 256 bins).
pub const HISTOGRAM_BIN_COUNT: usize = 256 * 4;

/// Default dimensions of the zero-copy GPU-rendered histogram texture.
pub const HISTOGRAM_TEXTURE_DIMENSIONS: ImageDimensions = ImageDimensions::new(256, 112);

/// Default dimensions of the zero-copy GPU-rendered tone curve graph texture.
pub const CURVE_TEXTURE_DIMENSIONS: ImageDimensions = ImageDimensions::new(600, 404);

const DEVELOP_WGSL: &str = include_str!("../shaders/develop.wgsl");
const DISPLAY_TRANSFORM_WGSL: &str = include_str!("../shaders/display_transform.wgsl");
const HISTOGRAM_WGSL: &str = include_str!("../shaders/histogram.wgsl");
const HISTOGRAM_DRAW_WGSL: &str = include_str!("../shaders/histogram_draw.wgsl");
const CURVE_DRAW_WGSL: &str = include_str!("../shaders/curve_draw.wgsl");

/// Non-polluting mask overlay visualization mode rendered strictly at the Display ODT exit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MaskOverlayMode {
    #[default]
    Off,
    /// Draws subtle darkroom geometry guides (gradient line / ellipse) without tinting.
    GuidesOnly,
    /// Draws ruby-red mask coverage tint plus geometry guides.
    RubyOverlay,
}

/// Display exit presentation options (Before/After comparison + mask overlay).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DisplayOptions {
    /// Embedded camera JPEGs already carry their own display rendering.
    pub embedded_preview: bool,
    pub compare_mode: CompareMode,
    /// Which baseline the Before/Split comparison shows (original source vs AI base).
    pub compare_baseline: CompareBaseline,
    pub split_position: f32,
    pub active_mask_index: Option<usize>,
    pub mask_overlay: MaskOverlayMode,
    pub clipping_warnings: bool,
}

impl Default for DisplayOptions {
    fn default() -> Self {
        Self {
            embedded_preview: false,
            compare_mode: CompareMode::After,
            compare_baseline: CompareBaseline::Original,
            split_position: 0.5,
            active_mask_index: None,
            mask_overlay: MaskOverlayMode::Off,
            clipping_warnings: false,
        }
    }
}

/// Uniform payload for `display_transform.wgsl` Before/After comparison & mask overlay (16-byte aligned).
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct DisplayUniforms {
    warp: nokt_color::geometry::Warp,
    output: [f32; 4],
    /// `[compare_mode (0/1/2), split_pos (0..1), active_mask_slot (0=none, 1..32), overlay_mode (0/1/2)]`
    pub params: [f32; 4],
}

impl DisplayUniforms {
    /// Builds display uniforms from [`DisplayOptions`].
    #[must_use]
    pub fn from_options(opts: DisplayOptions) -> Self {
        let mode_f = match opts.compare_mode {
            CompareMode::After => 0.0,
            CompareMode::Split => 1.0,
            CompareMode::Before => 2.0,
        };
        let slot_f = opts
            .active_mask_index
            .map(|i| (i.min(nokt_types::MAX_MASKS - 1) + 1) as f32)
            .unwrap_or(0.0);
        let overlay_f = match opts.mask_overlay {
            MaskOverlayMode::Off => 0.0,
            MaskOverlayMode::GuidesOnly => 1.0,
            MaskOverlayMode::RubyOverlay => 2.0,
        };
        let ai_baseline_f = if opts.compare_baseline == CompareBaseline::AiBase {
            1.0
        } else {
            0.0
        };
        Self {
            warp: Zeroable::zeroed(),
            output: [0.0, 0.0, 0.0, ai_baseline_f],
            params: [
                mode_f,
                opts.split_position.clamp(0.0, 1.0),
                slot_f,
                overlay_f,
            ],
        }
    }
}

/// Uniform payload for `histogram_draw.wgsl` and `curve_draw.wgsl` (16-byte aligned).
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct PlotDrawUniforms {
    /// `[total_pixels, texture_width, texture_height, light_histogram]` (last lane unused by curves).
    pub params: [f32; 4],
}

/// Pre-built GPU bind groups for a single rendering session (zero per-frame allocation).
#[derive(Debug)]
pub struct FrameBindGroups {
    coverage: wgpu::TextureView,
    pub develop_bg: DevelopBindings,
    pub histogram_bg: wgpu::BindGroup,
    pub display_bg: wgpu::BindGroup,
    monitor_buffer: wgpu::Buffer,
    pub histogram_draw_bg: wgpu::BindGroup,
    pub curve_draw_bg: wgpu::BindGroup,
}

/// Compiled, immutable GPU darkroom pipelines shared safely across preview and export sessions.
#[derive(Debug)]
pub struct DevelopPipeline {
    optical_sampler: wgpu::Sampler,
    develop_bgl: wgpu::BindGroupLayout,
    develop_pipeline: wgpu::RenderPipeline,
    correction_pipeline: wgpu::RenderPipeline,
    display_bgl: wgpu::BindGroupLayout,
    display_pipeline: wgpu::RenderPipeline,
    display16_pipeline: wgpu::RenderPipeline,
    histogram_bgl: wgpu::BindGroupLayout,
    histogram_pipeline: wgpu::ComputePipeline,
    histogram_draw_bgl: wgpu::BindGroupLayout,
    histogram_draw_pipeline: wgpu::RenderPipeline,
    curve_draw_bgl: wgpu::BindGroupLayout,
    curve_draw_pipeline: wgpu::RenderPipeline,
}

impl DevelopPipeline {
    /// Compiles all WGSL shaders (`develop`, `display_transform`, `histogram`, `histogram_draw`,
    /// `curve_draw`) into an immutable pipeline bundle on `ctx`.
    #[must_use]
    pub fn new(ctx: &GpuContext) -> Self {
        let device = ctx.device();

        let (develop_bgl, develop_pipeline, correction_pipeline, optical_sampler) =
            compile::develop(device);
        let (display_bgl, display_pipeline, display16_pipeline) = compile::display(device);
        let (histogram_bgl, histogram_pipeline) = compile::histogram(device);
        let (histogram_draw_bgl, histogram_draw_pipeline) = compile::histogram_draw(device);
        let (curve_draw_bgl, curve_draw_pipeline) = compile::curve_draw(device);
        Self {
            optical_sampler,
            develop_bgl,
            develop_pipeline,
            correction_pipeline,
            display_bgl,
            display_pipeline,
            display16_pipeline,
            histogram_bgl,
            histogram_pipeline,
            histogram_draw_bgl,
            histogram_draw_pipeline,
            curve_draw_bgl,
            curve_draw_pipeline,
        }
    }
}
