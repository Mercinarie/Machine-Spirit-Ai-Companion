//! The lines behind the tray's "Say something": a plain list file loaded at start, and
//! the pick (one random line, never the same one twice in a row). Plain Rust with no
//! window code; the core decides whether a picked line may show (see `Core::say_something`).
//!
//! File format (`resources/say-something.txt`): one line per entry, an optional mood in
//! square brackets first (`[info]`, `[done]`, `[failed]`, `[needs-you]`; none means info).
//! Blank lines and lines starting with `#` are ignored; a bad line is skipped with a
//! warning. A missing or empty file falls back to a few built-in lines.

use std::path::{Path, PathBuf};

use ms_protocol::{Mood, validate_text};

pub const FILE_NAME: &str = "say-something.txt";

/// What the list falls back to when its file is missing, empty or all bad.
const BUILT_IN: [&str; 4] = [
    "Greetings, Magos. The Machine Spirit hears you and obeys.",
    "All systems nominal. The incense burns steady.",
    "Have you thanked your machines today?",
    "The cogitator hums with contentment.",
];

/// One line to say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub mood: Mood,
    pub text: String,
}

/// The lines, and which one was said last.
#[derive(Debug, Clone)]
pub struct Lines {
    lines: Vec<Line>,
    last: Option<usize>,
}

impl Default for Lines {
    fn default() -> Self {
        Self::built_in()
    }
}

impl Lines {
    pub fn built_in() -> Self {
        Self {
            lines: BUILT_IN
                .iter()
                .map(|t| Line {
                    mood: Mood::Info,
                    text: (*t).to_owned(),
                })
                .collect(),
            last: None,
        }
    }

    /// Parses the list file's text. Falls back to the built-in lines when none is usable.
    pub fn parse(text: &str) -> Self {
        let mut lines = Vec::new();
        for (i, raw) in text.lines().enumerate() {
            let raw = raw.trim();
            if raw.is_empty() || raw.starts_with('#') {
                continue;
            }
            match parse_line(raw) {
                Ok(l) => lines.push(l),
                Err(e) => log::warn!("say-something: line {} skipped: {e}", i + 1),
            }
        }
        if lines.is_empty() {
            log::warn!("say-something: no usable lines in the list; using the built-in ones");
            return Self::built_in();
        }
        Self { lines, last: None }
    }

    /// Loads the list from the first of `candidates` that reads; built-in lines when none does.
    pub fn load(candidates: &[PathBuf]) -> Self {
        for p in candidates {
            match std::fs::read_to_string(p) {
                Ok(s) => {
                    let l = Self::parse(&s);
                    log::info!("say-something: {} lines from {}", l.len(), p.display());
                    return l;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => log::warn!("say-something: could not read {}: {e}", p.display()),
            }
        }
        log::warn!("say-something: no list file found; using the built-in lines");
        Self::built_in()
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn all(&self) -> &[Line] {
        &self.lines
    }

    /// Picks a line from the random number `r`, never the one picked last (unless it is
    /// the only line), and remembers it.
    pub fn pick(&mut self, r: u64) -> Line {
        let n = self.lines.len();
        let i = match self.last {
            Some(last) if n > 1 => {
                // Choose among the other n - 1 lines.
                let k = (r % (n as u64 - 1)) as usize;
                if k >= last { k + 1 } else { k }
            }
            _ => (r % n as u64) as usize,
        };
        self.last = Some(i);
        self.lines[i].clone()
    }
}

fn parse_line(raw: &str) -> Result<Line, String> {
    let (mood, text) = match raw.strip_prefix('[') {
        Some(rest) => {
            let (tag, text) = rest
                .split_once(']')
                .ok_or_else(|| "a '[' with no closing ']'".to_owned())?;
            let mood = tag
                .trim()
                .parse::<Mood>()
                .map_err(|_| format!("unknown mood [{tag}]"))?;
            (mood, text.trim())
        }
        None => (Mood::Info, raw),
    };
    validate_text(text).map_err(|e| e.to_string())?;
    Ok(Line {
        mood,
        text: text.to_owned(),
    })
}

/// Where the list file may be, best first: the owner's copy in the companion's data
/// folder, next to the program, and `app/src-tauri/resources` of the checkout the program
/// runs from.
pub fn candidates(home: &Path) -> Vec<PathBuf> {
    let mut v = vec![home.join(FILE_NAME)];
    let starts = [std::env::current_exe().ok(), std::env::current_dir().ok()];
    for s in starts.into_iter().flatten() {
        if let Some(dir) = s.parent().filter(|_| s.is_file()) {
            v.push(dir.join(FILE_NAME));
            v.push(dir.join("resources").join(FILE_NAME));
        }
        for a in s.ancestors() {
            let p = a
                .join("app")
                .join("src-tauri")
                .join("resources")
                .join(FILE_NAME);
            if p.is_file() {
                v.push(p);
                break;
            }
        }
    }
    v.dedup();
    v
}

/// A random number from the clock (no need for a random crate for a flavour line).
pub fn random_u64() -> u64 {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    // splitmix64 finaliser, so close clock values still pick different lines.
    let mut z = n.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_moods_comments_and_skips_bad_lines() {
        let l = Lines::parse(
            "# comment\n\nPlain line.\n[done] Finished.\n[needs-you]   Your call.\n[bogus] No.\n[done\n[failed]\n",
        );
        assert_eq!(
            l.all(),
            &[
                Line {
                    mood: Mood::Info,
                    text: "Plain line.".into()
                },
                Line {
                    mood: Mood::Done,
                    text: "Finished.".into()
                },
                Line {
                    mood: Mood::NeedsYou,
                    text: "Your call.".into()
                },
            ]
        );
    }

    #[test]
    fn missing_or_empty_list_falls_back() {
        assert_eq!(Lines::parse("").len(), BUILT_IN.len());
        assert_eq!(
            Lines::parse("# only a comment\n[bogus] x\n").len(),
            BUILT_IN.len()
        );
        let l = Lines::load(&[PathBuf::from("Z:/no/such/dir/say-something.txt")]);
        assert_eq!(l.len(), BUILT_IN.len());
        assert!(l.all().iter().all(|x| x.mood == Mood::Info));
    }

    #[test]
    fn never_repeats_the_previous_line() {
        let mut l = Lines::parse("A.\nB.\nC.\n");
        let mut prev = l.pick(0).text;
        for r in 0..500u64 {
            let t = l.pick(r.wrapping_mul(2_654_435_761)).text;
            assert_ne!(t, prev, "r = {r}");
            prev = t;
        }
        // Every line is reachable.
        let mut seen = std::collections::HashSet::new();
        for r in 0..50u64 {
            seen.insert(l.pick(r.wrapping_mul(2_654_435_761) >> 7).text);
        }
        assert_eq!(seen.len(), 3);
    }

    #[test]
    fn a_single_line_may_repeat() {
        let mut l = Lines::parse("Only.\n");
        assert_eq!(l.pick(1).text, "Only.");
        assert_eq!(l.pick(2).text, "Only.");
    }

    #[test]
    fn the_shipped_list_is_valid() {
        let text = include_str!("../resources/say-something.txt");
        let l = Lines::parse(text);
        assert!(l.len() >= 20, "{} lines", l.len());
        for x in l.all() {
            assert!(
                x.text.split_whitespace().count() < 15,
                "too long: {}",
                x.text
            );
        }
        let info = l.all().iter().filter(|x| x.mood == Mood::Info).count();
        assert!(info * 2 > l.len(), "mostly info");
        // No line was skipped: one entry per non-comment, non-blank row.
        let rows = text
            .lines()
            .filter(|r| !r.trim().is_empty() && !r.trim().starts_with('#'))
            .count();
        assert_eq!(rows, l.len());
    }
}
