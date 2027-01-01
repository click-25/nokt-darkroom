use super::*;

/// Named hue bands for the 8-channel HSL Color Mixer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(usize)]
pub enum HslChannel {
    Red = 0,
    Orange = 1,
    Yellow = 2,
    Green = 3,
    Aqua = 4,
    Blue = 5,
    Purple = 6,
    Magenta = 7,
}

impl HslChannel {
    /// All 8 hue channels in spectral wheel order.
    pub const ALL: [Self; HSL_BAND_COUNT] = [
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Aqua,
        Self::Blue,
        Self::Purple,
        Self::Magenta,
    ];

    /// Converts an index `0..8` into an [`HslChannel`].
    #[must_use]
    pub const fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::Red),
            1 => Some(Self::Orange),
            2 => Some(Self::Yellow),
            3 => Some(Self::Green),
            4 => Some(Self::Aqua),
            5 => Some(Self::Blue),
            6 => Some(Self::Purple),
            7 => Some(Self::Magenta),
            _ => None,
        }
    }

    /// Returns the index `0..8`.
    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }
}

/// 5-zone parametric Tone Curve offsets (`-100.0 ..= +100.0`, all zero = exact identity).
///
/// Fed into `nokt-color`'s monotone Fritsch-Carlson cubic Hermite spline to generate a
/// smooth 256-entry LUT with HDR slope extrapolation above `1.0`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ToneCurveParams {
    /// Black point floor offset (`> 0` lifts matte blacks).
    pub blacks: f32,
    /// Lower quarter-tone shadow curve offset (`x = 0.25`).
    pub shadows: f32,
    /// Midtone pivot offset (`x = 0.50`).
    pub midtones: f32,
    /// Upper three-quarter highlight curve offset (`x = 0.75`).
    pub highlights: f32,
    /// White point ceiling offset (`< 0` rolls off matte whites).
    pub whites: f32,
}

impl ToneCurveParams {
    /// Exact diagonal identity tone curve.
    #[must_use]
    pub const fn identity() -> Self {
        Self {
            blacks: 0.0,
            shadows: 0.0,
            midtones: 0.0,
            highlights: 0.0,
            whites: 0.0,
        }
    }

    /// Clamps all 5 curve control offsets to `[-100.0, 100.0]`.
    #[must_use]
    pub fn clamped(self) -> Self {
        Self {
            blacks: clamp_finite(self.blacks, SLIDER_MIN, SLIDER_MAX, 0.0),
            shadows: clamp_finite(self.shadows, SLIDER_MIN, SLIDER_MAX, 0.0),
            midtones: clamp_finite(self.midtones, SLIDER_MIN, SLIDER_MAX, 0.0),
            highlights: clamp_finite(self.highlights, SLIDER_MIN, SLIDER_MAX, 0.0),
            whites: clamp_finite(self.whites, SLIDER_MIN, SLIDER_MAX, 0.0),
        }
    }

    /// Returns `true` if equal within `epsilon`.
    #[must_use]
    pub fn approx_eq(&self, other: &Self, epsilon: f32) -> bool {
        (self.blacks - other.blacks).abs() <= epsilon
            && (self.shadows - other.shadows).abs() <= epsilon
            && (self.midtones - other.midtones).abs() <= epsilon
            && (self.highlights - other.highlights).abs() <= epsilon
            && (self.whites - other.whites).abs() <= epsilon
    }

    /// Returns `true` when all curve offsets are zero (identity).
    #[must_use]
    pub fn is_identity(&self) -> bool {
        self.approx_eq(&Self::identity(), 1e-4)
    }
}

/// Hue, Saturation, and Luminance adjustments for a single HSL band (`-100 ..= +100`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct HslBand {
    pub hue: f32,
    pub saturation: f32,
    pub luminance: f32,
}

impl HslBand {
    /// Neutral zero band adjustment.
    #[must_use]
    pub const fn neutral() -> Self {
        Self {
            hue: 0.0,
            saturation: 0.0,
            luminance: 0.0,
        }
    }

    /// Clamps hue, saturation, and luminance to `[-100.0, 100.0]`.
    #[must_use]
    pub fn clamped(self) -> Self {
        Self {
            hue: clamp_finite(self.hue, SLIDER_MIN, SLIDER_MAX, 0.0),
            saturation: clamp_finite(self.saturation, SLIDER_MIN, SLIDER_MAX, 0.0),
            luminance: clamp_finite(self.luminance, SLIDER_MIN, SLIDER_MAX, 0.0),
        }
    }

    /// Returns `true` if equal within `epsilon`.
    #[must_use]
    pub fn approx_eq(&self, other: &Self, epsilon: f32) -> bool {
        (self.hue - other.hue).abs() <= epsilon
            && (self.saturation - other.saturation).abs() <= epsilon
            && (self.luminance - other.luminance).abs() <= epsilon
    }

    /// Returns `true` when all 3 controls are neutral zero.
    #[must_use]
    pub fn is_neutral(&self) -> bool {
        self.approx_eq(&Self::neutral(), 1e-4)
    }
}

/// 8-band HSL Color Mixer parameters (`[Red, Orange, Yellow, Green, Aqua, Blue, Purple, Magenta]`).
///
/// In Monochrome (B&W) mode, each band's `luminance` acts as a darkroom optical color filter.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct HslParams {
    pub bands: [HslBand; HSL_BAND_COUNT],
}

impl HslParams {
    /// Neutral zero HSL parameters across all 8 bands.
    #[must_use]
    pub const fn neutral() -> Self {
        Self {
            bands: [HslBand::neutral(); HSL_BAND_COUNT],
        }
    }

    /// Clamps all 8 bands.
    #[must_use]
    pub fn clamped(self) -> Self {
        let mut bands = self.bands;
        for b in &mut bands {
            *b = b.clamped();
        }
        Self { bands }
    }

    /// Returns a reference to a channel's band.
    #[must_use]
    pub const fn get(&self, channel: HslChannel) -> &HslBand {
        &self.bands[channel.index()]
    }

    /// Returns a mutable reference to a channel's band.
    pub const fn get_mut(&mut self, channel: HslChannel) -> &mut HslBand {
        &mut self.bands[channel.index()]
    }

    /// Returns `true` if all bands match within `epsilon`.
    #[must_use]
    pub fn approx_eq(&self, other: &Self, epsilon: f32) -> bool {
        self.bands
            .iter()
            .zip(&other.bands)
            .all(|(a, b)| a.approx_eq(b, epsilon))
    }

    /// Returns `true` when every band is neutral.
    #[must_use]
    pub fn is_neutral(&self) -> bool {
        self.bands.iter().all(HslBand::is_neutral)
    }
}

/// Three-way Split Toning / Color Grading tint controls for shadows, midtones, and highlights.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SplitToningParams {
    /// Shadow tint hue in degrees (`0.0 ..= 360.0`, default `210.0` cool slate).
    pub shadows_hue: f32,
    /// Shadow tint strength (`0.0 ..= 100.0`, default `0.0` off).
    pub shadows_saturation: f32,
    /// Midtone tint hue in degrees (`0.0 ..= 360.0`, default `180.0` teal).
    pub midtones_hue: f32,
    /// Midtone tint strength (`0.0 ..= 100.0`, default `0.0` off).
    pub midtones_saturation: f32,
    /// Highlight tint hue in degrees (`0.0 ..= 360.0`, default `42.0` warm gold).
    pub highlights_hue: f32,
    /// Highlight tint strength (`0.0 ..= 100.0`, default `0.0` off).
    pub highlights_saturation: f32,
    /// Shadow luminance offset (`-100.0 ..= +100.0`, default `0.0`).
    pub shadows_luminance: f32,
    /// Midtone luminance offset (`-100.0 ..= +100.0`, default `0.0`).
    pub midtones_luminance: f32,
    /// Highlight luminance offset (`-100.0 ..= +100.0`, default `0.0`).
    pub highlights_luminance: f32,
    /// Crossover balance between shadows and highlights (`-100.0 ..= +100.0`, default `0.0`).
    pub balance: f32,
}

impl Default for SplitToningParams {
    fn default() -> Self {
        Self::neutral()
    }
}

impl SplitToningParams {
    /// Neutral split toning (0% saturation and 0 luminance in every zone).
    #[must_use]
    pub const fn neutral() -> Self {
        Self {
            shadows_hue: 210.0,
            shadows_saturation: 0.0,
            midtones_hue: 180.0,
            midtones_saturation: 0.0,
            highlights_hue: 42.0,
            highlights_saturation: 0.0,
            shadows_luminance: 0.0,
            midtones_luminance: 0.0,
            highlights_luminance: 0.0,
            balance: 0.0,
        }
    }

    /// Clamps split toning parameters into valid ranges.
    #[must_use]
    pub fn clamped(self) -> Self {
        Self {
            shadows_hue: clamp_finite(self.shadows_hue, 0.0, 360.0, 210.0),
            shadows_saturation: clamp_finite(self.shadows_saturation, 0.0, 100.0, 0.0),
            midtones_hue: clamp_finite(self.midtones_hue, 0.0, 360.0, 180.0),
            midtones_saturation: clamp_finite(self.midtones_saturation, 0.0, 100.0, 0.0),
            highlights_hue: clamp_finite(self.highlights_hue, 0.0, 360.0, 42.0),
            highlights_saturation: clamp_finite(self.highlights_saturation, 0.0, 100.0, 0.0),
            shadows_luminance: clamp_finite(self.shadows_luminance, SLIDER_MIN, SLIDER_MAX, 0.0),
            midtones_luminance: clamp_finite(self.midtones_luminance, SLIDER_MIN, SLIDER_MAX, 0.0),
            highlights_luminance: clamp_finite(
                self.highlights_luminance,
                SLIDER_MIN,
                SLIDER_MAX,
                0.0,
            ),
            balance: clamp_finite(self.balance, SLIDER_MIN, SLIDER_MAX, 0.0),
        }
    }

    /// Returns `true` if equal within `epsilon`.
    #[must_use]
    pub fn approx_eq(&self, other: &Self, epsilon: f32) -> bool {
        (self.shadows_hue - other.shadows_hue).abs() <= epsilon
            && (self.shadows_saturation - other.shadows_saturation).abs() <= epsilon
            && (self.midtones_hue - other.midtones_hue).abs() <= epsilon
            && (self.midtones_saturation - other.midtones_saturation).abs() <= epsilon
            && (self.highlights_hue - other.highlights_hue).abs() <= epsilon
            && (self.highlights_saturation - other.highlights_saturation).abs() <= epsilon
            && (self.shadows_luminance - other.shadows_luminance).abs() <= epsilon
            && (self.midtones_luminance - other.midtones_luminance).abs() <= epsilon
            && (self.highlights_luminance - other.highlights_luminance).abs() <= epsilon
            && (self.balance - other.balance).abs() <= epsilon
    }

    /// Returns `true` when every tint strength and luminance offset is effectively zero.
    #[must_use]
    pub fn is_neutral(&self) -> bool {
        self.shadows_saturation <= 1e-4
            && self.midtones_saturation <= 1e-4
            && self.highlights_saturation <= 1e-4
            && self.shadows_luminance.abs() <= 1e-4
            && self.midtones_luminance.abs() <= 1e-4
            && self.highlights_luminance.abs() <= 1e-4
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsl_channels_round_trip_indices_and_reject_out_of_range() {
        for (index, channel) in HslChannel::ALL.into_iter().enumerate() {
            assert_eq!(channel.index(), index);
            assert_eq!(HslChannel::from_index(index), Some(channel));
        }
        assert_eq!(HslChannel::from_index(HSL_BAND_COUNT), None);
        assert_eq!(HslChannel::from_index(99), None);

        let mut hsl = HslParams::neutral();
        assert!(hsl.is_neutral());
        hsl.get_mut(HslChannel::Purple).saturation = 150.0;
        hsl.get_mut(HslChannel::Aqua).hue = f32::NAN;
        hsl.get_mut(HslChannel::Yellow).luminance = -500.0;
        let clamped = hsl.clamped();
        assert_eq!(clamped.get(HslChannel::Purple).saturation, 100.0);
        assert_eq!(clamped.get(HslChannel::Aqua).hue, 0.0);
        assert_eq!(clamped.get(HslChannel::Yellow).luminance, -100.0);
        assert!(!clamped.is_neutral());
    }
}
