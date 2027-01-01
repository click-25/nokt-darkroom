//! Credential isolation and pluggable secret storage (system keyring / session / env var).
//!
//! Secrets never implement `Display` or expose plaintext through `Debug`. Every stored secret
//! is bound to `(profile_id, normalized endpoint including path, protocol, auth kind)` so
//! changing the destination or authentication method can never silently reuse an old key.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use thiserror::Error;

use crate::config::AiAuthKind;

/// Service name used for OS credential-store entries.
pub const KEYRING_SERVICE: &str = "Nokt.ai";

/// Errors produced by the credential backend.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SecretError {
    #[error("system credential store is unavailable: {0}")]
    Unavailable(String),
    #[error("credential access was denied: {0}")]
    AccessDenied(String),
    #[error("credential backend error: {0}")]
    Backend(String),
}

/// Redacted secret wrapper: `Debug` never reveals the secret value.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretValue(String);

impl SecretValue {
    #[must_use]
    pub fn new(value: String) -> Self {
        Self(value)
    }

    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretValue(***)")
    }
}

/// Pluggable OS credential backend, abstracted so tests never touch the real keyring.
pub trait KeyringBackend: Send + Sync {
    fn set(&self, account: &str, secret: &str) -> Result<(), SecretError>;
    fn get(&self, account: &str) -> Result<Option<String>, SecretError>;
    fn delete(&self, account: &str) -> Result<(), SecretError>;
}

/// In-memory credential backend used by tests and as a safe fallback.
#[derive(Debug, Default)]
pub struct MemoryKeyring {
    entries: Mutex<HashMap<String, String>>,
}

impl MemoryKeyring {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.lock().map_or(0, |map| map.len())
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl KeyringBackend for MemoryKeyring {
    fn set(&self, account: &str, secret: &str) -> Result<(), SecretError> {
        let mut entries = self
            .entries
            .lock()
            .map_err(|_| SecretError::Backend("credential cache lock failed".into()))?;
        entries.insert(account.to_owned(), secret.to_owned());
        Ok(())
    }

    fn get(&self, account: &str) -> Result<Option<String>, SecretError> {
        let entries = self
            .entries
            .lock()
            .map_err(|_| SecretError::Backend("credential cache lock failed".into()))?;
        Ok(entries.get(account).cloned())
    }

    fn delete(&self, account: &str) -> Result<(), SecretError> {
        let mut entries = self
            .entries
            .lock()
            .map_err(|_| SecretError::Backend("credential cache lock failed".into()))?;
        entries.remove(account);
        Ok(())
    }
}

/// Native Windows/macOS credential-store backend via `keyring` 3.6.
#[derive(Debug, Default)]
pub struct SystemKeyring;

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn map_keyring_error(err: keyring::Error) -> SecretError {
    match err {
        keyring::Error::NoEntry => SecretError::Backend("no entry".into()),
        keyring::Error::NoStorageAccess(inner) => SecretError::AccessDenied(inner.to_string()),
        keyring::Error::PlatformFailure(inner) => SecretError::Unavailable(inner.to_string()),
        other => SecretError::Backend(other.to_string()),
    }
}

impl KeyringBackend for SystemKeyring {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    fn set(&self, account: &str, secret: &str) -> Result<(), SecretError> {
        let entry = keyring::Entry::new(KEYRING_SERVICE, account)
            .map_err(|e| SecretError::Unavailable(e.to_string()))?;
        entry.set_password(secret).map_err(map_keyring_error)
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    fn set(&self, _account: &str, _secret: &str) -> Result<(), SecretError> {
        Err(SecretError::Unavailable(
            "native credential store is only enabled on Windows and macOS".into(),
        ))
    }

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    fn get(&self, account: &str) -> Result<Option<String>, SecretError> {
        let entry = keyring::Entry::new(KEYRING_SERVICE, account)
            .map_err(|e| SecretError::Unavailable(e.to_string()))?;
        match entry.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(other) => Err(map_keyring_error(other)),
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    fn get(&self, _account: &str) -> Result<Option<String>, SecretError> {
        Ok(None)
    }

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    fn delete(&self, account: &str) -> Result<(), SecretError> {
        let entry = keyring::Entry::new(KEYRING_SERVICE, account)
            .map_err(|e| SecretError::Unavailable(e.to_string()))?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(other) => Err(map_keyring_error(other)),
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    fn delete(&self, _account: &str) -> Result<(), SecretError> {
        Ok(())
    }
}

/// Stable credential binding derived from profile ID, normalized endpoint, protocol, and auth.
#[must_use]
pub fn secret_binding(
    profile_id: &str,
    normalized_endpoint: &str,
    protocol: &str,
    auth: AiAuthKind,
) -> String {
    let material = format!(
        "{profile_id}\u{1f}{normalized_endpoint}\u{1f}{protocol}\u{1f}{}",
        auth.binding_tag()
    );
    // FNV-1a 64-bit keeps the keyring account compact and never stores URL/query material.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in material.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{profile_id}:{hash:016x}")
}

/// Runtime secret manager: session cache + optional OS keyring backend.
pub struct SecretsManager {
    session: Mutex<HashMap<String, SecretValue>>,
    backend: Arc<dyn KeyringBackend>,
    keyring_available: bool,
}

impl fmt::Debug for SecretsManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretsManager")
            .field("keyring_available", &self.keyring_available)
            .finish_non_exhaustive()
    }
}

impl Default for SecretsManager {
    fn default() -> Self {
        Self::with_backend(Arc::new(SystemKeyring))
    }
}

impl SecretsManager {
    #[must_use]
    pub fn with_backend(backend: Arc<dyn KeyringBackend>) -> Self {
        Self {
            session: Mutex::new(HashMap::new()),
            backend,
            keyring_available: true,
        }
    }

    #[must_use]
    pub fn new_memory() -> Self {
        Self::with_backend(Arc::new(MemoryKeyring::new()))
    }

    #[must_use]
    pub fn backend(&self) -> &Arc<dyn KeyringBackend> {
        &self.backend
    }

    #[must_use]
    pub fn keyring_available(&self) -> bool {
        self.keyring_available
    }

    pub fn mark_keyring_unavailable(&mut self) {
        self.keyring_available = false;
    }

    fn session_lock(
        &self,
    ) -> Result<std::sync::MutexGuard<'_, HashMap<String, SecretValue>>, AiSecretError> {
        self.session
            .lock()
            .map_err(|_| AiSecretError::Store("session credential cache lock failed".into()))
    }

    /// Stores a secret in the in-memory session cache only.
    pub fn set_session(&self, binding: &str, secret: SecretValue) -> Result<(), AiSecretError> {
        let mut map = self.session_lock()?;
        map.insert(binding.to_owned(), secret);
        Ok(())
    }

    /// Removes a session secret.
    pub fn clear_session(&self, binding: &str) -> Result<(), AiSecretError> {
        let mut map = self.session_lock()?;
        map.remove(binding);
        Ok(())
    }

    /// Returns a session-cached secret if present.
    pub fn session_secret(&self, binding: &str) -> Result<Option<SecretValue>, AiSecretError> {
        let map = self.session_lock()?;
        Ok(map.get(binding).cloned())
    }

    /// Stores a secret in the system keyring.
    pub fn store_keyring(&self, binding: &str, secret: &SecretValue) -> Result<(), AiSecretError> {
        self.backend
            .set(binding, secret.expose())
            .map_err(AiSecretError::Backend)
    }

    /// Reads a secret from the system keyring.
    pub fn keyring_secret(&self, binding: &str) -> Result<Option<SecretValue>, AiSecretError> {
        match self.backend.get(binding) {
            Ok(Some(value)) => Ok(Some(SecretValue::new(value))),
            Ok(None) => Ok(None),
            Err(SecretError::Backend(msg)) if msg == "no entry" => Ok(None),
            Err(err) => Err(AiSecretError::Backend(err)),
        }
    }

    /// Deletes a secret from the system keyring (missing entry is not an error).
    pub fn delete_keyring(&self, binding: &str) -> Result<(), AiSecretError> {
        self.backend.delete(binding).map_err(AiSecretError::Backend)
    }

    /// Resolves an explicit environment-variable binding at call time.
    ///
    /// Environment variables are never globally auto-injected: only the exact variable name
    /// configured on the profile is consulted.
    #[must_use]
    pub fn env_secret(variable: &str) -> Option<SecretValue> {
        let trimmed = variable.trim();
        if trimmed.is_empty() {
            return None;
        }
        std::env::var(trimmed)
            .ok()
            .filter(|value| !value.is_empty())
            .map(SecretValue::new)
    }
}

/// Errors from secret operations.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AiSecretError {
    #[error("credential backend error: {0}")]
    Backend(#[from] SecretError),
    #[error("credential store error: {0}")]
    Store(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binding_isolates_endpoint_protocol_auth_and_profile() {
        let a = secret_binding(
            "p1",
            "https://api.example.com/v1",
            "OpenAiChat",
            AiAuthKind::Bearer,
        );
        let b = secret_binding(
            "p1",
            "https://api.example.com/v2",
            "OpenAiChat",
            AiAuthKind::Bearer,
        );
        let c = secret_binding(
            "p1",
            "https://api.example.com/v1",
            "OpenAiResponses",
            AiAuthKind::Bearer,
        );
        let d = secret_binding(
            "p1",
            "https://api.example.com/v1",
            "OpenAiChat",
            AiAuthKind::XApiKey,
        );
        let e = secret_binding(
            "p2",
            "https://api.example.com/v1",
            "OpenAiChat",
            AiAuthKind::Bearer,
        );
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert_ne!(a, d);
        assert_ne!(a, e);
        assert!(!a.contains("api.example.com"));
    }

    #[test]
    fn secret_debug_is_redacted_and_memory_backend_round_trips() -> Result<(), AiSecretError> {
        let secret = SecretValue::new("sk-super-secret".into());
        assert_eq!(format!("{secret:?}"), "SecretValue(***)");
        assert!(!format!("{secret:?}").contains("sk-"));
        let manager = SecretsManager::new_memory();
        manager.store_keyring("binding", &secret)?;
        assert_eq!(manager.keyring_secret("binding")?, Some(secret.clone()));
        manager.delete_keyring("binding")?;
        assert_eq!(manager.keyring_secret("binding")?, None);
        Ok(())
    }
}
