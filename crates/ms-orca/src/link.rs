//! Orca as a plug-in (standalone plan, section 4): finds out whether Orca is there and
//! running, and only then polls it.
//!
//! | Presence | How it is told | What the link does |
//! |---|---|---|
//! | not found | no `orca.exe` in the setting, on PATH or in Orca's install folder | no Orca calls; looks for the file again once a minute (a file check, no process) |
//! | not running | the file is there but no Orca app process is running, or `orca status --json` says not reachable | no polling; looks at the process list once a minute |
//! | connected | `orca status --json` says reachable | the watcher polls every 15 s |
//!
//! The switch: `Auto` (the above), `On` (poll whenever `orca.exe` is there, without the
//! process-list look; 60 s while Orca does not answer), `Off` (nothing at all).
//!
//! Each [`Link::step`] is synchronous and returns when to step next, so the caller owns the
//! thread, the pause while gaming, and where the snapshot is kept.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::{OrcaConfig, OrcaError, Runner, Snapshot, Update, Watcher};

/// How often presence is looked at while Orca is not found or not running.
pub const LOOK_EVERY: Duration = Duration::from_secs(60);

/// The user's switch (`[orca] enabled` in `config.toml`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Switch {
    /// Find Orca by itself (the default).
    #[default]
    Auto,
    /// Poll whenever `orca.exe` is there, even with no Orca process seen.
    On,
    /// No Orca at all: no calls, no looks.
    Off,
}

/// What the link knows about Orca right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    /// Switched off.
    Off,
    /// Not looked at yet.
    Unknown,
    /// No `orca.exe` anywhere the link looks.
    NotFound,
    /// `orca.exe` is there but Orca is not running (or not answering).
    NotRunning,
    /// Orca answers; the watcher polls.
    Connected,
}

impl Presence {
    /// One line for the log and the tray: "Orca: connected".
    pub fn words(self) -> &'static str {
        match self {
            Presence::Off => "Orca: off",
            Presence::Unknown => "Orca: looking",
            Presence::NotFound => "Orca: not found",
            Presence::NotRunning => "Orca: not running",
            Presence::Connected => "Orca: connected",
        }
    }
}

/// How the link looks at the PC without running Orca. The real one is [`SystemLook`];
/// tests use their own.
pub trait Look: Send {
    /// `orca.exe`, if it is anywhere the link looks.
    fn find_exe(&self) -> Option<PathBuf>;
    /// Whether an Orca app process is running. `cli` is the `orca.exe` found, so the
    /// command-line program itself is not taken for the app.
    fn app_running(&self, cli: &Path) -> bool;
}

/// The real look: the file system and Windows' process list.
#[derive(Debug, Clone, Default)]
pub struct SystemLook {
    /// The `orca_exe` setting; empty means find it.
    pub setting: String,
}

impl Look for SystemLook {
    fn find_exe(&self) -> Option<PathBuf> {
        locate_orca_exe(&self.setting)
    }

    fn app_running(&self, cli: &Path) -> bool {
        crate::process::orca_app_running(cli)
    }
}

/// `orca.exe`: the setting when it is set (and only there), else on PATH, else Orca's
/// usual per-user install folder. `None` when it is not there. Unlike
/// [`crate::find_orca_exe`] this never guesses a path that does not exist.
pub fn locate_orca_exe(setting: &str) -> Option<PathBuf> {
    let setting = setting.trim();
    if !setting.is_empty() {
        let p = PathBuf::from(setting);
        return p.is_file().then_some(p);
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let p = dir.join("orca.exe");
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let local = std::env::var_os("LOCALAPPDATA")?;
    let p = Path::new(&local).join(r"Programs\orca\resources\bin\orca.exe");
    p.is_file().then_some(p)
}

/// The link's fixed settings.
#[derive(Debug, Clone)]
pub struct LinkConfig {
    pub switch: Switch,
    /// The bot whose items and work are watched and whose Home Chat gets forwards.
    pub bot: String,
    /// Poll interval while connected.
    pub poll: Duration,
    /// Per-call timeout.
    pub timeout: Duration,
}

impl Default for LinkConfig {
    fn default() -> Self {
        let d = OrcaConfig::default();
        Self { switch: Switch::Auto, bot: d.bot, poll: d.poll, timeout: d.timeout }
    }
}

/// What one step found.
#[derive(Debug, Default)]
pub struct Step {
    /// Announcements to queue.
    pub updates: Vec<Update>,
    /// When to step again; `None` means only when told (switched off).
    pub next: Option<Duration>,
}

/// Why a forward was not even tried (no Orca call was made).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocked {
    Off,
    NotFound,
    NotRunning,
}

/// Orca's presence and the watcher, stepped by the caller's thread.
pub struct Link<L: Look> {
    look: L,
    config: LinkConfig,
    presence: Presence,
    watcher: Option<(PathBuf, Watcher)>,
    /// The snapshot while there is no watcher (restored, or kept from the last one).
    last: Option<Snapshot>,
}

impl<L: Look> std::fmt::Debug for Link<L> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Link").field("presence", &self.presence).field("switch", &self.config.switch).finish()
    }
}

impl<L: Look> Link<L> {
    /// `last` is the snapshot kept from an earlier run, if any.
    pub fn new(look: L, config: LinkConfig, last: Option<Snapshot>) -> Self {
        let presence = if config.switch == Switch::Off { Presence::Off } else { Presence::Unknown };
        Self { look, config, presence, watcher: None, last }
    }

    pub fn presence(&self) -> Presence {
        self.presence
    }

    pub fn switch(&self) -> Switch {
        self.config.switch
    }

    /// The owner flipped the switch. The next [`Link::step`] looks again at once.
    pub fn set_switch(&mut self, switch: Switch) {
        self.config.switch = switch;
        if switch == Switch::Off {
            self.drop_watcher();
            self.set(Presence::Off);
        } else if self.presence == Presence::Off {
            self.set(Presence::Unknown);
        }
    }

    /// The latest snapshot (rows, held workers, recently done items).
    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.watcher.as_ref().and_then(|(_, w)| w.snapshot()).or(self.last.as_ref())
    }

    /// Looks at presence and, when Orca is running, polls it once.
    pub fn step(&mut self, now_ms: u64) -> Step {
        if self.config.switch == Switch::Off {
            self.drop_watcher();
            self.set(Presence::Off);
            return Step { updates: Vec::new(), next: None };
        }
        let Some(exe) = self.look.find_exe() else {
            self.drop_watcher();
            self.set(Presence::NotFound);
            return Step { updates: Vec::new(), next: Some(LOOK_EVERY) };
        };
        if self.config.switch == Switch::Auto && !self.look.app_running(&exe) {
            self.set(Presence::NotRunning);
            return Step { updates: Vec::new(), next: Some(LOOK_EVERY) };
        }
        // Auto: the app process is there; one status call before the first poll, so an
        // Orca that is still starting (or closing) costs one call a minute, not three.
        let ask_status = self.config.switch == Switch::Auto && self.presence != Presence::Connected;
        let watcher = self.watcher_for(exe);
        if ask_status && !watcher.runner().reachable() {
            self.set(Presence::NotRunning);
            return Step { updates: Vec::new(), next: Some(LOOK_EVERY) };
        }
        let polled = self.watcher.as_mut().expect("made above").1.poll_updates(now_ms);
        match polled {
            Ok(updates) => {
                self.set(Presence::Connected);
                Step { updates, next: Some(self.config.poll) }
            }
            Err(OrcaError::Unreachable) => {
                self.set(Presence::NotRunning);
                Step { updates: Vec::new(), next: Some(LOOK_EVERY) }
            }
            Err(e) => {
                // Orca answers but this call failed (refused, bad JSON): still connected.
                log::warn!("orca: {e}");
                self.set(Presence::Connected);
                Step { updates: Vec::new(), next: Some(self.config.poll) }
            }
        }
    }

    /// Where a forward to the Home Chat should go: the runner, or why not. No Orca call
    /// is made: when the last look said not running, the process list is looked at again
    /// (Orca may have been opened since).
    pub fn forward_runner(&mut self) -> Result<Runner, Blocked> {
        match self.config.switch {
            Switch::Off => return Err(Blocked::Off),
            Switch::On | Switch::Auto => {}
        }
        let exe = self.look.find_exe().ok_or(Blocked::NotFound)?;
        if self.config.switch == Switch::Auto && self.presence != Presence::Connected && !self.look.app_running(&exe) {
            return Err(Blocked::NotRunning);
        }
        Ok(Runner::new(self.orca_config(exe)))
    }

    fn orca_config(&self, exe: PathBuf) -> OrcaConfig {
        OrcaConfig { exe, bot: self.config.bot.clone(), timeout: self.config.timeout, poll: self.config.poll }
    }

    /// The watcher for this `orca.exe`, made (or remade, keeping the snapshot) when needed.
    fn watcher_for(&mut self, exe: PathBuf) -> &mut Watcher {
        if self.watcher.as_ref().is_none_or(|(p, _)| *p != exe) {
            self.drop_watcher();
            let w = Watcher::new(Runner::new(self.orca_config(exe.clone())), self.last.take());
            self.watcher = Some((exe, w));
        }
        &mut self.watcher.as_mut().expect("just made").1
    }

    fn drop_watcher(&mut self) {
        if let Some((_, w)) = self.watcher.take()
            && let Some(s) = w.snapshot()
        {
            self.last = Some(s.clone());
        }
    }

    /// One log line per change, never one per look.
    fn set(&mut self, p: Presence) {
        if self.presence == p {
            return;
        }
        let why = match p {
            Presence::NotFound => " (no orca.exe in the setting, on PATH or in Orca's install folder; looking again once a minute, no Orca calls)",
            Presence::NotRunning => " (no polling; looking at the process list once a minute)",
            Presence::Connected => " (polling)",
            Presence::Off => " (switched off: no Orca calls)",
            Presence::Unknown => "",
        };
        log::info!("{}{why}", p.words());
        self.presence = p;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct FakeLook {
        exe: Arc<Mutex<Option<PathBuf>>>,
        running: Arc<Mutex<bool>>,
        looks: Arc<Mutex<u32>>,
    }

    impl Look for FakeLook {
        fn find_exe(&self) -> Option<PathBuf> {
            self.exe.lock().unwrap().clone()
        }
        fn app_running(&self, _cli: &Path) -> bool {
            *self.looks.lock().unwrap() += 1;
            *self.running.lock().unwrap()
        }
    }

    #[test]
    fn not_found_and_switched_off_make_no_calls() {
        let look = FakeLook::default();
        let mut l = Link::new(look.clone(), LinkConfig::default(), None);
        assert_eq!(l.presence(), Presence::Unknown);
        let s = l.step(0);
        assert_eq!(l.presence(), Presence::NotFound);
        assert_eq!(s.next, Some(LOOK_EVERY));
        assert_eq!(*look.looks.lock().unwrap(), 0, "no process look without a file");
        assert_eq!(l.forward_runner().unwrap_err(), Blocked::NotFound);

        l.set_switch(Switch::Off);
        assert_eq!(l.presence(), Presence::Off);
        assert!(l.step(1).next.is_none());
        assert_eq!(l.forward_runner().unwrap_err(), Blocked::Off);
        l.set_switch(Switch::Auto);
        assert_eq!(l.presence(), Presence::Unknown);
    }

    #[test]
    fn installed_but_not_running_only_looks_at_the_process_list() {
        let look = FakeLook::default();
        // A path that does not exist: if anything ran it, the step would say so in the
        // presence (NotRunning from a failed status call is indistinguishable, so the
        // look count is what proves it).
        *look.exe.lock().unwrap() = Some(PathBuf::from("C:/nowhere/orca.exe"));
        let mut l = Link::new(look.clone(), LinkConfig::default(), None);
        let s = l.step(0);
        assert_eq!(l.presence(), Presence::NotRunning);
        assert_eq!(s.next, Some(LOOK_EVERY));
        assert!(l.watcher.is_none(), "no watcher, so no Orca call");
        assert_eq!(l.forward_runner().unwrap_err(), Blocked::NotRunning);
        assert_eq!(*look.looks.lock().unwrap(), 2);
    }

    #[test]
    fn on_skips_the_process_look() {
        let look = FakeLook::default();
        *look.exe.lock().unwrap() = Some(PathBuf::from("C:/nowhere/orca.exe"));
        let mut l = Link::new(look.clone(), LinkConfig { switch: Switch::On, ..Default::default() }, None);
        let s = l.step(0);
        // The exe does not exist, so the poll fails and status says not reachable.
        assert_eq!(l.presence(), Presence::NotRunning);
        assert_eq!(s.next, Some(LOOK_EVERY));
        assert_eq!(*look.looks.lock().unwrap(), 0);
        assert!(l.forward_runner().is_ok(), "On always tries");
    }
}
