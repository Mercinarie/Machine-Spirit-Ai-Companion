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
//! - `speech`, `redact`, `heard`: what is spoken (pronunciation list, numbers as words),
//!   secrets kept out of speech, slate and logs, and the wake name cut from what was heard.
//! - `brain_link`, `sentences`: the companion's own mind (crates/ms-brain) wired in, and
//!   the cutter that hands its streamed answer to the voice a sentence at a time.
//! - `chat`: the chat panel beside the character (standalone plan, milestone 3).
//! - `rules`, `reminders`, `assistant`: useful by itself (milestone 4): the rule matcher
//!   (timers, reminders, the time, spoken controls) with no model, the scheduler and
//!   `reminders.json`, the PC status block (crates/ms-pc), the carry note, Forget, Local only.
//! - `lanes`: the brain's lanes on the app's side (the order, the share guard, the local
//!   model fallback, the tray's "which brain" line).
//! - `plugins`: optional links to other programs (Orca, behind the `orca` cargo feature).
//!   The core never needs one.

pub mod assistant;
pub mod body_window;
pub mod brain_link;
pub mod chat;
pub mod cli;
pub mod core;
pub mod first_run;
pub mod guard;
pub mod heard;
pub mod hit;
pub mod inject;
pub mod install;
pub mod lanes;
pub mod logging;
pub mod plugins;
pub mod promote;
pub mod queue;
pub mod redact;
pub mod reminders;
pub mod rules;
pub mod say_something;
pub mod sentences;
pub mod settings;
pub mod shell;
pub mod speech;
pub mod startup;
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

#[tauri::command]
fn move_start(app: tauri::AppHandle, s: S) {
    shell::start_move(&app, &s);
}

#[tauri::command]
fn resize_start(app: tauri::AppHandle, s: S, grip: String) {
    shell::start_resize(&app, &s, &grip);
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
        Some(cli::Control::Ask(text)) => shared.input(Input::Ask {
            text,
            origin: crate::core::Origin::Voice,
        }),
        Some(cli::Control::Chat) => shared.input(Input::Panel(crate::core::PanelIn::Open)),
    }
}

pub fn run() {
    let opts = cli::Options::parse(std::env::args().skip(1)).unwrap_or_else(|e| {
        eprintln!("machine-spirit: {e}\n{}", cli::USAGE);
        std::process::exit(2);
    });
    let context = tauri::generate_context!();
    if let Some(step) = opts.installer {
        let who = install::Identity {
            product: context.config().product_name.clone().unwrap_or_default(),
            identifier: context.config().identifier.clone(),
        };
        std::process::exit(install::run(step, &who));
    }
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
    // The chat key opens and closes the panel; any other key is the talk key.
    let chat_key = chat_shortcut(&settings);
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
    )))
    .with_pronounce(speech::Pronounce::load_or_create(&home))
    .with_wake_phrase(&settings.wake_phrase)
    .with_brain(settings.brain.enabled)
    .with_speak_typed(settings.chat.speak_replies);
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
        grab: Mutex::new(None),
        plugins: std::sync::OnceLock::new(),
        lanes: std::sync::OnceLock::new(),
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
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |_app, shortcut, event| {
                    let pressed = event.state == ShortcutState::Pressed;
                    if chat_key.as_ref() == Some(shortcut) {
                        if pressed {
                            let _ = hotkey_tx.send(Msg::Input(Input::Panel(
                                crate::core::PanelIn::Toggle,
                            )));
                        }
                        return;
                    }
                    let _ = hotkey_tx.send(Msg::Input(Input::Hotkey(pressed)));
                })
                .build(),
        )
        .manage(shared.clone())
        .manage(chat::Chat::default())
        .on_menu_event(move |app, event| tray::on_menu(app, &menu_shared, event.id().as_ref()))
        .invoke_handler(tauri::generate_handler![
            body_ready,
            dismiss,
            cancel_send,
            open_history,
            context_menu,
            hit_regions,
            hidden,
            move_start,
            resize_start,
            chat::chat_ready,
            chat::chat_send,
            chat::chat_stop,
            chat::chat_close,
            chat::chat_move_start,
            chat::chat_dock,
            chat::chat_speak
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
            // The talk key first, so the menu can say when another program holds it.
            let talk_key_taken = match handle.global_shortcut().register(hotkey.as_str()) {
                Err(e) => {
                    log::error!("hotkey {hotkey}: could not register it: {e}");
                    // The owner hears it once, when the gaming hide and pause allow.
                    shared.input(Input::TalkKeyTaken {
                        hotkey: hotkey.clone(),
                    });
                    Some(hotkey.as_str())
                }
                Ok(()) => {
                    log::info!("hotkey {hotkey}: hold to talk");
                    None
                }
            };
            if let Some(k) = chat_key {
                let name = settings.chat.hotkey.trim();
                match handle.global_shortcut().register(k) {
                    Ok(()) => log::info!("chat key {name}: opens and closes the chat panel"),
                    Err(e) => log::warn!(
                        "chat key {name}: could not register it ({e}); the tray's Chat still opens the panel"
                    ),
                }
            }
            let status = core.status();
            *shared.menu.lock().expect("menu lock") = Some(tray::build_menu(
                &handle,
                &status,
                autostart,
                &settings,
                talk_key_taken,
            )?);
            tray::build_tray(&handle, &shared, &status)?;
            promote::promote_soon();

            // Start with Windows: the installed app and release builds bring the Run key
            // in line with the setting at start. A debug build, or a copy whose data folder
            // is moved (MACHINE_SPIRIT_HOME: tests, a second copy), never touches it.
            if install::is_installed()
                || (cfg!(not(debug_assertions))
                    && std::env::var_os("MACHINE_SPIRIT_HOME").is_none())
            {
                tray::apply_autostart(&handle, autostart);
            }
            // What a fresh PC may lack: WebView2, Claude Code's sign-in, a microphone.
            {
                let tx = shared.tx.clone();
                first_run::start(
                    settings.clone(),
                    shared.home.clone(),
                    handle.package_info().version.to_string(),
                    std::time::Duration::from_secs(6),
                    move |a| {
                        let _ = tx.send(Msg::Input(Input::Announce(a)));
                    },
                );
            }

            if opts.keep_alive {
                guard::keep_alive(opts.guarded_by, opts.restart_args.clone(), quitting.clone());
            }
            if let Some(lines) = inject {
                log::info!("inject: {} lines", lines.len());
                inject::play(lines, started, shared.tx.clone());
            }
            let first = opts.control.clone();
            shell::start(handle, shared.clone(), rx, core, started);
            if first.is_some() {
                control(&shared, first);
            }
            Ok(())
        })
        .build(context)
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

/// The chat key, unless it is empty, not a key, or the talk key itself.
fn chat_shortcut(s: &Settings) -> Option<tauri_plugin_global_shortcut::Shortcut> {
    let name = s.chat.hotkey.trim();
    if name.is_empty() {
        return None;
    }
    let key: tauri_plugin_global_shortcut::Shortcut = match name.parse() {
        Ok(k) => k,
        Err(e) => {
            log::warn!("chat key {name}: not a key ({e})");
            return None;
        }
    };
    if s.hotkey.trim().parse().ok() == Some(key) {
        log::warn!("chat key {name} is the talk key; the chat panel has no key");
        return None;
    }
    Some(key)
}

#[cfg(test)]
mod tests {
    /// The body commands registered above are exactly the contract's (plan 2.3), followed
    /// by the chat panel's.
    #[test]
    fn body_commands_match_the_contract() {
        let src = include_str!("lib.rs");
        let start = src.find("generate_handler![").unwrap();
        let end = src[start..].find(']').unwrap() + start;
        let names: Vec<&str> = src[start + 18..end]
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.trim_start_matches("chat::"))
            .collect();
        let mut want: Vec<&str> = ms_protocol::body_commands::ALL.to_vec();
        want.extend(crate::chat::COMMANDS);
        assert_eq!(names, want);
    }

    /// Each window may call its own commands and no others (build.rs, capabilities/).
    #[test]
    fn each_window_has_its_own_commands() {
        let allowed = |json: &str| -> Vec<String> {
            let v: serde_json::Value = serde_json::from_str(json).unwrap();
            v["permissions"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|p| p.as_str()?.strip_prefix("allow-"))
                .map(|p| p.replace('-', "_"))
                .collect()
        };
        let body = allowed(include_str!("../capabilities/default.json"));
        let chat = allowed(include_str!("../capabilities/chat.json"));
        assert_eq!(body, ms_protocol::body_commands::ALL);
        assert_eq!(chat, crate::chat::COMMANDS);
        let build = include_str!("../build.rs");
        for c in ms_protocol::body_commands::ALL
            .iter()
            .chain(crate::chat::COMMANDS.iter())
        {
            assert!(
                build.contains(&format!("\"{c}\"")),
                "{c} missing in build.rs"
            );
        }
    }

    #[test]
    fn the_chat_key_is_not_the_talk_key() {
        let mut s = crate::settings::Settings::default();
        assert!(super::chat_shortcut(&s).is_some());
        s.chat.hotkey = s.hotkey.clone();
        assert!(super::chat_shortcut(&s).is_none());
        s.chat.hotkey = "  ".into();
        assert!(super::chat_shortcut(&s).is_none());
        s.chat.hotkey = "Ctrl+Nonsense".into();
        assert!(super::chat_shortcut(&s).is_none());
    }
}
