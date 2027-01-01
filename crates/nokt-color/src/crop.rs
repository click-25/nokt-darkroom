//! Deterministic crop-frame geometry for 8-handle resizing, panning, redrawing, and aspect-ratio fitting.
//!
//! All coordinates are normalized `[0.0, 1.0]` in the geometry-corrected preview frame.
//! Kept pure and UI-free in L1 so every handle, boundary clamp, and locked aspect ratio
//! is covered by deterministic unit tests.

/// Minimum normalized width or height of a crop frame (aligned with `EditParams::clamped`).
pub const MIN_CROP_EXTENT: f32 = 0.01;

/// Normalized crop rectangle `[left, top, right, bottom]` inside `[0.0, 1.0]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CropRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl CropRect {
    /// Full uncropped frame `[0, 0, 1, 1]`.
    pub const FULL: Self = Self {
        left: 0.0,
        top: 0.0,
        right: 1.0,
        bottom: 1.0,
    };

    /// Constructs an ordered, finite crop rectangle clamped to `[0.0, 1.0]`
    /// with at least [`MIN_CROP_EXTENT`] along each axis.
    #[must_use]
    pub fn normalized(ax: f32, ay: f32, bx: f32, by: f32) -> Self {
        let ax = sanitize_unit(ax, 0.0);
        let bx = sanitize_unit(bx, 1.0);
        let ay = sanitize_unit(ay, 0.0);
        let by = sanitize_unit(by, 1.0);
        let (mut left, mut right) = if ax <= bx { (ax, bx) } else { (bx, ax) };
        let (mut top, mut bottom) = if ay <= by { (ay, by) } else { (by, ay) };

        if right - left < MIN_CROP_EXTENT {
            let mid = 0.5 * (left + right);
            left = (mid - 0.5 * MIN_CROP_EXTENT).clamp(0.0, 1.0 - MIN_CROP_EXTENT);
            right = left + MIN_CROP_EXTENT;
        }
        if bottom - top < MIN_CROP_EXTENT {
            let mid = 0.5 * (top + bottom);
            top = (mid - 0.5 * MIN_CROP_EXTENT).clamp(0.0, 1.0 - MIN_CROP_EXTENT);
            bottom = top + MIN_CROP_EXTENT;
        }
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    /// Converts sidecar margins `[left, top, right, bottom]` into a normalized crop rectangle.
    #[must_use]
    pub fn from_margins(margins: [f32; 4]) -> Self {
        Self::normalized(margins[0], margins[1], 1.0 - margins[2], 1.0 - margins[3])
    }

    /// Converts this rectangle into sidecar margins `[left, top, right, bottom]`.
    #[must_use]
    pub fn to_margins(self) -> [f32; 4] {
        let r = Self::normalized(self.left, self.top, self.right, self.bottom);
        [r.left, r.top, 1.0 - r.right, 1.0 - r.bottom]
    }

    #[must_use]
    pub fn width(self) -> f32 {
        (self.right - self.left).max(0.0)
    }

    #[must_use]
    pub fn height(self) -> f32 {
        (self.bottom - self.top).max(0.0)
    }

    /// Mirrors horizontally while preserving `left <= right`.
    #[must_use]
    pub fn flip_x(self) -> Self {
        let r = Self::normalized(self.left, self.top, self.right, self.bottom);
        Self {
            left: 1.0 - r.right,
            top: r.top,
            right: 1.0 - r.left,
            bottom: r.bottom,
        }
    }

    /// Mirrors vertically while preserving `top <= bottom`.
    #[must_use]
    pub fn flip_y(self) -> Self {
        let r = Self::normalized(self.left, self.top, self.right, self.bottom);
        Self {
            left: r.left,
            top: 1.0 - r.bottom,
            right: r.right,
            bottom: 1.0 - r.top,
        }
    }

    /// Rotates by 90 degrees while preserving `left <= right` and `top <= bottom`.
    #[must_use]
    pub fn turn(self, clockwise: bool) -> Self {
        let r = Self::normalized(self.left, self.top, self.right, self.bottom);
        if clockwise {
            Self {
                left: 1.0 - r.bottom,
                top: r.left,
                right: 1.0 - r.top,
                bottom: r.right,
            }
        } else {
            Self {
                left: r.top,
                top: 1.0 - r.right,
                right: r.bottom,
                bottom: 1.0 - r.left,
            }
        }
    }
}

/// Interactive handle on the crop overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CropHandle {
    TopLeft = 1,
    TopRight = 2,
    BottomLeft = 3,
    BottomRight = 4,
    Top = 5,
    Bottom = 6,
    Left = 7,
    Right = 8,
    Move = 9,
}

impl CropHandle {
    /// Decodes the integer handle ID shared with the Slint crop overlay.
    #[must_use]
    pub const fn from_id(id: i32) -> Option<Self> {
        match id {
            1 => Some(Self::TopLeft),
            2 => Some(Self::TopRight),
            3 => Some(Self::BottomLeft),
            4 => Some(Self::BottomRight),
            5 => Some(Self::Top),
            6 => Some(Self::Bottom),
            7 => Some(Self::Left),
            8 => Some(Self::Right),
            9 => Some(Self::Move),
            _ => None,
        }
    }
}

/// Updates a crop rectangle when dragging any corner, edge, or the interior move zone.
///
/// `du` and `dv` are normalized pointer deltas from the drag start (`0.0, 0.0` produces
/// zero jump). When `ratio > 0.0`, the target physical aspect ratio `width / height`
/// is strictly preserved within `[0.0, 1.0]`.
#[must_use]
pub fn drag_handle(
    initial: CropRect,
    handle: CropHandle,
    du: f32,
    dv: f32,
    ratio: f32,
    image_aspect: f32,
) -> CropRect {
    let init = CropRect::normalized(initial.left, initial.top, initial.right, initial.bottom);
    let du = if du.is_finite() { du } else { 0.0 };
    let dv = if dv.is_finite() { dv } else { 0.0 };
    let safe_aspect = sanitize_aspect(image_aspect);
    let locked = sanitize_ratio(ratio);

    match handle {
        CropHandle::Move => drag_move(init, du, dv),
        CropHandle::Left => drag_edge_x(init, false, du, locked, safe_aspect),
        CropHandle::Right => drag_edge_x(init, true, du, locked, safe_aspect),
        CropHandle::Top => drag_edge_y(init, false, dv, locked, safe_aspect),
        CropHandle::Bottom => drag_edge_y(init, true, dv, locked, safe_aspect),
        CropHandle::TopLeft => drag_corner(init, -1.0, -1.0, du, dv, locked, safe_aspect),
        CropHandle::TopRight => drag_corner(init, 1.0, -1.0, du, dv, locked, safe_aspect),
        CropHandle::BottomLeft => drag_corner(init, -1.0, 1.0, du, dv, locked, safe_aspect),
        CropHandle::BottomRight => drag_corner(init, 1.0, 1.0, du, dv, locked, safe_aspect),
    }
}

/// Computes the live crop box while dragging out a new rectangle from `(start_u, start_v)`
/// to `(cur_u, cur_v)`. May be smaller than [`MIN_CROP_EXTENT`] while dragging; the caller
/// restores the previous box on release if either dimension stays below [`MIN_CROP_EXTENT`].
#[must_use]
pub fn redraw_live(
    start_u: f32,
    start_v: f32,
    cur_u: f32,
    cur_v: f32,
    ratio: f32,
    image_aspect: f32,
) -> CropRect {
    let su = sanitize_unit(start_u, 0.0);
    let sv = sanitize_unit(start_v, 0.0);
    let cu = sanitize_unit(cur_u, su);
    let cv = sanitize_unit(cur_v, sv);
    let safe_aspect = sanitize_aspect(image_aspect);

    let Some(target_ratio) = sanitize_ratio(ratio) else {
        return CropRect {
            left: su.min(cu),
            top: sv.min(cv),
            right: su.max(cu),
            bottom: sv.max(cv),
        };
    };

    let dx = cu - su;
    let dy = cv - sv;
    let sx = if dx < 0.0 || (dx == 0.0 && su > 0.5) {
        -1.0
    } else {
        1.0
    };
    let sy = if dy < 0.0 || (dy == 0.0 && sv > 0.5) {
        -1.0
    } else {
        1.0
    };
    let avail_w = if sx < 0.0 { su } else { 1.0 - su };
    let avail_h = if sy < 0.0 { sv } else { 1.0 - sv };
    let norm_r = target_ratio / safe_aspect;
    let max_w = avail_w.min(avail_h * norm_r).max(0.0);
    let proj_h =
        (dx.abs() * safe_aspect * target_ratio + dy.abs()) / (target_ratio * target_ratio + 1.0);
    let w = clamp_ordered(proj_h * norm_r, 0.0, max_w);
    let h = (w / norm_r).min(avail_h);

    let (left, right) = if sx < 0.0 { (su - w, su) } else { (su, su + w) };
    let (top, bottom) = if sy < 0.0 { (sv - h, sv) } else { (sv, sv + h) };
    CropRect {
        left,
        top,
        right,
        bottom,
    }
}

/// Fits a locked aspect ratio centered inside `base`.
///
/// When `ratio <= 0.0` (Free), returns `base` unchanged so unlocking the aspect ratio
/// preserves the user's current framing.
#[must_use]
pub fn fit_aspect_ratio(base: CropRect, ratio: f32, image_aspect: f32) -> CropRect {
    let base = CropRect::normalized(base.left, base.top, base.right, base.bottom);
    let Some(target_ratio) = sanitize_ratio(ratio) else {
        return base;
    };
    let safe_aspect = sanitize_aspect(image_aspect);
    let norm_r = target_ratio / safe_aspect;
    let bw = base.width();
    let bh = base.height();
    let (min_w, _) = min_extents_for_ratio(norm_r);

    let mut w = bw.min(bh * norm_r);
    let max_img_w = 1.0_f32.min(norm_r);
    w = clamp_ordered(w, min_w.min(max_img_w), max_img_w);
    let h = clamp_ordered(w / norm_r, 0.0, 1.0);

    let cx = 0.5 * (base.left + base.right);
    let cy = 0.5 * (base.top + base.bottom);
    let left = clamp_ordered(cx - 0.5 * w, 0.0, 1.0 - w);
    let top = clamp_ordered(cy - 0.5 * h, 0.0, 1.0 - h);
    CropRect {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

fn drag_move(init: CropRect, du: f32, dv: f32) -> CropRect {
    let w = init.width();
    let h = init.height();
    let left = clamp_ordered(init.left + du, 0.0, 1.0 - w);
    let top = clamp_ordered(init.top + dv, 0.0, 1.0 - h);
    CropRect {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

fn drag_edge_x(
    init: CropRect,
    is_right: bool,
    du: f32,
    locked_ratio: Option<f32>,
    image_aspect: f32,
) -> CropRect {
    let Some(target_ratio) = locked_ratio else {
        if is_right {
            let right = clamp_ordered(init.right + du, init.left + MIN_CROP_EXTENT, 1.0);
            return CropRect { right, ..init };
        }
        let left = clamp_ordered(init.left + du, 0.0, init.right - MIN_CROP_EXTENT);
        return CropRect { left, ..init };
    };

    let norm_r = target_ratio / image_aspect;
    let (min_w, _) = min_extents_for_ratio(norm_r);
    let cy = 0.5 * (init.top + init.bottom);

    let (raw_w, avail_w) = if is_right {
        ((init.right + du) - init.left, 1.0 - init.left)
    } else {
        (init.right - (init.left + du), init.right)
    };
    let max_w = avail_w.min(norm_r).max(0.0);
    let w = clamp_ordered(raw_w, min_w.min(max_w), max_w);
    let h = clamp_ordered(w / norm_r, 0.0, 1.0);
    let top = clamp_ordered(cy - 0.5 * h, 0.0, 1.0 - h);

    if is_right {
        CropRect {
            left: init.left,
            top,
            right: init.left + w,
            bottom: top + h,
        }
    } else {
        CropRect {
            left: init.right - w,
            top,
            right: init.right,
            bottom: top + h,
        }
    }
}

fn drag_edge_y(
    init: CropRect,
    is_bottom: bool,
    dv: f32,
    locked_ratio: Option<f32>,
    image_aspect: f32,
) -> CropRect {
    let Some(target_ratio) = locked_ratio else {
        if is_bottom {
            let bottom = clamp_ordered(init.bottom + dv, init.top + MIN_CROP_EXTENT, 1.0);
            return CropRect { bottom, ..init };
        }
        let top = clamp_ordered(init.top + dv, 0.0, init.bottom - MIN_CROP_EXTENT);
        return CropRect { top, ..init };
    };

    let norm_r = target_ratio / image_aspect;
    let (_, min_h) = min_extents_for_ratio(norm_r);
    let cx = 0.5 * (init.left + init.right);

    let (raw_h, avail_h) = if is_bottom {
        ((init.bottom + dv) - init.top, 1.0 - init.top)
    } else {
        (init.bottom - (init.top + dv), init.bottom)
    };
    let max_h = avail_h.min(1.0 / norm_r).max(0.0);
    let h = clamp_ordered(raw_h, min_h.min(max_h), max_h);
    let w = clamp_ordered(h * norm_r, 0.0, 1.0);
    let left = clamp_ordered(cx - 0.5 * w, 0.0, 1.0 - w);

    if is_bottom {
        CropRect {
            left,
            top: init.top,
            right: left + w,
            bottom: init.top + h,
        }
    } else {
        CropRect {
            left,
            top: init.bottom - h,
            right: left + w,
            bottom: init.bottom,
        }
    }
}

fn drag_corner(
    init: CropRect,
    sx: f32,
    sy: f32,
    du: f32,
    dv: f32,
    locked_ratio: Option<f32>,
    image_aspect: f32,
) -> CropRect {
    let anchor_x = if sx < 0.0 { init.right } else { init.left };
    let anchor_y = if sy < 0.0 { init.bottom } else { init.top };
    let avail_w = if sx < 0.0 {
        init.right
    } else {
        1.0 - init.left
    };
    let avail_h = if sy < 0.0 {
        init.bottom
    } else {
        1.0 - init.top
    };
    let des_w = init.width() + sx * du;
    let des_h = init.height() + sy * dv;

    let (w, h) = match locked_ratio {
        None => (
            clamp_ordered(des_w, MIN_CROP_EXTENT.min(avail_w), avail_w),
            clamp_ordered(des_h, MIN_CROP_EXTENT.min(avail_h), avail_h),
        ),
        Some(target_ratio) => {
            let norm_r = target_ratio / image_aspect;
            let (min_w, _) = min_extents_for_ratio(norm_r);
            let max_w = avail_w.min(avail_h * norm_r).max(0.0);
            // Orthogonal projection in physical aspect space gives C-infinity smooth
            // 1:1 diagonal tracking, responsiveness along either axis, and zero jump at du=dv=0.
            let proj_h =
                (des_w * image_aspect * target_ratio + des_h) / (target_ratio * target_ratio + 1.0);
            let w = clamp_ordered(proj_h * norm_r, min_w.min(max_w), max_w);
            let h = clamp_ordered(w / norm_r, 0.0, avail_h);
            (w, h)
        }
    };

    let (left, right) = if sx < 0.0 {
        (anchor_x - w, anchor_x)
    } else {
        (anchor_x, anchor_x + w)
    };
    let (top, bottom) = if sy < 0.0 {
        (anchor_y - h, anchor_y)
    } else {
        (anchor_y, anchor_y + h)
    };
    CropRect {
        left,
        top,
        right,
        bottom,
    }
}

fn sanitize_unit(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        fallback
    }
}

fn sanitize_aspect(image_aspect: f32) -> f32 {
    if image_aspect.is_finite() && image_aspect > 0.0 {
        image_aspect.clamp(0.01, 100.0)
    } else {
        1.0
    }
}

fn sanitize_ratio(ratio: f32) -> Option<f32> {
    if ratio.is_finite() && ratio > 1e-4 {
        Some(ratio.clamp(0.05, 20.0))
    } else {
        None
    }
}

fn min_extents_for_ratio(norm_r: f32) -> (f32, f32) {
    let max_w = 1.0_f32.min(norm_r);
    let max_h = 1.0_f32.min(1.0 / norm_r);
    let min_w = MIN_CROP_EXTENT.max(MIN_CROP_EXTENT * norm_r).min(max_w);
    let min_h = (min_w / norm_r).min(max_h);
    (min_w, min_h)
}

mod history;
mod hit_test;
pub use history::{CropDraft, CropHistory, format_ratio_part, parse_custom_ratio};
pub use hit_test::hit_test;

fn clamp_ordered(v: f32, lo: f32, hi: f32) -> f32 {
    let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
    v.clamp(lo, hi)
}

#[cfg(test)]
mod tests;
