//! Atomic `ai.json` settings persistence, platform paths, and custom header validation.

use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::error::AiError;

use super::{AI_SETTINGS_SCHEMA_VERSION, AiSettingsFile, MAX_SETTINGS_BYTES};

/// Errors from settings file persistence.
#[derive(Debug, Error)]
pub enum SettingsError {
    #[error("settings I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("settings JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("unsupported AI settings schema_version {found} (expected {expected})")]
    UnsupportedSchema { found: u32, expected: u32 },
    #[error("AI settings file is too large")]
    TooLarge,
}

impl From<SettingsError> for AiError {
    fn from(value: SettingsError) -> Self {
        match value {
            SettingsError::UnsupportedSchema { .. } => Self::Config(value.to_string()),
            other => Self::Io(other.to_string()),
        }
    }
}

/// Synchronous atomic settings file store; must only be called from L4 background workers.
#[derive(Debug, Clone)]
pub struct AiSettingsStore {
    path: PathBuf,
}

impl AiSettingsStore {
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    #[must_use]
    pub fn default_store() -> Self {
        Self::new(default_settings_path())
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Loads `ai.json`; a missing file returns defaults.
    pub fn load(&self) -> Result<AiSettingsFile, SettingsError> {
        let metadata = match std::fs::metadata(&self.path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(AiSettingsFile::default());
            }
            Err(err) => return Err(err.into()),
        };
        if metadata.len() > MAX_SETTINGS_BYTES {
            return Err(SettingsError::TooLarge);
        }
        let bytes = std::fs::read(&self.path)?;
        if bytes.len() as u64 > MAX_SETTINGS_BYTES {
            return Err(SettingsError::TooLarge);
        }
        let parsed: AiSettingsFile = serde_json::from_slice(&bytes)?;
        if parsed.schema_version != AI_SETTINGS_SCHEMA_VERSION {
            return Err(SettingsError::UnsupportedSchema {
                found: parsed.schema_version,
                expected: AI_SETTINGS_SCHEMA_VERSION,
            });
        }
        Ok(parsed.sanitized())
    }

    /// Atomically persists `ai.json`: same-directory temp -> `sync_all()` -> rename.
    pub fn save(&self, settings: &AiSettingsFile) -> Result<(), SettingsError> {
        use std::io::Write;
        let parent = self
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(parent)?;
        let payload = serde_json::to_vec_pretty(settings)?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        temp.write_all(&payload)?;
        temp.as_file().sync_all()?;
        temp.persist(&self.path).map_err(|err| err.error)?;
        Ok(())
    }
}

/// Platform configuration directory convention.
#[must_use]
pub fn default_config_dir() -> PathBuf {
    if cfg!(target_os = "windows")
        && let Some(appdata) = std::env::var_os("APPDATA")
    {
        return PathBuf::from(appdata).join("Nokt");
    }
    if cfg!(target_os = "macos")
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("Nokt");
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(xdg).join("Nokt");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".config").join("Nokt");
    }
    PathBuf::from(".nokt")
}

/// Default `ai.json` path following platform conventions.
#[must_use]
pub fn default_settings_path() -> PathBuf {
    default_config_dir().join("ai.json")
}

/// Generates a stable unique profile ID from a monotonic seed (never reuses an existing ID).
#[must_use]
pub fn generate_profile_id(seed: u64) -> String {
    format!("profile-{seed:016x}")
}

/// Returns `true` when `header` is an allowed custom-header name.
#[must_use]
pub fn is_safe_custom_header_name(header: &str) -> bool {
    let lower = header.trim().to_ascii_lowercase();
    if lower.is_empty()
        || lower.len() > 64
        || lower == "host"
        || lower == "content-length"
        || lower == "connection"
        || lower == "transfer-encoding"
        || lower == "upgrade"
        || lower == "proxy-connection"
        || lower == "proxy-authenticate"
        || lower == "proxy-authorization"
        || lower == "te"
        || lower == "trailer"
        || lower == "keep-alive"
        || lower.starts_with("proxy-")
        || lower.starts_with("sec-")
    {
        return false;
    }
    header
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{
        AiAuthKind, AiModelCapabilities, AiModelConfig, AiProfileDraft, AiProtocol,
        DEFAULT_SNAPSHOT_LONG_EDGE, DEFAULT_TIMEOUT_SECS, MAX_HISTORY_TURNS, SecretInputChange,
    };

    #[test]
    fn settings_round_trip_is_atomic_and_sanitizes() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let store = AiSettingsStore::new(dir.path().join("nested").join("ai.json"));
        assert_eq!(store.load()?, AiSettingsFile::default());
        let mut settings = AiSettingsFile::default();
        settings.global.exif_enabled = true;
        settings.global.request_timeout_secs = 999;
        settings.global.snapshot_long_edge = 9999;
        settings.global.history_turns = 99;
        let profile = AiProfileDraft {
            id: Some("p1".into()),
            name: " Local ".into(),
            protocol: AiProtocol::OllamaNative,
            base_url: "http://127.0.0.1:11434".into(),
            auth: AiAuthKind::None,
            models: vec![AiModelConfig::new(
                "m1",
                AiModelCapabilities::local_native(),
            )],
            ..AiProfileDraft::empty()
        }
        .to_profile("p1".into(), 0);
        settings.profiles.push(profile);
        settings.active_profile_id = Some("p1".into());
        store.save(&settings)?;
        let loaded = store.load()?;
        assert_eq!(loaded.global.request_timeout_secs, DEFAULT_TIMEOUT_SECS);
        assert_eq!(loaded.global.snapshot_long_edge, DEFAULT_SNAPSHOT_LONG_EDGE);
        assert_eq!(loaded.global.history_turns, MAX_HISTORY_TURNS);
        assert_eq!(loaded.profiles[0].name, "Local");
        assert_eq!(loaded.profiles[0].revision, 1);
        assert!(loaded.global.exif_enabled);
        Ok(())
    }

    #[test]
    fn secret_input_change_debug_redacts_secret() {
        let change = SecretInputChange::Set("sk-123456".into());
        assert_eq!(format!("{change:?}"), "Set(***)");
    }

    #[test]
    fn custom_header_filter_blocks_sensitive_headers() {
        assert!(is_safe_custom_header_name("X-Local-Auth"));
        assert!(!is_safe_custom_header_name("Host"));
        assert!(!is_safe_custom_header_name("Content-Length"));
        assert!(!is_safe_custom_header_name("Proxy-Authorization"));
        assert!(!is_safe_custom_header_name("Bad Header"));
    }
}
