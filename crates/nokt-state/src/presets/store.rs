//! Directory-backed atomic persistence store for user grading presets.

use std::io::Write;
use std::path::{Path, PathBuf};

use nokt_types::{
    EditParams, GradingPreset, PRESET_SCHEMA_VERSION, PRESET_SCHEMA_VERSION_V1, PresetFile,
    SyncGroups, apply_sync_groups, sanitize_preset_name,
};

use super::sort_user_presets;
use crate::{StateError, default_config_dir};

/// Maximum accepted size for a single user preset JSON file (512 KiB).
pub const MAX_PRESET_FILE_BYTES: u64 = 512 * 1024;

/// Maximum number of user presets loaded from the preset directory.
pub const MAX_USER_PRESETS: usize = 512;

/// Default directory for user grading presets (`<config_dir>/presets`).
#[must_use]
pub fn default_presets_dir() -> PathBuf {
    default_config_dir().join("presets")
}

/// Directory-backed atomic store for user grading presets (call only from background threads).
#[derive(Debug, Clone)]
pub struct PresetStore {
    dir: PathBuf,
}

impl PresetStore {
    #[must_use]
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    #[must_use]
    pub fn default_store() -> Self {
        Self::new(default_presets_dir())
    }

    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Scans the user preset directory, returning valid presets sorted deterministically by name.
    pub fn load_all(&self) -> Result<Vec<GradingPreset>, StateError> {
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(rd) => rd,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(err.into()),
        };

        let mut presets = Vec::new();
        for entry in entries {
            if presets.len() >= MAX_USER_PRESETS {
                break;
            }
            let Ok(entry) = entry else { continue };
            let path = entry.path();
            if !is_preset_json_path(&path) {
                continue;
            }
            match read_preset_entry(&path) {
                Ok(preset) => presets.push(preset),
                Err(err) => {
                    tracing::warn!("Skipping unreadable preset {}: {err}", path.display());
                }
            }
        }
        sort_user_presets(&mut presets);
        Ok(presets)
    }

    /// Saves a new user preset atomically into `<dir>/<id>.preset.json`.
    pub fn save_user_preset(
        &self,
        name: &str,
        grade: &EditParams,
    ) -> Result<GradingPreset, StateError> {
        let cleaned = sanitize_preset_name(name);
        if cleaned.is_empty() {
            return Err(std::io::Error::other("Preset name cannot be empty").into());
        }
        std::fs::create_dir_all(&self.dir)?;
        let id = self.make_unique_id(&cleaned);
        let normalized_grade =
            apply_sync_groups(grade, &EditParams::neutral(), SyncGroups::default_grade());
        let file = PresetFile {
            schema_version: PRESET_SCHEMA_VERSION,
            name: Some(cleaned.clone()),
            grade: normalized_grade.clone(),
        };
        let target = self.dir.join(format!("{id}.preset.json"));
        write_preset_file_atomic(&self.dir, &target, &file)?;
        Ok(GradingPreset {
            id,
            name: cleaned,
            builtin: false,
            grade: normalized_grade,
        })
    }

    /// Renames an existing user preset in place via atomic rewrite.
    pub fn rename_user_preset(
        &self,
        id: &str,
        new_name: &str,
    ) -> Result<GradingPreset, StateError> {
        let cleaned = sanitize_preset_name(new_name);
        if cleaned.is_empty() {
            return Err(std::io::Error::other("Preset name cannot be empty").into());
        }
        let target = self.resolve_existing_file(id)?;
        let existing = read_preset_entry(&target)?;
        let file = PresetFile {
            schema_version: PRESET_SCHEMA_VERSION,
            name: Some(cleaned.clone()),
            grade: existing.grade.clone(),
        };
        write_preset_file_atomic(&self.dir, &target, &file)?;
        Ok(GradingPreset {
            id: existing.id,
            name: cleaned,
            builtin: false,
            grade: existing.grade,
        })
    }

    /// Deletes a user preset file from the preset directory.
    pub fn delete_user_preset(&self, id: &str) -> Result<bool, StateError> {
        let target = match self.resolve_existing_file(id) {
            Ok(path) => path,
            Err(StateError::Io(err)) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(false);
            }
            Err(err) => return Err(err),
        };
        match std::fs::remove_file(&target) {
            Ok(()) => Ok(true),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(err) => Err(err.into()),
        }
    }

    /// Imports an external single-file preset (v1 or v2) into the user preset directory.
    pub fn import_external_file(&self, src: &Path) -> Result<GradingPreset, StateError> {
        let parsed = read_preset_entry(src)?;
        let name = if parsed.name.is_empty() {
            "Imported Preset".to_owned()
        } else {
            parsed.name
        };
        self.save_user_preset(&name, &parsed.grade)
    }

    fn make_unique_id(&self, name: &str) -> String {
        let slug: String = name
            .chars()
            .filter_map(|ch| {
                if ch.is_ascii_alphanumeric() {
                    Some(ch.to_ascii_lowercase())
                } else if ch == ' ' || ch == '-' || ch == '_' {
                    Some('-')
                } else {
                    None
                }
            })
            .take(28)
            .collect();
        let slug = slug.trim_matches('-');
        let base = if slug.is_empty() {
            "user_preset".to_owned()
        } else {
            format!("user_{slug}")
        };
        let mut candidate = base.clone();
        let mut suffix = 2usize;
        while self.dir.join(format!("{candidate}.preset.json")).exists()
            || self.dir.join(format!("{candidate}.json")).exists()
        {
            candidate = format!("{base}_{suffix}");
            suffix += 1;
        }
        candidate
    }

    fn resolve_existing_file(&self, id: &str) -> Result<PathBuf, StateError> {
        if !is_safe_preset_id(id) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Invalid preset identifier",
            )
            .into());
        }
        let primary = self.dir.join(format!("{id}.preset.json"));
        if primary.is_file() {
            return Ok(primary);
        }
        let fallback = self.dir.join(format!("{id}.json"));
        if fallback.is_file() {
            return Ok(fallback);
        }
        Err(std::io::Error::from(std::io::ErrorKind::NotFound).into())
    }
}

fn is_safe_preset_id(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with("builtin_")
        && id != "."
        && id != ".."
        && !id.contains('/')
        && !id.contains('\\')
        && !id.contains("..")
        && !id.chars().any(char::is_control)
}

fn is_preset_json_path(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".json") && !lower.ends_with(".nokt.json") && !name.starts_with('.')
}

fn stem_id_from_path(path: &Path) -> String {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("preset");
    let lower = file_name.to_ascii_lowercase();
    let base = if lower.ends_with(".preset.json") {
        &file_name[..file_name.len().saturating_sub(".preset.json".len())]
    } else if lower.ends_with(".json") {
        &file_name[..file_name.len().saturating_sub(".json".len())]
    } else {
        file_name
    };
    base.to_owned()
}

fn read_preset_entry(path: &Path) -> Result<GradingPreset, StateError> {
    let meta = std::fs::metadata(path)?;
    if !meta.is_file() {
        return Err(std::io::Error::other("Preset path is not a file").into());
    }
    if meta.len() > MAX_PRESET_FILE_BYTES {
        return Err(std::io::Error::other("Preset file exceeds 512 KiB limit").into());
    }
    let bytes = std::fs::read(path)?;
    if bytes.len() as u64 > MAX_PRESET_FILE_BYTES {
        return Err(std::io::Error::other("Preset file exceeds 512 KiB limit").into());
    }
    let parsed: PresetFile = serde_json::from_slice(&bytes).map_err(std::io::Error::other)?;
    if !matches!(
        parsed.schema_version,
        PRESET_SCHEMA_VERSION_V1 | PRESET_SCHEMA_VERSION
    ) {
        return Err(std::io::Error::other("Unsupported preset version").into());
    }
    let id = stem_id_from_path(path);
    let fallback_name = sanitize_preset_name(&id.replace('_', " "));
    let name = parsed
        .name
        .as_deref()
        .map(sanitize_preset_name)
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| {
            if fallback_name.is_empty() {
                "Preset".to_owned()
            } else {
                fallback_name
            }
        });
    let grade = apply_sync_groups(
        &parsed.grade.clamped(),
        &EditParams::neutral(),
        SyncGroups::default_grade(),
    );
    Ok(GradingPreset {
        id,
        name,
        builtin: false,
        grade,
    })
}

fn write_preset_file_atomic(
    dir: &Path,
    target: &Path,
    file: &PresetFile,
) -> Result<(), StateError> {
    let mut payload = serde_json::to_vec_pretty(file).map_err(std::io::Error::other)?;
    payload.push(b'\n');
    let mut tmp = tempfile::Builder::new()
        .prefix(".nokt-preset-")
        .suffix(".tmp")
        .tempfile_in(dir)?;
    tmp.write_all(&payload)?;
    tmp.as_file().sync_all()?;
    tmp.persist(target).map_err(|err| err.error)?;
    Ok(())
}
