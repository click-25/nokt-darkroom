use super::*;

fn base_mask(kind: f32, opacity: f32) -> MaskUniforms {
    MaskUniforms {
        header: [kind, 1.0, 0.0, opacity],
        geom_a: [0.0; 4],
        geom_b: [0.0, 1.0, 0.0, 0.0],
        adj_tone: [1.0, 1.0, 0.0, 0.0],
        adj_color: [1.0, 1.0, 1.0, 0.0],
        ..MaskUniforms::default()
    }
}

fn full_coverage_mask() -> MaskUniforms {
    let mut mask = base_mask(0.0, 1.0);
    mask.geom_a = [0.0; 4];
    mask
}

#[test]
fn disabled_and_transparent_masks_produce_zero_alpha() {
    let mut disabled = base_mask(0.0, 1.0);
    disabled.header[1] = 0.0;
    assert_eq!(eval_mask_alpha([0.5, 0.5], 0.5, &disabled, 1.0), 0.0);

    let transparent = base_mask(0.0, 0.0);
    assert_eq!(eval_mask_alpha([0.5, 0.5], 0.5, &transparent, 1.0), 0.0);

    let mut radial = base_mask(1.0, 1.0);
    radial.header[3] = 1e-6;
    assert_eq!(coverage([0.5, 0.5], 0.5, &radial, 1.0, [0.5; 3], &[]), 0.0);
}

#[test]
fn linear_gradient_covers_endpoints_smoothly_with_inversion_and_opacity() {
    let mut mask = base_mask(0.0, 1.0);
    mask.geom_a = [0.2, 0.0, 0.8, 0.0];

    let at_full = eval_mask_alpha([0.2, 0.5], 0.5, &mask, 1.0);
    let midpoint = eval_mask_alpha([0.5, 0.5], 0.5, &mask, 1.0);
    let at_zero = eval_mask_alpha([0.8, 0.5], 0.5, &mask, 1.0);
    let before = eval_mask_alpha([0.0, 0.5], 0.5, &mask, 1.0);
    let after = eval_mask_alpha([1.0, 0.5], 0.5, &mask, 1.0);
    assert!((at_full - 1.0).abs() < 1e-6);
    assert!((midpoint - 0.5).abs() < 1e-6);
    assert!(at_zero.abs() < 1e-6);
    assert!((before - 1.0).abs() < 1e-6);
    assert!(after.abs() < 1e-6);

    let mut previous = 1.0;
    for step in 0..=10 {
        let x = step as f32 / 10.0;
        let alpha = eval_mask_alpha([x, 0.5], 0.5, &mask, 1.0);
        assert!(alpha <= previous + 1e-6, "coverage must fall monotonically");
        previous = alpha;
    }

    let diagonal = {
        let mut m = base_mask(0.0, 1.0);
        m.geom_a = [0.0, 0.0, 1.0, 1.0];
        m
    };
    assert!((eval_mask_alpha([0.5, 0.5], 0.5, &diagonal, 1.0) - 0.5).abs() < 1e-6);

    let degenerate = eval_mask_alpha([0.9, 0.9], 0.5, &base_mask(0.0, 1.0), 1.0);
    assert_eq!(degenerate, 1.0);

    let mut inverted = mask;
    inverted.header[2] = 1.0;
    assert!((eval_mask_alpha([0.2, 0.5], 0.5, &inverted, 1.0)).abs() < 1e-6);
    assert!((eval_mask_alpha([0.8, 0.5], 0.5, &inverted, 1.0) - 1.0).abs() < 1e-6);

    let mut half_opacity = mask;
    half_opacity.header[3] = 0.5;
    assert!((eval_mask_alpha([0.2, 0.5], 0.5, &half_opacity, 1.0) - 0.5).abs() < 1e-6);
}

#[test]
fn radial_mask_feathers_edges_and_accounts_for_pixel_aspect() {
    let mut mask = base_mask(1.0, 1.0);
    mask.geom_a = [0.5, 0.5, 0.25, 0.25];
    mask.geom_b = [0.2, 1.0, 0.0, 0.0];

    assert!((eval_mask_alpha([0.5, 0.5], 0.5, &mask, 1.0) - 1.0).abs() < 1e-6);
    assert!((eval_mask_alpha([0.75, 0.5], 0.5, &mask, 1.0)).abs() < 1e-6);
    let shoulder = eval_mask_alpha([0.5 + 0.225, 0.5], 0.5, &mask, 1.0);
    assert!((shoulder - 0.5).abs() < 1e-5, "shoulder={shoulder}");

    let mut stretched = base_mask(1.0, 1.0);
    stretched.geom_a = [0.5, 0.5, 0.25, 0.10];
    stretched.geom_b = [0.1, 1.0, 0.0, 0.0];
    let horizontal = eval_mask_alpha([0.6, 0.5], 0.5, &stretched, 2.0);
    let vertical = eval_mask_alpha([0.5, 0.6], 0.5, &stretched, 2.0);
    assert!(horizontal > 0.0, "horizontal axis is within scaled radius");
    assert_eq!(vertical, 0.0, "vertical point lies outside ry boundary");
}

#[test]
fn luminance_range_respects_thresholds_open_bounds_and_inversion() {
    let mut mask = base_mask(2.0, 1.0);
    mask.geom_a = [0.0, 1.0, 0.0, 0.0];
    mask.geom_b = [0.2, 0.0, 0.0, 0.0];
    for luma in [0.0, 0.001, 0.18, 1.0, 20.0] {
        assert!((eval_mask_alpha([0.5, 0.5], luma, &mask, 1.0) - 1.0).abs() < 1e-6);
    }

    mask.geom_a = [0.3, 0.7, 0.0, 0.0];
    let inside = eval_mask_alpha([0.5, 0.5], 0.18, &mask, 1.0);
    let dark = eval_mask_alpha([0.5, 0.5], 0.001, &mask, 1.0);
    let bright = eval_mask_alpha([0.5, 0.5], 20.0, &mask, 1.0);
    assert!((inside - 1.0).abs() < 1e-6);
    assert_eq!(dark, 0.0);
    assert_eq!(bright, 0.0);

    let mut inverted = mask;
    inverted.header[2] = 1.0;
    assert!((eval_mask_alpha([0.5, 0.5], 0.001, &inverted, 1.0) - 1.0).abs() < 1e-6);
    assert!(eval_mask_alpha([0.5, 0.5], 0.18, &inverted, 1.0).abs() < 1e-6);

    let mut upper_only = mask;
    upper_only.geom_a = [0.0, 0.7, 0.0, 0.0];
    assert!((eval_mask_alpha([0.5, 0.5], 0.18, &upper_only, 1.0) - 1.0).abs() < 1e-6);
    assert_eq!(eval_mask_alpha([0.5, 0.5], 20.0, &upper_only, 1.0), 0.0);
}

#[test]
fn brush_segments_and_color_range_samples_measure_spatial_and_chromatic_distance() {
    let mut brush = base_mask(3.0, 1.0);
    brush.geom_a = [0.05, 1.0, 0.0, 0.0];
    brush.geom_b = [0.2, 0.0, 0.0, 0.0];
    let segments = [[0.25_f32, 0.5, 0.75, 0.5]];
    let on_stroke = coverage([0.5, 0.5], 0.5, &brush, 1.0, [0.5; 3], &segments);
    let off_stroke = coverage([0.5, 0.8], 0.5, &brush, 1.0, [0.5; 3], &segments);
    let no_strokes = coverage([0.5, 0.5], 0.5, &brush, 1.0, [0.5; 3], &[]);
    assert!((on_stroke - 1.0).abs() < 1e-6);
    assert_eq!(off_stroke, 0.0);
    assert_eq!(no_strokes, 0.0);

    let mut color = base_mask(4.0, 1.0);
    color.geom_a = [0.6, 0.2, 0.2, 0.15];
    color.geom_b[0] = 0.2;
    let sample = [0.6, 0.2, 0.2];
    let matching = coverage([0.5, 0.5], 0.5, &color, 1.0, sample, &[]);
    let close = coverage([0.5, 0.5], 0.5, &color, 1.0, [0.5, 0.3, 0.2], &[]);
    let far = coverage([0.5, 0.5], 0.5, &color, 1.0, [0.2, 0.2, 0.6], &[]);
    assert!((matching - 1.0).abs() < 1e-6);
    assert!(
        close > 0.0 && close < 1.0,
        "close color should feather: {close}"
    );
    assert_eq!(far, 0.0);

    let mut black_sample = base_mask(4.0, 1.0);
    black_sample.geom_a = [0.0, 0.0, 0.0, 1.0];
    let guarded = coverage([0.5, 0.5], 0.5, &black_sample, 1.0, [1.0, 0.0, 0.0], &[]);
    let guarded_black = coverage([0.5, 0.5], 0.5, &black_sample, 1.0, [0.0, 0.0, 0.0], &[]);
    assert_eq!(guarded, 0.0);
    assert_eq!(guarded_black, 0.0);
}

#[test]
fn per_stroke_brush_radii_evaluate_independently_on_one_layer() {
    let mut brush = base_mask(3.0, 1.0);
    brush.geom_a = [0.04, 2.0, 0.0, 0.0];
    brush.geom_b = [0.2, 0.0, 0.0, 0.0];
    let segments = [[0.2_f32, 0.5, 0.2, 0.5], [0.8_f32, 0.5, 0.8, 0.5]];
    let packed_radii = [[0.08_f32, 0.002, 0.0, 0.0]];

    // Wide stroke at x=0.2 still covers 0.04 away; fine stroke at x=0.8 does not.
    assert!(
        coverage_with_radii(
            [0.2, 0.54],
            0.5,
            &brush,
            1.0,
            [0.5; 3],
            &segments,
            &packed_radii
        ) > 0.9
    );
    assert!(
        coverage_with_radii(
            [0.8, 0.5],
            0.5,
            &brush,
            1.0,
            [0.5; 3],
            &segments,
            &packed_radii
        ) > 0.9
    );
    assert_eq!(
        coverage_with_radii(
            [0.8, 0.505],
            0.5,
            &brush,
            1.0,
            [0.5; 3],
            &segments,
            &packed_radii
        ),
        0.0
    );
}

#[test]
fn fine_brush_and_radial_radii_below_one_percent_remain_localized() {
    let mut fine_radial = base_mask(1.0, 1.0);
    fine_radial.geom_a = [0.5, 0.5, 0.003, 0.003];
    fine_radial.geom_b = [0.2, 1.0, 0.0, 0.0];
    assert!(
        (eval_mask_alpha([0.5, 0.5], 0.5, &fine_radial, 1.5) - 1.0).abs() < 1e-6,
        "center of 0.3% radial mask must be fully covered"
    );
    assert_eq!(
        eval_mask_alpha([0.5, 0.505], 0.5, &fine_radial, 1.5),
        0.0,
        "0.5% offset must lie outside a 0.3% radial mask (no 1% clamp)"
    );

    let mut fine_brush = base_mask(3.0, 1.0);
    fine_brush.geom_a = [0.0005, 1.0, 0.0, 0.0];
    fine_brush.geom_b = [0.2, 0.0, 0.0, 0.0];
    let dab = [[0.5_f32, 0.5, 0.5, 0.5]];
    assert!((coverage([0.5, 0.5], 0.5, &fine_brush, 1.5, [0.5; 3], &dab) - 1.0).abs() < 1e-6);
    assert_eq!(
        coverage([0.5, 0.501], 0.5, &fine_brush, 1.5, [0.5; 3], &dab),
        0.0
    );
}

#[test]
fn local_mask_adjustments_balance_shadows_exposure_contrast_and_saturation() {
    let uv = [0.5, 0.5];
    let full = full_coverage_mask();
    let rgb = [0.1, 0.2, 0.3];

    let mut exposure = full;
    exposure.adj_tone[0] = 2.0;
    let empty = BrushStrokes::default();
    let boosted = apply_local_mask_layer(rgb, uv, &exposure, 1.0, rgb, empty, false);
    assert!((boosted[0] - 0.2).abs() < 1e-6);
    assert!((boosted[1] - 0.4).abs() < 1e-6);
    assert!((boosted[2] - 0.6).abs() < 1e-6);

    let mut shadow = full;
    shadow.adj_tone[3] = 0.5;
    let lifted_dark = apply_local_mask_layer([0.02; 3], uv, &shadow, 1.0, [0.02; 3], empty, false);
    let lifted_bright = apply_local_mask_layer([0.8; 3], uv, &shadow, 1.0, [0.8; 3], empty, false);
    assert!(lifted_dark[0] > 0.02 * 1.4);
    assert!((lifted_bright[0] - 0.8).abs() < 1e-5);

    let mut recover = full;
    recover.adj_tone[2] = -0.5;
    let tamed_bright = apply_local_mask_layer([0.8; 3], uv, &recover, 1.0, [0.8; 3], empty, false);
    let tamed_dark = apply_local_mask_layer([0.02; 3], uv, &recover, 1.0, [0.02; 3], empty, false);
    assert!(tamed_bright[0] < 0.8 * 0.8);
    assert!((tamed_dark[0] - 0.02).abs() < 1e-5);

    let mut contrast = full;
    contrast.adj_tone[1] = 2.0;
    let non_wide =
        apply_local_mask_layer([-0.2, 0.2, 0.2], uv, &contrast, 1.0, [0.2; 3], empty, false);
    let wide = apply_local_mask_layer([-0.2, 0.2, 0.2], uv, &contrast, 1.0, [0.2; 3], empty, true);
    assert_eq!(non_wide[0], 0.0);
    assert!(
        wide[0] < 0.0,
        "wide HDR calibration keeps negative unclipped values"
    );
    assert!(non_wide[1] > 0.2);

    let mut desaturate = full;
    desaturate.adj_color[3] = -1.0;
    let gray = apply_local_mask_layer(
        [0.6, 0.2, 0.1],
        uv,
        &desaturate,
        1.0,
        [0.3; 3],
        empty,
        false,
    );
    assert!((gray[0] - gray[1]).abs() < 1e-6);
    assert!((gray[1] - gray[2]).abs() < 1e-6);
    assert!((gray[0] - linear_luma([0.6, 0.2, 0.1])).abs() < 1e-6);

    let mut hidden = full;
    hidden.header[1] = 0.0;
    hidden.adj_tone[0] = 8.0;
    let untouched = apply_local_mask_layer(rgb, uv, &hidden, 1.0, rgb, empty, false);
    assert_eq!(untouched, rgb);
}
