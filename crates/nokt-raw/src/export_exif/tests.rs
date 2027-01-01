use super::*;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn encodes_exif_tiff_round_trippable_by_kamadak_exif_with_and_without_gps() -> TestResult {
    let sample = ExportExifData {
        make: Some("NIKON CORPORATION".into()),
        model: Some("NIKON Z 8".into()),
        artist: Some("Jane Doe".into()),
        copyright: Some("Copyright 2026".into()),
        image_description: Some("Dusk over harbor".into()),
        date_time: Some("2026:05:01 18:20:30".into()),
        date_time_original: Some("2026:05:01 18:20:30".into()),
        date_time_digitized: Some("2026:05:01 18:20:30".into()),
        exposure_time: Some((1, 250)),
        f_number: Some((28, 10)),
        iso: Some(800),
        focal_length: Some((50, 1)),
        focal_length_35mm: Some(50),
        exposure_bias: Some((-1, 3)),
        exposure_program: Some(3),
        metering_mode: Some(5),
        flash: Some(0),
        white_balance: Some(0),
        lens_make: Some("NIKON".into()),
        lens_model: Some("NIKKOR Z 50mm f/1.8 S".into()),
        gps: Some(ExportGpsData {
            lat_ref: 'N',
            lat: [(35, 1), (41, 1), (2200, 100)],
            lon_ref: 'E',
            lon: [(139, 1), (41, 1), (3000, 100)],
            alt_ref: Some(0),
            alt: Some((45, 1)),
        }),
    };
    assert_eq!(sample.capture_date_compact().as_deref(), Some("20260501"));

    // Without GPS
    let stripped_bytes = encode_exif_tiff_bytes(&sample, false, true, "Nokt");
    let parsed_no_gps = Reader::new().read_raw(stripped_bytes)?;
    assert_eq!(
        read_ascii_tag(&parsed_no_gps, Tag::Make).as_deref(),
        Some("NIKON CORPORATION")
    );
    assert_eq!(
        read_ascii_tag(&parsed_no_gps, Tag::Model).as_deref(),
        Some("NIKON Z 8")
    );
    assert_eq!(
        read_ascii_tag(&parsed_no_gps, Tag::Software).as_deref(),
        Some("Nokt")
    );
    assert_eq!(read_u16_tag(&parsed_no_gps, Tag::Orientation), Some(1));
    assert_eq!(
        read_rational_tag(&parsed_no_gps, Tag::ExposureTime),
        Some((1, 250))
    );
    assert_eq!(
        read_rational_tag(&parsed_no_gps, Tag::FNumber),
        Some((28, 10))
    );
    assert_eq!(
        read_u32_tag(&parsed_no_gps, Tag::PhotographicSensitivity),
        Some(800)
    );
    assert_eq!(
        read_ascii_tag(&parsed_no_gps, Tag::LensModel).as_deref(),
        Some("NIKKOR Z 50mm f/1.8 S")
    );
    assert_eq!(
        read_srational_tag(&parsed_no_gps, Tag::ExposureBiasValue),
        Some((-1, 3))
    );
    assert_eq!(read_u16_tag(&parsed_no_gps, Tag::ColorSpace), Some(1));
    assert!(read_gps(&parsed_no_gps).is_none());

    // With GPS and Display P3 (ColorSpace = 0xFFFF)
    let full_bytes = encode_exif_tiff_bytes(&sample, true, false, "Nokt");
    let parsed_full = Reader::new().read_raw(full_bytes)?;
    assert_eq!(read_u16_tag(&parsed_full, Tag::ColorSpace), Some(0xFFFF));
    let gps = read_gps(&parsed_full).ok_or("expected GPS")?;
    assert_eq!(gps.lat_ref, 'N');
    assert_eq!(gps.lon_ref, 'E');
    assert_eq!(gps.alt, Some((45, 1)));
    Ok(())
}

#[test]
fn export_fields_do_not_include_camera_private_data() -> TestResult {
    use image::ImageEncoder;
    let dir = tempfile::tempdir()?;
    let photo = dir.path().join("private.jpg");
    let mut bytes = b"II*\0\x08\0\0\0".to_vec();
    // IFD0 has two four-byte entries. Its ExifIFD begins after the next-IFD offset.
    write_ifd_block(
        &mut bytes,
        vec![
            RawIfdEntry::ascii(0x0110, "Z 8"),
            RawIfdEntry::long(0x8769, 8 + 2 + 2 * 12 + 4),
        ],
    );
    write_ifd_block(
        &mut bytes,
        vec![RawIfdEntry::bytes(
            0x927c,
            TYPE_UNDEFINED,
            b"private maker data",
        )],
    );
    let source = Reader::new().read_raw(bytes.clone())?;
    assert!(source.get_field(Tag::MakerNote, In::PRIMARY).is_some());
    let mut enc = image::codecs::jpeg::JpegEncoder::new(File::create(&photo)?);
    enc.set_exif_metadata(bytes)?;
    enc.write_image(&[0; 12], 2, 2, image::ExtendedColorType::Rgb8)?;
    let data = read_export_exif(&photo)?.ok_or("common fields")?;
    let output = Reader::new().read_raw(encode_exif_tiff_bytes(&data, true, true, "Nokt"))?;
    assert_eq!(read_ascii_tag(&output, Tag::Model).as_deref(), Some("Z 8"));
    assert!(output.get_field(Tag::MakerNote, In::PRIMARY).is_none());
    Ok(())
}

#[test]
fn reads_export_exif_from_source_jpeg_preserving_exact_rationals() -> TestResult {
    let dir = tempfile::tempdir()?;
    let photo = dir.path().join("shot.jpg");
    let spec = crate::test_fixtures::ExifSpec {
        orientation: 6,
        iso: 640,
        focal: (35, 1),
        f_number: (28, 10),
        exposure: (1, 250),
        ..Default::default()
    };
    std::fs::write(&photo, crate::test_fixtures::jpeg_with_exif(16, 8, &spec)?)?;

    let exif = read_export_exif(&photo)?.ok_or("missing exif")?;
    assert_eq!(exif.make.as_deref(), Some("NIKON CORPORATION"));
    assert_eq!(exif.model.as_deref(), Some("NIKON Z 30"));
    assert_eq!(exif.iso, Some(640));
    assert_eq!(exif.focal_length, Some((35, 1)));
    assert_eq!(exif.f_number, Some((28, 10)));
    assert_eq!(exif.exposure_time, Some((1, 250)));
    assert_eq!(exif.capture_date_compact().as_deref(), Some("20260501"));

    let encoded = encode_exif_tiff_bytes(&exif, false, true, "Nokt");
    let reparsed = Reader::new().read_raw(encoded)?;
    // Orientation must be normalized to 1 even though source was 6.
    assert_eq!(read_u16_tag(&reparsed, Tag::Orientation), Some(1));
    Ok(())
}

#[test]
fn oversized_ascii_tags_are_bounded_below_jpeg_app1_limit() -> TestResult {
    let huge = "摄影描述".repeat(10_000); // > 120 KiB UTF-8
    let sample = ExportExifData {
        image_description: Some(huge.clone()),
        artist: Some(huge.clone()),
        copyright: Some(huge),
        ..Default::default()
    };
    let encoded = encode_exif_tiff_bytes(&sample, false, true, "Nokt");
    assert!(
        encoded.len() < 16 * 1024,
        "encoded EXIF must remain well under JPEG 64 KiB APP1 limit, got {} bytes",
        encoded.len()
    );
    let reparsed = Reader::new().read_raw(encoded)?;
    let desc = read_ascii_tag(&reparsed, Tag::ImageDescription).ok_or("missing desc")?;
    assert!(!desc.is_empty() && desc.len() <= MAX_EXIF_ASCII_BYTES);
    Ok(())
}
