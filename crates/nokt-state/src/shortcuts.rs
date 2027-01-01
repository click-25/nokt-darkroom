//! Customizable keyboard shortcut resolution, conflict handling, and atomic persistence (L4).
//!
//! Platform path convention (aligned with `ai.json`):
//! - Windows: `%APPDATA%/Nokt/shortcuts.json`
//! - macOS: `~/Library/Application Support/Nokt/shortcuts.json`
//! - Other: `$XDG_CONFIG_HOME/Nokt/shortcuts.json` or `~/.config/Nokt/shortcuts.json`

use std::io::Write;
use std::path::{Path, PathBuf};

use nokt_types::{
    KeyChord, KeyCode, SHORTCUTS_SCHEMA_VERSION, ShortcutAction, ShortcutCategory, ShortcutsFile,
};

use crate::{AppState, StateError};

/// Maximum accepted `shortcuts.json` file size (256 KiB).
pub const MAX_SHORTCUTS_BYTES: u64 = 256 * 1024;

/// Active shortcut table mapping each [`ShortcutAction`] to an optional [`KeyChord`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutBindings {
    slots: [Option<KeyChord>; ShortcutAction::COUNT],
}

impl Default for ShortcutBindings {
    fn default() -> Self {
        let mut slots = [None; ShortcutAction::COUNT];
        for action in ShortcutAction::ALL {
            slots[action.index()] = Some(action.default_chord());
        }
        Self { slots }
    }
}

impl ShortcutBindings {
    /// Applies persisted overrides on top of defaults while enforcing one-chord-one-action.
    #[must_use]
    pub fn from_file(file: &ShortcutsFile) -> Self {
        let mut bindings = Self::default();
        for (&action, &override_chord) in &file.overrides {
            match override_chord {
                Some(chord) => {
                    let _ = bindings.rebind(action, chord);
                }
                None => {
                    bindings.slots[action.index()] = None;
                }
            }
        }
        bindings
    }

    /// Exports only entries that differ from built-in defaults for forward-compatible storage.
    #[must_use]
    pub fn to_file(&self) -> ShortcutsFile {
        let mut file = ShortcutsFile::default();
        for action in ShortcutAction::ALL {
            let current = self.slots[action.index()];
            if current != Some(action.default_chord()) {
                file.overrides.insert(action, current);
            }
        }
        file
    }

    /// Returns the currently bound chord for `action`, or `None` if unbound.
    #[must_use]
    pub const fn get(&self, action: ShortcutAction) -> Option<KeyChord> {
        self.slots[action.index()]
    }

    /// Formats the active binding for display (`""` when unbound).
    #[must_use]
    pub fn display_label(&self, action: ShortcutAction, mac_style: bool) -> String {
        self.get(action)
            .map(|chord| chord.display_label(mac_style))
            .unwrap_or_default()
    }

    /// Returns `true` when `action` differs from its built-in default.
    #[must_use]
    pub fn is_customized(&self, action: ShortcutAction) -> bool {
        self.get(action) != Some(action.default_chord())
    }

    /// Returns `true` when any action differs from its built-in default.
    #[must_use]
    pub fn has_any_custom(&self) -> bool {
        ShortcutAction::ALL
            .into_iter()
            .any(|action| self.is_customized(action))
    }

    /// Resolves a pressed key chord to the bound action.
    ///
    /// Preserves `Primary+Y` as a secondary Redo alias when `Primary+Y` is not bound elsewhere
    /// and `Redo` still uses its default chord (`Primary+Shift+Z`).
    #[must_use]
    pub fn resolve(&self, chord: KeyChord) -> Option<ShortcutAction> {
        for action in ShortcutAction::ALL {
            if self.slots[action.index()] == Some(chord) {
                return Some(action);
            }
        }
        if chord == KeyChord::primary(KeyCode::Char('y'))
            && self.get(ShortcutAction::Redo) == Some(ShortcutAction::Redo.default_chord())
        {
            return Some(ShortcutAction::Redo);
        }
        None
    }

    /// Rebinds `action` to `chord`, clearing any conflicting action and returning it if displaced.
    pub fn rebind(&mut self, action: ShortcutAction, chord: KeyChord) -> Option<ShortcutAction> {
        let mut displaced = None;
        for other in ShortcutAction::ALL {
            if other != action && self.slots[other.index()] == Some(chord) {
                self.slots[other.index()] = None;
                displaced = Some(other);
            }
        }
        self.slots[action.index()] = Some(chord);
        displaced
    }

    /// Unbinds `action`. Returns `true` if a binding was removed.
    pub fn clear(&mut self, action: ShortcutAction) -> bool {
        self.slots[action.index()].take().is_some()
    }

    /// Restores `action` to its default chord, clearing any other action currently occupying it.
    pub fn reset_action(&mut self, action: ShortcutAction) -> Option<ShortcutAction> {
        self.rebind(action, action.default_chord())
    }

    /// Restores every action to its built-in default. Returns `true` if anything changed.
    pub fn reset_all(&mut self) -> bool {
        let defaults = Self::default();
        if *self == defaults {
            return false;
        }
        *self = defaults;
        true
    }
}

/// Localized display label for a shortcut category.
#[must_use]
pub const fn shortcut_category_label(category: ShortcutCategory, zh: bool) -> &'static str {
    match (category, zh) {
        (ShortcutCategory::File, true) => "文件与导出",
        (ShortcutCategory::File, false) => "File & Export",
        (ShortcutCategory::Edit, true) => "编辑与调色",
        (ShortcutCategory::Edit, false) => "Edit & Grading",
        (ShortcutCategory::View, true) => "视图与对比",
        (ShortcutCategory::View, false) => "View & Compare",
        (ShortcutCategory::Tools, true) => "工具与蒙版",
        (ShortcutCategory::Tools, false) => "Tools & Masks",
        (ShortcutCategory::Library, true) => "图库与评星",
        (ShortcutCategory::Library, false) => "Library & Rating",
    }
}

/// Localized human-readable label for a shortcut action (used in Settings & notices).
#[must_use]
pub const fn shortcut_action_label(action: ShortcutAction, zh: bool) -> &'static str {
    match (action, zh) {
        (ShortcutAction::OpenFile, true) => "打开照片",
        (ShortcutAction::OpenFile, false) => "Open Photo",
        (ShortcutAction::OpenFolder, true) => "打开文件夹",
        (ShortcutAction::OpenFolder, false) => "Open Folder",
        (ShortcutAction::SaveSidecar, true) => "保存侧车",
        (ShortcutAction::SaveSidecar, false) => "Save Sidecar",
        (ShortcutAction::Export, true) => "导出照片",
        (ShortcutAction::Export, false) => "Export Photo",
        (ShortcutAction::OpenSettings, true) => "打开设置",
        (ShortcutAction::OpenSettings, false) => "Open Settings",
        (ShortcutAction::Undo, true) => "撤销",
        (ShortcutAction::Redo, true) => "重做",
        (ShortcutAction::ResetAll, true) => "重置全部调色",
        (ShortcutAction::CopyGrade, true) => "复制全局调色",
        (ShortcutAction::PasteGrade, true) => "粘贴全局调色",
        (ShortcutAction::Undo, false) => "Undo",
        (ShortcutAction::Redo, false) => "Redo",
        (ShortcutAction::ResetAll, false) => "Reset All Edits",
        (ShortcutAction::CopyGrade, false) => "Copy Global Grade",
        (ShortcutAction::PasteGrade, false) => "Paste Global Grade",
        (ShortcutAction::ToggleLibrary, true) => "切换图库 / 暗房",
        (ShortcutAction::PrevPhoto, true) => "上一张照片",
        (ShortcutAction::NextPhoto, true) => "下一张照片",
        (ShortcutAction::ToggleBefore, true) => "原图 / 修后对比",
        (ShortcutAction::ToggleSplit, true) => "分屏对比",
        (ShortcutAction::ToggleActualZoom, true) => "切换适合 / 1:1 原图",
        (ShortcutAction::ToggleFocusView, true) => "专注模式",
        (ShortcutAction::ToggleFilmstrip, true) => "显示 / 隐藏胶片条",
        (ShortcutAction::ToggleInspector, true) => "显示 / 隐藏调节面板",
        (ShortcutAction::ToggleClipping, true) => "高光 / 暗部溢出提示",
        (ShortcutAction::ToggleLibrary, false) => "Toggle Library / Develop",
        (ShortcutAction::PrevPhoto, false) => "Previous Photo",
        (ShortcutAction::NextPhoto, false) => "Next Photo",
        (ShortcutAction::ToggleBefore, false) => "Before / After Toggle",
        (ShortcutAction::ToggleSplit, false) => "Split Compare",
        (ShortcutAction::ToggleActualZoom, false) => "Toggle Fit / 1:1 Zoom",
        (ShortcutAction::ToggleFocusView, false) => "Focus View",
        (ShortcutAction::ToggleFilmstrip, false) => "Toggle Filmstrip",
        (ShortcutAction::ToggleInspector, false) => "Toggle Inspector",
        (ShortcutAction::ToggleClipping, false) => "Clipping Warnings",
        (ShortcutAction::ToggleCrop, true) => "裁剪与几何校正",
        (ShortcutAction::ToggleWbDropper, true) => "白平衡吸管",
        (ShortcutAction::OpenMasks, true) => "打开蒙版面板",
        (ShortcutAction::ToggleMaskOverlay, true) => "蒙版红罩叠加显示",
        (ShortcutAction::BrushSizeDecrease, true) => "减小画笔半径",
        (ShortcutAction::BrushSizeIncrease, true) => "增大画笔半径",
        (ShortcutAction::ToggleCrop, false) => "Crop & Geometry",
        (ShortcutAction::ToggleWbDropper, false) => "White Balance Picker",
        (ShortcutAction::OpenMasks, false) => "Open Masks Panel",
        (ShortcutAction::ToggleMaskOverlay, false) => "Toggle Mask Overlay",
        (ShortcutAction::BrushSizeDecrease, false) => "Decrease Brush Radius",
        (ShortcutAction::BrushSizeIncrease, false) => "Increase Brush Radius",
        (ShortcutAction::RateClear, true) => "清除星级",
        (ShortcutAction::Rate1, true) => "评定 1 星",
        (ShortcutAction::Rate2, true) => "评定 2 星",
        (ShortcutAction::Rate3, true) => "评定 3 星",
        (ShortcutAction::Rate4, true) => "评定 4 星",
        (ShortcutAction::Rate5, true) => "评定 5 星",
        (ShortcutAction::ToggleFavorite, true) => "收藏 / 取消收藏",
        (ShortcutAction::ToggleRejected, true) => "标记 / 取消废片",
        (ShortcutAction::RateClear, false) => "Clear Rating",
        (ShortcutAction::Rate1, false) => "Rate 1 Star",
        (ShortcutAction::Rate2, false) => "Rate 2 Stars",
        (ShortcutAction::Rate3, false) => "Rate 3 Stars",
        (ShortcutAction::Rate4, false) => "Rate 4 Stars",
        (ShortcutAction::Rate5, false) => "Rate 5 Stars",
        (ShortcutAction::ToggleFavorite, false) => "Toggle Favorite",
        (ShortcutAction::ToggleRejected, false) => "Toggle Rejected",
    }
}

/// Platform configuration directory (`%APPDATA%/Nokt` or `~/Library/Application Support/Nokt`).
#[must_use]
pub fn default_config_dir() -> PathBuf {
    if cfg!(target_os = "windows")
        && let Some(appdata) = std::env::var_os("APPDATA")
    {
        return PathBuf::from(appdata).join("Nokt");
    }
    if cfg!(target_os = "macos")
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("Nokt");
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(xdg).join("Nokt");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".config").join("Nokt");
    }
    PathBuf::from(".nokt")
}

/// Default `shortcuts.json` path following platform conventions.
#[must_use]
pub fn default_shortcuts_path() -> PathBuf {
    default_config_dir().join("shortcuts.json")
}

/// Atomic file store for user shortcut overrides; call only from background threads.
#[derive(Debug, Clone)]
pub struct ShortcutStore {
    path: PathBuf,
}

impl ShortcutStore {
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    #[must_use]
    pub fn default_store() -> Self {
        Self::new(default_shortcuts_path())
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Loads `shortcuts.json`; a missing file cleanly returns built-in defaults.
    pub fn load(&self) -> Result<ShortcutBindings, StateError> {
        let meta = match std::fs::metadata(&self.path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(ShortcutBindings::default());
            }
            Err(err) => return Err(err.into()),
        };
        if meta.len() > MAX_SHORTCUTS_BYTES {
            return Err(std::io::Error::other("shortcuts.json exceeds size limit").into());
        }
        let bytes = std::fs::read(&self.path)?;
        if bytes.len() as u64 > MAX_SHORTCUTS_BYTES {
            return Err(std::io::Error::other("shortcuts.json exceeds size limit").into());
        }
        let file: ShortcutsFile = serde_json::from_slice(&bytes).map_err(std::io::Error::other)?;
        if file.schema_version != SHORTCUTS_SCHEMA_VERSION {
            return Err(std::io::Error::other(format!(
                "unsupported shortcuts schema_version {} (expected {SHORTCUTS_SCHEMA_VERSION})",
                file.schema_version
            ))
            .into());
        }
        Ok(ShortcutBindings::from_file(&file))
    }

    /// Atomically persists `shortcuts.json`: same-directory temp -> `sync_all()` -> rename.
    pub fn save(&self, bindings: &ShortcutBindings) -> Result<(), StateError> {
        let parent = self
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(parent)?;
        let payload =
            serde_json::to_vec_pretty(&bindings.to_file()).map_err(std::io::Error::other)?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        temp.write_all(&payload)?;
        temp.as_file().sync_all()?;
        temp.persist(&self.path).map_err(|err| err.error)?;
        Ok(())
    }
}

impl AppState {
    /// Returns the active keyboard shortcut table.
    #[must_use]
    pub const fn shortcuts(&self) -> &ShortcutBindings {
        &self.shortcuts
    }

    /// Replaces the in-memory shortcut table (e.g. after background load completes).
    pub fn set_shortcuts(&mut self, bindings: ShortcutBindings) {
        self.shortcuts = bindings;
    }

    /// Rebinds `action` to `chord`, returning any displaced conflicting action.
    pub fn rebind_shortcut(
        &mut self,
        action: ShortcutAction,
        chord: KeyChord,
    ) -> Option<ShortcutAction> {
        self.shortcuts.rebind(action, chord)
    }

    /// Unbinds `action`.
    pub fn clear_shortcut(&mut self, action: ShortcutAction) -> bool {
        self.shortcuts.clear(action)
    }

    /// Restores `action` to its default chord, returning any displaced conflicting action.
    pub fn reset_shortcut(&mut self, action: ShortcutAction) -> Option<ShortcutAction> {
        self.shortcuts.reset_action(action)
    }

    /// Restores all shortcuts to defaults.
    pub fn reset_all_shortcuts(&mut self) -> bool {
        self.shortcuts.reset_all()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebind_displaces_conflicts_and_persists_only_deltas()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut bindings = ShortcutBindings::default();
        assert!(!bindings.has_any_custom());
        assert_eq!(bindings.to_file().overrides.len(), 0);

        // Secondary Redo alias works while Ctrl+Y is unbound and Redo is default.
        assert_eq!(
            bindings.resolve(KeyChord::primary(KeyCode::Char('y'))),
            Some(ShortcutAction::Redo)
        );

        // Rebinding Export to Ctrl+S displaces SaveSidecar.
        let displaced = bindings.rebind(
            ShortcutAction::Export,
            KeyChord::primary(KeyCode::Char('s')),
        );
        assert_eq!(displaced, Some(ShortcutAction::SaveSidecar));
        assert_eq!(bindings.get(ShortcutAction::SaveSidecar), None);
        assert_eq!(
            bindings.resolve(KeyChord::primary(KeyCode::Char('s'))),
            Some(ShortcutAction::Export)
        );
        assert!(bindings.has_any_custom());

        // Atomic store round-trip preserves both custom binding and explicit unbinding.
        let dir = tempfile::tempdir()?;
        let store = ShortcutStore::new(dir.path().join("cfg").join("shortcuts.json"));
        assert_eq!(store.load()?, ShortcutBindings::default());
        store.save(&bindings)?;
        let loaded = store.load()?;
        assert_eq!(loaded, bindings);
        assert_eq!(loaded.get(ShortcutAction::SaveSidecar), None);

        // Resetting SaveSidecar reclaims Ctrl+S from Export.
        let displaced_back = bindings.reset_action(ShortcutAction::SaveSidecar);
        assert_eq!(displaced_back, Some(ShortcutAction::Export));
        assert!(bindings.reset_all());
        assert!(!bindings.has_any_custom());
        Ok(())
    }

    #[test]
    fn explicit_ctrl_y_binding_overrides_redo_fallback() {
        let mut bindings = ShortcutBindings::default();
        let ctrl_y = KeyChord::primary(KeyCode::Char('y'));
        assert_eq!(bindings.rebind(ShortcutAction::ToggleSplit, ctrl_y), None);
        assert_eq!(bindings.resolve(ctrl_y), Some(ShortcutAction::ToggleSplit));
    }

    #[test]
    fn all_actions_have_non_empty_bilingual_labels() {
        for action in ShortcutAction::ALL {
            assert!(!shortcut_action_label(action, true).is_empty());
            assert!(!shortcut_action_label(action, false).is_empty());
            assert!(!shortcut_category_label(action.category(), true).is_empty());
            assert!(!shortcut_category_label(action.category(), false).is_empty());
        }
    }

    #[test]
    fn copy_paste_grade_and_brush_radius_nudge_are_undoable() {
        let mut state = AppState::default();
        assert!(!state.has_copied_grade());
        assert!(!state.paste_grade());

        state.set_exposure_live(1.25);
        state.set_contrast_live(22.0);
        state.commit_live_edit();
        assert!(state.copy_grade());
        assert!(state.has_copied_grade());

        state.reset_edits();
        assert!(state.live_params().exposure.abs() < 1e-5);
        assert!(state.paste_grade());
        assert!((state.live_params().exposure - 1.25).abs() < 1e-5);
        assert!((state.live_params().contrast - 22.0).abs() < 1e-5);
        assert!(state.undo().is_some());
        assert!(state.live_params().exposure.abs() < 1e-5);

        assert!(!state.nudge_active_brush_radius(true));
        state.add_mask(nokt_types::MaskKind::Brush);
        let initial = state.active_mask().map(|m| m.radius_x).unwrap_or(0.0);
        assert!(state.nudge_active_brush_radius(true));
        let larger = state.active_mask().map(|m| m.radius_x).unwrap_or(0.0);
        assert!(larger > initial);
        assert!(state.nudge_active_brush_radius(false));
        let smaller = state.active_mask().map(|m| m.radius_x).unwrap_or(0.0);
        assert!(smaller < larger);
    }
}
