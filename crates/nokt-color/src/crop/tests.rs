use super::*;

fn assert_valid_rect(r: CropRect) {
    assert!(r.left.is_finite() && r.top.is_finite());
    assert!(r.right.is_finite() && r.bottom.is_finite());
    assert!(r.left >= -1e-6 && r.left <= 1.0 + 1e-6, "left={}", r.left);
    assert!(r.top >= -1e-6 && r.top <= 1.0 + 1e-6, "top={}", r.top);
    assert!(
        r.right >= r.left + MIN_CROP_EXTENT - 1e-5 && r.right <= 1.0 + 1e-6,
        "left={} right={}",
        r.left,
        r.right
    );
    assert!(
        r.bottom >= r.top + MIN_CROP_EXTENT - 1e-5 && r.bottom <= 1.0 + 1e-6,
        "top={} bottom={}",
        r.top,
        r.bottom
    );
}

fn assert_aspect(r: CropRect, target_ratio: f32, image_aspect: f32) {
    let actual = (r.width() * image_aspect) / r.height();
    assert!(
        (actual - target_ratio).abs() < 1e-4,
        "expected ratio {target_ratio}, got {actual} for rect {r:?} (image_aspect={image_aspect})"
    );
}

#[test]
fn free_edges_adjust_only_target_edge_and_clamp() {
    let init = CropRect::normalized(0.2, 0.2, 0.8, 0.8);

    let left = drag_handle(init, CropHandle::Left, 0.1, 0.5, 0.0, 1.5);
    assert!((left.left - 0.3).abs() < 1e-6);
    assert_eq!((left.top, left.right, left.bottom), (0.2, 0.8, 0.8));

    let right = drag_handle(init, CropHandle::Right, -0.15, -0.5, 0.0, 1.5);
    assert!((right.right - 0.65).abs() < 1e-6);
    assert_eq!((right.left, right.top, right.bottom), (0.2, 0.2, 0.8));

    let top = drag_handle(init, CropHandle::Top, 0.5, 0.1, 0.0, 1.5);
    assert!((top.top - 0.3).abs() < 1e-6);
    assert_eq!((top.left, top.right, top.bottom), (0.2, 0.8, 0.8));

    let bottom = drag_handle(init, CropHandle::Bottom, -0.5, 0.5, 0.0, 1.5);
    assert!((bottom.bottom - 1.0).abs() < 1e-6);
    assert_eq!((bottom.left, bottom.top, bottom.right), (0.2, 0.2, 0.8));

    // Dragging past opposite edge clamps at minimum extent without inverting.
    let collapsed = drag_handle(init, CropHandle::Left, 2.0, 0.0, 0.0, 1.5);
    assert_valid_rect(collapsed);
    assert!((collapsed.right - collapsed.left - MIN_CROP_EXTENT).abs() < 1e-6);
}

#[test]
fn move_preserves_size_and_clamps_to_image() {
    let init = CropRect::normalized(0.2, 0.3, 0.6, 0.8);
    let moved = drag_handle(init, CropHandle::Move, 0.15, -0.1, 1.5, 1.5);
    assert!((moved.left - 0.35).abs() < 1e-6);
    assert!((moved.top - 0.2).abs() < 1e-6);
    assert!((moved.width() - 0.4).abs() < 1e-6);
    assert!((moved.height() - 0.5).abs() < 1e-6);

    let clamped = drag_handle(init, CropHandle::Move, 1.0, -1.0, 0.0, 1.5);
    assert!((clamped.right - 1.0).abs() < 1e-6);
    assert!((clamped.top - 0.0).abs() < 1e-6);
    assert!((clamped.width() - 0.4).abs() < 1e-6);
    assert!((clamped.height() - 0.5).abs() < 1e-6);
}

#[test]
fn locked_ratio_edges_anchor_opposite_edge_and_preserve_ratio() {
    let image_aspect = 1.5; // 3:2 landscape
    let ratio = 1.0; // 1:1 square => norm_r = 2/3
    let init = fit_aspect_ratio(
        CropRect::normalized(0.1, 0.0, 0.5, 0.6),
        ratio,
        image_aspect,
    );
    assert_aspect(init, ratio, image_aspect);

    // Drag Right edge outward: Left stays anchored, box expands vertically from top=0 without sticking.
    let grown = drag_handle(init, CropHandle::Right, 0.3, 0.0, ratio, image_aspect);
    assert_valid_rect(grown);
    assert_aspect(grown, ratio, image_aspect);
    assert!((grown.left - init.left).abs() < 1e-6);
    assert!(grown.width() > init.width() + 0.25);

    // Drag Right edge all the way past right border: caps cleanly when height hits 1.0.
    let maxed = drag_handle(init, CropHandle::Right, 2.0, 0.0, ratio, image_aspect);
    assert_valid_rect(maxed);
    assert_aspect(maxed, ratio, image_aspect);
    assert!((maxed.height() - 1.0).abs() < 1e-5);
    assert!((maxed.left - init.left).abs() < 1e-6);

    // Drag Left, Top, Bottom edges: opposite edge stays anchored, ratio stays exact.
    let from_left = drag_handle(init, CropHandle::Left, 0.1, 0.0, ratio, image_aspect);
    assert_valid_rect(from_left);
    assert_aspect(from_left, ratio, image_aspect);
    assert!((from_left.right - init.right).abs() < 1e-6);

    let from_bottom = drag_handle(init, CropHandle::Bottom, 0.0, 0.2, ratio, image_aspect);
    assert_valid_rect(from_bottom);
    assert_aspect(from_bottom, ratio, image_aspect);
    assert!((from_bottom.top - init.top).abs() < 1e-6);

    let from_top = drag_handle(
        CropRect::normalized(0.2, 0.3, 0.6, 0.9),
        CropHandle::Top,
        0.0,
        0.15,
        ratio,
        image_aspect,
    );
    assert_valid_rect(from_top);
    assert_aspect(from_top, ratio, image_aspect);
    assert!((from_top.bottom - 0.9).abs() < 1e-6);
}

#[test]
fn locked_ratio_corners_zero_jump_and_responsive_on_both_axes() {
    for &(image_aspect, ratio) in &[(1.5, 1.0), (1.5, 16.0 / 9.0), (0.6667, 0.8), (0.75, 1.5)] {
        let init = fit_aspect_ratio(
            CropRect::normalized(0.15, 0.15, 0.85, 0.85),
            ratio,
            image_aspect,
        );
        for handle in [
            CropHandle::TopLeft,
            CropHandle::TopRight,
            CropHandle::BottomLeft,
            CropHandle::BottomRight,
            CropHandle::Top,
            CropHandle::Bottom,
            CropHandle::Left,
            CropHandle::Right,
            CropHandle::Move,
        ] {
            // Zero delta produces zero jump.
            let same = drag_handle(init, handle, 0.0, 0.0, ratio, image_aspect);
            assert!(
                (same.left - init.left).abs() < 1e-5,
                "{handle:?}: {same:?} vs {init:?}"
            );
            assert!(
                (same.top - init.top).abs() < 1e-5,
                "{handle:?}: {same:?} vs {init:?}"
            );
            assert!(
                (same.right - init.right).abs() < 1e-5,
                "{handle:?}: {same:?} vs {init:?}"
            );
            assert!(
                (same.bottom - init.bottom).abs() < 1e-5,
                "{handle:?}: {same:?} vs {init:?}"
            );
        }

        // Corner drag responds smoothly even when moved purely horizontally or purely vertically.
        let se_x = drag_handle(
            init,
            CropHandle::BottomRight,
            -0.1,
            0.0,
            ratio,
            image_aspect,
        );
        assert_valid_rect(se_x);
        assert_aspect(se_x, ratio, image_aspect);
        assert!((se_x.left - init.left).abs() < 1e-6);
        assert!((se_x.top - init.top).abs() < 1e-6);
        assert!(se_x.width() < init.width());

        let se_y = drag_handle(
            init,
            CropHandle::BottomRight,
            0.0,
            -0.1,
            ratio,
            image_aspect,
        );
        assert_valid_rect(se_y);
        assert_aspect(se_y, ratio, image_aspect);
        assert!((se_y.left - init.left).abs() < 1e-6);
        assert!((se_y.top - init.top).abs() < 1e-6);
        assert!(se_y.height() < init.height());
    }
}

#[test]
fn free_ratio_preserves_existing_frame_and_preset_browsing_fits_centered() {
    let cropped = CropRect::normalized(0.2, 0.1, 0.7, 0.8);
    assert_eq!(fit_aspect_ratio(cropped, 0.0, 1.5), cropped);

    let full_square = fit_aspect_ratio(CropRect::FULL, 1.0, 1.5);
    assert_aspect(full_square, 1.0, 1.5);
    assert!((full_square.left - (1.0 - 2.0 / 3.0) * 0.5).abs() < 1e-5);
    assert!((full_square.top - 0.0).abs() < 1e-5);
    assert!((full_square.bottom - 1.0).abs() < 1e-5);
}

#[test]
fn flip_and_turn_keep_coordinates_ordered_and_invertible() {
    let approx = |a: CropRect, b: CropRect| {
        assert!((a.left - b.left).abs() < 1e-6, "{a:?} vs {b:?}");
        assert!((a.top - b.top).abs() < 1e-6, "{a:?} vs {b:?}");
        assert!((a.right - b.right).abs() < 1e-6, "{a:?} vs {b:?}");
        assert!((a.bottom - b.bottom).abs() < 1e-6, "{a:?} vs {b:?}");
    };
    let rect = CropRect::normalized(0.1, 0.2, 0.6, 0.9);
    let fx = rect.flip_x();
    assert_valid_rect(fx);
    assert!((fx.left - 0.4).abs() < 1e-6);
    assert!((fx.right - 0.9).abs() < 1e-6);
    approx(fx.flip_x(), rect);

    let fy = rect.flip_y();
    assert_valid_rect(fy);
    assert!((fy.top - 0.1).abs() < 1e-6);
    assert!((fy.bottom - 0.8).abs() < 1e-6);
    approx(fy.flip_y(), rect);

    let cw = rect.turn(true);
    assert_valid_rect(cw);
    approx(cw.turn(false), rect);
}

#[test]
fn redraw_respects_locked_ratio_and_handles_non_finite_inputs() {
    let drawn = redraw_live(0.2, 0.2, 0.7, 0.6, 1.0, 1.5);
    assert_valid_rect(drawn);
    assert_aspect(drawn, 1.0, 1.5);
    assert!((drawn.left - 0.2).abs() < 1e-6);
    assert!((drawn.top - 0.2).abs() < 1e-6);

    let safe = drag_handle(
        CropRect::FULL,
        CropHandle::Right,
        f32::NAN,
        f32::INFINITY,
        f32::NAN,
        0.0,
    );
    assert_valid_rect(safe);
}

#[test]
fn hit_test_reaches_all_corners_edges_interior_and_outer_margin() {
    // Normal crop box [100..500] x [80..380]
    assert_eq!(
        hit_test(100.0, 80.0, 500.0, 380.0, 92.0, 74.0),
        Some(CropHandle::TopLeft)
    );
    assert_eq!(
        hit_test(100.0, 80.0, 500.0, 380.0, 508.0, 82.0),
        Some(CropHandle::TopRight)
    );
    assert_eq!(
        hit_test(100.0, 80.0, 500.0, 380.0, 95.0, 385.0),
        Some(CropHandle::BottomLeft)
    );
    assert_eq!(
        hit_test(100.0, 80.0, 500.0, 380.0, 510.0, 390.0),
        Some(CropHandle::BottomRight)
    );

    // Full-span edge hit-testing, including outside the photo edge into the mat margin
    assert_eq!(
        hit_test(100.0, 80.0, 500.0, 380.0, 220.0, 72.0),
        Some(CropHandle::Top)
    );
    assert_eq!(
        hit_test(100.0, 80.0, 500.0, 380.0, 410.0, 388.0),
        Some(CropHandle::Bottom)
    );
    assert_eq!(
        hit_test(100.0, 80.0, 500.0, 380.0, 92.0, 240.0),
        Some(CropHandle::Left)
    );
    assert_eq!(
        hit_test(100.0, 80.0, 500.0, 380.0, 509.0, 150.0),
        Some(CropHandle::Right)
    );

    // Anywhere inside away from handles moves the box
    assert_eq!(
        hit_test(100.0, 80.0, 500.0, 380.0, 150.0, 130.0),
        Some(CropHandle::Move)
    );
    assert_eq!(
        hit_test(100.0, 80.0, 500.0, 380.0, 450.0, 330.0),
        Some(CropHandle::Move)
    );

    // Far outside returns None
    assert_eq!(hit_test(100.0, 80.0, 500.0, 380.0, 40.0, 40.0), None);
    assert_eq!(hit_test(100.0, 80.0, 500.0, 380.0, 560.0, 220.0), None);

    // Even on a tiny 24x24px crop box, all 9 zones remain individually reachable
    assert_eq!(
        hit_test(100.0, 100.0, 124.0, 124.0, 100.0, 100.0),
        Some(CropHandle::TopLeft)
    );
    assert_eq!(
        hit_test(100.0, 100.0, 124.0, 124.0, 124.0, 100.0),
        Some(CropHandle::TopRight)
    );
    assert_eq!(
        hit_test(100.0, 100.0, 124.0, 124.0, 100.0, 124.0),
        Some(CropHandle::BottomLeft)
    );
    assert_eq!(
        hit_test(100.0, 100.0, 124.0, 124.0, 124.0, 124.0),
        Some(CropHandle::BottomRight)
    );
    assert_eq!(
        hit_test(100.0, 100.0, 124.0, 124.0, 112.0, 100.0),
        Some(CropHandle::Top)
    );
    assert_eq!(
        hit_test(100.0, 100.0, 124.0, 124.0, 112.0, 124.0),
        Some(CropHandle::Bottom)
    );
    assert_eq!(
        hit_test(100.0, 100.0, 124.0, 124.0, 100.0, 112.0),
        Some(CropHandle::Left)
    );
    assert_eq!(
        hit_test(100.0, 100.0, 124.0, 124.0, 124.0, 112.0),
        Some(CropHandle::Right)
    );
    assert_eq!(
        hit_test(100.0, 100.0, 124.0, 124.0, 112.0, 112.0),
        Some(CropHandle::Move)
    );
}

#[test]
fn parse_custom_ratio_accepts_two_fields_colons_slashes_and_dot_notation() {
    let assert_parsed = |w: &str, h: &str, exp_r: f32, exp_w: f32, exp_h: f32| {
        let parsed = parse_custom_ratio(w, h);
        assert!(parsed.is_some(), "expected ({w:?}, {h:?}) to parse");
        if let Some((r, pw, ph)) = parsed {
            assert!((r - exp_r).abs() < 1e-4, "ratio {r} != {exp_r}");
            assert!((pw - exp_w).abs() < 1e-4, "w {pw} != {exp_w}");
            assert!((ph - exp_h).abs() < 1e-4, "h {ph} != {exp_h}");
        }
    };

    assert_parsed("2.35", "1", 2.35, 2.35, 1.0);
    assert_parsed("2.35", "", 2.35, 2.35, 1.0);
    assert_parsed("2.35:1", "", 2.35, 2.35, 1.0);
    assert_parsed("2.35：1", "", 2.35, 2.35, 1.0);
    assert_parsed("2.35/1", "", 2.35, 2.35, 1.0);
    assert_parsed("2.35.1", "", 2.35, 2.35, 1.0);
    assert_parsed("65", "24", 65.0 / 24.0, 65.0, 24.0);
    assert_parsed("9", "16", 9.0 / 16.0, 9.0, 16.0);

    assert_eq!(parse_custom_ratio("", "1"), None);
    assert_eq!(parse_custom_ratio("0", "1"), None);
    assert_eq!(parse_custom_ratio("2.35", "0"), None);
    assert_eq!(parse_custom_ratio("-3", "2"), None);
    assert_eq!(parse_custom_ratio("100", "1"), None);
    assert_eq!(parse_custom_ratio("abc", "1"), None);

    assert_eq!(format_ratio_part(2.35), "2.35");
    assert_eq!(format_ratio_part(1.0), "1");
    assert_eq!(format_ratio_part(16.0), "16");
    assert_eq!(format_ratio_part(1.50), "1.5");
}

#[test]
fn crop_history_tracks_undo_redo_dedup_and_branch_truncation() {
    let base = CropDraft {
        frame: CropRect::FULL,
        ratio: 0.0,
        ratio_preset: 0,
        ratio_base: CropRect::FULL,
        custom_w: String::new(),
        custom_h: String::new(),
        geometry: nokt_types::Geometry::default(),
    };
    let step1 = CropDraft {
        frame: CropRect::normalized(0.1, 0.0, 0.9, 1.0),
        ratio_base: CropRect::normalized(0.1, 0.0, 0.9, 1.0),
        ..base.clone()
    };
    let step2 = CropDraft {
        frame: fit_aspect_ratio(step1.frame, 2.35, 1.5),
        ratio: 2.35,
        ratio_preset: 8,
        custom_w: "2.35".into(),
        custom_h: "1".into(),
        ..step1.clone()
    };
    let branch = CropDraft {
        geometry: nokt_types::Geometry {
            angle: 4.5,
            ..Default::default()
        },
        ..step1.clone()
    };

    let mut hist = CropHistory::default();
    hist.reset(base.clone());
    assert!(!hist.can_undo());
    assert!(!hist.can_redo());

    assert!(!hist.push(base.clone()));
    assert!(!hist.can_undo());

    assert!(hist.push(step1.clone()));
    assert!(hist.push(step2.clone()));
    assert!(hist.can_undo());
    assert!(!hist.can_redo());

    assert_eq!(hist.undo(), Some(&step1));
    assert!(hist.can_undo());
    assert!(hist.can_redo());
    assert_eq!(hist.undo(), Some(&base));
    assert!(!hist.can_undo());
    assert_eq!(hist.undo(), None);

    assert_eq!(hist.redo(), Some(&step1));
    assert!(hist.push(branch.clone()));
    assert!(!hist.can_redo());
    assert_eq!(hist.undo(), Some(&step1));
    assert_eq!(hist.redo(), Some(&branch));

    hist.clear();
    assert!(!hist.can_undo());
    assert!(!hist.can_redo());
}
