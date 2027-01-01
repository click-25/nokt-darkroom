use super::*;

#[test]
fn uniforms_sanitize_aspect_and_gate_camera_chroma_by_profile_and_monochrome() {
    use nokt_types::{CameraCalibration, CameraMatch, RawProfile};

    let fit = CameraMatch {
        tone: std::array::from_fn(|i| i as f32 / 32.0),
        chroma: [[1.2, 0.1, 0.05], [0.1, 1.1, 0.05]],
    };
    let camera = EditParams {
        calibration: CameraCalibration::Adaptive,
        profile: RawProfile::Camera,
        camera_match: Some(fit),
        ..EditParams::neutral()
    };

    let neutral_aspect = DevelopUniforms::from_edit_params_with_aspect(&camera, f32::NAN);
    assert_eq!(neutral_aspect.mask_meta[1], 1.0);
    assert_eq!(
        neutral_aspect.camera_chroma,
        [[1.2, 0.1, 0.05, 1.0], [0.1, 1.1, 0.05, 1.0]]
    );
    let low = DevelopUniforms::from_edit_params_with_aspect(&camera, 0.0001);
    assert_eq!(low.mask_meta[1], 0.05);
    let high = DevelopUniforms::from_edit_params_with_aspect(&camera, 500.0);
    assert_eq!(high.mask_meta[1], 20.0);
    let exact = DevelopUniforms::from_edit_params_with_aspect(&camera, 1.6);
    assert_eq!(exact.mask_meta[1], 1.6);

    let mut mono = camera.clone();
    mono.monochrome = true;
    let mono_uniforms = DevelopUniforms::from_edit_params(&mono);
    assert_eq!(
        mono_uniforms.camera_chroma,
        [[1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0]]
    );
    let mut desaturated = camera.clone();
    desaturated.saturation = -100.0;
    let desaturated_uniforms = DevelopUniforms::from_edit_params(&desaturated);
    assert_eq!(
        desaturated_uniforms.camera_chroma,
        [[1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0]]
    );

    let mut non_camera = camera;
    non_camera.profile = RawProfile::Linear;
    let linear_uniforms = DevelopUniforms::from_edit_params(&non_camera);
    assert_eq!(linear_uniforms.camera_chroma, [[0.0; 4]; 2]);
}
