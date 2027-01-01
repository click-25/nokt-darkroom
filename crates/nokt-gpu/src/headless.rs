//! Headless full-resolution rendering and export paths (L3).
//!
//! Shares the exact immutable [`DevelopPipeline`] and WGSL shaders used by interactive previews.

use half::f16;
use nokt_types::{CompareBaseline, CompareMode, EditParams, HistogramData, ImageDimensions};

use crate::readback::{readback_histogram, readback_texture_2d};
use crate::{
    CURVE_TEXTURE_DIMENSIONS, DISPLAY_TEXTURE_FORMAT, DevelopPipeline, DisplayOptions, GpuContext,
    GpuError, HISTOGRAM_TEXTURE_DIMENSIONS,
};

/// Complete output of a headless full-resolution render (for export or GPU regression tests).
#[derive(Debug, Clone)]
pub struct HeadlessRenderOutput {
    /// Display output after axis swaps. Linear pixels retain the source dimensions.
    pub display_dimensions: ImageDimensions,
    pub dimensions: ImageDimensions,
    pub linear_f16: Vec<[f16; 4]>,
    pub display_rgba8: Vec<u8>,
    pub histogram_rgba8: Vec<u8>,
    pub curve_rgba8: Vec<u8>,
    pub histogram: HistogramData,
}

/// Executes the full darkroom pipeline headlessly using isolated session uniform buffers.
pub fn render_headless_full(
    ctx: &GpuContext,
    pipeline: &DevelopPipeline,
    dimensions: ImageDimensions,
    source_linear_f16: &[[f16; 4]],
    params: &EditParams,
) -> Result<HeadlessRenderOutput, GpuError> {
    render_headless_with_options(
        ctx,
        pipeline,
        dimensions,
        source_linear_f16,
        params,
        DisplayOptions::default(),
    )
}

/// Executes the full darkroom pipeline headlessly with explicit display/overlay options.
pub fn render_headless_with_options(
    ctx: &GpuContext,
    pipeline: &DevelopPipeline,
    dimensions: ImageDimensions,
    source_linear_f16: &[[f16; 4]],
    params: &EditParams,
    display_options: DisplayOptions,
) -> Result<HeadlessRenderOutput, GpuError> {
    render_output(
        ctx,
        pipeline,
        dimensions,
        source_linear_f16,
        params,
        display_options,
        None,
        None,
        None,
    )
}

/// Headless regression entry for AI baseline split comparison (VRAM only, no interactive use).
pub fn render_headless_with_baseline(
    ctx: &GpuContext,
    pipeline: &DevelopPipeline,
    dimensions: ImageDimensions,
    source_linear_f16: &[[f16; 4]],
    params: &EditParams,
    ai_base: Option<&EditParams>,
    display_options: DisplayOptions,
) -> Result<HeadlessRenderOutput, GpuError> {
    render_output(
        ctx,
        pipeline,
        dimensions,
        source_linear_f16,
        params,
        display_options,
        ai_base,
        None,
        None,
    )
}

/// Export uses the same display pass, without reading back the scene or diagnostics.
pub fn export_rgba(
    ctx: &GpuContext,
    pipeline: &DevelopPipeline,
    dimensions: ImageDimensions,
    source: &[[f16; 4]],
    params: &EditParams,
) -> Result<Vec<u8>, GpuError> {
    export_pixels(
        ctx,
        pipeline,
        dimensions,
        source,
        params,
        nokt_types::OutputDepth::Display8,
    )
}

pub fn export_pixels(
    ctx: &GpuContext,
    pipeline: &DevelopPipeline,
    dimensions: ImageDimensions,
    source: &[[f16; 4]],
    params: &EditParams,
    depth: nokt_types::OutputDepth,
) -> Result<Vec<u8>, GpuError> {
    export_pixels_with_lut(ctx, pipeline, dimensions, source, params, depth, None)
}

pub fn export_pixels_with_lut(
    ctx: &GpuContext,
    pipeline: &DevelopPipeline,
    dimensions: ImageDimensions,
    source: &[[f16; 4]],
    params: &EditParams,
    depth: nokt_types::OutputDepth,
    lut: Option<&nokt_color::lut::CubeLut>,
) -> Result<Vec<u8>, GpuError> {
    Ok(render_output(
        ctx,
        pipeline,
        dimensions,
        source,
        params,
        DisplayOptions::default(),
        None,
        Some(depth),
        lut,
    )?
    .display_rgba8)
}

#[allow(clippy::too_many_arguments)]
fn render_output(
    ctx: &GpuContext,
    pipeline: &DevelopPipeline,
    dimensions: ImageDimensions,
    source_linear_f16: &[[f16; 4]],
    params: &EditParams,
    display_options: DisplayOptions,
    ai_base: Option<&EditParams>,
    export: Option<nokt_types::OutputDepth>,
    lut: Option<&nokt_color::lut::CubeLut>,
) -> Result<HeadlessRenderOutput, GpuError> {
    if dimensions.is_empty()
        || dimensions.width.max(dimensions.height) > ctx.device().limits().max_texture_dimension_2d
    {
        return Err(GpuError::InvalidDimensions {
            width: dimensions.width,
            height: dimensions.height,
        });
    }

    let source_bytes: &[u8] = bytemuck::cast_slice(source_linear_f16);
    let source_tex = pipeline.create_source_texture(ctx, dimensions, source_bytes)?;
    let graded_tex = pipeline.create_graded_texture(ctx, dimensions)?;
    let coverage = pipeline.create_coverage_view(ctx, dimensions)?;
    let out = params.geometry.output(dimensions);
    let depth = export.unwrap_or(nokt_types::OutputDepth::Display8);
    let high = depth.is_16bit();
    let display_tex = pipeline.create_output(
        ctx,
        out,
        wgpu::TextureUsages::COPY_SRC,
        if high {
            wgpu::TextureFormat::Rgba16Uint
        } else {
            DISPLAY_TEXTURE_FORMAT
        },
    )?;
    let diagnostic_plots = if export.is_none() {
        let hist_tex = pipeline.create_display_texture(
            ctx,
            HISTOGRAM_TEXTURE_DIMENSIONS,
            wgpu::TextureUsages::COPY_SRC,
        )?;
        let curve_tex = pipeline.create_display_texture(
            ctx,
            CURVE_TEXTURE_DIMENSIONS,
            wgpu::TextureUsages::COPY_SRC,
        )?;
        let hist_view = hist_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let curve_view = curve_tex.create_view(&wgpu::TextureViewDescriptor::default());
        Some((hist_tex, hist_view, curve_tex, curve_view))
    } else {
        None
    };

    let develop_uniform_buffer = pipeline
        .create_develop_uniform_buffer(ctx, nokt_color::DevelopUniforms::buffer_size_for(params));
    let display_uniform_buffer = pipeline.create_display_uniform_buffer(ctx);
    let histogram_draw_uniform_buffer = pipeline.create_plot_draw_uniform_buffer(
        ctx,
        "nokt-headless-histogram-draw-uniforms",
        dimensions,
        HISTOGRAM_TEXTURE_DIMENSIONS,
    );
    let curve_draw_uniform_buffer = pipeline.create_plot_draw_uniform_buffer(
        ctx,
        "nokt-headless-curve-draw-uniforms",
        dimensions,
        CURVE_TEXTURE_DIMENSIONS,
    );
    let histogram_buf = pipeline.create_histogram_buffer(ctx);
    let (_lut_texture, lut_view) = pipeline.create_lut_texture(ctx, lut);

    let source_view = source_tex.create_view(&wgpu::TextureViewDescriptor::default());
    let graded_view = graded_tex.create_view(&wgpu::TextureViewDescriptor::default());
    let display_view = display_tex.create_view(&wgpu::TextureViewDescriptor::default());

    let want_ai = ai_base.is_some()
        && display_options.compare_baseline == CompareBaseline::AiBase
        && display_options.compare_mode != CompareMode::After;
    let mut effective_options = display_options;
    if display_options.compare_baseline == CompareBaseline::AiBase && !want_ai {
        effective_options.compare_baseline = CompareBaseline::Original;
    }
    let (ai_tex, ai_view) = if want_ai {
        let tex = pipeline.create_graded_texture(ctx, dimensions)?;
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        (tex, view)
    } else {
        let tex = pipeline.create_graded_texture(ctx, ImageDimensions::new(1, 1))?;
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        (tex, view)
    };
    let _ai_tex_keepalive = ai_tex;
    if want_ai && let Some(base) = ai_base {
        let ai_uniform_buffer = pipeline
            .create_develop_uniform_buffer(ctx, nokt_color::DevelopUniforms::buffer_size_for(base));
        let ai_bind_group =
            pipeline.create_develop_bind_group(ctx, &source_view, &ai_uniform_buffer, &lut_view);
        pipeline.render_ai_baseline_pass(
            ctx,
            &ai_bind_group,
            &ai_uniform_buffer,
            &ai_view,
            &coverage,
            dimensions,
            base,
            lut.is_some(),
        );
    }

    let bind_groups = pipeline.create_frame_bind_groups(
        ctx,
        &source_view,
        &graded_view,
        &develop_uniform_buffer,
        &display_uniform_buffer,
        &histogram_buf,
        &histogram_draw_uniform_buffer,
        &curve_draw_uniform_buffer,
        &lut_view,
        &ai_view,
        &coverage,
    );

    pipeline.render_with_bind_groups(
        ctx,
        &bind_groups,
        &develop_uniform_buffer,
        &display_uniform_buffer,
        &graded_view,
        &display_view,
        diagnostic_plots.as_ref().map(|(_, hv, _, _)| hv),
        diagnostic_plots.as_ref().map(|(_, _, _, cv)| cv),
        &histogram_buf,
        dimensions,
        params,
        effective_options,
        depth,
        lut.is_some(),
    );

    if export.is_some() {
        // Release intermediate full-res linear & coverage VRAM textures before staging readback.
        drop(bind_groups);
        drop(display_view);
        drop(graded_view);
        drop(source_view);
        drop(lut_view);
        drop(ai_view);
        drop(coverage);
        drop(_ai_tex_keepalive);
        drop(_lut_texture);
        drop(graded_tex);
        drop(source_tex);
        return Ok(HeadlessRenderOutput {
            display_dimensions: out,
            dimensions,
            display_rgba8: readback_texture_2d(ctx, &display_tex, out, if high { 8 } else { 4 })?,
            linear_f16: vec![],
            histogram_rgba8: vec![],
            curve_rgba8: vec![],
            histogram: Default::default(),
        });
    }
    let linear_raw = readback_texture_2d(ctx, &graded_tex, dimensions, 8)?;
    let linear_f16: Vec<[f16; 4]> = bytemuck::cast_slice(&linear_raw).to_vec();

    let display_rgba8 = readback_texture_2d(ctx, &display_tex, out, if high { 8 } else { 4 })?;
    let (histogram_rgba8, curve_rgba8) = match diagnostic_plots {
        Some((hist_tex, _, curve_tex, _)) => (
            readback_texture_2d(ctx, &hist_tex, HISTOGRAM_TEXTURE_DIMENSIONS, 4)?,
            readback_texture_2d(ctx, &curve_tex, CURVE_TEXTURE_DIMENSIONS, 4)?,
        ),
        None => (Vec::new(), Vec::new()),
    };
    let histogram = readback_histogram(ctx, &histogram_buf, dimensions)?;

    Ok(HeadlessRenderOutput {
        display_dimensions: out,
        dimensions,
        linear_f16,
        display_rgba8,
        histogram_rgba8,
        curve_rgba8,
        histogram,
    })
}
