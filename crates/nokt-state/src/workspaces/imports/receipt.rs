//! One independent local receipt per imported frame. Clearing previews never
//! touches receipts or the user-owned destination. No paths are written to card.
use super::*;
use nokt_raw::sidecar::local_data_dir;
use nokt_types::SidecarFile;
use std::fs::{self, File};

#[derive(Debug)]
pub(in crate::workspaces) struct Original {
    pub path: PathBuf,
    pub identity: LocalSidecar,
    pub inherited: Option<Box<SidecarFile>>,
}

#[derive(Serialize, Deserialize)]
struct Receipt {
    schema_version: u32,
    stamp: Stamp,
    batch: u32,
    sample: u64,
    path: PathBuf,
    inherited: Option<Box<SidecarFile>>,
}

pub(super) fn directory(card: PhotoId) -> io::Result<PathBuf> {
    Ok(local_data_dir()?.join("imports").join(card.to_string()))
}

fn path(dir: &Path, item: &Item) -> PathBuf {
    dir.join(format!("{}.json", PhotoId::from_path(&item.relative)))
}

pub(super) fn lookup(dir: &Path, item: &Item) -> Option<Original> {
    let file = File::open(path(dir, item)).ok()?;
    if file.metadata().ok()?.len() > 4 * 1024 * 1024 {
        return None;
    }
    let r: Receipt = serde_json::from_reader(io::BufReader::new(file)).ok()?;
    if r.schema_version != 1
        || r.stamp != item.stamp
        || r.batch != item.batch
        || item.sample.is_some_and(|s| s != r.sample)
        || !r.path.is_absolute()
        || !r.path.ends_with(&item.relative)
        || r.path.ancestors().any(nokt_raw::media::is_dcim)
    {
        return None;
    }
    let meta = fs::symlink_metadata(&r.path).ok()?;
    if !meta.is_file() || meta.len() != item.stamp.bytes {
        return None;
    }
    let identity = LocalSidecar::locate(&r.path).ok()?;
    (identity.sample() == r.sample).then_some(Original {
        path: r.path,
        identity,
        inherited: r.inherited,
    })
}

pub(super) fn save(dir: &Path, item: &Item, file: &Original) -> io::Result<()> {
    let record = Receipt {
        schema_version: 1,
        stamp: item.stamp,
        batch: item.batch,
        sample: file.identity.sample(),
        path: file.path.clone(),
        inherited: file.inherited.clone(),
    };
    let temp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(temp.as_file(), &record).map_err(io::Error::other)?;
    temp.as_file().sync_all()?;
    temp.persist(path(dir, item)).map_err(|e| e.error)?;
    Ok(())
}
