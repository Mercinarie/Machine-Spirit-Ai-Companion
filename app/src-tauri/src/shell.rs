//! The shell: carries out the core's effects with Tauri and the other lanes' crates, and
//! turns the outside world (body commands, tray, hotkey, voice service, watcher, gaming
//! detector, say pipe, inject file) into core inputs.
//!
//! One driver thread owns the [`Core`] and the voice client. Everything else sends it a
//! [`Msg`]. The driver sleeps until the next message or the core's next deadline, so a
//! core with nothing to do does not wake up.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ms_orca::{OrcaConfig, Runner, Snapshot};
use ms_protocol::{BODY_EVENT, BODY_WINDOW_LABEL, BodyEvent, HitRect, SayAnswer, SayRequest};
use ms_voice_client::{Exit, VoiceClient, VoiceConfig};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};

use crate::body_window;
use crate::core::{BodyCmd, Core, Effect, Input, PauseStatus, WatcherCtl};
use crate::hit;
use crate::settings::{Settings, State};

/// A message to the driver thread.
#[derive(Debug)]
pub enum Msg {
    Input(Input),
    Say(SayRequest, Sender<SayAnswer>),
    /// The tray's "Say something": one random line, through the say path.
    SaySomething,
    /// From voice client generation `generation` (older generations are ignored).
    VoiceEvent(u64, ms_protocol::VoiceEvent),
    VoiceExit(u64, bool),
    Quit,
}

/// State shared by the driver, the Tauri commands and the helper threads.
pub struct Shared {
    pub tx: Sender<Msg>,
    pub home: PathBuf,
    pub settings: Mutex<Settings>,
    pub state: Mutex<State>,
    pub hits: Mutex<Vec<HitRect>>,
    pub menu: Mutex<Option<crate::tray::MenuHandles>>,
    pub quitting: Arc<AtomicBool>,
    /// Set just before the core destroys the body, so the Destroyed event is not taken
    /// for a crash.
    pub expect_destroy: AtomicBool,
    /// Bumped for every new click-through poller; older ones stop.
    pub poller_gen: AtomicU64,
}

impl Shared {
    pub fn input(&self, i: Input) {
        let _ = self.tx.send(Msg::Input(i));
    }

    fn save_state(&self) {
        let st = self.state.lock().expect("state lock").clone();
        if let Err(e) = st.save(&self.home) {
            log::error!("could not save state.json: {e}");
        }
    }
}

/// Shows the menu at the cursor over the body window (right-click on the character).
pub fn popup_menu(app: &AppHandle, shared: &Shared) {
    log::info!("body: context menu");
    let Some(w) = app.get_webview_window(BODY_WINDOW_LABEL) else {
        return;
    };
    let guard = shared.menu.lock().expect("menu lock");
    if let Some(m) = guard.as_ref()
        && let Err(e) = w.popup_menu(&m.menu)
    {
        log::warn!("could not show the menu: {e}");
    }
}

fn orca_config(s: &Settings) -> OrcaConfig {
    OrcaConfig {
        exe: s.orca_exe_path(),
        bot: s.bot_name.clone(),
        poll: Duration::from_secs(s.poll_seconds),
        ..OrcaConfig::default()
    }
}

fn voice_config(s: &Settings) -> VoiceConfig {
    let (project_dir, models_dir) = s.voice_paths();
    VoiceConfig {
        uv: PathBuf::from(&s.uv),
        project_dir,
        models_dir,
        voice: (!s.voice.trim().is_empty()).then(|| s.voice.trim().to_owned()),
        wake_phrase: s.wake_phrase.trim().to_owned(),
    }
}

/// Carries out effects. Lives on the driver thread.
struct Exec {
    app: AppHandle,
    shared: Arc<Shared>,
    voice: Option<VoiceClient>,
    voice_gen: u64,
    watcher: Sender<WatcherCtl>,
}

impl Exec {
    fn run(&mut self, fx: Vec<Effect>) {
        for e in fx {
            self.one(e);
        }
    }

    fn one(&mut self, e: Effect) {
        match e {
            Effect::CreateBody => self.create_body(),
            Effect::DestroyBody => {
                self.shared.expect_destroy.store(true, Ordering::SeqCst);
                self.shared.poller_gen.fetch_add(1, Ordering::SeqCst);
                self.shared.hits.lock().expect("hits lock").clear();
                on_main(&self.app, body_window::destroy);
            }
            Effect::Emit(ev) => {
                log::debug!(
                    "to body: {}",
                    ms_protocol::serde_json::to_string(&ev).unwrap_or_default()
                );
                if let Err(e) = self.app.emit_to(BODY_WINDOW_LABEL, BODY_EVENT, &ev) {
                    log::warn!("could not send {ev:?} to the body: {e}");
                }
            }
            Effect::StartVoice => self.start_voice(),
            Effect::KillVoice => {
                self.voice_gen += 1;
                if let Some(v) = self.voice.take() {
                    log::info!("voice service: killed");
                    v.kill();
                }
            }
            Effect::Voice(cmd) => match &self.voice {
                Some(v) => {
                    if let Err(e) = v.send(&cmd) {
                        log::warn!("voice service: could not send {cmd:?}: {e}");
                    }
                }
                None => log::debug!("voice service not running; dropped {cmd:?}"),
            },
            Effect::Send { text } => {
                let cfg = orca_config(&self.shared.settings.lock().expect("settings lock"));
                let tx = self.shared.tx.clone();
                std::thread::spawn(move || {
                    log::info!(
                        "sending heard text to the Home Chat ({} chars)",
                        text.chars().count()
                    );
                    let r = ms_orca::Sender::new(Runner::new(cfg))
                        .send_heard(&text)
                        .map(|_| ())
                        .map_err(|e| e.to_string());
                    let _ = tx.send(Msg::Input(Input::SendDone(r)));
                });
            }
            Effect::Watcher(ctl) => {
                let _ = self.watcher.send(ctl);
            }
            Effect::Status(st) => {
                {
                    let mut s = self.shared.settings.lock().expect("settings lock");
                    s.set_toggles(st.toggles);
                    // Only the open-ended pause is kept; the hour's pause is not.
                    s.paused = st.pause == PauseStatus::UntilResumed;
                    if let Err(e) = s.save(&self.shared.home) {
                        log::error!("could not save settings: {e}");
                    }
                }
                let shared = self.shared.clone();
                let app = self.app.clone();
                let _ = self
                    .app
                    .run_on_main_thread(move || crate::tray::show_status(&app, &shared, &st));
            }
            Effect::HistoryChanged => {} // saved by the driver, which can see the history
        }
    }

    fn create_body(&mut self) {
        let (monitor, corner, size) = {
            let s = self.shared.settings.lock().expect("settings lock");
            (s.monitor.clone(), s.corner, s.size)
        };
        let shared = self.shared.clone();
        let app = self.app.clone();
        let _ = self.app.run_on_main_thread(move || {
            match body_window::create(&app, &monitor, corner, size) {
                Ok(w) => {
                    shared.expect_destroy.store(false, Ordering::SeqCst);
                    let s2 = shared.clone();
                    w.on_window_event(move |e| {
                        if let WindowEvent::Destroyed = e
                            && !s2.expect_destroy.swap(false, Ordering::SeqCst)
                        {
                            s2.input(Input::Body(BodyCmd::Gone));
                        }
                    });
                    start_click_through(app.clone(), shared.clone());
                }
                Err(e) => {
                    log::error!("body window: could not create it: {e}");
                    // The core's body_ready timeout retries.
                }
            }
        });
    }

    fn start_voice(&mut self) {
        if let Some(v) = self.voice.take() {
            self.voice_gen += 1;
            v.kill();
        }
        self.voice_gen += 1;
        let generation = self.voice_gen;
        let cfg = voice_config(&self.shared.settings.lock().expect("settings lock"));
        log::info!(
            "voice service: starting ({} in {})",
            cfg.uv.display(),
            cfg.project_dir.display()
        );
        let (tx1, tx2) = (self.shared.tx.clone(), self.shared.tx.clone());
        match VoiceClient::spawn(
            cfg,
            move |evt| {
                let _ = tx1.send(Msg::VoiceEvent(generation, evt));
            },
            move |exit| {
                let _ = tx2.send(Msg::VoiceExit(
                    generation,
                    matches!(exit, Exit::Crashed { .. }),
                ));
            },
        ) {
            Ok(v) => self.voice = Some(v),
            Err(e) => {
                log::error!("voice service: could not start: {e}");
                let _ = self.shared.tx.send(Msg::VoiceExit(generation, true));
            }
        }
    }

    fn shutdown(&mut self) {
        self.voice_gen += 1;
        if let Some(v) = self.voice.take() {
            v.shutdown(Duration::from_millis(1500));
        }
        self.shared.expect_destroy.store(true, Ordering::SeqCst);
        on_main(&self.app, body_window::destroy);
    }
}

fn on_main(app: &AppHandle, f: impl FnOnce(&AppHandle) -> tauri::Result<()> + Send + 'static) {
    let a = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Err(e) = f(&a) {
            log::warn!("body window: {e}");
        }
    });
}

/// Tells the body which side of its monitor it is on (when it reports ready, and when the
/// corner changes).
pub fn send_side(app: &AppHandle, shared: &Shared) {
    let side = shared.settings.lock().expect("settings lock").corner.side();
    let ev = BodyEvent::Side { side };
    if let Err(e) = app.emit_to(BODY_WINDOW_LABEL, BODY_EVENT, &ev) {
        log::warn!("could not send {ev:?} to the body: {e}");
    }
}

/// Puts the body window where the settings say, if it exists and is not there: on the
/// chosen monitor (the second one by default, the main one while it is the only one), in
/// the chosen corner. Any thread.
pub fn place_body(app: &AppHandle, shared: &Shared) {
    let Some(w) = app.get_webview_window(BODY_WINDOW_LABEL) else {
        return;
    };
    let (monitor, corner, size) = {
        let s = shared.settings.lock().expect("settings lock");
        (s.monitor.clone(), s.corner, s.size)
    };
    let moved = body_window::target(app, &monitor, corner, size)
        .and_then(|(screen, p)| Ok((body_window::fit(&w, &screen, &p)?, screen, p)));
    match moved {
        Ok((true, screen, p)) => log::info!(
            "body window: moved to {} ({}), {:?} at {}, {} (logical)",
            screen.name,
            if screen.primary {
                "main monitor"
            } else {
                "other monitor"
            },
            corner,
            p.x,
            p.y
        ),
        Ok(_) => {}
        Err(e) => log::warn!("body window: could not place it: {e}"),
    }
}

/// Polls the cursor about 30 times a second while the body window exists, and lets the
/// mouse through everywhere but the hit regions. The window never takes the keyboard.
/// Every 2 s it also checks the window is still on the right monitor, so it follows the
/// second monitor being unplugged (to the main one) or plugged back in.
fn start_click_through(app: AppHandle, shared: Arc<Shared>) {
    let generation = shared.poller_gen.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::Builder::new()
        .name("click-through".into())
        .spawn(move || {
            let mut inside_before = false;
            let mut ticks: u32 = 0;
            loop {
                std::thread::sleep(Duration::from_millis(33));
                if shared.poller_gen.load(Ordering::SeqCst) != generation {
                    return;
                }
                let Some(w) = app.get_webview_window(BODY_WINDOW_LABEL) else {
                    return;
                };
                ticks = ticks.wrapping_add(1);
                if ticks.is_multiple_of(60) {
                    place_body(&app, &shared);
                }
                let (Ok(c), Ok(pos), Ok(scale)) =
                    (app.cursor_position(), w.inner_position(), w.scale_factor())
                else {
                    continue;
                };
                let inside = {
                    let rects = shared.hits.lock().expect("hits lock");
                    hit::inside(c.x, c.y, pos.x as f64, pos.y as f64, scale, &rects)
                };
                if inside != inside_before {
                    if let Err(e) = w.set_ignore_cursor_events(!inside) {
                        log::warn!("click-through: {e}");
                    }
                    inside_before = inside;
                }
            }
        })
        .expect("click-through thread");
}

/// The Orca watcher on its own thread: paused while gaming, polls once at once on resume.
fn start_watcher(shared: Arc<Shared>, last: Option<Snapshot>) -> Sender<WatcherCtl> {
    let (ctl_tx, ctl_rx) = std::sync::mpsc::channel::<WatcherCtl>();
    let cfg = orca_config(&shared.settings.lock().expect("settings lock"));
    std::thread::Builder::new()
        .name("watcher".into())
        .spawn(move || {
            let mut w = ms_orca::Watcher::new(Runner::new(cfg), last);
            let mut paused = true;
            loop {
                let msg = if paused {
                    match ctl_rx.recv() {
                        Ok(m) => Some(m),
                        Err(_) => return,
                    }
                } else {
                    match ctl_rx.recv_timeout(w.next_interval()) {
                        Ok(m) => Some(m),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                };
                match msg {
                    Some(WatcherCtl::Pause) => {
                        paused = true;
                        continue;
                    }
                    Some(WatcherCtl::Resume) => paused = false,
                    None => {}
                }
                let now = wall_ms();
                match w.poll(now) {
                    Ok(list) => {
                        for a in list {
                            shared.input(Input::Announce(a));
                        }
                    }
                    // Not reachable: say nothing, keep the snapshot, try again in 60 s (the
                    // watcher logs the change once).
                    Err(ms_orca::OrcaError::Unreachable) => continue,
                    Err(e) => {
                        log::warn!("watcher: {e}");
                        continue;
                    }
                }
                // The whole snapshot is kept (rows, held workers, recently done items), so
                // a restart neither repeats nor loses an announcement. It is written when
                // anything but its time stamp changed.
                let Some(snap) = w.snapshot().cloned() else {
                    continue;
                };
                let changed = {
                    let mut st = shared.state.lock().expect("state lock");
                    let same = st.snapshot.as_ref().is_some_and(|old| {
                        Snapshot {
                            taken_ms: snap.taken_ms,
                            ..old.clone()
                        } == snap
                    });
                    if !same {
                        st.snapshot = Some(snap);
                    }
                    !same
                };
                if changed {
                    shared.save_state();
                }
            }
        })
        .expect("watcher thread");
    ctl_tx
}

pub fn wall_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Starts the driver thread and the helpers. Called from Tauri's setup.
pub fn start(
    app: AppHandle,
    shared: Arc<Shared>,
    rx: Receiver<Msg>,
    mut core: Core,
    started: Instant,
) {
    let last = shared.state.lock().expect("state lock").snapshot.clone();
    let watcher = start_watcher(shared.clone(), last);

    // Gaming detector (Lane E): changes arrive from its thread.
    let gaming_settings = {
        let s = shared.settings.lock().expect("settings lock");
        ms_gaming::GamingSettings {
            extra_game_folders: s.extra_game_folders.clone(),
            ignore_programs: s.ignore_programs.clone(),
        }
    };
    let s = shared.clone();
    let detector = ms_gaming::spawn(gaming_settings, move |c| {
        log::info!("gaming detector: {:?} ({})", c.mode, c.reason);
        s.input(Input::Gaming(c.mode == ms_gaming::Mode::Gaming));
    });

    // The say pipe (Lane C): answers come back from the driver.
    let tx = shared.tx.clone();
    let say_server = ms_say::PipeServer::start(Arc::new(move |req: SayRequest| {
        let (rtx, rrx) = std::sync::mpsc::channel();
        if tx.send(Msg::Say(req, rtx)).is_err() {
            return SayAnswer::rejected("the companion is shutting down");
        }
        rrx.recv_timeout(Duration::from_secs(3))
            .unwrap_or_else(|_| SayAnswer::rejected("the companion is busy"))
    }))
    .map_err(|e| log::error!("say pipe: could not start: {e}"))
    .ok();

    std::thread::Builder::new()
        .name("driver".into())
        .spawn(move || {
            let mut exec = Exec {
                app: app.clone(),
                shared: shared.clone(),
                voice: None,
                voice_gen: 0,
                watcher,
            };
            let now = || started.elapsed().as_millis() as u64;
            exec.run(core.start(now()));
            let _keep = (detector, say_server);
            loop {
                let msg = match core.next_wake() {
                    Some(t) => rx.recv_timeout(Duration::from_millis(t.saturating_sub(now()))),
                    None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                };
                let t = now();
                let fx = match msg {
                    Ok(Msg::Input(i)) => core.handle(i, t),
                    Ok(Msg::Say(req, reply)) => {
                        let (answer, fx) = core.say(req, t);
                        let _ = reply.send(answer);
                        fx
                    }
                    Ok(Msg::SaySomething) => {
                        let (answer, fx) =
                            core.say_something(crate::say_something::random_u64(), t);
                        log::info!("say something: {answer:?}");
                        fx
                    }
                    Ok(Msg::VoiceEvent(generation, evt)) if generation == exec.voice_gen => {
                        core.handle(Input::Voice(evt), t)
                    }
                    Ok(Msg::VoiceExit(generation, crashed)) if generation == exec.voice_gen => {
                        exec.voice = None;
                        log::warn!(
                            "voice service: ended ({})",
                            if crashed { "crashed" } else { "requested" }
                        );
                        core.handle(Input::VoiceExited { crashed }, t)
                    }
                    Ok(Msg::VoiceEvent(..) | Msg::VoiceExit(..)) => Vec::new(), // an older service
                    Ok(Msg::Quit) => {
                        log::info!("quit from the menu");
                        shared.quitting.store(true, Ordering::SeqCst);
                        exec.shutdown();
                        let (detector, say_server) = _keep;
                        detector.stop();
                        if let Some(s) = say_server {
                            s.stop();
                        }
                        app.exit(0);
                        return;
                    }
                    Err(RecvTimeoutError::Timeout) => core.tick(t),
                    Err(RecvTimeoutError::Disconnected) => return,
                };
                let history_changed = fx.contains(&Effect::HistoryChanged);
                exec.run(fx);
                if history_changed {
                    shared.state.lock().expect("state lock").history =
                        core.history().cloned().collect();
                    shared.save_state();
                }
            }
        })
        .expect("driver thread");
}
