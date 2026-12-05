//! Orca link: runs `orca.exe`, watches item and work state, announces changes, and sends
//! what the owner said to the Home Chat (plan section 3). [`Link`] decides whether Orca is
//! there at all before any of that (standalone plan, section 4: Orca is a plug-in).
//!
//! Only these `orca` calls are made:
//!
//! ```text
//! orca.exe bot item list --bot "<bot>" --all --limit 50 --json   (watcher)
//! orca.exe bot work list --bot "<bot>" --json                    (watcher)
//! orca.exe status --json                                         (after a failed call)
//! orca.exe bot chats --bot "<bot>" --json                        (sender)
//! orca.exe agent send orca_session_id:<id> "<marker> <text>" [--retry-request <id>] --json
//! ```

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

use ms_protocol::Announcement;
use thiserror::Error;

pub mod link;
pub mod policy;
pub mod process;
pub mod rows;
pub mod runner;
pub mod sender;

pub use link::{Blocked, Link, LinkConfig, Look, Presence, Step as LinkStep, Switch, SystemLook, locate_orca_exe};

pub use policy::{Held, RecentDone, Snapshot, Step, Update, advance, diff, spoken_title};
pub use rows::{ItemRow, ItemStatus, LinkRow, WorkRow, WorkState};
pub use runner::{Runner, find_orca_exe, result_of};
pub use sender::{SendKind, SendReceipt, Sender};

/// Poll interval while Orca does not answer (plan section 3).
pub const UNREACHABLE_POLL: Duration = Duration::from_secs(60);

/// Item rows asked for per poll. Rows come newest change first, so 50 cover every recent
/// change.
pub const ITEM_LIMIT: &str = "50";

/// How to reach Orca. Comes from the core's settings (plan section 2.7).
#[derive(Debug, Clone)]
pub struct OrcaConfig {
    /// Path to `orca.exe` itself, never `orca.cmd`. [`find_orca_exe`] finds the usual one.
    pub exe: PathBuf,
    /// The bot whose items and work are watched (default `Machine Spirit`).
    pub bot: String,
    /// Per-call timeout (default 10 s).
    pub timeout: Duration,
    /// Poll interval while Orca answers (default 15 s).
    pub poll: Duration,
}

impl Default for OrcaConfig {
    fn default() -> Self {
        Self {
            exe: PathBuf::from("orca.exe"),
            bot: "Machine Spirit".into(),
            timeout: Duration::from_secs(10),
            poll: Duration::from_secs(15),
        }
    }
}

#[derive(Debug, Error)]
pub enum OrcaError {
    #[error("orca.exe not found at {0}")]
    NotFound(PathBuf),
    #[error("orca call timed out")]
    Timeout,
    #[error("orca exited with {code:?}: {stderr}")]
    Failed { code: Option<i32>, stderr: String },
    #[error("orca returned JSON this build cannot read: {0}")]
    BadJson(String),
    /// Orca answered `"ok": false`.
    #[error("orca refused ({code}): {message}")]
    Refused { code: String, message: String, raw: serde_json::Value },
    #[error("Orca is not reachable")]
    Unreachable,
    #[error("the bot has no open Home Chat")]
    NoHomeChat,
    #[error("cannot send: {0}")]
    BadText(String),
    /// The send's answer was lost; it may or may not have arrived, so it was not repeated.
    #[error("the send may or may not have arrived ({0}); not repeated")]
    SendUncertain(String),
    #[error("not implemented")]
    NotImplemented,
}

/// Polls Orca and turns changes into announcements. Not run at all while gaming; the
/// first poll after gaming compares with the pre-game snapshot (that is the roundup).
#[derive(Debug)]
pub struct Watcher {
    runner: Runner,
    last: Option<Snapshot>,
    unreachable: bool,
    logged: HashSet<String>,
}

impl Watcher {
    /// `last` is the snapshot restored from `state.json`, if any. With none, the first
    /// poll only records a snapshot.
    pub fn new(runner: Runner, last: Option<Snapshot>) -> Self {
        Self { runner, last, unreachable: false, logged: HashSet::new() }
    }

    /// One poll. Returns the announcements to queue (possibly none), each carrying its
    /// caption `detail` (contract 2.2).
    pub fn poll(&mut self, now_ms: u64) -> Result<Vec<Announcement>, OrcaError> {
        Ok(self.poll_updates(now_ms)?.into_iter().map(Update::into_announcement).collect())
    }

    /// One poll, with each announcement's longer caption text.
    ///
    /// On a failed call it asks `orca status`; if Orca is not reachable the answer is
    /// [`OrcaError::Unreachable`] and [`Watcher::next_interval`] becomes 60 s. Either way
    /// nothing is announced and the snapshot is kept for the next poll.
    pub fn poll_updates(&mut self, now_ms: u64) -> Result<Vec<Update>, OrcaError> {
        match self.fetch() {
            Ok((items, work)) => {
                if self.unreachable {
                    log::info!("Orca is reachable again");
                }
                self.unreachable = false;
                let step = advance(self.last.as_ref(), items, work, now_ms);
                for u in step.unknown {
                    if self.logged.insert(u.clone()) {
                        log::warn!("unknown {u}; treated as still going");
                    }
                }
                self.last = Some(step.snapshot);
                Ok(step.updates)
            }
            Err(e) => {
                if self.runner.reachable() {
                    self.unreachable = false;
                    log::warn!("orca call failed: {e}");
                    Err(e)
                } else {
                    if !self.unreachable {
                        log::info!("Orca is not reachable ({e}); polling every 60 s");
                    }
                    self.unreachable = true;
                    Err(OrcaError::Unreachable)
                }
            }
        }
    }

    /// When to poll next: 15 s normally, 60 s while Orca is unreachable.
    pub fn next_interval(&self) -> Duration {
        if self.unreachable { UNREACHABLE_POLL } else { self.runner.config.poll }
    }

    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.last.as_ref()
    }

    pub fn is_unreachable(&self) -> bool {
        self.unreachable
    }

    pub fn runner(&self) -> &Runner {
        &self.runner
    }

    fn fetch(&self) -> Result<(Vec<ItemRow>, Vec<WorkRow>), OrcaError> {
        let bot = self.runner.config.bot.as_str();
        let items = self.runner.run_json(&["bot", "item", "list", "--bot", bot, "--all", "--limit", ITEM_LIMIT, "--json"])?;
        let items = rows::parse_items(result_of(&items)?)?;
        let work = self.runner.run_json(&["bot", "work", "list", "--bot", bot, "--json"])?;
        let work = rows::parse_work(result_of(&work)?)?;
        Ok((items, work))
    }
}
