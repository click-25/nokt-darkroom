//! Monotone cubic Hermite (Fritsch-Carlson) tone curve interpolation and LUT sampling.
//!
//! Guarantees zero overshoot between monotonic control points for smooth darkroom tone curves.

/// A 2D control point in normalized `[0.0, 1.0]` tone curve coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ControlPoint {
    pub x: f32,
    pub y: f32,
}

impl ControlPoint {
    /// Constructs a control point clamped to `[0.0, 1.0]`.
    #[must_use]
    pub fn new(x: f32, y: f32) -> Self {
        Self {
            x: x.clamp(0.0, 1.0),
            y: y.clamp(0.0, 1.0),
        }
    }
}

/// Deterministic monotone cubic Hermite tone curve.
#[derive(Debug, Clone, PartialEq)]
pub struct ToneCurve {
    points: Vec<ControlPoint>,
    tangents: Vec<f32>,
}

impl ToneCurve {
    /// Creates an identity curve from `(0, 0)` to `(1, 1)`.
    #[must_use]
    pub fn identity() -> Self {
        Self::from_points(vec![
            ControlPoint::new(0.0, 0.0),
            ControlPoint::new(1.0, 1.0),
        ])
    }

    /// Builds a monotone cubic Hermite curve from arbitrary control points.
    ///
    /// Points are sorted by `x`, deduplicated when too close, and fallback to
    /// identity if fewer than 2 distinct points remain.
    #[must_use]
    pub fn from_points(mut raw: Vec<ControlPoint>) -> Self {
        raw.sort_by(|a, b| a.x.total_cmp(&b.x));

        let mut points: Vec<ControlPoint> = Vec::with_capacity(raw.len());
        for pt in raw {
            let clamped = ControlPoint::new(pt.x, pt.y);
            if let Some(last) = points.last_mut()
                && (clamped.x - last.x).abs() < 1e-5
            {
                *last = clamped;
                continue;
            }
            points.push(clamped);
        }

        if points.len() < 2 {
            points = vec![ControlPoint::new(0.0, 0.0), ControlPoint::new(1.0, 1.0)];
        }

        let n = points.len();
        let mut dx = Vec::with_capacity(n - 1);
        let mut secant = Vec::with_capacity(n - 1);

        for i in 0..(n - 1) {
            let h = (points[i + 1].x - points[i].x).max(1e-6);
            dx.push(h);
            secant.push((points[i + 1].y - points[i].y) / h);
        }

        let mut tangents = vec![0.0_f32; n];
        tangents[0] = secant[0];
        tangents[n - 1] = secant[n - 2];

        for i in 1..(n - 1) {
            if secant[i - 1] * secant[i] <= 0.0 {
                tangents[i] = 0.0;
            } else {
                let w1 = 2.0 * dx[i] + dx[i - 1];
                let w2 = dx[i] + 2.0 * dx[i - 1];
                tangents[i] = (w1 + w2) / (w1 / secant[i - 1] + w2 / secant[i]);
            }
        }

        // Fritsch-Carlson monotonicity limiter to guarantee zero overshoot.
        for i in 0..(n - 1) {
            let d = secant[i];
            if d.abs() < 1e-6 {
                tangents[i] = 0.0;
                tangents[i + 1] = 0.0;
            } else {
                let alpha = tangents[i] / d;
                let beta = tangents[i + 1] / d;
                let radius = alpha.hypot(beta);
                if radius > 3.0 {
                    let scale = 3.0 / radius;
                    tangents[i] = scale * alpha * d;
                    tangents[i + 1] = scale * beta * d;
                }
            }
        }

        Self { points, tangents }
    }

    /// Evaluates the curve at normalized coordinate `x` in `[0.0, 1.0]`.
    #[must_use]
    pub fn evaluate(&self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        let first = self.points[0];
        if x <= first.x {
            return first.y;
        }
        let last_idx = self.points.len() - 1;
        let last = self.points[last_idx];
        if x >= last.x {
            return last.y;
        }

        // Find enclosing interval via binary search.
        let idx = match self.points.binary_search_by(|p| p.x.total_cmp(&x)) {
            Ok(exact) => return self.points[exact].y,
            Err(insert_pos) => insert_pos.saturating_sub(1),
        };

        let p0 = self.points[idx];
        let p1 = self.points[idx + 1];
        let h = (p1.x - p0.x).max(1e-6);
        let t = (x - p0.x) / h;
        let t2 = t * t;
        let t3 = t2 * t;

        let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
        let h10 = t3 - 2.0 * t2 + t;
        let h01 = -2.0 * t3 + 3.0 * t2;
        let h11 = t3 - t2;

        let y = h00 * p0.y
            + h10 * h * self.tangents[idx]
            + h01 * p1.y
            + h11 * h * self.tangents[idx + 1];

        y.clamp(0.0, 1.0)
    }

    /// Samples the curve into a uniformly spaced 1D LUT of length `len`.
    #[must_use]
    pub fn sample_lut(&self, len: usize) -> Vec<f32> {
        if len == 0 {
            return Vec::new();
        }
        if len == 1 {
            return vec![self.evaluate(0.0)];
        }
        let denom = (len - 1) as f32;
        (0..len).map(|i| self.evaluate(i as f32 / denom)).collect()
    }

    /// Returns `true` if the curve follows `y = x` within `1e-5` across the domain.
    #[must_use]
    pub fn is_identity(&self) -> bool {
        (0..=64).all(|i| {
            let x = i as f32 / 64.0;
            (self.evaluate(x) - x).abs() <= 1e-5
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_curve_evaluates_linearly() {
        let curve = ToneCurve::identity();
        let lut = curve.sample_lut(256);
        assert!(curve.is_identity());
        assert_eq!(lut.len(), 256);
        for (i, value) in lut.into_iter().enumerate() {
            assert!((value - i as f32 / 255.0).abs() < 1e-4);
        }
    }

    #[test]
    fn custom_points_override_identity_and_remain_monotone() {
        let curve = ToneCurve::from_points(vec![
            ControlPoint::new(0.0, 0.0),
            ControlPoint::new(0.5, 0.8),
            ControlPoint::new(1.0, 1.0),
        ]);
        assert!(!curve.is_identity());
        assert!(curve.evaluate(0.5) > 0.75);
        let lut = curve.sample_lut(256);
        assert!(lut.windows(2).all(|pair| pair[1] >= pair[0] - 1e-6));
    }

    #[test]
    fn s_curve_is_monotone_and_interpolates_control_points() {
        let curve = ToneCurve::from_points(vec![
            ControlPoint::new(0.0, 0.0),
            ControlPoint::new(0.25, 0.18),
            ControlPoint::new(0.50, 0.50),
            ControlPoint::new(0.75, 0.82),
            ControlPoint::new(1.0, 1.0),
        ]);

        assert!((curve.evaluate(0.25) - 0.18).abs() < 1e-5);
        assert!((curve.evaluate(0.50) - 0.50).abs() < 1e-5);
        assert!((curve.evaluate(0.75) - 0.82).abs() < 1e-5);

        let lut = curve.sample_lut(256);
        for pair in lut.windows(2) {
            assert!(pair[1] >= pair[0] - 1e-6, "tone curve must remain monotone");
        }
    }

    #[test]
    fn control_points_clamp_deduplicate_and_fall_back_to_identity() {
        let clamped = ControlPoint::new(-2.0, 3.0);
        assert_eq!(clamped, ControlPoint { x: 0.0, y: 1.0 });

        for empty in [Vec::new(), vec![ControlPoint::new(0.4, 0.6)]] {
            let curve = ToneCurve::from_points(empty);
            assert!(curve.is_identity());
        }

        let deduped = ToneCurve::from_points(vec![
            ControlPoint::new(0.5, 0.2),
            ControlPoint::new(0.5, 0.8),
            ControlPoint::new(0.0, 0.0),
            ControlPoint::new(1.0, 1.0),
        ]);
        assert!((deduped.evaluate(0.5) - 0.8).abs() < 1e-5);
        assert_eq!(deduped.evaluate(-1.0), 0.0);
        assert_eq!(deduped.evaluate(2.0), 1.0);
        assert!(deduped.sample_lut(0).is_empty());
        assert_eq!(deduped.sample_lut(1), vec![deduped.evaluate(0.0)]);
    }

    #[test]
    fn flat_and_non_monotone_control_points_stay_bounded_and_finite() {
        let curve = ToneCurve::from_points(vec![
            ControlPoint::new(0.0, 0.2),
            ControlPoint::new(0.3, 0.8),
            ControlPoint::new(0.6, 0.8),
            ControlPoint::new(0.8, 0.1),
            ControlPoint::new(1.0, 0.1),
        ]);
        let lut = curve.sample_lut(257);
        assert!(lut.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)));
        for i in 1..lut.len() {
            assert!((lut[i] - lut[i - 1]).abs() < 0.25);
        }
        let plateau = ToneCurve::from_points(vec![
            ControlPoint::new(0.0, 0.0),
            ControlPoint::new(0.5, 0.0),
            ControlPoint::new(1.0, 0.0),
        ]);
        assert_eq!(plateau.evaluate(0.25), 0.0);
        assert_eq!(plateau.evaluate(0.75), 0.0);
    }
}
