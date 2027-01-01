//! Compact, ungraded scene-linear proxies. JPEG is only the storage codec.
//! Decode back into the original working space before the normal GPU upload.
use crate::{ImageDimensions, LinearImageF16, RawError, ThumbnailRgba8, WorkingColorSpace};
use half::f16;
use image::{ExtendedColorType, ImageFormat, ImageReader, codecs::jpeg::JpegEncoder};
use std::io::Cursor;

pub struct Encoded {
    pub range: [f32; 2],
    pub thumbnail: Vec<u8>,
    pub rgb: Vec<u8>,
    pub alpha: Vec<u8>,
}

fn invalid() -> RawError {
    RawError::DecodeFailed("Invalid offline preview".into())
}

// Map the scene range to JPEG codes. Reserve an exact black code, spend most
// codes on positive light, and preserve negative wide-gamut values and HDR.
struct Transfer {
    black: f32,
    scales: [f32; 2],
}

impl Transfer {
    fn new([low, high]: [f32; 2]) -> Result<Self, RawError> {
        if !(-65504.0..=0.0).contains(&low) || !(1.0..=65504.0).contains(&high) {
            return Err(invalid());
        }
        let neg = (-low * 80.).ln_1p();
        let pos = (high * 80.).ln_1p();
        let black = (255. * neg / (neg + pos))
            .round()
            .clamp(if low < 0. { 1. } else { 0. }, 48.);
        Ok(Self {
            black,
            scales: [
                if black > 0. { neg / black } else { 1. },
                pos / (255. - black),
            ],
        })
    }

    fn encode(&self, x: f32) -> u8 {
        let scale = self.scales[usize::from(x >= 0.)];
        (self.black + (x.abs() * 80.).ln_1p().copysign(x) / scale).round() as u8
    }

    fn decode(&self, code: u8) -> f16 {
        let x = f32::from(code) - self.black;
        let scale = self.scales[usize::from(x >= 0.)];
        let value = (x.abs() * scale).exp_m1().copysign(x) / 80.;
        f16::from_f32(value.clamp(f16::MIN.to_f32(), f16::MAX.to_f32()))
    }
}

fn jpeg(data: &[u8], d: ImageDimensions, quality: u8) -> Result<Vec<u8>, RawError> {
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, quality)
        .encode(data, d.width, d.height, ExtendedColorType::Rgb8)
        .map_err(|e| RawError::DecodeFailed(e.to_string()))?;
    Ok(out)
}

pub fn encode(
    image: &LinearImageF16,
    cover: &LinearImageF16,
    edge: u32,
) -> Result<Encoded, RawError> {
    let mut range = [0_f32, 1_f32];
    let mut opaque = true;
    for pixel in &image.pixels {
        for value in &pixel[..3] {
            let v = value.to_f32();
            if !v.is_finite() {
                return Err(invalid());
            }
            range[0] = range[0].min(v);
            range[1] = range[1].max(v);
        }
        opaque &= pixel[3] == f16::ONE;
    }
    let curve = Transfer::new(range)?;
    let lut: Vec<_> = (0..=u16::MAX)
        .map(|bits| curve.encode(f16::from_bits(bits).to_f32()))
        .collect();
    let mut rgb = Vec::with_capacity(image.pixels.len() * 3);
    let mut alpha = Vec::new();
    for px in &image.pixels {
        for v in &px[..3] {
            rgb.push(lut[usize::from(v.to_bits())]);
        }
        if !opaque {
            alpha.extend_from_slice(&px[3].to_le_bytes());
        }
    }
    let small = cover.downsample_max_edge(edge);
    let mut thumb = Vec::with_capacity(small.pixels.len() * 3);
    for px in &small.pixels {
        for v in &px[..3] {
            thumb.push((nokt_color::linear_to_srgb(v.to_f32()) * 255.).round() as u8);
        }
    }
    Ok(Encoded {
        range,
        alpha,
        thumbnail: jpeg(&thumb, small.dimensions, 85)?,
        rgb: jpeg(&rgb, image.dimensions, 94)?,
    })
}

fn read(bytes: &[u8], edge: u32) -> Result<image::DynamicImage, RawError> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(edge);
    limits.max_image_height = Some(edge);
    reader.limits(limits);
    reader.decode().map_err(|_| invalid())
}

pub fn thumbnail(bytes: &[u8], edge: u32) -> Result<ThumbnailRgba8, RawError> {
    Ok(ThumbnailRgba8::from_dynamic(read(bytes, edge)?, edge, 1))
}

pub fn decode(
    rgb: &[u8],
    alpha: &[u8],
    range: [f32; 2],
    dimensions: ImageDimensions,
    color: WorkingColorSpace,
    kelvin: Option<f32>,
) -> Result<LinearImageF16, RawError> {
    let curve = Transfer::new(range)?;
    let lut: Vec<_> = (0..=255).map(|i| curve.decode(i)).collect();
    let decoded = read(rgb, dimensions.width.max(dimensions.height))?;
    if decoded.width() != dimensions.width
        || decoded.height() != dimensions.height
        || (!alpha.is_empty() && alpha.len() != dimensions.pixel_count() * 2)
    {
        return Err(invalid());
    }
    let mut pixels = Vec::with_capacity(dimensions.pixel_count());
    for (i, px) in decoded.into_rgb8().pixels().enumerate() {
        let [r, g, b] = px.0.map(|v| lut[usize::from(v)]);
        let a = if alpha.is_empty() {
            f16::ONE
        } else {
            f16::from_le_bytes([alpha[i * 2], alpha[i * 2 + 1]])
        };
        pixels.push([r, g, b, a]);
    }
    LinearImageF16::new_with_as_shot(dimensions, color, kelvin, pixels)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_below_black_hdr_and_alpha_without_baking_edits() -> Result<(), RawError> {
        let dims = ImageDimensions::new(320, 200);
        let mut pixels = vec![[f16::ZERO; 4]; dims.pixel_count()];
        for (i, pixel) in pixels.iter_mut().enumerate() {
            let v = [-0.04, 0.0, 0.18, 2.3][i % 320 / 80];
            *pixel = [f16::from_f32(v); 4];
            pixel[3] = f16::from_f32((i % 256) as f32 / 255.);
        }
        let image = LinearImageF16::new_with_as_shot(
            dims,
            WorkingColorSpace::LinearSrgb,
            Some(4950.),
            pixels,
        )?;
        let e = encode(&image, &image, 96)?;
        assert!(e.rgb.len() < image.as_bytes().len() / 8);
        assert_eq!(thumbnail(&e.thumbnail, 96)?.dimensions.width, 96);
        let restored = decode(
            &e.rgb,
            &e.alpha,
            e.range,
            dims,
            image.working_space,
            image.as_shot_temperature_k,
        )?;
        assert_eq!(restored.as_shot_temperature_k, Some(4950.));
        for (a, b) in image.pixels.iter().zip(restored.pixels) {
            assert_eq!(a[3], b[3]);
            assert!((a[0].to_f32() - b[0].to_f32()).abs() < 0.001 + 0.03 * a[0].to_f32().abs());
        }
        assert!(decode(&e.rgb, &[], [0., f32::NAN], dims, image.working_space, None).is_err());
        assert!(
            decode(
                &e.rgb,
                &[],
                e.range,
                ImageDimensions::new(18, 18),
                image.working_space,
                None
            )
            .is_err()
        );
        Ok(())
    }
}
