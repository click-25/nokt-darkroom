//! Bridge Slint preferences and native window geometry to the background store.
use crate::slint_ui::{DarkroomWindow, L10n, Theme};
use nokt_state::desktop::{Placement, Preferences, Screen, Store};
use nokt_types::UiLocale;
use slint::{
    CloseRequestResponse, ComponentHandle, LogicalSize, PhysicalPosition, Timer, TimerMode,
    winit_030::{WinitWindowAccessor, winit::monitor::MonitorHandle},
};
use std::{cell::Cell, rc::Rc, time::Duration};

fn screen(monitor: MonitorHandle) -> Screen {
    let origin = monitor.position();
    let size = monitor.size();
    Screen {
        x: origin.x,
        y: origin.y,
        width: size.width,
        height: size.height,
        scale: monitor.scale_factor(),
    }
}

fn restore_frame(window: &slint::Window, prefs: Preferences) -> bool {
    if let Some(saved) = prefs.normal {
        let target = window.with_winit_window(|native| {
            let screens: Vec<_> = native.available_monitors().map(screen).collect();
            let fallback = native
                .current_monitor()
                .or_else(|| native.primary_monitor())
                .map(screen)
                .or_else(|| screens.first().copied())?;
            Some(saved.fit(&screens, fallback))
        });
        let Some(target) = target else { return false };
        if let Some(frame) = target {
            window.set_position(PhysicalPosition::new(frame.x, frame.y));
            window.set_size(LogicalSize::new(frame.width as f32, frame.height as f32));
        }
    }
    if prefs.maximized {
        window.set_maximized(true);
    }
    true
}

fn snapshot(app: &DarkroomWindow, mut prefs: Preferences) -> Preferences {
    prefs.dark = app.global::<Theme>().get_dark();
    prefs.locale = if app.global::<L10n>().get_zh() {
        UiLocale::ZhCn
    } else {
        UiLocale::En
    };
    app.window().with_winit_window(|native| {
        if native.is_minimized() == Some(true) || native.fullscreen().is_some() {
            return;
        }
        prefs.maximized = native.is_maximized();
        if !prefs.maximized
            && let Ok(pos) = native.outer_position()
        {
            let size = native.inner_size().to_logical::<u32>(native.scale_factor());
            if size.width > 0 && size.height > 0 {
                prefs.normal = Some(Placement {
                    x: pos.x,
                    y: pos.y,
                    width: size.width,
                    height: size.height,
                });
            }
        }
    });
    prefs
}

struct Tracker {
    store: Store,
    last: Cell<Option<Preferences>>,
    placed: Cell<bool>,
}

impl Tracker {
    fn tick(&self, app: &DarkroomWindow) {
        if self.last.get().is_none()
            && let Some(prefs) = self.store.try_load()
        {
            self.last.set(Some(prefs));
            app.global::<Theme>().set_dark(prefs.dark);
            let zh = prefs.locale == UiLocale::ZhCn;
            if app.global::<L10n>().get_zh() != zh {
                app.global::<L10n>().set_zh(zh);
                app.invoke_locale_changed(zh);
            }
        }
        let Some(last) = self.last.get() else { return };
        if !self.placed.get() {
            self.placed.set(restore_frame(app.window(), last));
            return;
        }
        let current = snapshot(app, last);
        if last != current {
            self.last.set(Some(current));
            self.store.update(current);
        }
    }
}

pub(super) struct Session {
    tracker: Rc<Tracker>,
    timer: Timer,
}

impl Session {
    pub(super) fn bind(window: &DarkroomWindow, store: Store) -> Self {
        let tracker = Rc::new(Tracker {
            store,
            last: Cell::new(None),
            placed: Cell::new(false),
        });
        let tick = || {
            let weak = window.as_weak();
            let tracker = Rc::downgrade(&tracker);
            move || {
                if let (Some(app), Some(tracker)) = (weak.upgrade(), tracker.upgrade()) {
                    tracker.tick(&app);
                }
            }
        };
        // Apply the theme before first paint when ready. Winit may create the
        // native window only once the event loop starts.
        tracker.tick(window);
        Timer::single_shot(Duration::ZERO, tick());
        let timer = Timer::default();
        timer.start(TimerMode::Repeated, Duration::from_millis(250), tick());
        let capture = tick();
        window.window().on_close_requested(move || {
            capture();
            CloseRequestResponse::HideWindow
        });
        Self { tracker, timer }
    }

    pub(super) fn finish(self, window: &DarkroomWindow) -> std::thread::Result<()> {
        self.timer.stop();
        self.tracker.tick(window);
        if let Some(tracker) = Rc::into_inner(self.tracker) {
            tracker.store.finish()?;
        }
        Ok(())
    }
}
