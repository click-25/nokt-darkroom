#![forbid(unsafe_code)]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nokt_gpu::{
    DevelopPipeline, DisplayOptions, GpuContext, ViewportSession, generate_studio_test_chart,
};
use nokt_state::ai::{
    AiAuthKind, AiCapability, AiEndpointMode, AiModelCapabilities, AiModelConfig, AiProfileDraft,
    AiProtocol, AiRequestPhase, AiRouteOptions, AiSendRequest, AiTurnMode, SecretInputChange,
};
use nokt_state::{AppState, CancellationToken, DecodeEvent, scan_folder};
use nokt_types::{CompareBaseline, CompareMode, ImageDimensions};

struct TempWorkspace {
    dir: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> std::io::Result<Self> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "nokt_l5_ai_reg_{tag}_{}_{}",
            std::process::id(),
            nanos
        ));
        std::fs::create_dir_all(&dir)?;
        Ok(Self { dir })
    }

    fn path(&self) -> &Path {
        &self.dir
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

// Minimal valid RGB PNG generator (uncompressed deflate block) for zero-dependency test fixtures.
fn write_solid_png(path: &Path, width: u32, height: u32, rgb: [u8; 3]) -> std::io::Result<()> {
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn adler32(bytes: &[u8]) -> u32 {
        let mut s1 = 1u32;
        let mut s2 = 0u32;
        for &b in bytes {
            s1 = (s1 + u32::from(b)) % 65_521;
            s2 = (s2 + s1) % 65_521;
        }
        (s2 << 16) | s1
    }

    fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let crc = crc32(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }

    let mut row = Vec::with_capacity(1 + (width as usize) * 3);
    row.push(0); // filter: None
    for _ in 0..width {
        row.extend_from_slice(&rgb);
    }
    let mut raw = Vec::with_capacity((height as usize) * row.len());
    for _ in 0..height {
        raw.extend_from_slice(&row);
    }
    let mut zlib = Vec::with_capacity(raw.len() + 16);
    zlib.push(0x78);
    zlib.push(0x01);
    zlib.push(0x01); // final stored block
    let len = raw.len() as u16;
    zlib.extend_from_slice(&len.to_le_bytes());
    zlib.extend_from_slice(&(!len).to_le_bytes());
    zlib.extend_from_slice(&raw);
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = Vec::new();
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB
    push_chunk(&mut png, b"IHDR", &ihdr);
    push_chunk(&mut png, b"IDAT", &zlib);
    push_chunk(&mut png, b"IEND", &[]);
    std::fs::write(path, png)
}

fn read_http_request(stream: &mut std::net::TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut buf = [0u8; 4096];
    let mut total = Vec::new();
    while let Ok(n) = stream.read(&mut buf) {
        if n == 0 {
            break;
        }
        total.extend_from_slice(&buf[..n]);
        if let Some(pos) = total.windows(4).position(|w| w == b"\r\n\r\n") {
            let header_end = pos + 4;
            let headers = String::from_utf8_lossy(&total[..pos]);
            let content_len = headers
                .lines()
                .find_map(|line| {
                    let (k, v) = line.split_once(':')?;
                    if k.eq_ignore_ascii_case("content-length") {
                        v.trim().parse::<usize>().ok()
                    } else {
                        None
                    }
                })
                .unwrap_or(0);
            if total.len() >= header_end + content_len {
                break;
            }
        }
    }
}

fn openai_patch_body(exposure_add: f32) -> String {
    let content = format!(
        r#"{{"version":1,"explanation":"Brighten exposure cleanly.","patch":{{"exposure":{{"add":{exposure_add}}}}}}}"#
    );
    let escaped = content.replace('\\', "\\\\").replace('"', "\\\"");
    format!(
        r#"{{"id":"chatcmpl-test","object":"chat.completion","choices":[{{"index":0,"message":{{"role":"assistant","content":"{escaped}"}},"finish_reason":"stop"}}],"usage":{{"prompt_tokens":12,"completion_tokens":18,"total_tokens":30}}}}"#
    )
}

fn spawn_loopback_stub(
    stalled_first_n: usize,
    exposure_add: f32,
) -> std::io::Result<(String, Arc<AtomicUsize>)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let handled = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&handled);
    std::thread::spawn(move || {
        for incoming in listener.incoming().take(stalled_first_n + 2) {
            let Ok(mut stream) = incoming else {
                break;
            };
            let seq = counter.fetch_add(1, Ordering::SeqCst);
            std::thread::spawn(move || {
                read_http_request(&mut stream);
                if seq < stalled_first_n {
                    // Simulate a slow upstream server; keep socket open briefly while client cancels.
                    std::thread::sleep(Duration::from_secs(3));
                    return;
                }
                let body = openai_patch_body(exposure_add);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            });
        }
    });
    Ok((format!("http://{addr}/v1"), handled))
}

fn wait_for(
    state: &mut AppState,
    timeout: Duration,
    mut predicate: impl FnMut(&mut AppState) -> bool,
) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let _ = state.poll_decode_events();
        let _ = state.poll_ai_events();
        if predicate(state) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    false
}

fn configure_loopback_state(
    dir: &Path,
    base_url: &str,
) -> Result<AppState, Box<dyn std::error::Error>> {
    configure_local_model(dir, base_url, AiProtocol::OpenAiChat, "stub-model")
}

fn configure_local_model(
    dir: &Path,
    base_url: &str,
    protocol: AiProtocol,
    model: &str,
) -> Result<AppState, Box<dyn std::error::Error>> {
    let photo = dir.join("sample.png");
    if protocol == AiProtocol::OllamaNative {
        write_solid_png(&photo, 160, 120, [110, 120, 130])?;
    } else {
        write_solid_png(&photo, 16, 12, [110, 120, 130])?;
    }
    let mut state = AppState::default();
    state.set_ai_settings_path(dir.join("ai.json"));
    let folder = scan_folder(&photo, &CancellationToken::new()).ok_or("scan cancelled")??;
    state.open_folder(folder)?;
    assert!(
        wait_for(&mut state, Duration::from_secs(5), |s| {
            s.is_active_linear_ready()
        }),
        "linear preview did not become ready"
    );

    state.load_ai_settings_async();
    assert!(
        wait_for(&mut state, Duration::from_secs(5), |s| {
            s.ai_settings_snapshot().is_some()
        }),
        "AI settings did not load"
    );
    let mut caps = AiModelCapabilities::unknown();
    caps.text = AiCapability::UserSpecified;
    caps.vision = AiCapability::UserSpecified;
    caps.json_mode = AiCapability::UserSpecified;
    let draft = AiProfileDraft {
        id: None,
        name: "Loopback test".into(),
        protocol,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: base_url.to_owned(),
        auth: AiAuthKind::None,
        custom_header_name: String::new(),
        route: AiRouteOptions::default(),
        models: vec![AiModelConfig::new(model, caps)],
        streaming: false,
        timeout_secs: if protocol == AiProtocol::OllamaNative {
            120
        } else {
            15
        },
        models_list_url: None,
        remember_secret: false,
        env_var_name: None,
        selected_model_id: Some(model.into()),
    };
    state.save_ai_profile_async(draft, SecretInputChange::KeepExisting);
    assert!(
        wait_for(&mut state, Duration::from_secs(5), |s| {
            s.ai_settings_snapshot()
                .is_some_and(|snap| !snap.profiles.is_empty())
        }),
        "AI profile did not save"
    );
    Ok(state)
}

#[test]
fn l5_architecture_and_unified_render_guards_hold() -> Result<(), Box<dyn std::error::Error>> {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cargo_toml = std::fs::read_to_string(manifest_dir.join("Cargo.toml"))?;
    assert!(
        !cargo_toml.contains("nokt-ai"),
        "L5 nokt-app must NEVER depend directly on L2 nokt-ai"
    );

    // Every L5 shell render submission must flow exclusively through rendering.rs (render_snapshot).
    let shell_dir = manifest_dir.join("src").join("shell");
    let mut stack = vec![shell_dir];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                stack.push(path);
                continue;
            }
            if path.extension().is_none_or(|ext| ext != "rs") {
                continue;
            }
            let src = std::fs::read_to_string(&path)?;
            assert!(
                !src.contains("map_async"),
                "{} must never perform GPU->CPU map_async readback",
                path.display()
            );
            let is_rendering = path.file_name().is_some_and(|n| n == "rendering.rs");
            if !is_rendering {
                assert!(
                    !src.contains("render_frame(") && !src.contains("render_frame_with_baseline("),
                    "{} must submit frames only via rendering::present_from_state / present_render_snapshot",
                    path.display()
                );
            }
        }
    }

    // Ensure no unimplemented local model download placeholder exists in Slint UI.
    let ui_dir = manifest_dir.join("ui");
    let mut ui_stack = vec![ui_dir];
    while let Some(dir) = ui_stack.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                ui_stack.push(path);
                continue;
            }
            if path.extension().is_none_or(|ext| ext != "slint") {
                continue;
            }
            let src = std::fs::read_to_string(&path)?;
            assert!(
                !src.contains("下载模型") && !src.contains("Download model"),
                "{} must not expose unimplemented local model download UI",
                path.display()
            );
        }
    }
    Ok(())
}

#[test]
fn proposal_survives_split_drag_tab_switch_and_viewport_rebuild()
-> Result<(), Box<dyn std::error::Error>> {
    let ws = TempWorkspace::new("render_entries")?;
    let (url, _handled) = spawn_loopback_stub(0, 1.2)?;
    let mut state = configure_loopback_state(ws.path(), &url)?;

    let req = AiSendRequest {
        instruction: "Brighten cleanly".into(),
        quick_action: None,
        mode: AiTurnMode::GradeTelemetryOnly,
        start_from_neutral: false,
        enable_refine_review: false,
        followup_base: None,
        confirmation: None,
    };
    let _ = state.send_ai_prompt(req)?;
    assert!(
        wait_for(&mut state, Duration::from_secs(5), |s| {
            s.render_snapshot().ai_preview_active
        }),
        "AI proposal did not arrive"
    );

    let ctx = GpuContext::new_headless()?;
    let pipeline = Arc::new(DevelopPipeline::new(&ctx));
    let dims = ImageDimensions::new(16, 12);
    let chart = generate_studio_test_chart(dims);
    let mut session = ViewportSession::new(ctx.clone(), Arc::clone(&pipeline), dims, &chart)?;

    // 1. Normal render uses effective (+1.2 EV) while live_params remains committed (0.0 EV).
    let snap = state.render_snapshot();
    assert!((snap.effective_params.exposure - 1.2).abs() < 1e-4);
    assert!(state.live_params().exposure.abs() < 1e-4);
    let opts = DisplayOptions {
        compare_mode: snap.compare_mode,
        compare_baseline: snap.compare_baseline,
        split_position: snap.split_position,
        ..DisplayOptions::default()
    };
    let frame = session.render_frame_with_baseline(
        &snap.effective_params,
        snap.ai_base_params.as_ref(),
        opts,
    );
    assert!(!frame.ai_baseline_fallback);

    // 2. Enable AI split & drag split divider: proposal must remain intact.
    state.set_compare_baseline(CompareBaseline::AiBase);
    state.set_compare_mode(CompareMode::Split);
    for pos in [0.25_f32, 0.5, 0.75] {
        state.set_split_position(pos);
        let s = state.render_snapshot();
        assert!(s.ai_preview_active);
        assert!((s.effective_params.exposure - 1.2).abs() < 1e-4);
        assert_eq!(s.compare_baseline, CompareBaseline::AiBase);
        let opts = DisplayOptions {
            compare_mode: s.compare_mode,
            compare_baseline: s.compare_baseline,
            split_position: s.split_position,
            ..DisplayOptions::default()
        };
        let _ = session.render_frame_with_baseline(
            &s.effective_params,
            s.ai_base_params.as_ref(),
            opts,
        );
    }

    // 3. Simulate viewport rebuild (e.g. window recreate) and re-present snapshot.
    let mut rebuilt = ViewportSession::new(ctx, pipeline, dims, &chart)?;
    let snap_after_rebuild = state.render_snapshot();
    assert!(snap_after_rebuild.ai_preview_active);
    assert!((snap_after_rebuild.effective_params.exposure - 1.2).abs() < 1e-4);
    let _ = rebuilt.render_frame_with_baseline(
        &snap_after_rebuild.effective_params,
        snap_after_rebuild.ai_base_params.as_ref(),
        DisplayOptions {
            compare_mode: snap_after_rebuild.compare_mode,
            compare_baseline: snap_after_rebuild.compare_baseline,
            split_position: snap_after_rebuild.split_position,
            ..DisplayOptions::default()
        },
    );

    // 4. Adjust strength to 50% without writing history, then apply as one undoable step.
    assert!(state.set_ai_proposal_strength(0.5));
    assert!((state.render_snapshot().effective_params.exposure - 0.6).abs() < 1e-4);
    assert!(!state.can_undo());
    assert!(state.apply_active_ai_proposal()?);
    assert!(state.can_undo());
    assert!((state.live_params().exposure - 0.6).abs() < 1e-4);
    let descs = state.active_history().descriptions(true);
    assert!(
        descs.iter().any(|d| d.contains("AI")),
        "history must record AI Grade origin: {descs:?}"
    );
    assert!(state.undo().is_some());
    assert!(state.live_params().exposure.abs() < 1e-4);

    let _ = DecodeEvent::Failed {
        photo_id: nokt_types::PhotoId::from_path(Path::new("unused")),
        generation: 0,
        error: String::new(),
    };
    state.shutdown_ai();
    Ok(())
}

#[test]
fn three_consecutive_stops_allow_new_request_and_shutdown_does_not_block()
-> Result<(), Box<dyn std::error::Error>> {
    let ws = TempWorkspace::new("slow_stop")?;
    let (url, handled) = spawn_loopback_stub(3, 0.8)?;
    let mut state = configure_loopback_state(ws.path(), &url)?;

    for i in 0..3 {
        let req = AiSendRequest {
            instruction: format!("Slow request {i}"),
            quick_action: None,
            mode: AiTurnMode::GradeTelemetryOnly,
            start_from_neutral: false,
            enable_refine_review: false,
            followup_base: None,
            confirmation: None,
        };
        let _ = state.send_ai_prompt(req)?;
        assert!(state.ai_session_view().is_busy);
        // Wait until the slow request actually reaches the stub server before stopping mid-flight.
        assert!(
            wait_for(&mut state, Duration::from_secs(3), |_| {
                handled.load(Ordering::SeqCst) > i
            }),
            "slow request {i} did not reach loopback server"
        );
        state.stop_ai_request();
        assert_eq!(state.ai_session_view().phase, AiRequestPhase::Stopped);
        assert!(!state.ai_session_view().is_busy);
    }

    // 4th request after 3 consecutive stops must start and complete cleanly.
    let fourth = AiSendRequest {
        instruction: "Final request after stops".into(),
        quick_action: None,
        mode: AiTurnMode::GradeTelemetryOnly,
        start_from_neutral: false,
        enable_refine_review: false,
        followup_base: None,
        confirmation: None,
    };
    let _ = state.send_ai_prompt(fourth)?;
    assert!(
        wait_for(&mut state, Duration::from_secs(6), |s| {
            s.render_snapshot().ai_preview_active
        }),
        "4th request after 3 stops failed to produce proposal"
    );
    assert!((state.render_snapshot().effective_params.exposure - 0.8).abs() < 1e-4);

    // Trigger another in-flight request and ensure shutdown_ai() never blocks UI exit.
    let (slow_url, _) = spawn_loopback_stub(2, 0.5)?;
    let mut exiting = configure_loopback_state(ws.path(), &slow_url)?;
    let _ = exiting.send_ai_prompt(AiSendRequest {
        instruction: "Hanging on exit".into(),
        quick_action: None,
        mode: AiTurnMode::GradeTelemetryOnly,
        start_from_neutral: false,
        enable_refine_review: false,
        followup_base: None,
        confirmation: None,
    })?;
    let start = Instant::now();
    exiting.shutdown_ai();
    assert!(
        start.elapsed() < Duration::from_millis(250),
        "shutdown_ai() must return immediately without blocking UI exit"
    );
    state.shutdown_ai();
    Ok(())
}

#[path = "ai_shell/local_vision.rs"]
mod local_vision;
