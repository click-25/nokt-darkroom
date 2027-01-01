//! AI grading contract: strict sparse patches, validation, coordinate mapping, and schemas.

mod apply;
pub mod coords;
pub(crate) mod json;
mod parse;
pub mod schema;
pub mod types;

pub use apply::apply_patch;
pub use parse::{parse_model_reply, parse_model_reply_value};
pub use schema::{gemini_schema, openai_strict_schema, portable_patch_schema};
pub use types::{
    AI_CONTRACT_VERSION, FinalMaskGeometry, HslComponent, MAX_CURVE_POINTS, MAX_EXPLANATION_CHARS,
    MAX_HISTORY_BYTES, MAX_INSTRUCTION_CHARS, MAX_PATCH_MASKS, MaskAdjustmentField,
    MaskGeometryField, MaskPatchOp, ModelReply, NewMaskDescriptor, NumOp, PatchApplyInput,
    PatchDocument, PatchOp, PatchOutcome, ScalarField, SplitField, ToneZone,
};
