//! Read-only EXIF extraction for export and pure-Rust EXIF TIFF block encoding (L2).
//!
//! Guarantees:
//! - Strictly read-only on source files; never modifies originals.
//! - Preserves exact EXIF rational values (`ExposureTime`, `FNumber`, `FocalLength`, `ExposureBias`).
//! - Always writes `Orientation = 1` (upright) because Nokt normalizes geometry before encoding.
//! - Respects GPS stripping cleanly at encoding time.

mod encode;

pub use encode::encode_exif_tiff_bytes;

#[cfg(test)]
use encode::{MAX_EXIF_ASCII_BYTES, RawIfdEntry, TYPE_UNDEFINED, write_ifd_block};

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

#[cfg(test)]
use exif::Reader;
use exif::{In, Tag, Value};

use crate::RawError;

/// Read-only GPS coordinates extracted from a source photo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportGpsData {
    pub lat_ref: char,
    pub lat: [(u32, u32); 3],
    pub lon_ref: char,
    pub lon: [(u32, u32); 3],
    pub alt_ref: Option<u8>,
    pub alt: Option<(u32, u32)>,
}

/// Complete photographic EXIF metadata carried from source photo to exported files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExportExifData {
    pub make: Option<String>,
    pub model: Option<String>,
    pub artist: Option<String>,
    pub copyright: Option<String>,
    pub image_description: Option<String>,
    pub date_time: Option<String>,
    pub date_time_original: Option<String>,
    pub date_time_digitized: Option<String>,
    pub exposure_time: Option<(u32, u32)>,
    pub f_number: Option<(u32, u32)>,
    pub iso: Option<u32>,
    pub focal_length: Option<(u32, u32)>,
    pub focal_length_35mm: Option<u16>,
    pub exposure_bias: Option<(i32, i32)>,
    pub exposure_program: Option<u16>,
    pub metering_mode: Option<u16>,
    pub flash: Option<u16>,
    pub white_balance: Option<u16>,
    pub lens_make: Option<String>,
    pub lens_model: Option<String>,
    pub gps: Option<ExportGpsData>,
}

impl ExportExifData {
    /// Returns `true` when no photographic fields or GPS data were found.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.make.is_none()
            && self.model.is_none()
            && self.artist.is_none()
            && self.copyright.is_none()
            && self.image_description.is_none()
            && self.date_time.is_none()
            && self.date_time_original.is_none()
            && self.date_time_digitized.is_none()
            && self.exposure_time.is_none()
            && self.f_number.is_none()
            && self.iso.is_none()
            && self.focal_length.is_none()
            && self.focal_length_35mm.is_none()
            && self.exposure_bias.is_none()
            && self.exposure_program.is_none()
            && self.metering_mode.is_none()
            && self.flash.is_none()
            && self.white_balance.is_none()
            && self.lens_make.is_none()
            && self.lens_model.is_none()
            && self.gps.is_none()
    }

    /// Extracts a compact `YYYYMMDD` capture date string for filename templates (`{date}`).
    #[must_use]
    pub fn capture_date_compact(&self) -> Option<String> {
        let raw = self
            .date_time_original
            .as_deref()
            .or(self.date_time.as_deref())?;
        let digits: String = raw.chars().filter(char::is_ascii_digit).take(8).collect();
        (digits.len() == 8).then_some(digits)
    }
}

fn read_ascii_tag(exif: &exif::Exif, tag: Tag) -> Option<String> {
    let field = exif.get_field(tag, In::PRIMARY)?;
    let raw = match &field.value {
        Value::Ascii(vecs) => {
            let first = vecs.first()?;
            let trimmed = first.split(|&b| b == 0).next().unwrap_or_default();
            String::from_utf8_lossy(trimmed).trim().to_owned()
        }
        _ => field
            .display_value()
            .to_string()
            .split('\0')
            .next()
            .unwrap_or_default()
            .trim_matches('"')
            .trim()
            .to_owned(),
    };
    (!raw.is_empty()).then_some(raw)
}

fn read_rational_tag(exif: &exif::Exif, tag: Tag) -> Option<(u32, u32)> {
    let field = exif.get_field(tag, In::PRIMARY)?;
    match &field.value {
        Value::Rational(vals) => vals
            .first()
            .filter(|r| r.denom != 0)
            .map(|r| (r.num, r.denom)),
        _ => None,
    }
}

fn read_srational_tag(exif: &exif::Exif, tag: Tag) -> Option<(i32, i32)> {
    let field = exif.get_field(tag, In::PRIMARY)?;
    match &field.value {
        Value::SRational(vals) => vals
            .first()
            .filter(|r| r.denom != 0)
            .map(|r| (r.num, r.denom)),
        _ => None,
    }
}

fn read_u16_tag(exif: &exif::Exif, tag: Tag) -> Option<u16> {
    exif.get_field(tag, In::PRIMARY)?
        .value
        .get_uint(0)
        .and_then(|v| u16::try_from(v).ok())
}

fn read_u32_tag(exif: &exif::Exif, tag: Tag) -> Option<u32> {
    exif.get_field(tag, In::PRIMARY)?.value.get_uint(0)
}

fn read_gps_triplet(exif: &exif::Exif, tag: Tag) -> Option<[(u32, u32); 3]> {
    let field = exif.get_field(tag, In::PRIMARY)?;
    match &field.value {
        Value::Rational(vals) if vals.len() >= 3 && vals[..3].iter().all(|r| r.denom != 0) => {
            Some([
                (vals[0].num, vals[0].denom),
                (vals[1].num, vals[1].denom),
                (vals[2].num, vals[2].denom),
            ])
        }
        _ => None,
    }
}

fn read_gps(exif: &exif::Exif) -> Option<ExportGpsData> {
    let lat_ref = read_ascii_tag(exif, Tag::GPSLatitudeRef)?
        .chars()
        .next()
        .map(|c| c.to_ascii_uppercase())
        .filter(|&c| c == 'N' || c == 'S')?;
    let lon_ref = read_ascii_tag(exif, Tag::GPSLongitudeRef)?
        .chars()
        .next()
        .map(|c| c.to_ascii_uppercase())
        .filter(|&c| c == 'E' || c == 'W')?;
    let lat = read_gps_triplet(exif, Tag::GPSLatitude)?;
    let lon = read_gps_triplet(exif, Tag::GPSLongitude)?;
    let alt_ref = read_u32_tag(exif, Tag::GPSAltitudeRef)
        .and_then(|v| u8::try_from(v).ok())
        .filter(|&v| v <= 1);
    let alt = read_rational_tag(exif, Tag::GPSAltitude);
    Some(ExportGpsData {
        lat_ref,
        lat,
        lon_ref,
        lon,
        alt_ref,
        alt,
    })
}

/// Reads exportable EXIF metadata strictly read-only from `path`.
///
/// Returns `Ok(None)` for missing EXIF or no exportable fields. A broken
/// segment is an error so callers can distinguish it from an untagged photo.
pub fn read_export_exif(path: &Path) -> Result<Option<ExportExifData>, RawError> {
    let file = File::open(path)?;
    let mut reader = BufReader::new(file);
    let exif_data = match crate::exif::container(path, &mut reader) {
        Ok(data) => data,
        Err(exif::Error::NotFound(_)) => return Ok(None),
        Err(exif::Error::Io(err)) => return Err(err.into()),
        Err(err) => return Err(RawError::Exif(err.to_string())),
    };

    let parsed = ExportExifData {
        make: read_ascii_tag(&exif_data, Tag::Make),
        model: read_ascii_tag(&exif_data, Tag::Model),
        artist: read_ascii_tag(&exif_data, Tag::Artist),
        copyright: read_ascii_tag(&exif_data, Tag::Copyright),
        image_description: read_ascii_tag(&exif_data, Tag::ImageDescription),
        date_time: read_ascii_tag(&exif_data, Tag::DateTime),
        date_time_original: read_ascii_tag(&exif_data, Tag::DateTimeOriginal),
        date_time_digitized: read_ascii_tag(&exif_data, Tag::DateTimeDigitized),
        exposure_time: read_rational_tag(&exif_data, Tag::ExposureTime),
        f_number: read_rational_tag(&exif_data, Tag::FNumber),
        iso: read_u32_tag(&exif_data, Tag::PhotographicSensitivity),
        focal_length: read_rational_tag(&exif_data, Tag::FocalLength),
        focal_length_35mm: read_u16_tag(&exif_data, Tag::FocalLengthIn35mmFilm),
        exposure_bias: read_srational_tag(&exif_data, Tag::ExposureBiasValue),
        exposure_program: read_u16_tag(&exif_data, Tag::ExposureProgram),
        metering_mode: read_u16_tag(&exif_data, Tag::MeteringMode),
        flash: read_u16_tag(&exif_data, Tag::Flash),
        white_balance: read_u16_tag(&exif_data, Tag::WhiteBalance),
        lens_make: read_ascii_tag(&exif_data, Tag::LensMake),
        lens_model: read_ascii_tag(&exif_data, Tag::LensModel),
        gps: read_gps(&exif_data),
    };

    Ok((!parsed.is_empty()).then_some(parsed))
}

#[cfg(test)]
mod tests;
