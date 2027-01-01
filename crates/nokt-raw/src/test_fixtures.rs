//! Deterministic in-memory JPEG/EXIF fixtures built without touching source media.

use std::io::Cursor;

use image::{ImageFormat, RgbImage};

pub(crate) struct ExifSpec<'a> {
    pub make: &'a str,
    pub model: &'a str,
    pub lens: &'a str,
    pub captured_at: &'a str,
    pub orientation: u16,
    pub iso: u32,
    pub focal: (u32, u32),
    pub f_number: (u32, u32),
    pub exposure: (u32, u32),
}

impl Default for ExifSpec<'_> {
    fn default() -> Self {
        Self {
            make: "NIKON CORPORATION",
            model: "NIKON Z 30",
            lens: "NIKKOR Z DX 16-50mm f/3.5-6.3 VR",
            captured_at: "2026:05:01 10:20:30",
            orientation: 1,
            iso: 400,
            focal: (35, 1),
            f_number: (28, 10),
            exposure: (1, 250),
        }
    }
}

fn push_u16(bytes: &mut Vec<u8>, value: u16) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn push_entry(bytes: &mut Vec<u8>, tag: u16, field_type: u16, count: u32, value_or_offset: u32) {
    push_u16(bytes, tag);
    push_u16(bytes, field_type);
    push_u32(bytes, count);
    push_u32(bytes, value_or_offset);
}

fn ascii_blob(text: &str) -> Vec<u8> {
    let mut blob = text.as_bytes().to_vec();
    blob.push(0);
    blob
}

fn build_tiff(spec: &ExifSpec<'_>) -> Vec<u8> {
    const ASCII: u16 = 2;
    const SHORT: u16 = 3;
    const LONG: u16 = 4;
    const RATIONAL: u16 = 5;

    let make = ascii_blob(spec.make);
    let model = ascii_blob(spec.model);
    let lens = ascii_blob(spec.lens);
    let captured = ascii_blob(spec.captured_at);

    const IFD0_OFFSET: u32 = 8;
    const IFD0_ENTRIES: u32 = 4;
    const IFD0_SIZE: u32 = 2 + IFD0_ENTRIES * 12 + 4;
    const EXIF_IFD_OFFSET: u32 = IFD0_OFFSET + IFD0_SIZE;
    const EXIF_ENTRIES: u32 = 6;
    const EXIF_IFD_SIZE: u32 = 2 + EXIF_ENTRIES * 12 + 4;
    let mut data_offset = EXIF_IFD_OFFSET + EXIF_IFD_SIZE;

    let make_offset = data_offset;
    data_offset += u32::try_from(make.len()).unwrap_or(u32::MAX);
    let model_offset = data_offset;
    data_offset += u32::try_from(model.len()).unwrap_or(u32::MAX);
    let lens_offset = data_offset;
    data_offset += u32::try_from(lens.len()).unwrap_or(u32::MAX);
    let captured_offset = data_offset;
    data_offset += u32::try_from(captured.len()).unwrap_or(u32::MAX);
    let focal_offset = data_offset;
    data_offset += 8;
    let f_number_offset = data_offset;
    data_offset += 8;
    let exposure_offset = data_offset;

    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"II");
    push_u16(&mut tiff, 42);
    push_u32(&mut tiff, IFD0_OFFSET);

    push_u16(&mut tiff, u16::try_from(IFD0_ENTRIES).unwrap_or(0));
    push_entry(
        &mut tiff,
        0x010F,
        ASCII,
        u32::try_from(make.len()).unwrap_or(0),
        make_offset,
    );
    push_entry(
        &mut tiff,
        0x0110,
        ASCII,
        u32::try_from(model.len()).unwrap_or(0),
        model_offset,
    );
    push_entry(&mut tiff, 0x0112, SHORT, 1, u32::from(spec.orientation));
    push_entry(&mut tiff, 0x8769, LONG, 1, EXIF_IFD_OFFSET);
    push_u32(&mut tiff, 0);

    push_u16(&mut tiff, u16::try_from(EXIF_ENTRIES).unwrap_or(0));
    push_entry(&mut tiff, 0x829A, RATIONAL, 1, exposure_offset);
    push_entry(&mut tiff, 0x829D, RATIONAL, 1, f_number_offset);
    push_entry(&mut tiff, 0x8827, SHORT, 1, spec.iso);
    push_entry(
        &mut tiff,
        0x9003,
        ASCII,
        u32::try_from(captured.len()).unwrap_or(0),
        captured_offset,
    );
    push_entry(&mut tiff, 0x920A, RATIONAL, 1, focal_offset);
    push_entry(
        &mut tiff,
        0xA434,
        ASCII,
        u32::try_from(lens.len()).unwrap_or(0),
        lens_offset,
    );
    push_u32(&mut tiff, 0);

    tiff.extend_from_slice(&make);
    tiff.extend_from_slice(&model);
    tiff.extend_from_slice(&lens);
    tiff.extend_from_slice(&captured);
    push_u32(&mut tiff, spec.focal.0);
    push_u32(&mut tiff, spec.focal.1);
    push_u32(&mut tiff, spec.f_number.0);
    push_u32(&mut tiff, spec.f_number.1);
    push_u32(&mut tiff, spec.exposure.0);
    push_u32(&mut tiff, spec.exposure.1);
    tiff
}

pub(crate) fn jpeg_bytes(width: u32, height: u32) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let image = RgbImage::from_fn(width, height, |x, y| {
        image::Rgb([
            u8::try_from((x * 255) / width.max(1)).unwrap_or(0),
            u8::try_from((y * 255) / height.max(1)).unwrap_or(0),
            96,
        ])
    });
    let mut bytes = Vec::new();
    let mut cursor = Cursor::new(&mut bytes);
    image::DynamicImage::ImageRgb8(image).write_to(&mut cursor, ImageFormat::Jpeg)?;
    Ok(bytes)
}

pub(crate) fn jpeg_with_exif(
    width: u32,
    height: u32,
    spec: &ExifSpec<'_>,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let base = jpeg_bytes(width, height)?;
    if base.len() < 2 || base[0] != 0xFF || base[1] != 0xD8 {
        return Err("jpeg fixture missing SOI".into());
    }

    let tiff = build_tiff(spec);
    let payload_len = 6 + tiff.len();
    let segment_len = u16::try_from(payload_len + 2).map_err(|_| "EXIF fixture too large")?;

    let mut out = Vec::with_capacity(base.len() + payload_len + 4);
    out.extend_from_slice(&base[..2]);
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&segment_len.to_be_bytes());
    out.extend_from_slice(b"Exif\0\0");
    out.extend_from_slice(&tiff);
    out.extend_from_slice(&base[2..]);
    Ok(out)
}

pub(crate) fn tiff_with_orientation(orientation: u16) -> Vec<u8> {
    build_tiff(&ExifSpec {
        orientation,
        ..ExifSpec::default()
    })
}

pub(crate) fn png_bytes(width: u32, height: u32) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let image = RgbImage::from_pixel(width, height, image::Rgb([128, 128, 128]));
    let mut bytes = Vec::new();
    let mut cursor = Cursor::new(&mut bytes);
    image::DynamicImage::ImageRgb8(image).write_to(&mut cursor, ImageFormat::Png)?;
    Ok(bytes)
}
