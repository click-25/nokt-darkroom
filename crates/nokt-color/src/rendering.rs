//! Camera calibration helpers and CPU reference for the display pass.
use crate::linear_luma;
use nokt_types::RawProfile;

/// Reciprocal-temperature interpolation between Standard A and D65.
#[must_use]
pub fn interpolate_camera_matrix(
    a: [[f32; 3]; 3],
    d65: [[f32; 3]; 3],
    k: f32,
) -> Option<[[f32; 3]; 3]> {
    let t = ((k.recip() - 6504_f32.recip()) / (2856_f32.recip() - 6504_f32.recip())).clamp(0., 1.);
    let matrix =
        std::array::from_fn(|i| std::array::from_fn(|j| d65[i][j] + t * (a[i][j] - d65[i][j])));
    let [[a, b, c], [d, e, f], [g, h, i]] = matrix;
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    (det.is_finite() && det.abs() > 1e-6).then_some(matrix)
}

/// Repair only a single clipped channel whose two intact WB-balanced
/// neighbours agree. Never guess the colour of fully clipped whites.
#[inline]
#[must_use]
pub fn recover_neutral_highlight(sensor: [f32; 3], mut balanced: [f32; 3]) -> [f32; 3] {
    if sensor[0].max(sensor[1]).max(sensor[2]) < 0.98 {
        return balanced;
    }
    for i in 0..3 {
        let j = (i + 1) % 3;
        let k = (i + 2) % 3;
        if sensor[i] < 0.98 || sensor[j].max(sensor[k]) >= 0.98 {
            continue;
        }
        let mean = (balanced[j] + balanced[k]) * 0.5;
        if mean <= balanced[i] || mean <= 0.0 {
            continue;
        }
        let agreement = (1.0 - (balanced[j] - balanced[k]).abs() / (0.15 * mean)).max(0.);
        let weight = ((sensor[i] - 0.98) * 50.).min(1.) * agreement;
        balanced[i] += weight * (mean - balanced[i]);
    }
    balanced
}

/// Recover colour at the sensor, before the camera matrix. Estimate the clipped
/// plane relative to the two surviving planes from nearby darker samples.
/// Do not propagate across strong hue boundaries or invent fully lost structure.
#[must_use]
pub fn reconstruct_sensor(pixels: &[[f32; 3]], width: usize, index: usize) -> [f32; 3] {
    let Some(&p) = pixels.get(index) else {
        return [0.; 3];
    };
    if width == 0 || p[0].max(p[1]).max(p[2]) < 0.98 {
        return p;
    }
    let Some(c) = p.iter().position(|&v| v >= 0.98) else {
        return p;
    };
    let a = (c + 1) % 3;
    let b = (c + 2) % 3;
    let sum = p[a] + p[b];
    if p[a].max(p[b]) >= 0.98 || p[a].min(p[b]) < 0.02 || sum < 0.18 {
        return p;
    }
    let hue = p[a] / sum;
    let mut weight = 0.;
    let mut total = 0.;
    let mut squared = 0.;
    let mut count = 0;
    for distance in [1, 3, 8, 16] {
        for (dx, dy) in [
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (-1, 1),
            (1, -1),
            (-1, -1),
        ] {
            let Some(x) = (index % width).checked_add_signed(distance * dx) else {
                continue;
            };
            let Some(y) = (index / width).checked_add_signed(distance * dy) else {
                continue;
            };
            if x >= width || y >= pixels.len() / width {
                continue;
            }
            let q = pixels[y * width + x];
            let s = q[a] + q[b];
            if !(0.24..0.975).contains(&q[c]) || q[a].max(q[b]) >= 0.98 || s < 0.12 {
                continue;
            }
            let similarity = 1. - (q[a] / s - hue).abs() / 0.055;
            let estimate = q[c] * sum / s;
            if similarity <= 0. || !(0.8..2.5).contains(&estimate) {
                continue;
            }
            let w = similarity * similarity / distance as f32;
            weight += w;
            total += w * estimate;
            squared += w * estimate * estimate;
            count += 1;
        }
        if weight >= 3. {
            break;
        }
    }
    if count < 2 || weight < 0.08 {
        return p;
    }
    let mean = total / weight;
    let variance = (squared / weight - mean * mean).max(0.);
    let confidence = (1. - variance / 0.025).max(0.) * ((p[c] - 0.98) * 50.).min(1.);
    let mut repaired = p;
    repaired[c] += (mean.min(2.) - p[c]).max(0.) * confidence;
    repaired
}

/// Scale, power, chroma and warm-tone protection. Linear bypasses the look.
#[must_use]
pub const fn profile_parameters(profile: RawProfile) -> [f32; 4] {
    match profile {
        RawProfile::Linear => [0., 1., 1., 0.],
        RawProfile::Natural | RawProfile::Camera => [14.9, 1.65, 1.18, 0.4],
        RawProfile::Portrait => [9.4, 1.42, 1.02, 1.0],
        RawProfile::Landscape => [17.0, 1.72, 1.30, 0.3],
        RawProfile::Flat => [4.0, 1.12, 0.92, 0.0],
    }
}

/// Scene linear extended sRGB to display linear sRGB, before the sRGB OETF.
/// Map brightness once, then compress chroma along a constant-luma ray.
#[must_use]
pub fn render_display_linear(rgb: [f32; 3], profile: RawProfile) -> [f32; 3] {
    let [gain, power, chroma, protect] = profile_parameters(profile);
    if gain == 0. {
        return rgb.map(|v| v.clamp(0., 1.));
    }
    let y = linear_luma(rgb);
    if y <= 1e-7 {
        return [0.; 3];
    }
    let x = gain * y.powf(power);
    let mapped = x / (1. + x);
    let warm =
        ((rgb[0] - rgb[1]) / y * 4.).clamp(0., 1.) * ((rgb[1] - rgb[2]) / y * 5.).clamp(0., 1.);
    let sat = 1. + (chroma - 1.) * (1. - protect * warm);
    compress_gamut(mapped, rgb.map(|v| (v - y) * (mapped / y) * sat))
}

pub(crate) fn compress_gamut(mapped: f32, delta: [f32; 3]) -> [f32; 3] {
    let peak = delta.into_iter().fold(0_f32, f32::max);
    let trough = delta.into_iter().fold(0_f32, f32::min);
    let load = (peak / (1. - mapped).max(1e-6)).max(-trough / mapped.max(1e-8));
    let excess = (load - 0.82).max(0.);
    let scale = if load > 0.82 {
        (0.82 + 0.18 * excess / (0.18 + excess)) / load
    } else {
        1.
    };
    delta.map(|c| (mapped + c * scale).clamp(0., 1.))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_neutral_ramp_is_monotone_finite_and_rolls_off() {
        for profile in RawProfile::ALL {
            let mut prev = 0.;
            for i in 0..=1024 {
                let v = i as f32 / 64.;
                let [r, g, b] = render_display_linear([v; 3], profile);
                assert!(r.is_finite() && r >= prev && r <= 1.);
                assert!((r - g).abs() + (g - b).abs() < 1e-5);
                prev = r;
            }
        }
        assert!(render_display_linear([0.1; 3], RawProfile::Natural)[0] > 0.22);
        assert!(render_display_linear([2.; 3], RawProfile::Natural)[0] < 1.);
    }
    #[test]
    fn reconstructs_coloured_detail_without_crossing_hue_edges() {
        let mut pixels = [[0.90, 0.45, 0.225]; 25];
        pixels[12] = [1., 0.65, 0.325];
        let repaired = reconstruct_sensor(&pixels, 5, 12);
        assert!((repaired[0] - 1.30).abs() < 0.001);
        assert_eq!(repaired[1..], pixels[12][1..]);
        for p in [[1., 0.2, 0.6], [1., 1., 1.], [0.9, 0.6, 0.3], [1., 1., 0.3]] {
            pixels[12] = p;
            assert_eq!(reconstruct_sensor(&pixels, 5, 12), p);
        }
    }
    #[test]
    fn calibrated_matrix_and_recovery_are_bounded() -> Result<(), Box<dyn std::error::Error>> {
        let a = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
        let mut d = a;
        d[0][0] = 2.;
        assert_eq!(interpolate_camera_matrix(a, d, 2000.), Some(a));
        assert_eq!(interpolate_camera_matrix(a, d, 7000.), Some(d));
        let mid = interpolate_camera_matrix(a, d, 4000.).ok_or("matrix")?;
        assert!((1.0..2.0).contains(&mid[0][0]));
        assert!(interpolate_camera_matrix(a, [[0.; 3]; 3], 7000.).is_none());
        assert!((recover_neutral_highlight([0.7, 1., 0.8], [1.4, 1., 1.4])[1] - 1.4).abs() < 1e-5);
        for pixel in [[1., 1., 1.], [0.2, 1., 0.8], [0.1, 0.2, 0.3]] {
            assert_eq!(recover_neutral_highlight(pixel, pixel), pixel);
        }
        Ok(())
    }
}
