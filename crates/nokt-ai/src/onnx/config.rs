//! Persisted user configuration (`models.json`) for offline ONNX models and ONNX Runtime.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::onnx::default_models_config_path;

pub const MODELS_SCHEMA_VERSION: u32 = 1;

/// Supported offline ONNX model pack identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LocalModelPack {
    GradeV08,
    Semantic,
}

/// Persisted user overrides for local offline model directories and ONNX Runtime library path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalModelsConfig {
    pub schema_version: u32,
    pub grade_dir: Option<PathBuf>,
    pub semantic_dir: Option<PathBuf>,
    pub ort_dylib_path: Option<PathBuf>,
}

impl Default for LocalModelsConfig {
    fn default() -> Self {
        Self {
            schema_version: MODELS_SCHEMA_VERSION,
            grade_dir: None,
            semantic_dir: None,
            ort_dylib_path: None,
        }
    }
}

/// Atomic file store for `models.json` (temp file + `sync_all` + atomic replace).
#[derive(Debug, Clone)]
pub struct LocalModelsConfigStore {
    path: PathBuf,
}

impl LocalModelsConfigStore {
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    #[must_use]
    pub fn default_store() -> Self {
        Self::new(default_models_config_path())
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> io::Result<LocalModelsConfig> {
        match File::open(&self.path) {
            Ok(file) => {
                let mut parsed: LocalModelsConfig =
                    serde_json::from_reader(file.take(64 * 1024))
                        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                if parsed.schema_version != MODELS_SCHEMA_VERSION {
                    parsed.schema_version = MODELS_SCHEMA_VERSION;
                }
                Ok(parsed)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(LocalModelsConfig::default()),
            Err(e) => Err(e),
        }
    }

    pub fn save(&self, config: &LocalModelsConfig) -> io::Result<()> {
        let dir = self
            .path
            .parent()
            .ok_or_else(|| io::Error::other("missing models config directory"))?;
        fs::create_dir_all(dir)?;
        let mut normalized = config.clone();
        normalized.schema_version = MODELS_SCHEMA_VERSION;
        let payload = serde_json::to_vec_pretty(&normalized)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(&payload)?;
        tmp.as_file().sync_all()?;
        tmp.persist(&self.path).map_err(|e| e.error)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::onnx::ort_dylib_filename;

    #[test]
    fn config_store_round_trips_atomically_and_handles_missing()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let store = LocalModelsConfigStore::new(dir.path().join("models.json"));
        assert_eq!(store.load()?, LocalModelsConfig::default());

        let cfg = LocalModelsConfig {
            schema_version: 1,
            grade_dir: Some(dir.path().join("custom-grade")),
            semantic_dir: Some(dir.path().join("custom-sem")),
            ort_dylib_path: Some(dir.path().join(ort_dylib_filename())),
        };
        store.save(&cfg)?;
        assert_eq!(store.load()?, cfg);
        Ok(())
    }
}
