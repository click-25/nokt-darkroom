use std::sync::Arc;

use nokt_state::ai::AiProposalVariant;
use nokt_types::{CompareBaseline, CompareMode};
use slint::ComponentHandle;

use crate::slint_ui::{AiSession, DarkroomWindow, L10n};

use super::session_actions::localize_action_error;
use super::session_sync::sync_ai_session;
use super::{SharedSession, SharedState, notice};
use crate::shell::rendering::{present_from_state, sync_and_render};

pub(super) fn bind(window: &DarkroomWindow, state: &SharedState, session_slot: &SharedSession) {
    bind_preview_and_compare(window, state, session_slot);
    bind_commit_and_variants(window, state, session_slot);
}

fn bind_preview_and_compare(
    window: &DarkroomWindow,
    state: &SharedState,
    session_slot: &SharedSession,
) {
    let ui = window.global::<AiSession>();

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session_slot);
    ui.on_strength_changed(move |pct| {
        if let Some(app) = weak.upgrade()
            && let Ok(mut s) = st.lock()
            && s.set_ai_proposal_strength(pct / 100.0)
        {
            sync_ai_session(&app, &s);
            present_from_state(&app, &gpu, &s);
        }
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session_slot);
    ui.on_strength_reset(move || {
        if let Some(app) = weak.upgrade()
            && let Ok(mut s) = st.lock()
            && s.set_ai_proposal_strength(1.0)
        {
            sync_ai_session(&app, &s);
            present_from_state(&app, &gpu, &s);
        }
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session_slot);
    ui.on_toggle_preview(move || {
        let Some(app) = weak.upgrade() else { return };
        let next = !app.global::<AiSession>().get_proposal_preview();
        if let Ok(mut s) = st.lock()
            && s.set_ai_proposal_preview(next)
        {
            if !next && s.compare_baseline() == CompareBaseline::AiBase {
                s.set_compare_baseline(CompareBaseline::Original);
                s.set_compare_mode(CompareMode::After);
            }
            sync_and_render(&app, &s, &gpu);
        }
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session_slot);
    ui.on_toggle_ai_split(move || {
        if let Some(app) = weak.upgrade()
            && let Ok(mut s) = st.lock()
        {
            let is_ai_split = s.compare_baseline() == CompareBaseline::AiBase
                && s.compare_mode() == CompareMode::Split;
            if is_ai_split {
                s.set_compare_baseline(CompareBaseline::Original);
                s.set_compare_mode(CompareMode::After);
            } else {
                s.set_compare_baseline(CompareBaseline::AiBase);
                s.set_compare_mode(CompareMode::Split);
            }
            sync_and_render(&app, &s, &gpu);
        }
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session_slot);
    ui.on_hold_baseline_changed(move |held| {
        if let Some(app) = weak.upgrade() {
            app.global::<AiSession>().set_hold_baseline(held);
            if let Ok(s) = st.lock() {
                present_from_state(&app, &gpu, &s);
            }
        }
    });
}

fn bind_commit_and_variants(
    window: &DarkroomWindow,
    state: &SharedState,
    session_slot: &SharedSession,
) {
    let ui = window.global::<AiSession>();

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session_slot);
    ui.on_select_variant(move |idx| {
        let variant = match idx {
            0 => AiProposalVariant::Initial,
            1 => AiProposalVariant::Refined,
            2 => AiProposalVariant::Second,
            3 => AiProposalVariant::Third,
            _ => return,
        };
        if let Some(app) = weak.upgrade()
            && let Ok(mut s) = st.lock()
            && s.select_ai_proposal_variant(variant)
        {
            sync_ai_session(&app, &s);
            present_from_state(&app, &gpu, &s);
        }
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session_slot);
    ui.on_restore_previous(move || {
        if let Some(app) = weak.upgrade()
            && let Ok(mut s) = st.lock()
            && s.restore_previous_ai_proposal()
        {
            sync_and_render(&app, &s, &gpu);
        }
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session_slot);
    ui.on_apply_proposal(move || {
        let Some(app) = weak.upgrade() else { return };
        let zh = app.global::<L10n>().get_zh();
        if let Ok(mut s) = st.lock() {
            match s.apply_active_ai_proposal() {
                Ok(true) => {
                    if s.compare_baseline() == CompareBaseline::AiBase {
                        s.set_compare_baseline(CompareBaseline::Original);
                        s.set_compare_mode(CompareMode::After);
                    }
                    sync_and_render(&app, &s, &gpu);
                    notice(
                        &app,
                        if zh {
                            "已将 AI 方案应用为单步历史（可一步撤销）"
                        } else {
                            "Applied AI proposal as a single undoable step"
                        },
                        false,
                    );
                }
                Ok(false) => notice(
                    &app,
                    if zh {
                        "当前强度与已提交参数无差异，未写入历史"
                    } else {
                        "No effective diff; nothing committed"
                    },
                    false,
                ),
                Err(err) => notice(&app, localize_action_error(&err, zh), true),
            }
        }
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session_slot);
    ui.on_save_snapshot(move || {
        let Some(app) = weak.upgrade() else { return };
        let zh = app.global::<L10n>().get_zh();
        if let Ok(mut s) = st.lock() {
            match s.save_active_ai_proposal_snapshot() {
                Ok(added) if added > 0 => {
                    sync_and_render(&app, &s, &gpu);
                    notice(
                        &app,
                        if zh {
                            "已将当前 AI 效果存为快照（未修改历史与已提交编辑）"
                        } else {
                            "Saved AI preview as snapshot (history unchanged)"
                        },
                        false,
                    );
                }
                Ok(_) => notice(
                    &app,
                    if zh {
                        "当前无差异，未新增快照"
                    } else {
                        "No effective diff to snapshot"
                    },
                    false,
                ),
                Err(err) => notice(&app, localize_action_error(&err, zh), true),
            }
        }
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session_slot);
    ui.on_discard_proposal(move || {
        if let Some(app) = weak.upgrade()
            && let Ok(mut s) = st.lock()
        {
            let _ = s.discard_active_ai_proposal();
            if s.compare_baseline() == CompareBaseline::AiBase {
                s.set_compare_baseline(CompareBaseline::Original);
                s.set_compare_mode(CompareMode::After);
            }
            sync_and_render(&app, &s, &gpu);
        }
    });
}
