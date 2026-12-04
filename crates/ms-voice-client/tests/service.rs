//! The client against the real Python service, with its fake audio device
//! (`MS_VOICE_AUDIO=fake`: no speakers or microphone touched). Needs `uv` and the
//! `voice/` environment; each test is skipped with a note when they are missing.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use ms_voice_client::{
    Exit, ListenEnd, VoiceClient, VoiceCommand, VoiceConfig, VoiceEvent, process_alive,
};

#[derive(Debug)]
enum Msg {
    Event(VoiceEvent),
    Exit(Exit),
}

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn config() -> Option<VoiceConfig> {
    let cfg = VoiceConfig::for_repo(repo());
    if !cfg.uv.is_file() {
        eprintln!("SKIP: uv not found");
        return None;
    }
    if !cfg.project_dir.join(".venv").is_dir() {
        eprintln!("SKIP: voice/.venv missing (run `uv sync --project voice`)");
        return None;
    }
    Some(cfg)
}

struct Svc {
    rx: Receiver<Msg>,
    client: Option<VoiceClient>,
    events: Vec<VoiceEvent>,
    exit: Option<Exit>,
}

impl Svc {
    fn start(cfg: VoiceConfig, extra_env: &[(&str, &str)]) -> Self {
        let (tx, rx) = mpsc::channel();
        let tx2 = tx.clone();
        let mut env = vec![("MS_VOICE_AUDIO", "fake"), ("MS_VOICE_FAKE_SPEED", "0")];
        env.extend_from_slice(extra_env);
        let client = VoiceClient::spawn_with_env(
            cfg,
            &env,
            move |e| {
                let _ = tx.send(Msg::Event(e));
            },
            move |x| {
                let _ = tx2.send(Msg::Exit(x));
            },
        )
        .expect("spawn");
        Svc {
            rx,
            client: Some(client),
            events: Vec::new(),
            exit: None,
        }
    }

    fn client(&self) -> &VoiceClient {
        self.client.as_ref().unwrap()
    }

    /// Reads messages until `pred` matches an event; panics on timeout or exit.
    fn wait_for(
        &mut self,
        what: &str,
        timeout: Duration,
        pred: impl Fn(&VoiceEvent) -> bool,
    ) -> VoiceEvent {
        let end = Instant::now() + timeout;
        loop {
            let left = end
                .checked_duration_since(Instant::now())
                .unwrap_or_else(|| {
                    panic!(
                        "timed out waiting for {what}; events so far: {:?}",
                        self.events
                    )
                });
            match self.rx.recv_timeout(left) {
                Ok(Msg::Event(e)) => {
                    self.events.push(e.clone());
                    if pred(&e) {
                        return e;
                    }
                }
                Ok(Msg::Exit(x)) => panic!(
                    "service ended ({x:?}) while waiting for {what}; events: {:?}",
                    self.events
                ),
                Err(_) => panic!(
                    "timed out waiting for {what}; events so far: {:?}",
                    self.events
                ),
            }
        }
    }

    fn ready(&mut self) -> u32 {
        let e = self.wait_for("ready", Duration::from_secs(60), |_| true);
        let VoiceEvent::Ready { info } = e else {
            panic!("first event must be ready, got {e:?}")
        };
        assert_eq!(info["version"], 1);
        assert_eq!(info["voice"], ms_voice_client::DEFAULT_VOICE);
        info["pid"].as_u64().unwrap() as u32
    }

    /// Waits for the exit report (and checks nothing comes after it).
    fn wait_exit(&mut self, timeout: Duration) -> Exit {
        let end = Instant::now() + timeout;
        while self.exit.is_none() {
            let left = end
                .checked_duration_since(Instant::now())
                .expect("no exit report in time");
            match self.rx.recv_timeout(left) {
                Ok(Msg::Event(e)) => self.events.push(e),
                Ok(Msg::Exit(x)) => self.exit = Some(x),
                Err(_) => panic!("no exit report in time"),
            }
        }
        assert!(
            self.rx.recv_timeout(Duration::from_millis(200)).is_err(),
            "messages after the exit report"
        );
        self.exit.clone().unwrap()
    }
}

fn speak(id: &str, text: &str) -> VoiceCommand {
    VoiceCommand::Speak {
        id: id.into(),
        text: text.into(),
    }
}

#[test]
fn speaks_in_order_and_shuts_down_cleanly() {
    let Some(cfg) = config() else { return };
    let mut s = Svc::start(cfg, &[]);
    let pid = s.ready();
    let launcher = s.client().launcher_pid();
    assert_eq!(
        s.client().pid(),
        Some(pid),
        "pid() is Python's own once ready"
    );
    assert!(process_alive(pid));

    s.client()
        .send(&speak("one", "The rite is complete."))
        .unwrap();
    s.client()
        .send(&speak("two", "A new task awaits."))
        .unwrap();
    s.wait_for(
        "speak_end two",
        Duration::from_secs(60),
        |e| matches!(e, VoiceEvent::SpeakEnd { id } if id == "two"),
    );

    let order: Vec<String> = s
        .events
        .iter()
        .filter_map(|e| match e {
            VoiceEvent::SpeakStart { id } => Some(format!("start {id}")),
            VoiceEvent::SpeakEnd { id } => Some(format!("end {id}")),
            _ => None,
        })
        .collect();
    assert_eq!(order, ["start one", "end one", "start two", "end two"]);
    // The last level before each speak_end is 0.0.
    for (i, e) in s.events.iter().enumerate() {
        if matches!(e, VoiceEvent::SpeakEnd { .. }) {
            assert_eq!(
                s.events[i - 1],
                VoiceEvent::Level { rms: 0.0 },
                "{:?}",
                s.events
            );
        }
    }

    s.client.take().unwrap().shutdown(Duration::from_secs(5));
    assert_eq!(s.wait_exit(Duration::from_secs(10)), Exit::Requested);
    assert!(
        !process_alive(pid) && !process_alive(launcher),
        "processes left behind"
    );
}

#[test]
fn stop_still_ends_every_line_once() {
    let Some(cfg) = config() else { return };
    // Real-time fake playback, so the lines are still queued when stop arrives.
    let mut s = Svc::start(cfg, &[("MS_VOICE_FAKE_SPEED", "1")]);
    s.ready();
    for id in ["a", "b", "c"] {
        s.client()
            .send(&speak(
                id,
                "The rite is complete. The Machine Spirit is pleased.",
            ))
            .unwrap();
    }
    s.wait_for(
        "speak_start a",
        Duration::from_secs(60),
        |e| matches!(e, VoiceEvent::SpeakStart { id } if id == "a"),
    );
    s.client().send(&VoiceCommand::Stop).unwrap();
    s.wait_for(
        "speak_end c",
        Duration::from_secs(30),
        |e| matches!(e, VoiceEvent::SpeakEnd { id } if id == "c"),
    );
    let ends: Vec<&str> = s
        .events
        .iter()
        .filter_map(|e| match e {
            VoiceEvent::SpeakEnd { id } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(ends, ["a", "b", "c"]);
    assert!(
        !s.events
            .iter()
            .any(|e| matches!(e, VoiceEvent::SpeakStart { id } if id != "a"))
    );
}

#[test]
fn listen_with_silence_hears_nothing_without_error() {
    let Some(cfg) = config() else { return };
    let mut s = Svc::start(cfg, &[]);
    s.ready();
    s.client()
        .send(&VoiceCommand::ListenStart {
            end: ListenEnd::Manual,
        })
        .unwrap();
    s.wait_for("listening on", Duration::from_secs(30), |e| {
        *e == VoiceEvent::Listening { on: true }
    });
    std::thread::sleep(Duration::from_millis(500));
    s.client().send(&VoiceCommand::ListenStop).unwrap();
    let heard = s.wait_for("heard", Duration::from_secs(60), |e| {
        matches!(e, VoiceEvent::Heard { .. })
    });
    assert_eq!(
        heard,
        VoiceEvent::Heard {
            text: String::new(),
            is_final: true
        }
    );
    assert!(
        !s.events
            .iter()
            .any(|e| matches!(e, VoiceEvent::Error { .. })),
        "{:?}",
        s.events
    );
}

#[test]
fn kill_ends_every_process_and_is_reported_as_requested() {
    let Some(cfg) = config() else { return };
    let mut s = Svc::start(cfg, &[]);
    let pid = s.ready();
    let launcher = s.client().launcher_pid();
    s.client().send(&VoiceCommand::Wake { on: true }).unwrap();
    let t = Instant::now();
    s.client.take().unwrap().kill();
    // kill() returns only when everything is gone.
    assert!(!process_alive(pid), "python still running after kill()");
    assert!(!process_alive(launcher), "uv still running after kill()");
    assert!(t.elapsed() < Duration::from_secs(3));
    assert_eq!(s.wait_exit(Duration::from_secs(10)), Exit::Requested);
}

#[test]
fn death_by_itself_is_reported_as_a_crash() {
    let Some(cfg) = config() else { return };
    let mut s = Svc::start(cfg, &[]);
    let pid = s.ready();
    let launcher = s.client().launcher_pid();
    // Something outside ends Python (as a crash would).
    let status = std::process::Command::new("taskkill")
        .args(["/F", "/PID", &pid.to_string()])
        .output()
        .unwrap();
    assert!(status.status.success(), "{status:?}");
    let exit = s.wait_exit(Duration::from_secs(15));
    assert!(
        matches!(exit, Exit::Crashed { code: Some(c) } if c != 0),
        "{exit:?}"
    );
    let c = s.client.take().unwrap();
    assert!(!c.is_running());
    assert_eq!(c.pid(), None);
    assert!(
        c.send(&VoiceCommand::Stop).is_err(),
        "sending to a dead service must fail"
    );
    assert!(
        !c.stderr_tail().is_empty(),
        "the service's log lines are kept"
    );
    assert!(!process_alive(launcher));
    drop(c);
}

#[test]
fn dying_before_ready_is_a_crash() {
    let Some(mut cfg) = config() else { return };
    cfg.voice = Some("no-such-voice".into()); // argparse refuses it: exit code 2
    let mut s = Svc::start(cfg, &[]);
    let exit = s.wait_exit(Duration::from_secs(60));
    assert_eq!(exit, Exit::Crashed { code: Some(2) });
    assert!(s.events.is_empty(), "{:?}", s.events);
    assert!(
        s.client
            .take()
            .unwrap()
            .stderr_tail()
            .iter()
            .any(|l| l.contains("no-such-voice"))
    );
}

#[test]
fn dropping_the_client_kills_the_service() {
    let Some(cfg) = config() else { return };
    let mut s = Svc::start(cfg, &[]);
    let pid = s.ready();
    drop(s.client.take());
    assert!(!process_alive(pid));
    assert_eq!(s.wait_exit(Duration::from_secs(10)), Exit::Requested);
}

#[test]
fn per_voice_setting_reaches_the_service() {
    let Some(mut cfg) = config() else { return };
    cfg.voice = Some("cogitator".into());
    let mut s = Svc::start(cfg, &[]);
    let e = s.wait_for("ready", Duration::from_secs(60), |_| true);
    let VoiceEvent::Ready { info } = e else {
        panic!("{e:?}")
    };
    assert_eq!(info["voice"], "cogitator");
}
