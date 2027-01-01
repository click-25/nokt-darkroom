use super::*;
use crate::patch::coords::PatchCoordinateContext;
use crate::patch::parse::parse_model_reply;
use nokt_types::{Geometry, ImageDimensions, MAX_MASKS, MaskKind, MaskLayer};

fn apply_text(
    base: &EditParams,
    text: &str,
    ctx: Option<&PatchCoordinateContext>,
) -> Result<PatchOutcome, AiError> {
    let reply = parse_model_reply(text, true)?;
    let patch = reply
        .patch
        .ok_or_else(|| AiError::InvalidPatch("missing patch".into()))?;
    apply_patch(
        &patch,
        &PatchApplyInput {
            input_params: base,
            coordinate_context: ctx,
            existing_new_masks: &[],
            next_temp_id: 100,
        },
    )
}

#[test]
fn applies_add_set_and_clamps_with_boundary_tracking() -> Result<(), AiError> {
    let base = EditParams {
        exposure: 1.0,
        saturation: 0.0,
        ..EditParams::neutral()
    };
    let out = apply_text(
        &base,
        r#"{"version":1,"explanation":"x","patch":{"exposure":{"add":10},"saturation":{"add":-98},"vignette":{"set":-25}}}"#,
        None,
    )?;
    assert_eq!(out.target.exposure, nokt_types::EXPOSURE_MAX);
    assert_eq!(out.target.saturation, -98.0);
    assert_eq!(out.target.vignette, -25.0);
    assert!(out.clamped_fields.contains(&"exposure".to_owned()));
    assert!(!out.clamped_fields.contains(&"saturation".to_owned()));

    let severe = apply_text(
        &base,
        r#"{"version":1,"explanation":"x","patch":{"exposure":{"add":100}}}"#,
        None,
    );
    assert!(matches!(severe, Err(AiError::InvalidPatch(_))));
    Ok(())
}

#[test]
fn tone_curve_and_master_curve_are_mutually_exclusive_and_clear_each_other() -> Result<(), AiError>
{
    let base = EditParams {
        master_curve: vec![[0.0, 0.0], [0.5, 0.7], [1.0, 1.0]],
        ..EditParams::neutral()
    };
    let out = apply_text(
        &base,
        r#"{"version":1,"explanation":"x","patch":{"tone_curve":{"shadows":{"set":-20}}}}"#,
        None,
    )?;
    assert!(out.target.master_curve.is_empty());
    assert_eq!(out.target.tone_curve.shadows, -20.0);
    assert!(out.curve_replaced);
    let base2 = EditParams {
        tone_curve: ToneCurveParams {
            shadows: -48.0,
            highlights: 44.0,
            ..ToneCurveParams::identity()
        },
        ..EditParams::neutral()
    };
    let out2 = apply_text(
        &base2,
        r#"{"version":1,"explanation":"x","patch":{"master_curve":{"set":[[0,0],[0.5,0.6],[1,1]]}}}"#,
        None,
    )?;
    assert!(out2.target.tone_curve.is_identity());
    assert_eq!(out2.target.master_curve.len(), 3);
    assert!(out2.curve_replaced);

    // Dual-curve model replies apply cleanly without wiping both curves.
    let dual_master = apply_text(
        &base2,
        r#"{"version":1,"explanation":"x","patch":{"tone_curve":{"shadows":{"add":-10}},"master_curve":{"set":[[0,0.04],[0.5,0.52],[1,0.96]]}}}"#,
        None,
    )?;
    assert!(dual_master.target.tone_curve.is_identity());
    assert_eq!(dual_master.target.master_curve.len(), 3);
    assert!(dual_master.curve_replaced);

    let dual_zone = apply_text(
        &base,
        r#"{"version":1,"explanation":"x","patch":{"tone_curve":{"shadows":{"set":-18}},"master_curve":{"set":[[0,0],[1,1]]}}}"#,
        None,
    )?;
    assert!(dual_zone.target.master_curve.is_empty());
    assert_eq!(dual_zone.target.tone_curve.shadows, -18.0);
    assert!(dual_zone.curve_replaced);

    // Identity master_curve on a neutral photo stays neutral without bogus replacement.
    let neutral_identity = apply_text(
        &EditParams::neutral(),
        r#"{"version":1,"explanation":"x","patch":{"exposure":{"add":0.2},"master_curve":{"set":[[0,0],[1,1]]}}}"#,
        None,
    )?;
    assert!(neutral_identity.target.master_curve.is_empty());
    assert!(neutral_identity.target.tone_curve.is_identity());
    assert!(!neutral_identity.curve_replaced);
    Ok(())
}

#[test]
fn hsl_and_split_toning_operations_apply() -> Result<(), AiError> {
    let base = EditParams::neutral();
    let out = apply_text(
        &base,
        r#"{"version":1,"explanation":"x","patch":{
            "hsl":{"blue":{"saturation":{"add":-20},"hue":{"set":15}}},
            "split_toning":{"shadows_hue":{"set":220},"shadows_saturation":{"set":30},"balance":{"add":-10}}
        }}"#,
        None,
    )?;
    let blue = out.target.hsl.get(nokt_types::HslChannel::Blue);
    assert_eq!(blue.saturation, -20.0);
    assert_eq!(blue.hue, 15.0);
    assert_eq!(out.target.split_toning.shadows_hue, 220.0);
    assert_eq!(out.target.split_toning.shadows_saturation, 30.0);
    assert_eq!(out.target.split_toning.balance, -10.0);
    Ok(())
}

#[test]
fn masks_are_transformed_into_source_coordinates_and_refined_by_alias() -> Result<(), AiError> {
    let base = EditParams::neutral();
    let ctx = PatchCoordinateContext {
        source_dimensions: ImageDimensions::new(400, 200),
        geometry: Geometry::default(),
        crop: [0.25, 0.0, 0.25, 0.0],
    };
    let first = apply_text(
        &base,
        r#"{"version":1,"explanation":"x","patch":{"masks":[{
            "alias":"sky","kind":"radial_gradient",
            "center_x":{"set":0.5},"center_y":{"set":0.5},
            "radius_x":{"set":0.2},"radius_y":{"set":0.2},
            "adjustments":{"exposure":{"add":-0.5}}
        }]}}"#,
        Some(&ctx),
    )?;
    assert_eq!(first.target.masks.len(), 1);
    let mask = &first.target.masks[0];
    assert_eq!(mask.id, 100);
    assert!((mask.center_x - 0.5).abs() < 1e-4);
    assert!((mask.radius_x - 0.1).abs() < 1e-4);
    assert!((mask.radius_y - 0.2).abs() < 1e-4);
    assert_eq!(mask.adjustments.exposure, -0.5);
    assert_eq!(first.new_masks.len(), 1);

    // Follow-up refines the same alias instead of appending a duplicate mask.
    let reply = parse_model_reply(
        r#"{"version":1,"explanation":"x","patch":{"masks":[{
            "alias":"sky","kind":"radial_gradient",
            "adjustments":{"exposure":{"set":-0.9}}
        }]}}"#,
        true,
    )?;
    let patch = reply.patch.ok_or(AiError::InvalidPatch("missing".into()))?;
    let second = apply_patch(
        &patch,
        &PatchApplyInput {
            input_params: &first.target,
            coordinate_context: Some(&ctx),
            existing_new_masks: &first.new_masks,
            next_temp_id: first.next_temp_id,
        },
    )?;
    assert_eq!(second.target.masks.len(), 1);
    assert_eq!(second.target.masks[0].id, 100);
    assert_eq!(second.target.masks[0].adjustments.exposure, -0.9);
    // Untouched geometry stayed in source coordinates.
    assert!((second.target.masks[0].radius_x - 0.1).abs() < 1e-4);
    Ok(())
}

#[test]
fn mask_limit_and_nonlinear_geometry_are_rejected() -> Result<(), AiError> {
    let mut base = EditParams::neutral();
    for i in 0..MAX_MASKS {
        base.masks.push(MaskLayer::new_default(
            i as u32 + 1,
            MaskKind::RadialGradient,
        ));
    }
    let ctx = PatchCoordinateContext {
        source_dimensions: ImageDimensions::new(400, 200),
        geometry: Geometry::default(),
        crop: [0.0; 4],
    };
    let over = apply_text(
        &base,
        r#"{"version":1,"explanation":"x","patch":{"masks":[{"alias":"extra","kind":"linear_gradient","start_x":{"set":0.2}}]}}"#,
        Some(&ctx),
    );
    assert!(matches!(over, Err(AiError::InvalidPatch(_))));

    let nonlinear = PatchCoordinateContext {
        source_dimensions: ImageDimensions::new(400, 200),
        geometry: Geometry {
            angle: 8.0,
            ..Geometry::default()
        },
        crop: [0.0; 4],
    };
    let rejected = apply_text(
        &EditParams::neutral(),
        r#"{"version":1,"explanation":"x","patch":{"masks":[{"alias":"a","kind":"linear_gradient","start_x":{"set":0.2},"adjustments":{"exposure":{"add":-0.2}}}]}}"#,
        Some(&nonlinear),
    );
    assert!(matches!(rejected, Err(AiError::LocalMaskUnsupported(_))));
    Ok(())
}
