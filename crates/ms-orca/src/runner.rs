//! Running `orca.exe` the way plan section 3 says: the exe itself (never `orca.cmd`),
//! arguments as a list with no shell, a hidden window, a timeout, and the two variables
//! that would point it at another Orca removed from its environment.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::{OrcaConfig, OrcaError};

/// Variables removed from the child's environment, so it always talks to this PC's Orca.
pub const REMOVED_ENV: [&str; 2] = ["ORCA_ENVIRONMENT", "ORCA_PAIRING_CODE"];

/// Windows `CREATE_NO_WINDOW`: the child gets no console window.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Runs `orca.exe` with arguments as a list, no shell, hidden window, a timeout, and
/// `ORCA_ENVIRONMENT` / `ORCA_PAIRING_CODE` removed from the child's environment.
#[derive(Debug, Clone)]
pub struct Runner {
    pub config: OrcaConfig,
}

impl Runner {
    pub fn new(config: OrcaConfig) -> Self {
        Self { config }
    }

    /// The command [`Runner::run_json`] would start, not yet started. Exposed so tests can
    /// check the environment and the argument list without running anything.
    pub fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(&self.config.exe);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for name in REMOVED_ENV {
            cmd.env_remove(name);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd
    }

    /// Runs one call that ends in `--json` and returns the whole parsed answer
    /// (`{"id":…,"ok":true,"result":{…}}`). An answer with `"ok": false` becomes
    /// [`OrcaError::Refused`]; use [`result_of`] to get at `result`.
    pub fn run_json(&self, args: &[&str]) -> Result<Value, OrcaError> {
        let out = self.run_raw(args)?;
        parse_answer(&out.stdout, out.code, &out.stderr)
    }

    /// `orca.exe status --json` → `result.runtime.reachable`. Any failure counts as
    /// not reachable.
    pub fn reachable(&self) -> bool {
        self.run_json(&["status", "--json"])
            .ok()
            .and_then(|v| v.pointer("/result/runtime/reachable").and_then(Value::as_bool))
            .unwrap_or(false)
    }

    fn run_raw(&self, args: &[&str]) -> Result<RawOutput, OrcaError> {
        // One line per call, command words only (never the sent text), so Lane G's
        // measure.ps1 can count calls in core.log (none while gaming).
        log::debug!(target: "orca", "orca call: {}", args.iter().take(3).take_while(|a| !a.starts_with("--") && !a.starts_with("orca_session_id:")).copied().collect::<Vec<_>>().join(" "));
        let mut child = self.command(args).spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                OrcaError::NotFound(self.config.exe.clone())
            } else {
                OrcaError::Failed { code: None, stderr: format!("could not start orca.exe: {e}") }
            }
        })?;
        // Read both pipes on their own threads so a chatty child cannot block on a full
        // pipe while we wait for it.
        let mut so = child.stdout.take().expect("stdout is piped");
        let mut se = child.stderr.take().expect("stderr is piped");
        let t_out = std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = so.read_to_end(&mut b);
            b
        });
        let t_err = std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = se.read_to_end(&mut b);
            b
        });
        let deadline = Instant::now() + self.config.timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(OrcaError::Timeout);
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(e) => {
                    let _ = child.kill();
                    return Err(OrcaError::Failed { code: None, stderr: e.to_string() });
                }
            }
        };
        let stdout = t_out.join().unwrap_or_default();
        let stderr = t_err.join().unwrap_or_default();
        Ok(RawOutput {
            code: status.code(),
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        })
    }
}

struct RawOutput {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

/// Turns one call's output into the parsed answer, or the right error.
fn parse_answer(stdout: &str, code: Option<i32>, stderr: &str) -> Result<Value, OrcaError> {
    let parsed: Option<Value> = serde_json::from_str(stdout.trim()).ok();
    match parsed {
        Some(v) if v.get("ok").and_then(Value::as_bool) == Some(true) => Ok(v),
        Some(v) if v.get("ok").and_then(Value::as_bool) == Some(false) => {
            let code = v.pointer("/error/code").and_then(Value::as_str).unwrap_or("unknown");
            let message = v.pointer("/error/message").and_then(Value::as_str).unwrap_or("");
            Err(OrcaError::Refused { code: code.to_owned(), message: message.to_owned(), raw: v })
        }
        Some(_) if code == Some(0) => {
            Err(OrcaError::BadJson("the answer has no \"ok\" field".into()))
        }
        None if code == Some(0) => Err(OrcaError::BadJson(snippet(stdout))),
        _ => Err(OrcaError::Failed {
            code,
            stderr: if stderr.trim().is_empty() { snippet(stdout) } else { snippet(stderr) },
        }),
    }
}

fn snippet(s: &str) -> String {
    let s = s.trim();
    let cut: String = s.chars().take(300).collect();
    if cut.len() < s.len() { format!("{cut}…") } else { cut }
}

/// `answer.result`, or [`OrcaError::BadJson`] when it is missing.
pub fn result_of(answer: &Value) -> Result<&Value, OrcaError> {
    answer.get("result").ok_or_else(|| OrcaError::BadJson("the answer has no \"result\"".into()))
}

/// Where `orca.exe` is: the usual per-user install, else whatever `orca.exe` is on PATH.
/// The core keeps the answer in its settings (plan section 2.7).
pub fn find_orca_exe() -> PathBuf {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let p = Path::new(&local).join(r"Programs\orca\resources\bin\orca.exe");
        if p.is_file() {
            return p;
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let p = dir.join("orca.exe");
            if p.is_file() {
                return p;
            }
        }
    }
    PathBuf::from("orca.exe")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_is_the_exe_with_list_args_and_a_clean_environment() {
        let r = Runner::new(OrcaConfig { exe: "C:/x/orca.exe".into(), ..Default::default() });
        let cmd = r.command(&["agent", "send", "orca_session_id:abc", "[voice] a \"b\" && c", "--json"]);
        assert_eq!(cmd.get_program(), "C:/x/orca.exe");
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args[3], "[voice] a \"b\" && c", "the text is one argument, untouched");
        assert_eq!(args.len(), 5);
        let removed: Vec<_> = cmd
            .get_envs()
            .filter(|(_, v)| v.is_none())
            .map(|(k, _)| k.to_string_lossy().into_owned())
            .collect();
        for name in REMOVED_ENV {
            assert!(removed.iter().any(|k| k.eq_ignore_ascii_case(name)), "{name} must be removed");
        }
    }

    #[test]
    fn answers_map_to_results_and_errors() {
        let ok = parse_answer(r#"{"id":"1","ok":true,"result":{"x":1}}"#, Some(0), "").unwrap();
        assert_eq!(result_of(&ok).unwrap()["x"], 1);

        let refused = r#"{"id":"local","ok":false,"error":{"code":"invalid_argument","message":"No bot named X"}}"#;
        match parse_answer(refused, Some(1), "") {
            Err(OrcaError::Refused { code, message, .. }) => {
                assert_eq!(code, "invalid_argument");
                assert_eq!(message, "No bot named X");
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(parse_answer("not json", Some(0), ""), Err(OrcaError::BadJson(_))));
        assert!(matches!(
            parse_answer("", Some(5), "boom"),
            Err(OrcaError::Failed { code: Some(5), .. })
        ));
    }
}
