//! Export filename templates, built-in presets, summary formatting, and atomic `export.json` store.

use std::io::Write;
use std::path::{Path, PathBuf};

use nokt_types::{
    DEFAULT_EXPORT_NAMING_TEMPLATE, EXPORT_SETTINGS_SCHEMA_VERSION, ExportBitDepth,
    ExportColorSpace, ExportFormat, ExportMetadataPolicy, ExportOptions, ExportPreset,
    ExportResizeMode, ExportSettingsFile, ExportSharpening,
};

use crate::{StateError, default_config_dir};

/// Maximum accepted `export.json` file size (256 KiB).
pub const MAX_EXPORT_SETTINGS_BYTES: u64 = 256 * 1024;

/// Default `export.json` location aligned with `ai.json` and `shortcuts.json`.
#[must_use]
pub fn default_export_settings_path() -> PathBuf {
    default_config_dir().join("export.json")
}

/// Built-in photographic export presets covering common delivery workflows.
#[must_use]
pub fn builtin_export_presets(zh: bool) -> Vec<ExportPreset> {
    vec![
        ExportPreset {
            id: "builtin_web".into(),
            name: if zh {
                "网络分享 · 2048px".into()
            } else {
                "Web / Social · 2048px".into()
            },
            options: ExportOptions {
                format: ExportFormat::Jpeg,
                color_space: ExportColorSpace::Srgb,
                bit_depth: ExportBitDepth::Bits8,
                jpeg_quality: 88,
                resize_mode: ExportResizeMode::LongEdge,
                resize_pixels: 2048,
                dont_enlarge: true,
                sharpening: ExportSharpening::Standard,
                metadata: ExportMetadataPolicy::PreserveWithoutGps,
                ..ExportOptions::default()
            },
        },
        ExportPreset {
            id: "builtin_hires_jpeg".into(),
            name: if zh {
                "高清交付 · JPEG".into()
            } else {
                "High-Res JPEG".into()
            },
            options: ExportOptions {
                format: ExportFormat::Jpeg,
                color_space: ExportColorSpace::Srgb,
                bit_depth: ExportBitDepth::Bits8,
                jpeg_quality: 95,
                resize_mode: ExportResizeMode::Original,
                sharpening: ExportSharpening::None,
                metadata: ExportMetadataPolicy::PreserveWithoutGps,
                ..ExportOptions::default()
            },
        },
        ExportPreset {
            id: "builtin_p3_jpeg".into(),
            name: if zh {
                "广色域 · P3 JPEG".into()
            } else {
                "Display P3 JPEG".into()
            },
            options: ExportOptions {
                format: ExportFormat::Jpeg,
                color_space: ExportColorSpace::DisplayP3,
                bit_depth: ExportBitDepth::Bits8,
                jpeg_quality: 94,
                resize_mode: ExportResizeMode::Original,
                sharpening: ExportSharpening::None,
                metadata: ExportMetadataPolicy::PreserveWithoutGps,
                ..ExportOptions::default()
            },
        },
        ExportPreset {
            id: "builtin_archive_tiff".into(),
            name: if zh {
                "后期归档 · 16-bit TIFF".into()
            } else {
                "Archive · 16-bit TIFF".into()
            },
            options: ExportOptions {
                format: ExportFormat::Tiff,
                color_space: ExportColorSpace::DisplayP3,
                bit_depth: ExportBitDepth::Bits16,
                resize_mode: ExportResizeMode::Original,
                sharpening: ExportSharpening::None,
                metadata: ExportMetadataPolicy::PreserveWithoutGps,
                ..ExportOptions::default()
            },
        },
    ]
}

/// Reads a photo's compact `YYYYMMDD` EXIF capture date strictly read-only (call off UI thread).
#[must_use]
pub fn read_photo_capture_date(path: &Path) -> Option<String> {
    suggested_metadata(path).and_then(|exif| exif.capture_date_compact())
}

/// Filename suggestions are optional, including when the user strips EXIF.
pub(super) fn suggested_metadata(path: &Path) -> Option<nokt_raw::ExportExifData> {
    match nokt_raw::read_export_exif(path) {
        Ok(data) => data,
        Err(err) => {
            tracing::warn!("Cannot suggest capture date for {}: {err}", path.display());
            None
        }
    }
}

/// Expands a filename template (`{name}`, `{index}`, `{date}`, `{format}`, `{space}`) and appends
/// the format extension, stripping illegal filesystem characters and path separators.
#[must_use]
pub fn format_export_filename(
    template: &str,
    stem: &str,
    index_1based: usize,
    capture_date: Option<&str>,
    options: &ExportOptions,
) -> String {
    let opts = options.clone().sanitized();
    let base_stem = if stem.trim().is_empty() {
        "Nokt"
    } else {
        stem.trim()
    };
    let tpl = if template.trim().is_empty() {
        DEFAULT_EXPORT_NAMING_TEMPLATE
    } else {
        template.trim()
    };
    let date_token = capture_date.unwrap_or("");
    let rendered = tpl
        .replace("{name}", base_stem)
        .replace("{index}", &format!("{index_1based:03}"))
        .replace("{date}", date_token)
        .replace("{format}", opts.format.short_label())
        .replace("{space}", opts.color_space.short_label());

    let cleaned = sanitize_filename_stem(&rendered);
    let final_stem = if cleaned.is_empty() {
        sanitize_filename_stem(&format!("{base_stem}-Nokt"))
    } else {
        cleaned
    };
    let final_stem = if final_stem.is_empty() {
        "Nokt".to_owned()
    } else {
        final_stem
    };
    format!("{final_stem}.{}", opts.format.extension())
}

const MAX_FILENAME_STEM_CHARS: usize = 180;

fn is_windows_reserved_stem(stem: &str) -> bool {
    let base = stem.split('.').next().unwrap_or(stem);
    matches!(
        base.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn sanitize_filename_stem(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(MAX_FILENAME_STEM_CHARS));
    let mut prev: Option<char> = None;
    let mut chars_written = 0usize;
    for ch in raw.chars() {
        let illegal = matches!(
            ch,
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0'
        ) || ch.is_control();
        if illegal {
            continue;
        }
        let is_sep = matches!(ch, '-' | '_' | ' ');
        if is_sep && (out.is_empty() || prev == Some(ch)) {
            continue;
        }
        if chars_written >= MAX_FILENAME_STEM_CHARS {
            break;
        }
        prev = Some(ch);
        out.push(ch);
        chars_written += 1;
    }
    let trimmed = out
        .trim_matches(|c: char| matches!(c, ' ' | '.' | '-' | '_'))
        .to_owned();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        String::new()
    } else if is_windows_reserved_stem(&trimmed) {
        format!("_{trimmed}")
    } else {
        trimmed
    }
}

/// Concise localized summary string for the export dialog footer.
#[must_use]
pub fn format_export_summary(options: &ExportOptions, zh: bool) -> String {
    let opts = options.clone().sanitized();
    let fmt = match opts.format {
        ExportFormat::Jpeg => format!("JPEG Q{}", opts.jpeg_quality),
        ExportFormat::Png => format!(
            "PNG {}-bit",
            if opts.bit_depth == ExportBitDepth::Bits16 {
                16
            } else {
                8
            }
        ),
        ExportFormat::Tiff => "TIFF 16-bit".to_owned(),
        ExportFormat::Heic | ExportFormat::Avif | ExportFormat::Jxl => {
            format!("{} 8-bit", opts.format.short_label())
        }
        ExportFormat::WebP => {
            if zh {
                "WebP 无损".to_owned()
            } else {
                "WebP Lossless".to_owned()
            }
        }
    };
    let space = match opts.color_space {
        ExportColorSpace::Srgb => "sRGB",
        ExportColorSpace::DisplayP3 => "Display P3",
        ExportColorSpace::LinearSrgb => "Linear sRGB",
    };
    let size = match opts.resize_mode {
        ExportResizeMode::Original => {
            if zh {
                "原尺寸".to_owned()
            } else {
                "Original".to_owned()
            }
        }
        ExportResizeMode::LongEdge => {
            if zh {
                format!("长边 {}px", opts.resize_pixels)
            } else {
                format!("Long {}px", opts.resize_pixels)
            }
        }
        ExportResizeMode::ShortEdge => {
            if zh {
                format!("短边 {}px", opts.resize_pixels)
            } else {
                format!("Short {}px", opts.resize_pixels)
            }
        }
        ExportResizeMode::Percent => format!("{}%", opts.resize_percent),
    };
    let meta = match (opts.metadata, zh) {
        (ExportMetadataPolicy::PreserveWithoutGps, true) => "常用 EXIF（去 GPS）",
        (ExportMetadataPolicy::PreserveWithoutGps, false) => "Basic EXIF (no GPS)",
        (ExportMetadataPolicy::PreserveAll, true) => "常用 EXIF + GPS",
        (ExportMetadataPolicy::PreserveAll, false) => "Basic EXIF + GPS",
        (ExportMetadataPolicy::StripAll, true) => "无 EXIF",
        (ExportMetadataPolicy::StripAll, false) => "No EXIF",
    };
    format!("{fmt} · {space} · {size} · {meta}")
}

/// Atomic file store for `export.json` (call only from background threads).
#[derive(Debug, Clone)]
pub struct ExportSettingsStore {
    path: PathBuf,
}

impl ExportSettingsStore {
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    #[must_use]
    pub fn default_store() -> Self {
        Self::new(default_export_settings_path())
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Loads `export.json`; missing file returns defaults.
    pub fn load(&self) -> Result<ExportSettingsFile, StateError> {
        let meta = match std::fs::metadata(&self.path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(ExportSettingsFile::default());
            }
            Err(err) => return Err(err.into()),
        };
        if meta.len() > MAX_EXPORT_SETTINGS_BYTES {
            return Err(std::io::Error::other("export.json exceeds size limit").into());
        }
        let bytes = std::fs::read(&self.path)?;
        if bytes.len() as u64 > MAX_EXPORT_SETTINGS_BYTES {
            return Err(std::io::Error::other("export.json exceeds size limit").into());
        }
        let file: ExportSettingsFile =
            serde_json::from_slice(&bytes).map_err(std::io::Error::other)?;
        if file.schema_version != EXPORT_SETTINGS_SCHEMA_VERSION {
            return Err(std::io::Error::other(format!(
                "unsupported export settings schema_version {} (expected {EXPORT_SETTINGS_SCHEMA_VERSION})",
                file.schema_version
            ))
            .into());
        }
        Ok(file.sanitized())
    }

    /// Atomically persists `export.json` via same-directory temp -> `sync_all()` -> rename.
    pub fn save(&self, file: &ExportSettingsFile) -> Result<(), StateError> {
        let sanitized = file.clone().sanitized();
        let parent = self
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(parent)?;
        let payload = serde_json::to_vec_pretty(&sanitized).map_err(std::io::Error::other)?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        temp.write_all(&payload)?;
        temp.as_file().sync_all()?;
        temp.persist(&self.path).map_err(|err| err.error)?;
        Ok(())
    }
}
