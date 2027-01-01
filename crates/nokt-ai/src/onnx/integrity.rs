//! Pinned semantic hashes and local Grade manifest verification.
use std::collections::HashMap;
use std::fs;
use std::path::Path;

use super::models::{SKYSEG_SHA256, U2NETP_SHA256};
use super::sha256::sha256_file;
use crate::AiError;
use crate::grade::REQUIRED_MODEL_FILES;

pub(super) fn load_directory_checksums(dir: &Path) -> Result<HashMap<String, String>, AiError> {
    let mut hashes = HashMap::new();
    let mut add = |name: &str, hash: &str| -> Result<(), AiError> {
        if !REQUIRED_MODEL_FILES.contains(&name) {
            return Ok(());
        }
        let hash = hash.to_ascii_lowercase();
        if hash.len() != 64
            || !hash.bytes().all(|b| b.is_ascii_hexdigit())
            || hashes
                .insert(name.to_owned(), hash.clone())
                .is_some_and(|old| old != hash)
        {
            return Err(AiError::Config(format!(
                "Invalid or conflicting checksum for {name}"
            )));
        }
        Ok(())
    };
    let read = |path: &Path| {
        fs::read_to_string(path).map_err(|e| AiError::Io(format!("{}: {e}", path.display())))
    };
    let manifest = dir.join("SHA256SUMS.txt");
    if manifest
        .try_exists()
        .map_err(|e| AiError::Io(e.to_string()))?
    {
        for line in read(&manifest)?.trim_start_matches('\u{feff}').lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut fields = line.split_whitespace();
            let (Some(hash), Some(name)) = (fields.next(), fields.next()) else {
                return Err(AiError::Config("Invalid SHA256SUMS.txt".into()));
            };
            add(name.trim_start_matches('*').trim_start_matches("./"), hash)?;
        }
    }
    for name in REQUIRED_MODEL_FILES {
        let sidecar = dir.join(format!("{name}.sha256"));
        if sidecar
            .try_exists()
            .map_err(|e| AiError::Io(e.to_string()))?
        {
            let text = read(&sidecar)?;
            add(name, text.split_whitespace().next().unwrap_or_default())?;
        }
    }
    let exported = dir.join("manifest.json");
    if exported
        .try_exists()
        .map_err(|e| AiError::Io(e.to_string()))?
    {
        let export: serde_json::Value = serde_json::from_str(&read(&exported)?)
            .map_err(|e| AiError::Config(format!("manifest.json: {e}")))?;
        let files = export
            .get("files")
            .and_then(serde_json::Value::as_object)
            .ok_or_else(|| AiError::Config("Missing files in manifest.json".into()))?;
        for name in REQUIRED_MODEL_FILES {
            let digest = files
                .get(name)
                .and_then(|file| file.get("sha256"))
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| {
                    AiError::Config(format!("Missing digest for {name} in manifest.json"))
                })?;
            add(name, digest)?;
        }
    }
    if manifest.is_file() && hashes.is_empty() {
        return Err(AiError::Config(
            "No recognized entries in SHA256SUMS.txt".into(),
        ));
    }
    Ok(hashes)
}

pub(crate) fn pinned_sha256(filename: &str) -> Option<&'static str> {
    match filename {
        "u2netp.onnx" => Some(U2NETP_SHA256),
        "skyseg.onnx" => Some(SKYSEG_SHA256),
        _ => None,
    }
}

pub(crate) fn verify_model(path: &Path, expected: Option<&str>) -> Result<(), AiError> {
    if !fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0) {
        return Err(AiError::Config(format!(
            "Missing or empty model: {}",
            path.display()
        )));
    }
    if let Some(hash) = expected {
        let actual = sha256_file(path).map_err(|e| AiError::Io(e.to_string()))?;
        if !hash.eq_ignore_ascii_case(&actual) {
            return Err(AiError::Config(format!(
                "SHA-256 mismatch for {}",
                path.display()
            )));
        }
    }
    Ok(())
}

pub(crate) fn verify_grade(dir: &Path) -> Result<(), AiError> {
    let manifest = load_directory_checksums(dir)?;
    for name in REQUIRED_MODEL_FILES {
        verify_model(&dir.join(name), manifest.get(name).map(String::as_str))?;
    }
    Ok(())
}
