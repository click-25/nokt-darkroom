//! Read-only EXIF metadata extraction via `kamadak-exif`.

use std::fs::File;
use std::io::{BufReader, Cursor, Read};
use std::path::Path;

use exif::{In, Reader, Tag, Value};
use nokt_types::PhotoMetadata;

use crate::RawError;

/// Extracts a lightweight [`PhotoMetadata`] summary from `path` strictly read-only.
///
/// If the file has no EXIF segment (e.g. plain PNG), returns `Ok(PhotoMetadata::default())`.
pub fn read_exif_metadata(path: &Path) -> Result<PhotoMetadata, RawError> {
    let file = File::open(path)?;
    let mut reader = BufReader::new(file);

    let exif_data = match container(path, &mut reader) {
        Ok(data) => data,
        Err(exif::Error::NotFound(_) | exif::Error::InvalidFormat(_)) => {
            return Ok(PhotoMetadata {
                orientation: 1,
                ..PhotoMetadata::default()
            });
        }
        Err(err) => return Err(RawError::DecodeFailed(format!("EXIF parse error: {err}"))),
    };

    Ok(summarize(&exif_data))
}

// RAF stores shooting metadata and orientation in the embedded JPEG's APP1 segment.
pub(crate) fn preview_header(header: &[u8]) -> &[u8] {
    if header.starts_with(b"FUJIFILMCCD-RAW ")
        && let Some(offset) = header.get(84..88).and_then(<[u8]>::first_chunk)
        && let Some(jpeg) = header.get(u32::from_be_bytes(*offset) as usize..)
        && jpeg.starts_with(&[0xff, 0xd8])
    {
        return jpeg;
    }
    header
}

/// The regular EXIF reader buffers the entire TIFF/RAW container. Limit folder
/// indexing to the header when possible. A truncated IFD that has no shot
/// data is retried with the regular reader on the same background worker.
pub fn read_library_metadata(path: &Path) -> Result<PhotoMetadata, RawError> {
    let mut header = Vec::new();
    File::open(path)?
        .take(512 * 1024)
        .read_to_end(&mut header)?;
    let mut partial = false;
    let result = Reader::new()
        .continue_on_error(true)
        .read_from_container(&mut Cursor::new(preview_header(&header)))
        .or_else(|e| e.distill_partial_result(|_| partial = true));
    if let Ok(data) = result {
        let metadata = summarize(&data);
        if !partial || metadata.captured_at.is_some() || metadata.iso.is_some() {
            return Ok(metadata);
        }
    }
    read_exif_metadata(path)
}

fn summarize(exif_data: &exif::Exif) -> PhotoMetadata {
    let get_string = |tag: Tag| -> Option<String> {
        exif_data
            .get_field(tag, In::PRIMARY)
            .map(|field| {
                let display = field.display_value().to_string();
                clean_exif_text(&display)
            })
            .filter(|s| !s.is_empty())
    };

    let get_rational_f64 = |tag: Tag| -> Option<f64> {
        let field = exif_data.get_field(tag, In::PRIMARY)?;
        match &field.value {
            Value::Rational(vals) => vals
                .first()
                .filter(|r| r.denom != 0)
                .map(|r| f64::from(r.num) / f64::from(r.denom)),
            _ => None,
        }
    };

    let iso = exif_data
        .get_field(Tag::PhotographicSensitivity, In::PRIMARY)
        .and_then(|f| f.value.get_uint(0));

    let orientation = exif_data
        .get_field(Tag::Orientation, In::PRIMARY)
        .and_then(|f| f.value.get_uint(0))
        .and_then(|v| u16::try_from(v).ok())
        .filter(|o| matches!(o, 1..=8))
        .unwrap_or(1);

    PhotoMetadata {
        camera_make: get_string(Tag::Make),
        camera_model: get_string(Tag::Model),
        lens_model: get_string(Tag::LensModel),
        iso,
        focal_length_mm: get_rational_f64(Tag::FocalLength).map(|v| v as f32),
        aperture_f_number: get_rational_f64(Tag::FNumber).map(|v| v as f32),
        exposure_time_sec: get_rational_f64(Tag::ExposureTime),
        captured_at: get_string(Tag::DateTimeOriginal),
        orientation,
    }
}

/// EXIF ASCII fields are often fixed-width. Some lenses pad the tail with NULs;
/// stop at the terminator instead of forwarding those bytes to the UI. The
/// fallback display form of multi-string ASCII values is quoted and comma
/// separated, so keep only the first value there as well.
fn clean_exif_text(display: &str) -> String {
    display
        .split('\0')
        .next()
        .unwrap_or_default()
        .split("\", \"")
        .next()
        .unwrap_or_default()
        .trim_matches('"')
        .trim()
        .to_string()
}

/// JPEG XL stores a TIFF payload after a big-endian offset in an Exif box.
/// Skip the codestream using seeks, including extended-size boxes.
pub(super) fn container(
    path: &Path,
    reader: &mut BufReader<File>,
) -> Result<exif::Exif, exif::Error> {
    use std::io::{Seek, SeekFrom};
    if nokt_types::ImageFormat::from_path(path) == Some(nokt_types::ImageFormat::FujifilmRaf) {
        let mut header = Vec::new();
        reader.take(512 * 1024).read_to_end(&mut header)?;
        return Reader::new().read_from_container(&mut Cursor::new(preview_header(&header)));
    }
    if nokt_types::ImageFormat::from_path(path) != Some(nokt_types::ImageFormat::Jxl) {
        return Reader::new().read_from_container(reader);
    }
    let len = reader.get_ref().metadata()?.len();
    let mut pos = 0;
    while len - pos >= 8 {
        reader.seek(SeekFrom::Start(pos))?;
        let mut n = [0; 4];
        let mut kind = [0; 4];
        reader.read_exact(&mut n)?;
        reader.read_exact(&mut kind)?;
        if pos == 0 && kind != *b"JXL " {
            break;
        }
        let (size, header) = match u32::from_be_bytes(n) {
            0 => (len - pos, 8),
            1 => {
                let mut large = [0; 8];
                reader.read_exact(&mut large)?;
                (u64::from_be_bytes(large), 16)
            }
            v => (u64::from(v), 8),
        };
        if size < header || size > len - pos {
            return Err(exif::Error::InvalidFormat("invalid JXL box"));
        }
        if kind == *b"Exif" {
            if !(4..=16 * 1024 * 1024).contains(&(size - header)) {
                return Err(exif::Error::InvalidFormat("invalid JXL EXIF size"));
            }
            reader.read_exact(&mut n)?;
            let skip = u64::from(u32::from_be_bytes(n));
            if skip >= size - header - 4 {
                return Err(exif::Error::InvalidFormat("invalid JXL EXIF offset"));
            }
            reader.seek(SeekFrom::Current(skip as i64))?;
            let mut bytes = vec![0; (size - header - 4 - skip) as usize];
            reader.read_exact(&mut bytes)?;
            return Reader::new().read_raw(bytes);
        }
        pos += size;
    }
    Err(exif::Error::NotFound("JPEG XL"))
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::test_fixtures::{ExifSpec, jpeg_bytes, jpeg_with_exif, png_bytes};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn trims_nul_padding_from_fixed_width_exif_strings() {
        assert_eq!(
            clean_exif_text("\"MEKE 55mmF1.4Z\0\0\0\", \"\", \"\", \"\""),
            "MEKE 55mmF1.4Z"
        );
    }

    #[test]
    fn reads_camera_lens_exposure_and_orientation_from_jpeg() -> TestResult {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("shot.jpg");
        let spec = ExifSpec {
            orientation: 6,
            iso: 640,
            focal: (35, 1),
            f_number: (28, 10),
            exposure: (1, 250),
            ..ExifSpec::default()
        };
        std::fs::write(&path, jpeg_with_exif(16, 8, &spec)?)?;

        let meta = read_exif_metadata(&path)?;
        assert_eq!(read_library_metadata(&path)?, meta);
        assert_eq!(meta.camera_make.as_deref(), Some("NIKON CORPORATION"));
        assert_eq!(meta.camera_model.as_deref(), Some("NIKON Z 30"));
        assert_eq!(
            meta.lens_model.as_deref(),
            Some("NIKKOR Z DX 16-50mm f/3.5-6.3 VR")
        );
        assert_eq!(meta.captured_at.as_deref(), Some("2026-05-01 10:20:30"));
        assert_eq!(meta.iso, Some(640));
        assert_eq!(meta.focal_length_mm, Some(35.0));
        assert_eq!(meta.aperture_f_number, Some(2.8));
        assert_eq!(meta.exposure_time_sec, Some(1.0 / 250.0));
        assert_eq!(meta.orientation, 6);
        Ok(())
    }

    #[test]
    fn images_without_exif_return_neutral_defaults() -> TestResult {
        let dir = tempfile::tempdir()?;
        let png = dir.path().join("plain.png");
        let jpeg = dir.path().join("plain.jpg");
        std::fs::write(&png, png_bytes(4, 4)?)?;
        std::fs::write(&jpeg, jpeg_bytes(4, 4)?)?;

        for path in [&png, &jpeg] {
            let meta = read_exif_metadata(path)?;
            assert_eq!(meta.orientation, 1);
            assert_eq!(meta.camera_make, None);
            assert_eq!(meta.iso, None);
            assert_eq!(meta.focal_length_mm, None);
        }
        Ok(())
    }

    #[test]
    fn rejects_zero_denominator_rationals_and_invalid_orientation() -> TestResult {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("degenerate.jpg");
        let spec = ExifSpec {
            orientation: 9,
            focal: (35, 0),
            f_number: (28, 0),
            exposure: (1, 0),
            ..ExifSpec::default()
        };
        std::fs::write(&path, jpeg_with_exif(8, 8, &spec)?)?;

        let meta = read_exif_metadata(&path)?;
        assert_eq!(meta.focal_length_mm, None);
        assert_eq!(meta.aperture_f_number, None);
        assert_eq!(meta.exposure_time_sec, None);
        assert_eq!(meta.orientation, 1);
        assert_eq!(meta.camera_model.as_deref(), Some("NIKON Z 30"));
        Ok(())
    }

    #[test]
    fn missing_file_surfaces_io_error() -> TestResult {
        let dir = tempfile::tempdir()?;
        let result = read_exif_metadata(&dir.path().join("missing.jpg"));
        assert!(matches!(result, Err(RawError::Io(_))));
        Ok(())
    }
}
