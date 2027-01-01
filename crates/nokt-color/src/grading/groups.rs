//! CPU reference for ordered mask composition in develop.wgsl.
use super::{DevelopUniforms, MaskUniforms, linear_luma, local, smoothstep};
use crate::mask_storage::{BLOCK, BOUNDS, STRIDE};

pub(super) fn apply(
    u: &DevelopUniforms,
    mut rgb: [f32; 3],
    source: [f32; 3],
    uv: [f32; 2],
    detail: &impl Fn([f32; 3]) -> f32,
) -> [f32; 3] {
    let count = (u.mask_meta[0] as usize).min(u.masks.len());
    let mut index = 0;
    while index < count {
        let mut base = u.masks[index];
        let opacity = base.header[3];
        base.header[3] = 1.;
        let luma = linear_luma(rgb);
        let mut alpha = coverage(u, &base, uv, source, luma);
        index += 1;
        while index < count && u.masks[index].adj_range[3] > 0.5 {
            let operand = &u.masks[index];
            if operand.header[1] > 0.5 {
                let value = coverage(u, operand, uv, source, luma);
                alpha = match operand.adj_range[3] as u32 {
                    1 => alpha.max(value),
                    2 => (alpha - value).max(0.),
                    _ => alpha.min(value),
                };
            }
            index += 1;
        }
        alpha *= opacity;
        if base.header[1] > 0.5 && alpha > 1e-5 {
            let [c, t, d, _] = base.adj_detail;
            let delta = if [c, t, d].iter().any(|v| v.abs() > 1e-6) {
                detail([c, t, d])
            } else {
                0.
            };
            rgb = local::adjust(rgb, &base, alpha, u.mask_meta[2] > 0.5, delta);
        }
    }
    rgb
}

fn coverage(
    u: &DevelopUniforms,
    mask: &MaskUniforms,
    uv: [f32; 2],
    source: [f32; 3],
    luma: f32,
) -> f32 {
    let aspect = u.mask_meta[1].max(0.01);
    let offset = mask.adj_detail[3] as usize;
    if mask.header[1] < 0.5 || mask.header[3] <= 1e-5 {
        return 0.;
    }
    let raw = match mask.header[0] as u32 {
        3 => brush(&u.data[offset..], mask, uv, aspect),
        5 => semantic(&u.data[offset..], mask, uv),
        _ => return local::coverage(uv, luma, mask, aspect, source, &[]),
    };
    let value = if mask.header[2] > 0.5 { 1. - raw } else { raw };
    (value * mask.header[3]).clamp(0., 1.)
}

fn semantic(data: &[u32], m: &MaskUniforms, [u, v]: [f32; 2]) -> f32 {
    let [w, h, _, _] = m.geom_a;
    let x = (u * w - 0.5).clamp(0., w - 1.);
    let y = (v * h - 0.5).clamp(0., h - 1.);
    let pixel = |x: f32, y: f32| {
        let i = y as usize * w as usize + x as usize;
        ((data[i / 4] >> ((i % 4) * 8)) & 255) as f32 / 255.
    };
    let row = |y| super::mix(pixel(x.floor(), y), pixel(x.ceil(), y), x.fract());
    super::mix(row(y.floor()), row(y.ceil()), y.fract())
}

fn brush(data: &[u32], m: &MaskUniforms, uv: [f32; 2], aspect: f32) -> f32 {
    let mut alpha = 0f32;
    let inner = 1. - m.geom_b[0].max(0.02);
    let n = m.geom_a[1] as usize;
    for start in (0..n).step_by(BLOCK) {
        let offset = start * STRIDE + start / BLOCK * BOUNDS;
        let bounds = &data[offset..offset + BOUNDS];
        if uv[0] < f32::from_bits(bounds[0])
            || uv[1] < f32::from_bits(bounds[1])
            || uv[0] > f32::from_bits(bounds[2])
            || uv[1] > f32::from_bits(bounds[3])
        {
            continue;
        }
        let lines = &data[offset + BOUNDS..][..(n - start).min(BLOCK) * STRIDE];
        for words in lines.as_chunks::<STRIDE>().0 {
            let [x, y, u, v, signed] = words.map(f32::from_bits);
            let (dx, dy) = ((u - x) * aspect, v - y);
            let (px, py) = ((uv[0] - x) * aspect, uv[1] - y);
            let t = ((px * dx + py * dy) / (dx * dx + dy * dy).max(1e-9)).clamp(0., 1.);
            let distance = (px - t * dx).hypot(py - t * dy) / signed.abs();
            let paint = 1. - smoothstep(inner, 1., distance);
            alpha = if signed < 0. {
                alpha.min(1. - paint)
            } else {
                alpha.max(paint)
            };
        }
    }
    alpha
}
