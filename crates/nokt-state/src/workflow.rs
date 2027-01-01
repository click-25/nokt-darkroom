use super::*;

use nokt_types::OutputDepth;
use std::io;
use std::path::PathBuf;

impl AppState {
    pub fn set_framing(&mut self, crop: [f32; 4], geometry: nokt_types::Geometry) {
        self.apply_committed(|p| {
            p.crop = crop;
            p.geometry = geometry;
        })
    }
    pub fn set_crop(&mut self, c: [f32; 4]) {
        self.apply_committed(|p| p.crop = c)
    }
    pub fn request_original(&self) {
        if let Some(e) = self.active_entry().and_then(|e| self.decode_entry(e)) {
            self.decode_queue
                .request_calibrated(&e, self.live_params.calibration, false, true);
        }
    }
    pub fn toggle_target(&mut self, i: usize) {
        if i < self.entries.len() && Some(i) != self.active_index && !self.targets.remove(&i) {
            self.targets.insert(i);
        }
    }
    pub fn clear_targets(&mut self) {
        self.targets.clear();
    }
    pub fn target_count(&self) -> usize {
        self.targets.len()
    }
    pub fn export_settings(&self) -> &nokt_types::ExportSettingsFile {
        &self.export_settings
    }

    pub fn export_options(&self) -> &nokt_types::ExportOptions {
        &self.export_settings.last_options
    }

    pub fn set_export_settings(&mut self, file: nokt_types::ExportSettingsFile) {
        self.export_settings = file.sanitized();
    }

    pub fn set_export_options(&mut self, options: nokt_types::ExportOptions) {
        self.export_settings.last_options = options.sanitized();
    }

    pub fn save_export_preset(&mut self, name: String, options: nokt_types::ExportOptions) -> bool {
        let trimmed: String = name
            .trim()
            .chars()
            .take(nokt_types::EXPORT_PRESET_NAME_MAX_CHARS)
            .collect();
        if trimmed.is_empty() {
            return false;
        }
        let sanitized = options.sanitized();
        if let Some(existing) = self
            .export_settings
            .user_presets
            .iter_mut()
            .find(|p| p.name.eq_ignore_ascii_case(&trimmed))
        {
            existing.name = trimmed;
            existing.options = sanitized;
            return true;
        }
        let next_num = self.export_settings.user_presets.len() + 1;
        let mut id = format!("user_{next_num}");
        let mut suffix = next_num;
        while self.export_settings.user_presets.iter().any(|p| p.id == id) {
            suffix += 1;
            id = format!("user_{suffix}");
        }
        self.export_settings
            .user_presets
            .push(nokt_types::ExportPreset {
                id,
                name: trimmed,
                options: sanitized,
            });
        true
    }

    pub fn delete_export_preset(&mut self, id: &str) -> bool {
        let before = self.export_settings.user_presets.len();
        self.export_settings.user_presets.retain(|p| p.id != id);
        self.export_settings.user_presets.len() != before
    }

    pub fn apply_export_preset(&mut self, id: &str, zh: bool) -> bool {
        let found = builtin_export_presets(zh)
            .into_iter()
            .chain(self.export_settings.user_presets.iter().cloned())
            .find(|p| p.id == id);
        let Some(preset) = found else {
            return false;
        };
        self.export_settings.last_options = preset.options.sanitized();
        true
    }

    pub fn targeted(&self, i: usize) -> bool {
        self.targets.contains(&i)
    }

    /// Returns the last-used selective sync group selection for this session.
    #[must_use]
    pub const fn sync_groups(&self) -> nokt_types::SyncGroups {
        self.sync_groups
    }

    /// Updates the remembered selective sync group selection.
    pub fn set_sync_groups(&mut self, groups: nokt_types::SyncGroups) {
        self.sync_groups = groups;
    }

    /// Returns which sync groups are modified on the active photo's committed state.
    #[must_use]
    pub fn active_modified_sync_groups(&self) -> nokt_types::SyncGroups {
        nokt_types::SyncGroups::modified_in(self.active_history().current(), self.default_profile())
    }

    /// Returns which sync groups are modified in the copied clipboard grade (if any).
    #[must_use]
    pub fn copied_modified_sync_groups(&self) -> nokt_types::SyncGroups {
        self.copied_grade
            .as_ref()
            .map_or_else(nokt_types::SyncGroups::none, |p| {
                nokt_types::SyncGroups::modified_in(p, p.profile)
            })
    }

    /// Returns the groups captured when [`Self::copy_grade`] or [`Self::copy_grade_with_groups`] ran.
    #[must_use]
    pub const fn copied_groups(&self) -> nokt_types::SyncGroups {
        self.copied_groups
    }

    /// Copies the active photo's committed global grade into the in-memory clipboard.
    pub fn copy_grade(&mut self) -> bool {
        self.copy_grade_with_groups(nokt_types::SyncGroups::default_grade())
    }

    /// Copies the active photo's committed parameters together with the chosen `groups`.
    pub fn copy_grade_with_groups(&mut self, groups: nokt_types::SyncGroups) -> bool {
        if !groups.any() {
            return false;
        }
        let source = self.active_history().current().clone();
        self.copied_grade = Some(source);
        self.copied_groups = groups;
        self.sync_groups = groups;
        true
    }

    /// Returns `true` when a grade has been copied into the in-memory clipboard.
    #[must_use]
    pub const fn has_copied_grade(&self) -> bool {
        self.copied_grade.is_some()
    }

    /// Returns the `lut_path` inside the copied grade if present (for background preloading).
    #[must_use]
    pub fn copied_grade_lut_path(&self) -> Option<&str> {
        self.copied_grade
            .as_ref()
            .and_then(|p| p.lut_path.as_deref())
    }

    /// Pastes the copied grade onto the active photo using the groups captured on copy.
    pub fn paste_grade(&mut self) -> bool {
        self.paste_grade_with_groups(self.copied_groups)
    }

    /// Pastes only the selected `groups` from the copied grade onto the active photo.
    pub fn paste_grade_with_groups(&mut self, groups: nokt_types::SyncGroups) -> bool {
        if !groups.any() {
            return false;
        }
        let Some(source) = self.copied_grade.clone() else {
            return false;
        };
        let target = self.active_history().current();
        let next = nokt_types::apply_sync_groups(&source, target, groups);
        if next.approx_eq(target, 1e-5) {
            return false;
        }
        self.sync_groups = groups;
        self.clear_active_preset();
        self.apply_committed(|p| *p = next);
        if groups.masks {
            self.sync_next_mask_id();
            self.clamp_active_mask_selection();
        }
        true
    }

    pub fn batch(&self) -> Batch {
        self.batch_with_groups(nokt_types::SyncGroups::default_grade())
    }

    pub fn batch_with_groups(&self, groups: nokt_types::SyncGroups) -> Batch {
        Batch {
            offline: self.offline,
            locations: self
                .targets
                .iter()
                .filter_map(|&i| {
                    let e = self.entries.get(i)?;
                    Some((e.id, self.local_edits.get(&e.id)?.clone()))
                })
                .collect(),
            source_id: self.active_entry().map(|e| e.id),
            source: self.active_history().current().clone(),
            groups,
            entries: self
                .targets
                .iter()
                .filter_map(|&i| self.entries.get(i).cloned())
                .collect(),
        }
    }

    pub fn apply_batch(&mut self, prepared: Prepared) -> usize {
        if !prepared.groups.any()
            || prepared.source_id != self.active_entry().map(|e| e.id)
            || !prepared.items.iter().map(|(e, _)| e.id).eq(self
                .targets
                .iter()
                .filter_map(|&i| self.entries.get(i).map(|e| e.id)))
        {
            return 0;
        }
        self.sync_groups = prepared.groups;
        let mut count = 0;
        for (entry, file) in prepared.items {
            let initial = file.params;
            self.library.entry(entry.id).or_insert(file.library);
            if self.active_entry().is_some_and(|e| e.id == entry.id) {
                continue;
            }
            self.has_saved_sidecar
                .entry(entry.id)
                .or_insert(!initial.pending_reference);
            let hist = self
                .histories
                .entry(entry.id)
                .or_insert_with(|| EditHistory::new(initial));
            let next =
                nokt_types::apply_sync_groups(&prepared.source, hist.current(), prepared.groups);
            if hist.commit(next.clone()) {
                self.ai_note_params_changed(entry.id, false);
                self.queue_save(&entry, next, false);
                count += 1;
            }
        }
        self.clear_targets();
        if count > 0 {
            self.refresh_grade_groups();
        }
        count
    }
}

mod export_decode;
mod export_destination;
mod export_encoder;
mod export_pipeline;
mod export_queue;
mod export_settings;
pub use export_queue::*;
pub use export_settings::*;
#[cfg(test)]
mod tests;

use export_destination::Originals;
use export_encoder::write_encoded_output;

pub(super) fn global_grade(source: &EditParams, target: &EditParams) -> EditParams {
    nokt_types::apply_sync_groups(source, target, nokt_types::SyncGroups::default_grade())
}
pub struct Batch {
    offline: bool,
    locations: HashMap<PhotoId, LocalSidecar>,
    source_id: Option<PhotoId>,
    source: EditParams,
    groups: nokt_types::SyncGroups,
    entries: Vec<PhotoEntry>,
}
pub struct Prepared {
    source_id: Option<PhotoId>,
    source: EditParams,
    groups: nokt_types::SyncGroups,
    items: Vec<(PhotoEntry, SidecarFile)>,
}
impl Batch {
    pub fn prepare(self, token: &CancellationToken) -> Result<Prepared, WorkflowError> {
        let mut items = vec![];
        for e in self.entries {
            check(token)?;
            let saved = match self.locations.get(&e.id) {
                Some(location) if self.offline => location.read_local()?,
                Some(location) => location.read(&e.path)?,
                None if self.offline => return Err(WorkflowError::Unavailable(e.file_name)),
                None => read_sidecar(&e.path)?,
            };
            let p = match saved {
                Some(f) => {
                    items.push((e, f));
                    continue;
                }
                None if e.format.is_raw() => EditParams {
                    calibration: CameraCalibration::Reconstruct,
                    profile: RawProfile::Camera,
                    pending_reference: true,
                    ..Default::default()
                },
                None => EditParams::neutral(),
            };
            items.push((e, SidecarFile::new(p)));
        }
        check(token)?;
        Ok(Prepared {
            source_id: self.source_id,
            source: self.source,
            groups: self.groups,
            items,
        })
    }
}

#[derive(Debug, Error)]
pub enum WorkflowError {
    #[error("{0}")]
    Raw(#[from] RawError),
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("{0}")]
    Image(#[from] image::ImageError),
    #[error("Decode timeout")]
    Timeout,
    #[error("Unavailable: {0}")]
    Unavailable(String),
    #[error("Cancelled")]
    Cancelled,
    #[error("TIFF: {0}")]
    Tiff(#[from] tiff::TiffError),
    #[error("ICC: {0}")]
    Profile(String),
    #[error("GPU: {0}")]
    Render(String),
    #[error("JPG / PNG / TIFF / WebP / HEIC / AVIF / JPEG XL")]
    Format,
    #[error("Source photo is read-only and cannot be overwritten")]
    SourceProtected,
    #[error("Cannot read EXIF. Choose Strip EXIF to export without it. {0}")]
    Metadata(#[source] RawError),
    #[error("Invalid render size")]
    Size,
}
fn check(t: &CancellationToken) -> Result<(), WorkflowError> {
    if t.is_cancelled() {
        Err(WorkflowError::Cancelled)
    } else {
        Ok(())
    }
}
// Kept as crate-internal alias for existing tests in `workflow/tests.rs`.
#[cfg(test)]
fn icc(depth: OutputDepth) -> Result<Vec<u8>, WorkflowError> {
    export_encoder::icc_profile_bytes(depth)
}
/// Called only by the background file loader. Cap input before parsing.
pub fn load_monitor(path: &Path) -> Result<nokt_color::display::Monitor, WorkflowError> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(16 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 16 * 1024 * 1024 {
        return Err(WorkflowError::Profile("ICC > 16 MiB".into()));
    }
    nokt_color::display::Monitor::parse(&bytes).map_err(|e| WorkflowError::Profile(e.to_string()))
}
pub struct ExportJob {
    originals: Arc<Originals>,
    decoder_slot: Arc<std::sync::Mutex<()>>,
    expected_card_photo: Option<LocalSidecar>,
    registry: Arc<DecoderRegistry>,
    lut: Option<Arc<CubeLut>>,
    path: PathBuf,
    params: EditParams,
}
impl ExportJob {
    pub fn lut(&self) -> Option<Arc<CubeLut>> {
        self.lut.clone()
    }

    pub fn suggested_name(&self, ext: &str) -> String {
        format!(
            "{}-Nokt.{ext}",
            self.path.file_stem().unwrap_or_default().to_string_lossy()
        )
    }

    pub fn run(
        self,
        dest: PathBuf,
        t: &CancellationToken,
        requested: OutputDepth,
        render: impl FnOnce(&LinearImageF16, &EditParams, OutputDepth) -> Result<Vec<u8>, WorkflowError>,
    ) -> Result<PathBuf, WorkflowError> {
        let mut dest = dest;
        if dest.extension().is_none() {
            dest.set_extension(if requested.is_16bit() { "tif" } else { "jpg" });
        }
        let ext = dest
            .extension()
            .and_then(|e| e.to_str())
            .ok_or(WorkflowError::Format)?;
        let fmt = nokt_types::ExportFormat::from_extension(ext).ok_or(WorkflowError::Format)?;
        let depth = match (fmt, requested) {
            (
                nokt_types::ExportFormat::Tiff,
                d @ (OutputDepth::Linear16 | OutputDepth::DisplayP3_16),
            ) => d,
            (nokt_types::ExportFormat::Tiff, _) => OutputDepth::Srgb16,
            (
                nokt_types::ExportFormat::Png,
                d @ (OutputDepth::Display8
                | OutputDepth::DisplayP3_8
                | OutputDepth::Srgb16
                | OutputDepth::DisplayP3_16),
            ) => d,
            (_, d @ (OutputDepth::Display8 | OutputDepth::DisplayP3_8)) => d,
            _ => return Err(WorkflowError::Format),
        };
        let options = export_pipeline::options_from_legacy_depth_ext(depth, ext);
        self.run_with_options(dest, t, &options, render)
    }

    pub fn run_with_options(
        self,
        mut dest: PathBuf,
        t: &CancellationToken,
        options: &nokt_types::ExportOptions,
        render: impl FnOnce(&LinearImageF16, &EditParams, OutputDepth) -> Result<Vec<u8>, WorkflowError>,
    ) -> Result<PathBuf, WorkflowError> {
        check(t)?;
        let mut opts = options.clone().sanitized();
        if dest.extension().is_none() {
            dest.set_extension(opts.format.extension());
        } else {
            let ext = dest
                .extension()
                .and_then(|e| e.to_str())
                .ok_or(WorkflowError::Format)?;
            let chosen =
                nokt_types::ExportFormat::from_extension(ext).ok_or(WorkflowError::Format)?;
            if chosen != opts.format {
                opts.format = chosen;
                opts = opts.sanitized();
            }
        }
        let target = self.originals.target(dest.clone(), opts.conflict)?;
        if dest.try_exists()? && opts.conflict != nokt_types::ExportConflictPolicy::Overwrite {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists).into());
        }
        let depth = opts.output_depth();
        let decoded = self.decode_with_exif(
            t,
            None,
            std::time::Duration::from_secs(120),
            export_decode::ExifMode::single(&opts),
        )?;
        check(t)?;
        let bytes = render(&decoded.input, &decoded.params, depth)?;
        check(t)?;
        let dimensions = decoded.input.dimensions;
        drop(decoded.input);
        write_encoded_output(
            target,
            &opts,
            depth,
            dimensions,
            &decoded.params,
            bytes,
            decoded.exif.as_ref(),
            t,
        )
    }
}
