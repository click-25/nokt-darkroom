use std::cell::Cell;

use nokt_types::OutputDepth;

use super::*;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn job_for(path: &Path) -> Result<ExportJob, Box<dyn std::error::Error>> {
    let mut state = AppState::default();
    state.open_path(path)?;
    let id = state.active_entry().ok_or("missing entry")?.id;
    state.linear_ready_ids.insert(id);
    state
        .export_job()
        .ok_or_else(|| "missing export job".into())
}

#[test]
fn export_job_names_outputs_infers_extensions_and_validates_formats() -> TestResult {
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("source.png");
    image::RgbImage::new(4, 4).save(&source)?;
    let job = job_for(&source)?;
    assert_eq!(job.suggested_name("jpg"), "source-Nokt.jpg");
    assert_eq!(job.suggested_name("tif"), "source-Nokt.tif");

    let token = CancellationToken::default();
    let jpeg_dest = job_for(&source)?.run(
        dir.path().join("rendered"),
        &token,
        OutputDepth::Display8,
        |img, _, depth| {
            assert_eq!(depth, OutputDepth::Display8);
            assert_eq!(img.dimensions, nokt_types::ImageDimensions::new(4, 4));
            Ok(vec![180_u8; 4 * 4 * 4])
        },
    )?;
    assert_eq!(jpeg_dest.extension().and_then(|e| e.to_str()), Some("jpg"));
    assert_eq!(image::image_dimensions(&jpeg_dest)?, (4, 4));

    let tiff_dest = job_for(&source)?.run(
        dir.path().join("linear"),
        &token,
        OutputDepth::Linear16,
        |_, _, depth| {
            assert_eq!(depth, OutputDepth::Linear16);
            Ok(vec![0_u8; 4 * 4 * 8])
        },
    )?;
    assert_eq!(tiff_dest.extension().and_then(|e| e.to_str()), Some("tif"));
    assert_eq!(image::image_dimensions(&tiff_dest)?, (4, 4));

    for (name, requested) in [
        ("out.bmp", OutputDepth::Display8),
        ("out.png", OutputDepth::Linear16),
        ("out.jpg", OutputDepth::DisplayP3_16),
    ] {
        let invoked = Cell::new(false);
        let result = job_for(&source)?.run(dir.path().join(name), &token, requested, |_, _, _| {
            invoked.set(true);
            Ok(Vec::new())
        });
        assert!(matches!(result, Err(WorkflowError::Format)), "{name}");
        assert!(!invoked.get(), "{name} must fail before rendering");
    }

    // This is an existing output outside the scanned library, not a sibling original.
    let output_dir = tempfile::tempdir()?;
    let existing = output_dir.path().join("existing.png");
    std::fs::write(&existing, b"keep")?;
    let invoked = Cell::new(false);
    let result = job_for(&source)?.run(
        existing.clone(),
        &token,
        OutputDepth::Display8,
        |_, _, _| {
            invoked.set(true);
            Ok(vec![0_u8; 4 * 4 * 4])
        },
    );
    assert!(matches!(result, Err(WorkflowError::Io(_))));
    assert!(!invoked.get());
    assert_eq!(std::fs::read(existing)?, b"keep");

    let bad_size = dir.path().join("bad-size.tif");
    let result = job_for(&source)?.run(
        bad_size.clone(),
        &token,
        OutputDepth::Display8,
        |_, _, _| Ok(vec![0_u8; 7]),
    );
    assert!(matches!(result, Err(WorkflowError::Size)));
    assert!(!bad_size.exists());

    let cancel_token = CancellationToken::new();
    let cancelled_dest = dir.path().join("cancelled-mid-render.png");
    let result = job_for(&source)?.run(
        cancelled_dest.clone(),
        &cancel_token,
        OutputDepth::Display8,
        |_, _, _| {
            cancel_token.cancel();
            Ok(vec![0_u8; 4 * 4 * 4])
        },
    );
    assert!(matches!(result, Err(WorkflowError::Cancelled)));
    assert!(!cancelled_dest.exists());
    assert!(!dir.path().join("missing.png.nokt.json").exists());
    Ok(())
}

#[test]
fn load_monitor_accepts_profiles_and_reports_missing_invalid_or_oversized_files() -> TestResult {
    let dir = tempfile::tempdir()?;
    let valid = dir.path().join("display-p3.icc");
    std::fs::write(&valid, nokt_color::display::display_p3_icc()?)?;
    let monitor = load_monitor(&valid)?;
    let sample = monitor.encode([0.3, 0.6, 0.2]);
    let expected = nokt_color::display::display_p3([0.3, 0.6, 0.2]).map(nokt_color::linear_to_srgb);
    for (actual, wanted) in sample.into_iter().zip(expected) {
        assert!((actual - wanted).abs() < 0.002);
    }

    let invalid = dir.path().join("invalid.icc");
    std::fs::write(&invalid, b"not an icc profile")?;
    assert!(matches!(
        load_monitor(&invalid),
        Err(WorkflowError::Profile(_))
    ));
    assert!(matches!(
        load_monitor(&dir.path().join("missing.icc")),
        Err(WorkflowError::Io(_))
    ));

    let huge = dir.path().join("huge.icc");
    let file = std::fs::File::create(&huge)?;
    file.set_len(16 * 1024 * 1024 + 1)?;
    assert!(matches!(
        load_monitor(&huge),
        Err(WorkflowError::Profile(message)) if message.contains("16 MiB")
    ));
    Ok(())
}

#[test]
fn batch_prepare_uses_sidecars_and_sanitizes_missing_raw_or_raster_targets() -> TestResult {
    let dir = tempfile::tempdir()?;
    let plain = dir.path().join("a_plain.png");
    let raw = dir.path().join("b_raw.nef");
    let other = dir.path().join("c_other.png");
    image::RgbImage::new(4, 4).save(&plain)?;
    image::RgbImage::new(4, 4).save(&other)?;
    std::fs::write(&raw, b"stub")?;

    let saved_raw = EditParams {
        calibration: CameraCalibration::Adaptive,
        profile: RawProfile::Portrait,
        exposure: 0.25,
        ..EditParams::neutral()
    };
    write_sidecar_atomic(&raw, &SidecarFile::new(saved_raw.clone()))?;

    let mut state = AppState::default();
    state.open_path(&plain)?;
    state.set_exposure_live(1.5);
    assert!(state.commit_live_edit());
    state.toggle_target(1);
    state.toggle_target(2);
    assert_eq!(state.target_count(), 2);
    assert!(state.targeted(1));
    assert!(!state.targeted(0));
    let token = CancellationToken::new();
    let prepared = state.batch().prepare(&token)?;
    assert_eq!(state.apply_batch(prepared), 2);
    assert_eq!(state.target_count(), 0);

    state.select_index(1)?;
    let raw_params = state.live_params();
    assert_eq!(raw_params.exposure, 1.5);
    assert_eq!(raw_params.profile, RawProfile::Portrait);
    assert_eq!(raw_params.calibration, CameraCalibration::Adaptive);
    assert_eq!(raw_params.temperature, saved_raw.temperature);
    assert_eq!(
        raw_params.reference_temperature,
        saved_raw.reference_temperature
    );

    state.select_index(2)?;
    let plain_params = state.live_params();
    assert_eq!(plain_params.exposure, 1.5);
    assert_eq!(plain_params.profile, RawProfile::Linear);
    assert!(!plain_params.pending_reference);
    assert_eq!(state.live_params(), plain_params);

    state.select_index(0)?;
    state.toggle_target(1);
    let prepared = state.batch().prepare(&token)?;
    state.clear_targets();
    assert_eq!(state.apply_batch(prepared), 0);
    state.select_index(1)?;
    assert_eq!(state.live_params().exposure, 1.5);
    assert_eq!(state.live_params().profile, RawProfile::Portrait);
    Ok(())
}

#[test]
fn batch_prepare_assigns_pending_reference_to_unsaved_raw_and_respects_cancellation() -> TestResult
{
    let dir = tempfile::tempdir()?;
    let plain = dir.path().join("a.png");
    let raw = dir.path().join("b.nef");
    image::RgbImage::new(4, 4).save(&plain)?;
    std::fs::write(&raw, b"stub")?;
    let mut state = AppState::default();
    state.open_path(&plain)?;
    state.set_exposure_live(0.5);
    assert!(state.commit_live_edit());
    state.toggle_target(1);

    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert!(matches!(
        state.batch().prepare(&cancelled),
        Err(WorkflowError::Cancelled)
    ));

    let prepared = state.batch().prepare(&CancellationToken::new())?;
    assert_eq!(state.apply_batch(prepared), 1);
    state.select_index(1)?;
    let params = state.live_params();
    assert_eq!(params.exposure, 0.5);
    assert_eq!(params.calibration, CameraCalibration::Reconstruct);
    assert_eq!(params.profile, RawProfile::Camera);
    assert!(params.pending_reference);
    Ok(())
}

#[test]
fn target_selection_and_original_requests_handle_invalid_indices() -> TestResult {
    let dir = tempfile::tempdir()?;
    let a = dir.path().join("a.png");
    let b = dir.path().join("b.png");
    image::RgbImage::new(4, 4).save(&a)?;
    image::RgbImage::new(4, 4).save(&b)?;

    let mut empty = AppState::default();
    empty.request_original();
    empty.toggle_target(0);
    assert_eq!(empty.target_count(), 0);

    let mut state = AppState::default();
    state.open_path(&a)?;
    state.toggle_target(0);
    state.toggle_target(99);
    assert_eq!(state.target_count(), 0);
    state.toggle_target(1);
    assert!(state.targeted(1));
    assert_eq!(state.target_count(), 1);
    state.toggle_target(1);
    assert!(!state.targeted(1));
    state.toggle_target(1);
    state.clear_targets();
    assert_eq!(state.target_count(), 0);

    state.request_original();
    let requested = state.live_params().clone();
    assert!(requested.is_neutral());
    Ok(())
}

#[test]
fn queue_freezes_each_grade_reports_stages_and_preserves_existing_files() -> TestResult {
    let input = tempfile::tempdir()?;
    let out = tempfile::tempdir()?;
    let a = input.path().join("a.png");
    let b = input.path().join("b.png");
    for path in [&a, &b] {
        image::RgbImage::new(4, 4).save(path)?;
    }
    write_sidecar_atomic(
        &b,
        &SidecarFile::new(EditParams {
            exposure: 1.5,
            ..Default::default()
        }),
    )?;
    std::fs::write(out.path().join("a-Nokt.png"), b"keep")?;
    let mut state = AppState::default();
    state.open_directory(input.path())?;
    state.update_live(|p| p.exposure = -0.5);
    assert!(state.commit_live_edit());
    assert!(state.linear_ready_ids.is_empty());
    assert!(state.export_job().is_some());
    state.toggle_target(1);
    let targets = state.export_queue(ExportScope::Targets).ok_or("targets")?;
    let all = state.export_queue(ExportScope::Visible).ok_or("grid")?;
    state.clear_targets();
    state.update_live(|p| p.exposure = 2.);
    let mut stages = Vec::new();
    let mut grades = Vec::new();
    let report = all.run(
        out.path().to_owned(),
        &CancellationToken::new(),
        OutputDepth::Display8,
        "png",
        |i, n, _, stage| {
            assert_eq!(n, 2);
            stages.push((i, stage));
        },
        |_, p, _, _| {
            grades.push(p.exposure);
            Ok(vec![255; 64])
        },
    );
    assert_eq!(report.written.len(), 2);
    assert!(report.errors.is_empty());
    assert_eq!(grades, [-0.5, 1.5]);
    assert_eq!(stages.len(), 6);
    assert_eq!(
        &stages[..3],
        &[
            (1, ExportStage::Decode),
            (1, ExportStage::Render),
            (1, ExportStage::Write)
        ]
    );
    assert_eq!(std::fs::read(out.path().join("a-Nokt.png"))?, b"keep");
    assert_eq!(
        image::image_dimensions(out.path().join("a-Nokt-2.png"))?,
        (4, 4)
    );
    let token = CancellationToken::new();
    let cancelled = targets.run(
        out.path().to_owned(),
        &token,
        OutputDepth::Display8,
        "png",
        |_, _, _, _| {},
        |_, p, _, _| {
            assert_eq!(p.exposure, 1.5);
            token.cancel();
            Ok(vec![255; 64])
        },
    );
    assert_eq!(cancelled.total, 1);
    assert!(cancelled.cancelled);
    assert!(!out.path().join("b-Nokt-2.png").exists());
    Ok(())
}

#[test]
fn corrupt_file_does_not_drop_later_jobs() -> TestResult {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("a.png"), b"invalid")?;
    image::RgbImage::new(2, 2).save(dir.path().join("b.png"))?;
    let mut state = AppState::default();
    state.open_directory(dir.path())?;
    let queue = state.export_queue(ExportScope::Visible).ok_or("grid")?;
    let report = queue.run(
        dir.path().to_owned(),
        &CancellationToken::new(),
        OutputDepth::Display8,
        "jpg",
        |_, _, _, _| {},
        |_, _, _, _| Ok(vec![255; 16]),
    );
    assert_eq!(report.errors.len(), 1);
    assert_eq!(report.errors[0].0, "a.png");
    assert_eq!(report.written.len(), 1);
    assert_eq!(image::image_dimensions(&report.written[0])?, (2, 2));
    Ok(())
}

#[test]
fn selective_copy_paste_and_batch_sync_respect_chosen_groups() -> TestResult {
    let dir = tempfile::tempdir()?;
    let a = dir.path().join("a.png");
    let b = dir.path().join("b.png");
    let c = dir.path().join("c.png");
    for path in [&a, &b, &c] {
        image::RgbImage::new(4, 4).save(path)?;
    }
    let mut state = AppState::default();
    state.open_directory(dir.path())?;

    // Set rich adjustments on photo A across all groups.
    state.update_live(|p| {
        p.temperature = 6800.0;
        p.tint = 12.0;
        p.exposure = 1.1;
        p.contrast = 25.0;
        p.vibrance = 18.0;
        p.detail.clarity = 22.0;
        p.optics.red = 5.0;
        p.geometry.distortion = -8.0;
        p.crop = [0.05, 0.05, 0.05, 0.05];
        p.geometry.turns = 1;
    });
    assert!(state.commit_live_edit());
    state.add_mask(MaskKind::LinearGradient);
    state.update_active_mask_live(|m| m.adjustments.exposure = -0.8);
    assert!(state.commit_live_edit());

    let modified = state.active_modified_sync_groups();
    assert!(modified.white_balance && modified.tone && modified.color && modified.detail);
    assert!(modified.optics && modified.crop && modified.masks);

    // Copy only White Balance + Masks onto photo B.
    let wb_and_masks = nokt_types::SyncGroups {
        white_balance: true,
        masks: true,
        ..nokt_types::SyncGroups::none()
    };
    assert!(!state.copy_grade_with_groups(nokt_types::SyncGroups::none()));
    assert!(state.copy_grade_with_groups(wb_and_masks));
    assert_eq!(state.copied_groups(), wb_and_masks);

    state.select_index(1)?;
    assert!(state.paste_grade());
    assert_eq!(state.live_params().temperature, 6800.0);
    assert_eq!(state.live_params().tint, 12.0);
    assert_eq!(state.live_params().masks.len(), 1);
    assert_eq!(state.live_params().exposure, 0.0);
    assert_eq!(state.live_params().crop, [0.0; 4]);
    assert!(state.undo().is_some());
    assert!(state.live_params().masks.is_empty());

    // Batch sync Tone + Optics + Crop from A to B and C.
    state.select_index(0)?;
    state.toggle_target(1);
    state.toggle_target(2);
    let tone_optics_crop = nokt_types::SyncGroups {
        tone: true,
        optics: true,
        crop: true,
        ..nokt_types::SyncGroups::none()
    };
    let prepared = state
        .batch_with_groups(tone_optics_crop)
        .prepare(&CancellationToken::new())?;
    assert_eq!(state.apply_batch(prepared), 2);

    for idx in [1, 2] {
        state.select_index(idx)?;
        let p = state.live_params();
        assert_eq!(p.exposure, 1.1);
        assert_eq!(p.optics.red, 5.0);
        assert_eq!(p.geometry.distortion, -8.0);
        assert_eq!(p.crop, [0.05, 0.05, 0.05, 0.05]);
        assert_eq!(p.geometry.turns, 1);
        // Excluded groups remain untouched.
        assert_eq!(p.temperature, nokt_types::TEMPERATURE_NEUTRAL);
        assert_eq!(p.detail.clarity, 0.0);
        assert!(p.masks.is_empty());
    }
    Ok(())
}
