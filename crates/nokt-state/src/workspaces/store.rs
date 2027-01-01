//! Single writer for the recent list. Never touch an external volume at startup.
use super::{Workspace, WorkspaceCard};
use crate::ThumbnailRgba8;
use image::{DynamicImage, ImageFormat, ImageReader, RgbaImage};
use nokt_raw::sidecar::local_data_dir;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Cursor, Read, Write},
    path::Path,
    sync::{Arc, mpsc},
    thread,
};
use thiserror::Error;

const MAX_BYTES: u64 = 128 * 1024 * 1024;
const COVER_EDGE: u32 = 160;

#[derive(Debug, Error)]
pub enum WorkspaceError {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("{0}")]
    Json(#[from] serde_json::Error),
    #[error("Invalid or unsupported workspaces.json")]
    Invalid,
    #[error("Workspace no longer available or incompatible with this operation")]
    Conflict,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Recent {
    pub(super) workspace: Workspace,
    #[serde(default)]
    pub(super) title: String,
    #[serde(default)]
    pub(super) hidden: bool,
    #[serde(skip)]
    pub(super) info: super::WorkspaceInfo,
    // A small, bounded JPEG travels atomically with the record and is removed with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) jpeg: Vec<u8>,
    #[serde(skip)]
    pub(super) cover: Option<Arc<ThumbnailRgba8>>,
}

fn encode(thumb: &ThumbnailRgba8) -> Option<Vec<u8>> {
    let size = thumb.dimensions;
    let raw = RgbaImage::from_raw(size.width, size.height, thumb.rgba8.clone())?;
    let small = DynamicImage::ImageRgba8(raw)
        .thumbnail(size.width.min(COVER_EDGE), size.height.min(COVER_EDGE));
    let mut data = Cursor::new(Vec::new());
    small
        .to_rgb8()
        .write_to(&mut data, ImageFormat::Jpeg)
        .ok()?;
    Some(data.into_inner())
}

fn decode(data: &[u8]) -> Option<Arc<ThumbnailRgba8>> {
    let mut reader = ImageReader::with_format(Cursor::new(data), ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(COVER_EDGE);
    limits.max_image_height = Some(COVER_EDGE);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    Some(Arc::new(ThumbnailRgba8::from_dynamic(image, COVER_EDGE, 1)))
}

#[derive(Serialize, Deserialize)]
pub struct WorkspaceHistory {
    schema_version: u32,
    pub(super) recent: Vec<Recent>,
}

impl WorkspaceHistory {
    pub(super) fn load(path: &Path) -> Result<Self, WorkspaceError> {
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok(Self {
                    schema_version: 1,
                    recent: vec![],
                });
            }
            Err(e) => return Err(e.into()),
        };
        let mut data = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut data)?;
        if data.len() as u64 > MAX_BYTES {
            return Err(WorkspaceError::Invalid);
        }
        let mut history: Self = serde_json::from_slice(&data)?;
        if history.schema_version != 1 {
            return Err(WorkspaceError::Invalid);
        }
        for entry in &mut history.recent {
            if !entry.workspace.root().is_absolute() {
                return Err(WorkspaceError::Invalid);
            }
            entry.cover = decode(&entry.jpeg);
        }
        Ok(history)
    }

    pub(super) fn forget(&mut self, workspace: &Workspace) {
        // One welcome entry represents all visits to this card. Keep the scopes
        // available in the manager without resurfacing an older one immediately.
        for row in &mut self.recent {
            if workspace.card_id().map_or_else(
                || row.workspace.same_scope(workspace),
                |id| row.workspace.card_id() == Some(id),
            ) {
                row.hidden = true;
            }
        }
    }

    pub(super) fn save(&self, path: &Path) -> Result<(), WorkspaceError> {
        let parent = path.parent().ok_or(WorkspaceError::Invalid)?;
        fs::create_dir_all(parent)?;
        let data = serde_json::to_vec(self)?;
        if data.len() as u64 > MAX_BYTES {
            return Err(WorkspaceError::Invalid);
        }
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        temp.write_all(&data)?;
        temp.as_file().sync_all()?;
        temp.persist(path).map_err(|e| e.error)?;
        Ok(())
    }

    pub(super) fn cards(&self) -> Vec<WorkspaceCard> {
        self.recent
            .iter()
            .map(|r| WorkspaceCard {
                info: super::WorkspaceInfo {
                    title: r.title.clone(),
                    hidden: r.hidden,
                    ..r.info.clone()
                },
                workspace: r.workspace.clone(),
                cover: r.cover.clone(),
                preview: None,
            })
            .collect()
    }

    pub(super) fn remember(&mut self, card: WorkspaceCard) -> bool {
        if let Some(first) = self.recent.first()
            && !first.hidden
            && first.workspace == card.workspace
            && (card.cover.is_none()
                || first
                    .cover
                    .as_ref()
                    .zip(card.cover.as_ref())
                    .is_some_and(|(old, new)| Arc::ptr_eq(old, new)))
        {
            return false;
        }
        let previous = self
            .recent
            .iter()
            .position(|r| r.workspace.same_scope(&card.workspace))
            .map(|i| self.recent.remove(i));
        let mut entry = Recent {
            title: previous
                .as_ref()
                .map(|p| p.title.clone())
                .unwrap_or_default(),
            info: previous
                .as_ref()
                .map(|p| p.info.clone())
                .unwrap_or_default(),
            hidden: false,
            workspace: card.workspace,
            jpeg: vec![],
            cover: card.cover,
        };
        if let Some(cover) = &entry.cover {
            entry.jpeg = encode(cover).unwrap_or_default();
        } else if let Some(old) = previous
            && old.workspace.active == entry.workspace.active
        {
            entry.cover = old.cover;
            entry.jpeg = old.jpeg;
        }
        self.recent.insert(0, entry);

        true
    }

    pub fn start(
        notify: impl Fn(Result<Vec<WorkspaceCard>, WorkspaceError>) + Send + 'static,
    ) -> io::Result<(WorkspaceWriter, thread::JoinHandle<()>)> {
        let (tx, rx) = mpsc::channel();
        let token = crate::CancellationToken::new();
        let worker_token = token.clone();
        let worker = thread::Builder::new()
            .name("nokt-workspaces".into())
            .spawn(move || {
                let result = local_data_dir()
                    .map_err(WorkspaceError::from)
                    .and_then(|dir| {
                        let path = dir.join("workspaces.json");
                        let history = Self::load(&path)?;
                        Ok((path, history))
                    });
                let (path, mut history) = match result {
                    Ok(ok) => ok,
                    Err(err) => {
                        notify(Err(err));
                        return;
                    }
                };
                notify(Ok(history.cards()));
                match history.refresh(&worker_token) {
                    Ok(changed) => {
                        if changed && let Err(e) = history.save(&path) {
                            notify(Err(e));
                        }
                        notify(Ok(history.cards()));
                    }
                    Err(e) => notify(Err(e)),
                }
                let mut dirty = false;
                let mut cached = std::sync::Weak::new();
                for command in rx {
                    match command {
                        Command::Remember(card) => {
                            if let Some(preview) = &card.preview
                                && !cached.ptr_eq(&Arc::downgrade(&preview.image))
                            {
                                match super::proxy::save(&card.workspace, preview) {
                                    Ok(()) => cached = Arc::downgrade(&preview.image),
                                    Err(err) => tracing::warn!("Offline preview not saved: {err}"),
                                }
                            }
                            dirty |= history.remember(*card);
                        }
                        Command::Forget(workspace) => {
                            history.forget(&workspace);
                            dirty = true;
                        }
                        Command::Refresh => match history.refresh(&worker_token) {
                            Ok(changed) => {
                                dirty |= changed;
                                if !dirty {
                                    notify(Ok(history.cards()));
                                }
                            }
                            Err(e) => notify(Err(e)),
                        },
                        Command::Organize(action) => {
                            match history.organize(action, &worker_token) {
                                Ok(()) => dirty = true,
                                Err(e) => notify(Err(e)),
                            }
                        }
                        Command::Stop => break,
                    }
                    if dirty {
                        match history.save(&path) {
                            Ok(()) => {
                                dirty = false;
                                notify(Ok(history.cards()));
                            }
                            Err(e) => notify(Err(e)),
                        }
                    }
                }
            })?;
        Ok((WorkspaceWriter(tx, token), worker))
    }
}

enum Command {
    Refresh,
    Organize(super::WorkspaceAction),
    Remember(Box<WorkspaceCard>),
    Forget(Box<Workspace>),
    Stop,
}

#[derive(Clone)]
pub struct WorkspaceWriter(mpsc::Sender<Command>, crate::CancellationToken);

impl WorkspaceWriter {
    pub fn refresh(&self) {
        let _ = self.0.send(Command::Refresh);
    }
    pub fn organize(&self, action: super::WorkspaceAction) {
        let _ = self.0.send(Command::Organize(action));
    }
    pub fn remember(&self, card: WorkspaceCard) {
        let _ = self.0.send(Command::Remember(Box::new(card)));
    }
    pub fn forget(&self, workspace: Workspace) {
        let _ = self.0.send(Command::Forget(Box::new(workspace)));
    }
    pub fn stop(&self) {
        self.1.cancel();
        let _ = self.0.send(Command::Stop);
    }
}
