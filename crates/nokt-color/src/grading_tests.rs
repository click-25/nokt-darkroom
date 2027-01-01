use super::*;

#[test]
fn split_toning_tint_covers_the_hue_wheel_with_unit_luminance() {
    let expected_dominant: [(f32, usize); 6] = [
        (0.0, 0),
        (60.0, 0),
        (120.0, 1),
        (180.0, 1),
        (240.0, 2),
        (300.0, 0),
    ];
    for hue in [
        0.0, 30.0, 60.0, 90.0, 120.0, 150.0, 180.0, 210.0, 240.0, 270.0, 300.0, 330.0,
    ] {
        let tint = split_toning_tint_rgb(hue);
        assert!(
            tint.iter().all(|v| v.is_finite() && *v >= 0.0),
            "hue {hue}: {tint:?}"
        );
        let luma = linear_luma(tint);
        assert!((luma - 1.0).abs() < 1e-3, "hue {hue} luma {luma}");
    }
    for (hue, channel) in expected_dominant {
        let tint = split_toning_tint_rgb(hue);
        let max_channel = if tint[0] >= tint[1] && tint[0] >= tint[2] {
            0
        } else if tint[1] >= tint[2] {
            1
        } else {
            2
        };
        assert_eq!(max_channel, channel, "hue {hue}: {tint:?}");
    }
    let wrapped = split_toning_tint_rgb(-30.0);
    let positive = split_toning_tint_rgb(330.0);
    for c in 0..3 {
        assert!((wrapped[c] - positive[c]).abs() < 1e-5);
    }
    let full = split_toning_tint_rgb(360.0);
    let zero = split_toning_tint_rgb(0.0);
    for c in 0..3 {
        assert!((full[c] - zero[c]).abs() < 1e-5);
    }
}

#[test]
fn tone_curve_helpers_handle_nonfinite_and_extreme_inputs() {
    assert!(CurvePreset::Linear.params().is_identity());
    assert_eq!(curve_offset_from_knot_y(2, f32::NAN), 0.0);
    assert_eq!(curve_offset_from_knot_y(5, 0.5), 0.0);
    assert_eq!(curve_offset_from_knot_y(0, 1.0), 100.0);
    assert_eq!(curve_offset_from_knot_y(4, 0.0), -100.0);
    assert_eq!(curve_offset_from_knot_y(1, 0.0), -100.0);
    assert_eq!(curve_offset_from_knot_y(3, 1.0), 100.0);

    let extremes = ToneCurveParams {
        blacks: 1000.0,
        shadows: -1000.0,
        midtones: 1000.0,
        highlights: -1000.0,
        whites: 1000.0,
    };
    let ys = tone_curve_knot_ys(extremes);
    assert!(ys.windows(2).all(|pair| pair[1] > pair[0]));
    assert!(ys.iter().all(|y| (0.0..=1.0).contains(y)));
    let curve = build_tone_curve(extremes);
    let lut = curve.sample_lut(256);
    assert!(lut.windows(2).all(|pair| pair[1] >= pair[0] - 1e-6));
}

#[test]
fn red_hue_shift_preserves_order_on_warm_ramp() {
    use nokt_types::{EditParams, HslChannel};
    let mut p = EditParams::neutral();
    p.hsl.get_mut(HslChannel::Red).hue = 100.;
    let u = DevelopUniforms::from_edit_params(&p);
    let hues: Vec<_> = (0..=600)
        .map(|i| {
            let rgb = [0.6, 0.2 + 0.4 * i as f32 / 600., 0.2];
            rgb_hue_deg_and_sat(evaluate_develop_linear(rgb, &u)).0
        })
        .collect();
    let minimum = hues
        .windows(2)
        .map(|p| p[1] - p[0])
        .fold(f32::INFINITY, f32::min);
    assert!(minimum > 0., "minimum hue step {minimum}");
}

#[test]
fn full_luminance_preserves_smooth_gradients_in_every_band() {
    use nokt_types::{EditParams, HslChannel};
    // Ramps from gray toward each band. At least one channel stays fixed
    // at code 140, so its movement measures only the mixer's contribution.
    let directions = [
        [1., 0., 0.],
        [1., 0.5, 0.],
        [1., 1., 0.],
        [0., 1., 0.],
        [0., 1., 1.],
        [0., 0.25, 1.],
        [7. / 12., 0., 1.],
        [1., 0., 2. / 3.],
    ];
    for (band, direction) in HslChannel::ALL.into_iter().zip(directions) {
        for amount in [-100., 100.] {
            let mut p = EditParams::neutral();
            p.hsl.get_mut(band).luminance = amount;
            let u = DevelopUniforms::from_edit_params(&p);
            let mut prev = 140.;
            let mut peak = 0_f32;
            for i in 0..=80 {
                let src = srgb_to_linear_rgb(direction.map(|d| (140. + i as f32 * d) / 255.));
                let out = evaluate_develop_linear(src, &u);
                let fixed =
                    crate::linear_to_srgb(out.into_iter().fold(f32::INFINITY, f32::min)) * 255.;
                peak = peak.max((fixed - prev).abs());
                prev = fixed;
            }
            assert!(peak < 2., "{band:?} {amount} peak step {peak}");
            assert!(
                (prev - 140.) * amount.signum() > 10.,
                "{band:?} {amount} end {prev}"
            );
        }
    }
}
