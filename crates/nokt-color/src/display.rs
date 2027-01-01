//! Output-only matrix/TRC or sampled ICC transforms for SDR monitors.
mod proof;
use moxcms::{ColorProfile, DataColorSpace, ProfileClass};

#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    #[error("Invalid ICC profile: {0}")]
    Parse(#[from] moxcms::CmsError),
    #[error("Unsupported monitor or proof ICC profile")]
    Unsupported,
}

/// The fourth element of the first row enables the profile. A zeroed
/// uniform selects the exact sRGB path. Sample curves on a squared grid
/// for extra precision close to black.
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
struct Header {
    matrix: [[f32; 4]; 3],
    curves: [[f32; 4]; 512],
}

#[derive(Debug, Clone)]
pub struct Monitor {
    header: Header,
    cube: Vec<[f32; 4]>,
}

impl Monitor {
    pub const HEADER_BYTES: u64 = std::mem::size_of::<Header>() as u64;
    pub const BUFFER_BYTES: u64 = Self::HEADER_BYTES + 16 * proof::COUNT as u64;

    pub fn header_bytes(&self) -> &[u8] {
        bytemuck::bytes_of(&self.header)
    }
    pub fn cube_bytes(&self) -> &[u8] {
        bytemuck::cast_slice(&self.cube)
    }

    /// A proof is a device round trip, followed by the active display transform.
    pub fn compose(
        monitor: Option<&[u8]>,
        proof: Option<&[u8]>,
        warning: bool,
    ) -> Result<Option<Self>, ProfileError> {
        let Some(proof) = proof else {
            return monitor.map(Self::parse).transpose();
        };
        let display = monitor
            .map(ColorProfile::new_from_slice)
            .transpose()?
            .unwrap_or_else(ColorProfile::new_srgb);
        proof::build(
            &display,
            Some(&ColorProfile::new_from_slice(proof)?),
            warning,
        )
        .map(Some)
    }

    pub fn parse(bytes: &[u8]) -> Result<Self, ProfileError> {
        let p = ColorProfile::new_from_slice(bytes)?;
        if p.profile_class != ProfileClass::DisplayDevice || p.color_space != DataColorSpace::Rgb {
            return Err(ProfileError::Unsupported);
        }
        if !p.is_matrix_shaper()
            || p.pcs != DataColorSpace::Xyz
            || p.lut_b_to_a_colorimetric.is_some()
            || p.lut_b_to_a_perceptual.is_some()
            || p.lut_b_to_a_saturation.is_some()
        {
            return proof::build(&p, None, false);
        }
        let matrix = ColorProfile::new_srgb()
            .transform_matrix(&p)
            .v
            .map(|[a, b, c]| [a as f32, b as f32, c as f32, 1.]);
        if matrix.iter().any(|r| {
            !r.iter().all(|v| v.abs() <= 8.) || !(0.5..1.5).contains(&(r[0] + r[1] + r[2]))
        }) {
            return Err(ProfileError::Unsupported);
        }
        let mut curves = [[0.; 4]; 512];
        for (c, trc) in [p.red_trc, p.green_trc, p.blue_trc].into_iter().enumerate() {
            let curve = trc
                .ok_or(ProfileError::Unsupported)?
                .make_gamma_evaluator()?;
            let mut prev = 0.;
            for (i, row) in curves.iter_mut().enumerate() {
                let v = curve.evaluate_value((i as f32 / 511.).powi(2));
                if !v.is_finite() || v < prev - 0.001 || !(-0.01..=1.01).contains(&v) {
                    return Err(ProfileError::Unsupported);
                }
                row[c] = v.clamp(0., 1.);
                prev = v;
            }
            if curves[511][c] - curves[0][c] < 0.5 {
                return Err(ProfileError::Unsupported);
            }
        }
        Ok(Self {
            header: Header { matrix, curves },
            cube: Vec::new(),
        })
    }

    #[must_use]
    pub fn encode(&self, rgb: [f32; 3]) -> [f32; 3] {
        if !self.cube.is_empty() {
            return proof::sample(self, rgb);
        }
        std::array::from_fn(|c| {
            let [a, b, d, _] = self.header.matrix[c];
            let t = (a * rgb[0] + b * rgb[1] + d * rgb[2]).clamp(0., 1.).sqrt() * 511.;
            let i = t as usize;
            self.header.curves[i][c] * (1. - t.fract())
                + self.header.curves[(i + 1).min(511)][c] * t.fract()
        })
    }
}

/// Use the ICC matrix and TRCs without a competing cinema P3 CICP tag.
pub fn display_p3_icc() -> Result<Vec<u8>, ProfileError> {
    let mut p = ColorProfile::new_display_p3();
    p.cicp = None;
    Ok(encode_rgb_icc(&p)?)
}

/// ICC v4 profile size includes the final alignment padding. libpng rejects
/// unaligned lengths and requires the canonical D50 PCS illuminant.
pub fn encode_rgb_icc(profile: &ColorProfile) -> Result<Vec<u8>, moxcms::CmsError> {
    let mut bytes = profile.encode()?;
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    let length = bytes.len() as u32;
    bytes[..4].copy_from_slice(&length.to_be_bytes());
    bytes[68..80].copy_from_slice(&[0, 0, 0xf6, 0xd6, 0, 1, 0, 0, 0, 0, 0xd3, 0x2d]);
    Ok(bytes)
}

#[must_use]
pub fn display_p3(rgb: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = rgb;
    [
        0.822462 * r + 0.177538 * g,
        0.0331942 * r + 0.9668058 * g,
        0.0170826 * r + 0.0723974 * g + 0.91052 * b,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_monitor_curves_and_rejects_invalid_data() -> Result<(), Box<dyn std::error::Error>> {
        assert!(Monitor::parse(&[0; 128]).is_err());
        let p = ColorProfile::new_display_p3().encode()?;
        let monitor = Monitor::parse(&p)?;
        for rgb in [[1., 0., 0.], [0.1, 0.7, 0.25], [0.0001; 3], [1.; 3]] {
            for (a, b) in monitor
                .encode(rgb)
                .into_iter()
                .zip(display_p3(rgb).map(crate::linear_to_srgb))
            {
                assert!((a - b).abs() < 0.002, "{a} {b}");
            }
        }
        Ok(())
    }
}
