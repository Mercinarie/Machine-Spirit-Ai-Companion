//! `ms-gaming-probe`: runs the gaming detector and prints each change with its reason.
//!
//! ```text
//! ms-gaming-probe [--verbose] [--for <seconds>] [--extra-folder <path>]... [--ignore <name>]...
//! ms-gaming-probe --folders
//! ```
//!
//! - `--verbose` prints every tick's four signals, not just the changes, and a full-screen
//!   program on another monitor (which does not count).
//! - `--for <seconds>` stops after that long and prints the probe's own CPU use.
//! - `--folders` lists the game folders found on this PC and exits.

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use ms_gaming::{Detector, GamingSettings, TICK};

fn usage() -> ! {
    eprintln!(
        "usage: ms-gaming-probe [--verbose] [--for <seconds>] [--extra-folder <path>]... [--ignore <name>]...\n       ms-gaming-probe --folders"
    );
    std::process::exit(2);
}

fn main() {
    let mut settings = GamingSettings::default();
    let (mut verbose, mut list_folders, mut run_for) = (false, false, None::<Duration>);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--verbose" | "-v" => verbose = true,
            "--folders" => list_folders = true,
            "--for" => {
                let s: f64 = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or_else(|| usage());
                run_for = Some(Duration::from_secs_f64(s));
            }
            "--extra-folder" => settings
                .extra_game_folders
                .push(PathBuf::from(args.next().unwrap_or_else(|| usage()))),
            "--ignore" => settings
                .ignore_programs
                .push(args.next().unwrap_or_else(|| usage())),
            _ => usage(),
        }
    }

    if list_folders {
        for f in ms_gaming::game_folders(&settings) {
            println!("{:<11} {}", f.source, f.path);
        }
        return;
    }

    let start = Instant::now();
    let stamp = move || format!("[{:>7.1}s]", start.elapsed().as_secs_f64());
    println!(
        "{} start: desktop (tick {} s, leave after {} s quiet)",
        stamp(),
        TICK.as_secs(),
        ms_gaming::LEAVE_AFTER.as_secs()
    );

    if verbose {
        // Own loop, so each tick's signals can be shown.
        ms_gaming::quiet_current_thread();
        let mut det = Detector::new(settings);
        loop {
            let change = det.tick(Instant::now());
            let s = det.last_signals();
            let show = |o: &Option<String>| o.clone().unwrap_or_else(|| "-".into());
            println!(
                "{} {:<7} windows={} full-screen={} steam={} game-folder={} other-monitor={}",
                stamp(),
                det.mode().to_string(),
                show(&s.windows_busy),
                show(&s.full_screen),
                show(&s.steam_app),
                show(&s.game_process),
                show(&s.other_monitor)
            );
            if let Some(c) = change {
                println!("{} CHANGE -> {} ({})", stamp(), c.mode, c.reason);
            }
            if run_for.is_some_and(|d| start.elapsed() >= d) {
                break;
            }
            std::thread::sleep(TICK);
        }
    } else {
        // The same path the core uses.
        let handle = ms_gaming::spawn(settings, move |c| {
            println!("{} {} ({})", stamp(), c.mode, c.reason);
        });
        match run_for {
            Some(d) => std::thread::sleep(d),
            None => {
                // Run until killed (Ctrl+C).
                let (_tx, rx) = mpsc::channel::<()>();
                let _ = rx.recv();
            }
        }
        handle.stop();
    }

    let cpu = ms_gaming::process_cpu_time();
    let wall = start.elapsed();
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let one_core = 100.0 * cpu.as_secs_f64() / wall.as_secs_f64();
    println!(
        "cpu: {:.0} ms in {:.0} s = {:.4}% of one core, {:.5}% of the whole CPU ({} logical cores)",
        cpu.as_secs_f64() * 1000.0,
        wall.as_secs_f64(),
        one_core,
        one_core / cores as f64,
        cores
    );
}
