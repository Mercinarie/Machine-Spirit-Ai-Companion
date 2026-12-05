//! The local lane against `ms-brain-fake-llama`, a stand-in `llama-server.exe` that loads
//! for a moment and streams a fixed answer the way the real one does.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use ms_brain::local::{LocalConfig, LocalModel};
use ms_brain::router::{Lane, LaneKind, Router, RouterConfig};
use ms_brain::{BrainEvent, Failure, Provider};
use serde_json::{Value, json};

struct Fake {
    dir: PathBuf,
}

impl Fake {
    fn new(tag: &str, cfg: Value) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join("ms-brain-tests").join(format!(
            "local-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("brain")).unwrap();
        std::fs::copy(
            env!("CARGO_BIN_EXE_ms-brain-fake-llama"),
            dir.join("llama-server.exe"),
        )
        .unwrap();
        std::fs::write(dir.join("model.gguf"), b"GGUF").unwrap();
        std::fs::write(dir.join("brain/persona.md"), "You are a test persona.").unwrap();
        std::fs::write(dir.join("fake-llama.json"), cfg.to_string()).unwrap();
        Self { dir }
    }

    fn config(&self) -> LocalConfig {
        LocalConfig {
            server_exe: self.dir.join("llama-server.exe"),
            model: self.dir.join("model.gguf"),
            persona_file: self.dir.join("brain/persona.md"),
            work_dir: self.dir.join("brain"),
            gpu_layers: "all".into(),
            context: 8192,
            max_tokens: 400,
            idle: Duration::from_secs(180),
            load_timeout: Duration::from_secs(10),
            first_word_timeout: Duration::from_secs(5),
            turn_timeout: Duration::from_secs(20),
            below_normal: true,
        }
    }

    fn lines(&self, file: &str) -> Vec<Value> {
        std::fs::read_to_string(self.dir.join(file))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn start(p: &dyn Provider) -> (Receiver<BrainEvent>, ms_brain::TurnHandle) {
    let (tx, rx) = mpsc::channel();
    let h = p
        .start(
            "Owner: what is 17 times 3".into(),
            Box::new(move |e| {
                let _ = tx.send(e);
            }),
        )
        .expect("start");
    (rx, h)
}

fn until_end(rx: &Receiver<BrainEvent>) -> Vec<BrainEvent> {
    let mut out = Vec::new();
    loop {
        let e = rx
            .recv_timeout(Duration::from_secs(15))
            .expect("the turn ended");
        let end = matches!(e, BrainEvent::Done(_) | BrainEvent::Failed(_));
        out.push(e);
        if end {
            return out;
        }
    }
}

/// The process is gone: Windows has freed whatever it held.
fn gone(pid: u32) -> bool {
    let out = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
        .unwrap();
    !String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
}

#[test]
fn it_loads_only_when_a_turn_falls_to_it_and_streams_the_answer() {
    let f = Fake::new(
        "answer",
        json!({ "load_ms": 300, "words": ["Fifty", "-one."] }),
    );
    let m = LocalModel::new(f.config());
    m.allow(true);
    assert!(m.available().is_ok());
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        f.lines("started.jsonl").is_empty(),
        "nothing loads just in case"
    );
    assert!(!m.loaded());
    let (rx, _h) = start(&m);
    let evs = until_end(&rx);
    let text: String = evs
        .iter()
        .filter_map(|e| match e {
            BrainEvent::Delta(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "Fifty-one.", "{evs:?}");
    let Some(BrainEvent::Done(d)) = evs.last() else {
        panic!("{evs:?}")
    };
    assert_eq!(d.model, "Local (model)");
    assert_eq!((d.usage.input, d.usage.output), (25, 2));
    assert_eq!(d.cost_usd, 0.0);
    // How it was started: here only, with a key from a file that is gone now, below
    // normal priority.
    let started = f.lines("started.jsonl");
    assert_eq!(started.len(), 1);
    assert_eq!(started[0]["host"], "127.0.0.1");
    assert_eq!(started[0]["has_key"], true);
    assert_eq!(
        started[0]["priority"], 0x4000,
        "BELOW_NORMAL_PRIORITY_CLASS"
    );
    assert!(!f.dir.join("brain/local-server.key").exists());
    // What was asked: the persona as the system message, the prompt, no thinking.
    let call = &f.lines("calls.jsonl")[0];
    assert_eq!(call["messages"][0]["content"], "You are a test persona.");
    assert_eq!(call["messages"][1]["content"], "Owner: what is 17 times 3");
    assert_eq!(call["stream"], true);
    assert_eq!(call["chat_template_kwargs"]["enable_thinking"], false);
    // It stays loaded for the next turn, which does not start it again.
    assert!(m.loaded());
    let (rx, _h) = start(&m);
    assert!(matches!(until_end(&rx).last(), Some(BrainEvent::Done(_))));
    assert_eq!(f.lines("started.jsonl").len(), 1);
}

#[test]
fn going_away_kills_it_at_once_and_it_cannot_come_back_until_allowed() {
    let f = Fake::new("away", json!({}));
    let m = LocalModel::new(f.config());
    m.allow(true);
    let (rx, _h) = start(&m);
    until_end(&rx);
    let pid = m.server_pid().expect("loaded");
    let t = Instant::now();
    m.allow(false); // what the core's go_away does
    let took = t.elapsed();
    assert!(
        gone(pid),
        "the server process is gone when allow(false) returns"
    );
    assert!(took < Duration::from_secs(3), "took {took:?}");
    assert!(!m.loaded());
    // Forbidden: no turn can load it, and the router skips it.
    assert!(m.available().is_err());
    assert!(m.start("x".into(), Box::new(|_| {})).is_err());
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(f.lines("started.jsonl").len(), 1);
    m.allow(true);
    let (rx, _h) = start(&m);
    assert!(matches!(until_end(&rx).last(), Some(BrainEvent::Done(_))));
    assert_eq!(f.lines("started.jsonl").len(), 2);
}

#[test]
fn going_away_while_it_loads_stops_the_load() {
    let f = Fake::new("loading", json!({ "load_ms": 5000 }));
    let m = LocalModel::new(f.config());
    m.allow(true);
    let (rx, _h) = start(&m);
    let t = Instant::now();
    while m.server_pid().is_none() && t.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let pid = m.server_pid().expect("loading");
    m.allow(false);
    assert!(gone(pid));
    let evs = until_end(&rx);
    assert!(
        matches!(evs.last(), Some(BrainEvent::Failed(Failure::Crashed(_)))),
        "{evs:?}"
    );
    assert!(!m.loaded());
}

#[test]
fn it_is_unloaded_after_the_idle_time() {
    let f = Fake::new("idle", json!({}));
    let mut cfg = f.config();
    cfg.idle = Duration::from_millis(400);
    let m = LocalModel::new(cfg);
    m.allow(true);
    let (rx, _h) = start(&m);
    until_end(&rx);
    let pid = m.server_pid().expect("loaded");
    let t = Instant::now();
    while m.loaded() && t.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!m.loaded(), "unloaded after idling");
    assert!(gone(pid));
}

#[test]
fn cancel_ends_the_turn_and_keeps_what_was_said() {
    let f = Fake::new(
        "cancel",
        json!({ "words": ["Seventeen ", "times ", "three"], "hang_after": 2 }),
    );
    let m = LocalModel::new(f.config());
    m.allow(true);
    let (rx, h) = start(&m);
    let mut said = String::new();
    while said != "Seventeen times " {
        if let BrainEvent::Delta(t) = rx.recv_timeout(Duration::from_secs(10)).unwrap() {
            said.push_str(&t);
        }
    }
    h.cancel();
    let evs = until_end(&rx);
    assert_eq!(
        evs.last(),
        Some(&BrainEvent::Failed(Failure::Cancelled {
            partial: "Seventeen times ".into()
        }))
    );
    assert!(
        m.loaded(),
        "a cancelled turn leaves the model loaded for the idle time"
    );
}

#[test]
fn a_server_that_dies_while_loading_is_a_failure_not_a_hang() {
    let f = Fake::new("dies", json!({ "exit_after_ms": 100 }));
    let m = LocalModel::new(f.config());
    m.allow(true);
    let (rx, _h) = start(&m);
    let evs = until_end(&rx);
    assert!(
        matches!(evs.last(), Some(BrainEvent::Failed(Failure::Crashed(m))) if m.contains("ended while loading")),
        "{evs:?}"
    );
}

#[test]
fn a_missing_model_is_not_available_and_the_router_skips_it() {
    let f = Fake::new("missing", json!({}));
    let mut cfg = f.config();
    cfg.model = f.dir.join("nothing.gguf");
    let m = Arc::new(LocalModel::new(cfg));
    m.allow(true);
    assert!(m.available().unwrap_err().contains("no local model"));
    let router = Router::new(
        vec![Lane {
            kind: LaneKind::Local,
            provider: m.clone(),
        }],
        RouterConfig::default(),
        Arc::new(|| 0),
    );
    assert!(router.status().next.is_none());
    assert!(router.start("x".into(), Box::new(|_| {})).is_err());
}

#[test]
fn the_router_falls_from_a_broken_claude_to_the_local_model() {
    // Claude: the fake claude.exe is not here, so starting it fails (as with no install).
    let f = Fake::new("router", json!({}));
    let claude = ms_brain::claude::ClaudeCli::new(ms_brain::claude::ClaudeConfig {
        exe: f.dir.join("no-claude.exe"),
        model: "haiku".into(),
        effort: "low".into(),
        config_dir: None,
        workspace: f.dir.join("brain/workspace"),
        persona_file: f.dir.join("brain/persona.md"),
        first_word_timeout: Duration::from_secs(5),
        turn_timeout: Duration::from_secs(10),
    });
    let m = Arc::new(LocalModel::new(f.config()));
    m.allow(true);
    let router = Router::new(
        vec![
            Lane {
                kind: LaneKind::ClaudePlan,
                provider: Arc::new(claude),
            },
            Lane {
                kind: LaneKind::Local,
                provider: m.clone(),
            },
        ],
        RouterConfig::default(),
        Arc::new(|| 1_796_400_000_000),
    );
    let (rx, _h) = start(&router);
    let evs = until_end(&rx);
    assert!(matches!(evs.last(), Some(BrainEvent::Done(d)) if d.model == "Local (model)"));
    assert!(evs.iter().any(|e| matches!(e, BrainEvent::Notice(_))));
}
