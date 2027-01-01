use super::*;
use crate::config::{AiAuthKind, AiEndpointMode};
use crate::prompt::QuickAction;
use crate::providers::tests::ScriptedTransport;
use crate::transport::HttpResponse;
use std::sync::Arc;

fn profile(protocol: AiProtocol) -> AiProfile {
    AiProfile {
        id: "p".into(),
        name: "P".into(),
        protocol,
        endpoint_mode: AiEndpointMode::BaseUrl,
        base_url: "https://api.example.com/v1".into(),
        auth: AiAuthKind::Bearer,
        revision: 1,
        ..AiProfile::default()
    }
}

fn ok_chat(body: &str) -> HttpResponse {
    HttpResponse {
        status: 200,
        headers: Vec::new(),
        body: body.as_bytes().to_vec(),
    }
}

fn run(
    profile: &AiProfile,
    transport: &dyn HttpTransport,
    cancel: &CancelFn,
    streaming: bool,
    on_delta: &mut dyn FnMut(&str),
) -> Result<TurnResponse, AiError> {
    let params = nokt_types::EditParams::neutral();
    let caps = AiModelCapabilities::unknown();
    let secret = SecretValue::new("test-secret".into());
    let mut status = |_s: TurnStatus| {};
    let mut request = TurnRequest {
        profile,
        model_id: "m",
        secret: Some(&secret),
        session_id: None,
        instruction: "brighter",
        quick_action: None,
        mode: TurnMode::GradeTelemetryOnly,
        start_from_neutral: false,
        telemetry: None,
        current_params: &params,
        exif: None,
        history: &[],
        editable_mask_aliases: &[],
        max_history_turns: 6,
        style_reference: None,
        image_jpeg: None,
        preferred_output_mode: AiOutputMode::Auto,
        capabilities: &caps,
        streaming,
        deadline: Instant::now() + std::time::Duration::from_secs(5),
        transport,
        cancel,
        on_delta,
        on_status: &mut status,
    };
    send_turn(&mut request)
}

#[test]
fn retries_once_on_format_rejection_then_succeeds() -> Result<(), AiError> {
    let transport = ScriptedTransport::new(vec![
        Ok(HttpResponse {
            status: 400,
            headers: Vec::new(),
            body: b"{\"error\":{\"message\":\"response_format json_schema is not supported\"}}"
                .to_vec(),
        }),
        Ok(ok_chat(
            r#"{"choices":[{"message":{"content":"{\"version\":1,\"explanation\":\"ok\",\"patch\":{\"exposure\":{\"add\":0.3}}}"},"finish_reason":"stop"}]}"#,
        )),
    ]);
    let p = profile(AiProtocol::OpenAiChat);
    let cancel: CancelFn = Arc::new(|| false);
    let mut delta = |_t: &str| {};
    let response = run(&p, &transport, &cancel, false, &mut delta)?;
    assert_eq!(response.output_mode_used, AiOutputMode::StructuredTool);
    assert!(response.reply.patch.is_some());
    let requests = transport
        .requests
        .lock()
        .map_err(|_| AiError::Io("lock".into()))?;
    assert_eq!(requests.len(), 2);
    let first: serde_json::Value =
        serde_json::from_slice(requests[0].body.as_deref().unwrap_or_default())
            .map_err(|_| AiError::InvalidJson("req".into()))?;
    let second: serde_json::Value =
        serde_json::from_slice(requests[1].body.as_deref().unwrap_or_default())
            .map_err(|_| AiError::InvalidJson("req".into()))?;
    assert_eq!(first["response_format"]["type"], "json_schema");
    assert!(second.get("tools").is_some());
    assert!(second.get("response_format").is_none());
    Ok(())
}

#[test]
fn non_format_http_error_is_not_retried() {
    let transport = ScriptedTransport::new(vec![Ok(HttpResponse {
        status: 401,
        headers: Vec::new(),
        body: Vec::new(),
    })]);
    let p = profile(AiProtocol::OpenAiChat);
    let cancel: CancelFn = Arc::new(|| false);
    let mut delta = |_t: &str| {};
    let err = run(&p, &transport, &cancel, false, &mut delta);
    assert_eq!(err, Err(AiError::Auth { status: 401 }));
    if let Ok(requests) = transport.requests.lock() {
        assert_eq!(requests.len(), 1);
    }
}

#[test]
fn mode_sequence_respects_capabilities_and_protocol_limits() {
    let p = profile(AiProtocol::OpenAiChat);
    let caps = AiModelCapabilities::unknown();
    assert_eq!(
        output_mode_sequence(&p, AiOutputMode::Auto, &caps),
        vec![
            AiOutputMode::NativeStrictSchema,
            AiOutputMode::StructuredTool,
            AiOutputMode::JsonMode,
            AiOutputMode::PlainJsonText
        ]
    );
    let mut caps2 = AiModelCapabilities::unknown();
    caps2.strict_schema = crate::config::AiCapability::Unsupported;
    caps2.structured_tool = crate::config::AiCapability::Unsupported;
    assert_eq!(
        output_mode_sequence(&p, AiOutputMode::Auto, &caps2),
        vec![AiOutputMode::JsonMode, AiOutputMode::PlainJsonText]
    );
    let lm = profile(AiProtocol::LmStudioNative);
    assert_eq!(
        output_mode_sequence(&lm, AiOutputMode::Auto, &caps),
        vec![AiOutputMode::PlainJsonText]
    );
}

#[test]
fn vision_mode_requires_usable_vision_and_image() {
    let p = profile(AiProtocol::OpenAiChat);
    let transport = ScriptedTransport::new(Vec::new());
    let cancel: CancelFn = Arc::new(|| false);
    let params = nokt_types::EditParams::neutral();
    let mut caps = AiModelCapabilities::unknown();
    caps.vision = crate::config::AiCapability::Unsupported;
    let mut status = |_s: TurnStatus| {};
    let mut delta = |_t: &str| {};
    let mut request = TurnRequest {
        profile: &p,
        model_id: "m",
        secret: Some(&SecretValue::new("k".into())),
        session_id: None,
        instruction: "x",
        quick_action: Some(QuickAction::AutoBalance),
        mode: TurnMode::GradeWithVision,
        start_from_neutral: false,
        telemetry: None,
        current_params: &params,
        exif: None,
        history: &[],
        editable_mask_aliases: &[],
        max_history_turns: 6,
        style_reference: None,
        image_jpeg: Some(b"jpeg"),
        preferred_output_mode: AiOutputMode::Auto,
        capabilities: &caps,
        streaming: false,
        deadline: Instant::now() + std::time::Duration::from_secs(1),
        transport: &transport,
        cancel: &cancel,
        on_delta: &mut delta,
        on_status: &mut status,
    };
    assert!(matches!(
        send_turn(&mut request),
        Err(AiError::Unsupported(_))
    ));
    caps.vision = crate::config::AiCapability::Unknown;
    let mut request2 = TurnRequest {
        profile: &p,
        model_id: "m",
        secret: Some(&SecretValue::new("k".into())),
        session_id: None,
        instruction: "x",
        quick_action: Some(QuickAction::AutoBalance),
        mode: TurnMode::GradeWithVision,
        start_from_neutral: false,
        telemetry: None,
        current_params: &params,
        exif: None,
        history: &[],
        editable_mask_aliases: &[],
        max_history_turns: 6,
        style_reference: None,
        image_jpeg: None,
        preferred_output_mode: AiOutputMode::Auto,
        capabilities: &caps,
        streaming: false,
        deadline: Instant::now() + std::time::Duration::from_secs(1),
        transport: &transport,
        cancel: &cancel,
        on_delta: &mut delta,
        on_status: &mut status,
    };
    assert!(matches!(send_turn(&mut request2), Err(AiError::Config(_))));
}
