use super::*;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn builtin_presets_are_unique_clamped_and_localized() {
    let zh = builtin_grading_presets(true);
    let en = builtin_grading_presets(false);
    assert_eq!(zh.len(), en.len());
    assert!(zh.len() >= 6);
    let mut ids = std::collections::HashSet::new();
    for (a, b) in zh.iter().zip(&en) {
        assert!(a.builtin && b.builtin);
        assert_eq!(a.id, b.id);
        assert!(ids.insert(a.id.clone()));
        assert!(!a.name.is_empty() && !b.name.is_empty());
        assert_ne!(a.name, b.name);
        assert_eq!(a.grade, b.grade);
        assert_eq!(a.grade.clone().clamped(), a.grade);
        assert!(!a.grade.is_neutral());
    }
}

#[test]
fn preset_store_saves_renames_deletes_imports_and_skips_corrupt_files() -> TestResult {
    let dir = tempfile::tempdir()?;
    let store = PresetStore::new(dir.path().join("presets"));
    assert!(store.load_all()?.is_empty());

    let mut grade = EditParams::neutral();
    grade.exposure = 0.85;
    grade.contrast = 20.0;
    grade.temperature = 7200.0;
    grade.crop = [0.2, 0.0, 0.0, 0.0];

    let saved = store.save_user_preset("  Warm\tFilm  ", &grade)?;
    assert_eq!(saved.name, "Warm Film");
    assert!(!saved.builtin);
    assert_eq!(saved.grade.exposure, 0.85);
    assert_eq!(saved.grade.temperature, nokt_types::TEMPERATURE_NEUTRAL);
    assert_eq!(saved.grade.crop, [0.0; 4]);

    // Corrupt file alongside valid preset should be skipped without failing load_all.
    std::fs::write(store.dir().join("broken.preset.json"), b"{ bad json")?;
    std::fs::write(store.dir().join("photo.jpg.nokt.json"), b"{}")?;

    let loaded = store.load_all()?;
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].id, saved.id);
    assert_eq!(loaded[0].name, "Warm Film");

    let renamed = store.rename_user_preset(&saved.id, "Sunset Glow")?;
    assert_eq!(renamed.id, saved.id);
    assert_eq!(renamed.name, "Sunset Glow");
    assert_eq!(store.load_all()?[0].name, "Sunset Glow");

    // Import legacy v1 single-file preset into the library directory.
    let legacy_path = dir.path().join("Legacy Look.preset.json");
    crate::Preset::new(&EditParams {
        saturation: 24.0,
        ..EditParams::neutral()
    })
    .save(legacy_path.clone())?;
    let imported = store.import_external_file(&legacy_path)?;
    assert_eq!(imported.name, "Legacy Look");
    assert_eq!(imported.grade.saturation, 24.0);
    assert_eq!(store.load_all()?.len(), 2);

    // Reject path traversal identifiers.
    assert!(store.rename_user_preset("../escape", "Bad").is_err());
    assert!(store.delete_user_preset("../escape").is_err());

    assert!(store.delete_user_preset(&saved.id)?);
    assert!(!store.delete_user_preset(&saved.id)?);
    assert_eq!(store.load_all()?.len(), 1);
    Ok(())
}

#[test]
fn preset_audition_strength_drag_commit_reset_and_undo_behave_cleanly() {
    let mut state = AppState::default();
    state.set_temperature_live(6400.0);
    state.set_exposure_live(0.4);
    assert!(state.commit_live_edit());

    let preset_a = GradingPreset {
        id: "user_a".into(),
        name: "Preset A".into(),
        builtin: false,
        grade: EditParams {
            exposure: 1.4,
            contrast: 30.0,
            detail: nokt_types::Detail {
                clarity: 40.0,
                ..nokt_types::Detail::default()
            },
            ..EditParams::neutral()
        },
    };
    let preset_b = GradingPreset {
        id: "user_b".into(),
        name: "Preset B".into(),
        builtin: false,
        grade: EditParams {
            exposure: -0.6,
            saturation: 50.0,
            ..EditParams::neutral()
        },
    };

    assert!(state.apply_grading_preset(&preset_a));
    assert_eq!(state.active_preset_id(), Some("user_a"));
    assert_eq!(state.active_preset_strength_percent(), 100.0);
    assert!((state.live_params().exposure - 1.4).abs() < 1e-4);
    assert_eq!(state.live_params().temperature, 6400.0);

    // Drag preset intensity to 50% (between base 0.4 and target 1.4 -> 0.9; clarity 0 -> 20).
    assert!(state.preview_preset_strength(50.0));
    assert!((state.live_params().exposure - 0.9).abs() < 1e-4);
    assert!((state.live_params().detail.clarity - 20.0).abs() < 1e-4);
    assert!(state.commit_preset_strength());
    assert_eq!(state.active_preset_id(), Some("user_a"));

    // Reset intensity returns to 100%.
    assert!(state.reset_preset_strength());
    assert!((state.live_params().exposure - 1.4).abs() < 1e-4);
    assert_eq!(state.active_preset_strength_percent(), 100.0);

    // Auditioning a second preset uses the original pre-preset baseline (not stacked).
    assert!(state.apply_grading_preset(&preset_b));
    assert_eq!(state.active_preset_id(), Some("user_b"));
    assert!((state.live_params().exposure - (-0.6)).abs() < 1e-4);
    assert_eq!(state.live_params().contrast, 0.0);
    assert_eq!(state.live_params().detail.clarity, 0.0);

    // Half strength on preset_b blends against original base (0.4 -> -0.6 => -0.1).
    assert!(state.preview_preset_strength(50.0));
    assert!((state.live_params().exposure - (-0.1)).abs() < 1e-4);
    assert!(state.commit_preset_strength());

    // Manual edit invalidates the active preset session.
    state.set_contrast_live(15.0);
    assert_eq!(state.active_preset_id(), None);
    assert!(!state.preview_preset_strength(20.0));

    // Undo steps cleanly back through history.
    assert!(state.commit_live_edit());
    assert!(state.undo().is_some());
    assert!((state.live_params().exposure - (-0.1)).abs() < 1e-4);

    // RGB channel curve edits also invalidate any live preset session.
    assert!(state.apply_grading_preset(&preset_a));
    assert_eq!(state.active_preset_id(), Some("user_a"));
    assert_eq!(state.channel_edit(0, -1, 0.5, 0.7, false), 0);
    assert_eq!(state.active_preset_id(), None);
    assert!(!state.preview_preset_strength(25.0));
}

#[test]
fn preset_save_replacing_overwrites_existing_json_while_protecting_sidecars() -> TestResult {
    let dir = tempfile::tempdir()?;
    let target = dir.path().join("custom.preset.json");
    let first = crate::Preset::new(&EditParams {
        exposure: 0.5,
        ..EditParams::neutral()
    });
    let second = crate::Preset::new(&EditParams {
        exposure: -1.0,
        ..EditParams::neutral()
    });
    first.save(target.clone())?;
    assert!(second.save(target.clone()).is_err());
    second.save_replacing(target.clone())?;
    let loaded = crate::Preset::load(&target)?;
    let mut state = AppState::default();
    state.apply_preset(&loaded);
    assert_eq!(state.live_params().exposure, -1.0);
    assert!(
        second
            .save_replacing(dir.path().join("photo.nef.nokt.json"))
            .is_err()
    );
    Ok(())
}
