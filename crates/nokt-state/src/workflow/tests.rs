use super::*;

mod export_formats;
mod export_safety;

use nokt_types::OutputDepth;
type TestResult = Result<(), Box<dyn std::error::Error>>;

fn normalize_icc(mut bytes: Vec<u8>) -> Vec<u8> {
    if bytes.len() >= 36 {
        bytes[24..36].fill(0);
    }
    bytes
}

#[test]
fn export_encodes_crop_without_replacing_sources() -> TestResult {
    let d = tempfile::tempdir()?;
    let path = d.path().join("source.png");
    image::RgbImage::new(20, 10).save(&path)?;
    let original = std::fs::read(&path)?;
    let registry = Arc::new(DecoderRegistry::default_v01());
    let job = || ExportJob {
        originals: Originals::single(&path),
        decoder_slot: Default::default(),
        expected_card_photo: None,
        registry: Arc::clone(&registry),
        lut: None,
        path: path.clone(),
        params: EditParams {
            crop: [0.25, 0.1, 0.25, 0.1],
            ..Default::default()
        },
    };
    let token = CancellationToken::default();
    let p3 = d.path().join("wide.tif");
    job().run(
        p3.clone(),
        &token,
        OutputDepth::DisplayP3_16,
        |_, _, depth| {
            assert_eq!(depth, OutputDepth::DisplayP3_16);
            Ok(vec![0; 1600])
        },
    )?;
    let tag = tiff::decoder::Decoder::new(std::fs::File::open(p3)?)?
        .get_tag_u8_vec(tiff::tags::Tag::IccProfile)?;
    assert_eq!(
        normalize_icc(tag.clone()),
        normalize_icc(icc(OutputDepth::DisplayP3_16)?)
    );
    assert_ne!(
        normalize_icc(tag.clone()),
        normalize_icc(icc(OutputDepth::Srgb16)?)
    );
    let profile = nokt_color::display::Monitor::parse(&tag)?;
    assert!((profile.encode([1., 0., 0.])[0] - 0.9175).abs() < 0.002);
    for ext in ["png", "jpg", "tif"] {
        let dest = d.path().join(format!("out.{ext}"));
        job().run(
            dest.clone(),
            &token,
            OutputDepth::Display8,
            |img, _, depth| {
                assert_eq!(img.dimensions.width, 20);
                Ok(if depth == OutputDepth::Srgb16 {
                    [1u16, 255, 4097, 65535]
                        .map(u16::to_ne_bytes)
                        .concat()
                        .repeat(200)
                } else {
                    vec![123; 800]
                })
            },
        )?;
        assert_eq!(image::image_dimensions(&dest)?, (10, 8));
        if ext == "tif" {
            let mut decoder = image::ImageReader::open(&dest)?.decode()?;
            assert_eq!(decoder.color(), image::ColorType::Rgb16);
            assert_eq!(
                decoder
                    .as_mut_rgb16()
                    .ok_or("not 16-bit")?
                    .get_pixel(0, 0)
                    .0,
                [1, 255, 4097]
            );
            let data = tiff::decoder::Decoder::new(std::fs::File::open(&dest)?)?
                .get_tag_u8_vec(tiff::tags::Tag::IccProfile)?;
            assert_eq!(
                normalize_icc(data.clone()),
                normalize_icc(icc(OutputDepth::Srgb16)?)
            );
            assert_ne!(
                normalize_icc(icc(OutputDepth::Linear16)?),
                normalize_icc(data)
            );
        }
        assert!(
            job()
                .run(dest, &token, OutputDepth::Display8, |_, _, _| Err(
                    WorkflowError::Size
                ))
                .is_err()
        );
    }
    assert!(matches!(
        job().run(path.clone(), &token, OutputDepth::Display8, |_, _, _| Err(
            WorkflowError::Size
        )),
        Err(WorkflowError::SourceProtected)
    ));
    assert_eq!(original, std::fs::read(&path)?);
    let cancelled = d.path().join("cancelled.jpg");
    token.cancel();
    assert!(matches!(
        job().run(
            cancelled.clone(),
            &token,
            OutputDepth::Display8,
            |_, _, _| Err(WorkflowError::Size)
        ),
        Err(WorkflowError::Cancelled)
    ));
    assert!(!cancelled.exists());
    Ok(())
}
#[test]
fn framing_is_one_undoable_step_and_survives_reopening() -> TestResult {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("frame.png");
    image::RgbImage::new(12, 20).save(&file)?;
    let mut s = AppState::default();
    s.open_path(&file)?;
    let g = nokt_types::Geometry {
        turns: 1,
        angle: 7.5,
        flip_y: true,
        distortion: 10.,
        ..Default::default()
    };
    let c = [0.25, 0., 0., 0.];
    s.set_framing(c, g);
    assert_eq!(
        s.undo().ok_or("undo")?.geometry,
        nokt_types::Geometry::default()
    );
    assert_eq!(s.live_params().crop, [0.; 4]);
    s.redo().ok_or("redo")?;
    s.save_active_sidecar()?;
    let mut reopened = AppState::default();
    reopened.open_path(&file)?;
    assert_eq!(reopened.live_params().crop, c);
    assert_eq!(reopened.live_params().geometry, g);
    Ok(())
}
#[test]
fn sync_and_autosave_keep_target_geometry_and_undo() -> TestResult {
    let d = tempfile::tempdir()?;
    let a = d.path().join("a.png");
    let b = d.path().join("b.png");
    for path in [&a, &b] {
        image::RgbImage::new(20, 10).save(path)?;
    }
    let crop = [0.1, 0.2, 0.3, 0.4];
    let initial = EditParams {
        temperature: 6200.,
        optics: nokt_types::Optics {
            red: 4.,
            blue: 3.,
            falloff: 1.,
        },
        crop,
        ..Default::default()
    };
    write_sidecar_atomic(&b, &SidecarFile::new(initial.clone()))?;
    let mut s = AppState::default();
    s.open_path(&a)?;
    let writer = s.start_writer(|_| {})?;
    s.set_crop([0.25, 0., 0., 0.]);
    s.apply_committed(|p| {
        p.exposure = 1.;
        p.detail.amount = 75.;
        p.detail.luma_noise = 30.;
        p.optics.red = -3.;
    });
    s.toggle_target(0);
    s.toggle_target(1);
    assert_eq!(s.target_count(), 1);
    let prepared = s.batch().prepare(&CancellationToken::default())?;
    assert_eq!(s.apply_batch(prepared), 1);
    s.select_index(1)?;
    assert_eq!(s.live_params().crop, crop);
    assert_eq!(s.live_params().temperature, 6200.);
    assert_eq!(s.live_params().detail.amount, 75.);
    assert_eq!(s.live_params().detail.luma_noise, 30.);
    assert_eq!(s.live_params().optics, initial.optics);
    assert_eq!(s.live_params().exposure, 1.);
    assert_eq!(s.undo(), Some(&initial));
    s.stop_writer();
    writer.join().map_err(|_| "writer")?;
    assert_eq!(read_sidecar(&b)?.ok_or("target")?.params, initial);
    let saved = read_sidecar(&a)?.ok_or("source")?.params;
    assert_eq!(saved.crop, [0.25, 0., 0., 0.]);
    assert_eq!(saved.exposure, 1.);
    Ok(())
}

#[test]
fn export_uses_injected_decoder_registry() -> TestResult {
    struct FixedDecoder;

    impl nokt_raw::RawDecoder for FixedDecoder {
        fn name(&self) -> &'static str {
            "fixed-test-decoder"
        }

        fn supports(&self, format: nokt_types::ImageFormat) -> bool {
            format == nokt_types::ImageFormat::Png
        }

        fn decode_embedded_preview(
            &self,
            _path: &Path,
        ) -> Result<Option<LinearImageF16>, nokt_raw::RawError> {
            Ok(None)
        }

        fn decode_linear(&self, _path: &Path) -> Result<LinearImageF16, nokt_raw::RawError> {
            LinearImageF16::from_srgb_rgba8(2, 2, &[255_u8; 16])
        }
    }

    let d = tempfile::tempdir()?;
    let path = d.path().join("source.png");
    // A valid untagged container, with different dimensions from FixedDecoder.
    image::RgbImage::new(3, 3).save(&path)?;
    let mut registry = DecoderRegistry::default_v01();
    registry.register_front(Box::new(FixedDecoder));
    let job = ExportJob {
        originals: Originals::single(&path),
        decoder_slot: Default::default(),
        expected_card_photo: None,
        registry: Arc::new(registry),
        lut: None,
        path,
        params: EditParams::neutral(),
    };
    let dest = d.path().join("out.png");
    job.run(
        dest.clone(),
        &CancellationToken::default(),
        OutputDepth::Display8,
        |img, _, depth| {
            assert_eq!(depth, OutputDepth::Display8);
            assert_eq!(img.dimensions, nokt_types::ImageDimensions::new(2, 2));
            Ok(vec![200_u8; 2 * 2 * 4])
        },
    )?;
    assert_eq!(image::image_dimensions(&dest)?, (2, 2));
    Ok(())
}

#[test]
fn app_state_export_job_carries_configured_registry() -> TestResult {
    let d = tempfile::tempdir()?;
    let path = d.path().join("source.png");
    std::fs::write(&path, b"stub")?;
    let registry = Arc::new(DecoderRegistry::default_v01());
    let mut state = AppState::new(Arc::clone(&registry));
    state.open_path(&path)?;
    let id = state.active_entry().ok_or("missing entry")?.id;
    state.linear_ready_ids.insert(id);
    let job = state.export_job().ok_or("missing export job")?;
    assert!(Arc::ptr_eq(&job.registry, &registry));
    Ok(())
}

#[test]
fn decode_deadline_expires_before_render() -> TestResult {
    let dir = tempfile::tempdir()?;
    let photo = dir.path().join("timeout.png");
    image::RgbImage::new(2, 2).save(&photo)?;
    let mut state = AppState::default();
    state.open_path(&photo)?;
    let job = state.export_job().ok_or("job")?;
    assert!(matches!(
        job.decode(&CancellationToken::new(), std::time::Duration::ZERO),
        Err(WorkflowError::Timeout)
    ));
    Ok(())
}

fn jpeg_with_exif_and_gps(width: u32, height: u32) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    use image::ImageEncoder;
    let img = image::RgbImage::from_fn(width, height, |x, y| {
        let v = if (x + y).is_multiple_of(2) { 210 } else { 40 };
        image::Rgb([v, v.saturating_sub(20), v.saturating_sub(40)])
    });
    let exif = nokt_raw::ExportExifData {
        make: Some("NIKON CORPORATION".into()),
        model: Some("NIKON Z 8".into()),
        artist: Some("Nokt Photographer".into()),
        copyright: Some("2026 Nokt".into()),
        date_time: Some("2026:07:15 09:30:00".into()),
        date_time_original: Some("2026:07:15 09:30:00".into()),
        exposure_time: Some((1, 500)),
        f_number: Some((20, 10)),
        iso: Some(400),
        focal_length: Some((35, 1)),
        exposure_bias: Some((-2, 3)),
        lens_model: Some("NIKKOR Z 35mm f/1.8 S".into()),
        gps: Some(nokt_raw::ExportGpsData {
            lat_ref: 'N',
            lat: [(31, 1), (13, 1), (4800, 100)],
            lon_ref: 'E',
            lon: [(121, 1), (28, 1), (1200, 100)],
            alt_ref: Some(0),
            alt: Some((12, 1)),
        }),
        ..Default::default()
    };
    let raw_exif = nokt_raw::encode_exif_tiff_bytes(&exif, true, true, "TestCam");
    let mut bytes = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 95);
    enc.set_exif_metadata(raw_exif)?;
    enc.write_image(img.as_raw(), width, height, image::ExtendedColorType::Rgb8)?;
    Ok(bytes)
}

#[test]
fn naming_templates_conflict_policies_presets_and_pipelined_dedup() -> TestResult {
    use nokt_types::{ExportConflictPolicy, ExportFormat, ExportOptions, ExportSettingsFile};

    let opts = ExportOptions {
        format: ExportFormat::Jpeg,
        naming_template: "../{date}_{name}_{index}_{space}*?".into(),
        ..ExportOptions::default()
    };
    assert_eq!(
        format_export_filename(&opts.naming_template, "DSC_001", 3, Some("20260715"), &opts),
        "20260715_DSC_001_003_sRGB.jpg"
    );
    assert_eq!(
        format_export_filename("{date}-{name}", "DSC_001", 1, None, &opts),
        "DSC_001.jpg"
    );
    assert_eq!(
        format_export_filename("{name} - {index}", "DSC_001", 7, None, &opts),
        "DSC_001 - 007.jpg"
    );
    assert_eq!(
        format_export_filename("CON", "DSC_001", 1, None, &opts),
        "_CON.jpg"
    );
    assert_eq!(
        format_export_filename("nul", "DSC_001", 1, None, &opts),
        "_nul.jpg"
    );

    // ExportSettingsStore round-trip + preset name cap
    let dir = tempfile::tempdir()?;
    let store = ExportSettingsStore::new(dir.path().join("cfg").join("export.json"));
    assert_eq!(store.load()?, ExportSettingsFile::default());
    let mut state = AppState::default();
    assert!(!state.save_export_preset("   ".into(), opts.clone()));
    assert!(state.save_export_preset("My Web".into(), opts.clone()));
    store.save(state.export_settings())?;
    let loaded = store.load()?;
    assert_eq!(loaded.user_presets.len(), 1);
    assert_eq!(loaded.user_presets[0].name, "My Web");

    // Pipelined batch export with colliding template (`fixed`) auto-numbers cleanly + Skip works
    let src_dir = tempfile::tempdir()?;
    let out_dir = tempfile::tempdir()?;
    for name in ["a.png", "b.png", "c.png"] {
        image::RgbImage::new(8, 8).save(src_dir.path().join(name))?;
    }
    state.open_directory(src_dir.path())?;
    let colliding = ExportOptions {
        format: ExportFormat::Png,
        naming_template: "shoot".into(),
        conflict: ExportConflictPolicy::AutoNumber,
        ..ExportOptions::default()
    };
    let q = state.export_queue(ExportScope::Visible).ok_or("queue")?;
    let mut stages = Vec::new();
    let report = q.run_with_options(
        out_dir.path().to_owned(),
        &CancellationToken::new(),
        &colliding,
        |i, total, _, stage| stages.push((i, total, stage)),
        |_, _, _, _| Ok(vec![200u8; 8 * 8 * 4]),
    );
    assert_eq!(report.written.len(), 3);
    assert!(report.errors.is_empty());
    assert_eq!(stages.first(), Some(&(1, 3, ExportStage::Decode)));
    assert!(out_dir.path().join("shoot.png").exists());
    assert!(out_dir.path().join("shoot-2.png").exists());
    assert!(out_dir.path().join("shoot-3.png").exists());

    // Skip policy skips existing files without error
    let skip_opts = ExportOptions {
        conflict: ExportConflictPolicy::Skip,
        ..colliding.clone()
    };
    let q2 = state.export_queue(ExportScope::Visible).ok_or("queue")?;
    let report2 = q2.run_with_options(
        out_dir.path().to_owned(),
        &CancellationToken::new(),
        &skip_opts,
        |_, _, _, _| {},
        |_, _, _, _| Ok(vec![200u8; 8 * 8 * 4]),
    );
    assert_eq!(report2.written.len(), 0);
    assert_eq!(report2.skipped.len(), 3);
    assert!(report2.errors.is_empty());

    // Single-photo ExportQueue: AutoNumber resolves collision, unsupported ext fails, date token works
    let q_single = state.export_queue(ExportScope::Current).ok_or("single")?;
    let date_opts = ExportOptions {
        format: ExportFormat::Jpeg,
        naming_template: "{date}_{name}".into(),
        ..ExportOptions::default()
    };
    assert_eq!(
        q_single
            .suggested_name_for_options_with_date(&date_opts, Some("20260715"))
            .as_deref(),
        Some("20260715_a.jpg")
    );
    let existing = out_dir.path().join("shoot.png");
    let report_single = q_single.run_with_options(
        existing,
        &CancellationToken::new(),
        &colliding,
        |_, _, _, _| {},
        |_, _, _, _| Ok(vec![200u8; 8 * 8 * 4]),
    );
    assert_eq!(report_single.written.len(), 1);
    assert!(report_single.errors.is_empty());
    assert_eq!(
        report_single.written[0]
            .file_name()
            .and_then(|n| n.to_str()),
        Some("shoot-4.png")
    );

    let q_bad_ext = state.export_queue(ExportScope::Current).ok_or("bad_ext")?;
    let bad_report = q_bad_ext.run_with_options(
        out_dir.path().join("bad.bmp"),
        &CancellationToken::new(),
        &colliding,
        |_, _, _, _| {},
        |_, _, _, _| Ok(vec![200u8; 8 * 8 * 4]),
    );
    assert!(bad_report.written.is_empty());
    assert!(matches!(
        bad_report.errors.first(),
        Some((_, WorkflowError::Format))
    ));
    Ok(())
}
