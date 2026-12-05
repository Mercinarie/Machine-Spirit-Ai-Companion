//! The brain's lanes on the app's side (standalone plan, milestone 5, "Never struck dumb"):
//! the `[lanes]` settings, the local model built from them, what he says when he falls
//! back, the tray's "which brain" line, and the user's explicit "Get the local model"
//! action. The router and the local lane themselves are in `crates/ms-brain`.
//!
//! The local model only ever runs on the desktop: the core forbids it when going away
//! (`Effect::LocalModel(LocalCtl::Unload)`, next to `KillVoice` and the plug-ins' pause),
//! which kills a loaded model and waits until its process is gone.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use ms_brain::Fallback;
use ms_brain::local::{LocalConfig, LocalModel};
use ms_brain::router::{FallbackWhy, LaneKind, Router, RouterConfig, RouterStatus};
use serde::{Deserialize, Serialize};
use tauri::menu::{IsMenuItem, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Wry};

use crate::core::LocalCtl;
use crate::settings::Settings;
use crate::shell::Shared;

/// `[lanes]` in `config.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LanesSettings {
    /// The lanes in the order they are tried: "claude" (Claude Code on the plan login),
    /// "local" (the local model). "claude-api" (an API key, milestone 9) is understood and
    /// skipped until it is built.
    pub order: Vec<String>,
    /// The share guard: past this much of the five-hour window (0.0 to 1.0), questions go
    /// to the next lane until the window resets. Above 1.0 turns it off.
    pub five_hour_share: f64,
    /// The same for the weekly window.
    pub seven_day_share: f64,
    /// The local model (`[lanes.local]`).
    pub local: LocalSettings,
}

impl Default for LanesSettings {
    fn default() -> Self {
        Self {
            order: vec!["claude".into(), "local".into()],
            five_hour_share: 0.8,
            seven_day_share: 0.9,
            local: LocalSettings::default(),
        }
    }
}

/// `[lanes.local]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalSettings {
    /// `llama-server.exe`; empty means `runtime\llama\llama-server.exe` in the companion's
    /// folder, where "Get the local model" puts it.
    pub server: String,
    /// The model: a path, or a file name in `models\local`; empty means the default model.
    pub model: String,
    /// Layers on the graphics card: "all", "auto" or a number.
    pub gpu_layers: String,
    /// The context window, in tokens.
    pub context: u32,
    /// The longest answer, in tokens.
    pub max_tokens: u32,
    /// Unloaded after this many idle minutes.
    pub idle_minutes: u64,
    /// Run at below-normal priority, so it never competes with your work. While the
    /// processor is saturated (a big build) an answer can then wait seconds to start;
    /// false runs it at normal priority while it is loaded.
    pub below_normal: bool,
}

impl Default for LocalSettings {
    fn default() -> Self {
        Self {
            server: String::new(),
            model: String::new(),
            gpu_layers: "all".into(),
            context: 8192,
            max_tokens: 400,
            idle_minutes: 3,
            below_normal: true,
        }
    }
}

impl LanesSettings {
    pub fn clamped(mut self) -> Self {
        let share = |v: f64, d: f64| if v.is_finite() { v.clamp(0.1, 2.0) } else { d };
        self.five_hour_share = share(self.five_hour_share, 0.8);
        self.seven_day_share = share(self.seven_day_share, 0.9);
        self.local.context = self.local.context.clamp(1024, 65536);
        self.local.max_tokens = self.local.max_tokens.clamp(32, 4096);
        self.local.idle_minutes = self.local.idle_minutes.clamp(1, 60);
        if self.local.gpu_layers.trim().is_empty() {
            self.local.gpu_layers = "all".into();
        }
        self
    }

    /// The lanes to build, in order. Unknown names and lanes not built yet are logged and
    /// left out; a name given twice counts once.
    pub fn kinds(&self) -> Vec<LaneKind> {
        let mut out = Vec::new();
        for name in &self.order {
            match LaneKind::parse(name) {
                Some(LaneKind::ClaudeApi) => {
                    log::info!("lanes: \"claude-api\" comes with milestone 9; skipped for now")
                }
                Some(k) if !out.contains(&k) => out.push(k),
                Some(_) => {}
                None => log::warn!("lanes: unknown lane {name:?} in [lanes] order; skipped"),
            }
        }
        out
    }

    pub fn router_config(&self) -> RouterConfig {
        RouterConfig {
            five_hour_share: self.five_hour_share,
            seven_day_share: self.seven_day_share,
            ..RouterConfig::default()
        }
    }
}

/// The model "Get the local model" downloads: the plan's 8-billion class at 4 bits.
/// `tools/local-model.manifest.json` holds its address and hash; a test keeps the two in
/// step.
pub const DEFAULT_MODEL_FILE: &str = "Qwen3-8B-Q4_K_M.gguf";
pub const DEFAULT_MODEL_WORDS: &str = "Qwen3 8B at 4 bits (5.0 GB)";
/// The model and llama.cpp's server together, in bytes.
pub const DOWNLOAD_BYTES: u64 = 5_027_783_488 + 38_612_643;

/// `runtime\llama` in the companion's folder.
pub fn runtime_dir(home: &Path) -> PathBuf {
    home.join("runtime").join("llama")
}

/// `models\local` in the companion's folder.
pub fn models_dir(home: &Path) -> PathBuf {
    home.join("models").join("local")
}

/// The local lane's settings, with the default places filled in.
pub fn local_config(home: &Path, s: &LocalSettings) -> LocalConfig {
    let brain = crate::brain_link::brain_dir(home);
    let server = match s.server.trim() {
        "" => runtime_dir(home).join("llama-server.exe"),
        p => PathBuf::from(p),
    };
    let model = match s.model.trim() {
        "" => models_dir(home).join(DEFAULT_MODEL_FILE),
        m if Path::new(m).is_absolute() => PathBuf::from(m),
        m => models_dir(home).join(m),
    };
    LocalConfig {
        server_exe: server,
        model,
        persona_file: brain.join("persona.md"),
        work_dir: brain,
        gpu_layers: s.gpu_layers.trim().to_owned(),
        context: s.context,
        max_tokens: s.max_tokens,
        idle: Duration::from_secs(s.idle_minutes * 60),
        load_timeout: Duration::from_secs(90),
        first_word_timeout: Duration::from_secs(20),
        turn_timeout: Duration::from_secs(120),
        below_normal: s.below_normal,
    }
}

/// What the shell holds: the local model (when it is in the order) and, once the brain has
/// opened, the router.
pub struct Lanes {
    pub local: Option<Arc<LocalModel>>,
    router: OnceLock<Arc<Router>>,
    /// The brain has finished opening (with or without a router).
    opened: AtomicBool,
    /// A refresher thread is keeping the tray line's times current.
    refreshing: AtomicBool,
    /// The user's "Local only" (`[assistant] local_only`, milestone 4): the router tries
    /// no Claude lane. Kept here too, so a switch before the router exists is not lost.
    local_only: AtomicBool,
}

impl Lanes {
    pub fn new(home: &Path, settings: &Settings) -> Self {
        let lanes = settings.lanes.clone().clamped();
        let local = lanes.kinds().contains(&LaneKind::Local).then(|| {
            let cfg = local_config(home, &lanes.local);
            log::info!(
                "lanes: local model {} ({})",
                cfg.model.display(),
                if cfg.model.is_file() && cfg.server_exe.is_file() {
                    "on disk"
                } else {
                    "not downloaded"
                }
            );
            Arc::new(LocalModel::new(cfg))
        });
        Self {
            local,
            router: OnceLock::new(),
            opened: AtomicBool::new(false),
            refreshing: AtomicBool::new(false),
            local_only: AtomicBool::new(settings.assistant.local_only),
        }
    }

    pub fn set_router(&self, r: Arc<Router>) {
        let _ = self.router.set(r);
        if let Some(r) = self.router.get() {
            r.set_local_only(self.local_only.load(Ordering::SeqCst));
        }
    }

    /// The user's "Local only" switch: no Claude lane is tried; the local lane still is.
    pub fn set_local_only(&self, on: bool) {
        self.local_only.store(on, Ordering::SeqCst);
        if let Some(r) = self.router.get() {
            r.set_local_only(on);
        }
    }

    /// Some lane would take a question now (false before the router exists).
    pub fn can_answer(&self) -> bool {
        self.router.get().is_some_and(|r| r.status().next.is_some())
    }

    /// The brain has finished opening; without a router it is off.
    pub fn set_opened(&self) {
        self.opened.store(true, Ordering::SeqCst);
    }

    /// The core's word on the local model: forbid (and kill) when going away, allow on the
    /// desktop. Runs on the driver thread and returns when a killed model is gone.
    pub fn control(&self, ctl: LocalCtl) {
        if let Some(m) = &self.local {
            m.allow(ctl == LocalCtl::Allow);
        }
    }

    /// Unloads the local model at quit.
    pub fn stop(&self) {
        if let Some(m) = &self.local {
            m.allow(false);
        }
    }

    fn local_view(&self) -> LocalView {
        match &self.local {
            None => LocalView::Off,
            Some(m) if m.loaded() => LocalView::Loaded(m.config().model_name()),
            Some(m) => match m.files_ready() {
                Ok(()) => LocalView::Ready(m.config().model_name()),
                Err(_) => LocalView::Missing,
            },
        }
    }

    pub fn view(&self) -> TrayView {
        let now = crate::shell::wall_ms();
        let status = self.router.get().map(|r| r.status());
        let mut v = view(status.as_ref(), &self.local_view(), now, &|t| {
            crate::brain_link::local_when(t, now)
        });
        if status.is_none() && self.opened.load(Ordering::SeqCst) {
            v.line = "Brain: off (see core.log)".into();
        }
        v
    }
}

/// The local model as the tray shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalView {
    /// Not in `[lanes] order`.
    Off,
    /// Not downloaded.
    Missing,
    Ready(String),
    Loaded(String),
}

/// The tray's "which brain" line and its submenu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayView {
    /// "Brain: Claude (haiku)", "Brain: local (Claude spent until 15:40)".
    pub line: String,
    /// "Plan used: 27% of 5 hours, 15% of the week".
    pub usage: String,
    /// "Local model: not downloaded".
    pub local: String,
    pub can_get: bool,
    pub can_unload: bool,
    /// Something on the line changes with time (a rest ends, an idle model unloads).
    pub timed: bool,
}

/// What the tray shows, from the router's status and the local model.
pub fn view(
    st: Option<&RouterStatus>,
    local: &LocalView,
    now: u64,
    when: &dyn Fn(u64) -> String,
) -> TrayView {
    let rest = st.and_then(|s| s.claude_rest).filter(|r| r.until_ms > now);
    let line = match st {
        None => "Brain: waking".to_owned(),
        Some(s) if s.local_only => match &s.next {
            Some(_) => "Brain: local (Local only)".to_owned(),
            None => "Brain: none (Local only, no local model)".to_owned(),
        },
        Some(s) => match &s.next {
            None => match rest {
                Some(r) if r.why == FallbackWhy::Limit => {
                    format!("Brain: none (Claude spent until {})", when(r.until_ms))
                }
                _ => "Brain: none ready".to_owned(),
            },
            Some((LaneKind::Local, _)) => match rest {
                Some(r) => match r.why {
                    FallbackWhy::Limit => {
                        format!("Brain: local (Claude spent until {})", when(r.until_ms))
                    }
                    FallbackWhy::Guard => {
                        format!(
                            "Brain: local (sparing your plan until {})",
                            when(r.until_ms)
                        )
                    }
                    FallbackWhy::Unreachable => "Brain: local (Claude not answering)".to_owned(),
                    FallbackWhy::Down => "Brain: local (Claude is down)".to_owned(),
                },
                None => "Brain: local".to_owned(),
            },
            Some((_, label)) => format!("Brain: {label}"),
        },
    };
    let usage = match st.and_then(|s| s.reading.as_ref()) {
        Some(r) => {
            let pct =
                |v: Option<f64>| v.map_or_else(|| "?".to_owned(), |v| format!("{:.0}%", v * 100.0));
            format!(
                "Plan used: {} of 5 hours, {} of the week",
                pct(r.limits.five_hour),
                pct(r.limits.seven_day)
            )
        }
        None => "Plan used: no reading yet".to_owned(),
    };
    let local_line = match local {
        LocalView::Off => "Local model: off in config.toml".to_owned(),
        LocalView::Missing => "Local model: not downloaded".to_owned(),
        LocalView::Ready(n) => format!("Local model: {n}, not loaded"),
        LocalView::Loaded(n) => format!("Local model: {n}, loaded"),
    };
    TrayView {
        line,
        usage,
        local: local_line,
        can_get: *local == LocalView::Missing,
        can_unload: matches!(local, LocalView::Loaded(_)),
        timed: rest.is_some() || matches!(local, LocalView::Loaded(_)),
    }
}

/// The one line he says before the first answer from the local model (tell once).
pub fn notice_line(fb: &Fallback, now: u64) -> String {
    let when = fb.until_ms.map(|t| crate::brain_link::local_when(t, now));
    match (fb.why, when) {
        (FallbackWhy::Limit, Some(w)) => {
            format!("My link to Claude is spent until {w}. I am on local thought until then.")
        }
        (FallbackWhy::Limit, None) => {
            "My link to Claude is spent for now. I am on local thought.".to_owned()
        }
        (FallbackWhy::Guard, Some(w)) => format!(
            "Your plan is nearly spent, so I leave the rest for your work and use local thought until {w}."
        ),
        (FallbackWhy::Guard, None) => {
            "Your plan is nearly spent, so I leave the rest for your work and use local thought."
                .to_owned()
        }
        (FallbackWhy::Unreachable, _) => {
            "My link to Claude is not answering, so this is local thought.".to_owned()
        }
        (FallbackWhy::Down, _) => "My link to Claude is down, so this is local thought.".to_owned(),
    }
}

// ---- the tray line ----

const GET_ID: &str = "brain_get_local";
const UNLOAD_ID: &str = "brain_unload_local";

/// The tray's "which brain" line: a submenu whose text says which brain is in use, holding
/// the plan's usage, the local model's state, and the download and unload actions.
pub struct BrainMenu {
    line: Submenu<Wry>,
    usage: MenuItem<Wry>,
    local: MenuItem<Wry>,
    get: MenuItem<Wry>,
    unload: MenuItem<Wry>,
}

impl BrainMenu {
    /// Built in `tray::build_menu`, before the router exists.
    pub fn build(app: &AppHandle) -> tauri::Result<Self> {
        let usage = MenuItem::with_id(
            app,
            "brain_usage",
            "Plan used: no reading yet",
            false,
            None::<&str>,
        )?;
        let local = MenuItem::with_id(app, "brain_local", "Local model", false, None::<&str>)?;
        let sep = PredefinedMenuItem::separator(app)?;
        let get = MenuItem::with_id(
            app,
            GET_ID,
            format!(
                "Get the local model ({:.1} GB download)…",
                DOWNLOAD_BYTES as f64 / 1e9
            ),
            false,
            None::<&str>,
        )?;
        let unload = MenuItem::with_id(
            app,
            UNLOAD_ID,
            "Unload the local model",
            false,
            None::<&str>,
        )?;
        let items: [&dyn IsMenuItem<Wry>; 5] = [&usage, &local, &sep, &get, &unload];
        let line = Submenu::with_items(app, "Brain: waking", true, &items)?;
        Ok(Self {
            line,
            usage,
            local,
            get,
            unload,
        })
    }

    pub fn item(&self) -> &Submenu<Wry> {
        &self.line
    }

    /// Main thread.
    fn show(&self, v: &TrayView) {
        let _ = self.line.set_text(&v.line);
        let _ = self.usage.set_text(&v.usage);
        let _ = self.local.set_text(&v.local);
        let _ = self.get.set_enabled(v.can_get);
        let _ = self.unload.set_enabled(v.can_unload);
    }
}

/// Brings the tray line up to date (from any thread). While it shows something that ends
/// by itself (a rest, a loaded model), it looks again every 20 seconds until it does not.
pub fn refresh(app: &AppHandle, shared: &Arc<Shared>) {
    let Some(lanes) = shared.lanes.get() else {
        return;
    };
    let v = lanes.view();
    let s2 = shared.clone();
    let shown = v.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(m) = s2.menu.lock().expect("menu lock").as_ref() {
            m.brain.show(&shown);
        }
    });
    if v.timed && !lanes.refreshing.swap(true, Ordering::SeqCst) {
        let (app, shared) = (app.clone(), shared.clone());
        std::thread::Builder::new()
            .name("brain-tray".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_secs(20));
                    if shared.quitting.load(Ordering::SeqCst) {
                        return;
                    }
                    let Some(lanes) = shared.lanes.get() else {
                        return;
                    };
                    let v = lanes.view();
                    let s2 = shared.clone();
                    let shown = v.clone();
                    let _ = app.run_on_main_thread(move || {
                        if let Some(m) = s2.menu.lock().expect("menu lock").as_ref() {
                            m.brain.show(&shown);
                        }
                    });
                    if !v.timed {
                        lanes.refreshing.store(false, Ordering::SeqCst);
                        return;
                    }
                }
            })
            .ok();
    }
}

/// A tray item of the brain line; true when it was one (main thread).
pub fn on_menu(app: &AppHandle, shared: &Shared, id: &str) -> bool {
    use tauri::Manager as _;
    match id {
        GET_ID => {
            ask_to_download(shared.home.clone());
            true
        }
        UNLOAD_ID => {
            if let Some(m) = shared.lanes.get().and_then(|l| l.local.clone()) {
                std::thread::spawn(move || {
                    m.unload();
                });
            }
            let shared: Arc<Shared> = app.state::<Arc<Shared>>().inner().clone();
            let app = app.clone();
            // After the unload, which takes a moment.
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(500));
                refresh(&app, &shared);
            });
            true
        }
        _ => false,
    }
}

/// The user's explicit agreement, then the download in its own console window
/// (`tools/local-model.ps1`, which checks every file's size and hash). Nothing is
/// downloaded without the Yes.
fn ask_to_download(home: PathBuf) {
    std::thread::Builder::new()
        .name("local-model-ask".into())
        .spawn(move || {
            let Some(script) = find_tool("local-model.ps1") else {
                log::error!("lanes: tools\\local-model.ps1 not found beside or above the program");
                message(
                    "The download script (tools\\local-model.ps1) is not beside the program, so the local model cannot be fetched from here.",
                    false,
                );
                return;
            };
            let text = format!(
                "Download the local model?\n\n{DEFAULT_MODEL_WORDS} and llama.cpp's server, {:.1} GB in all, into\n{}\n\nIt answers only when Claude cannot. It loads only on the desktop, unloads after {} idle minutes, and is killed the moment a game starts.",
                DOWNLOAD_BYTES as f64 / 1e9,
                home.display(),
                LocalSettings::default().idle_minutes
            );
            if !message(&text, true) {
                log::info!("lanes: the owner declined the local model download");
                return;
            }
            log::info!("lanes: the owner agreed; starting {}", script.display());
            let mut cmd = std::process::Command::new("powershell.exe");
            cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
                .arg(&script)
                .arg("-Dest")
                .arg(&home);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
                cmd.creation_flags(CREATE_NEW_CONSOLE);
            }
            if let Err(e) = cmd.spawn() {
                log::error!("lanes: could not start the download: {e}");
            }
        })
        .ok();
}

/// A file in `tools/` beside or above the program (the repo now; the install folder from
/// milestone 6).
pub fn find_tool(name: &str) -> Option<PathBuf> {
    let starts = [std::env::current_exe().ok(), std::env::current_dir().ok()];
    starts.into_iter().flatten().find_map(|s| {
        s.ancestors()
            .map(|d| d.join("tools").join(name))
            .find(|p| p.is_file())
    })
}

/// A Windows message box; with `ask`, Yes and No (true for Yes).
fn message(text: &str, ask: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_SETFOREGROUND, MB_YESNO, MessageBoxW,
    };
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (t, c) = (wide(text), wide("Machine Spirit"));
    let flags = if ask {
        MB_YESNO | MB_ICONQUESTION
    } else {
        MB_OK | MB_ICONINFORMATION
    } | MB_SETFOREGROUND;
    // SAFETY: both strings are NUL-terminated and outlive the call.
    unsafe { MessageBoxW(std::ptr::null_mut(), t.as_ptr(), c.as_ptr(), flags) == IDYES }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ms_brain::Limits;
    use ms_brain::router::{Reading, Rest};

    fn status(next: Option<LaneKind>, rest: Option<Rest>) -> RouterStatus {
        RouterStatus {
            next: next.map(|k| {
                (
                    k,
                    match k {
                        LaneKind::Local => "Local (Qwen3-8B-Q4_K_M)".into(),
                        _ => "Claude (haiku)".into(),
                    },
                )
            }),
            last: None,
            claude_rest: rest,
            reading: Some(Reading {
                limits: Limits {
                    five_hour: Some(0.27),
                    seven_day: Some(0.151),
                    ..Limits::default()
                },
                at_ms: 0,
            }),
            order: vec![LaneKind::ClaudePlan, LaneKind::Local],
            local_only: false,
        }
    }

    const NOW: u64 = 1_796_400_000_000;
    fn when(_: u64) -> String {
        "15:40".into()
    }

    #[test]
    fn the_tray_says_local_only() {
        let mut st = status(Some(LaneKind::Local), None);
        st.local_only = true;
        let v = view(Some(&st), &LocalView::Ready("q.gguf".into()), NOW, &when);
        assert_eq!(v.line, "Brain: local (Local only)");
        st.next = None;
        let v = view(Some(&st), &LocalView::Missing, NOW, &when);
        assert_eq!(v.line, "Brain: none (Local only, no local model)");
    }

    #[test]
    fn the_tray_says_which_brain() {
        let v = view(
            Some(&status(Some(LaneKind::ClaudePlan), None)),
            &LocalView::Missing,
            NOW,
            &when,
        );
        assert_eq!(v.line, "Brain: Claude (haiku)");
        assert_eq!(v.usage, "Plan used: 27% of 5 hours, 15% of the week");
        assert_eq!(v.local, "Local model: not downloaded");
        assert!(v.can_get && !v.can_unload && !v.timed);

        let rest = |why| {
            Some(Rest {
                until_ms: NOW + 60_000,
                why,
            })
        };
        let line = |why| {
            view(
                Some(&status(Some(LaneKind::Local), rest(why))),
                &LocalView::Loaded("Qwen3-8B-Q4_K_M".into()),
                NOW,
                &when,
            )
        };
        assert_eq!(
            line(FallbackWhy::Limit).line,
            "Brain: local (Claude spent until 15:40)"
        );
        assert_eq!(
            line(FallbackWhy::Guard).line,
            "Brain: local (sparing your plan until 15:40)"
        );
        assert_eq!(
            line(FallbackWhy::Unreachable).line,
            "Brain: local (Claude not answering)"
        );
        let v = line(FallbackWhy::Limit);
        assert_eq!(v.local, "Local model: Qwen3-8B-Q4_K_M, loaded");
        assert!(v.can_unload && !v.can_get && v.timed);

        // Spent with nothing to fall to.
        let v = view(
            Some(&status(None, rest(FallbackWhy::Limit))),
            &LocalView::Missing,
            NOW,
            &when,
        );
        assert_eq!(v.line, "Brain: none (Claude spent until 15:40)");
        assert_eq!(
            view(None, &LocalView::Off, NOW, &when).line,
            "Brain: waking"
        );
        // A rest that is over is not shown.
        let v = view(
            Some(&status(
                Some(LaneKind::ClaudePlan),
                Some(Rest {
                    until_ms: NOW - 1,
                    why: FallbackWhy::Limit,
                }),
            )),
            &LocalView::Ready("m".into()),
            NOW,
            &when,
        );
        assert!(!v.timed);
        for t in [&v.line, &v.usage, &v.local] {
            assert!(t.chars().count() < 60, "{t}");
        }
    }

    #[test]
    fn notices_are_one_short_sentence_or_two() {
        let now = NOW;
        for why in [
            FallbackWhy::Limit,
            FallbackWhy::Guard,
            FallbackWhy::Unreachable,
            FallbackWhy::Down,
        ] {
            for until_ms in [None, Some(now + 3_600_000)] {
                let l = notice_line(&Fallback { why, until_ms }, now);
                assert!(
                    ms_protocol::validate_text(&l).is_ok() && l.len() < 120,
                    "{l}"
                );
                assert!(
                    l.ends_with('.'),
                    "the sentence cutter sends it on its own: {l}"
                );
            }
        }
        let l = notice_line(
            &Fallback {
                why: FallbackWhy::Limit,
                until_ms: Some(now + 60_000),
            },
            now,
        );
        assert!(l.starts_with("My link to Claude is spent until "), "{l}");
        assert!(l.ends_with("I am on local thought until then."), "{l}");
    }

    #[test]
    fn settings_have_room_for_the_api_lane() {
        let s = LanesSettings::default();
        assert_eq!(s.kinds(), [LaneKind::ClaudePlan, LaneKind::Local]);
        let s: LanesSettings =
            toml::from_str("order = [\"claude-api\", \"claude\", \"local\", \"local\", \"x\"]")
                .unwrap();
        // The API lane is understood and skipped until milestone 9.
        assert_eq!(s.kinds(), [LaneKind::ClaudePlan, LaneKind::Local]);
        let s: LanesSettings = toml::from_str("order = [\"local\", \"claude\"]").unwrap();
        assert_eq!(s.kinds(), [LaneKind::Local, LaneKind::ClaudePlan]);
        let s: LanesSettings =
            toml::from_str("five_hour_share = 7.0\n[local]\nidle_minutes = 0\ngpu_layers = \"\"\n")
                .unwrap();
        let s = s.clamped();
        assert_eq!(s.five_hour_share, 2.0);
        assert_eq!(s.local.idle_minutes, 1);
        assert_eq!(s.local.gpu_layers, "all");
        assert_eq!(s.seven_day_share, 0.9);
    }

    #[test]
    fn lanes_are_their_own_table_in_config_toml() {
        let text = toml::to_string_pretty(&Settings::default()).unwrap();
        assert!(
            text.contains("[lanes]") && text.contains("[lanes.local]"),
            "{text}"
        );
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(back.lanes, LanesSettings::default());
        // A config.toml from before milestone 5 gets the defaults.
        let old: Settings = toml::from_str(
            "hold_seconds = 7
[brain]
model = \"haiku\"
",
        )
        .unwrap();
        assert_eq!(old.lanes, LanesSettings::default());
    }

    #[test]
    fn the_local_model_lives_in_the_companions_folder() {
        let home = Path::new(r"C:\Users\o\AppData\Local\MachineSpirit");
        let c = local_config(home, &LocalSettings::default());
        assert_eq!(c.server_exe, home.join(r"runtime\llama\llama-server.exe"));
        assert_eq!(c.model, home.join(r"models\local").join(DEFAULT_MODEL_FILE));
        assert_eq!(c.persona_file, home.join(r"brain\persona.md"));
        assert_eq!(c.idle, Duration::from_secs(180));
        let named = LocalSettings {
            model: "qwen2.5-0.5b-instruct-q4_k_m.gguf".into(),
            ..LocalSettings::default()
        };
        assert_eq!(
            local_config(home, &named).model,
            home.join(r"models\local\qwen2.5-0.5b-instruct-q4_k_m.gguf")
        );
        let full = LocalSettings {
            model: r"D:\m\x.gguf".into(),
            server: r"D:\llama\llama-server.exe".into(),
            ..LocalSettings::default()
        };
        let c = local_config(home, &full);
        assert_eq!(c.model, PathBuf::from(r"D:\m\x.gguf"));
        assert_eq!(c.server_exe, PathBuf::from(r"D:\llama\llama-server.exe"));
    }

    /// The tray's download size and default model agree with the download script's
    /// manifest.
    #[test]
    fn the_manifest_matches_what_the_tray_promises() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/local-model.manifest.json");
        let m: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
        let rt = &m["runtime"];
        let model = &m["models"]["default"];
        assert_eq!(model["file"], DEFAULT_MODEL_FILE);
        assert_eq!(
            model["size"].as_u64().unwrap() + rt["size"].as_u64().unwrap(),
            DOWNLOAD_BYTES
        );
        for e in [rt, model, &m["models"]["test"]] {
            assert_eq!(e["sha256"].as_str().unwrap().len(), 64);
            assert!(e["url"].as_str().unwrap().starts_with("https://"));
        }
    }
}
