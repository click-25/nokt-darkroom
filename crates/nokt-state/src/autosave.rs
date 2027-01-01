use super::*;
use std::{io, path::PathBuf, sync::mpsc, thread};
#[derive(Debug)]
pub(super) struct Writer(mpsc::Sender<SaveRequest>);

#[derive(Debug)]
struct SaveRequest {
    path: PathBuf,
    location: Option<LocalSidecar>,
    params: SidecarFile,
    manual: bool,
}

impl SaveRequest {
    fn write(&self) -> Result<PathBuf, RawError> {
        match &self.location {
            Some(location) => location.write(&self.params),
            None => write_sidecar_atomic(&self.path, &self.params),
        }
    }
}

impl AppState {
    /// The caller joins after the event loop exits, so fsync never stalls pointer input.
    pub fn start_writer(
        &mut self,
        notify: impl Fn(Result<(), String>) + Send + 'static,
    ) -> io::Result<thread::JoinHandle<()>> {
        let (tx, rx) = mpsc::channel();
        self.writer = Some(Writer(tx));
        thread::Builder::new()
            .name("nokt-save".into())
            .spawn(move || {
                for request in rx {
                    match request.write() {
                        Ok(_) if request.manual => notify(Ok(())),
                        Ok(_) => {}
                        Err(e) => notify(Err(format!("{} · {e}", request.path.display()))),
                    }
                }
            })
    }
    pub fn stop_writer(&mut self) {
        self.writer = None;
    }
    pub(super) fn queue_save(&self, entry: &PhotoEntry, mut p: EditParams, manual: bool) {
        if let Some(writer) = &self.writer {
            p.pending_reference = entry.format.is_raw()
                && !self.linear_ready_ids.contains(&entry.id)
                && !self
                    .has_saved_sidecar
                    .get(&entry.id)
                    .copied()
                    .unwrap_or(false);
            if writer
                .0
                .send(SaveRequest {
                    path: entry.path.clone(),
                    location: self.local_edits.get(&entry.id).cloned(),
                    params: self.sidecar(entry.id, p),
                    manual,
                })
                .is_err()
            {
                tracing::error!("Sidecar worker stopped");
            }
        }
    }
    pub fn save_now(&self) {
        if let Some(e) = self.active_entry() {
            self.queue_save(e, self.active_history().current().clone(), true)
        }
    }
    pub(super) fn autosave(&self) {
        if let Some(e) = self.active_entry() {
            self.queue_save(e, self.active_history().current().clone(), false)
        }
    }
}
