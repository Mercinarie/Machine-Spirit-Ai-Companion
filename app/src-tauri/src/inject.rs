//! The debug flag `--inject <file.jsonl>` (Lane B task 9): feeds announcements and gaming
//! changes from a file, for testing without the other lanes. Format: `docs/contracts/README.md`.

use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use ms_protocol::{InjectAction, InjectLine};

use crate::core::Input;

/// Parses an inject file. Blank lines are skipped; `at_ms` must not go backwards.
pub fn parse(text: &str) -> Result<Vec<InjectLine>, String> {
    let mut out: Vec<InjectLine> = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let l: InjectLine =
            ms_protocol::serde_json::from_str(line).map_err(|e| format!("line {}: {e}", i + 1))?;
        if let Some(prev) = out.last()
            && l.at_ms < prev.at_ms
        {
            return Err(format!("line {}: at_ms goes backwards", i + 1));
        }
        if let InjectAction::Announcement(a) = &l.action {
            a.validate().map_err(|e| format!("line {}: {e}", i + 1))?;
        }
        out.push(l);
    }
    Ok(out)
}

pub fn to_input(action: InjectAction) -> Input {
    match action {
        InjectAction::Announcement(a) => Input::Announce(a),
        InjectAction::Gaming(on) => Input::Gaming(on),
        // Through the same route as heard text.
        InjectAction::Ask(text) => Input::Ask {
            text,
            origin: crate::core::Origin::Voice,
        },
    }
}

/// Finds the file as given, or else relative to any parent of the working directory
/// (`npm run tauri dev` runs the core from `app/src-tauri`).
pub fn resolve(path: &Path) -> Option<PathBuf> {
    if path.is_file() {
        return Some(path.to_path_buf());
    }
    if path.is_absolute() {
        return None;
    }
    let cwd = std::env::current_dir().ok()?;
    cwd.ancestors().map(|d| d.join(path)).find(|p| p.is_file())
}

/// Plays the lines on a thread, `at_ms` after `start`.
pub fn play(lines: Vec<InjectLine>, start: Instant, tx: Sender<crate::shell::Msg>) {
    std::thread::Builder::new()
        .name("inject".into())
        .spawn(move || {
            for l in lines {
                let due = start + Duration::from_millis(l.at_ms);
                if let Some(wait) = due.checked_duration_since(Instant::now()) {
                    std::thread::sleep(wait);
                }
                log::info!("inject at {} ms: {:?}", l.at_ms, l.action);
                if tx
                    .send(crate::shell::Msg::Input(to_input(l.action)))
                    .is_err()
                {
                    return;
                }
            }
        })
        .expect("inject thread");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_demo() {
        let lines = parse(include_str!("../../../docs/contracts/demo.jsonl")).unwrap();
        assert!(lines.len() >= 5);
        assert!(lines.iter().any(|l| l.action == InjectAction::Gaming(true)));
    }

    #[test]
    fn refuses_bad_files() {
        assert!(parse("{\"at_ms\":5,\"gaming\":true}\n{\"at_ms\":4,\"gaming\":false}").is_err());
        assert!(parse("not json").is_err());
        assert!(parse("").unwrap().is_empty());
        let ask = parse("{\"at_ms\":5,\"ask\":\"what is seventeen times three\"}").unwrap();
        assert_eq!(
            ask[0].action,
            InjectAction::Ask("what is seventeen times three".into())
        );
    }
}
