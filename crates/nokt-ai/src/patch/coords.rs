//! Converts model-visible final-image mask coordinates back to source mask coordinates.
//!
//! Only affine framings (crop plus quarter-turns/flips, with no optical or perspective
//! distortion) are representable without loss. Any non-linear geometry rejects local mask
//! proposals instead of silently approximating them.

use nokt_types::{EditParams, Geometry, ImageDimensions, MaskKind};

use crate::error::AiError;

/// Rendering/geometry context required to transform mask coordinates.
#[derive(Debug, Clone, Copy)]
pub struct PatchCoordinateContext {
    pub source_dimensions: ImageDimensions,
    pub geometry: Geometry,
    pub crop: [f32; 4],
}

impl PatchCoordinateContext {
    #[must_use]
    pub fn from_params(source_dimensions: ImageDimensions, params: &EditParams) -> Self {
        Self {
            source_dimensions,
            geometry: params.geometry,
            crop: params.crop,
        }
    }

    /// Returns true when the geometry is affine (crop, turns, flips only).
    #[must_use]
    pub fn is_affine(&self) -> bool {
        let g = self.geometry.clamped();
        g.angle.abs() <= 1e-6
            && g.horizontal.abs() <= 1e-6
            && g.vertical.abs() <= 1e-6
            && g.distortion.abs() <= 1e-6
            && g.lens == [0.0; 4]
    }

    /// Maps a normalized UV coordinate in the final cropped image to source image UV.
    pub fn final_uv_to_source_uv(&self, uv: [f32; 2]) -> [f32; 2] {
        let warp = nokt_color::geometry::Warp::new(self.geometry, self.source_dimensions);
        let [l, t, r, b] = self.crop.map(|v| v.clamp(0.0, 0.99));
        let u_full = l + uv[0] * (1.0 - l - r);
        let v_full = t + uv[1] * (1.0 - t - b);
        let q = [u_full * 2.0 - 1.0, v_full * 2.0 - 1.0];
        let mapped = warp.map(q);
        [mapped[0] * 0.5 + 0.5, mapped[1] * 0.5 + 0.5]
    }

    fn jacobian(&self) -> [[f32; 2]; 2] {
        const EPS: f32 = 1e-3;
        let cx = self.final_uv_to_source_uv([0.5, 0.5]);
        let px = self.final_uv_to_source_uv([0.5 + EPS, 0.5]);
        let mx = self.final_uv_to_source_uv([0.5 - EPS, 0.5]);
        let py = self.final_uv_to_source_uv([0.5, 0.5 + EPS]);
        let my = self.final_uv_to_source_uv([0.5, 0.5 - EPS]);
        let _ = cx;
        [
            [(px[0] - mx[0]) / (2.0 * EPS), (py[0] - my[0]) / (2.0 * EPS)],
            [(px[1] - mx[1]) / (2.0 * EPS), (py[1] - my[1]) / (2.0 * EPS)],
        ]
    }

    /// Linear mask-space transform T = D_src * J * D_final^-1.
    ///
    /// For affine geometry with crop, T is conformal (uniform scale × orthogonal), so an
    /// ellipse stays an ellipse with transformable rotation and radii.
    fn mask_space_transform(&self) -> Result<MaskSpaceTransform, AiError> {
        if !self.is_affine() {
            return Err(AiError::LocalMaskUnsupported(
                "local masks cannot be represented reliably with rotation, perspective, distortion, or lens corrections".into(),
            ));
        }
        let full = self.geometry.output(self.source_dimensions);
        let [l, t, r, b] = self.crop.map(|v| v.clamp(0.0, 0.99));
        let wf = full.width as f32 * (1.0 - l - r);
        let hf = full.height as f32 * (1.0 - t - b);
        if wf <= 1e-3 || hf <= 1e-3 {
            return Err(AiError::LocalMaskUnsupported("crop is degenerate".into()));
        }
        let aspect_f = wf / hf;
        let aspect_s =
            self.source_dimensions.width as f32 / self.source_dimensions.height.max(1) as f32;
        let j = self.jacobian();
        // T = diag(aspect_s, 1) * J * diag(1/aspect_f, 1)
        let t00 = aspect_s * j[0][0] / aspect_f;
        let t01 = aspect_s * j[0][1];
        let t10 = j[1][0] / aspect_f;
        let t11 = j[1][1];
        let col0 = [t00, t10];
        let col1 = [t01, t11];
        let l0 = col0[0] * col0[0] + col0[1] * col0[1];
        let l1 = col1[0] * col1[0] + col1[1] * col1[1];
        let dot = col0[0] * col1[0] + col0[1] * col1[1];
        let scale_ref = l0.max(l1).max(1e-9);
        if (l0 - l1).abs() > 1e-2 * scale_ref || dot.abs() > 1e-2 * scale_ref {
            return Err(AiError::LocalMaskUnsupported(
                "geometry transform is not shape-preserving for rotated radial masks".into(),
            ));
        }
        let scale = l0.sqrt();
        if !scale.is_finite() || scale <= 1e-6 {
            return Err(AiError::LocalMaskUnsupported(
                "geometry transform is singular".into(),
            ));
        }
        Ok(MaskSpaceTransform {
            matrix: [[t00, t01], [t10, t11]],
            scale,
            aspect_f,
            aspect_s,
        })
    }
}

struct MaskSpaceTransform {
    matrix: [[f32; 2]; 2],
    scale: f32,
    aspect_f: f32,
    aspect_s: f32,
}

impl MaskSpaceTransform {
    fn transform_angle(&self, rotation_deg: f32) -> f32 {
        let rad = rotation_deg.to_radians();
        let (sin, cos) = rad.sin_cos();
        let x = self.matrix[0][0] * cos + self.matrix[0][1] * sin;
        let y = self.matrix[1][0] * cos + self.matrix[1][1] * sin;
        let mut deg = y.atan2(x).to_degrees();
        while deg > 180.0 {
            deg -= 360.0;
        }
        while deg <= -180.0 {
            deg += 360.0;
        }
        deg
    }
}

/// Transformed radial descriptor in source coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MappedRadial {
    pub center_x: f32,
    pub center_y: f32,
    pub radius_x: f32,
    pub radius_y: f32,
    pub rotation: f32,
}

/// Converts a final-image radial mask to source mask coordinates.
pub fn map_radial_to_source(
    context: &PatchCoordinateContext,
    center: [f32; 2],
    radius_x: f32,
    radius_y: f32,
    rotation: f32,
) -> Result<MappedRadial, AiError> {
    let transform = context.mask_space_transform()?;
    let mapped_center = context.final_uv_to_source_uv(center);
    let rx = radius_x * transform.scale * transform.aspect_f / transform.aspect_s;
    let ry = radius_y * transform.scale;
    Ok(MappedRadial {
        center_x: mapped_center[0],
        center_y: mapped_center[1],
        radius_x: rx,
        radius_y: ry,
        rotation: transform.transform_angle(rotation),
    })
}

/// Converts a final-image linear gradient endpoint to source mask coordinates.
pub fn map_linear_endpoint(
    context: &PatchCoordinateContext,
    point: [f32; 2],
) -> Result<[f32; 2], AiError> {
    let _ = context.mask_space_transform()?;
    Ok(context.final_uv_to_source_uv(point))
}

/// Returns `true` for mask kinds the model is allowed to create.
#[must_use]
pub fn kind_is_patchable(kind: MaskKind) -> bool {
    matches!(
        kind,
        MaskKind::LinearGradient | MaskKind::RadialGradient | MaskKind::LuminanceRange
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nokt_types::ImageDimensions;

    #[test]
    fn identity_crop_maps_uv_directly() -> Result<(), AiError> {
        let ctx = PatchCoordinateContext {
            source_dimensions: ImageDimensions::new(400, 200),
            geometry: Geometry::default(),
            crop: [0.0; 4],
        };
        let mapped = ctx.final_uv_to_source_uv([0.25, 0.75]);
        assert!((mapped[0] - 0.25).abs() < 1e-5);
        assert!((mapped[1] - 0.75).abs() < 1e-5);
        let radial = map_radial_to_source(&ctx, [0.5, 0.5], 0.2, 0.3, 30.0)?;
        assert!((radial.radius_x - 0.2).abs() < 1e-4);
        assert!((radial.radius_y - 0.3).abs() < 1e-4);
        assert!((radial.rotation - 30.0).abs() < 1e-3);
        Ok(())
    }

    #[test]
    fn crop_scales_mask_coordinates_into_source() -> Result<(), AiError> {
        let ctx = PatchCoordinateContext {
            source_dimensions: ImageDimensions::new(400, 200),
            geometry: Geometry::default(),
            crop: [0.25, 0.0, 0.25, 0.0],
        };
        let mapped = ctx.final_uv_to_source_uv([0.0, 0.5]);
        assert!((mapped[0] - 0.25).abs() < 1e-5);
        let mapped = ctx.final_uv_to_source_uv([1.0, 0.5]);
        assert!((mapped[0] - 0.75).abs() < 1e-5);
        let radial = map_radial_to_source(&ctx, [0.5, 0.5], 0.2, 0.2, 0.0)?;
        assert!((radial.radius_x - 0.1).abs() < 1e-4);
        assert!((radial.radius_y - 0.2).abs() < 1e-4);
        Ok(())
    }

    #[test]
    fn quarter_turn_swaps_axes_and_rotates_mask() -> Result<(), AiError> {
        let ctx = PatchCoordinateContext {
            source_dimensions: ImageDimensions::new(400, 200),
            geometry: Geometry {
                turns: 1,
                ..Geometry::default()
            },
            crop: [0.0; 4],
        };
        // Output is 200x400. Final uv (0.25, 0.0) maps to source top? Warp turns.
        let mapped = ctx.final_uv_to_source_uv([0.25, 0.0]);
        assert!(mapped[0].is_finite() && mapped[1].is_finite());
        let radial = map_radial_to_source(&ctx, [0.5, 0.5], 0.2, 0.2, 0.0)?;
        assert!((radial.center_x - 0.5).abs() < 1e-4);
        assert!((radial.center_y - 0.5).abs() < 1e-4);
        assert!(
            (radial.radius_x - 0.1).abs() < 1e-4,
            "rx={}",
            radial.radius_x
        );
        assert!(
            (radial.radius_y - 0.4).abs() < 1e-4,
            "ry={}",
            radial.radius_y
        );
        assert!(
            (radial.rotation.abs() - 90.0).abs() < 1.0,
            "rot={}",
            radial.rotation
        );
        Ok(())
    }

    #[test]
    fn nonlinear_geometry_rejects_local_masks() {
        let ctx = PatchCoordinateContext {
            source_dimensions: ImageDimensions::new(400, 200),
            geometry: Geometry {
                angle: 5.0,
                ..Geometry::default()
            },
            crop: [0.0; 4],
        };
        assert!(matches!(
            map_linear_endpoint(&ctx, [0.5, 0.5]),
            Err(AiError::LocalMaskUnsupported(_))
        ));
    }
}
