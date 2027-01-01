//! L0 (`nokt-types`): Pure domain data structures and versioned sidecar schema.
//!
//! This crate sits at the bottom of Nokt's 6-layer unidirectional workspace and
//! intentionally avoids heavy dependencies (zero IO, zero GPU, zero UI).

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

mod photo;
pub use photo::*;
mod grading;
pub use grading::*;
mod semantic;
pub use semantic::*;
mod masks;
pub use masks::*;
mod camera;
pub use camera::*;
mod edit;
pub use edit::*;
mod retouch;
pub use retouch::*;
mod export;
pub use export::*;
mod shortcuts;
pub use shortcuts::*;
mod sync;
pub use sync::*;
mod presets;
pub use presets::*;

/// Legacy v1 sidecar schema version (supported for lossless read migration).
pub const SIDECAR_SCHEMA_VERSION_V1: u32 = 1;

/// Legacy v2 sidecar schema version (supported for lossless read migration).
pub const SIDECAR_SCHEMA_VERSION_V2: u32 = 2;

/// v3 introduced parametric masks.
pub const SIDECAR_SCHEMA_VERSION_V3: u32 = 3;
/// v4 pins camera calibration and the selected rendering profile.
pub const SIDECAR_SCHEMA_VERSION_V4: u32 = 4;
pub const SIDECAR_SCHEMA_VERSION_V5: u32 = 5;
pub const SIDECAR_SCHEMA_VERSION_V6: u32 = 6;
pub const SIDECAR_SCHEMA_VERSION_V7: u32 = 7;
pub const SIDECAR_SCHEMA_VERSION_V8: u32 = 8;
pub const SIDECAR_SCHEMA_VERSION_V9: u32 = 9;
/// v10 raised the mask cap to 32 layers.
pub const SIDECAR_SCHEMA_VERSION_V10: u32 = 10;
/// v11 added per-stroke brush radii and raised brush capacity to 256 segments.
pub const SIDECAR_SCHEMA_VERSION_V11: u32 = 11;
/// v12 adds custom display names to `PhotoLibrary.snapshots`.
pub const SIDECAR_SCHEMA_VERSION_V12: u32 = 12;
/// v13 stores color labels, mask groups, semantic mattes, ordered erasing and retouching.
pub const SIDECAR_SCHEMA_VERSION_V13: u32 = 13;
/// v14 saves measured lens TCA and illumination terms with each edit.
pub const SIDECAR_SCHEMA_VERSION: u32 = 14;

/// Maximum number of simultaneous parametric local masks per photo.
pub const MAX_MASKS: usize = 32;

/// Baseline shown on the left side of Before/Split comparison modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CompareBaseline {
    /// Existing ungraded source view (the photo's untouched linear/embedded source).
    #[default]
    Original,
    /// AI pre-intervention baseline: `proposal.base` rendered through the same develop pipeline.
    AiBase,
}

/// Exposure slider bounds in photographic EV stops.
pub const EXPOSURE_MIN: f32 = -4.0;
pub const EXPOSURE_MAX: f32 = 4.0;

/// White balance color temperature bounds in Kelvin.
pub const TEMPERATURE_MIN: f32 = 2000.0;
pub const TEMPERATURE_MAX: f32 = 10000.0;
/// Neutral reference daylight color temperature in Kelvin.
pub const TEMPERATURE_NEUTRAL: f32 = 5500.0;

/// Standard bipolar darkroom slider bounds (`-100.0 ..= +100.0`).
pub const SLIDER_MIN: f32 = -100.0;
pub const SLIDER_MAX: f32 = 100.0;

/// Green-magenta tint bounds.
pub const TINT_MIN: f32 = SLIDER_MIN;
pub const TINT_MAX: f32 = SLIDER_MAX;

/// Contrast bounds (0.0 = neutral identity).
pub const CONTRAST_MIN: f32 = SLIDER_MIN;
pub const CONTRAST_MAX: f32 = SLIDER_MAX;

/// Number of photographic hue bands in the HSL Color Mixer.
pub const HSL_BAND_COUNT: usize = 8;
fn clamp_finite(v: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        fallback
    }
}

/// Versioned non-destructive sidecar payload persisted alongside source photos (Schema v14).
///
/// Backward-compatible with Schema v1–v12 files during deserialization because all newly added
/// grading fields carry deterministic neutral defaults via `#[serde(default)]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SidecarFile {
    #[serde(default)]
    pub library: PhotoLibrary,
    pub schema_version: u32,
    #[serde(default)]
    pub working_space: WorkingColorSpace,
    pub params: EditParams,
}

/// Alias maintained for readability in documentation and tests.
pub type SidecarV1 = SidecarFile;

impl SidecarFile {
    /// Constructs a new latest-version sidecar from clamped edit params.
    #[must_use]
    pub fn new(params: EditParams) -> Self {
        Self {
            library: PhotoLibrary::default(),
            schema_version: SIDECAR_SCHEMA_VERSION,
            working_space: WorkingColorSpace::LinearSrgb,
            params: params.clamped(),
        }
    }
}

/// Lightweight read-only EXIF metadata extracted from a source image.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PhotoMetadata {
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
    pub lens_model: Option<String>,
    pub iso: Option<u32>,
    pub focal_length_mm: Option<f32>,
    pub aperture_f_number: Option<f32>,
    pub exposure_time_sec: Option<f64>,
    pub captured_at: Option<String>,
    pub orientation: u16,
}

/// 256-bin RGBA/Luma histogram structure produced by GPU compute shaders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistogramData {
    pub red: [u32; 256],
    pub green: [u32; 256],
    pub blue: [u32; 256],
    pub luma: [u32; 256],
    pub total_pixels: u32,
}

impl Default for HistogramData {
    fn default() -> Self {
        Self {
            red: [0; 256],
            green: [0; 256],
            blue: [0; 256],
            luma: [0; 256],
            total_pixels: 0,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PhotoLibrary {
    pub stars: u8,
    pub favorite: bool,
    pub rejected: bool,
    #[serde(default)]
    pub color_label: ColorLabel,
    #[serde(default)]
    pub snapshots: Vec<PhotoSnapshot>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photo_id_is_deterministic() {
        let p = Path::new("photos/DSC_0001.NEF");
        assert_eq!(PhotoId::from_path(p), PhotoId::from_path(p));
        assert_ne!(
            PhotoId::from_path(p),
            PhotoId::from_path(Path::new("photos/DSC_0002.NEF"))
        );
    }

    #[test]
    fn image_format_detection_handles_case_and_unknown() {
        assert_eq!(
            ImageFormat::from_extension("NEF"),
            Some(ImageFormat::NikonNef)
        );
        assert_eq!(ImageFormat::from_extension("dng"), Some(ImageFormat::Dng));
        assert_eq!(ImageFormat::from_extension("JPG"), Some(ImageFormat::Jpeg));
        assert_eq!(ImageFormat::from_extension("jpeg"), Some(ImageFormat::Jpeg));
        assert_eq!(ImageFormat::from_extension("png"), Some(ImageFormat::Png));
        assert_eq!(ImageFormat::from_extension("tiff"), Some(ImageFormat::Tiff));
        assert_eq!(ImageFormat::from_extension("txt"), None);
        assert!(ImageFormat::NikonNef.is_raw());
        assert!(!ImageFormat::Jpeg.is_raw());
    }

    #[test]
    fn edit_params_clamping_sanitizes_bounds_and_nans() {
        let wild = EditParams {
            channels: Default::default(),
            detail: Detail::default(),
            optics: Optics::default(),
            geometry: Geometry::default(),
            crop: [0.; 4],
            pending_reference: false,
            calibration: CameraCalibration::Adaptive,
            camera_match: None,
            profile: RawProfile::Natural,
            exposure: 99.0,
            temperature: f32::NAN,
            reference_temperature: 3200.0,
            tint: -500.0,
            contrast: f32::INFINITY,
            highlights: -250.0,
            shadows: 250.0,
            whites: f32::NEG_INFINITY,
            blacks: 150.0,
            vibrance: -120.0,
            saturation: 180.0,
            monochrome: true,
            tone_curve: ToneCurveParams {
                blacks: 500.0,
                shadows: -500.0,
                midtones: f32::NAN,
                highlights: 20.0,
                whites: -20.0,
            },
            master_curve: vec![[f32::NAN, 0.5], [0.2, 0.4], [0.2, 0.6], [1.5, 2.0]],
            hsl: HslParams::neutral(),
            split_toning: SplitToningParams {
                shadows_hue: 999.0,
                shadows_saturation: 150.0,
                midtones_hue: -30.0,
                midtones_saturation: 200.0,
                highlights_hue: -20.0,
                highlights_saturation: -10.0,
                shadows_luminance: -300.0,
                midtones_luminance: f32::NAN,
                highlights_luminance: 300.0,
                balance: 500.0,
            },
            vignette: -300.0,
            masks: vec![MaskLayer::new_default(1, MaskKind::RadialGradient)],
            lut_path: Some("  ".into()),
            lut_intensity: f32::INFINITY,
            ..EditParams::default()
        };
        let clamped = wild.clamped();
        assert_eq!(clamped.exposure, EXPOSURE_MAX);
        assert_eq!(clamped.reference_temperature, 3200.0);
        assert_eq!(clamped.temperature, 3200.0);
        assert_eq!(clamped.tint, TINT_MIN);
        assert_eq!(clamped.contrast, 0.0);
        assert_eq!(clamped.highlights, SLIDER_MIN);
        assert_eq!(clamped.shadows, SLIDER_MAX);
        assert_eq!(clamped.whites, 0.0);
        assert_eq!(clamped.blacks, SLIDER_MAX);
        assert_eq!(clamped.tone_curve.blacks, SLIDER_MAX);
        assert_eq!(clamped.tone_curve.midtones, 0.0);
        assert_eq!(clamped.split_toning.shadows_hue, 360.0);
        assert_eq!(clamped.split_toning.shadows_saturation, 100.0);
        assert_eq!(clamped.split_toning.midtones_hue, 0.0);
        assert_eq!(clamped.split_toning.midtones_saturation, 100.0);
        assert_eq!(clamped.split_toning.highlights_hue, 0.0);
        assert_eq!(clamped.split_toning.highlights_saturation, 0.0);
        assert_eq!(clamped.split_toning.shadows_luminance, SLIDER_MIN);
        assert_eq!(clamped.split_toning.midtones_luminance, 0.0);
        assert_eq!(clamped.split_toning.highlights_luminance, SLIDER_MAX);
        assert_eq!(clamped.master_curve, vec![[0.2, 0.4]]);
        assert_eq!(clamped.lut_path.as_deref(), Some("  "));
        assert_eq!(clamped.lut_intensity, 100.0);
        assert_eq!(clamped.vignette, SLIDER_MIN);

        let as_shot = EditParams::neutral_with_as_shot(3200.0);
        assert!(as_shot.is_neutral());
        assert_eq!(as_shot.temperature, 3200.0);
        for detail in [
            Detail {
                clarity: 20.0,
                ..Detail::default()
            },
            Detail {
                texture: -15.0,
                ..Detail::default()
            },
            Detail {
                dehaze: 30.0,
                ..Detail::default()
            },
        ] {
            assert!(
                !EditParams {
                    detail,
                    ..EditParams::neutral()
                }
                .is_neutral()
            );
        }
    }

    #[test]
    fn sidecar_uses_current_schema_version() {
        let sidecar = SidecarFile::new(EditParams::neutral());
        assert_eq!(sidecar.schema_version, SIDECAR_SCHEMA_VERSION);
        assert_eq!(sidecar.working_space, WorkingColorSpace::LinearSrgb);
        assert!(sidecar.params.is_neutral());
    }

    #[test]
    fn compare_baseline_defaults_to_original() {
        assert_eq!(CompareBaseline::default(), CompareBaseline::Original);
        assert_ne!(CompareBaseline::AiBase, CompareBaseline::Original);
    }

    #[test]
    fn image_format_aliases_labels_and_raw_flags_cover_all_families() {
        let cases: &[(&str, ImageFormat, bool, &str)] = &[
            ("jpg", ImageFormat::Jpeg, false, "JPG"),
            ("JPEG", ImageFormat::Jpeg, false, "JPG"),
            ("png", ImageFormat::Png, false, "PNG"),
            ("tif", ImageFormat::Tiff, false, "TIF"),
            ("TIFF", ImageFormat::Tiff, false, "TIF"),
            ("webp", ImageFormat::WebP, false, "WEBP"),
            ("nef", ImageFormat::NikonNef, true, "NEF"),
            ("NRW", ImageFormat::NikonNef, true, "NEF"),
            ("dng", ImageFormat::Dng, true, "DNG"),
            ("arw", ImageFormat::SonyArw, true, "ARW"),
            ("sr2", ImageFormat::SonyArw, true, "ARW"),
            ("srf", ImageFormat::SonyArw, true, "ARW"),
            ("cr2", ImageFormat::CanonCr2, true, "CR2"),
            ("crw", ImageFormat::CanonCr2, true, "CR2"),
            ("cr3", ImageFormat::CanonCr3, true, "CR3"),
            ("raf", ImageFormat::FujifilmRaf, true, "RAF"),
            ("orf", ImageFormat::OlympusOrf, true, "ORF"),
            ("rw2", ImageFormat::PanasonicRw2, true, "RW2"),
            ("pef", ImageFormat::PentaxPef, true, "PEF"),
            ("srw", ImageFormat::OtherRaw, true, "RAW"),
            ("iiq", ImageFormat::OtherRaw, true, "RAW"),
            ("3fr", ImageFormat::OtherRaw, true, "RAW"),
            ("mrw", ImageFormat::OtherRaw, true, "RAW"),
            ("mos", ImageFormat::OtherRaw, true, "RAW"),
            ("X3F", ImageFormat::OtherRaw, true, "RAW"),
        ];
        for &(ext, format, raw, label) in cases {
            assert_eq!(ImageFormat::from_extension(ext), Some(format), "{ext}");
            assert_eq!(format.is_raw(), raw, "{ext}");
            assert_eq!(format.short_label(), label, "{ext}");
            let path = Path::new("photos").join(format!("DSC_0001.{ext}"));
            assert_eq!(ImageFormat::from_path(&path), Some(format));
        }
        assert_eq!(ImageFormat::from_extension(""), None);
        for (ext, fmt) in [
            ("heic", ImageFormat::Heic),
            ("HEIF", ImageFormat::Heic),
            ("AVIF", ImageFormat::Avif),
            ("jxl", ImageFormat::Jxl),
        ] {
            assert_eq!(ImageFormat::from_extension(ext), Some(fmt));
            assert!(!fmt.is_raw());
        }
        assert_eq!(ImageFormat::from_path(Path::new("no_extension")), None);
    }

    #[test]
    fn photo_entry_and_id_round_trip_deterministically() -> Result<(), Box<dyn std::error::Error>> {
        let path = PathBuf::from("shoot").join("DSC_0001.NEF");
        let entry = PhotoEntry::from_path(path.clone()).ok_or("supported extension")?;
        assert_eq!(entry.file_name, "DSC_0001.NEF");
        assert_eq!(entry.format, ImageFormat::NikonNef);
        assert_eq!(entry.id, PhotoId::from_path(&path));
        assert_eq!(entry.id.as_u64().to_be_bytes().len(), 8);
        assert_eq!(format!("{:016x}", entry.id.as_u64()), entry.id.to_string());
        assert!(PhotoEntry::from_path(PathBuf::from("notes.txt")).is_none());
        Ok(())
    }

    #[test]
    fn crop_margins_never_overlap_and_masks_are_capped() {
        let params = EditParams {
            crop: [0.8, 0.8, 0.5, f32::NAN],
            masks: (0..MAX_MASKS as u32 + 2)
                .map(|i| MaskLayer::new_default(i, MaskKind::RadialGradient))
                .collect(),
            ..EditParams::neutral()
        };
        let clamped = params.clamped();
        assert!((clamped.crop[0] - 0.8).abs() < 1e-6);
        assert!((clamped.crop[1] - 0.8).abs() < 1e-6);
        assert!((clamped.crop[2] - 0.19).abs() < 1e-6);
        assert!(clamped.crop[3].abs() < 1e-6);
        assert_eq!(clamped.masks.len(), MAX_MASKS);

        let negative = EditParams {
            crop: [-1.0, 2.0, 0.4, -0.2],
            ..EditParams::neutral()
        }
        .clamped();
        assert_eq!(negative.crop, [0.0, 0.99, 0.4, 0.0]);
    }
}
