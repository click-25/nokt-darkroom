//! Embedded source profile → scene-linear sRGB. Never apply a monitor curve here.
use half::f16;
use moxcms::{ColorProfile, DataColorSpace, Layout, ToneReprCurve, TransformOptions};

#[derive(Debug, thiserror::Error)]
pub enum InputError {
    #[error("ICC: {0}")]
    Cms(#[from] moxcms::CmsError),
    #[error("Invalid or unsupported embedded ICC profile")]
    Unsupported,
}

pub(crate) fn linear_profile() -> ColorProfile {
    let mut p = ColorProfile::new_srgb();
    let trc = Some(ToneReprCurve::Parametric(vec![1.]));
    p.red_trc = trc.clone();
    p.green_trc = trc.clone();
    p.blue_trc = trc;
    p.cicp = None;
    p
}

/// Keep values outside the sRGB triangle in float for subsequent editing.
pub fn linearize(icc: &[u8], pixels: &[[u16; 4]]) -> Result<Vec<[f16; 4]>, InputError> {
    if icc.len() > 16 * 1024 * 1024 {
        return Err(InputError::Unsupported);
    }
    let p = ColorProfile::new_from_slice(icc)?;
    if p.is_matrix_shaper()
        && p.color_space == DataColorSpace::Rgb
        && p.lut_a_to_b_colorimetric.is_none()
        && p.lut_a_to_b_perceptual.is_none()
    {
        return matrix(&p, pixels);
    }
    let layout = match p.color_space {
        DataColorSpace::Rgb => Layout::Rgb,
        DataColorSpace::Gray => Layout::Gray,
        _ => return Err(InputError::Unsupported),
    };
    let transform = p.create_transform_f32(
        layout,
        &linear_profile(),
        Layout::Rgb,
        TransformOptions::default(),
    )?;
    let mut result = Vec::with_capacity(pixels.len());
    let mut src = Vec::with_capacity(4096 * 3);
    let mut dst = vec![0.; 4096 * 3];
    for chunk in pixels.chunks(4096) {
        src.clear();
        for px in chunk {
            src.push(px[0] as f32 / 65535.);
            if layout == Layout::Rgb {
                src.extend([px[1], px[2]].map(|x| x as f32 / 65535.));
            }
        }
        let row = &mut dst[..chunk.len() * 3];
        transform.transform(&src, row)?;
        if row.iter().any(|v| !v.is_finite() || v.abs() > 65504.) {
            return Err(InputError::Unsupported);
        }
        result.extend(
            chunk.iter().zip(row.as_chunks::<3>().0).map(|(px, rgb)| {
                [rgb[0], rgb[1], rgb[2], px[3] as f32 / 65535.].map(f16::from_f32)
            }),
        );
    }
    Ok(result)
}

fn matrix(p: &ColorProfile, pixels: &[[u16; 4]]) -> Result<Vec<[f16; 4]>, InputError> {
    let m = p
        .transform_matrix(&ColorProfile::new_srgb())
        .v
        .map(|r| r.map(|v| v as f32));
    if m.iter().flatten().any(|v| !v.is_finite() || v.abs() > 32.) {
        return Err(InputError::Unsupported);
    }
    let mut tables = Vec::with_capacity(3);
    for trc in [&p.red_trc, &p.green_trc, &p.blue_trc] {
        let curve = trc
            .as_ref()
            .ok_or(InputError::Unsupported)?
            .make_linear_evaluator()?;
        let table: Vec<_> = (0..=u16::MAX)
            .map(|i| curve.evaluate_value(i as f32 / 65535.))
            .collect();
        if table.iter().any(|v| !v.is_finite() || v.abs() > 16.) {
            return Err(InputError::Unsupported);
        }
        tables.push(table);
    }
    Ok(pixels
        .iter()
        .map(|px| {
            let r = tables[0][px[0] as usize];
            let g = tables[1][px[1] as usize];
            let b = tables[2][px[2] as usize];
            let [x, y, z] = m.map(|[a, b1, c]| a * r + b1 * g + c * b);
            [x, y, z, px[3] as f32 / 65535.].map(f16::from_f32)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wide_red_preserves_headroom_and_alpha() -> Result<(), Box<dyn std::error::Error>> {
        let color = linearize(&crate::display::display_p3_icc()?, &[[65535, 0, 0, 32768]])?[0];
        assert!((color[0].to_f32() - 1.225).abs() < 0.003);
        assert!(color[1].to_f32() < -0.04);
        assert_eq!(color[3].to_f32(), 0.5);
        assert!(linearize(&[0; 128], &[]).is_err());
        Ok(())
    }
}
