//! The plan lane and the brain against `ms-brain-fake`, a stand-in `claude.exe` that plays
//! output recorded on the test PC (tests/fixtures).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use ms_brain::claude::{ClaudeCli, ClaudeConfig};
use ms_brain::{Ask, Brain, BrainEvent, Failure, Files, Origin, Provider, Who};
use serde_json::{Value, json};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

/// A stray key in the companion's own environment must never reach the child.
fn poison_env() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: set once, before any child is started by these tests.
        unsafe {
            std::env::set_var("ANTHROPIC_API_KEY", "sk-ant-test-0000000000000000");
            std::env::set_var("CLAUDECODE", "1");
            std::env::set_var("ORCA_ENVIRONMENT", "test");
        }
    });
}

struct Fake {
    dir: PathBuf,
}

impl Fake {
    fn new(tag: &str, cfg: Value) -> Self {
        poison_env();
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join("ms-brain-tests").join(format!(
            "{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("brain")).unwrap();
        std::fs::copy(env!("CARGO_BIN_EXE_ms-brain-fake"), dir.join("claude.exe")).unwrap();
        for f in std::fs::read_dir(fixtures()).unwrap() {
            let f = f.unwrap();
            std::fs::copy(f.path(), dir.join(f.file_name())).unwrap();
        }
        std::fs::write(dir.join("fake-claude.json"), cfg.to_string()).unwrap();
        Self { dir }
    }

    fn files(&self) -> Files {
        Files::new(self.dir.join("brain"))
    }

    fn config(&self) -> ClaudeConfig {
        let f = self.files();
        f.prepare().unwrap();
        ClaudeConfig {
            exe: self.dir.join("claude.exe"),
            model: "haiku".into(),
            effort: "low".into(),
            config_dir: Some(self.dir.join("profile")),
            workspace: f.workspace(),
            persona_file: f.persona(),
            first_word_timeout: Duration::from_secs(10),
            turn_timeout: Duration::from_secs(30),
        }
    }

    fn calls(&self) -> Vec<Value> {
        std::fs::read_to_string(self.dir.join("calls.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }
}

fn start(p: &dyn Provider, prompt: &str) -> (ms_brain::TurnHandle, Receiver<BrainEvent>) {
    let (tx, rx) = mpsc::channel();
    let h = p
        .start(
            prompt.into(),
            Box::new(move |e| {
                let _ = tx.send(e);
            }),
        )
        .expect("started");
    (h, rx)
}

/// All events up to and including the turn's end.
fn collect(rx: &Receiver<BrainEvent>) -> Vec<BrainEvent> {
    let mut out = Vec::new();
    while let Ok(e) = rx.recv_timeout(Duration::from_secs(20)) {
        let end = matches!(e, BrainEvent::Done(_) | BrainEvent::Failed(_));
        out.push(e);
        if end {
            break;
        }
    }
    out
}

#[test]
fn streams_a_recorded_answer_with_a_scrubbed_environment() {
    let fake = Fake::new(
        "answer",
        json!({ "stream_file": "answer.jsonl", "line_delay_ms": 5 }),
    );
    let cli = ClaudeCli::new(fake.config());
    let (_h, rx) = start(&cli, "What is seventeen times three?");
    let ev = collect(&rx);
    assert_eq!(
        ev[0],
        BrainEvent::Started {
            model: "claude-haiku-5-5".into()
        }
    );
    let deltas: Vec<&str> = ev
        .iter()
        .filter_map(|e| match e {
            BrainEvent::Delta(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(deltas, ["17 times 3 is ", "51."]);
    let Some(BrainEvent::Done(d)) = ev.last() else {
        panic!("{ev:?}")
    };
    assert_eq!(d.text, "17 times 3 is 51.");
    assert_eq!(d.usage.cache_write, 687);
    assert!(d.limits.as_ref().is_some_and(|l| l.status == "allowed"));

    let calls = fake.calls();
    assert_eq!(calls.len(), 1);
    let c = &calls[0];
    assert_eq!(c["prompt"], "What is seventeen times three?");
    assert_eq!(
        c["leaked_env"],
        json!([]),
        "sign-in and Orca variables reached the child"
    );
    assert_eq!(
        c["config_dir"],
        fake.dir.join("profile").display().to_string()
    );
    let cwd = PathBuf::from(c["cwd"].as_str().unwrap());
    assert!(cwd.ends_with("workspace"), "{cwd:?}");
    let args: Vec<&str> = c["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap())
        .collect();
    assert!(args.contains(&"--safe-mode") && args.contains(&"--no-session-persistence"));
    assert!(!args.contains(&"--bare"));
}

#[test]
fn a_run_signed_in_with_a_key_is_stopped_before_any_text() {
    let fake = Fake::new("apikey", json!({ "stream_file": "api-key.jsonl" }));
    let cli = ClaudeCli::new(fake.config());
    let (_h, rx) = start(&cli, "hi there");
    let ev = collect(&rx);
    assert_eq!(
        ev,
        [BrainEvent::Failed(Failure::WrongSignIn(
            "ANTHROPIC_API_KEY".into()
        ))]
    );
    // Nothing else arrives afterwards.
    assert!(rx.recv_timeout(Duration::from_millis(500)).is_err());
}

#[test]
fn a_usage_limit_says_when_it_resets() {
    let fake = Fake::new("limit", json!({ "stream_file": "limit.jsonl", "exit": 1 }));
    let ev = collect(&start(&ClaudeCli::new(fake.config()), "hi there").1);
    let Some(BrainEvent::Failed(Failure::Limit { resets_at, message })) = ev.last() else {
        panic!("{ev:?}")
    };
    assert_eq!(*resets_at, Some(1_796_623_200));
    assert!(message.contains("weekly limit"));
}

#[test]
fn no_login_is_reported_as_such() {
    let fake = Fake::new(
        "nologin",
        json!({ "stream_file": "not-signed-in.jsonl", "exit": 1 }),
    );
    let ev = collect(&start(&ClaudeCli::new(fake.config()), "hi there").1);
    assert!(
        matches!(ev.last(), Some(BrainEvent::Failed(Failure::NotSignedIn(m))) if m.contains("Not logged in")),
        "{ev:?}"
    );
}

#[test]
fn cancel_kills_the_run_at_once() {
    let fake = Fake::new(
        "cancel",
        json!({ "stream_file": "answer.jsonl", "hang_after_lines": 5 }),
    );
    let cli = ClaudeCli::new(fake.config());
    let (h, rx) = start(&cli, "hi there");
    // Wait for the first word, then barge in.
    loop {
        match rx.recv_timeout(Duration::from_secs(10)).expect("events") {
            BrainEvent::Delta(_) => break,
            BrainEvent::Done(_) | BrainEvent::Failed(_) => panic!("ended early"),
            _ => {}
        }
    }
    let t = Instant::now();
    h.cancel();
    let ev = collect(&rx);
    assert!(
        t.elapsed() < Duration::from_secs(3),
        "cancel took {:?}",
        t.elapsed()
    );
    assert!(
        matches!(ev.last(), Some(BrainEvent::Failed(Failure::Cancelled { partial })) if partial == "17 times 3 is "),
        "{ev:?}"
    );
}

#[test]
fn no_first_word_in_time_ends_the_turn() {
    let fake = Fake::new(
        "slow",
        json!({ "stream_file": "answer.jsonl", "first_delay_ms": 20000 }),
    );
    let mut cfg = fake.config();
    cfg.first_word_timeout = Duration::from_millis(400);
    let t = Instant::now();
    let ev = collect(&start(&ClaudeCli::new(cfg), "hi there").1);
    assert_eq!(ev.last(), Some(&BrainEvent::Failed(Failure::NoAnswer)));
    assert!(t.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_run_that_dies_without_an_answer_is_a_crash() {
    let fake = Fake::new(
        "crash",
        json!({ "stream_file": "none.jsonl", "exit": 3, "stderr": "boom" }),
    );
    let ev = collect(&start(&ClaudeCli::new(fake.config()), "hi there").1);
    assert!(
        matches!(ev.last(), Some(BrainEvent::Failed(Failure::Crashed(m))) if m.contains("exit 3")),
        "{ev:?}"
    );
}

#[test]
fn a_missing_program_fails_to_start() {
    let fake = Fake::new("missing", json!({}));
    let mut cfg = fake.config();
    cfg.exe = fake.dir.join("nope.exe");
    let r = ClaudeCli::new(cfg).start("x".into(), Box::new(|_| {}));
    assert!(matches!(r, Err(Failure::NotInstalled(_))));
}

#[test]
fn the_brain_remembers_redacts_and_survives_a_restart() {
    let fake = Fake::new("brain", json!({ "stream_file": "answer.jsonl" }));
    let redact: ms_brain::Redactor = Arc::new(|s: &str| s.replace("sk-SECRET", "a key"));
    let now = 1_800_000_000_000u64;
    let ask = |brain: &Brain, text: &str, t: u64| {
        let (tx, rx) = mpsc::channel();
        let _h = brain
            .ask(
                Ask {
                    text: text.into(),
                    origin: Origin::Voice,
                    now_ms: t,
                    local_time: "Saturday 5 December 2026, 13:20".into(),
                },
                Box::new(move |e| {
                    let _ = tx.send(e);
                }),
            )
            .unwrap();
        collect(&rx)
    };
    {
        let brain = Brain::open(
            fake.files(),
            Arc::new(ClaudeCli::new(fake.config())),
            redact.clone(),
            now,
        );
        let ev = ask(
            &brain,
            "what is seventeen times three, my key is sk-SECRET",
            now,
        );
        assert!(matches!(ev.last(), Some(BrainEvent::Done(_))));
        assert_eq!(brain.remembered(), 2);
    }
    // A restart: the follow-up carries the first exchange.
    let brain = Brain::open(
        fake.files(),
        Arc::new(ClaudeCli::new(fake.config())),
        redact,
        now + 60_000,
    );
    ask(&brain, "and doubled?", now + 60_000);
    let calls = fake.calls();
    assert_eq!(calls.len(), 2);
    let first = calls[0]["prompt"].as_str().unwrap();
    assert!(!first.contains("sk-SECRET"), "a secret was sent: {first}");
    assert!(first.contains("my key is a key") && first.contains("replaced before it reached you"));
    let second = calls[1]["prompt"].as_str().unwrap();
    assert!(
        second.contains(
            "Owner: what is seventeen times three, my key is a key\nYou: 17 times 3 is 51.\n"
        ),
        "{second}"
    );
    assert!(second.contains("It is now Saturday 5 December 2026, 13:20."));
    assert!(second.trim_end().ends_with("and doubled?"));

    let file = std::fs::read_to_string(fake.files().conversation()).unwrap();
    assert!(!file.contains("sk-SECRET"));
    let lines: Vec<ms_brain::Message> = file
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[1].who, Who::Spirit);
    assert_eq!(lines[1].brain.as_deref(), Some("claude-haiku-5-5"));
    let ledger = std::fs::read_to_string(fake.files().ledger()).unwrap();
    assert_eq!(ledger.lines().count(), 2);
    assert!(ledger.contains("\"outcome\":\"done\"") && ledger.contains("\"tokens_total\":701"));
    assert!(
        std::fs::read_to_string(fake.files().persona())
            .unwrap()
            .contains("tech-priest")
    );
}
