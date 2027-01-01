//! Lazy background queues, shared AI context, and the internal event sink.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use nokt_ai::capabilities::CapabilityCache;
use nokt_ai::config::{AiSettingsFile, AiSettingsStore};
use nokt_ai::engine::TurnStatus;
use nokt_ai::error::AiError;
use nokt_ai::secrets::SecretsManager;
use nokt_ai::transport::HttpTransport;

use crate::WakeupCallback;
use crate::ai::prompt_worker::PromptJob;
use crate::ai::session::ProposalState;
use crate::ai::settings_worker::SettingsJob;
use crate::ai::types::{
    AiRequestPhase, AiSettingsSnapshot, AiTestKind, AiTestResult, LocalGradeMetaView,
};

/// Result of a completed grading/diagnose turn computed on a background worker.
#[derive(Debug, Clone)]
pub(crate) struct CompletedTurn {
    pub explanation: String,
    pub proposal: Option<ProposalState>,
}

/// Settings loaded from disk by the settings worker.
#[derive(Debug, Clone)]
pub(crate) struct LoadedSettings {
    pub snapshot: AiSettingsSnapshot,
}

/// Result of a successful settings persistence operation.
#[derive(Debug, Clone)]
pub(crate) struct SavedSettings {
    pub snapshot: AiSettingsSnapshot,
}

/// Internal events pushed by background workers and consumed by `poll_ai_events`.
#[derive(Debug, Clone)]
pub(crate) enum InternalEvent {
    SemanticFinished {
        task_id: u64,
        result: Result<nokt_types::SemanticMask, nokt_ai::semantic::SelectionError>,
    },
    LocalModelsUpdated {
        snapshot: Box<nokt_ai::onnx::models::LocalModelsSnapshot>,
        status: String,
        is_error: bool,
    },
    StreamDelta {
        request_id: u64,
        text: String,
    },
    Phase {
        request_id: u64,
        phase: AiRequestPhase,
    },
    InitialReady {
        request_id: u64,
        proposal: Box<ProposalState>,
    },
    LocalGradeMeta {
        request_id: u64,
        meta: LocalGradeMetaView,
    },
    Finished {
        request_id: u64,
        result: Result<Box<CompletedTurn>, AiError>,
    },
    SettingsLoaded {
        result: Result<LoadedSettings, String>,
    },
    SettingsSaved {
        epoch: u64,
        result: Result<SavedSettings, String>,
    },
    ModelsRefreshed {
        epoch: u64,
        task_id: u64,
        profile_id: String,
        result: Result<Vec<String>, String>,
    },
    ConnectionTested {
        epoch: u64,
        task_id: u64,
        profile_id: String,
        kind: AiTestKind,
        result: AiTestResult,
    },
    Notice {
        message: String,
        is_error: bool,
    },
}

impl InternalEvent {
    pub(crate) fn phase_from_status(status: TurnStatus) -> AiRequestPhase {
        match status {
            TurnStatus::Connecting => AiRequestPhase::Connecting,
            TurnStatus::Generating => AiRequestPhase::Generating,
        }
    }
}

/// Thread-safe event queue that invokes the shared wakeup callback after each push.
pub(crate) struct AiEventSink {
    queue: Mutex<Vec<InternalEvent>>,
    wakeup: WakeupCallback,
}

impl fmt::Debug for AiEventSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AiEventSink")
    }
}

impl AiEventSink {
    #[must_use]
    pub fn new(wakeup: WakeupCallback) -> Self {
        Self {
            queue: Mutex::new(Vec::new()),
            wakeup,
        }
    }

    pub fn push(&self, event: InternalEvent) {
        let Ok(mut queue) = self.queue.lock() else {
            return;
        };
        // Coalesce consecutive streaming deltas for the same request to avoid queue growth.
        if let InternalEvent::StreamDelta { request_id, text } = &event
            && let Some(InternalEvent::StreamDelta {
                request_id: last_id,
                text: last_text,
            }) = queue.last_mut()
            && last_id == request_id
        {
            last_text.push_str(text);
            drop(queue);
            (self.wakeup)();
            return;
        }
        queue.push(event);
        drop(queue);
        (self.wakeup)();
    }

    pub fn drain(&self) -> Vec<InternalEvent> {
        match self.queue.lock() {
            Ok(mut queue) => std::mem::take(&mut *queue),
            Err(_) => Vec::new(),
        }
    }
}

/// Shared background AI services (no AppState references; safe to move into worker threads).
pub(crate) struct AiBgContext {
    pub(super) peak: super::peak_cache::PeakCache,
    pub sink: Arc<AiEventSink>,
    pub shared_file: Arc<Mutex<AiSettingsFile>>,
    pub store: AiSettingsStore,
    pub secrets: Arc<SecretsManager>,
    pub model_lists: Arc<Mutex<HashMap<String, Vec<String>>>>,
    pub capabilities: Arc<Mutex<CapabilityCache>>,
    pub transport: Arc<dyn HttpTransport>,
    pub keyring_available: Arc<AtomicBool>,
    pub settings_epoch: Arc<AtomicU64>,
}

impl fmt::Debug for AiBgContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AiBgContext")
            .field("config_path", &self.store.path())
            .finish_non_exhaustive()
    }
}

struct PromptQueueState {
    started: bool,
    pending: Option<PromptJob>,
    shutdown: bool,
}

/// Bounded prompt queue: at most 2 executing jobs and 1 newest pending job.
pub(crate) struct PromptQueue {
    state: Arc<(Mutex<PromptQueueState>, Condvar)>,
}

impl fmt::Debug for PromptQueue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PromptQueue")
    }
}

impl PromptQueue {
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: Arc::new((
                Mutex::new(PromptQueueState {
                    started: false,
                    pending: None,
                    shutdown: false,
                }),
                Condvar::new(),
            )),
        }
    }

    pub fn submit(&self, job: PromptJob) {
        let (lock, cv) = &*self.state;
        let start_workers = {
            let Ok(mut state) = lock.lock() else {
                job.cancel.cancel();
                return;
            };
            if state.shutdown {
                job.cancel.cancel();
                return;
            }
            if let Some(previous) = state.pending.take() {
                previous.cancel.cancel();
            }
            state.pending = Some(job);
            let start = !state.started;
            state.started = true;
            drop(state);
            cv.notify_one();
            start
        };
        if start_workers {
            for index in 0..2 {
                let state = Arc::clone(&self.state);
                let _ = thread::Builder::new()
                    .name(format!("nokt-ai-worker-{}", index + 1))
                    .spawn(move || Self::worker_loop(state));
            }
        }
    }

    fn worker_loop(state: Arc<(Mutex<PromptQueueState>, Condvar)>) {
        let (lock, cv) = &*state;
        loop {
            let job = {
                let Ok(mut guard) = lock.lock() else {
                    return;
                };
                loop {
                    if guard.shutdown {
                        if let Some(pending) = guard.pending.take() {
                            pending.cancel.cancel();
                        }
                        return;
                    }
                    if let Some(job) = guard.pending.take() {
                        break job;
                    }
                    let Ok(next) = cv.wait(guard) else {
                        return;
                    };
                    guard = next;
                }
            };
            job.run();
            cv.notify_all();
        }
    }

    pub fn shutdown(&self) {
        let (lock, cv) = &*self.state;
        if let Ok(mut state) = lock.lock() {
            state.shutdown = true;
            if let Some(pending) = state.pending.take() {
                pending.cancel.cancel();
            }
            drop(state);
            cv.notify_all();
        }
    }
}

struct SettingsQueueState {
    started: bool,
    queue: VecDeque<Arc<SettingsJob>>,
    shutdown: bool,
}

/// Single background worker for settings I/O, credential-store operations, model refresh and tests.
pub(crate) struct SettingsQueue {
    state: Arc<(Mutex<SettingsQueueState>, Condvar)>,
}

impl fmt::Debug for SettingsQueue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SettingsQueue")
    }
}

impl SettingsQueue {
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: Arc::new((
                Mutex::new(SettingsQueueState {
                    started: false,
                    queue: VecDeque::new(),
                    shutdown: false,
                }),
                Condvar::new(),
            )),
        }
    }

    pub fn submit(&self, job: Arc<SettingsJob>) {
        let (lock, cv) = &*self.state;
        let start_worker = {
            let Ok(mut state) = lock.lock() else {
                job.token.cancel();
                return;
            };
            if state.shutdown {
                job.token.cancel();
                return;
            }
            let start = !state.started;
            state.started = true;
            if !start
                && state.queue.len() >= 32
                && let Some(pos) = state.queue.iter().position(|j| j.epoch() != 0)
                && let Some(dropped) = state.queue.remove(pos)
            {
                // Drop the oldest still-queued cancellable job to bound memory.
                dropped.token.cancel();
            }
            state.queue.push_back(job);
            drop(state);
            cv.notify_one();
            start
        };
        if start_worker {
            let state = Arc::clone(&self.state);
            let _ = thread::Builder::new()
                .name("nokt-ai-settings".into())
                .spawn(move || Self::worker_loop(state));
        }
    }

    fn worker_loop(state: Arc<(Mutex<SettingsQueueState>, Condvar)>) {
        let (lock, cv) = &*state;
        loop {
            let job = {
                let Ok(mut guard) = lock.lock() else {
                    return;
                };
                loop {
                    if guard.shutdown {
                        while let Some(job) = guard.queue.pop_front() {
                            job.token.cancel();
                        }
                        return;
                    }
                    if let Some(job) = guard.queue.pop_front() {
                        break job;
                    }
                    let Ok(next) = cv.wait(guard) else {
                        return;
                    };
                    guard = next;
                }
            };
            job.run_if_current();
            cv.notify_all();
        }
    }

    pub fn shutdown(&self) {
        let (lock, cv) = &*self.state;
        if let Ok(mut state) = lock.lock() {
            state.shutdown = true;
            while let Some(job) = state.queue.pop_front() {
                job.token.cancel();
            }
            drop(state);
            cv.notify_all();
        }
    }
}
