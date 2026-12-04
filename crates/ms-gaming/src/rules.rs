//! Pure rules: path matching, the ignore list, the full-screen test and which full-screen
//! windows count. No Windows calls here, so all of it is unit-tested on any machine.

use std::collections::HashSet;

use crate::{GamingSettings, Signals};

/// Programs that never count, even inside a game folder or full screen: launchers, overlays,
/// crash reporters, redistributable installers, wallpaper engines and the Windows shell.
pub const BUILT_IN_IGNORED_PROGRAMS: &[&str] = &[
    // Steam
    "steam.exe",
    "steamwebhelper.exe",
    "steamservice.exe",
    "steamerrorreporter.exe",
    "steamerrorreporter64.exe",
    "gameoverlayui.exe",
    "gameoverlayui64.exe",
    // Wallpaper Engine (also ignored by folder, see BUILT_IN_IGNORED_SUBFOLDERS)
    "wallpaper32.exe",
    "wallpaper64.exe",
    "webwallpaper32.exe",
    "webwallpaper64.exe",
    "wallpaperservice32.exe",
    "wallpaperservice64.exe",
    // Other launchers and their helpers
    "epicgameslauncher.exe",
    "epicwebhelper.exe",
    "epiconlineservicesuserhelper.exe",
    "eosoverlayrenderer-win64-shipping.exe",
    "battle.net.exe",
    "eadesktop.exe",
    "eabackgroundservice.exe",
    "ealocalhostsvc.exe",
    "xboxpcapp.exe",
    "xboxpcappft.exe",
    "gamingservices.exe",
    "gamingservicesnet.exe",
    // Tools that run beside games without being one
    "losslessscaling.exe",
    // Crash reporters and installers that game folders carry
    "unitycrashhandler32.exe",
    "unitycrashhandler64.exe",
    "crashreportclient.exe",
    "vc_redist.x64.exe",
    "vc_redist.x86.exe",
    "vcredist_x64.exe",
    "vcredist_x86.exe",
    "dxsetup.exe",
    "dxwebsetup.exe",
    // The Windows shell: Task View, Start, search, lock screen, the snipping overlay
    "explorer.exe",
    "shellexperiencehost.exe",
    "startmenuexperiencehost.exe",
    "shellhost.exe",
    "searchhost.exe",
    "searchapp.exe",
    "lockapp.exe",
    "textinputhost.exe",
    "snippingtool.exe",
    "screenclippinghost.exe",
    // The companion itself
    "machine-spirit.exe",
    "ms-gaming-probe.exe",
];

/// First-level folders inside a game folder that are not games (Steam's shared redistributables
/// and controller configs, Wallpaper Engine, Epic's launcher, the Xbox save helper).
pub const BUILT_IN_IGNORED_SUBFOLDERS: &[&str] = &[
    "steamworks shared",
    "steam controller configs",
    "wallpaper_engine",
    "launcher",
    "gamesave",
];

/// Steam app ids that are not games (Wallpaper Engine).
pub const BUILT_IN_IGNORED_STEAM_APPS: &[u32] = &[431960];

/// Lower case, backslashes, no `\\?\` prefix, with a trailing backslash: the form every folder
/// is kept in so a prefix test is a containment test.
pub fn norm_folder(p: &str) -> String {
    let mut s = norm_path(p);
    if !s.ends_with('\\') {
        s.push('\\');
    }
    s
}

/// Lower case, backslashes, no `\\?\` prefix, no doubled separators.
pub fn norm_path(p: &str) -> String {
    let s = p.trim().replace('/', "\\");
    let s = s.strip_prefix("\\\\?\\").unwrap_or(&s);
    let mut out = String::with_capacity(s.len());
    let mut prev_sep = false;
    for c in s.chars() {
        let sep = c == '\\';
        if sep && prev_sep {
            continue;
        }
        prev_sep = sep;
        out.extend(c.to_lowercase());
    }
    out
}

/// `Wallpaper64` and `wallpaper64.EXE` both become `wallpaper64.exe`.
pub fn norm_program(name: &str) -> String {
    let n = name.trim().to_lowercase();
    if n.contains('.') {
        n
    } else {
        format!("{n}.exe")
    }
}

/// The program name of a path (`e:\steam\...\game.exe` gives `game.exe`).
pub fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// What never counts: the built-in list plus the settings' `ignore_programs`. An entry with a
/// slash or backslash in it is a folder (everything under it is ignored); others are names.
#[derive(Debug, Clone)]
pub struct Ignore {
    names: HashSet<String>,
    folders: Vec<String>,
}

impl Ignore {
    pub fn new(settings: &GamingSettings) -> Self {
        let mut names: HashSet<String> = BUILT_IN_IGNORED_PROGRAMS
            .iter()
            .map(|s| s.to_string())
            .collect();
        let mut folders = Vec::new();
        for entry in &settings.ignore_programs {
            if entry.trim().is_empty() {
                continue;
            }
            if entry.contains(['\\', '/']) {
                folders.push(norm_folder(entry));
            } else {
                names.insert(norm_program(entry));
            }
        }
        Self { names, folders }
    }

    /// `name` is the program name in any case; `path` its full path if known.
    pub fn program(&self, name: &str, path: Option<&str>) -> bool {
        let name = norm_program(name);
        if name.ends_with(".scr") || self.names.contains(&name) {
            return true;
        }
        match path {
            Some(p) => self.folder(&norm_path(p)),
            None => false,
        }
    }

    /// True if a normalised path is under one of the ignored folders from settings.
    pub fn folder(&self, path_norm: &str) -> bool {
        self.folders
            .iter()
            .any(|f| path_norm.starts_with(f.as_str()))
    }
}

/// A folder whose programs count as games, with where it came from (for the probe's listing).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameFolder {
    /// Normalised (see [`norm_folder`]).
    pub path: String,
    pub source: &'static str,
}

/// The game folder a program path is in, unless it sits in an ignored first-level subfolder.
pub fn game_folder_of<'a>(folders: &'a [GameFolder], path: &str) -> Option<&'a GameFolder> {
    let p = norm_path(path);
    folders.iter().find(|f| {
        let Some(rest) = p.strip_prefix(f.path.as_str()) else {
            return false;
        };
        // A program directly in the folder (no subfolder) still counts.
        match rest.split_once('\\') {
            Some((first, _)) => !BUILT_IN_IGNORED_SUBFOLDERS.contains(&first),
            None => true,
        }
    })
}

/// A rectangle in physical pixels (left, top, right, bottom), as Win32 gives them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// True if a window rectangle covers the whole monitor rectangle.
pub fn covers(window: Rect, monitor: Rect) -> bool {
    monitor.right > monitor.left
        && monitor.bottom > monitor.top
        && window.left <= monitor.left
        && window.top <= monitor.top
        && window.right >= monitor.right
        && window.bottom >= monitor.bottom
}

/// Windows' notification state (`SHQueryUserNotificationState`), reduced to what matters here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WindowsState {
    /// Nothing that means "do not disturb".
    #[default]
    Quiet,
    /// A full-screen program, on any monitor (Windows does not say which).
    Busy,
    /// An exclusive full-screen Direct3D program, on any monitor.
    Direct3d,
    /// The user turned on presentation mode.
    Presentation,
}

impl WindowsState {
    pub fn label(self) -> &'static str {
        match self {
            WindowsState::Quiet => "quiet",
            WindowsState::Busy => "busy (full-screen program)",
            WindowsState::Direct3d => "full-screen Direct3D",
            WindowsState::Presentation => "presentation mode",
        }
    }
}

/// A window that covers its whole monitor, owned by a program that is not ignored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FullScreenWindow {
    /// The owning program, e.g. `msedge.exe`.
    pub program: String,
    /// On the main (primary) monitor. With one monitor, every window is.
    pub on_primary: bool,
    /// It is the foreground window.
    pub foreground: bool,
}

/// One raw reading, before the monitor rule: what [`signals`] decides from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Observation {
    pub windows: WindowsState,
    /// Full-screen windows, the foreground one first, then the rest top to bottom.
    pub full_screen: Vec<FullScreenWindow>,
    pub steam_app: Option<String>,
    pub game_process: Option<String>,
}

/// The monitor rule: only full screen on the main monitor counts as gaming. A full-screen
/// window on another monitor (a video, a browser, anything) does not, and Windows' "busy" or
/// "Direct3D" state counts only when a full-screen window is on the main monitor, named after
/// that window's program (not the foreground one). Steam's running game and programs from
/// game folders count on any monitor. Presentation mode always counts.
pub fn signals(o: &Observation) -> Signals {
    let on_main = o.full_screen.iter().find(|w| w.on_primary);
    let full_screen = o
        .full_screen
        .iter()
        .find(|w| w.foreground && w.on_primary)
        .map(|w| w.program.clone());
    let windows_busy = match o.windows {
        WindowsState::Quiet => None,
        WindowsState::Presentation => Some(o.windows.label().to_string()),
        WindowsState::Busy | WindowsState::Direct3d => {
            on_main.map(|w| format!("{}: {}", o.windows.label(), w.program))
        }
    };
    let other_monitor = o
        .full_screen
        .iter()
        .find(|w| !w.on_primary)
        .map(|w| w.program.clone());
    Signals {
        windows_busy,
        full_screen,
        steam_app: o.steam_app.clone(),
        game_process: o.game_process.clone(),
        other_monitor,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_normalise() {
        assert_eq!(
            norm_folder("C:/Program Files (x86)/Steam//steamapps"),
            "c:\\program files (x86)\\steam\\steamapps\\"
        );
        assert_eq!(norm_folder("E:\\"), "e:\\");
        assert_eq!(norm_path("\\\\?\\E:\\Steam\\X.exe"), "e:\\steam\\x.exe");
        assert_eq!(norm_program("Wallpaper64"), "wallpaper64.exe");
        assert_eq!(norm_program(" Game.EXE "), "game.exe");
        assert_eq!(file_name("e:\\a\\b\\Game.exe"), "Game.exe");
    }

    #[test]
    fn ignore_list_has_built_ins_and_settings() {
        let s = GamingSettings {
            extra_game_folders: vec![],
            ignore_programs: vec!["MyTool".into(), "D:/Tools/Overlay".into(), "  ".into()],
        };
        let ig = Ignore::new(&s);
        assert!(ig.program("Steam.exe", None));
        assert!(ig.program(
            "wallpaper64.exe",
            Some("E:\\Steam\\steamapps\\common\\wallpaper_engine\\wallpaper64.exe")
        ));
        assert!(ig.program("mytool.exe", None));
        assert!(ig.program(
            "anything.exe",
            Some("d:\\tools\\overlay\\bin\\anything.exe")
        ));
        assert!(ig.program("Mystify.scr", None));
        assert!(!ig.program(
            "ExampleGame.exe",
            Some("E:\\Steam\\steamapps\\common\\Example Game\\example_game.exe")
        ));
        assert!(!ig.program("toolsx.exe", Some("d:\\tools\\overlayx\\toolsx.exe")));
    }

    #[test]
    fn game_folders_match_by_prefix_and_skip_ignored_subfolders() {
        let folders = vec![
            GameFolder {
                path: norm_folder("E:\\Steam\\steamapps\\common"),
                source: "steam",
            },
            GameFolder {
                path: norm_folder("C:\\XboxGames"),
                source: "xbox",
            },
        ];
        let hit = game_folder_of(
            &folders,
            "E:\\Steam\\steamapps\\common\\Example Game\\example_game.exe",
        );
        assert_eq!(hit.map(|f| f.source), Some("steam"));
        assert!(game_folder_of(&folders, "c:\\xboxgames\\Another Game\\Content\\another.exe").is_some());
        assert!(
            game_folder_of(
                &folders,
                "E:\\Steam\\steamapps\\common\\wallpaper_engine\\ui32.exe"
            )
            .is_none()
        );
        assert!(
            game_folder_of(
                &folders,
                "E:\\Steam\\steamapps\\common\\Steamworks Shared\\_CommonRedist\\x.exe"
            )
            .is_none()
        );
        assert!(game_folder_of(&folders, "C:\\XboxGames\\GameSave\\helper.exe").is_none());
        assert!(game_folder_of(&folders, "E:\\Steam\\steam.exe").is_none());
        assert!(game_folder_of(&folders, "E:\\Steam\\steamapps\\commonx\\a\\b.exe").is_none());
        assert!(game_folder_of(&folders, "c:\\xboxgames\\direct.exe").is_some());
    }

    #[test]
    fn full_screen_cover_test() {
        let mon = Rect {
            left: 0,
            top: 0,
            right: 3840,
            bottom: 2160,
        };
        // Borderless or F11 full screen: exactly the monitor.
        assert!(covers(mon, mon));
        // Exclusive full screen sometimes reports a slightly larger rectangle.
        assert!(covers(
            Rect {
                left: -1,
                top: -1,
                right: 3841,
                bottom: 2161
            },
            mon
        ));
        // A maximised window with a visible taskbar stops above it.
        assert!(!covers(
            Rect {
                left: -8,
                top: -8,
                right: 3848,
                bottom: 2088
            },
            mon
        ));
        // The companion's own window, and an ordinary window.
        assert!(!covers(
            Rect {
                left: 3390,
                top: 1560,
                right: 3840,
                bottom: 2085
            },
            mon
        ));
        // A second monitor to the right.
        let mon2 = Rect {
            left: 3840,
            top: 0,
            right: 5760,
            bottom: 1080,
        };
        assert!(covers(mon2, mon2));
        assert!(!covers(mon, mon2));
        // A zero monitor never counts.
        let zero = Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        assert!(!covers(zero, zero));
    }

    fn win(program: &str, on_primary: bool, foreground: bool) -> FullScreenWindow {
        FullScreenWindow {
            program: program.into(),
            on_primary,
            foreground,
        }
    }

    #[test]
    fn full_screen_on_the_main_monitor_is_gaming() {
        // F11 browser in front on the main monitor; Windows says busy too.
        let o = Observation {
            windows: WindowsState::Busy,
            full_screen: vec![win("msedge.exe", true, true)],
            ..Observation::default()
        };
        let s = signals(&o);
        assert_eq!(s.full_screen.as_deref(), Some("msedge.exe"));
        assert_eq!(
            s.windows_busy.as_deref(),
            Some("busy (full-screen program): msedge.exe")
        );
        assert_eq!(s.reason().as_deref(), Some("full-screen: msedge.exe"));
        // Not in front (the owner is typing on the other monitor): Windows' busy still counts,
        // named after the full-screen program.
        let o = Observation {
            windows: WindowsState::Busy,
            full_screen: vec![win("vlc.exe", true, false)],
            ..Observation::default()
        };
        assert_eq!(
            signals(&o).reason().as_deref(),
            Some("windows: busy (full-screen program): vlc.exe")
        );
        // Exclusive full-screen Direct3D on the main monitor.
        let o = Observation {
            windows: WindowsState::Direct3d,
            full_screen: vec![win("emulator.exe", true, true)],
            ..Observation::default()
        };
        assert!(signals(&o).reason().is_some());
    }

    #[test]
    fn full_screen_on_the_second_monitor_is_desktop() {
        // The acceptance case: a video full screen on the second monitor while Discord is in
        // front. Windows says busy, but that alone no longer decides.
        let o = Observation {
            windows: WindowsState::Busy,
            full_screen: vec![win("brave.exe", false, false)],
            ..Observation::default()
        };
        let s = signals(&o);
        assert_eq!(s.reason(), None);
        assert_eq!(s.other_monitor.as_deref(), Some("brave.exe"));
        // In front, and Direct3D, on the second monitor: still desktop.
        for windows in [
            WindowsState::Busy,
            WindowsState::Direct3d,
            WindowsState::Quiet,
        ] {
            let o = Observation {
                windows,
                full_screen: vec![win("brave.exe", false, true)],
                ..Observation::default()
            };
            assert_eq!(signals(&o).reason(), None, "{windows:?}");
        }
        // Windows says busy and no full-screen window is found anywhere: not counted.
        let o = Observation {
            windows: WindowsState::Busy,
            ..Observation::default()
        };
        assert_eq!(signals(&o).reason(), None);
    }

    #[test]
    fn busy_names_the_full_screen_program_not_the_foreground_one() {
        // A video full screen on each monitor, the second monitor's on top: the main
        // monitor's program is the one named.
        let o = Observation {
            windows: WindowsState::Busy,
            full_screen: vec![win("brave.exe", false, false), win("mpv.exe", true, false)],
            ..Observation::default()
        };
        assert_eq!(
            signals(&o).windows_busy.as_deref(),
            Some("busy (full-screen program): mpv.exe")
        );
    }

    #[test]
    fn game_programs_count_on_either_monitor() {
        for on_primary in [true, false] {
            let o = Observation {
                windows: WindowsState::Busy,
                full_screen: vec![win("example_game.exe", on_primary, true)],
                game_process: Some("example_game.exe".into()),
                ..Observation::default()
            };
            assert!(signals(&o).reason().is_some(), "on primary: {on_primary}");
            let o = Observation {
                steam_app: Some("100000 (Example Game)".into()),
                ..Observation::default()
            };
            assert_eq!(
                signals(&o).reason().as_deref(),
                Some("steam app 100000 (Example Game)")
            );
        }
        // A game folder program on the second monitor, not full screen, with a full-screen
        // video on the second monitor too.
        let o = Observation {
            windows: WindowsState::Busy,
            full_screen: vec![win("brave.exe", false, false)],
            game_process: Some("game.exe".into()),
            ..Observation::default()
        };
        assert_eq!(
            signals(&o).reason().as_deref(),
            Some("game folder: game.exe")
        );
    }

    #[test]
    fn one_monitor_is_the_main_monitor() {
        // With one monitor every window is on the primary one, so full screen counts as before.
        let o = Observation {
            windows: WindowsState::Busy,
            full_screen: vec![win("chrome.exe", true, true)],
            ..Observation::default()
        };
        assert_eq!(
            signals(&o).reason().as_deref(),
            Some("full-screen: chrome.exe")
        );
        assert_eq!(signals(&o).other_monitor, None);
    }

    #[test]
    fn presentation_mode_always_counts_and_quiet_is_desktop() {
        let o = Observation {
            windows: WindowsState::Presentation,
            ..Observation::default()
        };
        assert_eq!(
            signals(&o).reason().as_deref(),
            Some("windows: presentation mode")
        );
        assert_eq!(signals(&Observation::default()), Signals::default());
    }
}
