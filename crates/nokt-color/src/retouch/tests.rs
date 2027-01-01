use super::*;
use nokt_types::{Defringe, FilmGrain, RepairSpot, VignetteShape};

#[test]
fn color_range_selects_the_original_but_grades_the_cloned_pixel() -> Result<(), crate::PreviewError>
{
    use half::f16;
    use nokt_types::{ImageDimensions, MaskKind, MaskLayer, WorkingColorSpace};

    let mut reds = MaskLayer::new_default(1, MaskKind::ColorRange);
    reds.sample = [0.5, 0., 0.];
    reds.adjustments.exposure = 1.;
    let params = EditParams {
        masks: vec![reds],
        repairs: vec![RepairSpot {
            center: [0.25, 0.5],
            source: [0.75, 0.5],
            mode: RepairMode::Clone,
            ..Default::default()
        }],
        ..EditParams::neutral()
    };
    let preview = crate::render_preview(&crate::PreviewRequest {
        dimensions: ImageDimensions::new(2, 1),
        working_space: WorkingColorSpace::LinearSrgb,
        pixels: &[[0.5, 0., 0., 1.], [0., 0.25, 0., 1.]].map(|v| v.map(f16::from_f32)),
        params: &params,
        lut: None,
        max_long_edge: 2,
    })?;
    // Both pixels are green after cloning. Only the formerly red pixel gains a stop.
    let green = |v| [0, (crate::linear_to_srgb(v) * 255.).round() as u8, 0];
    assert_eq!(preview.pixel_rgb(0), Some(green(0.5)));
    assert_eq!(preview.pixel_rgb(1), Some(green(0.25)));
    Ok(())
}

#[test]
fn clone_transfers_texture_and_heal_corrects_the_donor_baseline() {
    let read = |[x, y]: [i32; 2]| {
        let level = match (x, y) {
            (8, 8) => 0.9,
            (24, 8) => 0.7,
            _ if x < 16 => 0.2,
            _ => 0.5,
        };
        [level; 3]
    };
    let render = |mode, opacity, pos| {
        let u = DevelopUniforms::from_edit_params(&EditParams {
            repairs: vec![RepairSpot {
                center: [8.5 / 32., 0.5],
                source: [24.5 / 32., 0.5],
                radius: 3. / 17.,
                mode,
                opacity,
                ..Default::default()
            }],
            ..Default::default()
        });
        source_at(&u, [32, 17], pos, read(pos), read)[0]
    };
    let center = [8, 8];
    assert!((render(RepairMode::Clone, 100., center) - 0.7).abs() < 1e-6);
    assert!((render(RepairMode::Heal, 100., center) - 0.4).abs() < 1e-6);
    assert!((render(RepairMode::Clone, 50., center) - 0.8).abs() < 1e-6);
    assert_eq!(render(RepairMode::Heal, 0., center), 0.9);
    assert_eq!(render(RepairMode::Clone, 100., [12, 8]), 0.2);
    let feather = render(RepairMode::Clone, 100., [10, 8]);
    assert!(feather > 0.2 && feather < 0.5);
}

#[test]
fn defringe_only_suppresses_selected_chroma_on_edges_and_preserves_luminance() {
    let purple = [0.7, 0.02, 0.9];
    let green = [0.01, 0.9, 0.01];
    for (selected, other, defringe) in [
        (
            purple,
            green,
            Defringe {
                purple: 100.,
                green: 0.,
            },
        ),
        (
            green,
            purple,
            Defringe {
                purple: 0.,
                green: 100.,
            },
        ),
    ] {
        let u = DevelopUniforms::from_edit_params(&EditParams {
            defringe,
            ..Default::default()
        });
        let process = |rgb, neighbor| source_at(&u, [3, 3], [1, 1], rgb, |_| neighbor);
        let cleaned = process(selected, [0.; 3]);
        assert!((linear_luma(cleaned) - linear_luma(selected)).abs() < 1e-6);
        assert!((cleaned[0] - cleaned[1]).abs() < 1e-6);
        assert_eq!(process(selected, selected), selected);
        assert_eq!(process(other, [0.; 3]), other);
        assert_eq!(process([0.8, 0.2, 0.1], [0.; 3]), [0.8, 0.2, 0.1]);
    }
}

#[test]
fn vignette_defaults_preserve_old_falloff_and_each_shape_control_is_effective() {
    let evaluate = |midpoint, feather, roundness| {
        let u = DevelopUniforms::from_edit_params_with_aspect(
            &EditParams {
                vignette: -75.,
                vignette_shape: VignetteShape {
                    midpoint,
                    feather,
                    roundness,
                },
                ..Default::default()
            },
            1.5,
        );
        finish([0.3; 3], [0.86, 0.75], &u)[0]
    };
    let old = 0.3 * (-0.75 * 1.6 * ramp(0.25, 1.85, 0.72 * 0.72 + 0.5 * 0.5)).exp2();
    assert!((evaluate(50., 80., 0.) - old).abs() < 1e-6);
    assert!(evaluate(30., 80., 0.) < old);
    assert!(evaluate(50., 20., 0.) > old);
    assert!(evaluate(50., 80., -80.) > old);
    assert!(evaluate(50., 80., 80.) < old);
}

#[test]
fn grain_is_deterministic_monochromatic_and_bound_to_the_source() {
    let sequence = |amount, size, roughness| {
        let u = DevelopUniforms::from_edit_params_with_aspect(
            &EditParams {
                grain: FilmGrain {
                    amount,
                    size,
                    roughness,
                },
                ..Default::default()
            },
            1.5,
        );
        (0..128)
            .map(|i| {
                let rgb = finish([0.4, 0.5, 0.6], [i as f32 / 128., 0.35], &u);
                assert!((rgb[2] - rgb[0] - 0.2).abs() < 1e-6);
                rgb[1]
            })
            .collect::<Vec<_>>()
    };
    let a = sequence(55., 35., 40.);
    assert_eq!(a, sequence(55., 35., 40.));
    assert_ne!(a, sequence(55., 30., 40.));
    assert_ne!(a, sequence(55., 35., 20.));
    assert!(a.iter().any(|x| *x > 0.52));
    assert!(a.iter().any(|x| *x < 0.48));
    assert_eq!(sequence(0., 35., 40.), vec![0.5; 128]);
}

#[test]
fn presets_scale_the_finish_while_preserving_photographic_corrections() {
    let base = EditParams {
        repairs: vec![RepairSpot::default()],
        defringe: Defringe {
            purple: 80.,
            green: 20.,
        },
        ..Default::default()
    };
    let mut preset = EditParams::default();
    preset.grain.amount = 60.;
    preset.vignette_shape.midpoint = 80.;
    let target =
        nokt_types::apply_sync_groups(&preset, &base, nokt_types::SyncGroups::default_grade());
    for t in [0., 0.5, 1.] {
        let result = crate::blend::blend_preset_params(&base, &target, t);
        assert_eq!(result.repairs, base.repairs);
        assert_eq!(result.defringe, base.defringe);
        assert_eq!(result.grain.amount, t * 60.);
        assert_eq!(result.vignette_shape.midpoint, 50. + 30. * t);
    }
}
