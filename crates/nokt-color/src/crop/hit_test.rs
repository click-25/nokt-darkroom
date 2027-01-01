//! Pixel-space hit-testing for the 8-handle crop overlay (4 corners, 4 edges, interior move).

use super::CropHandle;

/// Hit-tests logical pointer coordinates `(mx, my)` against a crop rectangle in pixel space.
///
/// Corners take priority over edges, edges span their full length (including outward mat
/// breathing margin), and any remaining interior point selects [`CropHandle::Move`].
#[must_use]
pub fn hit_test(
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    mx: f32,
    my: f32,
) -> Option<CropHandle> {
    if ![left, top, right, bottom, mx, my]
        .iter()
        .all(|v| v.is_finite())
    {
        return None;
    }
    let (x0, x1) = if left <= right {
        (left, right)
    } else {
        (right, left)
    };
    let (y0, y1) = if top <= bottom {
        (top, bottom)
    } else {
        (bottom, top)
    };
    let w = (x1 - x0).max(1.0);
    let h = (y1 - y0).max(1.0);
    let c_out = 15.0_f32;
    let c_in = (w.min(h) * 0.28).clamp(5.0, 14.0);
    let e_out = 12.0_f32;
    let e_in = (w.min(h) * 0.22).clamp(4.0, 10.0);

    if let Some(corner) = hit_corner(x0, y0, x1, y1, mx, my, c_out, c_in) {
        return Some(corner);
    }
    if let Some(edge) = hit_edge(x0, y0, x1, y1, mx, my, e_out, e_in) {
        return Some(edge);
    }
    if mx >= x0 && mx <= x1 && my >= y0 && my <= y1 {
        Some(CropHandle::Move)
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn hit_corner(
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    mx: f32,
    my: f32,
    out: f32,
    inside: f32,
) -> Option<CropHandle> {
    [
        (
            CropHandle::TopLeft,
            mx >= x0 - out && mx <= x0 + inside && my >= y0 - out && my <= y0 + inside,
            (mx - x0).powi(2) + (my - y0).powi(2),
        ),
        (
            CropHandle::TopRight,
            mx >= x1 - inside && mx <= x1 + out && my >= y0 - out && my <= y0 + inside,
            (mx - x1).powi(2) + (my - y0).powi(2),
        ),
        (
            CropHandle::BottomLeft,
            mx >= x0 - out && mx <= x0 + inside && my >= y1 - inside && my <= y1 + out,
            (mx - x0).powi(2) + (my - y1).powi(2),
        ),
        (
            CropHandle::BottomRight,
            mx >= x1 - inside && mx <= x1 + out && my >= y1 - inside && my <= y1 + out,
            (mx - x1).powi(2) + (my - y1).powi(2),
        ),
    ]
    .into_iter()
    .filter(|(_, hit, _)| *hit)
    .min_by(|a, b| a.2.total_cmp(&b.2))
    .map(|(handle, _, _)| handle)
}

#[allow(clippy::too_many_arguments)]
fn hit_edge(
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    mx: f32,
    my: f32,
    out: f32,
    inside: f32,
) -> Option<CropHandle> {
    [
        (
            CropHandle::Top,
            mx >= x0 - out && mx <= x1 + out && my >= y0 - out && my <= y0 + inside,
            (my - y0).abs(),
        ),
        (
            CropHandle::Bottom,
            mx >= x0 - out && mx <= x1 + out && my >= y1 - inside && my <= y1 + out,
            (my - y1).abs(),
        ),
        (
            CropHandle::Left,
            my >= y0 - out && my <= y1 + out && mx >= x0 - out && mx <= x0 + inside,
            (mx - x0).abs(),
        ),
        (
            CropHandle::Right,
            my >= y0 - out && my <= y1 + out && mx >= x1 - inside && mx <= x1 + out,
            (mx - x1).abs(),
        ),
    ]
    .into_iter()
    .filter(|(_, hit, _)| *hit)
    .min_by(|a, b| a.2.total_cmp(&b.2))
    .map(|(handle, _, _)| handle)
}
