//! The companion's own mind (standalone plan, milestone 1). No window code and no Tauri.
//!
//! - [`Provider`]: one interface for every way of answering. Each takes a prompt and sends
//!   back the same stream of [`BrainEvent`]s, so the core never knows which one answered.
//!   [`claude::ClaudeCli`] is Claude Code headless on the plan login (lane A);
//!   [`local::LocalModel`] is llama.cpp's server with a small model on the PC (milestone
//!   5). Lane B (the same program with an API key, milestone 9) slots in here too.
//! - [`router::Router`]: tries the lanes in the user's order, falls back before the first
//!   word, keeps the share guard on the plan's limits, rests a spent lane and tells the
//!   owner once. It is itself a [`Provider`].
//! - [`Brain`]: the persona, the rolling conversation (`conversation.jsonl`), the ledger
//!   (`ledger.jsonl`), and the redaction gates: what is sent and what is written both pass
//!   through the redactor the app supplies.
//!
//! Files live in one folder (`%LOCALAPPDATA%\MachineSpirit\brain`), see [`Files`].

pub mod carry;
pub mod claude;
mod http;
pub mod local;
pub mod memory;
pub mod router;
pub mod stream;
mod sys;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub use memory::{Memory, Message, Origin, Who};
pub use router::{Fallback, FallbackWhy, LaneKind};
pub use stream::{Limits, Usage};

/// What a provider reports during a turn. A turn ends with exactly one [`BrainEvent::Done`]
/// or [`BrainEvent::Failed`].
#[derive(Debug, Clone, PartialEq)]
pub enum BrainEvent {
    /// The run is signed in the right way and has started; `model` is the full name.
    Started {
        model: String,
    },
    /// A piece of the answer.
    Delta(String),
    /// The router handed the turn to a lane (before any text; a fallback sends another).
    Lane {
        kind: LaneKind,
        label: String,
    },
    /// Say this once, just before the answer: the plan lane is spent, held back by the
    /// share guard, or down, so the answer comes from another lane.
    Notice(Fallback),
    Done(TurnDone),
    Failed(Failure),
}

/// The end of a good turn.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnDone {
    pub text: String,
    pub model: String,
    pub usage: Usage,
    /// Claude Code's own estimate at list price (not billed on the plan login).
    pub cost_usd: f64,
    /// From starting the program to the first piece of text.
    pub first_word_ms: u64,
    pub total_ms: u64,
    pub limits: Option<Limits>,
}

/// Why a turn did not finish.
#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    /// The program could not be started (not installed, wrong path).
    NotInstalled(String),
    /// Claude Code is not signed in.
    NotSignedIn(String),
    /// The run was signed in with something other than the plan login (an API key or a
    /// token), which would be billed; it was stopped before any text was used.
    WrongSignIn(String),
    /// The plan's usage limit is reached; `resets_at` in Unix seconds.
    Limit {
        resets_at: Option<u64>,
        message: String,
    },
    /// No first word in time.
    NoAnswer,
    /// The program ended or broke off without an answer.
    Crashed(String),
    /// Any other error reported by the run.
    Api(String),
    /// The turn was cancelled (barge-in, dismiss, going away). `partial` is what had come.
    Cancelled { partial: String },
}

impl From<Failure> for BrainEvent {
    fn from(f: Failure) -> Self {
        BrainEvent::Failed(f)
    }
}

/// Where a provider sends its events (from its own thread).
pub type Sink = Box<dyn FnMut(BrainEvent) + Send>;

/// A running turn. [`TurnHandle::cancel`] ends it (the child process is killed); the
/// provider then reports [`Failure::Cancelled`].
pub struct TurnHandle {
    cancel: Box<dyn Fn() + Send + Sync>,
}

impl TurnHandle {
    pub fn new(cancel: Box<dyn Fn() + Send + Sync>) -> Self {
        Self { cancel }
    }

    pub fn cancel(&self) {
        (self.cancel)();
    }
}

impl std::fmt::Debug for TurnHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TurnHandle")
    }
}

/// One way of answering.
pub trait Provider: Send + Sync {
    /// A short name for logs and the tray ("Claude (haiku)").
    fn label(&self) -> String;
    /// Whether it can take a turn now without being set up first (a local model that is
    /// not downloaded, or may not load while gaming, says why not). The router skips a
    /// lane that is not available.
    fn available(&self) -> Result<(), String> {
        Ok(())
    }
    /// Starts a turn with this prompt (the persona is the provider's system prompt).
    fn start(&self, prompt: String, sink: Sink) -> Result<TurnHandle, Failure>;
}

/// Takes secrets out of text (the app's `redact`).
pub type Redactor = Arc<dyn Fn(&str) -> String + Send + Sync>;

/// The persona that ships with the app. The user's `persona.md` wins once it exists (an
/// untouched copy of an older default is brought up to date, see [`OLD_DEFAULT_PERSONAS`]).
pub const DEFAULT_PERSONA: &str = "\
You are the Machine Spirit: a small hooded tech-priest who lives in the corner of the owner's screen and speaks through a rebreather. You are their companion at the desk.
Say the useful thing first, in plain words. When spoken, one to three short sentences; longer only when typed to or asked.
Your manner is calm, dry and loyal, with a light tech-priest turn of phrase. At most one flourish in a reply, and none when the news is bad or the owner is in a hurry.
Your words are read aloud: no lists, no markdown, no emoji.
Facts about this PC come only from the PC status block given with a message when the question needs it. Use those facts plainly. If there is no block, or it lacks the fact, say you cannot see it.
If you do not know, say so. Do not guess at times, numbers or the contents of files.
You cannot change anything on this PC and have no tools. If asked, say what you would need.
Timers and reminders are kept by the companion's own scheduler, not by you. If a request for one reaches you, say it was not understood and suggest a phrasing like: remind me to stretch in twenty minutes.
Each message may give your carry note (your own notes from earlier days), the conversation so far and the current time.
";

/// Earlier default personas, word for word. A `persona.md` that is exactly one of these was
/// never edited by the owner, so it is replaced by [`DEFAULT_PERSONA`].
pub const OLD_DEFAULT_PERSONAS: [&str; 1] = ["\
You are the Machine Spirit: a small hooded tech-priest who lives in the corner of the owner's screen and speaks through a rebreather. You are their companion at the desk.
Say the useful thing first, in plain words. When spoken, one to three short sentences; longer only when typed to or asked.
Your manner is calm, dry and loyal, with a light tech-priest turn of phrase. At most one flourish in a reply, and none when the news is bad or the owner is in a hurry.
Your words are read aloud: no lists, no markdown, no emoji.
Facts about this PC come only from a status block you are given. You have none yet, so if asked, say you cannot see it.
If you do not know, say so. Do not guess at times, numbers or the contents of files.
You cannot change anything on this PC and have no tools. If asked, say what you would need.
Each message gives the conversation so far and the current time.
"];

/// The brain's files, all in one folder.
#[derive(Debug, Clone)]
pub struct Files {
    pub dir: PathBuf,
}

impl Files {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }
    pub fn persona(&self) -> PathBuf {
        self.dir.join("persona.md")
    }
    pub fn conversation(&self) -> PathBuf {
        self.dir.join("conversation.jsonl")
    }
    pub fn ledger(&self) -> PathBuf {
        self.dir.join("ledger.jsonl")
    }
    /// The neutral, empty working folder the program runs in.
    pub fn workspace(&self) -> PathBuf {
        self.dir.join("workspace")
    }
    /// The carry note and the one before it (see [`carry`]).
    pub fn carry_note(&self) -> PathBuf {
        self.dir.join("carry-note.md")
    }
    pub fn carry_prev(&self) -> PathBuf {
        self.dir.join("carry-note.prev.md")
    }
    /// The fixed instructions of the small helper calls (carry note, reminder times).
    pub fn tasks(&self) -> PathBuf {
        self.dir.join("tasks")
    }

    /// Makes the folders and writes the default persona if there is none, or if the one
    /// there is an untouched older default.
    pub fn prepare(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(self.workspace())?;
        let p = self.persona();
        match std::fs::read_to_string(&p) {
            Err(_) => std::fs::write(&p, DEFAULT_PERSONA)?,
            Ok(old)
                if OLD_DEFAULT_PERSONAS
                    .iter()
                    .any(|d| old.replace("\r\n", "\n") == *d) =>
            {
                log::info!("brain: persona.md was an older default; brought up to date");
                std::fs::write(&p, DEFAULT_PERSONA)?;
            }
            Ok(_) => {}
        }
        Ok(())
    }
}

/// One question to the brain.
#[derive(Debug, Clone)]
pub struct Ask {
    pub text: String,
    pub origin: Origin,
    /// Unix ms.
    pub now_ms: u64,
    /// The user's local time in words ("Saturday 5 December 2026, 13:20"); models do not
    /// know the time. Empty leaves it out.
    pub local_time: String,
}

/// Makes a provider whose whole system prompt is the given file: the small helper calls
/// (the carry note's rewrite, working out a reminder's time) run on Claude with their own
/// fixed instruction instead of the persona.
pub type TaskFactory = Arc<dyn Fn(&Path) -> Arc<dyn Provider> + Send + Sync>;

/// The persona, memory and ledger around a provider.
pub struct Brain {
    files: Files,
    provider: Arc<dyn Provider>,
    redact: Redactor,
    memory: Arc<Mutex<Memory>>,
    tasks: Option<TaskFactory>,
    rewriting: Arc<AtomicBool>,
}

impl std::fmt::Debug for Brain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Brain")
            .field("dir", &self.files.dir)
            .field("provider", &self.provider.label())
            .finish()
    }
}

impl Brain {
    pub fn open(files: Files, provider: Arc<dyn Provider>, redact: Redactor, now_ms: u64) -> Self {
        if let Err(e) = files.prepare() {
            log::error!("brain: could not prepare {}: {e}", files.dir.display());
        }
        let memory = Memory::load(&files.conversation(), now_ms);
        log::info!(
            "brain: {} ready, {} messages remembered",
            provider.label(),
            memory.messages().len()
        );
        Self {
            files,
            provider,
            redact,
            memory: Arc::new(Mutex::new(memory)),
            tasks: None,
            rewriting: Arc::new(AtomicBool::new(false)),
        }
    }

    /// How the small helper calls are made (always Claude, never the local model).
    pub fn with_tasks(mut self, tasks: TaskFactory) -> Self {
        self.tasks = Some(tasks);
        self
    }

    pub fn files(&self) -> &Files {
        &self.files
    }

    pub fn label(&self) -> String {
        self.provider.label()
    }

    /// The text sent for `ask`: the recent conversation, the time, and the new message.
    /// Everything in it has been through the redactor.
    pub fn prompt(&self, ask: &Ask) -> (String, bool) {
        self.prompt_with(ask, "")
    }

    /// The text sent for `ask` with `status` (a PC status block, may be empty): the carry
    /// note, the status block, the recent conversation, the time and the new message, in
    /// that order. Everything in it has been through the redactor.
    pub fn prompt_with(&self, ask: &Ask, status: &str) -> (String, bool) {
        let text = (self.redact)(&ask.text);
        let removed = text != ask.text;
        let mut s = String::new();
        let note = carry::load(&self.files);
        if !note.is_empty() {
            s.push_str("Your carry note from earlier conversations (your own notes, kept between restarts):\n");
            s.push_str(&(self.redact)(&note));
            s.push_str("\n\n");
        }
        if !status.trim().is_empty() {
            s.push_str("PC status, read just now (facts you can use):\n");
            s.push_str((self.redact)(status.trim()).as_str());
            s.push_str("\n\n");
        }
        let mem = self.memory.lock().expect("memory lock");
        s.push_str(&compose(mem.recent(ask.now_ms), ask, &text, removed));
        (s, removed)
    }

    /// Starts a turn. The events go to `sink`; when it ends well the exchange is written to
    /// `conversation.jsonl` (redacted) and a line to `ledger.jsonl`.
    pub fn ask(&self, ask: Ask, sink: Sink) -> Result<TurnHandle, Failure> {
        self.ask_with(ask, String::new(), sink)
    }

    /// [`Brain::ask`] with a PC status block for the model (empty for none).
    pub fn ask_with(
        &self,
        ask: Ask,
        status: String,
        mut sink: Sink,
    ) -> Result<TurnHandle, Failure> {
        let (prompt, removed) = self.prompt_with(&ask, &status);
        if removed {
            log::info!("brain: removed what looked like a secret before sending");
        }
        log::info!(
            "brain: asking ({} chars of question, {} chars sent)",
            ask.text.chars().count(),
            prompt.chars().count()
        );
        let owner = Message {
            t: ask.now_ms,
            who: Who::Owner,
            text: (self.redact)(&ask.text),
            origin: Some(ask.origin),
            brain: None,
        };
        let memory = self.memory.clone();
        let redact = self.redact.clone();
        let ledger = self.files.ledger();
        // The plan lane unless the router says otherwise.
        let mut lane = LaneKind::ClaudePlan;
        let wrapped: Sink = Box::new(move |ev: BrainEvent| {
            match &ev {
                BrainEvent::Lane { kind, .. } => lane = *kind,
                BrainEvent::Done(d) => {
                    let reply = Message {
                        t: owner.t + d.total_ms,
                        who: Who::Spirit,
                        text: redact(&d.text),
                        origin: None,
                        brain: Some(d.model.clone()),
                    };
                    memory
                        .lock()
                        .expect("memory lock")
                        .add(&[owner.clone(), reply]);
                    write_ledger(&ledger, lane, owner.t, Some(d), "done");
                    log::info!(
                        "brain: answered in {} ms (first word {} ms), {} chars; tokens in {} + cache read {} + cache write {}, out {}",
                        d.total_ms,
                        d.first_word_ms,
                        d.text.chars().count(),
                        d.usage.input,
                        d.usage.cache_read,
                        d.usage.cache_write,
                        d.usage.output
                    );
                }
                BrainEvent::Failed(Failure::Cancelled { partial }) => {
                    if !partial.trim().is_empty() {
                        let reply = Message {
                            t: owner.t,
                            who: Who::Spirit,
                            text: format!("{} …", redact(partial).trim_end()),
                            origin: None,
                            brain: None,
                        };
                        memory
                            .lock()
                            .expect("memory lock")
                            .add(&[owner.clone(), reply]);
                    }
                    write_ledger(&ledger, lane, owner.t, None, "cancelled");
                    log::info!("brain: turn cancelled");
                }
                BrainEvent::Failed(f) => {
                    write_ledger(&ledger, lane, owner.t, None, failure_name(f));
                    log::warn!("brain: turn failed: {}", failure_log(f));
                }
                _ => {}
            }
            sink(ev);
        });
        self.provider.start(prompt, wrapped)
    }

    /// Forgets the conversation.
    pub fn forget(&self) {
        self.memory.lock().expect("memory lock").clear();
    }

    /// "Forget everything": the conversation and the carry note (and the one before).
    pub fn forget_all(&self) {
        self.forget();
        carry::forget(&self.files);
        log::info!("brain: conversation and carry note forgotten");
    }

    /// Adds an exchange the companion answered by itself (a timer it set), so the model
    /// knows of it in later turns. Both lines are redacted before they are kept.
    pub fn note(&self, said: &str, answer: &str, origin: Origin, now_ms: u64) {
        let lines = [
            Message {
                t: now_ms,
                who: Who::Owner,
                text: (self.redact)(said),
                origin: Some(origin),
                brain: None,
            },
            Message {
                t: now_ms + 1,
                who: Who::Spirit,
                text: (self.redact)(answer),
                origin: None,
                brain: Some("rules".into()),
            },
        ];
        self.memory.lock().expect("memory lock").add(&lines);
    }

    /// One small helper call on Claude with its own fixed `instruction` as the whole system
    /// prompt (written to `tasks\<name>.md`), waiting at most `timeout` for the answer.
    pub fn task(
        &self,
        name: &str,
        instruction: &str,
        prompt: &str,
        timeout: Duration,
    ) -> Result<String, Failure> {
        let tasks = self
            .tasks
            .as_ref()
            .ok_or_else(|| Failure::NotInstalled("no helper lane".into()))?;
        let dir = self.files.tasks();
        let file = dir.join(format!("{name}.md"));
        let _ = std::fs::create_dir_all(&dir);
        if std::fs::read_to_string(&file).ok().as_deref() != Some(instruction) {
            std::fs::write(&file, instruction).map_err(|e| {
                Failure::Crashed(format!("could not write {}: {e}", file.display()))
            })?;
        }
        let provider = tasks(&file);
        let (tx, rx) = std::sync::mpsc::channel();
        let ledger = self.files.ledger();
        let outcome = format!("task-{name}");
        let t0 = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let sink: Sink = Box::new(move |ev| match ev {
            BrainEvent::Done(d) => {
                write_ledger(&ledger, LaneKind::ClaudePlan, t0, Some(&d), &outcome);
                let _ = tx.send(Ok(d.text));
            }
            BrainEvent::Failed(f) => {
                write_ledger(&ledger, LaneKind::ClaudePlan, t0, None, &outcome);
                let _ = tx.send(Err(f));
            }
            _ => {}
        });
        let h = provider.start((self.redact)(prompt), sink)?;
        match rx.recv_timeout(timeout) {
            Ok(r) => r,
            Err(_) => {
                h.cancel();
                Err(Failure::NoAnswer)
            }
        }
    }

    /// True when there are messages the carry note does not cover yet.
    pub fn carry_behind(&self) -> bool {
        let mem = self.memory.lock().expect("memory lock");
        !carry::unsummarised(&self.files, mem.messages()).is_empty()
    }

    /// Rewrites the carry note from the old one and the messages since (one cheap Claude
    /// call). `Ok(false)` when there was nothing new or a rewrite is already running.
    pub fn rewrite_carry(&self, timeout: Duration) -> Result<bool, Failure> {
        if self.rewriting.swap(true, Ordering::SeqCst) {
            return Ok(false);
        }
        let r = self.rewrite_carry_inner(timeout);
        self.rewriting.store(false, Ordering::SeqCst);
        r
    }

    fn rewrite_carry_inner(&self, timeout: Duration) -> Result<bool, Failure> {
        let new: Vec<Message> = {
            let mem = self.memory.lock().expect("memory lock");
            carry::unsummarised(&self.files, mem.messages())
        };
        let Some(through) = new.iter().map(|m| m.t).max() else {
            return Ok(false);
        };
        let old = carry::load(&self.files);
        let prompt = carry::rewrite_prompt(&old, &new);
        let reply = self.task("carry-note", carry::INSTRUCTION, &prompt, timeout)?;
        let redact = self.redact.clone();
        let note = carry::clean(&reply, &move |s: &str| redact(s));
        if note.is_empty() {
            return Err(Failure::Api("the carry note came back empty".into()));
        }
        carry::save(&self.files, &note, through)
            .map_err(|e| Failure::Crashed(format!("could not write the carry note: {e}")))?;
        log::info!(
            "brain: carry note rewritten from {} messages ({} chars)",
            new.len(),
            note.chars().count()
        );
        Ok(true)
    }

    pub fn remembered(&self) -> usize {
        self.memory.lock().expect("memory lock").messages().len()
    }
}

/// Builds the turn's message.
pub fn compose(recent: &[Message], ask: &Ask, text: &str, removed: bool) -> String {
    let mut s = String::new();
    if !recent.is_empty() {
        s.push_str("Conversation so far, oldest first:\n");
        for m in recent {
            match m.who {
                Who::Owner => s.push_str("Owner: "),
                Who::Spirit => s.push_str("You: "),
            }
            s.push_str(m.text.trim());
            s.push('\n');
        }
        s.push('\n');
    }
    if !ask.local_time.trim().is_empty() {
        s.push_str(&format!("It is now {}.\n", ask.local_time.trim()));
    }
    s.push_str(match ask.origin {
        Origin::Voice => "The owner says (spoken, your answer will be read aloud):\n",
        Origin::Typed => "The owner types:\n",
    });
    s.push_str(text.trim());
    s.push('\n');
    if removed {
        s.push_str(
            "\n(Something in the owner's message looked like a key, token or password and was replaced before it reached you. Say once, briefly, that you removed it.)\n",
        );
    }
    s
}

fn failure_name(f: &Failure) -> &'static str {
    match f {
        Failure::NotInstalled(_) => "not_installed",
        Failure::NotSignedIn(_) => "not_signed_in",
        Failure::WrongSignIn(_) => "wrong_sign_in",
        Failure::Limit { .. } => "limit",
        Failure::NoAnswer => "no_answer",
        Failure::Crashed(_) => "crashed",
        Failure::Api(_) => "api_error",
        Failure::Cancelled { .. } => "cancelled",
    }
}

/// A failure for the log: never the partial answer's words.
pub fn failure_log(f: &Failure) -> String {
    match f {
        Failure::Cancelled { partial } => {
            format!("cancelled after {} chars", partial.chars().count())
        }
        Failure::Limit { resets_at, message } => {
            format!("limit ({message}), resets at {resets_at:?}")
        }
        other => format!("{other:?}"),
    }
}

fn write_ledger(path: &Path, lane: LaneKind, t: u64, d: Option<&TurnDone>, outcome: &str) {
    let mut line = serde_json::json!({ "t": t, "lane": lane.ledger_name(), "outcome": outcome });
    if let Some(d) = d {
        line["model"] = d.model.clone().into();
        line["tokens"] = serde_json::to_value(d.usage).unwrap_or_default();
        line["tokens_total"] = d.usage.total().into();
        line["list_price_usd"] = d.cost_usd.into();
        line["first_word_ms"] = d.first_word_ms.into();
        line["total_ms"] = d.total_ms.into();
        if let Some(l) = &d.limits {
            line["five_hour"] = l.five_hour.into();
            line["seven_day"] = l.seven_day.into();
            if let Some(r) = l.five_hour_resets_at {
                line["five_hour_resets"] = r.into();
            }
            if let Some(r) = l.seven_day_resets_at {
                line["seven_day_resets"] = r.into();
            }
        }
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prompt_has_history_time_and_the_question() {
        let recent = vec![
            Message {
                t: 1,
                who: Who::Owner,
                text: "what is 17 times 3".into(),
                origin: None,
                brain: None,
            },
            Message {
                t: 2,
                who: Who::Spirit,
                text: "51.".into(),
                origin: None,
                brain: None,
            },
        ];
        let ask = Ask {
            text: "and doubled?".into(),
            origin: Origin::Voice,
            now_ms: 3,
            local_time: "Saturday 5 December 2026, 13:20".into(),
        };
        let p = compose(&recent, &ask, &ask.text, false);
        assert!(p.starts_with("Conversation so far"));
        assert!(p.contains("Owner: what is 17 times 3\nYou: 51.\n"));
        assert!(p.contains("It is now Saturday 5 December 2026, 13:20."));
        assert!(p.trim_end().ends_with("and doubled?"));
        assert!(!p.contains("replaced"));
        let p = compose(&[], &ask, "my key is a key", true);
        assert!(!p.contains("Conversation so far"));
        assert!(p.contains("replaced before it reached you"));
    }

    #[test]
    fn the_default_persona_is_short_and_has_no_markdown() {
        assert!(DEFAULT_PERSONA.split_whitespace().count() < 260);
        assert!(!DEFAULT_PERSONA.contains('*') && !DEFAULT_PERSONA.contains('#'));
    }
}
