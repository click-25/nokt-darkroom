//! Stage and verify a model set before switching files under the session-loader lock.
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{RwLock, RwLockReadGuard};

use super::integrity::{load_directory_checksums, pinned_sha256, verify_model};
use super::models::LocalModelPack;
use crate::AiError;

static FILES: RwLock<()> = RwLock::new(());

pub(crate) fn read_guard() -> RwLockReadGuard<'static, ()> {
    FILES
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn io_error(e: io::Error) -> AiError {
    AiError::Io(format!("model installation: {e}"))
}

fn stage(
    src: &Path,
    name: &str,
    folder: &Path,
    target: &HashMap<String, String>,
) -> Result<(), AiError> {
    let staged = folder.join(name);
    let mut input = File::open(src).map_err(io_error)?;
    if !input.metadata().map_err(io_error)?.is_file() {
        return Err(AiError::Config(format!("Invalid model file: {name}")));
    }
    let mut output = File::create(&staged).map_err(io_error)?;
    io::copy(&mut input, &mut output).map_err(io_error)?;
    output.sync_all().map_err(io_error)?;
    drop(output);
    let mut expected = pinned_sha256(name).or_else(|| target.get(name).map(String::as_str));
    let source;
    if pinned_sha256(name).is_none()
        && let Some(parent) = src.parent()
    {
        source = load_directory_checksums(parent)?;
        if let Some(digest) = source.get(name) {
            if expected.is_some_and(|hash| hash != digest) {
                return Err(AiError::Config(format!(
                    "Conflicting model checksums for {name}"
                )));
            }
            expected = Some(digest);
        }
    }
    verify_model(&staged, expected)?;
    // Preserve a supplied digest when installing from a separate download folder.
    if let Some(hash) = expected
        && pinned_sha256(name).is_none()
        && !target.contains_key(name)
    {
        let sidecar = folder.join(format!("{name}.sha256"));
        fs::write(&sidecar, format!("{hash}  {name}\n")).map_err(io_error)?;
        File::options()
            .write(true)
            .open(sidecar)
            .and_then(|f| f.sync_all())
            .map_err(io_error)?;
    }
    Ok(())
}

fn commit(names: &[String], target: &Path, staged: &Path, backups: &Path) -> io::Result<()> {
    for name in names {
        let dst = target.join(name);
        if dst.try_exists()? {
            fs::rename(&dst, backups.join(name))?;
        }
        fs::rename(staged.join(name), dst)?;
    }
    Ok(())
}

fn restore(names: &[String], target: &Path, staged: &Path, backups: &Path) -> io::Result<()> {
    for name in names.iter().rev() {
        let dst = target.join(name);
        let backup = backups.join(name);
        if backup.try_exists()? {
            fs::rename(backup, dst)?;
        } else if !staged.join(name).try_exists()? {
            fs::remove_file(dst)?;
        }
    }
    Ok(())
}

/// A failed preflight leaves all destinations intact. On a commit error restore previous files.
/// A failed rollback keeps the recovery directory, including the original files, for repair.
pub fn install_model_files(
    pack: LocalModelPack,
    sources: &[PathBuf],
    target: &Path,
) -> Result<Vec<String>, AiError> {
    if sources.is_empty() {
        return Err(AiError::Config("No model files selected".into()));
    }
    let _write = FILES
        .write()
        .map_err(|_| AiError::Io("Model install lock poisoned".into()))?;
    fs::create_dir_all(target).map_err(io_error)?;
    let tmp = tempfile::Builder::new()
        .prefix(".nokt-install-")
        .tempdir_in(target)
        .map_err(io_error)?;
    let backups = tmp.path().join("originals");
    fs::create_dir(&backups).map_err(io_error)?;
    let manifest = match pack {
        LocalModelPack::GradeV08 => load_directory_checksums(target)?,
        LocalModelPack::Semantic => HashMap::new(),
    };
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    for src in sources {
        let name = src.file_name().and_then(|v| v.to_str()).unwrap_or_default();
        if !pack.filenames().contains(&name) || !seen.insert(name) {
            return Err(AiError::Config(format!(
                "Unexpected or duplicate model file: {name}"
            )));
        }
        let dst = target.join(name);
        match fs::symlink_metadata(&dst) {
            Ok(meta) if !meta.is_file() => {
                return Err(AiError::Config(format!("Invalid destination: {name}")));
            }
            Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(io_error(err)),
            _ => {}
        }
        stage(src, name, tmp.path(), &manifest)?;
        names.push(name.to_owned());
    }
    let mut files = names.clone();
    for name in &names {
        let sidecar = format!("{name}.sha256");
        if tmp.path().join(&sidecar).is_file() {
            files.push(sidecar);
        }
    }
    if let Err(err) = commit(&files, target, tmp.path(), &backups) {
        if let Err(rollback) = restore(&files, target, tmp.path(), &backups) {
            let recovery = tmp.keep();
            return Err(AiError::Io(format!(
                "Install failed ({err}), recovery failed ({rollback}). Originals: {}",
                recovery.display()
            )));
        }
        return Err(io_error(err));
    }
    super::reset_local_engines(false);
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grade::REQUIRED_MODEL_FILES;
    use crate::onnx::sha256::sha256_file;
    type Result = std::result::Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn invalid_second_file_keeps_entire_old_bundle() -> Result {
        let old = tempfile::tempdir()?;
        let new = tempfile::tempdir()?;
        let [a, b, ..] = REQUIRED_MODEL_FILES;
        fs::write(old.path().join(a), b"original")?;
        let incoming = [new.path().join(a), new.path().join(b)];
        fs::write(&incoming[0], b"updated")?;
        fs::write(&incoming[1], b"")?;
        assert!(install_model_files(LocalModelPack::GradeV08, &incoming, old.path()).is_err());
        assert_eq!(fs::read(old.path().join(a))?, b"original");
        assert!(!old.path().join(b).exists());
        Ok(())
    }

    #[test]
    fn failed_commit_restores_overwritten_and_removes_new_files() -> Result {
        let old = tempfile::tempdir()?;
        let temp = tempfile::tempdir_in(old.path())?;
        let backups = temp.path().join("backup");
        fs::create_dir(&backups)?;
        let files = REQUIRED_MODEL_FILES.map(str::to_owned);
        for name in [&files[0], &files[2]] {
            fs::write(old.path().join(name), b"original")?;
        }
        for name in &files[..2] {
            fs::write(temp.path().join(name), b"updated")?;
        }
        // Inject a rename failure after creating one file and replacing another.
        assert!(commit(&files[..3], old.path(), temp.path(), &backups).is_err());
        restore(&files[..3], old.path(), temp.path(), &backups)?;
        assert!(!old.path().join(&files[1]).exists());
        for name in [&files[0], &files[2]] {
            assert_eq!(fs::read(old.path().join(name))?, b"original");
        }
        Ok(())
    }

    #[test]
    fn source_digest_is_carried_over_and_destination_mismatch_blocks_update() -> Result {
        let src = tempfile::tempdir()?;
        let dst = tempfile::tempdir()?;
        let name = REQUIRED_MODEL_FILES[0];
        let files = [src.path().join(name)];
        fs::write(&files[0], b"ok")?;
        let hash = sha256_file(&files[0])?;
        let sums = src.path().join("SHA256SUMS.txt");
        fs::write(&sums, format!("{hash}  {name}"))?;
        install_model_files(LocalModelPack::GradeV08, &files, dst.path())?;
        assert_eq!(load_directory_checksums(dst.path())?.get(name), Some(&hash));
        fs::remove_file(sums)?;
        fs::write(&files[0], b"wrong")?;
        assert!(install_model_files(LocalModelPack::GradeV08, &files, dst.path()).is_err());
        assert_eq!(fs::read(dst.path().join(name))?, b"ok");
        Ok(())
    }
}
