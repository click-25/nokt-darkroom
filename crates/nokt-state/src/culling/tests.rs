use super::*;
use crate::CancellationToken;
use nokt_raw::{ExportExifData, encode_exif_tiff_bytes};
use std::fs;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn shot_order_filters_and_navigation_follow_displayed_positions() -> TestResult {
    let dir = tempfile::tempdir()?;
    for (name, day, body, lens, iso, focal) in [
        ("a.tif", "03", "A", "Wide", 100, 24),
        ("b.tif", "01", "B", "Long", 800, 100),
        ("c.tif", "02", "B", "Wide", 200, 28),
    ] {
        let data = ExportExifData {
            model: Some(body.into()),
            lens_model: Some(lens.into()),
            date_time_original: Some(format!("2026:10:{day} 12:00:00")),
            iso: Some(iso),
            focal_length: Some((focal, 1)),
            ..Default::default()
        };
        fs::write(
            dir.path().join(name),
            encode_exif_tiff_bytes(&data, false, true, "test"),
        )?;
    }
    image::RgbImage::new(4, 4).save(dir.path().join("d.png"))?;
    let mut state = AppState::default();
    state.open_path(dir.path())?;
    state.sort_library(LibrarySort::CaptureTime, false);
    assert_eq!(state.grid(), &[1, 2, 0, 3]);
    state.step_grid(false)?;
    assert_eq!(state.active_index(), Some(2));
    state.mark(4);
    state.sort_library(LibrarySort::Rating, true);
    assert_eq!(state.grid(), &[2, 0, 1, 3]);
    state.sort_library(LibrarySort::Iso, false);
    assert_eq!(state.grid(), &[0, 2, 1, 3]);
    state.sort_library(LibrarySort::FocalLength, true);
    assert_eq!(state.grid(), &[1, 2, 0, 3]);
    state.sort_library(LibrarySort::FileName, true);
    assert_eq!(state.grid(), &[3, 2, 1, 0]);
    assert_eq!(state.cameras(), ["A", "B"]);
    assert_eq!(state.lenses(), ["Long", "Wide"]);
    state.filter_camera(Some(1));
    state.filter_lens(Some(1));
    assert_eq!(state.grid(), &[2]);
    state.filter_rating(5);
    assert!(state.grid().is_empty());
    state.reset_library_filters();
    assert_eq!(state.grid(), &[3, 2, 1, 0]);
    let cancel = CancellationToken::new();
    cancel.cancel();
    assert!(ShotIndex::read(state.entries(), &cancel).is_none());
    Ok(())
}

#[test]
fn pairs_are_directory_local_and_do_not_merge_color_marks_or_rejects() -> TestResult {
    let dir = tempfile::tempdir()?;
    fs::create_dir(dir.path().join("other"))?;
    fs::write(dir.path().join("A.NEF"), b"raw")?;
    for name in ["a.jpg", "other/a.jpg"] {
        image::RgbImage::new(4, 4).save(dir.path().join(name))?;
    }
    let mut state = AppState::default();
    state.open_path(dir.path())?;
    state.select_index(1)?;
    state.set_color_label(ColorLabel::Green);
    state.mark(7);
    state.save_active_sidecar()?;
    state.collapse_pairs(true);
    assert_eq!(state.grid(), &[0, 2]);
    assert!(state.has_collapsed_jpeg(state.entries()[0].id));
    assert_eq!(state.review_rejected().paths().count(), 0);
    state.filter_format(LibraryFormat::Raw);
    assert_eq!(state.grid(), &[0]);
    state.filter_format(LibraryFormat::Jpeg);
    assert_eq!(state.grid(), &[1, 2]);
    state.filter_label(Some(ColorLabel::Green));
    assert_eq!(state.grid(), &[1]);
    assert_eq!(state.rejected_count(), 1);
    state.reset_library_filters();
    assert!(state.pairs_collapsed());
    assert_eq!(state.grid(), &[0, 2]);
    assert_eq!(state.rejected_count(), 0);
    let mut reopened = AppState::default();
    reopened.open_path(dir.path())?;
    assert_eq!(
        reopened.color_label(reopened.entries()[1].id),
        ColorLabel::Green
    );
    assert_eq!(
        reopened.color_label(reopened.entries()[0].id),
        ColorLabel::None
    );
    Ok(())
}

#[test]
fn rating_and_flags_intersect_and_can_be_cleared_independently() -> TestResult {
    let dir = tempfile::tempdir()?;
    for name in ["a.jpg", "b.jpg", "c.jpg", "d.jpg"] {
        image::RgbImage::new(4, 4).save(dir.path().join(name))?;
    }
    let mut state = AppState::default();
    state.open_path(dir.path())?;
    for (index, stars, mark) in [(0, 4, 6), (1, 5, 7), (2, 3, 6), (3, 5, 6)] {
        state.select_index(index)?;
        state.mark(stars);
        state.mark(mark);
    }
    state.set_color_label(ColorLabel::Green);
    state.sort_library(LibrarySort::FileName, true);
    state.filter_rating(4);
    state.filter_flag(LibraryFlag::Favorites);
    assert_eq!(state.grid(), &[3, 0]);
    state.filter_label(Some(ColorLabel::Green));
    assert_eq!(state.grid(), &[3]);
    state.mark(2);
    assert!(state.grid().is_empty());
    state.filter_label(None);
    assert_eq!(state.grid(), &[0]);
    assert!(state.ensure_visible()?);
    assert_eq!(state.active_index(), Some(0));
    state.filter_flag(LibraryFlag::All);
    assert_eq!(state.grid(), &[1, 0]);
    state.filter_flag(LibraryFlag::HideRejected);
    assert_eq!(state.grid(), &[0]);
    state.filter_rating(0);
    assert_eq!(state.grid(), &[3, 2, 0]);
    state.filter_rating(5);
    state.reset_library_filters();
    assert_eq!(state.grid(), &[3, 2, 1, 0]);
    assert_eq!(state.minimum_rating(), 0);
    assert_eq!(state.flag_filter(), LibraryFlag::All);
    Ok(())
}

#[test]
fn comparison_skips_its_reference_swaps_and_closes_on_filter_change() -> TestResult {
    let dir = tempfile::tempdir()?;
    for name in ["a.jpg", "b.jpg", "c.jpg"] {
        image::RgbImage::new(4, 4).save(dir.path().join(name))?;
    }
    let mut state = AppState::default();
    state.open_path(dir.path())?;
    state.select_index(1)?;
    assert!(state.pin_and_advance()?);
    assert_eq!(state.comparison_reference(), Some(1));
    assert_eq!(state.active_index(), Some(2));
    state.step_grid(false)?;
    assert_eq!(state.active_index(), Some(0));
    assert!(state.pin_and_advance()?);
    assert_eq!(state.comparison_reference(), Some(0));
    assert_eq!(state.active_index(), Some(1));
    state.mark(5);
    state.filter_rating(5);
    assert_eq!(state.comparison_reference(), None);
    assert!(!state.pin_and_advance()?);
    Ok(())
}

#[test]
fn grade_sections_follow_commits_history_and_batch_sync_without_losing_order() -> TestResult {
    let dir = tempfile::tempdir()?;
    for name in ["a.png", "b.png", "c.png"] {
        image::RgbImage::new(6, 6).save(dir.path().join(name))?;
    }
    let mut s = AppState::default();
    s.open_directory(dir.path())?;
    s.set_library_grouping(LibraryGrouping::Grade);
    assert_eq!(s.library_sections().len(), 1);
    assert_eq!(s.library_sections()[0].kind, SectionKind::Ungraded);
    s.mark(5);
    s.set_exposure_live(0.5);
    assert_eq!(s.library_sections()[0].count, 3);
    assert!(s.commit_live_edit());
    assert_eq!(s.grid(), &[1, 2, 0]);
    assert_eq!(s.library_sections()[1].visible, 2..3);
    s.undo();
    assert_eq!(s.grid(), &[0, 1, 2]);
    s.redo();
    assert_eq!(s.visible_position(), Some(2));
    s.reset_edits();
    assert_eq!(s.library_sections().len(), 1);
    s.undo();
    s.toggle_target(1);
    let prepared = s.batch().prepare(&CancellationToken::new())?;
    assert_eq!(s.apply_batch(prepared), 1);
    assert_eq!(s.grid(), &[2, 0, 1]);
    s.sort_library(LibrarySort::FileName, true);
    assert_eq!(s.grid(), &[2, 1, 0]);
    s.toggle_target(1);
    s.toggle_section(1);
    assert_eq!(s.grid(), &[2]);
    assert_eq!(s.target_count(), 0);
    assert!(s.ensure_visible()?);
    assert_eq!(s.active_index(), Some(2));
    s.toggle_section(0);
    assert!(s.grid().is_empty());
    assert!(s.export_queue(crate::ExportScope::Visible).is_none());
    assert_eq!(s.matched_count(), 3);
    assert_eq!(s.library_sections().len(), 2);
    s.toggle_section(0);
    s.apply_committed(|p| p.exposure = 0.7);
    assert_eq!(s.library_sections().len(), 1);
    assert_eq!(s.library_sections()[0].kind, SectionKind::Graded);
    assert_eq!(s.visible_position(), Some(0));
    s.set_library_grouping(LibraryGrouping::Batch);
    assert!(s.library_sections().is_empty());
    assert_eq!(s.grid(), &[2, 1, 0]);
    Ok(())
}
