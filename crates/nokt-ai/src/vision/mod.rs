//! Vision telemetry and analysis snapshot generation.

mod palette;
mod reference;
mod sheet;
pub use reference::{StyleReference, render_pair};
pub use sheet::{TileStats, render_sheet};
pub mod snapshot;
pub mod stats;

pub use snapshot::{
    SNAPSHOT_JPEG_QUALITY, VisionSnapshot, color_block_test_jpeg, color_block_test_pixels,
    encode_jpeg, render_result_snapshot, render_vision_snapshot,
};
pub use stats::{
    MAX_TELEMETRY_SAMPLES, PERCENTILES, StageStats, TelemetryInput, TelemetryStats,
    compute_telemetry,
};
