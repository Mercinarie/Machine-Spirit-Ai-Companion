//! Claude lane A: Anthropic's own `claude` program in headless mode (`claude -p`), signed
//! in with the user's plan login, so a turn is not billed per token.
//!
//! Checked against the CLI reference and the headless docs (code.claude.com) and run on
//! the test PC with Claude Code 2.1.337:
//!
//! - not `--bare`: bare mode never reads the plan login (it is for an API key, lane B);
//! - `--system-prompt-file` replaces Claude Code's own long prompt with the persona;
//! - `--tools ""`, `--safe-mode`, `--strict-mcp-config`, `--disable-slash-commands`: no
//!   tools, none of the user's hooks, skills, plug-ins or MCP servers;
//! - `--no-session-persistence`: no transcript left in Claude Code's folders;
//! - the prompt goes in on standard input, which is then closed;
//! - a neutral empty working folder (without bare mode a run loads the hooks and MCP
//!   servers of the folder it starts in);
//! - a scrubbed environment: an `ANTHROPIC_API_KEY` in the environment would be used
//!   instead of the plan and billed, so it never reaches the child (see [`scrubbed_env`]);
//! - every turn checks the stream's first event says the run is on the plan login
//!   (`apiKeySource: "none"`) and stops the turn before any text is used if not.

use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::stream::{self, Item, Limits};
use crate::{BrainEvent, Failure, Provider, Sink, TurnDone, TurnHandle};

/// The settings of the plan lane.
#[derive(Debug, Clone)]
pub struct ClaudeConfig {
    /// `claude.exe`.
    pub exe: PathBuf,
    /// A model alias or full name: "haiku" for chat turns.
    pub model: String,
    /// "low" for chat turns.
    pub effort: String,
    /// The Claude Code profile folder whose login is used (`CLAUDE_CONFIG_DIR` for the
    /// child). `None` is Claude Code's own default (`%USERPROFILE%\.claude`).
    pub config_dir: Option<PathBuf>,
    /// The neutral, empty working folder.
    pub workspace: PathBuf,
    /// The persona, given as the whole system prompt.
    pub persona_file: PathBuf,
    /// No first word in this time: the turn is stopped.
    pub first_word_timeout: Duration,
    /// The whole turn is stopped after this.
    pub turn_timeout: Duration,
}

/// The arguments of one turn (the prompt itself goes on standard input).
pub fn args(cfg: &ClaudeConfig) -> Vec<OsString> {
    let mut a: Vec<OsString> = [
        "-p",
        "--model",
        &cfg.model,
        "--effort",
        &cfg.effort,
        "--tools",
        "",
        "--safe-mode",
        "--strict-mcp-config",
        "--disable-slash-commands",
        "--no-session-persistence",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--system-prompt-file",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    a.push(cfg.persona_file.clone().into_os_string());
    a
}

/// True for a variable the child must not inherit: anything that could sign it in some
/// other way (and bill it), point it at another profile, or make it think it runs inside
/// Claude Code or Orca.
pub fn is_scrubbed(name: &OsStr) -> bool {
    let n = name.to_string_lossy().to_ascii_uppercase();
    if n == "CLAUDE_CODE_GIT_BASH_PATH" {
        return false; // where Git Bash is on Windows; harmless and sometimes needed
    }
    n.starts_with("ANTHROPIC_")
        || n.starts_with("ORCA_")
        || n.starts_with("CLAUDE_CODE_")
        || n.starts_with("AWS_BEARER_TOKEN")
        || matches!(
            n.as_str(),
            "CLAUDE_CONFIG_DIR"
                | "CLAUDECODE"
                | "CLAUDE_PID"
                | "CLAUDE_EFFORT"
                | "CLAUDE_AGENT_SDK_VERSION"
        )
}

/// The child's environment: the parent's without [`is_scrubbed`] names, plus
/// `CLAUDE_CONFIG_DIR` when the lane names a profile.
pub fn scrubbed_env(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
    config_dir: Option<&Path>,
) -> Vec<(OsString, OsString)> {
    let mut out: Vec<(OsString, OsString)> =
        vars.into_iter().filter(|(k, _)| !is_scrubbed(k)).collect();
    if let Some(d) = config_dir {
        out.push(("CLAUDE_CONFIG_DIR".into(), d.as_os_str().to_owned()));
    }
    out
}

/// `claude.exe` from the setting, else on PATH, else where its installer puts it.
pub fn find_claude(setting: &str) -> Option<PathBuf> {
    let s = setting.trim();
    if !s.is_empty() {
        let p = PathBuf::from(s);
        return p.is_file().then_some(p);
    }
    let exe = if cfg!(windows) {
        "claude.exe"
    } else {
        "claude"
    };
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let p = dir.join(exe);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    let p = PathBuf::from(home).join(".local").join("bin").join(exe);
    p.is_file().then_some(p)
}

/// The plan lane.
pub struct ClaudeCli {
    pub cfg: ClaudeConfig,
}

impl ClaudeCli {
    pub fn new(cfg: ClaudeConfig) -> Self {
        Self { cfg }
    }

    /// `claude auth status`, as the companion's log line: signed in or not, and the plan.
    /// Never the account's e-mail address.
    pub fn auth_status(&self) -> Result<AuthStatus, String> {
        let mut cmd = Command::new(&self.cfg.exe);
        cmd.args(["auth", "status"])
            .current_dir(&self.cfg.workspace)
            .env_clear()
            .envs(scrubbed_env(
                std::env::vars_os(),
                self.cfg.config_dir.as_deref(),
            ))
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(crate::sys::CREATE_NO_WINDOW);
        }
        let out = cmd
            .output()
            .map_err(|e| format!("could not run claude: {e}"))?;
        AuthStatus::parse(&String::from_utf8_lossy(&out.stdout))
    }
}

/// What `claude auth status` says, minus anything personal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthStatus {
    pub logged_in: bool,
    /// "claude.ai" for a plan login.
    pub method: String,
    /// "max", "pro", ...
    pub plan: String,
}

impl AuthStatus {
    pub fn parse(json: &str) -> Result<Self, String> {
        let v: serde_json::Value =
            serde_json::from_str(json.trim()).map_err(|e| format!("auth status: {e}"))?;
        Ok(AuthStatus {
            logged_in: v["loggedIn"].as_bool().unwrap_or(false),
            method: v["authMethod"].as_str().unwrap_or("").to_owned(),
            plan: v["subscriptionType"].as_str().unwrap_or("").to_owned(),
        })
    }

    /// Signed in with a plan login (not an API key or a cloud provider).
    pub fn on_plan(&self) -> bool {
        self.logged_in && self.method == "claude.ai"
    }
}

/// Flags shared by the turn's threads.
#[derive(Default)]
struct Flags {
    cancelled: AtomicBool,
    timed_out: AtomicBool,
}

struct Running {
    child: Arc<Mutex<Child>>,
    job: Option<crate::sys::Job>,
}

impl Running {
    fn kill(&self) {
        if let Some(j) = &self.job {
            j.terminate();
        }
        if let Ok(mut c) = self.child.lock() {
            let _ = c.kill();
        }
    }
}

impl Provider for ClaudeCli {
    fn label(&self) -> String {
        format!("Claude ({})", self.cfg.model)
    }

    fn start(&self, prompt: String, mut sink: Sink) -> Result<TurnHandle, Failure> {
        let cfg = &self.cfg;
        let _ = std::fs::create_dir_all(&cfg.workspace);
        let mut cmd = Command::new(&cfg.exe);
        cmd.args(args(cfg))
            .current_dir(&cfg.workspace)
            .env_clear()
            .envs(scrubbed_env(std::env::vars_os(), cfg.config_dir.as_deref()))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(crate::sys::CREATE_NO_WINDOW);
        }
        let started = Instant::now();
        let mut child = cmd.spawn().map_err(|e| {
            Failure::NotInstalled(format!("could not start {}: {e}", cfg.exe.display()))
        })?;
        let job = match crate::sys::Job::new().and_then(|j| j.assign(&child).map(|()| j)) {
            Ok(j) => Some(j),
            Err(e) => {
                log::warn!("brain: no job object for claude ({e}); cancel kills only the child");
                None
            }
        };
        let mut stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let mut stderr = child.stderr.take().expect("piped stderr");
        let running = Arc::new(Running {
            child: Arc::new(Mutex::new(child)),
            job,
        });
        let flags = Arc::new(Flags::default());

        // The prompt, then end of input (claude waits 3 s for input on an open, empty one).
        std::thread::spawn(move || {
            let _ = stdin.write_all(prompt.as_bytes());
            drop(stdin);
        });
        // The last of standard error, for the log when a run fails.
        let err_tail = Arc::new(Mutex::new(String::new()));
        {
            let err_tail = err_tail.clone();
            std::thread::spawn(move || {
                let mut buf = String::new();
                let _ = stderr.read_to_string(&mut buf);
                let tail: String = buf
                    .chars()
                    .rev()
                    .take(400)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                *err_tail.lock().expect("stderr lock") = tail;
            });
        }

        // The watchdog: no first word in time, or the whole turn too long, ends the run.
        let (ping_tx, ping_rx) = mpsc::channel::<()>();
        {
            let (running, flags) = (running.clone(), flags.clone());
            let (first, whole) = (cfg.first_word_timeout, cfg.turn_timeout);
            std::thread::spawn(move || {
                let first_word = ping_rx.recv_timeout(first);
                if let Err(RecvTimeoutError::Timeout) = first_word {
                    flags.timed_out.store(true, Ordering::SeqCst);
                    running.kill();
                    return;
                }
                let left = whole.saturating_sub(started.elapsed());
                // A second ping (or the reader hanging up) means the run is over.
                if let Err(RecvTimeoutError::Timeout) = ping_rx.recv_timeout(left) {
                    flags.timed_out.store(true, Ordering::SeqCst);
                    running.kill();
                }
            });
        }

        let (r2, f2) = (running.clone(), flags.clone());
        std::thread::Builder::new()
            .name("brain-claude".into())
            .spawn(move || {
                let mut text = String::new();
                let mut model = String::new();
                let mut first_word_ms: Option<u64> = None;
                let mut limits: Option<Limits> = None;
                let mut api_error: Option<(String, String, Option<u64>)> = None;
                let mut result = None;
                for line in BufReader::new(stdout).lines() {
                    let Ok(line) = line else { break };
                    match stream::parse_line(&line) {
                        Item::Init { model: m, api_key_source, version } => {
                            if api_key_source != "none" {
                                // Signed in some other way than the plan: stop before a
                                // single word is used.
                                log::error!(
                                    "brain: claude is signed in with {api_key_source}, not the plan login; turn stopped"
                                );
                                r2.kill();
                                sink(BrainEvent::Failed(Failure::WrongSignIn(api_key_source)));
                                return;
                            }
                            log::info!("brain: claude {version}, {m}, plan login");
                            model = m.clone();
                            sink(BrainEvent::Started { model: m });
                        }
                        Item::Delta(t) => {
                            if first_word_ms.is_none() {
                                first_word_ms = Some(started.elapsed().as_millis() as u64);
                                let _ = ping_tx.send(());
                            }
                            text.push_str(&t);
                            sink(BrainEvent::Delta(t));
                        }
                        Item::Limits(l) => limits = Some(l),
                        Item::ApiError { error, message, resets_at } => {
                            api_error = Some((error, message, resets_at))
                        }
                        Item::Result(r) => {
                            result = Some(r);
                            break;
                        }
                        Item::Other => {}
                    }
                }
                let _ = ping_tx.send(());
                let _ = ping_tx.send(());
                let total_ms = started.elapsed().as_millis() as u64;
                let cancelled = f2.cancelled.load(Ordering::SeqCst);
                let timed_out = f2.timed_out.load(Ordering::SeqCst);
                if let (Some(r), false, false) = (&result, cancelled, timed_out) {
                    // The answer is complete: report it now, then let the program exit by
                    // itself (it takes most of a second) and reap it.
                    sink(if r.is_error {
                        classify(r, api_error, limits.as_ref()).into()
                    } else {
                        BrainEvent::Done(TurnDone {
                            text: if text.is_empty() { r.text.clone() } else { text },
                            model,
                            usage: r.usage,
                            cost_usd: r.cost_usd,
                            first_word_ms: first_word_ms.unwrap_or(total_ms),
                            total_ms,
                            limits,
                        })
                    });
                    let mut c = r2.child.lock().expect("child lock");
                    let end = Instant::now() + Duration::from_millis(3000);
                    loop {
                        match c.try_wait() {
                            Ok(Some(_)) => break,
                            Ok(None) if Instant::now() < end => {
                                std::thread::sleep(Duration::from_millis(25))
                            }
                            _ => {
                                let _ = c.kill();
                                let _ = c.wait();
                                break;
                            }
                        }
                    }
                    return;
                }
                // Cancelled, timed out or broken off: make sure it is gone, and reap it.
                let code = {
                    let mut c = r2.child.lock().expect("child lock");
                    let _ = c.kill();
                    c.wait().ok().and_then(|s| s.code())
                };
                let event: BrainEvent = if cancelled {
                    Failure::Cancelled { partial: text }.into()
                } else if timed_out {
                    if first_word_ms.is_none() {
                        Failure::NoAnswer.into()
                    } else {
                        Failure::Crashed("the answer took too long".into()).into()
                    }
                } else {
                    // Standard error closes with the process; give its reader a moment.
                    std::thread::sleep(Duration::from_millis(50));
                    let tail = err_tail.lock().map(|s| s.clone()).unwrap_or_default();
                    Failure::Crashed(format!(
                        "claude ended without an answer (exit {}){}",
                        code.map_or_else(|| "?".into(), |c| c.to_string()),
                        if tail.trim().is_empty() { String::new() } else { format!(": {}", tail.trim()) }
                    ))
                    .into()
                };
                sink(event);
            })
            .expect("brain reader thread");

        let cancel = {
            let (running, flags) = (running, flags);
            Box::new(move || {
                flags.cancelled.store(true, Ordering::SeqCst);
                running.kill();
            }) as Box<dyn Fn() + Send + Sync>
        };
        Ok(TurnHandle::new(cancel))
    }
}

/// Why a run that ended with an error failed.
fn classify(
    r: &stream::RunResult,
    api_error: Option<(String, String, Option<u64>)>,
    limits: Option<&Limits>,
) -> Failure {
    let (error, message, resets) = api_error.unwrap_or_default();
    let message = if message.is_empty() {
        r.text.clone()
    } else {
        message
    };
    let limited = r.api_error.as_deref() == Some("usage_limit_reached")
        || r.api_error_status == Some(429)
        || error == "rate_limit";
    if limited {
        let resets_at = resets.or_else(|| {
            limits
                .filter(|l| l.status == "rejected")
                .and_then(|l| l.resets_at)
        });
        return Failure::Limit { resets_at, message };
    }
    let unsigned = r.api_error.as_deref() == Some("no_credential")
        || r.api_error_status == Some(401)
        || error == "authentication_failed";
    if unsigned {
        return Failure::NotSignedIn(message);
    }
    Failure::Api(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_is_the_checked_one() {
        let cfg = ClaudeConfig {
            exe: "claude.exe".into(),
            model: "haiku".into(),
            effort: "low".into(),
            config_dir: None,
            workspace: "ws".into(),
            persona_file: "persona.md".into(),
            first_word_timeout: Duration::from_secs(20),
            turn_timeout: Duration::from_secs(90),
        };
        let a: Vec<String> = args(&cfg)
            .iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        let joined = a.join(" ");
        for want in [
            "-p",
            "--model haiku",
            "--effort low",
            "--tools  --safe-mode",
            "--strict-mcp-config",
            "--disable-slash-commands",
            "--no-session-persistence",
            "--output-format stream-json --verbose --include-partial-messages",
            "--system-prompt-file persona.md",
        ] {
            assert!(joined.contains(want), "missing {want:?} in {joined:?}");
        }
        assert!(
            !a.iter().any(|x| x == "--bare"),
            "bare mode never reads the plan login"
        );
        assert!(!a.iter().any(|x| x.contains("dangerously")));
    }

    #[test]
    fn the_environment_is_scrubbed() {
        let parent: Vec<(OsString, OsString)> = [
            ("PATH", "C:\\bin"),
            ("ANTHROPIC_API_KEY", "sk-ant-x"),
            ("ANTHROPIC_AUTH_TOKEN", "t"),
            ("anthropic_base_url", "http://x"),
            ("CLAUDE_CONFIG_DIR", "C:\\orca\\profile"),
            ("CLAUDECODE", "1"),
            ("CLAUDE_CODE_ENTRYPOINT", "sdk"),
            ("CLAUDE_CODE_GIT_BASH_PATH", "C:\\git\\bash.exe"),
            ("ORCA_ENVIRONMENT", "x"),
            ("ORCA_PAIRING_CODE", "y"),
            ("USERPROFILE", "C:\\Users\\o"),
        ]
        .iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)))
        .collect();
        let names = |env: &[(OsString, OsString)]| -> Vec<String> {
            env.iter()
                .map(|(k, _)| k.to_string_lossy().into_owned())
                .collect()
        };
        let env = scrubbed_env(parent.clone(), None);
        assert_eq!(
            names(&env),
            ["PATH", "CLAUDE_CODE_GIT_BASH_PATH", "USERPROFILE"]
        );
        let env = scrubbed_env(parent, Some(Path::new("D:\\profile")));
        let last = env.last().unwrap();
        assert_eq!(
            last,
            &(
                OsString::from("CLAUDE_CONFIG_DIR"),
                OsString::from("D:\\profile")
            )
        );
        assert_eq!(
            env.iter().filter(|(k, _)| k == "CLAUDE_CONFIG_DIR").count(),
            1
        );
    }

    #[test]
    fn auth_status_is_read_without_personal_details() {
        let s = AuthStatus::parse(
            r#"{"loggedIn":true,"authMethod":"claude.ai","email":"x@y","subscriptionType":"max"}"#,
        )
        .unwrap();
        assert!(s.on_plan());
        assert_eq!(s.plan, "max");
        let k = AuthStatus::parse(r#"{"loggedIn":true,"authMethod":"api_key"}"#).unwrap();
        assert!(!k.on_plan());
        assert!(AuthStatus::parse("nope").is_err());
    }
}
