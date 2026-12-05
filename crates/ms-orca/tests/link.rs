//! Orca as a plug-in (standalone plan, milestone 2): the link against `ms-orca-fake`, with
//! Orca absent, installed but not running, and running; and a forward to the Home Chat.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ms_orca::link::LOOK_EVERY;
use ms_orca::{Blocked, Link, LinkConfig, Look, Presence, SendKind, Sender, Switch};
use serde_json::{Value, json};

const T0: u64 = 1_800_000_000_000;

/// A folder with its own copy of the fake exe, the fixtures and a `fake-orca.json`.
struct Fake {
    dir: PathBuf,
}

impl Fake {
    fn new(tag: &str) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir()
            .join("ms-orca-tests")
            .join(format!("link-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(env!("CARGO_BIN_EXE_ms-orca-fake"), dir.join("orca.exe")).unwrap();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        for f in std::fs::read_dir(fixtures).unwrap() {
            let f = f.unwrap();
            std::fs::copy(f.path(), dir.join(f.file_name())).unwrap();
        }
        Self { dir }
    }

    fn exe(&self) -> PathBuf {
        self.dir.join("orca.exe")
    }

    fn rules(&self, rules: Value) {
        let config = json!({ "rules": rules, "default": { "stdout": "", "stderr": "fake: no rule", "exit": 9 } });
        std::fs::write(self.dir.join("fake-orca.json"), config.to_string()).unwrap();
    }

    fn call_args(&self) -> Vec<Vec<String>> {
        std::fs::read_to_string(self.dir.join("calls.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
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

/// Orca running, with these item and work lists.
fn running(items: &str, work: &str) -> Value {
    json!([
        file_rule(&["bot", "item", "list"], items),
        file_rule(&["bot", "work", "list"], work),
        file_rule(&["status"], "status-reachable.json"),
        file_rule(&["bot", "chats"], "chats.json"),
        file_rule(&["agent", "send"], "send-accepted.json"),
    ])
}

/// What the link sees of the PC: where `orca.exe` is, and whether the app is running.
#[derive(Clone, Default)]
struct World {
    exe: Arc<Mutex<Option<PathBuf>>>,
    app: Arc<Mutex<bool>>,
}

impl Look for World {
    fn find_exe(&self) -> Option<PathBuf> {
        self.exe.lock().unwrap().clone().filter(|p| p.is_file())
    }
    fn app_running(&self, _cli: &Path) -> bool {
        *self.app.lock().unwrap()
    }
}

fn link(world: &World, switch: Switch) -> Link<World> {
    let config = LinkConfig { switch, timeout: Duration::from_secs(5), ..Default::default() };
    Link::new(world.clone(), config, None)
}

#[test]
fn absent_then_installed_then_running_then_closed() {
    let fake = Fake::new("life");
    fake.rules(running("items-base.json", "work-base.json"));
    let world = World::default();
    let mut l = link(&world, Switch::Auto);

    // Absent: orca.exe is nowhere (renamed away). No calls, a look a minute.
    *world.exe.lock().unwrap() = Some(fake.dir.join("orca-renamed-away.exe"));
    for i in 0..3 {
        let s = l.step(T0 + i * 60_000);
        assert_eq!(l.presence(), Presence::NotFound);
        assert_eq!(s.next, Some(LOOK_EVERY));
        assert!(s.updates.is_empty());
    }
    assert!(fake.call_args().is_empty(), "no Orca calls while it is absent");

    // Put back, but the app is not running: still no calls.
    *world.exe.lock().unwrap() = Some(fake.exe());
    let s = l.step(T0 + 180_000);
    assert_eq!(l.presence(), Presence::NotRunning);
    assert_eq!(s.next, Some(LOOK_EVERY));
    assert!(fake.call_args().is_empty(), "no Orca calls while it is not running");

    // The app starts: one status call, then the watcher's first poll (it only records).
    *world.app.lock().unwrap() = true;
    let s = l.step(T0 + 240_000);
    assert_eq!(l.presence(), Presence::Connected);
    assert_eq!(s.next, Some(Duration::from_secs(15)));
    assert!(s.updates.is_empty(), "the first poll only records");
    let calls = fake.call_args();
    assert_eq!(calls[0], ["status", "--json"]);
    assert_eq!(&calls[1][..3], ["bot", "item", "list"]);
    assert_eq!(&calls[2][..3], ["bot", "work", "list"]);
    assert_eq!(calls.len(), 3);

    // Changes are announced; no more status calls while connected.
    fake.rules(running("items-later.json", "work-later.json"));
    let s = l.step(T0 + 255_000);
    assert_eq!(s.updates.len(), 6);
    let said: Vec<String> = s.updates.iter().map(|u| u.announcement.text.clone()).collect();
    assert_eq!(fake.call_args().len(), 5);

    // Orca closes: the process look sees it at once, without a call.
    *world.app.lock().unwrap() = false;
    let s = l.step(T0 + 270_000);
    assert_eq!(l.presence(), Presence::NotRunning);
    assert_eq!(s.next, Some(LOOK_EVERY));
    assert_eq!(fake.call_args().len(), 5);

    // Back again: the snapshot from before is kept, so nothing is announced twice (a
    // worker's held "done" may come out now, as it would have while connected).
    *world.app.lock().unwrap() = true;
    let s = l.step(T0 + 330_000);
    assert_eq!(l.presence(), Presence::Connected);
    for u in &s.updates {
        assert!(!said.contains(&u.announcement.text), "said twice: {}", u.announcement.text);
    }
}

#[test]
fn the_app_running_but_not_answering_is_not_running() {
    let fake = Fake::new("starting");
    fake.rules(json!([file_rule(&["status"], "status-unreachable.json")]));
    let world = World::default();
    *world.exe.lock().unwrap() = Some(fake.exe());
    *world.app.lock().unwrap() = true;
    let mut l = link(&world, Switch::Auto);
    let s = l.step(T0);
    assert_eq!(l.presence(), Presence::NotRunning);
    assert_eq!(s.next, Some(LOOK_EVERY));
    assert_eq!(fake.call_args(), vec![vec!["status", "--json"]], "one status call, no poll");
}

#[test]
fn switched_off_does_nothing_and_on_polls_without_the_process_look() {
    let fake = Fake::new("switch");
    fake.rules(running("items-base.json", "work-base.json"));
    let world = World::default();
    *world.exe.lock().unwrap() = Some(fake.exe());

    let mut off = link(&world, Switch::Off);
    assert_eq!(off.presence(), Presence::Off);
    assert!(off.step(T0).next.is_none());
    assert_eq!(off.forward_runner().unwrap_err(), Blocked::Off);
    assert!(fake.call_args().is_empty());

    // On: the app is not seen in the process list, but it is polled anyway.
    let mut on = link(&world, Switch::On);
    on.step(T0);
    assert_eq!(on.presence(), Presence::Connected);
    assert_eq!(&fake.call_args()[0][..3], ["bot", "item", "list"]);

    // Flipping the switch at run time.
    on.set_switch(Switch::Off);
    assert_eq!(on.presence(), Presence::Off);
    let n = fake.call_args().len();
    assert!(on.step(T0 + 15_000).next.is_none());
    assert_eq!(fake.call_args().len(), n);
}

#[test]
fn tell_orca_forwards_to_the_home_chat_with_its_marker() {
    let fake = Fake::new("forward");
    fake.rules(running("items-base.json", "work-base.json"));
    let world = World::default();
    let mut l = link(&world, Switch::Auto);

    // Absent and not running: refused before any call.
    assert_eq!(l.forward_runner().unwrap_err(), Blocked::NotFound);
    *world.exe.lock().unwrap() = Some(fake.exe());
    assert_eq!(l.forward_runner().unwrap_err(), Blocked::NotRunning);
    assert!(fake.call_args().is_empty());

    // Orca was opened since the last look: the forward looks again and goes.
    *world.app.lock().unwrap() = true;
    let s = Sender::new(l.forward_runner().unwrap());
    s.send(SendKind::Voice, "start the bake").unwrap();
    s.send(SendKind::Typed, "and tell me when it is done").unwrap();
    let sends: Vec<_> = fake.call_args().into_iter().filter(|a| a[0] == "agent").collect();
    assert_eq!(sends[0][3], "[voice] start the bake");
    assert_eq!(sends[1][3], "[typed] and tell me when it is done");
    assert_eq!(sends[0][2], "orca_session_id:00000000-0000-4000-8000-00000000c0de");
}
