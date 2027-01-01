use std::io::Cursor;
use std::sync::mpsc;
use std::time::Duration;

use image::{ImageFormat, RgbImage};

use super::*;
use crate::metadata::exif_lines;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn push_u16(bytes: &mut Vec<u8>, value: u16) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn push_entry(bytes: &mut Vec<u8>, tag: u16, field_type: u16, count: u32, value: u32) {
    push_u16(bytes, tag);
    push_u16(bytes, field_type);
    push_u32(bytes, count);
    push_u32(bytes, value);
}

fn exif_jpeg(
    exposure: (u32, u32),
    orientation: u16,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    const ASCII: u16 = 2;
    const SHORT: u16 = 3;
    const LONG: u16 = 4;
    const RATIONAL: u16 = 5;

    let make = b"NIKON CORPORATION\0";
    let model = b"NIKON Z 30\0";
    let lens = b"NIKKOR Z DX 16-50mm f/3.5-6.3 VR\0";
    let captured = b"2026:05:01 10:20:30\0";

    const IFD0_OFFSET: u32 = 8;
    const EXIF_OFFSET: u32 = IFD0_OFFSET + 2 + 4 * 12 + 4;
    let mut cursor = EXIF_OFFSET + 2 + 6 * 12 + 4;
    let make_offset = cursor;
    cursor += u32::try_from(make.len()).unwrap_or(u32::MAX);
    let model_offset = cursor;
    cursor += u32::try_from(model.len()).unwrap_or(u32::MAX);
    let lens_offset = cursor;
    cursor += u32::try_from(lens.len()).unwrap_or(u32::MAX);
    let captured_offset = cursor;
    cursor += u32::try_from(captured.len()).unwrap_or(u32::MAX);
    let focal_offset = cursor;
    cursor += 8;
    let f_number_offset = cursor;
    cursor += 8;
    let exposure_offset = cursor;

    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"II");
    push_u16(&mut tiff, 42);
    push_u32(&mut tiff, IFD0_OFFSET);
    push_u16(&mut tiff, 4);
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
    push_entry(&mut tiff, 0x0112, SHORT, 1, u32::from(orientation));
    push_entry(&mut tiff, 0x8769, LONG, 1, EXIF_OFFSET);
    push_u32(&mut tiff, 0);

    push_u16(&mut tiff, 6);
    push_entry(&mut tiff, 0x829A, RATIONAL, 1, exposure_offset);
    push_entry(&mut tiff, 0x829D, RATIONAL, 1, f_number_offset);
    push_entry(&mut tiff, 0x8827, SHORT, 1, 400);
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

    tiff.extend_from_slice(make);
    tiff.extend_from_slice(model);
    tiff.extend_from_slice(lens);
    tiff.extend_from_slice(captured);
    push_u32(&mut tiff, 35);
    push_u32(&mut tiff, 1);
    push_u32(&mut tiff, 28);
    push_u32(&mut tiff, 10);
    push_u32(&mut tiff, exposure.0);
    push_u32(&mut tiff, exposure.1);

    let image = RgbImage::from_pixel(8, 8, image::Rgb([120, 130, 140]));
    let mut base = Vec::new();
    let mut base_cursor = Cursor::new(&mut base);
    image::DynamicImage::ImageRgb8(image).write_to(&mut base_cursor, ImageFormat::Jpeg)?;
    if base.len() < 2 {
        return Err("invalid jpeg".into());
    }
    let segment_len = u16::try_from(2 + 6 + tiff.len()).map_err(|_| "EXIF too large")?;
    let mut out = Vec::with_capacity(base.len() + 10 + tiff.len());
    out.extend_from_slice(&base[..2]);
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&segment_len.to_be_bytes());
    out.extend_from_slice(b"Exif\0\0");
    out.extend_from_slice(&tiff);
    out.extend_from_slice(&base[2..]);
    Ok(out)
}

fn plain_png() -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let image = RgbImage::from_pixel(4, 4, image::Rgb([128, 128, 128]));
    let mut bytes = Vec::new();
    let mut cursor = Cursor::new(&mut bytes);
    image::DynamicImage::ImageRgb8(image).write_to(&mut cursor, ImageFormat::Png)?;
    Ok(bytes)
}

#[test]
fn exif_lines_formats_camera_lens_and_shot_summary() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("shot.jpg");
    std::fs::write(&path, exif_jpeg((1, 250), 1)?)?;
    let lines = exif_lines(&path)?;
    assert_eq!(
        lines,
        "NIKON CORPORATION\nNIKON Z 30\nNIKKOR Z DX 16-50mm f/3.5-6.3 VR\n2026-05-01 10:20:30\n35 mm   ƒ/2.8   1/250 s   ISO 400"
    );

    let long_exposure = dir.path().join("long.jpg");
    std::fs::write(&long_exposure, exif_jpeg((2, 1), 1)?)?;
    let long_lines = exif_lines(&long_exposure)?;
    assert!(
        long_lines.contains("35 mm   ƒ/2.8   2 s   ISO 400"),
        "{long_lines}"
    );

    let plain = dir.path().join("plain.png");
    std::fs::write(&plain, plain_png()?)?;
    assert_eq!(exif_lines(&plain)?, "");
    assert!(matches!(
        exif_lines(&dir.path().join("missing.jpg")),
        Err(StateError::Raw(_))
    ));
    Ok(())
}

#[test]
fn metadata_worker_reports_errors_and_serializes_follow_up_requests() -> TestResult {
    let dir = tempfile::tempdir()?;
    let plain = dir.path().join("plain.png");
    std::fs::write(&plain, plain_png()?)?;
    let missing = dir.path().join("missing.jpg");

    let mut state = AppState::default();
    state.request_metadata(missing.clone(), 1);
    let (tx, rx) = mpsc::channel::<(i32, String)>();
    state.start_metadata(move |generation, text| {
        let _ = tx.send((generation, text));
    })?;

    state.request_metadata(missing.clone(), 1);
    let (generation, text) = rx.recv_timeout(Duration::from_secs(5))?;
    assert_eq!(generation, 1);
    assert!(!text.is_empty());

    state.request_metadata(plain.clone(), 2);
    let (generation, text) = rx.recv_timeout(Duration::from_secs(5))?;
    assert_eq!(generation, 2);
    assert_eq!(text, "");

    state.request_metadata(plain, 3);
    let (generation, text) = rx.recv_timeout(Duration::from_secs(5))?;
    assert_eq!(generation, 3);
    assert_eq!(text, "");
    Ok(())
}
