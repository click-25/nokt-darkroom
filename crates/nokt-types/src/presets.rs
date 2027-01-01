use serde::{Deserialize, Deserializer, Serialize};

use super::EditParams;

/// Schema version for user preset files stored in the preset library directory.
pub const PRESET_SCHEMA_VERSION: u32 = 2;

/// Legacy single-file preset schema version (still supported on read/import).
pub const PRESET_SCHEMA_VERSION_V1: u32 = 1;

/// Maximum character length for a grading preset display name.
pub const PRESET_NAME_MAX_CHARS: usize = 48;

/// Maximum character length for a custom edit snapshot name.
pub const SNAPSHOT_NAME_MAX_CHARS: usize = 48;

/// Trims control characters and enforces [`PRESET_NAME_MAX_CHARS`].
#[must_use]
pub fn sanitize_preset_name(raw: &str) -> String {
    sanitize_short_label(raw, PRESET_NAME_MAX_CHARS)
}

/// Trims control characters and enforces [`SNAPSHOT_NAME_MAX_CHARS`].
#[must_use]
pub fn sanitize_snapshot_name(raw: &str) -> String {
    sanitize_short_label(raw, SNAPSHOT_NAME_MAX_CHARS)
}

fn sanitize_short_label(raw: &str, max_chars: usize) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    cleaned
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max_chars)
        .collect()
}

/// Built-in or user-saved darkroom grading preset entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GradingPreset {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub builtin: bool,
    pub grade: EditParams,
}

impl GradingPreset {
    /// Returns a sanitized copy with clamped parameters and cleaned name.
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        self.name = sanitize_preset_name(&self.name);
        self.grade = self.grade.clamped();
        self
    }
}

/// On-disk JSON payload for a user preset file (supports both v1 and v2 on read).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresetFile {
    pub schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub grade: EditParams,
}

/// Named non-destructive edit snapshot persisted inside `PhotoLibrary.snapshots` (Sidecar v12).
///
/// Deserializes both v12 `{ "name": "...", "params": { ... } }` objects and legacy v1–v11
/// bare `EditParams` objects losslessly.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PhotoSnapshot {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub params: EditParams,
}

impl PhotoSnapshot {
    /// Creates an unnamed snapshot whose display label falls back to its 1-based index.
    #[must_use]
    pub fn unnamed(params: EditParams) -> Self {
        Self {
            name: String::new(),
            params: params.clamped(),
        }
    }

    /// Creates a snapshot with an explicit sanitized display name.
    #[must_use]
    pub fn named(name: impl AsRef<str>, params: EditParams) -> Self {
        Self {
            name: sanitize_snapshot_name(name.as_ref()),
            params: params.clamped(),
        }
    }

    /// Sanitizes the snapshot's name and clamps all edit parameters.
    #[must_use]
    pub fn sanitized(self) -> Self {
        Self {
            name: sanitize_snapshot_name(&self.name),
            params: self.params.clamped(),
        }
    }

    /// Returns the display label, falling back to `"快照 N"` / `"Snapshot N"` when unnamed.
    #[must_use]
    pub fn display_name(&self, index: usize, zh: bool) -> String {
        if !self.name.is_empty() {
            return self.name.clone();
        }
        let num = index + 1;
        if zh {
            format!("快照 {num}")
        } else {
            format!("Snapshot {num}")
        }
    }
}

impl From<EditParams> for PhotoSnapshot {
    fn from(params: EditParams) -> Self {
        Self::unnamed(params)
    }
}

impl<'de> Deserialize<'de> for PhotoSnapshot {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct NamedSnapshot {
            #[serde(default)]
            name: String,
            params: EditParams,
        }

        #[derive(Deserialize)]
        #[serde(untagged)]
        enum SnapshotWire {
            Named(Box<NamedSnapshot>),
            Legacy(Box<EditParams>),
        }

        match SnapshotWire::deserialize(deserializer)? {
            SnapshotWire::Named(named) => Ok(Self::named(named.name, named.params)),
            SnapshotWire::Legacy(params) => Ok(Self::unnamed(*params)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photo_snapshot_display_name_and_sanitization_behave_deterministically() {
        let unnamed = PhotoSnapshot::unnamed(EditParams {
            exposure: 1.5,
            ..EditParams::neutral()
        });
        assert!(unnamed.name.is_empty());
        assert_eq!(unnamed.params.exposure, 1.5);
        assert_eq!(unnamed.display_name(0, true), "快照 1");
        assert_eq!(unnamed.display_name(1, false), "Snapshot 2");

        let named = PhotoSnapshot::named(
            "  Warm\tSunset \n Look  ",
            EditParams {
                exposure: 99.0,
                ..EditParams::neutral()
            },
        );
        assert_eq!(named.name, "Warm Sunset Look");
        assert_eq!(named.params.exposure, super::super::EXPOSURE_MAX);
        assert_eq!(named.display_name(0, true), "Warm Sunset Look");
    }

    #[test]
    fn sanitize_preset_name_truncates_and_normalizes_whitespace() {
        let long = "a".repeat(80);
        assert_eq!(
            sanitize_preset_name(&long).chars().count(),
            PRESET_NAME_MAX_CHARS
        );
        assert_eq!(sanitize_preset_name("  Portra\n 400\t "), "Portra 400");
        assert_eq!(sanitize_preset_name("   \n\t  "), "");
    }
}
