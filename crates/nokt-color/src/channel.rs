//! Shape-preserving channel edits with fixed black and white anchors.
use crate::{ControlPoint, ToneCurve};

pub fn samples(points: &[[f32; 2]]) -> [f32; 256] {
    if points.is_empty() {
        return std::array::from_fn(|i| i as f32 / 255.);
    }
    let mut knots = Vec::with_capacity(points.len() + 2);
    knots.push(ControlPoint::new(0., 0.));
    for &[x, y] in points {
        // Keep anchors distinct even for imported points inside the spline dedup tolerance.
        if (1e-5..=1. - 1e-5).contains(&x) {
            knots.push(ControlPoint::new(x, y));
        }
    }
    knots.push(ControlPoint::new(1., 1.));
    let curve = ToneCurve::from_points(knots);
    std::array::from_fn(|i| curve.evaluate(i as f32 / 255.))
}

pub fn lut(points: &[Vec<[f32; 2]>; 3]) -> [[f32; 4]; 256] {
    if points.iter().all(Vec::is_empty) {
        return [[0.; 4]; 256];
    }
    let [r, g, b] = points.each_ref().map(|p| samples(p));
    std::array::from_fn(|i| [r[i], g[i], b[i], 1.])
}

pub fn apply(mut rgb: [f32; 3], table: &[[f32; 4]; 256]) -> [f32; 3] {
    if table[0][3] > 0. {
        for (c, v) in rgb.iter_mut().enumerate() {
            if (0.0..1.0).contains(v) {
                let t = *v * 255.;
                let i = (t as usize).min(254);
                *v = table[i][c] + (table[i + 1][c] - table[i][c]) * (t - i as f32);
            }
        }
    }
    rgb
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_ramp_has_no_corner_at_midpoint() {
        let table = lut(&[vec![[0.5, 0.75]], vec![], vec![]]);
        let slope = |i: usize| (table[i + 1][0] - table[i][0]) * 255.;
        let jump = (slope(126) - slope(128)).abs();
        assert!(jump < 0.05, "slope jump {jump}");
        assert!(table.windows(2).all(|p| p[0][0] <= p[1][0]));
    }
}
