//! Fixed-size GPU parameters followed by compact brush/semantic data in the same storage binding.
use super::{DevelopHeader, contrast_slope, exposure_gain, white_balance_multipliers_relative};
use bytemuck::{Pod, Zeroable};
use nokt_types::{
    EditParams, MAX_BRUSH_STROKES, MAX_MASKS, MaskKind, MaskLayer, MaskOperation,
    TEMPERATURE_NEUTRAL,
};

/// GPU uniform layout for a single parametric local mask (`112` bytes, 16-byte aligned).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Pod, Zeroable)]
pub struct MaskUniforms {
    /// `[kind (0=Linear, 1=Radial, 2=Luma), enabled (0/1), inverted (0/1), opacity (0..1)]`
    pub header: [f32; 4],
    /// Linear: `[start_x, start_y, end_x, end_y]`;
    /// Radial: `[center_x, center_y, radius_x, radius_y]`;
    /// Luminance: `[luma_min (0..1), luma_max (0..1), 0.0, 0.0]`.
    pub geom_a: [f32; 4],
    /// `[feather (0..1), cos(rotation), sin(rotation), 0.0]`
    pub geom_b: [f32; 4],
    /// `[exp_gain (2^ev), contrast_slope, highlights (-1..1), shadows (-1..1)]`
    pub adj_tone: [f32; 4],
    /// `[wb_r, wb_g, wb_b, saturation (-1..1)]`
    pub adj_color: [f32; 4],
    /// Whites, blacks, hue rotation in radians, combination operation.
    pub adj_range: [f32; 4],
    /// Clarity, texture, dehaze, payload word offset.
    pub adj_detail: [f32; 4],
}

impl MaskUniforms {
    /// Packs a [`MaskLayer`] into GPU-ready 16-byte aligned uniform vectors.
    #[must_use]
    pub fn from_mask_layer(mask: &MaskLayer) -> Self {
        Self::from_clamped_layer(&mask.clone().clamped())
    }

    // The frame packer clamps the whole edit once. Avoid cloning thousands of
    // segments again just to read the geometry and adjustment fields.
    fn from_clamped_layer(m: &MaskLayer) -> Self {
        let kind_f = match m.kind {
            MaskKind::LinearGradient => 0.0,
            MaskKind::RadialGradient => 1.0,
            MaskKind::LuminanceRange => 2.0,
            MaskKind::Brush => 3.,
            MaskKind::ColorRange => 4.,
            MaskKind::Semantic => 5.,
        };
        let geom_a = match m.kind {
            MaskKind::Semantic => m.semantic.as_ref().map_or([0.; 4], |matte| {
                let [w, h] = matte.size();
                [w as f32, h as f32, 0., 0.]
            }),
            MaskKind::Brush => [m.radius_x, m.strokes.len() as f32, 0., 0.],
            MaskKind::ColorRange => [m.sample[0], m.sample[1], m.sample[2], m.radius_x],
            MaskKind::LinearGradient => [m.start_x, m.start_y, m.end_x, m.end_y],
            MaskKind::RadialGradient => [m.center_x, m.center_y, m.radius_x, m.radius_y],
            MaskKind::LuminanceRange => [m.luma_min / 100.0, m.luma_max / 100.0, 0.0, 0.0],
        };
        let local_k = (TEMPERATURE_NEUTRAL + m.adjustments.temp_shift * 30.0).clamp(2500.0, 8500.0);
        let wb = white_balance_multipliers_relative(
            local_k,
            TEMPERATURE_NEUTRAL,
            m.adjustments.tint_shift,
        );

        let rot_rad = m.rotation.to_radians();

        Self {
            header: [
                kind_f,
                if m.enabled && (m.kind != MaskKind::Semantic || m.semantic.is_some()) {
                    1.0
                } else {
                    0.0
                },
                if m.inverted { 1.0 } else { 0.0 },
                m.opacity / 100.0,
            ],
            geom_a,
            geom_b: [m.feather / 100.0, rot_rad.cos(), rot_rad.sin(), 0.0],
            adj_tone: [
                exposure_gain(m.adjustments.exposure),
                contrast_slope(m.adjustments.contrast),
                m.adjustments.highlights / 100.0,
                m.adjustments.shadows / 100.0,
            ],
            adj_color: [wb[0], wb[1], wb[2], m.adjustments.saturation / 100.0],
            adj_range: [
                m.adjustments.whites * 0.01,
                m.adjustments.blacks * 0.01,
                m.adjustments.hue_shift.to_radians(),
                match m.operation {
                    MaskOperation::Independent => 0.,
                    MaskOperation::Add => 1.,
                    MaskOperation::Subtract => 2.,
                    MaskOperation::Intersect => 3.,
                },
            ],
            adj_detail: [
                m.adjustments.clarity * 0.01,
                m.adjustments.texture * 0.01,
                m.adjustments.dehaze * 0.01,
                0.,
            ],
        }
    }
}

pub(crate) const BLOCK: usize = 16;
pub(crate) const STRIDE: usize = 5;
pub(crate) const BOUNDS: usize = 4;

fn words(layer: &MaskLayer) -> usize {
    match layer.kind {
        MaskKind::Semantic => layer
            .semantic
            .as_ref()
            .map_or(0, |m| m.alpha().len().div_ceil(4)),
        MaskKind::Brush => {
            let n = layer.strokes.len().min(MAX_BRUSH_STROKES);
            n * STRIDE + n.div_ceil(BLOCK) * BOUNDS
        }
        _ => 0,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DevelopUniforms {
    header: DevelopHeader,
    pub(crate) data: Vec<u32>,
}

impl std::ops::Deref for DevelopUniforms {
    type Target = DevelopHeader;
    fn deref(&self) -> &Self::Target {
        &self.header
    }
}

impl std::ops::DerefMut for DevelopUniforms {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.header
    }
}

impl DevelopUniforms {
    // WGSL requires space for at least one runtime-array element and struct alignment.
    pub const MIN_BYTES: u64 = std::mem::size_of::<DevelopHeader>() as u64 + 16;

    #[must_use]
    pub fn buffer_size_for(p: &EditParams) -> u64 {
        let n = p.masks.iter().take(MAX_MASKS).map(words).sum::<usize>();
        Self::MIN_BYTES + (n as u64 * 4).next_multiple_of(16)
    }

    #[must_use]
    pub fn storage_bytes(&self) -> (&[u8], &[u8]) {
        (
            bytemuck::bytes_of(&self.header),
            bytemuck::cast_slice(&self.data),
        )
    }

    pub(super) fn pack_masks(p: &EditParams, aspect: f32) -> Self {
        let mut header = DevelopHeader::zeroed();
        let mut data = Vec::with_capacity(p.masks.iter().map(words).sum());
        for (slot, layer) in header.masks.iter_mut().zip(&p.masks) {
            *slot = MaskUniforms::from_clamped_layer(layer);
            // Even 32 maximum-size mattes stay below 2^24 words, exact in f32.
            slot.adj_detail[3] = data.len() as f32;
            if let Some(matte) = &layer.semantic {
                data.extend(matte.alpha().chunks(4).map(|chunk| {
                    let mut bytes = [0u8; 4];
                    bytes[..chunk.len()].copy_from_slice(chunk);
                    u32::from_le_bytes(bytes)
                }));
            } else if layer.kind == MaskKind::Brush {
                pack_brush(&mut data, layer, aspect);
            }
        }
        Self { header, data }
    }
}

// Blocks retain draw order. A single bounding box rejects up to sixteen off-pixel capsules.
// A negative packed radius erases. Persisted radii remain positive.
fn pack_brush(data: &mut Vec<u32>, layer: &MaskLayer, aspect: f32) {
    for (block, lines) in layer.strokes.chunks(BLOCK).enumerate() {
        let start = data.len();
        data.extend([0; BOUNDS]);
        let mut bounds = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for (i, &[x, y, u, v]) in lines.iter().enumerate() {
            let j = block * BLOCK + i;
            let r = layer.stroke_radii[j];
            bounds[0] = bounds[0].min(x.min(u) - r / aspect);
            bounds[1] = bounds[1].min(y.min(v) - r);
            bounds[2] = bounds[2].max(x.max(u) + r / aspect);
            bounds[3] = bounds[3].max(y.max(v) + r);
            let signed = if layer.erased.get(j) == Some(&true) {
                -r
            } else {
                r
            };
            data.extend([x, y, u, v, signed].map(f32::to_bits));
        }
        data[start..start + BOUNDS].copy_from_slice(&bounds.map(f32::to_bits));
    }
}
