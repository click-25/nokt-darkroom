use super::*;

#[test]
fn rawler_decoder_supports_raw_formats_only() {
    let dec = RawlerDecoder;
    assert!(dec.supports(ImageFormat::NikonNef));
    assert!(dec.supports(ImageFormat::Dng));
    assert!(dec.supports(ImageFormat::SonyArw));
    assert!(dec.supports(ImageFormat::CanonCr3));
    assert!(dec.supports(ImageFormat::FujifilmRaf));
    assert!(!dec.supports(ImageFormat::Jpeg));
    assert!(!dec.supports(ImageFormat::Png));
    assert!(!dec.supports(ImageFormat::WebP));
}

#[test]
fn rawler_maps_unsupported_compression_cleanly() {
    let err = RawlerDecoder::map_rawler_error(RawlerError::Unsupported {
        what: "Nikon HE* compression".into(),
        model: "Z8".into(),
        make: "NIKON".into(),
        mode: "HE*".into(),
    });
    assert!(matches!(err, RawError::UnsupportedCompression { .. }));
}

#[test]
fn unclipped_calibration_preserves_hdr_highlight_headroom_above_one() {
    // Typical Nikon daylight sensor matrix (D65 XYZ -> Camera) + Nikon-like WB coeffs.
    let xyz2cam = [
        [0.7866, -0.2108, -0.0555],
        [-0.4869, 1.2483, 0.2681],
        [-0.1176, 0.2069, 0.7501],
        [0.0, 0.0, 0.0],
    ];
    // Bright highlight near sensor saturation: G=0.90, R=0.72, B=0.65 with Nikon WB gains.
    let wb_norm = calibration::normalize_wb_coeffs([2.10, 1.00, 1.55, 1.0]);
    let calibrated = calibration::calibrate_rgb_unclipped(
        &[[0.72, 0.90, 0.65]],
        1,
        wb_norm,
        xyz2cam,
        CameraCalibration::Reconstruct,
    );

    let px = calibrated[0];
    let max_channel = px[0].to_f32().max(px[1].to_f32()).max(px[2].to_f32());
    assert!(
        max_channel > 1.25,
        "16-bit linear calibration must preserve > 1.0 highlight headroom instead of clipping (got {px:?})"
    );
}

#[test]
fn as_shot_kelvin_distinguishes_tungsten_and_shade_white_balance() {
    // Standard sRGB-aligned camera XYZ->Cam matrix (inverse of SRGB_TO_XYZ_D65)
    let xyz2cam = [
        [3.240_454_2, -1.537_138_5, -0.498_531_4],
        [-0.969_266, 1.876_010_8, 0.041_556_0],
        [0.055_643_4, -0.204_025_9, 1.057_225_2],
        [0.0, 0.0, 0.0],
    ];
    // Tungsten (~3200K) light is warm/red -> camera WB applies low R gain, high B gain.
    let tungsten_wb = calibration::normalize_wb_coeffs([0.65, 1.0, 2.45, 1.0]);
    let tungsten_k = calibration::estimate_as_shot_kelvin(tungsten_wb, xyz2cam);

    // Daylight (~6500K) D65 light is neutral -> camera WB is ~[1, 1, 1].
    let d65_wb = calibration::normalize_wb_coeffs([1.0, 1.0, 1.0, 1.0]);
    let d65_k = calibration::estimate_as_shot_kelvin(d65_wb, xyz2cam);

    assert!(
        (2600.0..=3800.0).contains(&tungsten_k),
        "expected tungsten Kelvin near 3200K, got {tungsten_k}K"
    );
    assert!(
        (6000.0..=7000.0).contains(&d65_k),
        "expected D65 Kelvin near 6500K, got {d65_k}K"
    );
    assert!(d65_k > tungsten_k + 2000.0);
}

/// Manual real-RAW diagnostic test: run with `NOKT_TEST_RAW=path\to\photo.NEF`.
#[test]
#[ignore = "manual real-RAW benchmark driven by NOKT_TEST_RAW env var"]
fn manual_real_raw_decode_diagnostic() -> Result<(), Box<dyn std::error::Error>> {
    let path_str = std::env::var("NOKT_TEST_RAW")?;
    let path = std::path::Path::new(&path_str);
    let dec = RawlerDecoder;

    let t_th = std::time::Instant::now();
    let thumb = dec.decode_thumbnail(path, 240);
    let thumb_ms = t_th.elapsed().as_millis();
    match &thumb {
        Ok(Some(t)) => eprintln!(
            "[diag] thumbnail OK: {}x{} in {thumb_ms} ms",
            t.dimensions.width, t.dimensions.height
        ),
        Ok(None) => eprintln!("[diag] thumbnail: None ({thumb_ms} ms)"),
        Err(err) => eprintln!("[diag] thumbnail ERR ({thumb_ms} ms): {err}"),
    }

    let t0 = std::time::Instant::now();
    let preview = dec.decode_embedded_preview(path);
    let preview_ms = t0.elapsed().as_millis();
    match &preview {
        Ok(Some(img)) => eprintln!(
            "[diag] embedded preview OK: {}x{} in {preview_ms} ms",
            img.dimensions.width, img.dimensions.height
        ),
        Ok(None) => eprintln!("[diag] embedded preview: None ({preview_ms} ms)"),
        Err(err) => eprintln!("[diag] embedded preview ERR ({preview_ms} ms): {err}"),
    }

    let t1 = std::time::Instant::now();
    let linear = dec.decode_linear(path)?;
    let linear_ms = t1.elapsed().as_millis();
    let mut max_ch = 0.0_f32;
    for px in &linear.pixels {
        max_ch = max_ch
            .max(px[0].to_f32())
            .max(px[1].to_f32())
            .max(px[2].to_f32());
    }
    eprintln!(
        "[diag] linear decode OK: {}x{}, as_shot={:?}K, max_linear={max_ch:.3} in {linear_ms} ms",
        linear.dimensions.width, linear.dimensions.height, linear.as_shot_temperature_k
    );
    Ok(())
}
