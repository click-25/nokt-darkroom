use super::*;
use image::ImageEncoder;
use nokt_types::{ExportConflictPolicy, ExportFormat, ExportMetadataPolicy, ExportOptions};
use std::fs;

fn photos(folder: &Path) -> Result<AppState, Box<dyn std::error::Error>> {
    for name in ["001.jpg", "002.jpg", "003.jpg"] {
        image::RgbImage::new(8, 8).save(folder.join(name))?;
    }
    let mut state = AppState::default();
    state.open_directory(folder)?;
    Ok(state)
}

fn overwrite() -> ExportOptions {
    ExportOptions {
        conflict: ExportConflictPolicy::Overwrite,
        naming_template: "002".into(),
        format: ExportFormat::Jpeg,
        ..Default::default()
    }
}

fn run(queue: ExportQueue, path: &Path, options: &ExportOptions) -> ExportReport {
    queue.run_with_options(
        path.to_owned(),
        &CancellationToken::new(),
        options,
        |_, _, _, _| {},
        |_, _, _, _| Ok(vec![177; 8 * 8 * 4]),
    )
}

#[test]
fn batch_template_cannot_replace_a_later_original() -> TestResult {
    let dir = tempfile::tempdir()?;
    let state = photos(dir.path())?;
    let other = dir.path().join("002.jpg");
    let before = fs::read(&other)?;
    let report = run(
        state.export_queue(ExportScope::Visible).ok_or("queue")?,
        dir.path(),
        &overwrite(),
    );
    assert!(
        before == fs::read(&other)?,
        "002.jpg changed, outputs: {:?}",
        report.written
    );
    assert_eq!(report.errors.len(), 3);
    assert!(
        report
            .errors
            .iter()
            .all(|(_, e)| matches!(e, WorkflowError::SourceProtected))
    );
    Ok(())
}

#[test]
fn single_export_cannot_replace_an_unselected_original() -> TestResult {
    let dir = tempfile::tempdir()?;
    let state = photos(dir.path())?;
    let other = dir.path().join("002.jpg");
    let before = fs::read(&other)?;
    let report = run(
        state.export_queue(ExportScope::Current).ok_or("queue")?,
        &other,
        &overwrite(),
    );
    assert!(
        before == fs::read(&other)?,
        "single export replaced 002.jpg"
    );
    assert!(matches!(
        report.errors.as_slice(),
        [(_, WorkflowError::SourceProtected)]
    ));
    Ok(())
}

#[test]
fn direct_export_cannot_replace_a_sibling() -> TestResult {
    let dir = tempfile::tempdir()?;
    let state = photos(dir.path())?;
    let result = state.export_job().ok_or("job")?.run_with_options(
        dir.path().join("002.jpg"),
        &CancellationToken::new(),
        &overwrite(),
        |_, _, _| Ok(vec![177; 8 * 8 * 4]),
    );
    assert!(
        matches!(result, Err(WorkflowError::SourceProtected)),
        "{result:?}"
    );
    Ok(())
}

#[test]
fn conflict_policies_distinguish_originals_from_previous_outputs() -> TestResult {
    let dir = tempfile::tempdir()?;
    let out = tempfile::tempdir()?;
    let mut state = photos(dir.path())?;
    state.toggle_target(2);
    let queue = || state.export_queue(ExportScope::Targets).ok_or("queue");
    let sibling = dir.path().join("002.jpg");
    let before = fs::read(&sibling)?;
    let opts = overwrite();
    let report = run(queue()?, dir.path(), &opts);
    assert!(matches!(
        report.errors.as_slice(),
        [(_, WorkflowError::SourceProtected)]
    ));
    let skip = ExportOptions {
        conflict: ExportConflictPolicy::Skip,
        ..opts.clone()
    };
    assert_eq!(run(queue()?, dir.path(), &skip).skipped, ["003.jpg"]);
    let auto = ExportOptions {
        conflict: ExportConflictPolicy::AutoNumber,
        ..opts.clone()
    };
    assert_eq!(
        run(queue()?, dir.path(), &auto).written,
        [dir.path().join("002-2.jpg")]
    );
    let previous = out.path().join("002.jpg");
    fs::write(&previous, b"older export")?;
    assert_eq!(
        run(queue()?, out.path(), &opts).written,
        std::slice::from_ref(&previous)
    );
    assert_eq!(image::image_dimensions(previous)?, (8, 8));
    assert_eq!(before, fs::read(sibling)?);
    Ok(())
}

#[test]
fn overwrite_never_replaces_a_file_created_during_render() -> TestResult {
    let dir = tempfile::tempdir()?;
    let state = photos(dir.path())?;
    let dest = dir.path().join("appeared.jpg");
    let result = state.export_job().ok_or("job")?.run_with_options(
        dest.clone(),
        &CancellationToken::new(),
        &overwrite(),
        |_, _, _| {
            fs::write(&dest, b"another task")?;
            Ok(vec![177; 8 * 8 * 4])
        },
    );
    assert!(matches!(result, Err(WorkflowError::Io(_))));
    assert_eq!(fs::read(dest)?, b"another task");
    Ok(())
}

#[test]
fn stripping_exif_still_supports_date_in_batch_filenames() -> TestResult {
    let dir = tempfile::tempdir()?;
    let out = tempfile::tempdir()?;
    fs::write(dir.path().join("a.jpg"), jpeg_with_exif_and_gps(8, 8)?)?;
    let mut state = AppState::default();
    state.open_directory(dir.path())?;
    let opts = ExportOptions {
        metadata: ExportMetadataPolicy::StripAll,
        naming_template: "{date}-{name}".into(),
        ..overwrite()
    };
    let report = run(
        state.export_queue(ExportScope::Visible).ok_or("queue")?,
        out.path(),
        &opts,
    );
    let file = out.path().join("20260715-a.jpg");
    assert_eq!(report.written, std::slice::from_ref(&file));
    assert!(nokt_raw::read_export_exif(&file)?.is_none());
    Ok(())
}

#[test]
fn unreadable_exif_is_not_the_same_as_absent_exif() -> TestResult {
    let dir = tempfile::tempdir()?;
    let photo = dir.path().join("bad.jpg");
    let mut enc = image::codecs::jpeg::JpegEncoder::new(fs::File::create(&photo)?);
    enc.set_exif_metadata(b"II*\0\x08\0\0\0\xff".to_vec())?;
    enc.write_image(&[55; 8 * 8 * 3], 8, 8, image::ExtendedColorType::Rgb8)?;
    assert_eq!(image::open(&photo)?.width(), 8);
    let mut state = AppState::default();
    state.open_path(&photo)?;
    let queue = || state.export_queue(ExportScope::Current).ok_or("queue");
    let dest = dir.path().join("export.jpg");
    let report = run(queue()?, &dest, &overwrite());
    assert!(
        matches!(report.errors.as_slice(), [(_, WorkflowError::Metadata(_))]),
        "reported success: {:?}",
        report.written
    );
    assert!(!dest.exists());
    assert!(nokt_raw::read_export_exif(&photo).is_err());
    let good = dir.path().join("good.jpg");
    image::RgbImage::new(8, 8).save(&good)?;
    assert!(nokt_raw::read_export_exif(&good)?.is_none());
    let mut batch = AppState::default();
    batch.open_directory(dir.path())?;
    let out = tempfile::tempdir()?;
    let mixed = run(
        batch.export_queue(ExportScope::Visible).ok_or("batch")?,
        out.path(),
        &ExportOptions::default(),
    );
    assert!(matches!(
        mixed.errors.as_slice(),
        [(_, WorkflowError::Metadata(_))]
    ));
    assert_eq!(mixed.written, [out.path().join("good-Nokt.jpg")]);
    let strip = ExportOptions {
        metadata: ExportMetadataPolicy::StripAll,
        ..overwrite()
    };
    assert_eq!(run(queue()?, &dest, &strip).written, [dest]);
    Ok(())
}

#[test]
fn summary_describes_selected_fields_not_all_exif() {
    let opts = ExportOptions {
        metadata: ExportMetadataPolicy::PreserveAll,
        ..overwrite()
    };
    for zh in [false, true] {
        let summary = format_export_summary(&opts, zh);
        assert!(
            summary.contains("GPS") && !summary.contains("All EXIF") && !summary.contains("全部"),
            "{summary}"
        );
    }
}

#[test]
fn slow_render_allows_only_one_decoded_frame_ahead() -> TestResult {
    use std::sync::mpsc;
    use std::time::Duration;
    struct CountDecodes(mpsc::Sender<()>);
    impl nokt_raw::RawDecoder for CountDecodes {
        fn name(&self) -> &'static str {
            "count-decodes"
        }
        fn supports(&self, _: nokt_types::ImageFormat) -> bool {
            true
        }
        fn decode_embedded_preview(&self, _: &Path) -> Result<Option<LinearImageF16>, RawError> {
            Ok(None)
        }
        fn decode_linear(&self, _: &Path) -> Result<LinearImageF16, RawError> {
            let image = LinearImageF16::from_srgb_rgba8(8, 8, &[55; 8 * 8 * 4])?;
            let _ = self.0.send(());
            Ok(image)
        }
    }
    let dir = tempfile::tempdir()?;
    let out = tempfile::tempdir()?;
    let mut state = photos(dir.path())?;
    let (tx, rx) = mpsc::channel();
    let mut registry = DecoderRegistry::default_v01();
    registry.register_front(Box::new(CountDecodes(tx)));
    state.registry = Arc::new(registry);
    let mut first = true;
    let mut too_far = false;
    let report = state
        .export_queue(ExportScope::Visible)
        .ok_or("queue")?
        .run_with_options(
            out.path().to_owned(),
            &CancellationToken::new(),
            &ExportOptions::default(),
            |_, _, _, _| {},
            |_, _, _, _| {
                if first {
                    first = false;
                    for _ in 0..2 {
                        rx.recv_timeout(Duration::from_secs(5))
                            .map_err(io::Error::other)?;
                    }
                    too_far = rx.recv_timeout(Duration::from_millis(150)).is_ok();
                }
                Ok(vec![144; 8 * 8 * 4])
            },
        );
    assert_eq!(report.written.len(), 3);
    assert!(
        !too_far,
        "decoded frame 3 while frame 1 was still rendering"
    );
    Ok(())
}

#[test]
fn cancelling_an_uninterruptible_decode_does_not_allow_another_to_pile_up() -> TestResult {
    use std::sync::{Mutex, mpsc};
    use std::time::Duration;
    struct DelayedDecoder {
        started: mpsc::Sender<()>,
        release: Mutex<mpsc::Receiver<()>>,
    }
    impl nokt_raw::RawDecoder for DelayedDecoder {
        fn name(&self) -> &'static str {
            "delayed"
        }
        fn supports(&self, _: nokt_types::ImageFormat) -> bool {
            true
        }
        fn decode_embedded_preview(&self, _: &Path) -> Result<Option<LinearImageF16>, RawError> {
            Ok(None)
        }
        fn decode_linear(&self, _: &Path) -> Result<LinearImageF16, RawError> {
            let _ = self.started.send(());
            self.release
                .lock()
                .map_err(|_| io::Error::other("lock"))?
                .recv_timeout(Duration::from_secs(5))
                .map_err(io::Error::other)?;
            LinearImageF16::from_srgb_rgba8(8, 8, &[55; 8 * 8 * 4])
        }
    }
    let dir = tempfile::tempdir()?;
    let mut state = photos(dir.path())?;
    let (started, rx) = mpsc::channel();
    let (tx, release) = mpsc::channel();
    let mut registry = DecoderRegistry::default_v01();
    registry.register_front(Box::new(DelayedDecoder {
        started,
        release: Mutex::new(release),
    }));
    state.registry = Arc::new(registry);
    let job = state.export_job().ok_or("job")?;
    let cancel = CancellationToken::new();
    let token = cancel.clone();
    let first = std::thread::spawn(move || job.decode(&token, Duration::from_secs(5)));
    rx.recv_timeout(Duration::from_secs(5))?;
    cancel.cancel();
    assert!(matches!(
        first.join().map_err(|_| "join")?,
        Err(WorkflowError::Cancelled)
    ));
    let next = state.export_job().ok_or("job")?;
    assert!(matches!(
        next.decode(&CancellationToken::new(), Duration::from_millis(150)),
        Err(WorkflowError::Timeout)
    ));
    assert!(rx.try_recv().is_err());
    tx.send(())?;
    tx.send(())?;
    state
        .export_job()
        .ok_or("job")?
        .decode(&CancellationToken::new(), Duration::from_secs(5))?;
    Ok(())
}
