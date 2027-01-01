use super::*;
use std::{io, path::PathBuf, sync::mpsc, thread};
impl AppState {
    /// Serialize reads and discard queued selections superseded during I/O.
    pub fn start_metadata(
        &mut self,
        notify: impl Fn(i32, String) + Send + 'static,
    ) -> io::Result<()> {
        let (tx, rx) = mpsc::channel::<(i32, PathBuf)>();
        thread::Builder::new()
            .name("nokt-exif".into())
            .spawn(move || {
                while let Ok(first) = rx.recv() {
                    let (generation, path) = rx.try_iter().last().unwrap_or(first);
                    notify(
                        generation,
                        exif_lines(&path).unwrap_or_else(|e| e.to_string()),
                    );
                }
            })?;
        self.metadata = Some(tx);
        Ok(())
    }
    pub fn request_metadata(&self, path: PathBuf, generation: i32) {
        let path = if self.offline {
            let Some(entry) = self
                .active_entry()
                .filter(|e| e.path == path)
                .and_then(|e| self.decode_entry(e))
            else {
                return;
            };
            entry.path
        } else {
            path
        };
        if let Some(tx) = &self.metadata {
            let _ = tx.send((generation, path));
        }
    }
}
pub fn exif_lines(path: &Path) -> Result<String, StateError> {
    Ok(format_lines(nokt_raw::read_exif_metadata(path)?))
}

pub(super) fn format_lines(m: nokt_types::PhotoMetadata) -> String {
    let mut lines = vec![];
    for s in [m.camera_make, m.camera_model, m.lens_model, m.captured_at]
        .into_iter()
        .flatten()
    {
        lines.push(s)
    }
    let mut shot = vec![];
    if let Some(v) = m.focal_length_mm {
        shot.push(format!("{v} mm"))
    }
    if let Some(v) = m.aperture_f_number {
        shot.push(format!("ƒ/{v}"))
    }
    if let Some(v) = m.exposure_time_sec {
        shot.push(if v > 0. && v < 1. {
            format!("1/{:.0} s", 1. / v)
        } else {
            format!("{v} s")
        })
    }
    if let Some(v) = m.iso {
        shot.push(format!("ISO {v}"))
    }
    if !shot.is_empty() {
        lines.push(shot.join("   "))
    }
    lines.join("\n")
}
