use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use nokt_raw::{LinearImageF16, RawDecoder, RawError, ThumbnailRgba8};
use nokt_types::{ImageDimensions, ImageFormat, PhotoEntry, SidecarFile};

use super::*;

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct MockRawDecoder;

impl RawDecoder for MockRawDecoder {
    fn name(&self) -> &'static str {
        "mock-raw"
    }

    fn supports(&self, format: ImageFormat) -> bool {
        format == ImageFormat::NikonNef
    }

    fn decode_embedded_preview(&self, path: &Path) -> Result<Option<LinearImageF16>, RawError> {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if name.contains("late") {
            std::thread::sleep(Duration::from_millis(150));
            return Ok(Some(LinearImageF16::from_srgb_rgba8(
                8,
                8,
                &[96_u8; 8 * 8 * 4],
            )?));
        }
        if name.contains("good") {
            Ok(Some(LinearImageF16::from_srgb_rgba8(
                8,
                8,
                &[128_u8; 8 * 8 * 4],
            )?))
        } else {
            Ok(None)
        }
    }

    fn decode_linear(&self, path: &Path) -> Result<LinearImageF16, RawError> {
        let is_fail = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.contains("fail"));
        if is_fail {
            return Err(RawError::DecodeFailed("mock sensor failure".into()));
        }
        let mut image = LinearImageF16::from_srgb_rgba8(16, 16, &[200_u8; 16 * 16 * 4])?;
        image.as_shot_temperature_k = Some(4100.0);
        Ok(image)
    }

    fn decode_thumbnail(
        &self,
        _path: &Path,
        _max_edge: u32,
    ) -> Result<Option<ThumbnailRgba8>, RawError> {
        Ok(Some(ThumbnailRgba8 {
            dimensions: ImageDimensions::new(2, 2),
            rgba8: [10_u8, 20, 30, 255].repeat(4),
        }))
    }
}

fn state_with_mock() -> AppState {
    let mut registry = DecoderRegistry::default_v01();
    registry.register_front(Box::new(MockRawDecoder));
    AppState::new(Arc::new(registry))
}

fn poll_until<F>(
    state: &mut AppState,
    mut done: F,
) -> Result<Vec<DecodeEvent>, Box<dyn std::error::Error>>
where
    F: FnMut(&mut AppState, &[DecodeEvent]) -> bool,
{
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut collected = Vec::new();
    while Instant::now() < deadline {
        collected.extend(state.poll_decode_events());
        if done(state, &collected) {
            return Ok(collected);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Err("timed out waiting for decode events".into())
}

#[test]
fn decode_events_cache_linear_preview_and_forward_failures() -> TestResult {
    let dir = tempfile::tempdir()?;
    let good = dir.path().join("good.nef");
    let fail = dir.path().join("fail.nef");
    std::fs::write(&good, b"stub")?;
    std::fs::write(&fail, b"stub")?;

    let mut failed_state = state_with_mock();
    failed_state.open_path(&fail)?;
    let failed_id = failed_state.active_entry().ok_or("missing fail entry")?.id;
    assert!(!failed_state.is_active_linear_ready());
    let events = poll_until(&mut failed_state, |_, events| {
        events.iter().any(
            |event| matches!(event, DecodeEvent::Failed { photo_id, .. } if *photo_id == failed_id),
        )
    })?;
    let failed = events
        .iter()
        .find_map(|event| match event {
            DecodeEvent::Failed {
                photo_id, error, ..
            } if *photo_id == failed_id => Some(error.clone()),
            _ => None,
        })
        .ok_or("missing failure event")?;
    assert!(failed.contains("mock sensor failure"), "{failed}");
    assert!(failed_state.active_cached_preview().is_none());
    assert!(!failed_state.is_active_linear_ready());

    let mut state = state_with_mock();
    state.open_path(&good)?;
    let good_id = state.active_entry().ok_or("missing good entry")?.id;
    let events = poll_until(&mut state, |state, events| {
        let linear = state.is_active_linear_ready();
        let preview = events.iter().any(|event| {
            matches!(event, DecodeEvent::EmbeddedPreviewReady { photo_id, image, .. }
                if *photo_id == good_id && image.dimensions == ImageDimensions::new(8, 8))
        });
        linear && preview
    })?;
    assert!(events.iter().any(|event| {
        matches!(event, DecodeEvent::ScreenLinearReady { photo_id, image, .. }
            if *photo_id == good_id && image.dimensions == ImageDimensions::new(16, 16))
    }));
    let cached = state
        .active_cached_preview()
        .ok_or("missing cached preview")?;
    assert_eq!(cached.dimensions, ImageDimensions::new(16, 16));
    assert!(state.is_active_linear_ready());
    let params = state.live_params();
    assert_eq!(params.profile, RawProfile::Natural);
    assert_eq!(params.reference_temperature, 4100.0);
    assert_eq!(params.temperature, 4100.0);
    assert!(!state.can_undo());

    let good_index = state.active_index().ok_or("missing active index")?;
    state.select_index(good_index)?;
    assert!(state.is_active_linear_ready());
    assert_eq!(
        state.active_cached_preview().map(|img| img.dimensions),
        Some(ImageDimensions::new(16, 16))
    );
    std::thread::sleep(Duration::from_millis(30));
    assert!(state.poll_decode_events().is_empty());
    Ok(())
}

#[test]
fn late_embedded_preview_never_downgrades_stage_two_linear_cache() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("late.nef");
    std::fs::write(&path, b"stub")?;
    let fit = nokt_types::CameraMatch {
        tone: std::array::from_fn(|i| i as f32 / 32.0),
        chroma: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
    };
    let saved = EditParams {
        calibration: CameraCalibration::Reconstruct,
        profile: RawProfile::Camera,
        camera_match: Some(fit),
        ..EditParams::neutral()
    };
    write_sidecar_atomic(&path, &SidecarFile::new(saved))?;

    let mut state = state_with_mock();
    state.open_path(&path)?;
    let events = poll_until(&mut state, |state, _| state.is_active_linear_ready())?;
    assert!(events.iter().any(|event| matches!(
        event,
        DecodeEvent::ScreenLinearReady { image, .. }
            if image.dimensions == ImageDimensions::new(16, 16)
    )));
    assert_eq!(
        state.active_cached_preview().map(|img| img.dimensions),
        Some(ImageDimensions::new(16, 16))
    );
    std::thread::sleep(Duration::from_millis(250));
    let late = state.poll_decode_events();
    assert!(
        late.is_empty(),
        "late embedded preview must not be forwarded or cached: {late:?}"
    );
    assert_eq!(
        state.active_cached_preview().map(|img| img.dimensions),
        Some(ImageDimensions::new(16, 16))
    );
    assert!(state.is_active_linear_ready());
    assert_eq!(state.live_params().profile, RawProfile::Camera);
    assert!(state.live_params().camera_match.is_some());
    Ok(())
}

#[test]
fn loading_scanned_entries_hydrates_sidecar_library_and_params() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("photo.png");
    image::RgbImage::new(4, 4).save(&path)?;
    let mut sidecar = SidecarFile::new(EditParams {
        exposure: 1.75,
        ..EditParams::neutral()
    });
    sidecar.library.stars = 3;
    sidecar.library.favorite = true;
    write_sidecar_atomic(&path, &sidecar)?;

    let entries = scan_directory(dir.path())?;
    let mut state = AppState::default();
    assert_eq!(state.load_scanned_entries(entries, 0)?, 1);
    let id = state.active_entry().ok_or("missing entry")?.id;
    assert_eq!(state.live_params().exposure, 1.75);
    assert_eq!(state.marks(id), (3, true, false));
    Ok(())
}

#[test]
fn late_camera_metadata_rebases_history_without_losing_edits() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("good.nef");
    std::fs::write(&path, b"stub")?;

    let mut state = state_with_mock();
    state.open_path(&path)?;
    let id = state.active_entry().ok_or("missing entry")?.id;
    state.set_temperature_live(7000.0);
    assert!(state.commit_live_edit());
    assert!(state.can_undo());

    let events = poll_until(&mut state, |state, _| state.is_active_linear_ready())?;
    assert!(events.iter().any(
        |event| matches!(event, DecodeEvent::ScreenLinearReady { photo_id, .. } if *photo_id == id)
    ));
    assert_eq!(state.live_params().temperature, 7000.0);
    assert_eq!(state.live_params().reference_temperature, 4100.0);
    assert_eq!(state.live_params().profile, RawProfile::Natural);

    let restored = state.undo().ok_or("missing undo")?;
    assert_eq!(restored.temperature, 4100.0);
    assert_eq!(restored.reference_temperature, 4100.0);
    assert_eq!(restored.profile, RawProfile::Natural);
    assert!(!state.can_undo());
    assert!(state.redo().is_some());
    assert_eq!(state.live_params().temperature, 7000.0);
    Ok(())
}

#[test]
fn saved_sidecar_temperature_is_not_overwritten_by_late_metadata() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("good.nef");
    std::fs::write(&path, b"stub")?;
    let saved = EditParams {
        calibration: CameraCalibration::Reconstruct,
        profile: RawProfile::Camera,
        temperature: 7000.0,
        reference_temperature: 5500.0,
        ..EditParams::neutral()
    };
    write_sidecar_atomic(&path, &SidecarFile::new(saved.clone()))?;

    let mut state = state_with_mock();
    state.open_path(&path)?;
    assert_eq!(state.live_params().temperature, 7000.0);
    poll_until(&mut state, |state, _| state.is_active_linear_ready())?;
    assert_eq!(state.live_params().temperature, 7000.0);
    assert_eq!(state.live_params().reference_temperature, 5500.0);
    assert_eq!(state.live_params().profile, RawProfile::Natural);
    assert!(!state.can_undo());
    Ok(())
}

#[test]
fn thumbnail_queue_integrates_with_state_cache_and_empty_requests() -> TestResult {
    let dir = tempfile::tempdir()?;
    let a = dir.path().join("a.nef");
    let b = dir.path().join("b.nef");
    std::fs::write(&a, b"stub")?;
    std::fs::write(&b, b"stub")?;
    let mut state = state_with_mock();
    state.open_path(dir.path())?;
    let ids: Vec<PhotoId> = state.entries().iter().map(|e| e.id).collect();
    assert_eq!(ids.len(), 2);
    assert!(state.cached_thumbnail(&ids[0]).is_none());
    assert!(state.cached_thumbnail(&PhotoId::from_raw(999)).is_none());

    state.request_thumbnails_for_indices(&[0, 1, 99]);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut seen = Vec::new();
    while Instant::now() < deadline && seen.len() < 2 {
        seen.extend(state.poll_thumbnail_events());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(seen.len(), 2);
    for event in &seen {
        assert_eq!(event.thumbnail.dimensions, ImageDimensions::new(2, 2));
        assert_eq!(event.thumbnail.rgba8.len(), 16);
    }
    let first = state.cached_thumbnail(&ids[0]).ok_or("missing thumb a")?;
    let second = state.cached_thumbnail(&ids[1]).ok_or("missing thumb b")?;
    assert_eq!(first.dimensions, ImageDimensions::new(2, 2));
    assert_eq!(second.dimensions, ImageDimensions::new(2, 2));

    state.request_thumbnails_for_indices(&[0]);
    std::thread::sleep(Duration::from_millis(30));
    assert!(state.poll_thumbnail_events().is_empty());
    state.request_thumbnails_for_indices(&[]);
    assert!(state.poll_thumbnail_events().is_empty());
    Ok(())
}

#[test]
fn loading_scanned_entries_prunes_old_state_and_handles_empty_boundaries() -> TestResult {
    let dir = tempfile::tempdir()?;
    let first = dir.path().join("a.png");
    let second_dir = dir.path().join("second");
    std::fs::create_dir(&second_dir)?;
    image::RgbImage::new(4, 4).save(&first)?;
    let new_path = second_dir.join("b.png");
    image::RgbImage::new(4, 4).save(&new_path)?;

    let mut state = AppState::default();
    state.open_path(&first)?;
    let old_id = state.active_entry().ok_or("missing old")?.id;
    state.mark(5);
    state.add_mask(MaskKind::RadialGradient);
    state.set_exposure_live(1.0);
    assert!(state.commit_live_edit());

    let new_entry = PhotoEntry::from_path(new_path).ok_or("unsupported entry")?;
    assert_eq!(state.load_scanned_entries(vec![new_entry.clone()], 9)?, 1);
    assert_eq!(state.entries(), std::slice::from_ref(&new_entry));
    assert_eq!(state.active_index(), Some(0));
    assert_eq!(state.marks(old_id), (0, false, false));
    assert_eq!(state.marks(new_entry.id), (0, false, false));
    assert_eq!(state.active_entry().map(|e| e.id), Some(new_entry.id));
    assert_eq!(state.select_next()?.map(|e| e.id), Some(new_entry.id));
    assert_eq!(state.select_prev()?.map(|e| e.id), Some(new_entry.id));

    assert_eq!(state.load_scanned_entries(Vec::new(), 0)?, 0);
    assert_eq!(state.active_index(), None);
    assert!(state.active_entry().is_none());
    assert!(state.select_next()?.is_none());
    assert!(state.select_prev()?.is_none());
    assert!(state.select_index(0)?.is_none());
    assert!(state.save_active_sidecar()?.is_none());
    assert!(state.is_active_linear_ready());
    assert!(state.active_cached_preview().is_none());

    let directory_state = {
        let mut s = state_with_mock();
        s.open_directory(dir.path())?;
        s.entries().len()
    };
    assert_eq!(directory_state, 1);
    Ok(())
}
