//! L2 (`nokt-ai`): AI darkroom assistant domain crate.
//!
//! Strictly UI-free, GPU-free, and raw-decoder-free. All configuration I/O and credential-store
//! access is synchronous at this layer and must only run on background workers owned by L4.
//! Secrets never appear in logs, DTOs, or error messages.

pub mod capabilities;
mod comparison;
pub mod config;
pub mod endpoint;
pub mod engine;
pub mod error;
pub mod grade;
pub mod onnx;
pub mod patch;
pub mod presets;
pub mod prompt;
pub mod providers;
pub mod quality;
pub mod secrets;
pub mod semantic;
pub mod transport;
pub mod vision;

pub use error::AiError;
pub use presets::{AiPresetCategory, AiProviderPreset, ai_provider_presets, preset_by_id};
