//! Bounded recovery for the current frame while its offline pass is unfinished.
//! Also reads workspaces created before whole-card previews were introduced.
use super::*;
use crate::{DEFAULT_PREVIEW_MAX_EDGE, LinearImageF16};
use nokt_raw::sidecar::{LocalSidecar, local_data_dir};
use nokt_types::{CameraCalibration, CameraMatch, ImageDimensions, PhotoId, WorkingColorSpace};
use std::{
    fs,
    io::{self, Read, Write},
};

const MAX_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Key {
    card: PhotoId,
    relative: PhotoId,
    sample: u64,
}

#[derive(Debug, Serialize, Deserialize)]
struct Header {
    schema_version: u32,
    key: Key,
    dimensions: ImageDimensions,
    color: WorkingColorSpace,
    kelvin: Option<f32>,
    calibration: CameraCalibration,
    camera_match: Option<CameraMatch>,
}

#[derive(Clone, Debug)]
pub(crate) struct Preview {
    pub image: Arc<LinearImageF16>,
    pub calibration: CameraCalibration,
    pub camera_match: Option<CameraMatch>,
}

impl Key {
    fn from_workspace(saved: &Workspace) -> Option<Self> {
        let scope = saved.origin.card.as_ref()?;
        let relative = PhotoId::from_path(saved.active.strip_prefix(saved.origin.dcim()?).ok()?);
        Some(Self {
            card: scope.id,
            relative,
            sample: saved.sample?,
        })
    }
    fn path(&self) -> io::Result<PathBuf> {
        Ok(local_data_dir()?.join("previews").join(format!(
            "{}-{}-{:016x}.f16",
            self.card, self.relative, self.sample
        )))
    }
}

pub(super) fn discard(card: PhotoId, relative: PhotoId, sample: u64) -> io::Result<()> {
    let file = Key {
        card,
        relative,
        sample,
    }
    .path()?;
    let base = local_data_dir()?.canonicalize()?.join("previews");
    if file.try_exists()? && file.canonicalize()?.parent() == Some(base.as_path()) {
        fs::remove_file(file)?;
    }
    Ok(())
}

fn prune(folder: &Path, keep: &Path) -> io::Result<()> {
    let mut total = 0;
    let mut files = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let path = entry.path();
        if !entry.file_type()?.is_file() || path.extension().is_none_or(|e| e != "f16") {
            continue;
        }
        let meta = entry.metadata()?;
        total += meta.len();
        if path != keep {
            files.push((meta.modified()?, path, meta.len()));
        }
    }
    files.sort_unstable();
    for (_, path, size) in files {
        if total <= MAX_BYTES {
            break;
        }
        if fs::remove_file(path).is_ok() {
            total -= size;
        }
    }
    Ok(())
}

pub(super) fn save(saved: &Workspace, preview: &Preview) -> io::Result<()> {
    let Some(key) = Key::from_workspace(saved) else {
        return Ok(());
    };
    if super::smart::Source::exists(key.card, key.relative, key.sample, preview.calibration)
        || fs2::available_space(local_data_dir()?)? < super::preparation::RESERVE + 64 * 1024 * 1024
    {
        return Ok(());
    }
    let target = key.path()?;
    let parent = target
        .parent()
        .ok_or_else(|| io::Error::other("Missing preview directory"))?;
    let image = &preview.image;
    let header = Header {
        schema_version: 1,
        key,
        dimensions: image.dimensions,
        color: image.working_space,
        kelvin: image.as_shot_temperature_k,
        calibration: preview.calibration,
        camera_match: preview.camera_match,
    };
    let data = serde_json::to_vec(&header).map_err(io::Error::other)?;
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(&(data.len() as u32).to_le_bytes())?;
    tmp.write_all(&data)?;
    tmp.write_all(image.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist(&target).map_err(|e| e.error)?;
    prune(parent, &target)
}

fn load(key: &Key) -> io::Result<Preview> {
    let mut file = fs::File::open(key.path()?)?;
    let invalid = || io::Error::other("Invalid offline preview. Reconnect the camera card.");
    let mut len = [0; 4];
    file.read_exact(&mut len)?;
    let n = u32::from_le_bytes(len);
    if n > 8192 {
        return Err(invalid());
    }
    let mut data = vec![0; n as usize];
    file.read_exact(&mut data)?;
    let h: Header = serde_json::from_slice(&data).map_err(io::Error::other)?;
    let d = h.dimensions;
    if h.schema_version != 1
        || h.key != *key
        || d.is_empty()
        || d.width.max(d.height) > DEFAULT_PREVIEW_MAX_EDGE
        || file.metadata()?.len() != 4 + u64::from(n) + d.pixel_count() as u64 * 8
    {
        return Err(invalid());
    }
    let mut pixels = vec![[half::f16::ZERO; 4]; d.pixel_count()];
    file.read_exact(bytemuck::cast_slice_mut(&mut pixels))?;
    let image =
        LinearImageF16::new_with_as_shot(d, h.color, h.kelvin, pixels).map_err(|_| invalid())?;
    Ok(Preview {
        image: Arc::new(image),
        calibration: h.calibration,
        camera_match: h.camera_match,
    })
}

pub(super) fn resume(saved: Workspace) -> Result<WorkspaceScan, StateError> {
    let missing = || StateError::CardPreviewMissing;
    let key = Key::from_workspace(&saved).ok_or_else(missing)?;
    let preview = match load(&key) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(missing()),
        result => result?,
    };
    let relative = saved
        .active
        .strip_prefix(saved.origin.dcim().ok_or_else(missing)?)
        .map_err(|_| missing())?;
    let location = LocalSidecar::card_key(key.card, relative, key.sample)?;
    let entry = PhotoEntry::from_path(saved.active.clone()).ok_or_else(missing)?;
    let folder = Folder::offline(entry, location, preview)?;
    Ok(WorkspaceScan {
        preparation: None,
        folder,
        origin: saved.origin,
        resume: None,
        indexed: true,
        card: None,
        followup: None,
    })
}

impl AppState {
    pub fn using_offline_preview(&self) -> bool {
        self.offline
    }

    pub(super) fn proxy_snapshot(&self, id: PhotoId) -> Option<Preview> {
        if self.offline || self.card.is_none() || !self.linear_ready_ids.contains(&id) {
            return None;
        }
        Some(Preview {
            image: self.preview_cache.peek(&id)?,
            calibration: self.live_params.calibration,
            camera_match: self.live_params.camera_match,
        })
    }
}
