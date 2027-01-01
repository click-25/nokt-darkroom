use super::*;

fn uniform_source(dims: ImageDimensions, value: f32) -> Vec<[f16; 4]> {
    vec![[value, value, value, 1.0].map(f16::from_f32); dims.pixel_count()]
}

fn pixel(bytes: &[u8], dims: ImageDimensions, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * dims.width + x) * 4) as usize;
    [bytes[idx], bytes[idx + 1], bytes[idx + 2], bytes[idx + 3]]
}

#[test]
fn ai_baseline_split_shows_developed_base_left_and_target_right_without_polluting_histogram()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let pipeline = DevelopPipeline::new(&ctx);
    let dims = ImageDimensions::new(8, 4);
    let source = uniform_source(dims, 0.2);
    let base = EditParams {
        exposure: -1.0,
        ..EditParams::neutral()
    };
    let target = EditParams {
        exposure: 1.0,
        ..EditParams::neutral()
    };
    let options = DisplayOptions {
        compare_mode: CompareMode::Split,
        compare_baseline: CompareBaseline::AiBase,
        split_position: 0.5,
        ..DisplayOptions::default()
    };
    let out = render_headless_with_baseline(
        &ctx,
        &pipeline,
        dims,
        &source,
        &target,
        Some(&base),
        options,
    )?;
    let base_after = render_headless_full(&ctx, &pipeline, dims, &source, &base)?;
    let target_after = render_headless_full(&ctx, &pipeline, dims, &source, &target)?;
    let neutral_after =
        render_headless_full(&ctx, &pipeline, dims, &source, &EditParams::neutral())?;

    // Left half uses the developed base; right half uses the graded target.
    assert_eq!(
        pixel(&out.display_rgba8, dims, 0, 0),
        pixel(&base_after.display_rgba8, dims, 0, 0)
    );
    assert_eq!(
        pixel(&out.display_rgba8, dims, 7, 0),
        pixel(&target_after.display_rgba8, dims, 7, 0)
    );
    assert_ne!(
        pixel(&out.display_rgba8, dims, 0, 0),
        pixel(&out.display_rgba8, dims, 7, 0)
    );
    // AI base is a developed image, not the ungraded original source view.
    assert_ne!(
        pixel(&out.display_rgba8, dims, 0, 0),
        pixel(&neutral_after.display_rgba8, dims, 0, 0)
    );
    // Histogram still counts only the current effective graded output.
    assert_eq!(out.histogram, target_after.histogram);
    assert_ne!(out.histogram, base_after.histogram);
    Ok(())
}

#[test]
fn original_baseline_remains_ungraded_even_when_ai_base_is_supplied()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let pipeline = DevelopPipeline::new(&ctx);
    let dims = ImageDimensions::new(8, 4);
    let source = uniform_source(dims, 0.2);
    let base = EditParams {
        exposure: -1.0,
        ..EditParams::neutral()
    };
    let target = EditParams {
        exposure: 1.0,
        ..EditParams::neutral()
    };
    let original_view = DisplayOptions {
        compare_mode: CompareMode::Split,
        compare_baseline: CompareBaseline::Original,
        split_position: 0.5,
        ..DisplayOptions::default()
    };
    let out = render_headless_with_baseline(
        &ctx,
        &pipeline,
        dims,
        &source,
        &target,
        Some(&base),
        original_view,
    )?;
    let neutral_after =
        render_headless_full(&ctx, &pipeline, dims, &source, &EditParams::neutral())?;
    assert_eq!(
        pixel(&out.display_rgba8, dims, 0, 0),
        pixel(&neutral_after.display_rgba8, dims, 0, 0)
    );

    let before_ai = DisplayOptions {
        compare_mode: CompareMode::Before,
        compare_baseline: CompareBaseline::AiBase,
        ..DisplayOptions::default()
    };
    let before_base = render_headless_with_baseline(
        &ctx,
        &pipeline,
        dims,
        &source,
        &target,
        Some(&base),
        before_ai,
    )?;
    let base_after = render_headless_full(&ctx, &pipeline, dims, &source, &base)?;
    assert_eq!(
        pixel(&before_base.display_rgba8, dims, 4, 2),
        pixel(&base_after.display_rgba8, dims, 4, 2)
    );
    Ok(())
}

#[test]
fn viewport_session_caches_releases_and_degrades_ai_baseline()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let pipeline = Arc::new(DevelopPipeline::new(&ctx));
    let dims = ImageDimensions::new(8, 4);
    let source = uniform_source(dims, 0.2);
    let mut session = ViewportSession::new(ctx.clone(), pipeline.clone(), dims, &source)?;
    let base = EditParams {
        exposure: -1.0,
        ..EditParams::neutral()
    };
    let target = EditParams {
        exposure: 1.0,
        ..EditParams::neutral()
    };
    let split_ai = DisplayOptions {
        compare_mode: CompareMode::Split,
        compare_baseline: CompareBaseline::AiBase,
        split_position: 0.5,
        ..DisplayOptions::default()
    };
    let frame = session.render_frame_with_baseline(&target, Some(&base), split_ai);
    assert!(!frame.ai_baseline_fallback);
    assert!(session.ai_baseline_is_cached());

    // Strength change: same base -> cache hit (no baseline re-development).
    let weaker = EditParams {
        exposure: 0.2,
        ..EditParams::neutral()
    };
    let frame = session.render_frame_with_baseline(&weaker, Some(&base), split_ai);
    assert!(!frame.ai_baseline_fallback);
    assert!(session.ai_baseline_is_cached());

    // Split drag: still cached.
    let dragged = DisplayOptions {
        split_position: 0.3,
        ..split_ai
    };
    let frame = session.render_frame_with_baseline(&weaker, Some(&base), dragged);
    assert!(!frame.ai_baseline_fallback);
    assert!(session.ai_baseline_is_cached());

    // Leaving AI split releases the full-size baseline texture.
    let frame = session.render_frame_with_baseline(&weaker, Some(&base), DisplayOptions::default());
    assert!(!frame.ai_baseline_fallback);
    assert!(!session.ai_baseline_is_cached());

    // Original baseline does not allocate the AI texture.
    let original_split = DisplayOptions {
        compare_baseline: CompareBaseline::Original,
        ..split_ai
    };
    let _ = session.render_frame_with_baseline(&weaker, Some(&base), original_split);
    assert!(!session.ai_baseline_is_cached());

    // Allocation failure degrades gracefully with a flag and never samples the placeholder.
    let _ = session.render_frame_with_baseline(&weaker, Some(&base), split_ai);
    assert!(session.ai_baseline_is_cached());
    session.set_force_ai_baseline_failure_for_tests(true);
    let changed_base = EditParams {
        exposure: -0.5,
        ..EditParams::neutral()
    };
    let frame = session.render_frame_with_baseline(&target, Some(&changed_base), split_ai);
    assert!(frame.ai_baseline_fallback);
    assert!(!session.ai_baseline_is_cached());
    let fallback_bytes = readback_texture_2d(&ctx, &frame.preview_texture, dims, 4)?;
    let neutral = render_headless_full(&ctx, &pipeline, dims, &source, &EditParams::neutral())?;
    let target_after = render_headless_full(&ctx, &pipeline, dims, &source, &target)?;
    assert_eq!(
        pixel(&fallback_bytes, dims, 0, 2),
        pixel(&neutral.display_rgba8, dims, 0, 2),
        "fallback left side degrades to the original baseline"
    );
    assert_eq!(
        pixel(&fallback_bytes, dims, 7, 2),
        pixel(&target_after.display_rgba8, dims, 7, 2),
        "fallback still shows the current graded target on the right"
    );
    session.set_force_ai_baseline_failure_for_tests(false);
    let frame = session.render_frame_with_baseline(&target, Some(&changed_base), split_ai);
    assert!(!frame.ai_baseline_fallback);
    assert!(session.ai_baseline_is_cached());

    // Source replacement (re-decode / photo switch) drops the baseline cache.
    session.replace_source_image(dims, &source)?;
    assert!(!session.ai_baseline_is_cached());
    session.release_ai_baseline();
    assert!(!session.ai_baseline_is_cached());
    Ok(())
}
