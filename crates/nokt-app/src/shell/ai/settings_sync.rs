use std::rc::Rc;

use nokt_state::ai::{
    AiAuthKind, AiCapability, AiEndpointMode, AiGlobalSettings, AiModelCapabilities, AiModelConfig,
    AiOutputMode, AiPresetCategory, AiProfileDraft, AiProfileView, AiProtocol, AiRouteOptions,
    AiSecretState, AiSettingsSnapshot, AiTestKind, AiTestResult, AzureStyle, SecretInputChange,
    ai_provider_presets,
};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::slint_ui::{
    AiModelRow, AiPresetRow, AiProfileRow, AiSettings, AiTestStatusRow, DarkroomWindow, L10n,
};

use super::session_sync::endpoint_badge;

pub(super) fn populate_presets(window: &DarkroomWindow) {
    let zh = window.global::<L10n>().get_zh();
    let rows: Vec<AiPresetRow> = ai_provider_presets()
        .iter()
        .map(|preset| AiPresetRow {
            id: preset.id.into(),
            name: preset.name.into(),
            category: preset_category_label(preset.category, zh).into(),
            region_note: if zh {
                preset.region_note_zh.into()
            } else {
                preset.region_note_en.into()
            },
        })
        .collect();
    window
        .global::<AiSettings>()
        .set_presets(ModelRc::from(Rc::new(VecModel::from(rows))));
}

fn preset_category_label(category: AiPresetCategory, zh: bool) -> &'static str {
    match (category, zh) {
        (AiPresetCategory::NativeProtocol, true) => "原生协议",
        (AiPresetCategory::NativeProtocol, false) => "Native",
        (AiPresetCategory::CloudRoute, true) => "云平台",
        (AiPresetCategory::CloudRoute, false) => "Cloud",
        (AiPresetCategory::CompatibleGateway, true) => "兼容网关",
        (AiPresetCategory::CompatibleGateway, false) => "Gateway",
        (AiPresetCategory::SelfHosted, true) => "自建服务",
        (AiPresetCategory::SelfHosted, false) => "Self-hosted",
    }
}

pub(super) fn profile_to_row(p: &AiProfileView, zh: bool) -> AiProfileRow {
    let (badge, _) = endpoint_badge(p.endpoint_class, zh);
    let model = p.selected_model_id.as_deref().unwrap_or("-");
    AiProfileRow {
        id: p.id.clone().into(),
        name: if p.name.is_empty() {
            p.id.clone().into()
        } else {
            p.name.clone().into()
        },
        subtitle: format!("{model} · {}", p.target_host).into(),
        endpoint_badge: badge.into(),
        active: p.is_active,
    }
}

pub(super) fn apply_settings_snapshot(
    window: &DarkroomWindow,
    snapshot: &AiSettingsSnapshot,
    zh: bool,
    keep_editing_if_present: bool,
) {
    let ui = window.global::<AiSettings>();
    ui.set_config_path(snapshot.config_path.clone().into());
    ui.set_keyring_available(snapshot.keyring_available);
    let rows: Vec<AiProfileRow> = snapshot
        .profiles
        .iter()
        .map(|p| profile_to_row(p, zh))
        .collect();
    ui.set_profiles(ModelRc::from(Rc::new(VecModel::from(rows))));

    ui.set_global_exif_enabled(snapshot.global.exif_enabled);
    ui.set_global_snapshot_edge(match snapshot.global.snapshot_long_edge {
        512 => 0,
        1024 => 2,
        _ => 1,
    });
    ui.set_global_refine_default(snapshot.global.enable_refine_review);
    ui.set_global_history_turns(i32::from(snapshot.global.history_turns));
    ui.set_global_timeout_secs(snapshot.global.request_timeout_secs.to_string().into());

    let current_edit = ui.get_editing_profile_id().to_string();
    let target = if keep_editing_if_present && !current_edit.is_empty() {
        snapshot
            .profile(&current_edit)
            .or_else(|| snapshot.active_profile())
            .or_else(|| snapshot.profiles.first())
    } else {
        snapshot
            .active_profile()
            .or_else(|| snapshot.profiles.first())
    };
    if let Some(profile) = target {
        load_profile_into_draft(window, profile, zh);
    } else if !keep_editing_if_present {
        clear_draft_for_new_profile(window, zh);
    }
}

pub(super) fn load_profile_into_draft(window: &DarkroomWindow, profile: &AiProfileView, zh: bool) {
    let ui = window.global::<AiSettings>();
    ui.set_editing_profile_id(profile.id.clone().into());
    ui.set_draft_name(profile.name.clone().into());
    ui.set_draft_protocol(protocol_to_index(profile.protocol));
    ui.set_draft_endpoint_mode(match profile.endpoint_mode {
        AiEndpointMode::BaseUrl => 0,
        AiEndpointMode::FullRequestUrl => 1,
    });
    ui.set_draft_base_url(profile.base_url.clone().into());
    ui.set_draft_auth(auth_to_index(profile.auth));
    ui.set_draft_custom_header(profile.custom_header_name.clone().into());
    ui.set_draft_azure_style(match profile.route.azure_style {
        AzureStyle::V1Chat => 0,
        AzureStyle::V1Responses => 1,
        AzureStyle::LegacyChat => 2,
    });
    ui.set_draft_api_version(profile.route.api_version.clone().into());
    ui.set_draft_vertex_project(profile.route.vertex_project.clone().into());
    ui.set_draft_vertex_region(profile.route.vertex_region.clone().into());
    ui.set_draft_vertex_publisher(profile.route.vertex_publisher.clone().into());

    let selected_model = profile.selected_model_id.as_deref().unwrap_or_default();
    ui.set_draft_model_id(selected_model.into());
    ui.set_draft_models_list_url(profile.models_list_url.clone().unwrap_or_default().into());
    ui.set_draft_streaming(profile.streaming);
    ui.set_draft_timeout_secs(profile.timeout_secs.to_string().into());

    let model_cfg = profile.models.iter().find(|m| m.id == selected_model);
    ui.set_draft_output_mode(model_cfg.map_or(0, |m| output_mode_to_index(m.output_mode)));
    ui.set_draft_vision_cap(model_cfg.map_or(0, |m| cap_to_index(m.capabilities.vision)));
    ui.set_draft_tool_cap(model_cfg.map_or(0, |m| cap_to_index(m.capabilities.structured_tool)));
    ui.set_draft_model_edge(match model_cfg.and_then(|m| m.max_image_long_edge) {
        Some(512) => 1,
        Some(768) => 2,
        Some(1024) => 3,
        _ => 0,
    });

    ui.set_draft_remember_secret(profile.remember_secret);
    ui.set_draft_env_var(profile.env_var_name.clone().unwrap_or_default().into());
    // Never echo stored secrets back to the text box.
    ui.set_draft_secret_input("".into());
    let (label, has_secret) = secret_state_label(&profile.secret_state, zh);
    ui.set_draft_secret_state_label(label.into());
    ui.set_draft_has_secret(has_secret);
    set_discovered_models(window, &profile.available_models);
}

pub(super) fn clear_draft_for_new_profile(window: &DarkroomWindow, zh: bool) {
    let ui = window.global::<AiSettings>();
    ui.set_editing_profile_id("".into());
    ui.set_preset_note("".into());
    ui.set_draft_name("".into());
    ui.set_draft_protocol(0);
    ui.set_draft_endpoint_mode(0);
    ui.set_draft_base_url("".into());
    ui.set_draft_auth(2);
    ui.set_draft_custom_header("".into());
    ui.set_draft_azure_style(0);
    ui.set_draft_api_version("".into());
    ui.set_draft_vertex_project("".into());
    ui.set_draft_vertex_region("us-central1".into());
    ui.set_draft_vertex_publisher("google".into());
    ui.set_draft_model_id("".into());
    ui.set_draft_models_list_url("".into());
    ui.set_draft_streaming(true);
    ui.set_draft_timeout_secs("60".into());
    ui.set_draft_output_mode(0);
    ui.set_draft_vision_cap(0);
    ui.set_draft_tool_cap(0);
    ui.set_draft_model_edge(0);
    ui.set_draft_remember_secret(false);
    ui.set_draft_env_var("".into());
    ui.set_draft_secret_input("".into());
    ui.set_draft_secret_state_label(
        if zh {
            "未绑定密钥（默认仅会话）"
        } else {
            "No credential bound (session-only default)"
        }
        .into(),
    );
    ui.set_draft_has_secret(false);
    ui.set_discovered_models(ModelRc::default());
}

pub(super) fn set_discovered_models(window: &DarkroomWindow, models: &[String]) {
    let selected = window
        .global::<AiSettings>()
        .get_draft_model_id()
        .to_string();
    let rows: Vec<AiModelRow> = models
        .iter()
        .map(|id| AiModelRow {
            selected: id == &selected,
            label: id.clone().into(),
            id: id.clone().into(),
        })
        .collect();
    window
        .global::<AiSettings>()
        .set_discovered_models(ModelRc::from(Rc::new(VecModel::from(rows))));
}

pub(super) fn set_test_running(window: &DarkroomWindow, kind: AiTestKind) {
    let row = AiTestStatusRow {
        kind: super::test_kind_index(kind) as i32,
        running: true,
        has_result: false,
        ok: false,
        summary: SharedString::default(),
        detail: SharedString::default(),
    };
    assign_test_row(window, kind, row);
}

pub(super) fn set_test_result(window: &DarkroomWindow, kind: AiTestKind, result: &AiTestResult) {
    let row = AiTestStatusRow {
        kind: super::test_kind_index(kind) as i32,
        running: false,
        has_result: true,
        ok: result.ok,
        summary: format!("{} ({} ms)", result.summary, result.latency_ms).into(),
        detail: result.detail.clone().into(),
    };
    assign_test_row(window, kind, row);
}

pub(super) fn reset_running_tests(window: &DarkroomWindow) {
    let ui = window.global::<AiSettings>();
    for (getter, kind) in [
        (ui.get_test_endpoint(), AiTestKind::EndpointAndAuth),
        (ui.get_test_patch(), AiTestKind::StructuredPatch),
        (ui.get_test_vision(), AiTestKind::VisionColorPatch),
    ] {
        if getter.running {
            let mut cleared = getter;
            cleared.running = false;
            assign_test_row(window, kind, cleared);
        }
    }
}

fn assign_test_row(window: &DarkroomWindow, kind: AiTestKind, row: AiTestStatusRow) {
    let ui = window.global::<AiSettings>();
    match kind {
        AiTestKind::EndpointAndAuth => ui.set_test_endpoint(row),
        AiTestKind::StructuredPatch => ui.set_test_patch(row),
        AiTestKind::VisionColorPatch => ui.set_test_vision(row),
    }
}

pub(super) fn build_draft_from_ui(
    window: &DarkroomWindow,
    existing: Option<&AiProfileView>,
) -> (AiProfileDraft, SecretInputChange) {
    let ui = window.global::<AiSettings>();
    let id_str = ui.get_editing_profile_id().trim().to_owned();
    let model_id = ui.get_draft_model_id().trim().to_owned();
    let models = merge_model_override(&ui, existing, &model_id);
    let timeout_secs = ui
        .get_draft_timeout_secs()
        .trim()
        .parse::<u32>()
        .unwrap_or(60)
        .clamp(10, 180);
    let trim_opt = |s: SharedString| {
        let trimmed = s.trim().to_owned();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    };
    let draft = AiProfileDraft {
        id: if id_str.is_empty() {
            None
        } else {
            Some(id_str)
        },
        name: ui.get_draft_name().trim().to_owned(),
        protocol: index_to_protocol(ui.get_draft_protocol()),
        endpoint_mode: if ui.get_draft_endpoint_mode() == 1 {
            AiEndpointMode::FullRequestUrl
        } else {
            AiEndpointMode::BaseUrl
        },
        base_url: ui.get_draft_base_url().trim().to_owned(),
        auth: index_to_auth(ui.get_draft_auth()),
        custom_header_name: ui.get_draft_custom_header().trim().to_owned(),
        route: AiRouteOptions {
            azure_style: match ui.get_draft_azure_style() {
                1 => AzureStyle::V1Responses,
                2 => AzureStyle::LegacyChat,
                _ => AzureStyle::V1Chat,
            },
            api_version: ui.get_draft_api_version().trim().to_owned(),
            vertex_project: ui.get_draft_vertex_project().trim().to_owned(),
            vertex_region: ui.get_draft_vertex_region().trim().to_owned(),
            vertex_publisher: ui.get_draft_vertex_publisher().trim().to_owned(),
        },
        models,
        streaming: ui.get_draft_streaming(),
        timeout_secs,
        models_list_url: trim_opt(ui.get_draft_models_list_url()),
        remember_secret: ui.get_draft_remember_secret(),
        env_var_name: trim_opt(ui.get_draft_env_var()),
        selected_model_id: if model_id.is_empty() {
            None
        } else {
            Some(model_id)
        },
    };
    let secret_raw = ui.get_draft_secret_input().to_string();
    let secret_change = if secret_raw.trim().is_empty() {
        SecretInputChange::KeepExisting
    } else {
        SecretInputChange::Set(secret_raw.trim().to_owned())
    };
    (draft, secret_change)
}

fn merge_model_override(
    ui: &AiSettings<'_>,
    existing: Option<&AiProfileView>,
    model_id: &str,
) -> Vec<AiModelConfig> {
    let mut models = existing.map(|p| p.models.clone()).unwrap_or_default();
    if model_id.is_empty() {
        return models;
    }
    let output_mode = index_to_output_mode(ui.get_draft_output_mode());
    let vision_cap = index_to_cap(ui.get_draft_vision_cap());
    let tool_cap = index_to_cap(ui.get_draft_tool_cap());
    let model_edge = match ui.get_draft_model_edge() {
        1 => Some(512),
        2 => Some(768),
        3 => Some(1024),
        _ => None,
    };
    if let Some(entry) = models.iter_mut().find(|m| m.id == model_id) {
        entry.output_mode = output_mode;
        entry.capabilities.vision = vision_cap;
        entry.capabilities.structured_tool = tool_cap;
        entry.max_image_long_edge = model_edge;
    } else {
        let mut caps = AiModelCapabilities::unknown();
        caps.vision = vision_cap;
        caps.structured_tool = tool_cap;
        models.push(AiModelConfig {
            id: model_id.to_owned(),
            display_name: None,
            capabilities: caps,
            output_mode,
            timeout_secs: None,
            max_image_long_edge: model_edge,
        });
    }
    models
}

pub(super) fn build_global_from_ui(window: &DarkroomWindow) -> AiGlobalSettings {
    let ui = window.global::<AiSettings>();
    AiGlobalSettings {
        exif_enabled: ui.get_global_exif_enabled(),
        snapshot_long_edge: match ui.get_global_snapshot_edge() {
            0 => 512,
            2 => 1024,
            _ => 768,
        },
        enable_refine_review: ui.get_global_refine_default(),
        history_turns: ui.get_global_history_turns().clamp(0, 6) as u8,
        request_timeout_secs: ui
            .get_global_timeout_secs()
            .trim()
            .parse::<u32>()
            .unwrap_or(60)
            .clamp(10, 180),
    }
}

fn secret_state_label(state: &AiSecretState, zh: bool) -> (String, bool) {
    match state {
        AiSecretState::None => (
            if zh {
                "当前未绑定密钥"
            } else {
                "No credential bound"
            }
            .to_owned(),
            false,
        ),
        AiSecretState::Session => (
            if zh {
                "已绑定（仅本次会话内存）"
            } else {
                "Bound (session memory only)"
            }
            .to_owned(),
            true,
        ),
        AiSecretState::Keyring => (
            if zh {
                "已安全保存在系统凭据库"
            } else {
                "Stored in OS keyring"
            }
            .to_owned(),
            true,
        ),
        AiSecretState::Environment(var) => (
            if zh {
                format!("已绑定环境变量 ${var}")
            } else {
                format!("Bound to env var ${var}")
            },
            true,
        ),
        AiSecretState::MissingEnvironment(var) => (
            if zh {
                format!("环境变量 ${var} 未设置")
            } else {
                format!("Env var ${var} is not set")
            },
            false,
        ),
    }
}

pub(super) fn protocol_to_index(p: AiProtocol) -> i32 {
    AiProtocol::ALL.iter().position(|&x| x == p).unwrap_or(0) as i32
}

fn index_to_protocol(idx: i32) -> AiProtocol {
    usize::try_from(idx)
        .ok()
        .and_then(|i| AiProtocol::ALL.get(i).copied())
        .unwrap_or_default()
}

pub(super) fn auth_to_index(a: AiAuthKind) -> i32 {
    AiAuthKind::ALL.iter().position(|&x| x == a).unwrap_or(0) as i32
}

fn index_to_auth(idx: i32) -> AiAuthKind {
    usize::try_from(idx)
        .ok()
        .and_then(|i| AiAuthKind::ALL.get(i).copied())
        .unwrap_or_default()
}

fn output_mode_to_index(mode: AiOutputMode) -> i32 {
    match mode {
        AiOutputMode::Auto => 0,
        AiOutputMode::NativeStrictSchema => 1,
        AiOutputMode::StructuredTool => 2,
        AiOutputMode::JsonMode => 3,
        AiOutputMode::PlainJsonText => 4,
    }
}

fn index_to_output_mode(idx: i32) -> AiOutputMode {
    match idx {
        1 => AiOutputMode::NativeStrictSchema,
        2 => AiOutputMode::StructuredTool,
        3 => AiOutputMode::JsonMode,
        4 => AiOutputMode::PlainJsonText,
        _ => AiOutputMode::Auto,
    }
}

fn cap_to_index(cap: AiCapability) -> i32 {
    match cap {
        AiCapability::Unknown => 0,
        AiCapability::Verified => 1,
        AiCapability::Unsupported => 2,
        AiCapability::UserSpecified => 3,
    }
}

fn index_to_cap(idx: i32) -> AiCapability {
    match idx {
        1 => AiCapability::Verified,
        2 => AiCapability::Unsupported,
        3 => AiCapability::UserSpecified,
        _ => AiCapability::Unknown,
    }
}
