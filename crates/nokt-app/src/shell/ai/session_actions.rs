use std::sync::Arc;

use nokt_state::ai::{AiActionError, AiFollowUpBaseChoice, AiQuickAction, AiSendRequest};
use nokt_types::{CompareBaseline, CompareMode};
use slint::{ComponentHandle, Model};

use crate::slint_ui::{AiSession, DarkroomWindow, L10n};

use super::session_sync::{current_turn_mode, sync_ai_session};
use super::{SharedAiTracker, SharedSession, SharedState, notice};
use crate::shell::rendering::{present_from_state, sync_and_render};

pub(super) fn localize_action_error(err: &AiActionError, zh: bool) -> String {
    if !zh {
        return err.to_string();
    }
    match err {
        AiActionError::NoActivePhoto => "请先打开一张可编辑照片".into(),
        AiActionError::NotConfigured | AiActionError::NoProfile => "请先配置 AI 引擎连接".into(),
        AiActionError::NoModel => "请先选择或手填模型 ID".into(),
        AiActionError::MissingSecret => "当前连接缺少凭据，请在设置中补充密钥".into(),
        AiActionError::Endpoint(msg) => msg.clone(),
        AiActionError::InteractiveGestureActive => "请先完成或取消当前的拖动/裁剪手势".into(),
        AiActionError::EmptyInstruction => "请输入调色指令或选择快捷动作".into(),
        AiActionError::InstructionTooLong => "指令超出 4000 字符上限".into(),
        AiActionError::FollowUpChoiceRequired => "请选择继续当前提案或从已提交重新开始".into(),
        AiActionError::RemoteVisionConfirmationRequired => "请先确认向该远程端点发送预览图".into(),
        AiActionError::VisionUnsupported => "当前模型不支持看图，请改用仅数据模式".into(),
        AiActionError::TextUnsupported => "当前模型不支持文本对话".into(),
        AiActionError::NoActiveProposal => "当前没有可用的 AI 提案".into(),
        AiActionError::ProposalStale => "提案已过期，无法应用或存快照".into(),
        AiActionError::PreviewDisabled => "请先开启预览再应用提案".into(),
        AiActionError::InvalidArgument(msg) => msg.clone(),
        AiActionError::SourceNotReady => "源图像尚未就绪".into(),
    }
}

fn submit_request(
    window: &DarkroomWindow,
    state: &SharedState,
    session_slot: &SharedSession,
    tracker: &SharedAiTracker,
    mut req: AiSendRequest,
    clear_draft_on_ok: bool,
) {
    let zh = window.global::<L10n>().get_zh();
    let ui = window.global::<AiSession>();
    let Ok(mut s) = state.lock() else {
        return;
    };
    if req.confirmation.is_some()
        && (req.mode != current_turn_mode(window)
            || req.start_from_neutral != ui.get_start_from_neutral()
            || req.enable_refine_review != ui.get_enable_refine_review())
    {
        ui.set_followup_confirm_open(false);
        ui.set_remote_vision_confirm_open(false);
        notice(
            window,
            if zh {
                "发送选项已变更，请重新发送"
            } else {
                "Send options changed. Please send again."
            },
            true,
        );
        return;
    }
    match s.send_ai_prompt(req.clone()) {
        Ok(_req_id) => {
            if let Ok(mut t) = tracker.lock() {
                t.pending_send = None;
            }
            ui.set_followup_confirm_open(false);
            ui.set_remote_vision_confirm_open(false);
            if clear_draft_on_ok {
                ui.set_prompt_draft("".into());
            }
            sync_ai_session(window, &s);
            present_from_state(window, session_slot, &s);
        }
        Err(AiActionError::FollowUpChoiceRequired) => {
            if let Ok(mut t) = tracker.lock() {
                let Some(context) = s.ai_send_confirmation(false) else {
                    return;
                };
                req.confirmation = Some(context);
                t.pending_send = Some(req);
            }
            ui.set_remote_vision_confirm_open(false);
            ui.set_followup_confirm_open(true);
        }
        Err(AiActionError::RemoteVisionConfirmationRequired) => {
            let Some(context) = s.ai_send_confirmation(true) else {
                return;
            };
            let reference = s
                .preview_ai_outbound(req.mode, req.start_from_neutral, req.enable_refine_review)
                .reference_name;
            ui.set_confirm_reference_name(
                if req.quick_action == Some(AiQuickAction::DiagnoseOnly) {
                    String::new()
                } else {
                    reference.unwrap_or_default()
                }
                .into(),
            );
            ui.set_remote_vision_host(context.target_host().into());
            ui.set_remote_vision_edge(context.long_edge() as i32);
            req.confirmation = Some(context);
            let Ok(mut t) = tracker.lock() else {
                return;
            };
            t.pending_send = Some(req);
            drop(t);
            ui.set_followup_confirm_open(false);
            ui.set_remote_vision_confirm_open(true);
        }
        Err(err) => {
            ui.set_followup_confirm_open(false);
            ui.set_remote_vision_confirm_open(false);
            notice(window, localize_action_error(&err, zh), true);
            sync_ai_session(window, &s);
        }
    }
}

pub(super) fn bind(
    window: &DarkroomWindow,
    state: &SharedState,
    session_slot: &SharedSession,
    tracker: &SharedAiTracker,
) {
    bind_header_controls(window, state, session_slot);
    bind_reference(window, state);
    bind_prompt_and_confirmations(window, state, session_slot, tracker);
    bind_session_lifecycle(window, state, session_slot);
}

fn bind_reference(window: &DarkroomWindow, state: &SharedState) {
    let ui = window.global::<AiSession>();
    let st = Arc::clone(state);
    let weak = window.as_weak();
    ui.on_pin_reference(move || {
        if let Some(app) = weak.upgrade()
            && let Ok(mut s) = st.lock()
        {
            let zh = app.global::<L10n>().get_zh();
            match s.pin_ai_reference() {
                Ok(()) => notice(
                    &app,
                    if zh {
                        "已固定当前效果。切到目标照片后，点击参考调色。"
                    } else {
                        "Look pinned. Switch photos and choose Match."
                    },
                    false,
                ),
                Err(err) => notice(&app, localize_action_error(&err, zh), true),
            }
            sync_ai_session(&app, &s);
        }
    });
    let weak = window.as_weak();
    let st = Arc::clone(state);
    ui.on_clear_reference(move || {
        if let Some(app) = weak.upgrade()
            && let Ok(mut s) = st.lock()
        {
            s.clear_ai_reference();
            sync_ai_session(&app, &s);
        }
    });
}

fn bind_header_controls(
    window: &DarkroomWindow,
    state: &SharedState,
    session_slot: &SharedSession,
) {
    let ui = window.global::<AiSession>();

    let weak = window.as_weak();
    ui.on_open_ai_settings(move || {
        if let Some(app) = weak.upgrade() {
            app.set_settings_page(1);
            app.set_settings_open(true);
        }
    });

    let weak = window.as_weak();
    ui.on_blur_inputs(move || {
        if let Some(app) = weak.upgrade() {
            app.global::<AiSession>().set_text_input_focused(false);
            app.invoke_restore_window_focus();
        }
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session_slot);
    ui.on_select_profile(move |id| {
        if let Some(app) = weak.upgrade()
            && let Ok(mut s) = st.lock()
        {
            s.select_active_ai_profile(id.as_str());
            sync_and_render(&app, &s, &gpu);
        }
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session_slot);
    ui.on_select_model(move |id| {
        if let Some(app) = weak.upgrade()
            && let Ok(mut s) = st.lock()
        {
            s.select_active_ai_model(id.as_str());
            sync_and_render(&app, &s, &gpu);
        }
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    ui.on_mode_changed(move || {
        if let Some(app) = weak.upgrade()
            && let Ok(s) = st.lock()
        {
            sync_ai_session(&app, &s);
        }
    });
}

fn bind_prompt_and_confirmations(
    window: &DarkroomWindow,
    state: &SharedState,
    session_slot: &SharedSession,
    tracker: &SharedAiTracker,
) {
    let ui = window.global::<AiSession>();

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session_slot);
    let tr = Arc::clone(tracker);
    ui.on_send_prompt(move |text| {
        let Some(app) = weak.upgrade() else { return };
        let ai = app.global::<AiSession>();
        let req = AiSendRequest {
            instruction: text.to_string(),
            quick_action: None,
            mode: current_turn_mode(&app),
            start_from_neutral: ai.get_start_from_neutral(),
            enable_refine_review: ai.get_enable_refine_review(),
            followup_base: None,
            confirmation: None,
        };
        submit_request(&app, &st, &gpu, &tr, req, true);
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session_slot);
    let tr = Arc::clone(tracker);
    ui.on_quick_action(move |idx| {
        let Some(app) = weak.upgrade() else { return };
        let Some(action) = usize::try_from(idx)
            .ok()
            .and_then(|i| AiQuickAction::ALL.get(i).copied())
        else {
            return;
        };
        let ai = app.global::<AiSession>();
        let req = AiSendRequest {
            instruction: String::new(),
            quick_action: Some(action),
            mode: current_turn_mode(&app),
            start_from_neutral: ai.get_start_from_neutral(),
            enable_refine_review: ai.get_enable_refine_review(),
            followup_base: None,
            confirmation: None,
        };
        submit_request(&app, &st, &gpu, &tr, req, false);
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session_slot);
    let tr = Arc::clone(tracker);
    ui.on_confirm_followup(move |choice| {
        let Some(app) = weak.upgrade() else { return };
        let pending = tr.lock().ok().and_then(|mut t| t.pending_send.take());
        let Some(mut req) = pending else {
            app.global::<AiSession>().set_followup_confirm_open(false);
            return;
        };
        req.followup_base = Some(if choice == 1 {
            AiFollowUpBaseChoice::RestartFromCommitted
        } else {
            AiFollowUpBaseChoice::ContinueCurrentProposal
        });
        let clear = req.quick_action.is_none();
        submit_request(&app, &st, &gpu, &tr, req, clear);
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session_slot);
    let tr = Arc::clone(tracker);
    ui.on_confirm_remote_vision(move || {
        let Some(app) = weak.upgrade() else { return };
        let pending = tr.lock().ok().and_then(|mut t| t.pending_send.take());
        let Some(req) = pending else {
            app.global::<AiSession>()
                .set_remote_vision_confirm_open(false);
            return;
        };

        let clear = req.quick_action.is_none();
        submit_request(&app, &st, &gpu, &tr, req, clear);
    });

    let weak = window.as_weak();
    let tr = Arc::clone(tracker);
    ui.on_dismiss_confirmations(move || {
        if let Ok(mut t) = tr.lock() {
            t.pending_send = None;
        }
        if let Some(app) = weak.upgrade() {
            let ai = app.global::<AiSession>();
            ai.set_followup_confirm_open(false);
            ai.set_remote_vision_confirm_open(false);
        }
    });
}

fn bind_session_lifecycle(
    window: &DarkroomWindow,
    state: &SharedState,
    session_slot: &SharedSession,
) {
    let ui = window.global::<AiSession>();

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session_slot);
    ui.on_stop_request(move || {
        if let Some(app) = weak.upgrade()
            && let Ok(mut s) = st.lock()
        {
            s.stop_ai_request();
            sync_ai_session(&app, &s);
            present_from_state(&app, &gpu, &s);
        }
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session_slot);
    ui.on_clear_session(move || {
        if let Some(app) = weak.upgrade()
            && let Ok(mut s) = st.lock()
        {
            s.clear_ai_session();
            if s.compare_baseline() == CompareBaseline::AiBase {
                s.set_compare_baseline(CompareBaseline::Original);
                s.set_compare_mode(CompareMode::After);
            }
            sync_and_render(&app, &s, &gpu);
        }
    });

    let weak = window.as_weak();
    ui.on_edit_message(move |idx| {
        if let Some(app) = weak.upgrade() {
            let ai = app.global::<AiSession>();
            if let Ok(i) = usize::try_from(idx)
                && let Some(row) = ai.get_messages().row_data(i)
            {
                ai.set_prompt_draft(row.text);
            }
        }
    });
}
