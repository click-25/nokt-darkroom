//! One immutable, independently replaceable edit proxy per relative card path.
//! Read just the header for grid reconstruction and just the small JPEG for tiles.
use super::{AppState, OfflinePreview};
use crate::{DEFAULT_PREVIEW_MAX_EDGE, DEFAULT_THUMBNAIL_MAX_EDGE, ThumbnailRgba8};
use nokt_raw::{media::CameraMedia, sidecar::local_data_dir, smart_preview};
use nokt_types::{
    CameraCalibration, CameraMatch, ImageDimensions, PhotoEntry, PhotoId, SidecarFile,
    WorkingColorSpace,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::PathBuf,
    sync::Arc,
    time::SystemTime,
};

// Existing proxies must remain usable while the card is offline. Rebuild old
// raster proxies when reconnected, since v1 did not honor embedded profiles.
const VERSION: u32 = 2;
const MAX_HEADER: usize = 4 * 1024 * 1024;
const MAX_RGB: usize = 32 * 1024 * 1024;
const MAX_THUMB: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Stamp {
    pub bytes: u64,
    pub modified: SystemTime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Source {
    card: PhotoId,
    relative: PhotoId,
    pub(super) sample: u64,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Header {
    version: u32,
    pub source: Source,
    pub stamp: Stamp,
    dimensions: ImageDimensions,
    space: WorkingColorSpace,
    kelvin: Option<f32>,
    pub calibration: CameraCalibration,
    camera_match: Option<CameraMatch>,
    range: [f32; 2],
    thumb: usize,
    rgb: usize,
    alpha: usize,
    crc: u32,
    // For photos with only a legacy adjacent sidecar, don't lose the initial
    // parameters or marks on the first offline edit. Local edits always win.
    pub inherited: Option<SidecarFile>,
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Offline preview missing or damaged. Reconnect the card.",
    )
}

fn path(card: PhotoId, relative: PhotoId) -> io::Result<PathBuf> {
    Ok(local_data_dir()?
        .join("offline")
        .join(card.to_string())
        .join(format!("{relative}.nkp")))
}

impl Header {
    fn read(mut file: File, card: PhotoId, relative: PhotoId) -> io::Result<(Self, File)> {
        let mut prefix = [0; 8];
        file.read_exact(&mut prefix)?;
        let n = u32::from_le_bytes(prefix[..4].try_into().map_err(|_| invalid())?) as usize;
        if n > MAX_HEADER {
            return Err(invalid());
        }
        let mut data = vec![0; n];
        file.read_exact(&mut data)?;
        if crc32fast::hash(&data).to_le_bytes() != prefix[4..] {
            return Err(invalid());
        }
        let h: Self = serde_json::from_slice(&data).map_err(|_| invalid())?;
        let d = h.dimensions;
        if !(1..=VERSION).contains(&h.version)
            || h.source.card != card
            || h.source.relative != relative
            || d.is_empty()
            || d.width.max(d.height) > DEFAULT_PREVIEW_MAX_EDGE
            || h.thumb == 0
            || h.thumb > MAX_THUMB
            || h.rgb == 0
            || h.rgb > MAX_RGB
            || (h.alpha != 0 && h.alpha != d.pixel_count() as usize * 2)
            || file.metadata()?.len() != (8 + n + h.thumb + h.rgb + h.alpha) as u64
        {
            return Err(invalid());
        }
        Ok((h, file))
    }

    pub(super) fn current_color(&self, entry: &PhotoEntry) -> bool {
        self.version == VERSION || entry.format.is_raw()
    }

    pub fn lookup(media: &CameraMedia, entry: &PhotoEntry, stamp: Stamp) -> io::Result<Self> {
        let relative = PhotoId::from_path(
            entry
                .path
                .strip_prefix(&media.root)
                .map_err(|_| invalid())?,
        );
        let (h, _) = Self::read(File::open(path(media.id, relative)?)?, media.id, relative)?;
        if stamp != h.stamp {
            return Err(invalid());
        }
        Ok(h)
    }

    fn payload(&self, mut file: File) -> io::Result<Vec<u8>> {
        let mut data = vec![0; self.thumb + self.rgb + self.alpha];
        file.read_exact(&mut data)?;
        if self.crc != crc32fast::hash(&data) {
            return Err(invalid());
        }
        Ok(data)
    }
}

pub(super) fn size(card: PhotoId, key: PhotoId) -> Option<u64> {
    fs::metadata(path(card, key).ok()?).ok().map(|m| m.len())
}

/// Delete only a validated application-owned proxy; source paths never enter this path.
pub(super) fn discard(card: PhotoId, relative: &std::path::Path) -> io::Result<()> {
    let key = PhotoId::from_path(relative);
    let file = path(card, key)?;
    let base = local_data_dir()?.canonicalize()?;
    if file.canonicalize()?
        != base
            .join("offline")
            .join(card.to_string())
            .join(format!("{key}.nkp"))
    {
        return Err(invalid());
    }
    let (header, _) = Header::read(File::open(&file)?, card, key)?;
    // A legacy adjacent sidecar may be the only copy of the initial edits
    // available offline. Persist it locally before releasing its container.
    if let Some(inherited) = header.inherited {
        let dest = nokt_raw::sidecar::LocalSidecar::card_key(card, relative, header.source.sample)
            .map_err(io::Error::other)?;
        if dest.read_local().map_err(io::Error::other)?.is_none() {
            dest.write(&inherited).map_err(io::Error::other)?;
        }
    }
    super::proxy::discard(card, key, header.source.sample)?;
    fs::remove_file(file)
}

impl Source {
    pub(super) fn matches(card: PhotoId, relative: PhotoId, sample: u64) -> bool {
        Self {
            card,
            relative,
            sample,
        }
        .open()
        .is_ok()
    }

    pub(super) fn exists(
        card: PhotoId,
        relative: PhotoId,
        sample: u64,
        calibration: CameraCalibration,
    ) -> bool {
        Self {
            card,
            relative,
            sample,
        }
        .open()
        .is_ok_and(|(header, _)| header.calibration == calibration)
    }

    pub(super) fn new(media: &CameraMedia, entry: &PhotoEntry, sample: u64) -> io::Result<Self> {
        let relative = entry
            .path
            .strip_prefix(&media.root)
            .map_err(|_| invalid())?;
        Ok(Self {
            card: media.id,
            relative: PhotoId::from_path(relative),
            sample,
        })
    }

    fn open(self) -> io::Result<(Header, File)> {
        let file = File::open(path(self.card, self.relative)?)?;
        let (h, file) = Header::read(file, self.card, self.relative)?;
        if h.source != self {
            return Err(invalid());
        }
        Ok((h, file))
    }

    pub(super) fn valid(
        self,
        stamp: Stamp,
        calibration: CameraCalibration,
        inherited: &Option<SidecarFile>,
        entry: &PhotoEntry,
    ) -> bool {
        self.open().is_ok_and(|(h, file)| {
            h.current_color(entry)
                && h.stamp == stamp
                && h.calibration == calibration
                && &h.inherited == inherited
                && h.payload(file).is_ok()
        })
    }

    pub(crate) fn thumbnail(self) -> io::Result<ThumbnailRgba8> {
        let (h, mut file) = self.open()?;
        let mut data = vec![0; h.thumb];
        file.read_exact(&mut data)?;
        smart_preview::thumbnail(&data, DEFAULT_THUMBNAIL_MAX_EDGE).map_err(io::Error::other)
    }

    pub(crate) fn load(self, calibration: CameraCalibration) -> io::Result<OfflinePreview> {
        let (h, file) = self.open()?;
        if calibration != h.calibration {
            return Err(invalid());
        }
        let bytes = h.payload(file)?;
        let (rgb, alpha) = bytes[h.thumb..].split_at(h.rgb);
        let image = smart_preview::decode(rgb, alpha, h.range, h.dimensions, h.space, h.kelvin)
            .map_err(io::Error::other)?;
        Ok(OfflinePreview {
            image: Arc::new(image),
            calibration,
            camera_match: h.camera_match,
        })
    }

    pub(super) fn save(
        self,
        stamp: Stamp,
        preview: &OfflinePreview,
        encoded: smart_preview::Encoded,
        inherited: Option<SidecarFile>,
    ) -> io::Result<()> {
        let image = &preview.image;
        let mut crc = crc32fast::Hasher::new();
        let parts = [&encoded.thumbnail, &encoded.rgb, &encoded.alpha];
        for part in parts {
            crc.update(part);
        }
        let h = Header {
            version: VERSION,
            source: self,
            stamp,
            dimensions: image.dimensions,
            space: image.working_space,
            kelvin: image.as_shot_temperature_k,
            calibration: preview.calibration,
            camera_match: preview.camera_match,
            range: encoded.range,
            thumb: encoded.thumbnail.len(),
            rgb: encoded.rgb.len(),
            alpha: encoded.alpha.len(),
            crc: crc.finalize(),
            inherited,
        };
        let header = serde_json::to_vec(&h).map_err(io::Error::other)?;
        if header.len() > MAX_HEADER || h.thumb > MAX_THUMB || h.rgb > MAX_RGB {
            return Err(invalid());
        }
        let target = path(self.card, self.relative)?;
        let folder = target.parent().ok_or_else(invalid)?;
        fs::create_dir_all(folder)?;
        let mut tmp = tempfile::NamedTempFile::new_in(folder)?;
        tmp.write_all(&(header.len() as u32).to_le_bytes())?;
        tmp.write_all(&crc32fast::hash(&header).to_le_bytes())?;
        tmp.write_all(&header)?;
        for part in parts {
            tmp.write_all(part)?;
        }
        tmp.as_file().sync_all()?;
        tmp.persist(target).map_err(|e| e.error)?;
        Ok(())
    }
}

impl AppState {
    pub(crate) fn offline_source(&self, entry: &PhotoEntry) -> Option<Source> {
        let media = &self.card.as_ref()?.media;
        let original = PhotoEntry::from_path(self.original_path(entry).to_owned())?;
        Source::new(media, &original, self.local_edits.get(&entry.id)?.sample()).ok()
    }
}
