//! Settings, state and where they live (plan section 2.7):
//! `%LOCALAPPDATA%\MachineSpirit\config.toml`, `state.json`, `logs\`.
//! `MACHINE_SPIRIT_HOME` overrides the folder (tests, a second copy for trying things).

use std::path::{Path, PathBuf};

use ms_protocol::Announcement;
use serde::{Deserialize, Serialize};

use crate::core::{HISTORY_LEN, Toggles};

/// The folder for config, state and logs.
pub fn home_dir() -> PathBuf {
    if let Some(h) = std::env::var_os("MACHINE_SPIRIT_HOME") {
        return PathBuf::from(h);
    }
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("MachineSpirit")
}

/// Which monitor the body appears on (`monitor` in `config.toml`): `"second"` (the default:
/// the first monitor that is not the main one, or the main one when there is only one),
/// `"main"`, or a monitor's name as Windows gives it and the log shows (`'\\.\DISPLAY2'`).
/// A named monitor that is not plugged in falls back to `"second"`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum MonitorChoice {
    #[default]
    Second,
    Main,
    Named(String),
}

impl From<String> for MonitorChoice {
    fn from(s: String) -> Self {
        let t = s.trim();
        match t.to_ascii_lowercase().as_str() {
            "" | "second" | "secondary" => MonitorChoice::Second,
            "main" | "primary" => MonitorChoice::Main,
            _ => MonitorChoice::Named(t.to_string()),
        }
    }
}

impl From<MonitorChoice> for String {
    fn from(m: MonitorChoice) -> Self {
        match m {
            MonitorChoice::Second => "second".into(),
            MonitorChoice::Main => "main".into(),
            MonitorChoice::Named(n) => n,
        }
    }
}

impl Serialize for MonitorChoice {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&String::from(self.clone()))
    }
}

impl<'de> Deserialize<'de> for MonitorChoice {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d).map(MonitorChoice::from)
    }
}

/// Which corner of the chosen monitor's work area the body sits in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Corner {
    #[default]
    BottomRight,
    BottomLeft,
    TopRight,
    TopLeft,
}

impl Corner {
    /// The side of the monitor this corner is on (the body mirrors to match).
    pub fn side(self) -> ms_protocol::Side {
        match self {
            Corner::BottomLeft | Corner::TopLeft => ms_protocol::Side::Left,
            Corner::BottomRight | Corner::TopRight => ms_protocol::Side::Right,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The monitor the body appears on: "second" (default), "main" or a monitor name.
    pub monitor: MonitorChoice,
    /// Corner of that monitor's work area (which leaves out the monitor's taskbar).
    pub corner: Corner,
    /// Size of the body window as a multiple of 360x420 logical pixels (0.5 to 2.0).
    pub size: f64,
    /// How long a pop-up stays, in seconds.
    pub hold_seconds: u64,
    /// Push-to-talk hotkey, e.g. "Ctrl+Alt+M".
    pub hotkey: String,
    /// Wake word on.
    pub wake_word: bool,
    /// The phrase the wake word listens for (given to the spotter as text).
    pub wake_phrase: String,
    /// Full mute: no pop-ups, no sound; updates go to the history only.
    pub mute: bool,
    /// Pop up with text only, no speech.
    pub text_only: bool,
    /// Paused until resumed from the tray (the 1-hour pause is not kept).
    pub paused: bool,
    /// Voice name for the voice service; empty means its default.
    pub voice: String,
    /// Orca poll interval in seconds.
    pub poll_seconds: u64,
    /// The bot whose work is watched and whose Home Chat gets replies.
    pub bot_name: String,
    /// Path to `orca.exe` (never `orca.cmd`); empty means find it.
    pub orca_exe: String,
    /// Extra folders whose programs count as games.
    pub extra_game_folders: Vec<PathBuf>,
    /// Program names that never count as games (e.g. "wallpaper64.exe").
    pub ignore_programs: Vec<String>,
    /// Register in Windows' Run key (release builds only).
    pub start_with_windows: bool,
    /// The `uv` executable that runs the voice service.
    pub uv: String,
    /// The `voice/` project folder; empty means find it beside or above the program.
    pub voice_project: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            monitor: MonitorChoice::Second,
            corner: Corner::BottomRight,
            size: 1.0,
            hold_seconds: 10,
            hotkey: "Ctrl+Alt+M".into(),
            wake_word: true,
            wake_phrase: ms_voice_client::DEFAULT_WAKE_PHRASE.into(),
            mute: false,
            text_only: false,
            paused: false,
            voice: String::new(),
            poll_seconds: 15,
            bot_name: "Machine Spirit".into(),
            orca_exe: String::new(),
            extra_game_folders: Vec::new(),
            ignore_programs: Vec::new(),
            // Off until the owner turns it on from the tray (after the acceptance run).
            start_with_windows: false,
            uv: "uv".into(),
            voice_project: String::new(),
        }
    }
}

const HEADER: &str = "# Machine Spirit companion settings. Edit while the companion is closed.\n\
# monitor: second (the first monitor that is not the main one; the main one when there is\n\
# only one) | main | a monitor name from the log, e.g. '\\\\.\\DISPLAY2'.\n\
# corner: bottom-right | bottom-left | top-right | top-left. size: 0.5 to 2.0.\n\n";

impl Settings {
    pub fn path(home: &Path) -> PathBuf {
        home.join("config.toml")
    }

    /// Reads `config.toml`, writing the defaults first if it does not exist. A file that
    /// does not parse is kept aside as `config.toml.bad` and the defaults are used.
    pub fn load_or_create(home: &Path) -> Self {
        let p = Self::path(home);
        match std::fs::read_to_string(&p) {
            Ok(s) => match toml::from_str::<Settings>(&s) {
                Ok(v) => v.clamped(),
                Err(e) => {
                    log::error!("{} does not parse ({e}); using defaults", p.display());
                    let _ = std::fs::rename(&p, p.with_extension("toml.bad"));
                    let d = Settings::default();
                    let _ = d.save(home);
                    d
                }
            },
            Err(_) => {
                let d = Settings::default();
                if let Err(e) = d.save(home) {
                    log::error!("could not write {}: {e}", p.display());
                }
                d
            }
        }
    }

    pub fn save(&self, home: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(home)?;
        let body = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        write_atomic(&Self::path(home), &format!("{HEADER}{body}"))
    }

    fn clamped(mut self) -> Self {
        if !(0.5..=2.0).contains(&self.size) || self.size.is_nan() {
            self.size = 1.0;
        }
        self.hold_seconds = self.hold_seconds.clamp(3, 120);
        self.poll_seconds = self.poll_seconds.clamp(5, 600);
        self
    }

    pub fn toggles(&self) -> Toggles {
        Toggles {
            mute: self.mute,
            text_only: self.text_only,
            wake_word: self.wake_word,
        }
    }

    pub fn set_toggles(&mut self, t: Toggles) {
        self.mute = t.mute;
        self.text_only = t.text_only;
        self.wake_word = t.wake_word;
    }

    /// `orca.exe` from the setting, else on PATH, else Orca's default install folder.
    pub fn orca_exe_path(&self) -> PathBuf {
        if !self.orca_exe.trim().is_empty() {
            return PathBuf::from(self.orca_exe.trim());
        }
        if let Some(path) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path) {
                let p = dir.join("orca.exe");
                if p.is_file() {
                    return p;
                }
            }
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            return PathBuf::from(local).join(r"Programs\orca\resources\bin\orca.exe");
        }
        PathBuf::from("orca.exe")
    }

    /// The `voice/` project folder and the repo root above it, if found.
    pub fn voice_paths(&self) -> (PathBuf, PathBuf) {
        if !self.voice_project.trim().is_empty() {
            let v = PathBuf::from(self.voice_project.trim());
            let root = v
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| v.clone());
            return (v, root.join("assets").join("voice-models"));
        }
        let starts = [std::env::current_exe().ok(), std::env::current_dir().ok()];
        for s in starts.into_iter().flatten() {
            if let Some(root) = s
                .ancestors()
                .find(|d| d.join("voice").join("pyproject.toml").is_file())
            {
                return (root.join("voice"), root.join("assets").join("voice-models"));
            }
        }
        (
            PathBuf::from("voice"),
            PathBuf::from("assets").join("voice-models"),
        )
    }
}

/// `state.json`: the last Orca snapshot and the last 20 announcements.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub snapshot: Option<ms_orca::Snapshot>,
    /// Oldest first.
    pub history: Vec<Announcement>,
}

impl State {
    pub fn path(home: &Path) -> PathBuf {
        home.join("state.json")
    }

    pub fn load(home: &Path) -> Self {
        let p = Self::path(home);
        let Ok(s) = std::fs::read_to_string(&p) else {
            return State::default();
        };
        match ms_protocol::serde_json::from_str::<State>(&s) {
            Ok(mut st) => {
                let n = st.history.len();
                if n > HISTORY_LEN {
                    st.history.drain(..n - HISTORY_LEN);
                }
                st.history.retain(|a| a.validate().is_ok());
                st
            }
            Err(e) => {
                log::error!(
                    "{} does not parse ({e}); starting with an empty state",
                    p.display()
                );
                State::default()
            }
        }
    }

    pub fn save(&self, home: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(home)?;
        let body =
            ms_protocol::serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        write_atomic(&Self::path(home), &body)
    }
}

/// Writes to a temporary file and renames it over the target, so a crash mid-write never
/// leaves half a file.
fn write_atomic(path: &Path, contents: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, contents)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_home(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("ms-settings-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn first_run_writes_the_defaults_and_reads_them_back() {
        let home = temp_home("first");
        let s = Settings::load_or_create(&home);
        assert_eq!(s, Settings::default());
        assert!(Settings::path(&home).is_file());
        let mut changed = s.clone();
        changed.set_toggles(Toggles {
            mute: true,
            text_only: true,
            wake_word: false,
        });
        changed.corner = Corner::TopLeft;
        changed.monitor = MonitorChoice::Named(r"\\.\DISPLAY3".into());
        changed.save(&home).unwrap();
        let again = Settings::load_or_create(&home);
        assert_eq!(again, changed);
        assert!(again.text_only, "text-only is persisted");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn partial_and_bad_files() {
        let home = temp_home("partial");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(Settings::path(&home), "hold_seconds = 7\nsize = 9.0\n").unwrap();
        let s = Settings::load_or_create(&home);
        assert_eq!(s.hold_seconds, 7);
        assert_eq!(s.size, 1.0, "out-of-range size falls back");
        assert_eq!(s.hotkey, "Ctrl+Alt+M");
        assert_eq!(
            s.monitor,
            MonitorChoice::Second,
            "no monitor line: the second monitor"
        );
        std::fs::write(Settings::path(&home), "hold_seconds = \"soon\"").unwrap();
        assert_eq!(Settings::load_or_create(&home), Settings::default());
        assert!(home.join("config.toml.bad").is_file());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn monitor_choice_reads_and_writes_as_text() {
        let read = |v: &str| {
            toml::from_str::<Settings>(&format!("monitor = {v}\n"))
                .unwrap()
                .monitor
        };
        assert_eq!(read(r#""second""#), MonitorChoice::Second);
        assert_eq!(read(r#""Primary""#), MonitorChoice::Main);
        assert_eq!(read(r#""main""#), MonitorChoice::Main);
        assert_eq!(read(r#""""#), MonitorChoice::Second);
        assert_eq!(
            read(r"'\\.\DISPLAY2'"),
            MonitorChoice::Named(r"\\.\DISPLAY2".into())
        );
        let text = toml::to_string_pretty(&Settings::default()).unwrap();
        assert!(text.contains(r#"monitor = "second""#), "{text}");
    }

    #[test]
    fn state_round_trip_keeps_twenty() {
        let home = temp_home("state");
        let mut st = State::default();
        for i in 0..25 {
            st.history.push(
                Announcement::new(
                    ms_protocol::Source::Say,
                    ms_protocol::Mood::Done,
                    format!("n{i}"),
                    i,
                )
                .unwrap(),
            );
        }
        st.save(&home).unwrap();
        let back = State::load(&home);
        assert_eq!(back.history.len(), HISTORY_LEN);
        assert_eq!(back.history[0].text, "n5");
        assert_eq!(State::load(&temp_home("none")), State::default());
        let _ = std::fs::remove_dir_all(&home);
    }
}
