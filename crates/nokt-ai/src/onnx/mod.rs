//! Process-wide dynamically loaded ONNX Runtime, custom model search paths, and recovery hooks.

pub mod config;
pub(crate) mod install;
pub(crate) mod integrity;
pub mod models;
pub mod sha256;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};

use ort::environment::Environment;
use ort::session::Session;

use crate::error::AiError;
use config::{LocalModelsConfig, LocalModelsConfigStore};

static ORT_ENV: OnceLock<Environment> = OnceLock::new();
static LOADED_ORT_PATH: OnceLock<PathBuf> = OnceLock::new();
static MODEL_EPOCH: AtomicU64 = AtomicU64::new(1);
static FORCE_CPU_FALLBACK: AtomicBool = AtomicBool::new(false);
static CONFIG_CACHE: OnceLock<RwLock<LocalModelsConfig>> = OnceLock::new();

fn config_cache() -> &'static RwLock<LocalModelsConfig> {
    CONFIG_CACHE.get_or_init(|| {
        let initial = LocalModelsConfigStore::default_store()
            .load()
            .unwrap_or_default();
        RwLock::new(initial)
    })
}

pub(crate) fn cached_config() -> LocalModelsConfig {
    config_cache().read().map(|g| g.clone()).unwrap_or_default()
}

pub fn set_active_models_config(config: LocalModelsConfig) {
    if let Ok(mut guard) = config_cache().write() {
        *guard = config;
    }
}

/// Monotonic epoch incremented whenever model paths change or engines are reset for recovery.
#[must_use]
pub fn model_epoch() -> u64 {
    MODEL_EPOCH.load(Ordering::Acquire)
}

/// Requests all local ONNX workers to drop cached sessions and reload cleanly on next inference.
pub fn reset_local_engines(force_cpu: bool) -> u64 {
    FORCE_CPU_FALLBACK.store(force_cpu, Ordering::Release);
    MODEL_EPOCH.fetch_add(1, Ordering::AcqRel) + 1
}

/// Discard sessions after an integrity error without changing the CPU fallback preference.
pub fn invalidate_sessions() {
    MODEL_EPOCH.fetch_add(1, Ordering::AcqRel);
}

pub fn activate_cpu_fallback() {
    FORCE_CPU_FALLBACK.store(true, Ordering::Release);
    invalidate_sessions();
}

#[must_use]
pub fn force_cpu_fallback() -> bool {
    FORCE_CPU_FALLBACK.load(Ordering::Acquire)
}

#[must_use]
pub fn loaded_ort_path() -> Option<PathBuf> {
    LOADED_ORT_PATH.get().cloned()
}

pub(crate) fn ensure_ort_env(dylib_path: &Path) -> Result<&'static Environment, AiError> {
    // Two workers may initialize concurrently. A failed model bundle must not
    // cache an error and disable other, correctly installed local tools.
    static INIT: Mutex<()> = Mutex::new(());
    let _guard = INIT
        .lock()
        .map_err(|_| AiError::Config("ORT initialization failed".into()))?;
    if let Some(env) = ORT_ENV.get() {
        return Ok(env);
    }
    let env = ort::init_from(dylib_path)
        .map_err(|e| AiError::Config(format!("failed to load ONNX Runtime library: {e}")))?
        .with_name("nokt-local")
        .build()
        .map_err(|e| AiError::Config(format!("failed to create ONNX Runtime environment: {e}")))?;
    let _ = LOADED_ORT_PATH.set(dylib_path.to_path_buf());
    Ok(ORT_ENV.get_or_init(|| env))
}

pub(crate) fn build_session(
    env: &Environment,
    model_path: &Path,
    prefer_accel: bool,
) -> Result<(Session, &'static str), AiError> {
    let allow_accel = prefer_accel && !force_cpu_fallback();

    #[cfg(target_os = "windows")]
    if allow_accel {
        let attempt = (|| -> ort::Result<Session> {
            let mut b = Session::builder(env)?
                .with_parallel_execution(false)?
                .with_memory_pattern(false)?
                .with_execution_providers([ort::ep::DirectML::default().build()])?;
            b.commit_from_file(model_path)
        })();
        if let Ok(sess) = attempt {
            return Ok((sess, "DirectML"));
        }
    }

    #[cfg(target_os = "macos")]
    if allow_accel {
        let attempt = (|| -> ort::Result<Session> {
            let mut b = Session::builder(env)?
                .with_execution_providers([ort::ep::CoreML::default().build()])?;
            b.commit_from_file(model_path)
        })();
        if let Ok(sess) = attempt {
            return Ok((sess, "CoreML"));
        }
    }

    let _ = allow_accel;
    let sess = Session::builder(env)
        .map_err(|e| AiError::Config(format!("ORT session builder error: {e}")))?
        .commit_from_file(model_path)
        .map_err(|e| AiError::Config(format!("failed to load {}: {e}", model_path.display())))?;
    Ok((sess, "CPU"))
}

#[must_use]
pub fn ort_dylib_filename() -> &'static str {
    if cfg!(target_os = "windows") {
        "onnxruntime.dll"
    } else if cfg!(target_os = "macos") {
        "libonnxruntime.dylib"
    } else {
        "libonnxruntime.so"
    }
}

pub(crate) fn default_config_root() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(app_data) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
            return PathBuf::from(app_data).join("Nokt");
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("Nokt");
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(xdg).join("Nokt");
        }
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(home).join(".config").join("Nokt");
        }
    }

    std::env::temp_dir().join("Nokt")
}

#[must_use]
pub fn default_models_config_path() -> PathBuf {
    default_config_root().join("models.json")
}

pub(crate) fn user_model_dir(folder: &str) -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .map(|app_data| {
                PathBuf::from(app_data)
                    .join("Nokt")
                    .join("models")
                    .join(folder)
            })
    }

    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(|home| {
                PathBuf::from(home)
                    .join("Library")
                    .join("Application Support")
                    .join("Nokt")
                    .join("models")
                    .join(folder)
            })
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .filter(|v| !v.is_empty())
                    .map(|home| PathBuf::from(home).join(".config"))
            })
            .map(|base| base.join("Nokt").join("models").join(folder))
    }
}

pub(crate) fn model_dirs(variable: &str, folder: &str, custom: Option<&Path>) -> Vec<PathBuf> {
    // Explicit overrides are authoritative even before the first file has been installed.
    if let Ok(value) = std::env::var(variable)
        && !value.trim().is_empty()
    {
        return vec![PathBuf::from(value.trim())];
    }
    if let Some(dir) = custom {
        return vec![dir.to_path_buf()];
    }
    let mut dirs = Vec::new();
    let push_unique = |list: &mut Vec<PathBuf>, p: PathBuf| {
        if !list.contains(&p) {
            list.push(p);
        }
    };
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        push_unique(&mut dirs, parent.join("models").join(folder));
        #[cfg(target_os = "macos")]
        if parent.file_name().is_some_and(|name| name == "MacOS")
            && let Some(contents) = parent.parent()
        {
            push_unique(
                &mut dirs,
                contents.join("Resources").join("models").join(folder),
            );
        }
    }
    if let Some(user_dir) = user_model_dir(folder) {
        push_unique(&mut dirs, user_dir);
    }
    dirs
}

pub(crate) fn runtime_path_with_custom(dir: &Path, custom_path: Option<&Path>) -> Option<PathBuf> {
    let filename = ort_dylib_filename();
    if let Ok(value) = std::env::var("ORT_DYLIB_PATH")
        && !value.trim().is_empty()
    {
        return Some(PathBuf::from(value.trim())).filter(|p| p.is_file());
    }
    if let Some(path) = custom_path {
        return path.is_file().then(|| path.to_path_buf());
    }
    let local = dir.join(filename);
    if local.is_file() {
        return Some(local);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        for cand in [parent.join(filename), parent.join("models").join(filename)] {
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    let shared_user = default_config_root().join("models").join(filename);
    if shared_user.is_file() {
        return Some(shared_user);
    }
    None
}
