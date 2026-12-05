//! The Orca plug-in (standalone plan, section 4): Orca's work announced, and "tell Orca
//! ..." forwarded to the bot's Home Chat, when Orca is there; nothing at all when it is
//! not.
//!
//! The `[orca]` settings are here and always built, so a build without Orca keeps them.
//! The live part (`orca/live.rs`, crates/ms-orca) is behind the `orca` cargo feature;
//! without it, [`Orca`] is a stand-in that answers a forward with one line.

use serde::{Deserialize, Serialize};

#[cfg(feature = "orca")]
mod live;
#[cfg(not(feature = "orca"))]
pub use absent::Orca;
#[cfg(feature = "orca")]
pub use live::Orca;

/// `[orca] enabled`: whether the companion uses Orca.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OrcaSwitch {
    /// Find Orca by itself: polled only while it is running (the default).
    #[default]
    Auto,
    /// Poll whenever `orca.exe` is there.
    On,
    /// No Orca at all: no calls, no looks; "tell Orca ..." says Orca is switched off.
    Off,
}

/// `[orca]` in `config.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OrcaSettings {
    /// "auto" | "on" | "off".
    pub enabled: OrcaSwitch,
    /// The bot whose work is watched and whose Home Chat gets forwards.
    pub bot_name: String,
    /// Path to `orca.exe` (never `orca.cmd`); empty means find it (PATH, then Orca's
    /// per-user install folder). A path that does not exist means Orca is not found.
    pub orca_exe: String,
    /// Poll interval in seconds while Orca is running (5 to 600).
    pub poll_seconds: u64,
}

impl Default for OrcaSettings {
    fn default() -> Self {
        Self {
            enabled: OrcaSwitch::Auto,
            bot_name: "Machine Spirit".into(),
            orca_exe: String::new(),
            poll_seconds: 15,
        }
    }
}

impl OrcaSettings {
    pub fn clamped(mut self) -> Self {
        self.poll_seconds = self.poll_seconds.clamp(5, 600);
        if self.bot_name.trim().is_empty() {
            self.bot_name = Self::default().bot_name;
        }
        self
    }

    /// Takes the top-level keys of a `config.toml` from before milestone 2. A value the
    /// `[orca]` table already sets wins. Milestone 1's `orca_exe = "off"` becomes the
    /// switch.
    pub fn take_old_keys(&mut self, poll: Option<u64>, bot: Option<String>, exe: Option<String>) {
        let d = Self::default();
        if let Some(p) = poll
            && self.poll_seconds == d.poll_seconds
        {
            self.poll_seconds = p;
        }
        if let Some(b) = bot
            && self.bot_name == d.bot_name
        {
            self.bot_name = b;
        }
        if let Some(e) = exe
            && self.orca_exe.is_empty()
        {
            if e.trim().eq_ignore_ascii_case("off") {
                self.enabled = OrcaSwitch::Off;
            } else {
                self.orca_exe = e;
            }
        }
    }
}

/// The tray's switch items: (menu id, text, switch).
pub const SWITCH_ITEMS: [(&str, &str, OrcaSwitch); 3] = [
    (
        "orca_auto",
        "Auto: use Orca when it is running",
        OrcaSwitch::Auto,
    ),
    ("orca_on", "On", OrcaSwitch::On),
    ("orca_off", "Off", OrcaSwitch::Off),
];

/// What the companion says when a forward did not go (one line each).
pub mod lines {
    pub const OFF: &str = "Orca is switched off, so that did not go to the Home Chat.";
    pub const NOT_FOUND: &str = "Orca is not installed here, so that did not go to the Home Chat.";
    pub const NOT_RUNNING: &str = "Orca is not running, so that did not reach the Home Chat.";
    pub const FAILED: &str = "The message did not reach the Home Chat.";
    pub const NOT_BUILT: &str =
        "This build has no Orca support, so that did not go to the Home Chat.";
}

/// The stand-in when the companion is built without the `orca` feature.
#[cfg(not(feature = "orca"))]
mod absent {
    use tauri::Wry;
    use tauri::menu::Menu;

    use super::{OrcaSettings, lines};
    use crate::core::Origin;
    use crate::plugins::{Ctx, ForwardDone, PluginCtl};
    use crate::shell::Shared;

    pub struct Orca;

    impl Orca {
        pub fn start(_ctx: Ctx, _s: &OrcaSettings, _old: Option<serde_json::Value>) -> Self {
            log::info!("Orca: not in this build");
            Orca
        }
        pub fn control(&self, _ctl: PluginCtl) {}
        pub fn forward(&self, _text: String, _origin: Origin, done: ForwardDone) {
            done(Err(lines::NOT_BUILT.into()));
        }
        pub fn status(&self) -> String {
            "Orca: not in this build".into()
        }
        pub fn add_to_menu(&self, _menu: &Menu<Wry>) {}
        pub fn on_menu(&self, _shared: &Shared, _id: &str) -> bool {
            false
        }
        pub fn stop(&self) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_read_and_write_as_an_orca_table() {
        let s: OrcaSettings = toml::from_str("enabled = \"off\"\npoll_seconds = 1\n").unwrap();
        assert_eq!(s.enabled, OrcaSwitch::Off);
        assert_eq!(s.clamped().poll_seconds, 5);
        let text = toml::to_string(&OrcaSettings::default()).unwrap();
        assert!(text.contains("enabled = \"auto\""), "{text}");
        assert!(toml::from_str::<OrcaSettings>("enabled = \"maybe\"").is_err());
    }

    #[test]
    fn switch_items_cover_every_switch() {
        for sw in [OrcaSwitch::Auto, OrcaSwitch::On, OrcaSwitch::Off] {
            assert_eq!(SWITCH_ITEMS.iter().filter(|(_, _, s)| *s == sw).count(), 1);
        }
        assert!(
            SWITCH_ITEMS
                .iter()
                .all(|(id, _, _)| id.starts_with("orca_"))
        );
    }
}
