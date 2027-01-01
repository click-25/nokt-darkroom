use super::*;
type ResultTest = Result<(), Box<dyn std::error::Error>>;
#[test]
fn folder_marks_snapshots_and_presets_round_trip() -> ResultTest {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("a.png");
    let other = dir.path().join("b.png");
    for file in [&path, &other] {
        image::RgbImage::new(16, 16).save(file)?;
    }
    let mut s = AppState::default();
    let token = CancellationToken::new();
    let scan = || scan_folder(dir.path(), &token).ok_or("cancel");
    s.open_folder(scan()??)?;
    s.mark(4);
    s.mark(6);
    s.channel_edit(0, -1, 0.5, 0.7, false);
    s.commit_live_edit();
    s.snapshot(-1, false);
    s.add_mask(MaskKind::Brush);
    assert!(s.paint([0.1, 0.3, 0.5, 0.7]));
    s.commit_live_edit();
    s.seek(1);
    assert!(s.live_params.masks.is_empty());
    s.seek(3);
    assert_eq!(s.live_params.masks[0].strokes.len(), 1);
    s.save_active_sidecar()?;
    let preset = dir.path().join("grade.preset.json");
    Preset::new(s.live_params()).save(preset.clone())?;
    assert!(Preset::new(s.live_params()).save(preset.clone()).is_err());
    let mut s = AppState::default();
    s.open_folder(scan()??)?;
    assert_eq!(s.snapshots().len(), 1);
    assert_eq!(s.live_params.masks[0].strokes.len(), 1);
    s.snapshot(0, false);
    assert!(s.live_params.masks.is_empty());
    s.undo();
    assert_eq!(s.live_params.masks.len(), 1);
    s.select_index(1)?;
    s.mark(7);
    s.filter_rating(4);
    assert_eq!(s.grid(), &[0]);
    s.filter_rating(5);
    assert!(s.grid().is_empty());
    s.filter_rating(0);
    for (flag, indices) in [
        (LibraryFlag::Favorites, vec![0]),
        (LibraryFlag::Rejected, vec![1]),
        (LibraryFlag::HideRejected, vec![0]),
    ] {
        s.filter_flag(flag);
        assert_eq!(s.grid(), indices);
    }
    s.set_crop([0.1, 0., 0., 0.]);
    s.apply_preset(&Preset::load(&preset)?);
    assert_eq!(s.live_params.crop[0], 0.1);
    assert!(s.live_params.masks.is_empty());
    assert_eq!(s.live_params.channels[0], [[0.5, 0.7]]);
    s.channel_edit(0, 0, 0., 0., true);
    assert!(s.live_params.channels[0].is_empty());
    Ok(())
}
#[test]
fn white_balance_and_color_pick_use_linear_source() -> ResultTest {
    let d = tempfile::tempdir()?;
    let path = d.path().join("test.png");
    image::RgbImage::from_pixel(8, 8, image::Rgb([130, 119, 109])).save(&path)?;
    let mut s = AppState::default();
    s.open_path(&path)?;
    for _ in 0..200 {
        s.poll_decode_events();
        if s.is_active_linear_ready() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    s.add_mask(MaskKind::ColorRange);
    assert!(s.sample_photo([0.5; 2], false));
    let rgb = s.live_params.masks[0].sample;
    assert!(s.sample_photo([0.5; 2], true));
    let p = s.live_params();
    let gains = nokt_color::white_balance_multipliers_relative(
        p.temperature,
        p.reference_temperature,
        p.tint,
    );
    let gray = rgb[1] * gains[1];
    assert!((rgb[0] * gains[0] - gray).abs() < 0.001);
    assert!((rgb[2] * gains[2] - gray).abs() < 0.001);
    Ok(())
}

#[test]
fn damaged_neighbor_cannot_block_or_receive_edits() -> ResultTest {
    let dir = tempfile::tempdir()?;
    for name in ["a.png", "b.png"] {
        image::RgbImage::new(4, 4).save(dir.path().join(name))?;
    }
    let broken = dir.path().join("a.png.nokt.json");
    std::fs::write(&broken, b"{")?;
    let mut state = AppState::default();
    state.open_path(dir.path())?;
    assert_eq!(state.active_index(), Some(1));
    assert!(state.select_index(0).is_err());
    assert_eq!(state.active_index(), Some(1));
    state.mark(5);
    state.save_active_sidecar()?;
    assert_eq!(std::fs::read(broken)?, b"{");
    Ok(())
}

#[test]
fn navigation_skips_unavailable_sidecar_neighbors() -> ResultTest {
    let dir = tempfile::tempdir()?;
    for name in ["a.png", "b.png", "c.png"] {
        image::RgbImage::new(4, 4).save(dir.path().join(name))?;
    }
    std::fs::write(dir.path().join("b.png.nokt.json"), b"{")?;
    let mut state = AppState::default();
    state.open_path(dir.path())?;
    assert_eq!(state.active_index(), Some(0));

    state.select_next()?;
    assert_eq!(state.active_index(), Some(2));
    state.select_prev()?;
    assert_eq!(state.active_index(), Some(0));

    state.reset_library_filters();
    state.select_next()?;
    assert_eq!(state.active_index(), Some(2));
    state.step_grid(false)?;
    assert_eq!(state.active_index(), Some(0));
    Ok(())
}

#[test]
fn master_curve_edit_materializes_and_quick_zone_controls_override() -> ResultTest {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("curve.png");
    image::RgbImage::new(4, 4).save(&path)?;
    let mut state = AppState::default();
    state.open_path(&path)?;
    assert!(state.live_params().master_curve.is_empty());
    let index = state.master_curve_edit(-1, 0.4, 0.7, false);
    assert!(index >= 0);
    assert_eq!(state.live_params().master_curve.len(), 3);
    assert_eq!(state.live_params().master_curve[index as usize], [0.4, 0.7]);
    assert!(state.live_params().tone_curve.is_identity());
    assert!(state.commit_live_edit());
    assert!(state.undo().is_some());
    assert!(state.live_params().master_curve.is_empty());
    assert!(state.redo().is_some());
    assert_eq!(state.live_params().master_curve.len(), 3);
    state.set_curve_blacks_live(12.0);
    assert!(state.live_params().master_curve.is_empty());
    assert_eq!(state.live_params().tone_curve.blacks, 12.0);
    Ok(())
}

#[test]
fn lut_selection_history_and_export_capture() -> ResultTest {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("lut.png");
    image::RgbImage::new(4, 4).save(&path)?;
    let mut state = AppState::default();
    state.open_path(&path)?;
    let id = state.active_entry().ok_or("missing entry")?.id;
    state.linear_ready_ids.insert(id);
    let mut cube = String::from("LUT_3D_SIZE 2\n");
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                cube.push_str(&format!("{b} {g} {r}\n"));
            }
        }
    }
    let lut = Arc::new(nokt_color::lut::parse_cube(&cube)?);
    state.set_active_lut("virtual.cube".into(), Arc::clone(&lut));
    assert_eq!(
        state.live_params().lut_path.as_deref(),
        Some("virtual.cube")
    );
    assert!(state.active_lut().is_some());
    let job = state.export_job().ok_or("missing export job")?;
    assert!(job.lut().is_some());
    assert!(state.undo().is_some());
    assert!(state.live_params().lut_path.is_none());
    assert!(state.active_lut().is_none());
    assert!(state.redo().is_some());
    assert!(state.active_lut().is_some());
    state.clear_active_lut();
    assert!(state.live_params().lut_path.is_none());
    Ok(())
}

#[test]
fn opening_another_folder_prunes_previous_per_photo_state() -> ResultTest {
    let root = tempfile::tempdir()?;
    let first = root.path().join("first");
    let second = root.path().join("second");
    std::fs::create_dir_all(&first)?;
    std::fs::create_dir_all(&second)?;
    image::RgbImage::new(4, 4).save(first.join("a.png"))?;
    image::RgbImage::new(4, 4).save(second.join("b.png"))?;
    let token = CancellationToken::new();
    let mut state = AppState::default();

    state.open_folder(scan_folder(&first, &token).ok_or("first scan")??)?;
    let old_id = state.active_entry().ok_or("first entry")?.id;
    state.mark(5);
    state.snapshot(-1, false);
    state.linear_ready_ids.insert(old_id);

    state.open_folder(scan_folder(&second, &token).ok_or("second scan")??)?;
    assert!(!state.histories.contains_key(&old_id));
    assert!(!state.library.contains_key(&old_id));
    assert!(!state.has_saved_sidecar.contains_key(&old_id));
    assert!(!state.linear_ready_ids.contains(&old_id));
    Ok(())
}
