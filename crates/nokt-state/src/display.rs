//! Worker-owned monitor selection, profile persistence and temporary soft proof.
mod system;
use crate::{WorkflowError, default_config_dir};
use nokt_color::display::Monitor;
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
};

#[derive(Default, Clone, Serialize, Deserialize, PartialEq)]
pub enum Selection {
    #[default]
    System,
    Srgb,
    Custom(PathBuf),
}

pub enum Change {
    Screen(String),
    Monitor(Selection),
    Proof(Option<PathBuf>),
    Warning(bool),
}

#[derive(Default, Clone)]
struct Settings {
    screen: String,
    selection: Selection,
    proof: Option<PathBuf>,
    warning: bool,
}

pub struct Loaded {
    pub profile: Option<Arc<Monitor>>,
    pub selection: Selection,
    pub name: String,
    pub proof: String,
    pub warning: bool,
    pub notice: String,
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn read(path: &Path) -> Result<Vec<u8>, WorkflowError> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(16 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 16 * 1024 * 1024 {
        return Err(WorkflowError::Profile("ICC > 16 MiB".into()));
    }
    Ok(bytes)
}

fn save(path: &Path, selection: &Selection) -> Result<(), WorkflowError> {
    let dir = path
        .parent()
        .ok_or_else(|| WorkflowError::Profile("Missing settings directory".into()))?;
    std::fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    let json = serde_json::to_vec(selection).map_err(std::io::Error::other)?;
    tmp.write_all(&json)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

fn restore(path: &Path) -> Selection {
    std::fs::File::open(path)
        .ok()
        .and_then(|f| serde_json::from_reader(f.take(65536)).ok())
        .unwrap_or_default()
}

impl Settings {
    fn load(&self) -> Result<Loaded, WorkflowError> {
        let source = match &self.selection {
            Selection::System => system::load(&self.screen)?,
            Selection::Srgb => None,
            Selection::Custom(path) => Some((name(path), read(path)?)),
        };
        let proof = self.proof.as_deref().map(read).transpose()?;
        let profile = Monitor::compose(
            source.as_ref().map(|(_, b)| b.as_slice()),
            proof.as_deref(),
            self.warning,
        )
        .map_err(|e| WorkflowError::Profile(e.to_string()))?;
        Ok(Loaded {
            profile: profile.map(Arc::new),
            selection: self.selection.clone(),
            name: source.map(|(name, _)| name).unwrap_or_default(),
            proof: self.proof.as_deref().map(name).unwrap_or_default(),
            warning: self.warning,
            notice: String::new(),
        })
    }

    fn apply(&mut self, change: Change, path: &Path) -> Result<Loaded, WorkflowError> {
        let mut next = self.clone();
        let screen_change = matches!(change, Change::Screen(_));
        match change {
            Change::Screen(screen) => next.screen = screen,
            Change::Monitor(mode) => next.selection = mode,
            Change::Proof(proof) => {
                next.proof = proof;
                next.warning = false;
            }
            Change::Warning(value) => next.warning = value && next.proof.is_some(),
        }
        let loaded = match next.load() {
            Ok(loaded) => loaded,
            Err(error) if screen_change => {
                // Do not carry a previous monitor's transform onto another screen.
                next.selection = Selection::Srgb;
                next.proof = None;
                next.warning = false;
                let mut fallback = next.load()?;
                if self.selection == Selection::System {
                    next.selection = Selection::System;
                    fallback.selection = Selection::System;
                }
                fallback.notice = format!("sRGB · {error}");
                fallback
            }
            Err(error) => return Err(error),
        };
        if !screen_change && self.selection != next.selection {
            save(path, &next.selection)?;
        }
        *self = next;
        Ok(loaded)
    }
}

pub fn start(
    deliver: impl Fn(Result<Loaded, WorkflowError>) + Send + 'static,
) -> std::io::Result<mpsc::Sender<Change>> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("nokt-monitor".into())
        .spawn(move || {
            let path = default_config_dir().join("monitor.json");
            let mut settings = Settings {
                selection: restore(&path),
                ..Default::default()
            };
            for change in rx {
                deliver(settings.apply(change, &path));
            }
        })?;
    Ok(tx)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_selection_does_not_replace_working_profile() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = tempfile::tempdir()?;
        let config = dir.path().join("monitor.json");
        let file = dir.path().join("p3.icc");
        std::fs::write(&file, nokt_color::display::display_p3_icc()?)?;
        let mut settings = Settings::default();
        let loaded = settings.apply(Change::Monitor(Selection::Custom(file.clone())), &config)?;
        assert!(loaded.profile.is_some());
        assert!(
            settings
                .apply(
                    Change::Monitor(Selection::Custom(dir.path().join("missing"))),
                    &config
                )
                .is_err()
        );
        assert!(restore(&config) == Selection::Custom(file));
        assert!(
            settings
                .apply(Change::Monitor(Selection::Srgb), &config)?
                .profile
                .is_none()
        );
        Ok(())
    }
}
