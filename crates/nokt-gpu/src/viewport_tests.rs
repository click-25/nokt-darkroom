use std::sync::Arc;

use nokt_color::display::{Monitor, display_p3_icc};

use super::*;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn viewport_exposes_dimensions_resources_and_reoriented_display_textures() -> TestResult {
    let ctx = GpuContext::new_headless()?;
    let pipeline = Arc::new(DevelopPipeline::new(&ctx));
    let dims = ImageDimensions::new(4, 2);
    let input = generate_solid_linear_chart(dims, [0.3, 0.5, 0.7]);
    let mut session = ViewportSession::new(ctx.clone(), Arc::clone(&pipeline), dims, &input)?;
    assert_eq!(session.dimensions(), dims);

    let (export_ctx, export_pipeline) = session.export_resources();
    assert!(Arc::ptr_eq(&export_pipeline, &pipeline));

    let params = EditParams {
        geometry: nokt_types::Geometry {
            turns: 1,
            ..Default::default()
        },
        ..EditParams::neutral()
    };
    let frame = session.render_frame(&params, DisplayOptions::default());
    assert_eq!(
        (
            frame.preview_texture.width(),
            frame.preview_texture.height()
        ),
        (2, 4)
    );
    assert_eq!(
        (
            frame.histogram_texture.width(),
            frame.histogram_texture.height()
        ),
        (
            HISTOGRAM_TEXTURE_DIMENSIONS.width,
            HISTOGRAM_TEXTURE_DIMENSIONS.height
        )
    );
    assert_eq!(
        (frame.curve_texture.width(), frame.curve_texture.height()),
        (
            CURVE_TEXTURE_DIMENSIONS.width,
            CURVE_TEXTURE_DIMENSIONS.height
        )
    );
    let pixels = readback_texture_2d(
        &export_ctx,
        &frame.preview_texture,
        ImageDimensions::new(2, 4),
        4,
    )?;
    assert_eq!(pixels.len(), 2 * 4 * 4);

    let unrotated = EditParams::neutral();
    let frame = session.render_frame(&unrotated, DisplayOptions::default());
    assert_eq!(
        (
            frame.preview_texture.width(),
            frame.preview_texture.height()
        ),
        (4, 2)
    );
    Ok(())
}

#[test]
fn viewport_lut_switch_preserves_monitor_and_replaces_source() -> TestResult {
    let ctx = GpuContext::new_headless()?;
    let pipeline = Arc::new(DevelopPipeline::new(&ctx));
    let dims = ImageDimensions::new(2, 2);
    let red = generate_solid_linear_chart(dims, [1.0, 0.0, 0.0]);

    let mut cube = String::from("LUT_3D_SIZE 2\n");
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                cube.push_str(&format!("{b} {g} {r}\n"));
            }
        }
    }
    let lut = Arc::new(nokt_color::lut::parse_cube(&cube)?);
    let monitor = Arc::new(Monitor::parse(&display_p3_icc()?)?);
    let params = EditParams::neutral();

    let mut session = ViewportSession::new(ctx.clone(), Arc::clone(&pipeline), dims, &red)?;
    session.set_lut(Some(Arc::clone(&lut)));
    session.set_monitor(Some(Arc::clone(&monitor)));
    session.set_lut(Some(Arc::clone(&lut)));

    let frame = session.render_frame(&params, DisplayOptions::default());
    let pixels = readback_texture_2d(&ctx, &frame.preview_texture, dims, 4)?;
    for (actual, expected) in pixels[..3].iter().zip(monitor.encode([0.0, 0.0, 1.0])) {
        assert!((f32::from(*actual) - expected * 255.0).abs() < 1.5);
    }

    session.set_lut(None);
    session.set_lut(None);
    let frame = session.render_frame(&params, DisplayOptions::default());
    let pixels = readback_texture_2d(&ctx, &frame.preview_texture, dims, 4)?;
    for (actual, expected) in pixels[..3].iter().zip(monitor.encode([1.0, 0.0, 0.0])) {
        assert!((f32::from(*actual) - expected * 255.0).abs() < 1.5);
    }

    session.set_lut(Some(Arc::clone(&lut)));
    session.replace_source_image(dims, &red)?;
    let frame = session.render_frame(&params, DisplayOptions::default());
    let pixels = readback_texture_2d(&ctx, &frame.preview_texture, dims, 4)?;
    for (actual, expected) in pixels[..3].iter().zip(monitor.encode([0.0, 0.0, 1.0])) {
        assert!((f32::from(*actual) - expected * 255.0).abs() < 1.5);
    }
    Ok(())
}

#[test]
fn from_shared_context_renders_same_output_as_original() -> TestResult {
    let ctx = GpuContext::new_headless()?;
    let pipeline = DevelopPipeline::new(&ctx);
    let shared = GpuContext::from_shared(ctx.device().clone(), ctx.queue().clone());
    let dims = ImageDimensions::new(5, 3);
    let input = generate_solid_linear_chart(dims, [0.2, 0.4, 0.8]);
    let params = EditParams {
        exposure: 0.5,
        contrast: 20.0,
        ..EditParams::neutral()
    };
    let original = render_headless_full(&ctx, &pipeline, dims, &input, &params)?;
    let via_shared = render_headless_full(&shared, &pipeline, dims, &input, &params)?;
    assert_eq!(original.display_dimensions, via_shared.display_dimensions);
    assert_eq!(original.dimensions, via_shared.dimensions);
    assert_eq!(original.linear_f16, via_shared.linear_f16);
    assert_eq!(original.display_rgba8, via_shared.display_rgba8);
    assert_eq!(original.histogram, via_shared.histogram);
    assert_eq!(original.histogram_rgba8, via_shared.histogram_rgba8);
    assert_eq!(original.curve_rgba8, via_shared.curve_rgba8);
    Ok(())
}

#[test]
fn headless_render_validates_empty_dimensions_and_source_length() -> TestResult {
    let ctx = GpuContext::new_headless()?;
    let pipeline = DevelopPipeline::new(&ctx);
    let params = EditParams::neutral();
    let empty = render_headless_full(&ctx, &pipeline, ImageDimensions::new(0, 4), &[], &params);
    assert!(matches!(
        empty,
        Err(GpuError::InvalidDimensions {
            width: 0,
            height: 4
        })
    ));
    let dims = ImageDimensions::new(2, 2);
    let short_source = vec![[f16::ZERO; 4]; 1];
    let short = render_headless_full(&ctx, &pipeline, dims, &short_source, &params);
    assert!(short.is_err());
    Ok(())
}

#[test]
fn texture_limit_guards_and_multi_stripe_16bit_export_succeed() -> TestResult {
    let ctx = GpuContext::new_headless()?;
    let pipeline = Arc::new(DevelopPipeline::new(&ctx));
    let limit = ctx.device().limits().max_texture_dimension_2d;
    assert!(limit >= 2048, "unexpectedly small texture limit: {limit}");

    let oversized = ImageDimensions::new(limit.saturating_add(1), 2);
    assert!(matches!(
        pipeline.create_source_texture(&ctx, oversized, &[]),
        Err(GpuError::InvalidDimensions { .. })
    ));
    assert!(matches!(
        pipeline.create_graded_texture(&ctx, oversized),
        Err(GpuError::InvalidDimensions { .. })
    ));
    assert!(matches!(
        pipeline.create_display_texture(&ctx, oversized, wgpu::TextureUsages::empty()),
        Err(GpuError::InvalidDimensions { .. })
    ));

    // Verify ViewportSession exposes device limit and clears AI baseline VRAM on photo switch.
    let small = ImageDimensions::new(4, 4);
    let src = generate_solid_linear_chart(small, [0.25, 0.5, 0.75]);
    let mut session = ViewportSession::new(ctx.clone(), Arc::clone(&pipeline), small, &src)?;
    assert_eq!(session.max_texture_dimension_2d(), limit);
    let base = EditParams::neutral();
    let mut graded = base.clone();
    graded.exposure = 0.5;
    let opts = DisplayOptions {
        compare_mode: nokt_types::CompareMode::Split,
        compare_baseline: CompareBaseline::AiBase,
        ..DisplayOptions::default()
    };
    let _ = session.render_frame_with_baseline(&graded, Some(&base), opts);
    assert!(session.ai_baseline_is_cached());
    session.replace_source_image(small, &src)?;
    assert!(!session.ai_baseline_is_cached());

    // Multi-stripe 16-bit export (> 64 MiB readback budget: 4096 x 2176 x 8 = 71.3 MiB)
    // exercises skipped export histogram passes, early VRAM release, and striped readback.
    if limit >= 4096 {
        let large = ImageDimensions::new(4096, 2176);
        let pixels = vec![
            [
                f16::from_f32(0.18),
                f16::from_f32(0.18),
                f16::from_f32(0.18),
                f16::ONE
            ];
            large.pixel_count()
        ];
        let out = export_pixels(
            &ctx,
            &pipeline,
            large,
            &pixels,
            &EditParams::neutral(),
            nokt_types::OutputDepth::Srgb16,
        )?;
        assert_eq!(out.len(), large.pixel_count() * 8);
    }
    Ok(())
}
