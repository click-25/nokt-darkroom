//! TIFF-specific IFD layout, tag values and 16-bit RGB output.

use super::{EXPORT_SOFTWARE_TAG, WorkflowError};
use image::{ImageBuffer, Rgb};
use nokt_raw::ExportExifData;
use nokt_types::ExportMetadataPolicy;
use std::{
    borrow::Cow,
    io::{self, Write},
};

struct TiffUndefined<'a>(&'a [u8]);
impl tiff::encoder::TiffValue for TiffUndefined<'_> {
    const BYTE_LEN: u8 = 1;
    const FIELD_TYPE: tiff::tags::Type = tiff::tags::Type::UNDEFINED;
    fn count(&self) -> usize {
        self.0.len()
    }
    fn data(&self) -> Cow<'_, [u8]> {
        Cow::Borrowed(self.0)
    }
}

struct TiffRational([u8; 8]);
impl TiffRational {
    fn new(num: u32, denom: u32) -> Self {
        let mut bytes = [0u8; 8];
        bytes[..4].copy_from_slice(&num.to_ne_bytes());
        bytes[4..].copy_from_slice(&denom.to_ne_bytes());
        Self(bytes)
    }
}
impl tiff::encoder::TiffValue for TiffRational {
    const BYTE_LEN: u8 = 8;
    const FIELD_TYPE: tiff::tags::Type = tiff::tags::Type::RATIONAL;
    fn count(&self) -> usize {
        1
    }
    fn data(&self) -> Cow<'_, [u8]> {
        Cow::Borrowed(&self.0)
    }
}

struct TiffRationals(Vec<u8>);
impl TiffRationals {
    fn from_pairs(pairs: &[(u32, u32)]) -> Self {
        let mut bytes = Vec::with_capacity(pairs.len() * 8);
        for &(num, denom) in pairs {
            bytes.extend_from_slice(&num.to_ne_bytes());
            bytes.extend_from_slice(&denom.to_ne_bytes());
        }
        Self(bytes)
    }
}
impl tiff::encoder::TiffValue for TiffRationals {
    const BYTE_LEN: u8 = 8;
    const FIELD_TYPE: tiff::tags::Type = tiff::tags::Type::RATIONAL;
    fn count(&self) -> usize {
        self.0.len() / 8
    }
    fn data(&self) -> Cow<'_, [u8]> {
        Cow::Borrowed(&self.0)
    }
}

struct TiffSRational([u8; 8]);
impl TiffSRational {
    fn new(num: i32, denom: i32) -> Self {
        let mut bytes = [0u8; 8];
        bytes[..4].copy_from_slice(&num.to_ne_bytes());
        bytes[4..].copy_from_slice(&denom.to_ne_bytes());
        Self(bytes)
    }
}
impl tiff::encoder::TiffValue for TiffSRational {
    const BYTE_LEN: u8 = 8;
    const FIELD_TYPE: tiff::tags::Type = tiff::tags::Type::SRATIONAL;
    fn count(&self) -> usize {
        1
    }
    fn data(&self) -> Cow<'_, [u8]> {
        Cow::Borrowed(&self.0)
    }
}

fn clean_tiff_ascii(text: &str) -> Option<String> {
    let cleaned: String = text.chars().filter(|&c| c != '\0').take(2048).collect();
    (!cleaned.is_empty()).then_some(cleaned)
}

pub(super) fn write_tiff_16<W: Write + io::Seek>(
    writer: W,
    rgb: &ImageBuffer<Rgb<u16>, Vec<u16>>,
    icc_bytes: &[u8],
    exif: Option<&ExportExifData>,
    policy: ExportMetadataPolicy,
    is_srgb: bool,
) -> Result<(), WorkflowError> {
    use tiff::tags::Tag;

    let mut enc = tiff::encoder::TiffEncoder::new(writer)?;

    let (exif_offset, gps_offset) = if policy != ExportMetadataPolicy::StripAll {
        // Write ExifIFD entries in strictly ascending TIFF tag-ID order.
        let mut exif_dir = enc.extra_directory()?;
        if let Some(meta) = exif {
            if let Some((n, d)) = meta.exposure_time {
                exif_dir.write_tag(Tag::Unknown(0x829A), TiffRational::new(n, d))?;
            }
            if let Some((n, d)) = meta.f_number {
                exif_dir.write_tag(Tag::Unknown(0x829D), TiffRational::new(n, d))?;
            }
            if let Some(prog) = meta.exposure_program {
                exif_dir.write_tag(Tag::Unknown(0x8822), prog)?;
            }
            if let Some(iso) = meta.iso {
                if let Ok(short_iso) = u16::try_from(iso) {
                    exif_dir.write_tag(Tag::Unknown(0x8827), short_iso)?;
                } else {
                    exif_dir.write_tag(Tag::Unknown(0x8827), iso)?;
                }
            }
        }
        exif_dir.write_tag(Tag::ExifVersion, TiffUndefined(b"0232"))?;
        if let Some(meta) = exif {
            if let Some(dt) = meta
                .date_time_original
                .as_deref()
                .and_then(clean_tiff_ascii)
            {
                exif_dir.write_tag(Tag::Unknown(0x9003), dt.as_str())?;
            }
            if let Some(dt) = meta
                .date_time_digitized
                .as_deref()
                .and_then(clean_tiff_ascii)
            {
                exif_dir.write_tag(Tag::Unknown(0x9004), dt.as_str())?;
            }
            if let Some((n, d)) = meta.exposure_bias {
                exif_dir.write_tag(Tag::Unknown(0x9204), TiffSRational::new(n, d))?;
            }
            if let Some(m) = meta.metering_mode {
                exif_dir.write_tag(Tag::Unknown(0x9207), m)?;
            }
            if let Some(f) = meta.flash {
                exif_dir.write_tag(Tag::Unknown(0x9209), f)?;
            }
            if let Some((n, d)) = meta.focal_length {
                exif_dir.write_tag(Tag::Unknown(0x920A), TiffRational::new(n, d))?;
            }
        }
        exif_dir.write_tag(Tag::Unknown(0xA001), if is_srgb { 1u16 } else { 0xFFFFu16 })?;
        if let Some(meta) = exif {
            if let Some(wb) = meta.white_balance {
                exif_dir.write_tag(Tag::Unknown(0xA403), wb)?;
            }
            if let Some(f35) = meta.focal_length_35mm {
                exif_dir.write_tag(Tag::Unknown(0xA405), f35)?;
            }
            if let Some(lm) = meta.lens_make.as_deref().and_then(clean_tiff_ascii) {
                exif_dir.write_tag(Tag::Unknown(0xA433), lm.as_str())?;
            }
            if let Some(lens) = meta.lens_model.as_deref().and_then(clean_tiff_ascii) {
                exif_dir.write_tag(Tag::Unknown(0xA434), lens.as_str())?;
            }
        }
        let exif_off = exif_dir.finish_with_offsets()?.offset;

        let gps_off = if policy == ExportMetadataPolicy::PreserveAll
            && let Some(gps) = exif.and_then(|e| e.gps.as_ref())
        {
            let mut gps_dir = enc.extra_directory()?;
            gps_dir.write_tag(Tag::Unknown(0x0000), &[2u8, 3, 0, 0][..])?;
            let lat_ref = gps.lat_ref.to_string();
            let lon_ref = gps.lon_ref.to_string();
            gps_dir.write_tag(Tag::Unknown(0x0001), lat_ref.as_str())?;
            gps_dir.write_tag(Tag::Unknown(0x0002), TiffRationals::from_pairs(&gps.lat))?;
            gps_dir.write_tag(Tag::Unknown(0x0003), lon_ref.as_str())?;
            gps_dir.write_tag(Tag::Unknown(0x0004), TiffRationals::from_pairs(&gps.lon))?;
            if let Some(alt_ref) = gps.alt_ref {
                gps_dir.write_tag(Tag::Unknown(0x0005), alt_ref)?;
            }
            if let Some((n, d)) = gps.alt {
                gps_dir.write_tag(Tag::Unknown(0x0006), TiffRational::new(n, d))?;
            }
            Some(gps_dir.finish_with_offsets()?.offset)
        } else {
            None
        };
        (Some(exif_off), gps_off)
    } else {
        (None, None)
    };

    let (w, h) = rgb.dimensions();
    let mut frame = enc.new_image::<tiff::encoder::colortype::RGB16>(w, h)?;
    {
        let dir = frame.encoder();
        dir.write_tag(Tag::IccProfile, TiffUndefined(icc_bytes))?;
        dir.write_tag(Tag::Orientation, 1u16)?;
        if policy != ExportMetadataPolicy::StripAll {
            dir.write_tag(Tag::Software, EXPORT_SOFTWARE_TAG)?;
            if let Some(meta) = exif {
                if let Some(desc) = meta.image_description.as_deref().and_then(clean_tiff_ascii) {
                    dir.write_tag(Tag::ImageDescription, desc.as_str())?;
                }
                if let Some(make) = meta.make.as_deref().and_then(clean_tiff_ascii) {
                    dir.write_tag(Tag::Make, make.as_str())?;
                }
                if let Some(model) = meta.model.as_deref().and_then(clean_tiff_ascii) {
                    dir.write_tag(Tag::Model, model.as_str())?;
                }
                if let Some(dt) = meta.date_time.as_deref().and_then(clean_tiff_ascii) {
                    dir.write_tag(Tag::DateTime, dt.as_str())?;
                }
                if let Some(artist) = meta.artist.as_deref().and_then(clean_tiff_ascii) {
                    dir.write_tag(Tag::Artist, artist.as_str())?;
                }
                if let Some(copy) = meta.copyright.as_deref().and_then(clean_tiff_ascii) {
                    dir.write_tag(Tag::Copyright, copy.as_str())?;
                }
            }
            if let Some(off) = exif_offset {
                dir.write_tag(Tag::ExifDirectory, off)?;
            }
            if let Some(off) = gps_offset {
                dir.write_tag(Tag::GpsDirectory, off)?;
            }
        }
    }
    frame.write_data(rgb.as_raw())?;
    Ok(())
}
