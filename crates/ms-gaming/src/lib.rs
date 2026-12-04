//! Gaming detector: one signal, "gaming" or "desktop" (plan Lane E, design section 6).
//!
//! Every [`TICK`] (2 s) it reads four signals, all public window, process and registry
//! information (no hooks, no injection, nothing per frame):
//!
//! - Windows' own "do not disturb" state (`SHQueryUserNotificationState`: busy, full-screen
//!   Direct3D, presentation mode), counted only when a full-screen window is on the main
//!   monitor (Windows reports "busy" for a full-screen window on any monitor);
//! - the foreground window covers the whole main monitor (desktop, taskbar and shell ignored);
//! - Steam reports a running app (`HKCU\Software\Valve\Steam\RunningAppID`, while Steam runs);
//! - a program that owns a visible window runs from a game folder (see [`folders`]).
//!
//! Any signal enters gaming at once (so within one tick); leaving needs [`LEAVE_AFTER`] (20 s)
//! with none. Only full screen on the main (primary) monitor counts: a full-screen video or
//! browser on another monitor does not. Known games (Steam's, game folders) count on any
//! monitor. The rule itself is [`rules::signals`], pure and unit-tested.
//!
//! The core uses [`spawn`]; tests drive [`Detector`] or [`Decider`] with fake signals.

pub mod folders;
pub mod rules;
#[cfg(windows)]
mod win;

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// How often the signals are checked.
pub const TICK: Duration = Duration::from_secs(2);
/// How long with no signal before leaving gaming.
pub const LEAVE_AFTER: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Desktop,
    Gaming,
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Mode::Desktop => "desktop",
            Mode::Gaming => "gaming",
        })
    }
}

/// A change of mode, with a reason for the log (e.g. "full-screen: game.exe").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub mode: Mode,
    pub reason: String,
}

/// From the core's settings (plan section 2.7).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GamingSettings {
    /// Extra folders whose programs count as games.
    pub extra_game_folders: Vec<PathBuf>,
    /// Program names (e.g. `wallpaper64.exe`) that never count. An entry containing a slash or
    /// backslash is a folder: nothing under it counts. Added to a built-in list
    /// ([`rules::BUILT_IN_IGNORED_PROGRAMS`]).
    pub ignore_programs: Vec<String>,
}

/// One reading of the four signals. Each is `Some(detail)` when it says "gaming".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Signals {
    /// Windows' notification state while a full-screen window is on the main monitor, named
    /// after that window's program, e.g. `full-screen Direct3D: game.exe`.
    pub windows_busy: Option<String>,
    /// The foreground program whose window covers the main monitor.
    pub full_screen: Option<String>,
    /// The Steam app id (and folder name) Steam says is running.
    pub steam_app: Option<String>,
    /// A running program inside a game folder.
    pub game_process: Option<String>,
    /// Not a signal: a full-screen program on another monitor, which does not count (shown by
    /// the probe so it is clear why it was not gaming).
    pub other_monitor: Option<String>,
}

impl Signals {
    /// The reason to give for gaming, or `None` if no signal says gaming.
    pub fn reason(&self) -> Option<String> {
        if let Some(s) = &self.full_screen {
            Some(format!("full-screen: {s}"))
        } else if let Some(s) = &self.windows_busy {
            Some(format!("windows: {s}"))
        } else if let Some(s) = &self.steam_app {
            Some(format!("steam app {s}"))
        } else {
            self.game_process
                .as_ref()
                .map(|s| format!("game folder: {s}"))
        }
    }
}

/// Where the signals come from: the real Windows probe, or a fake in tests.
pub trait Probe: Send {
    fn read(&mut self) -> Signals;
}

/// A probe that never sees anything (non-Windows builds).
#[derive(Debug, Default)]
pub struct NoProbe;

impl Probe for NoProbe {
    fn read(&mut self) -> Signals {
        Signals::default()
    }
}

/// The real probe for this platform.
pub fn system_probe(settings: GamingSettings) -> Box<dyn Probe> {
    #[cfg(windows)]
    {
        Box::new(win::WindowsProbe::new(settings))
    }
    #[cfg(not(windows))]
    {
        let _ = settings;
        Box::new(NoProbe)
    }
}

/// The game folders this PC has right now, with where each came from (for the probe tool).
pub fn game_folders(settings: &GamingSettings) -> Vec<rules::GameFolder> {
    folders::discover(settings).folders
}

/// The timing rules with no I/O: enter on any signal, leave after [`LEAVE_AFTER`] of none.
#[derive(Debug, Clone, Default)]
pub struct Decider {
    mode: Mode,
    /// When the signals first went quiet while gaming.
    quiet_since: Option<Instant>,
}

impl Decider {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Feeds one reading's reason (`Signals::reason`); returns a change if the mode changed.
    pub fn update(&mut self, now: Instant, reason: Option<String>) -> Option<Change> {
        match (self.mode, reason) {
            (Mode::Desktop, Some(reason)) => {
                self.mode = Mode::Gaming;
                self.quiet_since = None;
                Some(Change {
                    mode: Mode::Gaming,
                    reason,
                })
            }
            (Mode::Desktop, None) => None,
            (Mode::Gaming, Some(_)) => {
                self.quiet_since = None;
                None
            }
            (Mode::Gaming, None) => {
                let since = *self.quiet_since.get_or_insert(now);
                if now.saturating_duration_since(since) >= LEAVE_AFTER {
                    self.mode = Mode::Desktop;
                    self.quiet_since = None;
                    Some(Change {
                        mode: Mode::Desktop,
                        reason: format!("no gaming signal for {} s", LEAVE_AFTER.as_secs()),
                    })
                } else {
                    None
                }
            }
        }
    }
}

/// The decision logic, driven by [`Detector::tick`] every [`TICK`].
pub struct Detector {
    probe: Box<dyn Probe>,
    decider: Decider,
    last: Signals,
}

impl fmt::Debug for Detector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Detector")
            .field("mode", &self.decider.mode)
            .field("last", &self.last)
            .finish()
    }
}

impl Detector {
    /// A detector reading the real signals of this PC.
    pub fn new(settings: GamingSettings) -> Self {
        Self::with_probe(system_probe(settings))
    }

    /// A detector reading from any probe (tests use a fake).
    pub fn with_probe(probe: Box<dyn Probe>) -> Self {
        Self {
            probe,
            decider: Decider::new(),
            last: Signals::default(),
        }
    }

    /// Reads the signals once; returns a change if the mode changed.
    pub fn tick(&mut self, now: Instant) -> Option<Change> {
        self.last = self.probe.read();
        self.decider.update(now, self.last.reason())
    }

    pub fn mode(&self) -> Mode {
        self.decider.mode()
    }

    /// The signals of the last tick.
    pub fn last_signals(&self) -> &Signals {
        &self.last
    }
}

/// A detector running on its own thread. Dropping it stops the thread too.
pub struct DetectorHandle {
    mode: Arc<AtomicU8>,
    stop: mpsc::Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl DetectorHandle {
    pub fn mode(&self) -> Mode {
        mode_from(self.mode.load(Ordering::Acquire))
    }

    /// Stops the thread and waits for it (returns at once, not after the next tick).
    pub fn stop(mut self) {
        let _ = self.stop.send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn mode_from(v: u8) -> Mode {
    if v == 1 { Mode::Gaming } else { Mode::Desktop }
}

/// Starts the detector on a background thread; `on_change` is called from that thread.
///
/// The first reading happens at once, so a game already running when the core starts gives
/// a `Gaming` change straight away.
pub fn spawn(
    settings: GamingSettings,
    on_change: impl FnMut(Change) + Send + 'static,
) -> DetectorHandle {
    spawn_with(move || Detector::new(settings), on_change)
}

/// Like [`spawn`] with any detector (tests pass one with a fake probe). The detector is built
/// on the new thread.
pub fn spawn_with(
    make: impl FnOnce() -> Detector + Send + 'static,
    mut on_change: impl FnMut(Change) + Send + 'static,
) -> DetectorHandle {
    let mode = Arc::new(AtomicU8::new(0));
    let (stop, stop_rx) = mpsc::channel::<()>();
    let shared = Arc::clone(&mode);
    let thread = std::thread::Builder::new()
        .name("ms-gaming".into())
        .spawn(move || {
            #[cfg(windows)]
            win::quiet_thread();
            let mut det = make();
            loop {
                if let Some(change) = det.tick(Instant::now()) {
                    shared.store(u8::from(change.mode == Mode::Gaming), Ordering::Release);
                    on_change(change);
                }
                // Sleeps one tick; a stop message, or the handle being dropped, ends the loop.
                match stop_rx.recv_timeout(TICK) {
                    Err(RecvTimeoutError::Timeout) => {}
                    _ => break,
                }
            }
        })
        .expect("start the gaming detector thread");
    DetectorHandle {
        mode,
        stop,
        thread: Some(thread),
    }
}

/// CPU time used by this process so far (for the probe's cost report). Zero off Windows.
pub fn process_cpu_time() -> Duration {
    #[cfg(windows)]
    {
        win::process_cpu_time()
    }
    #[cfg(not(windows))]
    {
        Duration::ZERO
    }
}

/// Puts the calling thread at lowest priority and EcoQoS (the probe tool's main loop uses it).
pub fn quiet_current_thread() {
    #[cfg(windows)]
    win::quiet_thread();
}

pub(crate) mod platform {
    //! Small OS lookups for [`crate::folders`].
    #[cfg(windows)]
    pub use crate::win::{fixed_drives, steam_path};

    #[cfg(not(windows))]
    pub fn steam_path() -> Option<String> {
        None
    }

    #[cfg(not(windows))]
    pub fn fixed_drives() -> Vec<char> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    fn at(t0: Instant, secs: u64) -> Instant {
        t0 + Duration::from_secs(secs)
    }

    fn fs(name: &str) -> Signals {
        Signals {
            full_screen: Some(name.into()),
            ..Signals::default()
        }
    }

    /// Plays back a list of readings, then nothing.
    struct Script(VecDeque<Signals>);

    impl Probe for Script {
        fn read(&mut self) -> Signals {
            self.0.pop_front().unwrap_or_default()
        }
    }

    #[test]
    fn reason_order_and_text() {
        assert_eq!(Signals::default().reason(), None);
        assert_eq!(
            fs("chrome.exe").reason().as_deref(),
            Some("full-screen: chrome.exe")
        );
        let all = Signals {
            windows_busy: Some("full-screen Direct3D: game.exe".into()),
            full_screen: None,
            steam_app: Some("100000 (Example Game)".into()),
            game_process: Some("example_game.exe".into()),
            other_monitor: None,
        };
        assert_eq!(
            all.reason().as_deref(),
            Some("windows: full-screen Direct3D: game.exe")
        );
        let steam = Signals {
            steam_app: Some("100000 (Example Game)".into()),
            game_process: Some("x.exe".into()),
            ..Signals::default()
        };
        assert_eq!(
            steam.reason().as_deref(),
            Some("steam app 100000 (Example Game)")
        );
        let folder = Signals {
            game_process: Some("x.exe".into()),
            ..Signals::default()
        };
        assert_eq!(folder.reason().as_deref(), Some("game folder: x.exe"));
    }

    #[test]
    fn plain_desktop_stays_desktop() {
        let t0 = Instant::now();
        let mut d = Decider::new();
        for s in (0..600).step_by(2) {
            assert_eq!(d.update(at(t0, s), None), None);
        }
        assert_eq!(d.mode(), Mode::Desktop);
    }

    #[test]
    fn enters_on_the_first_tick_with_a_signal() {
        let t0 = Instant::now();
        let mut d = Decider::new();
        assert_eq!(d.update(at(t0, 0), None), None);
        let c = d
            .update(at(t0, 2), Some("game folder: x.exe".into()))
            .expect("change");
        assert_eq!(
            c,
            Change {
                mode: Mode::Gaming,
                reason: "game folder: x.exe".into()
            }
        );
        // Staying in gaming gives no more changes.
        assert_eq!(d.update(at(t0, 4), Some("full-screen: x.exe".into())), None);
        assert_eq!(d.mode(), Mode::Gaming);
    }

    #[test]
    fn leaves_only_after_20_s_with_no_signal() {
        let t0 = Instant::now();
        let mut d = Decider::new();
        d.update(at(t0, 0), Some("x".into())).unwrap();
        // The game closes before t=2: quiet from the t=2 tick.
        for s in (2..22).step_by(2) {
            assert_eq!(d.update(at(t0, s), None), None, "still gaming at {s} s");
        }
        let c = d.update(at(t0, 22), None).expect("leaves at 20 s quiet");
        assert_eq!(c.mode, Mode::Desktop);
        assert_eq!(c.reason, "no gaming signal for 20 s");
        assert_eq!(d.mode(), Mode::Desktop);
    }

    #[test]
    fn a_signal_during_the_quiet_time_starts_it_again() {
        let t0 = Instant::now();
        let mut d = Decider::new();
        d.update(at(t0, 0), Some("x".into())).unwrap();
        assert_eq!(d.update(at(t0, 2), None), None);
        assert_eq!(d.update(at(t0, 18), None), None);
        // Alt-tab back into the game for one tick.
        assert_eq!(d.update(at(t0, 20), Some("x".into())), None);
        assert_eq!(d.update(at(t0, 22), None), None);
        assert_eq!(d.update(at(t0, 40), None), None);
        assert_eq!(
            d.update(at(t0, 42), None).map(|c| c.mode),
            Some(Mode::Desktop)
        );
    }

    #[test]
    fn a_missed_tick_or_sleep_still_leaves_once() {
        let t0 = Instant::now();
        let mut d = Decider::new();
        d.update(at(t0, 0), Some("x".into())).unwrap();
        assert_eq!(d.update(at(t0, 2), None), None);
        // The PC slept for an hour.
        assert_eq!(
            d.update(at(t0, 3602), None).map(|c| c.mode),
            Some(Mode::Desktop)
        );
        assert_eq!(d.update(at(t0, 3604), None), None);
    }

    #[test]
    fn detector_with_a_fake_probe() {
        let t0 = Instant::now();
        let mut script = VecDeque::new();
        script.push_back(Signals::default());
        script.push_back(fs("chrome.exe"));
        script.push_back(fs("chrome.exe"));
        let mut d = Detector::with_probe(Box::new(Script(script)));
        assert_eq!(d.tick(at(t0, 0)), None);
        assert_eq!(
            d.tick(at(t0, 2)).map(|c| c.reason),
            Some("full-screen: chrome.exe".into())
        );
        assert_eq!(d.last_signals(), &fs("chrome.exe"));
        assert_eq!(d.tick(at(t0, 4)), None);
        let mut changes = Vec::new();
        for s in (6..=26).step_by(2) {
            if let Some(c) = d.tick(at(t0, s)) {
                changes.push((s, c.mode));
            }
        }
        // Quiet from t=6, so desktop at t=26.
        assert_eq!(changes, vec![(26, Mode::Desktop)]);
    }

    #[test]
    fn spawned_detector_reports_and_stops_at_once() {
        let mut script = VecDeque::new();
        script.push_back(fs("game.exe"));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen2 = Arc::clone(&seen);
        let (tx, rx) = mpsc::channel();
        let h = spawn_with(
            move || Detector::with_probe(Box::new(Script(script))),
            move |c| {
                seen2.lock().unwrap().push(c);
                let _ = tx.send(());
            },
        );
        rx.recv_timeout(Duration::from_secs(5))
            .expect("first reading is immediate");
        assert_eq!(h.mode(), Mode::Gaming);
        assert_eq!(seen.lock().unwrap()[0].reason, "full-screen: game.exe");
        let t = Instant::now();
        h.stop();
        assert!(
            t.elapsed() < Duration::from_secs(1),
            "stop does not wait for the next tick"
        );
    }

    #[test]
    fn dropping_the_handle_ends_the_thread() {
        let (tx, rx) = mpsc::channel::<()>();
        struct Flag(mpsc::Sender<()>);
        impl Drop for Flag {
            fn drop(&mut self) {
                let _ = self.0.send(());
            }
        }
        struct Holder(#[allow(dead_code)] Flag);
        impl Probe for Holder {
            fn read(&mut self) -> Signals {
                Signals::default()
            }
        }
        let h = spawn_with(
            move || Detector::with_probe(Box::new(Holder(Flag(tx)))),
            |_| {},
        );
        drop(h);
        rx.recv_timeout(Duration::from_secs(5))
            .expect("the detector (and its probe) is dropped");
    }

    #[test]
    fn mode_serialises_lowercase() {
        assert_eq!(serde_json::to_string(&Mode::Gaming).unwrap(), "\"gaming\"");
        assert_eq!(Mode::Desktop.to_string(), "desktop");
    }
}
