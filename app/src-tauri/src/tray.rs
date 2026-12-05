//! The tray icon: the main control (by design). Left click pauses or resumes; the
//! right-click menu (also shown on right-click of the character) has, in this order:
//! Chat (opens the chat panel), Say something, Pause for 1 hour, Pause until I resume,
//! Text only, Mute, Wake word, Local only (no Claude), Start with Windows,
//! Position (Snap back to corner, Main monitor, Second monitor, Bottom left, Bottom right),
//! Forget everything, the brain's line ("Brain: Claude (haiku)", a submenu with the plan's
//! usage, the local model and "Get the local model"), a plug-in's line ("Orca: connected",
//! a submenu with its Auto / On / Off switch), Quit.
//! Snap back to corner (and any other Position item) forgets that the body was
//! dragged somewhere and puts it back in the corner setting's place. When the talk key
//! could not be registered, a "Talk key ... is taken" item comes first; it opens
//! `config.toml` in Notepad. The icon greys
//! out with a pause mark while paused, and the tooltip says the state.

use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Wry};

use crate::core::{Input, PauseKind, PauseStatus, Status, Toggle};
use crate::settings::{Corner, MonitorChoice, Settings};
use crate::shell::{Msg, Shared};

pub const TRAY_ID: &str = "machine-spirit";
const NAME: &str = "Machine Spirit";

/// Menu items whose check marks follow the state.
pub struct MenuHandles {
    pub menu: Menu<Wry>,
    pub pause_hour: CheckMenuItem<Wry>,
    pub pause_open: CheckMenuItem<Wry>,
    pub text_only: CheckMenuItem<Wry>,
    pub mute: CheckMenuItem<Wry>,
    pub wake: CheckMenuItem<Wry>,
    pub local_only: CheckMenuItem<Wry>,
    pub autostart: CheckMenuItem<Wry>,
    pub pos_main: CheckMenuItem<Wry>,
    pub pos_second: CheckMenuItem<Wry>,
    pub pos_left: CheckMenuItem<Wry>,
    pub pos_right: CheckMenuItem<Wry>,
    /// Which brain is in use (`lanes`).
    pub brain: crate::lanes::BrainMenu,
}

impl MenuHandles {
    /// Check marks of the Position submenu from the settings. A monitor named in
    /// `config.toml` checks neither monitor item; a top corner checks neither corner item.
    pub fn show_position(&self, s: &Settings) {
        let _ = self.pos_main.set_checked(s.monitor == MonitorChoice::Main);
        let _ = self
            .pos_second
            .set_checked(s.monitor == MonitorChoice::Second);
        let _ = self.pos_left.set_checked(s.corner == Corner::BottomLeft);
        let _ = self.pos_right.set_checked(s.corner == Corner::BottomRight);
    }
}

/// What a Position menu item changes in the settings; `None` for other items. Every one
/// goes back to the corner (the dragged-to spots are remembered for next time).
pub fn apply_position(s: &mut Settings, id: &str) -> Option<()> {
    match id {
        "snap_back" => {}
        "pos_main" => s.monitor = MonitorChoice::Main,
        "pos_second" => s.monitor = MonitorChoice::Second,
        "pos_left" => s.corner = Corner::BottomLeft,
        "pos_right" => s.corner = Corner::BottomRight,
        _ => return None,
    }
    s.placed_on.clear();
    Some(())
}

/// The menu item shown when the talk key could not be registered.
pub fn talk_key_text(hotkey: &str) -> String {
    format!("Talk key {hotkey} is taken: pick another in config.toml (F9, ScrollLock, Pause...)")
}

pub fn build_menu(
    app: &AppHandle,
    st: &Status,
    autostart: bool,
    settings: &Settings,
    talk_key_taken: Option<&str>,
) -> tauri::Result<MenuHandles> {
    let t = st.toggles;
    let c = |id: &str, text: &str, on: bool| {
        CheckMenuItem::with_id(app, id, text, true, on, None::<&str>)
    };
    let chat = MenuItem::with_id(app, "chat", "Chat", true, None::<&str>)?;
    let say_something =
        MenuItem::with_id(app, "say_something", "Say something", true, None::<&str>)?;
    let sep0 = PredefinedMenuItem::separator(app)?;
    let pause_hour = c(
        "pause_hour",
        "Pause for 1 hour",
        matches!(st.pause, PauseStatus::Until { .. }),
    )?;
    let pause_open = c(
        "pause_open",
        "Pause until I resume",
        st.pause == PauseStatus::UntilResumed,
    )?;
    let text_only = c("text_only", "Text only (no sound)", t.text_only)?;
    let mute = c("mute", "Mute (no pop-ups or sound)", t.mute)?;
    let wake = c("wake", "Wake word \"Machine Spirit\"", t.wake_word)?;
    let local_only = c(
        "local_only",
        "Local only (nothing to Claude)",
        settings.assistant.local_only,
    )?;
    let autostart = c("autostart", "Start with Windows", autostart)?;
    let forget = MenuItem::with_id(app, "forget", "Forget everything", true, None::<&str>)?;
    let pos_main = c(
        "pos_main",
        "Main monitor",
        settings.monitor == MonitorChoice::Main,
    )?;
    let pos_second = c(
        "pos_second",
        "Second monitor",
        settings.monitor == MonitorChoice::Second,
    )?;
    let pos_left = c(
        "pos_left",
        "Bottom left",
        settings.corner == Corner::BottomLeft,
    )?;
    let pos_right = c(
        "pos_right",
        "Bottom right",
        settings.corner == Corner::BottomRight,
    )?;
    let pos_sep = PredefinedMenuItem::separator(app)?;
    let snap_back = MenuItem::with_id(app, "snap_back", "Snap back to corner", true, None::<&str>)?;
    let snap_sep = PredefinedMenuItem::separator(app)?;
    let position = Submenu::with_items(
        app,
        "Position",
        true,
        &[
            &snap_back,
            &snap_sep,
            &pos_main,
            &pos_second,
            &pos_sep,
            &pos_left,
            &pos_right,
        ],
    )?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let talk_key = talk_key_taken
        .map(|hk| MenuItem::with_id(app, "talk_key", talk_key_text(hk), true, None::<&str>))
        .transpose()?;
    let talk_sep = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(
        app,
        &[
            &chat,
            &say_something,
            &sep0,
            &pause_hour,
            &pause_open,
            &sep1,
            &text_only,
            &mute,
            &wake,
            &local_only,
            &autostart,
            &position,
            &forget,
            &sep2,
            &quit,
        ],
    )?;
    if let Some(item) = &talk_key {
        menu.prepend_items(&[item, &talk_sep])?;
    }
    // Just above the separator before Quit (a plug-in's line goes after it).
    let brain = crate::lanes::BrainMenu::build(app)?;
    let at = menu.items()?.len().saturating_sub(2);
    menu.insert(brain.item(), at)?;
    Ok(MenuHandles {
        menu,
        pause_hour,
        pause_open,
        text_only,
        mute,
        wake,
        local_only,
        autostart,
        pos_main,
        pos_second,
        pos_left,
        pos_right,
        brain,
    })
}

/// What a menu item does.
pub fn on_menu(app: &AppHandle, shared: &Shared, id: &str) {
    match id {
        "chat" => shared.input(Input::Panel(crate::core::PanelIn::Open)),
        "say_something" => {
            let _ = shared.tx.send(Msg::SaySomething);
        }
        "pause_hour" => shared.input(Input::Pause(PauseKind::Hour)),
        "pause_open" => shared.input(Input::Pause(PauseKind::UntilResumed)),
        "text_only" => shared.input(Input::Toggle(Toggle::TextOnly)),
        "mute" => shared.input(Input::Toggle(Toggle::Mute)),
        "wake" => shared.input(Input::Toggle(Toggle::WakeWord)),
        "local_only" => {
            let on = crate::assistant::toggle_local_only(shared);
            if let Some(m) = shared.menu.lock().expect("menu lock").as_ref() {
                let _ = m.local_only.set_checked(on);
            }
            // The brain line says it at once ("Brain: local (Local only)").
            use tauri::Manager as _;
            let shared = app.state::<std::sync::Arc<Shared>>().inner().clone();
            crate::lanes::refresh(app, &shared);
        }
        // The conversation and the carry note (timers and reminders stay).
        "forget" => shared.input(Input::Forget),
        "autostart" => {
            let on = {
                let mut s = shared.settings.lock().expect("settings lock");
                s.start_with_windows = !s.start_with_windows;
                if let Err(e) = s.save(&shared.home) {
                    log::error!("could not save settings: {e}");
                }
                s.start_with_windows
            };
            apply_autostart(app, on);
            if let Some(m) = shared.menu.lock().expect("menu lock").as_ref() {
                let _ = m.autostart.set_checked(on);
            }
        }
        "snap_back" | "pos_main" | "pos_second" | "pos_left" | "pos_right" => {
            // Saved at once, the check marks follow, and a body on screen moves now.
            let snapshot = {
                let mut s = shared.settings.lock().expect("settings lock");
                apply_position(&mut s, id);
                if let Err(e) = s.save(&shared.home) {
                    log::error!("could not save settings: {e}");
                }
                s.clone()
            };
            log::info!(
                "position: {} monitor, {:?}",
                String::from(snapshot.monitor.clone()),
                snapshot.corner
            );
            if let Some(m) = shared.menu.lock().expect("menu lock").as_ref() {
                m.show_position(&snapshot);
            }
            crate::shell::send_side(app, shared);
            crate::shell::place_body(app, shared);
        }
        "quit" => {
            let _ = shared.tx.send(Msg::Quit);
        }
        "talk_key" => {
            // The owner picks another key there (and restarts the companion).
            let path = Settings::path(&shared.home);
            if let Err(e) = std::process::Command::new("notepad.exe").arg(&path).spawn() {
                log::warn!("could not open {}: {e}", path.display());
            }
        }
        other if crate::lanes::on_menu(app, shared, other) => {}
        other => {
            let taken = shared
                .plugins
                .get()
                .is_some_and(|p| p.on_menu(shared, other));
            if !taken {
                log::warn!("unknown menu item {other}");
            }
        }
    }
}

/// Adds or removes this program in Windows' Run key.
pub fn apply_autostart(app: &AppHandle, on: bool) {
    let name = app.package_info().name.clone();
    let r = std::env::current_exe()
        .map_err(|e| e.to_string())
        .and_then(|exe| crate::startup::apply(&name, &exe, on, crate::install::is_installed()));
    match r {
        Ok(line) => log::info!("{line}"),
        Err(e) => log::error!("start with Windows: {e}"),
    }
}

/// The tray image for a state, at the size Windows draws tray icons on the main monitor
/// (16 px at 100%, 20 at 125%, 24 at 150%, 32 at 200%).
pub fn icon(app: &AppHandle, paused: bool) -> Option<Image<'static>> {
    let scale = app
        .primary_monitor()
        .ok()
        .flatten()
        .map(|m| m.scale_factor())
        .unwrap_or(1.0);
    let want = (16.0 * scale).round() as u32;
    const ACTIVE: [(u32, &[u8]); 5] = [
        (16, include_bytes!("../icons/tray-16.png")),
        (20, include_bytes!("../icons/tray-20.png")),
        (24, include_bytes!("../icons/tray-24.png")),
        (32, include_bytes!("../icons/tray-32.png")),
        (40, include_bytes!("../icons/tray-40.png")),
    ];
    const PAUSED: [(u32, &[u8]); 5] = [
        (16, include_bytes!("../icons/tray-paused-16.png")),
        (20, include_bytes!("../icons/tray-paused-20.png")),
        (24, include_bytes!("../icons/tray-paused-24.png")),
        (32, include_bytes!("../icons/tray-paused-32.png")),
        (40, include_bytes!("../icons/tray-paused-40.png")),
    ];
    let set = if paused { &PAUSED } else { &ACTIVE };
    let bytes = set
        .iter()
        .find(|(n, _)| *n >= want)
        .unwrap_or(&set[set.len() - 1])
        .1;
    Image::from_bytes(bytes)
        .map_err(|e| log::error!("tray icon: {e}"))
        .ok()
}

pub fn build_tray(app: &AppHandle, shared: &Shared, st: &Status) -> tauri::Result<TrayIcon> {
    let guard = shared.menu.lock().expect("menu lock");
    let menu = &guard.as_ref().expect("menu built before the tray").menu;
    let tx = shared.tx.clone();
    let mut b = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip(tooltip(st, crate::shell::wall_ms()))
        .menu(menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(move |_tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = tx.send(Msg::Input(Input::TogglePause));
            }
        });
    if let Some(i) = icon(app, st.pause != PauseStatus::Off) {
        b = b.icon(i);
    }
    let tray = b.build(app)?;
    if let Ok(Some(r)) = tray.rect() {
        log::info!("tray icon at {:?} size {:?}", r.position, r.size);
    }
    Ok(tray)
}

/// Brings the tray and the menu up to date with the core's status (main thread).
pub fn show_status(app: &AppHandle, shared: &Shared, st: &Status) {
    if let Some(m) = shared.menu.lock().expect("menu lock").as_ref() {
        let _ = m
            .pause_hour
            .set_checked(matches!(st.pause, PauseStatus::Until { .. }));
        let _ = m
            .pause_open
            .set_checked(st.pause == PauseStatus::UntilResumed);
        let _ = m.text_only.set_checked(st.toggles.text_only);
        let _ = m.mute.set_checked(st.toggles.mute);
        let _ = m.wake.set_checked(st.toggles.wake_word);
    }
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_tooltip(Some(tooltip(st, crate::shell::wall_ms())));
        if let Some(i) = icon(app, st.pause != PauseStatus::Off) {
            let _ = tray.set_icon(Some(i));
        }
    }
}

/// "Machine Spirit: paused until 15:42 · text only". Windows cuts tooltips at 127
/// characters, so it stays short.
pub fn tooltip(st: &Status, _now_wall: u64) -> String {
    let state = match st.pause {
        PauseStatus::Until { wall_ms } => format!("paused until {}", local_hhmm(wall_ms)),
        PauseStatus::UntilResumed => "paused until you resume".to_owned(),
        PauseStatus::Off if st.gaming => "hidden while you play".to_owned(),
        PauseStatus::Off => "on".to_owned(),
    };
    let mut parts = vec![format!("{NAME}: {state}")];
    if st.toggles.mute {
        parts.push("muted".into());
    } else if st.toggles.text_only {
        parts.push("text only".into());
    }
    if !st.toggles.wake_word {
        parts.push("wake word off".into());
    }
    if st.voice_failed {
        parts.push("voice stopped (pause and resume to retry)".into());
    }
    let mut s = parts.join(" · ");
    if st.pause == PauseStatus::Off {
        s.push_str("\nClick to pause");
    } else {
        s.push_str("\nClick to resume");
    }
    s.chars().take(127).collect()
}

/// Local wall-clock time as HH:MM, from Unix ms.
pub fn local_hhmm(unix_ms: u64) -> String {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    let ticks = unix_ms * 10_000 + 116_444_736_000_000_000;
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    // SAFETY: plain Win32 conversions on stack values.
    unsafe {
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        let mut local: SYSTEMTIME = std::mem::zeroed();
        if FileTimeToSystemTime(&ft, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0
        {
            return "later".into();
        }
        format!("{:02}:{:02}", local.wHour, local.wMinute)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Toggles;

    fn st(pause: PauseStatus) -> Status {
        Status {
            toggles: Toggles::default(),
            pause,
            gaming: false,
            voice_failed: false,
        }
    }

    #[test]
    fn tooltips_say_the_state() {
        assert_eq!(
            tooltip(&st(PauseStatus::Off), 0),
            "Machine Spirit: on\nClick to pause"
        );
        assert_eq!(
            tooltip(&st(PauseStatus::UntilResumed), 0),
            "Machine Spirit: paused until you resume\nClick to resume"
        );
        let t = tooltip(
            &st(PauseStatus::Until {
                wall_ms: 1_796_351_832_527,
            }),
            0,
        );
        assert!(
            t.starts_with("Machine Spirit: paused until ") && t.len() > 30,
            "{t}"
        );
        let mut s = st(PauseStatus::Off);
        s.gaming = true;
        s.toggles = Toggles {
            mute: false,
            text_only: true,
            wake_word: false,
        };
        s.voice_failed = true;
        let t = tooltip(&s, 0);
        assert!(
            t.contains("hidden while you play · text only · wake word off · voice stopped"),
            "{t}"
        );
        assert!(t.chars().count() <= 127);
    }

    #[test]
    fn position_items_change_the_settings() {
        let mut s = Settings::default();
        assert_eq!(s.monitor, MonitorChoice::Second);
        assert_eq!(s.corner, Corner::BottomRight);
        s.placed_on = r"\.\DISPLAY2".into();
        apply_position(&mut s, "pos_left").unwrap();
        assert_eq!(s.corner, Corner::BottomLeft);
        assert!(s.placed_on.is_empty(), "a corner choice snaps back");
        s.placed_on = r"\.\DISPLAY2".into();
        apply_position(&mut s, "snap_back").unwrap();
        assert!(s.placed_on.is_empty());
        assert_eq!(s.corner, Corner::BottomLeft, "snap back keeps the corner");
        assert_eq!(s.corner.side(), ms_protocol::Side::Left);
        apply_position(&mut s, "pos_main").unwrap();
        assert_eq!(s.monitor, MonitorChoice::Main);
        apply_position(&mut s, "pos_right").unwrap();
        apply_position(&mut s, "pos_second").unwrap();
        assert_eq!(
            (s.monitor.clone(), s.corner),
            (MonitorChoice::Second, Corner::BottomRight)
        );
        assert_eq!(s.corner.side(), ms_protocol::Side::Right);
        assert!(apply_position(&mut s, "mute").is_none());
    }

    #[test]
    fn local_time_is_hh_mm() {
        let t = local_hhmm(1_796_351_832_527);
        assert_eq!(t.len(), 5);
        assert_eq!(&t[2..3], ":");
    }
}
