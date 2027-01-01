//! Route native file drops through the same cancellable browser as the picker.
use super::{ActiveTask, Browser, DarkroomWindow, OpenRequest};
use crate::slint_ui::{Culling, SyncConfig, Workspaces};
use slint::{
    ComponentHandle, Timer, TimerMode,
    winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

fn blocked(app: &DarkroomWindow, picker: &AtomicBool) -> bool {
    let home = app.global::<Workspaces>();
    picker.load(Ordering::SeqCst)
        || app.get_busy()
        || app.get_settings_open()
        || app.get_export_menu()
        || app.global::<SyncConfig>().get_open()
        || app.global::<Culling>().get_modal() != 0
        || home.get_importing()
        || home.get_choosing_import()
        || home.get_managing()
}

pub(super) fn bind(
    window: &DarkroomWindow,
    browser: Browser,
    scan: ActiveTask,
    picker: Arc<AtomicBool>,
) {
    // Winit delivers one event per path. Focus the first item of a single drop
    // and let the existing sibling scan populate the filmstrip.
    let batch = Timer::default();
    window.window().on_winit_window_event(move |_, event| {
        if let WindowEvent::DroppedFile(path) = event {
            if !batch.running()
                && let Some(app) = browser.window.upgrade()
                && !blocked(&app, &picker)
            {
                browser.start(&scan, OpenRequest::Path(path.clone()));
                batch.start(TimerMode::SingleShot, Duration::from_millis(50), || {});
            }
            return EventResult::PreventDefault;
        }
        EventResult::Propagate
    });
}
