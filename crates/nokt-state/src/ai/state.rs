//! Internal AI state owned by `AppState` (no threads spawned until first job).

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex};

use nokt_ai::capabilities::CapabilityCache;
use nokt_ai::config::{AiSettingsFile, AiSettingsStore};
use nokt_ai::grade::{GradeBundleStatus, GradeLightMode, GradeSlot};
use nokt_ai::secrets::SecretsManager;
use nokt_ai::transport::UreqTransport;
use nokt_types::PhotoId;

use crate::WakeupCallback;
use crate::ai::local_grade::PendingLocalGrade;
use crate::ai::local_grade_worker::LocalGradeQueue;
use crate::ai::prompt_worker::RequestContext;
use crate::ai::queues::{AiBgContext, AiEventSink, PromptQueue, SettingsQueue};
use crate::ai::session::{SessionKey, SessionStore};
use crate::ai::types::{
    AiPanelMode, AiRequestPhase, AiSendRequest, AiSettingsSnapshot, LocalGradeMetaView,
};
use crate::decode_queue::CancellationToken;

/// A prompt currently executing on a background worker.
pub(crate) struct ActiveRequest {
    pub request_id: u64,
    pub context: RequestContext,
    pub session_key: SessionKey,
    pub token: CancellationToken,
    pub user_text: String,
}

/// A request waiting for the active photo's full linear source decode.
pub(crate) struct PendingRequest {
    pub request_id: u64,
    pub proposal_id: u64,
    pub session_key: SessionKey,
    pub photo_id: PhotoId,
    pub workspace_generation: u64,
    pub profile_id: String,
    pub profile_revision: u64,
    pub model_id: String,
    pub manual_revision: u64,
    pub settings: super::AiGlobalSettings,
    pub edge: u32,
    pub request: AiSendRequest,
}

/// Aggregate AI state; constructed eagerly (cheap) without any threads, file or keyring access.
pub(crate) struct AiState {
    pub(super) semantic: super::semantic::SelectionState,
    pub ctx: Arc<AiBgContext>,
    pub settings_loaded: bool,
    pub settings_snapshot: Option<AiSettingsSnapshot>,
    pub load_in_flight: bool,
    pub next_task_id: u64,
    pub next_request_id: u64,
    pub next_proposal_id: u64,
    pub workspace_generation: u64,
    pub edit_revisions: HashMap<PhotoId, u64>,
    pub manual_revisions: HashMap<PhotoId, u64>,
    pub source_revisions: HashMap<PhotoId, u64>,
    pub sessions: SessionStore,
    pub active_request: Option<ActiveRequest>,
    pub pending_request: Option<PendingRequest>,
    pub(super) reference: Option<Arc<super::reference::PinnedReference>>,
    pub reference_revision: u64,
    pub confirmed_remote_vision: HashSet<(String, String)>,
    pub prompt_queue: Option<PromptQueue>,
    pub settings_queue: Option<SettingsQueue>,
    pub settings_tokens: Vec<CancellationToken>,
    pub panel_mode: AiPanelMode,
    pub grade_bundle: Option<GradeBundleStatus>,
    pub local_grade_slot: GradeSlot,
    pub local_grade_light_mode: GradeLightMode,
    pub local_grade_light_strength: f32,
    pub local_grade_meta: HashMap<PhotoId, LocalGradeMetaView>,
    pub pending_local_grade: Option<PendingLocalGrade>,
    pub local_grade_queue: Option<LocalGradeQueue>,
}

impl fmt::Debug for AiState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AiState")
            .field("settings_loaded", &self.settings_loaded)
            .field("has_snapshot", &self.settings_snapshot.is_some())
            .field("sessions", &self.sessions.len())
            .field("has_active_request", &self.active_request.is_some())
            .field("has_pending_request", &self.pending_request.is_some())
            .finish_non_exhaustive()
    }
}

impl AiState {
    #[must_use]
    pub fn new(wakeup: WakeupCallback) -> Self {
        let sink = Arc::new(AiEventSink::new(wakeup));
        let ctx = Arc::new(AiBgContext {
            peak: Default::default(),
            sink,
            shared_file: Arc::new(Mutex::new(AiSettingsFile::default())),
            store: AiSettingsStore::default_store(),
            secrets: Arc::new(SecretsManager::default()),
            model_lists: Arc::new(Mutex::new(HashMap::new())),
            capabilities: Arc::new(Mutex::new(CapabilityCache::new())),
            transport: Arc::new(UreqTransport::new()),
            keyring_available: Arc::new(AtomicBool::new(true)),
            settings_epoch: Arc::new(AtomicU64::new(1)),
        });
        Self {
            semantic: Default::default(),
            ctx,
            settings_loaded: false,
            settings_snapshot: None,
            load_in_flight: false,
            next_task_id: 1,
            next_request_id: 1,
            next_proposal_id: 1,
            workspace_generation: 1,
            edit_revisions: HashMap::new(),
            manual_revisions: HashMap::new(),
            source_revisions: HashMap::new(),
            sessions: SessionStore::new(),
            active_request: None,
            pending_request: None,
            reference: None,
            reference_revision: 0,
            confirmed_remote_vision: HashSet::new(),
            prompt_queue: None,
            settings_queue: None,
            settings_tokens: Vec::new(),
            panel_mode: AiPanelMode::Assistant,
            grade_bundle: None,
            local_grade_slot: GradeSlot::AutoSmart,
            local_grade_light_mode: GradeLightMode::AutoSmart,
            local_grade_light_strength: 1.0,
            local_grade_meta: HashMap::new(),
            pending_local_grade: None,
            local_grade_queue: None,
        }
    }

    pub fn next_task_id(&mut self) -> u64 {
        let id = self.next_task_id.max(1);
        self.next_task_id = id.saturating_add(1);
        id
    }

    pub fn next_request_pair(&mut self) -> (u64, u64) {
        let request_id = self.next_request_id.max(1);
        self.next_request_id = request_id.saturating_add(1);
        let proposal_id = self.next_proposal_id.max(1);
        self.next_proposal_id = proposal_id.saturating_add(1);
        (request_id, proposal_id)
    }

    pub fn bump_edit_revision(&mut self, photo_id: PhotoId) -> u64 {
        let entry = self.edit_revisions.entry(photo_id).or_insert(0);
        *entry = entry.saturating_add(1);
        *entry
    }

    pub fn edit_revision(&self, photo_id: PhotoId) -> u64 {
        self.edit_revisions.get(&photo_id).copied().unwrap_or(0)
    }

    pub fn bump_manual_revision(&mut self, photo_id: PhotoId) -> u64 {
        let entry = self.manual_revisions.entry(photo_id).or_insert(0);
        *entry = entry.saturating_add(1);
        *entry
    }

    pub fn manual_revision(&self, photo_id: PhotoId) -> u64 {
        self.manual_revisions.get(&photo_id).copied().unwrap_or(0)
    }

    pub fn bump_source_revision(&mut self, photo_id: PhotoId) -> u64 {
        let entry = self.source_revisions.entry(photo_id).or_insert(0);
        *entry = entry.saturating_add(1);
        *entry
    }

    pub fn source_revision(&self, photo_id: PhotoId) -> u64 {
        self.source_revisions.get(&photo_id).copied().unwrap_or(0)
    }

    /// Forces any session currently busy into the stopped/idle state after cancellation.
    pub fn settle_cancelled_session(&mut self, session_key: &SessionKey, phase: AiRequestPhase) {
        if let Some(session) = self.sessions.get_mut(session_key) {
            if session.phase.is_busy() {
                session.phase = phase;
            }
            session.streaming_text.clear();
        }
    }
}

impl Drop for AiState {
    fn drop(&mut self) {
        // Ensure no worker keeps running after the state owner goes away.
        if let Some(active) = self.active_request.take() {
            active.token.cancel();
        }
        self.pending_request = None;
        self.pending_local_grade = None;
        if let Some(queue) = &self.prompt_queue {
            queue.shutdown();
        }
        if let Some(queue) = &self.local_grade_queue {
            queue.shutdown();
        }
        if let Some(queue) = &self.settings_queue {
            queue.shutdown();
        }
        for token in self.settings_tokens.drain(..) {
            token.cancel();
        }
    }
}
