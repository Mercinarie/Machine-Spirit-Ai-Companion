//! A stand-in for `claude.exe`, for this crate's tests only (never shipped or run by the
//! core). It reads standard input to the end (the prompt), then plays a recorded stream.
//! Settings come from `fake-claude.json` next to its own exe:
//!
//! ```json
//! { "stream_file": "answer.jsonl", "first_delay_ms": 0, "line_delay_ms": 0,
//!   "hang_after_lines": null, "exit": 0, "stderr": "" }
//! ```
//!
//! Every call is appended to `calls.jsonl` there: the arguments, the working folder, the
//! prompt, and which sign-in variables reached it.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};

fn main() {
    let dir: PathBuf = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| ".".into());
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut prompt = String::new();
    let _ = std::io::stdin().read_to_string(&mut prompt);

    let watched = [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "CLAUDECODE",
        "ORCA_ENVIRONMENT",
        "CLAUDE_CODE_ENTRYPOINT",
    ];
    let leaked: Vec<&str> = watched
        .into_iter()
        .filter(|n| std::env::var_os(n).is_some())
        .collect();
    let cwd = std::env::current_dir()
        .map(|d| d.display().to_string())
        .unwrap_or_default();
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("calls.jsonl"))
    {
        let call = json!({
            "args": args,
            "cwd": cwd,
            "prompt": prompt,
            "leaked_env": leaked,
            "config_dir": std::env::var("CLAUDE_CONFIG_DIR").ok(),
            "pid": std::process::id(),
        });
        let _ = writeln!(f, "{call}");
    }

    let cfg: Value = std::fs::read_to_string(dir.join("fake-claude.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    let wait = |k: &str| {
        if let Some(ms) = cfg[k].as_u64() {
            std::thread::sleep(Duration::from_millis(ms));
        }
    };
    wait("first_delay_ms");
    let stream = cfg["stream_file"]
        .as_str()
        .and_then(|f| std::fs::read_to_string(dir.join(f)).ok())
        .unwrap_or_default();
    let hang_after = cfg["hang_after_lines"].as_u64();
    let mut out = std::io::stdout().lock();
    for (i, line) in stream.lines().enumerate() {
        if hang_after == Some(i as u64) {
            let _ = out.flush();
            std::thread::sleep(Duration::from_secs(600));
        }
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
        wait("line_delay_ms");
    }
    if let Some(e) = cfg["stderr"].as_str() {
        eprint!("{e}");
    }
    std::process::exit(cfg["exit"].as_i64().unwrap_or(0) as i32);
}
