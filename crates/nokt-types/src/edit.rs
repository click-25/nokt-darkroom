use super::*;

/// Complete non-destructive darkroom grading parameters (Sidecar v14).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditParams {
    #[serde(default)]
    pub channels: [Vec<[f32; 2]>; 3],
    #[serde(default)]
    pub detail: Detail,
    #[serde(default)]
    pub optics: Optics,
    #[serde(default)]
    pub geometry: Geometry,
    /// Normalized margins in oriented source coordinates, left/top/right/bottom.
    #[serde(default)]
    pub crop: [f32; 4],
    /// New RAW edits saved before the camera reference has been decoded.
    #[serde(default)]
    pub pending_reference: bool,
    #[serde(default)]
    pub calibration: CameraCalibration,
    #[serde(default)]
    pub profile: RawProfile,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_match: Option<CameraMatch>,
    // --- White Balance ---
    /// Target white balance temperature in Kelvin.
    pub temperature: f32,
    /// Image As-Shot reference white balance temperature in Kelvin (default 5500K).
    #[serde(default = "default_reference_temperature")]
    pub reference_temperature: f32,
    /// Green-magenta tint offset (`-100 ..= +100`).
    pub tint: f32,

    // --- Light / Tone (16-bit Scene-Linear HDR) ---
    /// Exposure compensation in photographic stops (`-4.0 ..= +4.0 EV`).
    pub exposure: f32,
    /// Scene-linear contrast around 18% middle gray (`-100 ..= +100`).
    pub contrast: f32,
    /// HDR highlight compression / recovery (`-100 ..= +100`).
    #[serde(default)]
    pub highlights: f32,
    /// Shadow lift / deepen (`-100 ..= +100`).
    #[serde(default)]
    pub shadows: f32,
    /// Upper white point scale (`-100 ..= +100`).
    #[serde(default)]
    pub whites: f32,
    /// Deep black point toe adjustment (`-100 ..= +100`).
    #[serde(default)]
    pub blacks: f32,

    // --- Color & Monochrome ---
    /// Smart skin-protecting vibrance (`-100 ..= +100`).
    #[serde(default)]
    pub vibrance: f32,
    /// Global Rec.709 luminance-preserving saturation (`-100 ..= +100`).
    #[serde(default)]
    pub saturation: f32,
    /// Monochrome B&W darkroom conversion toggle (HSL Luminance acts as optical filters).
    #[serde(default)]
    pub monochrome: bool,

    // --- Tone Curve ---
    /// 5-zone monotone cubic Hermite tone curve.
    #[serde(default)]
    pub tone_curve: ToneCurveParams,
    /// Free-form master tone curve control points (`[0, 1]`); empty uses `tone_curve`.
    #[serde(default)]
    pub master_curve: Vec<[f32; 2]>,

    // --- 8-Band HSL Color Mixer ---
    /// Per-hue-band Hue / Saturation / Luminance adjustments.
    #[serde(default)]
    pub hsl: HslParams,

    // --- Split Toning / Color Grading ---
    /// Shadow and highlight color tinting.
    #[serde(default)]
    pub split_toning: SplitToningParams,

    // --- Optical Finishing ---
    /// Post-grade optical radial vignette (`-100` darken corners .. `+100` brighten corners).
    #[serde(default)]
    pub vignette: f32,
    #[serde(default)]
    pub vignette_shape: VignetteShape,
    #[serde(default)]
    pub grain: FilmGrain,
    #[serde(default)]
    pub defringe: Defringe,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repairs: Vec<RepairSpot>,

    // --- Parametric Local Masks (up to MAX_MASKS) ---
    /// Ordered, non-destructive adjustment groups and their coverage operands.
    #[serde(default)]
    pub masks: Vec<MaskLayer>,

    // --- Creative 3D LUT ---
    /// Optional `.cube` 3D LUT path (runtime-loaded; never modifies the source file).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lut_path: Option<String>,
    /// 3D LUT blend strength (`0.0 ..= 100.0`, default `100.0`).
    #[serde(default = "default_lut_intensity")]
    pub lut_intensity: f32,
}

const fn default_reference_temperature() -> f32 {
    TEMPERATURE_NEUTRAL
}

const fn default_lut_intensity() -> f32 {
    100.0
}

impl Default for EditParams {
    fn default() -> Self {
        Self::neutral()
    }
}

impl EditParams {
    /// Returns neutral identity parameters anchored at 5500K daylight reference.
    #[must_use]
    pub fn neutral() -> Self {
        Self::neutral_with_as_shot(TEMPERATURE_NEUTRAL)
    }

    /// Returns neutral identity parameters anchored at a photo's As-Shot white balance Kelvin.
    #[must_use]
    pub fn neutral_with_as_shot(as_shot_kelvin: f32) -> Self {
        Self {
            detail: Detail::default(),
            optics: Optics::default(),
            geometry: Geometry::default(),
            crop: [0.; 4],
            pending_reference: false,
            calibration: CameraCalibration::Legacy,
            camera_match: None,
            profile: RawProfile::Linear,
            temperature: as_shot_kelvin,
            reference_temperature: as_shot_kelvin,
            tint: 0.0,
            exposure: 0.0,
            contrast: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            whites: 0.0,
            blacks: 0.0,
            vibrance: 0.0,
            saturation: 0.0,
            monochrome: false,
            channels: Default::default(),
            tone_curve: ToneCurveParams::identity(),
            master_curve: Vec::new(),
            hsl: HslParams::neutral(),
            split_toning: SplitToningParams::neutral(),
            vignette: 0.0,
            vignette_shape: VignetteShape::default(),
            grain: FilmGrain::default(),
            defringe: Defringe::default(),
            repairs: Vec::new(),
            masks: Vec::new(),
            lut_path: None,
            lut_intensity: 100.0,
        }
    }

    /// Returns a copy with every field clamped to valid darkroom bounds and finite defaults.
    #[must_use]
    pub fn clamped(self) -> Self {
        let reference_temperature = clamp_finite(
            self.reference_temperature,
            TEMPERATURE_MIN,
            TEMPERATURE_MAX,
            TEMPERATURE_NEUTRAL,
        );
        let mut masks: Vec<_> = self
            .masks
            .into_iter()
            .take(MAX_MASKS)
            .map(MaskLayer::clamped)
            .collect();
        if let Some(first) = masks.first_mut() {
            first.operation = MaskOperation::Independent;
        }
        Self {
            detail: self.detail.clamped(),
            optics: self.optics.clamped(),
            geometry: self.geometry.clamped(),
            crop: {
                let mut c = self
                    .crop
                    .map(|v| if v.is_finite() { v.clamp(0., 0.99) } else { 0. });
                c[2] = c[2].min(0.99 - c[0]);
                c[3] = c[3].min(0.99 - c[1]);
                c
            },
            pending_reference: self.pending_reference,
            calibration: self.calibration,
            profile: self.profile,
            camera_match: self.camera_match.filter(CameraMatch::is_valid),
            temperature: clamp_finite(
                self.temperature,
                TEMPERATURE_MIN,
                TEMPERATURE_MAX,
                reference_temperature,
            ),
            reference_temperature,
            tint: clamp_finite(self.tint, TINT_MIN, TINT_MAX, 0.0),
            exposure: clamp_finite(self.exposure, EXPOSURE_MIN, EXPOSURE_MAX, 0.0),
            contrast: clamp_finite(self.contrast, CONTRAST_MIN, CONTRAST_MAX, 0.0),
            highlights: clamp_finite(self.highlights, SLIDER_MIN, SLIDER_MAX, 0.0),
            shadows: clamp_finite(self.shadows, SLIDER_MIN, SLIDER_MAX, 0.0),
            whites: clamp_finite(self.whites, SLIDER_MIN, SLIDER_MAX, 0.0),
            blacks: clamp_finite(self.blacks, SLIDER_MIN, SLIDER_MAX, 0.0),
            vibrance: clamp_finite(self.vibrance, SLIDER_MIN, SLIDER_MAX, 0.0),
            saturation: clamp_finite(self.saturation, SLIDER_MIN, SLIDER_MAX, 0.0),
            monochrome: self.monochrome,
            channels: self.channels.map(|mut points| {
                points
                    .retain(|[x, y]| (0.0..1.0).contains(x) && *x > 0. && (0.0..=1.0).contains(y));
                points.sort_by(|a, b| a[0].total_cmp(&b[0]));
                points.dedup_by(|a, b| a[0] == b[0]);
                points
            }),
            tone_curve: self.tone_curve.clamped(),
            master_curve: {
                let mut points: Vec<[f32; 2]> = self
                    .master_curve
                    .into_iter()
                    .filter(|p| {
                        p.iter().all(|v| v.is_finite())
                            && (0.0..=1.0).contains(&p[0])
                            && (0.0..=1.0).contains(&p[1])
                    })
                    .take(64)
                    .collect();
                points.sort_by(|a, b| a[0].total_cmp(&b[0]));
                points.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-5);
                points
            },
            hsl: self.hsl.clamped(),
            split_toning: self.split_toning.clamped(),
            vignette: clamp_finite(self.vignette, SLIDER_MIN, SLIDER_MAX, 0.0),
            vignette_shape: self.vignette_shape.clamped(),
            grain: self.grain.clamped(),
            defringe: self.defringe.clamped(),
            repairs: self
                .repairs
                .into_iter()
                .take(MAX_REPAIR_SPOTS)
                .map(RepairSpot::clamped)
                .collect(),
            masks,
            lut_path: self.lut_path.filter(|p| !p.is_empty()),
            lut_intensity: clamp_finite(self.lut_intensity, 0.0, 100.0, 100.0),
        }
    }

    /// Returns `true` if all parameters are equal within `epsilon`.
    #[must_use]
    pub fn approx_eq(&self, other: &Self, epsilon: f32) -> bool {
        self.detail == other.detail
            && self.optics == other.optics
            && self.geometry == other.geometry
            && self.crop == other.crop
            && self.camera_match == other.camera_match
            && self.profile == other.profile
            && self.calibration == other.calibration
            && (self.temperature - other.temperature).abs() <= epsilon
            && (self.reference_temperature - other.reference_temperature).abs() <= epsilon
            && (self.tint - other.tint).abs() <= epsilon
            && (self.exposure - other.exposure).abs() <= epsilon
            && (self.contrast - other.contrast).abs() <= epsilon
            && (self.highlights - other.highlights).abs() <= epsilon
            && (self.shadows - other.shadows).abs() <= epsilon
            && (self.whites - other.whites).abs() <= epsilon
            && (self.blacks - other.blacks).abs() <= epsilon
            && (self.vibrance - other.vibrance).abs() <= epsilon
            && (self.saturation - other.saturation).abs() <= epsilon
            && self.monochrome == other.monochrome
            && self.channels == other.channels
            && self.tone_curve.approx_eq(&other.tone_curve, epsilon)
            && self.master_curve.len() == other.master_curve.len()
            && self
                .master_curve
                .iter()
                .zip(&other.master_curve)
                .all(|(a, b)| (a[0] - b[0]).abs() <= epsilon && (a[1] - b[1]).abs() <= epsilon)
            && self.hsl.approx_eq(&other.hsl, epsilon)
            && self.split_toning.approx_eq(&other.split_toning, epsilon)
            && (self.vignette - other.vignette).abs() <= epsilon
            && self.vignette_shape == other.vignette_shape
            && self.grain == other.grain
            && self.defringe == other.defringe
            && self.repairs == other.repairs
            && self.lut_path == other.lut_path
            && (self.lut_intensity - other.lut_intensity).abs() <= epsilon
            && self.masks.len() == other.masks.len()
            && self
                .masks
                .iter()
                .zip(&other.masks)
                .all(|(a, b)| a.approx_eq(b, epsilon))
    }

    /// Rendering profile used by Reset for this photo's camera calibration.
    #[must_use]
    pub fn default_profile(&self) -> RawProfile {
        match self.calibration {
            CameraCalibration::Adaptive | CameraCalibration::Reconstruct
                if self.camera_match.is_some() =>
            {
                RawProfile::Camera
            }
            CameraCalibration::Adaptive | CameraCalibration::Reconstruct => RawProfile::Natural,
            CameraCalibration::Legacy => RawProfile::Linear,
        }
    }

    /// Global tone and color controls relative to the photo's As-Shot white balance.
    #[must_use]
    pub fn has_neutral_tone_and_color(&self) -> bool {
        let eps = 1e-4;
        self.detail.clarity.abs() <= eps
            && self.detail.texture.abs() <= eps
            && self.detail.dehaze.abs() <= eps
            && (self.temperature - self.reference_temperature).abs() <= eps
            && self.tint.abs() <= eps
            && self.exposure.abs() <= eps
            && self.contrast.abs() <= eps
            && self.highlights.abs() <= eps
            && self.shadows.abs() <= eps
            && self.whites.abs() <= eps
            && self.blacks.abs() <= eps
            && self.vibrance.abs() <= eps
            && self.saturation.abs() <= eps
            && !self.monochrome
            && self.channels.iter().all(Vec::is_empty)
            && self.tone_curve.is_identity()
            && self.master_curve.is_empty()
            && self.hsl.is_neutral()
            && self.split_toning.is_neutral()
            && self.vignette.abs() <= eps
    }

    /// Returns `true` when parameters match neutral As-Shot defaults (identity transform).
    #[must_use]
    pub fn is_neutral(&self) -> bool {
        self.has_neutral_tone_and_color()
            && self.detail.amount == 0.
            && self.detail.luma_noise == 0.
            && self.detail.color_noise == 0.
            && self.optics == Optics::default()
            && self.geometry == Geometry::default()
            && self.crop == [0.; 4]
            && self.vignette_shape == VignetteShape::default()
            && self.grain == FilmGrain::default()
            && self.defringe == Defringe::default()
            && self.repairs.is_empty()
            && self.masks.is_empty()
            && self.lut_path.is_none()
            && (self.lut_intensity - 100.0).abs() <= 1e-4
    }
}
