//! Launcher bindings. Only the state worker touches the mount list or photo files.
use super::{ActiveTask, Browser, DarkroomWindow, Workspaces, recent};
use nokt_state::{
    AppState, CancellationToken,
    workspaces::{CardProbe, CardReader},
};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode};
use std::{sync::mpsc, thread, time::Duration};

pub(super) struct Monitor {
    timer: Timer,
    token: CancellationToken,
    worker: thread::JoinHandle<()>,
}

enum Request {
    List(bool),
    Probe(CardProbe),
}

impl Monitor {
    pub(super) fn start(
        window: &DarkroomWindow,
        browser: Browser,
        scan: ActiveTask,
        entries: recent::Rows,
    ) -> std::io::Result<Self> {
        let token = CancellationToken::new();
        let (tx, rx) = mpsc::sync_channel(1);
        let (notify, ready) = mpsc::channel();
        let (changed, transitions) = mpsc::channel();
        let child = token.clone();
        let worker = thread::Builder::new()
            .name("nokt-card-reader".into())
            .spawn(move || {
                let mut reader = CardReader::default();
                while let Ok(request) = rx.recv() {
                    if child.is_cancelled() {
                        break;
                    }
                    match request {
                        Request::List(force) => {
                            if let Some(cards) = reader.refresh(force, &child)
                                && notify.send(cards).is_err()
                            {
                                break;
                            }
                        }
                        Request::Probe(probe) => {
                            if probe.changed() && changed.send(probe).is_err() {
                                break;
                            }
                        }
                    }
                }
            })?;
        let list = entries.clone();
        let weak = window.as_weak();
        let timer = Timer::default();
        let current = browser.clone();
        let task = scan.clone();
        let mut home = !window.get_has_disk_photo()
            && !window.global::<Workspaces>().get_loading()
            && tx.try_send(Request::List(true)).is_ok();
        timer.start(TimerMode::Repeated, Duration::from_millis(800), move || {
            let Some(app) = weak.upgrade() else { return };
            let ui = app.global::<Workspaces>();
            let visible = (!app.get_has_disk_photo() || ui.get_picker_open()) && !ui.get_loading();
            if visible {
                if let Some(cards) = ready.try_iter().last()
                    && let Ok(mut rows) = list.lock()
                {
                    rows.connected = cards;
                    recent::update_home(&app, &rows);
                }
                if tx.try_send(Request::List(!home)).is_ok() {
                    home = true;
                }
            } else {
                home = false;
                if !ui.get_loading() {
                    if let Some(probe) = transitions.try_iter().last() {
                        super::offline::transition(&app, &current, &task, &probe);
                    }
                    if let Some(probe) = current.state.lock().ok().and_then(|s| s.card_probe()) {
                        let _ = tx.try_send(Request::Probe(probe));
                    }
                }
            }
        });
        bind(window, browser, scan, entries);
        Ok(Self {
            timer,
            token,
            worker,
        })
    }

    pub(super) fn finish(self) {
        self.token.cancel();
        drop(self.timer);
        let _ = self.worker.join();
    }
}

fn bind(window: &DarkroomWindow, browser: Browser, scan: ActiveTask, entries: recent::Rows) {
    let ui = window.global::<Workspaces>();
    let open = browser.clone();
    let task = scan.clone();
    ui.on_open_card(move |device| {
        if let Some(request) = entries.lock().ok().and_then(|rows| rows.open_card(&device)) {
            open.start(&task, request);
        }
    });
    ui.on_choose_batch(move |index| {
        if let Some(app) = browser.window.upgrade()
            && !app.get_busy()
            && !app.global::<Workspaces>().get_loading()
            && let Some(request) = browser
                .state
                .lock()
                .ok()
                .and_then(|s| s.camera_request(usize::try_from(index).ok()))
        {
            browser.start(&scan, request);
        }
    });
}

pub(super) fn update(app: &DarkroomWindow, state: &AppState) {
    let ui = app.global::<Workspaces>();
    let rows = state.camera_batches();
    let selected = rows
        .iter()
        .position(|(id, _)| Some(*id) == state.current_batch());
    let strings: Vec<SharedString> = rows
        .iter()
        .map(|(id, count)| {
            if *id == 0 {
                format!("·   {count}").into()
            } else {
                format!("{id}   ·   {count}").into()
            }
        })
        .collect();
    ui.set_offline(state.using_offline_preview());
    super::imports::sync(app, state);
    ui.set_card_total(state.camera_total() as i32);
    ui.set_scope(state.current_batch().map_or(-1, |id| id as i32));
    ui.set_batches(ModelRc::from(strings.as_slice()));
    ui.set_batch(selected.map_or(-1, |idx| idx as i32));
}
