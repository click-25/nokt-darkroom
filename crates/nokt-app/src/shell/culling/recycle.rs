use super::{
    ActiveTask, Culling, DarkroomWindow, SharedSession, SharedState, activate_selected_photo,
    notice, string_model, sync_equipment,
};
use crate::slint_ui::L10n;
use nokt_state::{CancellationToken, RecyclePlan, RecycleReport};
use slint::ComponentHandle;
use std::{cell::RefCell, rc::Rc};

pub(super) fn bind(
    window: &DarkroomWindow,
    state: &SharedState,
    gpu: &SharedSession,
    task: &ActiveTask,
) {
    let pending: Rc<RefCell<Option<RecyclePlan>>> = Default::default();
    let ui = window.global::<Culling>();
    {
        let (weak, st, draft) = (window.as_weak(), state.clone(), pending.clone());
        ui.on_review(move || {
            let Some(app) = weak.upgrade() else { return };
            let ui = app.global::<Culling>();
            if app.get_busy() || ui.get_modal() != 0 || app.get_view_mode() != 1 {
                return;
            }
            let Ok(state) = st.lock() else { return };
            let plan = state.review_rejected();
            let paths: Vec<_> = plan
                .paths()
                .map(|path| path.display().to_string())
                .collect();
            if paths.is_empty() {
                return;
            }
            draft.replace(Some(plan));
            ui.set_paths(string_model(&paths));
            ui.set_modal(4);
        });
    }
    {
        let (weak, draft, task) = (window.as_weak(), pending.clone(), task.clone());
        ui.on_cancel_review(move || {
            let Some(app) = weak.upgrade() else { return };
            if app.global::<Culling>().get_moving() {
                task.borrow().cancel();
            } else {
                draft.take();
                close(&app);
            }
        });
    }
    let (weak, st, session, task) = (window.as_weak(), state.clone(), gpu.clone(), task.clone());
    ui.on_confirm_review(move || {
        let Some(app) = weak.upgrade() else { return };
        let ui = app.global::<Culling>();
        if app.get_busy() || ui.get_modal() != 4 || app.get_view_mode() != 1 || ui.get_moving() {
            return;
        }
        let Some(plan) = pending.take() else { return };
        if !st.lock().is_ok_and(|s| s.review_rejected() == plan) {
            close(&app);
            notice(
                &app,
                if app.global::<L10n>().get_zh() {
                    "废片列表已变化，请重新确认"
                } else {
                    "Rejected photos changed. Review again."
                },
                true,
            );
            return;
        }
        ui.set_moving(true);
        let token = CancellationToken::new();
        task.replace(token.clone()).cancel();
        let (weak, st, session) = (weak.clone(), st.clone(), session.clone());
        let result = std::thread::Builder::new()
            .name("nokt-recycle".into())
            .spawn(move || {
                let report = plan.execute_confirmed(&token);
                let _ = weak.upgrade_in_event_loop(move |app| finish(&app, &st, &session, report));
            });
        if let Err(err) = result {
            close(&app);
            notice(&app, err.to_string(), true);
        }
    });
}

fn close(app: &DarkroomWindow) {
    let ui = app.global::<Culling>();
    ui.set_modal(0);
    ui.set_moving(false);
    ui.set_paths(Default::default());
    app.invoke_restore_window_focus();
}

fn finish(app: &DarkroomWindow, state: &SharedState, gpu: &SharedSession, report: RecycleReport) {
    close(app);
    let Ok(mut state) = state.lock() else { return };
    if let Err(err) = state.apply_recycle_report(&report) {
        notice(app, err.to_string(), true);
        return;
    }
    let count = report.moved_count();
    if count > 0 {
        app.set_grid_items(Default::default());
        app.set_photo_items(Default::default());
        app.set_library_single(false);
        sync_equipment(app, &state);
        activate_selected_photo(app, &mut state, gpu);
    }
    let zh = app.global::<L10n>().get_zh();
    let mut message = if zh {
        format!("已将 {count} 张废片移入回收站")
    } else {
        format!(
            "Moved {count} rejected photo{} to Trash",
            if count == 1 { "" } else { "s" }
        )
    };
    if report.cancelled {
        message.push_str(if zh { " · 已停止" } else { " · Stopped" });
    }
    if let Some(first) = report.errors.first() {
        let n = report.errors.len();
        message += &if zh {
            format!(" · {n} 张失败 · {first}")
        } else {
            format!(" · {n} failed · {first}")
        };
    }
    notice(app, message, !report.errors.is_empty());
}
