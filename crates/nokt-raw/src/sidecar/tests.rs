use nokt_types::{EditParams, HslChannel, MaskKind, MaskLayer, SplitToningParams};

use super::*;

#[test]
fn old_vignette_and_new_repairs_round_trip_without_touching_the_source()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let photo = dir.path().join("spot.nef");
    std::fs::write(&photo, b"camera payload")?;
    std::fs::write(legacy_path(&photo),br#"{"schema_version":12,"params":{"temperature":5500,"tint":0,"exposure":0,"contrast":0,"vignette":-40}}"#)?;
    let mut sidecar = read_sidecar(&photo)?.ok_or("missing legacy sidecar")?;
    assert_eq!(sidecar.params.vignette, -40.);
    assert_eq!(sidecar.params.vignette_shape, Default::default());
    assert!(sidecar.params.repairs.is_empty());
    sidecar.params.grain.amount = 72.;
    sidecar.params.vignette_shape.midpoint = 65.;
    sidecar.params.defringe.green = 18.;
    sidecar.params.repairs.push(nokt_types::RepairSpot {
        mode: nokt_types::RepairMode::Clone,
        ..Default::default()
    });
    sidecar
        .params
        .repairs
        .push(nokt_types::RepairSpot::default());
    write_sidecar_atomic(&photo, &sidecar)?;
    assert_eq!(read_sidecar(&photo)?, Some(sidecar));
    assert_eq!(std::fs::read(&photo)?, b"camera payload");
    Ok(())
}

#[test]
fn atomic_sidecar_v10_roundtrip_with_masks_leaves_original_untouched()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let photo = dir.path().join("DSC_0042.NEF");
    let original_bytes = b"READ_ONLY_RAW_PAYLOAD";
    std::fs::write(&photo, original_bytes)?;

    assert!(read_sidecar(&photo)?.is_none());

    let mut sky_mask = MaskLayer::new_default(1, MaskKind::LinearGradient);
    sky_mask.adjustments.exposure = -0.8;
    sky_mask.adjustments.temp_shift = -25.0;

    let mut p1 = EditParams {
        exposure: 1.25,
        temperature: 6200.0,
        tint: 5.0,
        contrast: 20.0,
        highlights: -40.0,
        shadows: 35.0,
        vibrance: 25.0,
        split_toning: SplitToningParams {
            shadows_hue: 220.0,
            shadows_saturation: 20.0,
            midtones_hue: 150.0,
            midtones_saturation: 25.0,
            highlights_luminance: 12.0,
            ..SplitToningParams::neutral()
        },
        master_curve: vec![[0.0, 0.0], [0.5, 0.65], [1.0, 1.0]],
        masks: {
            let mut layers = vec![sky_mask];
            for i in 1..nokt_types::MAX_MASKS {
                let mut layer = MaskLayer::new_default(i as u32 + 1, MaskKind::Brush);
                layer.strokes = vec![[0.1, 0.2, 0.8, 0.9]; nokt_types::MAX_BRUSH_STROKES];
                layer.stroke_radii = vec![0.02; nokt_types::MAX_BRUSH_STROKES];
                layers.push(layer);
            }
            layers
        },
        lut_path: Some("creative.cube".into()),
        lut_intensity: 65.0,
        ..EditParams::neutral()
    };
    p1.detail.amount = 90.;
    p1.detail.color_noise = 20.;
    p1.detail.clarity = 30.;
    p1.detail.texture = -15.;
    p1.detail.dehaze = 22.;
    p1.optics.blue = -8.;
    p1.optics.falloff = 1.25;
    p1.calibration = nokt_types::CameraCalibration::Reconstruct;
    p1.hsl.get_mut(HslChannel::Blue).saturation = -30.0;

    let first = SidecarFile::new(p1);
    let sidecar_path = write_sidecar_atomic(&photo, &first)?;
    assert_eq!(sidecar_path, sidecar_path_for(&photo)?);
    assert!(sidecar_path.starts_with(local_data_dir()?.join("edits")));
    assert!(!legacy_path(&photo).exists());

    let loaded = read_sidecar(&photo)?;
    assert_eq!(loaded, Some(first));

    let second = SidecarFile::new(EditParams {
        exposure: -0.5,
        temperature: 4400.0,
        tint: -10.0,
        contrast: -15.0,
        monochrome: true,
        ..EditParams::neutral()
    });
    write_sidecar_atomic(&photo, &second)?;
    assert_eq!(read_sidecar(&photo)?, Some(second));
    assert_eq!(std::fs::read(&photo)?, original_bytes);
    Ok(())
}

#[test]
fn migrates_legacy_v1_sidecar_losslessly_to_v7() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let photo = dir.path().join("legacy.nef");
    let sidecar = legacy_path(&photo);
    std::fs::write(
        &sidecar,
        r#"{"schema_version": 1, "working_space": "LinearSrgb", "params": {"exposure": 0.75, "temperature": 6100.0, "tint": 4.0, "contrast": 15.0}}"#,
    )?;

    let loaded = read_sidecar(&photo)?.ok_or("missing migrated sidecar")?;
    assert_eq!(loaded.schema_version, SIDECAR_SCHEMA_VERSION);
    assert!((loaded.params.exposure - 0.75).abs() < 1e-5);
    assert!((loaded.params.temperature - 6100.0).abs() < 1e-5);
    assert_eq!(loaded.params.highlights, 0.0);
    assert!(loaded.params.masks.is_empty());
    Ok(())
}

#[test]
fn v3_stays_linear_and_v4_retains_rendering() -> Result<(), Box<dyn std::error::Error>> {
    use nokt_types::{CameraCalibration, RawProfile};
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("legacy.nef");
    std::fs::write(&path, b"source")?;
    let mut sidecar = SidecarFile::new(EditParams::neutral());
    sidecar.schema_version = 3;
    let mut value = serde_json::to_value(sidecar)?;
    if let Some(params) = value["params"].as_object_mut() {
        params.remove("calibration");
        params.remove("profile");
    }
    std::fs::write(legacy_path(&path), serde_json::to_vec(&value)?)?;
    let mut loaded = read_sidecar(&path)?.ok_or("missing")?;
    assert_eq!(loaded.params.profile, RawProfile::Linear);
    assert_eq!(loaded.params.calibration, CameraCalibration::Legacy);
    loaded.params.profile = RawProfile::Portrait;
    loaded.params.calibration = CameraCalibration::Adaptive;
    let mut old = serde_json::to_value(&loaded)?;
    old["schema_version"] = serde_json::json!(4);
    if let Some(params) = old["params"].as_object_mut() {
        params.remove("crop");
        params.remove("pending_reference");
    }
    std::fs::write(legacy_path(&path), serde_json::to_vec(&old)?)?;
    assert_eq!(read_sidecar(&path)?, Some(loaded.clone()));
    let mut v9 = serde_json::to_value(&loaded)?;
    v9["schema_version"] = serde_json::json!(9);
    std::fs::write(legacy_path(&path), serde_json::to_vec(&v9)?)?;
    assert_eq!(read_sidecar(&path)?, Some(loaded.clone()));
    let mut v10_brush = loaded.clone();
    let mut brush = MaskLayer::new_default(1, MaskKind::Brush);
    brush.radius_x = 0.03;
    brush.strokes = vec![[0.2, 0.3, 0.6, 0.7]];
    v10_brush.params.masks = vec![brush];
    let mut v10_json = serde_json::to_value(&v10_brush)?;
    v10_json["schema_version"] = serde_json::json!(10);
    if let Some(mask_obj) = v10_json["params"]["masks"][0].as_object_mut() {
        mask_obj.remove("stroke_radii");
    }
    std::fs::write(legacy_path(&path), serde_json::to_vec(&v10_json)?)?;
    let migrated_v10 = read_sidecar(&path)?.ok_or("missing v10")?;
    assert_eq!(migrated_v10.schema_version, SIDECAR_SCHEMA_VERSION);
    assert_eq!(migrated_v10.params.masks[0].stroke_radii, vec![0.03]);
    let mut v8 = serde_json::to_value(&loaded)?;
    v8["schema_version"] = serde_json::json!(8);
    if let Some(params) = v8["params"].as_object_mut() {
        params.remove("master_curve");
        params.remove("lut_path");
        params.remove("lut_intensity");
    }
    std::fs::write(legacy_path(&path), serde_json::to_vec(&v8)?)?;
    assert_eq!(read_sidecar(&path)?, Some(loaded.clone()));
    let mut v6 = serde_json::to_value(&loaded)?;
    v6["schema_version"] = serde_json::json!(6);
    let params = v6["params"].as_object_mut().ok_or("params")?;
    params.remove("optics");
    params.remove("detail");
    std::fs::write(legacy_path(&path), serde_json::to_vec(&v6)?)?;
    assert_eq!(read_sidecar(&path)?, Some(loaded.clone()));
    write_sidecar_atomic(&path, &loaded)?;
    assert_eq!(read_sidecar(&path)?, Some(loaded));
    Ok(())
}

#[test]
fn migrates_v11_unnamed_snapshots_and_round_trips_named_snapshots()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let photo = dir.path().join("snap.nef");
    std::fs::write(&photo, b"stub")?;

    let legacy_snap = EditParams {
        exposure: 1.25,
        contrast: 18.0,
        ..EditParams::neutral()
    };
    let v11_json = serde_json::json!({
        "schema_version": 11,
        "working_space": "LinearSrgb",
        "library": {
            "stars": 4,
            "favorite": true,
            "rejected": false,
            "snapshots": [legacy_snap]
        },
        "params": EditParams::neutral()
    });
    std::fs::write(legacy_path(&photo), serde_json::to_vec(&v11_json)?)?;

    let migrated = read_sidecar(&photo)?.ok_or("missing migrated v11")?;
    assert_eq!(migrated.schema_version, SIDECAR_SCHEMA_VERSION);
    assert_eq!(migrated.library.snapshots.len(), 1);
    assert_eq!(migrated.library.snapshots[0].name, "");
    assert_eq!(migrated.library.snapshots[0].params.exposure, 1.25);

    let mut named = migrated;
    named.library.snapshots[0].name = "  Golden Hour  ".into();
    named
        .library
        .snapshots
        .push(nokt_types::PhotoSnapshot::named(
            "B&W Print",
            EditParams {
                monochrome: true,
                ..EditParams::neutral()
            },
        ));
    write_sidecar_atomic(&photo, &named)?;
    let reloaded = read_sidecar(&photo)?.ok_or("missing named snapshots")?;
    assert_eq!(reloaded.library.snapshots.len(), 2);
    assert_eq!(reloaded.library.snapshots[0].name, "Golden Hour");
    assert_eq!(reloaded.library.snapshots[1].name, "B&W Print");
    assert!(reloaded.library.snapshots[1].params.monochrome);
    Ok(())
}

#[test]
fn rejects_unsupported_schema_version() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let photo = dir.path().join("sample.dng");
    std::fs::write(&photo, b"source")?;
    let sidecar = legacy_path(&photo);
    std::fs::write(
        &sidecar,
        r#"{"schema_version": 99, "working_space": "LinearSrgb", "params": {"exposure": 0.0, "temperature": 5500.0, "tint": 0.0, "contrast": 0.0}}"#,
    )?;

    let err = read_sidecar(&photo);
    assert!(matches!(
        err,
        Err(RawError::InvalidSidecarSchema {
            found: 99,
            expected: SIDECAR_SCHEMA_VERSION
        })
    ));
    Ok(())
}

#[test]
fn write_rejects_noncurrent_schema_without_creating_a_file()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let photo = dir.path().join("sample.dng");
    std::fs::write(&photo, b"source")?;
    let mut sidecar = SidecarFile::new(EditParams::neutral());
    sidecar.schema_version = 1;
    let result = write_sidecar_atomic(&photo, &sidecar);
    assert!(matches!(
        result,
        Err(RawError::InvalidSidecarSchema {
            found: 1,
            expected: SIDECAR_SCHEMA_VERSION
        })
    ));
    assert!(!legacy_path(&photo).exists());
    assert!(!sidecar_path_for(&photo)?.exists());
    Ok(())
}

#[test]
fn local_edits_win_and_never_overwrite_or_hide_broken_data()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let photo = dir.path().join("same.jpg");
    std::fs::write(&photo, b"original")?;
    let legacy = legacy_path(&photo);
    let old = SidecarFile::new(EditParams::neutral());
    let bytes = serde_json::to_vec(&old)?;
    std::fs::write(&legacy, &bytes)?;
    assert_eq!(read_sidecar(&photo)?, Some(old.clone()));
    let mut new = old;
    new.library.stars = 4;
    let local = write_sidecar_atomic(&photo, &new)?;
    assert_eq!(read_sidecar(&photo)?, Some(new));
    assert_eq!(std::fs::read(&legacy)?, bytes);
    std::fs::write(local, b"{")?;
    assert!(read_sidecar(&photo).is_err());
    Ok(())
}
