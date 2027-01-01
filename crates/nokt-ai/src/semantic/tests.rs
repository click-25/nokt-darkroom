use super::*;

#[test]
fn two_models_are_discovered_independently() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let dirs = [temp.path().to_path_buf()];
    let subject = temp.path().join("u2netp.onnx");
    std::fs::write(&subject, [])?;
    assert_eq!(model_path(SemanticTarget::Subject, &dirs)?, subject);
    assert_eq!(model_path(SemanticTarget::Background, &dirs)?, subject);
    assert!(matches!(
        model_path(SemanticTarget::Sky, &dirs),
        Err(SelectionError::MissingModel("skyseg.onnx"))
    ));
    Ok(())
}

#[test]
fn cancellation_and_invalid_input_never_need_runtime() {
    let token = SelectionToken::default();
    token.cancel();
    assert!(matches!(
        SemanticEngine::default().select(SemanticTarget::Sky, &[0; 3], 1, 1, &token),
        Err(SelectionError::Cancelled)
    ));
    assert!(token.options.get().is_none());
    assert!(input_tensor(SemanticTarget::Sky, &[0; 3], usize::MAX, 2).is_err());
    assert!(input_tensor(SemanticTarget::Subject, &[], 0, 0).is_err());
}

#[test]
fn model_inputs_use_distinct_normalization_and_rgb_planes() -> Result<(), SelectionError> {
    let rgb = [128, 0, 64];
    let subject = input_tensor(SemanticTarget::Subject, &rgb, 1, 1)?;
    assert!((subject[0] - (1.0 - 0.485) / 0.229).abs() < 1e-5);
    assert!((subject[PLANE] + 0.456 / 0.224).abs() < 1e-5);
    assert!((subject[PLANE * 2] - (0.5 - 0.406) / 0.225).abs() < 1e-5);
    let sky = input_tensor(SemanticTarget::Sky, &rgb, 1, 1)?;
    assert!((sky[0] - (128.0 / 255.0 - 0.485) / 0.229).abs() < 1e-5);
    Ok(())
}

#[test]
fn matte_keeps_soft_edges_and_rejects_empty_or_broken_maps() -> Result<(), SelectionError> {
    let mut map = vec![0.0; PLANE];
    assert!(matches!(
        decode_matte(&map, SemanticTarget::Sky),
        Err(SelectionError::Empty)
    ));
    map[..3].copy_from_slice(&[0.0, 0.5, 1.0]);
    let subject = decode_matte(&map, SemanticTarget::Subject)?;
    let background = decode_matte(&map, SemanticTarget::Background)?;
    assert_eq!(subject.size(), [320, 320]);
    assert_eq!(&subject.alpha()[..3], &[0, 128, 255]);
    assert_eq!(&background.alpha()[..3], &[255, 127, 0]);
    map[2] = f32::NAN;
    assert!(decode_matte(&map, SemanticTarget::Sky).is_err());
    assert!(decode_matte(&map[..2], SemanticTarget::Sky).is_err());
    Ok(())
}
