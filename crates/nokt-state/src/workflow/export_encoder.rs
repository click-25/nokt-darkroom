//! Full-resolution crop, Lanczos3 resize, output sharpening, ICC/EXIF embedding, and atomic write.

mod tiff_output;
use super::export_destination::OutputTarget;
use std::io::{self, Write};
use std::path::PathBuf;
use tiff_output::write_tiff_16;

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::codecs::webp::WebPEncoder;
use image::{ExtendedColorType, ImageBuffer, ImageEncoder, Rgb, RgbImage, RgbaImage};
use nokt_raw::{ExportExifData, encode_exif_tiff_bytes};
use nokt_types::{
    EditParams, ExportFormat, ExportMetadataPolicy, ExportOptions, ExportSharpening,
    ImageDimensions, OutputDepth,
};

use super::{WorkflowError, check};
use crate::CancellationToken;

/// Software tag embedded in exported EXIF metadata.
const EXPORT_SOFTWARE_TAG: &str = "Nokt";

/// Encodes the exact ICC color profile matching [`OutputDepth`].
pub(crate) fn icc_profile_bytes(depth: OutputDepth) -> Result<Vec<u8>, WorkflowError> {
    use moxcms::{ColorProfile, LocalizableString, ProfileText, ToneReprCurve};
    if depth.is_display_p3() {
        return nokt_color::display::display_p3_icc()
            .map_err(|e| WorkflowError::Profile(e.to_string()));
    }
    let mut p = ColorProfile::new_srgb();
    if depth.is_linear() {
        let linear = Some(ToneReprCurve::Parametric(vec![1.]));
        p.red_trc = linear.clone();
        p.green_trc = linear.clone();
        p.blue_trc = linear;
        p.cicp = None;
        p.description = Some(ProfileText::Localizable(vec![LocalizableString::new(
            "en".into(),
            "US".into(),
            "Linear sRGB".into(),
        )]));
    }
    nokt_color::display::encode_rgb_icc(&p).map_err(|e| WorkflowError::Profile(e.to_string()))
}

/// Crops an 8-bit RGBA GPU frame to RGB8, optionally resizes with Lanczos3, and sharpens.
fn prepare_rgb8(
    w: u32,
    h: u32,
    crop: [f32; 4],
    bytes: Vec<u8>,
    options: &ExportOptions,
) -> Result<RgbImage, WorkflowError> {
    let (x, y, cw, ch) = crop_rect(w, h, crop);
    let rgba = RgbaImage::from_raw(w, h, bytes).ok_or(WorkflowError::Size)?;
    let frame = image::DynamicImage::ImageRgba8(rgba);
    let mut rgb = if (cw, ch) == (w, h) {
        frame.into_rgb8()
    } else {
        let cropped = frame.crop_imm(x, y, cw, ch);
        drop(frame);
        cropped.into_rgb8()
    };
    let (dst_w, dst_h) = options.target_dimensions(cw, ch);
    if (dst_w, dst_h) != (cw, ch) {
        rgb = image::imageops::resize(&rgb, dst_w, dst_h, image::imageops::FilterType::Lanczos3);
    }
    if options.sharpening != ExportSharpening::None {
        apply_sharpen_rgb8(&mut rgb, options.sharpening.amount());
    }
    Ok(rgb)
}

/// Crops a 16-bit RGBA GPU frame to RGB16, optionally resizes with Lanczos3, and sharpens.
fn prepare_rgb16(
    w: u32,
    h: u32,
    crop: [f32; 4],
    bytes: Vec<u8>,
    options: &ExportOptions,
) -> Result<ImageBuffer<Rgb<u16>, Vec<u16>>, WorkflowError> {
    let expected = (w as usize).saturating_mul(h as usize).saturating_mul(8);
    if bytes.len() != expected {
        return Err(WorkflowError::Size);
    }
    let (x, y, cw, ch) = crop_rect(w, h, crop);
    let mut raw = Vec::with_capacity((cw as usize).saturating_mul(ch as usize).saturating_mul(3));
    for row in bytes
        .chunks_exact(w as usize * 8)
        .skip(y as usize)
        .take(ch as usize)
    {
        for pixel in row
            .as_chunks::<8>()
            .0
            .iter()
            .skip(x as usize)
            .take(cw as usize)
        {
            raw.extend(
                pixel[..6]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|v| u16::from_ne_bytes([v[0], v[1]])),
            );
        }
    }
    drop(bytes);
    let mut rgb =
        ImageBuffer::<Rgb<u16>, Vec<u16>>::from_raw(cw, ch, raw).ok_or(WorkflowError::Size)?;
    let (dst_w, dst_h) = options.target_dimensions(cw, ch);
    if (dst_w, dst_h) != (cw, ch) {
        rgb = image::imageops::resize(&rgb, dst_w, dst_h, image::imageops::FilterType::Lanczos3);
    }
    if options.sharpening != ExportSharpening::None {
        apply_sharpen_rgb16(&mut rgb, options.sharpening.amount());
    }
    Ok(rgb)
}

fn crop_rect(w: u32, h: u32, crop: [f32; 4]) -> (u32, u32, u32, u32) {
    let [l, top, r, b] = crop;
    let x = ((w as f32 * l).round() as u32).min(w.saturating_sub(1));
    let y = ((h as f32 * top).round() as u32).min(h.saturating_sub(1));
    let cw = (w - x).saturating_sub((w as f32 * r).round() as u32).max(1);
    let ch = (h - y).saturating_sub((h as f32 * b).round() as u32).max(1);
    (x, y, cw, ch)
}

/// Subtle luminance-preserving 3x3 Gaussian unsharp mask on 8-bit RGB output.
fn apply_sharpen_rgb8(img: &mut RgbImage, amount: f32) {
    let (w, h) = img.dimensions();
    if w < 3 || h < 3 || amount <= 1e-4 {
        return;
    }
    let luma: Vec<f32> = img
        .pixels()
        .map(|p| {
            (0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])) / 255.0
        })
        .collect();
    let stride = w as usize;
    for y in 1..(h as usize - 1) {
        let row = y * stride;
        for x in 1..(w as usize - 1) {
            let center = luma[row + x];
            let blur = (luma[row - stride + x - 1]
                + 2.0 * luma[row - stride + x]
                + luma[row - stride + x + 1]
                + 2.0 * luma[row + x - 1]
                + 4.0 * center
                + 2.0 * luma[row + x + 1]
                + luma[row + stride + x - 1]
                + 2.0 * luma[row + stride + x]
                + luma[row + stride + x + 1])
                * (1.0 / 16.0);
            let diff = center - blur;
            if diff.abs() <= 0.004 {
                continue;
            }
            let delta = diff * amount * 255.0;
            let px = img.get_pixel_mut(x as u32, y as u32);
            for c in 0..3 {
                px[c] = (f32::from(px[c]) + delta).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// Subtle luminance-preserving 3x3 Gaussian unsharp mask on 16-bit RGB output.
fn apply_sharpen_rgb16(img: &mut ImageBuffer<Rgb<u16>, Vec<u16>>, amount: f32) {
    let (w, h) = img.dimensions();
    if w < 3 || h < 3 || amount <= 1e-4 {
        return;
    }
    let inv = 1.0 / 65535.0;
    let luma: Vec<f32> = img
        .pixels()
        .map(|p| {
            (0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])) * inv
        })
        .collect();
    let stride = w as usize;
    for y in 1..(h as usize - 1) {
        let row = y * stride;
        for x in 1..(w as usize - 1) {
            let center = luma[row + x];
            let blur = (luma[row - stride + x - 1]
                + 2.0 * luma[row - stride + x]
                + luma[row - stride + x + 1]
                + 2.0 * luma[row + x - 1]
                + 4.0 * center
                + 2.0 * luma[row + x + 1]
                + luma[row + stride + x - 1]
                + 2.0 * luma[row + stride + x]
                + luma[row + stride + x + 1])
                * (1.0 / 16.0);
            let diff = center - blur;
            if diff.abs() <= 0.004 {
                continue;
            }
            let delta = diff * amount * 65535.0;
            let px = img.get_pixel_mut(x as u32, y as u32);
            for c in 0..3 {
                px[c] = (f32::from(px[c]) + delta).round().clamp(0.0, 65535.0) as u16;
            }
        }
    }
}

fn attach_metadata(
    enc: &mut impl ImageEncoder,
    icc_bytes: Vec<u8>,
    exif_bytes: Option<Vec<u8>>,
) -> Result<(), WorkflowError> {
    enc.set_icc_profile(icc_bytes)
        .map_err(image::ImageError::Unsupported)?;
    if let Some(exif_blob) = exif_bytes {
        enc.set_exif_metadata(exif_blob)
            .map_err(image::ImageError::Unsupported)?;
    }
    Ok(())
}

/// Crops, resizes, sharpens, embeds ICC + EXIF, and atomically writes the rendered frame to `dest`.
#[allow(clippy::too_many_arguments)]
pub(super) fn write_encoded_output(
    target: OutputTarget,
    options: &ExportOptions,
    depth: OutputDepth,
    dimensions: ImageDimensions,
    params: &EditParams,
    bytes: Vec<u8>,
    exif: Option<&ExportExifData>,
    token: &CancellationToken,
) -> Result<PathBuf, WorkflowError> {
    let out = params.geometry.output(dimensions);
    let (w, h) = (out.width, out.height);
    let opts = options.clone().sanitized();
    let icc_bytes = icc_profile_bytes(depth)?;
    let is_srgb = !depth.is_display_p3() && !depth.is_linear();
    let exif_bytes = match opts.metadata {
        ExportMetadataPolicy::StripAll => None,
        ExportMetadataPolicy::PreserveWithoutGps => Some(encode_exif_tiff_bytes(
            exif.unwrap_or(&ExportExifData::default()),
            false,
            is_srgb,
            EXPORT_SOFTWARE_TAG,
        )),
        ExportMetadataPolicy::PreserveAll => Some(encode_exif_tiff_bytes(
            exif.unwrap_or(&ExportExifData::default()),
            true,
            is_srgb,
            EXPORT_SOFTWARE_TAG,
        )),
    };

    check(token)?;
    let mut tmp = tempfile::NamedTempFile::new_in(target.parent())?;

    match opts.format {
        ExportFormat::Tiff => {
            let rgb16 = prepare_rgb16(w, h, params.crop, bytes, &opts)?;
            check(token)?;
            let mut buf = io::BufWriter::new(tmp.as_file_mut());
            write_tiff_16(&mut buf, &rgb16, &icc_bytes, exif, opts.metadata, is_srgb)?;
            buf.flush()?;
        }
        ExportFormat::Png if depth.is_16bit() => {
            let rgb16 = prepare_rgb16(w, h, params.crop, bytes, &opts)?;
            check(token)?;
            let (ew, eh) = rgb16.dimensions();
            // image accepts native-endian samples and performs the PNG endian conversion.
            let mut buf = io::BufWriter::new(tmp.as_file_mut());
            let mut enc = PngEncoder::new(&mut buf);
            attach_metadata(&mut enc, icc_bytes, exif_bytes)?;
            enc.write_image(
                bytemuck::cast_slice(rgb16.as_raw()),
                ew,
                eh,
                ExtendedColorType::Rgb16,
            )?;
            buf.flush()?;
        }
        ExportFormat::Png => {
            let rgb8 = prepare_rgb8(w, h, params.crop, bytes, &opts)?;
            check(token)?;
            let (ew, eh) = rgb8.dimensions();
            let mut buf = io::BufWriter::new(tmp.as_file_mut());
            let mut enc = PngEncoder::new(&mut buf);
            attach_metadata(&mut enc, icc_bytes, exif_bytes)?;
            enc.write_image(rgb8.as_raw(), ew, eh, ExtendedColorType::Rgb8)?;
            buf.flush()?;
        }
        ExportFormat::Jpeg => {
            let rgb8 = prepare_rgb8(w, h, params.crop, bytes, &opts)?;
            check(token)?;
            let (ew, eh) = rgb8.dimensions();
            let mut buf = io::BufWriter::new(tmp.as_file_mut());
            let mut enc = JpegEncoder::new_with_quality(&mut buf, opts.jpeg_quality);
            attach_metadata(&mut enc, icc_bytes, exif_bytes)?;
            enc.write_image(rgb8.as_raw(), ew, eh, ExtendedColorType::Rgb8)?;
            buf.flush()?;
        }
        ExportFormat::Heic | ExportFormat::Avif | ExportFormat::Jxl => {
            let rgb = prepare_rgb8(w, h, params.crop, bytes, &opts)?;
            check(token)?;
            let scratch = tempfile::tempdir()?;
            let png = scratch.path().join("pixels.png");
            let mut writer = io::BufWriter::new(std::fs::File::create(&png)?);
            let mut encoder = PngEncoder::new_with_quality(
                &mut writer,
                image::codecs::png::CompressionType::Fast,
                image::codecs::png::FilterType::NoFilter,
            );
            attach_metadata(&mut encoder, icc_bytes, exif_bytes)?;
            encoder.write_image(
                rgb.as_raw(),
                rgb.width(),
                rgb.height(),
                ExtendedColorType::Rgb8,
            )?;
            writer.flush()?;
            drop(writer);
            drop(rgb);
            let result = nokt_raw::encode_modern(opts.format, &png, tmp.as_file_mut(), &|| {
                token.is_cancelled()
            });
            check(token)?;
            result?;
        }
        ExportFormat::WebP => {
            let rgb8 = prepare_rgb8(w, h, params.crop, bytes, &opts)?;
            check(token)?;
            let (ew, eh) = rgb8.dimensions();
            let mut buf = io::BufWriter::new(tmp.as_file_mut());
            let mut enc = WebPEncoder::new_lossless(&mut buf);
            attach_metadata(&mut enc, icc_bytes, exif_bytes)?;
            enc.write_image(rgb8.as_raw(), ew, eh, ExtendedColorType::Rgb8)?;
            buf.flush()?;
        }
    }

    tmp.as_file().sync_all()?;
    check(token)?;
    target.publish(tmp)
}
