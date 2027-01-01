use super::*;
use nokt_types::{
    ColorLabel, EditParams, MaskKind, MaskLayer, MaskOperation, RepairSpot, SemanticMask,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn v12_without_new_fields_preserves_grading_and_brush() -> TestResult {
    let dir = tempfile::tempdir()?;
    let photo = dir.path().join("legacy.nef");
    let mut layer = MaskLayer::new_default(1, MaskKind::Brush);
    layer.strokes.push([0.1, 0.2, 0.3, 0.4]);
    layer.stroke_radii.push(0.02);
    layer.adjustments.exposure = 0.7;
    let original = SidecarFile::new(EditParams {
        masks: vec![layer],
        vignette: -35.,
        ..Default::default()
    });
    let mut old = serde_json::to_value(&original)?;
    old["schema_version"] = 12.into();
    old["library"]
        .as_object_mut()
        .ok_or("library")?
        .remove("color_label");
    let params = old["params"].as_object_mut().ok_or("params")?;
    for key in ["repairs", "vignette_shape", "grain", "defringe"] {
        params.remove(key);
    }
    let mask = params["masks"][0].as_object_mut().ok_or("mask")?;
    for key in ["operation", "semantic", "name", "erased"] {
        mask.remove(key);
    }
    let adj = mask["adjustments"].as_object_mut().ok_or("adjustments")?;
    for key in [
        "whites",
        "blacks",
        "hue_shift",
        "clarity",
        "texture",
        "dehaze",
    ] {
        adj.remove(key);
    }
    std::fs::write(legacy_path(&photo), serde_json::to_vec(&old)?)?;
    assert_eq!(read_sidecar(&photo)?, Some(original));
    Ok(())
}

#[test]
fn v13_roundtrip_mattes_labels_and_repair_rejects_malformed_pixels() -> TestResult {
    let dir = tempfile::tempdir()?;
    let photo = dir.path().join("edited.nef");
    std::fs::write(&photo, b"read only")?;
    let mut subject = MaskLayer::new_default(4, MaskKind::Semantic);
    subject.semantic = SemanticMask::new(3, 1, vec![255, 128, 0]);
    subject.name = "面部".into();
    subject.adjustments.hue_shift = -48.;
    let mut brush = MaskLayer::new_default(5, MaskKind::Brush);
    brush.operation = MaskOperation::Subtract;
    brush.strokes = vec![[0.1, 0.2, 0.8, 0.9]; 301];
    brush.stroke_radii = vec![0.04; 301];
    brush.erased = vec![false, true];
    let mut file = SidecarFile::new(EditParams {
        repairs: vec![RepairSpot::default()],
        masks: vec![subject, brush],
        ..Default::default()
    });
    file.library.color_label = ColorLabel::Purple;
    file.params.grain.amount = 32.;
    file.params.defringe.green = 42.;
    file.params.vignette_shape.roundness = 50.;
    file.library
        .snapshots
        .push(nokt_types::PhotoSnapshot::named(
            "套版",
            file.params.clone(),
        ));
    let sidecar = write_sidecar_atomic(&photo, &file)?;
    assert_eq!(read_sidecar(&photo)?, Some(file.clone()));
    assert_eq!(std::fs::read(&photo)?, b"read only");
    let mut malformed = serde_json::to_value(file)?;
    malformed["params"]["masks"][0]["semantic"]["alpha_hex"] = "ff".into();
    std::fs::write(sidecar, serde_json::to_vec(&malformed)?)?;
    assert!(read_sidecar(&photo).is_err());
    Ok(())
}

#[test]
fn v14_lens_calibration_roundtrip_and_neutral_v13_migration() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("lens.nef");
    let mut edit = SidecarFile::new(EditParams::neutral());
    edit.params.geometry.lens = [0.01, -0.02, 0., 1.];
    let mut old = serde_json::to_value(&edit)?;
    old["schema_version"] = 13.into();
    let g = old["params"]["geometry"]
        .as_object_mut()
        .ok_or("geometry")?;
    g.remove("lens_tca");
    g.remove("lens_falloff");
    std::fs::write(legacy_path(&path), serde_json::to_vec(&old)?)?;
    assert_eq!(read_sidecar(&path)?, Some(edit.clone()));
    std::fs::write(&path, b"lens v14 fixture")?;
    edit.params.geometry.lens_tca = [[0.0001, 0., 0.], [-0.0002, 0., 0.]];
    edit.params.geometry.lens_falloff = [-1.13, 0.74, -0.01];
    write_sidecar_atomic(&path, &edit)?;
    assert_eq!(read_sidecar(&path)?, Some(edit));
    Ok(())
}
