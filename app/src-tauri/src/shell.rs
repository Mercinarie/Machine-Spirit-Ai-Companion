//! The shell: carries out the core's effects with Tauri and the other lanes' crates, and
//! turns the outside world (body commands, tray, hotkey, voice service, plug-ins, gaming
//! detector, say pipe, inject file) into core inputs.
//!
//! One driver thread owns the [`Core`] and the voice client. Everything else sends it a
//! [`Msg`]. The driver sleeps until the next message or the core's next deadline, so a
//! core with nothing to do does not wake up.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use ms_protocol::{BODY_EVENT, BODY_WINDOW_LABEL, BodyEvent, HitRect, SayAnswer, SayRequest};
use ms_voice_client::{Exit, VoiceClient, VoiceConfig};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WindowEvent};

use crate::body_window::{self, Grip, Rect};
use crate::core::{BodyCmd, Core, Effect, Input, PauseStatus};
use crate::hit;
use crate::plugins::Plugins;
use crate::settings::{Settings, State};

use crate::core::Reply;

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
    /// The brain finished opening (it checks Claude Code's sign-in, so it opens on its own
    /// thread), or could not.
    BrainReady(Result<Arc<ms_brain::Brain>, String>),
    Quit,
}

/// The brain as the driver sees it.
enum BrainSlot {
    Starting,
    Ready(Arc<ms_brain::Brain>),
    Off(String),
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
    /// A drag or resize of the body going on (the click-through poller runs it).
    pub grab: Mutex<Option<Grab>>,
    /// The plug-ins (Orca), set once when the shell starts.
    pub plugins: OnceLock<Plugins>,
    /// The brain's lanes (the local model, the router), set once when the shell starts.
    pub lanes: OnceLock<crate::lanes::Lanes>,
}

/// A drag or resize the owner started on the body; it lasts while the mouse button is held.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Grab {
    /// Windows moves the window (its own drag loop); `start` is where it was.
    Move { start: (i32, i32) },
    /// The poller resizes the window from the cursor (see [`body_window::resize`]).
    Resize {
        grip: Grip,
        start: Rect,
        size0: f64,
        scale: f64,
        cursor0: (f64, f64),
    },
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

fn voice_config(s: &Settings) -> VoiceConfig {
    let p = s.voice_paths();
    VoiceConfig {
        uv: PathBuf::from(&s.uv),
        python: p.python,
        project_dir: p.project_dir,
        models_dir: p.models_dir,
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
    brain: BrainSlot,
    /// Running brain turns, by turn id.
    turns: HashMap<u64, ms_brain::TurnHandle>,
    /// What the core knows of itself, for the status block (set before each `Ask`).
    facts: Vec<String>,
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
                match &ev {
                    // What was heard is never logged word for word.
                    BodyEvent::Heard { text, is_final } => log::debug!(
                        "to body: heard ({} chars, final {is_final})",
                        text.chars().count()
                    ),
                    // Nor the brain's answer.
                    BodyEvent::ReplyDelta { id, text } => {
                        log::debug!("to body: {id} so far ({} chars)", text.chars().count())
                    }
                    _ => log::debug!(
                        "to body: {}",
                        ms_protocol::serde_json::to_string(&ev).unwrap_or_default()
                    ),
                }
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
            Effect::Forward { text, origin } => {
                let tx = self.shared.tx.clone();
                let done: crate::plugins::ForwardDone = Box::new(move |r| {
                    let _ = tx.send(Msg::Input(Input::ForwardDone(r)));
                });
                match self.shared.plugins.get() {
                    Some(p) => p.forward(text, origin, done),
                    None => done(Err("The message did not reach the Home Chat.".into())),
                }
            }
            Effect::Ask { turn, text, origin } => self.ask(turn, text, origin),
            Effect::CancelAsk { turn } => {
                if let Some(h) = self.turns.remove(&turn) {
                    h.cancel();
                }
            }
            Effect::Plugins(ctl) => {
                if let Some(p) = self.shared.plugins.get() {
                    p.control(ctl);
                }
            }
            Effect::LocalModel(ctl) => {
                // Unload returns when the model's process is gone.
                if let Some(l) = self.shared.lanes.get() {
                    l.control(ctl);
                }
                crate::lanes::refresh(&self.app, &self.shared);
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
            // The chat panel (standalone plan, milestone 3; `chat.rs`).
            Effect::OpenPanel => {
                let (app, shared) = (self.app.clone(), self.shared.clone());
                let _ = self
                    .app
                    .run_on_main_thread(move || crate::chat::open(&app, &shared));
            }
            Effect::ClosePanel => on_main(&self.app, crate::chat::destroy),
            Effect::ToPanel(ev) => crate::chat::to_panel(&self.app, &ev),
            Effect::PanelNote(n) => crate::chat::note(&self.app, &self.shared, &n),
            Effect::RemindersChanged => {} // saved by the driver, which can see them
            e @ (Effect::Chime
            | Effect::Note { .. }
            | Effect::Forget
            | Effect::RewriteCarry
            | Effect::WorkOutWhen { .. }) => crate::assistant::run(e, self.brain(), &self.shared),
        }
    }

    fn brain(&self) -> Option<Arc<ms_brain::Brain>> {
        match &self.brain {
            BrainSlot::Ready(b) => Some(b.clone()),
            _ => None,
        }
    }

    /// Starts a brain turn; its events come back to the driver as [`Input::Reply`]s.
    fn ask(&mut self, turn: u64, text: String, origin: crate::core::Origin) {
        let tx = self.shared.tx.clone();
        let reply = move |r: Reply| {
            let _ = tx.send(Msg::Input(Input::Reply { turn, reply: r }));
        };
        let assistant = self
            .shared
            .settings
            .lock()
            .expect("settings lock")
            .assistant
            .clone();
        // Local only (milestone 4): the router tries no Claude lane, but the local model
        // (milestone 5) still answers when it is there; without it, one line says why.
        if let Some(l) = self.shared.lanes.get() {
            l.set_local_only(assistant.local_only);
        }
        if assistant.local_only && !self.shared.lanes.get().is_some_and(|l| l.can_answer()) {
            log::info!("brain: Local only is on and no local model can answer; not asking Claude");
            reply(Reply::Failed(crate::assistant::LOCAL_ONLY_LINE.into()));
            return;
        }
        let brain = match &self.brain {
            BrainSlot::Ready(b) => b.clone(),
            BrainSlot::Starting => {
                reply(Reply::Failed(
                    "My link to Claude is still waking. Ask again in a moment.".into(),
                ));
                return;
            }
            BrainSlot::Off(why) => {
                log::warn!("brain: not available ({why})");
                reply(Reply::Failed(crate::brain_link::failure_line(
                    &ms_brain::Failure::NotInstalled(why.clone()),
                )));
                return;
            }
        };
        let now = wall_ms();
        let ask = ms_brain::Ask {
            text,
            origin,
            now_ms: now,
            local_time: crate::brain_link::local_time_words(now),
        };
        let sink_reply = reply.clone();
        let (app, shared) = (self.app.clone(), self.shared.clone());
        let sink: ms_brain::Sink = Box::new(move |ev| match ev {
            ms_brain::BrainEvent::Started { .. } => {}
            ms_brain::BrainEvent::Delta(t) => sink_reply(Reply::Delta(t)),
            ms_brain::BrainEvent::Lane { kind, .. } => {
                sink_reply(Reply::Lane {
                    local: kind == ms_brain::LaneKind::Local,
                });
                crate::lanes::refresh(&app, &shared);
            }
            // Told once, as the answer's first sentence (shown and spoken).
            ms_brain::BrainEvent::Notice(fb) => sink_reply(Reply::Delta(format!(
                "{} ",
                crate::lanes::notice_line(&fb, wall_ms())
            ))),
            ms_brain::BrainEvent::Done(_) => {
                sink_reply(Reply::Done);
                crate::lanes::refresh(&app, &shared);
            }
            // The core has already moved on.
            ms_brain::BrainEvent::Failed(ms_brain::Failure::Cancelled { .. }) => {}
            ms_brain::BrainEvent::Failed(f) => {
                sink_reply(Reply::Failed(crate::brain_link::failure_line(&f)));
                crate::lanes::refresh(&app, &shared);
            }
        });
        let plugins = self
            .shared
            .plugins
            .get()
            .map(|p| p.status())
            .unwrap_or_default();
        let fail_reply = reply.clone();
        let fail = Box::new(move |f: ms_brain::Failure| {
            fail_reply(Reply::Failed(crate::brain_link::failure_line(&f)))
        });
        let facts = std::mem::take(&mut self.facts);
        match crate::assistant::ask(&brain, ask, facts, plugins, &assistant, sink, fail) {
            Ok(h) => {
                self.turns.insert(turn, h);
            }
            Err(f) => {
                log::warn!(
                    "brain: could not start a turn: {}",
                    ms_brain::failure_log(&f)
                );
                reply(Reply::Failed(crate::brain_link::failure_line(&f)));
            }
        }
    }

    fn create_body(&mut self) {
        let settings = self.shared.settings.lock().expect("settings lock").clone();
        let shared = self.shared.clone();
        let app = self.app.clone();
        let _ = self.app.run_on_main_thread(move || {
            match body_window::create(&app, &settings) {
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
            cfg.command_line().0.display(),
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
        for (_, h) in self.turns.drain() {
            h.cancel();
        }
        crate::assistant::before_quit(self.brain(), &self.shared);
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
    let settings = shared.settings.lock().expect("settings lock").clone();
    let side = body_window::side(app, &settings);
    let ev = BodyEvent::Side { side };
    if let Err(e) = app.emit_to(BODY_WINDOW_LABEL, BODY_EVENT, &ev) {
        log::warn!("could not send {ev:?} to the body: {e}");
    }
}

/// Puts the body window where the settings say, if it exists and is not there: at the spot
/// the owner dragged it to, or on the chosen monitor (the second one by default, the main
/// one while it is the only one) in the chosen corner. Not while a drag or resize is going
/// on. Any thread.
pub fn place_body(app: &AppHandle, shared: &Shared) {
    let Some(w) = app.get_webview_window(BODY_WINDOW_LABEL) else {
        return;
    };
    if shared.grab.lock().expect("grab lock").is_some() {
        return;
    }
    let settings = shared.settings.lock().expect("settings lock").clone();
    let corner = if settings.placed().is_some() {
        "dragged-to spot".to_owned()
    } else {
        format!("{:?}", settings.corner)
    };
    let moved = body_window::target(app, &settings)
        .and_then(|(screen, p)| Ok((body_window::fit(&w, &screen, &p)?, screen, p)));
    match moved {
        Ok((true, screen, p)) => {
            log::info!(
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
            );
            crate::chat::follow(app, shared);
        }
        Ok(_) => {}
        Err(e) => log::warn!("body window: could not place it: {e}"),
    }
}

/// The owner started dragging the character: Windows moves the window until the button is
/// let go, then the poller remembers the spot ([`finish_grab`]).
pub fn start_move(app: &AppHandle, shared: &Shared) {
    let Some(w) = app.get_webview_window(BODY_WINDOW_LABEL) else {
        return;
    };
    let Ok(pos) = w.outer_position() else {
        return;
    };
    *shared.grab.lock().expect("grab lock") = Some(Grab::Move {
        start: (pos.x, pos.y),
    });
    if let Err(e) = w.start_dragging() {
        log::warn!("body window: could not start a drag: {e}");
        *shared.grab.lock().expect("grab lock") = None;
    }
}

/// The owner pressed a corner grip: the poller resizes the window until the button is let go.
pub fn start_resize(app: &AppHandle, shared: &Shared, grip: &str) {
    let Some(grip) = Grip::parse(grip) else {
        log::warn!("body: unknown grip {grip:?}");
        return;
    };
    let Some(w) = app.get_webview_window(BODY_WINDOW_LABEL) else {
        return;
    };
    let (Ok(pos), Ok(sz), Ok(scale), Ok(c)) = (
        w.outer_position(),
        w.inner_size(),
        w.scale_factor(),
        app.cursor_position(),
    ) else {
        return;
    };
    *shared.grab.lock().expect("grab lock") = Some(Grab::Resize {
        grip,
        start: (pos.x, pos.y, sz.width, sz.height),
        size0: sz.width as f64 / scale / body_window::WIDTH,
        scale,
        cursor0: (c.x, c.y),
    });
}

/// True while the primary mouse button is held (the physical right one when the owner has
/// swapped the buttons).
pub(crate) fn primary_button_down() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON};
    // SAFETY: plain Win32 queries with no pointers.
    unsafe {
        let key = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
            VK_RBUTTON
        } else {
            VK_LBUTTON
        };
        (GetAsyncKeyState(key.into()) as u16) & 0x8000 != 0
    }
}

/// One step of a resize: the window follows the cursor, zoomed to the new size.
fn resize_step(app: &AppHandle, w: &tauri::WebviewWindow, g: Grab) {
    let Grab::Resize {
        grip,
        start,
        size0,
        scale,
        cursor0,
    } = g
    else {
        return;
    };
    let (Ok(c), Ok(sz)) = (app.cursor_position(), w.inner_size()) else {
        return;
    };
    let (size, (x, y, width, height)) =
        body_window::resize(start, size0, scale, grip, cursor0, (c.x, c.y));
    if sz.width == width && sz.height == height {
        return;
    }
    let r = w
        .set_size(PhysicalSize::new(width, height))
        .and_then(|_| w.set_position(PhysicalPosition::new(x, y)))
        .and_then(|_| w.set_zoom(size));
    if let Err(e) = r {
        log::warn!("body window: could not resize it: {e}");
    }
}

/// A drag or resize ended: keeps the window fully on its monitor's work area and remembers
/// the spot (and size) for that monitor. A press that did not move anything changes nothing.
fn finish_grab(app: &AppHandle, shared: &Shared, w: &tauri::WebviewWindow, g: Grab) {
    let (Ok(pos), Ok(sz)) = (w.outer_position(), w.inner_size()) else {
        return;
    };
    let unmoved = match g {
        Grab::Move { start } => (start.0 - pos.x).abs() <= 2 && (start.1 - pos.y).abs() <= 2,
        Grab::Resize { start, .. } => start.2.abs_diff(sz.width) <= 2,
    };
    if unmoved {
        return;
    }
    let Ok(list) = body_window::screens(app) else {
        return;
    };
    let Some(i) = body_window::screen_of(&list, pos.x, pos.y, sz.width, sz.height) else {
        return;
    };
    let screen = &list[i];
    let here = body_window::placement_from_physical(pos.x, pos.y, sz.width, sz.height, screen);
    let p = body_window::spot_place(body_window::spot_of(&here, screen), screen);
    let spot = body_window::spot_of(&p, screen);
    {
        let mut s = shared.settings.lock().expect("settings lock");
        s.places.insert(screen.name.clone(), spot);
        s.placed_on = screen.name.clone();
        if let Err(e) = s.save(&shared.home) {
            log::error!("could not save settings: {e}");
        }
    }
    if let Err(e) = body_window::fit(w, screen, &p).and_then(|_| w.set_zoom(p.size)) {
        log::warn!("body window: could not keep it on screen: {e}");
    }
    log::info!(
        "body window: {} to {} at {:.0}, {:.0} (logical, from its work area), size {:.2}",
        if matches!(g, Grab::Move { .. }) {
            "dragged"
        } else {
            "resized"
        },
        screen.name,
        spot.x,
        spot.y,
        spot.size
    );
    send_side(app, shared);
    crate::chat::follow(app, shared);
}

/// Polls the cursor about 30 times a second while the body window exists, and lets the
/// mouse through everywhere but the hit regions. The window never takes the keyboard.
/// Every 2 s it also checks the window is still on the right monitor, so it follows the
/// second monitor being unplugged (to the main one) or plugged back in. While the owner
/// drags or resizes the body it runs that instead (every 15 ms), and leaves the window
/// clickable until the button is let go.
fn start_click_through(app: AppHandle, shared: Arc<Shared>) {
    let generation = shared.poller_gen.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::Builder::new()
        .name("click-through".into())
        .spawn(move || {
            let mut inside_before = false;
            let mut ticks: u32 = 0;
            loop {
                let grab = *shared.grab.lock().expect("grab lock");
                std::thread::sleep(Duration::from_millis(if grab.is_some() { 15 } else { 33 }));
                if shared.poller_gen.load(Ordering::SeqCst) != generation {
                    *shared.grab.lock().expect("grab lock") = None;
                    return;
                }
                let Some(w) = app.get_webview_window(BODY_WINDOW_LABEL) else {
                    *shared.grab.lock().expect("grab lock") = None;
                    return;
                };
                if let Some(g) = grab {
                    if primary_button_down() {
                        resize_step(&app, &w, g);
                        // A docked chat panel follows the body as it moves.
                        crate::chat::follow(&app, &shared);
                    } else {
                        *shared.grab.lock().expect("grab lock") = None;
                        finish_grab(&app, &shared, &w, g);
                    }
                    continue;
                }
                ticks = ticks.wrapping_add(1);
                if ticks.is_multiple_of(60) {
                    place_body(&app, &shared);
                }
                let (Ok(c), Ok(pos), Ok(sz)) =
                    (app.cursor_position(), w.inner_position(), w.inner_size())
                else {
                    continue;
                };
                // The page is zoomed to always be 360 CSS pixels wide, so one CSS pixel is
                // the window's physical width over 360 (scale factor times zoom).
                let css = sz.width as f64 / body_window::WIDTH;
                let inside = {
                    let rects = shared.hits.lock().expect("hits lock");
                    hit::inside(c.x, c.y, pos.x as f64, pos.y as f64, css, &rects)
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
    // The plug-ins (Orca), paused until the core's first effects resume them. They are
    // added to the tray menu here, on the main thread (this runs in Tauri's setup).
    {
        let old_snapshot = shared.state.lock().expect("state lock").old_snapshot.take();
        let moved = old_snapshot.is_some();
        let announce_to = shared.clone();
        let ctx = crate::plugins::Ctx {
            app: app.clone(),
            home: shared.home.clone(),
            announce: Arc::new(move |a| announce_to.input(Input::Announce(a))),
        };
        let settings = shared.settings.lock().expect("settings lock").clone();
        let plugins = Plugins::start(ctx, &settings, old_snapshot);
        if let Some(m) = shared.menu.lock().expect("menu lock").as_ref() {
            plugins.add_to_menu(&m.menu);
        }
        let _ = shared.plugins.set(plugins);
        if moved {
            // state.json is written again without the Orca snapshot it used to hold.
            shared.save_state();
        }
    }

    // Timers and reminders saved before the last quit, and Windows' local time rules.
    crate::assistant::prepare_core(&mut core, &shared.home);
    // The brain's lanes: the local model is set up now (nothing loads until a turn falls
    // to it, and the core's first effects say whether it may), the router when the brain
    // has opened.
    {
        let settings = shared.settings.lock().expect("settings lock").clone();
        let _ = shared
            .lanes
            .set(crate::lanes::Lanes::new(&shared.home, &settings));
    }

    // The brain opens on its own thread (it asks Claude Code whether it is signed in).
    {
        let shared = shared.clone();
        let app = app.clone();
        std::thread::Builder::new()
            .name("brain-open".into())
            .spawn(move || {
                let (s, lanes) = {
                    let st = shared.settings.lock().expect("settings lock");
                    (st.brain.clone(), st.lanes.clone().clamped())
                };
                let local = shared.lanes.get().and_then(|l| l.local.clone());
                let r = crate::brain_link::open(&shared.home, &s, &lanes, local, wall_ms()).map(
                    |(brain, router)| {
                        if let Some(l) = shared.lanes.get() {
                            l.set_router(router);
                        }
                        Arc::new(brain)
                    },
                );
                if let Some(l) = shared.lanes.get() {
                    l.set_opened();
                }
                let _ = shared.tx.send(Msg::BrainReady(r));
                crate::lanes::refresh(&app, &shared);
            })
            .expect("brain-open thread");
    }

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
                brain: BrainSlot::Starting,
                turns: HashMap::new(),
                facts: Vec::new(),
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
                // A change of the PC's clock moves the timers (milestone 4).
                let clock_fx = core.sync_clock(wall_ms(), t);
                let mut fx = match msg {
                    Ok(Msg::Input(i)) => {
                        if let Input::Reply {
                            turn,
                            reply: Reply::Done | Reply::Failed(_),
                        } = &i
                        {
                            exec.turns.remove(turn);
                        }
                        core.handle(i, t)
                    }
                    Ok(Msg::BrainReady(r)) => {
                        exec.brain = match r {
                            Ok(b) => BrainSlot::Ready(b),
                            Err(why) => {
                                log::warn!("brain: not available: {why}");
                                BrainSlot::Off(why)
                            }
                        };
                        Vec::new()
                    }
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
                        if let Some(l) = shared.lanes.get() {
                            l.stop();
                        }
                        if let Some(p) = shared.plugins.get() {
                            p.stop();
                        }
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
                fx.splice(0..0, clock_fx);
                if fx.iter().any(|e| matches!(e, Effect::Ask { .. })) {
                    exec.facts = core.facts(t);
                }
                let history_changed = fx.contains(&Effect::HistoryChanged);
                if fx.contains(&Effect::RemindersChanged) {
                    crate::assistant::save_reminders(&shared.home, core.reminders());
                }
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
