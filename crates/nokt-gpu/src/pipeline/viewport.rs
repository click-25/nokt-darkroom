use std::sync::atomic::{AtomicU64, Ordering};

use super::*;
mod histogram;
use histogram::HistogramPlot;

static NEXT_SESSION_GENERATION: AtomicU64 = AtomicU64::new(1);

/// Trio of zero-copy GPU textures produced by [`ViewportSession::render_frame`].
#[derive(Debug, Clone)]
pub struct ViewportFrame {
    /// Main darkroom preview canvas texture (`Rgba8Unorm` after final sRGB ODT exit).
    pub preview_texture: wgpu::Texture,
    /// GPU-rendered RGB/Luma histogram texture (`256 x 112`, `Rgba8Unorm`, zero CPU readback).
    pub histogram_texture: wgpu::Texture,
    /// GPU-rendered Tone Curve plot (`256 x 148`, `Rgba8Unorm`, zero CPU readback).
    pub curve_texture: wgpu::Texture,
    /// True when allocating the on-demand AI baseline texture failed; UI degrades gracefully.
    pub ai_baseline_fallback: bool,
}

/// Cache key covering source generation, dimensions, base parameters, LUT reference and device.
#[derive(Debug, Clone, PartialEq)]
struct AiBaselineKey {
    source_generation: u64,
    dimensions: ImageDimensions,
    base: EditParams,
    lut_generation: u64,
    device_generation: u64,
}

#[derive(Debug)]
struct AiBaselineCache {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
    develop_bg: DevelopBindings,
    key: AiBaselineKey,
}

/// Interactive zero-copy viewport rendering session staying 100% inside VRAM.
///
/// Owns isolated uniform buffers and cached `BindGroup`s so dragging any slider incurs ZERO
/// per-frame GPU object allocations and ZERO CPU readbacks.
#[derive(Debug)]
pub struct ViewportSession {
    ctx: GpuContext,
    pipeline: Arc<DevelopPipeline>,
    dimensions: ImageDimensions,
    _source_texture: wgpu::Texture,
    source_view: wgpu::TextureView,
    _graded_texture: wgpu::Texture,
    graded_view: wgpu::TextureView,
    lut_texture: wgpu::Texture,
    lut_view: wgpu::TextureView,
    lut: Option<Arc<CubeLut>>,
    display_textures: [wgpu::Texture; 2],
    display_views: [wgpu::TextureView; 2],
    histogram: HistogramPlot,
    histogram_buffer: wgpu::Buffer,
    curve_textures: [wgpu::Texture; 2],
    curve_views: [wgpu::TextureView; 2],
    develop_uniform_buffer: wgpu::Buffer,
    display_uniform_buffer: wgpu::Buffer,
    _curve_draw_uniform_buffer: wgpu::Buffer,
    bind_groups: FrameBindGroups,
    active_slot: usize,
    monitor: Option<Arc<nokt_color::display::Monitor>>,
    // --- On-demand AI baseline comparison resources ---
    _ai_placeholder_texture: wgpu::Texture,
    ai_placeholder_view: wgpu::TextureView,
    ai_develop_uniform_buffer: wgpu::Buffer,
    ai_baseline: Option<AiBaselineCache>,
    source_generation: u64,
    lut_generation: u64,
    device_generation: u64,
    #[cfg(test)]
    force_ai_baseline_failure: bool,
}

impl ViewportSession {
    pub fn export_resources(&self) -> (GpuContext, Arc<DevelopPipeline>) {
        (self.ctx.clone(), Arc::clone(&self.pipeline))
    }

    /// Creates a new zero-copy viewport session sharing an immutable [`DevelopPipeline`].
    pub fn new(
        ctx: GpuContext,
        pipeline: Arc<DevelopPipeline>,
        dimensions: ImageDimensions,
        source_linear_f16: &[[f16; 4]],
    ) -> Result<Self, GpuError> {
        let source_bytes: &[u8] = bytemuck::cast_slice(source_linear_f16);
        let source_texture = pipeline.create_source_texture(&ctx, dimensions, source_bytes)?;
        let graded_texture = pipeline.create_graded_texture(&ctx, dimensions)?;
        #[cfg(test)]
        let display_usage = wgpu::TextureUsages::COPY_SRC;
        #[cfg(not(test))]
        let display_usage = wgpu::TextureUsages::empty();
        let display_a = pipeline.create_display_texture(&ctx, dimensions, display_usage)?;
        let display_b = pipeline.create_display_texture(&ctx, dimensions, display_usage)?;
        let histogram = HistogramPlot::new(&ctx, &pipeline, dimensions)?;
        let histogram_buffer = pipeline.create_histogram_buffer(&ctx);
        let curve_tex_a = pipeline.create_display_texture(
            &ctx,
            CURVE_TEXTURE_DIMENSIONS,
            wgpu::TextureUsages::empty(),
        )?;
        let curve_tex_b = pipeline.create_display_texture(
            &ctx,
            CURVE_TEXTURE_DIMENSIONS,
            wgpu::TextureUsages::empty(),
        )?;

        let develop_uniform_buffer =
            pipeline.create_develop_uniform_buffer(&ctx, DevelopUniforms::MIN_BYTES);
        let display_uniform_buffer = pipeline.create_display_uniform_buffer(&ctx);
        let curve_draw_uniform_buffer = pipeline.create_plot_draw_uniform_buffer(
            &ctx,
            "nokt-session-curve-draw-uniforms",
            dimensions,
            CURVE_TEXTURE_DIMENSIONS,
        );
        let ai_placeholder_texture =
            pipeline.create_graded_texture(&ctx, ImageDimensions::new(1, 1))?;
        let ai_placeholder_view =
            ai_placeholder_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let ai_develop_uniform_buffer =
            pipeline.create_develop_uniform_buffer(&ctx, DevelopUniforms::MIN_BYTES);

        let source_view = source_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let graded_view = graded_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let (lut_texture, lut_view) = pipeline.create_lut_texture(&ctx, None);
        let view_a = display_a.create_view(&wgpu::TextureViewDescriptor::default());
        let view_b = display_b.create_view(&wgpu::TextureViewDescriptor::default());
        let curve_view_a = curve_tex_a.create_view(&wgpu::TextureViewDescriptor::default());
        let curve_view_b = curve_tex_b.create_view(&wgpu::TextureViewDescriptor::default());

        let bind_groups = pipeline.create_frame_bind_groups(
            &ctx,
            &source_view,
            &graded_view,
            &develop_uniform_buffer,
            &display_uniform_buffer,
            &histogram_buffer,
            &histogram.uniforms,
            &curve_draw_uniform_buffer,
            &lut_view,
            &ai_placeholder_view,
            &pipeline.create_coverage_view(&ctx, dimensions)?,
        );

        Ok(Self {
            ctx,
            pipeline,
            dimensions,
            _source_texture: source_texture,
            source_view,
            _graded_texture: graded_texture,
            graded_view,
            lut_texture,
            lut_view,
            lut: None,
            display_textures: [display_a, display_b],
            display_views: [view_a, view_b],
            histogram,
            histogram_buffer,
            curve_textures: [curve_tex_a, curve_tex_b],
            curve_views: [curve_view_a, curve_view_b],
            develop_uniform_buffer,
            display_uniform_buffer,
            _curve_draw_uniform_buffer: curve_draw_uniform_buffer,
            bind_groups,
            active_slot: 0,
            monitor: None,
            _ai_placeholder_texture: ai_placeholder_texture,
            ai_placeholder_view,
            ai_develop_uniform_buffer,
            ai_baseline: None,
            source_generation: 1,
            lut_generation: 0,
            device_generation: NEXT_SESSION_GENERATION.fetch_add(1, Ordering::Relaxed),
            #[cfg(test)]
            force_ai_baseline_failure: false,
        })
    }

    pub fn set_monitor(&mut self, profile: Option<Arc<nokt_color::display::Monitor>>) {
        let buffer = &self.bind_groups.monitor_buffer;
        if let Some(p) = profile.as_deref() {
            self.ctx.queue().write_buffer(buffer, 0, p.header_bytes());
            if !p.cube_bytes().is_empty() {
                self.ctx.queue().write_buffer(
                    buffer,
                    nokt_color::display::Monitor::HEADER_BYTES,
                    p.cube_bytes(),
                );
            }
        } else if self.monitor.is_some() {
            self.ctx.queue().write_buffer(buffer, 0, &[0; 16]);
        }
        self.monitor = profile;
    }

    fn rebuild_display_bind_groups(&mut self) {
        let ai_view = self
            .ai_baseline
            .as_ref()
            .map_or(&self.ai_placeholder_view, |cache| &cache.view);
        self.bind_groups = self.pipeline.create_frame_bind_groups(
            &self.ctx,
            &self.source_view,
            &self.graded_view,
            &self.develop_uniform_buffer,
            &self.display_uniform_buffer,
            &self.histogram_buffer,
            &self.histogram.uniforms,
            &self._curve_draw_uniform_buffer,
            &self.lut_view,
            ai_view,
            &self.bind_groups.coverage,
        );
        if let Some(monitor) = self.monitor.clone() {
            self.set_monitor(Some(monitor));
        }
    }

    /// Replaces the creative 3D LUT texture and rebuilds bind groups when changed.
    pub fn set_lut(&mut self, lut: Option<Arc<CubeLut>>) {
        let unchanged = match (&self.lut, &lut) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        };
        if unchanged {
            return;
        }
        let (texture, view) = self.pipeline.create_lut_texture(&self.ctx, lut.as_deref());
        self.lut_texture = texture;
        self.lut_view = view;
        self.lut = lut;
        // LUT changed: the AI baseline must be re-developed with the new creative LUT.
        self.ai_baseline = None;
        self.lut_generation = self.lut_generation.saturating_add(1);
        self.rebuild_display_bind_groups();
    }

    /// Replaces the active VRAM source image, keeping the shared `DevelopPipeline`.
    ///
    /// A fresh session is created, which also drops any cached AI baseline texture and resets
    /// the source generation (re-decode / photo switch).
    pub fn replace_source_image(
        &mut self,
        dimensions: ImageDimensions,
        source_linear_f16: &[[f16; 4]],
    ) -> Result<(), GpuError> {
        // Release any cached full-size AI baseline texture first to lower peak VRAM on photo switch.
        self.release_ai_baseline();
        let previous_lut_generation = self.lut_generation;
        let mut next = Self::new(
            self.ctx.clone(),
            Arc::clone(&self.pipeline),
            dimensions,
            source_linear_f16,
        )?;
        next.source_generation = self.source_generation.saturating_add(1);
        next.lut_generation = previous_lut_generation;
        next.set_monitor(self.monitor.clone());
        let _ = next.set_light_histogram(self.histogram.light);
        if let Some(lut) = self.lut.clone() {
            next.set_lut(Some(lut));
        }
        *self = next;
        Ok(())
    }

    /// Actively releases the on-demand full-size AI baseline texture, rebinding a 1x1 placeholder.
    pub fn release_ai_baseline(&mut self) {
        if self.ai_baseline.take().is_some() {
            self.rebuild_display_bind_groups();
        }
    }

    fn ai_baseline_key(&self, base: &EditParams) -> AiBaselineKey {
        AiBaselineKey {
            source_generation: self.source_generation,
            dimensions: self.dimensions,
            base: base.clone().clamped(),
            lut_generation: self.lut_generation,
            device_generation: self.device_generation,
        }
    }

    fn allocate_ai_baseline(&mut self, key: &AiBaselineKey) -> Result<AiBaselineCache, GpuError> {
        #[cfg(test)]
        if self.force_ai_baseline_failure {
            return Err(GpuError::InvalidDimensions {
                width: self.dimensions.width,
                height: self.dimensions.height,
            });
        }
        let texture = self
            .pipeline
            .create_graded_texture(&self.ctx, self.dimensions)?;
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let required = DevelopUniforms::buffer_size_for(&key.base);
        if required > self.ai_develop_uniform_buffer.size() {
            self.ai_develop_uniform_buffer = self
                .pipeline
                .create_develop_uniform_buffer(&self.ctx, required);
        }
        let develop_bg = self.pipeline.create_develop_bind_group(
            &self.ctx,
            &self.source_view,
            &self.ai_develop_uniform_buffer,
            &self.lut_view,
        );
        Ok(AiBaselineCache {
            _texture: texture,
            view,
            develop_bg,
            key: key.clone(),
        })
    }

    /// Renders main canvas, live GPU histogram, and live GPU tone curve plot inside VRAM.
    #[must_use]
    pub fn render_frame(
        &mut self,
        params: &EditParams,
        display_options: DisplayOptions,
    ) -> ViewportFrame {
        self.render_frame_with_baseline(params, None, display_options)
    }

    /// Renders the frame with an optional AI pre-intervention baseline (`proposal.base`).
    ///
    /// The baseline is developed on demand through the shared `develop.wgsl` into its own
    /// `Rgba16Float` texture (binding 5). It is cached by source generation, dimensions, base
    /// parameters, LUT generation and device generation, so dragging strength or the split
    /// divider never redevelops the baseline. The histogram still counts only `graded_view`.
    #[must_use]
    pub fn render_frame_with_baseline(
        &mut self,
        params: &EditParams,
        ai_base: Option<&EditParams>,
        display_options: DisplayOptions,
    ) -> ViewportFrame {
        let want_ai = ai_base.is_some()
            && display_options.compare_baseline == CompareBaseline::AiBase
            && display_options.compare_mode != CompareMode::After;
        let mut effective_options = display_options;
        if display_options.compare_baseline == CompareBaseline::AiBase && !want_ai {
            // No visible AI baseline is available: never sample the 1x1 placeholder texture.
            effective_options.compare_baseline = CompareBaseline::Original;
        }
        let mut fallback = false;
        if want_ai {
            let Some(base) = ai_base else {
                self.release_ai_baseline();
                return self.render_slot(params, effective_options, false);
            };
            let key = self.ai_baseline_key(base);
            let cache_hit = self
                .ai_baseline
                .as_ref()
                .is_some_and(|cache| cache.key == key);
            if !cache_hit {
                match self.allocate_ai_baseline(&key) {
                    Ok(cache) => {
                        self.pipeline.render_ai_baseline_pass(
                            &self.ctx,
                            &cache.develop_bg,
                            &self.ai_develop_uniform_buffer,
                            &cache.view,
                            &self.bind_groups.coverage,
                            self.dimensions,
                            &key.base,
                            self.lut.is_some(),
                        );
                        self.ai_baseline = Some(cache);
                        self.rebuild_display_bind_groups();
                    }
                    Err(_) => {
                        fallback = true;
                        self.ai_baseline = None;
                        self.rebuild_display_bind_groups();
                    }
                }
            }
            if fallback {
                effective_options.compare_baseline = CompareBaseline::Original;
            }
        } else {
            self.release_ai_baseline();
        }
        self.render_slot(params, effective_options, fallback)
    }

    fn render_slot(
        &mut self,
        params: &EditParams,
        display_options: DisplayOptions,
        ai_baseline_fallback: bool,
    ) -> ViewportFrame {
        // Amortize storage growth while painting. Ordinary slider updates retain all bindings.
        let required = DevelopUniforms::buffer_size_for(params);
        if required > self.develop_uniform_buffer.size() {
            self.develop_uniform_buffer = self
                .pipeline
                .create_develop_uniform_buffer(&self.ctx, required.next_power_of_two());
            self.rebuild_display_bind_groups();
        }
        let slot = self.active_slot;
        self.active_slot = 1 - slot;

        let out = params.geometry.output(self.dimensions);
        if self.display_textures[slot].width() != out.width
            || self.display_textures[slot].height() != out.height
        {
            #[cfg(test)]
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC;
            #[cfg(not(test))]
            let usage =
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            let texture = self.ctx.device().create_texture(&wgpu::TextureDescriptor {
                label: Some("nokt-reoriented-display"),
                size: wgpu::Extent3d {
                    width: out.width,
                    height: out.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DISPLAY_TEXTURE_FORMAT,
                usage,
                view_formats: &[],
            });
            self.display_views[slot] = texture.create_view(&Default::default());
            self.display_textures[slot] = texture;
        }
        let (histogram_view, histogram_texture) = self.histogram.next_target();
        self.pipeline.render_with_bind_groups(
            &self.ctx,
            &self.bind_groups,
            &self.develop_uniform_buffer,
            &self.display_uniform_buffer,
            &self.graded_view,
            &self.display_views[slot],
            Some(histogram_view),
            Some(&self.curve_views[slot]),
            &self.histogram_buffer,
            self.dimensions,
            params,
            display_options,
            nokt_types::OutputDepth::Display8,
            self.lut.is_some(),
        );

        ViewportFrame {
            preview_texture: self.display_textures[slot].clone(),
            histogram_texture,
            curve_texture: self.curve_textures[slot].clone(),
            ai_baseline_fallback,
        }
    }

    /// Returns the dimensions of the active image in VRAM.
    #[must_use]
    pub const fn dimensions(&self) -> ImageDimensions {
        self.dimensions
    }

    /// Returns the logical GPU device's maximum 2D texture edge length in pixels.
    #[must_use]
    pub fn max_texture_dimension_2d(&self) -> u32 {
        self.ctx.device().limits().max_texture_dimension_2d
    }

    #[cfg(test)]
    pub fn set_force_ai_baseline_failure_for_tests(&mut self, force: bool) {
        self.force_ai_baseline_failure = force;
    }

    #[cfg(test)]
    pub(crate) fn ai_baseline_is_cached(&self) -> bool {
        self.ai_baseline.is_some()
    }
}
