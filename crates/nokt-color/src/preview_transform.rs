//! Deterministic CPU reference preview / analysis-snapshot transform.
//!
//! Mirrors `develop.wgsl` + `display_transform.wgsl` for standard sRGB output on a reduced
//! snapshot of the complete final composition (geometry corrections followed by crop). Spatial
//! filters (denoise/sharpen/clarity) are intentionally approximated away; this is an analysis
//! snapshot, never an export path. The real-time canvas and file export continue to share the
//! WGSL pipeline exclusively.

use half::f16;
use nokt_types::{EditParams, ImageDimensions, RawProfile, WorkingColorSpace};

use crate::DevelopUniforms;
use crate::geometry::Warp;
use crate::grading::before_lut;
use crate::lut::CubeLut;
use crate::rendering::{compress_gamut, render_display_linear};
use crate::transfer::linear_to_srgb_rgb;

/// Default long-edge size for AI vision snapshots.
pub const DEFAULT_SNAPSHOT_LONG_EDGE: u32 = 768;

/// Errors produced while rendering a CPU analysis snapshot.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PreviewError {
    #[error("analysis cancelled")]
    Cancelled,
    #[error("image dimensions are empty")]
    EmptyImage,
    #[error("pixel buffer length {actual} does not match expected {expected}")]
    BufferSizeMismatch { actual: usize, expected: usize },
    #[error("snapshot long edge must be greater than zero")]
    InvalidLongEdge,
}

/// Borrowed inputs for one analysis snapshot render.
pub struct PreviewRequest<'a> {
    pub dimensions: ImageDimensions,
    pub working_space: WorkingColorSpace,
    pub pixels: &'a [[f16; 4]],
    pub params: &'a EditParams,
    pub lut: Option<&'a CubeLut>,
    pub max_long_edge: u32,
}

/// Freshly rendered sRGB8 analysis snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewImage {
    pub dimensions: ImageDimensions,
    pub source_dimensions: ImageDimensions,
    pub working_space: WorkingColorSpace,
    /// Packed RGB8 sRGB display pixels, row-major.
    pub rgb8: Vec<u8>,
}

impl PreviewImage {
    #[must_use]
    pub fn pixel_count(&self) -> usize {
        self.dimensions.pixel_count()
    }

    #[must_use]
    pub fn pixel_rgb(&self, index: usize) -> Option<[u8; 3]> {
        let start = index.checked_mul(3)?;
        let slice = self.rgb8.get(start..start + 3)?;
        Some([slice[0], slice[1], slice[2]])
    }
}

fn sample_linear(pixels: &[[f16; 4]], dims: ImageDimensions, uv: [f32; 2]) -> [f32; 3] {
    let w = dims.width as i64;
    let h = dims.height as i64;
    if w <= 0 || h <= 0 {
        return [0.0; 3];
    }
    let px = (uv[0] * dims.width as f32 - 0.5).max(0.0);
    let py = (uv[1] * dims.height as f32 - 0.5).max(0.0);
    let max_x = w - 1;
    let max_y = h - 1;
    let x0 = (px.floor() as i64).clamp(0, max_x);
    let x1 = (px.ceil() as i64).clamp(0, max_x);
    let y0 = (py.floor() as i64).clamp(0, max_y);
    let y1 = (py.ceil() as i64).clamp(0, max_y);
    let fx = (px - px.floor()).clamp(0.0, 1.0);
    let fy = (py - py.floor()).clamp(0.0, 1.0);
    let fetch = |x: i64, y: i64| -> [f32; 3] {
        let idx = (y as usize) * dims.width as usize + x as usize;
        let p = pixels.get(idx).copied().unwrap_or([f16::ZERO; 4]);
        [p[0].to_f32(), p[1].to_f32(), p[2].to_f32()]
    };
    let a = fetch(x0, y0);
    let b = fetch(x1, y0);
    let c = fetch(x0, y1);
    let d = fetch(x1, y1);
    let top = [
        a[0] + (b[0] - a[0]) * fx,
        a[1] + (b[1] - a[1]) * fx,
        a[2] + (b[2] - a[2]) * fx,
    ];
    let bottom = [
        c[0] + (d[0] - c[0]) * fx,
        c[1] + (d[1] - c[1]) * fx,
        c[2] + (d[2] - c[2]) * fx,
    ];
    [
        top[0] + (bottom[0] - top[0]) * fy,
        top[1] + (bottom[1] - top[1]) * fy,
        top[2] + (bottom[2] - top[2]) * fy,
    ]
}

fn camera_luminance(y: f32, tone: &[f32; 32]) -> f32 {
    let pos = (y.max(1e-7).log2() + 12.0) * 2.0;
    if pos < 0.0 {
        return tone[0] * y * 4096.0;
    }
    if pos >= 31.0 {
        return 1.0 - (1.0 - tone[31]) * 2.0_f32.powf((31.0 - pos) * 0.5);
    }
    let i = (pos.floor() as usize).min(30);
    let frac = pos - i as f32;
    tone[i] + (tone[i + 1] - tone[i]) * frac
}

fn camera_render(rgb: [f32; 3], y: f32, point: &nokt_types::CameraMatch) -> [f32; 3] {
    let mapped = camera_luminance(y, &point.tone);
    let v = [rgb[0] / y - 1.0, rgb[2] / y - 1.0, 1.0];
    let r = point.chroma[0][0] * v[0] + point.chroma[0][1] * v[1] + point.chroma[0][2] * v[2];
    let b = point.chroma[1][0] * v[0] + point.chroma[1][1] * v[1] + point.chroma[1][2] * v[2];
    let g = -(0.2126 * r + 0.0722 * b) / 0.7152;
    compress_gamut(mapped, [r * mapped, g * mapped, b * mapped])
}

/// CPU mirror of the display exit `render_profile` for standard sRGB output.
#[must_use]
pub fn render_display_srgb_reference(rgb: [f32; 3], params: &EditParams) -> [f32; 3] {
    let y = crate::linear_luma(rgb);
    let display_linear = if y <= 1e-7 {
        [0.0; 3]
    } else if params.profile == RawProfile::Camera
        && let Some(point) = params.camera_match.filter(|m| m.is_valid())
    {
        camera_render(rgb, y, &point)
    } else {
        render_display_linear(rgb, params.profile)
    };
    linear_to_srgb_rgb(display_linear)
}

fn crop_pixel_rect(params: &EditParams, full: ImageDimensions) -> (u32, u32, u32, u32) {
    let w = full.width;
    let h = full.height;
    let [l, top, r, b] = params.crop;
    let x0 = ((w as f32 * l).round() as u32).min(w.saturating_sub(1));
    let y0 = ((h as f32 * top).round() as u32).min(h.saturating_sub(1));
    let cw = (w - x0)
        .saturating_sub((w as f32 * r).round() as u32)
        .max(1);
    let ch = (h - y0)
        .saturating_sub((h as f32 * b).round() as u32)
        .max(1);
    (x0, y0, cw, ch)
}

/// Maps the finished crop into source space for both vision and telemetry.
pub struct Composition<'a> {
    dimensions: ImageDimensions,
    pixels: &'a [[f16; 4]],
    params: EditParams,
    lut: Option<&'a CubeLut>,
    uniforms: DevelopUniforms,
    full: ImageDimensions,
    rect: (u32, u32, u32, u32),
    warp: Warp,
    lut_intensity: f32,
}

impl<'a> Composition<'a> {
    pub fn new(request: &PreviewRequest<'a>) -> Result<Self, PreviewError> {
        let dimensions = request.dimensions;
        if dimensions.is_empty() || dimensions.width == 0 || dimensions.height == 0 {
            return Err(PreviewError::EmptyImage);
        }
        if request.max_long_edge == 0 {
            return Err(PreviewError::InvalidLongEdge);
        }
        let expected = dimensions.pixel_count();
        if request.pixels.len() != expected {
            return Err(PreviewError::BufferSizeMismatch {
                actual: request.pixels.len(),
                expected,
            });
        }
        let params = request.params.clone().clamped();
        let full = params.geometry.output(dimensions);
        let (x0, y0, cw, ch) = crop_pixel_rect(&params, full);
        let aspect = dimensions.width as f32 / dimensions.height.max(1) as f32;
        let uniforms = DevelopUniforms::from_edit_params_with_aspect(&params, aspect);
        let warp = Warp::new(params.geometry, dimensions);
        let lut_intensity = (params.lut_intensity / 100.0).clamp(0.0, 1.0);

        Ok(Self {
            dimensions,
            pixels: request.pixels,
            params,
            lut: request.lut,
            uniforms,
            full,
            rect: (x0, y0, cw, ch),
            warp,
            lut_intensity,
        })
    }

    pub fn size(&self) -> ImageDimensions {
        ImageDimensions::new(self.rect.2, self.rect.3)
    }

    /// Coordinates in pixels measured from the top-left edge of the crop.
    pub fn sample(&self, x: f32, y: f32) -> ([f32; 3], [f32; 2]) {
        let qx = (self.rect.0 as f32 + x) / self.full.width as f32 * 2.0 - 1.0;
        let qy = (self.rect.1 as f32 + y) / self.full.height as f32 * 2.0 - 1.0;
        let mapped = self.warp.map([qx, qy]);
        let uv = [mapped[0] * 0.5 + 0.5, mapped[1] * 0.5 + 0.5];
        (sample_linear(self.pixels, self.dimensions, uv), uv)
    }

    /// Direct row access avoids interpolation and float roundoff for unwarped peak scans.
    pub fn source_row(&self, y: u32) -> Option<&[[f16; 4]]> {
        if self.params.geometry != nokt_types::Geometry::default() || y >= self.rect.3 {
            return None;
        }
        let start =
            (self.rect.1 + y) as usize * self.dimensions.width as usize + self.rect.0 as usize;
        self.pixels.get(start..start + self.rect.2 as usize)
    }

    pub fn display(&self, sample: [f32; 3], uv: [f32; 2]) -> [f32; 3] {
        let params = &self.params;
        let lut_intensity = self.lut_intensity;
        let w = self.dimensions.width as i32;
        let h = self.dimensions.height as i32;
        let x = ((uv[0] * w as f32).floor() as i32).clamp(0, w - 1);
        let y = ((uv[1] * h as f32).floor() as i32).clamp(0, h - 1);
        let read = |[i, j]: [i32; 2]| {
            let pixel = self.pixels[j as usize * w as usize + i as usize];
            [pixel[0].to_f32(), pixel[1].to_f32(), pixel[2].to_f32()]
        };
        let corrected = |pos, rgb| {
            if params.repairs.is_empty() && params.defringe == Default::default() {
                rgb
            } else {
                crate::retouch::source_at(&self.uniforms, [w, h], pos, rgb, read)
            }
        };
        // Colour range selection always samples the unmodified photograph.
        let original = sample;
        let sample = corrected([x, y], original);
        let mut developed = before_lut(sample, original, uv, &self.uniforms, |settings| {
            let luma = crate::linear_luma(sample);
            crate::detail::finishing_luma(settings, [x, y], [w, h], luma, &|i, j| {
                let pos = [i.clamp(0, w - 1), j.clamp(0, h - 1)];
                (corrected(pos, read(pos)), 1.)
            }) - luma
        });
        if let Some(lut) = self.lut {
            let mapped_lut = lut.sample(developed);
            developed = [
                developed[0] + (mapped_lut[0] - developed[0]) * lut_intensity,
                developed[1] + (mapped_lut[1] - developed[1]) * lut_intensity,
                developed[2] + (mapped_lut[2] - developed[2]) * lut_intensity,
            ];
        }
        developed = crate::retouch::finish(developed, uv, &self.uniforms);
        render_display_srgb_reference(developed, params)
    }
}

/// Renders a fresh sRGB8 analysis snapshot of the full finished composition.
///
/// The long edge is capped at `max_long_edge` and small images are never upscaled. Sampling
/// stays strictly inside the final cropped composition so cropped-out source markers cannot
/// leak into the snapshot.
pub fn render_preview(request: &PreviewRequest<'_>) -> Result<PreviewImage, PreviewError> {
    render_preview_cancellable(request, &|| false)
}

pub fn render_preview_cancellable(
    request: &PreviewRequest<'_>,
    cancel: &dyn Fn() -> bool,
) -> Result<PreviewImage, PreviewError> {
    let composition = Composition::new(request)?;
    let (_, _, cw, ch) = composition.rect;
    let long_edge = cw.max(ch);
    let scale = (request.max_long_edge as f32 / long_edge as f32).min(1.0);
    let pw = ((cw as f32 * scale).round() as u32).max(1);
    let ph = ((ch as f32 * scale).round() as u32).max(1);

    let mut rgb8 = Vec::with_capacity(pw as usize * ph as usize * 3);
    for py in 0..ph {
        if cancel() {
            return Err(PreviewError::Cancelled);
        }
        let y = (py as f32 + 0.5) * ch as f32 / ph as f32;
        for px in 0..pw {
            let x = (px as f32 + 0.5) * cw as f32 / pw as f32;
            let (sample, uv) = composition.sample(x, y);
            let srgb = composition.display(sample, uv);
            for channel in srgb {
                let encoded = (channel.clamp(0.0, 1.0) * 255.0).round() as u8;
                rgb8.push(encoded);
            }
        }
    }

    Ok(PreviewImage {
        dimensions: ImageDimensions::new(pw, ph),
        source_dimensions: request.dimensions,
        working_space: request.working_space,
        rgb8,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nokt_types::Geometry;

    fn image(w: u32, h: u32, rgba: impl Fn(u32, u32) -> [f32; 3]) -> Vec<[f16; 4]> {
        let mut pixels = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                let c = rgba(x, y);
                pixels.push([
                    f16::from_f32(c[0]),
                    f16::from_f32(c[1]),
                    f16::from_f32(c[2]),
                    f16::from_f32(1.0),
                ]);
            }
        }
        pixels
    }

    fn render(
        dims: ImageDimensions,
        pixels: &[[f16; 4]],
        params: &EditParams,
        lut: Option<&CubeLut>,
        max_edge: u32,
    ) -> Result<PreviewImage, PreviewError> {
        render_preview(&PreviewRequest {
            dimensions: dims,
            working_space: WorkingColorSpace::LinearSrgb,
            pixels,
            params,
            lut,
            max_long_edge: max_edge,
        })
    }

    #[test]
    fn neutral_preview_matches_linear_to_srgb_reference() -> Result<(), Box<dyn std::error::Error>>
    {
        let dims = ImageDimensions::new(2, 1);
        let pixels = image(2, 1, |x, _| {
            if x == 0 {
                [0.18, 0.18, 0.18]
            } else {
                [0.5, 0.25, 0.05]
            }
        });
        let out = render(dims, &pixels, &EditParams::neutral(), None, 768)?;
        assert_eq!(out.dimensions, dims);
        let gray = out.pixel_rgb(0).ok_or("pixel 0")?;
        let expected = (crate::linear_to_srgb(0.18) * 255.0).round() as u8;
        assert!((i16::from(gray[0]) - i16::from(expected)).abs() <= 1);
        let colored = out.pixel_rgb(1).ok_or("pixel 1")?;
        let expected_r = (crate::linear_to_srgb(0.5) * 255.0).round() as u8;
        assert!((i16::from(colored[0]) - i16::from(expected_r)).abs() <= 1);
        assert!(colored[0] > colored[1] && colored[1] > colored[2]);
        Ok(())
    }

    #[test]
    fn exposure_and_geometry_apply_to_snapshot() -> Result<(), Box<dyn std::error::Error>> {
        let dims = ImageDimensions::new(4, 2);
        let pixels = image(4, 2, |x, _| {
            if x < 2 {
                [0.1, 0.1, 0.1]
            } else {
                [0.4, 0.4, 0.4]
            }
        });
        let turned = EditParams {
            geometry: Geometry {
                turns: 1,
                ..Geometry::default()
            },
            ..EditParams::neutral()
        };
        let out = render(dims, &pixels, &turned, None, 768)?;
        // 90-degree turn swaps axes and flips columns into rows.
        assert_eq!(out.dimensions, ImageDimensions::new(2, 4));
        let top = out.pixel_rgb(0).ok_or("top")?[0];
        let bottom = out.pixel_rgb(3 * 2).ok_or("bottom")?[0];
        assert_ne!(top, bottom);
        Ok(())
    }

    #[test]
    fn crop_excludes_outside_markers_and_never_upscales() -> Result<(), Box<dyn std::error::Error>>
    {
        let dims = ImageDimensions::new(8, 4);
        let pixels = image(8, 4, |x, _| {
            if (2..6).contains(&x) {
                [0.0, 0.0, 0.0]
            } else {
                [1.0, 0.0, 0.0]
            }
        });
        let params = EditParams {
            crop: [0.25, 0.0, 0.25, 0.0],
            ..EditParams::neutral()
        };
        let out = render(dims, &pixels, &params, None, 8)?;
        assert_eq!(out.dimensions, ImageDimensions::new(4, 4));
        for i in 0..out.pixel_count() {
            let p = out.pixel_rgb(i).ok_or("pixel")?;
            assert!(p[0] < 40, "cropped-out marker leaked into snapshot: {p:?}");
        }
        Ok(())
    }

    #[test]
    fn long_edge_cap_preserves_aspect() -> Result<(), Box<dyn std::error::Error>> {
        let dims = ImageDimensions::new(1600, 900);
        let pixels = image(1600, 900, |_, _| [0.2, 0.3, 0.4]);
        for edge in [512, 768, 1024] {
            let out = render(dims, &pixels, &EditParams::neutral(), None, edge)?;
            assert_eq!(out.dimensions.width, edge);
            assert_eq!(
                out.dimensions.height,
                (edge as f32 * 900.0 / 1600.0).round() as u32
            );
        }
        Ok(())
    }

    #[test]
    fn cube_lut_blends_at_requested_strength() -> Result<(), Box<dyn std::error::Error>> {
        let lut = crate::lut::parse_cube(
            "LUT_3D_SIZE 2\n0 0 0\n0 0 1\n0 1 0\n0 1 1\n1 0 0\n1 0 1\n1 1 0\n1 1 1\n",
        )?;
        let dims = ImageDimensions::new(1, 1);
        let pixels = image(1, 1, |_, _| [0.5, 0.2, 0.1]);
        let params = EditParams {
            lut_intensity: 100.0,
            ..EditParams::neutral()
        };
        let full = render(dims, &pixels, &params, Some(&lut), 768)?;
        let half_params = EditParams {
            lut_intensity: 50.0,
            ..EditParams::neutral()
        };
        let half = render(dims, &pixels, &half_params, Some(&lut), 768)?;
        let base = render(dims, &pixels, &EditParams::neutral(), None, 768)?;
        let full_r = full.pixel_rgb(0).ok_or("pixel")?;
        let half_r = half.pixel_rgb(0).ok_or("pixel")?;
        let base_r = base.pixel_rgb(0).ok_or("pixel")?;
        assert!(
            full_r[2] > full_r[0],
            "swapped LUT should move red into blue"
        );
        assert!(half_r[2] > base_r[2] && half_r[2] < full_r[2]);
        Ok(())
    }
}
