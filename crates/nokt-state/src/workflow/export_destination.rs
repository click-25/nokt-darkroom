//! Shared protection for every original in the open workspace, including
//! hidden entries, unavailable photos and copies imported during export.

use super::{AppState, WorkflowError, check, format_export_filename};
use crate::CancellationToken;
use crate::workspaces::ImportedPaths;
use nokt_types::{ExportConflictPolicy, ExportOptions, PhotoId};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(super) struct Originals {
    by_name: HashMap<OsString, Vec<(PhotoId, PathBuf)>>,
    imports: Option<ImportedPaths>,
}

fn name_key(path: &Path) -> OsString {
    let name = path.file_name().unwrap_or_default();
    if cfg!(any(windows, target_os = "macos")) {
        name.to_string_lossy().to_lowercase().into()
    } else {
        name.to_owned()
    }
}

impl Originals {
    /// Take one in-memory snapshot per queue. All filesystem work stays on the worker.
    pub(super) fn snapshot(state: &AppState) -> Arc<Self> {
        let mut by_name = HashMap::<_, Vec<_>>::with_capacity(state.entries.len());
        for entry in &state.entries {
            by_name
                .entry(name_key(&entry.path))
                .or_default()
                .push((entry.id, entry.path.clone()));
        }
        Arc::new(Self {
            by_name,
            imports: state.imported_paths(),
        })
    }

    #[cfg(test)]
    pub(super) fn single(path: &Path) -> Arc<Self> {
        Arc::new(Self {
            by_name: HashMap::from([(
                name_key(path),
                vec![(PhotoId::from_path(path), path.to_owned())],
            )]),
            imports: None,
        })
    }

    fn matches(&self, path: &Path) -> bool {
        self.by_name.get(&name_key(path)).is_some_and(|entries| {
            entries.iter().any(|(id, original)| {
                same_path(original, path)
                    || self
                        .imports
                        .as_ref()
                        .and_then(|copies| copies.get(*id))
                        .is_some_and(|copy| same_path(copy, path))
            })
        })
    }

    fn contains(&self, path: &Path) -> bool {
        self.matches(path)
            || path.canonicalize().is_ok_and(|resolved| {
                name_key(&resolved) != name_key(path) && self.matches(&resolved)
            })
    }

    pub(super) fn target(
        self: &Arc<Self>,
        path: PathBuf,
        policy: ExportConflictPolicy,
    ) -> Result<OutputTarget, WorkflowError> {
        if self.contains(&path) {
            return Err(WorkflowError::SourceProtected);
        }
        let replace = policy == ExportConflictPolicy::Overwrite && path.try_exists()?;
        Ok(OutputTarget {
            path,
            originals: self.clone(),
            replace,
        })
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    if let (Ok(left), Ok(right)) = (a.canonicalize(), b.canonicalize())
        && left == right
    {
        return true;
    }
    // Same name bucket. Protect missing/offline files and directory aliases too.
    if let (Some(left), Some(right)) = (a.parent(), b.parent()) {
        return left == right
            || matches!(
                (left.canonicalize(), right.canonicalize()),
                (Ok(l), Ok(r)) if l == r
            );
    }
    false
}

/// Only a target that already existed when accepted may be replaced.
pub(super) struct OutputTarget {
    path: PathBuf,
    originals: Arc<Originals>,
    replace: bool,
}

impl OutputTarget {
    pub(super) fn parent(&self) -> &Path {
        self.path.parent().unwrap_or_else(|| Path::new("."))
    }

    pub(super) fn publish(self, tmp: tempfile::NamedTempFile) -> Result<PathBuf, WorkflowError> {
        if self.originals.contains(&self.path) {
            return Err(WorkflowError::SourceProtected);
        }
        if self.replace {
            tmp.persist(&self.path).map_err(|e| e.error)?;
        } else {
            tmp.persist_noclobber(&self.path).map_err(|e| e.error)?;
        }
        Ok(self.path)
    }
}

pub(super) enum DestResolution {
    Write(OutputTarget),
    Skip,
}

/// One folder and one reservation set per batch. Never reserve a rejected name.
pub(super) struct BatchDestinations<'a> {
    folder: &'a Path,
    reserved: HashSet<OsString>,
}

impl<'a> BatchDestinations<'a> {
    pub(super) fn new(folder: &'a Path) -> Self {
        Self {
            folder,
            reserved: HashSet::new(),
        }
    }

    pub(super) fn resolve(
        &mut self,
        originals: &Arc<Originals>,
        source: &Path,
        index: usize,
        date: Option<&str>,
        options: &ExportOptions,
        token: &CancellationToken,
    ) -> Result<DestResolution, WorkflowError> {
        let stem = source.file_stem().unwrap_or_default().to_string_lossy();
        let name = format_export_filename(&options.naming_template, &stem, index, date, options);
        let base = self.folder.join(name);
        let resolution = resolve(
            originals,
            base,
            options.conflict,
            |p| self.reserved.contains(&name_key(p)),
            token,
        )?;
        if let DestResolution::Write(target) = &resolution {
            self.reserved.insert(name_key(&target.path));
        }
        Ok(resolution)
    }
}

pub(super) fn resolve_single_destination(
    originals: &Arc<Originals>,
    mut target: PathBuf,
    options: &ExportOptions,
    token: &CancellationToken,
) -> Result<(ExportOptions, DestResolution), WorkflowError> {
    let mut options = options.clone();
    if let Some(ext) = target.extension() {
        let chosen = ext
            .to_str()
            .and_then(nokt_types::ExportFormat::from_extension)
            .ok_or(WorkflowError::Format)?;
        if chosen != options.format {
            options.format = chosen;
            options = options.sanitized();
        }
    } else {
        target.set_extension(options.format.extension());
    }
    let resolution = resolve(originals, target, options.conflict, |_| false, token)?;
    Ok((options, resolution))
}

fn resolve(
    originals: &Arc<Originals>,
    base: PathBuf,
    policy: ExportConflictPolicy,
    reserved: impl Fn(&Path) -> bool,
    token: &CancellationToken,
) -> Result<DestResolution, WorkflowError> {
    let mut candidate = base.clone();
    let mut n = 1usize;
    loop {
        check(token)?;
        let taken = reserved(&candidate);
        if !taken && n == 1 && policy == ExportConflictPolicy::Overwrite {
            return originals
                .target(candidate, policy)
                .map(DestResolution::Write);
        }
        if !taken && !candidate.try_exists()? && !originals.contains(&candidate) {
            // A numbered fallback is never allowed to replace an intervening file.
            return Ok(DestResolution::Write(OutputTarget {
                path: candidate,
                originals: Arc::clone(originals),
                replace: false,
            }));
        }
        if policy == ExportConflictPolicy::Skip {
            return Ok(DestResolution::Skip);
        }
        n += 1;
        let stem = base.file_stem().unwrap_or_default().to_string_lossy();
        let ext = base.extension().unwrap_or_default().to_string_lossy();
        candidate = base.with_file_name(format!("{stem}-{n}.{ext}"));
    }
}
