//! Three-stage pipelined batch export coordinator (L4).

use super::export_decode::{DecodedExport, ExifMode};
use super::export_destination::{BatchDestinations, DestResolution, OutputTarget};
use super::export_encoder::write_encoded_output;
use super::export_queue::{ExportReport, ExportStage};
use super::{ExportJob, WorkflowError, check};
use crate::{CancellationToken, CubeLut, LinearImageF16};
use nokt_raw::ExportExifData;
use nokt_types::{EditParams, ExportOptions, OutputDepth};
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::Duration;

pub(super) fn options_from_legacy_depth_ext(depth: OutputDepth, ext: &str) -> ExportOptions {
    use nokt_types::{ExportBitDepth, ExportColorSpace, ExportFormat};
    let format = ExportFormat::from_extension(ext).unwrap_or(match depth {
        OutputDepth::Display8 | OutputDepth::DisplayP3_8 => ExportFormat::Jpeg,
        OutputDepth::Srgb16 | OutputDepth::Linear16 | OutputDepth::DisplayP3_16 => {
            ExportFormat::Tiff
        }
    });
    let color_space = match depth {
        OutputDepth::DisplayP3_8 | OutputDepth::DisplayP3_16 => ExportColorSpace::DisplayP3,
        OutputDepth::Linear16 => ExportColorSpace::LinearSrgb,
        OutputDepth::Display8 | OutputDepth::Srgb16 => ExportColorSpace::Srgb,
    };
    let bit_depth = if depth.is_16bit() {
        ExportBitDepth::Bits16
    } else {
        ExportBitDepth::Bits8
    };
    ExportOptions {
        format,
        color_space,
        bit_depth,
        jpeg_quality: 95,
        ..ExportOptions::default()
    }
    .sanitized()
}

struct DecodeItem {
    index: usize,
    name: String,
    result: Result<Box<Frame>, WorkflowError>,
}

struct Frame {
    source_path: PathBuf,
    lut: Option<Arc<CubeLut>>,
    decoded: DecodedExport,
}

impl Frame {
    fn prepare(
        self,
        index: usize,
        destinations: &mut BatchDestinations<'_>,
        options: &ExportOptions,
        token: &CancellationToken,
        render: impl FnOnce(
            &LinearImageF16,
            &EditParams,
            Option<&CubeLut>,
        ) -> Result<Vec<u8>, WorkflowError>,
    ) -> Result<Option<WritePayload>, WorkflowError> {
        let decoded = self.decoded;
        let date = decoded
            .exif
            .as_ref()
            .and_then(ExportExifData::capture_date_compact);
        let DestResolution::Write(target) = destinations.resolve(
            &decoded.originals,
            &self.source_path,
            index,
            date.as_deref(),
            options,
            token,
        )?
        else {
            return Ok(None);
        };
        let bytes = render(&decoded.input, &decoded.params, self.lut.as_deref())?;
        check(token)?;
        Ok(Some(WritePayload {
            target,
            dimensions: decoded.input.dimensions,
            params: decoded.params,
            bytes,
            exif: decoded.exif,
        }))
    }
}

struct WritePayload {
    target: OutputTarget,
    dimensions: nokt_types::ImageDimensions,
    params: EditParams,
    bytes: Vec<u8>,
    exif: Option<ExportExifData>,
}

enum WriteOutcome {
    Written(PathBuf),
    Error(String, WorkflowError),
    Cancelled,
}

fn apply_write_outcome(report: &mut ExportReport, outcome: WriteOutcome) {
    match outcome {
        WriteOutcome::Written(path) => report.written.push(path),
        WriteOutcome::Error(name, err) => report.errors.push((name, err)),
        WriteOutcome::Cancelled => report.cancelled = true,
    }
}

fn spawn_prefetch_stage(
    jobs: Vec<(String, Result<ExportJob, WorkflowError>)>,
    decode_token: CancellationToken,
    prefetch_stop: CancellationToken,
    mode: ExifMode,
) -> io::Result<(std::thread::JoinHandle<()>, mpsc::Receiver<DecodeItem>)> {
    // A rendezvous keeps the one in-progress prefetch in the producer.
    // A buffered channel would allow a second full frame to be decoded ahead.
    let (decode_tx, decode_rx) = mpsc::sync_channel::<DecodeItem>(0);
    let handle = std::thread::Builder::new()
        .name("export-prefetch".into())
        .spawn(move || {
            for (i, (name, job_res)) in jobs.into_iter().enumerate() {
                let result = check(&decode_token)
                    .and(check(&prefetch_stop))
                    .and(job_res)
                    .and_then(|job| {
                        let source_path = job.path.clone();
                        let lut = job.lut();
                        let decoded = job.decode_with_exif(
                            &decode_token,
                            Some(&prefetch_stop),
                            Duration::from_secs(120),
                            mode,
                        )?;
                        Ok(Box::new(Frame {
                            source_path,
                            lut,
                            decoded,
                        }))
                    });
                let stop = matches!(
                    result,
                    Err(WorkflowError::Cancelled | WorkflowError::Timeout)
                );
                if decode_tx
                    .send(DecodeItem {
                        index: i + 1,
                        name,
                        result,
                    })
                    .is_err()
                    || stop
                {
                    break;
                }
            }
        })?;
    Ok((handle, decode_rx))
}

struct WriteStage {
    worker: std::thread::JoinHandle<()>,
    frames: mpsc::SyncSender<(String, WritePayload)>,
    outcomes: mpsc::Receiver<WriteOutcome>,
}

fn spawn_write_stage(
    write_opts: ExportOptions,
    depth: OutputDepth,
    write_token: CancellationToken,
) -> io::Result<WriteStage> {
    let (write_tx, write_rx) = mpsc::sync_channel::<(String, WritePayload)>(0);
    let (done_tx, done_rx) = mpsc::channel::<WriteOutcome>();
    let handle = std::thread::Builder::new()
        .name("export-write".into())
        .spawn(move || {
            for (name, payload) in write_rx {
                if write_token.is_cancelled() {
                    let _ = done_tx.send(WriteOutcome::Cancelled);
                    break;
                }
                let outcome = match write_encoded_output(
                    payload.target,
                    &write_opts,
                    depth,
                    payload.dimensions,
                    &payload.params,
                    payload.bytes,
                    payload.exif.as_ref(),
                    &write_token,
                ) {
                    Ok(path) => WriteOutcome::Written(path),
                    Err(WorkflowError::Cancelled) => WriteOutcome::Cancelled,
                    Err(e) => WriteOutcome::Error(name, e),
                };
                let stop = matches!(outcome, WriteOutcome::Cancelled);
                let _ = done_tx.send(outcome);
                if stop {
                    break;
                }
            }
        })?;
    Ok(WriteStage {
        worker: handle,
        frames: write_tx,
        outcomes: done_rx,
    })
}

/// Runs a multi-photo batch export across 3 bounded stages:
/// Stage 1 (CPU/disk decode-ahead) -> Stage 2 (GPU render) -> Stage 3 (resize/sharpen/encode/fsync).
pub(super) fn run_pipelined(
    jobs: Vec<(String, Result<ExportJob, WorkflowError>)>,
    dest: PathBuf,
    token: &CancellationToken,
    opts: &ExportOptions,
    depth: OutputDepth,
    mut progress: impl FnMut(usize, usize, &str, ExportStage),
    mut render: impl FnMut(
        &LinearImageF16,
        &EditParams,
        OutputDepth,
        Option<&CubeLut>,
    ) -> Result<Vec<u8>, WorkflowError>,
) -> ExportReport {
    let total = jobs.len();
    let mut report = ExportReport {
        total,
        ..Default::default()
    };
    let job_names: Vec<String> = jobs.iter().map(|(n, _)| n.clone()).collect();
    let decode_stop = CancellationToken::new();

    let Ok((decode_handle, decode_rx)) = spawn_prefetch_stage(
        jobs,
        token.clone(),
        decode_stop.clone(),
        ExifMode::batch(opts),
    ) else {
        report
            .errors
            .push(("export".into(), io::Error::other("spawn failed").into()));
        return report;
    };

    let Ok(writer) = spawn_write_stage(opts.clone(), depth, token.clone()) else {
        decode_stop.cancel();
        drop(decode_rx);
        let _ = decode_handle.join();
        report
            .errors
            .push(("export".into(), io::Error::other("spawn failed").into()));
        return report;
    };

    if let Some(first_name) = job_names.first() {
        progress(1, total, first_name, ExportStage::Decode);
    }

    let mut destinations = BatchDestinations::new(&dest);
    while let Ok(DecodeItem {
        index,
        name,
        result,
    }) = decode_rx.recv()
    {
        let outcome = check(token).and(result).and_then(|frame| {
            frame.prepare(index, &mut destinations, opts, token, |img, params, lut| {
                progress(index, total, &name, ExportStage::Render);
                render(img, params, depth, lut)
            })
        });
        match outcome {
            Ok(Some(payload)) => {
                progress(index, total, &name, ExportStage::Write);
                if let Err(err) = writer.frames.send((name, payload)) {
                    if token.is_cancelled() {
                        report.cancelled = true;
                    } else {
                        let (name, _) = err.0;
                        report
                            .errors
                            .push((name, io::Error::other("Export writer stopped").into()));
                    }
                    break;
                }
            }
            Ok(None) => report.skipped.push(name),
            Err(WorkflowError::Cancelled) => {
                report.cancelled = true;
                break;
            }
            Err(WorkflowError::Timeout) => {
                report.errors.push((name, WorkflowError::Timeout));
                break;
            }
            Err(err) => report.errors.push((name, err)),
        }
        for done in writer.outcomes.try_iter() {
            apply_write_outcome(&mut report, done);
        }
        if let Some(next_name) = job_names.get(index)
            && !token.is_cancelled()
        {
            progress(index + 1, total, next_name, ExportStage::Decode);
        }
    }
    decode_stop.cancel();
    drop(writer.frames);
    drop(decode_rx);
    if decode_handle.join().is_err() {
        report.errors.push((
            "export".into(),
            io::Error::other("Export prefetch stopped").into(),
        ));
    }
    if writer.worker.join().is_err() {
        report.errors.push((
            "export".into(),
            io::Error::other("Export writer stopped").into(),
        ));
    }
    for done in writer.outcomes {
        apply_write_outcome(&mut report, done);
    }
    report
}
