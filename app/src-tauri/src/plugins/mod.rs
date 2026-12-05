//! Plug-ins: links to other programs that the companion can use when they are there and
//! never needs (standalone plan, section 4). Today there is one, Orca.
//!
//! The rule is that the core never needs a plug-in. The core speaks to them only through
//! general effects, never by name:
//!
//! - [`PluginCtl`] (`Effect::Plugins`): pause while gaming or paused, resume after.
//! - `Effect::Forward { text, origin }`: text the owner addressed to another program
//!   ("tell Orca ...", `/orca ...` when typed); the answer comes back as
//!   `Input::ForwardDone`, whose `Err` is the line to show, worded by the plug-in.
//! - `Input::Announce`: what a plug-in wants said, through the queue like everything else.
//!
//! The shell holds one [`Plugins`] (in `Shared::plugins`) and calls only the methods here.
//! Orca's code is behind the `orca` cargo feature (on by default); `cargo test -p
//! machine-spirit --no-default-features` builds and tests the companion without it.

pub mod orca;

use std::path::PathBuf;
use std::sync::Arc;

use ms_protocol::Announcement;
use tauri::menu::Menu;
use tauri::{AppHandle, Wry};

use crate::core::Origin;
pub use crate::core::PluginCtl;
use crate::settings::Settings;
use crate::shell::Shared;

/// What a plug-in may use of the companion.
#[derive(Clone)]
pub struct Ctx {
    pub app: AppHandle,
    /// `%LOCALAPPDATA%\MachineSpirit`: a plug-in keeps its own files here.
    pub home: PathBuf,
    /// Queues an announcement (through the core, so gaming, pause and mute apply).
    pub announce: Arc<dyn Fn(Announcement) + Send + Sync>,
}

/// Called once when a forward is over: `Err` holds the line to show (one sentence).
pub type ForwardDone = Box<dyn FnOnce(Result<(), String>) + Send>;

/// Every plug-in, started.
pub struct Plugins {
    orca: orca::Orca,
}

impl Plugins {
    /// Starts every plug-in, paused (the core's first effects resume them unless gaming or
    /// paused). `old_orca_snapshot` is what an older `state.json` held for Orca.
    pub fn start(
        ctx: Ctx,
        settings: &Settings,
        old_orca_snapshot: Option<serde_json::Value>,
    ) -> Self {
        Self {
            orca: orca::Orca::start(ctx, &settings.orca, old_orca_snapshot),
        }
    }

    /// Pause or resume (gaming, the user's pause).
    pub fn control(&self, ctl: PluginCtl) {
        self.orca.control(ctl);
    }

    /// Text the owner addressed to another program. Only Orca takes forwards today.
    pub fn forward(&self, text: String, origin: Origin, done: ForwardDone) {
        self.orca.forward(text, origin, done);
    }

    /// Each plug-in's state in one line ("Orca: connected"), for the brain's status block.
    pub fn status(&self) -> Vec<String> {
        vec![self.orca.status()]
    }

    /// Adds each plug-in's line and switch to the tray menu (main thread).
    pub fn add_to_menu(&self, menu: &Menu<Wry>) {
        self.orca.add_to_menu(menu);
    }

    /// A tray menu item; true when it was a plug-in's (main thread).
    pub fn on_menu(&self, shared: &Shared, id: &str) -> bool {
        self.orca.on_menu(shared, id)
    }

    /// Stops every plug-in (quit).
    pub fn stop(&self) {
        self.orca.stop();
    }
}

#[cfg(test)]
mod tests {
    /// The boundary: only the Orca plug-in's live part names Orca's crate.
    #[test]
    fn only_the_orca_plug_in_uses_orca_code() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut stack = vec![src.clone()];
        let mut seen = 0;
        while let Some(dir) = stack.pop() {
            for e in std::fs::read_dir(&dir).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                if p.extension().is_none_or(|x| x != "rs") {
                    continue;
                }
                seen += 1;
                let rel = p
                    .strip_prefix(&src)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                let text = std::fs::read_to_string(&p).unwrap();
                if rel != "plugins/orca/live.rs" && rel != "plugins/mod.rs" {
                    assert!(!text.contains("ms_orca"), "{rel} uses Orca's crate");
                }
            }
        }
        assert!(seen > 10, "looked at {seen} files");
    }
}
