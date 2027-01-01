//! Event polling: applies internal worker events to L4 state and yields L5 UI events.

use std::collections::HashSet;

use nokt_types::PhotoId;

use crate::AppState;
use crate::ai::local_grade::{LOCAL_GRADE_MODEL_ID, LOCAL_GRADE_PROFILE_ID};
use crate::ai::queues::InternalEvent;
use crate::ai::session::SessionKey;
use crate::ai::settings_util::localize_ai_error;
use crate::ai::types::{AiMessageRole, AiPanelMode, AiRequestPhase, AiUiEvent};

type SessionUpdate = (Option<PhotoId>, bool, bool);

fn add_update(
    updates: &mut Vec<SessionUpdate>,
    photo_id: Option<PhotoId>,
    phase: bool,
    preview: bool,
) {
    if let Some(entry) = updates.iter_mut().find(|(id, _, _)| *id == photo_id) {
        entry.1 |= phase;
        entry.2 |= preview;
    } else {
        updates.push((photo_id, phase, preview));
    }
}

impl AppState {
    fn ai_request_context_valid(
        &self,
        context: &crate::ai::prompt_worker::RequestContext,
        key: &SessionKey,
    ) -> bool {
        if context.workspace_generation != self.ai.workspace_generation {
            return false;
        }
        if self.active_entry().map(|entry| entry.id) != Some(context.photo_id) {
            return false;
        }
        if self.ai.edit_revision(context.photo_id) != context.edit_revision
            || self.ai.source_revision(context.photo_id) != context.source_revision
        {
            return false;
        }
        if context.profile_id == LOCAL_GRADE_PROFILE_ID {
            return self.ai.panel_mode == AiPanelMode::LocalGrade
                && context.model_id == LOCAL_GRADE_MODEL_ID
                && key.photo_id == context.photo_id
                && key.profile_id == LOCAL_GRADE_PROFILE_ID
                && key.model_id == LOCAL_GRADE_MODEL_ID;
        }
        let Some(profile) = self.ai_active_profile() else {
            return false;
        };
        let Some(model_id) = Self::ai_active_model(&profile) else {
            return false;
        };
        profile.id == context.profile_id
            && profile.revision == context.profile_revision
            && model_id == context.model_id
            && key.photo_id == context.photo_id
            && key.profile_id == context.profile_id
            && key.profile_revision == context.profile_revision
            && key.model_id == context.model_id
    }

    fn reconcile_ai_after_settings_change(&mut self, updates: &mut Vec<SessionUpdate>) {
        let Ok(file) = self.ai.ctx.shared_file.lock().map(|guard| guard.clone()) else {
            return;
        };
        let known: HashSet<String> = file.profiles.iter().map(|p| p.id.clone()).collect();
        for key in self.ai.sessions.keys() {
            if key.profile_id != LOCAL_GRADE_PROFILE_ID && !known.contains(&key.profile_id) {
                let _ = self.ai.sessions.remove(&key);
            }
        }
        let active = file
            .active_profile_id
            .as_deref()
            .and_then(|id| file.profile(id));
        let active_id = active.map(|p| p.id.clone());
        let active_revision = active.map(|p| p.revision);
        let active_model = active
            .and_then(|p| p.last_model_id.clone())
            .filter(|m| !m.trim().is_empty());

        let active_mismatch = self.ai.active_request.as_ref().is_some_and(|active| {
            active.context.profile_id != LOCAL_GRADE_PROFILE_ID
                && (Some(active.context.profile_id.clone()) != active_id
                    || Some(active.context.profile_revision) != active_revision
                    || Some(active.context.model_id.clone()) != active_model)
        });
        if active_mismatch && let Some(active) = self.ai.active_request.take() {
            active.token.cancel();
            self.ai
                .settle_cancelled_session(&active.session_key, AiRequestPhase::Idle);
            add_update(updates, Some(active.context.photo_id), true, false);
        }
        let pending_mismatch = self.ai.pending_request.as_ref().is_some_and(|pending| {
            Some(pending.profile_id.clone()) != active_id
                || Some(pending.profile_revision) != active_revision
                || Some(pending.model_id.clone()) != active_model
        });
        if pending_mismatch && let Some(pending) = self.ai.pending_request.take() {
            self.ai
                .settle_cancelled_session(&pending.session_key, AiRequestPhase::Idle);
            add_update(updates, Some(pending.photo_id), true, false);
        }
    }

    /// Consumes all queued AI worker events; call from the UI event loop alongside decode polling.
    pub fn poll_ai_events(&mut self) -> Vec<AiUiEvent> {
        let internal = self.ai.ctx.sink.drain();
        let mut events = Vec::new();
        let mut updates: Vec<SessionUpdate> = Vec::new();
        let zh = self.locale == nokt_types::UiLocale::ZhCn;
        for event in internal {
            match event {
                InternalEvent::LocalModelsUpdated {
                    snapshot,
                    status,
                    is_error,
                } => {
                    let bundle = snapshot.grade_status();
                    if !bundle.ready {
                        self.ai.panel_mode = AiPanelMode::Assistant;
                    } else if self.ai.grade_bundle.is_none()
                        && self
                            .ai
                            .settings_snapshot
                            .as_ref()
                            .is_none_or(|settings| settings.profiles.is_empty())
                        && self.ai.active_request.is_none()
                    {
                        self.ai.panel_mode = AiPanelMode::LocalGrade;
                    }
                    self.ai.grade_bundle = Some(bundle);
                    events.push(AiUiEvent::LocalModelsUpdated {
                        snapshot,
                        status,
                        is_error,
                    });
                }
                InternalEvent::SemanticFinished { task_id, result } => {
                    if let Some(event) = self.finish_semantic_selection(task_id, result) {
                        events.push(event);
                    }
                }
                InternalEvent::SettingsLoaded { result } => {
                    self.ai.load_in_flight = false;
                    match result {
                        Ok(loaded) => {
                            self.ai.settings_loaded = true;
                            self.ai.settings_snapshot = Some(loaded.snapshot.clone());
                            self.reconcile_ai_after_settings_change(&mut updates);
                            events.push(AiUiEvent::SettingsLoaded(Ok(loaded.snapshot)));
                        }
                        Err(message) => {
                            self.ai.settings_loaded = false;
                            events.push(AiUiEvent::SettingsLoaded(Err(message)));
                        }
                    }
                }
                InternalEvent::SettingsSaved { epoch, result } => {
                    if epoch
                        != self
                            .ai
                            .ctx
                            .settings_epoch
                            .load(std::sync::atomic::Ordering::SeqCst)
                    {
                        continue;
                    }
                    match result {
                        Ok(saved) => {
                            self.ai.settings_loaded = true;
                            self.ai.settings_snapshot = Some(saved.snapshot.clone());
                            self.reconcile_ai_after_settings_change(&mut updates);
                            events.push(AiUiEvent::SettingsSaved(Ok(saved.snapshot)));
                        }
                        Err(message) => {
                            events.push(AiUiEvent::SettingsSaved(Err(message)));
                        }
                    }
                }
                InternalEvent::ModelsRefreshed {
                    epoch,
                    task_id,
                    profile_id,
                    result,
                } => {
                    if epoch
                        != self
                            .ai
                            .ctx
                            .settings_epoch
                            .load(std::sync::atomic::Ordering::SeqCst)
                    {
                        continue;
                    }
                    if let Ok(models) = &result
                        && let Some(snapshot) = self.ai.settings_snapshot.as_mut()
                        && let Some(view) =
                            snapshot.profiles.iter_mut().find(|p| p.id == profile_id)
                    {
                        view.available_models = models.clone();
                    }
                    events.push(AiUiEvent::ModelsRefreshed {
                        task_id,
                        profile_id,
                        result,
                    });
                }
                InternalEvent::ConnectionTested {
                    epoch,
                    task_id,
                    profile_id,
                    kind,
                    result,
                } => {
                    if epoch
                        != self
                            .ai
                            .ctx
                            .settings_epoch
                            .load(std::sync::atomic::Ordering::SeqCst)
                    {
                        continue;
                    }
                    events.push(AiUiEvent::ConnectionTested {
                        task_id,
                        profile_id,
                        kind,
                        result,
                    });
                }
                InternalEvent::Notice { message, is_error } => {
                    events.push(AiUiEvent::Notice { message, is_error });
                }
                InternalEvent::Phase { request_id, phase } => {
                    let Some(active) = self
                        .ai
                        .active_request
                        .as_ref()
                        .filter(|active| active.request_id == request_id)
                    else {
                        continue;
                    };
                    let session_key = active.session_key.clone();
                    let photo_id = active.context.photo_id;
                    let Some(session) = self.ai.sessions.get_mut(&session_key) else {
                        continue;
                    };
                    let can_set = match phase {
                        AiRequestPhase::Refining => !matches!(
                            session.phase,
                            AiRequestPhase::Stopped
                                | AiRequestPhase::Failed { .. }
                                | AiRequestPhase::WaitingForLinearRaw
                                | AiRequestPhase::Idle
                        ),
                        AiRequestPhase::Connecting | AiRequestPhase::Generating => !matches!(
                            session.phase,
                            AiRequestPhase::Refining
                                | AiRequestPhase::Stopped
                                | AiRequestPhase::Failed { .. }
                                | AiRequestPhase::WaitingForLinearRaw
                        ),
                        _ => false,
                    };
                    if can_set && session.phase != phase {
                        session.phase = phase;
                        add_update(&mut updates, Some(photo_id), true, false);
                    }
                }
                InternalEvent::StreamDelta { request_id, text } => {
                    let Some(active) = self
                        .ai
                        .active_request
                        .as_ref()
                        .filter(|active| active.request_id == request_id)
                    else {
                        continue;
                    };
                    let session_key = active.session_key.clone();
                    let photo_id = active.context.photo_id;
                    if let Some(session) = self.ai.sessions.get_mut(&session_key) {
                        session.streaming_text.push_str(&text);
                        add_update(&mut updates, Some(photo_id), false, false);
                    }
                }
                InternalEvent::InitialReady {
                    request_id,
                    proposal,
                } => {
                    let Some(active) = self
                        .ai
                        .active_request
                        .as_ref()
                        .filter(|r| r.request_id == request_id)
                    else {
                        continue;
                    };
                    if !self.ai_request_context_valid(&active.context, &active.session_key) {
                        continue;
                    }
                    let session = self.ai.sessions.get_or_create(&active.session_key);
                    session.phase = AiRequestPhase::Refining;
                    session.streaming_text.clear();
                    session.install_turn(*proposal, active.user_text.clone());
                    add_update(&mut updates, Some(active.context.photo_id), true, true);
                }
                InternalEvent::LocalGradeMeta { request_id, meta } => {
                    if let Some(active) = self
                        .ai
                        .active_request
                        .as_ref()
                        .filter(|r| r.request_id == request_id)
                    {
                        self.ai
                            .local_grade_meta
                            .insert(active.context.photo_id, meta);
                    }
                }
                InternalEvent::Finished { request_id, result } => {
                    let matches = self
                        .ai
                        .active_request
                        .as_ref()
                        .is_some_and(|active| active.request_id == request_id);
                    if !matches {
                        continue;
                    }
                    let Some(active) = self.ai.active_request.take() else {
                        continue;
                    };
                    let context = active.context;
                    let session_key = active.session_key;
                    let user_text = active.user_text;
                    let photo_id = context.photo_id;
                    if !self.ai_request_context_valid(&context, &session_key) {
                        if let Some(session) = self.ai.sessions.get_mut(&session_key) {
                            if session.phase.is_busy() {
                                session.phase = AiRequestPhase::Idle;
                            }
                            session.streaming_text.clear();
                            add_update(&mut updates, Some(photo_id), true, false);
                        }
                        continue;
                    }
                    match result {
                        Ok(turn) => {
                            let turn = *turn;
                            let mut preview_changed = false;
                            {
                                let session = self.ai.sessions.get_or_create(&session_key);
                                session.phase = AiRequestPhase::Idle;
                                session.streaming_text.clear();
                                if let Some(proposal) = turn.proposal {
                                    session.install_turn(proposal, user_text);
                                    preview_changed = true;
                                } else {
                                    session.push_message(
                                        AiMessageRole::Assistant,
                                        turn.explanation.clone(),
                                        false,
                                    );
                                    session.push_history_turn(user_text, turn.explanation);
                                }
                            }
                            self.ai.sessions.enforce_capacity(Some(&session_key));
                            add_update(&mut updates, Some(photo_id), true, preview_changed);
                        }
                        Err(err) => {
                            let cancelled = matches!(err, nokt_ai::AiError::Cancelled);
                            let phase = if cancelled {
                                AiRequestPhase::Stopped
                            } else {
                                AiRequestPhase::Failed {
                                    message: localize_ai_error(&err, zh),
                                }
                            };
                            if let Some(session) = self.ai.sessions.get_mut(&session_key) {
                                session.phase = phase;
                                session.streaming_text.clear();
                            }
                            add_update(&mut updates, Some(photo_id), true, false);
                        }
                    }
                }
            }
        }
        for (photo_id, phase_changed, preview_changed) in updates {
            events.push(AiUiEvent::SessionUpdated {
                photo_id,
                phase_changed,
                preview_changed,
            });
        }
        events
    }
}
