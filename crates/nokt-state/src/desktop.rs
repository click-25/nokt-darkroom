//! Machine-local UI preferences. Only the worker touches the configuration file.
use crate::default_config_dir;
use nokt_types::UiLocale;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub dark: bool,
    pub locale: UiLocale,
    pub normal: Option<Placement>,
    pub maximized: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            dark: true,
            locale: UiLocale::default(),
            normal: None,
            maximized: false,
        }
    }
}

/// Desktop positions are physical pixels. Inner dimensions are logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placement {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct Screen {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
}

impl Placement {
    /// Keep the title bar accessible after unplugging a screen or changing DPI.
    pub fn fit(self, screens: &[Screen], fallback: Screen) -> Self {
        let target = screens.iter().find(|s| {
            (0..i64::from(s.width)).contains(&(i64::from(self.x) - i64::from(s.x)))
                && (0..i64::from(s.height)).contains(&(i64::from(self.y) - i64::from(s.y)))
        });
        let screen = target.copied().unwrap_or(fallback);
        let fit_axis = |pos: i32, start: i32, size: u32, available: u32, min: u32| {
            let limit = (f64::from(available) / screen.scale).floor() as u32;
            let size = size.clamp(min, limit.max(min));
            let room = available.saturating_sub((f64::from(size) * screen.scale).round() as u32);
            let offset = if target.is_some() {
                pos.saturating_sub(start).clamp(0, room as i32)
            } else {
                (room / 2) as i32
            };
            (start.saturating_add(offset), size)
        };
        let (x, width) = fit_axis(self.x, screen.x, self.width, screen.width, 960);
        let (y, height) = fit_axis(self.y, screen.y, self.height, screen.height, 640);
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

fn load(path: &Path) -> io::Result<Preferences> {
    match fs::File::open(path) {
        Ok(file) => Ok(serde_json::from_reader(file.take(16 * 1024))?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Preferences::default()),
        Err(e) => Err(e),
    }
}

fn save(path: &Path, prefs: Preferences) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing settings directory"))?;
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(&serde_json::to_vec(&prefs)?)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

pub struct Store {
    initial: mpsc::Receiver<Preferences>,
    changes: mpsc::Sender<Preferences>,
    worker: thread::JoinHandle<()>,
}

impl Store {
    pub fn start() -> io::Result<Self> {
        Self::start_at(default_config_dir().join("desktop.json"))
    }

    fn start_at(path: PathBuf) -> io::Result<Self> {
        let (ready, initial) = mpsc::channel();
        let (changes, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("nokt-desktop".into())
            .spawn(move || {
                let prefs = load(&path).unwrap_or_else(|err| {
                    tracing::warn!(%err, "Could not load desktop preferences");
                    Preferences::default()
                });
                let _ = ready.send(prefs);
                while let Ok(mut latest) = rx.recv() {
                    // Coalesce drag/resize updates. Disconnect flushes the final value immediately.
                    while let Ok(next) = rx.recv_timeout(Duration::from_millis(350)) {
                        latest = next;
                    }
                    if let Err(err) = save(&path, latest) {
                        tracing::warn!(%err, "Could not save desktop preferences");
                    }
                }
            })?;
        Ok(Self {
            initial,
            changes,
            worker,
        })
    }

    pub fn try_load(&self) -> Option<Preferences> {
        self.initial.try_recv().ok()
    }

    pub fn update(&self, prefs: Preferences) {
        let _ = self.changes.send(prefs);
    }

    pub fn finish(self) -> thread::Result<()> {
        drop(self.changes);
        self.worker.join()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRIMARY: Screen = Screen {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
        scale: 1.0,
    };

    #[test]
    fn disconnected_display_and_changed_scale_keep_title_visible() {
        let second = Screen {
            x: -2560,
            width: 2560,
            height: 1440,
            scale: 2.0,
            ..PRIMARY
        };
        let saved = Placement {
            x: -2300,
            y: 80,
            width: 1200,
            height: 800,
        };
        assert_eq!(
            saved.fit(&[PRIMARY, second], PRIMARY),
            Placement {
                x: -2400,
                y: 0,
                height: 720,
                ..saved
            }
        );
        assert_eq!(
            saved.fit(&[PRIMARY], PRIMARY),
            Placement {
                x: 360,
                y: 140,
                ..saved
            }
        );
        let tiny = Placement {
            x: 1700,
            y: 980,
            width: 1,
            height: 0,
        };
        assert_eq!(
            tiny.fit(&[PRIMARY], PRIMARY),
            Placement {
                x: 960,
                y: 440,
                width: 960,
                height: 640
            }
        );
    }

    #[test]
    fn closing_flushes_latest_preferences_and_recovers_from_invalid_json() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("desktop.json");
        fs::write(&path, b"{")?;
        let store = Store::start_at(path.clone())?;
        assert_eq!(
            store.initial.recv_timeout(Duration::from_secs(5)),
            Ok(Preferences::default())
        );
        let expected = Preferences {
            dark: false,
            locale: UiLocale::En,
            maximized: true,
            normal: Some(Placement {
                x: -1200,
                y: 40,
                width: 1000,
                height: 710,
            }),
        };
        store.update(Preferences::default());
        store.update(expected);
        store
            .finish()
            .map_err(|_| io::Error::other("desktop worker"))?;
        assert_eq!(load(&path)?, expected);
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        Ok(())
    }
}
