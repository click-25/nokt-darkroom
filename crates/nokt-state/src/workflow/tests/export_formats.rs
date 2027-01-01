use super::*;
use image::ImageDecoder;
use nokt_types::{
    ExportBitDepth, ExportColorSpace, ExportFormat, ExportMetadataPolicy, ExportOptions,
    ExportResizeMode, ExportSharpening,
};

fn fixture() -> Result<(tempfile::TempDir, impl Fn() -> ExportJob), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("DSC_0042.jpg");
    std::fs::write(&src, jpeg_with_exif_and_gps(128, 64)?)?;
    let registry = Arc::new(DecoderRegistry::default_v01());

    assert_eq!(read_photo_capture_date(&src).as_deref(), Some("20260715"));
    let make_job = move || ExportJob {
        originals: Originals::single(&src),
        decoder_slot: Default::default(),
        expected_card_photo: None,
        registry: Arc::clone(&registry),
        lut: None,
        path: src.clone(),
        params: EditParams::neutral(),
    };
    Ok((dir, make_job))
}

#[test]
fn jpeg_export_resizes_encodes_quality_and_strips_gps_by_default() -> TestResult {
    let (dir, make_job) = fixture()?;
    // Display P3 JPEG with resize + sharpening + PreserveWithoutGps
    let p3_jpg = dir.path().join("out_p3.jpg");
    let opts_p3 = ExportOptions {
        format: ExportFormat::Jpeg,
        color_space: ExportColorSpace::DisplayP3,
        jpeg_quality: 94,
        resize_mode: ExportResizeMode::LongEdge,
        resize_pixels: 64,
        dont_enlarge: true,
        sharpening: ExportSharpening::Standard,
        metadata: ExportMetadataPolicy::PreserveWithoutGps,
        ..ExportOptions::default()
    };
    make_job().run_with_options(
        p3_jpg.clone(),
        &CancellationToken::new(),
        &opts_p3,
        |_, _, d| {
            assert_eq!(d, OutputDepth::DisplayP3_8);
            Ok(vec![160u8; 128 * 64 * 4])
        },
    )?;
    assert_eq!(image::image_dimensions(&p3_jpg)?, (64, 32));
    let mut jpg_dec = image::codecs::jpeg::JpegDecoder::new(std::io::BufReader::new(
        std::fs::File::open(&p3_jpg)?,
    ))?;
    let jpg_icc = jpg_dec.icc_profile()?.ok_or("missing JPEG ICC")?;
    assert_eq!(
        normalize_icc(jpg_icc),
        normalize_icc(icc(OutputDepth::DisplayP3_8)?)
    );
    let jpg_exif = nokt_raw::read_export_exif(&p3_jpg)?.ok_or("missing JPEG EXIF")?;
    assert_eq!(jpg_exif.model.as_deref(), Some("NIKON Z 8"));
    assert_eq!(jpg_exif.iso, Some(400));
    assert_eq!(jpg_exif.exposure_time, Some((1, 500)));
    assert!(jpg_exif.gps.is_none(), "default policy must strip GPS");

    // JPEG quality 55 produces smaller output than quality 98 on patterned pixels
    let q_low = dir.path().join("q55.jpg");
    let q_high = dir.path().join("q98.jpg");
    let pattern: Vec<u8> = (0..(128 * 64))
        .flat_map(|i| {
            let v = ((i * 37) % 251) as u8;
            [v, v.wrapping_add(73), v.wrapping_mul(3), 255]
        })
        .collect();
    for (dest, q) in [(&q_low, 55u8), (&q_high, 98u8)] {
        let opts = ExportOptions {
            format: ExportFormat::Jpeg,
            jpeg_quality: q,
            metadata: ExportMetadataPolicy::StripAll,
            ..ExportOptions::default()
        };
        make_job().run_with_options(
            dest.clone(),
            &CancellationToken::new(),
            &opts,
            |_, _, _| Ok(pattern.clone()),
        )?;
    }
    assert!(std::fs::metadata(&q_low)?.len() < std::fs::metadata(&q_high)?.len());
    assert!(nokt_raw::read_export_exif(&q_low)?.is_none());
    Ok(())
}

#[test]
fn png_and_webp_export_preserve_color_samples_icc_and_selected_metadata() -> TestResult {
    let (dir, make_job) = fixture()?;
    // PNG 16-bit Display P3 with PreserveAll (keeps GPS + ICC)
    let png16 = dir.path().join("out16.png");
    let opts_png16 = ExportOptions {
        format: ExportFormat::Png,
        color_space: ExportColorSpace::DisplayP3,
        bit_depth: ExportBitDepth::Bits16,
        metadata: ExportMetadataPolicy::PreserveAll,
        ..ExportOptions::default()
    };
    make_job().run_with_options(
        png16.clone(),
        &CancellationToken::new(),
        &opts_png16,
        |_, _, d| {
            assert_eq!(d, OutputDepth::DisplayP3_16);
            Ok([1000u16, 20000, 50000, 65535]
                .map(u16::to_ne_bytes)
                .concat()
                .repeat(128 * 64))
        },
    )?;
    let mut png_dec =
        image::codecs::png::PngDecoder::new(std::io::BufReader::new(std::fs::File::open(&png16)?))?;
    assert!(png_dec.icc_profile()?.is_some());
    assert_eq!(
        image::open(&png16)?.into_rgb16().get_pixel(0, 0).0,
        [1000, 20000, 50000]
    );
    let png_exif = nokt_raw::read_export_exif(&png16)?.ok_or("missing PNG EXIF")?;
    assert_eq!(
        png_exif.lens_model.as_deref(),
        Some("NIKKOR Z 35mm f/1.8 S")
    );
    assert!(png_exif.gps.is_some());

    // WebP lossless sRGB with EXIF & ICC
    let webp = dir.path().join("out.webp");
    let opts_webp = ExportOptions {
        format: ExportFormat::WebP,
        color_space: ExportColorSpace::Srgb,
        metadata: ExportMetadataPolicy::PreserveWithoutGps,
        ..ExportOptions::default()
    };
    make_job().run_with_options(
        webp.clone(),
        &CancellationToken::new(),
        &opts_webp,
        |_, _, d| {
            assert_eq!(d, OutputDepth::Display8);
            Ok(vec![128u8; 128 * 64 * 4])
        },
    )?;
    let mut webp_dec = image::codecs::webp::WebPDecoder::new(std::io::BufReader::new(
        std::fs::File::open(&webp)?,
    ))?;
    assert!(webp_dec.icc_profile()?.is_some());
    let webp_exif = nokt_raw::read_export_exif(&webp)?.ok_or("missing WebP EXIF")?;
    assert_eq!(webp_exif.make.as_deref(), Some("NIKON CORPORATION"));
    assert!(webp_exif.gps.is_none());

    // PNG 8-bit embeds ICC and EXIF cleanly
    let png8 = dir.path().join("out8.png");
    let opts_png8 = ExportOptions {
        format: ExportFormat::Png,
        color_space: ExportColorSpace::Srgb,
        bit_depth: ExportBitDepth::Bits8,
        metadata: ExportMetadataPolicy::PreserveWithoutGps,
        ..ExportOptions::default()
    };
    make_job().run_with_options(
        png8.clone(),
        &CancellationToken::new(),
        &opts_png8,
        |_, _, d| {
            assert_eq!(d, OutputDepth::Display8);
            Ok(vec![120u8; 128 * 64 * 4])
        },
    )?;
    let mut png8_dec =
        image::codecs::png::PngDecoder::new(std::io::BufReader::new(std::fs::File::open(&png8)?))?;
    assert!(png8_dec.icc_profile()?.is_some());
    let png8_exif = nokt_raw::read_export_exif(&png8)?.ok_or("missing PNG8 EXIF")?;
    assert_eq!(png8_exif.model.as_deref(), Some("NIKON Z 8"));
    assert!(png8_exif.gps.is_none());
    Ok(())
}

#[test]
fn tiff_export_writes_supported_fields_and_respects_gps_policy() -> TestResult {
    let (dir, make_job) = fixture()?;
    // TIFF 16-bit preserves full ExifIFD + GPS sub-IFD (and StripAll strips all metadata)
    let tif = dir.path().join("out.tif");
    let opts_tif = ExportOptions {
        format: ExportFormat::Tiff,
        color_space: ExportColorSpace::Srgb,
        metadata: ExportMetadataPolicy::PreserveAll,
        ..ExportOptions::default()
    };
    make_job().run_with_options(
        tif.clone(),
        &CancellationToken::new(),
        &opts_tif,
        |_, _, d| {
            assert_eq!(d, OutputDepth::Srgb16);
            Ok([1200u16, 24000, 48000, 65535]
                .map(u16::to_ne_bytes)
                .concat()
                .repeat(128 * 64))
        },
    )?;
    let tif_exif = nokt_raw::read_export_exif(&tif)?.ok_or("missing TIFF EXIF")?;
    assert_eq!(tif_exif.make.as_deref(), Some("NIKON CORPORATION"));
    assert_eq!(tif_exif.model.as_deref(), Some("NIKON Z 8"));
    assert_eq!(tif_exif.artist.as_deref(), Some("Nokt Photographer"));
    assert_eq!(tif_exif.copyright.as_deref(), Some("2026 Nokt"));
    assert_eq!(
        tif_exif.date_time_original.as_deref(),
        Some("2026:07:15 09:30:00")
    );
    assert_eq!(tif_exif.exposure_time, Some((1, 500)));
    assert_eq!(tif_exif.f_number, Some((20, 10)));
    assert_eq!(tif_exif.iso, Some(400));
    assert_eq!(tif_exif.focal_length, Some((35, 1)));
    assert_eq!(tif_exif.exposure_bias, Some((-2, 3)));
    assert_eq!(
        tif_exif.lens_model.as_deref(),
        Some("NIKKOR Z 35mm f/1.8 S")
    );
    let tif_gps = tif_exif.gps.ok_or("missing TIFF GPS")?;
    assert_eq!(tif_gps.lat_ref, 'N');
    assert_eq!(tif_gps.lat, [(31, 1), (13, 1), (4800, 100)]);
    assert_eq!(tif_gps.lon_ref, 'E');
    assert_eq!(tif_gps.lon, [(121, 1), (28, 1), (1200, 100)]);
    assert_eq!(tif_gps.alt_ref, Some(0));
    assert_eq!(tif_gps.alt, Some((12, 1)));

    let tif_stripped = dir.path().join("stripped.tif");
    make_job().run_with_options(
        tif_stripped.clone(),
        &CancellationToken::new(),
        &ExportOptions {
            format: ExportFormat::Tiff,
            metadata: ExportMetadataPolicy::StripAll,
            ..ExportOptions::default()
        },
        |_, _, _| Ok(vec![0u8; 128 * 64 * 8]),
    )?;
    assert!(nokt_raw::read_export_exif(&tif_stripped)?.is_none());
    Ok(())
}

#[test]
fn embedded_profile_distinguishes_linear_and_encoded_tiff_on_reopen() -> TestResult {
    let (dir, make_job) = fixture()?;
    let registry = DecoderRegistry::default();
    for (space, expected, thumb) in [
        (ExportColorSpace::LinearSrgb, 0.5, 188u8),
        (ExportColorSpace::Srgb, 0.214, 128),
    ] {
        let path = dir.path().join(format!("{space:?}.tif"));
        make_job().run_with_options(
            path.clone(),
            &CancellationToken::new(),
            &ExportOptions {
                format: ExportFormat::Tiff,
                color_space: space,
                ..Default::default()
            },
            |_, _, _| {
                Ok([32768u16, 32768, 32768, 65535]
                    .map(u16::to_ne_bytes)
                    .concat()
                    .repeat(128 * 64))
            },
        )?;
        let linear = registry.decode_linear(&path)?;
        assert!((linear.pixels[0][0].to_f32() - expected).abs() < 0.002);
        let tile = registry
            .decode_thumbnail(&path, 48)?
            .ok_or("missing tile")?;
        assert!(tile.rgba8[0].abs_diff(thumb) <= 1);
    }
    Ok(())
}

#[test]
#[ignore = "requires installed Nokt codecs"]
fn modern_roundtrip() -> TestResult {
    let (dir, make_job) = fixture()?;
    let registry = DecoderRegistry::default();
    for format in [ExportFormat::Heic, ExportFormat::Avif, ExportFormat::Jxl] {
        let path = dir.path().join(format!("frame.{}", format.extension()));
        let options = ExportOptions {
            format,
            color_space: ExportColorSpace::DisplayP3,
            ..Default::default()
        };
        make_job().run_with_options(
            path.clone(),
            &CancellationToken::new(),
            &options,
            |_, _, _| Ok([200, 100, 60, 255].repeat(128 * 64)),
        )?;
        let image = registry.decode_linear(&path)?;
        let px = image.pixels[0];
        let exif = nokt_raw::read_export_exif(&path)?.ok_or("missing EXIF")?;
        assert_eq!(exif.model.as_deref(), Some("NIKON Z 8"));
        assert!(exif.gps.is_none());
        assert_eq!(image.dimensions, nokt_types::ImageDimensions::new(128, 64));
        assert!((px[0].to_f32() - 0.679).abs() < 0.05, "{format:?} {px:?}");
        let tile = registry
            .decode_thumbnail(&path, 48)?
            .ok_or("thumbnail missing")?;
        assert_eq!(tile.dimensions.width, 48);
        assert!(
            tile.rgba8[0].abs_diff(215) < 8,
            "{format:?} {:?}",
            &tile.rgba8[..4]
        );
    }
    Ok(())
}
