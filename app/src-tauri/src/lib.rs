//! Machine Spirit core (plan Lane B): the always-on program. It makes and destroys the
//! body window, runs the queue, tray, hotkey, settings and start-up, and wires the other
//! lanes' crates together.
//!
//! - `core`: the state machine as plain Rust (tested without windows).
//! - `queue`: the waiting line, merging and the roundup wording.
//! - `shell`: carries out the core's effects with Tauri and the other crates.
//! - `body_window`, `hit`: the window and its click-through.
//! - `settings`, `logging`: files under `%LOCALAPPDATA%\MachineSpirit`.
//! - `guard`: brings the core back if it is killed.
//! - `inject`: the `--inject <file.jsonl>` debug feed.
//! - `say_something`: the lines of the tray's "Say something".

pub mod body_window;
pub mod cli;
pub mod core;
pub mod guard;
pub mod hit;
pub mod inject;
pub mod logging;
pub mod promote;
pub mod queue;
pub mod say_something;
pub mod settings;
pub mod shell;
pub mod tray;

use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use ms_protocol::HitRect;
use tauri::{RunEvent, State};
use tauri_plugin_global_shortcut::{GlobalShortcutExt as _, ShortcutState};

use crate::core::{BodyCmd, Core, Input};
use crate::queue::Timing;
use crate::settings::Settings;
use crate::shell::{Msg, Shared};

type S<'a> = State<'a, Arc<Shared>>;

// Body to core commands (plan section 2.3).

#[tauri::command]
fn body_ready(app: tauri::AppHandle, s: S) {
    // The side first, so the first slide-in already comes from its own edge.
    shell::send_side(&app, &s);
    s.input(Input::Body(BodyCmd::Ready));
}

#[tauri::command]
fn dismiss(s: S, id: String) {
    s.input(Input::Body(BodyCmd::Dismiss(id)));
}

#[tauri::command]
fn cancel_send(s: S) {
    s.input(Input::Body(BodyCmd::CancelSend));
}

#[tauri::command]
fn open_history(s: S) {
    s.input(Input::Body(BodyCmd::OpenHistory));
}

#[tauri::command]
fn context_menu(app: tauri::AppHandle, s: S) {
    shell::popup_menu(&app, &s);
}

#[tauri::command]
fn hit_regions(s: S, rects: Vec<HitRect>) {
    *s.hits.lock().expect("hits lock") = hit::sanitise(rects);
}

#[tauri::command]
fn hidden(s: S) {
    s.input(Input::Body(BodyCmd::Hidden));
}

/// Carries out a control flag (from the command line or a second start).
fn control(shared: &Shared, c: Option<cli::Control>) {
    use crate::core::PauseKind;
    match c {
        None => shared.input(Input::ShowHistory),
        Some(cli::Control::Pause) => shared.input(Input::Pause(PauseKind::UntilResumed)),
        Some(cli::Control::PauseHour) => shared.input(Input::Pause(PauseKind::Hour)),
        Some(cli::Control::Resume) => shared.input(Input::Resume),
        Some(cli::Control::TogglePause) => shared.input(Input::TogglePause),
        Some(cli::Control::SaySomething) => {
            let _ = shared.tx.send(Msg::SaySomething);
        }
        Some(cli::Control::Quit) => {
            let _ = shared.tx.send(Msg::Quit);
        }
    }
}

pub fn run() {
    let opts = cli::Options::parse(std::env::args().skip(1)).unwrap_or_else(|e| {
        eprintln!("machine-spirit: {e}\n{}", cli::USAGE);
        std::process::exit(2);
    });
    let home = settings::home_dir();

    if let Some(core_pid) = opts.guard {
        logging::init(&home, "guard", "guard");
        guard::run_guard(core_pid, opts.restart_args);
    }

    logging::init(&home, "core", "core");
    log::info!(
        "machine-spirit {} starting (pid {})",
        env!("CARGO_PKG_VERSION"),
        std::process::id()
    );
    let started = Instant::now();

    let inject = opts.inject.as_ref().map(|p| {
        let path = inject::resolve(p).unwrap_or_else(|| {
            eprintln!("machine-spirit: --inject: {} not found", p.display());
            std::process::exit(2);
        });
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
            eprintln!("machine-spirit: --inject {}: {e}", path.display());
            std::process::exit(2);
        });
        inject::parse(&text).unwrap_or_else(|e| {
            eprintln!("machine-spirit: --inject {}: {e}", path.display());
            std::process::exit(2);
        })
    });

    let settings = Settings::load_or_create(&home);
    let state = settings::State::load(&home);
    let mut core = Core::new(
        settings.hold_seconds * 1000,
        settings.toggles(),
        Timing::default(),
        shell::wall_ms(),
    )
    .with_pause(settings.paused)
    .with_say_lines(say_something::Lines::load(&say_something::candidates(
        &home,
    )));
    core.restore_history(state.history.clone());

    let (tx, rx) = std::sync::mpsc::channel::<Msg>();
    let quitting = Arc::new(AtomicBool::new(false));
    let shared = Arc::new(Shared {
        tx: tx.clone(),
        home: home.clone(),
        settings: Mutex::new(settings),
        state: Mutex::new(state),
        hits: Mutex::new(Vec::new()),
        menu: Mutex::new(None),
        quitting: quitting.clone(),
        expect_destroy: AtomicBool::new(false),
        poller_gen: AtomicU64::new(0),
    });

    let hotkey_tx = tx.clone();
    let single_shared = shared.clone();
    let menu_shared = shared.clone();
    let setup_shared = shared.clone();
    let app = tauri::Builder::default()
        // Must be first: a second start just shows the last updates in the running one.
        // Must be first. A second start passes its control flag (--pause, --quit, ...) to
        // the running companion; with none it shows the last updates.
        .plugin(tauri_plugin_single_instance::init(
            move |_app, args, _cwd| {
                let c = cli::Control::find(&args);
                log::info!("second start: {c:?}");
                control(&single_shared, c);
            },
        ))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |_app, _shortcut, event| {
                    let pressed = event.state == ShortcutState::Pressed;
                    let _ = hotkey_tx.send(Msg::Input(Input::Hotkey(pressed)));
                })
                .build(),
        )
        .manage(shared.clone())
        .on_menu_event(move |app, event| tray::on_menu(app, &menu_shared, event.id().as_ref()))
        .invoke_handler(tauri::generate_handler![
            body_ready,
            dismiss,
            cancel_send,
            open_history,
            context_menu,
            hit_regions,
            hidden
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            let shared = setup_shared;
            let (hotkey, autostart, settings) = {
                let s = shared.settings.lock().expect("settings lock");
                (s.hotkey.clone(), s.start_with_windows, s.clone())
            };
            if opts.control == Some(cli::Control::Quit) {
                log::info!("--quit, and no companion was running");
                std::process::exit(0);
            }
            let status = core.status();
            *shared.menu.lock().expect("menu lock") =
                Some(tray::build_menu(&handle, &status, autostart, &settings)?);
            tray::build_tray(&handle, &shared, &status)?;
            promote::promote_soon();

            if let Err(e) = handle.global_shortcut().register(hotkey.as_str()) {
                log::error!("hotkey {hotkey}: could not register it: {e}");
            } else {
                log::info!("hotkey {hotkey}: hold to talk");
            }

            // Start with Windows: only release builds bring the Run key in line with the
            // setting at start, so a dev build never registers itself unasked.
            if cfg!(not(debug_assertions)) {
                tray::apply_autostart(&handle, autostart);
            }

            if opts.keep_alive {
                guard::keep_alive(opts.guarded_by, opts.restart_args.clone(), quitting.clone());
            }
            if let Some(lines) = inject {
                log::info!("inject: {} lines", lines.len());
                inject::play(lines, started, shared.tx.clone());
            }
            let first = opts.control;
            shell::start(handle, shared.clone(), rx, core, started);
            if first.is_some() {
                control(&shared, first);
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("could not build the Tauri app");

    app.run(|_app, event| {
        // The core outlives its window: closing or destroying the body must not quit.
        // An explicit `app.exit(code)` (code is Some) still quits.
        if let RunEvent::ExitRequested {
            code: None, api, ..
        } = event
        {
            api.prevent_exit();
        }
    });
}

#[cfg(test)]
mod tests {
    /// The body commands registered above are exactly the contract's (plan 2.3).
    #[test]
    fn body_commands_match_the_contract() {
        let src = include_str!("lib.rs");
        let start = src.find("generate_handler![").unwrap();
        let end = src[start..].find(']').unwrap() + start;
        let names: Vec<&str> = src[start + 18..end]
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        let want: Vec<&str> = ms_protocol::body_commands::ALL.to_vec();
        assert_eq!(names, want);
    }
}
