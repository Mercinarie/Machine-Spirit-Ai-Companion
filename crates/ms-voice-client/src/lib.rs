//! Starts the Python voice service (`uv run` in a checkout, or the Python bundled with the
//! installed app), exchanges one JSON object per line with it
//! over stdin and stdout (plan section 2.4), and kills it.
//!
//! What the service guarantees (voice/README.md, "Line protocol as implemented"):
//! `ready` is always the first event (about 1.6-1.9 s after start) and carries `version`,
//! `pid`, `voice`, `voices` and `missing`; stdout holds only ASCII JSON lines and stderr only
//! logs; every accepted `speak` gets exactly one `speak_end`; closing stdin shuts it down with
//! exit code 0.
//!
//! On Windows the service runs inside a kill-on-close job object, so [`VoiceClient::kill`]
//! ends `uv`, the venv launcher and Python together, and nothing outlives the core even if
//! the core itself crashes. Killing the process is how gaming mode closes the microphone.
//!
//! Service log lines (stderr) go to the `log` crate under the target `"voice"`.

mod sys;

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

pub use ms_protocol::{ListenEnd, VoiceCommand, VoiceEvent};

/// The voice picked by ear (2026-12-04), and the service's own default. The core's
/// settings default for "voice name"; `VoiceConfig::voice = None` gives the same voice.
pub const DEFAULT_VOICE: &str = "magos-deep-3";

/// The wake phrase the keyword spotter listens for unless the owner sets another.
pub const DEFAULT_WAKE_PHRASE: &str = "Machine Spirit";

/// The `version` field of `ready` this client was written for.
pub const SERVICE_PROTOCOL_VERSION: u64 = 1;

/// The bundled interpreter's file name.
const PYTHON_EXE: &str = if cfg!(windows) { "python.exe" } else { "python3" };

/// How many service log lines are kept for [`VoiceClient::stderr_tail`] and crash reports.
const STDERR_TAIL_LINES: usize = 40;

/// Where the service lives. Comes from the core's settings.
#[derive(Debug, Clone)]
pub struct VoiceConfig {
    /// The `uv` executable (a checkout: `uv run` builds and uses `voice/.venv`).
    pub uv: PathBuf,
    /// The installed app's own Python (`voice-runtime\python.exe`, the voice service's
    /// packages already in it). When set, it runs the service directly and `uv` is not used.
    pub python: Option<PathBuf>,
    /// The `voice/` project folder (the folder that holds `machine_spirit_voice`).
    pub project_dir: PathBuf,
    /// `assets/voice-models/` (the only place models are loaded from).
    pub models_dir: PathBuf,
    /// Voice name from settings, if the owner picked one.
    pub voice: Option<String>,
    /// The wake phrase, given to the spotter as text (default [`DEFAULT_WAKE_PHRASE`]).
    /// Blank means the service's own default, which is the same phrase.
    pub wake_phrase: String,
}

impl VoiceConfig {
    /// The layout of a repo checkout: `<root>/voice` and `<root>/assets/voice-models`, with
    /// `uv` found by [`find_uv`].
    pub fn for_repo(root: impl AsRef<Path>) -> Self {
        let root = root.as_ref();
        Self {
            uv: find_uv(),
            python: None,
            project_dir: root.join("voice"),
            models_dir: root.join("assets").join("voice-models"),
            voice: None,
            wake_phrase: DEFAULT_WAKE_PHRASE.into(),
        }
    }

    /// The layout of the installed app (`tools/release.ps1`): `<dir>oice-runtime\python.exe`
    /// (Python with the service's packages), `<dir>oice\machine_spirit_voice` and
    /// `<dir>oice-models`.
    pub fn for_install(dir: impl AsRef<Path>) -> Self {
        let dir = dir.as_ref();
        Self {
            uv: PathBuf::from("uv"),
            python: Some(dir.join("voice-runtime").join(PYTHON_EXE)),
            project_dir: dir.join("voice"),
            models_dir: dir.join("voice-models"),
            voice: None,
            wake_phrase: DEFAULT_WAKE_PHRASE.into(),
        }
    }

    /// Whether `dir` holds an installed app's voice service (its Python and its package).
    pub fn is_install(dir: impl AsRef<Path>) -> bool {
        let dir = dir.as_ref();
        dir.join("voice-runtime").join(PYTHON_EXE).is_file()
            && dir
                .join("voice")
                .join("machine_spirit_voice")
                .join("__main__.py")
                .is_file()
    }

    /// The arguments given to `uv`.
    ///
    /// `--frozen --offline`: use `voice/uv.lock` as it is and never reach the network at run
    /// time (a missing package is an error in the service's stderr, not a download).
    pub fn uv_args(&self) -> Vec<OsString> {
        let mut args: Vec<OsString> = vec![
            "run".into(),
            "--frozen".into(),
            "--offline".into(),
            "--project".into(),
            self.project_dir.clone().into(),
            "python".into(),
            "-m".into(),
            "machine_spirit_voice".into(),
        ];
        args.extend(self.service_args());
        args
    }

    /// The arguments given to the bundled Python. `-E`: no `PYTHON*` variables from the
    /// user's environment (a stray `PYTHONPATH` or `PYTHONHOME` would load other packages);
    /// `-s`: no per-user site-packages; `-B`: no `.pyc` files written into the install
    /// folder (the uninstaller removes only what it put there); `-u`: unbuffered, since
    /// `-E` also ignores `PYTHONUNBUFFERED`. The working directory is the project folder,
    /// which `-m` puts first on the import path.
    pub fn python_args(&self) -> Vec<OsString> {
        let mut args: Vec<OsString> = ["-E", "-s", "-B", "-u", "-m", "machine_spirit_voice"]
            .into_iter()
            .map(OsString::from)
            .collect();
        args.extend(self.service_args());
        args
    }

    /// The program to start and its arguments: the bundled Python when there is one,
    /// else `uv run`.
    pub fn command_line(&self) -> (PathBuf, Vec<OsString>) {
        match &self.python {
            Some(p) => (p.clone(), self.python_args()),
            None => (self.uv.clone(), self.uv_args()),
        }
    }

    /// The service's own options: the voice and the wake phrase.
    fn service_args(&self) -> Vec<OsString> {
        let mut args: Vec<OsString> = Vec::new();
        if let Some(v) = self.voice.as_deref().filter(|v| !v.trim().is_empty()) {
            args.push("--voice".into());
            args.push(v.into());
        }
        let phrase = self.wake_phrase.trim();
        if !phrase.is_empty() {
            args.push("--wake-phrase".into());
            args.push(phrase.into());
        }
        args
    }
}

/// Finds `uv`: on `PATH`, then where its installer puts it (`%USERPROFILE%\.local\bin`,
/// `%USERPROFILE%\.cargo\bin`). Falls back to plain `uv`.
pub fn find_uv() -> PathBuf {
    let exe = if cfg!(windows) { "uv.exe" } else { "uv" };
    let on_path = std::env::var_os("PATH")
        .map(|p| {
            std::env::split_paths(&p)
                .map(|d| d.join(exe))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    let installed = home
        .map(PathBuf::from)
        .map(|h| {
            vec![
                h.join(".local").join("bin").join(exe),
                h.join(".cargo").join("bin").join(exe),
            ]
        })
        .unwrap_or_default();
    on_path
        .into_iter()
        .chain(installed)
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("uv"))
}

/// `\\?\C:\x` (what `canonicalize()` gives on Windows) as plain `C:\x`: the speech-to-text
/// library cannot open models under a verbatim path. Other paths are returned unchanged.
pub fn plain_path(p: &Path) -> PathBuf {
    let s = p.as_os_str().to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => p.to_path_buf(),
    }
}

/// Whether a process with this id is running now (used to check nothing was left behind).
pub fn process_alive(pid: u32) -> bool {
    sys::process_alive(pid)
}

/// How the service ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Exit {
    /// After `shutdown` or [`VoiceClient::kill`].
    Requested,
    /// Died by itself; the core decides whether to restart it.
    Crashed { code: Option<i32> },
}

struct Shared {
    /// The core asked it to end (shutdown, kill or drop).
    requested: AtomicBool,
    /// The `uv` process has ended and been cleaned up.
    exited: AtomicBool,
    /// Python's own pid, from `ready` (0 until then).
    service_pid: AtomicU32,
    launcher_pid: u32,
    job: Option<sys::Job>,
    proc: sys::Proc,
    stderr_tail: Mutex<VecDeque<String>>,
}

impl Shared {
    /// Ends every process of the service now.
    fn terminate_all(&self) {
        match &self.job {
            Some(job) => job.terminate(),
            None => {
                self.proc.terminate();
                let pid = self.service_pid.load(Ordering::SeqCst);
                if pid != 0 {
                    sys::terminate_pid(pid);
                }
            }
        }
    }

    /// Waits until `uv` and everything it started are gone.
    fn wait_gone(&self, timeout: Duration) -> bool {
        let uv_gone = self.proc.wait(timeout);
        let rest_gone = match &self.job {
            Some(job) => job.wait_empty(timeout),
            None => {
                let pid = self.service_pid.load(Ordering::SeqCst);
                pid == 0 || wait_pid_gone(pid, timeout)
            }
        };
        uv_gone && rest_gone
    }
}

fn wait_pid_gone(pid: u32, timeout: Duration) -> bool {
    let end = std::time::Instant::now() + timeout;
    while sys::process_alive(pid) {
        if std::time::Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

/// A running voice service.
pub struct VoiceClient {
    stdin: Mutex<Option<ChildStdin>>,
    shared: Arc<Shared>,
    stopped: bool,
}

impl VoiceClient {
    /// Starts the service. `on_event` gets each stdout event (from a reader thread);
    /// `on_exit` is called once when the process ends, after the last event.
    ///
    /// Returns as soon as the process is started; `ready` arrives through `on_event`.
    pub fn spawn(
        config: VoiceConfig,
        on_event: impl FnMut(VoiceEvent) + Send + 'static,
        on_exit: impl FnOnce(Exit) + Send + 'static,
    ) -> io::Result<Self> {
        Self::spawn_with_env(config, &[], on_event, on_exit)
    }

    /// [`VoiceClient::spawn`] with extra environment variables for the service (tests use
    /// `MS_VOICE_AUDIO=fake`).
    pub fn spawn_with_env(
        config: VoiceConfig,
        env: &[(&str, &str)],
        on_event: impl FnMut(VoiceEvent) + Send + 'static,
        on_exit: impl FnOnce(Exit) + Send + 'static,
    ) -> io::Result<Self> {
        let config = VoiceConfig {
            project_dir: plain_path(&config.project_dir),
            models_dir: plain_path(&config.models_dir),
            python: config.python.as_deref().map(plain_path),
            ..config
        };
        let (program, args) = config.command_line();
        let mut cmd = Command::new(&program);
        cmd.args(args)
            .current_dir(&config.project_dir)
            .env("MS_VOICE_MODELS", &config.models_dir)
            .env("PYTHONUNBUFFERED", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in env {
            cmd.env(k, v);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(sys::CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn().map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("could not start {}: {e}", program.display()),
            )
        })?;

        // Into the job before uv has had time to start Python (it takes it ~100 ms).
        let job = match sys::Job::new().and_then(|job| job.assign(&child).map(|()| job)) {
            Ok(job) => Some(job),
            Err(e) => {
                log::warn!(target: "voice", "no job object for the voice service ({e}); killing by pid instead");
                None
            }
        };
        let proc = match sys::Proc::of(&child) {
            Ok(p) => p,
            Err(e) => {
                let _ = child.kill();
                return Err(e);
            }
        };
        let shared = Arc::new(Shared {
            requested: AtomicBool::new(false),
            exited: AtomicBool::new(false),
            service_pid: AtomicU32::new(0),
            launcher_pid: child.id(),
            job,
            proc,
            stderr_tail: Mutex::new(VecDeque::with_capacity(STDERR_TAIL_LINES)),
        });

        let stdin = child.stdin.take().expect("stdin is piped");
        let stdout = child.stdout.take().expect("stdout is piped");
        let stderr = child.stderr.take().expect("stderr is piped");

        let out_reader = {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name("voice-stdout".into())
                .spawn(move || read_events(stdout, &shared, on_event))?
        };
        let err_reader = {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name("voice-stderr".into())
                .spawn(move || read_logs(stderr, &shared))?
        };
        {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name("voice-wait".into())
                .spawn(move || wait_for_exit(child, &shared, out_reader, err_reader, on_exit))?;
        }

        Ok(Self {
            stdin: Mutex::new(Some(stdin)),
            shared,
            stopped: false,
        })
    }

    /// Writes one command line to the service's stdin.
    pub fn send(&self, command: &VoiceCommand) -> io::Result<()> {
        self.send_line(&command.to_line())
    }

    fn send_line(&self, line: &str) -> io::Result<()> {
        let mut guard = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
        let Some(stdin) = guard.as_mut() else {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "the voice service is stopping",
            ));
        };
        stdin.write_all(line.as_bytes())?;
        stdin.flush()
    }

    /// Sends `shutdown`, waits up to `grace`, then kills.
    ///
    /// When it returns, the service and every process it started are gone (or could not be
    /// ended within a further 3 s, which is logged).
    pub fn shutdown(mut self, grace: Duration) {
        self.shared.requested.store(true, Ordering::SeqCst);
        let _ = self.send(&VoiceCommand::Shutdown);
        // Closing stdin is the service's other way of hearing "shut down".
        drop(self.stdin.lock().unwrap_or_else(|e| e.into_inner()).take());
        if !self.shared.wait_gone(grace) {
            log::info!(target: "voice", "voice service still running after {grace:?}; killing it");
        }
        self.stop_now();
    }

    /// Kills the process at once (entering gaming mode).
    ///
    /// When it returns, the service and every process it started are gone, so the
    /// microphone is closed. `on_exit` gets [`Exit::Requested`] from the client's thread.
    pub fn kill(mut self) {
        self.stop_now();
    }

    fn stop_now(&mut self) {
        if self.stopped {
            return;
        }
        self.stopped = true;
        self.shared.requested.store(true, Ordering::SeqCst);
        drop(self.stdin.lock().unwrap_or_else(|e| e.into_inner()).take());
        self.shared.terminate_all();
        if !self.shared.wait_gone(Duration::from_secs(3)) {
            log::error!(target: "voice", "the voice service did not end within 3 s of being killed");
        }
    }

    /// The service's process id, while it runs: Python's own pid once `ready` has arrived,
    /// the `uv` launcher's before that.
    pub fn pid(&self) -> Option<u32> {
        if self.shared.exited.load(Ordering::SeqCst) {
            return None;
        }
        match self.shared.service_pid.load(Ordering::SeqCst) {
            0 => Some(self.shared.launcher_pid),
            pid => Some(pid),
        }
    }

    /// The `uv` launcher's process id (the process the client started).
    pub fn launcher_pid(&self) -> u32 {
        self.shared.launcher_pid
    }

    /// Whether the service process is still running.
    pub fn is_running(&self) -> bool {
        !self.shared.exited.load(Ordering::SeqCst)
    }

    /// The service's last log lines (stderr), oldest first.
    pub fn stderr_tail(&self) -> Vec<String> {
        self.shared
            .stderr_tail
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned()
            .collect()
    }
}

impl Drop for VoiceClient {
    /// Dropping the client kills the service (the job object would on core exit anyway).
    fn drop(&mut self) {
        self.stop_now();
    }
}

/// Reads stdout lines until EOF and hands each event to `on_event`.
fn read_events(stdout: impl Read, shared: &Shared, mut on_event: impl FnMut(VoiceEvent)) {
    let mut reader = BufReader::new(stdout);
    let mut buf = Vec::with_capacity(256);
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) => {
                log::warn!(target: "voice", "reading the voice service's stdout failed: {e}");
                break;
            }
        }
        let line = String::from_utf8_lossy(&buf);
        if line.trim().is_empty() {
            continue;
        }
        match VoiceEvent::from_line(&line) {
            Ok(event) => {
                if let VoiceEvent::Ready { info } = &event {
                    note_ready(info, shared);
                }
                on_event(event);
            }
            Err(e) => {
                log::warn!(target: "voice", "ignored a line from the voice service ({e}): {}", line.trim())
            }
        }
    }
}

fn note_ready(
    info: &ms_protocol::serde_json::Map<String, ms_protocol::serde_json::Value>,
    shared: &Shared,
) {
    if let Some(pid) = info
        .get("pid")
        .and_then(|v| v.as_u64())
        .and_then(|p| u32::try_from(p).ok())
    {
        shared.service_pid.store(pid, Ordering::SeqCst);
    }
    match info.get("version").and_then(|v| v.as_u64()) {
        Some(SERVICE_PROTOCOL_VERSION) => {}
        other => log::warn!(
            target: "voice",
            "voice service speaks protocol version {other:?}; this client expects {SERVICE_PROTOCOL_VERSION}"
        ),
    }
}

/// Drains stderr (so the service never blocks on a full pipe) into the log and the tail.
fn read_logs(stderr: impl Read, shared: &Shared) {
    let mut reader = BufReader::new(stderr);
    let mut buf = Vec::with_capacity(256);
    while let Ok(n) = reader.read_until(b'\n', &mut buf) {
        if n == 0 {
            break;
        }
        let line = String::from_utf8_lossy(&buf).trim_end().to_owned();
        buf.clear();
        if line.is_empty() {
            continue;
        }
        log::info!(target: "voice", "{line}");
        let mut tail = shared.stderr_tail.lock().unwrap_or_else(|e| e.into_inner());
        if tail.len() == STDERR_TAIL_LINES {
            tail.pop_front();
        }
        tail.push_back(line);
    }
}

fn wait_for_exit(
    mut child: Child,
    shared: &Shared,
    out_reader: JoinHandle<()>,
    err_reader: JoinHandle<()>,
    on_exit: impl FnOnce(Exit),
) {
    let status = child.wait();
    // uv is gone; end anything it left (a Python that outlived it would keep the microphone
    // and keep stdout open).
    shared.terminate_all();
    shared.wait_gone(Duration::from_secs(3));
    let _ = out_reader.join();
    let _ = err_reader.join();
    shared.exited.store(true, Ordering::SeqCst);

    let exit = if shared.requested.load(Ordering::SeqCst) {
        Exit::Requested
    } else {
        let code = status.ok().and_then(|s| s.code());
        let tail = shared.stderr_tail.lock().unwrap_or_else(|e| e.into_inner());
        log::warn!(
            target: "voice",
            "the voice service died by itself (exit code {code:?}); its last log lines:\n{}",
            tail.iter().cloned().collect::<Vec<_>>().join("\n")
        );
        Exit::Crashed { code }
    };
    on_exit(exit);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ms_protocol::serde_json::{self, Value};

    fn cfg() -> VoiceConfig {
        VoiceConfig {
            uv: "uv".into(),
            python: None,
            project_dir: "voice".into(),
            models_dir: "assets/voice-models".into(),
            voice: None,
            wake_phrase: String::new(),
        }
    }

    #[test]
    fn uv_arguments() {
        let args: Vec<String> = cfg()
            .uv_args()
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            [
                "run",
                "--frozen",
                "--offline",
                "--project",
                "voice",
                "python",
                "-m",
                "machine_spirit_voice"
            ]
        );
        let mut c = cfg();
        c.voice = Some("magos".into());
        let args = c.uv_args();
        assert_eq!(&args[args.len() - 2..], ["--voice", "magos"]);
        c.voice = Some("  ".into());
        assert!(!c.uv_args().iter().any(|a| a == "--voice"));
        c.wake_phrase = " Machine Spirit ".into();
        let args = c.uv_args();
        assert_eq!(&args[args.len() - 2..], ["--wake-phrase", "Machine Spirit"]);
        assert_eq!(VoiceConfig::for_repo("C:/repo").wake_phrase, DEFAULT_WAKE_PHRASE);
    }

    #[test]
    fn bundled_python_runs_the_service_directly() {
        let mut c = cfg();
        let (prog, _) = c.command_line();
        assert_eq!(prog, Path::new("uv"));
        c.python = Some("C:/app/voice-runtime/python.exe".into());
        c.voice = Some("magos".into());
        let (prog, args) = c.command_line();
        assert_eq!(prog, Path::new("C:/app/voice-runtime/python.exe"));
        let args: Vec<String> = args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            [
                "-E",
                "-s",
                "-B",
                "-u",
                "-m",
                "machine_spirit_voice",
                "--voice",
                "magos"
            ]
        );
    }

    #[test]
    fn install_layout() {
        let c = VoiceConfig::for_install("C:/app");
        assert_eq!(
            c.python.as_deref(),
            Some(Path::new("C:/app").join("voice-runtime").join("python.exe").as_path())
        );
        assert_eq!(c.project_dir, Path::new("C:/app").join("voice"));
        assert_eq!(c.models_dir, Path::new("C:/app").join("voice-models"));
        assert!(!VoiceConfig::is_install(std::env::temp_dir()));
    }

    #[test]
    fn repo_layout() {
        let c = VoiceConfig::for_repo("C:/repo");
        assert_eq!(c.project_dir, Path::new("C:/repo").join("voice"));
        assert_eq!(
            c.models_dir,
            Path::new("C:/repo").join("assets").join("voice-models")
        );
    }

    /// Every event shape the Python service actually writes (service.py) parses with the
    /// frozen contract types.
    #[test]
    fn events_as_the_service_writes_them() {
        let lines = [
            r#"{"evt":"ready","version":1,"pid":4242,"voice":"cogitator","voices":["cogitator","magos","servitor"],"missing":[]}"#,
            r#"{"evt":"ready","version":1,"pid":1,"voice":"cogitator","voices":[],"missing":["stt","wake"]}"#,
            r#"{"evt":"speak_start","id":"a"}"#,
            r#"{"evt":"level","rms":0.371}"#,
            r#"{"evt":"level","rms":0.0}"#,
            r#"{"evt":"speak_end","id":"a"}"#,
            r#"{"evt":"wake"}"#,
            r#"{"evt":"listening","on":true}"#,
            r#"{"evt":"heard","text":"","final":true}"#,
            r#"{"evt":"heard","text":"caf\u00e9 time","final":true}"#,
            r#"{"evt":"error","code":"tts_failed","detail":"boom","id":"a"}"#,
            r#"{"evt":"error","code":"bad_command","detail":"not a JSON object: x"}"#,
            r#"{"evt":"error","code":"model_missing","detail":"stt: C:\\m\\model.bin"}"#,
        ];
        let events: Vec<VoiceEvent> = lines
            .iter()
            .map(|l| VoiceEvent::from_line(l).unwrap())
            .collect();
        let VoiceEvent::Ready { info } = &events[0] else {
            panic!()
        };
        assert_eq!(info["pid"], Value::from(4242));
        assert_eq!(
            events[9],
            VoiceEvent::Heard {
                text: "café time".into(),
                is_final: true
            }
        );
        // The extra "id" on an error is ignored by the contract type; speak_end still follows.
        assert_eq!(
            events[10],
            VoiceEvent::Error {
                code: "tts_failed".into(),
                detail: "boom".into()
            }
        );
    }

    /// Commands as the client writes them are what the service reads (one line, the fields
    /// service.py looks up).
    #[test]
    fn commands_as_the_service_reads_them() {
        let speak = VoiceCommand::Speak {
            id: "x".into(),
            text: "The rite is complete.".into(),
        };
        let v: Value = serde_json::from_str(speak.to_line().trim_end()).unwrap();
        assert_eq!(v["cmd"], "speak");
        assert_eq!(v["id"], "x");
        let l = VoiceCommand::ListenStart {
            end: ListenEnd::Silence,
        }
        .to_line();
        assert_eq!(l, "{\"cmd\":\"listen_start\",\"end\":\"silence\"}\n");
        assert_eq!(
            VoiceCommand::Wake { on: false }.to_line(),
            "{\"cmd\":\"wake\",\"on\":false}\n"
        );
    }

    #[test]
    fn missing_uv_is_an_error_not_a_panic() {
        let mut c = cfg();
        c.uv = "Z:/definitely/not/uv.exe".into();
        c.project_dir = std::env::temp_dir();
        let err = VoiceClient::spawn(c, |_| {}, |_| {})
            .err()
            .expect("spawn must fail");
        assert!(err.to_string().contains("could not start"), "{err}");
    }

    #[test]
    fn verbatim_paths_become_plain() {
        assert_eq!(
            plain_path(Path::new(r"\\?\D:\a b\voice")),
            Path::new(r"D:\a b\voice")
        );
        assert_eq!(plain_path(Path::new(r"D:\x")), Path::new(r"D:\x"));
        assert_eq!(
            plain_path(Path::new(r"\\?\UNC\srv\share")),
            Path::new(r"\\?\UNC\srv\share")
        );
        assert_eq!(plain_path(Path::new("voice")), Path::new("voice"));
    }

    #[test]
    fn process_alive_for_self_and_nonsense() {
        assert!(process_alive(std::process::id()));
        assert!(!process_alive(0xFFFF_FFF0));
    }
}
