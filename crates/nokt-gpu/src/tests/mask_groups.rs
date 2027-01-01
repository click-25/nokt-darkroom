use super::*;
use nokt_types::{MAX_BRUSH_STROKES, MaskOperation, SemanticMask};

fn group() -> EditParams {
    let mut base = MaskLayer::new_default(1, MaskKind::Semantic);
    base.semantic = SemanticMask::new(3, 1, vec![255, 100, 0]);
    base.adjustments.exposure = 0.8;
    base.adjustments.whites = 40.;
    base.adjustments.blacks = 20.;
    base.adjustments.hue_shift = -27.;
    base.adjustments.dehaze = 6.;
    let mut paint = MaskLayer::new_default(2, MaskKind::Brush);
    paint.operation = MaskOperation::Add;
    paint.strokes = vec![[0.01; 4]; MAX_BRUSH_STROKES - 3];
    paint.strokes.extend([
        [0.6, 0.5, 1., 0.5],
        [0.8, 0.3, 0.8, 0.7],
        [0.8, 0.5, 0.8, 0.5],
    ]);
    paint.stroke_radii = vec![0.12; MAX_BRUSH_STROKES];
    paint.stroke_radii[MAX_BRUSH_STROKES - 1] = 0.04;
    paint.erased = vec![false; MAX_BRUSH_STROKES - 1];
    paint.erased[MAX_BRUSH_STROKES - 2] = true;
    paint.adjustments.exposure = -2.;
    let mut cut = MaskLayer::new_default(3, MaskKind::RadialGradient);
    cut.operation = MaskOperation::Subtract;
    let mut limit = MaskLayer::new_default(4, MaskKind::Semantic);
    limit.semantic = SemanticMask::new(1, 2, vec![255, 0]);
    limit.operation = MaskOperation::Intersect;
    EditParams {
        masks: vec![base, paint, cut, limit],
        ..Default::default()
    }
}

#[test]
fn packed_group_matches_cpu_overlay_and_export_after_growth()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let pipeline = Arc::new(DevelopPipeline::new(&ctx));
    let dims = ImageDimensions::new(33, 17);
    let rgb = [0.125, 0.1875, 0.25];
    let input = generate_solid_linear_chart(dims, rgb);
    let params = group();
    let u = DevelopUniforms::from_edit_params_with_aspect(&params, 33. / 17.);
    let clean = render_headless_full(&ctx, &pipeline, dims, &input, &params)?;
    for (idx, px) in clean.linear_f16.iter().enumerate() {
        let uv = [
            ((idx % 33) as f32 + 0.5) / 33.,
            ((idx / 33) as f32 + 0.5) / 17.,
        ];
        for (expected, actual) in evaluate_develop_linear_at_uv(rgb, uv, &u).iter().zip(px) {
            assert!(
                (expected - actual.to_f32()).abs() < 0.001,
                "{uv:?} {expected} != {actual}"
            );
        }
    }
    let overlay = render_headless_with_options(
        &ctx,
        &pipeline,
        dims,
        &input,
        &params,
        DisplayOptions {
            active_mask_index: Some(1),
            mask_overlay: MaskOverlayMode::RubyOverlay,
            ..Default::default()
        },
    )?;
    assert_eq!(overlay.linear_f16, clean.linear_f16);
    assert_eq!(overlay.histogram, clean.histogram);
    assert_ne!(overlay.display_rgba8, clean.display_rgba8);
    let red = |x: usize, y: usize| overlay.display_rgba8[(x + 33usize * y) * 4];
    assert!(red(2, 2) > red(2, 16));
    assert!(red(26, 8) > red(26, 7));
    assert_eq!(red(16, 8), red(2, 16));
    let mut viewport = ViewportSession::new(ctx.clone(), pipeline.clone(), dims, &input)?;
    let frame = viewport.render_frame(&params, Default::default());
    let preview = readback_texture_2d(&ctx, &frame.preview_texture, dims, 4)?;
    assert_eq!(
        preview,
        export_rgba(&ctx, &pipeline, dims, &input, &params)?
    );

    let mut full = MaskLayer::new_default(1, MaskKind::Semantic);
    full.semantic = SemanticMask::new(1, 1, vec![255]);
    full.adjustments.texture = 50.;
    full.adjustments.clarity = -25.;
    full.adjustments.dehaze = 15.;
    let spatial = EditParams {
        masks: vec![full],
        ..Default::default()
    };
    let mut global = EditParams::default();
    global.detail.texture = 50.;
    global.detail.clarity = -25.;
    global.detail.dehaze = 15.;
    let input = generate_studio_test_chart(dims);
    let local = render_headless_full(&ctx, &pipeline, dims, &input, &spatial)?;
    let reference = render_headless_full(&ctx, &pipeline, dims, &input, &global)?;
    for (a, b) in local.linear_f16.iter().zip(&reference.linear_f16) {
        for (x, y) in a.iter().zip(b) {
            assert!((x.to_f32() - y.to_f32()).abs() < 0.002, "{a:?} vs {b:?}");
        }
    }
    Ok(())
}
