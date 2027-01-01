//! Unclipped camera-space white balance, illuminant estimation, and matrix calibration for `rawler`.

use half::f16;
use nokt_color::{
    estimate_kelvin_from_xyz,
    rendering::{interpolate_camera_matrix, recover_neutral_highlight},
};
use nokt_types::CameraCalibration;
use rawler::RawImage;
use rawler::imgop::chromatic_adaption::adapt_bradford;
use rawler::imgop::matrix::{IDENTITY_MATRIX_3, multiply, normalize, pseudo_inverse, transform_1d};
use rawler::imgop::xyz::{Illuminant, SRGB_TO_XYZ_D65};

/// Resolves the D65 `xyz2cam` matrix (4x3 padded) from `RawImage` color matrices.
pub(super) fn resolve_d65_xyz2cam(raw_image: &RawImage) -> [[f32; 3]; 4] {
    let mut xyz2cam = [[0.0_f32; 3]; 4];
    let (illu, matrix) = raw_image
        .color_matrix_find_first([
            Illuminant::D65,
            Illuminant::A,
            Illuminant::B,
            Illuminant::C,
            Illuminant::D50,
            Illuminant::D55,
            Illuminant::D75,
            Illuminant::Daylight,
            Illuminant::Flash,
        ])
        .unwrap_or_else(|| (Illuminant::D65, IDENTITY_MATRIX_3.as_flattened().to_vec()));

    let d65_matrix = if illu == Illuminant::D65 {
        matrix
    } else if matrix.len() == 9 {
        if let Some(m3) = transform_1d::<3, 3>(&matrix) {
            adapt_bradford(&illu, &Illuminant::D65, &m3)
                .as_flattened()
                .to_vec()
        } else {
            matrix
        }
    } else {
        matrix
    };

    let components = (d65_matrix.len() / 3).min(4);
    for i in 0..components {
        for j in 0..3 {
            xyz2cam[i][j] = d65_matrix[i * 3 + j];
        }
    }
    xyz2cam
}

// Interpolate only actual paired matrices. Never synthesize a second
// illuminant for a camera whose metadata supplies just one.
pub(super) fn adaptive_matrix(raw: &RawImage, wb: [f32; 4], d65: [[f32; 3]; 4]) -> [[f32; 3]; 4] {
    let (Some((_, warm)), Some((_, daylight))) = (
        raw.color_matrix_find_first([Illuminant::A]),
        raw.color_matrix_find_first([Illuminant::D65]),
    ) else {
        return d65;
    };
    if warm.len() != 9 || daylight.len() != 9 {
        return d65;
    }
    let Some(a) = transform_1d::<3, 3>(&warm) else {
        return d65;
    };
    let mut matrix = d65;
    for _ in 0..3 {
        let k = estimate_as_shot_kelvin(wb, matrix);
        let Some(rows) = interpolate_camera_matrix(a, [d65[0], d65[1], d65[2]], k) else {
            return d65;
        };
        matrix[..3].copy_from_slice(&rows);
    }
    matrix
}

/// Normalizes camera WB coefficients relative to green (`wb_g = 1.0`) so exposure stays
/// calibrated while allowing R/B WB gains (`> 1.0`) to preserve full HDR highlight headroom.
#[must_use]
pub(super) fn normalize_wb_coeffs(raw_wb: [f32; 4]) -> [f32; 4] {
    if !raw_wb[0].is_finite() || !raw_wb[1].is_finite() || !raw_wb[2].is_finite() {
        return [1.0, 1.0, 1.0, 1.0];
    }
    let g = raw_wb[1];
    if g <= 1e-6 {
        return [1.0, 1.0, 1.0, 1.0];
    }
    let r = (raw_wb[0] / g).max(1e-4);
    let b = (raw_wb[2] / g).max(1e-4);
    let e = if raw_wb[3].is_finite() && raw_wb[3] > 1e-6 {
        raw_wb[3] / g
    } else {
        1.0
    };
    [r, 1.0, b, e]
}

/// Estimates the scene illuminant correlated color temperature (Kelvin) from camera WB and
/// `xyz2cam` matrix.
#[must_use]
pub(super) fn estimate_as_shot_kelvin(wb_norm: [f32; 4], xyz2cam: [[f32; 3]; 4]) -> f32 {
    let cam2xyz = pseudo_inverse(xyz2cam);
    let cam_neutral = [
        1.0 / wb_norm[0].max(1e-4),
        1.0 / wb_norm[1].max(1e-4),
        1.0 / wb_norm[2].max(1e-4),
        1.0 / wb_norm[3].max(1e-4),
    ];
    let xyz = [
        cam2xyz[0][0] * cam_neutral[0]
            + cam2xyz[0][1] * cam_neutral[1]
            + cam2xyz[0][2] * cam_neutral[2]
            + cam2xyz[0][3] * cam_neutral[3],
        cam2xyz[1][0] * cam_neutral[0]
            + cam2xyz[1][1] * cam_neutral[1]
            + cam2xyz[1][2] * cam_neutral[2]
            + cam2xyz[1][3] * cam_neutral[3],
        cam2xyz[2][0] * cam_neutral[0]
            + cam2xyz[2][1] * cam_neutral[1]
            + cam2xyz[2][2] * cam_neutral[2]
            + cam2xyz[2][3] * cam_neutral[3],
    ];
    estimate_kelvin_from_xyz(xyz)
}

/// Applies unclipped As-Shot WB and camera-to-Linear-sRGB D65 matrix transform to a 3-channel
/// camera-space linear pixel slice.
///
/// Strictly clamps only negative sensor noise (`< 0.0`) in legacy mode and preserves all `> 1.0`
/// highlight radiance for 16-bit floating-point exposure recovery.
#[must_use]
pub(super) fn calibrate_rgb_unclipped(
    camera_pixels: &[[f32; 3]],
    width: usize,
    wb_norm: [f32; 4],
    xyz2cam: [[f32; 3]; 4],
    calibration: CameraCalibration,
) -> Vec<[f16; 4]> {
    let adaptive = calibration != CameraCalibration::Legacy;
    let floor = if adaptive { -65504.0 } else { 0.0 };
    let rgb2cam = normalize(multiply(&xyz2cam, &SRGB_TO_XYZ_D65));
    let cam2rgb = pseudo_inverse(rgb2cam);

    let mut out = Vec::with_capacity(camera_pixels.len());
    for (index, original) in camera_pixels.iter().enumerate() {
        let pix = if calibration == CameraCalibration::Reconstruct {
            nokt_color::rendering::reconstruct_sensor(camera_pixels, width, index)
        } else {
            *original
        };
        let balanced = [
            pix[0] * wb_norm[0],
            pix[1] * wb_norm[1],
            pix[2] * wb_norm[2],
        ];
        let [r, g, b] = if adaptive && pix == *original {
            recover_neutral_highlight(pix, balanced)
        } else {
            balanced
        };

        let lr = (cam2rgb[0][0] * r + cam2rgb[0][1] * g + cam2rgb[0][2] * b).clamp(floor, 65504.0);
        let lg = (cam2rgb[1][0] * r + cam2rgb[1][1] * g + cam2rgb[1][2] * b).clamp(floor, 65504.0);
        let lb = (cam2rgb[2][0] * r + cam2rgb[2][1] * g + cam2rgb[2][2] * b).clamp(floor, 65504.0);

        out.push([
            f16::from_f32(lr),
            f16::from_f32(lg),
            f16::from_f32(lb),
            f16::ONE,
        ]);
    }
    out
}

/// Applies unclipped As-Shot WB and camera-to-Linear-sRGB D65 matrix transform to a 4-channel
/// camera-space linear pixel slice.
#[must_use]
pub(super) fn calibrate_4ch_unclipped(
    camera_pixels: &[[f32; 4]],
    wb_norm: [f32; 4],
    xyz2cam: [[f32; 3]; 4],
    calibration: CameraCalibration,
) -> Vec<[f16; 4]> {
    let adaptive = calibration != CameraCalibration::Legacy;
    let floor = if adaptive { -65504.0 } else { 0.0 };
    let rgb2cam = normalize(multiply(&xyz2cam, &SRGB_TO_XYZ_D65));
    let cam2rgb = pseudo_inverse(rgb2cam);

    let mut out = Vec::with_capacity(camera_pixels.len());
    for pix in camera_pixels {
        let c0 = pix[0] * wb_norm[0];
        let c1 = pix[1] * wb_norm[1];
        let c2 = pix[2] * wb_norm[2];
        let c3 = pix[3] * wb_norm[3];

        let lr =
            (cam2rgb[0][0] * c0 + cam2rgb[0][1] * c1 + cam2rgb[0][2] * c2 + cam2rgb[0][3] * c3)
                .clamp(floor, 65504.0);
        let lg =
            (cam2rgb[1][0] * c0 + cam2rgb[1][1] * c1 + cam2rgb[1][2] * c2 + cam2rgb[1][3] * c3)
                .clamp(floor, 65504.0);
        let lb =
            (cam2rgb[2][0] * c0 + cam2rgb[2][1] * c1 + cam2rgb[2][2] * c2 + cam2rgb[2][3] * c3)
                .clamp(floor, 65504.0);

        out.push([
            f16::from_f32(lr),
            f16::from_f32(lg),
            f16::from_f32(lb),
            f16::ONE,
        ]);
    }
    out
}
