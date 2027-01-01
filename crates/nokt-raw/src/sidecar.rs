//! Versioned sidecars in the local Nokt data directory. Adjacent files are read-only.
//!
//! Guarantees:
//! - Original photo files are never modified.
//! - Every write uses temp-file in the same directory -> `sync_all()` (`fsync`) -> atomic `rename`.
//! - Migrates v1 through v13 to v14 in memory,
//!   while rejecting unknown/future schema versions explicitly.

use std::fs::File;
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};

use nokt_types::{
    SIDECAR_SCHEMA_VERSION, SIDECAR_SCHEMA_VERSION_V1, SIDECAR_SCHEMA_VERSION_V2,
    SIDECAR_SCHEMA_VERSION_V3, SidecarFile,
};
use tempfile::Builder;

use crate::RawError;

/// Suffix appended to the original photo filename for non-destructive sidecars.
pub const SIDECAR_SUFFIX: &str = ".nokt.json";

mod location;
pub use location::{LocalSidecar, local_data_dir, sidecar_path_for};

fn legacy_path(photo: &Path) -> PathBuf {
    let mut name = photo.as_os_str().to_owned();
    name.push(SIDECAR_SUFFIX);
    name.into()
}

/// Reads local edits first. Only absence permits a fallback to an adjacent legacy file.
pub fn read_sidecar(photo_path: &Path) -> Result<Option<SidecarFile>, RawError> {
    match LocalSidecar::locate(photo_path) {
        Ok(local) => local.read(photo_path),
        Err(RawError::Io(err)) if err.kind() == std::io::ErrorKind::NotFound => {
            read_file(&legacy_path(photo_path))
        }
        Err(err) => Err(err),
    }
}

fn read_file(path: &Path) -> Result<Option<SidecarFile>, RawError> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut sidecar: SidecarFile = serde_json::from_reader(BufReader::new(file))?;
    if !matches!(
        sidecar.schema_version,
        SIDECAR_SCHEMA_VERSION_V1
            | SIDECAR_SCHEMA_VERSION_V2
            | SIDECAR_SCHEMA_VERSION_V3
            | nokt_types::SIDECAR_SCHEMA_VERSION_V4
            | nokt_types::SIDECAR_SCHEMA_VERSION_V5
            | nokt_types::SIDECAR_SCHEMA_VERSION_V6
            | nokt_types::SIDECAR_SCHEMA_VERSION_V7
            | nokt_types::SIDECAR_SCHEMA_VERSION_V8
            | nokt_types::SIDECAR_SCHEMA_VERSION_V9
            | nokt_types::SIDECAR_SCHEMA_VERSION_V10
            | nokt_types::SIDECAR_SCHEMA_VERSION_V11
            | nokt_types::SIDECAR_SCHEMA_VERSION_V12
            | nokt_types::SIDECAR_SCHEMA_VERSION_V13
            | SIDECAR_SCHEMA_VERSION
    ) {
        return Err(RawError::InvalidSidecarSchema {
            found: sidecar.schema_version,
            expected: SIDECAR_SCHEMA_VERSION,
        });
    }
    if sidecar.schema_version < nokt_types::SIDECAR_SCHEMA_VERSION_V4 {
        sidecar.params.camera_match = None;
        sidecar.params.calibration = nokt_types::CameraCalibration::Legacy;
        sidecar.params.profile = nokt_types::RawProfile::Linear;
    }
    sidecar.schema_version = SIDECAR_SCHEMA_VERSION;
    sidecar.params = sidecar.params.clamped();
    sidecar.library.stars = sidecar.library.stars.min(5);
    for snap in &mut sidecar.library.snapshots {
        let taken = std::mem::replace(snap, nokt_types::PhotoSnapshot::unnamed(Default::default()));
        *snap = taken.sanitized();
    }
    Ok(Some(sidecar))
}

/// Atomically persists a versioned sidecar via same-directory temp file + `fsync` + atomic rename.
pub fn write_sidecar_atomic(photo_path: &Path, sidecar: &SidecarFile) -> Result<PathBuf, RawError> {
    LocalSidecar::locate(photo_path)?.write(sidecar)
}

fn write_local(target: &Path, sidecar: &SidecarFile) -> Result<PathBuf, RawError> {
    if sidecar.schema_version != SIDECAR_SCHEMA_VERSION {
        return Err(RawError::InvalidSidecarSchema {
            found: sidecar.schema_version,
            expected: SIDECAR_SCHEMA_VERSION,
        });
    }

    let parent = target
        .parent()
        .ok_or_else(|| std::io::Error::other("Invalid local path"))?;
    std::fs::create_dir_all(parent)?;

    let sanitized = SidecarFile {
        schema_version: SIDECAR_SCHEMA_VERSION,
        library: sidecar.library.clone(),
        working_space: sidecar.working_space,
        params: sidecar.params.clone().clamped(),
    };
    let mut payload = serde_json::to_vec_pretty(&sanitized)?;
    payload.push(b'\n');

    let mut temp = Builder::new()
        .prefix(".nokt-sidecar-")
        .suffix(".tmp")
        .tempfile_in(parent)?;

    temp.write_all(&payload)?;
    temp.as_file().sync_all()?;

    temp.persist(target)
        .map_err(|err| RawError::Io(err.error))?;
    Ok(target.to_owned())
}

#[cfg(test)]
mod advanced;

#[cfg(test)]
mod tests;
