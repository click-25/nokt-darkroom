use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use half::f16;
use nokt_color::srgb_to_linear;
use nokt_types::{
    CameraCalibration, ImageDimensions, ImageFormat, PhotoMetadata, WorkingColorSpace,
};

use super::*;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn linear_image_validation_and_srgb_conversion() -> TestResult {
    let empty = LinearImageF16::new(
        ImageDimensions::new(0, 4),
        WorkingColorSpace::LinearSrgb,
        Vec::new(),
    );
    assert!(matches!(
        empty,
        Err(RawError::InvalidDimensions {
            width: 0,
            height: 4
        })
    ));

    let mismatched = LinearImageF16::new(
        ImageDimensions::new(2, 2),
        WorkingColorSpace::LinearSrgb,
        vec![[f16::ZERO; 4]; 3],
    );
    assert!(matches!(
        mismatched,
        Err(RawError::InvalidDimensions {
            width: 2,
            height: 2
        })
    ));

    let rgba8 = [0_u8, 128, 255, 255, 255, 0, 64, 0];
    let linear = LinearImageF16::from_srgb_rgba8(2, 1, &rgba8)?;
    assert_eq!(linear.dimensions, ImageDimensions::new(2, 1));
    assert_eq!(linear.working_space, WorkingColorSpace::LinearSrgb);
    assert_eq!(linear.as_shot_temperature_k, None);
    assert!((linear.pixels[0][1].to_f32() - srgb_to_linear(128.0 / 255.0)).abs() < 1e-3);
    assert_eq!(linear.pixels[0][2], f16::ONE);
    assert_eq!(linear.pixels[0][3], f16::ONE);
    assert_eq!(linear.pixels[1][0], f16::ONE);
    assert_eq!(linear.pixels[1][3], f16::ZERO);
    assert_eq!(linear.as_bytes().len(), 2 * 8);
    assert_eq!(LinearImageF16::bytes_per_pixel(), 8);

    assert!(matches!(
        LinearImageF16::from_srgb_rgba8(2, 1, &rgba8[..7]),
        Err(RawError::InvalidDimensions { .. })
    ));
    assert!(matches!(
        LinearImageF16::from_srgb_rgba8(0, 1, &[]),
        Err(RawError::InvalidDimensions { .. })
    ));
    Ok(())
}

#[test]
fn downsample_averages_linear_radiance_and_handles_edge_budgets() -> TestResult {
    let corners = [
        [1., 0., 0., 0.],
        [0., 1., 0., 0.],
        [0., 0., 1., 0.],
        [0., 0., 0., 1.],
    ]
    .map(|p| p.map(f16::from_f32));
    let image = LinearImageF16::new_with_as_shot(
        ImageDimensions::new(2, 2),
        WorkingColorSpace::LinearDisplayP3,
        Some(4100.0),
        corners.to_vec(),
    )?;
    let averaged = image.downsample_max_edge(1);
    assert_eq!(averaged.dimensions, ImageDimensions::new(1, 1));
    assert_eq!(averaged.as_shot_temperature_k, Some(4100.0));
    assert_eq!(averaged.working_space, WorkingColorSpace::LinearDisplayP3);
    for channel in averaged.pixels[0] {
        assert!((channel.to_f32() - 0.25).abs() < 1e-3);
    }

    let tall = LinearImageF16::new_with_as_shot(
        ImageDimensions::new(3, 5),
        WorkingColorSpace::LinearSrgb,
        Some(3600.0),
        vec![
            [
                f16::from_f32(2.0),
                f16::from_f32(0.25),
                f16::from_f32(0.5),
                f16::ONE
            ];
            15
        ],
    )?;
    let scaled = tall.downsample_max_edge(2);
    assert_eq!(scaled.dimensions, ImageDimensions::new(1, 2));
    assert!((scaled.pixels[0][0].to_f32() - 2.0).abs() < 1e-2);
    assert!((scaled.pixels[0][1].to_f32() - 0.25).abs() < 1e-3);
    assert_eq!(scaled.pixels[0][3], f16::ONE);

    let no_limit = tall.downsample_max_edge(0);
    assert_eq!(no_limit.dimensions, tall.dimensions);
    assert_eq!(no_limit.pixels, tall.pixels);
    let already_small = tall.downsample_max_edge(5);
    assert_eq!(already_small.dimensions, tall.dimensions);
    assert_eq!(already_small.pixels, tall.pixels);
    Ok(())
}

#[test]
fn thumbnail_builder_clamps_min_edge_and_applies_orientation() -> TestResult {
    let dynamic = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
        64,
        32,
        image::Rgb([180, 90, 45]),
    ));
    let thumb = ThumbnailRgba8::from_dynamic(dynamic, 16, 6);
    assert_eq!(thumb.dimensions, ImageDimensions::new(16, 32));
    assert_eq!(thumb.rgba8.len(), 16 * 32 * 4);
    assert!(thumb.rgba8.as_chunks::<4>().0.iter().all(|px| px[3] == 255));

    let small = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
        10,
        10,
        image::Rgb([10, 20, 30]),
    ));
    let untouched = ThumbnailRgba8::from_dynamic(small, 240, 1);
    assert_eq!(untouched.dimensions, ImageDimensions::new(10, 10));
    assert_eq!(&untouched.rgba8[..4], &[10, 20, 30, 255]);
    Ok(())
}

struct MarkerDecoder {
    calls: Arc<AtomicUsize>,
}

impl RawDecoder for MarkerDecoder {
    fn name(&self) -> &'static str {
        "marker-png"
    }

    fn supports(&self, format: ImageFormat) -> bool {
        format == ImageFormat::Png
    }

    fn decode_embedded_preview(&self, _path: &Path) -> Result<Option<LinearImageF16>, RawError> {
        Ok(Some(LinearImageF16::from_srgb_rgba8(1, 1, &[255; 4])?))
    }

    fn decode_linear(&self, _path: &Path) -> Result<LinearImageF16, RawError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        LinearImageF16::from_srgb_rgba8(1, 1, &[128, 128, 128, 255])
    }
}

struct MinimalDecoder;

impl RawDecoder for MinimalDecoder {
    fn name(&self) -> &'static str {
        "minimal-png"
    }

    fn supports(&self, format: ImageFormat) -> bool {
        format == ImageFormat::Png
    }

    fn decode_embedded_preview(&self, _path: &Path) -> Result<Option<LinearImageF16>, RawError> {
        Ok(None)
    }

    fn decode_linear(&self, _path: &Path) -> Result<LinearImageF16, RawError> {
        LinearImageF16::from_srgb_rgba8(1, 1, &[0, 0, 0, 255])
    }
}

#[test]
fn registry_routes_formats_priority_and_trait_defaults() -> TestResult {
    let dir = tempfile::tempdir()?;
    let png = dir.path().join("source.png");
    std::fs::write(&png, crate::test_fixtures::png_bytes(3, 2)?)?;

    let mut registry = DecoderRegistry::default_v01();
    let debug = format!("{registry:?}");
    assert!(debug.contains("standard-image"));
    assert!(debug.contains("rawler"));
    assert_eq!(registry.decoder_for(&png)?.name(), "standard-image");
    let unknown = registry.decoder_for(Path::new("archive.zzz"));
    assert!(matches!(unknown, Err(RawError::UnsupportedFormat(_))));

    let linear = registry.decode_linear(&png)?;
    assert_eq!(linear.dimensions, ImageDimensions::new(3, 2));
    assert!(registry.decode_embedded_preview(&png)?.is_none());
    let thumb = registry
        .decode_thumbnail(&png, 64)?
        .ok_or("missing thumb")?;
    assert_eq!(thumb.dimensions, ImageDimensions::new(3, 2));

    let calls = Arc::new(AtomicUsize::new(0));
    registry.register_front(Box::new(MarkerDecoder {
        calls: Arc::clone(&calls),
    }));
    let decoder = registry.decoder_for(&png)?;
    assert_eq!(decoder.name(), "marker-png");
    let calibrated = decoder.decode_calibrated(&png, CameraCalibration::Legacy)?;
    assert_eq!(calibrated.dimensions, ImageDimensions::new(1, 1));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(registry.decode_embedded_preview(&png)?.is_some());
    assert!(registry.decode_thumbnail(&png, 64)?.is_none());
    assert_eq!(
        registry.decoder_for(Path::new("photo.jpg"))?.name(),
        "standard-image"
    );

    let minimal = MinimalDecoder;
    let metadata: PhotoMetadata = minimal.read_metadata(&png)?;
    assert_eq!(metadata.orientation, 1);
    assert_eq!(metadata.camera_model, None);
    assert!(minimal.decode_thumbnail(&png, 64)?.is_none());
    assert!(
        minimal
            .decode_calibrated(&png, CameraCalibration::Adaptive)?
            .dimensions
            == ImageDimensions::new(1, 1)
    );
    Ok(())
}

fn gradient_linear(width: u32, height: u32) -> Result<LinearImageF16, RawError> {
    let mut pixels = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            let r = (x as f32 + 20.0) / (width as f32 + 40.0);
            let g = (y as f32 + 20.0) / (height as f32 + 40.0);
            let b = ((x + y) as f32 + 40.0) / (width as f32 + height as f32 + 80.0);
            pixels.push([
                f16::from_f32(r),
                f16::from_f32(g),
                f16::from_f32(b),
                f16::ONE,
            ]);
        }
    }
    LinearImageF16::new(
        ImageDimensions::new(width, height),
        WorkingColorSpace::LinearSrgb,
        pixels,
    )
}

#[test]
fn camera_preview_matching_guards_geometry_and_fits_identical_sources() -> TestResult {
    let large = gradient_linear(256, 256)?;
    let small = gradient_linear(64, 64)?;
    assert!(large.match_camera_preview(&small).is_none());

    let wide = gradient_linear(384, 192)?;
    assert!(large.match_camera_preview(&wide).is_none());

    let fitted = large.match_camera_preview(&large);
    assert!(fitted.is_some(), "identical 256px previews should fit");
    let fitted = fitted.ok_or("missing camera match")?;
    assert_eq!(fitted.tone.len(), 32);
    assert_eq!(fitted.chroma.len(), 2);
    Ok(())
}
