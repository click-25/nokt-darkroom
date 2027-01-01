//! Pure-Rust Little-Endian TIFF EXIF block serializer (JPEG APP1 / PNG eXIf / WebP EXIF).

use super::{ExportExifData, ExportGpsData};

const TYPE_BYTE: u16 = 1;
const TYPE_ASCII: u16 = 2;
const TYPE_SHORT: u16 = 3;
const TYPE_LONG: u16 = 4;
const TYPE_RATIONAL: u16 = 5;
pub(super) const TYPE_UNDEFINED: u16 = 7;
const TYPE_SRATIONAL: u16 = 10;

/// Maximum byte length for any single EXIF ASCII string tag so the complete EXIF block stays
/// safely far below JPEG's 64 KiB APP1 segment limit.
pub(super) const MAX_EXIF_ASCII_BYTES: usize = 2048;

fn truncate_utf8_bytes(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

pub(super) struct RawIfdEntry {
    tag: u16,
    field_type: u16,
    count: u32,
    data: Vec<u8>,
}

impl RawIfdEntry {
    pub(super) fn ascii(tag: u16, text: &str) -> Self {
        let bounded = truncate_utf8_bytes(text, MAX_EXIF_ASCII_BYTES);
        let mut bytes: Vec<u8> = bounded.bytes().filter(|&b| b != 0).collect();
        bytes.push(0);
        Self {
            tag,
            field_type: TYPE_ASCII,
            count: bytes.len() as u32,
            data: bytes,
        }
    }

    fn short(tag: u16, value: u16) -> Self {
        Self {
            tag,
            field_type: TYPE_SHORT,
            count: 1,
            data: value.to_le_bytes().to_vec(),
        }
    }

    pub(super) fn long(tag: u16, value: u32) -> Self {
        Self {
            tag,
            field_type: TYPE_LONG,
            count: 1,
            data: value.to_le_bytes().to_vec(),
        }
    }

    pub(super) fn bytes(tag: u16, field_type: u16, values: &[u8]) -> Self {
        Self {
            tag,
            field_type,
            count: values.len() as u32,
            data: values.to_vec(),
        }
    }

    fn rational(tag: u16, num: u32, denom: u32) -> Self {
        let mut data = Vec::with_capacity(8);
        data.extend_from_slice(&num.to_le_bytes());
        data.extend_from_slice(&denom.to_le_bytes());
        Self {
            tag,
            field_type: TYPE_RATIONAL,
            count: 1,
            data,
        }
    }

    fn rationals(tag: u16, vals: &[(u32, u32)]) -> Self {
        let mut data = Vec::with_capacity(vals.len() * 8);
        for &(num, denom) in vals {
            data.extend_from_slice(&num.to_le_bytes());
            data.extend_from_slice(&denom.to_le_bytes());
        }
        Self {
            tag,
            field_type: TYPE_RATIONAL,
            count: vals.len() as u32,
            data,
        }
    }

    fn srational(tag: u16, num: i32, denom: i32) -> Self {
        let mut data = Vec::with_capacity(8);
        data.extend_from_slice(&num.to_le_bytes());
        data.extend_from_slice(&denom.to_le_bytes());
        Self {
            tag,
            field_type: TYPE_SRATIONAL,
            count: 1,
            data,
        }
    }
}

fn serialized_ifd_size(entries: &[RawIfdEntry]) -> usize {
    let header_and_entries = 2 + entries.len() * 12 + 4;
    let extra: usize = entries
        .iter()
        .filter(|e| e.data.len() > 4)
        .map(|e| (e.data.len() + 1) & !1)
        .sum();
    header_and_entries + extra
}

pub(super) fn write_ifd_block(out: &mut Vec<u8>, mut entries: Vec<RawIfdEntry>) {
    entries.sort_by_key(|e| e.tag);
    let ifd_start = out.len();
    let count = entries.len() as u16;
    out.extend_from_slice(&count.to_le_bytes());

    let mut data_offset = ifd_start + 2 + entries.len() * 12 + 4;
    let mut deferred: Vec<&[u8]> = Vec::new();

    for entry in &entries {
        out.extend_from_slice(&entry.tag.to_le_bytes());
        out.extend_from_slice(&entry.field_type.to_le_bytes());
        out.extend_from_slice(&entry.count.to_le_bytes());
        if entry.data.len() <= 4 {
            let mut inline = [0u8; 4];
            inline[..entry.data.len()].copy_from_slice(&entry.data);
            out.extend_from_slice(&inline);
        } else {
            out.extend_from_slice(&(data_offset as u32).to_le_bytes());
            data_offset += (entry.data.len() + 1) & !1;
            deferred.push(&entry.data);
        }
    }
    // Next IFD offset = 0 (no thumbnail IFD1).
    out.extend_from_slice(&0u32.to_le_bytes());

    for payload in deferred {
        out.extend_from_slice(payload);
        if !payload.len().is_multiple_of(2) {
            out.push(0);
        }
    }
}

fn build_exif_ifd(data: &ExportExifData, is_srgb: bool) -> Vec<RawIfdEntry> {
    let mut entries = vec![RawIfdEntry::bytes(0x9000, TYPE_UNDEFINED, b"0232")];
    if let Some((n, d)) = data.exposure_time {
        entries.push(RawIfdEntry::rational(0x829A, n, d));
    }
    if let Some((n, d)) = data.f_number {
        entries.push(RawIfdEntry::rational(0x829D, n, d));
    }
    if let Some(program) = data.exposure_program {
        entries.push(RawIfdEntry::short(0x8822, program));
    }
    if let Some(iso) = data.iso {
        if let Ok(short_iso) = u16::try_from(iso) {
            entries.push(RawIfdEntry::short(0x8827, short_iso));
        } else {
            entries.push(RawIfdEntry::long(0x8827, iso));
        }
    }
    if let Some(dt) = &data.date_time_original {
        entries.push(RawIfdEntry::ascii(0x9003, dt));
    }
    if let Some(dt) = &data.date_time_digitized {
        entries.push(RawIfdEntry::ascii(0x9004, dt));
    }
    if let Some((n, d)) = data.exposure_bias {
        entries.push(RawIfdEntry::srational(0x9204, n, d));
    }
    if let Some(metering) = data.metering_mode {
        entries.push(RawIfdEntry::short(0x9207, metering));
    }
    if let Some(flash) = data.flash {
        entries.push(RawIfdEntry::short(0x9209, flash));
    }
    if let Some((n, d)) = data.focal_length {
        entries.push(RawIfdEntry::rational(0x920A, n, d));
    }
    entries.push(RawIfdEntry::short(0xA001, if is_srgb { 1 } else { 0xFFFF }));
    if let Some(wb) = data.white_balance {
        entries.push(RawIfdEntry::short(0xA403, wb));
    }
    if let Some(f35) = data.focal_length_35mm {
        entries.push(RawIfdEntry::short(0xA405, f35));
    }
    if let Some(lm) = &data.lens_make {
        entries.push(RawIfdEntry::ascii(0xA433, lm));
    }
    if let Some(lens) = &data.lens_model {
        entries.push(RawIfdEntry::ascii(0xA434, lens));
    }
    entries
}

fn build_gps_ifd(gps: &ExportGpsData) -> Vec<RawIfdEntry> {
    let mut entries = vec![
        RawIfdEntry::bytes(0x0000, TYPE_BYTE, &[2, 3, 0, 0]),
        RawIfdEntry::ascii(0x0001, &gps.lat_ref.to_string()),
        RawIfdEntry::rationals(0x0002, &gps.lat),
        RawIfdEntry::ascii(0x0003, &gps.lon_ref.to_string()),
        RawIfdEntry::rationals(0x0004, &gps.lon),
    ];
    if let Some(alt_ref) = gps.alt_ref {
        entries.push(RawIfdEntry::bytes(0x0005, TYPE_BYTE, &[alt_ref]));
    }
    if let Some((n, d)) = gps.alt {
        entries.push(RawIfdEntry::rational(0x0006, n, d));
    }
    entries
}

fn build_ifd0(data: &ExportExifData, software: &str, has_gps: bool) -> Vec<RawIfdEntry> {
    let mut ifd0 = Vec::new();
    if let Some(desc) = &data.image_description {
        ifd0.push(RawIfdEntry::ascii(0x010E, desc));
    }
    if let Some(make) = &data.make {
        ifd0.push(RawIfdEntry::ascii(0x010F, make));
    }
    if let Some(model) = &data.model {
        ifd0.push(RawIfdEntry::ascii(0x0110, model));
    }
    // Exported pixels are always already upright.
    ifd0.push(RawIfdEntry::short(0x0112, 1));
    if !software.is_empty() {
        ifd0.push(RawIfdEntry::ascii(0x0131, software));
    }
    if let Some(dt) = &data.date_time {
        ifd0.push(RawIfdEntry::ascii(0x0132, dt));
    }
    if let Some(artist) = &data.artist {
        ifd0.push(RawIfdEntry::ascii(0x013B, artist));
    }
    if let Some(copy) = &data.copyright {
        ifd0.push(RawIfdEntry::ascii(0x8298, copy));
    }

    // Reserve exact pointer entries in IFD0 so `serialized_ifd_size(&ifd0)` is exact.
    ifd0.push(RawIfdEntry::long(0x8769, 0));
    if has_gps {
        ifd0.push(RawIfdEntry::long(0x8825, 0));
    }
    ifd0
}

/// Encodes an EXIF payload as a standalone Little-Endian TIFF container (without `"Exif\0\0"`).
///
/// Directly accepted by `image`'s `JpegEncoder::set_exif_metadata`, `PngEncoder::set_exif_metadata`,
/// and `WebPEncoder::set_exif_metadata`.
#[must_use]
pub fn encode_exif_tiff_bytes(
    data: &ExportExifData,
    include_gps: bool,
    is_srgb: bool,
    software: &str,
) -> Vec<u8> {
    let exif_entries = build_exif_ifd(data, is_srgb);
    let gps_entries = include_gps
        .then_some(())
        .and(data.gps.as_ref())
        .map(build_gps_ifd);
    let mut ifd0 = build_ifd0(data, software, gps_entries.is_some());

    let ifd0_size = serialized_ifd_size(&ifd0);
    let exif_offset = (8 + ifd0_size) as u32;
    let exif_size = serialized_ifd_size(&exif_entries);
    let gps_offset = exif_offset + exif_size as u32;

    for entry in &mut ifd0 {
        if entry.tag == 0x8769 {
            entry.data = exif_offset.to_le_bytes().to_vec();
        } else if entry.tag == 0x8825 {
            entry.data = gps_offset.to_le_bytes().to_vec();
        }
    }

    let total =
        8 + ifd0_size + exif_size + gps_entries.as_ref().map_or(0, |g| serialized_ifd_size(g));
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"II");
    out.extend_from_slice(&42u16.to_le_bytes());
    out.extend_from_slice(&8u32.to_le_bytes());
    write_ifd_block(&mut out, ifd0);
    write_ifd_block(&mut out, exif_entries);
    if let Some(gps) = gps_entries {
        write_ifd_block(&mut out, gps);
    }
    out
}
