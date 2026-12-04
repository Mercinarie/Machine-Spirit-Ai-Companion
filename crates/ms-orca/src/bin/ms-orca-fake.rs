//! A stand-in for `orca.exe`, for this crate's tests only (never shipped or run by the
//! core). It reads `fake-orca.json` next to its own exe:
//!
//! ```json
//! { "rules": [ { "args_prefix": ["bot", "item", "list"], "stdout_file": "items.json",
//!                "exit": 0, "sleep_ms": 0 } ],
//!   "default": { "stdout": "", "exit": 9 } }
//! ```
//!
//! The first rule whose `args_prefix` starts the argument list wins. `stdout` is printed
//! as is; `stdout_file` is read from the same folder. Every call is appended to
//! `calls.jsonl` there, with its arguments and whether `ORCA_ENVIRONMENT` or
//! `ORCA_PAIRING_CODE` reached it.

use std::io::Write;
use std::path::PathBuf;

use serde_json::{Value, json};

fn main() {
    let dir: PathBuf = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| ".".into());
    let args: Vec<String> = std::env::args().skip(1).collect();

    let leaked: Vec<&str> = ["ORCA_ENVIRONMENT", "ORCA_PAIRING_CODE"]
        .into_iter()
        .filter(|n| std::env::var_os(n).is_some())
        .collect();
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("calls.jsonl")) {
        let _ = writeln!(f, "{}", json!({ "args": args, "leaked_env": leaked }));
    }

    let config: Value = std::fs::read_to_string(dir.join("fake-orca.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    let rule = config["rules"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| {
            let prefix: Vec<&str> = r["args_prefix"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            prefix.len() <= args.len() && prefix.iter().zip(&args).all(|(p, a)| p == a)
        })
        .unwrap_or(&config["default"]);

    if let Some(ms) = rule["sleep_ms"].as_u64() {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
    let out = match rule["stdout_file"].as_str() {
        Some(f) => std::fs::read_to_string(dir.join(f)).unwrap_or_default(),
        None => rule["stdout"].as_str().unwrap_or("").to_owned(),
    };
    print!("{out}");
    if let Some(e) = rule["stderr"].as_str() {
        eprint!("{e}");
    }
    std::process::exit(rule["exit"].as_i64().unwrap_or(9) as i32);
}
