use super::*;

/// Maximum brush stroke segments stored per brush mask layer.
pub const MAX_BRUSH_STROKES: usize = 4096;
/// Minimum brush mask radius as a fraction of image height (`0.05%`).
pub const BRUSH_RADIUS_MIN: f32 = 0.0005;
/// Maximum interactive brush mask radius as a fraction of image height (`30%`).
pub const BRUSH_RADIUS_MAX: f32 = 0.30;
/// Minimum color-range chromaticity tolerance (`0.1%`).
pub const COLOR_RANGE_TOLERANCE_MIN: f32 = 0.001;
/// Minimum radial gradient semi-axis in normalized UV (`0.2%`).
pub const RADIAL_RADIUS_MIN: f32 = 0.002;
/// Maximum radial gradient semi-axis in normalized UV (`120%`).
pub const RADIAL_RADIUS_MAX: f32 = 1.2;

/// Geometry type of a non-destructive parametric darkroom mask.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MaskKind {
    /// Graduated linear filter from `(start_x, start_y)` to `(end_x, end_y)`.
    #[default]
    LinearGradient,
    /// Elliptical radial mask centered at `(center_x, center_y)` with `(radius_x, radius_y)`.
    RadialGradient,
    /// Luminance range mask targeting perceptual tone `[luma_min, luma_max]`.
    LuminanceRange,
    Brush,
    ColorRange,
    Semantic,
}

/// A base starts a new adjustment group. Following operands modify its coverage in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MaskOperation {
    #[default]
    Independent,
    Add,
    Subtract,
    Intersect,
}

/// Independent 16-bit scene-linear local adjustments applied through a mask.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct MaskAdjustments {
    /// Local exposure compensation in EV (`-4.0 ..= +4.0`).
    pub exposure: f32,
    /// Local scene-linear contrast around 0.18 middle gray (`-100 ..= +100`).
    pub contrast: f32,
    /// Local HDR highlight recovery/boost (`-100 ..= +100`).
    pub highlights: f32,
    /// Local shadow lift/deepen (`-100 ..= +100`).
    pub shadows: f32,
    /// Local relative white balance warmth shift (`-100` cooler .. `+100` warmer).
    pub temp_shift: f32,
    /// Local green-magenta tint shift (`-100 ..= +100`).
    pub tint_shift: f32,
    /// Local Rec.709 luminance-preserving saturation (`-100 ..= +100`).
    pub saturation: f32,
    #[serde(default)]
    pub whites: f32,
    #[serde(default)]
    pub blacks: f32,
    #[serde(default)]
    pub clarity: f32,
    #[serde(default)]
    pub texture: f32,
    #[serde(default)]
    pub dehaze: f32,
    /// Oklab hue rotation in degrees.
    #[serde(default)]
    pub hue_shift: f32,
}

impl MaskAdjustments {
    /// Neutral zero local adjustments.
    #[must_use]
    pub const fn neutral() -> Self {
        Self {
            exposure: 0.0,
            contrast: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            temp_shift: 0.0,
            tint_shift: 0.0,
            saturation: 0.0,
            whites: 0.0,
            blacks: 0.0,
            clarity: 0.0,
            texture: 0.0,
            dehaze: 0.0,
            hue_shift: 0.0,
        }
    }

    /// Clamps all local adjustments to safe darkroom bounds.
    #[must_use]
    pub fn clamped(self) -> Self {
        Self {
            exposure: clamp_finite(self.exposure, EXPOSURE_MIN, EXPOSURE_MAX, 0.0),
            contrast: clamp_finite(self.contrast, SLIDER_MIN, SLIDER_MAX, 0.0),
            highlights: clamp_finite(self.highlights, SLIDER_MIN, SLIDER_MAX, 0.0),
            shadows: clamp_finite(self.shadows, SLIDER_MIN, SLIDER_MAX, 0.0),
            temp_shift: clamp_finite(self.temp_shift, SLIDER_MIN, SLIDER_MAX, 0.0),
            tint_shift: clamp_finite(self.tint_shift, SLIDER_MIN, SLIDER_MAX, 0.0),
            saturation: clamp_finite(self.saturation, SLIDER_MIN, SLIDER_MAX, 0.0),
            whites: clamp_finite(self.whites, SLIDER_MIN, SLIDER_MAX, 0.0),
            blacks: clamp_finite(self.blacks, SLIDER_MIN, SLIDER_MAX, 0.0),
            clarity: clamp_finite(self.clarity, SLIDER_MIN, SLIDER_MAX, 0.0),
            texture: clamp_finite(self.texture, SLIDER_MIN, SLIDER_MAX, 0.0),
            dehaze: clamp_finite(self.dehaze, SLIDER_MIN, SLIDER_MAX, 0.0),
            hue_shift: clamp_finite(self.hue_shift, -180.0, 180.0, 0.0),
        }
    }

    /// Returns `true` if all local adjustments match within `epsilon`.
    #[must_use]
    pub fn approx_eq(&self, other: &Self, epsilon: f32) -> bool {
        (self.exposure - other.exposure).abs() <= epsilon
            && (self.contrast - other.contrast).abs() <= epsilon
            && (self.highlights - other.highlights).abs() <= epsilon
            && (self.shadows - other.shadows).abs() <= epsilon
            && (self.temp_shift - other.temp_shift).abs() <= epsilon
            && (self.tint_shift - other.tint_shift).abs() <= epsilon
            && (self.saturation - other.saturation).abs() <= epsilon
            && (self.whites - other.whites).abs() <= epsilon
            && (self.blacks - other.blacks).abs() <= epsilon
            && (self.clarity - other.clarity).abs() <= epsilon
            && (self.texture - other.texture).abs() <= epsilon
            && (self.dehaze - other.dehaze).abs() <= epsilon
            && (self.hue_shift - other.hue_shift).abs() <= epsilon
    }

    /// Returns `true` when all local adjustments are neutral zero.
    #[must_use]
    pub fn is_neutral(&self) -> bool {
        self.approx_eq(&Self::neutral(), 1e-4)
    }
}

/// A single non-destructive parametric mask layer with geometry and local 16-bit adjustments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MaskLayer {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default)]
    pub operation: MaskOperation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic: Option<SemanticMask>,
    /// Parallel to strokes. Missing entries are paint, true entries erase.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub erased: Vec<bool>,
    #[serde(default)]
    pub strokes: Vec<[f32; 4]>,
    /// Per-stroke brush radius recorded when each segment was painted (parallel to `strokes`).
    /// Legacy sidecars omit this field and inherit `radius_x` during clamping/migration.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stroke_radii: Vec<f32>,
    #[serde(default)]
    pub sample: [f32; 3],
    pub id: u32,
    pub kind: MaskKind,
    pub enabled: bool,
    pub inverted: bool,
    /// Mask strength (`0.0 ..= 100.0`, default `100.0`).
    pub opacity: f32,
    /// Linear gradient start point (normalized UV `[0, 1]`, full effect side).
    pub start_x: f32,
    pub start_y: f32,
    /// Linear gradient end point (normalized UV `[0, 1]`, zero effect side).
    pub end_x: f32,
    pub end_y: f32,
    /// Radial gradient center (normalized UV `[0, 1]`).
    pub center_x: f32,
    pub center_y: f32,
    /// Radial gradient semi-axes (normalized `[RADIAL_RADIUS_MIN, RADIAL_RADIUS_MAX]`).
    /// Also stores Brush radius (`[BRUSH_RADIUS_MIN, ..]`) and ColorRange tolerance (`[COLOR_RANGE_TOLERANCE_MIN, ..]`).
    pub radius_x: f32,
    pub radius_y: f32,
    /// Radial gradient clockwise rotation angle in degrees (`-180.0 ..= 180.0`).
    #[serde(default)]
    pub rotation: f32,
    /// Smooth transition feather (`0.0 ..= 100.0`, used by Radial & Luminance masks).
    pub feather: f32,
    /// Luminance range lower threshold in perceptual tone (`0.0 ..= 100.0`).
    pub luma_min: f32,
    /// Luminance range upper threshold in perceptual tone (`0.0 ..= 100.0`).
    pub luma_max: f32,
    /// Local 16-bit scene-linear adjustments applied where mask alpha > 0.
    pub adjustments: MaskAdjustments,
}

impl MaskLayer {
    /// Creates a sensibly placed default mask of the requested [`MaskKind`].
    #[must_use]
    pub const fn new_default(id: u32, kind: MaskKind) -> Self {
        let (luma_min, luma_max) = match kind {
            MaskKind::LuminanceRange => (55.0, 100.0),
            _ => (0.0, 100.0),
        };
        Self {
            name: String::new(),
            operation: MaskOperation::Independent,
            semantic: None,
            erased: Vec::new(),
            strokes: Vec::new(),
            stroke_radii: Vec::new(),
            sample: [0.; 3],
            id,
            kind,
            enabled: true,
            inverted: false,
            opacity: 100.0,
            // Default sky-to-horizon graduated ND filter
            start_x: 0.5,
            start_y: 0.15,
            end_x: 0.5,
            end_y: 0.60,
            // Default centered subject spotlight
            center_x: 0.5,
            center_y: 0.45,
            radius_x: match kind {
                MaskKind::Brush => 0.04,
                MaskKind::ColorRange => 0.15,
                _ => 0.30,
            },
            radius_y: 0.28,
            rotation: 0.0,
            feather: 55.0,
            luma_min,
            luma_max,
            adjustments: MaskAdjustments::neutral(),
        }
    }

    /// Clamps every geometry and adjustment field into valid bounds.
    #[must_use]
    pub fn clamped(self) -> Self {
        let luma_min = clamp_finite(self.luma_min, 0.0, 100.0, 0.0);
        let luma_max = clamp_finite(self.luma_max, luma_min, 100.0, 100.0);
        let radius_x = clamp_finite(
            self.radius_x,
            match self.kind {
                MaskKind::Brush => BRUSH_RADIUS_MIN,
                MaskKind::ColorRange => COLOR_RANGE_TOLERANCE_MIN,
                _ => RADIAL_RADIUS_MIN,
            },
            RADIAL_RADIUS_MAX,
            match self.kind {
                MaskKind::Brush => 0.04,
                MaskKind::ColorRange => 0.15,
                _ => 0.30,
            },
        );
        let strokes: Vec<[f32; 4]> = self
            .strokes
            .into_iter()
            .take(MAX_BRUSH_STROKES)
            .map(|s| s.map(|v| clamp_finite(v, 0., 1., 0.)))
            .collect();
        let mut stroke_radii: Vec<f32> = self
            .stroke_radii
            .into_iter()
            .take(strokes.len())
            .map(|r| clamp_finite(r, BRUSH_RADIUS_MIN, RADIAL_RADIUS_MAX, radius_x))
            .collect();
        if self.kind == MaskKind::Brush && stroke_radii.len() < strokes.len() {
            stroke_radii.resize(strokes.len(), radius_x);
        } else if self.kind != MaskKind::Brush {
            stroke_radii.clear();
        }
        let mut erased = self.erased;
        erased.truncate(if self.kind == MaskKind::Brush {
            strokes.len()
        } else {
            0
        });
        while erased.last() == Some(&false) {
            erased.pop();
        }
        Self {
            id: self.id,
            name: self
                .name
                .trim()
                .chars()
                .filter(|c| !c.is_control())
                .take(64)
                .collect(),
            operation: self.operation,
            semantic: self.semantic.filter(|_| self.kind == MaskKind::Semantic),
            erased,
            strokes,
            stroke_radii,
            sample: self.sample.map(|v| clamp_finite(v, 0., 65504., 0.)),
            kind: self.kind,
            enabled: self.enabled,
            inverted: self.inverted,
            opacity: clamp_finite(self.opacity, 0.0, 100.0, 100.0),
            start_x: clamp_finite(self.start_x, -0.5, 1.5, 0.5),
            start_y: clamp_finite(self.start_y, -0.5, 1.5, 0.15),
            end_x: clamp_finite(self.end_x, -0.5, 1.5, 0.5),
            end_y: clamp_finite(self.end_y, -0.5, 1.5, 0.60),
            center_x: clamp_finite(self.center_x, 0.0, 1.0, 0.5),
            center_y: clamp_finite(self.center_y, 0.0, 1.0, 0.45),
            radius_x,
            radius_y: clamp_finite(self.radius_y, RADIAL_RADIUS_MIN, RADIAL_RADIUS_MAX, 0.28),
            rotation: clamp_finite(self.rotation, -180.0, 180.0, 0.0),
            feather: clamp_finite(self.feather, 0.0, 100.0, 55.0),
            luma_min,
            luma_max,
            adjustments: self.adjustments.clamped(),
        }
    }

    /// Returns `true` if two mask layers match within `epsilon`.
    #[must_use]
    pub fn approx_eq(&self, other: &Self, epsilon: f32) -> bool {
        self.name == other.name
            && self.operation == other.operation
            && self.semantic == other.semantic
            && self.erased == other.erased
            && self.sample == other.sample
            && self.strokes == other.strokes
            && self.stroke_radii.len() == other.stroke_radii.len()
            && self
                .stroke_radii
                .iter()
                .zip(&other.stroke_radii)
                .all(|(a, b)| (a - b).abs() <= epsilon)
            && self.id == other.id
            && self.kind == other.kind
            && self.enabled == other.enabled
            && self.inverted == other.inverted
            && (self.opacity - other.opacity).abs() <= epsilon
            && (self.start_x - other.start_x).abs() <= epsilon
            && (self.start_y - other.start_y).abs() <= epsilon
            && (self.end_x - other.end_x).abs() <= epsilon
            && (self.end_y - other.end_y).abs() <= epsilon
            && (self.center_x - other.center_x).abs() <= epsilon
            && (self.center_y - other.center_y).abs() <= epsilon
            && (self.radius_x - other.radius_x).abs() <= epsilon
            && (self.radius_y - other.radius_y).abs() <= epsilon
            && (self.rotation - other.rotation).abs() <= epsilon
            && (self.feather - other.feather).abs() <= epsilon
            && (self.luma_min - other.luma_min).abs() <= epsilon
            && (self.luma_max - other.luma_max).abs() <= epsilon
            && self.adjustments.approx_eq(&other.adjustments, epsilon)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fine_mask_radii_respect_per_kind_minimums_and_nan_defaults() {
        let mut brush = MaskLayer::new_default(1, MaskKind::Brush);
        brush.radius_x = 0.0;
        assert_eq!(brush.clone().clamped().radius_x, BRUSH_RADIUS_MIN);
        brush.radius_x = 0.001;
        assert_eq!(brush.clone().clamped().radius_x, 0.001);
        brush.radius_x = f32::NAN;
        assert_eq!(brush.clamped().radius_x, 0.04);

        let mut color = MaskLayer::new_default(2, MaskKind::ColorRange);
        color.radius_x = 0.0;
        assert_eq!(color.clone().clamped().radius_x, COLOR_RANGE_TOLERANCE_MIN);
        color.radius_x = 0.002;
        assert_eq!(color.clone().clamped().radius_x, 0.002);
        color.radius_x = f32::NAN;
        assert_eq!(color.clamped().radius_x, 0.15);

        let mut radial = MaskLayer::new_default(3, MaskKind::RadialGradient);
        radial.radius_x = 0.0;
        radial.radius_y = -0.5;
        let clamped = radial.clone().clamped();
        assert_eq!(clamped.radius_x, RADIAL_RADIUS_MIN);
        assert_eq!(clamped.radius_y, RADIAL_RADIUS_MIN);
        radial.radius_x = 0.005;
        radial.radius_y = 0.004;
        let fine = radial.clamped();
        assert_eq!(fine.radius_x, 0.005);
        assert_eq!(fine.radius_y, 0.004);
    }
}
