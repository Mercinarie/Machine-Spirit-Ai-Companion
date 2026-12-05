//! Milestone 4 in the brain: the carry note's rewrite through a helper call with its own
//! fixed instruction, the carry note and the PC status block in a turn's prompt, the
//! companion's own exchanges noted, "Forget everything", and an untouched old persona
//! brought up to date. Against `ms-brain-fake`, as tests/claude.rs.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use ms_brain::claude::{ClaudeCli, ClaudeConfig};
use ms_brain::{Ask, Brain, BrainEvent, Files, Origin, Provider, TaskFactory, carry};
use serde_json::{Value, json};

struct Fake {
    dir: PathBuf,
}

impl Fake {
    fn new(tag: &str) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join("ms-brain-tests").join(format!(
            "m4-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("brain")).unwrap();
        std::fs::copy(env!("CARGO_BIN_EXE_ms-brain-fake"), dir.join("claude.exe")).unwrap();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        for f in std::fs::read_dir(fixtures).unwrap() {
            let f = f.unwrap();
            std::fs::copy(f.path(), dir.join(f.file_name())).unwrap();
        }
        std::fs::write(
            dir.join("fake-claude.json"),
            json!({ "stream_file": "answer.jsonl" }).to_string(),
        )
        .unwrap();
        Self { dir }
    }

    fn files(&self) -> Files {
        Files::new(self.dir.join("brain"))
    }

    fn config(&self, persona: &Path) -> ClaudeConfig {
        let f = self.files();
        f.prepare().unwrap();
        ClaudeConfig {
            exe: self.dir.join("claude.exe"),
            model: "haiku".into(),
            effort: "low".into(),
            config_dir: None,
            workspace: f.workspace(),
            persona_file: persona.to_owned(),
            first_word_timeout: Duration::from_secs(10),
            turn_timeout: Duration::from_secs(30),
        }
    }

    fn brain(&self, now: u64) -> Brain {
        let me = Fake {
            dir: self.dir.clone(),
        };
        let tasks: TaskFactory = Arc::new(move |file: &Path| {
            Arc::new(ClaudeCli::new(me.config(file))) as Arc<dyn Provider>
        });
        let redact: ms_brain::Redactor = Arc::new(|s: &str| s.replace("sk-SECRET", "a key"));
        Brain::open(
            self.files(),
            Arc::new(ClaudeCli::new(self.config(&self.files().persona()))),
            redact,
            now,
        )
        .with_tasks(tasks)
    }

    fn calls(&self) -> Vec<Value> {
        std::fs::read_to_string(self.dir.join("calls.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }
}

fn ask(brain: &Brain, text: &str, status: &str, t: u64) {
    let (tx, rx) = mpsc::channel();
    let _h = brain
        .ask_with(
            Ask {
                text: text.into(),
                origin: Origin::Typed,
                now_ms: t,
                local_time: String::new(),
            },
            status.into(),
            Box::new(move |e| {
                let _ = tx.send(e);
            }),
        )
        .unwrap();
    while let Ok(e) = rx.recv_timeout(Duration::from_secs(20)) {
        if matches!(e, BrainEvent::Done(_) | BrainEvent::Failed(_)) {
            break;
        }
    }
}

#[test]
fn the_carry_note_is_rewritten_by_a_helper_call_and_goes_into_later_turns() {
    let fake = Fake::new("carry");
    // Messages from a minute ago: older than any note that will be written.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
        - 60_000;
    let brain = fake.brain(now);
    ask(
        &brain,
        "I am building a companion, my key is sk-SECRET",
        "",
        now,
    );
    brain.note(
        "set a timer for 2 minutes",
        "Timer set for 2 minutes.",
        Origin::Voice,
        now + 5_000,
    );
    assert_eq!(brain.remembered(), 4);
    assert!(brain.carry_behind());

    assert!(brain.rewrite_carry(Duration::from_secs(20)).unwrap());
    // The fake answers with its recorded line, which becomes the note.
    assert_eq!(carry::load(brain.files()), "17 times 3 is 51.");
    assert!(!brain.carry_behind(), "the note covers every message");
    assert!(
        !brain.rewrite_carry(Duration::from_secs(20)).unwrap(),
        "nothing new"
    );

    let calls = fake.calls();
    assert_eq!(calls.len(), 2);
    let rewrite = &calls[1];
    let args: Vec<&str> = rewrite["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap())
        .collect();
    let sp = args
        .iter()
        .position(|a| *a == "--system-prompt-file")
        .unwrap();
    assert!(args[sp + 1].ends_with("carry-note.md"), "{args:?}");
    assert!(args.contains(&"--tools") && args.contains(&"--safe-mode"));
    let instruction = std::fs::read_to_string(brain.files().tasks().join("carry-note.md")).unwrap();
    assert_eq!(instruction, carry::INSTRUCTION);
    let p = rewrite["prompt"].as_str().unwrap();
    assert!(p.contains("Current note:\n(none yet)"), "{p}");
    assert!(p.contains("Owner: set a timer for 2 minutes"));
    assert!(!p.contains("sk-SECRET"), "a secret was sent: {p}");

    // The next turn gets the note, then the status block, then the conversation.
    ask(
        &brain,
        "how much memory is free",
        "Memory: 18.2 GB of 61.6 GB in use (30%).",
        now + 50_000,
    );
    let calls = fake.calls();
    let p = calls[2]["prompt"].as_str().unwrap();
    let (n, s, c) = (
        p.find("Your carry note").unwrap(),
        p.find("PC status, read just now").unwrap(),
        p.find("Conversation so far").unwrap(),
    );
    assert!(n < s && s < c, "{p}");
    assert!(p.contains("17 times 3 is 51.") && p.contains("18.2 GB of 61.6 GB"));
    let ledger = std::fs::read_to_string(brain.files().ledger()).unwrap();
    assert!(ledger.contains("task-carry-note"));

    // Forget everything.
    carry::save(brain.files(), "second", 0).unwrap();
    brain.forget_all();
    assert_eq!(brain.remembered(), 0);
    assert!(!brain.files().carry_note().exists() && !brain.files().carry_prev().exists());
}

#[test]
fn an_untouched_old_persona_is_brought_up_to_date_and_an_edited_one_is_kept() {
    let fake = Fake::new("persona");
    let f = fake.files();
    std::fs::write(
        f.persona(),
        ms_brain::OLD_DEFAULT_PERSONAS[0].replace('\n', "\r\n"),
    )
    .unwrap();
    f.prepare().unwrap();
    let p = std::fs::read_to_string(f.persona()).unwrap();
    assert_eq!(p, ms_brain::DEFAULT_PERSONA);
    assert!(!p.contains("You have none yet"));
    std::fs::write(f.persona(), "My own persona.").unwrap();
    f.prepare().unwrap();
    assert_eq!(
        std::fs::read_to_string(f.persona()).unwrap(),
        "My own persona."
    );
}

#[test]
fn a_helper_call_without_a_helper_lane_fails_cleanly() {
    let fake = Fake::new("nolane");
    let brain = Brain::open(
        fake.files(),
        Arc::new(ClaudeCli::new(fake.config(&fake.files().persona()))),
        Arc::new(|s: &str| s.to_owned()),
        0,
    );
    assert!(brain.task("x", "y", "z", Duration::from_secs(1)).is_err());
}
