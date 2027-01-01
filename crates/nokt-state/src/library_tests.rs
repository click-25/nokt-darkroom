use std::path::PathBuf;
use std::sync::Arc;

use super::*;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn save_png(path: &std::path::Path, width: u32, height: u32) -> TestResult {
    image::RgbImage::from_pixel(width, height, image::Rgb([120, 130, 140])).save(path)?;
    Ok(())
}

fn cube_text() -> &'static str {
    "LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n"
}

#[test]
fn marks_favorite_and_rejection_are_mutually_exclusive_and_drive_grid_filters() -> TestResult {
    let dir = tempfile::tempdir()?;
    for name in ["a.png", "b.png", "c.png"] {
        save_png(&dir.path().join(name), 8, 8)?;
    }
    let token = CancellationToken::new();
    let mut state = AppState::default();
    state.open_folder(scan_folder(dir.path(), &token).ok_or("cancelled")??)?;
    let ids: Vec<PhotoId> = state.entries().iter().map(|e| e.id).collect();
    assert_eq!(state.marks(ids[0]), (0, false, false));

    state.mark(99);
    assert_eq!(state.marks(ids[0]), (0, false, false));
    state.mark(4);
    state.mark(6);
    assert_eq!(state.marks(ids[0]), (4, true, false));
    state.mark(7);
    assert_eq!(state.marks(ids[0]), (4, false, true));
    state.mark(6);
    assert_eq!(state.marks(ids[0]), (4, true, false));
    state.mark(5);
    assert_eq!(state.marks(ids[0]), (5, true, false));

    state.select_index(1)?;
    state.mark(2);
    state.mark(6);
    state.select_index(2)?;
    state.mark(1);
    state.mark(7);

    for (minimum, expected) in [
        (0, vec![0, 1, 2]),
        (1, vec![0, 1, 2]),
        (2, vec![0, 1]),
        (3, vec![0]),
        (4, vec![0]),
        (5, vec![0]),
        (99, vec![0]),
    ] {
        state.filter_rating(minimum);
        assert_eq!(state.minimum_rating(), minimum.min(5));
        assert_eq!(state.grid(), expected, "minimum {minimum}");
    }
    state.filter_rating(0);
    for (flag, expected) in [
        (LibraryFlag::Favorites, vec![0, 1]),
        (LibraryFlag::Rejected, vec![2]),
        (LibraryFlag::HideRejected, vec![0, 1]),
        (LibraryFlag::All, vec![0, 1, 2]),
    ] {
        state.filter_flag(flag);
        assert_eq!(state.flag_filter(), flag);
        assert_eq!(state.grid(), expected, "flag {flag:?}");
    }
    assert_eq!(state.marks(ids[2]), (1, false, true));
    Ok(())
}

#[test]
fn ensure_visible_and_step_grid_handle_empty_filtered_and_edge_positions() -> TestResult {
    let mut empty = AppState::default();
    assert!(empty.step_grid(true)?.is_none());
    assert!(!empty.ensure_visible()?);

    let dir = tempfile::tempdir()?;
    for name in ["a.png", "b.png", "c.png"] {
        save_png(&dir.path().join(name), 8, 8)?;
    }
    let token = CancellationToken::new();
    let mut state = AppState::default();
    state.open_folder(scan_folder(dir.path(), &token).ok_or("cancelled")??)?;

    assert!(state.step_grid(false)?.is_none());
    assert_eq!(state.active_index(), Some(0));
    state.step_grid(true)?;
    assert_eq!(state.active_index(), Some(1));
    state.step_grid(true)?;
    assert_eq!(state.active_index(), Some(2));
    assert!(state.step_grid(true)?.is_none());
    assert_eq!(state.active_index(), Some(2));

    state.select_index(1)?;
    state.mark(3);
    state.filter_rating(1);
    assert_eq!(state.grid(), vec![1]);
    assert!(!state.ensure_visible()?);
    state.select_index(0)?;
    assert!(state.ensure_visible()?);
    assert_eq!(state.active_index(), Some(1));

    state.filter_rating(5);
    assert!(state.grid().is_empty());
    assert!(!state.ensure_visible()?);

    state.filter_rating(0);
    state.select_index(0)?;
    state.mark(3);
    state.select_index(1)?;
    state.mark(0);
    state.select_index(2)?;
    state.mark(4);
    state.filter_rating(2);
    assert_eq!(state.grid(), vec![0, 2]);
    state.select_index(0)?;
    state.step_grid(true)?;
    assert_eq!(state.active_index(), Some(2));
    state.step_grid(false)?;
    assert_eq!(state.active_index(), Some(0));
    Ok(())
}

#[test]
fn snapshots_add_apply_delete_and_persist_with_marks() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("photo.png");
    save_png(&path, 8, 8)?;
    let mut state = AppState::default();
    state.open_path(&path)?;
    state.mark(5);
    state.mark(6);

    state.set_exposure_live(1.0);
    assert!(state.commit_live_edit());
    state.snapshot(-1, false);
    state.set_exposure_live(2.0);
    assert!(state.commit_live_edit());
    state.snapshot(-1, false);
    assert_eq!(state.snapshots().len(), 2);
    assert_eq!(state.snapshots()[0].params.exposure, 1.0);
    assert_eq!(state.snapshots()[1].params.exposure, 2.0);

    state.snapshot(0, false);
    assert_eq!(state.live_params().exposure, 1.0);
    assert!(state.undo().is_some());
    assert_eq!(state.live_params().exposure, 2.0);

    state.snapshot(0, true);
    assert_eq!(state.snapshots().len(), 1);
    assert_eq!(state.snapshots()[0].params.exposure, 2.0);
    state.snapshot(42, false);
    assert_eq!(state.snapshots().len(), 1);
    state.save_active_sidecar()?;

    let mut reopened = AppState::default();
    reopened.open_path(&path)?;
    let id = reopened.active_entry().ok_or("missing entry")?.id;
    assert_eq!(reopened.marks(id), (5, true, false));
    assert_eq!(reopened.snapshots().len(), 1);
    assert_eq!(reopened.snapshots()[0].params.exposure, 2.0);
    assert_eq!(reopened.live_params().exposure, 2.0);
    Ok(())
}

#[test]
fn named_snapshots_create_rename_restore_delete_and_persist() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("portrait.png");
    save_png(&path, 8, 8)?;
    let mut state = AppState::default();
    state.open_path(&path)?;

    state.set_exposure_live(0.75);
    assert!(state.commit_live_edit());
    let first = state
        .create_snapshot("  Warm   Daylight  ")
        .ok_or("first snapshot")?;
    assert_eq!(first, 0);
    assert_eq!(state.snapshots()[0].name, "Warm Daylight");

    state.set_exposure_live(-0.5);
    assert!(state.commit_live_edit());
    let second = state.create_snapshot("").ok_or("second snapshot")?;
    assert_eq!(second, 1);
    assert_eq!(state.snapshots()[1].display_name(1, true), "快照 2");
    assert_eq!(state.snapshots()[1].display_name(1, false), "Snapshot 2");

    assert!(state.rename_snapshot(1, "Moody Dusk"));
    assert!(!state.rename_snapshot(1, "Moody Dusk"));
    assert!(!state.rename_snapshot(99, "Out of bounds"));
    assert_eq!(state.snapshots()[1].name, "Moody Dusk");

    assert!(state.restore_snapshot(0));
    assert_eq!(state.live_params().exposure, 0.75);
    assert!(state.undo().is_some());
    assert_eq!(state.live_params().exposure, -0.5);

    state.save_active_sidecar()?;
    let mut reopened = AppState::default();
    reopened.open_path(&path)?;
    assert_eq!(reopened.snapshots().len(), 2);
    assert_eq!(reopened.snapshots()[0].name, "Warm Daylight");
    assert_eq!(reopened.snapshots()[1].name, "Moody Dusk");

    assert!(reopened.delete_snapshot(0));
    assert_eq!(reopened.snapshots().len(), 1);
    assert_eq!(reopened.snapshots()[0].name, "Moody Dusk");
    Ok(())
}

#[test]
fn preset_round_trip_scopes_global_grade_clamps_and_rejects_bad_files() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("grade.png");
    save_png(&path, 8, 8)?;
    let mut state = AppState::default();
    state.open_path(&path)?;
    state.update_live(|p| {
        p.exposure = 1.25;
        p.temperature = 7200.0;
        p.tint = 15.0;
        p.contrast = 25.0;
        p.crop = [0.1, 0.0, 0.0, 0.0];
        p.geometry.turns = 1;
        p.hsl.get_mut(HslChannel::Red).luminance = 20.0;
        p.lut_path = Some("look.cube".into());
        p.lut_intensity = 40.0;
    });
    state.add_mask(MaskKind::RadialGradient);
    let preset = Preset::new(state.live_params());
    assert_eq!(preset.lut_path(), Some("look.cube"));

    let base = dir.path().join("look");
    preset.save(base.clone())?;
    let saved = base.with_extension("json");
    assert!(saved.is_file());
    assert!(preset.save(saved.clone()).is_err());
    assert!(preset.save(dir.path().join("look.txt")).is_err());
    assert!(preset.save(dir.path().join("look.nokt.json")).is_err());

    let loaded = Preset::load(&saved)?;
    let mut loaded_state = AppState::default();
    loaded_state.apply_preset(&loaded);
    let loaded_params = loaded_state.live_params();
    assert_eq!(loaded_params.exposure, 1.25);
    assert_eq!(loaded_params.contrast, 25.0);
    assert_eq!(loaded_params.lut_path.as_deref(), Some("look.cube"));
    assert_eq!(loaded_params.lut_intensity, 40.0);
    assert_eq!(loaded_params.hsl.get(HslChannel::Red).luminance, 20.0);
    assert!(loaded_params.masks.is_empty());
    assert_eq!(loaded_params.crop, [0.0; 4]);
    assert_eq!(loaded_params.geometry, nokt_types::Geometry::default());
    assert_eq!(loaded_params.temperature, 5500.0);
    assert_eq!(loaded_params.tint, 0.0);

    let wild = Preset::new(&EditParams {
        exposure: 99.0,
        temperature: 15_000.0,
        ..EditParams::neutral()
    });
    let wild_path = dir.path().join("wild.json");
    wild.save(wild_path.clone())?;
    let wild_loaded = Preset::load(&wild_path)?;
    let mut wild_state = AppState::default();
    wild_state.apply_preset(&wild_loaded);
    assert_eq!(wild_state.live_params().exposure, 4.0);

    let mut value = serde_json::to_value(&preset)?;
    value["schema_version"] = serde_json::json!(2);
    let wrong_version = dir.path().join("version.json");
    std::fs::write(&wrong_version, serde_json::to_vec(&value)?)?;
    assert!(Preset::load(&wrong_version).is_err());

    let broken = dir.path().join("broken.json");
    std::fs::write(&broken, b"{ not json")?;
    assert!(Preset::load(&broken).is_err());
    assert!(Preset::load(&dir.path().join("missing.json")).is_err());

    let mut apply_target = AppState::default();
    apply_target.open_path(&path)?;
    apply_target.set_crop([0.2, 0.0, 0.0, 0.0]);
    apply_target.set_framing(
        [0.2, 0.0, 0.0, 0.0],
        nokt_types::Geometry {
            turns: 1,
            ..nokt_types::Geometry::default()
        },
    );
    let target_id = apply_target.active_entry().ok_or("entry")?.id;
    apply_target.add_mask(MaskKind::RadialGradient);
    apply_target.set_temperature_live(6400.0);
    apply_target.apply_preset(&loaded);
    assert_eq!(apply_target.live_params().exposure, 1.25);
    assert_eq!(apply_target.live_params().temperature, 6400.0);
    assert_eq!(apply_target.live_params().crop, [0.2, 0.0, 0.0, 0.0]);
    assert_eq!(apply_target.live_params().geometry.turns, 1);
    assert_eq!(apply_target.live_params().masks.len(), 1);
    assert_eq!(apply_target.active_entry().map(|e| e.id), Some(target_id));
    Ok(())
}

#[test]
fn scan_folder_handles_broken_sidecars_strictly_and_non_strictly() -> TestResult {
    let dir = tempfile::tempdir()?;
    let a = dir.path().join("a.png");
    let b = dir.path().join("b.png");
    save_png(&a, 8, 8)?;
    save_png(&b, 8, 8)?;
    std::fs::write(dir.path().join("a.png.nokt.json"), b"{")?;
    let token = CancellationToken::new();

    let strict = scan_folder(&a, &token);
    assert!(matches!(strict, Some(Err(_))));
    let folder = scan_folder(dir.path(), &token).ok_or("cancelled")??;
    let mut state = AppState::default();
    state.open_folder(folder)?;
    assert_eq!(state.active_index(), Some(1));
    assert!(state.select_index(0).is_err());
    assert_eq!(state.active_index(), Some(1));

    std::fs::write(dir.path().join("b.png.nokt.json"), b"{")?;
    let all_broken = scan_folder(dir.path(), &token);
    assert!(matches!(
        all_broken,
        Some(Err(StateError::UnreadableSidecar(_)))
    ));

    token.cancel();
    assert!(scan_folder(dir.path(), &token).is_none());
    Ok(())
}

#[test]
fn folder_scan_preloads_sidecar_and_snapshot_luts_while_ignoring_missing_ones() -> TestResult {
    let dir = tempfile::tempdir()?;
    let photo = dir.path().join("lut.png");
    save_png(&photo, 8, 8)?;
    let cube_one = dir.path().join("one.cube");
    let cube_two = dir.path().join("two.cube");
    std::fs::write(&cube_one, cube_text())?;
    std::fs::write(&cube_two, cube_text())?;
    let lut = Arc::new(load_cube_lut(&cube_one)?);
    let one = cube_one.to_string_lossy().into_owned();
    let two = cube_two.to_string_lossy().into_owned();
    let missing = dir
        .path()
        .join("missing.cube")
        .to_string_lossy()
        .into_owned();

    let token = CancellationToken::new();
    let mut origin = AppState::default();
    origin.open_folder(scan_folder(&photo, &token).ok_or("cancelled")??)?;
    origin.update_live(|p| p.lut_path = Some(two.clone()));
    origin.snapshot(-1, false);
    origin.set_active_lut(one.clone(), lut);
    origin.save_active_sidecar()?;

    let mut restored = AppState::default();
    let folder = scan_folder(&photo, &token).ok_or("cancelled")??;
    restored.open_folder(folder)?;
    assert_eq!(
        restored.live_params().lut_path.as_deref(),
        Some(one.as_str())
    );
    assert!(restored.active_lut().is_some());
    assert_eq!(restored.snapshots().len(), 1);
    restored.snapshot(0, false);
    assert_eq!(
        restored.live_params().lut_path.as_deref(),
        Some(two.as_str())
    );
    assert!(restored.active_lut().is_some());

    origin.update_live(|p| p.lut_path = Some(missing.clone()));
    assert!(origin.commit_live_edit());
    origin.save_active_sidecar()?;
    let mut missing_lut = AppState::default();
    missing_lut.open_folder(scan_folder(&photo, &token).ok_or("cancelled")??)?;
    assert_eq!(
        missing_lut.live_params().lut_path.as_deref(),
        Some(missing.as_str())
    );
    assert!(missing_lut.active_lut().is_none());
    Ok(())
}

#[test]
fn reopening_same_folder_keeps_existing_history_and_marks() -> TestResult {
    let dir = tempfile::tempdir()?;
    let a = dir.path().join("a.png");
    save_png(&a, 8, 8)?;
    save_png(&dir.path().join("b.png"), 8, 8)?;
    let token = CancellationToken::new();
    let mut state = AppState::default();
    state.open_folder(scan_folder(dir.path(), &token).ok_or("cancelled")??)?;
    state.mark(4);
    state.set_exposure_live(1.0);
    assert!(state.commit_live_edit());

    state.open_folder(scan_folder(dir.path(), &token).ok_or("cancelled")??)?;
    assert_eq!(state.live_params().exposure, 1.0);
    assert_eq!(state.marks(state.active_entry().ok_or("entry")?.id).0, 4);
    assert!(state.can_undo());
    assert_eq!(state.undo().map(|p| p.exposure), Some(0.0));
    Ok(())
}

#[test]
fn invalid_lut_files_and_preset_paths_report_structured_errors() -> TestResult {
    let dir = tempfile::tempdir()?;
    let invalid_utf8 = dir.path().join("binary.cube");
    std::fs::write(&invalid_utf8, [0xFF_u8, 0xFE, 0x00])?;
    assert!(matches!(
        load_cube_lut(&invalid_utf8),
        Err(StateError::InvalidLut(_))
    ));
    let invalid_cube = dir.path().join("bad.cube");
    std::fs::write(&invalid_cube, b"LUT_1D_SIZE 8\n")?;
    assert!(matches!(
        load_cube_lut(&invalid_cube),
        Err(StateError::InvalidLut(_))
    ));
    assert!(matches!(
        load_cube_lut(&dir.path().join("missing.cube")),
        Err(StateError::Io(_))
    ));
    let huge = dir.path().join("huge.cube");
    let file = std::fs::File::create(&huge)?;
    file.set_len(16 * 1024 * 1024 + 1)?;
    assert!(matches!(
        load_cube_lut(&huge),
        Err(StateError::InvalidLut(message)) if message.contains("16 MiB")
    ));

    let mut state = AppState::default();
    assert!(state.save_active_sidecar()?.is_none());
    let path: PathBuf = dir.path().join("empty.cube");
    std::fs::write(&path, cube_text())?;
    let lut = Arc::new(load_cube_lut(&path)?);
    state.update_live(|p| p.lut_intensity = 0.0);
    state.set_active_lut("virtual".into(), Arc::clone(&lut));
    assert_eq!(state.live_params().lut_intensity, 100.0);
    state.update_live(|p| p.lut_intensity = 35.0);
    state.set_active_lut("virtual".into(), Arc::clone(&lut));
    assert_eq!(state.live_params().lut_intensity, 35.0);
    state.cache_lut("cached.cube".into(), Arc::clone(&lut));
    state.update_live(|p| p.lut_path = Some("cached.cube".into()));
    assert!(
        state
            .active_lut()
            .is_some_and(|cached| Arc::ptr_eq(&cached, &lut))
    );
    Ok(())
}
