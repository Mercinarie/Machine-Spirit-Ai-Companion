//! `conversation.jsonl`: the rolling conversation, one line per message, and how much of
//! it goes into the next turn. Plain text the owner can read, edit or delete.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Messages kept: the last 40 exchanges.
pub const KEEP_MESSAGES: usize = 80;
/// Messages older than this are dropped at start.
pub const KEEP_MS: u64 = 30 * 24 * 3_600_000;
/// About 1,200 tokens of recent conversation go into a turn.
pub const RECENT_CHARS: usize = 4_800;
/// After this long with nothing said, the conversation is over: the next turn gets only
/// the last two exchanges.
pub const QUIET_MS: u64 = 5 * 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Who {
    Owner,
    Spirit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Voice,
    Typed,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Origin::Voice => "voice",
            Origin::Typed => "typed",
        }
    }
}

/// One line of `conversation.jsonl`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    /// Unix ms.
    pub t: u64,
    pub who: Who,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
    /// Which brain answered (the model), on the spirit's lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brain: Option<String>,
}

#[derive(Debug)]
pub struct Memory {
    path: PathBuf,
    messages: Vec<Message>,
}

impl Memory {
    /// Reads the file, keeps the last [`KEEP_MESSAGES`] younger than [`KEEP_MS`], and
    /// writes it back trimmed. A bad line is skipped.
    pub fn load(path: &Path, now_ms: u64) -> Self {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let all: Vec<Message> = text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        let read = all.len();
        let mut messages: Vec<Message> = all
            .into_iter()
            .filter(|m| now_ms.saturating_sub(m.t) <= KEEP_MS)
            .collect();
        if messages.len() > KEEP_MESSAGES {
            messages.drain(..messages.len() - KEEP_MESSAGES);
        }
        let m = Memory {
            path: path.to_owned(),
            messages,
        };
        let lines = text.lines().filter(|l| !l.trim().is_empty()).count();
        if (m.messages.len() != read || lines != read)
            && let Err(e) = m.rewrite()
        {
            log::warn!("brain: could not trim {}: {e}", path.display());
        }
        m
    }

    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    /// Adds messages (already redacted by the caller) and appends them to the file.
    pub fn add(&mut self, new: &[Message]) {
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        {
            Ok(mut f) => {
                for m in new {
                    if let Ok(line) = serde_json::to_string(m) {
                        let _ = writeln!(f, "{line}");
                    }
                }
            }
            Err(e) => log::warn!("brain: could not write {}: {e}", self.path.display()),
        }
        self.messages.extend_from_slice(new);
        if self.messages.len() > KEEP_MESSAGES {
            self.messages.drain(..self.messages.len() - KEEP_MESSAGES);
        }
    }

    /// Forgets everything: the file is emptied.
    pub fn clear(&mut self) {
        self.messages.clear();
        let _ = std::fs::write(&self.path, "");
    }

    fn rewrite(&self) -> std::io::Result<()> {
        let mut s = String::new();
        for m in &self.messages {
            s.push_str(&serde_json::to_string(m).map_err(std::io::Error::other)?);
            s.push('\n');
        }
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("jsonl.tmp");
        std::fs::write(&tmp, s)?;
        std::fs::rename(tmp, &self.path)
    }

    /// The recent messages that go into a turn at `now_ms`, oldest first: within
    /// [`RECENT_CHARS`], and only the last two exchanges after a quiet spell.
    pub fn recent(&self, now_ms: u64) -> &[Message] {
        let quiet = self
            .messages
            .last()
            .is_none_or(|m| now_ms.saturating_sub(m.t) > QUIET_MS);
        let mut start = self.messages.len();
        let mut chars = 0;
        let cap = if quiet { 4 } else { usize::MAX };
        while start > 0 && self.messages.len() - start < cap {
            let n = self.messages[start - 1].text.chars().count() + 12;
            if chars + n > RECENT_CHARS {
                break;
            }
            chars += n;
            start -= 1;
        }
        // Start on one of the user's lines, so no answer appears without its question.
        while start < self.messages.len() && self.messages[start].who != Who::Owner {
            start += 1;
        }
        &self.messages[start..]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir()
            .join("ms-brain-tests")
            .join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join("conversation.jsonl")
    }

    fn msg(t: u64, who: Who, text: &str) -> Message {
        Message {
            t,
            who,
            text: text.into(),
            origin: None,
            brain: None,
        }
    }

    #[test]
    fn survives_a_restart_and_trims() {
        let p = tmp("restart");
        let now = 100 * 24 * 3_600_000;
        {
            let mut m = Memory::load(&p, now);
            m.add(&[msg(now - KEEP_MS - 1, Who::Owner, "too old")]);
            for i in 0..50 {
                m.add(&[
                    msg(now - 1000 + i, Who::Owner, &format!("q{i}")),
                    msg(now - 999 + i, Who::Spirit, "a"),
                ]);
            }
        }
        std::fs::OpenOptions::new()
            .append(true)
            .open(&p)
            .unwrap()
            .write_all(b"garbage\n")
            .unwrap();
        let m = Memory::load(&p, now);
        assert_eq!(m.messages().len(), KEEP_MESSAGES);
        assert!(!m.messages().iter().any(|x| x.text == "too old"));
        assert_eq!(m.messages().last().unwrap().text, "a");
        // The file was rewritten trimmed, with the bad line gone.
        let lines = std::fs::read_to_string(&p).unwrap().lines().count();
        assert_eq!(lines, KEEP_MESSAGES);
    }

    #[test]
    fn recent_is_bounded_and_starts_with_the_owner() {
        let p = tmp("recent");
        let mut m = Memory::load(&p, 0);
        let now = 10_000_000;
        for i in 0..40 {
            m.add(&[
                msg(now - 100 + i, Who::Owner, &"x".repeat(300)),
                msg(now - 99 + i, Who::Spirit, &"y".repeat(300)),
            ]);
        }
        let r = m.recent(now);
        assert!(!r.is_empty());
        assert_eq!(r[0].who, Who::Owner);
        let chars: usize = r.iter().map(|x| x.text.len()).sum();
        assert!(chars <= RECENT_CHARS);
        // After a quiet spell only the last two exchanges.
        let r = m.recent(now + QUIET_MS + 1000);
        assert_eq!(r.len(), 4);
        assert_eq!(r[0].who, Who::Owner);
        m.clear();
        assert!(m.recent(now).is_empty());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "");
    }
}
