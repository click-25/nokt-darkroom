//! Inverse mapping from corrected to original normalized coordinates, mirrored in display_transform.wgsl.
use bytemuck::{Pod, Zeroable};
use nokt_types::{Geometry, ImageDimensions};

#[repr(C)]
#[derive(Clone, Copy, Debug, Zeroable, Pod)]
pub struct Warp {
    pub matrix: [f32; 4],
    pub perspective: [f32; 4],
    pub radial: [f32; 4],
    pub radius: [f32; 4],
}
impl Warp {
    pub fn new(g: Geometry, dim: ImageDimensions) -> Self {
        let g = g.clamped();
        let out = g.output(dim);
        let (w, h) = (dim.width.max(1) as f32, dim.height.max(1) as f32);
        let (ow, oh) = (out.width as f32, out.height as f32);
        let (s, c) = g.angle.to_radians().sin_cos();
        let (s, c) = match g.turns {
            1 => (c, -s),
            2 => (-s, -c),
            3 => (-c, s),
            _ => (s, c),
        };
        let dx = if g.flip_x { -ow } else { ow };
        let dy = if g.flip_y { -oh } else { oh };
        let [a, b, k, f] = g.lens;
        let mut warp = Self {
            matrix: [dx * c / w, dy * s / w, -dx * s / h, dy * c / h],
            perspective: [
                g.horizontal * 0.003,
                g.vertical * 0.003,
                1.,
                (g.turns % 2) as f32,
            ],
            radial: [a, b, k, g.distortion * 0.001],
            radius: [
                w / w.min(h) * f,
                h / w.min(h) * f,
                w / w.hypot(h),
                h / w.hypot(h),
            ],
        };
        if g.angle == 0.
            && g.horizontal == 0.
            && g.vertical == 0.
            && g.lens == [0.; 4]
            && g.distortion == 0.
        {
            return warp;
        }
        // Shrink the sampled rectangle uniformly until its perimeter fits the source.
        let fits = |scale| {
            (0..=64).all(|i| {
                let t = i as f32 / 32. - 1.;
                [[t, 1.], [t, -1.], [1., t], [-1., t]].into_iter().all(|q| {
                    warp.map([q[0] * scale, q[1] * scale])
                        .iter()
                        .all(|v| v.abs() <= 1.)
                })
            })
        };
        if !fits(1.) {
            let (mut low, mut high) = (0., 1.);
            for _ in 0..16 {
                let mid = (low + high) * 0.5;
                if fits(mid) { low = mid } else { high = mid }
            }
            warp.perspective[2] = low * 0.9999;
        }
        warp
    }
    pub fn map(self, q: [f32; 2]) -> [f32; 2] {
        let [a, b, c, d] = self.matrix;
        let [x, y] = q.map(|v| v * self.perspective[2]);
        let den = 1. + x * self.perspective[0] + y * self.perspective[1];
        let (u, v) = ((a * x + b * y) / den, (c * x + d * y) / den);
        let r = (u * self.radius[0]).hypot(v * self.radius[1]);
        let [a, b, c, k] = self.radial;
        let scale = 1.
            + a * (r * r * r - 1.)
            + b * (r * r - 1.)
            + c * (r - 1.)
            + k * ((u * self.radius[2]).powi(2) + (v * self.radius[3]).powi(2));
        [u * scale, v * scale]
    }
}
/// Correct to the closest horizontal or vertical axis, independent of drag direction.
pub fn straighten(g: Geometry, dx: f32, dy: f32) -> f32 {
    if dx.hypot(dy) < 6. {
        return g.angle;
    }
    let delta = (dy.atan2(dx).to_degrees() + 45.).rem_euclid(90.) - 45.;
    (g.angle + if g.flip_x != g.flip_y { delta } else { -delta }).clamp(-45., 45.)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ruler_ignores_direction_and_compensates_flips() {
        let g = Geometry::default();
        let angle = straighten(g, 100., 10.);
        assert!((angle + 5.7106).abs() < 0.001);
        assert!((straighten(g, -100., -10.) - angle).abs() < 0.001);
        assert!((straighten(g, -10., 100.) - angle).abs() < 0.001);
        assert_eq!(
            straighten(Geometry { flip_x: true, ..g }, 100., 10.),
            -angle
        );
    }
    #[test]
    fn inverse_turn_and_bounded_corners() {
        let d = ImageDimensions::new(400, 600);
        let mut g = Geometry {
            turns: 1,
            ..Default::default()
        };
        assert_eq!(Warp::new(g, d).map([-1., -1.]), [-1., 1.]);
        g.angle = 31.;
        g.vertical = -70.;
        g.horizontal = 45.;
        g.distortion = 20.;
        let w = Warp::new(g, d);
        for x in -10..=10 {
            for y in -10..=10 {
                assert!(
                    w.map([x as f32 / 10., y as f32 / 10.])
                        .iter()
                        .all(|v| v.abs() <= 1.)
                );
            }
        }
    }

    #[test]
    fn straighten_ignores_short_drags_and_warp_bounds_all_rotations() {
        let g = Geometry {
            angle: 12.5,
            ..Default::default()
        };
        assert_eq!(straighten(g, 2.0, 2.0), 12.5);
        assert_eq!(straighten(g, 1.0, 1.0), 12.5);

        let dims = ImageDimensions::new(400, 600);
        for turns in 0..=3 {
            let geometry = Geometry {
                turns,
                angle: 15.0,
                distortion: 10.0,
                ..Default::default()
            };
            let warp = Warp::new(geometry, dims);
            let out = geometry.output(dims);
            for corner in [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]] {
                assert_eq!(
                    warp.perspective[3],
                    (turns % 2) as f32,
                    "perspective must encode odd turns"
                );
                let mapped = warp.map(corner);
                assert!(mapped.iter().all(|v| v.is_finite()));
                assert!(
                    mapped.iter().all(|v| v.abs() <= 1.0 + 1e-5),
                    "turns={turns} out={out:?} mapped={mapped:?}"
                );
            }
        }
    }
}
