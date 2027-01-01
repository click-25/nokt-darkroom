//! L4 AI settings API (all disk/keyring work routed to the background settings worker).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use nokt_ai::config::{
    AiGlobalSettings, AiModelCapabilities, AiModelConfig, AiProfile, AiProfileDraft,
    SecretInputChange,
};
use nokt_ai::endpoint::{EndpointInfo, normalized_profile_base, validate_route_fields};
use nokt_ai::error::AiError;

use crate::AppState;
use crate::ai::queues::SettingsQueue;
use crate::ai::settings_util::{effective_capabilities, localize_ai_error};
use crate::ai::settings_worker::{SettingsJob, SettingsJobKind};
use crate::ai::types::{AiSecretState, AiSendBlocker, AiSettingsSnapshot, AiTestKind};
use crate::decode_queue::CancellationToken;

/// Validates non-secret runtime fields of a profile view or profile and returns endpoint info.
pub(crate) fn validate_runtime_fields(
    protocol: nokt_ai::config::AiProtocol,
    base_url: &str,
    endpoint_mode: nokt_ai::config::AiEndpointMode,
    route: &nokt_ai::config::AiRouteOptions,
    auth: nokt_ai::config::AiAuthKind,
    custom_header_name: &str,
) -> Result<EndpointInfo, AiError> {
    validate_route_fields(protocol, route)?;
    if auth == nokt_ai::config::AiAuthKind::CustomHeader
        && !nokt_ai::config::is_safe_custom_header_name(custom_header_name.trim())
    {
        return Err(AiError::Config(
            "custom authentication header name is empty or restricted".into(),
        ));
    }
    let (info, _) = normalized_profile_base(base_url, protocol, endpoint_mode)?;
    Ok(info)
}

impl AppState {
    fn ensure_settings_queue(&mut self) -> &SettingsQueue {
        self.ai
            .settings_queue
            .get_or_insert_with(SettingsQueue::new)
    }

    fn current_settings_epoch(&self) -> u64 {
        self.ai.ctx.settings_epoch.load(Ordering::SeqCst)
    }

    fn submit_settings_job(&mut self, kind: SettingsJobKind, cancellable: bool) {
        let epoch = if cancellable {
            self.current_settings_epoch()
        } else {
            0
        };
        let token = if cancellable {
            let token = CancellationToken::new();
            self.ai.settings_tokens.push(token.clone());
            token
        } else {
            CancellationToken::new()
        };
        let job = Arc::new(SettingsJob {
            kind,
            epoch,
            zh: self.locale == nokt_types::UiLocale::ZhCn,
            ctx: Arc::clone(&self.ai.ctx),
            token,
        });
        self.ensure_settings_queue().submit(job);
    }

    /// Lazily loads `ai.json` and credential states on the settings worker.
    pub fn load_ai_settings_async(&mut self) {
        if self.ai.settings_loaded || self.ai.load_in_flight {
            return;
        }
        self.ai.load_in_flight = true;
        self.submit_settings_job(SettingsJobKind::Load, false);
    }

    /// Returns the last loaded/saved settings snapshot (never performs I/O or keyring access).
    #[must_use]
    pub fn ai_settings_snapshot(&self) -> Option<&AiSettingsSnapshot> {
        self.ai.settings_snapshot.as_ref()
    }

    /// Saves or creates a profile; credential mutation runs in the background queue.
    pub fn save_ai_profile_async(
        &mut self,
        draft: AiProfileDraft,
        secret_change: SecretInputChange,
    ) -> u64 {
        let task_id = self.ai.next_task_id();
        self.submit_settings_job(
            SettingsJobKind::SaveProfile {
                task_id,
                draft: Box::new(draft),
                secret_change: Box::new(secret_change),
            },
            true,
        );
        task_id
    }

    /// Duplicates a profile without copying any credential material.
    pub fn duplicate_ai_profile_without_secret_async(&mut self, profile_id: &str) -> u64 {
        let task_id = self.ai.next_task_id();
        self.submit_settings_job(
            SettingsJobKind::DuplicateProfile {
                task_id,
                profile_id: profile_id.to_owned(),
            },
            true,
        );
        task_id
    }

    /// Deletes a profile and its bound credential in the background.
    pub fn delete_ai_profile_async(&mut self, profile_id: &str) -> u64 {
        let task_id = self.ai.next_task_id();
        self.submit_settings_job(
            SettingsJobKind::DeleteProfile {
                profile_id: profile_id.to_owned(),
            },
            true,
        );
        task_id
    }

    /// Persists global AI settings in the background.
    pub fn save_ai_global_settings_async(&mut self, settings: AiGlobalSettings) -> u64 {
        let task_id = self.ai.next_task_id();
        self.submit_settings_job(SettingsJobKind::SaveGlobal { settings }, true);
        task_id
    }

    /// Refreshes a profile's model list in the background without replacing the current model.
    pub fn refresh_ai_models_async(&mut self, profile_id: &str) -> u64 {
        let task_id = self.ai.next_task_id();
        self.submit_settings_job(
            SettingsJobKind::RefreshModels {
                task_id,
                profile_id: profile_id.to_owned(),
            },
            true,
        );
        task_id
    }

    /// Runs one independent capability test in the background.
    pub fn run_ai_test_async(
        &mut self,
        profile_id: &str,
        model_id: Option<&str>,
        kind: AiTestKind,
    ) -> u64 {
        let task_id = self.ai.next_task_id();
        self.submit_settings_job(
            SettingsJobKind::Test {
                task_id,
                profile_id: profile_id.to_owned(),
                model_id: model_id.map(str::to_owned),
                kind,
            },
            true,
        );
        task_id
    }

    /// Invalidates all in-flight settings tasks so late results are filtered out.
    pub fn cancel_ai_settings_tasks(&mut self) {
        self.ai.ctx.settings_epoch.fetch_add(1, Ordering::SeqCst);
        for token in self.ai.settings_tokens.drain(..) {
            token.cancel();
        }
    }

    fn submit_persist_selection(&mut self) {
        if self.ai.settings_snapshot.is_none() {
            return;
        }
        self.submit_settings_job(SettingsJobKind::PersistSelection, false);
    }

    fn patch_snapshot_selection(&mut self) {
        let Ok(file) = self.ai.ctx.shared_file.lock().map(|g| g.clone()) else {
            return;
        };
        if let Some(snapshot) = self.ai.settings_snapshot.as_mut() {
            snapshot.active_profile_id = file.active_profile_id.clone();
            for view in &mut snapshot.profiles {
                if let Some(profile) = file.profile(&view.id) {
                    view.models = profile.models.clone();
                    view.last_model_id = profile.last_model_id.clone();
                    view.selected_model_id = profile.last_model_id.clone();
                    view.is_active = file.active_profile_id.as_deref() == Some(view.id.as_str());
                }
            }
        }
    }

    pub(crate) fn cancel_inflight_for_config_switch(&mut self) {
        if let Some(active) = self.ai.active_request.take() {
            active.token.cancel();
            self.ai.settle_cancelled_session(
                &active.session_key,
                crate::ai::types::AiRequestPhase::Idle,
            );
        }
        if let Some(pending) = self.ai.pending_request.take() {
            self.ai.settle_cancelled_session(
                &pending.session_key,
                crate::ai::types::AiRequestPhase::Idle,
            );
        }
        if let Some(pending) = self.ai.pending_local_grade.take() {
            self.ai.settle_cancelled_session(
                &pending.session_key,
                crate::ai::types::AiRequestPhase::Idle,
            );
        }
    }

    /// Switches the active profile, restoring its last selected model and invalidating old requests.
    pub fn select_active_ai_profile(&mut self, profile_id: &str) {
        if self.ai.settings_snapshot.is_none() {
            return;
        }
        let exists = {
            let Ok(mut file) = self.ai.ctx.shared_file.lock() else {
                return;
            };
            let model = file.profile(profile_id).map(|profile| {
                profile
                    .last_model_id
                    .clone()
                    .filter(|m| !m.trim().is_empty())
                    .or_else(|| profile.models.first().map(|m| m.id.clone()))
            });
            let Some(model) = model else {
                return;
            };
            file.active_profile_id = Some(profile_id.to_owned());
            if let Some(profile) = file.profile_mut(profile_id) {
                profile.last_model_id = model;
            }
            true
        };
        if !exists {
            return;
        }
        self.cancel_inflight_for_config_switch();
        self.patch_snapshot_selection();
        self.submit_persist_selection();
    }

    /// Selects a model (hand-filled IDs are appended with unknown capabilities) and invalidates old requests.
    pub fn select_active_ai_model(&mut self, model_id: &str) {
        if self.ai.settings_snapshot.is_none() {
            return;
        }
        let model_id = model_id.trim();
        if model_id.is_empty() {
            return;
        }
        let updated = {
            let Ok(mut file) = self.ai.ctx.shared_file.lock() else {
                return;
            };
            let Some(active_id) = file.active_profile_id.clone() else {
                return;
            };
            let Some(profile) = file.profile_mut(&active_id) else {
                return;
            };
            if !profile.models.iter().any(|m| m.id == model_id) {
                profile
                    .models
                    .push(AiModelConfig::new(model_id, AiModelCapabilities::unknown()));
            }
            profile.last_model_id = Some(model_id.to_owned());
            true
        };
        if !updated {
            return;
        }
        self.cancel_inflight_for_config_switch();
        self.patch_snapshot_selection();
        self.submit_persist_selection();
    }

    /// Returns the active profile (from in-memory shared settings state).
    #[must_use]
    pub(crate) fn ai_active_profile(&self) -> Option<AiProfile> {
        self.ai.settings_snapshot.as_ref()?;
        let guard = self.ai.ctx.shared_file.lock().ok()?;
        let id = guard.active_profile_id.as_deref()?;
        guard.profile(id).cloned()
    }

    /// Effective capabilities (cached observations override configured states).
    #[must_use]
    pub(crate) fn ai_effective_capabilities(
        &self,
        profile: &AiProfile,
        model_id: &str,
    ) -> AiModelCapabilities {
        match self.ai.ctx.capabilities.lock() {
            Ok(cache) => effective_capabilities(profile, model_id, &cache),
            Err(_) => profile
                .model(model_id)
                .map(|m| m.capabilities.clone())
                .unwrap_or_default(),
        }
    }

    /// Returns the active profile's currently selected model ID.
    #[must_use]
    pub(crate) fn ai_active_model(profile: &AiProfile) -> Option<String> {
        profile
            .last_model_id
            .clone()
            .filter(|m| !m.trim().is_empty())
    }

    /// Computes the structural send blocker without doing any I/O.
    #[must_use]
    pub(crate) fn ai_send_blocker(&self) -> Option<AiSendBlocker> {
        if self.active_entry().is_none() {
            return Some(AiSendBlocker::NoPhoto);
        }
        let Some(snapshot) = self.ai.settings_snapshot.as_ref() else {
            return Some(AiSendBlocker::NotConfigured);
        };
        let Some(view) = snapshot.active_profile() else {
            return Some(AiSendBlocker::NoProfile);
        };
        if view
            .selected_model_id
            .as_deref()
            .is_none_or(|m| m.trim().is_empty())
        {
            return Some(AiSendBlocker::NoModel);
        }
        if view.auth.requires_secret()
            && matches!(
                view.secret_state,
                AiSecretState::None | AiSecretState::MissingEnvironment(_)
            )
        {
            return Some(AiSendBlocker::MissingSecret);
        }
        if let Err(err) = validate_runtime_fields(
            view.protocol,
            &view.base_url,
            view.endpoint_mode,
            &view.route,
            view.auth,
            &view.custom_header_name,
        ) {
            let zh = self.locale == nokt_types::UiLocale::ZhCn;
            return Some(AiSendBlocker::InvalidEndpoint(localize_ai_error(&err, zh)));
        }
        if self.interactive_gesture_active {
            return Some(AiSendBlocker::InteractiveGestureActive);
        }
        None
    }

    /// Overrides the `ai.json` config path before AI workers start (useful for portable/test runs).
    pub fn set_ai_settings_path(&mut self, path: std::path::PathBuf) {
        if let Some(ctx) = Arc::get_mut(&mut self.ai.ctx) {
            ctx.store = nokt_ai::config::AiSettingsStore::new(path);
        }
    }

    #[cfg(test)]
    pub(crate) fn ai_test_set_store_path(&mut self, path: std::path::PathBuf) {
        if let Some(ctx) = Arc::get_mut(&mut self.ai.ctx) {
            ctx.store = nokt_ai::config::AiSettingsStore::new(path);
        }
    }

    #[cfg(test)]
    pub(crate) fn ai_test_set_transport(
        &mut self,
        transport: Arc<dyn nokt_ai::transport::HttpTransport>,
    ) {
        if let Some(ctx) = Arc::get_mut(&mut self.ai.ctx) {
            ctx.transport = transport;
        }
    }

    #[cfg(test)]
    pub(crate) fn ai_test_use_memory_secrets(&mut self) {
        if let Some(ctx) = Arc::get_mut(&mut self.ai.ctx) {
            ctx.secrets = Arc::new(nokt_ai::secrets::SecretsManager::new_memory());
        }
    }
}
