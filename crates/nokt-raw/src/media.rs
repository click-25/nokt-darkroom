//! Read-only camera media discovery. Call only from an I/O worker.
use nokt_types::PhotoId;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CameraMedia {
    pub root: PathBuf,
    pub id: PhotoId,
    pub label: String,
}

pub fn is_dcim(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("DCIM"))
}

#[cfg(windows)]
fn volumes() -> Vec<PathBuf> {
    use winsafe::{GetDriveType, GetLogicalDriveStrings, co::DRIVE};
    GetLogicalDriveStrings()
        .unwrap_or_default()
        .into_iter()
        .filter(|v| matches!(GetDriveType(Some(v)), DRIVE::REMOVABLE | DRIVE::FIXED))
        .map(PathBuf::from)
        .collect()
}

#[cfg(target_os = "macos")]
fn volumes() -> Vec<PathBuf> {
    fs::read_dir("/Volumes")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect()
}

#[cfg(not(any(windows, target_os = "macos")))]
fn volumes() -> Vec<PathBuf> {
    Vec::new()
}

pub fn mounted() -> Vec<CameraMedia> {
    volumes()
        .into_iter()
        .filter_map(|root| identify(&root.join("DCIM")))
        .collect()
}

fn volume(parent: &Path) -> (String, String) {
    let name = parent
        .file_name()
        .unwrap_or(parent.as_os_str())
        .to_string_lossy()
        .into_owned();
    #[cfg(windows)]
    if parent.parent().is_none() {
        let mut serial = 0;
        let mut label = String::new();
        if winsafe::GetVolumeInformation(
            parent.to_str(),
            Some(&mut label),
            Some(&mut serial),
            None,
            None,
            None,
        )
        .is_ok()
            && serial != 0
        {
            return (
                format!("volume-{serial}"),
                if label.is_empty() { name } else { label },
            );
        }
    }
    #[cfg(target_os = "macos")]
    if parent.parent() == Some(Path::new("/Volumes"))
        && let Ok(birth) = fs::metadata(parent).and_then(|m| m.created())
    {
        return (format!("volume-{birth:?}"), name);
    }
    (parent.to_string_lossy().into_owned(), name)
}

/// A volume serial alone can be reused. Include the DCIM creation time,
/// and always validate the individual photo sample before restoring edits.
pub fn identify(root: &Path) -> Option<CameraMedia> {
    if !is_dcim(root) {
        return None;
    }
    let meta = fs::symlink_metadata(root).ok()?;
    if !meta.is_dir() {
        return None;
    }
    let (volume, label) = volume(root.parent()?);
    let birth = meta
        .created()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    let id = PhotoId::from_path(Path::new(&format!("{volume}|{birth:?}")));
    Some(CameraMedia {
        root: root.to_owned(),
        id,
        label,
    })
}
