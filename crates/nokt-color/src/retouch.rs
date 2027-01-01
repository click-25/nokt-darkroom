//! Deterministic CPU counterpart of the source repair and final film stages in develop.wgsl.
use crate::{DevelopUniforms, linear_luma};
use bytemuck::{Pod, Zeroable};
use nokt_types::{EditParams, MAX_REPAIR_SPOTS, RepairMode};
use std::f32::consts::FRAC_1_SQRT_2 as D;

#[cfg(test)]
mod tests;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct RetouchUniforms {
    /// Squared-radius boundaries, signed shape, reserved.
    pub vignette: [f32; 4],
    /// Amplitude, number of noise cells per image height, roughness, source aspect.
    pub grain: [f32; 4],
    /// Purple / green suppression, number of repairs, reserved.
    pub correction: [f32; 4],
    /// Destination and donor UV, then radius, feather, opacity and healing flag.
    pub repairs: [[[f32; 4]; 2]; MAX_REPAIR_SPOTS],
}

impl RetouchUniforms {
    pub(crate) fn pack(p: &EditParams, aspect: f32) -> Self {
        let shape = p.vignette_shape;
        let mid = 0.15 + 0.018 * shape.midpoint;
        let half = (shape.feather * 0.01).max(0.005);
        let mut out = Self {
            vignette: [(mid - half).max(0.), mid + half, shape.roundness * 0.01, 0.],
            grain: [
                p.grain.amount * 0.01,
                3072. / (1. + p.grain.size * 0.075),
                p.grain.roughness * 0.01,
                aspect,
            ],
            correction: [
                p.defringe.purple * 0.01,
                p.defringe.green * 0.01,
                p.repairs.len() as f32,
                0.,
            ],
            repairs: [[[0.; 4]; 2]; MAX_REPAIR_SPOTS],
        };
        for (dst, s) in out.repairs.iter_mut().zip(&p.repairs) {
            dst[0] = [s.center[0], s.center[1], s.source[0], s.source[1]];
            dst[1] = [
                s.radius,
                s.feather * 0.01,
                s.opacity * 0.01,
                f32::from(s.mode == RepairMode::Heal),
            ];
        }
        out
    }
}

fn ramp(a: f32, b: f32, v: f32) -> f32 {
    let t = ((v - a) / (b - a)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn fringe_chroma([r, g, b]: [f32; 3]) -> [f32; 2] {
    [(r.min(b) - g).max(0.), (g - r.max(b)).max(0.)]
}

/// Only a local chroma peak on a contrast edge can be a fringe. Preserve linear luminance.
fn suppress_fringe(
    rgb: [f32; 3],
    sample: &impl Fn([i32; 2]) -> [f32; 3],
    [x, y]: [i32; 2],
    amount: [f32; 4],
) -> [f32; 3] {
    let excess = fringe_chroma(rgb);
    let idx = usize::from(excess[1] > 0.);
    if excess[idx] <= 1e-6 || amount[idx] == 0. {
        return rgb;
    }
    let y0 = linear_luma(rgb);
    let mut avg = 0.;
    let mut delta = 0.0_f32;
    for pos in [[x - 1, y], [x + 1, y], [x, y - 1], [x, y + 1]] {
        let n = sample(pos);
        avg += fringe_chroma(n)[idx] * 0.25;
        delta = delta.max((linear_luma(n) - y0).abs());
    }
    let edge = ramp(0.12, 0.55, delta / (y0.abs() + 0.04));
    let peak = ramp(0.08, 0.50, 1. - avg / excess[idx]);
    rgb.map(|v| lerp(v, y0, amount[idx] * edge * peak))
}

const RING: [[f32; 2]; 8] = [
    [1., 0.],
    [-1., 0.],
    [0., 1.],
    [0., -1.],
    [D, D],
    [-D, D],
    [D, -D],
    [-D, -D],
];

fn heal_offset(
    target: [i32; 2],
    source: [i32; 2],
    radius: f32,
    sample: &impl Fn([i32; 2]) -> [f32; 3],
) -> [f32; 3] {
    let mut shift = [0.; 3];
    for dir in RING {
        let [dx, dy] = dir.map(|d| (d * radius).round_ties_even() as i32);
        let a = sample([target[0] + dx, target[1] + dy]);
        let b = sample([source[0] + dx, source[1] + dy]);
        for i in 0..3 {
            shift[i] += (a[i] - b[i]) * 0.125;
        }
    }
    shift
}

/// Apply ordered repairs to a source tap. Donors and ring samples always read the original
/// linear image, so overlapping edits cannot recursively sample one another.
#[must_use]
pub fn source_at(
    u: &DevelopUniforms,
    dims: [i32; 2],
    pos: [i32; 2],
    rgb: [f32; 3],
    sample: impl Fn([i32; 2]) -> [f32; 3],
) -> [f32; 3] {
    let [w, h] = dims.map(|v| v.max(1));
    let read = |[x, y]: [i32; 2]| sample([x.clamp(0, w - 1), y.clamp(0, h - 1)]);
    let [x, y] = pos;
    let [fw, fh] = [w as f32, h as f32];
    let corr = u.retouch.correction;
    let mut result = suppress_fringe(rgb, &read, pos, corr);
    for &[anchors, settings] in u.retouch.repairs.iter().take(corr[2] as usize) {
        let [cx, cy, sx, sy] = anchors;
        let [radius, feather, opacity, heal] = settings;
        let dx = x as f32 + 0.5 - cx * fw;
        let dy = y as f32 + 0.5 - cy * fh;
        let r = (radius * fh).max(0.5);
        let distance = (dx * dx + dy * dy).sqrt() / r;
        if distance >= 1. || opacity <= 0. {
            continue;
        }
        let offset = [
            ((sx - cx) * fw).round_ties_even() as i32,
            ((sy - cy) * fh).round_ties_even() as i32,
        ];
        let donor = read([x + offset[0], y + offset[1]]);
        let shift = if heal > 0.5 {
            let center = [(cx * fw).floor() as i32, (cy * fh).floor() as i32];
            let source = [center[0] + offset[0], center[1] + offset[1]];
            heal_offset(center, source, (r + 1.).max(2.), &read)
        } else {
            [0.; 3]
        };
        let alpha = opacity * (1. - ramp(1. - feather.max(0.001), 1., distance));
        result = std::array::from_fn(|i| lerp(result[i], donor[i] + shift[i], alpha));
    }
    result
}

// Unsigned wraparound keeps the noise field stable across devices and frames.
fn lattice(x: u32, y: u32) -> f32 {
    let k = x.wrapping_mul(1597334677) ^ y.wrapping_mul(3812015801);
    let h = (k ^ (k >> 16)).wrapping_mul(2246822519);
    let h = (h ^ (h >> 13)).wrapping_mul(3266489917);
    ((h ^ (h >> 16)) & 65535) as f32 * (2. / 65535.) - 1.
}

fn noise(p: [f32; 2]) -> f32 {
    let [x, y] = p.map(|v| v as u32);
    let [tx, ty] = p.map(|v| ramp(0., 1., v.fract()));
    let row = |j| lerp(lattice(x, j), lattice(x + 1, j), tx);
    lerp(row(y), row(y + 1), ty)
}

/// Final linear-light stage, after creative LUT and before output gamut/transfer conversion.
#[must_use]
pub fn finish(mut rgb: [f32; 3], uv: [f32; 2], u: &DevelopUniforms) -> [f32; 3] {
    let vignette = u.grading_flags[1];
    let [amount, cells, roughness, aspect] = u.retouch.grain;
    if vignette.abs() > 1e-6 {
        let [start, end, shape, _] = u.retouch.vignette;
        let [x, y] = uv.map(|v| (v * 2. - 1.).powi(2));
        let circular = (x * aspect * aspect + y) / (aspect * aspect).min(1.);
        let adjusted = if shape < 0. { x.max(y) } else { circular };
        let falloff = ramp(start, end, lerp(x + y, adjusted, shape.abs()));
        let gain = (vignette * 1.6 * falloff).exp2();
        rgb = rgb.map(|v| v * gain);
    }
    if amount > 0. {
        let p = [uv[0] * aspect * cells, uv[1] * cells];
        let fine = noise([p[0] * 2. + 17., p[1] * 2. + 41.]);
        let value = noise(p) + fine * roughness * 1.5;
        let light = linear_luma(rgb).clamp(0., 1.);
        let delta = value * amount * 0.16 * (light * (1. - light)).sqrt();
        rgb = rgb.map(|v| v + delta);
    }
    let floor = if u.mask_meta[2] > 0.5 { -65504. } else { 0. };
    rgb.map(|v| v.clamp(floor, 65504.))
}
