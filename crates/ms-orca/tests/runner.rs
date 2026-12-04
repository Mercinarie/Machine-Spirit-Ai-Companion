//! The runner, watcher and sender against `ms-orca-fake`, a stand-in `orca.exe` (Orca
//! itself is never closed for these tests: workers run inside it).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use ms_orca::{OrcaConfig, OrcaError, Runner, SendKind, Sender, Watcher};
use serde_json::{Value, json};

const T0: u64 = 1_800_000_000_000;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

/// A folder with its own copy of the fake exe and a `fake-orca.json`.
struct Fake {
    dir: PathBuf,
}

impl Fake {
    fn new(tag: &str) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir()
            .join("ms-orca-tests")
            .join(format!("{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(env!("CARGO_BIN_EXE_ms-orca-fake"), dir.join("orca.exe")).unwrap();
        for f in std::fs::read_dir(fixtures()).unwrap() {
            let f = f.unwrap();
            std::fs::copy(f.path(), dir.join(f.file_name())).unwrap();
        }
        Self { dir }
    }

    fn rules(&self, rules: Value) -> &Self {
        let config = json!({ "rules": rules, "default": { "stdout": "", "stderr": "fake: no rule", "exit": 9 } });
        std::fs::write(self.dir.join("fake-orca.json"), config.to_string()).unwrap();
        self
    }

    fn config(&self) -> OrcaConfig {
        OrcaConfig { exe: self.dir.join("orca.exe"), timeout: Duration::from_secs(5), ..Default::default() }
    }

    fn runner(&self) -> Runner {
        Runner::new(self.config())
    }

    fn calls(&self) -> Vec<Value> {
        std::fs::read_to_string(self.dir.join("calls.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn call_args(&self) -> Vec<Vec<String>> {
        self.calls()
            .iter()
            .map(|c| c["args"].as_array().unwrap().iter().map(|a| a.as_str().unwrap().to_owned()).collect())
            .collect()
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn file_rule(prefix: &[&str], file: &str) -> Value {
    json!({ "args_prefix": prefix, "stdout_file": file, "exit": 0 })
}

fn polls(items: &str, work: &str) -> Value {
    json!([
        file_rule(&["bot", "item", "list"], items),
        file_rule(&["bot", "work", "list"], work),
        file_rule(&["status"], "status-reachable.json"),
    ])
}

#[test]
fn watcher_polls_with_exactly_the_planned_calls() {
    let fake = Fake::new("calls");
    fake.rules(polls("items-base.json", "work-base.json"));
    let mut w = Watcher::new(fake.runner(), None);
    assert!(w.poll(T0).unwrap().is_empty(), "first run only records");
    assert_eq!(
        fake.call_args(),
        vec![
            vec!["bot", "item", "list", "--bot", "Machine Spirit", "--all", "--limit", "50", "--json"],
            vec!["bot", "work", "list", "--bot", "Machine Spirit", "--json"],
        ]
    );
    // Nothing changed: nothing said.
    assert!(w.poll(T0 + 15_000).unwrap().is_empty());
    // Changes: announced.
    fake.rules(polls("items-later.json", "work-later.json"));
    let updates = w.poll_updates(T0 + 30_000).unwrap();
    assert_eq!(updates.len(), 6);
    assert_eq!(w.next_interval(), Duration::from_secs(15));
}

#[test]
fn orca_unreachable_means_quiet_and_a_60_s_interval() {
    let fake = Fake::new("unreachable");
    fake.rules(polls("items-base.json", "work-base.json"));
    let mut w = Watcher::new(fake.runner(), None);
    w.poll(T0).unwrap();
    let before = w.snapshot().cloned();

    // Orca closes: calls fail and status says not reachable.
    fake.rules(json!([
        { "args_prefix": ["bot"], "stdout": "", "stderr": "cannot connect to Orca", "exit": 1 },
        file_rule(&["status"], "status-unreachable.json"),
    ]));
    assert!(matches!(w.poll(T0 + 15_000), Err(OrcaError::Unreachable)));
    assert!(w.is_unreachable());
    assert_eq!(w.next_interval(), Duration::from_secs(60));
    assert_eq!(w.snapshot().cloned(), before, "the snapshot is kept");
    // It never tries to open Orca.
    assert!(fake.call_args().iter().all(|a| a[0] != "open"));

    // Orca is back with changes: compared with the snapshot from before.
    fake.rules(polls("items-later.json", "work-later.json"));
    let got = w.poll(T0 + 75_000).unwrap();
    assert!(!got.is_empty());
    assert!(!w.is_unreachable());
    assert_eq!(w.next_interval(), Duration::from_secs(15));
}

#[test]
fn a_failed_call_while_orca_is_reachable_is_an_error_not_unreachable() {
    let fake = Fake::new("refused");
    fake.rules(json!([
        { "args_prefix": ["bot"], "stdout_file": "error-no-bot.json", "exit": 1 },
        file_rule(&["status"], "status-reachable.json"),
    ]));
    let mut w = Watcher::new(fake.runner(), None);
    match w.poll(T0) {
        Err(OrcaError::Refused { code, .. }) => assert_eq!(code, "invalid_argument"),
        other => panic!("{other:?}"),
    }
    assert_eq!(w.next_interval(), Duration::from_secs(15));
}

#[test]
fn missing_exe_is_not_found_and_counts_as_unreachable() {
    let r = Runner::new(OrcaConfig { exe: "C:/nowhere/orca.exe".into(), ..Default::default() });
    assert!(matches!(r.run_json(&["status", "--json"]), Err(OrcaError::NotFound(_))));
    assert!(!r.reachable());
    let mut w = Watcher::new(r, None);
    assert!(matches!(w.poll(T0), Err(OrcaError::Unreachable)));
}

#[test]
fn a_hung_call_is_killed_at_the_timeout() {
    let fake = Fake::new("timeout");
    fake.rules(json!([{ "args_prefix": ["status"], "stdout_file": "status-reachable.json", "exit": 0, "sleep_ms": 10000 }]));
    let r = Runner::new(OrcaConfig { timeout: Duration::from_millis(400), ..fake.config() });
    let t = Instant::now();
    assert!(matches!(r.run_json(&["status", "--json"]), Err(OrcaError::Timeout)));
    assert!(t.elapsed() < Duration::from_secs(3), "took {:?}", t.elapsed());
}

#[test]
fn sender_finds_the_home_chat_and_sends_one_marked_argument() {
    let fake = Fake::new("send");
    fake.rules(json!([
        file_rule(&["bot", "chats"], "chats.json"),
        file_rule(&["agent", "send"], "send-accepted.json"),
    ]));
    let s = Sender::new(fake.runner());
    let r = s.send_heard("run the tests \"again\" && del *").unwrap();
    assert_eq!(r.request_id.as_deref(), Some("00000000-0000-4000-8000-00000000beef"));
    assert_eq!(r.status.as_deref(), Some("accepted"));
    assert_eq!(r.chat_id, "00000000-0000-4000-8000-00000000c0de");
    let r = s.send_heard("yes delete them").unwrap();
    assert_eq!(r.chat_id, "00000000-0000-4000-8000-00000000c0de");
    let calls = fake.call_args();
    assert_eq!(calls[0], ["bot", "chats", "--bot", "Machine Spirit", "--json"]);
    assert_eq!(
        calls[1],
        ["agent", "send", "orca_session_id:00000000-0000-4000-8000-00000000c0de", "[voice] run the tests \"again\" && del *", "--json"]
    );
    // The Home Chat is looked up again before every send.
    assert_eq!(calls[2][1], "chats");
    assert_eq!(calls[3][3], "[voice] yes delete them");
    assert_eq!(calls.len(), 4);
}

#[test]
fn a_refused_send_with_a_request_id_is_replayed_once_with_retry_request() {
    let fake = Fake::new("retry");
    fake.rules(json!([
        file_rule(&["bot", "chats"], "chats.json"),
        { "args_prefix": ["agent", "send", "orca_session_id:00000000-0000-4000-8000-00000000c0de", "[voice] hello there", "--retry-request"],
          "stdout": r#"{"id":"r","ok":true,"result":{"requestId":"req-9","accepted":true}}"#, "exit": 0 },
        { "args_prefix": ["agent", "send"],
          "stdout": r#"{"id":"r","ok":false,"error":{"code":"unavailable","message":"host busy","requestId":"req-9"}}"#, "exit": 1 },
    ]));
    let r = Sender::new(fake.runner()).send_heard("hello there").unwrap();
    assert_eq!(r.request_id.as_deref(), Some("req-9"));
    let sends: Vec<_> = fake.call_args().into_iter().filter(|a| a[0] == "agent").collect();
    assert_eq!(sends.len(), 2);
    assert_eq!(&sends[1][4..], ["--retry-request", "req-9", "--json"]);
}

#[test]
fn a_lost_answer_is_not_resent() {
    let fake = Fake::new("lost");
    fake.rules(json!([
        file_rule(&["bot", "chats"], "chats.json"),
        { "args_prefix": ["agent", "send"], "stdout": "", "exit": 0, "sleep_ms": 10000 },
    ]));
    let s = Sender::new(Runner::new(OrcaConfig { timeout: Duration::from_millis(1500), ..fake.config() }));
    assert!(matches!(s.send(SendKind::Voice, "hello"), Err(OrcaError::SendUncertain(_))));
    let sends = fake.call_args().into_iter().filter(|a| a[0] == "agent").count();
    assert_eq!(sends, 1);
}

#[test]
fn no_home_chat_and_empty_text_send_nothing() {
    let fake = Fake::new("nohome");
    fake.rules(json!([
        { "args_prefix": ["bot", "chats"], "stdout": r#"{"id":"x","ok":true,"result":{"bot":"Machine Spirit","chats":[]}}"#, "exit": 0 },
    ]));
    let s = Sender::new(fake.runner());
    assert!(matches!(s.send_heard("hello"), Err(OrcaError::NoHomeChat)));
    assert!(matches!(s.send_heard("   "), Err(OrcaError::BadText(_))));
    assert!(fake.call_args().iter().all(|a| a[0] != "agent"));
}
