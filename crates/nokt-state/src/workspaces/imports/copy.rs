use super::{
    ImportError as Error, Item,
    receipt::{self, Original},
};
use nokt_raw::{
    media::{self, CameraMedia},
    sidecar::LocalSidecar,
};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::{Component, Path, PathBuf},
};

pub(super) struct Worker<'a, F> {
    media: &'a CameraMedia,
    folder: PathBuf,
    records: PathBuf,
    check: F,
}

impl<'a, F: Fn() -> Result<(), Error>> Worker<'a, F> {
    pub(super) fn new(media: &'a CameraMedia, folder: &Path, check: F) -> Result<Self, Error> {
        let folder = folder.canonicalize()?;
        let volume = media.root.parent().ok_or(Error::Destination)?;
        let root = if volume.parent().is_none() || volume.parent() == Some(Path::new("/Volumes")) {
            volume
        } else {
            &media.root
        };
        if !folder.is_dir()
            || folder.starts_with(root.canonicalize()?)
            || folder.ancestors().any(media::is_dcim)
        {
            return Err(Error::Destination);
        }
        let records = receipt::directory(media.id)?;
        fs::create_dir_all(&records)?;
        Ok(Self {
            media,
            folder,
            records,
            check,
        })
    }

    fn destination(&self, item: &Item) -> Result<PathBuf, Error> {
        let tree = PathBuf::from(format!("Nokt-{}", self.media.id))
            .join(format!("Batch-{:04}", item.batch))
            .join(&item.relative);
        let mut path = self.folder.clone();
        for component in tree.parent().ok_or(Error::Destination)?.components() {
            let Component::Normal(name) = component else {
                return Err(Error::Destination);
            };
            path.push(name);
            if media::is_dcim(&path) {
                return Err(Error::Destination);
            }
            match fs::create_dir(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    if !fs::symlink_metadata(&path)?.is_dir() || path.canonicalize()? != path {
                        return Err(Error::Destination);
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
        Ok(path.join(tree.file_name().ok_or(Error::Destination)?))
    }

    fn source(&self, item: &Item, path: &Path) -> Result<LocalSidecar, Error> {
        (self.check)()?;
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_file()
            || meta.len() != item.stamp.bytes
            || meta.modified()? != item.stamp.modified
            || media::identify(&self.media.root).as_ref() != Some(self.media)
        {
            return Err(Error::Changed(path.to_owned()));
        }
        let id = LocalSidecar::on_card(path, self.media)?;
        if item.sample.is_some_and(|sample| sample != id.sample()) {
            return Err(Error::Changed(path.to_owned()));
        }
        Ok(id)
    }

    pub(super) fn import(&self, item: &Item) -> Result<Original, Error> {
        let path = self.media.root.join(&item.relative);
        let expected = self.source(item, &path)?;
        let inherited = if expected.read_local()?.is_none() {
            expected.read(&path)?.map(Box::new)
        } else {
            None
        };
        let target = self.destination(item)?;
        let mut input = File::open(&path)?;
        let mut buffer = vec![0; 1024 * 1024];
        let temp = match fs::symlink_metadata(&target) {
            Ok(meta) if meta.is_file() && meta.len() == item.stamp.bytes => None,
            Ok(_) => return Err(Error::Conflict(target)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let mut temp =
                    tempfile::NamedTempFile::new_in(target.parent().ok_or(Error::Destination)?)?;
                let mut left = item.stamp.bytes;
                while left > 0 {
                    (self.check)()?;
                    let len = left.min(buffer.len() as u64) as usize;
                    input.read_exact(&mut buffer[..len])?;
                    temp.write_all(&buffer[..len])?;
                    left -= len as u64;
                }
                temp.as_file().sync_all()?;
                input.rewind()?;
                Some(temp)
            }
            Err(e) => return Err(e.into()),
        };
        let written = temp.as_ref().map_or(target.as_path(), |file| file.path());
        if !self.equal(&mut input, File::open(written)?, &mut buffer)? {
            return Err(if temp.is_none() {
                Error::Conflict(target)
            } else {
                Error::Changed(path)
            });
        }
        if self.source(item, &path)? != expected {
            return Err(Error::Changed(path));
        }
        if let Some(temp) = temp {
            temp.persist_noclobber(&target).map_err(|e| e.error)?;
        }
        let identity = LocalSidecar::locate(&target)?;
        if identity.sample() != expected.sample() {
            return Err(Error::Conflict(target));
        }
        let original = Original {
            path: target,
            identity,
            inherited,
        };
        receipt::save(&self.records, item, &original)?;
        Ok(original)
    }

    fn equal(&self, input: &mut File, mut output: File, buffer: &mut [u8]) -> Result<bool, Error> {
        let mut copy = vec![0; buffer.len()];
        loop {
            (self.check)()?;
            let n = input.read(buffer)?;
            if n == 0 {
                return Ok(output.read(&mut copy[..1])? == 0);
            }
            output.read_exact(&mut copy[..n])?;
            if buffer[..n] != copy[..n] {
                return Ok(false);
            }
        }
    }
}
