//! The carry note (standalone plan, section 2): a short summary that survives restarts,
//! so he still knows tomorrow what you were talking about today. `carry-note.md` in the
//! brain's folder, plain text the owner can read, edit or delete; the one before is kept
//! as `carry-note.prev.md`.
//!
//! It is rewritten by one cheap Claude call (never the local model) when a conversation
//! has gone quiet and before a clean quit, from the old note and the messages since it was
//! written. The file's modified time marks how far the note goes: messages after it are
//! the ones not yet folded in. The instruction is fixed: lasting facts and open threads,
//! no small talk, nothing that looks like a secret, under [`MAX_CHARS`].

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::{Files, Message, Who};

/// The note is never longer than this.
pub const MAX_CHARS: usize = 1_200;
/// At most this much of the conversation goes into one rewrite.
pub const MAX_CONVERSATION_CHARS: usize = 6_000;

/// The rewrite call's whole system prompt.
pub const INSTRUCTION: &str = "\
You keep the carry note of the Machine Spirit, a desktop companion: a short memory that survives restarts. \
You are given the current note and the conversation since it was written. Write the new note.
Keep lasting facts about the owner and what they prefer, what they are working on, and open threads, plans or promises.
Drop small talk, one-off questions that were answered, and anything finished.
Never keep anything that looks like a password, key, token, card number or other secret.
Write plain short sentences, one idea per line, no headings, no markdown, at most 1000 characters.
Reply with the new note only. If nothing is worth keeping, reply with the current note unchanged.
";

/// The current note, or empty.
pub fn load(files: &Files) -> String {
    std::fs::read_to_string(files.carry_note())
        .unwrap_or_default()
        .trim()
        .to_owned()
}

/// When the note was last written (Unix ms), 0 when there is none.
pub fn written_at(files: &Files) -> u64 {
    std::fs::metadata(files.carry_note())
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64)
}

/// The messages not yet folded into the note.
pub fn unsummarised(files: &Files, messages: &[Message]) -> Vec<Message> {
    let since = written_at(files);
    messages.iter().filter(|m| m.t > since).cloned().collect()
}

/// Writes a new note (the old one becomes `carry-note.prev.md`) and marks it as covering
/// messages up to `through_ms`.
pub fn save(files: &Files, note: &str, through_ms: u64) -> std::io::Result<()> {
    let p = files.carry_note();
    std::fs::create_dir_all(&files.dir)?;
    if p.is_file() {
        let _ = std::fs::copy(&p, files.carry_prev());
    }
    let tmp = p.with_extension("md.tmp");
    std::fs::write(&tmp, format!("{}\n", note.trim()))?;
    std::fs::rename(&tmp, &p)?;
    if through_ms > 0 {
        let t = UNIX_EPOCH + Duration::from_millis(through_ms);
        let t = t.min(SystemTime::now());
        let f = std::fs::File::options().write(true).open(&p)?;
        f.set_modified(t)?;
    }
    Ok(())
}

/// Deletes the note and the one before ("Forget everything").
pub fn forget(files: &Files) {
    for p in [files.carry_note(), files.carry_prev()] {
        if p.is_file()
            && let Err(e) = std::fs::remove_file(&p)
        {
            log::warn!("brain: could not delete {}: {e}", p.display());
        }
    }
}

/// The rewrite call's message: the current note and the conversation since (the newest
/// [`MAX_CONVERSATION_CHARS`] of it).
pub fn rewrite_prompt(note: &str, messages: &[Message]) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut chars = 0;
    for m in messages.iter().rev() {
        let who = match m.who {
            Who::Owner => "Owner",
            Who::Spirit => "Spirit",
        };
        let l = format!("{who}: {}", m.text.trim());
        chars += l.chars().count() + 1;
        if chars > MAX_CONVERSATION_CHARS {
            break;
        }
        lines.push(l);
    }
    lines.reverse();
    format!(
        "Current note:\n{}\n\nConversation since, oldest first:\n{}\n\nWrite the new note.\n",
        if note.trim().is_empty() {
            "(none yet)"
        } else {
            note.trim()
        },
        lines.join("\n")
    )
}

/// The model's reply made into a note: no code fences or headings, secrets taken out, cut
/// to [`MAX_CHARS`] at a line or sentence end.
pub fn clean(reply: &str, redact: &dyn Fn(&str) -> String) -> String {
    let text: Vec<&str> = reply
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim_start().starts_with("```"))
        .map(|l| l.trim_start_matches('#').trim_start())
        .collect();
    let text = redact(text.join("\n").trim());
    if text.chars().count() <= MAX_CHARS {
        return text;
    }
    let cut: String = text.chars().take(MAX_CHARS).collect();
    let end = cut
        .rfind('\n')
        .or_else(|| cut.rfind(". ").map(|i| i + 1))
        .filter(|&i| i > MAX_CHARS / 2)
        .unwrap_or(cut.len());
    cut[..end].trim().to_owned()
}

/// True when `path` holds a note (for logs).
pub fn exists(path: &Path) -> bool {
    path.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(tag: &str) -> Files {
        let d = std::env::temp_dir()
            .join("ms-brain-tests")
            .join(format!("carry-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Files::new(d)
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
    fn the_note_is_capped_and_cleaned() {
        let none = |s: &str| s.to_owned();
        assert_eq!(
            clean("```\n# Note\nLikes tea.\n```", &none),
            "Note\nLikes tea."
        );
        let long = "Owner likes short answers. ".repeat(100);
        let c = clean(&long, &none);
        assert!(c.chars().count() <= MAX_CHARS, "{}", c.len());
        assert!(c.ends_with('.'), "{c}");
        let redact = |s: &str| s.replace("sk-secret", "[removed]");
        assert_eq!(clean("Key is sk-secret.", &redact), "Key is [removed].");
    }

    #[test]
    fn saving_keeps_the_last_one_and_marks_what_it_covers() {
        let f = files("save");
        assert_eq!(load(&f), "");
        assert_eq!(written_at(&f), 0);
        let msgs = vec![
            msg(1_000_000, Who::Owner, "I am building a companion."),
            msg(2_000_000, Who::Spirit, "Noted."),
        ];
        assert_eq!(unsummarised(&f, &msgs).len(), 2);
        save(&f, "Builds a companion.", 2_000_000).unwrap();
        assert_eq!(load(&f), "Builds a companion.");
        assert!(unsummarised(&f, &msgs).is_empty());
        let later = [msg(3_000_000, Who::Owner, "x")];
        assert_eq!(unsummarised(&f, &later).len(), 1);
        save(&f, "Second.", 3_000_000).unwrap();
        assert_eq!(
            std::fs::read_to_string(f.carry_prev()).unwrap().trim(),
            "Builds a companion."
        );
        forget(&f);
        assert!(!exists(&f.carry_note()) && !exists(&f.carry_prev()));
    }

    #[test]
    fn the_prompt_has_the_note_and_the_newest_conversation() {
        let msgs: Vec<Message> = (0..200)
            .map(|i| msg(i, Who::Owner, &format!("message {i} {}", "x".repeat(50))))
            .collect();
        let p = rewrite_prompt("", &msgs);
        assert!(p.contains("(none yet)"));
        assert!(p.contains("message 199"));
        assert!(!p.contains("message 0 "));
        assert!(p.len() < MAX_CONVERSATION_CHARS + 400);
        assert!(INSTRUCTION.contains("secret"));
    }
}
