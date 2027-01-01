//! Built-in & user directory grading preset library and non-destructive preset strength blending.

mod builtins;
mod store;
#[cfg(test)]
mod tests;

pub use builtins::builtin_grading_presets;
pub use store::{MAX_PRESET_FILE_BYTES, MAX_USER_PRESETS, PresetStore, default_presets_dir};

use nokt_color::blend::blend_preset_params;
use nokt_types::{
    EditParams, GradingPreset, PhotoId, SyncGroups, UiLocale, apply_sync_groups,
    sanitize_preset_name,
};

use crate::AppState;

/// Active preset blending session on the current photo (in-memory only, never persisted).
#[derive(Debug, Clone)]
pub(crate) struct ActivePresetSession {
    pub photo_id: Option<PhotoId>,
    pub preset_id: String,
    pub preset_name: String,
    pub base_params: EditParams,
    pub target_params: EditParams,
    pub strength: f32,
}

pub(super) fn sort_user_presets(presets: &mut [GradingPreset]) {
    presets.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
}

impl AppState {
    /// Returns loaded user presets stored in the user preset library directory.
    #[must_use]
    pub fn user_presets(&self) -> &[GradingPreset] {
        &self.user_presets
    }

    /// Replaces the in-memory user preset list (called after async background directory scan).
    pub fn set_user_presets(&mut self, mut presets: Vec<GradingPreset>) {
        for preset in &mut presets {
            preset.builtin = false;
            preset.name = sanitize_preset_name(&preset.name);
            preset.grade = preset.grade.clone().clamped();
        }
        sort_user_presets(&mut presets);
        self.user_presets = presets;
    }

    /// Inserts or updates a user preset in memory and keeps any active preset label in sync.
    pub fn upsert_user_preset(&mut self, mut preset: GradingPreset) {
        preset.builtin = false;
        preset.name = sanitize_preset_name(&preset.name);
        preset.grade = preset.grade.clone().clamped();
        if let Some(active) = self.active_preset.as_mut()
            && active.preset_id == preset.id
        {
            active.preset_name.clone_from(&preset.name);
        }
        if let Some(slot) = self.user_presets.iter_mut().find(|p| p.id == preset.id) {
            *slot = preset;
        } else {
            self.user_presets.push(preset);
        }
        sort_user_presets(&mut self.user_presets);
    }

    /// Removes a user preset from memory by `id`.
    pub fn remove_user_preset(&mut self, id: &str) -> bool {
        let before = self.user_presets.len();
        self.user_presets.retain(|p| p.id != id);
        if self
            .active_preset
            .as_ref()
            .is_some_and(|session| session.preset_id == id)
        {
            self.active_preset = None;
        }
        self.user_presets.len() != before
    }

    /// Looks up a built-in or user grading preset by `id`.
    #[must_use]
    pub fn find_grading_preset(&self, id: &str) -> Option<GradingPreset> {
        let zh = self.locale == UiLocale::ZhCn;
        builtin_grading_presets(zh)
            .into_iter()
            .find(|p| p.id == id)
            .or_else(|| self.user_presets.iter().find(|p| p.id == id).cloned())
    }

    /// Active preset identifier when a preset intensity session is live on the current photo.
    #[must_use]
    pub fn active_preset_id(&self) -> Option<&str> {
        self.active_preset.as_ref().map(|s| s.preset_id.as_str())
    }

    /// Active preset display name (refreshed for current locale if built-in).
    #[must_use]
    pub fn active_preset_name(&self) -> Option<String> {
        let session = self.active_preset.as_ref()?;
        if session.preset_id.starts_with("builtin_") {
            let zh = self.locale == UiLocale::ZhCn;
            if let Some(builtin) = builtin_grading_presets(zh)
                .into_iter()
                .find(|p| p.id == session.preset_id)
            {
                return Some(builtin.name);
            }
        }
        Some(session.preset_name.clone())
    }

    /// Current preset intensity slider value (`0.0 ..= 100.0`, default `100.0`).
    #[must_use]
    pub fn active_preset_strength_percent(&self) -> f32 {
        self.active_preset
            .as_ref()
            .map_or(100.0, |s| (s.strength * 100.0).clamp(0.0, 100.0))
    }

    /// Applies a built-in or user preset at 100% intensity and arms the preset strength slider.
    ///
    /// Clicking multiple presets back-to-back reuses the original pre-preset baseline so
    /// auditioning presets never stacks grades destructively.
    pub fn apply_grading_preset(&mut self, preset: &GradingPreset) -> bool {
        let photo_id = self.active_entry().map(|e| e.id);
        let base_params = match &self.active_preset {
            Some(session) if session.photo_id == photo_id => session.base_params.clone(),
            _ => self.active_history().current().clone(),
        };
        let target_params =
            apply_sync_groups(&preset.grade, &base_params, SyncGroups::default_grade());
        let changed = self.apply_preset_live_params(target_params.clone(), true);
        self.active_preset = Some(ActivePresetSession {
            photo_id,
            preset_id: preset.id.clone(),
            preset_name: preset.name.clone(),
            base_params,
            target_params,
            strength: 1.0,
        });
        changed
    }

    /// Updates live parameters during preset intensity slider drag (`0.0 ..= 100.0`).
    pub fn preview_preset_strength(&mut self, percent: f32) -> bool {
        let photo_id = self.active_entry().map(|e| e.id);
        let Some(session) = self.active_preset.as_mut() else {
            return false;
        };
        if session.photo_id != photo_id {
            self.active_preset = None;
            return false;
        }
        let strength = if percent.is_finite() {
            (percent / 100.0).clamp(0.0, 1.0)
        } else {
            1.0
        };
        session.strength = strength;
        let blended = blend_preset_params(&session.base_params, &session.target_params, strength);
        self.apply_preset_live_params(blended, false);
        true
    }

    /// Commits the current preset strength drag into Undo/Redo history while keeping the slider live.
    pub fn commit_preset_strength(&mut self) -> bool {
        if self.active_preset.is_none() {
            return false;
        }
        self.commit_live_edit()
    }

    /// Resets the active preset intensity back to 100% and commits to history.
    pub fn reset_preset_strength(&mut self) -> bool {
        if !self.preview_preset_strength(100.0) {
            return false;
        }
        self.commit_live_edit()
    }

    pub(crate) fn clear_active_preset(&mut self) {
        self.active_preset = None;
    }

    fn apply_preset_live_params(&mut self, next: EditParams, commit: bool) -> bool {
        self.live_params = next.clamped();
        self.clamp_active_mask_selection();
        if let Some(photo_id) = self.active_entry().map(|entry| entry.id) {
            self.ai_note_params_changed(photo_id, true);
        }
        if commit {
            self.commit_live_edit()
        } else {
            true
        }
    }
}
