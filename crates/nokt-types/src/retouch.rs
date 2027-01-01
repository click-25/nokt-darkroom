//! Non-destructive source-space repairs and photographic finishing controls.
use super::{Deserialize, Serialize, clamp_finite};

/// Bound the linear work for a single fragment, including on untrusted Sidecar input.
pub const MAX_REPAIR_SPOTS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RepairMode {
    #[default]
    Heal,
    Clone,
}

/// Both anchors are in the undeformed source. Radius is a fraction of source height.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RepairSpot {
    pub center: [f32; 2],
    pub source: [f32; 2],
    pub radius: f32,
    pub feather: f32,
    pub opacity: f32,
    pub mode: RepairMode,
}

impl Default for RepairSpot {
    fn default() -> Self {
        Self {
            center: [0.5, 0.5],
            source: [0.55, 0.5],
            radius: 0.015,
            feather: 45.,
            opacity: 100.,
            mode: RepairMode::Heal,
        }
    }
}

impl RepairSpot {
    #[must_use]
    pub fn clamped(self) -> Self {
        let normalized = |v| clamp_finite(v, 0., 1., 0.5);
        Self {
            center: self.center.map(normalized),
            source: self.source.map(normalized),
            radius: clamp_finite(self.radius, 0.0005, 0.25, Self::default().radius),
            feather: clamp_finite(self.feather, 0., 100., Self::default().feather),
            opacity: clamp_finite(self.opacity, 0., 100., Self::default().opacity),
            mode: self.mode,
        }
    }
}

/// Midpoint 50, feather 80 and zero roundness reproduce the original 0.25..1.85 falloff.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VignetteShape {
    pub midpoint: f32,
    pub feather: f32,
    pub roundness: f32,
}

impl Default for VignetteShape {
    fn default() -> Self {
        Self {
            midpoint: 50.,
            feather: 80.,
            roundness: 0.,
        }
    }
}

impl VignetteShape {
    #[must_use]
    pub fn clamped(self) -> Self {
        Self {
            midpoint: clamp_finite(self.midpoint, 0., 100., Self::default().midpoint),
            feather: clamp_finite(self.feather, 0., 100., Self::default().feather),
            roundness: clamp_finite(self.roundness, -100., 100., 0.),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FilmGrain {
    pub amount: f32,
    pub size: f32,
    pub roughness: f32,
}

impl Default for FilmGrain {
    fn default() -> Self {
        Self {
            amount: 0.,
            size: 25.,
            roughness: 50.,
        }
    }
}

impl FilmGrain {
    #[must_use]
    pub fn clamped(self) -> Self {
        Self {
            amount: clamp_finite(self.amount, 0., 100., 0.),
            size: clamp_finite(self.size, 0., 100., Self::default().size),
            roughness: clamp_finite(self.roughness, 0., 100., Self::default().roughness),
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Defringe {
    pub purple: f32,
    pub green: f32,
}

impl Defringe {
    #[must_use]
    pub fn clamped(self) -> Self {
        Self {
            purple: clamp_finite(self.purple, 0., 100., 0.),
            green: clamp_finite(self.green, 0., 100., 0.),
        }
    }
}
