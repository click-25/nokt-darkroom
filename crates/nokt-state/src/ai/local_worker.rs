//! Bounded, independent queues for local ONNX tools. A worker never owns AppState.
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use nokt_ai::AiError;

pub(crate) trait LocalJob: Send + 'static {
    type Engine: Default;
    const WORKER_NAME: &'static str;
    fn cancel(self);
    fn fail(self, error: AiError);
    fn run(self, engine: &mut Self::Engine);
}

struct State<J> {
    started: bool,
    pending: Option<J>,
    shutdown: bool,
}

/// One worker owns its persistent inference engine and keeps only the newest pending job.
pub(crate) struct LocalQueue<J> {
    state: Arc<(Mutex<State<J>>, Condvar)>,
}

impl<J: LocalJob> LocalQueue<J> {
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: Arc::new((
                Mutex::new(State {
                    started: false,
                    pending: None,
                    shutdown: false,
                }),
                Condvar::new(),
            )),
        }
    }

    pub fn submit(&self, job: J) {
        let (lock, cv) = &*self.state;
        let start = {
            let Ok(mut state) = lock.lock() else {
                job.fail(AiError::Io("Local inference worker unavailable".into()));
                return;
            };
            if state.shutdown {
                job.cancel();
                return;
            }
            if let Some(prev) = state.pending.take() {
                prev.cancel();
            }
            state.pending = Some(job);
            let start = !state.started;
            state.started = true;
            drop(state);
            cv.notify_one();
            start
        };
        if start {
            let state = Arc::clone(&self.state);
            if let Err(err) = thread::Builder::new()
                .name(J::WORKER_NAME.into())
                .spawn(move || Self::worker_loop(state))
                && let Ok(mut guard) = lock.lock()
            {
                guard.started = false;
                let failed = guard.pending.take();
                drop(guard);
                if let Some(job) = failed {
                    job.fail(AiError::Io(err.to_string()));
                }
            }
        }
    }

    fn worker_loop(state: Arc<(Mutex<State<J>>, Condvar)>) {
        let (lock, cv) = &*state;
        let mut engine = J::Engine::default();
        loop {
            let job = {
                let Ok(mut guard) = lock.lock() else {
                    return;
                };
                loop {
                    if guard.shutdown {
                        if let Some(pending) = guard.pending.take() {
                            pending.cancel();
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
            job.run(&mut engine);
        }
    }

    pub fn shutdown(&self) {
        let (lock, cv) = &*self.state;
        if let Ok(mut state) = lock.lock() {
            state.shutdown = true;
            if let Some(pending) = state.pending.take() {
                pending.cancel();
            }
            drop(state);
            cv.notify_all();
        }
    }
}
