//! A stand-in for `llama-server.exe`, for this crate's tests only (never shipped or run by
//! the core). It takes the real server's `--port` and `--api-key-file`, says it is loading
//! for a while, then streams a fixed answer the way llama-server does (chunked
//! server-sent events). Settings come from `fake-llama.json` next to its own exe:
//!
//! ```json
//! { "load_ms": 200, "words": ["Fifty", "-one."], "word_ms": 10, "hang_after": null,
//!   "exit_after_ms": null }
//! ```
//!
//! It writes `started.jsonl` there (one line per start: its pid, port, whether the key file
//! held a key, and its priority class) and `calls.jsonl` (each request's body).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

fn main() {
    let dir: PathBuf = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| ".".into());
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1).cloned())
    };
    let port: u16 = arg("--port").and_then(|p| p.parse().ok()).unwrap_or(0);
    let key = arg("--api-key-file")
        .and_then(|f| std::fs::read_to_string(f).ok())
        .map(|k| k.trim().to_owned())
        .unwrap_or_default();
    let cfg: Value = std::fs::read_to_string(dir.join("fake-llama.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    append(
        &dir.join("started.jsonl"),
        &json!({
            "pid": std::process::id(),
            "port": port,
            "has_key": !key.is_empty(),
            "host": arg("--host"),
            "priority": priority_class(),
        }),
    );
    if let Some(ms) = cfg["exit_after_ms"].as_u64() {
        std::thread::sleep(Duration::from_millis(ms));
        std::process::exit(3);
    }
    let listener = TcpListener::bind(("127.0.0.1", port)).expect("bind");
    let loaded_at = Instant::now() + Duration::from_millis(cfg["load_ms"].as_u64().unwrap_or(0));
    for s in listener.incoming().flatten() {
        let (cfg, key, dir) = (cfg.clone(), key.clone(), dir.clone());
        std::thread::spawn(move || serve(s, &cfg, &key, &dir, loaded_at));
    }
}

fn append(path: &std::path::Path, v: &Value) {
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{v}");
    }
}

#[cfg(windows)]
fn priority_class() -> u32 {
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn GetPriorityClass(h: isize) -> u32;
    }
    // SAFETY: plain Win32 calls on this process's pseudo-handle.
    unsafe { GetPriorityClass(GetCurrentProcess()) }
}

#[cfg(not(windows))]
fn priority_class() -> u32 {
    0
}

fn serve(s: TcpStream, cfg: &Value, key: &str, dir: &std::path::Path, loaded_at: Instant) {
    let mut r = BufReader::new(s.try_clone().expect("clone"));
    let mut line = String::new();
    if r.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let path = line.split_whitespace().nth(1).unwrap_or("").to_owned();
    let mut auth = String::new();
    let mut length = 0usize;
    loop {
        line.clear();
        if r.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let l = line.trim_end();
        if l.is_empty() {
            break;
        }
        if let Some((k, v)) = l.split_once(':') {
            match k.trim().to_ascii_lowercase().as_str() {
                "authorization" => auth = v.trim().to_owned(),
                "content-length" => length = v.trim().parse().unwrap_or(0),
                _ => {}
            }
        }
    }
    let mut body = vec![0u8; length];
    let _ = r.read_exact(&mut body);
    let mut w = s;
    let plain = |w: &mut TcpStream, status: &str, text: &str| {
        let _ = write!(
            w,
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{text}",
            text.len()
        );
    };
    if path == "/health" {
        if Instant::now() < loaded_at {
            plain(&mut w, "503 Service Unavailable", r#"{"error":"loading"}"#);
        } else {
            plain(&mut w, "200 OK", r#"{"status":"ok"}"#);
        }
        return;
    }
    if auth != format!("Bearer {key}") || key.is_empty() {
        plain(&mut w, "401 Unauthorized", r#"{"error":"invalid key"}"#);
        return;
    }
    append(
        &dir.join("calls.jsonl"),
        &serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null),
    );
    let _ = write!(
        w,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n"
    );
    let chunk = |w: &mut TcpStream, data: &str| -> std::io::Result<()> {
        let event = format!("data: {data}\n\n");
        write!(w, "{:x}\r\n{event}\r\n", event.len())?;
        w.flush()
    };
    let words: Vec<String> = cfg["words"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|w| w.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_else(|| vec!["Fifty".into(), "-one.".into()]);
    let hang_after = cfg["hang_after"].as_u64();
    let word_ms = cfg["word_ms"].as_u64().unwrap_or(0);
    for (i, word) in words.iter().enumerate() {
        if hang_after == Some(i as u64) {
            std::thread::sleep(Duration::from_secs(600));
        }
        let ev = json!({ "choices": [{ "index": 0, "delta": { "content": word } }] });
        if chunk(&mut w, &ev.to_string()).is_err() {
            return;
        }
        std::thread::sleep(Duration::from_millis(word_ms));
    }
    let usage = json!({ "choices": [], "usage": { "prompt_tokens": 25, "completion_tokens": words.len() } });
    let _ = chunk(&mut w, &usage.to_string());
    let _ = chunk(&mut w, "[DONE]");
    let _ = write!(w, "0\r\n\r\n");
}
