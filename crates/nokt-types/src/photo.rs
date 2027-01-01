use super::*;

/// One independent, non-destructive color tag per source photo.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum ColorLabel {
    #[default]
    None,
    Red,
    Yellow,
    Green,
    Blue,
    Purple,
}

impl ColorLabel {
    pub const ALL: [Self; 6] = [
        Self::None,
        Self::Red,
        Self::Yellow,
        Self::Green,
        Self::Blue,
        Self::Purple,
    ];
}

/// Stable lightweight photo identifier derived deterministically from a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PhotoId(u64);

impl PhotoId {
    /// Computes a deterministic 64-bit FNV-1a hash from the UTF-8 lossy path string.
    #[must_use]
    pub fn from_path(path: &Path) -> Self {
        const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
        const FNV_PRIME: u64 = 0x0100_0000_01b3;

        let mut hash = FNV_OFFSET_BASIS;
        for byte in path.to_string_lossy().as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(FNV_PRIME);
        }
        Self(hash)
    }

    /// Creates a `PhotoId` directly from a raw numeric identifier (e.g. synthetic test assets).
    #[must_use]
    pub const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    /// Returns the underlying 64-bit identifier.
    #[must_use]
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

impl fmt::Display for PhotoId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

/// Supported source photo container formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ImageFormat {
    Jpeg,
    Png,
    Tiff,
    WebP,
    Heic,
    Avif,
    Jxl,
    NikonNef,
    Dng,
    SonyArw,
    CanonCr2,
    CanonCr3,
    FujifilmRaf,
    OlympusOrf,
    PanasonicRw2,
    PentaxPef,
    OtherRaw,
}

impl ImageFormat {
    /// Shared by the open dialog, recursive scanner and decoder registry.
    const FORMATS: &'static [(&'static str, Self)] = &[
        ("jpg", Self::Jpeg),
        ("jpeg", Self::Jpeg),
        ("png", Self::Png),
        ("tif", Self::Tiff),
        ("tiff", Self::Tiff),
        ("webp", Self::WebP),
        ("nef", Self::NikonNef),
        ("nrw", Self::NikonNef),
        ("dng", Self::Dng),
        ("arw", Self::SonyArw),
        ("sr2", Self::SonyArw),
        ("srf", Self::SonyArw),
        ("cr2", Self::CanonCr2),
        ("crw", Self::CanonCr2),
        ("cr3", Self::CanonCr3),
        ("raf", Self::FujifilmRaf),
        ("orf", Self::OlympusOrf),
        ("rw2", Self::PanasonicRw2),
        ("pef", Self::PentaxPef),
        ("srw", Self::OtherRaw),
        ("iiq", Self::OtherRaw),
        ("3fr", Self::OtherRaw),
        ("mrw", Self::OtherRaw),
        ("mos", Self::OtherRaw),
        ("x3f", Self::OtherRaw),
        ("heic", Self::Heic),
        ("heif", Self::Heic),
        ("avif", Self::Avif),
        ("jxl", Self::Jxl),
    ];
    pub fn extensions() -> Vec<&'static str> {
        Self::FORMATS.iter().map(|&(ext, _)| ext).collect()
    }

    #[must_use]
    pub fn from_extension(ext: &str) -> Option<Self> {
        Self::FORMATS
            .iter()
            .find(|(e, _)| ext.eq_ignore_ascii_case(e))
            .map(|&(_, format)| format)
    }

    /// Infers a supported image format directly from a filesystem path.
    #[must_use]
    pub fn from_path(path: &Path) -> Option<Self> {
        path.extension()
            .and_then(|ext| ext.to_str())
            .and_then(Self::from_extension)
    }

    /// Returns `true` for camera RAW formats that require RAW demosaicing.
    #[must_use]
    pub const fn is_raw(self) -> bool {
        matches!(
            self,
            Self::NikonNef
                | Self::Dng
                | Self::SonyArw
                | Self::CanonCr2
                | Self::CanonCr3
                | Self::FujifilmRaf
                | Self::OlympusOrf
                | Self::PanasonicRw2
                | Self::PentaxPef
                | Self::OtherRaw
        )
    }

    /// Short uppercase format label for UI badges.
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
            Self::NikonNef => "NEF",
            Self::Dng => "DNG",
            Self::SonyArw => "ARW",
            Self::CanonCr2 => "CR2",
            Self::CanonCr3 => "CR3",
            Self::FujifilmRaf => "RAF",
            Self::OlympusOrf => "ORF",
            Self::PanasonicRw2 => "RW2",
            Self::PentaxPef => "PEF",
            Self::OtherRaw => "RAW",
        }
    }
}

/// Entry representing a single read-only photo discovered in a folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhotoEntry {
    pub id: PhotoId,
    pub path: PathBuf,
    pub file_name: String,
    pub format: ImageFormat,
}

impl PhotoEntry {
    /// Constructs a `PhotoEntry` if the path has a supported extension.
    #[must_use]
    pub fn from_path(path: PathBuf) -> Option<Self> {
        let format = ImageFormat::from_path(&path)?;
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let id = PhotoId::from_path(&path);
        Some(Self {
            id,
            path,
            file_name,
            format,
        })
    }
}

/// Pixel dimensions of an image or GPU texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ImageDimensions {
    pub width: u32,
    pub height: u32,
}

impl ImageDimensions {
    /// Creates new dimensions.
    #[must_use]
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    /// Returns total pixel count (`width * height`), saturating on overflow.
    #[must_use]
    pub const fn pixel_count(self) -> usize {
        (self.width as usize).saturating_mul(self.height as usize)
    }

    /// Returns `true` if either dimension is zero.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.width == 0 || self.height == 0
    }
}

/// Scene-linear working color spaces used internally by the 16-bit float pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum WorkingColorSpace {
    #[default]
    LinearSrgb,
    LinearDisplayP3,
    LinearRec2020,
}

/// Display output color spaces applied strictly at the final output transform pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DisplayColorSpace {
    #[default]
    Srgb,
    DisplayP3,
}

/// Supported interface languages (selectable in Settings; no mixed bilingual labels).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UiLocale {
    #[default]
    ZhCn,
    En,
}

/// Viewport Before/After comparison mode applied at the Display ODT exit pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CompareMode {
    /// Standard graded darkroom output.
    #[default]
    After,
    /// Draggable vertical split comparing unedited As-Shot (left) vs graded (right).
    Split,
    /// Full-frame unedited As-Shot reference preview.
    Before,
}
