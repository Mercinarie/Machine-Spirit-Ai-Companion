//! Runs real turns through the plan lane and prints what came back, with timings:
//!
//! ```text
//! ms-brain-probe [--config-dir <claude profile>] [--model haiku] [--dir <brain folder>] "question" ["follow-up" ...]
//! ```
//!
//! Each question is one turn, asked in order through the same [`Brain`], so a follow-up
//! sees the earlier answer. The brain folder defaults to a fresh one under the temp folder.

use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use ms_brain::claude::{ClaudeCli, ClaudeConfig, find_claude};
use ms_brain::{Ask, Brain, BrainEvent, Files, Origin};

fn main() {
    let mut args = std::env::args().skip(1);
    let mut config_dir = None;
    let mut model = "haiku".to_owned();
    let mut dir = std::env::temp_dir().join(format!("ms-brain-probe-{}", std::process::id()));
    let mut questions = Vec::new();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--config-dir" => config_dir = args.next().map(Into::into),
            "--model" => model = args.next().unwrap_or(model),
            "--dir" => dir = args.next().map(Into::into).unwrap_or(dir),
            _ => questions.push(a),
        }
    }
    if questions.is_empty() {
        eprintln!(
            "usage: ms-brain-probe [--config-dir DIR] [--model M] [--dir DIR] \"question\" ..."
        );
        std::process::exit(2);
    }
    let Some(exe) = find_claude("") else {
        eprintln!("claude.exe not found");
        std::process::exit(3);
    };
    let files = Files::new(&dir);
    let cli = ClaudeCli::new(ClaudeConfig {
        exe,
        model,
        effort: "low".into(),
        config_dir,
        workspace: files.workspace(),
        persona_file: files.persona(),
        first_word_timeout: Duration::from_secs(20),
        turn_timeout: Duration::from_secs(90),
    });
    let _ = files.prepare();
    match cli.auth_status() {
        Ok(s) => println!(
            "auth: logged in {}, method {}, plan {}",
            s.logged_in, s.method, s.plan
        ),
        Err(e) => println!("auth: {e}"),
    }
    let brain = Brain::open(
        files,
        Arc::new(cli),
        Arc::new(|s: &str| s.to_owned()),
        now(),
    );
    for q in questions {
        let (tx, rx) = mpsc::channel();
        let t0 = Instant::now();
        println!("\n> {q}");
        let ask = Ask {
            text: q,
            origin: Origin::Voice,
            now_ms: now(),
            local_time: String::new(),
        };
        let _h = brain
            .ask(
                ask,
                Box::new(move |e| {
                    let _ = tx.send(e);
                }),
            )
            .expect("start");
        for e in rx {
            let ms = t0.elapsed().as_millis();
            match e {
                BrainEvent::Started { model } => println!("[{ms:>5} ms] started: {model}"),
                BrainEvent::Delta(t) => println!("[{ms:>5} ms] delta: {t:?}"),
                BrainEvent::Lane { kind, label } => {
                    println!("[{ms:>5} ms] lane: {} ({label})", kind.name())
                }
                BrainEvent::Notice(n) => println!("[{ms:>5} ms] notice: {n:?}"),
                BrainEvent::Done(d) => {
                    println!(
                        "[{ms:>5} ms] done: first word {} ms, total {} ms; tokens in {} cache-read {} cache-write {} out {} (total {}); list price ${:.5}; limits {:?}",
                        d.first_word_ms,
                        d.total_ms,
                        d.usage.input,
                        d.usage.cache_read,
                        d.usage.cache_write,
                        d.usage.output,
                        d.usage.total(),
                        d.cost_usd,
                        d.limits
                    );
                    break;
                }
                BrainEvent::Failed(f) => {
                    println!("[{ms:>5} ms] failed: {f:?}");
                    break;
                }
            }
        }
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
