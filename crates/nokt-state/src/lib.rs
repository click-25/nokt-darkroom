//! L4 (`nokt-state`): UI-agnostic darkroom application state machine.
//!
//! Coordinates zero-catalog folder scanning, bounded LRU screen-preview caching, immutable
//! Undo/Redo history, versioned atomic sidecar persistence, complete darkroom grading & local
//! parametric masking actions, and dual-lane (fast/slow) cancellable background decoding —
//! with strictly ZERO dependency on `slint` or `wgpu`.

mod adjustment;
pub mod ai;
pub mod desktop;
pub mod display;
mod grading_wheel;
mod retouch;
pub use retouch::{FinishParameter, RepairHandle};
mod modified_groups;
mod render_state;
pub use grading_wheel::GradingWheel;
pub use modified_groups::ModifiedGroups;
#[cfg(test)]
mod adjustment_tests;
mod autosave;
use autosave::Writer;
#[cfg(test)]
mod autosave_tests;
mod culling;
mod editing;
#[cfg(test)]
mod editing_tests;
#[cfg(test)]
mod history_tests;
mod library;
pub use culling::{
    LibraryFlag, LibraryFormat, LibraryGrouping, LibrarySection, LibrarySort, RecyclePlan,
    RecycleReport, SectionKind, ShotIndex,
};
#[cfg(test)]
mod library_tests;
mod lut;
mod metadata;
#[cfg(test)]
mod metadata_tests;
#[cfg(test)]
mod photos_tests;
#[cfg(test)]
mod scanner_tests;
#[cfg(test)]
mod studio_tests;
mod tools;
#[cfg(test)]
mod workflow_tests;
pub use library::*;
mod masks;
mod photos;
mod viewport_preview;
pub use viewport_preview::{PreviewError, ViewportPreview};
pub mod presets;
pub use adjustment::{Adjustment, MaskParameter};
pub mod cache;
pub mod decode_queue;
pub mod history;
mod workflow;
pub use workflow::*;
pub mod scanner;
pub mod shortcuts;
pub mod thumbnail_queue;
pub mod workspaces;

use std::collections::{HashMap, HashSet};
use std::num::NonZeroUsize;
use std::path::Path;
use std::sync::Arc;

use lru::LruCache;
use nokt_raw::{
    DecoderRegistry, RawError, read_sidecar, sidecar::LocalSidecar, write_sidecar_atomic,
};
use nokt_types::{
    CameraCalibration, CompareBaseline, CompareMode, EditParams, HslBand, HslChannel, HslParams,
    MAX_MASKS, MaskAdjustments, MaskKind, MaskLayer, PhotoEntry, PhotoId, RawProfile, SidecarFile,
    SplitToningParams, ToneCurveParams, UiLocale,
};
pub use render_state::RenderStateSnapshot;
use thiserror::Error;

pub use cache::PreviewCache;
pub use decode_queue::{
    CancellationToken, DEFAULT_PREVIEW_MAX_EDGE, DecodeEvent, DecodeQueue, WakeupCallback,
};
pub use history::EditHistory;
pub use lut::load_cube_lut;
pub use nokt_color::CurvePreset;
pub use nokt_color::lut::CubeLut;
pub use nokt_raw::{LinearImageF16, ThumbnailRgba8, lens_calibration, lens_profile};
pub use presets::{
    MAX_PRESET_FILE_BYTES, MAX_USER_PRESETS, PresetStore, builtin_grading_presets,
    default_presets_dir,
};
pub use scanner::{
    ScanOutcome, scan_cancellable, scan_directory, scan_directory_recursive, scan_path,
    scan_path_detailed,
};
pub use shortcuts::{
    ShortcutBindings, ShortcutStore, default_config_dir, default_shortcuts_path,
    shortcut_action_label, shortcut_category_label,
};
pub use thumbnail_queue::{DEFAULT_THUMBNAIL_MAX_EDGE, ThumbnailEvent, ThumbnailQueue};

/// Errors returned by L4 state transitions and persistence operations.
#[derive(Debug, Error)]
pub enum StateError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("directory does not exist or is not accessible: {0}")]
    InvalidDirectory(String),

    #[error("Unsupported photo: {0}")]
    UnsupportedPhoto(String),

    #[error("Offline previews unavailable. Reconnect the original camera card.")]
    CardPreviewMissing,

    #[error("Cannot uniquely match all originals in this folder ({matched}/{total})")]
    RelinkMismatch { matched: usize, total: usize },

    #[error("{0}")]
    UnreadableSidecar(String),

    #[error("raw/sidecar error: {0}")]
    Raw(#[from] RawError),

    #[error("LUT error: {0}")]
    InvalidLut(String),
}

/// Core UI-agnostic application state machine.
#[derive(Debug)]
pub struct AppState {
    metadata: Option<std::sync::mpsc::Sender<(i32, std::path::PathBuf)>>,
    writer: Option<Writer>,
    targets: std::collections::BTreeSet<usize>,
    entries: Vec<PhotoEntry>,
    active_index: Option<usize>,
    /// Live working edit parameters (updated continuously during slider drag).
    live_params: EditParams,
    /// Active Before/After comparison mode.
    compare_mode: CompareMode,
    /// Which baseline Before/Split comparison shows (Original source vs AI base).
    compare_baseline: CompareBaseline,
    /// Normalized vertical split position (`0.05 ..= 0.95`) for Split comparison mode.
    split_position: f32,
    /// True while a crop/slider/mask gesture is being dragged (blocks AI sends).
    interactive_gesture_active: bool,
    /// Lazy AI subsystem state (no threads, file IO or keyring access until first use).
    pub(crate) ai: ai::AiState,
    /// Active customizable keyboard shortcuts (persisted off UI thread to `shortcuts.json`).
    shortcuts: ShortcutBindings,
    /// Last-used export options and custom user export presets (`export.json`).
    export_settings: nokt_types::ExportSettingsFile,
    /// A cancelled native decode may still be returning. Do not start another
    /// full-resolution export decode alongside it.
    export_decoder: Arc<std::sync::Mutex<()>>,
    /// In-memory clipboard holding the last copied grade (`Ctrl+C` / `Ctrl+V` / Selective Copy).
    copied_grade: Option<EditParams>,
    /// Parameter groups included in [`Self::copied_grade`].
    copied_groups: nokt_types::SyncGroups,
    /// Last-used sync dialog group selection remembered across invocations in this session.
    sync_groups: nokt_types::SyncGroups,
    /// User grading presets loaded from the user preset library directory.
    user_presets: Vec<nokt_types::GradingPreset>,
    /// Active preset intensity session for non-destructive preset strength blending.
    active_preset: Option<presets::ActivePresetSession>,
    /// Active UI interface language preference.
    locale: UiLocale,
    /// Selected mask index inside `live_params.masks` (`0..MAX_MASKS`).
    active_mask_index: Option<usize>,
    /// Whether ruby-red mask coverage overlay is visible on the viewport.
    show_mask_overlay: bool,
    /// Monotonic mask ID generator.
    next_mask_id: u32,
    /// Grid positions map to stable folder indices.
    grid: Vec<usize>,
    culling: culling::Culling,
    local_edits: HashMap<PhotoId, LocalSidecar>,
    workspace: Option<workspaces::Origin>,
    card: Option<workspaces::CardSession>,
    offline: bool,
    unavailable: HashMap<PhotoId, String>,
    library: HashMap<PhotoId, nokt_types::PhotoLibrary>,
    histories: HashMap<PhotoId, EditHistory>,
    registry: Arc<DecoderRegistry>,
    lut_cache: HashMap<String, Arc<CubeLut>>,
    /// Tracks photos loaded with an explicit saved sidecar.
    has_saved_sidecar: HashMap<PhotoId, bool>,
    /// Fallback history when editing the built-in calibration asset.
    synthetic_history: EditHistory,
    /// Bounded LRU cache of screen-sized (`<= 2560px`) decoded linear preview buffers.
    preview_cache: PreviewCache,
    /// Tracks which photo IDs have a full Stage-2 16-bit linear decode (vs Stage-1 embedded preview).
    linear_ready_ids: HashSet<PhotoId>,
    /// Bounded LRU cache of tiny upright thumbnails (`<= 240px`, max 512 entries ~35 MiB).
    thumbnail_cache: LruCache<PhotoId, Arc<ThumbnailRgba8>>,
    /// Dual-lane (fast embedded preview + slow linear decode) background queue.
    decode_queue: DecodeQueue,
    /// Dedicated cancellable low-priority background thumbnail queue for filmstrip & grid.
    thumbnail_queue: ThumbnailQueue,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new(Arc::new(DecoderRegistry::default_v01()))
    }
}

impl AppState {
    /// Creates a fresh darkroom state machine with a 16-entry / 256 MiB screen-preview LRU cache.
    #[must_use]
    pub fn new(registry: Arc<DecoderRegistry>) -> Self {
        Self::with_wakeup(registry, Arc::new(|| {}))
    }

    /// Creates a state machine with the default v0.1 decoder registry and an event-driven wakeup.
    #[must_use]
    pub fn with_default_wakeup(wakeup: WakeupCallback) -> Self {
        Self::with_wakeup(Arc::new(DecoderRegistry::default_v01()), wakeup)
    }

    /// Creates a state machine wired to an event-driven wakeup callback.
    #[must_use]
    pub fn with_wakeup(registry: Arc<DecoderRegistry>, wakeup: WakeupCallback) -> Self {
        let thumb_cap = NonZeroUsize::new(512).unwrap_or(NonZeroUsize::MIN);
        let ai = ai::AiState::new(Arc::clone(&wakeup));
        Self {
            metadata: None,
            writer: None,
            targets: Default::default(),
            entries: Vec::new(),
            active_index: None,
            live_params: EditParams::neutral(),
            compare_mode: CompareMode::After,
            compare_baseline: CompareBaseline::Original,
            split_position: 0.5,
            interactive_gesture_active: false,
            ai,
            shortcuts: ShortcutBindings::default(),
            export_settings: nokt_types::ExportSettingsFile::default(),
            export_decoder: Default::default(),
            copied_grade: None,
            copied_groups: nokt_types::SyncGroups::default_grade(),
            sync_groups: nokt_types::SyncGroups::default_grade(),
            user_presets: Vec::new(),
            active_preset: None,
            locale: UiLocale::default(),
            active_mask_index: None,
            show_mask_overlay: false,
            next_mask_id: 1,
            grid: Vec::new(),
            culling: Default::default(),
            local_edits: HashMap::new(),
            workspace: None,
            card: None,
            offline: false,
            unavailable: HashMap::new(),
            library: HashMap::new(),
            histories: HashMap::new(),
            registry: Arc::clone(&registry),
            lut_cache: HashMap::new(),
            has_saved_sidecar: HashMap::new(),
            synthetic_history: EditHistory::default(),
            preview_cache: PreviewCache::new(16, 256 * 1024 * 1024),
            linear_ready_ids: HashSet::new(),
            thumbnail_cache: LruCache::new(thumb_cap),
            decode_queue: DecodeQueue::with_wakeup(
                Arc::clone(&registry),
                DEFAULT_PREVIEW_MAX_EDGE,
                Arc::clone(&wakeup),
            ),
            thumbnail_queue: ThumbnailQueue::with_wakeup(
                registry,
                DEFAULT_THUMBNAIL_MAX_EDGE,
                wakeup,
            ),
        }
    }

    /// Returns a reference to the active [`EditParams`].
    #[must_use]
    pub const fn live_params(&self) -> &EditParams {
        &self.live_params
    }

    /// Returns the active UI interface language.
    #[must_use]
    pub const fn locale(&self) -> UiLocale {
        self.locale
    }

    /// Switches the active UI interface language.
    pub fn set_locale(&mut self, locale: UiLocale) -> UiLocale {
        self.locale = locale;
        self.locale
    }

    /// Returns the current Before/After comparison mode.
    #[must_use]
    pub const fn compare_mode(&self) -> CompareMode {
        self.compare_mode
    }

    /// Updates the Before/After comparison mode.
    pub fn set_compare_mode(&mut self, mode: CompareMode) -> CompareMode {
        self.compare_mode = mode;
        self.compare_mode
    }

    /// Returns the vertical split divider position (`0.05 ..= 0.95`).
    #[must_use]
    pub const fn split_position(&self) -> f32 {
        self.split_position
    }

    /// Updates the vertical split divider position clamped safely within `[0.05, 0.95]`.
    pub fn set_split_position(&mut self, pos: f32) -> f32 {
        self.split_position = if pos.is_finite() {
            pos.clamp(0.05, 0.95)
        } else {
            0.5
        };
        self.split_position
    }

    /// Accesses the bounded LRU preview cache.
    pub fn preview_cache_mut(&mut self) -> &mut PreviewCache {
        &mut self.preview_cache
    }

    pub fn active_history(&self) -> &EditHistory {
        if let Some(entry) = self.active_entry()
            && let Some(hist) = self.histories.get(&entry.id)
        {
            return hist;
        }
        &self.synthetic_history
    }

    fn active_history_mut(&mut self) -> &mut EditHistory {
        if let Some(id) = self.active_entry().map(|e| e.id) {
            return self.histories.entry(id).or_default();
        }
        &mut self.synthetic_history
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_drag_round_trips_all_zones_and_commits_once() {
        for (index, target) in [0.1, 0.34, 0.6, 0.66, 0.9].into_iter().enumerate() {
            let mut state = AppState::default();
            let mut expected = state.curve_knot_ys();
            expected[index] = target;
            state.drag_curve_knot_live(index, 0.4);
            state.drag_curve_knot_live(index, target);
            state.drag_curve_knot_live(index, f32::NAN);
            state.drag_curve_knot_live(5, 0.5);
            for (actual, wanted) in state.curve_knot_ys().into_iter().zip(expected) {
                assert!((actual - wanted).abs() < 1e-6);
            }
            assert!(!state.can_undo());
            assert!(state.commit_live_edit());
            assert!(state.undo().is_some());
            assert!(state.live_params().tone_curve.is_identity());
            assert!(!state.can_undo());
            assert!(state.redo().is_some());
            assert!((state.curve_knot_ys()[index] - target).abs() < 1e-6);
        }
    }

    #[test]
    fn app_state_live_edit_commit_undo_redo_and_reset() {
        let mut state = AppState::default();
        assert!(state.live_params().is_neutral());

        state.set_exposure_live(1.5);
        state.set_temperature_live(6400.0);
        state.set_contrast_live(25.0);
        state.set_highlights_live(-40.0);
        state.set_shadows_live(35.0);
        assert!(state.commit_live_edit());
        assert!(state.can_undo());
        assert!(!state.can_redo());

        state.apply_curve_preset(CurvePreset::FadedMatte);
        assert!(!state.live_params().tone_curve.is_identity());

        state.toggle_monochrome();
        assert!(state.live_params().monochrome);

        let undone = state.undo();
        assert!(undone.is_some());
        assert!(!state.live_params().monochrome);

        state.reset_edits();
        assert!(state.live_params().is_neutral());
        assert!(state.can_undo());
    }

    #[test]
    fn app_state_mask_lifecycle_and_undo_clamp() {
        let mut state = AppState::default();
        assert_eq!(state.active_mask_index(), None);

        let idx0 = state.add_mask(MaskKind::LinearGradient);
        assert_eq!(idx0, Some(0));
        assert_eq!(state.live_params().masks.len(), 1);
        assert!(!state.live_params().is_neutral());

        state.update_active_mask_live(|m| m.adjustments.exposure = -1.2);
        assert!(state.commit_live_edit());

        let idx1 = state.add_mask(MaskKind::RadialGradient);
        assert_eq!(idx1, Some(1));
        state.toggle_mask_inverted(1);
        assert!(state.live_params().masks[1].inverted);

        // Undoing back past second mask creation cleanly clamps active_mask_index.
        let _ = state.undo(); // un-invert
        let _ = state.undo(); // remove mask 1
        assert_eq!(state.live_params().masks.len(), 1);
        assert_eq!(state.active_mask_index(), Some(0));

        state.remove_mask(0);
        assert!(state.live_params().masks.is_empty());
        assert_eq!(state.active_mask_index(), None);
    }

    #[test]
    fn camera_fit_survives_live_edits_undo_reset_and_reopen()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("test.nef");
        std::fs::write(&path, b"stub")?;
        let mut state = AppState::default();
        state.open_path(&path)?;
        let id = state.active_entry().ok_or("missing")?.id;
        state.set_raw_profile(RawProfile::Portrait);
        state.set_exposure_live(0.75);
        let fit = nokt_types::CameraMatch {
            tone: std::array::from_fn(|i| i as f32 / 32.),
            chroma: [[1., 0., 0.], [0., 1., 0.]],
        };
        state.anchor_camera(id, 4400., Some(fit));
        assert_eq!(state.live_params().profile, RawProfile::Portrait);
        assert_eq!(state.live_params().exposure, 0.75);
        assert!(state.commit_live_edit());
        assert!(state.undo().is_some());
        assert!(state.undo().is_some());
        assert_eq!(state.live_params().profile, RawProfile::Camera);
        assert_eq!(state.live_params().temperature, 4400.);
        state.reset_edits();
        state.save_active_sidecar()?;
        let mut reopened = AppState::default();
        reopened.open_path(&path)?;
        assert_eq!(reopened.live_params().camera_match, Some(fit));
        assert_eq!(reopened.live_params().profile, RawProfile::Camera);
        Ok(())
    }

    #[test]
    fn raw_profile_follows_photo_history_and_reset() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let raw = dir.path().join("a.nef");
        std::fs::write(&raw, b"stub")?;
        std::fs::write(dir.path().join("b.jpg"), b"stub")?;
        let mut state = AppState::default();
        state.open_path(&raw)?;
        assert_eq!(state.live_params().profile, RawProfile::Camera);
        let id = state.active_entry().ok_or("missing")?.id;
        state.anchor_camera(id, 4700., None);
        assert_eq!(state.live_params().profile, RawProfile::Natural);
        state.set_raw_profile(RawProfile::Landscape);
        assert!(state.undo().is_some());
        assert_eq!(state.live_params().profile, RawProfile::Natural);
        assert!(state.redo().is_some());
        state.select_index(1)?;
        state.set_raw_profile(RawProfile::Portrait);
        assert_eq!(state.live_params().profile, RawProfile::Linear);
        state.select_index(0)?;
        assert_eq!(state.live_params().profile, RawProfile::Landscape);
        state.reset_edits();
        assert_eq!(state.live_params().profile, RawProfile::Natural);
        assert_eq!(state.live_params().temperature, 4700.);
        Ok(())
    }

    #[test]
    fn ui_state_controls_clamp_split_and_default_modes() -> Result<(), Box<dyn std::error::Error>> {
        let mut state = AppState::default();
        assert_eq!(state.locale(), UiLocale::ZhCn);
        assert_eq!(state.set_locale(UiLocale::En), UiLocale::En);
        assert_eq!(state.locale(), UiLocale::En);
        assert_eq!(state.compare_mode(), CompareMode::After);
        assert_eq!(
            state.set_compare_mode(CompareMode::Split),
            CompareMode::Split
        );
        assert_eq!(state.compare_mode(), CompareMode::Split);
        assert!((state.set_split_position(0.001) - 0.05).abs() < 1e-6);
        assert!((state.set_split_position(0.999) - 0.95).abs() < 1e-6);
        assert!((state.set_split_position(0.42) - 0.42).abs() < 1e-6);
        assert!((state.set_split_position(f32::NAN) - 0.5).abs() < 1e-6);
        assert_eq!(state.preview_cache_mut().len(), 0);
        let image = Arc::new(LinearImageF16::from_srgb_rgba8(
            1,
            1,
            &[128, 128, 128, 255],
        )?);
        state
            .preview_cache_mut()
            .insert(PhotoId::from_raw(7), image);
        assert_eq!(state.preview_cache_mut().len(), 1);
        assert_eq!(state.preview_cache_mut().current_bytes(), 8);
        Ok(())
    }

    #[test]
    fn scan_path_and_load_scanned_entries_select_requested_file()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let p_a = dir.path().join("001_a.png");
        let p_b = dir.path().join("002_b.png");
        std::fs::write(&p_a, b"stub")?;
        std::fs::write(&p_b, b"stub")?;

        let (entries, initial_idx) = scan_path(&p_b)?;
        assert_eq!(entries.len(), 2);
        assert_eq!(initial_idx, 1);

        let mut state = AppState::default();
        let count = state.load_scanned_entries(entries, initial_idx)?;
        assert_eq!(count, 2);
        assert_eq!(state.active_index(), Some(1));
        assert_eq!(
            state.active_entry().map(|e| e.file_name.as_str()),
            Some("002_b.png")
        );
        let _ = state.select_prev()?;
        assert_eq!(state.active_index(), Some(0));
        Ok(())
    }
}
