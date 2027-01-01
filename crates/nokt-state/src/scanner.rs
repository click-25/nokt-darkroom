//! Zero-catalog read-only directory scanner.
//!
//! Enumerates supported photo files directly on disk in deterministic order without creating
//! any database or modifying source media. Supports bounded recursive folder scanning (e.g.
//! `DCIM/100NIKON/` or nested shoot directories) while skipping hidden directories and symlinks.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use nokt_types::PhotoEntry;

use crate::{CancellationToken, StateError};

/// Maximum subfolder recursion depth when opening a photo directory (e.g. `DCIM/100NIKON/`).
pub const MAX_SCAN_DEPTH: usize = 6;

/// Hard upper bound on discovered photos per scan to protect memory on massive trees.
pub const MAX_SCAN_ENTRIES: usize = 10_000;

/// Detailed result of scanning a user-selected directory or single photo file.
#[derive(Debug, Clone)]
pub struct ScanOutcome {
    pub entries: Vec<PhotoEntry>,
    pub initial_index: usize,
    /// Distinct unsupported extensions seen (up to 6) for clear diagnostics when `entries` is empty.
    pub skipped_extensions: Vec<String>,
}

fn scan_dir_inner(
    dir: &Path,
    depth: usize,
    max_depth: usize,
    entries: &mut Vec<PhotoEntry>,
    skipped_exts: &mut BTreeSet<String>,
    token: &CancellationToken,
) -> Result<(), StateError> {
    if token.is_cancelled() || entries.len() >= MAX_SCAN_ENTRIES {
        return Ok(());
    }

    let read_dir = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(err) if depth > 0 => {
            tracing::warn!("Skipping unreadable subfolder {}: {err}", dir.display());
            return Ok(());
        }
        Err(err) => return Err(StateError::Io(err)),
    };

    let mut subdirs = Vec::new();
    for item in read_dir {
        if token.is_cancelled() || entries.len() >= MAX_SCAN_ENTRIES {
            break;
        }
        let Ok(entry) = item else {
            continue;
        };
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }

        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if name.starts_with('.') || name.ends_with(".nokt.json") {
            continue;
        }

        if ft.is_dir() {
            if depth < max_depth {
                subdirs.push(path);
            }
            continue;
        }

        if !ft.is_file() {
            continue;
        }

        if let Some(photo) = PhotoEntry::from_path(path.clone()) {
            entries.push(photo);
        } else if skipped_exts.len() < 6
            && let Some(ext) = path.extension().and_then(|e| e.to_str())
        {
            let lower = ext.to_ascii_lowercase();
            if !lower.is_empty() && lower != "json" && lower != "xmp" {
                skipped_exts.insert(format!(".{lower}"));
            }
        }
    }

    subdirs.sort();
    for sub in subdirs {
        if token.is_cancelled() || entries.len() >= MAX_SCAN_ENTRIES {
            break;
        }
        scan_dir_inner(&sub, depth + 1, max_depth, entries, skipped_exts, token)?;
    }

    Ok(())
}

/// Scans `dir` non-recursively (read-only) and returns all supported photos sorted by filename.
pub fn scan_directory(dir: &Path) -> Result<Vec<PhotoEntry>, StateError> {
    if !dir.is_dir() {
        return Err(StateError::InvalidDirectory(dir.display().to_string()));
    }

    let mut entries = Vec::new();
    let mut skipped = BTreeSet::new();
    scan_dir_inner(
        dir,
        0,
        0,
        &mut entries,
        &mut skipped,
        &CancellationToken::new(),
    )?;
    entries.sort_by(|a, b| a.file_name.cmp(&b.file_name));
    Ok(entries)
}

/// Scans `dir` recursively up to [`MAX_SCAN_DEPTH`] subfolders (read-only) in deterministic order.
pub fn scan_directory_recursive(dir: &Path) -> Result<ScanOutcome, StateError> {
    scan_tree(dir, MAX_SCAN_DEPTH, &CancellationToken::new())
}

pub(super) fn scan_tree(
    dir: &Path,
    depth: usize,
    token: &CancellationToken,
) -> Result<ScanOutcome, StateError> {
    if !dir.is_dir() {
        return Err(StateError::InvalidDirectory(dir.display().to_string()));
    }

    let mut entries = Vec::new();
    let mut skipped = BTreeSet::new();
    scan_dir_inner(dir, 0, depth, &mut entries, &mut skipped, token)?;
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(ScanOutcome {
        entries,
        initial_index: 0,
        skipped_extensions: skipped.into_iter().collect(),
    })
}

/// Scans either a directory (recursively) or a single photo file (plus its parent folder).
///
/// Designed to run off the UI thread and hand results directly to `AppState::load_scanned_entries`.
pub fn scan_path_detailed(path: &Path) -> Result<ScanOutcome, StateError> {
    scan_path_inner(path, &CancellationToken::new())
}

/// A superseded scan must never publish partial entries, including on error.
pub fn scan_cancellable(
    path: &Path,
    token: &CancellationToken,
) -> Option<Result<ScanOutcome, StateError>> {
    if token.is_cancelled() {
        return None;
    }
    let result = scan_path_inner(path, token);
    (!token.is_cancelled()).then_some(result)
}

fn scan_path_inner(path: &Path, token: &CancellationToken) -> Result<ScanOutcome, StateError> {
    if path.is_dir() {
        return scan_tree(path, MAX_SCAN_DEPTH, token);
    }
    if path.is_file() {
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let mut entries = Vec::new();
        let mut skipped = BTreeSet::new();
        scan_dir_inner(parent, 0, 0, &mut entries, &mut skipped, token)?;
        entries.sort_by(|a, b| a.file_name.cmp(&b.file_name));

        let target_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();

        if let Some(idx) = entries
            .iter()
            .position(|e| e.path == path || e.file_name == target_name)
        {
            return Ok(ScanOutcome {
                entries,
                initial_index: idx,
                skipped_extensions: skipped.into_iter().collect(),
            });
        }

        if let Some(single) = PhotoEntry::from_path(path.to_path_buf()) {
            entries.insert(0, single);
            return Ok(ScanOutcome {
                entries,
                initial_index: 0,
                skipped_extensions: skipped.into_iter().collect(),
            });
        }
        return Ok(ScanOutcome {
            entries,
            initial_index: 0,
            skipped_extensions: skipped.into_iter().collect(),
        });
    }
    Err(StateError::InvalidDirectory(path.display().to_string()))
}

/// Convenience wrapper returning `(entries, initial_index)` from [`scan_path_detailed`].
pub fn scan_path(path: &Path) -> Result<(Vec<PhotoEntry>, usize), StateError> {
    let outcome = scan_path_detailed(path)?;
    Ok((outcome.entries, outcome.initial_index))
}

#[cfg(test)]
mod tests {
    #[test]
    fn cancelled_scan_does_not_publish_an_error_or_partial_list() {
        let token = crate::CancellationToken::new();
        token.cancel();
        assert!(super::scan_cancellable(std::path::Path::new("missing"), &token).is_none());
    }

    use nokt_types::ImageFormat;

    use super::*;

    #[test]
    fn scans_supported_formats_sorted_and_ignores_sidecars()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join("B_photo.NEF"), b"")?;
        fs::write(dir.path().join("A_photo.jpg"), b"")?;
        fs::write(dir.path().join("A_photo.jpg.nokt.json"), b"{}")?;
        fs::write(dir.path().join(".hidden.png"), b"")?;
        fs::write(dir.path().join("notes.txt"), b"hello")?;
        fs::write(dir.path().join("C_raw.dng"), b"")?;

        let photos = scan_directory(dir.path())?;
        assert_eq!(photos.len(), 3);
        assert_eq!(photos[0].file_name, "A_photo.jpg");
        assert_eq!(photos[0].format, ImageFormat::Jpeg);
        assert_eq!(photos[1].file_name, "B_photo.NEF");
        assert_eq!(photos[1].format, ImageFormat::NikonNef);
        assert_eq!(photos[2].file_name, "C_raw.dng");
        assert_eq!(photos[2].format, ImageFormat::Dng);
        Ok(())
    }

    #[test]
    fn recursive_folder_scan_discovers_nested_dcim_and_reports_skipped_extensions()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let sub = root.path().join("DCIM").join("100NCZ_8");
        let hidden = root.path().join(".git");
        fs::create_dir_all(&sub)?;
        fs::create_dir_all(&hidden)?;

        fs::write(sub.join("DSC_0001.NEF"), b"")?;
        fs::write(sub.join("DSC_0002.ARW"), b"")?;
        fs::write(sub.join("DSC_0003.heic"), b"")?;
        fs::write(sub.join("clip.mov"), b"")?;
        fs::write(hidden.join("ignored.jpg"), b"")?;

        let outcome = scan_path_detailed(root.path())?;
        assert_eq!(outcome.entries.len(), 3);
        assert_eq!(outcome.entries[0].format, ImageFormat::NikonNef);
        assert_eq!(outcome.entries[1].format, ImageFormat::SonyArw);
        assert_eq!(outcome.entries[2].format, ImageFormat::Heic);
        assert_eq!(outcome.skipped_extensions, vec![".mov".to_string()]);
        Ok(())
    }
}
