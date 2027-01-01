//! Resolve the save destination once on the scan worker. Neither autosave nor
//! manual save needs the source volume to still be mounted.
use super::{RawError, SidecarFile, legacy_path, read_file, write_local};
use nokt_types::PhotoId;
use std::{
    env,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

/// Never fall back to the working directory (it can be a camera card).
pub fn local_data_dir() -> io::Result<PathBuf> {
    let absolute = |key: &str| {
        env::var_os(key)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let base = if cfg!(windows) {
        absolute("LOCALAPPDATA")
            .or_else(|| absolute("USERPROFILE").map(|home| home.join("AppData/Local")))
    } else if cfg!(target_os = "macos") {
        absolute("HOME").map(|home| home.join("Library/Application Support"))
    } else {
        absolute("XDG_DATA_HOME").or_else(|| absolute("HOME").map(|home| home.join(".local/share")))
    };
    base.map(|p| p.join("Nokt"))
        .ok_or_else(|| io::Error::other("Local Nokt data directory unavailable"))
}

pub fn sidecar_path_for(photo: &Path) -> Result<PathBuf, RawError> {
    Ok(LocalSidecar::locate(photo)?.0)
}

/// Local-only write capability. The path cannot be set by a workspace file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalSidecar(PathBuf, Option<PathBuf>, u64);

impl LocalSidecar {
    pub fn locate(photo: &Path) -> Result<Self, RawError> {
        let path = std::path::absolute(photo)?;
        if let Some(media) = path.ancestors().find_map(crate::media::identify) {
            return Self::on_card(&path, &media);
        }
        let sample = source_sample(&path)?;
        Ok(Self(Self::absolute_key(&path, sample)?, None, sample))
    }

    fn absolute_key(path: &Path, sample: u64) -> Result<PathBuf, RawError> {
        let folder = PhotoId::from_path(
            path.parent()
                .ok_or_else(|| io::Error::other("Missing photo folder"))?,
        );
        let id = PhotoId::from_path(path);
        Ok(local_data_dir()?
            .join("edits")
            .join(folder.to_string())
            .join(format!("{id}-{sample:016x}{}", super::SIDECAR_SUFFIX)))
    }

    pub fn on_card(path: &Path, media: &crate::media::CameraMedia) -> Result<Self, RawError> {
        let sample = source_sample(path)?;
        let relative = path
            .strip_prefix(&media.root)
            .map_err(|_| io::Error::other("Photo outside camera directory"))?;
        let mut location = Self::card_key(media.id, relative, sample)?;
        location.1 = Some(Self::absolute_key(path, sample)?);
        Ok(location)
    }

    /// Only hashes and a sample can enter the local filename, including for offline proxies.
    pub fn card_key(card: PhotoId, relative: &Path, sample: u64) -> Result<Self, RawError> {
        let id = PhotoId::from_path(relative);
        let target = local_data_dir()?
            .join("edits")
            .join(format!("card-{card}"))
            .join(format!("{id}-{sample:016x}{}", super::SIDECAR_SUFFIX));
        Ok(Self(target, None, sample))
    }

    pub fn sample(&self) -> u64 {
        self.2
    }

    /// A legacy read fallback can differ offline. The writable identity cannot.
    pub fn same_destination(&self, other: &Self) -> bool {
        self.0 == other.0 && self.2 == other.2
    }

    pub fn read_local(&self) -> Result<Option<SidecarFile>, RawError> {
        read_file(&self.0)
    }

    pub fn read(&self, photo: &Path) -> Result<Option<SidecarFile>, RawError> {
        match read_file(&self.0)? {
            Some(file) => Ok(Some(file)),
            None => {
                if let Some(old) = &self.1
                    && let Some(file) = read_file(old)?
                {
                    return Ok(Some(file));
                }
                read_file(&legacy_path(photo))
            }
        }
    }

    pub fn write(&self, file: &SidecarFile) -> Result<PathBuf, RawError> {
        write_local(&self.0, file)
    }
}

// Camera counters and drive letters repeat. Sample bounded regions rather than
// reading an entire 45 MP RAW during enumeration. This is an identity hint.
fn source_sample(path: &Path) -> io::Result<u64> {
    let mut file = File::open(path)?;
    let meta = file.metadata()?;
    let len = meta.len();
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut feed = |bytes: &[u8]| {
        for &byte in bytes {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    feed(&len.to_le_bytes());
    let mut buffer = [0; 4096];
    let last = len.saturating_sub(buffer.len() as u64);
    let mut end = 0;
    for start in [0, last / 2, last] {
        let offset = start.max(end);
        if offset >= len {
            break;
        }
        if offset != end {
            file.seek(SeekFrom::Start(offset))?;
        }
        let n = (len - offset).min(buffer.len() as u64) as usize;
        file.read_exact(&mut buffer[..n])?;
        feed(&buffer[..n]);
        end = offset + n as u64;
    }
    Ok(hash)
}
