//! The core's state machine (Lane B task 1): desktop or gaming; idle, showing, listening,
//! sending. Plain Rust with no window code: it takes [`Input`]s with the time and answers
//! with [`Effect`]s, which the shell (`shell.rs`) carries out. Every timer is a deadline
//! the shell waits for with [`Core::next_wake`], so nothing wakes up while nothing is due.
//!
//! Time is "core time": milliseconds since the core started (monotonic).

use std::collections::VecDeque;

use ms_protocol::{
    Announcement, BodyEvent, ListenEnd, Mood, SayAnswer, SayRequest, SayState, Source,
    VoiceCommand, VoiceEvent,
};

use crate::queue::{self, Counts, Pushed, Queue, Timing};
use crate::say_something::Lines;

/// Announcements kept for the history (plan 2.7: last 20).
pub const HISTORY_LEN: usize = 20;
/// How many history items the body is sent.
pub const HISTORY_SHOWN: usize = 5;
/// The body window is destroyed this long after the last pop-up fades.
pub const BODY_IDLE_MS: u64 = 120_000;
/// Heard text waits this long for [Dismiss] before it is sent.
pub const SEND_DELAY_MS: u64 = 2_000;
/// After leaving gaming, lines arriving within this time join the roundup (the watcher's
/// post-game poll takes about a second).
pub const ROUNDUP_GRACE_MS: u64 = 3_000;
/// A pop-up whose `hidden()` has not come this long after its hold ended is presumed dead.
pub const HIDDEN_GRACE_MS: u64 = 10_000;
/// A body that has not said `body_ready()` this long after creation is presumed dead.
pub const BODY_READY_TIMEOUT_MS: u64 = 20_000;
/// How many times a body that never got ready is made again before giving up on a pop-up.
pub const BODY_RETRIES: u32 = 2;
/// How long to wait for the final `heard` after listening started or the hotkey was let go.
pub const HEAR_TIMEOUT_MS: u64 = 20_000;
/// The caption with heard (or sent) text stays this long before the body is told to hide.
pub const AFTER_TALK_HIDE_MS: u64 = 3_000;
/// Voice service restarts allowed in [`VOICE_RESTART_WINDOW_MS`].
pub const VOICE_RESTARTS: usize = 3;
pub const VOICE_RESTART_WINDOW_MS: u64 = 300_000;
/// Pause before restarting a voice service that died.
pub const VOICE_RESTART_DELAY_MS: u64 = 1_000;

/// The toggles the owner flips from the menus (persisted in settings).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Toggles {
    /// Full mute: no pop-ups and no sound; everything goes to the history.
    pub mute: bool,
    /// Pop-ups with text only: no speech.
    pub text_only: bool,
    /// Wake word listening on.
    pub wake_word: bool,
}

impl Default for Toggles {
    fn default() -> Self {
        Self {
            mute: false,
            text_only: false,
            wake_word: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toggle {
    Mute,
    TextOnly,
    WakeWord,
}

/// A pause the owner asked for from the tray. While paused the companion is away exactly
/// as in gaming mode: no window, no voice service, no microphone, updates queued for one
/// roundup on resume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pause {
    Off,
    /// Ends by itself at this core time (ms). Not persisted.
    Until(u64),
    /// Ends when the owner resumes. Persisted in settings.
    UntilResumed,
}

/// How long "Pause for 1 hour" lasts.
pub const PAUSE_HOUR_MS: u64 = 3_600_000;

/// Which pause the owner picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseKind {
    Hour,
    UntilResumed,
}

/// What the tray shows: sent whenever any of it changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    pub toggles: Toggles,
    pub pause: PauseStatus,
    pub gaming: bool,
    /// The voice service kept stopping and is no longer restarted (resume retries it).
    pub voice_failed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseStatus {
    Off,
    /// Paused for an hour, ending at this Unix time in ms.
    Until {
        wall_ms: u64,
    },
    UntilResumed,
}

/// Body to core (plan 2.3), plus the window going away by itself.
#[derive(Debug, Clone, PartialEq)]
pub enum BodyCmd {
    Ready,
    Dismiss(String),
    CancelSend,
    OpenHistory,
    Hidden,
    /// The window was destroyed without the core asking (crash, closed from outside).
    Gone,
}

/// Everything that can happen to the core.
#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    /// From the watcher or the inject file.
    Announce(Announcement),
    Gaming(bool),
    Body(BodyCmd),
    Voice(VoiceEvent),
    /// The voice service ended; `crashed` is false after a requested stop.
    VoiceExited {
        crashed: bool,
    },
    /// Push-to-talk hotkey pressed (true) or released (false).
    Hotkey(bool),
    /// The sender finished; `Err` holds a short reason.
    SendDone(Result<(), String>),
    Toggle(Toggle),
    /// Show the last updates (a second start of the program).
    ShowHistory,
    /// Pause from the tray. Picking the pause that is already on resumes.
    Pause(PauseKind),
    Resume,
    /// Tray left click: pause until resumed, or resume.
    TogglePause,
}

/// What the watcher thread should do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatcherCtl {
    Pause,
    /// Poll now, then keep polling.
    Resume,
}

/// What the shell must do.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    CreateBody,
    DestroyBody,
    Emit(BodyEvent),
    StartVoice,
    KillVoice,
    Voice(VoiceCommand),
    /// Hand heard text to the Orca sender.
    Send {
        text: String,
    },
    Watcher(WatcherCtl),
    /// Toggles, pause, gaming or the voice warning changed: save settings, update the
    /// tray's check marks, icon and tooltip.
    Status(Status),
    /// The history changed: save `state.json`.
    HistoryChanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Desktop,
    Gaming,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum BodyLife {
    Absent,
    Starting { since: u64, tries: u32 },
    Ready,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum VoiceLife {
    Off,
    Starting,
    Ready,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Popup {
    id: String,
    /// When the pop-up is presumed dead if `hidden()` has not come.
    dead_at: u64,
}

/// The talk side: listening to the owner and passing it on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Talk {
    Idle,
    /// Listening; `manual` is the hotkey (ends on release). `deadline` ends it if no final
    /// `heard` comes.
    Listening {
        manual: bool,
        deadline: u64,
    },
    /// Heard text waiting [`SEND_DELAY_MS`] for [Dismiss].
    Pending {
        text: String,
        send_at: u64,
    },
    Sending,
}

/// Restarts allowed in a sliding window.
#[derive(Debug, Clone, Default)]
pub struct RestartBudget {
    times: VecDeque<u64>,
}

impl RestartBudget {
    /// Records a restart at `now` and returns true, or returns false when the budget is
    /// spent.
    pub fn allow(&mut self, now: u64) -> bool {
        while self
            .times
            .front()
            .is_some_and(|&t| now.saturating_sub(t) >= VOICE_RESTART_WINDOW_MS)
        {
            self.times.pop_front();
        }
        if self.times.len() >= VOICE_RESTARTS {
            return false;
        }
        self.times.push_back(now);
        true
    }

    pub fn reset(&mut self) {
        self.times.clear();
    }
}

/// Counts words the way "one-word results are not sent" means.
pub fn word_count(text: &str) -> usize {
    text.split_whitespace()
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .count()
}

/// The core.
#[derive(Debug)]
pub struct Core {
    hold_ms: u64,
    toggles: Toggles,
    /// Unix ms at core time 0, for `created_ms` of announcements the core makes.
    wall_offset: u64,
    mode: Mode,
    queue: Queue,
    history: VecDeque<Announcement>,
    popup: Option<Popup>,
    last_popup_at: Option<u64>,
    talk: Talk,
    body: BodyLife,
    outbox: Vec<BodyEvent>,
    destroy_at: Option<u64>,
    hide_at: Option<u64>,
    voice: VoiceLife,
    speaking: bool,
    pending_speak: Option<(String, String)>,
    restarts: RestartBudget,
    voice_restart_at: Option<u64>,
    voice_given_up: bool,
    roundup_at: Option<u64>,
    pause: Pause,
    say_lines: Lines,
}

impl Core {
    pub fn new(hold_ms: u64, toggles: Toggles, timing: Timing, wall_offset: u64) -> Self {
        Self {
            hold_ms,
            toggles,
            wall_offset,
            mode: Mode::Desktop,
            queue: Queue::new(timing),
            history: VecDeque::new(),
            popup: None,
            last_popup_at: None,
            talk: Talk::Idle,
            body: BodyLife::Absent,
            outbox: Vec::new(),
            destroy_at: None,
            hide_at: None,
            voice: VoiceLife::Off,
            speaking: false,
            pending_speak: None,
            restarts: RestartBudget::default(),
            voice_restart_at: None,
            voice_given_up: false,
            roundup_at: None,
            pause: Pause::Off,
            say_lines: Lines::built_in(),
        }
    }

    /// The lines the tray's "Say something" picks from.
    pub fn with_say_lines(mut self, lines: Lines) -> Self {
        self.say_lines = lines;
        self
    }

    /// Starts paused until resumed (the persisted setting).
    pub fn with_pause(mut self, paused: bool) -> Self {
        self.pause = if paused {
            Pause::UntilResumed
        } else {
            Pause::Off
        };
        self
    }

    /// Away from the desktop: gaming, or paused. Nothing shows, speaks or listens.
    pub fn away(&self) -> bool {
        self.mode == Mode::Gaming || self.pause != Pause::Off
    }

    pub fn pause(&self) -> Pause {
        self.pause
    }

    pub fn status(&self) -> Status {
        Status {
            toggles: self.toggles,
            pause: match self.pause {
                Pause::Off => PauseStatus::Off,
                Pause::Until(t) => PauseStatus::Until {
                    wall_ms: self.wall(t),
                },
                Pause::UntilResumed => PauseStatus::UntilResumed,
            },
            gaming: self.mode == Mode::Gaming,
            voice_failed: self.voice_given_up,
        }
    }

    // ---- read-only views (tests, shell) ----

    pub fn mode(&self) -> Mode {
        self.mode
    }
    pub fn toggles(&self) -> Toggles {
        self.toggles
    }
    pub fn talk(&self) -> &Talk {
        &self.talk
    }
    pub fn showing(&self) -> Option<&str> {
        self.popup.as_ref().map(|p| p.id.as_str())
    }
    pub fn queued(&self) -> usize {
        self.queue.len()
    }
    /// Newest last.
    pub fn history(&self) -> impl Iterator<Item = &Announcement> {
        self.history.iter()
    }
    pub fn body_present(&self) -> bool {
        self.body != BodyLife::Absent
    }

    /// Restores the history from `state.json` (oldest first).
    pub fn restore_history(&mut self, items: Vec<Announcement>) {
        for a in items {
            self.remember(a);
        }
    }

    /// Effects to run once at start: the voice service and the watcher (unless paused),
    /// and the tray's state.
    pub fn start(&mut self, _now: u64) -> Vec<Effect> {
        if self.away() {
            return vec![
                Effect::Watcher(WatcherCtl::Pause),
                Effect::Status(self.status()),
            ];
        }
        self.voice = VoiceLife::Starting;
        vec![
            Effect::StartVoice,
            Effect::Watcher(WatcherCtl::Resume),
            Effect::Status(self.status()),
        ]
    }

    // ---- the main entry points ----

    /// Handles one input at `now`, then runs any timers that are due.
    pub fn handle(&mut self, input: Input, now: u64) -> Vec<Effect> {
        let mut fx = Vec::new();
        self.on_input(input, now, &mut fx);
        self.run_due(now, &mut fx);
        fx
    }

    /// A "say" line from the pipe: decides, queues, and answers.
    pub fn say(&mut self, req: SayRequest, now: u64) -> (SayAnswer, Vec<Effect>) {
        if let Err(e) = req.validate() {
            return (SayAnswer::rejected(e), Vec::new());
        }
        let mut a = match Announcement::new(Source::Say, req.mood, req.text, self.wall(now)) {
            Ok(a) => a,
            Err(e) => return (SayAnswer::rejected(e.to_string()), Vec::new()),
        };
        a.item = req.item;
        a.dispatch = req.dispatch;
        a.detail = req.detail;
        let id = a.id.clone();
        let mut fx = Vec::new();
        let state = if self.pause != Pause::Off {
            // Queued for the roundup on resume, like gaming, but the owner chose it.
            self.announce(a, now, &mut fx);
            SayState::Paused
        } else if self.toggles.mute {
            self.announce(a, now, &mut fx);
            SayState::Muted
        } else if self.mode == Mode::Gaming {
            self.announce(a, now, &mut fx);
            SayState::QueuedGaming
        } else {
            self.announce(a, now, &mut fx);
            self.run_due(now, &mut fx);
            if self.showing() == Some(id.as_str()) {
                SayState::Shown
            } else {
                SayState::QueuedBusy
            }
        };
        self.run_due(now, &mut fx);
        (SayAnswer::accepted(state), fx)
    }

    /// The tray's "Say something": one random in-character line through the same path as a
    /// say line, so Text only, gaming and the one-pop-up-at-a-time rule apply as they do
    /// there. Muted or paused, nothing happens at all (the line is neither shown nor kept
    /// for a roundup). `rand` picks the line; the previous one is never repeated.
    pub fn say_something(&mut self, rand: u64, now: u64) -> (SayAnswer, Vec<Effect>) {
        if self.pause != Pause::Off {
            return (SayAnswer::accepted(SayState::Paused), Vec::new());
        }
        if self.toggles.mute {
            return (SayAnswer::accepted(SayState::Muted), Vec::new());
        }
        let line = self.say_lines.pick(rand);
        log::info!("say something ({}): {}", line.mood.as_str(), line.text);
        self.say(
            SayRequest {
                v: ms_protocol::SAY_PROTOCOL_VERSION,
                mood: line.mood,
                text: line.text,
                item: None,
                dispatch: None,
                detail: None,
            },
            now,
        )
    }

    /// Runs the timers that are due at `now`.
    pub fn tick(&mut self, now: u64) -> Vec<Effect> {
        let mut fx = Vec::new();
        self.run_due(now, &mut fx);
        fx
    }

    /// The next time [`Core::tick`] has something to do, if any.
    pub fn next_wake(&self) -> Option<u64> {
        let mut t: Option<u64> = None;
        let mut at = |x: Option<u64>| {
            if let Some(x) = x {
                t = Some(t.map_or(x, |t| t.min(x)));
            }
        };
        at(self.popup.as_ref().map(|p| p.dead_at));
        at(match &self.talk {
            Talk::Listening { deadline, .. } => Some(*deadline),
            Talk::Pending { send_at, .. } => Some(*send_at),
            _ => None,
        });
        at(self.destroy_at);
        at(self.hide_at);
        at(self.roundup_at);
        at(self.voice_restart_at);
        if let Pause::Until(t) = self.pause {
            at(Some(t));
        }
        if let BodyLife::Starting { since, .. } = self.body {
            at(Some(since + BODY_READY_TIMEOUT_MS));
        }
        if self.free_to_show()
            && let Some(r) = self.queue.next_ready_at()
        {
            let gap = self
                .last_popup_at
                .map_or(0, |l| l + self.queue.timing().min_gap_ms);
            at(Some(r.max(gap)));
        }
        t
    }

    // ---- internals ----

    fn wall(&self, now: u64) -> u64 {
        self.wall_offset + now
    }

    fn system(&self, mood: Mood, text: &str, now: u64) -> Announcement {
        Announcement::new(Source::System, mood, text, self.wall(now))
            .expect("system lines are valid")
    }

    fn remember(&mut self, a: Announcement) {
        self.history.push_back(a);
        while self.history.len() > HISTORY_LEN {
            self.history.pop_front();
        }
    }

    fn on_input(&mut self, input: Input, now: u64, fx: &mut Vec<Effect>) {
        match input {
            Input::Announce(a) => self.announce(a, now, fx),
            Input::Gaming(on) => self.set_gaming(on, now, fx),
            Input::Body(cmd) => self.on_body(cmd, now, fx),
            Input::Voice(evt) => self.on_voice(evt, now, fx),
            Input::VoiceExited { crashed } => self.on_voice_exit(crashed, now, fx),
            Input::Hotkey(true) => self.start_listening(true, now, fx),
            Input::Hotkey(false) => {
                if let Talk::Listening { manual: true, .. } = self.talk {
                    fx.push(Effect::Voice(VoiceCommand::ListenStop));
                    self.talk = Talk::Listening {
                        manual: false,
                        deadline: now + HEAR_TIMEOUT_MS,
                    };
                }
            }
            Input::SendDone(result) => self.on_send_done(result, now, fx),
            Input::Toggle(t) => self.on_toggle(t, now, fx),
            Input::ShowHistory => self.show_history(fx, now),
            Input::Pause(kind) => {
                let wanted = match kind {
                    PauseKind::Hour => Pause::Until(now + PAUSE_HOUR_MS),
                    PauseKind::UntilResumed => Pause::UntilResumed,
                };
                let same = matches!(
                    (self.pause, kind),
                    (Pause::Until(_), PauseKind::Hour)
                        | (Pause::UntilResumed, PauseKind::UntilResumed)
                );
                if same {
                    self.set_pause(Pause::Off, now, fx);
                } else {
                    self.set_pause(wanted, now, fx);
                }
            }
            Input::Resume => self.set_pause(Pause::Off, now, fx),
            Input::TogglePause => {
                let next = if self.pause == Pause::Off {
                    Pause::UntilResumed
                } else {
                    Pause::Off
                };
                self.set_pause(next, now, fx);
            }
        }
    }

    /// A new announcement from any source.
    fn announce(&mut self, a: Announcement, now: u64, fx: &mut Vec<Effect>) {
        if self.toggles.mute {
            self.remember(a);
            fx.push(Effect::HistoryChanged);
            return;
        }
        let (pushed, beaten) = self.queue.push(a, now);
        for b in beaten {
            log::info!(
                "watcher line dropped, a say line names the same work: {}",
                b.text
            );
        }
        if pushed == Pushed::DroppedForSay {
            log::info!("watcher line dropped, a recent say line named the same work");
        }
    }

    /// True when nothing is on screen or in the talk and a pop-up may start.
    fn free_to_show(&self) -> bool {
        !self.away()
            && !self.toggles.mute
            && self.roundup_at.is_none()
            && self.popup.is_none()
            && self.talk == Talk::Idle
    }

    fn try_show(&mut self, now: u64, fx: &mut Vec<Effect>) {
        if !self.free_to_show() {
            return;
        }
        if let Some(last) = self.last_popup_at
            && now < last + self.queue.timing().min_gap_ms
        {
            return;
        }
        let ready = self.queue.ready_count(now);
        if ready == 0 {
            return;
        }
        let a = if ready >= self.queue.timing().merge_at {
            let items = self.queue.take_ready(now);
            let c = Counts::of(&items);
            let mut merged = Announcement::new(
                Source::System,
                c.mood(),
                queue::merge_text(&c),
                self.wall(now),
            )
            .expect("merged lines are valid");
            merged.detail = queue::list_detail(&items);
            for i in items {
                self.remember(i);
            }
            merged
        } else {
            let a = self.queue.pop_ready(now).expect("one is ready");
            self.remember(a.clone());
            a
        };
        fx.push(Effect::HistoryChanged);
        self.show(a, now, fx);
    }

    /// Puts a pop-up on screen now (the caller checked it may).
    fn show(&mut self, a: Announcement, now: u64, fx: &mut Vec<Effect>) {
        self.popup = Some(Popup {
            id: a.id.clone(),
            dead_at: now + self.hold_ms + HIDDEN_GRACE_MS,
        });
        self.last_popup_at = Some(now);
        self.hide_at = None;
        if !self.toggles.text_only {
            self.speak(&a.id, &a.text, fx);
        }
        self.emit(
            BodyEvent::Show {
                announcement: a,
                hold_ms: self.hold_ms,
            },
            now,
            fx,
        );
    }

    fn speak(&mut self, id: &str, text: &str, fx: &mut Vec<Effect>) {
        if self.voice == VoiceLife::Ready {
            fx.push(Effect::Voice(VoiceCommand::Speak {
                id: id.to_owned(),
                text: text.to_owned(),
            }));
        } else {
            self.pending_speak = Some((id.to_owned(), text.to_owned()));
        }
    }

    fn stop_speaking(&mut self, fx: &mut Vec<Effect>) {
        self.pending_speak = None;
        if self.speaking && self.voice == VoiceLife::Ready {
            fx.push(Effect::Voice(VoiceCommand::Stop));
        }
    }

    /// Sends an event to the body, creating the window first if needed.
    fn emit(&mut self, ev: BodyEvent, now: u64, fx: &mut Vec<Effect>) {
        self.destroy_at = None;
        match self.body {
            BodyLife::Ready => fx.push(Effect::Emit(ev)),
            BodyLife::Starting { .. } => self.outbox.push(ev),
            BodyLife::Absent => {
                self.outbox.push(ev);
                self.body = BodyLife::Starting {
                    since: now,
                    tries: 0,
                };
                fx.push(Effect::CreateBody);
            }
        }
    }

    /// Like [`Core::emit`], but never makes a window just for it (hide, glow, level).
    fn emit_if_present(&mut self, ev: BodyEvent, fx: &mut Vec<Effect>) {
        match self.body {
            BodyLife::Ready => fx.push(Effect::Emit(ev)),
            BodyLife::Starting { .. } => self.outbox.push(ev),
            BodyLife::Absent => {}
        }
    }

    fn destroy_body(&mut self, fx: &mut Vec<Effect>) {
        if self.body != BodyLife::Absent {
            fx.push(Effect::DestroyBody);
        }
        self.body = BodyLife::Absent;
        self.outbox.clear();
        self.destroy_at = None;
        self.hide_at = None;
    }

    fn show_history(&mut self, fx: &mut Vec<Effect>, now: u64) {
        if self.away() {
            return;
        }
        let items: Vec<Announcement> = self
            .history
            .iter()
            .rev()
            .take(HISTORY_SHOWN)
            .cloned()
            .collect();
        self.emit(BodyEvent::History { items }, now, fx);
    }

    fn on_body(&mut self, cmd: BodyCmd, now: u64, fx: &mut Vec<Effect>) {
        match cmd {
            BodyCmd::Ready => {
                if self.body == BodyLife::Absent {
                    // A window the core thought was gone (e.g. a reload); use it.
                    log::warn!("body_ready from a window the core had written off");
                }
                self.body = BodyLife::Ready;
                // The hold starts when the body can show the pop-up.
                let dead_at = now + self.hold_ms + HIDDEN_GRACE_MS;
                if let Some(p) = self.popup.as_mut() {
                    p.dead_at = p.dead_at.max(dead_at);
                }
                fx.extend(self.outbox.drain(..).map(Effect::Emit));
            }
            BodyCmd::Dismiss(id) => {
                if let Talk::Pending { .. } = self.talk {
                    log::info!("send cancelled by dismiss");
                    self.talk = Talk::Idle;
                }
                if self.popup.as_ref().is_some_and(|p| p.id == id) {
                    self.stop_speaking(fx);
                    if let Some(p) = self.popup.as_mut() {
                        p.dead_at = now + HIDDEN_GRACE_MS;
                    }
                }
                self.emit_if_present(BodyEvent::Hide, fx);
            }
            BodyCmd::CancelSend => {
                if let Talk::Pending { .. } = self.talk {
                    log::info!("send cancelled");
                    self.talk = Talk::Idle;
                    if self.popup.is_none() {
                        self.hide_at = Some(now + AFTER_TALK_HIDE_MS);
                    }
                }
            }
            BodyCmd::OpenHistory => self.show_history(fx, now),
            BodyCmd::Hidden => {
                self.popup = None;
                self.hide_at = None;
            }
            BodyCmd::Gone => {
                log::warn!("body window went away by itself");
                self.body = BodyLife::Absent;
                self.outbox.clear();
                self.popup = None;
                self.destroy_at = None;
            }
        }
    }

    fn start_listening(&mut self, manual: bool, now: u64, fx: &mut Vec<Effect>) {
        if self.away() {
            return;
        }
        match self.talk {
            Talk::Idle | Talk::Pending { .. } => {}
            // Key repeat of the hotkey, or a second press while already listening.
            Talk::Listening { .. } | Talk::Sending => return,
        }
        self.stop_speaking(fx);
        self.talk = Talk::Listening {
            manual,
            deadline: now + if manual { 60_000 } else { HEAR_TIMEOUT_MS },
        };
        self.hide_at = None;
        let end = if manual {
            ListenEnd::Manual
        } else {
            ListenEnd::Silence
        };
        fx.push(Effect::Voice(VoiceCommand::ListenStart { end }));
        if self.voice != VoiceLife::Ready {
            log::warn!("listening asked for, but the voice service is not ready");
        }
        self.emit(BodyEvent::Listening { on: true }, now, fx);
    }

    fn end_talk(&mut self, now: u64, fx: &mut Vec<Effect>) {
        self.talk = Talk::Idle;
        if self.popup.is_none() {
            self.hide_at = Some(now + AFTER_TALK_HIDE_MS);
        }
        let _ = fx;
    }

    fn on_voice(&mut self, evt: VoiceEvent, now: u64, fx: &mut Vec<Effect>) {
        match evt {
            VoiceEvent::Ready { .. } => {
                if self.away() {
                    return;
                }
                self.voice = VoiceLife::Ready;
                fx.push(Effect::Voice(VoiceCommand::Wake {
                    on: self.toggles.wake_word,
                }));
                if let Some((id, text)) = self.pending_speak.take()
                    && self.showing() == Some(id.as_str())
                    && !self.toggles.text_only
                {
                    fx.push(Effect::Voice(VoiceCommand::Speak { id, text }));
                }
            }
            VoiceEvent::SpeakStart { .. } => {
                self.speaking = true;
                self.emit_if_present(BodyEvent::SpeakStart, fx);
            }
            VoiceEvent::SpeakEnd { .. } => {
                self.speaking = false;
                self.emit_if_present(BodyEvent::SpeakEnd, fx);
            }
            VoiceEvent::Level { rms } => self.emit_if_present(BodyEvent::Level { rms }, fx),
            VoiceEvent::Wake => {
                // One line per wake, so false wakes can be counted from core.log.
                log::info!("wake word heard");
                if !self.away() && self.talk == Talk::Idle {
                    // The service records until silence by itself.
                    self.stop_speaking(fx);
                    self.talk = Talk::Listening {
                        manual: false,
                        deadline: now + HEAR_TIMEOUT_MS,
                    };
                    self.hide_at = None;
                    self.emit(BodyEvent::Listening { on: true }, now, fx);
                }
            }
            VoiceEvent::Listening { on } => {
                if matches!(self.talk, Talk::Listening { .. }) {
                    self.emit_if_present(BodyEvent::Listening { on }, fx);
                }
            }
            VoiceEvent::Heard { text, is_final } => {
                if !matches!(self.talk, Talk::Listening { .. }) {
                    log::warn!("heard text with no listen going on; ignored");
                    return;
                }
                self.emit_if_present(
                    BodyEvent::Heard {
                        text: text.clone(),
                        is_final,
                    },
                    fx,
                );
                if !is_final {
                    return;
                }
                self.emit_if_present(BodyEvent::Listening { on: false }, fx);
                let text = text.trim().to_owned();
                if word_count(&text) < 2 {
                    log::info!("heard {:?}: too short to send", text);
                    self.end_talk(now, fx);
                } else {
                    self.talk = Talk::Pending {
                        text,
                        send_at: now + SEND_DELAY_MS,
                    };
                }
            }
            VoiceEvent::Error { code, detail } => {
                log::warn!("voice service error {code}: {detail}");
                if matches!(self.talk, Talk::Listening { .. })
                    && (code == ms_protocol::voice_error_codes::NO_MIC
                        || code == ms_protocol::voice_error_codes::MODEL_MISSING)
                {
                    self.emit_if_present(BodyEvent::Listening { on: false }, fx);
                    self.end_talk(now, fx);
                }
            }
        }
    }

    fn on_voice_exit(&mut self, crashed: bool, now: u64, fx: &mut Vec<Effect>) {
        self.voice = VoiceLife::Off;
        self.speaking = false;
        if matches!(self.talk, Talk::Listening { .. }) {
            self.emit_if_present(BodyEvent::Listening { on: false }, fx);
            self.end_talk(now, fx);
        }
        if !crashed || self.away() {
            return;
        }
        if self.restarts.allow(now) {
            log::warn!("voice service died; restarting");
            self.voice_restart_at = Some(now + VOICE_RESTART_DELAY_MS);
        } else if !self.voice_given_up {
            self.voice_given_up = true;
            log::error!("voice service died {VOICE_RESTARTS} times in 5 minutes; not restarting");
            fx.push(Effect::Status(self.status()));
        }
    }

    fn on_send_done(&mut self, result: Result<(), String>, now: u64, fx: &mut Vec<Effect>) {
        if self.talk == Talk::Sending {
            self.talk = Talk::Idle;
        }
        match result {
            Ok(()) => {
                if self.popup.is_none() {
                    self.hide_at = Some(now + AFTER_TALK_HIDE_MS);
                }
            }
            Err(e) => {
                log::warn!("send failed: {e}");
                if !self.away() && !self.toggles.mute {
                    // The owner just acted, so this one skips the queue and the rate limit.
                    let a = self.system(
                        Mood::Failed,
                        "The message did not reach the Home Chat.",
                        now,
                    );
                    self.remember(a.clone());
                    fx.push(Effect::HistoryChanged);
                    self.show(a, now, fx);
                }
            }
        }
    }

    fn on_toggle(&mut self, t: Toggle, now: u64, fx: &mut Vec<Effect>) {
        match t {
            Toggle::Mute => {
                self.toggles.mute = !self.toggles.mute;
                if self.toggles.mute {
                    self.stop_speaking(fx);
                    if self.popup.is_some() {
                        self.emit_if_present(BodyEvent::Hide, fx);
                    }
                    let waiting = self.queue.take_all();
                    if !waiting.is_empty() {
                        for a in waiting {
                            self.remember(a);
                        }
                        fx.push(Effect::HistoryChanged);
                    }
                }
            }
            Toggle::TextOnly => {
                self.toggles.text_only = !self.toggles.text_only;
                if self.toggles.text_only {
                    self.stop_speaking(fx);
                }
            }
            Toggle::WakeWord => {
                self.toggles.wake_word = !self.toggles.wake_word;
                if self.voice == VoiceLife::Ready {
                    fx.push(Effect::Voice(VoiceCommand::Wake {
                        on: self.toggles.wake_word,
                    }));
                }
            }
        }
        let _ = now;
        fx.push(Effect::Status(self.status()));
    }

    fn set_gaming(&mut self, on: bool, now: u64, fx: &mut Vec<Effect>) {
        let target = if on { Mode::Gaming } else { Mode::Desktop };
        if self.mode == target {
            return;
        }
        log::info!("gaming: {}", if on { "on" } else { "off" });
        let was_away = self.away();
        self.mode = target;
        self.after_away_change(was_away, now, fx);
        // The tray's tooltip shows the state.
        fx.push(Effect::Status(self.status()));
    }

    fn set_pause(&mut self, pause: Pause, now: u64, fx: &mut Vec<Effect>) {
        if self.pause == pause {
            return;
        }
        log::info!("pause: {pause:?}");
        let was_away = self.away();
        self.pause = pause;
        if pause == Pause::Off {
            // Resuming is also how the owner retries a voice service that kept stopping.
            self.restarts.reset();
            self.voice_given_up = false;
        }
        self.after_away_change(was_away, now, fx);
        fx.push(Effect::Status(self.status()));
    }

    fn after_away_change(&mut self, was_away: bool, now: u64, fx: &mut Vec<Effect>) {
        match (was_away, self.away()) {
            (false, true) => self.go_away(fx),
            (true, false) => self.come_back(now, fx),
            _ => {}
        }
    }

    /// Gaming or paused: destroy the window, kill the voice service, stop the watcher.
    fn go_away(&mut self, fx: &mut Vec<Effect>) {
        self.popup = None;
        self.roundup_at = None;
        self.pending_speak = None;
        self.speaking = false;
        match self.talk {
            // A send already running finishes; nothing new starts.
            Talk::Sending => {}
            _ => self.talk = Talk::Idle,
        }
        self.destroy_body(fx);
        self.voice_restart_at = None;
        if self.voice != VoiceLife::Off {
            fx.push(Effect::KillVoice);
            self.voice = VoiceLife::Off;
        }
        fx.push(Effect::Watcher(WatcherCtl::Pause));
    }

    /// Back on the desktop: voice service, watcher, and one roundup of what queued.
    fn come_back(&mut self, now: u64, fx: &mut Vec<Effect>) {
        self.roundup_at = Some(now + ROUNDUP_GRACE_MS);
        if !self.voice_given_up && self.voice == VoiceLife::Off {
            self.voice = VoiceLife::Starting;
            fx.push(Effect::StartVoice);
        }
        fx.push(Effect::Watcher(WatcherCtl::Resume));
    }

    fn roundup(&mut self, now: u64, fx: &mut Vec<Effect>) {
        self.roundup_at = None;
        let items = self.queue.take_all();
        match items.len() {
            0 => {}
            1 => {
                let a = items.into_iter().next().expect("one");
                self.remember(a.clone());
                fx.push(Effect::HistoryChanged);
                self.show(a, now, fx);
            }
            _ => {
                let c = Counts::of(&items);
                let mut r = Announcement::new(
                    Source::Roundup,
                    c.mood(),
                    queue::roundup_text(&c),
                    self.wall(now),
                )
                .expect("roundup lines are valid");
                r.detail = queue::list_detail(&items);
                for a in items {
                    self.remember(a);
                }
                fx.push(Effect::HistoryChanged);
                self.show(r, now, fx);
            }
        }
    }

    /// Runs every timer due at `now`, then starts the next pop-up if one may show, then
    /// sets or clears the body's idle timer.
    fn run_due(&mut self, now: u64, fx: &mut Vec<Effect>) {
        if self.body == BodyLife::Ready && self.popup.as_ref().is_some_and(|p| now >= p.dead_at) {
            log::warn!(
                "the body never said hidden(); presuming it dead and making a fresh one next time"
            );
            self.popup = None;
            self.destroy_body(fx);
        }
        if let BodyLife::Starting { since, tries } = self.body
            && now >= since + BODY_READY_TIMEOUT_MS
        {
            log::warn!("the body never said body_ready()");
            fx.push(Effect::DestroyBody);
            if tries < BODY_RETRIES && !self.outbox.is_empty() {
                self.body = BodyLife::Starting {
                    since: now,
                    tries: tries + 1,
                };
                fx.push(Effect::CreateBody);
            } else {
                self.body = BodyLife::Absent;
                self.outbox.clear();
                self.popup = None;
            }
        }
        match self.talk.clone() {
            Talk::Listening { deadline, .. } if now >= deadline => {
                log::info!("listening ended with nothing heard");
                fx.push(Effect::Voice(VoiceCommand::ListenStop));
                self.emit_if_present(BodyEvent::Listening { on: false }, fx);
                self.end_talk(now, fx);
            }
            Talk::Pending { text, send_at } if now >= send_at => {
                self.talk = Talk::Sending;
                fx.push(Effect::Send { text });
            }
            _ => {}
        }
        if self.hide_at.is_some_and(|t| now >= t) {
            self.hide_at = None;
            self.emit_if_present(BodyEvent::Hide, fx);
        }
        if self.roundup_at.is_some_and(|t| now >= t) {
            self.roundup(now, fx);
        }
        if self.voice_restart_at.is_some_and(|t| now >= t) {
            self.voice_restart_at = None;
            if !self.away() && self.voice == VoiceLife::Off {
                self.voice = VoiceLife::Starting;
                fx.push(Effect::StartVoice);
            }
        }
        if matches!(self.pause, Pause::Until(t) if now >= t) {
            log::info!("the hour's pause is over");
            self.set_pause(Pause::Off, now, fx);
        }
        self.try_show(now, fx);

        let busy = self.popup.is_some() || self.talk != Talk::Idle || self.hide_at.is_some();
        if busy || self.body == BodyLife::Absent {
            self.destroy_at = None;
        } else if self.destroy_at.is_none() {
            self.destroy_at = Some(now + BODY_IDLE_MS);
        }
        if self.destroy_at.is_some_and(|t| now >= t) {
            log::info!("body idle for 2 minutes; destroying it");
            self.destroy_body(fx);
        }
    }
}

#[cfg(test)]
mod tests;
