//! Strict model output contract and sparse patch document types.

use nokt_types::{HslChannel, MaskAdjustments, MaskKind};

/// Version of the internal AI grading contract (independent of Sidecar schema version).
pub const AI_CONTRACT_VERSION: u32 = 1;
/// Maximum characters accepted for a model explanation.
pub const MAX_EXPLANATION_CHARS: usize = 4096;
/// Maximum user instruction characters.
pub const MAX_INSTRUCTION_CHARS: usize = 4000;
/// Maximum UTF-8 bytes of conversation history included in a request.
pub const MAX_HISTORY_BYTES: usize = 24 * 1024;
/// Maximum number of new masks a single patch may mention.
pub const MAX_PATCH_MASKS: usize = 8;
/// Maximum points in a free-form master curve.
pub const MAX_CURVE_POINTS: usize = 64;
/// Deepest allowed JSON nesting in a model reply.
pub const MAX_JSON_DEPTH: usize = 16;

/// Add or set operation for a numeric field.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NumOp {
    Add(f32),
    Set(f32),
}

impl NumOp {
    #[must_use]
    pub fn apply(self, current: f32) -> f32 {
        match self {
            Self::Add(delta) => current + delta,
            Self::Set(value) => value,
        }
    }
}

/// Open scalar darkroom fields patchable by the assistant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScalarField {
    Exposure,
    Temperature,
    Tint,
    Contrast,
    Highlights,
    Shadows,
    Whites,
    Blacks,
    Vibrance,
    Saturation,
    Vignette,
}

impl ScalarField {
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Exposure => "exposure",
            Self::Temperature => "temperature",
            Self::Tint => "tint",
            Self::Contrast => "contrast",
            Self::Highlights => "highlights",
            Self::Shadows => "shadows",
            Self::Whites => "whites",
            Self::Blacks => "blacks",
            Self::Vibrance => "vibrance",
            Self::Saturation => "saturation",
            Self::Vignette => "vignette",
        }
    }
}

/// Five-zone curve fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToneZone {
    Blacks,
    Shadows,
    Midtones,
    Highlights,
    Whites,
}

impl ToneZone {
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Blacks => "blacks",
            Self::Shadows => "shadows",
            Self::Midtones => "midtones",
            Self::Highlights => "highlights",
            Self::Whites => "whites",
        }
    }
}

/// HSL band components.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HslComponent {
    Hue,
    Saturation,
    Luminance,
}

impl HslComponent {
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Hue => "hue",
            Self::Saturation => "saturation",
            Self::Luminance => "luminance",
        }
    }
}

/// Three-way split toning fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SplitField {
    ShadowsHue,
    ShadowsSaturation,
    MidtonesHue,
    MidtonesSaturation,
    HighlightsHue,
    HighlightsSaturation,
    ShadowsLuminance,
    MidtonesLuminance,
    HighlightsLuminance,
    Balance,
}

impl SplitField {
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::ShadowsHue => "shadows_hue",
            Self::ShadowsSaturation => "shadows_saturation",
            Self::MidtonesHue => "midtones_hue",
            Self::MidtonesSaturation => "midtones_saturation",
            Self::HighlightsHue => "highlights_hue",
            Self::HighlightsSaturation => "highlights_saturation",
            Self::ShadowsLuminance => "shadows_luminance",
            Self::MidtonesLuminance => "midtones_luminance",
            Self::HighlightsLuminance => "highlights_luminance",
            Self::Balance => "balance",
        }
    }

    /// Returns the matching nine `HslChannel`-agnostic split field keys.
    pub const ALL: [Self; 10] = [
        Self::ShadowsHue,
        Self::ShadowsSaturation,
        Self::MidtonesHue,
        Self::MidtonesSaturation,
        Self::HighlightsHue,
        Self::HighlightsSaturation,
        Self::ShadowsLuminance,
        Self::MidtonesLuminance,
        Self::HighlightsLuminance,
        Self::Balance,
    ];
}

/// Numeric mask adjustment fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MaskAdjustmentField {
    Exposure,
    Contrast,
    Highlights,
    Shadows,
    TempShift,
    TintShift,
    Saturation,
}

impl MaskAdjustmentField {
    pub const ALL: [Self; 7] = [
        Self::Exposure,
        Self::Contrast,
        Self::Highlights,
        Self::Shadows,
        Self::TempShift,
        Self::TintShift,
        Self::Saturation,
    ];

    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Exposure => "exposure",
            Self::Contrast => "contrast",
            Self::Highlights => "highlights",
            Self::Shadows => "shadows",
            Self::TempShift => "temp_shift",
            Self::TintShift => "tint_shift",
            Self::Saturation => "saturation",
        }
    }
}

/// Numeric mask geometry fields (interpreted in the final cropped image UV space).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MaskGeometryField {
    StartX,
    StartY,
    EndX,
    EndY,
    CenterX,
    CenterY,
    RadiusX,
    RadiusY,
    Rotation,
    Feather,
    LumaMin,
    LumaMax,
}

impl MaskGeometryField {
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::StartX => "start_x",
            Self::StartY => "start_y",
            Self::EndX => "end_x",
            Self::EndY => "end_y",
            Self::CenterX => "center_x",
            Self::CenterY => "center_y",
            Self::RadiusX => "radius_x",
            Self::RadiusY => "radius_y",
            Self::Rotation => "rotation",
            Self::Feather => "feather",
            Self::LumaMin => "luma_min",
            Self::LumaMax => "luma_max",
        }
    }
}

/// One mask entry inside a patch: creates a new proposal mask or refines an existing alias.
#[derive(Debug, Clone, PartialEq)]
pub struct MaskPatchOp {
    pub alias: String,
    pub kind: MaskKind,
    pub inverted: Option<bool>,
    pub opacity: Option<NumOp>,
    pub geometry: Vec<(MaskGeometryField, NumOp)>,
    pub adjustments: Vec<(MaskAdjustmentField, NumOp)>,
}

/// Ordered validated patch operations.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PatchDocument {
    pub ops: Vec<PatchOp>,
}

impl PatchDocument {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    #[must_use]
    pub fn mentions_masks(&self) -> bool {
        self.ops.iter().any(|op| matches!(op, PatchOp::Mask(_)))
    }
}

/// A single validated patch operation.
#[derive(Debug, Clone, PartialEq)]
pub enum PatchOp {
    Scalar {
        field: ScalarField,
        op: NumOp,
    },
    Monochrome {
        value: bool,
    },
    ToneCurve {
        zone: ToneZone,
        op: NumOp,
    },
    MasterCurve {
        points: Vec<[f32; 2]>,
    },
    Hsl {
        band: HslChannel,
        component: HslComponent,
        op: NumOp,
    },
    SplitToning {
        field: SplitField,
        op: NumOp,
    },
    Mask(MaskPatchOp),
}

/// Parsed model reply envelope.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelReply {
    pub version: u32,
    pub explanation: String,
    pub patch: Option<PatchDocument>,
}

/// Final-image-space geometry for a mask introduced by an AI proposal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FinalMaskGeometry {
    pub start_x: f32,
    pub start_y: f32,
    pub end_x: f32,
    pub end_y: f32,
    pub center_x: f32,
    pub center_y: f32,
    pub radius_x: f32,
    pub radius_y: f32,
    pub rotation: f32,
    pub feather: f32,
    pub luma_min: f32,
    pub luma_max: f32,
}

impl FinalMaskGeometry {
    /// Default geometry in final image coordinates for a newly added mask.
    #[must_use]
    pub fn defaults_for(kind: MaskKind) -> Self {
        let layer = nokt_types::MaskLayer::new_default(0, kind);
        Self {
            start_x: layer.start_x,
            start_y: layer.start_y,
            end_x: layer.end_x,
            end_y: layer.end_y,
            center_x: layer.center_x,
            center_y: layer.center_y,
            radius_x: layer.radius_x,
            radius_y: layer.radius_y,
            rotation: layer.rotation,
            feather: layer.feather,
            luma_min: layer.luma_min,
            luma_max: layer.luma_max,
        }
    }
}

/// Descriptor for a proposal-created mask, kept by L4 to support follow-up refinement.
#[derive(Debug, Clone, PartialEq)]
pub struct NewMaskDescriptor {
    pub alias: String,
    pub id: u32,
    pub kind: MaskKind,
    pub inverted: bool,
    pub opacity: f32,
    /// Geometry in the final cropped/display UV frame seen by the model.
    pub final_geometry: FinalMaskGeometry,
    pub adjustments: MaskAdjustments,
}

/// Inputs for applying a validated patch to a turn input parameter set.
pub struct PatchApplyInput<'a> {
    pub input_params: &'a nokt_types::EditParams,
    /// Required whenever the patch mentions masks.
    pub coordinate_context: Option<&'a crate::patch::coords::PatchCoordinateContext>,
    pub existing_new_masks: &'a [NewMaskDescriptor],
    pub next_temp_id: u32,
}

/// Result of applying a patch to the turn input.
#[derive(Debug, Clone, PartialEq)]
pub struct PatchOutcome {
    pub target: nokt_types::EditParams,
    pub new_masks: Vec<NewMaskDescriptor>,
    pub next_temp_id: u32,
    /// Canonical field keys that were clamped to legal bounds while applying.
    pub clamped_fields: Vec<String>,
    /// True when the patch replaced a five-zone curve with a free curve or vice versa.
    pub curve_replaced: bool,
}
