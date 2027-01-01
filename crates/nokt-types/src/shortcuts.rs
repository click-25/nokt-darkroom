//! Pure domain data structures for customizable keyboard shortcuts (L0).

mod keys;
pub use keys::{KeyChord, KeyCode};

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Version of the persisted `shortcuts.json` file schema.
pub const SHORTCUTS_SCHEMA_VERSION: u32 = 1;

/// Logical grouping for displaying shortcuts inside Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutCategory {
    File,
    Edit,
    View,
    Tools,
    Library,
}

/// Every user-customizable darkroom keyboard shortcut action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(usize)]
pub enum ShortcutAction {
    OpenFile = 0,
    OpenFolder = 1,
    SaveSidecar = 2,
    Export = 3,
    OpenSettings = 4,
    Undo = 5,
    Redo = 6,
    ResetAll = 7,
    CopyGrade = 8,
    PasteGrade = 9,
    ToggleLibrary = 10,
    PrevPhoto = 11,
    NextPhoto = 12,
    ToggleBefore = 13,
    ToggleSplit = 14,
    ToggleActualZoom = 15,
    ToggleFocusView = 16,
    ToggleFilmstrip = 17,
    ToggleInspector = 18,
    ToggleClipping = 19,
    ToggleCrop = 20,
    ToggleWbDropper = 21,
    OpenMasks = 22,
    ToggleMaskOverlay = 23,
    BrushSizeDecrease = 24,
    BrushSizeIncrease = 25,
    RateClear = 26,
    Rate1 = 27,
    Rate2 = 28,
    Rate3 = 29,
    Rate4 = 30,
    Rate5 = 31,
    ToggleFavorite = 32,
    ToggleRejected = 33,
}

impl ShortcutAction {
    /// Total number of customizable actions.
    pub const COUNT: usize = 34;

    /// All actions in stable display order.
    pub const ALL: [Self; Self::COUNT] = [
        Self::OpenFile,
        Self::OpenFolder,
        Self::SaveSidecar,
        Self::Export,
        Self::OpenSettings,
        Self::Undo,
        Self::Redo,
        Self::ResetAll,
        Self::CopyGrade,
        Self::PasteGrade,
        Self::ToggleLibrary,
        Self::PrevPhoto,
        Self::NextPhoto,
        Self::ToggleBefore,
        Self::ToggleSplit,
        Self::ToggleActualZoom,
        Self::ToggleFocusView,
        Self::ToggleFilmstrip,
        Self::ToggleInspector,
        Self::ToggleClipping,
        Self::ToggleCrop,
        Self::ToggleWbDropper,
        Self::OpenMasks,
        Self::ToggleMaskOverlay,
        Self::BrushSizeDecrease,
        Self::BrushSizeIncrease,
        Self::RateClear,
        Self::Rate1,
        Self::Rate2,
        Self::Rate3,
        Self::Rate4,
        Self::Rate5,
        Self::ToggleFavorite,
        Self::ToggleRejected,
    ];

    /// Stable snake_case identifier for UI callbacks and diagnostics.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::OpenFile => "open_file",
            Self::OpenFolder => "open_folder",
            Self::SaveSidecar => "save_sidecar",
            Self::Export => "export",
            Self::OpenSettings => "open_settings",
            Self::Undo => "undo",
            Self::Redo => "redo",
            Self::ResetAll => "reset_all",
            Self::CopyGrade => "copy_grade",
            Self::PasteGrade => "paste_grade",
            Self::ToggleLibrary => "toggle_library",
            Self::PrevPhoto => "prev_photo",
            Self::NextPhoto => "next_photo",
            Self::ToggleBefore => "toggle_before",
            Self::ToggleSplit => "toggle_split",
            Self::ToggleActualZoom => "toggle_actual_zoom",
            Self::ToggleFocusView => "toggle_focus_view",
            Self::ToggleFilmstrip => "toggle_filmstrip",
            Self::ToggleInspector => "toggle_inspector",
            Self::ToggleClipping => "toggle_clipping",
            Self::ToggleCrop => "toggle_crop",
            Self::ToggleWbDropper => "toggle_wb_dropper",
            Self::OpenMasks => "open_masks",
            Self::ToggleMaskOverlay => "toggle_mask_overlay",
            Self::BrushSizeDecrease => "brush_size_decrease",
            Self::BrushSizeIncrease => "brush_size_increase",
            Self::RateClear => "rate_clear",
            Self::Rate1 => "rate_1",
            Self::Rate2 => "rate_2",
            Self::Rate3 => "rate_3",
            Self::Rate4 => "rate_4",
            Self::Rate5 => "rate_5",
            Self::ToggleFavorite => "toggle_favorite",
            Self::ToggleRejected => "toggle_rejected",
        }
    }

    /// Resolves an action from its stable string identifier.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|action| action.id() == id)
    }

    /// Stable numeric index `0..COUNT`.
    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Resolves an action from its numeric index.
    #[must_use]
    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    /// Category for grouping inside the Settings shortcuts panel.
    #[must_use]
    pub const fn category(self) -> ShortcutCategory {
        match self {
            Self::OpenFile
            | Self::OpenFolder
            | Self::SaveSidecar
            | Self::Export
            | Self::OpenSettings => ShortcutCategory::File,
            Self::Undo | Self::Redo | Self::ResetAll | Self::CopyGrade | Self::PasteGrade => {
                ShortcutCategory::Edit
            }
            Self::ToggleLibrary
            | Self::PrevPhoto
            | Self::NextPhoto
            | Self::ToggleBefore
            | Self::ToggleSplit
            | Self::ToggleActualZoom
            | Self::ToggleFocusView
            | Self::ToggleFilmstrip
            | Self::ToggleInspector
            | Self::ToggleClipping => ShortcutCategory::View,
            Self::ToggleCrop
            | Self::ToggleWbDropper
            | Self::OpenMasks
            | Self::ToggleMaskOverlay
            | Self::BrushSizeDecrease
            | Self::BrushSizeIncrease => ShortcutCategory::Tools,
            Self::RateClear
            | Self::Rate1
            | Self::Rate2
            | Self::Rate3
            | Self::Rate4
            | Self::Rate5
            | Self::ToggleFavorite
            | Self::ToggleRejected => ShortcutCategory::Library,
        }
    }

    /// Built-in default keyboard binding (guaranteed collision-free across `ALL`).
    #[must_use]
    pub const fn default_chord(self) -> KeyChord {
        match self {
            Self::OpenFile => KeyChord::primary(KeyCode::Char('o')),
            Self::OpenFolder => KeyChord::primary_shift(KeyCode::Char('o')),
            Self::SaveSidecar => KeyChord::primary(KeyCode::Char('s')),
            Self::Export => KeyChord::primary(KeyCode::Char('e')),
            Self::OpenSettings => KeyChord::primary(KeyCode::Char(',')),
            Self::Undo => KeyChord::primary(KeyCode::Char('z')),
            Self::Redo => KeyChord::primary_shift(KeyCode::Char('z')),
            Self::ResetAll => KeyChord::primary_shift(KeyCode::Char('r')),
            Self::CopyGrade => KeyChord::primary(KeyCode::Char('c')),
            Self::PasteGrade => KeyChord::primary(KeyCode::Char('v')),
            Self::ToggleLibrary => KeyChord::plain(KeyCode::Char('g')),
            Self::PrevPhoto => KeyChord::plain(KeyCode::Left),
            Self::NextPhoto => KeyChord::plain(KeyCode::Right),
            Self::ToggleBefore => KeyChord::plain(KeyCode::Char('\\')),
            Self::ToggleSplit => KeyChord::plain(KeyCode::Char('y')),
            Self::ToggleActualZoom => KeyChord::plain(KeyCode::Char('z')),
            Self::ToggleFocusView => KeyChord::plain(KeyCode::Tab),
            Self::ToggleFilmstrip => KeyChord::plain(KeyCode::Char('f')),
            Self::ToggleInspector => KeyChord::plain(KeyCode::Char('i')),
            Self::ToggleClipping => KeyChord::plain(KeyCode::Char('j')),
            Self::ToggleCrop => KeyChord::plain(KeyCode::Char('c')),
            Self::ToggleWbDropper => KeyChord::plain(KeyCode::Char('w')),
            Self::OpenMasks => KeyChord::plain(KeyCode::Char('m')),
            Self::ToggleMaskOverlay => KeyChord::plain(KeyCode::Char('o')),
            Self::BrushSizeDecrease => KeyChord::plain(KeyCode::Char('[')),
            Self::BrushSizeIncrease => KeyChord::plain(KeyCode::Char(']')),
            Self::RateClear => KeyChord::plain(KeyCode::Char('0')),
            Self::Rate1 => KeyChord::plain(KeyCode::Char('1')),
            Self::Rate2 => KeyChord::plain(KeyCode::Char('2')),
            Self::Rate3 => KeyChord::plain(KeyCode::Char('3')),
            Self::Rate4 => KeyChord::plain(KeyCode::Char('4')),
            Self::Rate5 => KeyChord::plain(KeyCode::Char('5')),
            Self::ToggleFavorite => KeyChord::plain(KeyCode::Char('p')),
            Self::ToggleRejected => KeyChord::plain(KeyCode::Char('x')),
        }
    }
}

/// Persisted `shortcuts.json` storing only user overrides relative to built-in defaults.
///
/// Storing deltas ensures newly introduced actions in future releases automatically inherit
/// their defaults while preserving explicit custom chords and explicit `None` unbindings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShortcutsFile {
    pub schema_version: u32,
    pub overrides: BTreeMap<ShortcutAction, Option<KeyChord>>,
}

impl Default for ShortcutsFile {
    fn default() -> Self {
        Self {
            schema_version: SHORTCUTS_SCHEMA_VERSION,
            overrides: BTreeMap::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn default_shortcuts_are_unique_and_ids_round_trip() {
        let mut seen_chords = HashSet::new();
        let mut seen_ids = HashSet::new();
        for (i, action) in ShortcutAction::ALL.into_iter().enumerate() {
            assert_eq!(action.index(), i);
            assert_eq!(ShortcutAction::from_index(i), Some(action));
            assert_eq!(ShortcutAction::from_id(action.id()), Some(action));
            assert!(seen_ids.insert(action.id()), "duplicate id {}", action.id());
            let chord = action.default_chord();
            assert!(
                seen_chords.insert(chord),
                "duplicate default chord {chord:?} on {action:?}"
            );
        }
        assert_eq!(ShortcutAction::from_index(ShortcutAction::COUNT), None);
        assert_eq!(ShortcutAction::from_id("unknown"), None);
    }

    #[test]
    fn key_tokens_and_display_labels_round_trip() -> Result<(), Box<dyn std::error::Error>> {
        let chord = KeyChord::primary_shift(KeyCode::Char('o'));
        assert_eq!(chord.display_label(false), "Ctrl+Shift+O");
        assert_eq!(chord.display_label(true), "⇧⌘O");

        let arrow = KeyChord::plain(KeyCode::Left);
        assert_eq!(arrow.display_label(false), "←");
        assert_eq!(arrow.display_label(true), "←");

        assert_eq!(KeyCode::from_printable_char('A'), Some(KeyCode::Char('a')));
        assert_eq!(KeyCode::from_printable_char('{'), Some(KeyCode::Char('[')));
        assert_eq!(KeyCode::from_printable_char('|'), Some(KeyCode::Char('\\')));
        assert_eq!(KeyCode::from_printable_char(' '), None);

        let mut file = ShortcutsFile::default();
        file.overrides.insert(ShortcutAction::Export, Some(chord));
        file.overrides.insert(ShortcutAction::ToggleClipping, None);
        assert_eq!(file.schema_version, SHORTCUTS_SCHEMA_VERSION);
        assert_eq!(file.overrides.len(), 2);
        for code in [
            KeyCode::Char('a'),
            KeyCode::Char('\\'),
            KeyCode::Space,
            KeyCode::Tab,
            KeyCode::Left,
            KeyCode::F12,
        ] {
            assert_eq!(KeyCode::from_token(&code.to_token()), Some(code));
        }
        Ok(())
    }
}
