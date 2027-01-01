use std::path::Path;

use half::f16;
use nokt_types::{ImageDimensions, ImageFormat};
use rawler::RawImage;
use rawler::imgop::xyz::Illuminant;

use super::*;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn maps_rawler_failures_to_structured_errors() {
    let unsupported = RawlerDecoder::map_rawler_error(RawlerError::Unsupported {
        what: "compression".into(),
        model: "Z 8".into(),
        make: "NIKON".into(),
        mode: "HE".into(),
    });
    assert!(matches!(
        unsupported,
        RawError::UnsupportedCompression { detail } if detail.contains("HE")
    ));

    for message in [
        "Nikon HE* compression is not supported",
        "High Efficiency raw not supported",
        "NEF compression Some(HighEfficency) is not supported",
        "NEF compression Some(HighEfficencyStar) is not supported",
        "intoPIX codec missing",
        "unsupported compression type",
    ] {
        let err = RawlerDecoder::map_rawler_error(RawlerError::DecoderFailed(message.into()));
        assert!(
            matches!(err, RawError::UnsupportedCompression { .. }),
            "{message} should map to UnsupportedCompression"
        );
    }

    let other = RawlerDecoder::map_rawler_error(RawlerError::DecoderFailed("bad sensor".into()));
    assert!(matches!(
        other,
        RawError::DecodeFailed(detail) if detail == "bad sensor"
    ));
}

#[test]
fn wb_normalization_handles_invalid_inputs_and_missing_channel() {
    assert_eq!(
        calibration::normalize_wb_coeffs([2.0, 1.0, 4.0, 2.0]),
        [2.0, 1.0, 4.0, 2.0]
    );
    assert_eq!(
        calibration::normalize_wb_coeffs([1e-9, 1.0, 1e-9, 0.0]),
        [1e-4, 1.0, 1e-4, 1.0]
    );
    let fallback = [1.0, 1.0, 1.0, 1.0];
    for bad in [
        [f32::NAN, 1.0, 1.0, 1.0],
        [1.0, f32::INFINITY, 1.0, 1.0],
        [1.0, 1.0, f32::NEG_INFINITY, 1.0],
        [2.0, 0.0, 3.0, 1.0],
        [2.0, -0.5, 3.0, 1.0],
        [2.0, 1e-7, 3.0, 1.0],
    ] {
        assert_eq!(calibration::normalize_wb_coeffs(bad), fallback);
    }
    assert_eq!(
        calibration::normalize_wb_coeffs([2.0, 1.0, 3.0, f32::NAN]),
        [2.0, 1.0, 3.0, 1.0]
    );
    assert_eq!(
        calibration::normalize_wb_coeffs([2.0, 1.0, 3.0, -2.0]),
        [2.0, 1.0, 3.0, 1.0]
    );
}

#[test]
fn four_channel_calibration_respects_legacy_and_adaptive_noise_floors() {
    use rawler::imgop::xyz::XYZ_TO_SRGB_D65;

    let xyz2cam = [
        XYZ_TO_SRGB_D65[0],
        XYZ_TO_SRGB_D65[1],
        XYZ_TO_SRGB_D65[2],
        [0.0; 3],
    ];
    let pixels = [[-0.25_f32, 0.5, 0.25, 0.0]];
    let wb = [1.0; 4];

    let legacy =
        calibration::calibrate_4ch_unclipped(&pixels, wb, xyz2cam, CameraCalibration::Legacy);
    assert_eq!(legacy[0][0].to_f32(), 0.0);
    assert!((legacy[0][1].to_f32() - 0.5).abs() < 1e-3);
    assert!((legacy[0][2].to_f32() - 0.25).abs() < 1e-3);
    assert_eq!(legacy[0][3], f16::ONE);

    let adaptive =
        calibration::calibrate_4ch_unclipped(&pixels, wb, xyz2cam, CameraCalibration::Adaptive);
    assert!((adaptive[0][0].to_f32() + 0.25).abs() < 1e-3);
    assert!((adaptive[0][1].to_f32() - 0.5).abs() < 1e-3);
    assert!((adaptive[0][2].to_f32() - 0.25).abs() < 1e-3);
}

#[test]
fn three_channel_calibration_preserves_headroom_and_handles_reconstruction() {
    let xyz2cam = [
        [0.7866, -0.2108, -0.0555],
        [-0.4869, 1.2483, 0.2681],
        [-0.1176, 0.2069, 0.7501],
        [0.0, 0.0, 0.0],
    ];
    let wb = calibration::normalize_wb_coeffs([2.10, 1.00, 1.55, 1.0]);
    for calibration in [
        CameraCalibration::Legacy,
        CameraCalibration::Adaptive,
        CameraCalibration::Reconstruct,
    ] {
        let out = calibration::calibrate_rgb_unclipped(
            &[[0.72, 0.90, 0.65], [0.0, 0.0, 0.0]],
            2,
            wb,
            xyz2cam,
            calibration,
        );
        assert_eq!(out.len(), 2);
        let max_ch = out[0][0]
            .to_f32()
            .max(out[0][1].to_f32())
            .max(out[0][2].to_f32());
        assert!(max_ch > 1.25, "highlight headroom lost for {calibration:?}");
    }
}

#[test]
fn resolve_orientation_prefers_raw_metadata_then_exif_fallback() -> TestResult {
    let dir = tempfile::tempdir()?;
    let spec = crate::test_fixtures::ExifSpec {
        orientation: 8,
        ..Default::default()
    };
    let exif_jpeg = dir.path().join("oriented.jpg");
    std::fs::write(
        &exif_jpeg,
        crate::test_fixtures::jpeg_with_exif(8, 8, &spec)?,
    )?;
    let plain_png = dir.path().join("plain.png");
    std::fs::write(&plain_png, crate::test_fixtures::png_bytes(4, 4)?)?;

    assert_eq!(
        RawlerDecoder::resolve_orientation(6, Path::new("missing")),
        6
    );
    assert_eq!(RawlerDecoder::resolve_orientation(0, &exif_jpeg), 8);
    assert_eq!(RawlerDecoder::resolve_orientation(1, &exif_jpeg), 8);
    assert_eq!(RawlerDecoder::resolve_orientation(0, &plain_png), 1);
    assert_eq!(
        RawlerDecoder::resolve_orientation(0, &dir.path().join("missing.nef")),
        1
    );
    Ok(())
}

#[test]
fn fast_thumbnail_path_reads_embedded_jpeg_inside_raw_header() -> TestResult {
    let dir = tempfile::tempdir()?;
    let jpeg = crate::test_fixtures::jpeg_bytes(200, 100)?;

    let mut fake_raw = crate::test_fixtures::tiff_with_orientation(6);
    fake_raw.extend_from_slice(&[0_u8; 37]);
    fake_raw.extend_from_slice(&jpeg);
    let path = dir.path().join("embedded.nef");
    std::fs::write(&path, &fake_raw)?;

    let fast =
        RawlerDecoder::extract_fast_header_thumbnail(&path, 64).ok_or("missing fast thumb")?;
    assert_eq!(fast.dimensions, ImageDimensions::new(32, 64));
    assert_eq!(fast.rgba8.len(), 32 * 64 * 4);

    let public = RawlerDecoder
        .decode_thumbnail(&path, 64)?
        .ok_or("missing decoder thumbnail")?;
    assert_eq!(public.dimensions, ImageDimensions::new(32, 64));

    let too_small = dir.path().join("tiny.nef");
    std::fs::write(&too_small, b"short")?;
    assert!(RawlerDecoder::extract_fast_header_thumbnail(&too_small, 64).is_none());

    let tiny_jpeg = dir.path().join("tiny_thumb.nef");
    let mut bytes = b"RAWHEADER-STUB-DATA".to_vec();
    bytes.extend_from_slice(&crate::test_fixtures::jpeg_bytes(64, 48)?);
    std::fs::write(&tiny_jpeg, &bytes)?;
    assert!(RawlerDecoder::extract_fast_header_thumbnail(&tiny_jpeg, 64).is_none());
    Ok(())
}

#[test]
fn corrupt_or_missing_raw_files_fail_without_panicking() -> TestResult {
    let dir = tempfile::tempdir()?;
    let corrupt = dir.path().join("corrupt.nef");
    std::fs::write(&corrupt, b"not a real raw file")?;
    let decoder = RawlerDecoder;

    assert!(decoder.decode_embedded_preview(&corrupt).is_err());
    assert!(decoder.decode_linear(&corrupt).is_err());
    assert!(
        decoder
            .decode_calibrated(&corrupt, CameraCalibration::Legacy)
            .is_err()
    );
    assert!(decoder.decode_thumbnail(&corrupt, 64).is_err());
    assert!(
        decoder
            .decode_linear(&dir.path().join("missing.nef"))
            .is_err()
    );
    assert_eq!(decoder.name(), "rawler-pure-rust");
    assert!(decoder.supports(ImageFormat::Dng));
    assert!(!decoder.supports(ImageFormat::Tiff));
    Ok(())
}

use rawler::decoders::{BlackLevel, Camera, RawPhotometricInterpretation, WhiteLevel};
use rawler::{Orientation, RawImageData};
use std::collections::HashMap;

fn raw_image_with_matrices(matrices: &[(Illuminant, Vec<f32>)]) -> RawImage {
    RawImage {
        camera: Camera::default(),
        make: String::new(),
        model: String::new(),
        clean_make: String::new(),
        clean_model: String::new(),
        width: 1,
        height: 1,
        cpp: 3,
        bps: 16,
        wb_coeffs: [1.0; 4],
        whitelevel: WhiteLevel::default(),
        blacklevel: BlackLevel::default(),
        xyz_to_cam: [[0.0; 3]; 4],
        photometric: RawPhotometricInterpretation::LinearRaw,
        active_area: None,
        crop_area: None,
        blackareas: Vec::new(),
        orientation: Orientation::Rotate90,
        data: RawImageData::Integer(Vec::new()),
        color_matrix: matrices.iter().cloned().collect::<HashMap<_, _>>(),
        dng_tags: HashMap::new(),
        fuji_rotation_width: None,
    }
}

fn matrix9(offset: f32) -> Vec<f32> {
    (0..9).map(|i| offset + i as f32 * 0.05).collect()
}

#[test]
fn resolve_d65_xyz2cam_handles_direct_adapted_and_fallback_matrices() {
    let direct = matrix9(0.1);
    let raw = raw_image_with_matrices(&[(Illuminant::D65, direct.clone())]);
    let resolved = calibration::resolve_d65_xyz2cam(&raw);
    for i in 0..3 {
        for j in 0..3 {
            assert_eq!(resolved[i][j], direct[i * 3 + j]);
        }
    }
    assert_eq!(resolved[3], [0.0; 3]);

    let empty = calibration::resolve_d65_xyz2cam(&raw_image_with_matrices(&[]));
    assert_eq!(
        empty,
        [
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 0.0]
        ]
    );

    let warm = raw_image_with_matrices(&[(Illuminant::A, direct.clone())]);
    let adapted = calibration::resolve_d65_xyz2cam(&warm);
    assert_ne!(
        adapted[..3],
        [
            [direct[0], direct[1], direct[2]],
            [direct[3], direct[4], direct[5]],
            [direct[6], direct[7], direct[8]]
        ]
    );
    assert!(adapted.iter().flatten().all(|v| v.is_finite()));
    assert_eq!(adapted[3], [0.0; 3]);

    let extended: Vec<f32> = (0..12).map(|i| i as f32 * 0.1).collect();
    let raw_extended = raw_image_with_matrices(&[(Illuminant::D65, extended.clone())]);
    let resolved_extended = calibration::resolve_d65_xyz2cam(&raw_extended);
    for i in 0..4 {
        for j in 0..3 {
            assert_eq!(resolved_extended[i][j], extended[i * 3 + j]);
        }
    }
}

#[test]
fn adaptive_matrix_only_interpolates_between_paired_warm_and_daylight_matrices() {
    let warm = raw_image_with_matrices(&[(Illuminant::A, matrix9(0.2))]);
    let d65 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0; 3]];
    assert_eq!(calibration::adaptive_matrix(&warm, [1.0; 4], d65), d65);

    let malformed = raw_image_with_matrices(&[
        (Illuminant::A, vec![0.1; 8]),
        (
            Illuminant::D65,
            d65[..3].iter().flatten().copied().collect(),
        ),
    ]);
    assert_eq!(calibration::adaptive_matrix(&malformed, [1.0; 4], d65), d65);

    let warm_values = matrix9(0.2);
    let days = matrix9(0.8);
    let raw = raw_image_with_matrices(&[
        (Illuminant::A, warm_values.clone()),
        (Illuminant::D65, days.clone()),
    ]);
    let tungsten_wb = calibration::normalize_wb_coeffs([0.65, 1.0, 2.45, 1.0]);
    let daylight_wb = [1.0; 4];
    let tungsten = calibration::adaptive_matrix(&raw, tungsten_wb, d65);
    let daylight = calibration::adaptive_matrix(&raw, daylight_wb, d65);
    assert!(tungsten.iter().flatten().all(|v| v.is_finite()));
    assert!(daylight.iter().flatten().all(|v| v.is_finite()));

    let base = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for i in 0..3 {
        for j in 0..3 {
            let lo = warm_values[i * 3 + j].min(base[i][j]);
            let hi = warm_values[i * 3 + j].max(base[i][j]);
            assert!((lo - 1e-4..=hi + 1e-4).contains(&tungsten[i][j]));
            assert!((lo - 1e-4..=hi + 1e-4).contains(&daylight[i][j]));
        }
    }
    let distance = |m: [[f32; 3]; 4]| -> f32 {
        m[..3]
            .iter()
            .flatten()
            .zip(base.iter().flatten())
            .map(|(a, b)| (a - b).abs())
            .sum()
    };
    let separation = tungsten[..3]
        .iter()
        .flatten()
        .zip(daylight[..3].iter().flatten())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>();
    assert!(
        separation > 0.05,
        "WB should change the interpolated matrix"
    );
    assert!(distance(tungsten) + distance(daylight) > 0.05);
}

#[test]
fn truncated_outer_jpeg_does_not_use_thumbnail_end_marker() -> TestResult {
    let mut jpeg = Vec::new();
    let img = image::RgbImage::new(128, 96);
    image::codecs::jpeg::JpegEncoder::new(&mut jpeg).encode_image(&img)?;
    jpeg.splice(2..2, [0xff, 0xe1, 0, 6, 0xff, 0xd8, 0xff, 0xd9]);
    assert!(complete_jpeg(&jpeg[..jpeg.len() - 2]).is_none());
    let len = jpeg.len();
    jpeg.extend([1, 2, 3]);
    assert_eq!(complete_jpeg(&jpeg), Some(&jpeg[..len]));
    Ok(())
}

#[test]
fn raf_header_respects_preview_offset_and_handles_invalid_offsets() {
    let mut header = vec![0; 148];
    header[..16].copy_from_slice(b"FUJIFILMCCD-RAW ");
    header[84..88].copy_from_slice(&148_u32.to_be_bytes());
    header.extend([0xff, 0xd8, 0xff, 0xe1]);
    assert_eq!(crate::exif::preview_header(&header), &header[148..]);
    header[84..88].copy_from_slice(&u32::MAX.to_be_bytes());
    assert_eq!(crate::exif::preview_header(&header), header);
}
