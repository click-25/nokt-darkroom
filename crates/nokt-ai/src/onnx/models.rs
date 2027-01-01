//! Local offline AI model discovery, atomic installation, and SHA-256 integrity audit.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub use super::install::install_model_files;
use super::integrity::{load_directory_checksums, pinned_sha256};

use crate::grade::REQUIRED_MODEL_FILES;
pub use crate::onnx::config::{
    LocalModelPack, LocalModelsConfig, LocalModelsConfigStore, MODELS_SCHEMA_VERSION,
};
use crate::onnx::sha256::sha256_file;
use crate::onnx::{
    force_cpu_fallback, loaded_ort_path, model_dirs, ort_dylib_filename, runtime_path_with_custom,
    user_model_dir,
};

/// Verified upstream SHA-256 digests for optional offline semantic selection weights (ADR 0034).
pub const U2NETP_SHA256: &str = "309c8469258dda742793dce0ebea8e6dd393174f89934733ecc8b14c76f4ddd8";
pub const SKYSEG_SHA256: &str = "ab9c34c64c3d821220a2886a4a06da4642ffa14d5b30e8d5339056a089aa1d39";

/// Integrity verification state for one local ONNX model or runtime file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelIntegrityState {
    /// File exists and matches the pinned or manifest SHA-256 checksum.
    Verified,
    /// File exists and is readable; SHA-256 computed (or quick-checked), no pinned hash supplied.
    PresentUnpinned,
    /// File SHA-256 does not match the expected checksum.
    Mismatch { expected: String, actual: String },
    /// Expected file is not installed.
    Missing,
    /// File exists but is empty or unreadable.
    Unreadable(String),
}

/// Inspection record for a single model file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelFileAudit {
    pub filename: String,
    pub path: Option<PathBuf>,
    pub size_bytes: u64,
    pub expected_sha256: Option<String>,
    pub actual_sha256: Option<String>,
    pub state: ModelIntegrityState,
}

/// Inspection summary for a model pack (`Nokt Grade v0.8 MAX` or `Semantic Selection`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPackAudit {
    pub pack: LocalModelPack,
    pub active_dir: PathBuf,
    pub custom_dir: Option<PathBuf>,
    pub env_override: Option<String>,
    pub ready: bool,
    pub partial: bool,
    pub has_integrity_error: bool,
    pub files: Vec<ModelFileAudit>,
}

/// Inspection summary for the dynamically loaded ONNX Runtime shared library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrtRuntimeAudit {
    pub expected_filename: String,
    pub resolved_path: Option<PathBuf>,
    pub custom_path: Option<PathBuf>,
    pub env_override: Option<String>,
    pub size_bytes: u64,
    pub actual_sha256: Option<String>,
    pub loaded_in_process: bool,
    pub loaded_path: Option<PathBuf>,
    pub restart_required_to_switch: bool,
    pub cpu_fallback_active: bool,
}

/// Complete snapshot returned to L4/L5 for the AI Model Management page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalModelsSnapshot {
    pub config_path: PathBuf,
    pub runtime: OrtRuntimeAudit,
    grade_runtime: Option<PathBuf>,
    pub grade: ModelPackAudit,
    pub semantic: ModelPackAudit,
    pub checksums_verified: bool,
}

fn audit_model_file(
    dir: &Path,
    filename: &str,
    manifest: &HashMap<String, String>,
    verify_checksums: bool,
) -> ModelFileAudit {
    let expected = pinned_sha256(filename)
        .map(str::to_owned)
        .or_else(|| manifest.get(filename).cloned());
    let path = dir.join(filename);
    if !path.is_file() {
        return ModelFileAudit {
            filename: filename.to_owned(),
            path: None,
            size_bytes: 0,
            expected_sha256: expected,
            actual_sha256: None,
            state: ModelIntegrityState::Missing,
        };
    }
    let size_bytes = match fs::metadata(&path) {
        Ok(m) if m.len() > 0 => m.len(),
        Ok(_) => {
            return ModelFileAudit {
                filename: filename.to_owned(),
                path: Some(path),
                size_bytes: 0,
                expected_sha256: expected,
                actual_sha256: None,
                state: ModelIntegrityState::Unreadable("empty file (0 bytes)".into()),
            };
        }
        Err(e) => {
            return ModelFileAudit {
                filename: filename.to_owned(),
                path: Some(path),
                size_bytes: 0,
                expected_sha256: expected,
                actual_sha256: None,
                state: ModelIntegrityState::Unreadable(e.to_string()),
            };
        }
    };
    if !verify_checksums && expected.is_none() {
        return ModelFileAudit {
            filename: filename.to_owned(),
            path: Some(path),
            size_bytes,
            expected_sha256: expected,
            actual_sha256: None,
            state: ModelIntegrityState::PresentUnpinned,
        };
    }
    match sha256_file(&path) {
        Ok(actual) => {
            let state = match &expected {
                Some(exp) if exp.eq_ignore_ascii_case(&actual) => ModelIntegrityState::Verified,
                Some(exp) => ModelIntegrityState::Mismatch {
                    expected: exp.clone(),
                    actual: actual.clone(),
                },
                None => ModelIntegrityState::PresentUnpinned,
            };
            ModelFileAudit {
                filename: filename.to_owned(),
                path: Some(path),
                size_bytes,
                expected_sha256: expected,
                actual_sha256: Some(actual),
                state,
            }
        }
        Err(e) => ModelFileAudit {
            filename: filename.to_owned(),
            path: Some(path),
            size_bytes,
            expected_sha256: expected,
            actual_sha256: None,
            state: ModelIntegrityState::Unreadable(e.to_string()),
        },
    }
}

pub(crate) fn select_dir(candidates: &[PathBuf], files: &[&str], fallback: PathBuf) -> PathBuf {
    candidates
        .iter()
        .find(|d| files.iter().all(|f| d.join(f).is_file()))
        .or_else(|| {
            candidates
                .iter()
                .find(|d| files.iter().any(|f| d.join(f).is_file()))
        })
        .cloned()
        .unwrap_or(fallback)
}

impl LocalModelPack {
    pub(crate) fn filenames(self) -> &'static [&'static str] {
        match self {
            Self::GradeV08 => &REQUIRED_MODEL_FILES,
            Self::Semantic => &["u2netp.onnx", "skyseg.onnx"],
        }
    }

    pub fn directory(self, config: &LocalModelsConfig) -> PathBuf {
        let (key, folder, custom) = match self {
            Self::GradeV08 => (
                "NOKT_GRADE_MODEL_DIR",
                "nokt-grade-v08",
                config.grade_dir.as_deref(),
            ),
            Self::Semantic => (
                "NOKT_SEMANTIC_MODEL_DIR",
                "semantic",
                config.semantic_dir.as_deref(),
            ),
        };
        let dirs = model_dirs(key, folder, custom);
        if let [explicit] = dirs.as_slice() {
            return explicit.clone();
        }
        let fallback =
            user_model_dir(folder).unwrap_or_else(|| PathBuf::from("models").join(folder));
        select_dir(&dirs, self.filenames(), fallback)
    }
}

pub(crate) fn runtime_for(dir: &Path, config: &LocalModelsConfig) -> Option<PathBuf> {
    runtime_path_with_custom(dir, config.ort_dylib_path.as_deref())
        .filter(|p| fs::metadata(p).is_ok_and(|m| m.len() > 0))
}

pub(crate) fn semantic_runtime(dir: &Path, config: &LocalModelsConfig) -> Option<PathBuf> {
    runtime_for(dir, config)
        .or_else(|| runtime_for(&LocalModelPack::GradeV08.directory(config), config))
}

impl LocalModelsSnapshot {
    pub fn grade_status(&self) -> crate::grade::GradeBundleStatus {
        let mut missing_files: Vec<_> = self
            .grade
            .files
            .iter()
            .filter(|f| {
                !matches!(
                    f.state,
                    ModelIntegrityState::Verified | ModelIntegrityState::PresentUnpinned
                )
            })
            .map(|f| f.filename.clone())
            .collect();
        if self.grade_runtime.is_none() {
            missing_files.push(self.runtime.expected_filename.clone());
        }
        crate::grade::GradeBundleStatus {
            ready: self.grade.ready,
            bundle_dir: Some(self.grade.active_dir.clone()),
            ort_dylib: self.grade_runtime.clone(),
            missing_files,
        }
    }
}

/// Audits all local offline ONNX models and ONNX Runtime status (run off UI thread!).
#[must_use]
pub fn inspect_local_models(
    store: &LocalModelsConfigStore,
    verify_checksums: bool,
) -> LocalModelsSnapshot {
    let _read = super::install::read_guard();
    let config = store.load().unwrap_or_default();
    inspect_config(store, verify_checksums, &config)
}

fn inspect_config(
    store: &LocalModelsConfigStore,
    verify_checksums: bool,
    config: &LocalModelsConfig,
) -> LocalModelsSnapshot {
    let grade_dir = LocalModelPack::GradeV08.directory(config);
    let sem_dir = LocalModelPack::Semantic.directory(config);
    inspect_directories(store, verify_checksums, config, grade_dir, sem_dir)
}

fn inspect_directories(
    store: &LocalModelsConfigStore,
    verify_checksums: bool,
    config: &LocalModelsConfig,
    grade_dir: PathBuf,
    sem_dir: PathBuf,
) -> LocalModelsSnapshot {
    let grade_manifest = load_directory_checksums(&grade_dir);
    let manifest_error = grade_manifest.as_ref().err().map(ToString::to_string);
    let grade_manifest = grade_manifest.unwrap_or_default();
    let mut grade_files: Vec<_> = REQUIRED_MODEL_FILES
        .iter()
        .map(|f| audit_model_file(&grade_dir, f, &grade_manifest, verify_checksums))
        .collect();
    if let Some(reason) = manifest_error {
        for file in grade_files.iter_mut().filter(|f| f.path.is_some()) {
            file.state = ModelIntegrityState::Unreadable(reason.clone());
        }
    }
    let grade_present = grade_files
        .iter()
        .filter(|f| !matches!(f.state, ModelIntegrityState::Missing))
        .count();
    let grade_integrity_err = grade_files.iter().any(|f| {
        matches!(
            f.state,
            ModelIntegrityState::Mismatch { .. } | ModelIntegrityState::Unreadable(_)
        )
    });

    let sem_names = LocalModelPack::Semantic.filenames();
    let sem_manifest = HashMap::new();
    let sem_files: Vec<_> = sem_names
        .iter()
        .map(|f| audit_model_file(&sem_dir, f, &sem_manifest, verify_checksums))
        .collect();
    let sem_present = sem_files
        .iter()
        .filter(|f| !matches!(f.state, ModelIntegrityState::Missing))
        .count();
    let sem_integrity_err = sem_files.iter().any(|f| {
        matches!(
            f.state,
            ModelIntegrityState::Mismatch { .. } | ModelIntegrityState::Unreadable(_)
        )
    });

    let grade_runtime = runtime_for(&grade_dir, config);
    let resolved_ort = runtime_for(&sem_dir, config).or_else(|| grade_runtime.clone());
    let ort_size = resolved_ort
        .as_deref()
        .and_then(|p| fs::metadata(p).ok())
        .map_or(0, |m| m.len());
    let ort_sha = if verify_checksums {
        resolved_ort.as_deref().and_then(|p| sha256_file(p).ok())
    } else {
        None
    };
    let loaded_ort = loaded_ort_path();
    let restart_required = match (&loaded_ort, &resolved_ort) {
        (Some(loaded), Some(resolved)) => loaded != resolved,
        _ => false,
    };

    let ort_ready = resolved_ort.is_some() && ort_size > 0;
    let grade_ready = grade_present == REQUIRED_MODEL_FILES.len()
        && !grade_integrity_err
        && grade_runtime.is_some();
    let sem_ready = sem_present > 0 && !sem_integrity_err && ort_ready;

    LocalModelsSnapshot {
        grade_runtime,
        config_path: store.path().to_path_buf(),
        runtime: OrtRuntimeAudit {
            expected_filename: ort_dylib_filename().to_owned(),
            resolved_path: resolved_ort,
            custom_path: config.ort_dylib_path.clone(),
            env_override: std::env::var("ORT_DYLIB_PATH")
                .ok()
                .filter(|v| !v.trim().is_empty()),
            size_bytes: ort_size,
            actual_sha256: ort_sha,
            loaded_in_process: loaded_ort.is_some(),
            loaded_path: loaded_ort,
            restart_required_to_switch: restart_required,
            cpu_fallback_active: force_cpu_fallback(),
        },
        grade: ModelPackAudit {
            pack: LocalModelPack::GradeV08,
            active_dir: grade_dir,
            custom_dir: config.grade_dir.clone(),
            env_override: std::env::var("NOKT_GRADE_MODEL_DIR")
                .ok()
                .filter(|v| !v.trim().is_empty()),
            ready: grade_ready,
            partial: grade_present > 0 && grade_present < REQUIRED_MODEL_FILES.len(),
            has_integrity_error: grade_integrity_err,
            files: grade_files,
        },
        semantic: ModelPackAudit {
            pack: LocalModelPack::Semantic,
            active_dir: sem_dir,
            custom_dir: config.semantic_dir.clone(),
            env_override: std::env::var("NOKT_SEMANTIC_MODEL_DIR")
                .ok()
                .filter(|v| !v.trim().is_empty()),
            ready: sem_ready,
            partial: sem_present == 1,
            has_integrity_error: sem_integrity_err,
            files: sem_files,
        },
        checksums_verified: verify_checksums,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_rejects_corrupt_pinned_semantic_model_and_accepts_grade_bundle()
    -> Result<(), Box<dyn std::error::Error>> {
        let src_dir = tempfile::tempdir()?;
        let dst_dir = tempfile::tempdir()?;

        let bad_u2net = src_dir.path().join("u2netp.onnx");
        fs::write(&bad_u2net, b"corrupted weights")?;
        let err = install_model_files(LocalModelPack::Semantic, &[bad_u2net], dst_dir.path());
        assert!(err.is_err());
        assert!(!dst_dir.path().join("u2netp.onnx").exists());

        let good_grade = src_dir.path().join("backbone_v08.onnx");
        fs::write(&good_grade, b"stub onnx payload")?;
        let installed =
            install_model_files(LocalModelPack::GradeV08, &[good_grade], dst_dir.path())?;
        assert_eq!(installed, vec!["backbone_v08.onnx".to_owned()]);
        assert!(dst_dir.path().join("backbone_v08.onnx").is_file());
        Ok(())
    }

    #[test]
    fn directory_checksum_manifest_detects_verified_and_mismatch()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let f1 = dir.path().join("backbone_v08.onnx");
        let f2 = dir.path().join("auto_heads_v08.onnx");
        fs::write(&f1, b"valid-bytes")?;
        fs::write(&f2, b"tampered-bytes")?;
        let good_hash = sha256_file(&f1)?;
        let fake_hash = "0".repeat(64);
        fs::write(
            dir.path().join("SHA256SUMS.txt"),
            format!("{good_hash}  backbone_v08.onnx\n{fake_hash}  auto_heads_v08.onnx\n"),
        )?;

        let manifest = load_directory_checksums(dir.path())?;
        let a1 = audit_model_file(dir.path(), "backbone_v08.onnx", &manifest, true);
        assert_eq!(a1.state, ModelIntegrityState::Verified);
        let a2 = audit_model_file(dir.path(), "auto_heads_v08.onnx", &manifest, true);
        assert!(matches!(a2.state, ModelIntegrityState::Mismatch { .. }));
        Ok(())
    }

    #[test]
    fn chosen_empty_directory_wins_over_default_candidates()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let selected = root.path().join("new");
        let dirs = model_dirs("NOKT_TEST_UNUSED_DIR", "semantic", Some(&selected));
        assert_eq!(dirs, [selected]);
        Ok(())
    }

    #[test]
    fn semantic_only_runtime_does_not_mark_grade_ready() -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let store = LocalModelsConfigStore::new(root.path().join("models.json"));
        let grade = root.path().join("grade");
        let sem = root.path().join("semantic");
        fs::create_dir_all(&grade)?;
        fs::create_dir_all(&sem)?;
        for file in REQUIRED_MODEL_FILES {
            fs::write(grade.join(file), b"stub")?;
        }
        fs::write(sem.join(ort_dylib_filename()), b"stub")?;
        let cfg = LocalModelsConfig::default();
        let snap = inspect_directories(&store, false, &cfg, grade.clone(), sem);
        // A shared runtime (e.g. ORT_DYLIB_PATH on a developer machine) is valid for both.
        let shared = runtime_for(&grade, &cfg);
        assert_eq!(snap.grade.ready, shared.is_some());
        assert_eq!(snap.grade_status().ort_dylib, shared);
        Ok(())
    }

    #[test]
    fn bad_manifest_blocks_quick_refresh_and_discovery() -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let grade = root.path();
        let store = LocalModelsConfigStore::new(grade.join("models.json"));
        let cfg = LocalModelsConfig::default();
        for file in REQUIRED_MODEL_FILES {
            fs::write(grade.join(file), b"original")?;
        }
        fs::write(grade.join(ort_dylib_filename()), b"runtime")?;
        let digest = sha256_file(&grade.join(REQUIRED_MODEL_FILES[0]))?;
        let files: serde_json::Map<_, _> = REQUIRED_MODEL_FILES
            .iter()
            .map(|name| (name.to_string(), serde_json::json!({"sha256":digest})))
            .collect();
        fs::write(
            grade.join("manifest.json"),
            serde_json::to_vec(&serde_json::json!({"files":files}))?,
        )?;
        let scan = |verify| {
            inspect_directories(
                &store,
                verify,
                &cfg,
                grade.to_owned(),
                grade.join("semantic"),
            )
        };
        assert!(!scan(false).grade.has_integrity_error);
        fs::write(grade.join(REQUIRED_MODEL_FILES[2]), b"modified")?;
        for verify in [true, false] {
            let snap = scan(verify);
            assert!(snap.grade.has_integrity_error);
            assert!(!snap.grade_status().ready);
        }
        assert!(!crate::grade::inspect_bundle_dir(grade).ready);
        Ok(())
    }
}
