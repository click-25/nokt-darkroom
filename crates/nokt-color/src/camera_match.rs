//! Per-photo global rendering from corresponding RAW / camera JPEG patches.
//! No spatial information survives in the fitted parameters.
use crate::{linear_luma, rendering::compress_gamut};
use nokt_types::CameraMatch;

type Pair = ([f32; 3], [f32; 3]);

fn relative(rgb: [f32; 3], y: f32) -> [f32; 3] {
    [rgb[0] / y - 1., rgb[2] / y - 1., 1.]
}

fn index(y: f32) -> f32 {
    (y.log2() + 12.) * 2.
}

fn lookup(y: f32, tone: &[f32; 32]) -> f32 {
    let pos = index(y);
    if pos < 0. {
        return tone[0] * y * 4096.;
    }
    if pos >= 31. {
        return 1. - (1. - tone[31]) * 2_f32.powf((31. - pos) * 0.5);
    }
    let i = pos as usize;
    tone[i] + (tone[i + 1] - tone[i]) * (pos - i as f32)
}

/// CPU reference of display_transform.wgsl, producing linear display RGB.
#[must_use]
pub fn render(rgb: [f32; 3], model: &CameraMatch) -> [f32; 3] {
    let y = linear_luma(rgb);
    if y <= 1e-7 {
        return [0.; 3];
    }
    let mapped = lookup(y, &model.tone);
    let [r, b, _] = relative(rgb, y);
    let [r, b] = model.chroma.map(|[a, c, d]| a * r + c * b + d);
    let g = -(0.2126 * r + 0.0722 * b) / 0.7152;
    compress_gamut(mapped, [r * mapped, g * mapped, b * mapped])
}

// Ridge regression towards identity. A scene with little colour diversity
// cannot justify a large rotation of unseen colours.
fn solve(mut rows: [[f64; 5]; 3]) -> [[f32; 3]; 2] {
    for i in 0..3 {
        let divisor = rows[i][i];
        for v in &mut rows[i] {
            *v /= divisor;
        }
        let pivot = rows[i];
        for (j, row) in rows.iter_mut().enumerate() {
            if j != i {
                let s = row[i];
                for (v, p) in row.iter_mut().zip(pivot) {
                    *v -= s * p;
                }
            }
        }
    }
    std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            let (lo, hi) = if i == j {
                (0.72, 1.75)
            } else if j == 2 {
                (-0.09, 0.09)
            } else {
                (-0.3, 0.3)
            };
            (rows[j][3 + i] as f32).clamp(lo, hi)
        })
    })
}

// Iteratively reduce the influence of spatial mismatches, clipped patches
// and a single dominant brightness band. Keep the neutral ridge prior.
fn robust_chroma(samples: &[(usize, [f32; 3], [f32; 2])]) -> [[f32; 3]; 2] {
    let mut counts = [0_u32; 32];
    for &(bin, _, _) in samples {
        counts[bin] += 1;
    }
    let mut estimate = [[1., 0., 0.], [0., 1., 0.]];
    for iteration in 0..3 {
        let mut rows = [[0_f64; 5]; 3];
        for (i, row) in rows.iter_mut().enumerate() {
            row[i] = if i == 2 { 35. } else { 4. };
            if i < 2 {
                row[3 + i] = row[i];
            }
        }

        for &(bin, x, [r, b]) in samples {
            let [pr, pb] = estimate.map(|[a, c, d]| a * x[0] + c * x[1] + d);
            let error = (pr - r).abs() + (pb - b).abs();
            let limit = if iteration == 0 { 0.32 } else { 0.10 };
            let weight = (limit / error.max(limit)).powi(2) * (80. / counts[bin] as f32).min(1.);
            for (row, v) in rows.iter_mut().zip(x) {
                for (cell, u) in row.iter_mut().zip([x[0], x[1], 1., r, b]) {
                    *cell += f64::from(weight * v * u);
                }
            }
        }
        estimate = solve(rows);
    }
    estimate
}

fn colour_error(rgb: [f32; 3], dst: [f32; 3]) -> f32 {
    rgb.into_iter()
        .zip(dst)
        .map(|(v, d)| (v.max(0.).sqrt() - d.max(0.).sqrt()).abs())
        .sum::<f32>()
        / 3.
}

/// Fit a smooth monotone tone scale and a constrained two-axis colour transform.
/// Reject mismatched framing, uninformative scenes and poor held-out predictions.
#[must_use]
pub fn fit(pairs: &[Pair]) -> Option<CameraMatch> {
    let mut bins: [Vec<f32>; 32] = std::array::from_fn(|_| Vec::new());
    let mut samples = Vec::new();
    let mut check = Vec::new();
    for (i, &(src, dst)) in pairs.iter().enumerate() {
        let y = linear_luma(src);
        let t = linear_luma(dst);
        if !(0.0004..4.).contains(&y)
            || !(0.0004..0.98).contains(&t)
            || !src.iter().chain(dst.iter()).all(|v| v.is_finite())
        {
            continue;
        }
        if i % 5 == 0 {
            check.push((src, dst));
            continue;
        }
        let bin = index(y).round().clamp(0., 31.) as usize;
        let odds = (t / (1. - t)).log2();
        // Store a residual, so unpopulated shadows and highlights smoothly
        // converge to the prior without clipping to the sampled range.
        let residual = odds - (14.9_f32.log2() + 1.65 * y.log2());
        if residual.abs() > 3. {
            continue;
        }
        bins[bin].push(residual);
        if y < 0.006 || t < 0.01 || dst.iter().any(|&v| v > 0.93) {
            continue;
        }
        let x = relative(src, y);
        let [r, b, _] = relative(dst, t);
        if (x[0] - r).abs() + (x[1] - b).abs() > 0.9 {
            continue;
        }
        samples.push((bin, x, [r, b]));
    }
    if check.len() < 48 || bins.iter().filter(|b| b.len() >= 8).count() < 4 {
        return None;
    }
    let mut residual = [0.; 32];
    for (i, bin) in bins.iter_mut().enumerate() {
        let n = bin.len();
        if n > 0 {
            bin.sort_unstable_by(f32::total_cmp);
            residual[i] = bin[n / 2].clamp(-2., 2.) * n as f32 / (n as f32 + 5.);
        }
    }
    let mut tone = [0.; 32];
    let mut previous = -32_f32;
    for (i, v) in tone.iter_mut().enumerate() {
        let adjustment = 0.25 * residual[i.saturating_sub(1)]
            + 0.5 * residual[i]
            + 0.25 * residual[(i + 1).min(31)];
        let logit = 14.9_f32.log2() + 1.65 * (i as f32 * 0.5 - 12.) + adjustment;
        previous = logit.max(previous + 0.2);
        *v = 1. / (1. + (-previous).exp2());
    }
    let model = CameraMatch {
        tone,
        chroma: robust_chroma(&samples),
    };
    if !model.is_valid() {
        return None;
    }
    let mut error = 0.;
    let mut colour = 0.;
    // Score shadow, midtone and bright patches separately so large skies
    // cannot hide a bad fit on the rest of the photograph.
    let mut zones = [(0u32, 0f32, 0f32); 3];
    for &(src, dst) in &check {
        let predicted = render(src, &model);
        let y = linear_luma(predicted);
        let t = linear_luma(dst);
        error += (y / t).log2().abs().min(3.);
        let score = colour_error(predicted, dst);
        colour += score;
        let prior = crate::rendering::render_display_linear(src, nokt_types::RawProfile::Natural);
        let zone = &mut zones[usize::from(t >= 0.08) + usize::from(t >= 0.55)];
        zone.0 += 1;
        zone.1 += score;
        zone.2 += colour_error(prior, dst);
    }
    for (count, trial, prior) in zones {
        if count >= 12 && trial > prior + 0.012 * count as f32 {
            return None;
        }
    }
    let n = check.len() as f32;
    (error / n < 0.48 && colour / n < 0.065).then_some(model)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn robust_across_dark_and_bright_scenes_with_mismatched_colour_patches()
    -> Result<(), Box<dyn std::error::Error>> {
        for offset in [-7., -5., -4.] {
            let mut pairs = Vec::new();
            for i in 0..1500 {
                let y = 2_f32.powf(offset + 3.8 * (i % 71) as f32 / 71.);
                let t = 10. * y.powf(1.5);
                let t = t / (1. + t);
                let mut dst = [t; 3];
                if i % 7 == 0 && t < 0.6 {
                    dst = [1.50 * t, (1. - 0.50 * 0.2126 / 0.7152) * t, t];
                }
                pairs.push(([y; 3], dst));
            }
            let m = fit(&pairs).ok_or("rejected stable scene")?;
            let rgb = render([0.12; 3], &m);
            assert!((rgb[0] - rgb[1]).abs() < 0.006, "{rgb:?}");
        }
        Ok(())
    }
    #[test]
    fn fit_learns_an_unseen_tone_and_rejects_unrelated_or_flat_inputs()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut pairs: Vec<Pair> = (0..1200)
            .map(|i| {
                let y = 2_f32.powf(-8. + 7. * (i % 73) as f32 / 73.);
                let t = 7. * y.powf(1.35);
                ([y; 3], [t / (1. + t); 3])
            })
            .collect();
        let m = fit(&pairs).ok_or("fit")?;
        let mut last = 0.;
        for i in 1..1024 {
            let y = i as f32 / 1024.;
            let [r, g, b] = render([y; 3], &m);
            assert!(r > last && (r - g).abs() + (g - b).abs() < 1e-4);
            last = r;
        }
        assert!((render([0.1; 3], &m)[0] - 0.238).abs() < 0.015);
        for (i, pair) in pairs.iter_mut().enumerate() {
            pair.1 = [if i % 2 == 0 { 0.02 } else { 0.7 }; 3];
        }
        assert!(fit(&pairs).is_none());
        assert!(fit(&[([0.1; 3], [0.2; 3]); 400]).is_none());
        Ok(())
    }
}
