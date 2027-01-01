//! Pure domain data structures for configurable photo export and presets (L0).

mod enums;
pub use enums::{
    ExportBitDepth, ExportColorSpace, ExportConflictPolicy, ExportFormat, ExportMetadataPolicy,
    ExportResizeMode, ExportSharpening,
};

use serde::{Deserialize, Serialize};

use crate::OutputDepth;

/// Schema version for persisted `export.json` preferences and user export presets.
pub const EXPORT_SETTINGS_SCHEMA_VERSION: u32 = 1;

/// Minimum and maximum JPEG encoder quality bounds.
pub const EXPORT_JPEG_QUALITY_MIN: u8 = 50;
pub const EXPORT_JPEG_QUALITY_MAX: u8 = 100;
pub const EXPORT_JPEG_QUALITY_DEFAULT: u8 = 92;

/// Minimum and maximum target edge size in pixels for resized exports.
pub const EXPORT_RESIZE_PIXELS_MIN: u32 = 64;
pub const EXPORT_RESIZE_PIXELS_MAX: u32 = 16_384;
pub const EXPORT_RESIZE_PIXELS_DEFAULT: u32 = 2048;

/// Default output filename template (without extension).
pub const DEFAULT_EXPORT_NAMING_TEMPLATE: &str = "{name}-Nokt";

/// Complete user-configurable export pipeline options.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportOptions {
    pub format: ExportFormat,
    pub color_space: ExportColorSpace,
    pub bit_depth: ExportBitDepth,
    pub jpeg_quality: u8,
    pub resize_mode: ExportResizeMode,
    pub resize_pixels: u32,
    pub resize_percent: u8,
    pub dont_enlarge: bool,
    pub sharpening: ExportSharpening,
    pub metadata: ExportMetadataPolicy,
    pub naming_template: String,
    pub conflict: ExportConflictPolicy,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            format: ExportFormat::Jpeg,
            color_space: ExportColorSpace::Srgb,
            bit_depth: ExportBitDepth::Bits8,
            jpeg_quality: EXPORT_JPEG_QUALITY_DEFAULT,
            resize_mode: ExportResizeMode::Original,
            resize_pixels: EXPORT_RESIZE_PIXELS_DEFAULT,
            resize_percent: 50,
            dont_enlarge: true,
            sharpening: ExportSharpening::None,
            metadata: ExportMetadataPolicy::PreserveWithoutGps,
            naming_template: DEFAULT_EXPORT_NAMING_TEMPLATE.to_owned(),
            conflict: ExportConflictPolicy::AutoNumber,
        }
    }
}

impl ExportOptions {
    /// Clamps numeric fields and reconciles format-dependent bit depth & color space constraints.
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        self.jpeg_quality = self
            .jpeg_quality
            .clamp(EXPORT_JPEG_QUALITY_MIN, EXPORT_JPEG_QUALITY_MAX);
        self.resize_pixels = self
            .resize_pixels
            .clamp(EXPORT_RESIZE_PIXELS_MIN, EXPORT_RESIZE_PIXELS_MAX);
        self.resize_percent = self.resize_percent.clamp(10, 100);
        if self.naming_template.trim().is_empty() {
            self.naming_template = DEFAULT_EXPORT_NAMING_TEMPLATE.to_owned();
        }
        match self.format {
            ExportFormat::Jpeg
            | ExportFormat::WebP
            | ExportFormat::Heic
            | ExportFormat::Avif
            | ExportFormat::Jxl => {
                self.bit_depth = ExportBitDepth::Bits8;
                if self.color_space == ExportColorSpace::LinearSrgb {
                    self.color_space = ExportColorSpace::Srgb;
                }
            }
            ExportFormat::Png => {
                if self.color_space == ExportColorSpace::LinearSrgb {
                    self.color_space = ExportColorSpace::Srgb;
                }
            }
            ExportFormat::Tiff => {
                self.bit_depth = ExportBitDepth::Bits16;
            }
        }
        self
    }

    /// Resolves the exact GPU [`OutputDepth`] corresponding to these sanitized options.
    #[must_use]
    pub fn output_depth(&self) -> OutputDepth {
        let s = self.clone().sanitized();
        match (s.format, s.color_space, s.bit_depth) {
            (ExportFormat::Tiff, ExportColorSpace::LinearSrgb, _) => OutputDepth::Linear16,
            (ExportFormat::Tiff, ExportColorSpace::DisplayP3, _) => OutputDepth::DisplayP3_16,
            (ExportFormat::Tiff, ExportColorSpace::Srgb, _) => OutputDepth::Srgb16,
            (ExportFormat::Png, ExportColorSpace::DisplayP3, ExportBitDepth::Bits16) => {
                OutputDepth::DisplayP3_16
            }
            (ExportFormat::Png, ExportColorSpace::Srgb, ExportBitDepth::Bits16) => {
                OutputDepth::Srgb16
            }
            (_, ExportColorSpace::DisplayP3, _) => OutputDepth::DisplayP3_8,
            _ => OutputDepth::Display8,
        }
    }

    /// Computes output pixel dimensions after applying the resize rule to cropped `(width, height)`.
    #[must_use]
    pub fn target_dimensions(&self, width: u32, height: u32) -> (u32, u32) {
        if width == 0 || height == 0 {
            return (width, height);
        }
        let s = self.clone().sanitized();
        match s.resize_mode {
            ExportResizeMode::Original => (width, height),
            ExportResizeMode::Percent => {
                if s.resize_percent >= 100 {
                    return (width, height);
                }
                let scale = f64::from(s.resize_percent) / 100.0;
                let w = ((f64::from(width) * scale).round() as u32).max(1);
                let h = ((f64::from(height) * scale).round() as u32).max(1);
                (w, h)
            }
            ExportResizeMode::LongEdge => {
                let longest = width.max(height);
                if s.dont_enlarge && longest <= s.resize_pixels {
                    return (width, height);
                }
                let scale = f64::from(s.resize_pixels) / f64::from(longest);
                let w = ((f64::from(width) * scale).round() as u32).max(1);
                let h = ((f64::from(height) * scale).round() as u32).max(1);
                (w, h)
            }
            ExportResizeMode::ShortEdge => {
                let shortest = width.min(height);
                if s.dont_enlarge && shortest <= s.resize_pixels {
                    return (width, height);
                }
                let scale = f64::from(s.resize_pixels) / f64::from(shortest);
                let w = ((f64::from(width) * scale).round() as u32).max(1);
                let h = ((f64::from(height) * scale).round() as u32).max(1);
                (w, h)
            }
        }
    }
}

/// Named export preset (built-in or user-saved).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportPreset {
    pub id: String,
    pub name: String,
    pub options: ExportOptions,
}

/// Persisted `export.json` file storing last-used options and custom user presets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportSettingsFile {
    pub schema_version: u32,
    pub last_options: ExportOptions,
    pub user_presets: Vec<ExportPreset>,
}

impl Default for ExportSettingsFile {
    fn default() -> Self {
        Self {
            schema_version: EXPORT_SETTINGS_SCHEMA_VERSION,
            last_options: ExportOptions::default(),
            user_presets: Vec::new(),
        }
    }
}

/// Maximum character length for a user-saved export preset name.
pub const EXPORT_PRESET_NAME_MAX_CHARS: usize = 48;

impl ExportSettingsFile {
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        self.last_options = self.last_options.sanitized();
        self.user_presets
            .retain(|p| !p.id.trim().is_empty() && !p.name.trim().is_empty());
        for preset in &mut self.user_presets {
            preset.name = preset
                .name
                .trim()
                .chars()
                .take(EXPORT_PRESET_NAME_MAX_CHARS)
                .collect();
            preset.options = preset.options.clone().sanitized();
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_options_sanitizes_format_constraints_and_dimensions() {
        let jpeg_linear = ExportOptions {
            format: ExportFormat::Jpeg,
            color_space: ExportColorSpace::LinearSrgb,
            bit_depth: ExportBitDepth::Bits16,
            jpeg_quality: 10,
            resize_mode: ExportResizeMode::LongEdge,
            resize_pixels: 2048,
            dont_enlarge: true,
            ..ExportOptions::default()
        }
        .sanitized();
        assert_eq!(jpeg_linear.bit_depth, ExportBitDepth::Bits8);
        assert_eq!(jpeg_linear.color_space, ExportColorSpace::Srgb);
        assert_eq!(jpeg_linear.jpeg_quality, EXPORT_JPEG_QUALITY_MIN);
        assert_eq!(jpeg_linear.output_depth(), OutputDepth::Display8);
        assert_eq!(jpeg_linear.target_dimensions(6000, 4000), (2048, 1365));
        assert_eq!(jpeg_linear.target_dimensions(1200, 800), (1200, 800));

        let p3_jpeg = ExportOptions {
            format: ExportFormat::Jpeg,
            color_space: ExportColorSpace::DisplayP3,
            ..ExportOptions::default()
        };
        assert_eq!(p3_jpeg.output_depth(), OutputDepth::DisplayP3_8);
        assert!(!OutputDepth::DisplayP3_8.is_16bit());
        assert!(OutputDepth::DisplayP3_8.is_display_p3());

        let png16 = ExportOptions {
            format: ExportFormat::Png,
            color_space: ExportColorSpace::DisplayP3,
            bit_depth: ExportBitDepth::Bits16,
            ..ExportOptions::default()
        };
        assert_eq!(png16.output_depth(), OutputDepth::DisplayP3_16);

        let pct = ExportOptions {
            resize_mode: ExportResizeMode::Percent,
            resize_percent: 50,
            ..ExportOptions::default()
        };
        assert_eq!(pct.target_dimensions(4000, 3000), (2000, 1500));

        let short_up = ExportOptions {
            resize_mode: ExportResizeMode::ShortEdge,
            resize_pixels: 1200,
            dont_enlarge: false,
            ..ExportOptions::default()
        };
        assert_eq!(short_up.target_dimensions(800, 600), (1600, 1200));
    }
}
