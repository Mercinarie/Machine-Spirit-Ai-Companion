//! Useful by itself (standalone plan, milestone 4), the shell's side: the `[assistant]`
//! settings, the PC status block given to the brain when a question needs it, the small
//! helper calls (the carry note's rewrite, working out a reminder's time), the chime,
//! "Forget everything", "Local only", and `reminders.json`.
//!
//! The core decides when (rules, timers, quiet spells); this carries it out. Nothing here
//! runs while gaming: the core takes no questions then and holds the carry note's rewrite
//! until he is back on the desktop.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ms_brain::claude::{ClaudeCli, ClaudeConfig};
use ms_brain::{Ask, Brain, Failure, Provider, Sink, TaskFactory, TurnHandle};
use serde::{Deserialize, Serialize};

use crate::core::{Core, Effect, Input};
use crate::reminders::{self, Reminders};
use crate::shell::{Msg, Shared};

/// `[assistant]` in `config.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AssistantSettings {
    /// Local only: nothing goes to Claude (no chat answers, no carry note rewrite, no
    /// working out of reminder times) until it is turned off. Timers, reminders, the time
    /// and the spoken controls still work. Also in the tray.
    pub local_only: bool,
    /// A short system chime when a timer or reminder fires (also during a game).
    pub chime: bool,
    /// Give the brain a PC status block (load, memory, disks, graphics card, uptime,
    /// network) when a question looks like it needs one.
    pub status_block: bool,
    /// Keep a carry note between restarts (`brain\carry-note.md`).
    pub carry_note: bool,
}

impl Default for AssistantSettings {
    fn default() -> Self {
        Self {
            local_only: false,
            chime: true,
            status_block: true,
            carry_note: true,
        }
    }
}

/// What he says to a question while Local only is on.
pub const LOCAL_ONLY_LINE: &str =
    "Local only is on, so I am not asking Claude. Timers, reminders and the time still work.";
/// The longest wait for the carry note's rewrite before a quit.
pub const QUIT_REWRITE_WAIT: Duration = Duration::from_secs(12);

/// The fixed instruction of the call that works out a reminder's time.
pub const WHEN_INSTRUCTION: &str = "\
You turn a spoken request for a reminder into a time. You are given the current local date and time and the owner's words.
Reply with exactly one line: the local date and time the reminder is for, as YYYY-MM-DD HH:MM, then a space, a vertical bar, a space, and what to remind them of in a few words, said to them (your, you).
Example: 2026-12-11 17:00 | call your mum
If the words give no time you can work out, reply NONE.
";

/// Words that suggest a question needs the PC status block.
const STATUS_WORDS: [&str; 52] = [
    "memory",
    "ram",
    "cpu",
    "processor",
    "disk",
    "disks",
    "drive",
    "drives",
    "storage",
    "space",
    "gpu",
    "graphics",
    "vram",
    "temperature",
    "temp",
    "temps",
    "hot",
    "fan",
    "fans",
    "uptime",
    "restart",
    "restarted",
    "reboot",
    "network",
    "internet",
    "online",
    "offline",
    "wifi",
    "connection",
    "connected",
    "running",
    "game",
    "gaming",
    "monitor",
    "monitors",
    "screen",
    "screens",
    "display",
    "status",
    "pc",
    "computer",
    "system",
    "slow",
    "lag",
    "load",
    "busy",
    "usage",
    "timer",
    "timers",
    "reminder",
    "reminders",
    "orca",
];

/// True when `text` looks like it is about the PC or the companion's own state.
pub fn wants_status(text: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .any(|w| STATUS_WORDS.contains(&w.as_str()))
}

/// The status block: the PC reading (about a quarter of a second), what the core knows of
/// itself, and the plug-ins' lines ("Orca: connected").
pub fn status_block(facts: &[String], plugins: &[String]) -> String {
    let pc = ms_pc::gather();
    log::info!("status block read in {} ms", pc.took_ms);
    let mut lines = pc.lines();
    lines.extend(facts.iter().cloned());
    lines.extend(plugins.iter().map(|p| format!("{p}.")));
    lines.join("\n")
}

/// The helper calls' provider: Claude Code as for chat, but on Haiku at low effort with the
/// task's own instruction as the whole system prompt.
pub fn task_factory(chat: ClaudeConfig) -> TaskFactory {
    Arc::new(move |instruction: &Path| {
        Arc::new(ClaudeCli::new(ClaudeConfig {
            model: "haiku".into(),
            effort: "low".into(),
            persona_file: instruction.to_owned(),
            first_word_timeout: Duration::from_secs(20),
            turn_timeout: Duration::from_secs(60),
            ..chat.clone()
        })) as Arc<dyn Provider>
    })
}

/// Starts a turn, with a status block when the question needs one. The block is read on
/// a thread of its own, so the driver never waits; cancelling before the turn has started
/// means it never starts. `fail` is called if the turn could not start.
pub fn ask(
    brain: &Arc<Brain>,
    ask: Ask,
    facts: Vec<String>,
    plugins: Vec<String>,
    settings: &AssistantSettings,
    sink: Sink,
    fail: Box<dyn FnOnce(Failure) + Send>,
) -> Result<TurnHandle, Failure> {
    if !settings.status_block || !wants_status(&ask.text) {
        return brain.ask(ask, sink);
    }
    // (cancelled, the running turn)
    let slot: Arc<Mutex<(bool, Option<TurnHandle>)>> = Arc::new(Mutex::new((false, None)));
    let (brain, slot2) = (brain.clone(), slot.clone());
    std::thread::Builder::new()
        .name("brain-status".into())
        .spawn(move || {
            let block = status_block(&facts, &plugins);
            let mut g = slot2.lock().expect("turn slot");
            if g.0 {
                return; // cancelled while the PC was being read
            }
            match brain.ask_with(ask, block, sink) {
                Ok(h) => g.1 = Some(h),
                Err(f) => {
                    drop(g);
                    log::warn!(
                        "brain: could not start a turn: {}",
                        ms_brain::failure_log(&f)
                    );
                    fail(f);
                }
            }
        })
        .map_err(|e| Failure::Crashed(format!("no thread for the status block: {e}")))?;
    Ok(TurnHandle::new(Box::new(move || {
        let mut g = slot.lock().expect("turn slot");
        g.0 = true;
        if let Some(h) = g.1.take() {
            h.cancel();
        }
    })))
}

/// Carries out the milestone 4 effects.
pub fn run(e: Effect, brain: Option<Arc<Brain>>, shared: &Arc<Shared>) {
    let settings = shared
        .settings
        .lock()
        .expect("settings lock")
        .assistant
        .clone();
    match e {
        Effect::Chime => {
            if settings.chime {
                ms_pc::chime();
            }
        }
        Effect::Note {
            said,
            answer,
            origin,
        } => {
            if let Some(b) = brain {
                b.note(&said, &answer, origin, crate::shell::wall_ms());
            }
        }
        Effect::Forget => forget(brain.as_deref(), &shared.home),
        Effect::RewriteCarry => {
            if settings.local_only || !settings.carry_note {
                return;
            }
            let Some(b) = brain else { return };
            std::thread::Builder::new()
                .name("carry-note".into())
                .spawn(move || match b.rewrite_carry(Duration::from_secs(60)) {
                    Ok(_) => {}
                    Err(f) => log::warn!(
                        "brain: carry note not rewritten (kept as it was): {}",
                        ms_brain::failure_log(&f)
                    ),
                })
                .map_err(|e| log::warn!("carry note: no thread: {e}"))
                .ok();
        }
        Effect::WorkOutWhen { turn, text } => {
            let tx = shared.tx.clone();
            let done = move |answer: Option<String>| {
                let _ = tx.send(Msg::Input(Input::WhenWorkedOut { turn, answer }));
            };
            let Some(b) = brain.filter(|_| !settings.local_only) else {
                done(None);
                return;
            };
            std::thread::Builder::new()
                .name("reminder-time".into())
                .spawn(move || {
                    let now = crate::shell::wall_ms();
                    let prompt = format!(
                        "It is now {}.\nThe owner's words: {}\n",
                        crate::brain_link::local_time_words(now),
                        text.trim()
                    );
                    match b.task(
                        "reminder-time",
                        WHEN_INSTRUCTION,
                        &prompt,
                        Duration::from_secs(30),
                    ) {
                        Ok(a) => done(Some(a)),
                        Err(f) => {
                            log::warn!("reminder time: {}", ms_brain::failure_log(&f));
                            done(None);
                        }
                    }
                })
                .map_err(|e| log::warn!("reminder time: no thread: {e}"))
                .ok();
        }
        _ => {}
    }
}

/// Before a clean quit: the carry note is brought up to date, waiting at most
/// [`QUIT_REWRITE_WAIT`] (only when there is something new and Claude may be used).
pub fn before_quit(brain: Option<Arc<Brain>>, shared: &Shared) {
    let s = shared
        .settings
        .lock()
        .expect("settings lock")
        .assistant
        .clone();
    let Some(b) = brain else { return };
    if s.local_only || !s.carry_note || !b.carry_behind() {
        return;
    }
    log::info!("brain: bringing the carry note up to date before quitting");
    if let Err(f) = b.rewrite_carry(QUIT_REWRITE_WAIT) {
        log::warn!(
            "brain: carry note not rewritten before quitting: {}",
            ms_brain::failure_log(&f)
        );
    }
}

/// "Forget everything": the conversation and the carry note, from memory and from disk,
/// whether or not the brain is open.
pub fn forget(brain: Option<&Brain>, home: &Path) {
    match brain {
        Some(b) => b.forget_all(),
        None => {
            let files = ms_brain::Files::new(crate::brain_link::brain_dir(home));
            let _ = std::fs::write(files.conversation(), "");
            ms_brain::carry::forget(&files);
            log::info!("brain: conversation and carry note forgotten (brain not open)");
        }
    }
}

/// At start: local time from Windows' own time zone rules, and the reminders saved before.
pub fn prepare_core(core: &mut Core, home: &Path) {
    core.set_local_offset(ms_pc::local_offset_ms);
    core.restore_reminders(reminders::load(&reminders::path(home)));
}

/// Saves the timers and reminders.
pub fn save_reminders(home: &Path, r: &Reminders) {
    if let Err(e) = reminders::save(&reminders::path(home), r) {
        log::error!("could not save reminders.json: {e}");
    }
}

/// The tray's "Local only" switch: flips and saves it; returns the new state.
pub fn toggle_local_only(shared: &Shared) -> bool {
    let mut s = shared.settings.lock().expect("settings lock");
    s.assistant.local_only = !s.assistant.local_only;
    // The router stops (or starts again) trying Claude at once.
    if let Some(l) = shared.lanes.get() {
        l.set_local_only(s.assistant.local_only);
    }
    if let Err(e) = s.save(&shared.home) {
        log::error!("could not save settings: {e}");
    }
    log::info!(
        "local only: {}",
        if s.assistant.local_only {
            "on (no Claude)"
        } else {
            "off"
        }
    );
    s.assistant.local_only
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_is_given_only_when_the_question_needs_it() {
        for q in [
            "How much memory is free?",
            "is my GPU hot",
            "what's using the CPU",
            "how much disk space is left on D",
            "am I connected to the internet",
            "how long has the PC been up since the restart",
            "is Orca running",
        ] {
            assert!(wants_status(q), "{q}");
        }
        for q in [
            "what is seventeen times three",
            "tell me a joke",
            "how do I make pancakes",
            "what's the capital of France",
        ] {
            assert!(!wants_status(q), "{q}");
        }
    }

    #[test]
    fn settings_read_and_write_as_an_assistant_table() {
        let s: AssistantSettings = toml::from_str("local_only = true\n").unwrap();
        assert!(s.local_only && s.chime && s.status_block && s.carry_note);
        let text = toml::to_string(&AssistantSettings::default()).unwrap();
        assert!(text.contains("local_only = false"), "{text}");
    }

    #[test]
    fn the_status_block_has_pc_facts_and_the_companion_s_own() {
        let b = status_block(
            &["Companion: on the desktop, no game running.".into()],
            &["Orca: connected".into()],
        );
        assert!(b.contains("Memory:"), "{b}");
        assert!(b.contains("Companion: on the desktop"));
        assert!(b.contains("Orca: connected."));
        // A redacted block keeps its facts: nothing in it looks like a secret.
        assert_eq!(crate::redact::redact(&b), b);
    }

    #[test]
    fn instructions_fit_the_reader() {
        assert!(WHEN_INSTRUCTION.contains("YYYY-MM-DD HH:MM"));
        let (w, what) =
            reminders::parse_when_answer("2026-12-11 17:00 | call your mum", reminders::utc)
                .unwrap();
        assert!(w > 0);
        assert_eq!(what, "call your mum");
    }
}
