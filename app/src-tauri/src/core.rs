//! The core's state machine (Lane B task 1): desktop or gaming; idle, showing, listening,
//! sending, asking the brain (standalone plan, milestone 1). Plain Rust with no window code: it takes [`Input`]s with the time and answers
//! with [`Effect`]s, which the shell (`shell.rs`) carries out. Every timer is a deadline
//! the shell waits for with [`Core::next_wake`], so nothing wakes up while nothing is due.
//!
//! Time is "core time": milliseconds since the core started (monotonic).

use std::collections::VecDeque;

use ms_protocol::{
    Announcement, BodyEvent, ListenEnd, Mood, SayAnswer, SayRequest, SayState, Source,
    VoiceCommand, VoiceEvent,
};

pub use ms_brain::Origin;

use crate::queue::{self, Counts, Pushed, Queue, Timing};
use crate::redact::redact;
use crate::say_something::Lines;
use crate::sentences::Cutter;
use crate::speech::Pronounce;

/// Announcements kept for the history (plan 2.7: last 20).
pub const HISTORY_LEN: usize = 20;
/// How many history items the body is sent.
pub const HISTORY_SHOWN: usize = 5;
/// The body window is destroyed this long after the last pop-up fades.
pub const BODY_IDLE_MS: u64 = 120_000;
/// Text addressed to Orca (a forward) waits this long for [Dismiss] before it is sent: a
/// sent message cannot be recalled.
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
/// The "talk key is taken" line waits this long after start, so the gaming detector's
/// first answer is in and a game running at start holds it for the roundup.
pub const TALK_KEY_WARN_DELAY_MS: u64 = 5_000;
/// The chat panel closes after this long without the keyboard and with no answer on show
/// (a second WebView2 window costs about 80-100 MB while it exists).
pub const PANEL_IDLE_MS: u64 = 600_000;
/// What the companion says when the hold-to-talk key could not be registered.
pub const TALK_KEY_TAKEN: &str =
    "My talk key is taken by another program. Pick another in settings.";
/// Keys games rarely use, suggested in the warning and the tray.
pub const TALK_KEY_SUGGESTIONS: &str = "the key under Esc (Backquote), F9, ScrollLock or Pause";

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

/// The chat panel (standalone plan, milestone 3): a second window the owner types in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelIn {
    /// Open it, or bring it forward (tray "Chat", a click on the character).
    Open,
    /// The chat key: open it, or close it when it is open.
    Toggle,
    /// It went away (the owner closed it, or the window was destroyed).
    Closed,
    /// It took (true) or lost (false) the keyboard.
    Focus(bool),
    /// The panel's "speak replies" switch: answers to typed questions are spoken too.
    SpeakReplies(bool),
}

/// Everything that can happen to the core.
#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    /// From a plug-in (the Orca watcher) or the inject file.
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
    /// A forward is over (`Effect::Forward`); `Err` holds the line to show, worded by the
    /// plug-in that took it.
    ForwardDone(Result<(), String>),
    Toggle(Toggle),
    /// Show the last updates (a second start of the program).
    ShowHistory,
    /// Pause from the tray. Picking the pause that is already on resumes.
    Pause(PauseKind),
    Resume,
    /// Tray left click: pause until resumed, or resume.
    TogglePause,
    /// The hold-to-talk hotkey could not be registered (another program holds it).
    TalkKeyTaken {
        hotkey: String,
    },
    /// A question that did not come through the microphone (`--ask`, an inject file, later
    /// the chat panel). It takes the same route as heard text.
    Ask {
        text: String,
        origin: Origin,
    },
    /// The brain's answer to turn `turn`, as it streams in.
    Reply {
        turn: u64,
        reply: Reply,
    },
    /// The chat panel.
    Panel(PanelIn),
    /// "Forget everything" (tray): the conversation and the carry note are wiped.
    Forget,
    /// The answer of the call that works out a "remind me" time ([`Effect::WorkOutWhen`]);
    /// `None` when it failed.
    WhenWorkedOut {
        turn: u64,
        answer: Option<String>,
    },
}

/// What the brain sends back during a turn.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// A piece of the answer.
    Delta(String),
    /// The answer is complete.
    Done,
    /// The turn failed; the line says why, in one sentence (shown and spoken).
    Failed(String),
    /// Which lane is answering (before its first piece): a local answer carries a small
    /// "local" mark on the slate, so the owner knows to trust it less. Not spoken.
    Lane { local: bool },
}

/// The slate's mark on an answer from the local model.
pub const LOCAL_MARK: &str = "(local) ";

/// The slate's id for an answer ([Dismiss] sends it back).
pub fn reply_id(turn: u64) -> String {
    format!("reply-{turn}")
}

/// What is forwarded to Orca's Home Chat: the rest of "tell Orca ..." (spoken or typed), or
/// of `/orca ...` when typed. `None` when the text is not addressed to Orca.
pub fn addressed_to_orca(text: &str, origin: Origin) -> Option<String> {
    if origin == Origin::Typed {
        let t = text.trim_start();
        if let Some(rest) = t.strip_prefix("/orca")
            && !rest.starts_with(|c: char| !c.is_whitespace())
        {
            return Some(rest.trim().to_owned());
        }
    }
    tell_orca(text)
}

/// "Tell Orca ...": the rest goes to Orca's Home Chat instead of the brain. `None` when the
/// text does not start that way.
pub fn tell_orca(text: &str) -> Option<String> {
    let t = text.trim_start();
    let lower = t.to_lowercase();
    let rest = lower.strip_prefix("tell orca")?;
    if rest.starts_with(|c: char| c.is_alphanumeric()) {
        return None; // "tell orcas ..."
    }
    let cut = t.len() - rest.len();
    let rest = t[cut..].trim_start_matches(|c: char| c.is_whitespace() || ",:;.-".contains(c));
    let rest = rest
        .strip_prefix("that ")
        .or_else(|| rest.strip_prefix("That "))
        .unwrap_or(rest);
    Some(rest.trim().to_owned())
}

/// What the slate shows of a streaming answer: complete words only (the last one may still
/// be arriving), with secrets taken out.
fn shown_text(raw: &str, done: bool) -> String {
    let upto = if done {
        raw
    } else {
        match raw.rfind(char::is_whitespace) {
            Some(i) => &raw[..i],
            None => "",
        }
    };
    redact(upto.trim()).into_owned()
}

/// The answer being given or still on screen.
#[derive(Debug)]
struct ReplyState {
    turn: u64,
    raw: String,
    shown: String,
    cutter: Cutter,
    /// Sentences handed to the voice (a stop is needed to cut them).
    spoken: u32,
    /// The answer is complete; the slate holds it until the core hides it.
    ended: bool,
    /// Spoken or typed question: answers to typed ones are spoken only when the owner asks.
    origin: Origin,
    /// The local model is answering ([`LOCAL_MARK`]).
    local: bool,
}

impl ReplyState {
    /// What the slate shows: the mark, then the words.
    fn slate(&self, shown: &str) -> String {
        if self.local && !shown.is_empty() {
            format!("{LOCAL_MARK}{shown}")
        } else {
            shown.to_owned()
        }
    }
}

/// What the plug-ins should do (`plugins/`): nothing of theirs runs while gaming or paused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginCtl {
    Pause,
    /// Look (and poll) now, then carry on.
    Resume,
}

/// Which lane gave an answer, for the chat panel's status line and the answer's label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswerLane {
    /// Claude Code on the plan login (through the router).
    Claude,
    /// The local model on the PC.
    Local,
    /// The rule matcher: no model.
    Rules,
}

/// What only the chat panel is told ([`Effect::PanelNote`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PanelNote {
    /// Answer `id` comes from `lane` (a fallback sends a second one for the same id).
    Lane { id: String, lane: AnswerLane },
    /// "Forget everything": the conversation lines go (the updates stay).
    Forgotten,
}

/// What the local model may do (standalone plan, milestone 5): it never holds graphics
/// memory while the owner is gaming or has paused him.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalCtl {
    /// Kill it now if loaded, wait until its process is gone, and let nothing load it.
    Unload,
    /// Back on the desktop: a turn that falls to it may load it.
    Allow,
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
    /// Hand text the owner addressed to another program to the plug-ins ("tell Orca ...").
    /// The shell answers with [`Input::ForwardDone`].
    Forward {
        text: String,
        origin: Origin,
    },
    /// Start a brain turn (the shell answers with [`Input::Reply`]s for `turn`).
    Ask {
        turn: u64,
        text: String,
        origin: Origin,
    },
    /// Stop a brain turn (barge-in, dismiss, going away): the child process is killed.
    CancelAsk {
        turn: u64,
    },
    Plugins(PluginCtl),
    /// Allow or forbid (and kill) the local model.
    LocalModel(LocalCtl),
    /// Toggles, pause, gaming or the voice warning changed: save settings, update the
    /// tray's check marks, icon and tooltip.
    Status(Status),
    /// The history changed: save `state.json`.
    HistoryChanged,
    /// Make the chat panel, or bring it forward if it exists.
    OpenPanel,
    /// Destroy the chat panel (not hide: its WebView2 goes away with it).
    ClosePanel,
    /// A body event the chat panel shows too (announcements, what was heard, answers).
    /// Sent at once, whether or not the body window is ready.
    ToPanel(BodyEvent),
    /// Something only the chat panel shows: which lane gave an answer, or that Forget
    /// wiped the conversation. Sent whether or not the panel is open (the shell keeps the
    /// last lane for the panel's status line when it opens).
    PanelNote(PanelNote),
    /// A timer or reminder fired: a short system chime (no window, voice or graphics).
    Chime,
    /// The timers and reminders changed: save `reminders.json`.
    RemindersChanged,
    /// An exchange the rules answered, for the brain's memory (so he knows what he set).
    Note {
        said: String,
        answer: String,
        origin: Origin,
    },
    /// Wipe the conversation and the carry note.
    Forget,
    /// The conversation has been quiet: rewrite the carry note (one cheap Claude call).
    RewriteCarry,
    /// Work out the time of a "remind me" the rules could not read (one small Claude
    /// call); the shell answers with [`Input::WhenWorkedOut`].
    WorkOutWhen {
        turn: u64,
        text: String,
    },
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
    /// Text to forward, waiting [`SEND_DELAY_MS`] for [Dismiss].
    Pending {
        text: String,
        origin: Origin,
        send_at: u64,
    },
    /// A forward is on its way.
    Forwarding,
    /// A brain turn is running (thinking, then answering).
    Asking {
        turn: u64,
    },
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

/// `a` with secret-looking words replaced (see `redact`), in its text and detail. The
/// result still fits the length limits.
fn redacted(mut a: Announcement) -> Announcement {
    let fit = |s: &str, max: usize| -> String { s.chars().take(max).collect() };
    if let std::borrow::Cow::Owned(t) = redact(&a.text) {
        a.text = fit(&t, ms_protocol::MAX_TEXT_CHARS);
    }
    if let Some(d) = &a.detail
        && let std::borrow::Cow::Owned(t) = redact(d)
    {
        a.detail = Some(fit(&t, ms_protocol::MAX_DETAIL_CHARS));
    }
    a
}

/// The slate's detail under the talk-key warning (shown, not spoken).
pub fn talk_key_detail(hotkey: &str) -> String {
    format!(
        "Talk key {hotkey} could not be registered: another program holds it, or it is not a key name.\n\
         To pick another: quit the companion, set hotkey in config.toml (tray: Talk key), start it again.\n\
         Keys games rarely use: {TALK_KEY_SUGGESTIONS}."
    )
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
    /// How words are said (the user's `pronounce.toml`).
    pronounce: Pronounce,
    /// The wake phrase, cut from the start of what was heard.
    wake_phrase: String,
    /// When the current listen started, for the log's timing.
    listen_started: Option<u64>,
    /// The talk-key warning, due at this core time (once per start).
    talk_key_warn: Option<(u64, String)>,
    talk_key_warned: bool,
    /// What the owner says goes to the brain (else to Orca's Home Chat, as before).
    brain_on: bool,
    next_turn: u64,
    reply: Option<ReplyState>,
    /// The chat panel exists (or is being made).
    panel_open: bool,
    /// When the chat panel closes for want of use (set while it does not have the keyboard).
    panel_close_at: Option<u64>,
    /// Answers to typed questions are spoken too (the panel's switch).
    speak_typed: bool,
    /// Timers, reminders, the rule matcher's state, the carry note's timing (milestone 4).
    useful: useful::Useful,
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
            pronounce: Pronounce::built_in(),
            wake_phrase: ms_voice_client::DEFAULT_WAKE_PHRASE.into(),
            listen_started: None,
            talk_key_warn: None,
            talk_key_warned: false,
            brain_on: false,
            next_turn: 0,
            reply: None,
            panel_open: false,
            panel_close_at: None,
            speak_typed: false,
            useful: useful::Useful::default(),
        }
    }

    /// Answers to typed questions are spoken too (`[chat] speak_replies`).
    pub fn with_speak_typed(mut self, on: bool) -> Self {
        self.speak_typed = on;
        self
    }

    pub fn panel_open(&self) -> bool {
        self.panel_open
    }

    /// Heard text goes to the brain (true) or to Orca's Home Chat (false, the old way).
    pub fn with_brain(mut self, on: bool) -> Self {
        self.brain_on = on;
        self
    }

    /// How words are said to the voice.
    pub fn with_pronounce(mut self, p: Pronounce) -> Self {
        self.pronounce = p;
        self
    }

    /// The wake phrase cut from the start of heard text.
    pub fn with_wake_phrase(mut self, phrase: &str) -> Self {
        self.wake_phrase = phrase.to_owned();
        self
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
            self.remember(redacted(a));
        }
    }

    /// Effects to run once at start: the voice service and the plug-ins (unless paused),
    /// and the tray's state.
    pub fn start(&mut self, _now: u64) -> Vec<Effect> {
        if self.away() {
            return vec![
                Effect::Plugins(PluginCtl::Pause),
                Effect::LocalModel(LocalCtl::Unload),
                Effect::Status(self.status()),
            ];
        }
        self.voice = VoiceLife::Starting;
        vec![
            Effect::StartVoice,
            Effect::Plugins(PluginCtl::Resume),
            Effect::LocalModel(LocalCtl::Allow),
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
        at(self.talk_key_warn.as_ref().map(|(t, _)| *t));
        at(self.panel_close_at);
        at(self.useful_wake());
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
            Input::ForwardDone(result) => self.on_forward_done(result, now, fx),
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
            Input::Ask { text, origin } => self.on_ask(text, origin, now, fx),
            Input::Reply { turn, reply } => self.on_reply(turn, reply, now, fx),
            Input::Panel(p) => self.on_panel(p, now, fx),
            Input::Forget => self.on_forget(now, fx),
            Input::WhenWorkedOut { turn, answer } => self.on_when_worked_out(turn, answer, now, fx),
            Input::TalkKeyTaken { hotkey } => {
                // Once per start, and through the queue (so gaming or a pause holds it
                // for the roundup, and mute sends it to the history).
                if !self.talk_key_warned {
                    self.talk_key_warned = true;
                    self.talk_key_warn = Some((now + TALK_KEY_WARN_DELAY_MS, hotkey));
                }
            }
        }
    }

    /// A new announcement from any source. Secrets are taken out first, so they are never
    /// shown, spoken or kept in the history.
    fn announce(&mut self, a: Announcement, now: u64, fx: &mut Vec<Effect>) {
        let a = redacted(a);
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
            && self.reply.is_none()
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
        self.useful.last_said = Some(a.text.clone());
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

    /// Speaks a line as the voice should say it (pronunciation list, numbers as words);
    /// the slate keeps the line as written.
    fn speak(&mut self, id: &str, text: &str, fx: &mut Vec<Effect>) {
        let text = self.pronounce.speakable(&redact(text));
        if self.voice == VoiceLife::Ready {
            fx.push(Effect::Voice(VoiceCommand::Speak {
                id: id.to_owned(),
                text,
            }));
        } else {
            self.pending_speak = Some((id.to_owned(), text));
        }
    }

    fn stop_speaking(&mut self, fx: &mut Vec<Effect>) {
        self.pending_speak = None;
        // An answer's sentences may be queued in the voice service before the first starts.
        let queued = self
            .reply
            .as_mut()
            .map_or(0, |r| std::mem::take(&mut r.spoken));
        if (self.speaking || queued > 0) && self.voice == VoiceLife::Ready {
            fx.push(Effect::Voice(VoiceCommand::Stop));
        }
    }

    /// Sends an event to the body, creating the window first if needed.
    fn emit(&mut self, ev: BodyEvent, now: u64, fx: &mut Vec<Effect>) {
        if self.mirror(&ev, fx) && self.panel_close_at.is_some() {
            self.panel_close_at = Some(now + PANEL_IDLE_MS);
        }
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
        self.mirror(&ev, fx);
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
                if self.reply.as_ref().is_some_and(|r| reply_id(r.turn) == id) {
                    log::info!("answer dismissed");
                    self.cancel_turn(fx);
                    self.stop_speaking(fx);
                    self.reply = None;
                    self.hide_at = None;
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
            // A click on the character opens the chat panel, which shows the last updates
            // in line with the conversation (standalone plan, section 5).
            BodyCmd::OpenHistory => self.open_panel(fx),
            BodyCmd::Hidden => {
                self.popup = None;
                self.hide_at = None;
                if self.reply.as_ref().is_some_and(|r| r.ended) {
                    self.reply = None;
                }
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
            // Barge-in: the answer stops and he listens.
            Talk::Asking { .. } => self.cancel_turn(fx),
            // Key repeat of the hotkey, or a second press while already listening.
            Talk::Listening { .. } | Talk::Forwarding => return,
        }
        self.stop_speaking(fx);
        self.reply = None;
        self.talk = Talk::Listening {
            manual,
            deadline: now + if manual { 60_000 } else { HEAR_TIMEOUT_MS },
        };
        self.listen_started = Some(now);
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
                // A finished answer stays up while it is still being spoken.
                if self.reply.as_ref().is_some_and(|r| r.ended) {
                    self.hide_at = None;
                }
                self.emit_if_present(BodyEvent::SpeakStart, fx);
            }
            VoiceEvent::SpeakEnd { .. } => {
                self.speaking = false;
                if self.reply.as_ref().is_some_and(|r| r.ended) {
                    self.hide_at = Some(now + self.hold_ms);
                }
                self.emit_if_present(BodyEvent::SpeakEnd, fx);
            }
            VoiceEvent::Level { rms } => self.emit_if_present(BodyEvent::Level { rms }, fx),
            VoiceEvent::Wake => {
                // One line per wake, so false wakes can be counted from core.log.
                log::info!("wake word heard");
                if !self.away() && matches!(self.talk, Talk::Idle | Talk::Asking { .. }) {
                    // The service records until silence by itself. A running answer stops
                    // (barge-in).
                    self.cancel_turn(fx);
                    self.stop_speaking(fx);
                    self.reply = None;
                    self.talk = Talk::Listening {
                        manual: false,
                        deadline: now + HEAR_TIMEOUT_MS,
                    };
                    self.listen_started = Some(now);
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
                // Without the wake name ("Machine Spirit, ..."), and with secrets taken out
                // of what the slate shows.
                let text = crate::heard::strip_wake_name(&text, &self.wake_phrase);
                if !text.is_empty() {
                    self.emit_if_present(
                        BodyEvent::Heard {
                            text: redact(&text).into_owned(),
                            is_final,
                        },
                        fx,
                    );
                }
                if !is_final {
                    return;
                }
                self.emit_if_present(BodyEvent::Listening { on: false }, fx);
                // Never what was said, word for word: its size and how long it took.
                let words = word_count(&text);
                let took = self.listen_started.take().map(|t| now.saturating_sub(t));
                log::info!(
                    "heard {words} words ({} chars) {} ms after listening started{}",
                    text.chars().count(),
                    took.map_or_else(|| "?".to_owned(), |t| t.to_string()),
                    if words < 2 { ": too short to send" } else { "" }
                );
                // One word is too short to send, unless it is a control ("stop", "mute").
                if words < 2 && crate::rules::match_rule(&text).is_none() {
                    self.end_talk(now, fx);
                } else {
                    self.route(text, Origin::Voice, now, fx);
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
        // A finished answer waiting for the voice to end would otherwise stay up for ever.
        if self.reply.as_ref().is_some_and(|r| r.ended) && self.hide_at.is_none() {
            self.hide_at = Some(now + self.hold_ms);
        }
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

    fn on_forward_done(&mut self, result: Result<(), String>, now: u64, fx: &mut Vec<Effect>) {
        if self.talk == Talk::Forwarding {
            self.talk = Talk::Idle;
        }
        match result {
            Ok(()) => {
                if self.popup.is_none() {
                    self.hide_at = Some(now + AFTER_TALK_HIDE_MS);
                }
            }
            Err(line) => {
                log::warn!("forward failed: {line}");
                if !self.away() && !self.toggles.mute {
                    // The owner just acted, so this one skips the queue and the rate limit.
                    let a = self.system(Mood::Failed, &line, now);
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

    /// Gaming or paused: destroy the window, kill the voice service and the local model,
    /// pause the plug-ins.
    fn go_away(&mut self, fx: &mut Vec<Effect>) {
        self.popup = None;
        self.roundup_at = None;
        self.pending_speak = None;
        self.speaking = false;
        // A brain turn stops at once (its child process is killed).
        self.cancel_turn(fx);
        self.reply = None;
        // Nothing of his stays on screen: the chat panel goes with the body.
        self.close_panel(fx);
        match self.talk {
            // A send already running finishes; nothing new starts.
            Talk::Forwarding => {}
            _ => self.talk = Talk::Idle,
        }
        self.destroy_body(fx);
        self.voice_restart_at = None;
        if self.voice != VoiceLife::Off {
            fx.push(Effect::KillVoice);
            self.voice = VoiceLife::Off;
        }
        // No graphics memory held in a game: killed now, and nothing may load it until
        // he is back on the desktop.
        fx.push(Effect::LocalModel(LocalCtl::Unload));
        fx.push(Effect::Plugins(PluginCtl::Pause));
    }

    /// Back on the desktop: voice service, plug-ins, and one roundup of what queued.
    fn come_back(&mut self, now: u64, fx: &mut Vec<Effect>) {
        self.roundup_at = Some(now + ROUNDUP_GRACE_MS);
        if !self.voice_given_up && self.voice == VoiceLife::Off {
            self.voice = VoiceLife::Starting;
            fx.push(Effect::StartVoice);
        }
        fx.push(Effect::LocalModel(LocalCtl::Allow));
        fx.push(Effect::Plugins(PluginCtl::Resume));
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

    // ---- the brain (standalone plan, milestone 1) ----

    /// Where finished heard (or typed) text goes: "tell Orca ..." (or `/orca ...` typed) is
    /// forwarded to the Home Chat after the usual 2-second cancel window (a sent message
    /// cannot be recalled); anything else to the brain at once (an answer can be stopped at
    /// any moment). With the brain off, everything is forwarded as before.
    fn route(&mut self, text: String, origin: Origin, now: u64, fx: &mut Vec<Effect>) {
        // Timers, reminders, the time and the spoken controls: answered at once, no model.
        if self.try_rule(&text, origin, now, fx) {
            return;
        }
        let orca = addressed_to_orca(&text, origin);
        match orca {
            Some(rest) if word_count(&rest) == 0 => {
                log::info!("\"tell Orca\" with nothing after it; ignored");
                self.end_talk(now, fx);
            }
            Some(rest) => {
                log::info!("addressed to Orca: forwarding to the Home Chat");
                self.talk = Talk::Pending {
                    text: rest,
                    origin,
                    send_at: now + SEND_DELAY_MS,
                };
            }
            None if self.brain_on => self.ask(text, origin, now, fx),
            None => {
                self.talk = Talk::Pending {
                    text,
                    origin,
                    send_at: now + SEND_DELAY_MS,
                };
            }
        }
    }

    /// A question that did not come through the microphone.
    fn on_ask(&mut self, text: String, origin: Origin, now: u64, fx: &mut Vec<Effect>) {
        let text = text.trim().to_owned();
        if self.away() {
            log::info!("question while away; ignored");
            return;
        }
        if word_count(&text) == 0 {
            return;
        }
        match self.talk {
            Talk::Listening { .. } | Talk::Forwarding => {
                log::info!("question while listening or sending; ignored");
                return;
            }
            Talk::Asking { .. } => self.cancel_turn(fx),
            Talk::Pending { .. } | Talk::Idle => {}
        }
        self.stop_speaking(fx);
        self.reply = None;
        log::info!(
            "{} question: {} words ({} chars)",
            origin.as_str(),
            word_count(&text),
            text.chars().count()
        );
        // The slate shows the question as it shows heard words.
        self.emit(
            BodyEvent::Heard {
                text: redact(&text).into_owned(),
                is_final: true,
            },
            now,
            fx,
        );
        self.talk = Talk::Idle;
        self.route(text, origin, now, fx);
    }

    fn ask(&mut self, text: String, origin: Origin, now: u64, fx: &mut Vec<Effect>) {
        self.next_turn += 1;
        let turn = self.next_turn;
        self.talk = Talk::Asking { turn };
        self.hide_at = None;
        self.reply = Some(ReplyState {
            turn,
            raw: String::new(),
            shown: String::new(),
            cutter: Cutter::new(),
            spoken: 0,
            ended: false,
            origin,
            local: false,
        });
        fx.push(Effect::Ask { turn, text, origin });
        self.emit(BodyEvent::ReplyStart { id: reply_id(turn) }, now, fx);
    }

    /// Stops the running brain turn, if any.
    fn cancel_turn(&mut self, fx: &mut Vec<Effect>) {
        if let Talk::Asking { turn } = self.talk {
            log::info!("brain turn {turn} cancelled");
            fx.push(Effect::CancelAsk { turn });
            self.talk = Talk::Idle;
        }
    }

    fn on_reply(&mut self, turn: u64, reply: Reply, now: u64, fx: &mut Vec<Effect>) {
        let live = self.talk == Talk::Asking { turn }
            && self
                .reply
                .as_ref()
                .is_some_and(|r| r.turn == turn && !r.ended);
        if !live {
            log::debug!("a reply for turn {turn}, which is over; ignored");
            return;
        }
        let id = reply_id(turn);
        match reply {
            Reply::Delta(piece) => {
                let r = self.reply.as_mut().expect("live reply");
                r.raw.push_str(&piece);
                let sentences = r.cutter.push(&piece);
                let shown = shown_text(&r.raw, false);
                let changed = shown != r.shown;
                if changed {
                    r.shown = shown.clone();
                }
                if changed {
                    let text = r.slate(&shown);
                    self.emit(BodyEvent::ReplyDelta { id, text }, now, fx);
                }
                for s in sentences {
                    self.speak_reply(turn, &s, fx);
                }
            }
            Reply::Done => {
                let r = self.reply.as_mut().expect("live reply");
                r.ended = true;
                let rest = r.cutter.finish();
                let shown = shown_text(&r.raw, true);
                let changed = shown != r.shown;
                r.shown = shown.clone();
                let text = r.slate(&shown);
                self.talk = Talk::Idle;
                if changed {
                    self.emit(
                        BodyEvent::ReplyDelta {
                            id: id.clone(),
                            text,
                        },
                        now,
                        fx,
                    );
                }
                if let Some(s) = rest {
                    self.speak_reply(turn, &s, fx);
                }
                self.useful.last_said = self.reply.as_ref().map(|r| r.shown.clone());
                self.after_exchange(now);
                self.emit(BodyEvent::ReplyEnd { id }, now, fx);
                self.hold_reply(now);
            }
            Reply::Failed(line) => {
                self.talk = Talk::Idle;
                let r = self.reply.as_mut().expect("live reply");
                if r.raw.trim().is_empty() {
                    // Nothing was said: the failure is the answer, in one line.
                    self.reply = None;
                    self.emit(BodyEvent::ReplyEnd { id }, now, fx);
                    if !self.away() {
                        let a = self.system(Mood::Failed, &line, now);
                        self.remember(a.clone());
                        fx.push(Effect::HistoryChanged);
                        self.show(a, now, fx);
                    }
                } else {
                    // Keep what was said and add a short note; no second voice.
                    r.ended = true;
                    let note = if r.local {
                        "(local thought broke off)"
                    } else {
                        "(my link to Claude broke off)"
                    };
                    let text = r.slate(&format!("{} … {note}", r.shown));
                    r.shown = text.clone();
                    self.emit(
                        BodyEvent::ReplyDelta {
                            id: id.clone(),
                            text,
                        },
                        now,
                        fx,
                    );
                    self.emit(BodyEvent::ReplyEnd { id }, now, fx);
                    self.hold_reply(now);
                }
            }
            Reply::Lane { local } => {
                let r = self.reply.as_mut().expect("live reply");
                r.local = local;
                fx.push(Effect::PanelNote(PanelNote::Lane {
                    id,
                    lane: if local {
                        AnswerLane::Local
                    } else {
                        AnswerLane::Claude
                    },
                }));
            }
        }
    }

    /// A finished answer stays on the slate while it is spoken, then for the hold.
    fn hold_reply(&mut self, now: u64) {
        self.hide_at = if self.speaking {
            None // the voice's speak_end starts the hold
        } else {
            Some(now + self.hold_ms)
        };
    }

    /// One sentence of the answer to the voice, as the voice should say it.
    fn speak_reply(&mut self, turn: u64, sentence: &str, fx: &mut Vec<Effect>) {
        if self.toggles.mute || self.toggles.text_only || self.voice != VoiceLife::Ready {
            return;
        }
        let Some(r) = self.reply.as_mut() else { return };
        if r.origin == Origin::Typed && !self.speak_typed {
            return; // typed questions get text answers unless the owner asks for speech
        }
        r.spoken += 1;
        let id = format!("{}-{}", reply_id(turn), r.spoken);
        let text = self.pronounce.speakable(&redact(sentence));
        fx.push(Effect::Voice(VoiceCommand::Speak { id, text }));
    }

    // ---- the chat panel (standalone plan, milestone 3) ----

    fn on_panel(&mut self, p: PanelIn, now: u64, fx: &mut Vec<Effect>) {
        match p {
            PanelIn::Open => self.open_panel(fx),
            PanelIn::Toggle if self.panel_open => self.close_panel(fx),
            PanelIn::Toggle => self.open_panel(fx),
            PanelIn::Closed => {
                if self.panel_open {
                    log::info!("chat panel closed");
                }
                self.panel_open = false;
                self.panel_close_at = None;
            }
            PanelIn::Focus(true) => self.panel_close_at = None,
            PanelIn::Focus(false) => {
                if self.panel_open {
                    self.panel_close_at = Some(now + PANEL_IDLE_MS);
                }
            }
            PanelIn::SpeakReplies(on) => {
                self.speak_typed = on;
                // Turned off while a typed answer is being spoken: it stops.
                if !on
                    && self
                        .reply
                        .as_ref()
                        .is_some_and(|r| r.origin == Origin::Typed)
                {
                    self.stop_speaking(fx);
                }
            }
        }
    }

    fn open_panel(&mut self, fx: &mut Vec<Effect>) {
        if self.away() {
            log::info!("chat panel asked for while away; not opened");
            return;
        }
        self.panel_open = true;
        self.panel_close_at = None;
        fx.push(Effect::OpenPanel);
    }

    fn close_panel(&mut self, fx: &mut Vec<Effect>) {
        if self.panel_open {
            fx.push(Effect::ClosePanel);
        }
        self.panel_open = false;
        self.panel_close_at = None;
    }

    /// Hands the panel the body events it shows. True if one was sent.
    fn mirror(&mut self, ev: &BodyEvent, fx: &mut Vec<Effect>) -> bool {
        if !self.panel_open {
            return false;
        }
        let shown = matches!(
            ev,
            BodyEvent::Show { .. }
                | BodyEvent::Heard { is_final: true, .. }
                | BodyEvent::ReplyStart { .. }
                | BodyEvent::ReplyDelta { .. }
                | BodyEvent::ReplyEnd { .. }
        );
        if shown {
            fx.push(Effect::ToPanel(ev.clone()));
        }
        shown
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
            Talk::Pending {
                text,
                origin,
                send_at,
            } if now >= send_at => {
                self.talk = Talk::Forwarding;
                fx.push(Effect::Forward { text, origin });
            }
            _ => {}
        }
        if self.hide_at.is_some_and(|t| now >= t) {
            self.hide_at = None;
            if self.reply.as_ref().is_some_and(|r| r.ended) {
                self.reply = None;
            }
            self.emit_if_present(BodyEvent::Hide, fx);
        }
        if self.roundup_at.is_some_and(|t| now >= t) {
            self.roundup(now, fx);
        }
        if self.talk_key_warn.as_ref().is_some_and(|(t, _)| now >= *t)
            && let Some((_, hotkey)) = self.talk_key_warn.take()
        {
            let mut a = self.system(Mood::NeedsYou, TALK_KEY_TAKEN, now);
            a.detail = Some(talk_key_detail(&hotkey));
            self.announce(a, now, fx);
        }
        if self.voice_restart_at.is_some_and(|t| now >= t) {
            self.voice_restart_at = None;
            if !self.away() && self.voice == VoiceLife::Off {
                self.voice = VoiceLife::Starting;
                fx.push(Effect::StartVoice);
            }
        }
        if self.panel_close_at.is_some_and(|t| now >= t) {
            if self.reply.is_some() {
                // An answer is still coming or on show: wait for it.
                self.panel_close_at = Some(now + PANEL_IDLE_MS);
            } else {
                log::info!("chat panel unused for 10 minutes; closing it");
                self.close_panel(fx);
            }
        }
        if matches!(self.pause, Pause::Until(t) if now >= t) {
            log::info!("the hour's pause is over");
            self.set_pause(Pause::Off, now, fx);
        }
        self.useful_due(now, fx);
        self.try_show(now, fx);

        let busy = self.popup.is_some()
            || self.talk != Talk::Idle
            || self.hide_at.is_some()
            || self.reply.is_some();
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
mod useful;
