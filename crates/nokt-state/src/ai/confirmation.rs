//! Bind delayed UI decisions to the outbound plan that will actually be dispatched.
use super::{
    AiActionError, AiSendConfirmation, plan::SendPlan, session::SessionKey,
    settings_api::validate_runtime_fields,
};
use crate::AppState;

impl AiSendConfirmation {
    pub fn target_host(&self) -> &str {
        &self.host
    }
    pub fn long_edge(&self) -> u32 {
        self.edge
    }
}

impl AppState {
    /// Capture the current destination and image before displaying a confirmation.
    pub fn ai_send_confirmation(&self, remote: bool) -> Option<super::AiSendConfirmation> {
        let profile = self.ai_active_profile()?;
        let key = SessionKey {
            photo_id: self.active_entry()?.id,
            profile_id: profile.id.clone(),
            profile_revision: profile.revision,
            model_id: Self::ai_active_model(&profile)?,
        };
        let endpoint = validate_runtime_fields(
            profile.protocol,
            &profile.base_url,
            profile.endpoint_mode,
            &profile.route,
            profile.auth,
            &profile.custom_header_name,
        )
        .ok()?;
        let settings = self.ai.settings_snapshot.as_ref()?.global.clone();
        let caps = self.ai_effective_capabilities(&profile, &key.model_id);
        let edge = profile
            .model(&key.model_id)
            .and_then(|m| m.max_image_long_edge)
            .or(caps.image_max_edge)
            .unwrap_or(settings.snapshot_long_edge)
            .clamp(128, 2048);
        Some(super::AiSendConfirmation {
            workspace: self.ai.workspace_generation,
            source: self.ai.source_revision(key.photo_id),
            edit: self.ai.edit_revision(key.photo_id),
            proposal: self
                .ai
                .sessions
                .get(&key)
                .map_or(0, |s| s.proposal_revision),
            host: endpoint.host,
            endpoint: endpoint.normalized,
            key,
            settings,
            edge,
            remote,
            reference_revision: self.ai.reference_revision,
        })
    }

    pub(super) fn check_ai_confirmation(
        &self,
        c: &AiSendConfirmation,
        plan: &SendPlan,
    ) -> Result<(), AiActionError> {
        let id = plan.session_key.photo_id;
        if c.reference_revision != self.ai.reference_revision
            || c.key != plan.session_key
            || c.workspace != self.ai.workspace_generation
            || c.source != self.ai.source_revision(id)
            || c.edit != self.ai.edit_revision(id)
            || c.proposal
                != self
                    .ai
                    .sessions
                    .get(&plan.session_key)
                    .map_or(0, |s| s.proposal_revision)
            || c.endpoint != plan.endpoint.normalized
            || c.edge != plan.long_edge
            || self
                .ai
                .settings_snapshot
                .as_ref()
                .is_none_or(|s| s.global != c.settings)
        {
            return Err(AiActionError::InvalidArgument(
                if self.locale == nokt_types::UiLocale::ZhCn {
                    "照片或发送设置已变更，请重新发送".into()
                } else {
                    "Photo or destination changed. Please send again.".into()
                },
            ));
        }
        Ok(())
    }
}
