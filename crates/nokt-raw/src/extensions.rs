//! Reserved v0.2 extension trait boundaries for LittleCMS2 and Lensfun.
//!
//! Keeping these traits lightweight in L2 lets v0.2 integrate ICC profile transforms
//! and optical lens corrections cleanly without coupling v0.1 to C/C++ libraries.

use nokt_types::{DisplayColorSpace, PhotoMetadata, WorkingColorSpace};

use crate::RawError;

/// Reserved v0.2 trait for ICC / Display P3 / soft-proofing color profile transforms (`LittleCMS2`).
pub trait ColorProfileTransform: Send + Sync {
    /// Generates a 3D LUT (`size^3` RGB float entries) mapping working space to display output.
    fn build_display_lut_3d(
        &self,
        working: WorkingColorSpace,
        display: DisplayColorSpace,
        grid_size: usize,
    ) -> Result<Vec<[f32; 3]>, RawError>;
}

/// Normalized optical lens correction coefficients (distortion, vignetting, CA).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LensCorrectionParams {
    pub k1: f32,
    pub k2: f32,
    pub k3: f32,
    pub crop_ratio: f32,
    pub tca: [[f32; 3]; 2],
    pub falloff: [f32; 3],
}

/// Reserved v0.2 trait for lens database lookup (`Lensfun`).
pub trait LensCorrectionProvider: Send + Sync {
    /// Resolves optical correction coefficients from read-only EXIF metadata.
    fn resolve(&self, metadata: &PhotoMetadata) -> Option<LensCorrectionParams>;
}
