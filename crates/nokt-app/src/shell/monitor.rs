use super::rendering::sync_and_render;
use super::{SharedSession, SharedState};
use crate::slint_ui::{DarkroomWindow, DisplayControls};
use nokt_state::display::{Change, Selection};
use slint::{ComponentHandle, winit_030::WinitWindowAccessor};
use std::{cell::RefCell, rc::Rc, time::Duration};

fn screen(window: &DarkroomWindow) -> Option<String> {
    window
        .window()
        .with_winit_window(|w| {
            let monitor = w.current_monitor()?;
            #[cfg(target_os = "macos")]
            {
                use slint::winit_030::winit::platform::macos::MonitorHandleExtMacOS;
                Some(monitor.native_id().to_string())
            }
            #[cfg(not(target_os = "macos"))]
            monitor.name()
        })
        .flatten()
}

pub(super) fn bind(
    window: &DarkroomWindow,
    state: &SharedState,
    session_slot: &SharedSession,
) -> std::io::Result<slint::Timer> {
    let weak = window.as_weak();
    let sessions = std::sync::Arc::downgrade(session_slot);
    let st = std::sync::Arc::downgrade(state);
    let tx = nokt_state::display::start(move |result| {
        let sessions = sessions.clone();
        let st = st.clone();
        let _ = weak.upgrade_in_event_loop(move |app| {
            let (Some(sessions), Some(st)) = (sessions.upgrade(), st.upgrade()) else {
                return;
            };
            let ui = app.global::<DisplayControls>();
            match result {
                Ok(loaded) => {
                    ui.set_error(loaded.notice.into());
                    ui.set_mode(match loaded.selection {
                        Selection::System => 0,
                        Selection::Srgb => 1,
                        Selection::Custom(_) => 2,
                    });
                    ui.set_proof(loaded.proof.into());
                    ui.set_warning(loaded.warning);
                    app.set_monitor_name(loaded.name.into());
                    if let Ok(mut guard) = sessions.lock()
                        && let Some(session) = guard.as_mut()
                    {
                        session.set_monitor(loaded.profile);
                    }
                    if let Ok(s) = st.lock() {
                        sync_and_render(&app, &s, &sessions);
                    }
                }
                Err(error) => ui.set_error(error.to_string().into()),
            }
        });
    })?;
    let weak = window.as_weak();
    let sender = tx.clone();
    let ui = window.global::<DisplayControls>();
    ui.on_select(move |action| {
        let Some(app) = weak.upgrade() else { return };
        let ui = app.global::<DisplayControls>();
        let change = match action {
            0 => Change::Monitor(Selection::System),
            1 => Change::Monitor(Selection::Srgb),
            2 | 3 => {
                let sender = sender.clone();
                let _ = slint::spawn_local(async move {
                    if let Some(file) = rfd::AsyncFileDialog::new()
                        .add_filter("ICC", &["icc", "icm"])
                        .pick_file()
                        .await
                    {
                        let path = file.path().to_owned();
                        let _ = sender.send(if action == 2 {
                            Change::Monitor(Selection::Custom(path))
                        } else {
                            Change::Proof(Some(path))
                        });
                    }
                });
                return;
            }
            4 if !ui.get_proof().is_empty() => Change::Warning(!ui.get_warning()),
            5 if !ui.get_proof().is_empty() => Change::Proof(None),
            _ => return,
        };
        let _ = sender.send(change);
    });
    let weak = window.as_weak();
    let current = Rc::new(RefCell::new(None));
    let last = current.clone();
    ui.on_refresh(move || {
        last.borrow_mut().take();
    });
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(450),
        move || {
            if let Some(app) = weak.upgrade()
                && !app.get_gpu_starting()
                && let Some(id) = screen(&app)
                && current.borrow().as_ref() != Some(&id)
            {
                *current.borrow_mut() = Some(id.clone());
                let _ = tx.send(Change::Screen(id));
            }
        },
    );
    Ok(timer)
}
