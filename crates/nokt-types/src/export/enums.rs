//! Enumerated export container, color space, resizing, sharpening, and policy options (L0).

use serde::{Deserialize, Serialize};

/// Supported export container formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    #[default]
    Jpeg,
    Png,
    Tiff,
    WebP,
    Heic,
    Avif,
    Jxl,
}

impl ExportFormat {
    pub const ALL: [Self; 7] = [
        Self::Jpeg,
        Self::Png,
        Self::Tiff,
        Self::WebP,
        Self::Heic,
        Self::Avif,
        Self::Jxl,
    ];

    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
            Self::Tiff => "tif",
            Self::WebP => "webp",
            Self::Heic => "heic",
            Self::Avif => "avif",
            Self::Jxl => "jxl",
        }
    }

    #[must_use]
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Jpeg => "JPG",
            Self::Png => "PNG",
            Self::Tiff => "TIF",
            Self::WebP => "WEBP",
            Self::Heic => "HEIC",
            Self::Avif => "AVIF",
            Self::Jxl => "JXL",
        }
    }

    #[must_use]
    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext.to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" => Some(Self::Jpeg),
            "png" => Some(Self::Png),
            "tif" | "tiff" => Some(Self::Tiff),
            "webp" => Some(Self::WebP),
            "heic" | "heif" => Some(Self::Heic),
            "avif" => Some(Self::Avif),
            "jxl" => Some(Self::Jxl),
            _ => None,
        }
    }

    #[must_use]
    pub const fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::Jpeg),
            1 => Some(Self::Png),
            2 => Some(Self::Tiff),
            3 => Some(Self::WebP),
            4 => Some(Self::Heic),
            5 => Some(Self::Avif),
            6 => Some(Self::Jxl),
            _ => None,
        }
    }

    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Jpeg => 0,
            Self::Png => 1,
            Self::Tiff => 2,
            Self::WebP => 3,
            Self::Heic => 4,
            Self::Avif => 5,
            Self::Jxl => 6,
        }
    }
}

/// Output color space encoded into exported pixels and embedded ICC profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportColorSpace {
    #[default]
    Srgb,
    DisplayP3,
    LinearSrgb,
}

impl ExportColorSpace {
    #[must_use]
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Srgb => "sRGB",
            Self::DisplayP3 => "P3",
            Self::LinearSrgb => "Linear",
        }
    }

    #[must_use]
    pub const fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::Srgb),
            1 => Some(Self::DisplayP3),
            2 => Some(Self::LinearSrgb),
            _ => None,
        }
    }

    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Srgb => 0,
            Self::DisplayP3 => 1,
            Self::LinearSrgb => 2,
        }
    }
}

/// Per-channel bit depth for formats that support both 8-bit and 16-bit output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportBitDepth {
    #[default]
    Bits8,
    Bits16,
}

impl ExportBitDepth {
    #[must_use]
    pub const fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::Bits8),
            1 => Some(Self::Bits16),
            _ => None,
        }
    }

    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Bits8 => 0,
            Self::Bits16 => 1,
        }
    }
}

/// Optional resizing rule applied after cropping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportResizeMode {
    #[default]
    Original,
    LongEdge,
    ShortEdge,
    Percent,
}

impl ExportResizeMode {
    #[must_use]
    pub const fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::Original),
            1 => Some(Self::LongEdge),
            2 => Some(Self::ShortEdge),
            3 => Some(Self::Percent),
            _ => None,
        }
    }

    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Original => 0,
            Self::LongEdge => 1,
            Self::ShortEdge => 2,
            Self::Percent => 3,
        }
    }
}

/// Optional subtle post-resize luminance sharpening for exported delivery files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportSharpening {
    #[default]
    None,
    Low,
    Standard,
    High,
}

impl ExportSharpening {
    #[must_use]
    pub const fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::None),
            1 => Some(Self::Low),
            2 => Some(Self::Standard),
            3 => Some(Self::High),
            _ => None,
        }
    }

    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::None => 0,
            Self::Low => 1,
            Self::Standard => 2,
            Self::High => 3,
        }
    }

    /// Unsharp mask strength in normalized output luminance units.
    #[must_use]
    pub const fn amount(self) -> f32 {
        match self {
            Self::None => 0.0,
            Self::Low => 0.25,
            Self::Standard => 0.50,
            Self::High => 0.85,
        }
    }
}

/// Retention of supported photographic EXIF fields. Maker notes are never copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportMetadataPolicy {
    #[default]
    PreserveWithoutGps,
    /// All supported fields including GPS. Keep the serialized preset name.
    PreserveAll,
    StripAll,
}

impl ExportMetadataPolicy {
    #[must_use]
    pub const fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::PreserveWithoutGps),
            1 => Some(Self::PreserveAll),
            2 => Some(Self::StripAll),
            _ => None,
        }
    }

    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::PreserveWithoutGps => 0,
            Self::PreserveAll => 1,
            Self::StripAll => 2,
        }
    }
}

/// Destination collision handling policy (source originals are NEVER overwritten).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportConflictPolicy {
    #[default]
    AutoNumber,
    Skip,
    Overwrite,
}

impl ExportConflictPolicy {
    #[must_use]
    pub const fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::AutoNumber),
            1 => Some(Self::Skip),
            2 => Some(Self::Overwrite),
            _ => None,
        }
    }

    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::AutoNumber => 0,
            Self::Skip => 1,
            Self::Overwrite => 2,
        }
    }
}
