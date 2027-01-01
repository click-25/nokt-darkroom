use super::*;

/// Fixed at import so saved photos retain the camera transform used for editing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CameraCalibration {
    #[default]
    Legacy,
    Adaptive,
    /// Adaptive calibration with spatial sensor highlight reconstruction.
    Reconstruct,
}

/// Compact rendering derived from matching RAW and in-camera preview patches.
/// Tone samples are display-linear luminances spaced 1/2 EV from -12 EV.
/// Chroma rows predict relative R and B from (R/Y-1, B/Y-1, 1).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CameraMatch {
    pub tone: [f32; 32],
    pub chroma: [[f32; 3]; 2],
}

impl CameraMatch {
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.tone.iter().all(|v| (0.0..=1.0).contains(v))
            && self.tone.windows(2).all(|pair| pair[0] < pair[1])
            && self.chroma.iter().enumerate().all(|(i, row)| {
                (0.5..=2.0).contains(&row[i]) && row[1 - i].abs() <= 0.5 && row[2].abs() <= 0.15
            })
    }
}

/// Display rendering, independent from the user's curve and exposure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[repr(u8)]
pub enum RawProfile {
    #[default]
    Linear,
    Natural,
    Portrait,
    Landscape,
    Flat,
    Camera,
}

impl RawProfile {
    pub const ALL: [Self; 6] = [
        Self::Linear,
        Self::Natural,
        Self::Portrait,
        Self::Landscape,
        Self::Flat,
        Self::Camera,
    ];
}

/// Corrections are evaluated in one inverse sampling pass. Crop follows correction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Geometry {
    pub turns: u8,
    pub flip_x: bool,
    pub flip_y: bool,
    pub angle: f32,
    pub horizontal: f32,
    pub vertical: f32,
    pub distortion: f32,
    /// PTLens a, b, c and calibration crop factor / camera crop factor.
    pub lens: [f32; 4],
    /// Lensfun red and blue magnification deltas (constant, linear, quadratic).
    pub lens_tca: [[f32; 3]; 2],
    /// Lensfun PA illumination coefficients at normalized diagonal radius.
    pub lens_falloff: [f32; 3],
}
impl Geometry {
    pub fn clamped(mut self) -> Self {
        self.turns %= 4;
        self.angle = clamp_finite(self.angle, -45., 45., 0.);
        self.horizontal = clamp_finite(self.horizontal, -100., 100., 0.);
        self.vertical = clamp_finite(self.vertical, -100., 100., 0.);
        self.distortion = clamp_finite(self.distortion, -100., 100., 0.);
        if !self.lens.iter().all(|x| x.is_finite())
            || self.lens[..3].iter().any(|v| v.abs() > 0.5)
            || !(0.1..=2.).contains(&self.lens[3])
        {
            self.lens = [0.; 4];
        }
        if self.lens[3] == 0.
            || self
                .lens_tca
                .iter()
                .flatten()
                .any(|v| !v.is_finite() || v.abs() > 0.03)
        {
            self.lens_tca = Default::default();
        }
        if self.lens[3] == 0.
            || self
                .lens_falloff
                .iter()
                .any(|v| !v.is_finite() || v.abs() > 16.)
        {
            self.lens_falloff = Default::default();
        }
        self
    }
    pub fn output(self, d: ImageDimensions) -> ImageDimensions {
        if self.turns % 2 == 1 {
            ImageDimensions::new(d.height, d.width)
        } else {
            d
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum OutputDepth {
    #[default]
    Display8,
    DisplayP3_8,
    Srgb16,
    Linear16,
    DisplayP3_16,
}

impl OutputDepth {
    /// Returns `true` when GPU output renders to 16-bit `Rgba16Uint`.
    #[must_use]
    pub const fn is_16bit(self) -> bool {
        matches!(self, Self::Srgb16 | Self::Linear16 | Self::DisplayP3_16)
    }

    /// Returns `true` when GPU output transforms primaries to Display P3.
    #[must_use]
    pub const fn is_display_p3(self) -> bool {
        matches!(self, Self::DisplayP3_8 | Self::DisplayP3_16)
    }

    /// Returns `true` when GPU output bypasses the display rendering profile (linear scene data).
    #[must_use]
    pub const fn is_linear(self) -> bool {
        matches!(self, Self::Linear16)
    }
}

/// Spatial filters in source pixels. Radius and detail are latent until amount > 0.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Detail {
    pub luma_noise: f32,
    pub color_noise: f32,
    pub amount: f32,
    pub radius: f32,
    pub detail: f32,
    pub masking: f32,
    pub clarity: f32,
    pub texture: f32,
    pub dehaze: f32,
}
impl Default for Detail {
    fn default() -> Self {
        Self {
            luma_noise: 0.,
            color_noise: 0.,
            amount: 0.,
            radius: 1.,
            detail: 25.,
            masking: 0.,
            clarity: 0.,
            texture: 0.,
            dehaze: 0.,
        }
    }
}
impl Detail {
    pub(super) fn clamped(self) -> Self {
        Self {
            luma_noise: clamp_finite(self.luma_noise, 0., 100., 0.),
            color_noise: clamp_finite(self.color_noise, 0., 100., 0.),
            amount: clamp_finite(self.amount, 0., 150., 0.),
            radius: clamp_finite(self.radius, 0.5, 3., 1.),
            detail: clamp_finite(self.detail, 0., 100., 25.),
            masking: clamp_finite(self.masking, 0., 100., 0.),
            clarity: clamp_finite(self.clarity, SLIDER_MIN, SLIDER_MAX, 0.),
            texture: clamp_finite(self.texture, SLIDER_MIN, SLIDER_MAX, 0.),
            dehaze: clamp_finite(self.dehaze, SLIDER_MIN, SLIDER_MAX, 0.),
        }
    }
}
/// Relative radial magnification (1/10000) and corner light compensation (EV).
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Optics {
    pub red: f32,
    pub blue: f32,
    pub falloff: f32,
}
impl Optics {
    pub(super) fn clamped(self) -> Self {
        Self {
            red: clamp_finite(self.red, -30., 30., 0.),
            blue: clamp_finite(self.blue, -30., 30., 0.),
            falloff: clamp_finite(self.falloff, 0., 3., 0.),
        }
    }
}
