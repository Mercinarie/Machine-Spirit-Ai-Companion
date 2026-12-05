//! Shared message types for the Machine Spirit companion.
//!
//! These are the frozen contracts of plan section 2 (2.2 to 2.5). JSON samples of every
//! type live in `docs/contracts/` and the tests below parse and re-serialise each one.
//! A change here is a contract change: coordinator's say-so, all lanes rebase.

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use serde_json;

// ---------------------------------------------------------------------------------------
// 2.2 Announcement
// ---------------------------------------------------------------------------------------

/// Longest allowed announcement or say text, in characters (Unicode scalar values).
pub const MAX_TEXT_CHARS: usize = 300;

/// Longest allowed `detail` (the caption slate's longer text), in characters.
pub const MAX_DETAIL_CHARS: usize = 600;

/// Where an announcement came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Watcher,
    Say,
    Roundup,
    System,
}

/// The mood the body plays and the voice uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mood {
    #[default]
    Info,
    Done,
    Failed,
    NeedsYou,
}

impl Mood {
    /// The wire spelling (`info`, `done`, `failed`, `needs-you`).
    pub fn as_str(self) -> &'static str {
        match self {
            Mood::Info => "info",
            Mood::Done => "done",
            Mood::Failed => "failed",
            Mood::NeedsYou => "needs-you",
        }
    }
}

impl std::str::FromStr for Mood {
    type Err = TextError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "info" => Ok(Mood::Info),
            "done" => Ok(Mood::Done),
            "failed" => Ok(Mood::Failed),
            "needs-you" => Ok(Mood::NeedsYou),
            other => Err(TextError::BadMood(other.to_owned())),
        }
    }
}

/// One thing the companion may show and say.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Announcement {
    /// A UUID (v4, hyphenated).
    pub id: String,
    pub source: Source,
    pub mood: Mood,
    /// At most [`MAX_TEXT_CHARS`], one line, no control characters. See [`validate_text`].
    pub text: String,
    /// Orca item number, if the announcement is about one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<u64>,
    /// Orca dispatch id (`ctx_…`), if the announcement is about one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispatch: Option<String>,
    /// Longer text for the caption slate only (never spoken): the job, what finished or
    /// failed, what is needed. At most [`MAX_DETAIL_CHARS`]; lines separated by `\n`.
    /// See [`validate_detail`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Unix time in milliseconds.
    pub created_ms: u64,
}

impl Announcement {
    /// Builds an announcement with a fresh UUID, after checking the text.
    pub fn new(
        source: Source,
        mood: Mood,
        text: impl Into<String>,
        created_ms: u64,
    ) -> Result<Self, TextError> {
        let text = text.into();
        validate_text(&text)?;
        Ok(Self {
            id: uuid::Uuid::new_v4().to_string(),
            source,
            mood,
            text,
            item: None,
            dispatch: None,
            detail: None,
            created_ms,
        })
    }

    /// Checks the fields that parsing alone does not (text and detail rules).
    pub fn validate(&self) -> Result<(), TextError> {
        validate_text(&self.text)?;
        match &self.detail {
            Some(d) => validate_detail(d),
            None => Ok(()),
        }
    }
}

/// Why a text or mood was refused.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TextError {
    #[error("text is empty")]
    Empty,
    #[error("text is {0} characters; the limit is {MAX_TEXT_CHARS}")]
    TooLong(usize),
    #[error("detail is {0} characters; the limit is {MAX_DETAIL_CHARS}")]
    DetailTooLong(usize),
    #[error("text contains a control character (U+{0:04X}); it must be one line")]
    ControlChar(u32),
    #[error("unknown mood '{0}' (use info, done, failed or needs-you)")]
    BadMood(String),
}

/// Checks the 2.2 text rules: not blank, at most 300 characters, one line, no control
/// characters.
pub fn validate_text(text: &str) -> Result<(), TextError> {
    if text.trim().is_empty() {
        return Err(TextError::Empty);
    }
    let n = text.chars().count();
    if n > MAX_TEXT_CHARS {
        return Err(TextError::TooLong(n));
    }
    if let Some(c) = text.chars().find(|c| c.is_control()) {
        return Err(TextError::ControlChar(c as u32));
    }
    Ok(())
}

/// Checks a `detail`: not blank, at most [`MAX_DETAIL_CHARS`], no control characters
/// except `\n` between lines.
pub fn validate_detail(detail: &str) -> Result<(), TextError> {
    if detail.trim().is_empty() {
        return Err(TextError::Empty);
    }
    let n = detail.chars().count();
    if n > MAX_DETAIL_CHARS {
        return Err(TextError::DetailTooLong(n));
    }
    if let Some(c) = detail.chars().find(|&c| c.is_control() && c != '\n') {
        return Err(TextError::ControlChar(c as u32));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// 2.3 Core to body, and body to core
// ---------------------------------------------------------------------------------------

/// The Tauri event name the core emits [`BodyEvent`]s on.
pub const BODY_EVENT: &str = "ms://body";

/// The Tauri window label of the body window.
pub const BODY_WINDOW_LABEL: &str = "body";

/// Core to body, emitted on [`BODY_EVENT`]. Tagged by `type`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BodyEvent {
    /// Slide in, play the mood, show the caption, fade out after `hold_ms`.
    Show {
        announcement: Announcement,
        hold_ms: u64,
    },
    /// Start the voice glow.
    SpeakStart,
    /// Stop the voice glow.
    SpeakEnd,
    /// Loudness 0.0 to 1.0, up to 30 a second: eye and vent brightness.
    Level { rms: f64 },
    /// Listening pose on or off.
    Listening { on: bool },
    /// Heard words for the caption; `final` is false while still listening.
    Heard {
        text: String,
        #[serde(rename = "final")]
        is_final: bool,
    },
    /// The last few updates.
    History { items: Vec<Announcement> },
    /// Fade out now.
    Hide,
    /// Which side of its monitor the window sits on (its corner's side). Sent when the body
    /// reports ready and whenever the corner changes; the body mirrors its slide-in and
    /// buttons to match. Before the first one the body assumes `right`.
    Side { side: Side },
    /// The brain has started an answer (standalone plan): show the slate in its thinking
    /// state and keep it up until `reply_end`. `id` is what [Dismiss] sends back to stop
    /// the answer.
    ReplyStart { id: String },
    /// The answer so far (the whole text each time, with secrets already taken out, not
    /// only the new piece), as it streams in.
    ReplyDelta { id: String, text: String },
    /// The answer is complete (or was cut off); the slate holds, then the core hides it.
    ReplyEnd { id: String },
}

/// The side of the monitor the body window is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Left,
    #[default]
    Right,
}

/// Body to core: the Tauri command names (all `snake_case`, as invoked from the body).
pub mod body_commands {
    /// `body_ready()`: the scene is loaded and listening for [`super::BODY_EVENT`].
    pub const BODY_READY: &str = "body_ready";
    /// `dismiss(id: String)`: the owner pressed [Dismiss] on announcement `id`.
    pub const DISMISS: &str = "dismiss";
    /// `cancel_send()`: the owner cancelled sending what was heard.
    pub const CANCEL_SEND: &str = "cancel_send";
    /// `open_history()`: the owner clicked the character or the caption.
    pub const OPEN_HISTORY: &str = "open_history";
    /// `context_menu()`: the owner right-clicked the character.
    pub const CONTEXT_MENU: &str = "context_menu";
    /// `hit_regions(rects: Vec<HitRect>)`: the clickable rectangles changed.
    pub const HIT_REGIONS: &str = "hit_regions";
    /// `hidden()`: the fade-out finished; nothing is on screen.
    pub const HIDDEN: &str = "hidden";
    /// `move_start()`: the owner started dragging the character; the core moves the window
    /// until the mouse button is let go, then remembers the spot for that monitor.
    pub const MOVE_START: &str = "move_start";
    /// `resize_start(grip: String)`: the owner pressed a corner grip (`"tl"`, `"tr"`, `"bl"`,
    /// `"br"`); the core resizes the window, keeping its proportions, until the button is
    /// let go.
    pub const RESIZE_START: &str = "resize_start";

    /// There is no reply command: the owner replies only by the hotkey and the wake word.
    pub const ALL: [&str; 9] = [
        BODY_READY,
        DISMISS,
        CANCEL_SEND,
        OPEN_HISTORY,
        CONTEXT_MENU,
        HIT_REGIONS,
        HIDDEN,
        MOVE_START,
        RESIZE_START,
    ];
}

/// A clickable rectangle in the body window, in CSS pixels from the window's top left
/// (the same numbers as a DOM `getBoundingClientRect()`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HitRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

// ---------------------------------------------------------------------------------------
// 2.4 Core to voice service (one JSON object per line)
// ---------------------------------------------------------------------------------------

/// How a listen ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ListenEnd {
    /// Ends on `listen_stop` (hotkey released).
    Manual,
    /// Ends when the speaker goes quiet (VAD).
    Silence,
}

/// Core to voice service, one per line on the service's stdin. Tagged by `cmd`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum VoiceCommand {
    Speak { id: String, text: String },
    Stop,
    ListenStart { end: ListenEnd },
    ListenStop,
    Wake { on: bool },
    Shutdown,
}

/// Voice service to core, one per line on the service's stdout. Tagged by `evt`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "evt", rename_all = "snake_case")]
pub enum VoiceEvent {
    /// The service is up. Any extra fields (versions, chosen models) are kept as they are.
    Ready {
        #[serde(flatten)]
        info: serde_json::Map<String, serde_json::Value>,
    },
    SpeakStart { id: String },
    Level { rms: f64 },
    SpeakEnd { id: String },
    Wake,
    Listening { on: bool },
    Heard {
        text: String,
        #[serde(rename = "final")]
        is_final: bool,
    },
    Error {
        /// One of [`voice_error_codes`], or another short code.
        code: String,
        #[serde(default)]
        detail: String,
    },
}

/// Known `code` values of [`VoiceEvent::Error`]. The set is open.
pub mod voice_error_codes {
    pub const NO_MIC: &str = "no_mic";
    pub const NO_OUTPUT: &str = "no_output";
    pub const MODEL_MISSING: &str = "model_missing";
}

impl VoiceCommand {
    /// One line for the service's stdin, with the trailing newline.
    pub fn to_line(&self) -> String {
        let mut s = serde_json::to_string(self).expect("VoiceCommand always serialises");
        s.push('\n');
        s
    }
}

impl VoiceEvent {
    /// Parses one stdout line (surrounding whitespace ignored).
    pub fn from_line(line: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(line.trim())
    }
}

// ---------------------------------------------------------------------------------------
// 2.5 The "say" command
// ---------------------------------------------------------------------------------------

/// The named pipe the core serves and `machine-spirit-say` writes to.
pub const SAY_PIPE_NAME: &str = r"\\.\pipe\machine-spirit-say";

/// The request version this build speaks.
pub const SAY_PROTOCOL_VERSION: u32 = 1;

/// `machine-spirit-say` exit codes.
pub mod say_exit {
    pub const ACCEPTED: i32 = 0;
    pub const BAD_USAGE: i32 = 2;
    pub const NOT_RUNNING: i32 = 3;
    pub const REJECTED: i32 = 4;
}

/// One line written to [`SAY_PIPE_NAME`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SayRequest {
    pub v: u32,
    #[serde(default)]
    pub mood: Mood,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispatch: Option<String>,
    /// Longer text for the caption slate (never spoken). See [`validate_detail`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl SayRequest {
    /// Checks the version and the 2.2 text and detail rules.
    pub fn validate(&self) -> Result<(), String> {
        if self.v != SAY_PROTOCOL_VERSION {
            return Err(format!(
                "unsupported version {} (this build speaks {SAY_PROTOCOL_VERSION})",
                self.v
            ));
        }
        validate_text(&self.text).map_err(|e| e.to_string())?;
        match &self.detail {
            Some(d) => validate_detail(d).map_err(|e| e.to_string()),
            None => Ok(()),
        }
    }
}

/// What the core did with an accepted say line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SayState {
    Shown,
    QueuedBusy,
    QueuedGaming,
    Muted,
    /// The owner paused the companion from the tray; the line waits for the roundup on
    /// resume.
    Paused,
}

/// The core's one-line answer: `{"ok":true,"state":…}` or `{"ok":false,"error":…}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SayAnswer {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<SayState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl SayAnswer {
    pub fn accepted(state: SayState) -> Self {
        Self { ok: true, state: Some(state), error: None }
    }
    pub fn rejected(error: impl Into<String>) -> Self {
        Self { ok: false, state: None, error: Some(error.into()) }
    }
}

// ---------------------------------------------------------------------------------------
// Test feed for the core's `--inject <file.jsonl>` (Lane B task 9)
// ---------------------------------------------------------------------------------------

/// One line of an inject file such as `docs/contracts/demo.jsonl`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InjectLine {
    /// Milliseconds after the core starts.
    pub at_ms: u64,
    #[serde(flatten)]
    pub action: InjectAction,
}

/// What an inject line does: `{"announcement": {…}}`, `{"gaming": true}` or
/// `{"ask": "what is seventeen times three"}` (a question, as if spoken).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InjectAction {
    Announcement(Announcement),
    Gaming(bool),
    Ask(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::de::DeserializeOwned;
    use serde_json::Value;
    use std::path::PathBuf;

    fn contracts_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/contracts")
    }

    fn sample(name: &str) -> Value {
        let p = contracts_dir().join(name);
        let s = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        serde_json::from_str(&s).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }

    /// Parses `v` as `T`, serialises it again, and checks the JSON is unchanged.
    fn round_trip<T: DeserializeOwned + Serialize>(v: &Value) -> T {
        let parsed: T = serde_json::from_value(v.clone())
            .unwrap_or_else(|e| panic!("does not parse: {e}\n{v}"));
        let again = serde_json::to_value(&parsed).unwrap();
        assert_eq!(&again, v, "serialising again changed the JSON");
        parsed
    }

    fn each<T: DeserializeOwned + Serialize>(name: &str) -> Vec<T> {
        let Value::Array(items) = sample(name) else { panic!("{name} must be a JSON array") };
        assert!(!items.is_empty(), "{name} is empty");
        items.iter().map(round_trip::<T>).collect()
    }

    #[test]
    fn announcement_sample() {
        let a: Announcement = round_trip(&sample("announcement.json"));
        assert_eq!(a.mood, Mood::Done);
        assert_eq!(a.item, Some(12));
        a.validate().unwrap();
        assert!(a.detail.as_deref().is_some_and(|d| d.contains('\n')));
        let min: Announcement = round_trip(&sample("announcement-minimal.json"));
        assert_eq!(min.item, None);
        assert_eq!(min.dispatch, None);
        assert_eq!(min.detail, None);
    }

    #[test]
    fn announcement_new_checks_text() {
        let a = Announcement::new(Source::System, Mood::Info, "Online.", 1).unwrap();
        assert_eq!(uuid::Uuid::parse_str(&a.id).unwrap().get_version_num(), 4);
        assert_eq!(Announcement::new(Source::Say, Mood::Done, "a\nb", 1), Err(TextError::ControlChar(10)));
    }

    #[test]
    fn text_rules() {
        assert!(validate_text("The rite is complete.").is_ok());
        assert_eq!(validate_text("  "), Err(TextError::Empty));
        assert!(validate_text(&"é".repeat(300)).is_ok());
        assert_eq!(validate_text(&"x".repeat(301)), Err(TextError::TooLong(301)));
        assert_eq!(validate_text("tab\there"), Err(TextError::ControlChar(9)));
        assert_eq!(validate_text("bell\u{7}"), Err(TextError::ControlChar(7)));
    }

    #[test]
    fn detail_rules() {
        assert!(validate_detail("Job finished: Voice service\nReport: all green").is_ok());
        assert_eq!(validate_detail(" \n "), Err(TextError::Empty));
        assert!(validate_detail(&"x".repeat(600)).is_ok());
        assert_eq!(validate_detail(&"x".repeat(601)), Err(TextError::DetailTooLong(601)));
        assert_eq!(validate_detail("a\r\nb"), Err(TextError::ControlChar(13)));
        let mut a = Announcement::new(Source::Say, Mood::Done, "Done.", 1).unwrap();
        a.detail = Some("tab\there".into());
        assert_eq!(a.validate(), Err(TextError::ControlChar(9)));
    }

    #[test]
    fn moods_parse_from_cli_spelling() {
        for m in [Mood::Info, Mood::Done, Mood::Failed, Mood::NeedsYou] {
            assert_eq!(m.as_str().parse::<Mood>().unwrap(), m);
            assert_eq!(serde_json::to_value(m).unwrap(), Value::from(m.as_str()));
        }
        assert!("needs_you".parse::<Mood>().is_err());
    }

    #[test]
    fn body_event_samples() {
        let events: Vec<BodyEvent> = each("body-events.json");
        // Every variant is covered by the sample file.
        let mut seen = std::collections::HashSet::new();
        for e in &events {
            seen.insert(std::mem::discriminant(e));
        }
        assert_eq!(seen.len(), 12, "body-events.json must hold one of each of the 12 types");
    }

    #[test]
    fn hit_rect_sample() {
        let rects: Vec<HitRect> = each("hit-regions.json");
        assert!(rects.iter().all(|r| r.width > 0.0 && r.height > 0.0));
        assert_eq!(body_commands::ALL.len(), 9);
        assert!(!body_commands::ALL.contains(&"reply_pressed"));
    }

    #[test]
    fn voice_command_samples() {
        let cmds: Vec<VoiceCommand> = each("voice-commands.json");
        assert_eq!(cmds.len(), 6, "one of each command");
        let line = cmds[0].to_line();
        assert!(line.ends_with('\n') && !line[..line.len() - 1].contains('\n'));
    }

    #[test]
    fn voice_event_samples() {
        let evts: Vec<VoiceEvent> = each("voice-events.json");
        assert_eq!(evts.len(), 8, "one of each event");
        let VoiceEvent::Ready { info } = &evts[0] else { panic!("first sample is ready") };
        assert!(info.contains_key("tts"));
        assert_eq!(
            VoiceEvent::from_line("  {\"evt\":\"wake\"}\r\n").unwrap(),
            VoiceEvent::Wake
        );
        // detail is optional on errors.
        assert_eq!(
            VoiceEvent::from_line(r#"{"evt":"error","code":"no_mic"}"#).unwrap(),
            VoiceEvent::Error { code: "no_mic".into(), detail: String::new() }
        );
    }

    #[test]
    fn say_samples() {
        let reqs: Vec<SayRequest> = each("say-requests.json");
        for r in &reqs {
            r.validate().unwrap();
        }
        // mood defaults to info when the CLI is given no --mood.
        let r: SayRequest = serde_json::from_str(r#"{"v":1,"text":"Hello."}"#).unwrap();
        assert_eq!(r.mood, Mood::Info);
        let bad = SayRequest { v: 2, ..reqs[0].clone() };
        assert!(bad.validate().is_err());
        assert!(reqs.iter().any(|r| r.detail.is_some()), "one sample carries a detail");
        let bad = SayRequest { detail: Some("x".repeat(601)), ..reqs[0].clone() };
        assert!(bad.validate().is_err());

        let answers: Vec<SayAnswer> = each("say-answers.json");
        assert_eq!(answers.len(), 6);
        assert_eq!(answers[0], SayAnswer::accepted(SayState::Shown));
        assert_eq!(answers[4], SayAnswer::accepted(SayState::Paused));
        assert_eq!(answers[5], SayAnswer::rejected("text is empty"));
    }

    #[test]
    fn demo_inject_file() {
        let p = contracts_dir().join("demo.jsonl");
        let s = std::fs::read_to_string(&p).unwrap();
        let mut last = 0;
        let mut n = 0;
        for (i, line) in s.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
            let v: Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("line {}: {e}", i + 1));
            let l: InjectLine = round_trip(&v);
            assert!(l.at_ms >= last, "line {}: at_ms must not go backwards", i + 1);
            last = l.at_ms;
            if let InjectAction::Announcement(a) = &l.action {
                a.validate().unwrap();
            }
            n += 1;
        }
        assert!(n >= 5);
    }
}
