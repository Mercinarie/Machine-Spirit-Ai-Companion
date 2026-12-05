//! Try the voice service by hand, through the same client the core uses.
//!
//!   ms-voice-probe speak "The rite is complete."   speak one line, report time to first sound
//!   ms-voice-probe speak --kill "…"                kill the service at the first sound
//!   ms-voice-probe listen                          one listen (ends on silence), print the words
//!   ms-voice-probe listen --manual 5               record 5 s (like holding the hotkey)
//!   ms-voice-probe wake --secs 60                  wake word on for 60 s, print what fires
//!   ms-voice-probe wake --secs 10 --kill           kill the service with the microphone open
//!
//! Options: --voice NAME (default: the service's, magos-deep-3), --repo DIR (default: found
//! from the current folder), --uv PATH, --installed DIR (an installed copy: its own Python,
//! voice folder and models), --verbose (print the service's log lines).
//! Exit code 0 when everything worked and no service process was left behind.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use ms_voice_client::{
    DEFAULT_VOICE, Exit, ListenEnd, VoiceClient, VoiceCommand, VoiceConfig, VoiceEvent,
    process_alive,
};

const USAGE: &str =
    "usage: ms-voice-probe [--voice NAME] [--repo DIR | --installed DIR] [--uv PATH] [--verbose] <command>
  speak [--kill] \"<text>\"   speak one line and report the time to first sound
  listen [--manual SECS]     listen once and print what was heard
  wake [--secs N] [--kill]   turn the wake word on for N seconds (default 60);
                             --kill: then kill the service with the microphone still open";

const FIRST_SOUND_TARGET_MS: u128 = 1500;

enum Msg {
    Event(VoiceEvent),
    Exit(Exit),
}

#[derive(Default)]
struct Args {
    voice: Option<String>,
    repo: Option<PathBuf>,
    uv: Option<PathBuf>,
    installed: Option<PathBuf>,
    verbose: bool,
    command: String,
    text: Option<String>,
    kill: bool,
    manual_secs: Option<f64>,
    wake_secs: f64,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        wake_secs: 60.0,
        ..Default::default()
    };
    let mut it = std::env::args().skip(1);
    let mut rest = Vec::new();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().ok_or_else(|| format!("{name} needs a value"));
        match arg.as_str() {
            "--voice" => a.voice = Some(value("--voice")?),
            "--repo" => a.repo = Some(value("--repo")?.into()),
            "--uv" => a.uv = Some(value("--uv")?.into()),
            "--installed" => a.installed = Some(value("--installed")?.into()),
            "--verbose" | "-v" => a.verbose = true,
            "--kill" => a.kill = true,
            "--manual" => {
                a.manual_secs = Some(
                    value("--manual")?
                        .parse()
                        .map_err(|_| "--manual takes seconds")?,
                )
            }
            "--secs" => {
                a.wake_secs = value("--secs")?
                    .parse()
                    .map_err(|_| "--secs takes seconds")?
            }
            "-h" | "--help" => return Err(String::new()),
            s if s.starts_with("--") => return Err(format!("unknown option {s}")),
            _ => rest.push(arg),
        }
    }
    let mut rest = rest.into_iter();
    a.command = rest.next().ok_or("no command given")?;
    match a.command.as_str() {
        "speak" => {
            let text = rest.collect::<Vec<_>>().join(" ");
            ms_protocol::validate_text(&text).map_err(|e| format!("speak: {e}"))?;
            a.text = Some(text);
        }
        "listen" | "wake" => {
            if let Some(extra) = rest.next() {
                return Err(format!("unexpected argument {extra:?}"));
            }
        }
        other => return Err(format!("unknown command {other:?}")),
    }
    Ok(a)
}

/// The repo root: the first folder upwards holding voice/pyproject.toml.
fn find_repo(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .find(|d| d.join("voice").join("pyproject.toml").is_file())
        .map(Path::to_path_buf)
}

struct StderrLogger;
impl log::Log for StderrLogger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Info
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            eprintln!("  [{}] {}", r.target(), r.args());
        }
    }
    fn flush(&self) {}
}

struct Probe {
    t0: Instant,
    rx: Receiver<Msg>,
    client: Option<VoiceClient>,
    exit: Option<Exit>,
    service_pid: Option<u32>,
    launcher_pid: u32,
    ok: bool,
}

impl Probe {
    fn say(&self, what: impl AsRef<str>) {
        println!("{:>7} ms  {}", self.t0.elapsed().as_millis(), what.as_ref());
    }

    fn fail(&mut self, what: impl AsRef<str>) {
        self.say(format!("FAIL: {}", what.as_ref()));
        self.ok = false;
    }

    /// Next event, or None on timeout or when the service has ended.
    fn next(&mut self, timeout: Duration) -> Option<VoiceEvent> {
        if self.exit.is_some() {
            return None;
        }
        match self.rx.recv_timeout(timeout) {
            Ok(Msg::Event(e)) => {
                self.print_event(&e);
                Some(e)
            }
            Ok(Msg::Exit(x)) => {
                self.say(format!("service ended: {x:?}"));
                self.exit = Some(x);
                None
            }
            Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => None,
        }
    }

    fn print_event(&mut self, e: &VoiceEvent) {
        match e {
            VoiceEvent::Level { .. } => {} // ~30 a second; summarised by the caller
            VoiceEvent::Ready { info } => {
                self.service_pid = info.get("pid").and_then(|v| v.as_u64()).map(|p| p as u32);
                let get = |k: &str| {
                    info.get(k)
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "?".into())
                };
                self.say(format!(
                    "ready: pid {} voice {} missing {} (voices {})",
                    get("pid"),
                    get("voice"),
                    get("missing"),
                    get("voices")
                ));
            }
            VoiceEvent::Error { code, detail } => self.say(format!("error {code}: {detail}")),
            other => self.say(format!("{other:?}")),
        }
    }

    fn wait_ready(&mut self) -> bool {
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            match self.next(deadline - Instant::now()) {
                Some(VoiceEvent::Ready { info }) => {
                    if info
                        .get("missing")
                        .and_then(|m| m.as_array())
                        .is_some_and(|m| !m.is_empty())
                    {
                        self.say(
                            "note: some models are missing; run `pwsh tools/assets.ps1 fetch`",
                        );
                    }
                    return true;
                }
                Some(_) => {}
                None if self.exit.is_some() => break,
                None => {}
            }
        }
        self.fail("no ready event within 60 s");
        false
    }

    fn send(&mut self, cmd: VoiceCommand) {
        let Some(c) = &self.client else { return };
        if let Err(e) = c.send(&cmd) {
            self.fail(format!("could not send {cmd:?}: {e}"));
        }
    }

    /// Kills the service now and checks it is reported.
    fn kill(&mut self) {
        if let Some(c) = self.client.take() {
            let t = Instant::now();
            c.kill();
            self.say(format!(
                "killed the service (took {} ms)",
                t.elapsed().as_millis()
            ));
        }
    }

    /// Shuts the service down (if still running), waits for the exit report, and checks no
    /// process is left behind.
    fn finish(mut self, expect_requested: bool) -> ExitCode {
        if let Some(c) = self.client.take() {
            let tail = c.stderr_tail();
            if !self.ok && !tail.is_empty() {
                println!("--- last service log lines ---\n{}\n---", tail.join("\n"));
            }
            c.shutdown(Duration::from_secs(3));
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.exit.is_none() && Instant::now() < deadline {
            self.next(deadline - Instant::now());
        }
        match &self.exit {
            None => self.fail("no exit report within 10 s"),
            Some(Exit::Requested) => {}
            Some(x) if expect_requested => {
                let x = x.clone();
                self.fail(format!("expected a requested exit, got {x:?}"));
            }
            Some(_) => {}
        }
        let pids: Vec<u32> = self
            .service_pid
            .into_iter()
            .chain([self.launcher_pid])
            .collect();
        let alive: Vec<u32> = pids.iter().copied().filter(|&p| process_alive(p)).collect();
        if alive.is_empty() {
            self.say(format!("no service process left (checked pids {pids:?})"));
        } else {
            self.fail(format!("still running after exit: pids {alive:?}"));
        }
        if self.ok {
            self.say("OK");
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        }
    }
}

fn run_speak(p: &mut Probe, text: &str, kill: bool) {
    let id = uuid::Uuid::new_v4().to_string();
    let t_send = Instant::now();
    p.send(VoiceCommand::Speak {
        id: id.clone(),
        text: text.to_owned(),
    });
    p.say(format!("sent speak {id}"));
    let mut first_sound = None;
    let (mut levels, mut peak, mut last) = (0u32, 0.0f64, None);
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut ended = false;
    while Instant::now() < deadline {
        match p.next(Duration::from_secs(30)) {
            Some(VoiceEvent::SpeakStart { id: got }) if got == id => {
                let ms = t_send.elapsed().as_millis();
                first_sound = Some(ms);
                let verdict = if ms < FIRST_SOUND_TARGET_MS {
                    "within"
                } else {
                    "OVER"
                };
                p.say(format!(
                    "first sound {ms} ms after the command ({verdict} the 1.5 s target)"
                ));
                if kill {
                    p.kill();
                    break;
                }
            }
            Some(VoiceEvent::Level { rms }) => {
                levels += 1;
                peak = peak.max(rms);
                last = Some(rms);
            }
            Some(VoiceEvent::SpeakEnd { id: got }) if got == id => {
                p.say(format!(
                    "line took {} ms; {levels} level events, peak {peak:.2}, last {last:?}",
                    t_send.elapsed().as_millis()
                ));
                ended = true;
                break;
            }
            Some(VoiceEvent::Error { code, .. }) => p.fail(format!("service error {code}")),
            Some(_) => {}
            None if p.exit.is_some() => break,
            None => {}
        }
    }
    match first_sound {
        None => p.fail("no sound started"),
        Some(ms) if ms >= FIRST_SOUND_TARGET_MS => p.fail(format!("first sound took {ms} ms")),
        Some(_) => {}
    }
    if !kill && !ended {
        p.fail("no speak_end for the line");
    }
    if !kill && last != Some(0.0) {
        p.fail("the last level of the line was not 0.0");
    }
}

fn run_listen(p: &mut Probe, manual_secs: Option<f64>) {
    let end = if manual_secs.is_some() {
        ListenEnd::Manual
    } else {
        ListenEnd::Silence
    };
    p.send(VoiceCommand::ListenStart { end });
    p.say(match manual_secs {
        Some(s) => format!("listening for {s} s: speak now"),
        None => {
            "listening until you stop talking (gives up after 6 s of nobody talking): speak now"
                .into()
        }
    });
    let mut stop_at = manual_secs.map(|s| Instant::now() + Duration::from_secs_f64(s));
    let deadline = Instant::now() + Duration::from_secs(120);
    while Instant::now() < deadline {
        let wait = stop_at.map_or(Duration::from_secs(5), |t| {
            t.saturating_duration_since(Instant::now())
        });
        match p.next(wait.max(Duration::from_millis(1))) {
            Some(VoiceEvent::Heard {
                text,
                is_final: true,
            }) => {
                if text.is_empty() {
                    p.say("heard: nothing (no one spoke)");
                } else {
                    p.say(format!("heard: {text:?}"));
                }
                return;
            }
            Some(VoiceEvent::Error { code, .. }) => {
                p.fail(format!("service error {code}"));
                return;
            }
            Some(_) => {}
            None if p.exit.is_some() => break,
            None => {}
        }
        if stop_at.is_some_and(|t| Instant::now() >= t) {
            stop_at = None;
            p.send(VoiceCommand::ListenStop);
            p.say("sent listen_stop");
        }
    }
    p.fail("no heard event");
}

fn run_wake(p: &mut Probe, secs: f64, kill: bool) {
    p.send(VoiceCommand::Wake { on: true });
    p.say(format!(
        "wake word on for {secs} s: say \"Machine Spirit\", then a command"
    ));
    let deadline = Instant::now() + Duration::from_secs_f64(secs);
    let mut wakes = 0;
    while Instant::now() < deadline {
        match p.next(
            deadline
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1)),
        ) {
            Some(VoiceEvent::Wake) => wakes += 1,
            Some(VoiceEvent::Error { code, .. }) => p.fail(format!("service error {code}")),
            None if p.exit.is_some() => break,
            _ => {}
        }
    }
    p.say(format!("the wake word fired {wakes} time(s)"));
    if kill {
        p.kill();
    } else {
        p.send(VoiceCommand::Wake { on: false });
        p.say("wake word off");
    }
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            if !e.is_empty() {
                eprintln!("ms-voice-probe: {e}");
            }
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    if args.verbose {
        let _ = log::set_logger(&StderrLogger);
        log::set_max_level(log::LevelFilter::Info);
    }

    if let Some(dir) = args.installed.clone() {
        let mut config = VoiceConfig::for_install(&dir);
        config.voice = args.voice.clone();
        println!("installed copy {} · its own Python", dir.display());
        return run_with(config, &args);
    }
    let repo = args
        .repo
        .clone()
        .or_else(|| std::env::current_dir().ok().and_then(|d| find_repo(&d)))
        .or_else(|| std::env::current_exe().ok().and_then(|e| find_repo(&e)))
        .or_else(|| find_repo(Path::new(env!("CARGO_MANIFEST_DIR"))));
    let Some(repo) = repo else {
        eprintln!(
            "ms-voice-probe: cannot find the repo (a folder with voice/pyproject.toml); pass --repo"
        );
        return ExitCode::from(2);
    };
    let mut config = VoiceConfig::for_repo(&repo);
    if let Some(uv) = args.uv.clone() {
        config.uv = uv;
    }
    config.voice = args.voice.clone();
    println!(
        "repo {} · uv {} · voice {}",
        repo.display(),
        config.uv.display(),
        config
            .voice
            .as_deref()
            .unwrap_or(&format!("(service default, {DEFAULT_VOICE})"))
    );
    run_with(config, &args)
}

/// Starts the service with `config` and runs the command.
fn run_with(config: VoiceConfig, args: &Args) -> ExitCode {
    let (tx, rx) = mpsc::channel();
    let tx2 = tx.clone();
    let t0 = Instant::now();
    let client = match VoiceClient::spawn(
        config,
        move |e| {
            let _ = tx.send(Msg::Event(e));
        },
        move |x| {
            let _ = tx2.send(Msg::Exit(x));
        },
    ) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("ms-voice-probe: {e}");
            return ExitCode::FAILURE;
        }
    };
    let launcher_pid = client.launcher_pid();
    let mut p = Probe {
        t0,
        rx,
        client: Some(client),
        exit: None,
        service_pid: None,
        launcher_pid,
        ok: true,
    };
    p.say(format!("started uv (pid {launcher_pid})"));

    if p.wait_ready() {
        match args.command.as_str() {
            "speak" => run_speak(&mut p, args.text.as_deref().unwrap_or_default(), args.kill),
            "listen" => run_listen(&mut p, args.manual_secs),
            "wake" => run_wake(&mut p, args.wake_secs, args.kill),
            _ => unreachable!(),
        }
    }
    p.finish(true)
}
