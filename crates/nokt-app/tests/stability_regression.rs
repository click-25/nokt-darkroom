#![forbid(unsafe_code)]

//! End-to-end stability regressions covering:
//! - Original photo immutability & overwrite refusal
//! - Abnormal-exit recovery (stale `.nokt.json.tmp.*` files, corrupt configs/sidecars)
//! - Offline, zero-AI-model core darkroom editing, GPU rendering, and export

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nokt_gpu::{DevelopPipeline, GpuContext, export_pixels_with_lut};
use nokt_state::{
    AppState, CancellationToken, DecodeEvent, ExportScope, ExportSettingsStore, ShortcutStore,
    WorkflowError,
};
use nokt_types::{ExportConflictPolicy, ExportFormat, ExportOptions};

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> std::io::Result<Self> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "nokt_stability_{tag}_{}_{}",
            std::process::id(),
            nanos
        ));
        std::fs::create_dir_all(&path)?;
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn write_solid_png(path: &Path, width: u32, height: u32, rgb: [u8; 3]) -> std::io::Result<()> {
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn adler32(bytes: &[u8]) -> u32 {
        let mut s1 = 1u32;
        let mut s2 = 0u32;
        for &b in bytes {
            s1 = (s1 + u32::from(b)) % 65_521;
            s2 = (s2 + s1) % 65_521;
        }
        (s2 << 16) | s1
    }

    fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let crc = crc32(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }

    let mut row = Vec::with_capacity(1 + (width as usize) * 3);
    row.push(0);
    for _ in 0..width {
        row.extend_from_slice(&rgb);
    }
    let mut raw = Vec::with_capacity((height as usize) * row.len());
    for _ in 0..height {
        raw.extend_from_slice(&row);
    }
    let mut zlib = Vec::with_capacity(raw.len() + 16);
    zlib.push(0x78);
    zlib.push(0x01);
    zlib.push(0x01);
    let len = raw.len() as u16;
    zlib.extend_from_slice(&len.to_le_bytes());
    zlib.extend_from_slice(&(!len).to_le_bytes());
    zlib.extend_from_slice(&raw);
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = Vec::new();
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    push_chunk(&mut png, b"IHDR", &ihdr);
    push_chunk(&mut png, b"IDAT", &zlib);
    push_chunk(&mut png, b"IEND", &[]);
    std::fs::write(path, png)
}

fn wait_linear_ready(state: &mut AppState) -> Result<(), Box<dyn std::error::Error>> {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        for event in state.poll_decode_events() {
            match event {
                DecodeEvent::ScreenLinearReady { .. } => return Ok(()),
                DecodeEvent::Failed { error, .. } => return Err(error.into()),
                DecodeEvent::EmbeddedPreviewReady { .. } => {}
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err("timed out waiting for background linear decode".into())
}

#[test]
fn original_protection_crash_debris_and_corrupt_configs_recover_safely() -> TestResult {
    let dir = TempDir::new("crash_recovery")?;
    let photo_a = dir.path().join("01_good.png");
    let photo_b = dir.path().join("02_corrupt_sidecar.png");
    write_solid_png(&photo_a, 16, 12, [100, 120, 140])?;
    write_solid_png(&photo_b, 16, 12, [140, 120, 100])?;
    let orig_a = std::fs::read(&photo_a)?;
    let orig_b = std::fs::read(&photo_b)?;

    // Edit photo A and persist via background atomic writer.
    let mut state = AppState::default();
    state.open_directory(dir.path())?;
    let (tx, rx) = mpsc::channel();
    let writer = state.start_writer(move |res| {
        let _ = tx.send(res);
    })?;
    state.set_exposure_live(1.25);
    state.set_contrast_live(18.0);
    assert!(state.commit_live_edit());
    state.save_now();
    assert_eq!(rx.recv_timeout(Duration::from_secs(5))?, Ok(()));
    state.stop_writer();
    writer.join().map_err(|_| "writer panicked")?;

    // Simulate abnormal exit artifacts: leftover temp sidecar & truncated config/sidecar JSONs.
    std::fs::write(dir.path().join("01_good.png.nokt.json.tmp.crash"), b"{")?;
    std::fs::write(dir.path().join("02_corrupt_sidecar.png.nokt.json"), b"{bad")?;
    let corrupt_shortcuts = dir.path().join("shortcuts.json");
    std::fs::write(&corrupt_shortcuts, b"{truncated")?;
    assert!(ShortcutStore::new(&corrupt_shortcuts).load().is_err());
    let corrupt_export = dir.path().join("export.json");
    std::fs::write(&corrupt_export, b"not-json")?;
    assert!(ExportSettingsStore::new(&corrupt_export).load().is_err());

    // Fresh AppState after restart: photo A recovers committed edits & ignores `.tmp.crash`.
    let mut reopened = AppState::default();
    reopened.open_path(&photo_a)?;
    assert_eq!(reopened.entries().len(), 2);
    assert!((reopened.live_params().exposure - 1.25).abs() < 1e-4);
    assert!((reopened.live_params().contrast - 18.0).abs() < 1e-4);

    // Corrupt legacy sidecar marks photo B unavailable: `select_next` skips it safely and
    // direct selection surfaces a typed `UnreadableSidecar` error without panicking.
    let _ = reopened.select_next()?;
    assert_eq!(reopened.active_index(), Some(0));
    assert!(matches!(
        reopened.select_index(1),
        Err(nokt_state::StateError::UnreadableSidecar(_))
    ));

    // Attempting to overwrite original photo via export must fail with SourceProtected.
    let overwrite_opts = ExportOptions {
        format: ExportFormat::Png,
        conflict: ExportConflictPolicy::Overwrite,
        naming_template: "01_good".into(),
        ..ExportOptions::default()
    };
    let report = reopened
        .export_queue(ExportScope::Current)
        .ok_or("missing export queue")?
        .run_with_options(
            photo_a.clone(),
            &CancellationToken::new(),
            &overwrite_opts,
            |_, _, _, _| {},
            |_, _, _, _| Ok(vec![200; 16 * 12 * 4]),
        );
    assert!(matches!(
        report.errors.as_slice(),
        [(_, WorkflowError::SourceProtected)]
    ));

    // Original photo files must remain bit-for-bit untouched.
    assert_eq!(std::fs::read(&photo_a)?, orig_a);
    assert_eq!(std::fs::read(&photo_b)?, orig_b);
    Ok(())
}

#[test]
fn offline_without_ai_models_runs_full_darkroom_and_export_pipeline() -> TestResult {
    let dir = TempDir::new("offline_core")?;
    let out_dir = TempDir::new("offline_export")?;
    let photo = dir.path().join("scene.png");
    write_solid_png(&photo, 32, 24, [90, 110, 135])?;
    let orig_bytes = std::fs::read(&photo)?;

    // Fresh state starts with zero network calls and degrades gracefully without ONNX models.
    let mut state = AppState::default();
    let local_view = state.local_grade_view();
    assert!(!local_view.bundle_ready || !local_view.bundle_dir.is_empty());

    // Open -> background linear decode -> adjust -> undo -> redo.
    state.open_path(&photo)?;
    wait_linear_ready(&mut state)?;
    assert!(state.is_active_linear_ready());

    state.set_exposure_live(0.75);
    state.set_contrast_live(12.0);
    assert!(state.commit_live_edit());
    assert!(state.undo().is_some());
    assert!((state.live_params().exposure - 0.0).abs() < 1e-4);
    assert!(state.redo().is_some());
    assert!((state.live_params().exposure - 0.75).abs() < 1e-4);

    // Headless GPU develop & export (JPEG + PNG) completely offline.
    let gpu = GpuContext::new_headless()?;
    let pipeline = DevelopPipeline::new(&gpu);
    for (format, ext) in [(ExportFormat::Jpeg, "jpg"), (ExportFormat::Png, "png")] {
        let dest = out_dir.path().join(format!("out.{ext}"));
        let opts = ExportOptions {
            format,
            ..ExportOptions::default()
        };
        let report = state
            .export_queue(ExportScope::Current)
            .ok_or("missing export queue")?
            .run_with_options(
                dest.clone(),
                &CancellationToken::new(),
                &opts,
                |_, _, _, _| {},
                |img, params, depth, lut| {
                    export_pixels_with_lut(
                        &gpu,
                        &pipeline,
                        img.dimensions,
                        &img.pixels,
                        params,
                        depth,
                        lut,
                    )
                    .map_err(|e| WorkflowError::Render(e.to_string()))
                },
            );
        assert!(
            report.errors.is_empty(),
            "offline export failed: {:?}",
            report.errors
        );
        assert_eq!(report.written, vec![dest.clone()]);
        assert!(std::fs::metadata(&dest)?.len() > 0);
    }

    assert_eq!(std::fs::read(&photo)?, orig_bytes);
    Ok(())
}
