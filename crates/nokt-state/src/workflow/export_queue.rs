use super::export_decode::ExifMode;
use super::export_destination::{DestResolution, resolve_single_destination};
use super::export_pipeline::{options_from_legacy_depth_ext, run_pipelined};
use super::*;
use nokt_types::{ExportOptions, OutputDepth};
use std::time::Duration;

#[derive(Clone, Copy)]
pub enum ExportScope {
    Current,
    Targets,
    Visible,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportStage {
    Decode,
    Render,
    Write,
}

pub struct ExportQueue {
    jobs: Vec<(String, Result<ExportJob, WorkflowError>)>,
    batch: bool,
}

#[derive(Default)]
pub struct ExportReport {
    pub written: Vec<PathBuf>,
    pub skipped: Vec<String>,
    pub errors: Vec<(String, WorkflowError)>,
    pub cancelled: bool,
    pub total: usize,
}

impl AppState {
    fn snapshot_export(&self, index: usize, originals: &Arc<Originals>) -> Option<ExportJob> {
        let entry = self.entries.get(index)?;
        let local = self.imported_source(entry.id);
        if self.offline && local.is_none() {
            return None;
        }
        let mut params = if self.active_index == Some(index) {
            self.active_history().current().clone()
        } else if let Some(history) = self.histories.get(&entry.id) {
            history.current().clone()
        } else if entry.format.is_raw() {
            EditParams {
                calibration: CameraCalibration::Reconstruct,
                profile: RawProfile::Camera,
                ..EditParams::neutral()
            }
        } else {
            EditParams::neutral()
        };
        if entry.format.is_raw()
            && !self.linear_ready_ids.contains(&entry.id)
            && !self
                .has_saved_sidecar
                .get(&entry.id)
                .copied()
                .unwrap_or(false)
        {
            params.pending_reference = true;
        }
        Some(ExportJob {
            originals: Arc::clone(originals),
            decoder_slot: Arc::clone(&self.export_decoder),
            expected_card_photo: local.map(|(_, id)| id.clone()).or_else(|| {
                self.card
                    .as_ref()
                    .and_then(|_| self.export_source_identity(entry.id))
            }),
            registry: self.registry.clone(),
            lut: params
                .lut_path
                .as_ref()
                .and_then(|path| self.lut_cache.get(path))
                .cloned(),
            path: local.map_or_else(|| entry.path.clone(), |(path, _)| path.to_owned()),
            params,
        })
    }

    pub fn export_job(&self) -> Option<ExportJob> {
        self.snapshot_export(self.active_index?, &Originals::snapshot(self))
    }

    /// Freeze edits and selection before opening the native picker. Folder scans
    /// have already loaded sidecars and LUTs off the UI thread.
    pub fn export_queue(&self, scope: ExportScope) -> Option<ExportQueue> {
        let indices: Vec<_> = match scope {
            ExportScope::Current => vec![self.active_index?],
            ExportScope::Targets => self
                .grid
                .iter()
                .copied()
                .filter(|i| self.targets.contains(i))
                .collect(),
            ExportScope::Visible => self.grid.clone(),
        };
        let originals = Originals::snapshot(self);
        let jobs: Vec<_> = indices
            .into_iter()
            .filter_map(|i| {
                let entry = self.entries.get(i)?;
                let job = if let Some(reason) = self.unavailable.get(&entry.id) {
                    Err(WorkflowError::Unavailable(reason.clone()))
                } else if let Some(job) = self.snapshot_export(i, &originals) {
                    if let Some(path) = &job.params.lut_path
                        && job.lut.is_none()
                    {
                        Err(WorkflowError::Unavailable(path.clone()))
                    } else {
                        Ok(job)
                    }
                } else {
                    Err(WorkflowError::Unavailable(entry.file_name.clone()))
                };
                Some((entry.file_name.clone(), job))
            })
            .collect();
        (!jobs.is_empty() && (!self.offline || jobs.iter().any(|(_, job)| job.is_ok()))).then_some(
            ExportQueue {
                jobs,
                batch: !matches!(scope, ExportScope::Current),
            },
        )
    }
}

impl ExportQueue {
    pub fn is_batch(&self) -> bool {
        self.batch
    }

    /// Returns the source photo path for single-photo export (`None` for batch queues).
    pub fn single_source_path(&self) -> Option<&Path> {
        if self.batch {
            return None;
        }
        self.jobs
            .first()?
            .1
            .as_ref()
            .ok()
            .map(|job| job.path.as_path())
    }

    pub fn suggested_name(&self, ext: &str) -> Option<String> {
        if self.batch {
            return None;
        }
        Some(
            self.jobs
                .first()?
                .1
                .as_ref()
                .map_or_else(|_| format!("Nokt.{ext}"), |job| job.suggested_name(ext)),
        )
    }

    /// Suggested default filename for single-photo export using the configured naming template.
    pub fn suggested_name_for_options(&self, options: &ExportOptions) -> Option<String> {
        self.suggested_name_for_options_with_date(options, None)
    }

    /// Suggested default filename for single-photo export with an optional `YYYYMMDD` capture date.
    pub fn suggested_name_for_options_with_date(
        &self,
        options: &ExportOptions,
        capture_date: Option<&str>,
    ) -> Option<String> {
        if self.batch {
            return None;
        }
        let stem = self
            .single_source_path()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Nokt".to_owned());
        Some(format_export_filename(
            &options.naming_template,
            &stem,
            1,
            capture_date,
            options,
        ))
    }

    /// Backward-compatible queue entry point using explicit depth and extension.
    pub fn run(
        self,
        dest: PathBuf,
        token: &CancellationToken,
        depth: OutputDepth,
        ext: &str,
        progress: impl FnMut(usize, usize, &str, ExportStage),
        render: impl FnMut(
            &LinearImageF16,
            &EditParams,
            OutputDepth,
            Option<&CubeLut>,
        ) -> Result<Vec<u8>, WorkflowError>,
    ) -> ExportReport {
        let options = options_from_legacy_depth_ext(depth, ext);
        self.run_with_options(dest, token, &options, progress, render)
    }

    /// Executes single-photo or pipelined multi-photo export using full [`ExportOptions`].
    pub fn run_with_options(
        self,
        dest: PathBuf,
        token: &CancellationToken,
        options: &ExportOptions,
        progress: impl FnMut(usize, usize, &str, ExportStage),
        render: impl FnMut(
            &LinearImageF16,
            &EditParams,
            OutputDepth,
            Option<&CubeLut>,
        ) -> Result<Vec<u8>, WorkflowError>,
    ) -> ExportReport {
        let opts = options.clone().sanitized();
        let depth = opts.output_depth();
        if !self.batch {
            return self.run_single_sequential(dest, token, &opts, progress, render);
        }
        run_pipelined(self.jobs, dest, token, &opts, depth, progress, render)
    }

    fn run_single_sequential(
        self,
        dest: PathBuf,
        token: &CancellationToken,
        opts: &ExportOptions,
        mut progress: impl FnMut(usize, usize, &str, ExportStage),
        mut render: impl FnMut(
            &LinearImageF16,
            &EditParams,
            OutputDepth,
            Option<&CubeLut>,
        ) -> Result<Vec<u8>, WorkflowError>,
    ) -> ExportReport {
        let total = self.jobs.len();
        let mut report = ExportReport {
            total,
            ..Default::default()
        };
        for (i, (name, job)) in self.jobs.into_iter().enumerate() {
            let outcome = check(token).and(job).and_then(|job| {
                let lut = job.lut();
                let (single_opts, resolution) =
                    resolve_single_destination(&job.originals, dest.clone(), opts, token)?;
                let target = match resolution {
                    DestResolution::Write(p) => p,
                    DestResolution::Skip => return Ok(None),
                };
                let eff_depth = single_opts.output_depth();
                progress(i + 1, total, &name, ExportStage::Decode);
                let decoded = job.decode_with_exif(
                    token,
                    None,
                    Duration::from_secs(120),
                    ExifMode::single(&single_opts),
                )?;
                check(token)?;
                progress(i + 1, total, &name, ExportStage::Render);
                let bytes = render(&decoded.input, &decoded.params, eff_depth, lut.as_deref())?;
                check(token)?;
                let dims = decoded.input.dimensions;
                drop(decoded.input);
                progress(i + 1, total, &name, ExportStage::Write);
                write_encoded_output(
                    target,
                    &single_opts,
                    eff_depth,
                    dims,
                    &decoded.params,
                    bytes,
                    decoded.exif.as_ref(),
                    token,
                )
                .map(Some)
            });
            match outcome {
                Ok(Some(path)) => report.written.push(path),
                Ok(None) => report.skipped.push(name),
                Err(WorkflowError::Cancelled) => {
                    report.cancelled = true;
                    break;
                }
                Err(WorkflowError::Timeout) => {
                    report.errors.push((name, WorkflowError::Timeout));
                    break;
                }
                Err(e) => report.errors.push((name, e)),
            }
        }
        report
    }
}
