use super::*;

impl AppState {
    /// Opens either a directory or a single photo file.
    pub fn open_path(&mut self, path: &Path) -> Result<usize, StateError> {
        let folder = scan_folder(path, &CancellationToken::new())
            .ok_or(std::io::ErrorKind::Interrupted)
            .map_err(std::io::Error::from)??;
        self.open_folder(folder)
    }

    /// Scans a directory without catalog import and queues background decode for the first photo.
    pub fn open_directory(&mut self, dir: &Path) -> Result<usize, StateError> {
        let entries = scan_directory(dir)?;
        let scan = ScanOutcome {
            entries,
            initial_index: 0,
            skipped_extensions: Vec::new(),
        };
        let mut folder = library::prepare_folder(scan, &CancellationToken::new(), false)
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::Interrupted))??;
        folder.shots = ShotIndex::read(&folder.scan.entries, &CancellationToken::new())
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::Interrupted))?;
        self.open_folder(folder)
    }

    /// Loads entries already scanned off the UI thread and selects `initial_index`.
    pub fn load_scanned_entries(
        &mut self,
        entries: Vec<PhotoEntry>,
        initial_index: usize,
    ) -> Result<usize, StateError> {
        self.load_session_entries(entries, initial_index, None)
    }

    pub(super) fn load_session_entries(
        &mut self,
        entries: Vec<PhotoEntry>,
        initial_index: usize,
        card: Option<workspaces::CardSession>,
    ) -> Result<usize, StateError> {
        self.workspace = None;
        self.offline = card.as_ref().is_some_and(|c| c.disconnected);
        self.card = card;
        let count = entries.len();
        let live_ids: HashSet<PhotoId> = entries.iter().map(|e| e.id).collect();
        self.targets.clear();
        self.clear_active_preset();
        self.entries = entries;
        self.unavailable.retain(|id, _| live_ids.contains(id));
        self.library.retain(|id, _| live_ids.contains(id));
        self.histories.retain(|id, _| live_ids.contains(id));
        self.has_saved_sidecar.retain(|id, _| live_ids.contains(id));
        self.linear_ready_ids.retain(|id| live_ids.contains(id));
        self.ai_on_workspace_changed(&live_ids);
        self.culling = Default::default();
        self.rebuild_grid();
        self.active_index = None;
        self.decode_queue.cancel_current();
        self.thumbnail_queue.cancel();

        if count > 0 {
            let clamped = initial_index.min(count - 1);
            let _ = self.select_index(clamped)?;
        }
        Ok(count)
    }

    /// Selects photo at `index`, loads its sidecar if present, and queues background decode
    /// whenever a full Stage-2 16-bit linear preview is not yet cached.
    pub fn select_index(&mut self, index: usize) -> Result<Option<&PhotoEntry>, StateError> {
        let Some(entry) = self.entries.get(index).cloned() else {
            return Ok(None);
        };

        if let Some(msg) = self.unavailable.get(&entry.id) {
            return Err(StateError::UnreadableSidecar(msg.clone()));
        }
        if self.active_index != Some(index) {
            self.clear_active_preset();
            self.ai_cancel_inflight_for_photo_switch();
        }
        let loaded_sidecar = if self.histories.contains_key(&entry.id)
            || self.has_saved_sidecar.contains_key(&entry.id)
        {
            None
        } else {
            read_sidecar(&entry.path)?
        };
        self.active_index = Some(index);
        self.prioritize_photo(entry.id);
        self.targets.remove(&index);
        let initial = match loaded_sidecar {
            Some(sidecar) => {
                self.library.insert(entry.id, sidecar.library);
                self.has_saved_sidecar
                    .insert(entry.id, !sidecar.params.pending_reference);
                sidecar.params
            }
            None => {
                self.has_saved_sidecar.entry(entry.id).or_insert(false);
                if entry.format.is_raw() {
                    EditParams {
                        calibration: CameraCalibration::Reconstruct,
                        profile: RawProfile::Camera,
                        ..EditParams::neutral()
                    }
                } else {
                    EditParams::neutral()
                }
            }
        };

        let history = self
            .histories
            .entry(entry.id)
            .or_insert_with(|| EditHistory::new(initial));
        self.live_params = history.current().clone();
        self.sync_next_mask_id();
        self.clamp_active_mask_selection();

        let has_full_linear = self.preview_cache.get(&entry.id).is_some()
            && self.linear_ready_ids.contains(&entry.id);
        if has_full_linear {
            self.decode_queue.cancel_current();
        } else {
            self.linear_ready_ids.remove(&entry.id);
            self.request_screen_preview(&entry);
        }

        Ok(self.entries.get(index))
    }

    pub(crate) fn request_screen_preview(&self, entry: &PhotoEntry) {
        if let Some(entry) = self.decode_entry(entry) {
            let fit = entry.format.is_raw() && self.live_params.camera_match.is_none();
            let _ = self.decode_queue.request_calibrated(
                &entry,
                self.live_params.calibration,
                fit,
                false,
            );
        } else if let Some(source) = self.offline_source(entry) {
            self.decode_queue
                .request_offline(entry, self.live_params.calibration, source);
        }
    }

    /// Advances selection to the next photo in the open folder.
    pub fn select_next(&mut self) -> Result<Option<&PhotoEntry>, StateError> {
        let Some(curr) = self.active_index else {
            return Ok(None);
        };
        if let Some(next) = (curr + 1..self.entries.len())
            .find(|&idx| !self.unavailable.contains_key(&self.entries[idx].id))
        {
            self.select_index(next)
        } else {
            Ok(self.entries.get(curr))
        }
    }

    /// Moves selection to the previous photo in the open folder.
    pub fn select_prev(&mut self) -> Result<Option<&PhotoEntry>, StateError> {
        let Some(curr) = self.active_index else {
            return Ok(None);
        };
        if let Some(prev) = (0..curr)
            .rev()
            .find(|&idx| !self.unavailable.contains_key(&self.entries[idx].id))
        {
            self.select_index(prev)
        } else {
            Ok(self.entries.get(curr))
        }
    }

    /// Synchronous local save for headless callers. The UI uses the writer queue.
    pub fn save_active_sidecar(&mut self) -> Result<Option<std::path::PathBuf>, StateError> {
        let Some(entry) = self.active_entry().cloned() else {
            return Ok(None);
        };
        let committed = self.active_history().current().clone();
        let sidecar = self.sidecar(entry.id, committed);
        let saved = match self.local_edits.get(&entry.id) {
            Some(location) => location.write(&sidecar)?,
            None => write_sidecar_atomic(&entry.path, &sidecar)?,
        };
        self.has_saved_sidecar.insert(entry.id, true);
        Ok(Some(saved))
    }

    /// Returns the index of the currently active photo in [`Self::entries`], if any.
    #[must_use]
    pub const fn active_index(&self) -> Option<usize> {
        self.active_index
    }

    /// Returns the currently selected disk photo entry, if any.
    #[must_use]
    pub fn active_entry(&self) -> Option<&PhotoEntry> {
        self.active_index.and_then(|idx| self.entries.get(idx))
    }

    /// Returns the cached screen preview for the active photo (instant 0ms switch on cache hit).
    pub fn active_cached_preview(&mut self) -> Option<Arc<LinearImageF16>> {
        let id = self.active_entry()?.id;
        self.preview_cache.get(&id)
    }

    /// Returns `true` if the active photo has its full Stage-2 16-bit linear preview ready.
    #[must_use]
    pub fn is_active_linear_ready(&self) -> bool {
        let Some(id) = self.active_entry().map(|e| e.id) else {
            return true;
        };
        self.preview_cache.peek(&id).is_some() && self.linear_ready_ids.contains(&id)
    }

    /// Returns all discovered photos in the currently open folder.
    #[must_use]
    pub fn entries(&self) -> &[PhotoEntry] {
        &self.entries
    }

    /// Returns a cached upright thumbnail for `photo_id` if already decoded.
    pub fn cached_thumbnail(&mut self, photo_id: &PhotoId) -> Option<Arc<ThumbnailRgba8>> {
        self.thumbnail_cache.get(photo_id).cloned()
    }

    /// Queues background thumbnail extraction for the given visible `indices` (skipping cached ones).
    pub fn request_thumbnails_for_indices(&mut self, indices: &[usize]) {
        let mut missing = Vec::new();
        for &idx in indices {
            if let Some(entry) = self.entries.get(idx)
                && self.thumbnail_cache.peek(&entry.id).is_none()
            {
                if let Some(input) = self.decode_entry(entry) {
                    missing.push((input, None));
                } else if let Some(source) = self.offline_source(entry) {
                    missing.push((entry.clone(), Some(source)));
                }
            }
        }
        self.thumbnail_queue.replace_sources(missing);
    }

    /// Polls completed background thumbnails into the bounded LRU cache and returns newly ready items.
    pub fn poll_thumbnail_events(&mut self) -> Vec<ThumbnailEvent> {
        let events = self.thumbnail_queue.drain_events();
        for ev in &events {
            self.thumbnail_cache
                .put(ev.photo_id, Arc::clone(&ev.thumbnail));
        }
        events
    }

    /// Polls and ingests latest completed background decode events into the screen-preview LRU cache.
    ///
    /// Guarantees that a late Stage-1 `EmbeddedPreviewReady` event can NEVER downgrade an already
    /// decoded Stage-2 `ScreenLinearReady` 16-bit HDR image.
    pub fn poll_decode_events(&mut self) -> Vec<DecodeEvent> {
        let events = self.decode_queue.drain_latest_events();
        let mut filtered = Vec::with_capacity(events.len());
        for ev in events {
            match &ev {
                DecodeEvent::EmbeddedPreviewReady {
                    photo_id, image, ..
                } => {
                    if self.linear_ready_ids.contains(photo_id)
                        && self.preview_cache.get(photo_id).is_some()
                    {
                        continue;
                    }
                    self.preview_cache.insert(*photo_id, Arc::clone(image));
                    filtered.push(ev);
                }
                DecodeEvent::ScreenLinearReady {
                    photo_id,
                    image,
                    camera_match,
                    ..
                } => {
                    if image.dimensions.width.max(image.dimensions.height)
                        <= DEFAULT_PREVIEW_MAX_EDGE
                    {
                        self.preview_cache.insert(*photo_id, Arc::clone(image));
                    }
                    self.linear_ready_ids.insert(*photo_id);
                    if let Some(as_shot_k) = image.as_shot_temperature_k {
                        self.anchor_camera(*photo_id, as_shot_k, *camera_match);
                    }
                    filtered.push(ev);
                }
                DecodeEvent::Failed { .. } => {
                    filtered.push(ev);
                }
            }
        }
        for ev in &filtered {
            match ev {
                DecodeEvent::ScreenLinearReady { photo_id, .. } => {
                    self.ai_handle_source_ready(*photo_id);
                }
                DecodeEvent::Failed {
                    photo_id, error, ..
                } => {
                    self.ai_handle_source_failed(*photo_id, error);
                }
                DecodeEvent::EmbeddedPreviewReady { .. } => {}
            }
        }
        filtered
    }

    pub(super) fn anchor_camera(
        &mut self,
        photo_id: PhotoId,
        as_shot_k: f32,
        camera_match: Option<nokt_types::CameraMatch>,
    ) {
        let saved = self
            .has_saved_sidecar
            .get(&photo_id)
            .copied()
            .unwrap_or(false);
        // Metadata may arrive after profile selection or a live drag. Rebase
        // all snapshots in place, without adding a history step or losing edits.
        let anchor = |p: &mut EditParams| anchor_params(p, saved, as_shot_k, camera_match);
        if let Some(hist) = self.histories.get_mut(&photo_id) {
            hist.update_camera_metadata(anchor);
            if let Some(lib) = self.library.get_mut(&photo_id) {
                lib.snapshots
                    .iter_mut()
                    .for_each(|snap| anchor(&mut snap.params));
            }
        }
        if let Some(session) = self.active_preset.as_mut()
            && session.photo_id == Some(photo_id)
        {
            anchor(&mut session.base_params);
            anchor(&mut session.target_params);
        }
        if self.active_entry().is_some_and(|e| e.id == photo_id) {
            anchor(&mut self.live_params);
            self.refresh_grade_section();
        }
        self.ai_note_params_changed(photo_id, false);
    }
}

pub(super) fn anchor_params(
    p: &mut EditParams,
    saved: bool,
    as_shot_k: f32,
    camera_match: Option<nokt_types::CameraMatch>,
) {
    let reference = EditParams::neutral_with_as_shot(as_shot_k)
        .clamped()
        .reference_temperature;

    if !saved {
        p.pending_reference = false;
        if p.temperature == p.reference_temperature {
            p.temperature = reference;
        }
        p.reference_temperature = reference;
    }
    p.camera_match = p.camera_match.or(camera_match);
    if p.profile == RawProfile::Camera && p.camera_match.is_none() {
        p.profile = RawProfile::Natural;
    }
}
