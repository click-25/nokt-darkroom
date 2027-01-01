//! L3 (`nokt-gpu`): UI-agnostic `wgpu` 16-bit scene-linear darkroom rendering engine.
//!
//! Architectural guarantees:
//! - Zero dependency on `slint` or any windowing library.
//! - Accepts shared `(wgpu::Device, wgpu::Queue)` for zero-copy UI integration OR runs headless.
//! - Internal working textures are strictly `wgpu::TextureFormat::Rgba16Float` (scene-linear).
//! - [`DevelopPipeline`] is pure/immutable and safely shared across preview and export sessions.
//! - Interactive preview + compute histogram + histogram/curve plots + mask ruby overlay stay
//!   100% inside VRAM with zero per-frame BindGroup allocation and zero CPU readback.

mod headless;
pub mod pipeline;
mod readback;
pub mod test_chart;

use thiserror::Error;

pub use headless::{
    HeadlessRenderOutput, export_pixels, export_pixels_with_lut, export_rgba, render_headless_full,
    render_headless_with_baseline, render_headless_with_options,
};
pub use pipeline::{
    CURVE_TEXTURE_DIMENSIONS, DISPLAY_TEXTURE_FORMAT, DevelopPipeline, DisplayOptions,
    DisplayUniforms, FrameBindGroups, HISTOGRAM_BIN_COUNT, HISTOGRAM_TEXTURE_DIMENSIONS,
    LINEAR_WORKING_FORMAT, MaskOverlayMode, PlotDrawUniforms, ViewportFrame, ViewportSession,
};
pub use test_chart::{generate_solid_linear_chart, generate_studio_test_chart};

#[cfg(test)]
use half::f16;
#[cfg(test)]
use nokt_types::{CompareBaseline, EditParams, ImageDimensions};
#[cfg(test)]
use readback::{readback_histogram, readback_texture_2d};

/// Errors produced by GPU initialization, shader execution, or headless readback.
#[derive(Debug, Error)]
pub enum GpuError {
    #[error("failed to acquire a compatible wgpu adapter")]
    NoAdapter,

    #[error("failed to request wgpu device: {0}")]
    RequestDevice(String),

    #[error("invalid texture dimensions ({width}x{height})")]
    InvalidDimensions { width: u32, height: u32 },

    #[error("pixel buffer byte length {actual} does not match expected {expected}")]
    BufferSizeMismatch { actual: usize, expected: usize },

    #[error("GPU buffer readback failed: {0}")]
    ReadbackFailed(String),
}

/// Shared or headless `wgpu` execution context.
#[derive(Debug, Clone)]
pub struct GpuContext {
    device: wgpu::Device,
    queue: wgpu::Queue,
}

impl GpuContext {
    /// Wraps an externally owned `(wgpu::Device, wgpu::Queue)` — e.g. shared from Slint's
    /// `RenderingNotifier` for zero-copy texture presentation.
    #[must_use]
    pub fn from_shared(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        Self { device, queue }
    }

    /// Initializes a standalone headless `wgpu` context for CLI export and GPU regression tests.
    pub fn new_headless() -> Result<Self, GpuError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());

        let adapter = pollster::block_on(async {
            if let Ok(hw) = instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::HighPerformance,
                    force_fallback_adapter: false,
                    compatible_surface: None,
                    ..wgpu::RequestAdapterOptions::default()
                })
                .await
            {
                return Ok(hw);
            }

            instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::LowPower,
                    force_fallback_adapter: true,
                    compatible_surface: None,
                    ..wgpu::RequestAdapterOptions::default()
                })
                .await
                .map_err(|_| GpuError::NoAdapter)
        })?;

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("nokt-headless-device"),
            required_features: wgpu::Features::empty(),
            required_limits: adapter.limits(),
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::Performance,
            trace: wgpu::Trace::Off,
        }))
        .map_err(|err| GpuError::RequestDevice(err.to_string()))?;

        Ok(Self { device, queue })
    }

    /// Returns a reference to the shared `wgpu::Device`.
    #[must_use]
    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    /// Returns a reference to the shared `wgpu::Queue`.
    #[must_use]
    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod viewport_tests;
