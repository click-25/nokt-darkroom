mod offline;
use super::*;

use std::path::PathBuf;

/// Load sidecars on the cancellable scan worker, before publishing the folder.
pub struct Folder {
    pub scan: scanner::ScanOutcome,
    proxy: Option<workspaces::OfflinePreview>,
    files: HashMap<PhotoId, SidecarFile>,
    pub(super) local_edits: HashMap<PhotoId, LocalSidecar>,
    pub(super) sources: HashMap<PhotoId, culling::SourceStamp>,
    pub(super) shots: ShotIndex,
    pub(super) unavailable: HashMap<PhotoId, String>,
    luts: HashMap<String, Arc<CubeLut>>,
}
pub fn scan_folder(path: &Path, t: &CancellationToken) -> Option<Result<Folder, StateError>> {
    let mut folder = scan_folder_for_browser(path, t)?;
    if let Ok(folder) = &mut folder {
        folder.shots = ShotIndex::read(&folder.scan.entries, t)?;
    }
    Some(folder)
}

/// Returns the initial contact sheet before the optional EXIF index is ready.
pub fn scan_folder_for_browser(
    path: &Path,
    t: &CancellationToken,
) -> Option<Result<Folder, StateError>> {
    let scan = match scan_cancellable(path, t)? {
        Ok(s) => s,
        Err(e) => return Some(Err(e)),
    };
    prepare_folder(scan, t, path.is_file())
}
pub(super) fn prepare_folder(
    scan: ScanOutcome,
    t: &CancellationToken,
    strict: bool,
) -> Option<Result<Folder, StateError>> {
    let media = scan
        .entries
        .first()
        .and_then(|entry| entry.path.ancestors().find_map(nokt_raw::media::identify));
    let mut scan = scan;
    let mut unavailable = HashMap::new();
    let mut files = HashMap::new();
    let mut local_edits = HashMap::new();
    let mut sources = HashMap::new();
    for entry in &scan.entries {
        if t.is_cancelled() {
            return None;
        }
        if let Ok(stamp) = culling::SourceStamp::read(&entry.path) {
            sources.insert(entry.id, stamp);
        }
        let location = match media.as_ref().filter(|m| entry.path.starts_with(&m.root)) {
            Some(m) => LocalSidecar::on_card(&entry.path, m),
            None => LocalSidecar::locate(&entry.path),
        };
        let loaded = location.and_then(|location| {
            let file = location.read(&entry.path)?;
            local_edits.insert(entry.id, location);
            Ok(file)
        });
        match loaded {
            Ok(Some(f)) => {
                files.insert(entry.id, f);
            }
            Ok(None) => {}
            Err(e) => {
                if strict
                    && scan
                        .entries
                        .get(scan.initial_index)
                        .is_some_and(|p| p.id == entry.id)
                {
                    return Some(Err(e.into()));
                }
                unavailable.insert(entry.id, format!("{} · {e}", entry.file_name));
            }
        }
    }
    if !strict && !unavailable.is_empty() {
        if let Some(i) = scan
            .entries
            .iter()
            .position(|e| !unavailable.contains_key(&e.id))
        {
            scan.initial_index = i;
        } else if let Some(msg) = unavailable.values().next() {
            return Some(Err(StateError::UnreadableSidecar(msg.clone())));
        }
    }
    let luts = load_folder_luts(&files, t)?;
    Some(Ok(Folder {
        scan,
        proxy: None,
        sources,
        shots: ShotIndex::default(),
        files,
        local_edits,
        unavailable,
        luts,
    }))
}
fn load_folder_luts(
    files: &HashMap<PhotoId, SidecarFile>,
    t: &CancellationToken,
) -> Option<HashMap<String, Arc<CubeLut>>> {
    let mut luts = HashMap::new();
    for file in files.values() {
        let paths = file.params.lut_path.iter().chain(
            file.library
                .snapshots
                .iter()
                .filter_map(|snapshot| snapshot.params.lut_path.as_ref()),
        );
        for path in paths {
            if luts.contains_key(path) {
                continue;
            }
            if t.is_cancelled() {
                return None;
            }
            if let Ok(lut) = load_cube_lut(Path::new(path)) {
                luts.insert(path.clone(), Arc::new(lut));
            }
        }
    }
    Some(luts)
}

impl AppState {
    pub fn open_folder(&mut self, folder: Folder) -> Result<usize, StateError> {
        self.open_session(folder, None)
    }

    pub(super) fn open_session(
        &mut self,
        mut folder: Folder,
        card: Option<workspaces::CardSession>,
    ) -> Result<usize, StateError> {
        // Online edits must always re-render using the original once reconnected.
        if self.offline {
            self.preview_cache.clear();
            self.linear_ready_ids.clear();
        }
        // A card can be swapped while Nokt is running. Path-based IDs alone
        // cannot establish that a cached preview or history still belongs here.
        let mut replaced = false;
        for (id, previous) in &self.local_edits {
            if !folder
                .local_edits
                .get(id)
                .is_some_and(|next| next.same_destination(previous))
            {
                replaced |= folder.local_edits.contains_key(id);
                self.histories.remove(id);
                self.library.remove(id);
                self.has_saved_sidecar.remove(id);
                self.linear_ready_ids.remove(id);
                self.preview_cache.remove(id);
                self.thumbnail_cache.pop(id);
            }
        }
        if replaced {
            self.ai_on_workspace_changed(&HashSet::new());
        }
        self.local_edits = folder.local_edits;
        self.unavailable = folder.unavailable;
        self.lut_cache = std::mem::take(&mut folder.luts);
        for e in &folder.scan.entries {
            if self.histories.contains_key(&e.id) || self.unavailable.contains_key(&e.id) {
                continue;
            }
            if let Some(f) = folder.files.remove(&e.id) {
                self.library.insert(e.id, f.library);
                self.has_saved_sidecar
                    .insert(e.id, !f.params.pending_reference);
                self.histories.insert(e.id, EditHistory::new(f.params));
            } else {
                self.has_saved_sidecar.insert(e.id, false);
            }
        }
        let proxy = folder.proxy.zip(folder.scan.entries.first().map(|e| e.id));
        if let Some((preview, id)) = &proxy {
            self.preview_cache.insert(*id, preview.image.clone());
            self.linear_ready_ids.insert(*id);
        }
        let count =
            self.load_session_entries(folder.scan.entries, folder.scan.initial_index, card)?;
        if let Some((preview, id)) = proxy {
            self.offline = true;
            if let Some(k) = preview.image.as_shot_temperature_k {
                self.anchor_camera(id, k, preview.camera_match);
            }
        }
        self.culling.shots = folder.shots;
        self.culling.sources = folder.sources;
        Ok(count)
    }
    /// Merge only the disjoint tail, preserving active edits and outstanding saves.
    pub(super) fn append_camera_folder(&mut self, folder: Folder) {
        self.local_edits.extend(folder.local_edits);
        self.unavailable.extend(folder.unavailable);
        self.culling.sources.extend(folder.sources);
        self.lut_cache.extend(folder.luts);
        for entry in &folder.scan.entries {
            self.has_saved_sidecar.insert(entry.id, false);
        }
        for (id, file) in folder.files {
            self.library.insert(id, file.library);
            self.has_saved_sidecar
                .insert(id, !file.params.pending_reference);
            self.histories.insert(id, EditHistory::new(file.params));
        }
        self.entries.extend(folder.scan.entries);
    }

    pub(super) fn sidecar(&self, id: PhotoId, p: EditParams) -> SidecarFile {
        SidecarFile {
            library: self.library.get(&id).cloned().unwrap_or_default(),
            ..SidecarFile::new(p)
        }
    }
    pub fn marks(&self, id: PhotoId) -> (u8, bool, bool) {
        self.library
            .get(&id)
            .map_or((0, false, false), |m| (m.stars, m.favorite, m.rejected))
    }
    pub fn grid(&self) -> &[usize] {
        &self.grid
    }
    pub fn mark(&mut self, key: i32) {
        let Some(id) = self.active_entry().map(|e| e.id) else {
            return;
        };
        let m = self.library.entry(id).or_default();
        match key {
            0..=5 => m.stars = key as u8,
            6 => {
                m.favorite = !m.favorite;
                if m.favorite {
                    m.rejected = false
                }
            }
            7 => {
                m.rejected = !m.rejected;
                if m.rejected {
                    m.favorite = false
                }
            }
            _ => return,
        }
        self.prioritize_photo(id);
        self.refresh_filtered_grid();
        self.autosave()
    }
    pub fn snapshots(&self) -> &[nokt_types::PhotoSnapshot] {
        self.active_entry()
            .and_then(|e| self.library.get(&e.id))
            .map_or(&[], |l| &l.snapshots)
    }

    /// Creates a new snapshot on the active photo with an optional custom display name.
    pub fn create_snapshot(&mut self, name: impl AsRef<str>) -> Option<usize> {
        let id = self.active_entry().map(|e| e.id)?;
        let snaps = &mut self.library.entry(id).or_default().snapshots;
        snaps.push(nokt_types::PhotoSnapshot::named(
            name.as_ref(),
            self.live_params.clone(),
        ));
        let index = snaps.len() - 1;
        self.autosave();
        Some(index)
    }

    /// Updates a snapshot's custom display name and persists to sidecar.
    pub fn rename_snapshot(&mut self, index: usize, name: impl AsRef<str>) -> bool {
        let Some(id) = self.active_entry().map(|e| e.id) else {
            return false;
        };
        let Some(snap) = self
            .library
            .get_mut(&id)
            .and_then(|lib| lib.snapshots.get_mut(index))
        else {
            return false;
        };
        let cleaned = nokt_types::sanitize_snapshot_name(name.as_ref());
        if snap.name == cleaned {
            return false;
        }
        snap.name = cleaned;
        self.autosave();
        true
    }

    /// Restores a saved snapshot onto the active photo as a single undoable step.
    pub fn restore_snapshot(&mut self, index: usize) -> bool {
        let Some(id) = self.active_entry().map(|e| e.id) else {
            return false;
        };
        let Some(params) = self
            .library
            .get(&id)
            .and_then(|lib| lib.snapshots.get(index))
            .map(|snap| snap.params.clone())
        else {
            return false;
        };
        self.clear_active_preset();
        self.apply_committed(|current| *current = params);
        self.sync_next_mask_id();
        true
    }

    /// Deletes a saved snapshot by index and persists to sidecar.
    pub fn delete_snapshot(&mut self, index: usize) -> bool {
        let Some(id) = self.active_entry().map(|e| e.id) else {
            return false;
        };
        let Some(lib) = self.library.get_mut(&id) else {
            return false;
        };
        if index >= lib.snapshots.len() {
            return false;
        }
        lib.snapshots.remove(index);
        self.autosave();
        true
    }

    pub fn snapshot(&mut self, index: i32, delete: bool) {
        if index < 0 {
            let _ = self.create_snapshot("");
        } else if delete {
            let _ = self.delete_snapshot(index as usize);
        } else {
            let _ = self.restore_snapshot(index as usize);
        }
    }
    pub fn seek(&mut self, index: usize) {
        self.clear_active_preset();
        self.active_history_mut().seek(index);
        self.live_params = self.active_history().current().clone();
        if let Some(photo_id) = self.active_entry().map(|entry| entry.id) {
            self.ai_note_params_changed(photo_id, true);
        }
        self.clamp_active_mask_selection();
        self.sync_next_mask_id();
        self.refresh_grade_section();
        self.autosave()
    }
    pub fn apply_preset(&mut self, preset: &Preset) {
        self.clear_active_preset();
        self.apply_committed(|p| *p = workflow::global_grade(&preset.grade, p))
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Preset {
    schema_version: u32,
    grade: EditParams,
}
impl Preset {
    pub fn lut_path(&self) -> Option<&str> {
        self.grade.lut_path.as_deref()
    }

    pub fn new(p: &EditParams) -> Self {
        Self {
            schema_version: 1,
            grade: workflow::global_grade(p, &EditParams::neutral()),
        }
    }
    pub fn load(path: &Path) -> Result<Self, StateError> {
        let bytes = std::fs::read(path)?;
        let p: Self = serde_json::from_slice(&bytes).map_err(std::io::Error::other)?;
        if p.schema_version != 1 {
            return Err(std::io::Error::other("Unsupported preset version").into());
        }
        Ok(Self::new(&p.grade.clamped()))
    }
    pub fn save(&self, path: PathBuf) -> Result<(), StateError> {
        self.save_with_overwrite(path, false)
    }

    /// Saves a single-file preset, optionally replacing an existing file confirmed by a Save dialog.
    pub fn save_replacing(&self, path: PathBuf) -> Result<(), StateError> {
        self.save_with_overwrite(path, true)
    }

    fn save_with_overwrite(&self, mut path: PathBuf, overwrite: bool) -> Result<(), StateError> {
        use std::io::Write;
        if path.extension().is_none() {
            path.set_extension("json");
        }
        if !path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("json"))
            || path
                .to_string_lossy()
                .to_lowercase()
                .ends_with(".nokt.json")
        {
            return Err(std::io::Error::other("Use .json or .preset.json").into());
        }
        let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
        tmp.write_all(&serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?)?;
        tmp.as_file().sync_all()?;
        if overwrite {
            tmp.persist(path).map_err(|e| e.error)?;
        } else {
            tmp.persist_noclobber(path).map_err(|e| e.error)?;
        }
        Ok(())
    }
}
