//! L4 AI subsystem tests: mock transport, settings/keyring isolation, sessions, proposals.

pub(super) mod flows;
mod looks;
mod reference;
pub(super) mod settings;
mod studio;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use nokt_ai::config::{
    AiAuthKind, AiCapability, AiEndpointMode, AiModelCapabilities, AiModelConfig, AiProfileDraft,
    AiProtocol, SecretInputChange,
};
use nokt_ai::error::AiError;
use nokt_ai::transport::{CancelFn, HttpRequest, HttpResponse, HttpTransport};
use nokt_types::{ImageDimensions, PhotoId};
use tempfile::TempDir;

use crate::AppState;
use crate::ai::types::*;

pub(super) type TestResult = Result<(), Box<dyn std::error::Error>>;

pub(super) enum StubReply {
    Response {
        status: u16,
        body: String,
        delay_ms: u64,
        ignore_cancel: bool,
    },
    Error(AiError),
}

pub(super) struct StubTransport {
    replies: Mutex<VecDeque<StubReply>>,
    requests: Mutex<Vec<HttpRequest>>,
}

impl StubTransport {
    pub(super) fn new() -> Self {
        Self {
            replies: Mutex::new(VecDeque::new()),
            requests: Mutex::new(Vec::new()),
        }
    }

    pub(super) fn push(&self, reply: StubReply) {
        if let Ok(mut replies) = self.replies.lock() {
            replies.push_back(reply);
        }
    }

    pub(super) fn request_count(&self) -> usize {
        self.requests.lock().map(|r| r.len()).unwrap_or(0)
    }

    pub(super) fn request_bodies(&self) -> Vec<String> {
        self.requests
            .lock()
            .map(|requests| {
                requests
                    .iter()
                    .map(|request| {
                        request
                            .body
                            .as_ref()
                            .map(|body| String::from_utf8_lossy(body).into_owned())
                            .unwrap_or_default()
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(super) fn request_urls(&self) -> Vec<String> {
        self.requests
            .lock()
            .map(|requests| requests.iter().map(|request| request.url.clone()).collect())
            .unwrap_or_default()
    }
}

impl HttpTransport for StubTransport {
    fn execute(
        &self,
        request: &HttpRequest,
        cancel: &CancelFn,
        on_chunk: &mut dyn FnMut(&[u8]),
    ) -> Result<HttpResponse, AiError> {
        if let Ok(mut requests) = self.requests.lock() {
            requests.push(request.clone());
        }
        let reply = {
            let Ok(mut replies) = self.replies.lock() else {
                return Err(AiError::Io("stub reply lock poisoned".into()));
            };
            replies
                .pop_front()
                .ok_or_else(|| AiError::Io("stub script exhausted".into()))?
        };
        match reply {
            StubReply::Error(err) => Err(err),
            StubReply::Response {
                status,
                body,
                delay_ms,
                ignore_cancel,
            } => {
                let started = Instant::now();
                while started.elapsed() < Duration::from_millis(delay_ms) {
                    if !ignore_cancel && cancel() {
                        return Err(AiError::Cancelled);
                    }
                    thread::sleep(Duration::from_millis(3));
                }
                if !ignore_cancel && cancel() {
                    return Err(AiError::Cancelled);
                }
                let bytes = body.into_bytes();
                if (200..300).contains(&status) {
                    for chunk in bytes.chunks(19) {
                        on_chunk(chunk);
                    }
                }
                Ok(HttpResponse {
                    status,
                    headers: Vec::new(),
                    body: bytes,
                })
            }
        }
    }
}

pub(super) fn contract(patch: Option<serde_json::Value>, explanation: &str) -> serde_json::Value {
    serde_json::json!({
        "version": 1,
        "explanation": explanation,
        "patch": patch.unwrap_or(serde_json::Value::Null),
    })
}

pub(super) fn chat_ok(
    contract: &serde_json::Value,
    delay_ms: u64,
    ignore_cancel: bool,
) -> StubReply {
    let content = serde_json::to_string(contract).unwrap_or_default();
    let body = serde_json::json!({
        "choices": [{
            "message": {"role": "assistant", "content": content},
            "finish_reason": "stop"
        }]
    })
    .to_string();
    StubReply::Response {
        status: 200,
        body,
        delay_ms,
        ignore_cancel,
    }
}

pub(super) fn json_response(status: u16, body: serde_json::Value, delay_ms: u64) -> StubReply {
    StubReply::Response {
        status,
        body: body.to_string(),
        delay_ms,
        ignore_cancel: false,
    }
}

pub(super) fn pump_until(
    state: &mut AppState,
    mut done: impl FnMut(&AppState) -> bool,
    timeout: Duration,
) -> Result<Vec<AiUiEvent>, Box<dyn std::error::Error>> {
    let started = Instant::now();
    let mut collected = Vec::new();
    loop {
        collected.extend(state.poll_ai_events());
        if done(state) {
            return Ok(collected);
        }
        if started.elapsed() > timeout {
            let view = state.ai_session_view();
            return Err(format!(
                "timed out waiting (phase={:?}, events={collected:?})",
                view.phase
            )
            .into());
        }
        thread::sleep(Duration::from_millis(4));
    }
}

pub(super) fn wait_idle(
    state: &mut AppState,
) -> Result<Vec<AiUiEvent>, Box<dyn std::error::Error>> {
    pump_until(
        state,
        |state| !state.ai_session_view().is_busy,
        Duration::from_secs(5),
    )
}

pub(super) struct Harness {
    pub state: AppState,
    pub dir: TempDir,
    pub photo: PathBuf,
    pub original: Vec<u8>,
    pub transport: Arc<StubTransport>,
    pub photo_id: PhotoId,
    pub profile_id: String,
    pub writer: Option<JoinHandle<()>>,
}

impl Harness {
    pub(super) fn flush_writer(&mut self) -> TestResult {
        self.state.stop_writer();
        if let Some(handle) = self.writer.take() {
            handle.join().map_err(|_| "writer panicked")?;
        }
        Ok(())
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.state.stop_writer();
        if let Some(handle) = self.writer.take() {
            let _ = handle.join();
        }
        self.state.shutdown_ai();
    }
}

pub(super) fn write_png(path: &Path, w: u32, h: u32) -> Result<(), Box<dyn std::error::Error>> {
    let image = image::RgbImage::from_fn(w, h, |x, y| {
        image::Rgb([
            (60 + x * 3).min(255) as u8,
            (40 + y * 4).min(255) as u8,
            (90 + (x + y) * 2).min(255) as u8,
        ])
    });
    image.save(path)?;
    Ok(())
}

pub(super) fn default_capabilities() -> AiModelCapabilities {
    AiModelCapabilities {
        text: AiCapability::UserSpecified,
        vision: AiCapability::UserSpecified,
        strict_schema: AiCapability::UserSpecified,
        structured_tool: AiCapability::UserSpecified,
        json_mode: AiCapability::UserSpecified,
        streaming: AiCapability::UserSpecified,
        role_limits: AiCapability::UserSpecified,
        token_fields: AiCapability::UserSpecified,
        image_limit: None,
        image_max_edge: None,
        context_budget: None,
    }
}

pub(super) fn draft(protocol: AiProtocol, base_url: &str) -> AiProfileDraft {
    AiProfileDraft {
        id: None,
        name: "Test Profile".into(),
        protocol,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: base_url.into(),
        auth: AiAuthKind::None,
        custom_header_name: String::new(),
        route: nokt_ai::config::AiRouteOptions::default(),
        models: vec![AiModelConfig::new("m1", default_capabilities())],
        streaming: false,
        timeout_secs: 60,
        models_list_url: None,
        remember_secret: false,
        env_var_name: None,
        selected_model_id: None,
    }
}

pub(super) fn test_image_rgba() -> Vec<u8> {
    let dims = ImageDimensions::new(48, 32);
    let mut rgba = Vec::with_capacity(dims.pixel_count() * 4);
    for y in 0..dims.height {
        for x in 0..dims.width {
            rgba.push((40 + x * 4).min(255) as u8);
            rgba.push((30 + y * 6).min(255) as u8);
            rgba.push((70 + (x + y) * 2).min(255) as u8);
            rgba.push(255);
        }
    }
    rgba
}

pub(super) fn insert_ready_source(state: &mut AppState, photo_id: PhotoId) -> TestResult {
    let image = Arc::new(nokt_raw::LinearImageF16::from_srgb_rgba8(
        48,
        32,
        &test_image_rgba(),
    )?);
    state.preview_cache_mut().insert(photo_id, image);
    state.linear_ready_ids.insert(photo_id);
    Ok(())
}

fn configure_and_load(
    state: &mut AppState,
    transport: Arc<StubTransport>,
) -> Result<String, Box<dyn std::error::Error>> {
    state.load_ai_settings_async();
    pump_until(
        state,
        |state| state.ai_settings_snapshot().is_some(),
        Duration::from_secs(5),
    )?;
    state.save_ai_profile_async(
        draft(AiProtocol::OpenAiChat, "https://api.example.com/v1"),
        SecretInputChange::KeepExisting,
    );
    pump_until(
        state,
        |state| {
            state
                .ai_settings_snapshot()
                .is_some_and(|snapshot| !snapshot.profiles.is_empty())
        },
        Duration::from_secs(5),
    )?;
    let _ = transport;
    state
        .ai_settings_snapshot()
        .and_then(|snapshot| snapshot.profiles.first().map(|profile| profile.id.clone()))
        .ok_or_else(|| "profile missing".into())
}

pub(super) fn setup() -> Result<Harness, Box<dyn std::error::Error>> {
    setup_with_name("a.png", false)
}

pub(super) fn setup_with_name(
    photo_name: &str,
    raw_dummy: bool,
) -> Result<Harness, Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let photo = dir.path().join(photo_name);
    if raw_dummy {
        std::fs::write(&photo, b"stub raw bytes")?;
    } else {
        write_png(&photo, 48, 32)?;
    }
    // A second photo exists for batch/export isolation tests.
    write_png(&dir.path().join("b.png"), 16, 16)?;
    let original = std::fs::read(&photo)?;
    let mut state = AppState::default();
    state.ai_test_set_store_path(dir.path().join("ai.json"));
    let transport = Arc::new(StubTransport::new());
    state.ai_test_set_transport(Arc::clone(&transport) as Arc<dyn HttpTransport>);
    state.ai_test_use_memory_secrets();
    state.open_path(&photo)?;
    let photo_id = state.active_entry().ok_or("missing entry")?.id;
    if raw_dummy {
        // Simulate the fast embedded preview cached while the linear RAW is still decoding.
        let image = Arc::new(nokt_raw::LinearImageF16::from_srgb_rgba8(
            48,
            32,
            &test_image_rgba(),
        )?);
        state.preview_cache_mut().insert(photo_id, image);
        state.linear_ready_ids.remove(&photo_id);
    } else {
        insert_ready_source(&mut state, photo_id)?;
    }
    let writer = state.start_writer(|_result| {})?;
    let profile_id = configure_and_load(&mut state, transport.clone())?;
    Ok(Harness {
        state,
        dir,
        photo,
        original,
        transport,
        photo_id,
        profile_id,
        writer: Some(writer),
    })
}

pub(super) fn telemetry_request(instruction: &str) -> AiSendRequest {
    AiSendRequest {
        instruction: instruction.into(),
        quick_action: None,
        mode: AiTurnMode::GradeTelemetryOnly,
        start_from_neutral: false,
        enable_refine_review: false,
        followup_base: None,
        confirmation: None,
    }
}

#[test]
fn empty_workspace_blocks_send_and_ai_threads_are_lazy() -> TestResult {
    let mut state = AppState::default();
    assert!(matches!(
        state.send_ai_prompt(telemetry_request("x")),
        Err(AiActionError::NoActivePhoto)
    ));
    assert!(state.ai.prompt_queue.is_none());
    assert!(state.ai.settings_queue.is_none());
    assert!(state.ai_settings_snapshot().is_none());
    let snapshot = state.render_snapshot();
    assert!(!snapshot.ai_preview_active);
    assert!(snapshot.ai_base_params.is_none());
    assert!(matches!(
        state.apply_active_ai_proposal(),
        Err(AiActionError::NoActivePhoto | AiActionError::NoActiveProposal)
    ));
    // No AI session exists yet.
    assert!(!state.ai_session_view().has_session);
    Ok(())
}

#[test]
fn setup_loads_profile_selects_first_model_and_reads_back_committed() -> TestResult {
    let harness = setup()?;
    let view = harness.state.ai_session_view();
    assert!(view.configured);
    assert!(view.send_blocker.is_none());
    assert_eq!(view.model_id.as_deref(), Some("m1"));
    assert_eq!(
        view.profile_id.as_deref(),
        Some(harness.profile_id.as_str())
    );
    assert_eq!(view.endpoint_class, Some(AiEndpointClass::RemoteEndpoint));
    assert!(view.messages.is_empty());
    assert!(view.quick_actions_visible);
    assert!(!view.is_busy);
    assert!(view.vision_usable && view.text_usable);
    Ok(())
}
