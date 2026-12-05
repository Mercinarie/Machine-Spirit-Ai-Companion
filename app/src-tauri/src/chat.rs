//! The chat panel (standalone plan, milestone 3, section 5): a second small window beside
//! the character, so he can be used with no microphone and no sound. Type a question, read
//! the answer as it streams in, scroll back through the conversation and past updates.
//!
//! - **Where it opens.** Beside the body, wherever it sits (or would appear, when the body
//!   window does not exist): on the side of that monitor's work area with more room, its
//!   bottom edge level with the body's, kept inside the work area ([`dock`]). While docked
//!   it follows the body when the owner drags it. Dragging the panel by its title bar
//!   undocks it; its place is then remembered for the monitor the body is on
//!   (`[chat.places]`), and the panel's dock button forgets it again.
//! - **Who decides.** The core opens and closes it (`Effect::OpenPanel`, `ClosePanel`) and
//!   hands it the body events it shows (`Effect::ToPanel`). It is destroyed, never hidden,
//!   when closed, when unused for 10 minutes, and when the owner games or pauses: a second
//!   WebView2 costs about 80-100 MB while it exists.
//! - **Safety.** A normal window that takes the keyboard, with the body's content security
//!   policy and WebView2 switches, and its own short list of commands (`capabilities/
//!   chat.json`). Everything goes through the core; the page makes no network requests.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ms_protocol::{Announcement, BODY_WINDOW_LABEL, BodyEvent};
use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, State, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};

use crate::body_window::{self, Screen};
use crate::core::{AnswerLane, BodyCmd, Input, Origin, PanelIn, PanelNote};
use crate::settings::Settings;
use crate::shell::Shared;

/// The panel window's label.
pub const CHAT_WINDOW_LABEL: &str = "chat";
/// Core to panel events: the body events it shows (contract 2.3) and [`ChatEvent`]s.
pub const CHAT_EVENT: &str = "ms://chat";
/// The panel's commands, in the order `lib.rs` registers them after the body's.
pub const COMMANDS: [&str; 7] = [
    "chat_ready",
    "chat_send",
    "chat_stop",
    "chat_close",
    "chat_move_start",
    "chat_dock",
    "chat_speak",
];

/// Default size in logical pixels (plan section 5: about 380 by 560).
pub const WIDTH: f64 = 380.0;
pub const HEIGHT: f64 = 560.0;
pub const MIN_WIDTH: f64 = 300.0;
pub const MIN_HEIGHT: f64 = 320.0;
pub const MAX_WIDTH: f64 = 1000.0;
pub const MAX_HEIGHT: f64 = 1600.0;
/// Space between the body window and the docked panel, in logical pixels.
pub const GAP: f64 = 8.0;
/// Longest question the panel sends, in characters.
pub const MAX_QUESTION_CHARS: usize = 4000;
/// Conversation lines the panel opens with (the newest).
pub const OPEN_WITH_MESSAGES: usize = 60;

/// `[chat]` in `config.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatSettings {
    /// Opens and closes the panel from anywhere; empty for no key.
    pub hotkey: String,
    /// Answers to typed questions are spoken too (the panel's "speak replies" switch).
    pub speak_replies: bool,
    /// The panel's size in logical pixels, as the owner last left it.
    pub width: f64,
    pub height: f64,
    /// Where the owner dragged the panel, by the monitor the body was on at the time.
    pub places: BTreeMap<String, PanelPlace>,
}

impl Default for ChatSettings {
    fn default() -> Self {
        Self {
            hotkey: "Ctrl+Alt+Space".into(),
            speak_replies: false,
            width: WIDTH,
            height: HEIGHT,
            places: BTreeMap::new(),
        }
    }
}

impl ChatSettings {
    pub fn clamped(mut self) -> Self {
        let fit = |v: f64, lo: f64, hi: f64, d: f64| {
            if v.is_finite() { v.clamp(lo, hi) } else { d }
        };
        self.width = fit(self.width, MIN_WIDTH, MAX_WIDTH, WIDTH);
        self.height = fit(self.height, MIN_HEIGHT, MAX_HEIGHT, HEIGHT);
        self.places
            .retain(|_, p| p.x.is_finite() && p.y.is_finite() && !p.on.trim().is_empty());
        self
    }
}

/// An undocked panel's place: on monitor `on`, in logical pixels from the top left of its
/// work area.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PanelPlace {
    pub on: String,
    pub x: f64,
    pub y: f64,
}

// ---- placement (pure, tested) ----

/// A rectangle in logical pixels of one monitor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl LRect {
    fn right(&self) -> f64 {
        self.x + self.w
    }
    fn bottom(&self) -> f64 {
        self.y + self.h
    }
    /// In physical pixels of a monitor with this scale factor: `(x, y, width, height)`.
    pub fn physical(&self, scale: f64) -> (i32, i32, u32, u32) {
        (
            (self.x * scale).round() as i32,
            (self.y * scale).round() as i32,
            (self.w * scale).round() as u32,
            (self.h * scale).round() as u32,
        )
    }
}

/// Which side of the body the docked panel is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockSide {
    Left,
    Right,
}

/// A monitor's work area in logical pixels.
pub fn work_area(s: &Screen) -> LRect {
    LRect {
        x: s.work_x as f64 / s.scale,
        y: s.work_y as f64 / s.scale,
        w: s.work_w as f64 / s.scale,
        h: s.work_h as f64 / s.scale,
    }
}

/// The panel's size, made to fit in the work area.
fn fit_size(size: (f64, f64), area: LRect) -> (f64, f64) {
    (size.0.min(area.w).round(), size.1.min(area.h).round())
}

/// Keeps a rectangle of size `(w, h)` with its top left at `(x, y)` inside `area`.
fn keep_inside(x: f64, y: f64, w: f64, h: f64, area: LRect) -> LRect {
    LRect {
        x: x.clamp(area.x, (area.right() - w).max(area.x)).round(),
        y: y.clamp(area.y, (area.bottom() - h).max(area.y)).round(),
        w,
        h,
    }
}

/// Where the docked panel goes: beside `body` on the side of the work area with more room
/// (the right on a tie), its bottom edge level with the body's, kept inside the work area
/// (and no bigger than it). With no room on either side it overlaps the body rather than
/// leave the monitor.
pub fn dock(body: LRect, area: LRect, size: (f64, f64)) -> (LRect, DockSide) {
    let (w, h) = fit_size(size, area);
    let room_left = body.x - area.x;
    let room_right = area.right() - body.right();
    let side = if room_right >= room_left {
        DockSide::Right
    } else {
        DockSide::Left
    };
    let x = match side {
        DockSide::Right => body.right() + GAP,
        DockSide::Left => body.x - GAP - w,
    };
    (keep_inside(x, body.bottom() - h, w, h, area), side)
}

/// An undocked panel's rectangle from its remembered place, kept inside the work area.
pub fn undocked(place: &PanelPlace, area: LRect, size: (f64, f64)) -> LRect {
    let (w, h) = fit_size(size, area);
    keep_inside(area.x + place.x, area.y + place.y, w, h, area)
}

/// The place to remember for a panel dragged to `r` on a monitor with work area `area`.
pub fn place_of(r: LRect, on: &str, area: LRect) -> PanelPlace {
    let k = keep_inside(r.x, r.y, r.w.min(area.w), r.h.min(area.h), area);
    PanelPlace {
        on: on.to_owned(),
        x: k.x - area.x,
        y: k.y - area.y,
    }
}

/// Where the panel goes: at its remembered place for the body's monitor if that place's
/// monitor is plugged in (undocked), else docked beside the body. `body` is the body's
/// rectangle on `screens[body_screen]`. Returns the monitor, the rectangle and whether it
/// is docked.
pub fn choose(
    chat: &ChatSettings,
    screens: &[Screen],
    body_screen: usize,
    body: LRect,
    docked: bool,
) -> (usize, LRect, bool) {
    let size = (chat.width, chat.height);
    if !docked
        && let Some(place) = chat.places.get(&screens[body_screen].name)
        && let Some(i) = screens
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(&place.on))
    {
        return (i, undocked(place, work_area(&screens[i]), size), false);
    }
    let area = work_area(&screens[body_screen]);
    (body_screen, dock(body, area, size).0, true)
}

// ---- what the panel opens with ----

/// One line of the panel's conversation, as the panel receives it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entry {
    /// Unix ms.
    pub t: u64,
    /// "owner", "spirit" or "update".
    pub kind: &'static str,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<&'static str>,
    /// Which brain answered (spirit lines).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brain: Option<String>,
    /// Updates: their mood, source and longer text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mood: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// The conversation (`conversation.jsonl`, already redacted) with the past updates (the
/// history, already redacted) in line, oldest first: the newest [`OPEN_WITH_MESSAGES`]
/// messages and every update kept.
pub fn entries(messages: &[ms_brain::Message], history: &[Announcement]) -> Vec<Entry> {
    let skip = messages.len().saturating_sub(OPEN_WITH_MESSAGES);
    let mut out: Vec<Entry> = messages[skip..]
        .iter()
        .map(|m| Entry {
            t: m.t,
            kind: match m.who {
                ms_brain::Who::Owner => "owner",
                ms_brain::Who::Spirit => "spirit",
            },
            text: m.text.clone(),
            origin: m.origin.map(Origin::as_str),
            brain: m.brain.clone(),
            mood: None,
            source: None,
            detail: None,
        })
        .collect();
    out.extend(history.iter().map(|a| Entry {
        t: a.created_ms,
        kind: "update",
        text: a.text.clone(),
        origin: None,
        brain: None,
        mood: Some(a.mood.as_str()),
        source: Some(source_str(a.source)),
        detail: a.detail.clone(),
    }));
    out.sort_by_key(|e| e.t); // stable: a question stays before its answer
    out
}

/// The wire spelling of a source (`watcher`, `say`, `roundup`, `system`).
fn source_str(s: ms_protocol::Source) -> &'static str {
    use ms_protocol::Source::*;
    match s {
        Watcher => "watcher",
        Say => "say",
        Roundup => "roundup",
        System => "system",
    }
}

/// `conversation.jsonl`, read without changing it (the brain trims it at start). Bad lines
/// are skipped.
pub fn read_conversation(home: &std::path::Path) -> Vec<ms_brain::Message> {
    let path = ms_brain::Files::new(crate::brain_link::brain_dir(home)).conversation();
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// The status line's words for the lane that gave an answer, and the answer's label:
/// "Claude · haiku", "Local · qwen3-8b-q4_k_m", "Rules · no model".
pub fn lane_words(lane: AnswerLane, claude_model: &str, local_model: Option<&str>) -> String {
    match lane {
        AnswerLane::Claude => format!("Claude · {}", claude_model.trim()),
        AnswerLane::Local => format!("Local · {}", local_model.unwrap_or("model")),
        AnswerLane::Rules => "Rules · no model".into(),
    }
}

/// The status line's words for the brain before any answer has come (the plan lane).
pub fn brain_words(s: &crate::brain_link::BrainSettings) -> String {
    if s.enabled {
        format!("Claude · {}", s.model.trim())
    } else {
        "Brain off: questions go to the Home Chat".into()
    }
}

/// Core to panel, besides the body events it shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChatEvent {
    /// The answer to `chat_ready`: what to show first and the switches.
    Init {
        entries: Vec<Entry>,
        speak_replies: bool,
        brain: String,
        docked: bool,
        hotkey: String,
    },
    /// The panel was docked or undocked.
    Docked { docked: bool },
    /// Answer `id` comes from this lane (`brain`: [`lane_words`]); the status line shows it.
    Lane { id: String, brain: String },
    /// "Forget everything": the conversation lines go; the updates stay.
    Forgotten,
}

// ---- the window ----

/// The panel's state while it exists (Tauri-managed).
#[derive(Debug, Default)]
pub struct Chat {
    inner: Mutex<Runtime>,
    /// The lane words of the last answer, for the status line of a panel opened later.
    last_brain: Mutex<Option<String>>,
}

#[derive(Debug, Default)]
struct Runtime {
    /// Beside the body and following it.
    docked: bool,
    /// The owner is dragging the panel.
    moving: bool,
    /// The size the owner gave it (logical), saved when it closes.
    size: Option<(f64, f64)>,
}

impl Chat {
    fn with<T>(&self, f: impl FnOnce(&mut Runtime) -> T) -> T {
        f(&mut self.inner.lock().expect("chat lock"))
    }
}

/// The monitors and the body's rectangle on its monitor: the window's own if it exists,
/// else where it would appear.
fn body_now(app: &AppHandle, settings: &Settings) -> Option<(Vec<Screen>, usize, LRect)> {
    let screens = body_window::screens(app).ok()?;
    if let Some(w) = app.get_webview_window(BODY_WINDOW_LABEL)
        && let (Ok(pos), Ok(sz)) = (w.outer_position(), w.inner_size())
        && let Some(i) = body_window::screen_of(&screens, pos.x, pos.y, sz.width, sz.height)
    {
        let p =
            body_window::placement_from_physical(pos.x, pos.y, sz.width, sz.height, &screens[i]);
        let r = LRect {
            x: p.x,
            y: p.y,
            w: p.width,
            h: p.height,
        };
        return Some((screens, i, r));
    }
    let (i, p) = body_window::choose_place(settings, &screens)?;
    let r = LRect {
        x: p.x,
        y: p.y,
        w: p.width,
        h: p.height,
    };
    Some((screens, i, r))
}

/// Where the panel's page (its client area) is on screen, in physical pixels. The window
/// itself is larger: Windows gives a resizable window an invisible frame to grab.
fn inner_pos(w: &WebviewWindow) -> tauri::Result<(i32, i32)> {
    let p = w.inner_position()?;
    Ok((p.x, p.y))
}

/// Moves and sizes the panel so its page fills a physical rectangle, unless it is there
/// already. Position first: crossing to a monitor with another scale factor makes Windows
/// resize the window, and the size then corrects it; the frame is measured again after.
fn put(w: &WebviewWindow, (x, y, width, height): (i32, i32, u32, u32)) -> tauri::Result<()> {
    let ((ix, iy), sz) = (inner_pos(w)?, w.inner_size()?);
    let near = |a: i64, b: i64| (a - b).abs() <= 2;
    if near(ix.into(), x.into())
        && near(iy.into(), y.into())
        && near(sz.width.into(), width.into())
        && near(sz.height.into(), height.into())
    {
        return Ok(());
    }
    let frame = |w: &WebviewWindow| -> tauri::Result<(i32, i32)> {
        let (o, (ix, iy)) = (w.outer_position()?, inner_pos(w)?);
        Ok((ix - o.x, iy - o.y))
    };
    let (dx, dy) = frame(w)?;
    w.set_position(PhysicalPosition::new(x - dx, y - dy))?;
    w.set_size(PhysicalSize::new(width, height))?;
    let (dx, dy) = frame(w)?;
    w.set_position(PhysicalPosition::new(x - dx, y - dy))
}

/// Opens the panel, or brings it forward. Main thread.
pub fn open(app: &AppHandle, shared: &Arc<Shared>) {
    if let Some(w) = app.get_webview_window(CHAT_WINDOW_LABEL) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    let mut settings = shared.settings.lock().expect("settings lock").clone();
    let chat = app.state::<Chat>();
    if let Some(size) = chat.with(|r| r.size) {
        // The owner resized it last time and it was not saved (should not happen).
        (settings.chat.width, settings.chat.height) = size;
    }
    let Some((screens, bi, body)) = body_now(app, &settings) else {
        log::warn!("chat panel: no monitor to put it on");
        shared.input(Input::Panel(PanelIn::Closed));
        return;
    };
    let (si, r, docked) = choose(&settings.chat, &screens, bi, body, false);
    chat.with(|rt| {
        rt.docked = docked;
        rt.moving = false;
        rt.size = None;
    });
    let built =
        WebviewWindowBuilder::new(app, CHAT_WINDOW_LABEL, WebviewUrl::App("chat.html".into()))
            .title("Machine Spirit")
            .inner_size(r.w, r.h)
            .min_inner_size(MIN_WIDTH, MIN_HEIGHT)
            .position(r.x, r.y)
            .decorations(false)
            .resizable(true)
            .maximizable(false)
            .minimizable(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .focused(true)
            .visible(true)
            // The theme's --slate-bg, so it never flashes white before the page draws.
            .background_color(tauri::window::Color(8, 16, 18, 255))
            // Every WebView2 in the process must be made with the same switches (and these keep
            // it off the network, as for the body).
            .additional_browser_args(body_window::BROWSER_ARGS)
            .build();
    let w = match built {
        Ok(w) => w,
        Err(e) => {
            log::error!("chat panel: could not create it: {e}");
            shared.input(Input::Panel(PanelIn::Closed));
            return;
        }
    };
    if let Err(e) = put(&w, r.physical(screens[si].scale)) {
        log::warn!("chat panel: could not place it: {e}");
    }
    let (s2, w2, app2) = (shared.clone(), w.clone(), app.clone());
    w.on_window_event(move |e| match e {
        WindowEvent::Focused(f) => s2.input(Input::Panel(PanelIn::Focus(*f))),
        WindowEvent::Resized(sz) => {
            if let Ok(scale) = w2.scale_factor()
                && sz.width > 0
                && sz.height > 0
            {
                let size = (sz.width as f64 / scale, sz.height as f64 / scale);
                app2.state::<Chat>().with(|r| r.size = Some(size));
            }
        }
        WindowEvent::Destroyed => {
            if let Some((w, h)) = app2.state::<Chat>().with(|r| r.size.take()) {
                let mut s = s2.settings.lock().expect("settings lock");
                let c = ChatSettings {
                    width: w,
                    height: h,
                    ..s.chat.clone()
                }
                .clamped();
                if (c.width - s.chat.width).abs() >= 1.0 || (c.height - s.chat.height).abs() >= 1.0
                {
                    s.chat = c;
                    if let Err(e) = s.save(&s2.home) {
                        log::error!("could not save settings: {e}");
                    }
                }
            }
            log::info!("chat panel: destroyed");
            s2.input(Input::Panel(PanelIn::Closed));
        }
        _ => {}
    });
    log::info!(
        "chat panel: created on {} at {}, {} (logical), {}x{}, {}",
        screens[si].name,
        r.x,
        r.y,
        r.w,
        r.h,
        if docked {
            "beside the body"
        } else {
            "at its own place"
        }
    );
}

/// Destroys the panel (its WebView2 goes with it). Main thread.
pub fn destroy(app: &AppHandle) -> tauri::Result<()> {
    if let Some(w) = app.get_webview_window(CHAT_WINDOW_LABEL) {
        w.destroy()?;
    }
    Ok(())
}

/// Sends the panel an event, if it exists. Never logs the words.
pub fn emit<T: Serialize + Clone>(app: &AppHandle, ev: &T) {
    if app.get_webview_window(CHAT_WINDOW_LABEL).is_none() {
        return;
    }
    if let Err(e) = app.emit_to(CHAT_WINDOW_LABEL, CHAT_EVENT, ev) {
        log::warn!("could not send an event to the chat panel: {e}");
    }
}

/// A body event for the panel (`Effect::ToPanel`).
pub fn to_panel(app: &AppHandle, ev: &BodyEvent) {
    emit(app, ev);
}

/// What only the panel is told (`Effect::PanelNote`): the lane of an answer (kept for a
/// panel opened later) or that the conversation was forgotten.
pub fn note(app: &AppHandle, shared: &Shared, n: &PanelNote) {
    match n {
        PanelNote::Lane { id, lane } => {
            let model = shared
                .settings
                .lock()
                .expect("settings lock")
                .brain
                .model
                .clone();
            let local = shared
                .lanes
                .get()
                .and_then(|l| l.local.as_ref())
                .map(|m| m.config().model_name());
            let brain = lane_words(*lane, &model, local.as_deref());
            *app.state::<Chat>().last_brain.lock().expect("chat lock") = Some(brain.clone());
            emit(
                app,
                &ChatEvent::Lane {
                    id: id.clone(),
                    brain,
                },
            );
        }
        PanelNote::Forgotten => emit(app, &ChatEvent::Forgotten),
    }
}

/// Keeps a docked panel beside the body (while the owner drags the body, after a resize or
/// a snap back). Any thread; cheap when the panel is closed or undocked.
pub fn follow(app: &AppHandle, shared: &Shared) {
    let Some(w) = app.get_webview_window(CHAT_WINDOW_LABEL) else {
        return;
    };
    let chat = app.state::<Chat>();
    if !chat.with(|r| r.docked && !r.moving) {
        return;
    }
    let mut settings = shared.settings.lock().expect("settings lock").clone();
    if let Ok(sz) = w.inner_size()
        && let Ok(scale) = w.scale_factor()
    {
        (settings.chat.width, settings.chat.height) =
            (sz.width as f64 / scale, sz.height as f64 / scale);
    }
    let Some((screens, bi, body)) = body_now(app, &settings) else {
        return;
    };
    let (si, r, _) = choose(&settings.chat, &screens, bi, body, true);
    if let Err(e) = put(&w, r.physical(screens[si].scale)) {
        log::warn!("chat panel: could not follow the body: {e}");
    }
}

/// The owner let go of the panel after dragging it: it stays where it was put (kept on its
/// monitor) and that place is remembered for the body's monitor.
fn finish_move(app: &AppHandle, shared: &Shared, w: &WebviewWindow, start: (i32, i32)) {
    let chat = app.state::<Chat>();
    chat.with(|r| r.moving = false);
    let (Ok((px, py)), Ok(sz)) = (inner_pos(w), w.inner_size()) else {
        return;
    };
    if (px - start.0).abs() <= 2 && (py - start.1).abs() <= 2 {
        return; // a press on the title bar, not a drag
    }
    let settings = shared.settings.lock().expect("settings lock").clone();
    let Some((screens, bi, _)) = body_now(app, &settings) else {
        return;
    };
    let Some(pi) = body_window::screen_of(&screens, px, py, sz.width, sz.height) else {
        return;
    };
    let s = &screens[pi];
    let r = LRect {
        x: px as f64 / s.scale,
        y: py as f64 / s.scale,
        w: sz.width as f64 / s.scale,
        h: sz.height as f64 / s.scale,
    };
    let area = work_area(s);
    let place = place_of(r, &s.name, area);
    let kept = undocked(&place, area, (r.w, r.h));
    if let Err(e) = put(w, kept.physical(s.scale)) {
        log::warn!("chat panel: could not keep it on screen: {e}");
    }
    let was_docked = chat.with(|r| std::mem::replace(&mut r.docked, false));
    {
        let mut st = shared.settings.lock().expect("settings lock");
        st.chat.places.insert(screens[bi].name.clone(), place);
        if let Err(e) = st.save(&shared.home) {
            log::error!("could not save settings: {e}");
        }
    }
    log::info!(
        "chat panel: dragged to {} at {:.0}, {:.0} (logical, from its work area){}",
        s.name,
        kept.x - area.x,
        kept.y - area.y,
        if was_docked { ", undocked" } else { "" }
    );
    if was_docked {
        emit(app, &ChatEvent::Docked { docked: false });
    }
}

// ---- the panel's commands (capabilities/chat.json allows these and nothing else) ----

type S<'a> = State<'a, Arc<Shared>>;

/// The page is loaded and listening: it gets the conversation and the switches.
#[tauri::command]
pub fn chat_ready(app: AppHandle, s: S) {
    let settings = s.settings.lock().expect("settings lock").clone();
    let history = s.state.lock().expect("state lock").history.clone();
    let messages = read_conversation(&s.home);
    let chat = app.state::<Chat>();
    let docked = chat.with(|r| r.docked);
    let brain = chat
        .last_brain
        .lock()
        .expect("chat lock")
        .clone()
        .unwrap_or_else(|| {
            if settings.assistant.local_only {
                let local = s
                    .lanes
                    .get()
                    .and_then(|l| l.local.as_ref())
                    .map(|m| m.config().model_name());
                lane_words(AnswerLane::Local, "", local.as_deref())
            } else {
                brain_words(&settings.brain)
            }
        });
    let entries = entries(&messages, &history);
    log::info!(
        "chat panel: ready, opening with {} lines ({} messages, {} updates)",
        entries.len(),
        messages.len().min(OPEN_WITH_MESSAGES),
        history.len()
    );
    emit(
        &app,
        &ChatEvent::Init {
            entries,
            speak_replies: settings.chat.speak_replies,
            brain,
            docked,
            hotkey: settings.chat.hotkey.clone(),
        },
    );
}

/// A typed question (or `/orca ...`, "tell Orca ..."): the same route as heard text.
#[tauri::command]
pub fn chat_send(s: S, text: String) {
    let text: String = text.chars().take(MAX_QUESTION_CHARS).collect();
    if text.trim().is_empty() {
        return;
    }
    s.input(Input::Ask {
        text,
        origin: Origin::Typed,
    });
}

/// The stop button: the answer `id` stops, as [Dismiss] on the slate does.
#[tauri::command]
pub fn chat_stop(s: S, id: String) {
    if id.starts_with("reply-") {
        s.input(Input::Body(BodyCmd::Dismiss(id)));
    }
}

/// Esc or the close button.
#[tauri::command]
pub fn chat_close(app: AppHandle) {
    let a = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Err(e) = destroy(&a) {
            log::warn!("chat panel: {e}");
        }
    });
}

/// The owner pressed the title bar: Windows moves the window until the button is let go,
/// then [`finish_move`] keeps the place.
#[tauri::command]
pub fn chat_move_start(app: AppHandle, s: S) {
    let Some(w) = app.get_webview_window(CHAT_WINDOW_LABEL) else {
        return;
    };
    let Ok(pos) = inner_pos(&w) else {
        return;
    };
    app.state::<Chat>().with(|r| r.moving = true);
    if let Err(e) = w.start_dragging() {
        log::warn!("chat panel: could not start a drag: {e}");
        app.state::<Chat>().with(|r| r.moving = false);
        return;
    }
    let shared = s.inner().clone();
    let start = pos;
    let spawned = std::thread::Builder::new()
        .name("chat-drag".into())
        .spawn(move || {
            // Windows' own move loop has the mouse; wait for the button to come up.
            std::thread::sleep(Duration::from_millis(50));
            for _ in 0..12_000 {
                if !crate::shell::primary_button_down() || shared.quitting.load(Ordering::SeqCst) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            if let Some(w) = app.get_webview_window(CHAT_WINDOW_LABEL) {
                finish_move(&app, &shared, &w, start);
            }
        });
    if spawned.is_err() {
        log::warn!("chat panel: could not watch the drag");
    }
}

/// The dock button: back beside the body, and the remembered place for the body's
/// monitor is forgotten.
#[tauri::command]
pub fn chat_dock(app: AppHandle, s: S) {
    let settings = s.settings.lock().expect("settings lock").clone();
    if let Some((screens, bi, _)) = body_now(&app, &settings) {
        let mut st = s.settings.lock().expect("settings lock");
        if st.chat.places.remove(&screens[bi].name).is_some()
            && let Err(e) = st.save(&s.home)
        {
            log::error!("could not save settings: {e}");
        }
    }
    app.state::<Chat>().with(|r| r.docked = true);
    follow(&app, &s);
    log::info!("chat panel: docked beside the body");
    emit(&app, &ChatEvent::Docked { docked: true });
}

/// The "speak replies" switch.
#[tauri::command]
pub fn chat_speak(s: S, on: bool) {
    {
        let mut st = s.settings.lock().expect("settings lock");
        st.chat.speak_replies = on;
        if let Err(e) = st.save(&s.home) {
            log::error!("could not save settings: {e}");
        }
    }
    log::info!(
        "chat panel: speak replies {}",
        if on { "on" } else { "off" }
    );
    s.input(Input::Panel(PanelIn::SpeakReplies(on)));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(name: &str, primary: bool, x: i32, w: u32, h: u32, scale: f64) -> Screen {
        Screen {
            name: name.into(),
            primary,
            work_x: x,
            work_y: 0,
            work_w: w,
            work_h: h,
            scale,
        }
    }

    /// The test PC: main 3840x2160 at 125%, second 3840x2160 at 150% to its right, each
    /// with a taskbar (48 logical px).
    fn this_pc() -> Vec<Screen> {
        vec![
            screen(r"\\.\DISPLAY2", false, 3840, 3840, 2088, 1.5),
            screen(r"\\.\DISPLAY1", true, 0, 3840, 2100, 1.25),
        ]
    }

    fn r(x: f64, y: f64, w: f64, h: f64) -> LRect {
        LRect { x, y, w, h }
    }

    const BODY: (f64, f64) = (360.0, 420.0);
    const SIZE: (f64, f64) = (WIDTH, HEIGHT);

    fn body_at(area: LRect, corner: crate::settings::Corner) -> LRect {
        use crate::settings::Corner::*;
        let x = match corner {
            BottomRight | TopRight => area.right() - BODY.0,
            BottomLeft | TopLeft => area.x,
        };
        let y = match corner {
            BottomRight | BottomLeft => area.bottom() - BODY.1,
            TopRight | TopLeft => area.y,
        };
        r(x, y, BODY.0, BODY.1)
    }

    fn inside(p: LRect, area: LRect) -> bool {
        p.x >= area.x && p.y >= area.y && p.right() <= area.right() && p.bottom() <= area.bottom()
    }

    #[test]
    fn docks_on_the_side_with_room_in_each_corner_of_each_monitor() {
        use crate::settings::Corner::*;
        for s in this_pc() {
            let area = work_area(&s);
            for (corner, want) in [
                (BottomRight, DockSide::Left),
                (TopRight, DockSide::Left),
                (BottomLeft, DockSide::Right),
                (TopLeft, DockSide::Right),
            ] {
                let body = body_at(area, corner);
                let (p, side) = dock(body, area, SIZE);
                assert_eq!(side, want, "{corner:?} on {}", s.name);
                assert!(inside(p, area), "{corner:?} on {}: {p:?}", s.name);
                assert_eq!((p.w, p.h), SIZE);
                match side {
                    DockSide::Left => assert_eq!(p.right(), body.x - GAP),
                    DockSide::Right => assert_eq!(p.x, body.right() + GAP),
                }
                match corner {
                    // The bottom edges line up...
                    BottomRight | BottomLeft => assert_eq!(p.bottom(), body.bottom()),
                    // ...unless the panel is taller than the room above the body's bottom:
                    // then it stays on the monitor, at its top.
                    TopRight | TopLeft => assert_eq!(p.y, area.y),
                }
            }
        }
    }

    #[test]
    fn the_numbers_on_this_pc() {
        let list = this_pc();
        // Second monitor: logical work area 2560,0 2560x1392; the body bottom right at
        // 4760,972 (body_window's own test).
        let area = work_area(&list[0]);
        assert_eq!(area, r(2560.0, 0.0, 2560.0, 1392.0));
        let (p, side) = dock(r(4760.0, 972.0, 360.0, 420.0), area, SIZE);
        assert_eq!(side, DockSide::Left);
        assert_eq!(p, r(4372.0, 832.0, 380.0, 560.0));
        assert_eq!(p.physical(1.5), (6558, 1248, 570, 840));
        // Main monitor at 125%: 3072x1680; the body bottom right at 2712,1260.
        let area = work_area(&list[1]);
        let (p, _) = dock(r(2712.0, 1260.0, 360.0, 420.0), area, SIZE);
        assert_eq!(p, r(2324.0, 1120.0, 380.0, 560.0));
    }

    #[test]
    fn a_body_in_the_middle_docks_on_the_wider_side() {
        let area = r(0.0, 0.0, 1920.0, 1040.0);
        let (_, side) = dock(r(1000.0, 300.0, 360.0, 420.0), area, SIZE);
        assert_eq!(
            side,
            DockSide::Left,
            "1000 px on the left, 560 on the right"
        );
        let (_, side) = dock(r(500.0, 300.0, 360.0, 420.0), area, SIZE);
        assert_eq!(side, DockSide::Right);
        // A tie goes right.
        let (_, side) = dock(r(780.0, 300.0, 360.0, 420.0), area, SIZE);
        assert_eq!(side, DockSide::Right);
    }

    #[test]
    fn no_room_on_one_side_or_either() {
        // Room only on the left, and too little of it: the panel stays on the monitor and
        // overlaps the body a little rather than leave it.
        let area = r(0.0, 0.0, 1280.0, 720.0);
        let body = r(200.0, 300.0, 1080.0, 420.0);
        let (p, side) = dock(body, area, SIZE);
        assert_eq!(side, DockSide::Left);
        assert_eq!(p.x, 0.0);
        assert!(inside(p, area));
        // A small screen: the panel shrinks to the work area.
        let area = r(0.0, 0.0, 800.0, 450.0);
        let (p, _) = dock(r(440.0, 30.0, 360.0, 420.0), area, SIZE);
        assert_eq!((p.w, p.h), (380.0, 450.0));
        assert!(inside(p, area));
        // A body pushed partly off the bottom: the panel still fits.
        let area = r(0.0, 0.0, 1920.0, 1040.0);
        let (p, _) = dock(r(1560.0, 900.0, 360.0, 420.0), area, SIZE);
        assert!(inside(p, area), "{p:?}");
    }

    #[test]
    fn an_undocked_place_is_kept_per_body_monitor_and_on_screen() {
        let list = this_pc();
        let mut chat = ChatSettings::default();
        let body_main = r(2712.0, 1260.0, 360.0, 420.0);
        // Nothing remembered: docked.
        let (i, _, docked) = choose(&chat, &list, 1, body_main, false);
        assert_eq!((i, docked), (1, true));
        // Dragged to the second monitor while the body sat on the main one.
        let area2 = work_area(&list[0]);
        let place = place_of(r(2600.0, 100.0, 380.0, 560.0), r"\\.\DISPLAY2", area2);
        assert_eq!(place.x, 40.0);
        chat.places.insert(r"\\.\DISPLAY1".into(), place.clone());
        let (i, p, docked) = choose(&chat, &list, 1, body_main, false);
        assert_eq!((i, docked), (0, false));
        assert_eq!(p, r(2600.0, 100.0, 380.0, 560.0));
        // Following the body ignores the place.
        let (i, _, docked) = choose(&chat, &list, 1, body_main, true);
        assert_eq!((i, docked), (1, true));
        // With the body on the second monitor there is no place: docked there.
        let (i, _, docked) = choose(&chat, &list, 0, r(4760.0, 972.0, 360.0, 420.0), false);
        assert_eq!((i, docked), (0, true));
        // The place's monitor unplugged: docked beside the body.
        let main_only = vec![list[1].clone()];
        let (i, _, docked) = choose(&chat, &main_only, 0, body_main, false);
        assert_eq!((i, docked), (0, true));
        // A place off the edge (the monitor got smaller) comes back inside.
        let p = undocked(
            &PanelPlace {
                on: "x".into(),
                x: 5000.0,
                y: -50.0,
            },
            area2,
            SIZE,
        );
        assert!(inside(p, area2));
        assert_eq!((p.x, p.y), (2560.0 + 2560.0 - 380.0, 0.0));
    }

    #[test]
    fn settings_round_trip_and_clamp() {
        let mut s = Settings::default();
        assert_eq!(s.chat.hotkey, "Ctrl+Alt+Space");
        assert!(!s.chat.speak_replies);
        s.chat.speak_replies = true;
        s.chat.width = 420.0;
        s.chat.places.insert(
            r"\\.\DISPLAY1".into(),
            PanelPlace {
                on: r"\\.\DISPLAY2".into(),
                x: 12.0,
                y: 34.0,
            },
        );
        let text = toml::to_string_pretty(&s).unwrap();
        assert!(text.contains("[chat]"), "{text}");
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(back.chat, s.chat);
        let c: ChatSettings = toml::from_str("width = 5.0\nheight = 9e9\n").unwrap();
        let c = c.clamped();
        assert_eq!((c.width, c.height), (MIN_WIDTH, MAX_HEIGHT));
        assert_eq!(c.hotkey, "Ctrl+Alt+Space", "missing keys take the defaults");
    }

    #[test]
    fn opens_with_the_conversation_and_updates_in_time_order() {
        use ms_brain::{Message, Who};
        use ms_protocol::{Mood, Source};
        let m = |t, who, text: &str| Message {
            t,
            who,
            text: text.into(),
            origin: (who == Who::Owner).then_some(ms_brain::Origin::Typed),
            brain: (who == Who::Spirit).then(|| "claude-haiku-5-5".into()),
        };
        let messages = vec![
            m(100, Who::Owner, "what is seventeen times three"),
            m(100, Who::Spirit, "Fifty-one."),
            m(300, Who::Owner, "thanks"),
            m(400, Who::Spirit, "Always."),
        ];
        let mut a = Announcement::new(Source::Say, Mood::Done, "Build passed.", 200).unwrap();
        a.detail = Some("all green".into());
        let e = entries(&messages, &[a]);
        let kinds: Vec<&str> = e.iter().map(|x| x.kind).collect();
        assert_eq!(kinds, ["owner", "spirit", "update", "owner", "spirit"]);
        assert_eq!(e[0].origin, Some("typed"));
        assert_eq!(e[1].brain.as_deref(), Some("claude-haiku-5-5"));
        assert_eq!(e[2].mood, Some("done"));
        assert_eq!(e[2].source, Some("say"));
        assert_eq!(e[2].detail.as_deref(), Some("all green"));
        let json = serde_json::to_string(&e[0]).unwrap();
        assert!(!json.contains("mood"), "absent fields are left out: {json}");
        // Only the newest messages.
        let many: Vec<Message> = (0..100).map(|i| m(i, Who::Owner, "q")).collect();
        let e = entries(&many, &[]);
        assert_eq!(e.len(), OPEN_WITH_MESSAGES);
        assert_eq!(e[0].t, 40);
    }

    #[test]
    fn init_and_docked_events_have_their_types() {
        let v = serde_json::to_value(ChatEvent::Init {
            entries: vec![],
            speak_replies: true,
            brain: "Claude · haiku".into(),
            docked: true,
            hotkey: "Ctrl+Alt+Space".into(),
        })
        .unwrap();
        assert_eq!(v["type"], "init");
        assert_eq!(v["speak_replies"], true);
        let v = serde_json::to_value(ChatEvent::Docked { docked: false }).unwrap();
        assert_eq!(v, serde_json::json!({"type": "docked", "docked": false}));
        let mut b = crate::brain_link::BrainSettings::default();
        assert_eq!(brain_words(&b), "Claude · haiku");
        b.enabled = false;
        assert!(brain_words(&b).starts_with("Brain off"));
    }

    #[test]
    fn the_status_line_names_the_lane_of_each_answer() {
        assert_eq!(
            lane_words(AnswerLane::Claude, " haiku ", Some("q")),
            "Claude · haiku"
        );
        assert_eq!(
            lane_words(
                AnswerLane::Local,
                "haiku",
                Some("qwen2.5-0.5b-instruct-q4_k_m")
            ),
            "Local · qwen2.5-0.5b-instruct-q4_k_m"
        );
        assert_eq!(
            lane_words(AnswerLane::Local, "haiku", None),
            "Local · model"
        );
        assert_eq!(
            lane_words(AnswerLane::Rules, "haiku", None),
            "Rules · no model"
        );
        let v = serde_json::to_value(ChatEvent::Lane {
            id: "reply-3".into(),
            brain: "Rules · no model".into(),
        })
        .unwrap();
        assert_eq!(
            v,
            serde_json::json!({"type": "lane", "id": "reply-3", "brain": "Rules · no model"})
        );
        let v = serde_json::to_value(ChatEvent::Forgotten).unwrap();
        assert_eq!(v, serde_json::json!({"type": "forgotten"}));
    }

    #[test]
    fn reads_the_conversation_without_changing_it() {
        let home = std::env::temp_dir().join(format!("ms-chat-test-{}", std::process::id()));
        let dir = crate::brain_link::brain_dir(&home);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("conversation.jsonl");
        let text = "{\"t\":1,\"who\":\"owner\",\"text\":\"hi\",\"origin\":\"typed\"}\nnot json\n{\"t\":2,\"who\":\"spirit\",\"text\":\"Hail.\"}\n";
        std::fs::write(&path, text).unwrap();
        let m = read_conversation(&home);
        assert_eq!(m.len(), 2);
        assert_eq!(m[1].text, "Hail.");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        assert!(read_conversation(&home.join("none")).is_empty());
        let _ = std::fs::remove_dir_all(&home);
    }
}
