use super::*;
use crate::patch::types::{
    HslComponent, MaskGeometryField, MaskPatchOp, NumOp, PatchOp, SplitField, ToneZone,
};
use nokt_types::{HslChannel, MaskKind};

#[test]
fn parses_sparse_contract_example_and_fenced_reply() -> Result<(), AiError> {
    let reply = parse_model_reply(
        r#"{
            "version": 1,
            "explanation": "略微压低高光，保留暗部层次。",
            "patch": {
                "exposure": { "add": -0.3 },
                "highlights": { "add": -15 },
                "saturation": { "set": -8 }
            }
        }"#,
        true,
    )?;
    assert_eq!(reply.version, 1);
    assert_eq!(reply.explanation, "略微压低高光，保留暗部层次。");
    let patch = reply.patch.ok_or(AiError::InvalidPatch("missing".into()))?;
    assert_eq!(patch.ops.len(), 3);
    let fenced = parse_model_reply(
        "```json\n{\"version\":1,\"explanation\":\"ok\",\"patch\":null}\n```",
        true,
    )?;
    assert!(fenced.patch.is_none());
    Ok(())
}

#[test]
fn rejects_unknown_fields_duplicate_aliases_wrong_types_and_severe_structure() {
    for bad in [
        r#"{"version":1,"explanation":"x","patch":{"unknown":{"set":1}}}"#,
        r#"{"version":2,"explanation":"x","patch":null}"#,
        r#"{"version":1,"explanation":"x","extra":true}"#,
        r#"{"version":1,"explanation":"x","patch":{"exposure":{"add":1,"set":2}}}"#,
        r#"{"version":1,"explanation":"x","patch":{"exposure":{"add":true}}}"#,
        r#"{"version":1,"explanation":"x","patch":{"monochrome":{"add":1}}}"#,
        r#"{"version":1,"explanation":"x","patch":{"tone_curve":{"unknown":{"set":1}},"master_curve":{"set":[[0,0.05],[1,0.95]]}}}"#,
        r#"{"version":1,"explanation":"x","patch":{"tone_curve":{"shadows":{"set":1}},"master_curve":{"set":[[0.5,0.5],[0.2,0.2]]}}}"#,
        r#"{"version":1,"explanation":"x","patch":{"master_curve":{"set":[[0.5,0.5],[0.2,0.2]]}}}"#,
        r#"{"version":1,"explanation":"x","patch":{"masks":[{"alias":"a","kind":"radial_gradient","start_x":{"set":0.1}}]}}"#,
        r#"{"version":1,"explanation":"x","patch":{"masks":[{"alias":"a","kind":"brush","opacity":{"set":50}}]}}"#,
        r#"{"version":1,"explanation":"x","patch":{"masks":[{"alias":"a","kind":"luminance_range","luma_min":{"set":20}},{"alias":"a","kind":"linear_gradient","start_x":{"set":10}}]}}"#,
    ] {
        let result = parse_model_reply(bad, true);
        assert!(result.is_err(), "should reject: {bad}");
    }
}

#[test]
fn diagnose_mode_forbids_patch_and_null_fields_are_ignored() -> Result<(), AiError> {
    let result = parse_model_reply(
        r#"{"version":1,"explanation":"diagnose","patch":{"exposure":{"set":1}}}"#,
        false,
    );
    assert!(matches!(result, Err(AiError::InvalidPatch(_))));
    let okay = parse_model_reply(
        r#"{"version":1,"explanation":"diagnose","patch":null}"#,
        false,
    )?;
    assert!(okay.patch.is_none());

    let reply = parse_model_reply(
        r#"{"version":1,"explanation":"x","patch":{"exposure":{"add":0.5},"tint":null,"hsl":{"red":{"hue":null}}}}"#,
        true,
    )?;
    let patch = reply.patch.ok_or(AiError::InvalidPatch("missing".into()))?;
    assert_eq!(patch.ops.len(), 1);
    Ok(())
}

#[test]
fn parses_masks_hsl_split_and_curve_ops() -> Result<(), AiError> {
    let reply = parse_model_reply(
        r#"{
            "version":1,
            "explanation":"x",
            "patch":{
                "tone_curve":{"shadows":{"add":-10},"highlights":null},
                "hsl":{"blue":{"saturation":{"add":-20}}},
                "split_toning":{"shadows_hue":{"set":220},"balance":{"add":5}},
                "masks":[{
                    "alias":"Sky_1",
                    "kind":"linear_gradient",
                    "start_y":{"set":0.1},
                    "end_y":{"set":0.6},
                    "opacity":{"set":80},
                    "adjustments":{"exposure":{"add":-0.7}}
                }]
            }
        }"#,
        true,
    )?;
    let patch = reply.patch.ok_or(AiError::InvalidPatch("missing".into()))?;
    assert!(patch.mentions_masks());
    assert!(patch.ops.iter().any(|op| matches!(
        op,
        PatchOp::Mask(MaskPatchOp { alias, .. }) if alias == "sky_1"
    )));
    assert!(patch.ops.iter().any(|op| matches!(
        op,
        PatchOp::Hsl {
            band: HslChannel::Blue,
            component: HslComponent::Saturation,
            ..
        }
    )));
    assert!(patch.ops.iter().any(|op| matches!(
        op,
        PatchOp::SplitToning {
            field: SplitField::ShadowsHue,
            ..
        }
    )));
    Ok(())
}

#[test]
fn accepts_strict_schema_all_null_tone_curve_and_unused_mask_geometry() -> Result<(), AiError> {
    let reply = parse_model_reply(
        r#"{
            "version": 1,
            "explanation": "strict schema nulls",
            "patch": {
                "tone_curve": {"blacks": null, "shadows": null, "midtones": null, "highlights": null, "whites": null},
                "master_curve": {"set": [[0.0, 0.0], [0.5, 0.55], [1.0, 1.0]]},
                "masks": [{
                    "alias": "subject",
                    "kind": "radial_gradient",
                    "start_x": null,
                    "start_y": null,
                    "end_x": null,
                    "end_y": null,
                    "center_x": {"set": 0.5},
                    "center_y": {"set": 0.5},
                    "radius_x": {"set": 0.3},
                    "radius_y": {"set": 0.3},
                    "rotation": {"set": 0.0},
                    "feather": {"set": 50.0},
                    "luma_min": null,
                    "luma_max": null,
                    "inverted": null,
                    "opacity": {"set": 100},
                    "adjustments": {"exposure": {"add": 0.2}, "contrast": null, "highlights": null, "shadows": null, "temp_shift": null, "tint_shift": null, "saturation": null}
                }]
            }
        }"#,
        true,
    )?;
    let patch = reply.patch.ok_or(AiError::InvalidPatch("missing".into()))?;
    assert_eq!(patch.ops.len(), 2);
    Ok(())
}

#[test]
fn reconciles_dual_curve_patches_and_empty_loose_ops() -> Result<(), AiError> {
    // Non-identity master_curve takes precedence when both curve fields are populated.
    let both_active = parse_model_reply(
        r#"{
            "version": 1,
            "explanation": "film S-curve",
            "patch": {
                "exposure": {"add": -0.2},
                "tone_curve": {"shadows": {"add": -10}, "highlights": {"add": 8}},
                "master_curve": {"set": [[0.0, 0.04], [0.25, 0.22], [0.5, 0.5], [0.75, 0.78], [1.0, 0.96]]}
            }
        }"#,
        true,
    )?;
    let patch = both_active
        .patch
        .ok_or(AiError::InvalidPatch("missing".into()))?;
    assert!(
        !patch
            .ops
            .iter()
            .any(|op| matches!(op, PatchOp::ToneCurve { .. }))
    );
    assert!(patch.ops.iter().any(|op| matches!(
        op,
        PatchOp::MasterCurve { points } if points.len() == 5
    )));

    // Identity master_curve yields to 5-zone tone_curve edits.
    let identity_master = parse_model_reply(
        r#"{
            "version": 1,
            "explanation": "zone shadows",
            "patch": {
                "tone_curve": {"shadows": {"set": -15}},
                "master_curve": {"set": [[0.0, 0.0], [0.5, 0.5], [1.0, 1.0]]}
            }
        }"#,
        true,
    )?;
    let patch2 = identity_master
        .patch
        .ok_or(AiError::InvalidPatch("missing".into()))?;
    assert!(
        !patch2
            .ops
            .iter()
            .any(|op| matches!(op, PatchOp::MasterCurve { .. }))
    );
    assert!(patch2.ops.iter().any(|op| matches!(
        op,
        PatchOp::ToneCurve {
            zone: ToneZone::Shadows,
            op: NumOp::Set(v)
        } if (*v + 15.0).abs() < 1e-4
    )));

    // Clamped endpoints on y=x (e.g. [0.1, 0.1]..[0.9, 0.9]) are NOT identity.
    let clamped_master = parse_model_reply(
        r#"{
            "version": 1,
            "explanation": "lifted floor",
            "patch": {
                "tone_curve": {"shadows": {"set": -10}},
                "master_curve": {"set": [[0.1, 0.1], [0.9, 0.9]]}
            }
        }"#,
        true,
    )?;
    let patch3 = clamped_master
        .patch
        .ok_or(AiError::InvalidPatch("missing".into()))?;
    assert!(
        patch3
            .ops
            .iter()
            .any(|op| matches!(op, PatchOp::MasterCurve { .. }))
    );
    assert!(
        !patch3
            .ops
            .iter()
            .any(|op| matches!(op, PatchOp::ToneCurve { .. }))
    );

    // Loose-schema all-null numeric/bool/curve wrappers are treated as omitted.
    let loose_nulls = parse_model_reply(
        r#"{
            "version": 1,
            "explanation": "loose nulls",
            "patch": {
                "exposure": {"add": 0.3, "set": null},
                "tint": {"add": null, "set": null},
                "monochrome": {"set": null},
                "master_curve": {"set": null}
            }
        }"#,
        true,
    )?;
    let patch4 = loose_nulls
        .patch
        .ok_or(AiError::InvalidPatch("missing".into()))?;
    assert_eq!(patch4.ops.len(), 1);

    // Empty master_curve array and diagnose-mode all-null patch are treated as no-ops.
    let empty_curve = parse_model_reply(
        r#"{"version":1,"explanation":"ok","patch":{"exposure":{"add":0.2},"master_curve":{"set":[]}}}"#,
        true,
    )?;
    assert_eq!(
        empty_curve
            .patch
            .ok_or(AiError::InvalidPatch("missing".into()))?
            .ops
            .len(),
        1
    );
    let diagnose_empty = parse_model_reply(
        r#"{"version":1,"explanation":"diagnose","patch":{"exposure":null,"masks":[]}}"#,
        false,
    )?;
    assert!(diagnose_empty.patch.is_none());
    Ok(())
}

#[test]
fn tolerates_strict_schema_mask_filler_geometry_while_rejecting_mismatches() -> Result<(), AiError>
{
    // Radial mask with real radial geometry plus strict-schema filler fields from other kinds.
    let radial = parse_model_reply(
        r#"{
            "version": 1,
            "explanation": "lift subject",
            "patch": {
                "masks": [{
                    "alias": "subject",
                    "kind": "radial_gradient",
                    "start_x": {"set": 0.0},
                    "start_y": {"set": 0.2},
                    "end_x": {"set": 0.0},
                    "end_y": {"set": 0.8},
                    "center_x": {"set": 0.5},
                    "center_y": {"set": 0.45},
                    "radius_x": {"set": 0.3},
                    "radius_y": {"set": 0.35},
                    "rotation": {"set": 0.0},
                    "feather": {"set": 50.0},
                    "luma_min": {"set": 0.0},
                    "luma_max": {"set": 100.0},
                    "opacity": {"set": 85.0},
                    "adjustments": {"exposure": {"add": 0.3}}
                }]
            }
        }"#,
        true,
    )?;
    let patch = radial
        .patch
        .ok_or(AiError::InvalidPatch("missing".into()))?;
    assert_eq!(patch.ops.len(), 1);
    match &patch.ops[0] {
        PatchOp::Mask(mask) => {
            assert_eq!(mask.kind, MaskKind::RadialGradient);
            assert_eq!(mask.geometry.len(), 6);
            assert!(mask.geometry.iter().all(|(field, _)| matches!(
                field,
                MaskGeometryField::CenterX
                    | MaskGeometryField::CenterY
                    | MaskGeometryField::RadiusX
                    | MaskGeometryField::RadiusY
                    | MaskGeometryField::Rotation
                    | MaskGeometryField::Feather
            )));
        }
        other => return Err(AiError::InvalidPatch(format!("unexpected op: {other:?}"))),
    }

    // Refinement with adjustments plus zero-valued filler geometry for other kinds succeeds.
    let refine = parse_model_reply(
        r#"{
            "version": 1,
            "explanation": "refine",
            "patch": {
                "masks": [{
                    "alias": "subject",
                    "kind": "radial_gradient",
                    "start_x": {"set": 0.0},
                    "luma_min": {"add": 0.0},
                    "adjustments": {"exposure": {"add": 0.1}}
                }]
            }
        }"#,
        true,
    )?;
    assert!(refine.patch.is_some());

    // Non-zero geometry from another kind with NO valid geometry for this kind is rejected.
    let mismatch = parse_model_reply(
        r#"{
            "version": 1,
            "explanation": "confused kind",
            "patch": {
                "masks": [{
                    "alias": "sky",
                    "kind": "radial_gradient",
                    "start_x": {"set": 0.2},
                    "end_x": {"set": 0.8},
                    "adjustments": {"exposure": {"add": -0.5}}
                }]
            }
        }"#,
        true,
    );
    assert!(matches!(mismatch, Err(AiError::InvalidPatch(_))));
    Ok(())
}
