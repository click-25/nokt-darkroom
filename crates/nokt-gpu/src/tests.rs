use std::sync::Arc;

use nokt_color::{
    CurvePreset, DevelopUniforms, evaluate_develop_linear, evaluate_develop_linear_at_uv,
    linear_to_srgb,
};
use nokt_types::{CompareMode, HslChannel, MaskKind, MaskLayer, SplitToningParams};

use super::*;

#[test]
fn monitor_and_wide_export_are_independent() -> Result<(), Box<dyn std::error::Error>> {
    use nokt_color::display::{Monitor, display_p3, display_p3_icc};
    let ctx = GpuContext::new_headless()?;
    let pipeline = Arc::new(DevelopPipeline::new(&ctx));
    let dims = ImageDimensions::new(3, 2);
    let input = generate_solid_linear_chart(dims, [1., 0., 0.]);
    let p = EditParams::neutral();
    let mut session = ViewportSession::new(ctx.clone(), pipeline.clone(), dims, &input)?;
    let monitor = Arc::new(Monitor::parse(&display_p3_icc()?)?);
    session.set_monitor(Some(monitor.clone()));
    session.replace_source_image(dims, &input)?;
    for mode in [CompareMode::After, CompareMode::Before] {
        let frame = session.render_frame(
            &p,
            DisplayOptions {
                compare_mode: mode,
                ..Default::default()
            },
        );
        let bytes = readback_texture_2d(&ctx, &frame.preview_texture, dims, 4)?;
        for (actual, expected) in bytes.iter().zip(monitor.encode([1., 0., 0.])) {
            assert!((*actual as f32 - expected * 255.).abs() < 1.1);
        }
    }
    // The proof cube and the monitor matrix use independent paths and both bypass export.
    let proof =
        Arc::new(Monitor::compose(None, Some(&display_p3_icc()?), false)?.ok_or("proof missing")?);
    session.set_monitor(Some(proof.clone()));
    let frame = session.render_frame(&p, Default::default());
    let preview = readback_texture_2d(&ctx, &frame.preview_texture, dims, 4)?;
    for (actual, expected) in preview.iter().zip(proof.encode([1., 0., 0.])) {
        assert!((*actual as f32 - expected * 255.).abs() < 1.1);
    }
    let srgb = export_rgba(&ctx, &pipeline, dims, &input, &p)?;
    assert_eq!(srgb[..3], [255, 0, 0]);
    session.set_monitor(None);
    let frame = session.render_frame(&p, Default::default());
    assert_eq!(
        readback_texture_2d(&ctx, &frame.preview_texture, dims, 4)?,
        srgb
    );
    let mut wide = p;
    wide.calibration = nokt_types::CameraCalibration::Reconstruct;
    let input = generate_solid_linear_chart(dims, [1.1, -0.025, 0.]);
    let p3 = export_pixels(
        &ctx,
        &pipeline,
        dims,
        &input,
        &wide,
        nokt_types::OutputDepth::DisplayP3_16,
    )?;
    let rgb = input[0].map(f16::to_f32);
    let expected = display_p3([rgb[0], rgb[1], rgb[2]]).map(linear_to_srgb);
    for (actual, v) in p3.as_chunks::<2>().0.iter().zip(expected) {
        let n = u16::from_ne_bytes([actual[0], actual[1]]);
        assert!((n as f32 - v * 65535.).abs() < 5., "{n} {v}");
    }
    Ok(())
}

#[test]
fn spatial_filters_match_reference_and_export() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let pipeline = DevelopPipeline::new(&ctx);
    let dims = ImageDimensions::new(129, 9);
    let mut input = generate_solid_linear_chart(dims, [0.2; 3]);
    let center = 4 * 129 + 64;
    input[center] = [0.26, 0.22, 0.19, 1.].map(f16::from_f32);
    input[4 * 129 + 2] = [0.65, 0.35, 0.45, 1.].map(f16::from_f32);
    let p = EditParams {
        detail: nokt_types::Detail {
            luma_noise: 70.,
            color_noise: 85.,
            amount: 80.,
            radius: 1.6,
            detail: 55.,
            masking: 70.,
            clarity: 35.,
            texture: -20.,
            dehaze: 40.,
        },
        geometry: nokt_types::Geometry {
            lens: [0., 0., 0., 1.],
            lens_tca: [[0.0005, 0., -0.00001], [-0.0003, 0., 0.00001]],
            lens_falloff: [-0.48, 0.2, -0.05],
            ..Default::default()
        },
        optics: nokt_types::Optics {
            red: -25.,
            blue: 20.,
            falloff: 1.5,
        },
        ..Default::default()
    };
    let u = DevelopUniforms::from_edit_params(&p);
    let frame = render_headless_full(&ctx, &pipeline, dims, &input, &p)?;
    for i in [0, 128, 4 * 129 + 2, 4 * 129 + 3, center, center + 1] {
        let expected = nokt_color::detail::filter_at(
            &u,
            [129, 9],
            [(i % 129) as i32, (i / 129) as i32],
            |[x, y]| input[(y * 129 + x) as usize].map(f16::to_f32),
        );
        for (v, t) in frame.linear_f16[i].into_iter().zip(expected) {
            // Both the optical intermediate and the final target are RGBA16F.
            // Compare adjacent half values for this positive chart: above 2.0
            // even one step (1/512) exceeds the old fixed absolute tolerance.
            let rounded = f16::from_f32(t);
            let steps = v.to_bits().abs_diff(rounded.to_bits());
            assert!(
                v.is_finite() && rounded.is_finite() && steps <= 1,
                "pixel {i}: GPU {v}, CPU {t} (rounded {rounded}), {steps} half steps"
            );
        }
    }
    assert_eq!(
        frame.display_rgba8,
        export_rgba(&ctx, &pipeline, dims, &input, &p)?
    );
    let neutral = render_headless_full(&ctx, &pipeline, dims, &input, &EditParams::neutral())?;
    let fast = render_headless_with_options(
        &ctx,
        &pipeline,
        dims,
        &input,
        &p,
        DisplayOptions {
            embedded_preview: true,
            ..Default::default()
        },
    )?;
    assert_eq!(fast.linear_f16, neutral.linear_f16);
    assert_ne!(frame.linear_f16, neutral.linear_f16);
    Ok(())
}

#[test]
fn tiff_precision_and_quarter_turn() -> Result<(), Box<dyn std::error::Error>> {
    use nokt_types::OutputDepth;
    let ctx = GpuContext::new_headless()?;
    let pipeline = DevelopPipeline::new(&ctx);
    let dims = ImageDimensions::new(3, 2);
    let mut params = EditParams::neutral();
    params.geometry.turns = 1;
    let input: Vec<_> = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6]
        .into_iter()
        .map(|v| [f16::from_f32(v); 4])
        .collect();
    for depth in [OutputDepth::Srgb16, OutputDepth::Linear16] {
        let data = export_pixels(&ctx, &pipeline, dims, &input, &params, depth)?;
        assert_eq!(data.len(), 48);
        for (px, i) in data.as_chunks::<8>().0.iter().zip([3, 0, 4, 1, 5, 2]) {
            let actual = u16::from_ne_bytes([px[0], px[1]]);
            let v = input[i][0].to_f32();
            let expected = if depth == OutputDepth::Linear16 {
                v
            } else {
                linear_to_srgb(v)
            };
            assert!((actual as f32 - expected * 65535.).abs() < 3.);
        }
    }
    Ok(())
}
#[test]
fn profiles_match_cpu_without_baking_into_the_scene() -> Result<(), Box<dyn std::error::Error>> {
    use nokt_color::rendering::render_display_linear;
    use nokt_types::{CameraCalibration, RawProfile};
    let ctx = GpuContext::new_headless()?;
    let pipeline = DevelopPipeline::new(&ctx);
    let dims = ImageDimensions::new(6, 1);
    let input = [
        [-0.08, 0.35, 0.04],
        [0.04, 0.1, 0.3],
        [0.25, 0.11, 0.05],
        [1.7, 1.2, 0.9],
        [0.; 3],
        [0.18; 3],
    ]
    .map(|[r, g, b]| [r, g, b, 1.].map(f16::from_f32));
    let mut params = EditParams {
        calibration: CameraCalibration::Adaptive,
        ..EditParams::neutral()
    };
    let baseline = render_headless_full(&ctx, &pipeline, dims, &input, &params)?;
    assert!(baseline.linear_f16[0][0].to_f32() < 0.);
    assert!(baseline.linear_f16[3][0].to_f32() > 1.);
    let camera = nokt_types::CameraMatch {
        tone: std::array::from_fn(|i| {
            let v = 2_f32.powf(i as f32 * 0.5 - 10.);
            v / (1. + v)
        }),
        chroma: [[1.2, 0.1, 0.02], [-0.1, 1.1, -0.03]],
    };
    params.camera_match = Some(camera);
    for profile in RawProfile::ALL {
        params.profile = profile;
        let out = render_headless_full(&ctx, &pipeline, dims, &input, &params)?;
        assert_eq!(out.linear_f16, baseline.linear_f16);
        assert_eq!(out.histogram, baseline.histogram);
        for (px, bytes) in out
            .linear_f16
            .iter()
            .zip(out.display_rgba8.as_chunks::<4>().0)
        {
            let [r, g, b, _] = px.map(f16::to_f32);
            let expected = if profile == RawProfile::Camera {
                nokt_color::camera_match::render([r, g, b], &camera)
            } else {
                render_display_linear([r, g, b], profile)
            };
            for (v, actual) in expected.into_iter().zip(bytes) {
                assert!(
                    (linear_to_srgb(v) * 255. - f32::from(*actual)).abs() < 1.5,
                    "{profile:?} {px:?} {bytes:?}"
                );
            }
        }
    }
    let fast = render_headless_with_options(
        &ctx,
        &pipeline,
        dims,
        &input,
        &params,
        DisplayOptions {
            embedded_preview: true,
            ..Default::default()
        },
    )?;
    assert_eq!(fast.display_rgba8, baseline.display_rgba8);
    params.contrast = 13.;
    params.saturation = 25.;
    params.tone_curve = CurvePreset::MediumContrast.params();
    params.hsl.bands[0].hue = 19.;
    let out = render_headless_full(&ctx, &pipeline, dims, &input, &params)?;
    for (src, px) in input.iter().zip(out.linear_f16) {
        let [r, g, b, _] = src.map(f16::to_f32);
        let expected =
            evaluate_develop_linear([r, g, b], &DevelopUniforms::from_edit_params(&params));
        for (v, actual) in expected.into_iter().zip(px) {
            assert!(
                (v - actual.to_f32()).abs() < 0.005,
                "{src:?}: {px:?} vs {expected:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn headless_neutral_matches_cpu_reference_and_exact_histogram_count()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let pipeline = DevelopPipeline::new(&ctx);
    let dims = ImageDimensions::new(64, 48);
    let input = generate_solid_linear_chart(dims, [0.18, 0.30, 0.55]);

    let out = render_headless_full(&ctx, &pipeline, dims, &input, &EditParams::neutral())?;
    assert_eq!(
        export_rgba(&ctx, &pipeline, dims, &input, &EditParams::neutral())?,
        out.display_rgba8
    );
    assert_eq!(out.linear_f16.len(), dims.pixel_count());
    assert_eq!(out.display_rgba8.len(), dims.pixel_count() * 4);
    assert_eq!(
        out.histogram_rgba8.len(),
        HISTOGRAM_TEXTURE_DIMENSIONS.pixel_count() * 4
    );
    assert_eq!(
        out.curve_rgba8.len(),
        CURVE_TEXTURE_DIMENSIONS.pixel_count() * 4
    );

    let first = out.linear_f16[0];
    assert!((first[0].to_f32() - 0.18).abs() < 2e-3);
    assert!((first[1].to_f32() - 0.30).abs() < 2e-3);
    assert!((first[2].to_f32() - 0.55).abs() < 2e-3);
    assert!((first[3].to_f32() - 1.0).abs() < 2e-3);

    let expected_r = (linear_to_srgb(0.18) * 255.0).round() as i32;
    let expected_g = (linear_to_srgb(0.30) * 255.0).round() as i32;
    let expected_b = (linear_to_srgb(0.55) * 255.0).round() as i32;
    assert!((i32::from(out.display_rgba8[0]) - expected_r).abs() <= 1);
    assert!((i32::from(out.display_rgba8[1]) - expected_g).abs() <= 1);
    assert!((i32::from(out.display_rgba8[2]) - expected_b).abs() <= 1);
    assert_eq!(out.display_rgba8[3], 255);

    let expected_total = dims.width * dims.height;
    assert_eq!(out.histogram.red.iter().sum::<u32>(), expected_total);
    assert_eq!(out.histogram.green.iter().sum::<u32>(), expected_total);
    assert_eq!(out.histogram.blue.iter().sum::<u32>(), expected_total);
    assert_eq!(out.histogram.luma.iter().sum::<u32>(), expected_total);

    let bright_curve_pixels = out
        .curve_rgba8
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[0] > 180 && px[1] > 180 && px[2] > 180)
        .count();
    assert!(bright_curve_pixels > 100);
    Ok(())
}

#[test]
fn headless_full_9_stage_grading_matches_cpu_reference() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let pipeline = DevelopPipeline::new(&ctx);
    let dims = ImageDimensions::new(32, 32);
    let src_rgb = [0.42_f32, 0.22, 0.14];
    let input = generate_solid_linear_chart(dims, src_rgb);

    let mut rad = MaskLayer::new_default(1, MaskKind::RadialGradient);
    rad.center_x = 0.5;
    rad.center_y = 0.5;
    rad.radius_x = 0.35;
    rad.radius_y = 0.35;
    rad.adjustments.exposure = 0.6;
    rad.adjustments.saturation = 20.0;

    let mut params = EditParams {
        exposure: 0.45,
        temperature: 6600.0,
        tint: -12.0,
        contrast: 22.0,
        highlights: -35.0,
        shadows: 40.0,
        whites: 15.0,
        blacks: -10.0,
        vibrance: 30.0,
        saturation: 12.0,
        monochrome: false,
        tone_curve: CurvePreset::MediumContrast.params(),
        split_toning: SplitToningParams {
            shadows_hue: 215.0,
            shadows_saturation: 28.0,
            midtones_hue: 155.0,
            midtones_saturation: 30.0,
            highlights_hue: 42.0,
            highlights_saturation: 24.0,
            shadows_luminance: -12.0,
            midtones_luminance: 8.0,
            highlights_luminance: 10.0,
            balance: -15.0,
        },
        vignette: -45.0,
        masks: vec![rad],
        ..EditParams::neutral()
    };
    params.hsl.get_mut(HslChannel::Orange).hue = 18.0;
    params.hsl.get_mut(HslChannel::Orange).saturation = 25.0;
    params.hsl.get_mut(HslChannel::Orange).luminance = 15.0;

    let uniforms = DevelopUniforms::from_edit_params(&params);
    let out = render_headless_full(&ctx, &pipeline, dims, &input, &params)?;

    for (px_x, px_y) in [(16_u32, 16_u32), (0_u32, 0_u32)] {
        let uv = [
            (px_x as f32 + 0.5) / dims.width as f32,
            (px_y as f32 + 0.5) / dims.height as f32,
        ];
        let expected = evaluate_develop_linear_at_uv(src_rgb, uv, &uniforms);
        let gpu_px = out.linear_f16[(px_y * dims.width + px_x) as usize];
        for c in 0..3 {
            assert!(
                (gpu_px[c].to_f32() - expected[c]).abs() < 6e-3,
                "pixel ({px_x},{px_y}) ch {c} mismatch: gpu={} cpu={}",
                gpu_px[c].to_f32(),
                expected[c]
            );
        }
    }
    Ok(())
}

#[test]
fn headless_local_masks_match_cpu_and_ruby_overlay_does_not_pollute_linear_buffer()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let pipeline = DevelopPipeline::new(&ctx);
    let dims = ImageDimensions::new(32, 20);
    let src_rgb = [0.36_f32, 0.36, 0.36];
    let input = generate_solid_linear_chart(dims, src_rgb);

    let mut grad = MaskLayer::new_default(1, MaskKind::LinearGradient);
    grad.start_y = 0.15;
    grad.end_y = 0.85;
    grad.adjustments.exposure = -1.0;
    grad.adjustments.temp_shift = -40.0;

    let mut rot_radial = MaskLayer::new_default(2, MaskKind::RadialGradient);
    rot_radial.center_x = 0.55;
    rot_radial.center_y = 0.50;
    rot_radial.radius_x = 0.28;
    rot_radial.radius_y = 0.14;
    rot_radial.rotation = 38.0;
    rot_radial.feather = 35.0;
    rot_radial.adjustments.exposure = 0.85;

    let params = EditParams {
        masks: {
            let mut padding = MaskLayer::new_default(3, MaskKind::Brush);
            padding.enabled = false;
            let mut layers = vec![padding; nokt_types::MAX_MASKS - 2];
            layers.extend([grad, rot_radial]);
            layers
        },
        ..EditParams::neutral()
    };
    let aspect = dims.width as f32 / dims.height as f32;
    let uniforms = DevelopUniforms::from_edit_params_with_aspect(&params, aspect);

    let out_clean = render_headless_full(&ctx, &pipeline, dims, &input, &params)?;
    let out_overlay = render_headless_with_options(
        &ctx,
        &pipeline,
        dims,
        &input,
        &params,
        DisplayOptions {
            active_mask_index: Some(nokt_types::MAX_MASKS - 2),
            mask_overlay: MaskOverlayMode::RubyOverlay,
            ..DisplayOptions::default()
        },
    )?;

    for (px_x, px_y) in [
        (16_u32, 2_u32),
        (16_u32, 18_u32),
        (22_u32, 13_u32),
        (10_u32, 8_u32),
    ] {
        let uv = [
            (px_x as f32 + 0.5) / dims.width as f32,
            (px_y as f32 + 0.5) / dims.height as f32,
        ];
        let expected = evaluate_develop_linear_at_uv(src_rgb, uv, &uniforms);
        let idx = (px_y * dims.width + px_x) as usize;
        let gpu_px = out_clean.linear_f16[idx];
        for c in 0..3 {
            assert!(
                (gpu_px[c].to_f32() - expected[c]).abs() < 6e-3,
                "mask pixel ({px_x},{px_y}) ch {c} mismatch: gpu={} cpu={}",
                gpu_px[c].to_f32(),
                expected[c]
            );
        }
        assert_eq!(out_clean.linear_f16[idx], out_overlay.linear_f16[idx]);
    }

    let top_disp = (2 * dims.width + 16) as usize * 4;
    assert!(
        out_overlay.display_rgba8[top_disp] > out_clean.display_rgba8[top_disp] + 25,
        "top masked region should show ruby overlay tint"
    );
    assert_eq!(out_clean.histogram, out_overlay.histogram);
    Ok(())
}

#[test]
fn headless_bw_split_toning_and_before_after_split_divider()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let pipeline = DevelopPipeline::new(&ctx);
    let dims = ImageDimensions::new(32, 16);
    let input = generate_solid_linear_chart(dims, [0.40, 0.15, 0.10]);

    let params = EditParams {
        monochrome: true,
        ..EditParams::neutral()
    };
    let out = render_headless_with_options(
        &ctx,
        &pipeline,
        dims,
        &input,
        &params,
        DisplayOptions {
            compare_mode: CompareMode::Split,
            split_position: 0.5,
            ..DisplayOptions::default()
        },
    )?;

    let left_idx = (8 * dims.width + 4) as usize * 4;
    assert!(out.display_rgba8[left_idx] > out.display_rgba8[left_idx + 2] + 40);

    let right_idx = (8 * dims.width + 26) as usize * 4;
    assert!(
        (i32::from(out.display_rgba8[right_idx]) - i32::from(out.display_rgba8[right_idx + 2]))
            .abs()
            <= 1
    );
    Ok(())
}

#[test]
fn headless_hdr_16bit_headroom_preserves_values_above_one() -> Result<(), Box<dyn std::error::Error>>
{
    let ctx = GpuContext::new_headless()?;
    let pipeline = DevelopPipeline::new(&ctx);
    let dims = ImageDimensions::new(16, 16);
    let input = generate_solid_linear_chart(dims, [2.4, 1.8, 1.2]);

    let params = EditParams {
        exposure: -2.0,
        ..EditParams::neutral()
    };
    let out = render_headless_full(&ctx, &pipeline, dims, &input, &params)?;
    let px = out.linear_f16[0];
    assert!((px[0].to_f32() - 0.60).abs() < 5e-3);
    assert!((px[1].to_f32() - 0.45).abs() < 5e-3);
    assert!((px[2].to_f32() - 0.30).abs() < 5e-3);
    Ok(())
}

#[test]
fn shared_immutable_pipeline_isolates_independent_sessions()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let shared_pipeline = Arc::new(DevelopPipeline::new(&ctx));
    let dims = ImageDimensions::new(16, 16);
    let input = generate_solid_linear_chart(dims, [0.20, 0.20, 0.20]);

    let mut session_a =
        ViewportSession::new(ctx.clone(), Arc::clone(&shared_pipeline), dims, &input)?;
    let mut session_b =
        ViewportSession::new(ctx.clone(), Arc::clone(&shared_pipeline), dims, &input)?;

    let frame_a = session_a.render_frame(&EditParams::neutral(), DisplayOptions::default());
    let frame_b = session_b.render_frame(
        &EditParams {
            exposure: 2.0,
            ..EditParams::neutral()
        },
        DisplayOptions {
            compare_mode: CompareMode::Split,
            ..DisplayOptions::default()
        },
    );

    assert_eq!(frame_a.preview_texture.width(), 16);
    assert_eq!(frame_b.preview_texture.width(), 16);
    assert_eq!(
        frame_a.histogram_texture.width(),
        HISTOGRAM_TEXTURE_DIMENSIONS.width
    );
    assert_eq!(
        frame_a.curve_texture.width(),
        CURVE_TEXTURE_DIMENSIONS.width
    );

    let uniforms = DevelopUniforms::from_edit_params(&EditParams::neutral());
    let expected = evaluate_develop_linear([0.20, 0.20, 0.20], &uniforms);
    assert!((expected[0] - 0.20).abs() < 1e-5);
    Ok(())
}

#[test]
fn custom_master_curve_matches_cpu_reference() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let pipeline = DevelopPipeline::new(&ctx);
    let dims = ImageDimensions::new(16, 16);
    let input = generate_solid_linear_chart(dims, [0.18, 0.18, 0.18]);
    let params = EditParams {
        master_curve: vec![[0.0, 0.0], [0.3, 0.18], [0.6, 0.72], [1.0, 1.0]],
        ..EditParams::neutral()
    };
    let uniforms = DevelopUniforms::from_edit_params(&params);
    let out = render_headless_full(&ctx, &pipeline, dims, &input, &params)?;
    let expected = evaluate_develop_linear([0.18, 0.18, 0.18], &uniforms);
    for (actual, target) in out.linear_f16[0].into_iter().zip(expected) {
        assert!((actual.to_f32() - target).abs() < 4e-3);
    }
    Ok(())
}

#[test]
fn cube_lut_applies_at_full_or_partial_strength() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let pipeline = DevelopPipeline::new(&ctx);
    let dims = ImageDimensions::new(2, 2);
    let input = generate_solid_linear_chart(dims, [0.2, 0.5, 0.8]);
    let mut cube = String::from("LUT_3D_SIZE 2\n");
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                cube.push_str(&format!("{b} {g} {r}\n"));
            }
        }
    }
    let lut = nokt_color::lut::parse_cube(&cube)?;
    let params = EditParams::neutral();
    let plain = export_pixels(
        &ctx,
        &pipeline,
        dims,
        &input,
        &params,
        nokt_types::OutputDepth::Display8,
    )?;
    let mapped = export_pixels_with_lut(
        &ctx,
        &pipeline,
        dims,
        &input,
        &params,
        nokt_types::OutputDepth::Display8,
        Some(&lut),
    )?;
    let expected = [
        linear_to_srgb(0.8),
        linear_to_srgb(0.5),
        linear_to_srgb(0.2),
    ];
    for (ch, want) in expected.into_iter().enumerate() {
        assert!((f32::from(mapped[ch]) - want * 255.).abs() < 2.);
        assert!((f32::from(plain[ch]) - f32::from(mapped[2 - ch])).abs() < 2.);
    }
    let mut partial = params;
    partial.lut_intensity = 50.0;
    let half = export_pixels_with_lut(
        &ctx,
        &pipeline,
        dims,
        &input,
        &partial,
        nokt_types::OutputDepth::Display8,
        Some(&lut),
    )?;
    for ch in 0..3 {
        if plain[ch] == mapped[ch] {
            assert_eq!(half[ch], plain[ch]);
        } else {
            let low = plain[ch].min(mapped[ch]);
            let high = plain[ch].max(mapped[ch]);
            assert!(half[ch] >= low && half[ch] <= high);
        }
    }
    Ok(())
}

#[test]
fn clipping_warnings_mark_highlight_and_shadow_clipping() -> Result<(), Box<dyn std::error::Error>>
{
    let ctx = GpuContext::new_headless()?;
    let pipeline = DevelopPipeline::new(&ctx);
    let dims = ImageDimensions::new(2, 2);
    let options = DisplayOptions {
        clipping_warnings: true,
        ..DisplayOptions::default()
    };
    let highlight = render_headless_with_options(
        &ctx,
        &pipeline,
        dims,
        &generate_solid_linear_chart(dims, [2.0, 2.0, 2.0]),
        &EditParams::neutral(),
        options,
    )?;
    assert!((f32::from(highlight.display_rgba8[0]) - 242.).abs() <= 2.);
    assert!(f32::from(highlight.display_rgba8[1]) < 60.);
    let shadow = render_headless_with_options(
        &ctx,
        &pipeline,
        dims,
        &generate_solid_linear_chart(dims, [0.0, 0.0, 0.0]),
        &EditParams::neutral(),
        options,
    )?;
    assert!((f32::from(shadow.display_rgba8[2]) - 242.).abs() <= 2.);
    assert!(f32::from(shadow.display_rgba8[0]) < 70.);
    Ok(())
}

#[test]
fn brush_color_and_channel_curves_match_cpu() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let pipeline = DevelopPipeline::new(&ctx);
    let dims = ImageDimensions::new(32, 32);
    let src = [0.25, 0.5, 0.125];
    let input = generate_solid_linear_chart(dims, src);
    let mut brush = MaskLayer::new_default(1, MaskKind::Brush);
    brush.strokes.push([0.1, 0.5, 0.9, 0.5]);
    brush.adjustments.exposure = 1.;
    let mut range = MaskLayer::new_default(2, MaskKind::ColorRange);
    range.sample = src;
    range.adjustments.exposure = -1.;
    let params = EditParams {
        masks: {
            let mut layers = vec![range; nokt_types::MAX_MASKS];
            for layer in &mut layers[1..] {
                layer.enabled = false;
            }
            layers[nokt_types::MAX_MASKS - 1] = brush;
            layers
        },
        channels: [vec![[0.25, 0.5]], vec![], vec![]],
        ..Default::default()
    };
    let uniforms = DevelopUniforms::from_edit_params(&params);
    let out = render_headless_full(&ctx, &pipeline, dims, &input, &params)?;
    for y in [0, 16] {
        let expected =
            evaluate_develop_linear_at_uv(src, [16.5 / 32., (y as f32 + 0.5) / 32.], &uniforms);
        let actual = out.linear_f16[y * 32 + 16];
        for c in 0..3 {
            assert!((actual[c].to_f32() - expected[c]).abs() < 0.003)
        }
        assert!((expected[0] - if y == 0 { 0.25 } else { 0.5 }).abs() < 0.003);
    }
    Ok(())
}

#[test]
fn fine_brush_and_radial_masks_match_cpu_below_legacy_floors()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let pipeline = DevelopPipeline::new(&ctx);
    let dims = ImageDimensions::new(256, 256);
    let src = [0.25, 0.25, 0.25];
    let input = generate_solid_linear_chart(dims, src);

    let radial_center = [64.5 / 256.0, 128.5 / 256.0];
    let mut fine_radial = MaskLayer::new_default(1, MaskKind::RadialGradient);
    fine_radial.center_x = radial_center[0];
    fine_radial.center_y = radial_center[1];
    fine_radial.radius_x = 0.005;
    fine_radial.radius_y = 0.005;
    fine_radial.feather = 20.0;
    fine_radial.adjustments.exposure = 1.0;

    let brush_center = [192.5 / 256.0, 128.5 / 256.0];
    let mut fine_brush = MaskLayer::new_default(2, MaskKind::Brush);
    fine_brush.radius_x = 0.002;
    fine_brush.feather = 20.0;
    fine_brush.strokes.push([
        brush_center[0],
        brush_center[1],
        brush_center[0],
        brush_center[1],
    ]);
    fine_brush.adjustments.exposure = 1.0;

    let params = EditParams {
        masks: vec![fine_radial, fine_brush],
        ..EditParams::neutral()
    };
    let uniforms = DevelopUniforms::from_edit_params(&params);
    let out = render_headless_full(&ctx, &pipeline, dims, &input, &params)?;

    // Center pixels boost to ~0.50; offsets strictly below the old 1% radial / 0.5% brush floors
    // (2px = 0.78% for radial, 1px = 0.39% for brush) stay unmasked (~0.25).
    for (px_x, px_y, expect_boosted) in [
        (64_u32, 128_u32, true),
        (64_u32, 130_u32, false),
        (192_u32, 128_u32, true),
        (192_u32, 129_u32, false),
    ] {
        let uv = [
            (px_x as f32 + 0.5) / dims.width as f32,
            (px_y as f32 + 0.5) / dims.height as f32,
        ];
        let expected = evaluate_develop_linear_at_uv(src, uv, &uniforms);
        let actual = out.linear_f16[(px_y * dims.width + px_x) as usize];
        for c in 0..3 {
            assert!(
                (actual[c].to_f32() - expected[c]).abs() < 4e-3,
                "pixel ({px_x},{px_y}) ch {c}: gpu={} cpu={}",
                actual[c].to_f32(),
                expected[c]
            );
        }
        if expect_boosted {
            assert!(actual[0].to_f32() > 0.45, "({px_x},{px_y}) should boost");
        } else {
            assert!(
                (actual[0].to_f32() - 0.25).abs() < 4e-3,
                "({px_x},{px_y}) should remain unmasked: {}",
                actual[0].to_f32()
            );
        }
    }
    Ok(())
}

#[test]
fn per_stroke_brush_radii_and_unsampled_color_range_match_cpu()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let pipeline = DevelopPipeline::new(&ctx);
    let dims = ImageDimensions::new(256, 256);
    let src = [0.20, 0.20, 0.20];
    let mut input = generate_solid_linear_chart(dims, src);
    input[0] = [0.0_f32, 0.0, 0.0, 1.0].map(f16::from_f32);

    // One brush layer carrying both a wide stroke (8%) and a fine stroke (0.2%).
    let mut brush = MaskLayer::new_default(1, MaskKind::Brush);
    brush.radius_x = 0.002;
    brush.feather = 20.0;
    brush.strokes = vec![
        [64.5 / 256.0, 128.5 / 256.0, 64.5 / 256.0, 128.5 / 256.0],
        [192.5 / 256.0, 128.5 / 256.0, 192.5 / 256.0, 128.5 / 256.0],
    ];
    brush.stroke_radii = vec![0.08, 0.002];
    brush.adjustments.exposure = 1.0;

    // Unsampled ColorRange at max tolerance must stay completely inactive even on pure black.
    let mut unsampled = MaskLayer::new_default(2, MaskKind::ColorRange);
    unsampled.radius_x = 1.0;
    unsampled.adjustments.exposure = -2.0;

    let params = EditParams {
        masks: vec![brush, unsampled],
        ..EditParams::neutral()
    };
    let uniforms = DevelopUniforms::from_edit_params(&params);
    let out = render_headless_full(&ctx, &pipeline, dims, &input, &params)?;

    // 10px (~3.9%) below wide stroke is boosted; 2px (~0.78%) below fine stroke is unmasked;
    // top-left pure black pixel (0,0) and unmasked (128,16) stay untouched by unsampled ColorRange.
    for (px_x, px_y, expected_r) in [
        (64_u32, 138_u32, 0.40_f32),
        (192_u32, 128_u32, 0.40_f32),
        (192_u32, 130_u32, 0.20_f32),
        (128_u32, 16_u32, 0.20_f32),
        (0_u32, 0_u32, 0.0_f32),
    ] {
        let uv = [
            (px_x as f32 + 0.5) / dims.width as f32,
            (px_y as f32 + 0.5) / dims.height as f32,
        ];
        let src_px = if px_x == 0 && px_y == 0 {
            [0.0; 3]
        } else {
            src
        };
        let cpu = evaluate_develop_linear_at_uv(src_px, uv, &uniforms);
        let gpu = out.linear_f16[(px_y * dims.width + px_x) as usize];
        for c in 0..3 {
            assert!(
                (gpu[c].to_f32() - cpu[c]).abs() < 4e-3,
                "({px_x},{px_y}) ch {c}: gpu={} cpu={}",
                gpu[c].to_f32(),
                cpu[c]
            );
        }
        assert!(
            (gpu[0].to_f32() - expected_r).abs() < 4e-3,
            "({px_x},{px_y}) got {} expected {expected_r}",
            gpu[0].to_f32()
        );
    }
    Ok(())
}

#[test]
fn display_p3_8bit_export_matches_wide_gamut_primary_transform()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let pipeline = DevelopPipeline::new(&ctx);
    let dims = ImageDimensions::new(4, 4);
    // Pure linear sRGB red [1.0, 0.0, 0.0] maps inside Display P3 to ~[0.8225, 0.0332, 0.0171]
    // before sRGB EOTF encoding (~[234, 51, 34] in 8-bit).
    let input = generate_solid_linear_chart(dims, [1.0, 0.0, 0.0]);
    let params = EditParams::neutral();

    let srgb8 = export_pixels(
        &ctx,
        &pipeline,
        dims,
        &input,
        &params,
        nokt_types::OutputDepth::Display8,
    )?;
    let p3_8 = export_pixels(
        &ctx,
        &pipeline,
        dims,
        &input,
        &params,
        nokt_types::OutputDepth::DisplayP3_8,
    )?;

    assert_eq!(srgb8.len(), (dims.width * dims.height * 4) as usize);
    assert_eq!(p3_8.len(), (dims.width * dims.height * 4) as usize);
    assert_eq!(&srgb8[..4], &[255, 0, 0, 255]);
    assert!(
        (i32::from(p3_8[0]) - 234).abs() <= 2,
        "Display P3 R should be ~234, got {}",
        p3_8[0]
    );
    assert!(
        (i32::from(p3_8[1]) - 51).abs() <= 2,
        "Display P3 G should be ~51, got {}",
        p3_8[1]
    );
    assert!(
        (i32::from(p3_8[2]) - 34).abs() <= 2,
        "Display P3 B should be ~34, got {}",
        p3_8[2]
    );
    assert_eq!(p3_8[3], 255);
    Ok(())
}

mod ai_baseline;
mod color_ramps;
mod mask_groups;
mod retouch;

mod analysis_preview;
