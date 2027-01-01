use std::rc::Rc;

use nokt_state::AppState;
use nokt_state::ai::{
    AiEndpointClass, AiMessageRole, AiOutboundPreview, AiParamDiffItem, AiProposalVariant,
    AiProposalView, AiQualityHintSeverity, AiRequestPhase, AiSendBlocker, AiSettingsSnapshot,
    AiTurnMode,
};
use nokt_types::{CompareBaseline, CompareMode, UiLocale};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::slint_ui::{
    AiDiffRow, AiHintRow, AiMessageRow, AiModelRow, AiProfileRow, AiSession, DarkroomWindow,
};

use super::settings_sync::profile_to_row;

pub(super) fn current_turn_mode(window: &DarkroomWindow) -> AiTurnMode {
    match window.global::<AiSession>().get_input_mode() {
        1 => AiTurnMode::GradeTelemetryOnly,
        2 => AiTurnMode::DiagnoseWithVision,
        3 => AiTurnMode::DiagnoseTelemetryOnly,
        _ => AiTurnMode::GradeWithVision,
    }
}

pub(super) fn endpoint_badge(class: Option<AiEndpointClass>, zh: bool) -> (&'static str, bool) {
    match class {
        Some(AiEndpointClass::LocalEndpoint) => (if zh { "本机端点" } else { "Local" }, false),
        Some(AiEndpointClass::RemoteEndpoint) => (if zh { "远程端点" } else { "Remote" }, true),
        None => ("", false),
    }
}

pub(super) fn sync_ai_session(window: &DarkroomWindow, state: &AppState) {
    let zh = state.locale() == UiLocale::ZhCn;
    let view = state.ai_session_view();
    let render = state.render_snapshot();
    let ui = window.global::<AiSession>();

    ui.set_configured(view.configured);
    ui.set_profile_id(view.profile_id.clone().unwrap_or_default().into());
    ui.set_profile_name(view.profile_name.into());
    ui.set_model_id(view.model_id.clone().unwrap_or_default().into());
    let (badge, is_remote) = endpoint_badge(view.endpoint_class, zh);
    ui.set_endpoint_badge(badge.into());
    ui.set_endpoint_is_remote(is_remote);
    ui.set_target_host(view.target_host.into());
    ui.set_vision_usable(view.vision_usable);
    ui.set_text_usable(view.text_usable);

    let (phase_kind, phase_label, error_text) = phase_view(&view.phase, zh);
    ui.set_phase_kind(phase_kind);
    ui.set_phase_label(phase_label.into());
    ui.set_error_text(error_text.into());
    ui.set_streaming_text(view.streaming_text.into());
    ui.set_is_busy(view.is_busy);
    ui.set_quick_actions_visible(view.quick_actions_visible);
    ui.set_has_session(view.has_session);
    ui.set_can_restore_previous(view.can_restore_previous);

    let mode = current_turn_mode(window);
    let outbound = state.preview_ai_outbound(
        mode,
        ui.get_start_from_neutral(),
        ui.get_enable_refine_review(),
    );
    let effective_blocker = view.send_blocker.as_ref().or(outbound.blocker.as_ref());
    ui.set_send_blocked(effective_blocker.is_some());
    ui.set_send_blocker_text(
        effective_blocker
            .map(|b| blocker_text(b, zh))
            .unwrap_or_default()
            .into(),
    );
    ui.set_can_pin_reference(state.can_pin_ai_reference());
    ui.set_reference_name(outbound.reference_name.clone().unwrap_or_default().into());
    ui.set_outbound_summary(format_outbound_summary(&outbound, zh).into());

    let msgs: Vec<AiMessageRow> = view
        .messages
        .into_iter()
        .map(|m| AiMessageRow {
            role: match m.role {
                AiMessageRole::User => 0,
                AiMessageRole::Assistant => 1,
            },
            text: m.text.into(),
            is_error: m.is_error,
        })
        .collect();
    ui.set_messages(ModelRc::from(Rc::new(VecModel::from(msgs))));

    sync_proposal_card(&ui, view.proposal);

    let ai_split = render.has_active_ai_proposal
        && render.ai_preview_active
        && render.compare_baseline == CompareBaseline::AiBase
        && render.compare_mode == CompareMode::Split;
    ui.set_ai_split_active(ai_split);
    window.set_ai_compare(
        render.compare_baseline == CompareBaseline::AiBase && render.has_active_ai_proposal,
    );
    window.set_ai_proposal_active(render.has_active_ai_proposal && render.ai_preview_active);

    if let Some(snapshot) = state.ai_settings_snapshot() {
        sync_quick_pickers(window, snapshot, zh);
    }
    super::local_grade_actions::sync_local_grade(window, state);
}

fn sync_proposal_card(ui: &AiSession<'_>, proposal: Option<AiProposalView>) {
    let Some(proposal) = proposal else {
        ui.set_has_proposal(false);
        ui.set_proposal_stale(false);
        ui.set_proposal_preview(false);
        ui.set_proposal_can_apply(false);
        ui.set_proposal_can_save_snapshot(false);
        ui.set_proposal_diff_expanded(false);
        ui.set_hold_baseline(false);
        ui.set_baseline_fallback(false);
        ui.set_proposal_primary_diffs(ModelRc::default());
        ui.set_proposal_all_diffs(ModelRc::default());
        ui.set_proposal_hints(ModelRc::default());
        return;
    };

    ui.set_has_proposal(true);
    ui.set_proposal_stale(proposal.is_stale);
    let pct = (proposal.strength * 100.0).clamp(0.0, 100.0);
    ui.set_proposal_strength(pct);
    ui.set_proposal_strength_text(format!("{pct:.0}%").into());
    ui.set_proposal_preview(proposal.preview_enabled);
    ui.set_proposal_can_apply(proposal.can_apply);
    ui.set_proposal_can_save_snapshot(proposal.can_save_snapshot);
    ui.set_proposal_monochrome_switch(proposal.monochrome_switches_at_half);
    ui.set_proposal_has_refined(proposal.has_refined_variant);
    ui.set_proposal_has_alternatives(proposal.has_alternatives);
    ui.set_look_description(proposal.explanation.into());
    ui.set_proposal_variant(match proposal.active_variant {
        AiProposalVariant::Initial => 0,
        AiProposalVariant::Refined => 1,
        AiProposalVariant::Second => 2,
        AiProposalVariant::Third => 3,
    });
    ui.set_proposal_refine_note(proposal.refine_status_note.unwrap_or_default().into());
    ui.set_proposal_usage(proposal.usage_summary.unwrap_or_default().into());
    ui.set_proposal_primary_diffs(diff_rows(proposal.primary_diffs));
    ui.set_proposal_all_diffs(diff_rows(proposal.all_diffs));

    let hints: Vec<AiHintRow> = proposal
        .quality_hints
        .into_iter()
        .map(|h| AiHintRow {
            severity: match h.severity {
                AiQualityHintSeverity::Info => 0,
                AiQualityHintSeverity::Warning => 1,
            },
            text: h.text.into(),
        })
        .collect();
    ui.set_proposal_hints(ModelRc::from(Rc::new(VecModel::from(hints))));
}

fn diff_rows(items: Vec<AiParamDiffItem>) -> ModelRc<AiDiffRow> {
    let rows: Vec<AiDiffRow> = items
        .into_iter()
        .map(|d| AiDiffRow {
            field: d.field.into(),
            base_text: d.base_text.into(),
            effective_text: d.effective_text.into(),
            curve_replaced: d.is_curve_replacement,
            boundary: d.is_boundary_clamped,
        })
        .collect();
    ModelRc::from(Rc::new(VecModel::from(rows)))
}

fn phase_view(phase: &AiRequestPhase, zh: bool) -> (i32, &'static str, String) {
    match phase {
        AiRequestPhase::Idle => (0, "", String::new()),
        AiRequestPhase::WaitingForLinearRaw => (
            1,
            if zh {
                "等待 16-bit 线性预览…"
            } else {
                "Waiting for linear RAW preview…"
            },
            String::new(),
        ),
        AiRequestPhase::Preparing => (
            2,
            if zh {
                "正在分析画面与统计…"
            } else {
                "Analyzing image & telemetry…"
            },
            String::new(),
        ),
        AiRequestPhase::Connecting => (
            3,
            if zh {
                "正在连接模型…"
            } else {
                "Connecting to model…"
            },
            String::new(),
        ),
        AiRequestPhase::Generating => (
            4,
            if zh {
                "正在生成调色方案…"
            } else {
                "Generating grading proposal…"
            },
            String::new(),
        ),
        AiRequestPhase::Refining => (
            5,
            if zh {
                "正在精细复核…"
            } else {
                "Running refine review…"
            },
            String::new(),
        ),
        AiRequestPhase::Stopped => (6, if zh { "已停止" } else { "Stopped" }, String::new()),
        AiRequestPhase::Failed { message } => {
            (7, if zh { "请求失败" } else { "Failed" }, message.clone())
        }
    }
}

fn blocker_text(blocker: &AiSendBlocker, zh: bool) -> String {
    match blocker {
        AiSendBlocker::NoPhoto => if zh {
            "请先打开一张可编辑照片"
        } else {
            "Open an editable photo first"
        }
        .to_owned(),
        AiSendBlocker::NotConfigured | AiSendBlocker::NoProfile => if zh {
            "请先配置一个 AI 引擎连接"
        } else {
            "Configure an AI connection first"
        }
        .to_owned(),
        AiSendBlocker::NoModel => if zh {
            "请先在配置中填写或选择模型 ID"
        } else {
            "Select or enter a model ID first"
        }
        .to_owned(),
        AiSendBlocker::MissingSecret => if zh {
            "当前连接缺少凭据，请在设置中输入密钥或绑定环境变量"
        } else {
            "Missing credential for this connection"
        }
        .to_owned(),
        AiSendBlocker::InvalidEndpoint(msg) => msg.clone(),
        AiSendBlocker::InteractiveGestureActive => if zh {
            "请先完成或取消当前的拖动/裁剪手势"
        } else {
            "Finish or cancel the active drag or crop gesture first"
        }
        .to_owned(),
    }
}

fn format_outbound_summary(out: &AiOutboundPreview, zh: bool) -> String {
    let (badge, _) = endpoint_badge(out.endpoint_class, zh);
    let host = if out.target_host.is_empty() {
        "-"
    } else {
        out.target_host.as_str()
    };
    let model = out.model_id.as_deref().unwrap_or("-");
    let data = if out.reference_name.is_some() {
        if zh {
            format!(
                "当前图与参考图合成 {}px 预览及色调统计，不含参考图文件名与 EXIF",
                out.snapshot_long_edge
            )
        } else {
            format!(
                "Photo + reference in one {}px preview with tone statistics. No reference name or EXIF.",
                out.snapshot_long_edge
            )
        }
    } else if out.includes_image {
        if zh {
            format!(
                "{}px sRGB JPEG + 线性遥测（不含原片/GPS/路径）",
                out.snapshot_long_edge
            )
        } else {
            format!(
                "{}px sRGB JPEG + linear telemetry (no RAW/GPS/path)",
                out.snapshot_long_edge
            )
        }
    } else if zh {
        "仅开放参数与线性遥测（不发图像或历史附图）".to_owned()
    } else {
        "Open params & telemetry only (no image)".to_owned()
    };
    let exif = if out.includes_exif {
        if zh {
            "含四项曝光 EXIF"
        } else {
            "Exposure EXIF on"
        }
    } else if zh {
        "EXIF 关闭"
    } else {
        "EXIF off"
    };
    let refine = if out.includes_refine_review {
        if zh {
            " · 精细复核最多增加 4 轮"
        } else {
            " · up to 4 extra review stages"
        }
    } else {
        ""
    };
    if zh {
        format!("目标：{badge} {host} · 模型：{model}\n发送：{data} · {exif}{refine}")
    } else {
        format!("Target: {badge} {host} · Model: {model}\nPayload: {data} · {exif}{refine}")
    }
}

fn sync_quick_pickers(window: &DarkroomWindow, snapshot: &AiSettingsSnapshot, zh: bool) {
    let ui = window.global::<AiSession>();
    let profiles: Vec<AiProfileRow> = snapshot
        .profiles
        .iter()
        .map(|p| profile_to_row(p, zh))
        .collect();
    ui.set_profile_choices(ModelRc::from(Rc::new(VecModel::from(profiles))));

    let models: Vec<AiModelRow> = snapshot
        .active_profile()
        .map(|p| {
            let selected = p.selected_model_id.as_deref().unwrap_or_default();
            let mut ids: Vec<String> = p.models.iter().map(|m| m.id.clone()).collect();
            for avail in &p.available_models {
                if !ids.iter().any(|x| x == avail) {
                    ids.push(avail.clone());
                }
            }
            ids.into_iter()
                .map(|id| AiModelRow {
                    selected: id == selected,
                    label: id.clone().into(),
                    id: id.into(),
                })
                .collect()
        })
        .unwrap_or_default();
    ui.set_model_choices(ModelRc::from(Rc::new(VecModel::from(models))));
}
