use super::*;
#[test]
fn z30_database_interpolates_only_identified_lenses() -> Result<(), RawError> {
    let db = Lensfun::parse(NIKON)?;
    let mut meta = PhotoMetadata {
        camera_model: Some("NIKON Z 30".into()),
        lens_model: Some("NIKKOR Z DX 16-50mm f/3.5-6.3 VR".into()),
        focal_length_mm: Some(18.5),
        ..Default::default()
    };
    let p = db
        .resolve(&meta)
        .ok_or_else(|| RawError::DecodeFailed("missing lens".into()))?;
    assert!((p.k1 - 0.0155).abs() < 1e-6);
    meta.lens_model = None;
    assert!(db.resolve(&meta).is_none());
    Ok(())
}

fn meta(camera: &str, lens: &str, focal: f32) -> PhotoMetadata {
    PhotoMetadata {
        camera_model: Some(camera.into()),
        lens_model: Some(lens.into()),
        focal_length_mm: Some(focal),
        ..Default::default()
    }
}

#[test]
fn builtin_database_supports_poly3_and_rejects_out_of_range_focals() -> Result<(), RawError> {
    let db = Lensfun::parse(NIKON)?;
    let poly3 = db
        .resolve(&meta("Nikon 1 J5", "1 Nikkor 18.5mm f/1.8", 18.5))
        .ok_or_else(|| RawError::DecodeFailed("missing poly3 lens".into()))?;
    assert_eq!(poly3.k1, 0.0);
    assert!((poly3.k2 + 0.00974).abs() < 1e-6);
    assert_eq!(poly3.k3, 0.0);
    assert!((poly3.crop_ratio - 1.0).abs() < 1e-5);

    assert!(
        db.resolve(&meta("Nikon 1 J5", "1 Nikkor 18.5mm f/1.8", 4.0))
            .is_none()
    );
    assert!(
        db.resolve(&meta("Nikon 1 J5", "1 Nikkor 18.5mm f/1.8", 90.0))
            .is_none()
    );
    assert!(
        db.resolve(&meta("Unknown Camera", "1 Nikkor 18.5mm f/1.8", 18.5))
            .is_none()
    );
    Ok(())
}

#[test]
fn custom_database_interpolates_ptlens_and_reuses_builtin_camera_without_one()
-> Result<(), RawError> {
    let custom = r#"
            <lensdatabase>
                <camera>
                    <model>NIKON Z 30</model>
                    <mount>Camera Mount</mount>
                    <cropfactor>1.531</cropfactor>
                </camera>
                <lens>
                    <model>Custom Zoom</model>
                    <mount>Camera Mount</mount>
                    <cropfactor>1.5</cropfactor>
                    <calibration>
                        <distortion model="ptlens" focal="10" a="0.01" b="0.02" c="0.03"/>
                        <distortion model="ptlens" focal="20" a="0.02" b="0.03" c="0.04"/>
                        <distortion model="ptlens" focal="30" a="0.03" b="0.04" c="0.05"/>
                    </calibration>
                </lens>
            </lensdatabase>
        "#;
    let db = Lensfun::parse(custom)?;
    let interpolated = db
        .resolve(&meta("NIKON Z 30", "Custom Zoom", 15.0))
        .ok_or_else(|| RawError::DecodeFailed("missing interpolation".into()))?;
    assert!((interpolated.k1 - 0.015).abs() < 1e-6);
    assert!((interpolated.k2 - 0.025).abs() < 1e-6);
    assert!((interpolated.k3 - 0.035).abs() < 1e-6);
    assert!((interpolated.crop_ratio - 1.5 / 1.531).abs() < 1e-5);

    let exact = db
        .resolve(&meta("NIKON Z 30", "Custom Zoom", 10.0))
        .ok_or_else(|| RawError::DecodeFailed("missing exact".into()))?;
    assert!((exact.k1 - 0.01).abs() < 1e-6);
    assert!(
        db.resolve(&meta("NIKON Z 30", "Custom Zoom", 35.0))
            .is_none()
    );

    let lens_only = r#"
            <lensdatabase>
                <lens>
                    <model>Custom Zoom</model>
                    <mount>Nikon Z</mount>
                    <cropfactor>1.5</cropfactor>
                    <calibration>
                        <distortion model="ptlens" focal="15" a="0.1" b="0.2" c="0.3"/>
                    </calibration>
                </lens>
            </lensdatabase>
        "#;
    let from_builtin_camera = Lensfun::parse(lens_only)?
        .resolve(&meta("NIKON Z 30", "Custom Zoom", 15.0))
        .ok_or_else(|| RawError::DecodeFailed("missing builtin camera".into()))?;
    assert!((from_builtin_camera.k1 - 0.1).abs() < 1e-6);
    Ok(())
}

#[test]
fn database_rejects_ambiguous_fisheye_unknown_and_bad_crop_profiles() -> Result<(), RawError> {
    let ambiguous = r#"
            <lensdatabase>
                <camera><model>Cam</model><mount>M</mount><cropfactor>1.0</cropfactor></camera>
                <lens><model>L</model><mount>M</mount><cropfactor>1.0</cropfactor>
                    <calibration><distortion model="ptlens" focal="15" a="0" b="0" c="0"/></calibration>
                </lens>
                <lens><model>L</model><mount>M</mount><cropfactor>1.0</cropfactor>
                    <calibration><distortion model="ptlens" focal="15" a="0" b="0" c="0"/></calibration>
                </lens>
            </lensdatabase>
        "#;
    assert!(
        Lensfun::parse(ambiguous)?
            .resolve(&meta("Cam", "L", 15.0))
            .is_none()
    );

    let fisheye = r#"
            <lensdatabase>
                <camera><model>Cam</model><mount>M</mount><cropfactor>1.0</cropfactor></camera>
                <lens><model>L</model><type>fisheye</type><mount>M</mount><cropfactor>1.0</cropfactor>
                    <calibration><distortion model="ptlens" focal="15" a="0" b="0" c="0"/></calibration>
                </lens>
            </lensdatabase>
        "#;
    assert!(
        Lensfun::parse(fisheye)?
            .resolve(&meta("Cam", "L", 15.0))
            .is_none()
    );

    for (model, a, crop) in [
        ("ptlens", "0.75", "1.0"),
        ("unknown", "0.1", "1.0"),
        ("ptlens", "0.1", "3.0"),
        ("ptlens", "0.1", "0.05"),
    ] {
        let xml = format!(
            r#"<lensdatabase>
                    <camera><model>Cam</model><mount>M</mount><cropfactor>1.0</cropfactor></camera>
                    <lens><model>L</model><mount>M</mount><cropfactor>{crop}</cropfactor>
                        <calibration><distortion model="{model}" focal="15" a="{a}" b="0" c="0"/></calibration>
                    </lens>
                </lensdatabase>"#
        );
        assert!(
            Lensfun::parse(&xml)?
                .resolve(&meta("Cam", "L", 15.0))
                .is_none(),
            "{model} a={a} crop={crop}"
        );
    }

    assert!(matches!(
        Lensfun::parse("<not-a-database/>"),
        Err(RawError::DecodeFailed(_))
    ));
    Ok(())
}

#[test]
fn lens_profile_reads_exif_and_honors_custom_database_files() -> Result<(), RawError> {
    let dir = tempfile::tempdir().map_err(RawError::Io)?;
    let photo = dir.path().join("z30.jpg");
    let spec = crate::test_fixtures::ExifSpec {
        focal: (185, 10),
        ..Default::default()
    };
    let bytes = crate::test_fixtures::jpeg_with_exif(8, 8, &spec)
        .map_err(|err| RawError::DecodeFailed(err.to_string()))?;
    std::fs::write(&photo, bytes)?;

    let profile = lens_profile(&photo, None)?
        .ok_or_else(|| RawError::DecodeFailed("missing profile".into()))?;
    assert!((profile[0] - 0.0155).abs() < 1e-6);

    let custom_xml = dir.path().join("custom.xml");
    std::fs::write(
        &custom_xml,
        r#"<lensdatabase>
                <lens>
                    <model>NIKKOR Z DX 16-50mm f/3.5-6.3 VR</model>
                    <mount>Nikon Z</mount>
                    <cropfactor>1.5</cropfactor>
                    <calibration>
                        <distortion model="ptlens" focal="18.5" a="0.1" b="0.2" c="0.3"/>
                    </calibration>
                </lens>
            </lensdatabase>"#,
    )?;
    let custom = lens_profile(&photo, Some(&custom_xml))?
        .ok_or_else(|| RawError::DecodeFailed("missing custom profile".into()))?;
    assert!((custom[0] - 0.1).abs() < 1e-6);
    assert!((custom[1] - 0.2).abs() < 1e-6);
    assert!((custom[2] - 0.3).abs() < 1e-6);
    assert!((custom[3] - 1.5 / 1.531).abs() < 1e-5);

    assert!(matches!(
        lens_profile(&photo, Some(&dir.path().join("missing.xml"))),
        Err(RawError::Io(_))
    ));
    let invalid_xml = dir.path().join("invalid.xml");
    std::fs::write(&invalid_xml, "<oops/>")?;
    assert!(matches!(
        lens_profile(&photo, Some(&invalid_xml)),
        Err(RawError::DecodeFailed(_))
    ));

    let plain = dir.path().join("plain.png");
    let png = crate::test_fixtures::png_bytes(4, 4)
        .map_err(|err| RawError::DecodeFailed(err.to_string()))?;
    std::fs::write(&plain, png)?;
    assert!(lens_profile(&plain, None)?.is_none());
    Ok(())
}
