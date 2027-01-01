//! Bounded, cancellable export decode. No render callbacks or destinations enter this worker.
use super::*;
use nokt_raw::{ExportExifData, read_export_exif};
use nokt_types::{ExportMetadataPolicy, ExportOptions};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
pub(super) enum ExifMode {
    Preserve,
    DateOnly,
    Skip,
}

impl ExifMode {
    pub(super) fn single(opts: &ExportOptions) -> Self {
        if opts.metadata == ExportMetadataPolicy::StripAll {
            Self::Skip
        } else {
            Self::Preserve
        }
    }
    pub(super) fn batch(opts: &ExportOptions) -> Self {
        if opts.metadata == ExportMetadataPolicy::StripAll
            && opts.naming_template.contains("{date}")
        {
            Self::DateOnly
        } else {
            Self::single(opts)
        }
    }
}

pub(super) struct DecodedExport {
    pub(super) originals: Arc<Originals>,
    pub(super) input: LinearImageF16,
    pub(super) params: EditParams,
    pub(super) exif: Option<ExportExifData>,
}

fn check_any(
    token: &CancellationToken,
    stop: Option<&CancellationToken>,
) -> Result<(), WorkflowError> {
    if token.is_cancelled() || stop.is_some_and(CancellationToken::is_cancelled) {
        Err(WorkflowError::Cancelled)
    } else {
        Ok(())
    }
}

impl ExportJob {
    // Third-party codecs cannot be preempted. An abandoned decoder has no
    // destination, GPU handles or callback, and its late result is discarded.
    #[cfg(test)]
    pub(super) fn decode(
        self,
        token: &CancellationToken,
        limit: Duration,
    ) -> Result<(LinearImageF16, EditParams), WorkflowError> {
        let decoded = self.decode_with_exif(token, None, limit, ExifMode::Preserve)?;
        Ok((decoded.input, decoded.params))
    }

    pub(super) fn decode_with_exif(
        self,
        token: &CancellationToken,
        stop: Option<&CancellationToken>,
        limit: Duration,
        mode: ExifMode,
    ) -> Result<DecodedExport, WorkflowError> {
        check_any(token, stop)?;
        if limit.is_zero() {
            return Err(WorkflowError::Timeout);
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let start = Instant::now();
        let abandoned = CancellationToken::new();
        let worker_stop = abandoned.clone();
        std::thread::Builder::new()
            .name("export-decode".into())
            .spawn(move || {
                let result = self.decode_exclusive(&worker_stop, mode);
                let _ = tx.send(result);
            })?;
        let outcome = (|| loop {
            check_any(token, stop)?;
            let remaining = limit
                .checked_sub(start.elapsed())
                .ok_or(WorkflowError::Timeout)?;
            match rx.recv_timeout(remaining.min(Duration::from_millis(100))) {
                Ok(value) => return value,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::other("Decoder stopped").into());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        })();
        abandoned.cancel();
        outcome
    }

    fn decode_exclusive(
        self,
        token: &CancellationToken,
        mode: ExifMode,
    ) -> Result<DecodedExport, WorkflowError> {
        let slot = Arc::clone(&self.decoder_slot);
        let _guard = loop {
            check(token)?;
            match slot.try_lock() {
                Ok(guard) => break guard,
                Err(std::sync::TryLockError::Poisoned(e)) => break e.into_inner(),
                Err(std::sync::TryLockError::WouldBlock) => {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        };
        self.decode_source(token, mode)
    }

    fn decode_source(
        self,
        token: &CancellationToken,
        mode: ExifMode,
    ) -> Result<DecodedExport, WorkflowError> {
        check(token)?;
        let verify = || -> Result<(), WorkflowError> {
            if let Some(expected) = &self.expected_card_photo
                && LocalSidecar::locate(&self.path)?.ne(expected)
            {
                return Err(WorkflowError::Unavailable(
                    "Camera card or original changed".into(),
                ));
            }
            Ok(())
        };
        verify()?;
        let exif = match mode {
            ExifMode::Skip => None,
            ExifMode::Preserve => read_export_exif(&self.path).map_err(WorkflowError::Metadata)?,
            ExifMode::DateOnly => super::export_settings::suggested_metadata(&self.path),
        };
        check(token)?;
        let mut params = self.params;
        let input = self.registry.decoder_for(&self.path)?.decode_cancellable(
            &self.path,
            params.calibration,
            &|| token.is_cancelled(),
        )?;
        check(token)?;
        if let Some(k) = input.as_shot_temperature_k {
            let fit = if params.camera_match.is_none() && params.profile == RawProfile::Camera {
                self.registry
                    .decode_embedded_preview(&self.path)
                    .ok()
                    .flatten()
                    .and_then(|preview| input.match_camera_preview(&preview))
            } else {
                None
            };
            let saved = !params.pending_reference;
            photos::anchor_params(&mut params, saved, k, fit);
        }
        verify()?;
        Ok(DecodedExport {
            originals: self.originals,
            input,
            params,
            exif,
        })
    }
}
