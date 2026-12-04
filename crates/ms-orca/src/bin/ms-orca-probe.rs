//! `ms-orca-probe`: try the Orca link from a terminal.
//!
//! ```text
//! ms-orca-probe watch [--minutes <n>] [--json]
//!     Polls like the companion does and prints each announcement as it would fire.
//!     Prints nothing while nothing changes.
//! ms-orca-probe send --dry-run [--test] "<text>"
//!     Looks up the Home Chat (a read) and prints the exact command, without sending.
//! ms-orca-probe send --live [--test] "<text>"
//!     Really sends. Without --test the text is marked [voice].
//! Common: [--orca <path to orca.exe>] [--bot <name>]
//! ```

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ms_orca::{OrcaConfig, OrcaError, Runner, SendKind, Sender, Watcher, find_orca_exe};

const USAGE: &str = "usage:
  ms-orca-probe watch [--minutes <n>] [--json]
  ms-orca-probe send (--dry-run|--live) [--test] \"<text>\"
  common: [--orca <path to orca.exe>] [--bot <name>]";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(args) {
        Ok(()) => {}
        Err(msg) => {
            eprintln!("ms-orca-probe: {msg}");
            std::process::exit(2);
        }
    }
}

fn run(args: Vec<String>) -> Result<(), String> {
    let mut config = OrcaConfig { exe: find_orca_exe(), ..Default::default() };
    let mut cmd = None;
    let mut minutes: Option<f64> = None;
    let mut json = false;
    let mut dry = false;
    let mut live = false;
    let mut kind = SendKind::Voice;
    let mut text: Option<String> = None;
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--orca" => config.exe = it.next().ok_or("--orca needs a path")?.into(),
            "--bot" => config.bot = it.next().ok_or("--bot needs a name")?,
            "--minutes" => {
                minutes = Some(it.next().ok_or("--minutes needs a number")?.parse().map_err(|_| "--minutes needs a number")?)
            }
            "--json" => json = true,
            "--dry-run" => dry = true,
            "--live" => live = true,
            "--test" => kind = SendKind::Test,
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            "watch" | "send" if cmd.is_none() => cmd = Some(a),
            s if s.starts_with("--") => return Err(format!("unknown option {s}\n{USAGE}")),
            _ if text.is_none() => text = Some(a),
            _ => return Err(format!("one text only; put it in quotes\n{USAGE}")),
        }
    }
    match cmd.as_deref() {
        Some("watch") => watch(config, minutes, json),
        Some("send") => {
            let text = text.ok_or(format!("send needs a text\n{USAGE}"))?;
            if dry == live {
                return Err(format!("send needs exactly one of --dry-run or --live\n{USAGE}"));
            }
            send(config, kind, &text, dry)
        }
        _ => Err(USAGE.into()),
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn clock(ms: u64) -> String {
    let s = (ms / 1000) % 86_400;
    format!("{:02}:{:02}:{:02}Z", s / 3600, (s / 60) % 60, s % 60)
}

fn watch(config: OrcaConfig, minutes: Option<f64>, json: bool) -> Result<(), String> {
    eprintln!("watching bot '{}' with {} (Ctrl+C to stop)", config.bot, config.exe.display());
    let mut w = Watcher::new(Runner::new(config), None);
    let stop = minutes.map(|m| Instant::now() + Duration::from_secs_f64(m * 60.0));
    let mut first = true;
    loop {
        let t = now_ms();
        match w.poll_updates(t) {
            Ok(updates) => {
                if first {
                    let s = w.snapshot().expect("a poll records a snapshot");
                    eprintln!("{} first poll: snapshot recorded ({} items, {} work); quiet from here unless something changes", clock(t), s.items.len(), s.work.len());
                    first = false;
                }
                for u in updates {
                    if json {
                        println!("{}", serde_json::to_string(&u).unwrap_or_default());
                    } else {
                        let a = &u.announcement;
                        let mut tags = Vec::new();
                        if let Some(i) = a.item {
                            tags.push(format!("item {i}"));
                        }
                        if let Some(d) = &a.dispatch {
                            tags.push(d.clone());
                        }
                        println!("{} [{}] {}  ({})", clock(t), a.mood.as_str(), a.text, tags.join(", "));
                        if let Some(d) = &u.detail {
                            for line in d.lines() {
                                println!("        {line}");
                            }
                        }
                    }
                }
            }
            Err(OrcaError::Unreachable) => eprintln!("{} Orca is not reachable; next try in 60 s", clock(t)),
            Err(e) => eprintln!("{} poll failed: {e}", clock(t)),
        }
        let next = w.next_interval();
        if stop.is_some_and(|s| Instant::now() + next > s) {
            eprintln!("{} done", clock(now_ms()));
            return Ok(());
        }
        std::thread::sleep(next);
    }
}

fn send(config: OrcaConfig, kind: SendKind, text: &str, dry: bool) -> Result<(), String> {
    let exe = config.exe.clone();
    let sender = Sender::new(Runner::new(config));
    if dry {
        let chat = sender.home_chat().map_err(|e| e.to_string())?;
        let args = sender.dry_run_kind(kind, &chat, text);
        if args.is_empty() {
            return Err("that text would not be sent (empty or too long)".into());
        }
        println!("{}", exe.display());
        for a in args {
            println!("  {a:?}");
        }
        return Ok(());
    }
    let r = sender.send(kind, text).map_err(|e| e.to_string())?;
    println!("{}", serde_json::to_string_pretty(&r.raw).unwrap_or_default());
    eprintln!("sent to chat {} (request id {:?})", r.chat_id, r.request_id);
    Ok(())
}
