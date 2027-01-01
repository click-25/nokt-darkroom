use std::sync::Arc;

use nokt_state::AppState;
use nokt_state::ai::{AiPanelMode, GradeLightMode, GradeSlot, LocalGradeRequest};
use nokt_types::{CompareBaseline, CompareMode, UiLocale};
use slint::ComponentHandle;

use crate::slint_ui::{DarkroomWindow, L10n, LocalGrade};

use super::session_actions::localize_action_error;
use super::session_sync::sync_ai_session;
use super::{SharedSession, SharedState, notice};
use crate::shell::rendering::{present_from_state, sync_and_render};

pub(super) fn bind(window: &DarkroomWindow, state: &SharedState, session_slot: &SharedSession) {
    if let Ok(s) = state.lock() {
        sync_local_grade(window, &s);
    }

    let ui = window.global::<LocalGrade>();

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session_slot);
    ui.on_set_panel_mode(move |mode_idx| {
        let mode = if mode_idx == 1 {
            AiPanelMode::LocalGrade
        } else {
            AiPanelMode::Assistant
        };
        if let Some(app) = weak.upgrade()
            && let Ok(mut s) = st.lock()
        {
            if mode == AiPanelMode::LocalGrade && !s.local_grade_view().bundle_ready {
                return;
            }
            s.set_ai_panel_mode(mode);
            if s.compare_baseline() == CompareBaseline::AiBase
                && !s.render_snapshot().has_active_ai_proposal
            {
                s.set_compare_baseline(CompareBaseline::Original);
                s.set_compare_mode(CompareMode::After);
            }
            sync_and_render(&app, &s, &gpu);
        }
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session_slot);
    ui.on_run_slot(move |slot_idx| {
        let Some(slot) = usize::try_from(slot_idx)
            .ok()
            .and_then(GradeSlot::from_index)
        else {
            return;
        };
        if let Some(app) = weak.upgrade() {
            trigger_local_grade(&app, &st, &gpu, slot, false);
        }
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session_slot);
    ui.on_run_reference_match(move || {
        if let Some(app) = weak.upgrade() {
            let slot = current_slot(&app);
            trigger_local_grade(&app, &st, &gpu, slot, true);
        }
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session_slot);
    ui.on_select_light_mode(move |mode_idx| {
        let Some(mode) = usize::try_from(mode_idx)
            .ok()
            .and_then(GradeLightMode::from_index)
        else {
            return;
        };
        let Some(app) = weak.upgrade() else { return };
        app.global::<LocalGrade>().set_light_mode(mode_idx);
        let should_rerun = st.lock().ok().is_some_and(|mut s| {
            s.set_local_grade_light_mode(mode);
            s.local_grade_view().can_run && s.ai_session_view().proposal.is_some()
        });
        if should_rerun {
            let slot = current_slot(&app);
            let use_ref = is_last_run_reference(&st);
            trigger_local_grade_with_mode(&app, &st, &gpu, slot, use_ref, mode);
        }
    });

    let weak = window.as_weak();
    ui.on_light_strength_changed(move |pct| {
        if let Some(app) = weak.upgrade() {
            let clamped = pct.clamp(0.0, 150.0);
            let lg = app.global::<LocalGrade>();
            lg.set_light_strength(clamped);
            lg.set_light_strength_text(format!("{clamped:.0}%").into());
        }
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session_slot);
    ui.on_light_strength_committed(move |pct| {
        let Some(app) = weak.upgrade() else { return };
        let clamped = pct.clamp(0.0, 150.0);
        let lg = app.global::<LocalGrade>();
        lg.set_light_strength(clamped);
        lg.set_light_strength_text(format!("{clamped:.0}%").into());
        let should_rerun = st.lock().ok().is_some_and(|mut s| {
            s.set_local_grade_light_strength(clamped / 100.0);
            s.local_grade_view().can_run && s.ai_session_view().proposal.is_some()
        });
        if should_rerun {
            let slot = current_slot(&app);
            let use_ref = is_last_run_reference(&st);
            trigger_local_grade(&app, &st, &gpu, slot, use_ref);
        }
    });

    let weak = window.as_weak();
    let st = Arc::clone(state);
    let gpu = Arc::clone(session_slot);
    ui.on_light_strength_reset(move || {
        let Some(app) = weak.upgrade() else { return };
        let lg = app.global::<LocalGrade>();
        lg.set_light_strength(100.0);
        lg.set_light_strength_text("100%".into());
        let should_rerun = st.lock().ok().is_some_and(|mut s| {
            s.set_local_grade_light_strength(1.0);
            s.local_grade_view().can_run && s.ai_session_view().proposal.is_some()
        });
        if should_rerun {
            let slot = current_slot(&app);
            let use_ref = is_last_run_reference(&st);
            trigger_local_grade(&app, &st, &gpu, slot, use_ref);
        }
    });
}

fn current_slot(window: &DarkroomWindow) -> GradeSlot {
    usize::try_from(window.global::<LocalGrade>().get_selected_slot())
        .ok()
        .and_then(GradeSlot::from_index)
        .unwrap_or(GradeSlot::AutoSmart)
}

fn current_light_mode(window: &DarkroomWindow) -> GradeLightMode {
    usize::try_from(window.global::<LocalGrade>().get_light_mode())
        .ok()
        .and_then(GradeLightMode::from_index)
        .unwrap_or(GradeLightMode::AutoSmart)
}

fn is_last_run_reference(state: &SharedState) -> bool {
    state.lock().ok().is_some_and(|s| {
        s.local_grade_view()
            .last_meta
            .is_some_and(|m| m.route_tag == "v07_transfer")
            && s.local_grade_view().has_reference
    })
}

fn trigger_local_grade(
    window: &DarkroomWindow,
    state: &SharedState,
    session_slot: &SharedSession,
    slot: GradeSlot,
    use_reference: bool,
) {
    let mode = current_light_mode(window);
    trigger_local_grade_with_mode(window, state, session_slot, slot, use_reference, mode);
}

fn trigger_local_grade_with_mode(
    window: &DarkroomWindow,
    state: &SharedState,
    session_slot: &SharedSession,
    slot: GradeSlot,
    use_reference: bool,
    light_mode: GradeLightMode,
) {
    let zh = window.global::<L10n>().get_zh();
    let light_strength =
        (window.global::<LocalGrade>().get_light_strength() / 100.0).clamp(0.0, 1.5);
    let req = LocalGradeRequest {
        slot,
        use_reference,
        light_mode,
        light_strength,
    };
    let Ok(mut s) = state.lock() else {
        return;
    };
    match s.run_local_grade(req) {
        Ok(_id) => {
            sync_ai_session(window, &s);
            present_from_state(window, session_slot, &s);
        }
        Err(err) => {
            notice(window, localize_action_error(&err, zh), true);
            sync_ai_session(window, &s);
        }
    }
}

pub(super) fn sync_local_grade(window: &DarkroomWindow, state: &AppState) {
    let zh = state.locale() == UiLocale::ZhCn;
    let view = state.local_grade_view();
    let ui = window.global::<LocalGrade>();

    ui.set_panel_mode(match state.ai_panel_mode() {
        AiPanelMode::Assistant => 0,
        AiPanelMode::LocalGrade => 1,
    });
    ui.set_bundle_ready(view.bundle_ready);
    ui.set_bundle_dir(view.bundle_dir.into());
    ui.set_missing_summary(view.missing_files.join(", ").into());
    ui.set_selected_slot(view.selected_slot.id() as i32);
    ui.set_light_mode(view.light_mode as i32);
    let pct = (view.light_strength * 100.0).clamp(0.0, 150.0);
    ui.set_light_strength(pct);
    ui.set_light_strength_text(format!("{pct:.0}%").into());
    ui.set_can_run(view.can_run);
    ui.set_has_reference(view.has_reference);
    ui.set_reference_name(view.reference_name.into());

    if let Some(meta) = view.last_meta {
        let route = match meta.route_tag.as_str() {
            "v08_raw_slot0_global" => {
                if zh {
                    "真 RAW 适配"
                } else {
                    "True-RAW"
                }
            }
            "v07_dark_global" => {
                if zh {
                    "暗调艺术"
                } else {
                    "Low-key"
                }
            }
            "v07_transfer" => {
                if zh {
                    "参考仿色"
                } else {
                    "Ref Match"
                }
            }
            _ => {
                if zh {
                    "大师流派"
                } else {
                    "Style Slot"
                }
            }
        };
        let hit = if meta.cache_hit {
            if zh { " · 秒切缓存" } else { " · cached" }
        } else {
            ""
        };
        ui.set_status_badge(
            format!("{route} · {} · {}ms{hit}", meta.backend, meta.elapsed_ms).into(),
        );

        let light_text = if view.light_mode == GradeLightMode::Off {
            if zh { "已关闭" } else { "Off" }.to_owned()
        } else if meta.active_masks == 0 {
            if zh {
                format!("酌情 {:.2} · 静默", meta.discretion)
            } else {
                format!("Discretion {:.2} · Silent", meta.discretion)
            }
        } else if zh {
            format!(
                "力度 {:.2} · {} 蒙版",
                meta.effective_light_strength, meta.active_masks
            )
        } else {
            format!(
                "Amt {:.2} · {} masks",
                meta.effective_light_strength, meta.active_masks
            )
        };
        ui.set_light_badge(light_text.into());
    } else {
        ui.set_status_badge(
            if view.bundle_ready {
                if zh {
                    "12 大师流派 · 参考仿色 · 酌情可编辑蒙版"
                } else {
                    "12 Styles · Ref Transfer · Discreet Editable Masks"
                }
            } else {
                ""
            }
            .into(),
        );
        ui.set_light_badge("".into());
    }
}
