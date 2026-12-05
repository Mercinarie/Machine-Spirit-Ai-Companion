//! Settings, state and where they live (plan section 2.7):
//! `%LOCALAPPDATA%\MachineSpirit\config.toml`, `state.json`, `logs\`.
//! `MACHINE_SPIRIT_HOME` overrides the folder (tests, a second copy for trying things).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ms_protocol::Announcement;
use serde::{Deserialize, Serialize};

use crate::core::{HISTORY_LEN, Toggles};

/// The data folder's name under `%LOCALAPPDATA%`: `MachineSpirit`, unless the build was
/// made with `MACHINE_SPIRIT_DATA_NAME` set (`tools/release.ps1 -Identity test` does, so an
/// installer test never reads or writes the user's data).
pub const DATA_NAME: &str = match option_env!("MACHINE_SPIRIT_DATA_NAME") {
    Some(n) => n,
    None => "MachineSpirit",
};

/// The folder for config, state and logs.
pub fn home_dir() -> PathBuf {
    if let Some(h) = std::env::var_os("MACHINE_SPIRIT_HOME") {
        return PathBuf::from(h);
    }
    default_home_dir()
}

/// `%LOCALAPPDATA%\<DATA_NAME>`, whatever `MACHINE_SPIRIT_HOME` says.
pub fn default_home_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join(DATA_NAME)
}

/// Where the voice service is and how it is run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoicePaths {
    /// The `voice/` folder (holds `machine_spirit_voice`).
    pub project_dir: PathBuf,
    /// The models folder.
    pub models_dir: PathBuf,
    /// The installed app's own Python; `None` in a checkout (`uv run`).
    pub python: Option<PathBuf>,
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

/// Where the owner dragged the body on one monitor: logical pixels from the top left of
/// that monitor's work area, and the size (as `size`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Spot {
    pub x: f64,
    pub y: f64,
    pub size: f64,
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
    /// Extra folders whose programs count as games.
    pub extra_game_folders: Vec<PathBuf>,
    /// Program names that never count as games (e.g. "wallpaper64.exe").
    pub ignore_programs: Vec<String>,
    /// The companion's own mind (`[brain]`): Claude Code on the plan login.
    pub brain: crate::brain_link::BrainSettings,
    /// The Orca plug-in (`[orca]`): Auto / On / Off, the bot, `orca.exe`, the poll.
    pub orca: crate::plugins::orca::OrcaSettings,
    /// The chat panel (`[chat]`): its key, "speak replies", size and dragged-to places.
    pub chat: crate::chat::ChatSettings,
    /// Timers, the status block, the carry note, Local only (`[assistant]`, milestone 4).
    pub assistant: crate::assistant::AssistantSettings,
    /// The brain's lanes (`[lanes]`): their order, the share guard, the local model.
    pub lanes: crate::lanes::LanesSettings,
    /// Start with Windows: the Run key entry (on by default; release builds and the
    /// installed app only, see `startup`).
    pub start_with_windows: bool,
    /// The `uv` executable that runs the voice service in a checkout (the installed app
    /// runs its own Python and does not use it).
    pub uv: String,
    /// The `voice/` project folder of a checkout, run with `uv`; empty means the installed
    /// app's own voice service, else the checkout beside or above the program.
    pub voice_project: String,
    /// The monitor (by name) the owner dragged the body to; its spot in `places` is used
    /// instead of `monitor`, `corner` and `size`. Empty: the corner. "Snap back to corner"
    /// in the tray empties it.
    pub placed_on: String,
    /// Where the owner dragged the body on each monitor, by monitor name. Kept last: TOML
    /// tables come after the plain values.
    pub places: BTreeMap<String, Spot>,
    /// Orca keys from before milestone 2, at the top level: read once, moved under
    /// `[orca]` and never written back.
    #[serde(rename(deserialize = "poll_seconds"), skip_serializing)]
    pub old_poll_seconds: Option<u64>,
    #[serde(rename(deserialize = "bot_name"), skip_serializing)]
    pub old_bot_name: Option<String>,
    #[serde(rename(deserialize = "orca_exe"), skip_serializing)]
    pub old_orca_exe: Option<String>,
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
            extra_game_folders: Vec::new(),
            ignore_programs: Vec::new(),
            brain: Default::default(),
            orca: Default::default(),
            chat: Default::default(),
            assistant: Default::default(),
            lanes: Default::default(),
            // On by default (milestone 6); the tray's "Start with Windows" turns it off.
            start_with_windows: true,
            uv: "uv".into(),
            voice_project: String::new(),
            placed_on: String::new(),
            places: BTreeMap::new(),
            old_poll_seconds: None,
            old_bot_name: None,
            old_orca_exe: None,
        }
    }
}

/// The body's size range (multiples of 360x420 logical pixels).
pub const MIN_SIZE: f64 = 0.5;
pub const MAX_SIZE: f64 = 2.0;

const HEADER: &str = "# Machine Spirit companion settings. Edit while the companion is closed.\n\
# monitor: second (the first monitor that is not the main one; the main one when there is\n\
# only one) | main | a monitor name from the log, e.g. '\\\\.\\DISPLAY2'.\n\
# corner: bottom-right | bottom-left | top-right | top-left. size: 0.5 to 2.0.\n\
# hotkey: hold to talk. If another program holds it, the companion says so once. Keys games\n\
# rarely use: \"Backquote\" (the key under Esc), \"F9\", \"ScrollLock\", \"Pause\".\n\
# How words are spoken: pronounce.toml in this folder.\n\
# placed_on and [places]: where the body was dragged to on each monitor (the tray's\n\
# Position > Snap back to corner goes back to monitor, corner and size).\n\n";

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
                Ok(mut v) => {
                    if v.move_old_keys() {
                        log::info!("settings: the Orca keys moved under [orca]");
                        if let Err(e) = v.save(home) {
                            log::error!("could not write {}: {e}", p.display());
                        }
                    }
                    v.clamped()
                }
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
        if !(MIN_SIZE..=MAX_SIZE).contains(&self.size) || self.size.is_nan() {
            self.size = 1.0;
        }
        self.hold_seconds = self.hold_seconds.clamp(3, 120);
        self.orca = self.orca.clamped();
        self.chat = self.chat.clamped();
        self.lanes = self.lanes.clamped();
        self.places
            .retain(|_, s| s.x.is_finite() && s.y.is_finite() && s.size.is_finite());
        for s in self.places.values_mut() {
            s.size = s.size.clamp(MIN_SIZE, MAX_SIZE);
        }
        self
    }

    /// Moves the top-level Orca keys of an older `config.toml` under `[orca]`. True when
    /// there were any (the file is then written again without them).
    fn move_old_keys(&mut self) -> bool {
        let (poll, bot, exe) = (
            self.old_poll_seconds.take(),
            self.old_bot_name.take(),
            self.old_orca_exe.take(),
        );
        let any = poll.is_some() || bot.is_some() || exe.is_some();
        self.orca.take_old_keys(poll, bot, exe);
        any
    }

    /// The spot the owner dragged the body to, if one is in use: `(monitor name, spot)`.
    pub fn placed(&self) -> Option<(&str, Spot)> {
        let name = self.placed_on.trim();
        if name.is_empty() {
            return None;
        }
        self.places.get(name).map(|s| (name, *s))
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

    /// Where the voice service is: `voice_project` when set (a checkout, run with `uv`),
    /// else the installed app's own (beside the program), else the checkout the program
    /// sits in.
    pub fn voice_paths(&self) -> VoicePaths {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Path::to_path_buf));
        self.voice_paths_from(exe_dir.as_deref(), std::env::current_dir().ok().as_deref())
    }

    fn voice_paths_from(&self, exe_dir: Option<&Path>, cwd: Option<&Path>) -> VoicePaths {
        let checkout = |v: PathBuf, root: &Path| VoicePaths {
            project_dir: v,
            models_dir: root.join("assets").join("voice-models"),
            python: None,
        };
        if !self.voice_project.trim().is_empty() {
            let v = PathBuf::from(self.voice_project.trim());
            let root = v
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| v.clone());
            return checkout(v, &root);
        }
        if let Some(dir) = exe_dir.filter(|d| ms_voice_client::VoiceConfig::is_install(d)) {
            let c = ms_voice_client::VoiceConfig::for_install(dir);
            return VoicePaths {
                project_dir: c.project_dir,
                models_dir: c.models_dir,
                python: c.python,
            };
        }
        for s in [exe_dir, cwd].into_iter().flatten() {
            if let Some(root) = s
                .ancestors()
                .find(|d| d.join("voice").join("pyproject.toml").is_file())
            {
                return checkout(root.join("voice"), root);
            }
        }
        checkout(PathBuf::from("voice"), Path::new(""))
    }
}

/// `state.json`: the last 20 announcements. (The Orca plug-in keeps its own file.)
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// Oldest first.
    pub history: Vec<Announcement>,
    /// The Orca snapshot an older `state.json` held: handed to the Orca plug-in once at
    /// start (it moves it into its own file) and never written back.
    #[serde(rename(deserialize = "snapshot"), skip_serializing)]
    pub old_snapshot: Option<serde_json::Value>,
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
pub(crate) fn write_atomic(path: &Path, contents: &str) -> std::io::Result<()> {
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
    fn voice_paths_prefer_the_setting_then_the_install_then_the_checkout() {
        let root = temp_home("voice-paths");
        let install = root.join("Machine Spirit");
        std::fs::create_dir_all(install.join("voice-runtime")).unwrap();
        std::fs::create_dir_all(install.join("voice").join("machine_spirit_voice")).unwrap();
        std::fs::write(install.join("voice-runtime").join("python.exe"), b"").unwrap();
        std::fs::write(
            install.join("voice").join("machine_spirit_voice").join("__main__.py"),
            b"",
        )
        .unwrap();
        let repo = root.join("repo");
        std::fs::create_dir_all(repo.join("voice")).unwrap();
        std::fs::create_dir_all(repo.join("target").join("release")).unwrap();
        std::fs::write(repo.join("voice").join("pyproject.toml"), b"").unwrap();

        let s = Settings::default();
        let p = s.voice_paths_from(Some(&install), None);
        assert_eq!(p.python, Some(install.join("voice-runtime").join("python.exe")));
        assert_eq!(p.project_dir, install.join("voice"));
        assert_eq!(p.models_dir, install.join("voice-models"));

        let p = s.voice_paths_from(Some(&repo.join("target").join("release")), None);
        assert_eq!(p.python, None);
        assert_eq!(p.project_dir, repo.join("voice"));
        assert_eq!(p.models_dir, repo.join("assets").join("voice-models"));

        // An explicit checkout wins over the install the program sits in.
        let s = Settings { voice_project: repo.join("voice").display().to_string(), ..Settings::default() };
        let p = s.voice_paths_from(Some(&install), None);
        assert_eq!(p.python, None);
        assert_eq!(p.project_dir, repo.join("voice"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn data_folder_name() {
        assert_eq!(
            default_home_dir().file_name().unwrap().to_string_lossy(),
            DATA_NAME
        );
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
    fn dragged_spots_are_kept_per_monitor() {
        let home = temp_home("spots");
        let mut s = Settings::default();
        assert!(s.placed().is_none());
        s.places.insert(
            r"\\.\DISPLAY2".into(),
            Spot {
                x: 120.0,
                y: 40.5,
                size: 1.25,
            },
        );
        s.places.insert(
            r"\\.\DISPLAY1".into(),
            Spot {
                x: 0.0,
                y: 0.0,
                size: 1.0,
            },
        );
        s.placed_on = r"\\.\DISPLAY2".into();
        s.save(&home).unwrap();
        let back = Settings::load_or_create(&home);
        assert_eq!(back, s);
        assert_eq!(
            back.placed(),
            Some((
                r"\\.\DISPLAY2",
                Spot {
                    x: 120.0,
                    y: 40.5,
                    size: 1.25
                }
            ))
        );
        // A spot with a size out of range is brought back into it.
        std::fs::write(
            Settings::path(&home),
            "placed_on = 'A'
[places.A]
x = 1.0
y = 2.0
size = 7.0
",
        )
        .unwrap();
        assert_eq!(
            Settings::load_or_create(&home).placed().unwrap().1.size,
            MAX_SIZE
        );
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
    fn old_top_level_orca_keys_move_under_orca_once() {
        use crate::plugins::orca::OrcaSwitch;
        let home = temp_home("old-orca");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(
            Settings::path(&home),
            "hold_seconds = 7\npoll_seconds = 30\nbot_name = \"Spirit\"\norca_exe = 'D:\\o\\orca.exe'\n",
        )
        .unwrap();
        let s = Settings::load_or_create(&home);
        assert_eq!(s.orca.poll_seconds, 30);
        assert_eq!(s.orca.bot_name, "Spirit");
        assert_eq!(s.orca.orca_exe, r"D:\o\orca.exe");
        assert_eq!(s.orca.enabled, OrcaSwitch::Auto);
        assert_eq!(s.old_poll_seconds, None);
        let text = std::fs::read_to_string(Settings::path(&home)).unwrap();
        assert!(text.contains("[orca]"), "{text}");
        let top: Vec<&str> = text.lines().take_while(|l| !l.starts_with('[')).collect();
        assert!(
            !top.iter().any(|l| l.starts_with("poll_seconds")
                || l.starts_with("bot_name")
                || l.starts_with("orca_exe")),
            "the old keys are gone from the top level: {text}"
        );
        assert_eq!(Settings::load_or_create(&home), s, "read back the same");

        // milestone 1's `orca_exe = "off"` becomes the switch.
        std::fs::write(Settings::path(&home), "orca_exe = \"off\"\n").unwrap();
        let s = Settings::load_or_create(&home);
        assert_eq!(s.orca.enabled, OrcaSwitch::Off);
        assert_eq!(s.orca.orca_exe, "");

        // An [orca] table that is already there wins over a stray old key.
        std::fs::write(
            Settings::path(&home),
            "bot_name = \"Old\"\n[orca]\nenabled = \"on\"\nbot_name = \"New\"\n",
        )
        .unwrap();
        let s = Settings::load_or_create(&home);
        assert_eq!(s.orca.bot_name, "New");
        assert_eq!(s.orca.enabled, OrcaSwitch::On);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn an_old_state_snapshot_is_read_and_not_written_back() {
        let home = temp_home("old-state");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(
            State::path(&home),
            r#"{"snapshot":{"taken_ms":5,"items":[]},"history":[]}"#,
        )
        .unwrap();
        let mut st = State::load(&home);
        assert!(st.old_snapshot.is_some());
        st.old_snapshot.take();
        st.save(&home).unwrap();
        let text = std::fs::read_to_string(State::path(&home)).unwrap();
        assert!(!text.contains("snapshot"), "{text}");
        let _ = std::fs::remove_dir_all(&home);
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
