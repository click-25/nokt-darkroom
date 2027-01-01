//! Old recent rows for DCIM subfolders have a photo sample but no card id.
//! Resolve them on the scan worker. A reused drive letter alone is insufficient.
use super::{CancellationToken, StateError, Workspace, camera::CardScope, smart::Source};
use nokt_raw::{
    media::{self, CameraMedia},
    sidecar::{LocalSidecar, local_data_dir},
};
use nokt_types::PhotoId;
use std::{fs, io, path::Path};

fn cached_card(
    relative: &Path,
    sample: u64,
    token: &CancellationToken,
) -> io::Result<Option<PhotoId>> {
    let directories = match fs::read_dir(local_data_dir()?.join("offline")) {
        Ok(dirs) => dirs,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let key = PhotoId::from_path(relative);
    let mut found = None;
    for dir in directories {
        if token.is_cancelled() {
            return Ok(None);
        }
        let name = dir?.file_name();
        let Some(id) = name
            .to_str()
            .filter(|s| s.len() == 16)
            .and_then(|s| u64::from_str_radix(s, 16).ok())
            .map(PhotoId::from_raw)
        else {
            continue;
        };
        if Source::matches(id, key, sample) && found.replace(id).is_some() {
            return Ok(None);
        }
    }
    Ok(found)
}

pub(super) fn identify(saved: &mut Workspace, token: &CancellationToken) -> Result<(), StateError> {
    let root = saved.origin.dcim().ok_or(StateError::CardPreviewMissing)?;
    let relative = saved
        .active
        .strip_prefix(root)
        .map_err(|_| StateError::CardPreviewMissing)?;
    if !saved.origin.includes(&saved.active)
        || relative
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return Err(StateError::CardPreviewMissing);
    }
    let matches = |media: &CameraMedia| {
        let photo = media.root.join(relative);
        if let Some(sample) = saved.sample {
            LocalSidecar::on_card(&photo, media).is_ok_and(|local| local.sample() == sample)
        } else {
            media.root == root && photo.is_file()
        }
    };
    let current = media::identify(root).filter(matches).or_else(|| {
        let mut cards = media::mounted()
            .into_iter()
            .filter(|m| m.root != root && !token.is_cancelled() && matches(m));
        let card = cards.next()?;
        cards.next().is_none().then_some(card)
    });
    let id = if let Some(media) = current {
        media.id
    } else {
        cached_card(
            relative,
            saved.sample.ok_or(StateError::CardPreviewMissing)?,
            token,
        )?
        .ok_or(StateError::CardPreviewMissing)?
    };
    saved.origin.card = Some(CardScope {
        shoot: None,
        linked: None,
        id,
        label: saved
            .root()
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        batch: None,
    });
    Ok(())
}
