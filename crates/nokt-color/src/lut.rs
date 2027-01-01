//! Pure Rust `.cube` 3D LUT parser and CPU trilinear sampler.

use thiserror::Error;

/// Errors produced while parsing a `.cube` 3D LUT.
#[derive(Debug, Error)]
pub enum LutError {
    #[error("missing LUT_3D_SIZE")]
    MissingSize,
    #[error("unsupported 1D LUT (expected 3D LUT)")]
    Unsupported1D,
    #[error("unsupported LUT input domain (only 0..1 is supported)")]
    UnsupportedDomain,
    #[error("LUT size {0} is out of supported range 2..=64")]
    InvalidSize(usize),
    #[error("expected {expected} RGB rows, found {actual}")]
    RowCount { expected: usize, actual: usize },
    #[error("invalid LUT data on line {line}: {detail}")]
    InvalidRow { line: usize, detail: String },
}

/// Parsed `.cube` 3D LUT with red varying fastest in file order.
#[derive(Debug, Clone, PartialEq)]
pub struct CubeLut {
    size: u32,
    data: Vec<[f32; 3]>,
}

fn parse_header_triplet(line: &str) -> Option<[f32; 3]> {
    let mut values = line.split_whitespace();
    let r = values.next()?.parse::<f32>().ok()?;
    let g = values.next()?.parse::<f32>().ok()?;
    let b = values.next()?.parse::<f32>().ok()?;
    (values.next().is_none() && [r, g, b].iter().all(|v| v.is_finite())).then_some([r, g, b])
}

/// Parses a `.cube` 3D LUT text. 1D LUTs and non-0..1 domains are rejected.
pub fn parse_cube(text: &str) -> Result<CubeLut, LutError> {
    let mut size: Option<u32> = None;
    let mut data = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line_no = index + 1;
        let line = raw.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let first = parts.next().unwrap_or_default();
        let upper = first.to_ascii_uppercase();
        match upper.as_str() {
            "TITLE" | "LUT_IN_VIDEO_RANGE" | "LUT_OUT_VIDEO_RANGE" => continue,
            "LUT_1D_SIZE" => return Err(LutError::Unsupported1D),
            "LUT_3D_SIZE" => {
                let parsed = parts
                    .next()
                    .and_then(|v| v.parse::<usize>().ok())
                    .ok_or_else(|| LutError::InvalidRow {
                        line: line_no,
                        detail: "invalid LUT_3D_SIZE".into(),
                    })?;
                size = Some(u32::try_from(parsed).map_err(|_| LutError::InvalidSize(parsed))?);
                continue;
            }
            "DOMAIN_MIN" | "DOMAIN_MAX" => {
                let expected = if upper == "DOMAIN_MIN" {
                    [0.0; 3]
                } else {
                    [1.0; 3]
                };
                let value = parse_header_triplet(line[first.len()..].trim()).ok_or_else(|| {
                    LutError::InvalidRow {
                        line: line_no,
                        detail: "invalid domain header".into(),
                    }
                })?;
                if value
                    .iter()
                    .zip(expected)
                    .any(|(actual, want)| (actual - want).abs() > 1e-6)
                {
                    return Err(LutError::UnsupportedDomain);
                }
                continue;
            }
            "LUT_3D_INPUT_RANGE" => {
                let min = parts.next().and_then(|v| v.parse::<f32>().ok());
                let max = parts.next().and_then(|v| v.parse::<f32>().ok());
                if min != Some(0.0) || max != Some(1.0) {
                    return Err(LutError::UnsupportedDomain);
                }
                continue;
            }
            _ => {}
        }
        if first.parse::<f32>().is_err() {
            continue;
        }
        let values = line
            .split_whitespace()
            .map(|value| value.parse::<f32>().ok().filter(|v| v.is_finite()))
            .collect::<Option<Vec<f32>>>();
        let Some(values) = values.filter(|values| values.len() == 3) else {
            return Err(LutError::InvalidRow {
                line: line_no,
                detail: "expected three finite RGB values".into(),
            });
        };
        data.push([values[0], values[1], values[2]]);
    }

    let size = size.ok_or(LutError::MissingSize)?;
    let side = usize::try_from(size).map_err(|_| LutError::InvalidSize(usize::MAX))?;
    if !(2..=64).contains(&side) {
        return Err(LutError::InvalidSize(side));
    }
    let expected = side
        .checked_mul(side)
        .and_then(|v| v.checked_mul(side))
        .ok_or(LutError::InvalidSize(side))?;
    if data.len() != expected {
        return Err(LutError::RowCount {
            expected,
            actual: data.len(),
        });
    }
    Ok(CubeLut { size, data })
}

impl CubeLut {
    /// Grid edge length (`2..=64`).
    #[must_use]
    pub const fn size(&self) -> u32 {
        self.size
    }

    /// Number of RGB entries (`size^3`).
    #[must_use]
    pub fn len(&self) -> usize {
        self.data.len()
    }

    /// Returns `true` when the LUT contains no entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    fn entry(&self, r: usize, g: usize, b: usize) -> [f32; 3] {
        let n = self.size as usize;
        self.data[r + g * n + b * n * n]
    }

    /// Samples the LUT with clamped trilinear interpolation on the `0..1` domain.
    #[must_use]
    pub fn sample(&self, rgb: [f32; 3]) -> [f32; 3] {
        let n = self.size as usize;
        let max_index = n - 1;
        let coord = rgb.map(|v| v.clamp(0.0, 1.0) * max_index as f32);
        let lo = coord.map(|v| (v.floor() as usize).min(max_index));
        let hi = lo.map(|v| (v + 1).min(max_index));
        let frac = coord.map(|v| {
            let f = v.floor();
            (v - f).clamp(0.0, 1.0)
        });
        let c000 = self.entry(lo[0], lo[1], lo[2]);
        let c100 = self.entry(hi[0], lo[1], lo[2]);
        let c010 = self.entry(lo[0], hi[1], lo[2]);
        let c110 = self.entry(hi[0], hi[1], lo[2]);
        let c001 = self.entry(lo[0], lo[1], hi[2]);
        let c101 = self.entry(hi[0], lo[1], hi[2]);
        let c011 = self.entry(lo[0], hi[1], hi[2]);
        let c111 = self.entry(hi[0], hi[1], hi[2]);
        let mix3 =
            |a: [f32; 3], b: [f32; 3], t: f32| std::array::from_fn(|c| a[c] + (b[c] - a[c]) * t);
        let x00 = mix3(c000, c100, frac[0]);
        let x10 = mix3(c010, c110, frac[0]);
        let x01 = mix3(c001, c101, frac[0]);
        let x11 = mix3(c011, c111, frac[0]);
        let y0 = mix3(x00, x10, frac[1]);
        let y1 = mix3(x01, x11, frac[1]);
        mix3(y0, y1, frac[2])
    }

    /// Packs entries as RGBA texels in 2D LUT-strip order (`x = R`, `y = B * N + G`).
    #[must_use]
    pub fn texture_pixels(&self) -> Vec<[f32; 4]> {
        let n = self.size as usize;
        let mut pixels = Vec::with_capacity(self.data.len());
        for b in 0..n {
            for g in 0..n {
                for r in 0..n {
                    let [red, green, blue] = self.entry(r, g, b);
                    pixels.push([red, green, blue, 1.0]);
                }
            }
        }
        pixels
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity_cube(n: u32) -> String {
        let mut text = format!("TITLE \"identity\"\nLUT_3D_SIZE {n}\n");
        for b in 0..n {
            for g in 0..n {
                for r in 0..n {
                    text.push_str(&format!(
                        "{} {} {}\n",
                        r as f32 / (n - 1) as f32,
                        g as f32 / (n - 1) as f32,
                        b as f32 / (n - 1) as f32
                    ));
                }
            }
        }
        text
    }

    #[test]
    fn parses_and_samples_identity_and_swapping_luts() -> Result<(), LutError> {
        let identity = parse_cube(&identity_cube(3))?;
        assert_eq!(identity.size(), 3);
        assert_eq!(identity.len(), 27);
        for rgb in [[0., 0., 0.], [1., 0., 0.], [0.2, 0.5, 0.9], [1.; 3]] {
            let sampled = identity.sample(rgb);
            for c in 0..3 {
                assert!((sampled[c] - rgb[c]).abs() < 1e-4);
            }
        }
        let mut swap = String::from("LUT_3D_SIZE 2\n");
        for b in 0..2 {
            for g in 0..2 {
                for r in 0..2 {
                    swap.push_str(&format!("{b} {g} {r}\n"));
                }
            }
        }
        let swap = parse_cube(&swap)?;
        assert_eq!(swap.sample([1., 0., 0.]), [0., 0., 1.]);
        assert_eq!(swap.sample([0., 1., 0.]), [0., 1., 0.]);
        assert_eq!(swap.texture_pixels()[1], [0., 0., 1., 1.]);
        Ok(())
    }

    #[test]
    fn rejects_invalid_headers_domains_and_counts() {
        assert!(matches!(
            parse_cube("LUT_1D_SIZE 16\n"),
            Err(LutError::Unsupported1D)
        ));
        assert!(matches!(
            parse_cube("LUT_3D_SIZE 2\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 2 2 2\n"),
            Err(LutError::UnsupportedDomain)
        ));
        assert!(matches!(
            parse_cube("LUT_3D_SIZE 1\n0 0 0\n"),
            Err(LutError::InvalidSize(1))
        ));
        assert!(matches!(
            parse_cube("LUT_3D_SIZE 2\n0 0 0\n1 1 1\n"),
            Err(LutError::RowCount {
                expected: 8,
                actual: 2
            })
        ));
        assert!(matches!(
            parse_cube(
                "LUT_3D_SIZE 2\n0 0 0\n1 1 1\n2 2 2\n3 3 3\n4 4 4\n5 5 5\n6 6 nope\n7 7 7\n"
            ),
            Err(LutError::InvalidRow { .. })
        ));
    }

    #[test]
    fn accepts_comments_metadata_and_standard_input_domain() -> Result<(), LutError> {
        let text = "\u{feff}# exported from darkroom\n\
            \n\
            TITLE \"identity 2\"\n\
            lut_3d_size 2 # size\n\
            LUT_3D_INPUT_RANGE 0 1\n\
            DOMAIN_MIN 0 0 0\n\
            DOMAIN_MAX 1 1 1\n\
            LUT_IN_VIDEO_RANGE\n\
            UNKNOWN_METADATA ignored\n\
            0 0 0 # black\n\
            1 0 0\n\
            0 1 0\n\
            1 1 0\n\
            0 0 1\n\
            1 0 1\n\
            0 1 1\n\
            1 1 1\n";
        let lut = parse_cube(text.trim_start_matches('\u{feff}'))?;
        assert_eq!(lut.size(), 2);
        assert_eq!(lut.len(), 8);
        assert!(!lut.is_empty());
        assert_eq!(lut.sample([1., 1., 1.]), [1., 1., 1.]);
        Ok(())
    }

    #[test]
    fn rejects_malformed_size_domain_and_nonfinite_rows() {
        assert!(matches!(
            parse_cube("LUT_3D_SIZE nope\n"),
            Err(LutError::InvalidRow { line: 1, .. })
        ));
        assert!(matches!(
            parse_cube("LUT_3D_SIZE 2\nDOMAIN_MIN 0 0\n"),
            Err(LutError::InvalidRow { line: 2, .. })
        ));
        assert!(matches!(
            parse_cube("LUT_3D_SIZE 2\nDOMAIN_MIN 0 0 0.1\n"),
            Err(LutError::UnsupportedDomain)
        ));
        assert!(matches!(
            parse_cube("LUT_3D_SIZE 2\nLUT_3D_INPUT_RANGE 0 2\n"),
            Err(LutError::UnsupportedDomain)
        ));
        assert!(matches!(
            parse_cube("LUT_3D_SIZE 2\nLUT_3D_INPUT_RANGE zero one\n"),
            Err(LutError::UnsupportedDomain)
        ));
        assert!(matches!(
            parse_cube("LUT_3D_SIZE 65\n0 0 0\n"),
            Err(LutError::InvalidSize(65))
        ));
        assert!(matches!(
            parse_cube("LUT_3D_SIZE 2\n0 0 0\n1 1 1\n2 2 2\n3 3 3\n4 4 4\n5 5 5\n6 6 inf\n7 7 7\n"),
            Err(LutError::InvalidRow { line: 8, .. })
        ));
    }

    #[test]
    fn trilinear_interpolation_is_exact_at_corners_and_clamped_at_edges() -> Result<(), LutError> {
        let mut text = String::from("LUT_3D_SIZE 2\n");
        for b in 0..2 {
            for g in 0..2 {
                for r in 0..2 {
                    let red = r as f32 * 0.5 + b as f32 * 0.25;
                    text.push_str(&format!("{red} {} {}\n", g as f32 * 0.8, r as f32));
                }
            }
        }
        let lut = parse_cube(&text)?;
        for r in 0..2 {
            for g in 0..2 {
                for b in 0..2 {
                    let (rf, gf, bf) = (r as f32, g as f32, b as f32);
                    let expected = [rf * 0.5 + bf * 0.25, gf * 0.8, rf];
                    assert_eq!(lut.sample([rf, gf, bf]), expected);
                }
            }
        }
        let center = lut.sample([0.5, 0.5, 0.5]);
        assert!((center[0] - 0.375).abs() < 1e-6);
        assert!((center[1] - 0.4).abs() < 1e-6);
        assert!((center[2] - 0.5).abs() < 1e-6);

        assert_eq!(lut.sample([-1., -2., -3.]), lut.sample([0., 0., 0.]));
        assert_eq!(lut.sample([2., 3., 4.]), lut.sample([1., 1., 1.]));
        Ok(())
    }

    #[test]
    fn texture_pixels_pack_red_fastest_then_green_then_blue() -> Result<(), LutError> {
        let mut text = String::from("LUT_3D_SIZE 2\n");
        for b in 0..2 {
            for g in 0..2 {
                for r in 0..2 {
                    let id = (r + 2 * g + 4 * b) as f32;
                    text.push_str(&format!("{id} 0 0\n"));
                }
            }
        }
        let lut = parse_cube(&text)?;
        let pixels = lut.texture_pixels();
        assert_eq!(pixels.len(), 8);
        for (index, pixel) in pixels.iter().enumerate() {
            assert_eq!(*pixel, [index as f32, 0., 0., 1.]);
        }
        Ok(())
    }
}
