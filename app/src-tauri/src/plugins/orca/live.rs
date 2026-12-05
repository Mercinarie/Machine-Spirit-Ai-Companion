//! The Orca plug-in with Orca's code built in: one thread steps the link
//! ([`ms_orca::Link`]: is Orca there, is it running, then the watcher), keeps the snapshot
//! in `orca-state.json`, and answers forwards. The tray shows one line, "Orca: connected",
//! as a submenu holding the Auto / On / Off switch.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ms_orca::{Blocked, Link, LinkConfig, Presence, SendKind, Snapshot, Switch, SystemLook};
use tauri::Wry;
use tauri::menu::{CheckMenuItem, Menu, Submenu};

use super::{OrcaSettings, OrcaSwitch, SWITCH_ITEMS, lines};
use crate::core::Origin;
use crate::plugins::{Ctx, ForwardDone, PluginCtl};
use crate::shell::Shared;

/// The plug-in's own file beside `state.json`: the last snapshot, so a restart neither
/// repeats nor loses an announcement.
pub const STATE_FILE: &str = "orca-state.json";

enum Ctl {
    Pause,
    Resume,
    Switch(Switch),
    Forward(String, Origin, ForwardDone),
    Stop,
}

/// The tray's line and switch.
struct TrayMenu {
    line: Submenu<Wry>,
    items: Vec<(OrcaSwitch, CheckMenuItem<Wry>)>,
}

pub struct Orca {
    tx: Sender<Ctl>,
    ctx: Ctx,
    /// The switch as set at start (the tray's check marks start from it).
    enabled: OrcaSwitch,
    presence: Arc<Mutex<Presence>>,
    menu: Arc<Mutex<Option<TrayMenu>>>,
}

fn switch_of(s: OrcaSwitch) -> Switch {
    match s {
        OrcaSwitch::Auto => Switch::Auto,
        OrcaSwitch::On => Switch::On,
        OrcaSwitch::Off => Switch::Off,
    }
}

impl Orca {
    pub fn start(ctx: Ctx, s: &OrcaSettings, old: Option<serde_json::Value>) -> Self {
        let last = load_snapshot(&ctx.home, old);
        let config = LinkConfig {
            switch: switch_of(s.enabled),
            bot: s.bot_name.clone(),
            poll: Duration::from_secs(s.poll_seconds),
            ..LinkConfig::default()
        };
        let link = Link::new(
            SystemLook {
                setting: s.orca_exe.clone(),
            },
            config,
            last,
        );
        let presence = Arc::new(Mutex::new(link.presence()));
        let menu: Arc<Mutex<Option<TrayMenu>>> = Arc::new(Mutex::new(None));
        let (tx, rx) = std::sync::mpsc::channel();
        {
            let (ctx, presence, menu) = (ctx.clone(), presence.clone(), menu.clone());
            std::thread::Builder::new()
                .name("orca".into())
                .spawn(move || run(link, rx, ctx, presence, menu))
                .expect("orca thread");
        }
        Self {
            tx,
            ctx,
            enabled: s.enabled,
            presence,
            menu,
        }
    }

    fn send(&self, c: Ctl) {
        let _ = self.tx.send(c);
    }

    pub fn control(&self, ctl: PluginCtl) {
        self.send(match ctl {
            PluginCtl::Pause => Ctl::Pause,
            PluginCtl::Resume => Ctl::Resume,
        });
    }

    pub fn forward(&self, text: String, origin: Origin, done: ForwardDone) {
        self.send(Ctl::Forward(text, origin, done));
    }

    pub fn stop(&self) {
        self.send(Ctl::Stop);
    }

    /// "Orca: connected", "Orca: not running", "Orca: not found" (the tray line's words).
    pub fn status(&self) -> String {
        self.presence.lock().expect("presence").words().into()
    }

    pub fn add_to_menu(&self, menu: &Menu<Wry>) {
        let app = &self.ctx.app;
        let enabled = self.enabled;
        let made = (|| -> tauri::Result<TrayMenu> {
            let mut items = Vec::new();
            for (id, text, sw) in SWITCH_ITEMS {
                items.push((
                    sw,
                    CheckMenuItem::with_id(app, id, text, true, sw == enabled, None::<&str>)?,
                ));
            }
            let refs: Vec<&dyn tauri::menu::IsMenuItem<Wry>> = items
                .iter()
                .map(|(_, i)| i as &dyn tauri::menu::IsMenuItem<Wry>)
                .collect();
            let line = Submenu::with_items(
                app,
                self.presence.lock().expect("presence").words(),
                true,
                &refs,
            )?;
            // Just above the separator before Quit.
            let at = menu.items()?.len().saturating_sub(2);
            menu.insert(&line, at)?;
            Ok(TrayMenu { line, items })
        })();
        match made {
            Ok(m) => *self.menu.lock().expect("orca menu") = Some(m),
            Err(e) => log::warn!("orca: could not add the tray line: {e}"),
        }
    }

    pub fn on_menu(&self, shared: &Shared, id: &str) -> bool {
        let Some(&(_, _, sw)) = SWITCH_ITEMS.iter().find(|(i, _, _)| *i == id) else {
            return false;
        };
        {
            let mut s = shared.settings.lock().expect("settings lock");
            s.orca.enabled = sw;
            if let Err(e) = s.save(&shared.home) {
                log::error!("could not save settings: {e}");
            }
        }
        if let Some(m) = self.menu.lock().expect("orca menu").as_ref() {
            for (s, item) in &m.items {
                let _ = item.set_checked(*s == sw);
            }
        }
        log::info!("orca: switch set to {sw:?}");
        self.send(Ctl::Switch(switch_of(sw)));
        true
    }
}

/// The snapshot from `orca-state.json`, or (once) the one an older `state.json` held,
/// which is then written to `orca-state.json`.
fn load_snapshot(home: &Path, old: Option<serde_json::Value>) -> Option<Snapshot> {
    let path = home.join(STATE_FILE);
    if let Ok(text) = std::fs::read_to_string(&path) {
        match serde_json::from_str::<Snapshot>(&text) {
            Ok(s) => return Some(s),
            Err(e) => log::warn!(
                "{} does not parse ({e}); starting without it",
                path.display()
            ),
        }
        return None;
    }
    let s: Snapshot = serde_json::from_value(old?).ok()?;
    save_snapshot(home, &s);
    log::info!("orca: the snapshot moved from state.json to {STATE_FILE}");
    Some(s)
}

fn save_snapshot(home: &Path, s: &Snapshot) {
    let path: PathBuf = home.join(STATE_FILE);
    let r = serde_json::to_string_pretty(s)
        .map_err(std::io::Error::other)
        .and_then(|body| crate::settings::write_atomic(&path, &body));
    if let Err(e) = r {
        log::error!("could not save {}: {e}", path.display());
    }
}

/// The plug-in's thread: paused until the core resumes it; while running it steps the
/// link when due. Forwards are taken between steps and sent on their own thread.
fn run(
    mut link: Link<SystemLook>,
    rx: Receiver<Ctl>,
    ctx: Ctx,
    presence: Arc<Mutex<Presence>>,
    menu: Arc<Mutex<Option<TrayMenu>>>,
) {
    let mut paused = true;
    // When the next step is due; `None` while switched off (only a message wakes it).
    let mut due: Option<Instant> = None;
    let mut saved = link.snapshot().cloned();
    loop {
        let msg = if paused {
            match rx.recv() {
                Ok(m) => Some(m),
                Err(_) => return,
            }
        } else {
            let r = match due {
                Some(t) => rx.recv_timeout(t.saturating_duration_since(Instant::now())),
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match r {
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        };
        match msg {
            Some(Ctl::Pause) => {
                paused = true;
                continue;
            }
            Some(Ctl::Resume) => paused = false,
            Some(Ctl::Switch(s)) => {
                link.set_switch(s);
                show(&ctx, &presence, &menu, link.presence());
                if paused {
                    continue;
                }
            }
            Some(Ctl::Forward(text, origin, done)) => {
                forward(&mut link, text, origin, done);
                continue;
            }
            Some(Ctl::Stop) => return,
            None => {}
        }
        let step = link.step(crate::shell::wall_ms());
        due = step.next.map(|d| Instant::now() + d);
        for u in step.updates {
            (ctx.announce)(u.into_announcement());
        }
        show(&ctx, &presence, &menu, link.presence());
        // Written when anything but its time stamp changed.
        if let Some(snap) = link.snapshot() {
            let same = saved.as_ref().is_some_and(|old| {
                Snapshot {
                    taken_ms: snap.taken_ms,
                    ..old.clone()
                } == *snap
            });
            if !same {
                save_snapshot(&ctx.home, snap);
                saved = Some(snap.clone());
            }
        }
    }
}

/// The tray line follows the presence.
fn show(ctx: &Ctx, presence: &Mutex<Presence>, menu: &Arc<Mutex<Option<TrayMenu>>>, now: Presence) {
    {
        let mut p = presence.lock().expect("presence");
        if *p == now {
            return;
        }
        *p = now;
    }
    let menu = menu.clone();
    let _ = ctx.app.run_on_main_thread(move || {
        if let Some(m) = menu.lock().expect("orca menu").as_ref() {
            let _ = m.line.set_text(now.words());
        }
    });
}

/// A forward: refused at once (no Orca call) when Orca is off, absent or not running;
/// else sent on its own thread, so polling goes on.
fn forward(link: &mut Link<SystemLook>, text: String, origin: Origin, done: ForwardDone) {
    let kind = match origin {
        Origin::Voice => SendKind::Voice,
        Origin::Typed => SendKind::Typed,
    };
    let runner = match link.forward_runner() {
        Ok(r) => r,
        Err(b) => {
            log::info!("orca: forward not sent ({b:?})");
            done(Err(match b {
                Blocked::Off => lines::OFF,
                Blocked::NotFound => lines::NOT_FOUND,
                Blocked::NotRunning => lines::NOT_RUNNING,
            }
            .into()));
            return;
        }
    };
    std::thread::spawn(move || {
        // Never the words: their size and how they came.
        log::info!(
            "orca: forwarding to the Home Chat ({} chars, {})",
            text.chars().count(),
            kind.marker()
        );
        match ms_orca::Sender::new(runner).send(kind, &text) {
            Ok(_) => done(Ok(())),
            Err(e) => {
                log::warn!("orca: forward failed: {e}");
                done(Err(lines::FAILED.into()));
            }
        }
    });
}
