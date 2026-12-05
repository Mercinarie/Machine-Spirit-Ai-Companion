//! What the voice is given to say. Before a line goes to Kokoro:
//! - words from the user's pronunciation list are swapped for how they are said
//!   (`DLSS` becomes "D L S S"), whole words only;
//! - numbers, percentages, decimals and simple times are written out as words;
//! - anything that looks like code, a path or a URL is left exactly as it is.
//!
//! Only the spoken audio changes; the slate keeps the line as written.
//!
//! The list is `pronounce.toml` beside `config.toml` (written with the defaults on first
//! start, read once at start). A written form in capitals (`PR`, `CI`) only matches those
//! exact capitals, so "pr" or "Ci" are left alone; any other written form (`fps`, `Orca`)
//! matches in any case.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// The file written on first start. Also the built-in list when the file is missing or
/// does not parse.
pub const DEFAULT_FILE: &str = r#"# How the Machine Spirit says words. Read when the companion starts.
# Each line under [words] is: written = "spoken". One word each, letters and digits only.
# A written form in capitals (PR, CI) only matches those exact capitals, so "pr" stays as
# it is; any other written form (fps, Orca) matches in any case. A plural with a small s
# ("GPUs", "PRs") is said as the word plus 's.
# Only the voice changes: the caption shows the line as written. Code, paths and URLs are
# never changed.

# Numbers, percentages, decimals and times like 15:42 are read out as words.
read_numbers = true

[words]
DLSS = "D L S S"
GPU = "G P U"
CPU = "C P U"
VRAM = "V RAM"
NAS = "naz"
MCP = "M C P"
WSL = "W S L"
PR = "P R"
CI = "C I"
fps = "F P S"
Orca = "Orka"
AI = "A I"
API = "A P I"
UI = "U I"
TTS = "T T S"
STT = "S T T"
GB = "gigabytes"
MB = "megabytes"
TB = "terabytes"
SSD = "S S D"
USB = "U S B"
HDR = "H D R"
RTX = "R T X"
SSH = "S S H"
URL = "U R L"
JSON = "jason"
TOML = "tommel"
CLI = "C L I"
OK = "okay"
"#;

#[derive(Debug, Deserialize)]
struct File {
    #[serde(default = "yes")]
    read_numbers: bool,
    #[serde(default)]
    words: HashMap<String, String>,
}

fn yes() -> bool {
    true
}

/// The pronunciation list and the number setting.
#[derive(Debug, Clone)]
pub struct Pronounce {
    /// Written form exactly as it must appear: capitals-only entries.
    exact: HashMap<String, String>,
    /// Lower-cased written form: every other entry.
    folded: HashMap<String, String>,
    read_numbers: bool,
}

impl Default for Pronounce {
    fn default() -> Self {
        Self::built_in()
    }
}

impl Pronounce {
    pub fn path(home: &Path) -> PathBuf {
        home.join("pronounce.toml")
    }

    /// The defaults in [`DEFAULT_FILE`].
    pub fn built_in() -> Self {
        Self::parse(DEFAULT_FILE).expect("the default pronunciation list parses")
    }

    /// Reads a list in the `pronounce.toml` format.
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        let f: File = toml::from_str(text)?;
        let mut p = Pronounce {
            exact: HashMap::new(),
            folded: HashMap::new(),
            read_numbers: f.read_numbers,
        };
        for (written, spoken) in f.words {
            let written = written.trim().to_owned();
            if written.is_empty() || !written.chars().all(char::is_alphanumeric) {
                log::warn!("pronounce.toml: {written:?} is not one word; skipped");
                continue;
            }
            if is_capitals(&written) {
                p.exact.insert(written, spoken);
            } else {
                p.folded.insert(written.to_lowercase(), spoken);
            }
        }
        Ok(p)
    }

    /// Reads `pronounce.toml`, writing the defaults first if it does not exist. A file that
    /// does not parse is left for the owner to fix and the defaults are used.
    pub fn load_or_create(home: &Path) -> Self {
        let p = Self::path(home);
        match std::fs::read_to_string(&p) {
            Ok(s) => Self::parse(&s).unwrap_or_else(|e| {
                log::error!("{} does not parse ({e}); using the defaults", p.display());
                Self::built_in()
            }),
            Err(_) => {
                if let Err(e) =
                    std::fs::create_dir_all(home).and_then(|_| std::fs::write(&p, DEFAULT_FILE))
                {
                    log::error!("could not write {}: {e}", p.display());
                }
                Self::built_in()
            }
        }
    }

    /// The line as the voice should get it.
    pub fn speakable(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len() + 16);
        let mut rest = text;
        while !rest.is_empty() {
            let ws = rest.len() - rest.trim_start().len();
            out.push_str(&rest[..ws]);
            rest = &rest[ws..];
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            self.chunk(&rest[..end], &mut out);
            rest = &rest[end..];
        }
        out
    }

    /// One white-space separated chunk.
    fn chunk(&self, chunk: &str, out: &mut String) {
        let lead_len = chunk.len() - chunk.trim_start_matches(LEAD).len();
        let inner = &chunk[lead_len..];
        let core = inner.trim_end_matches(TRAIL);
        let (lead, trail) = (&chunk[..lead_len], &inner[core.len()..]);
        if core.is_empty() || looks_like_code(core) {
            out.push_str(chunk);
            return;
        }
        out.push_str(lead);
        if self.read_numbers
            && let Some(words) = self.number(core)
        {
            out.push_str(&words);
        } else {
            self.words(core, out);
        }
        out.push_str(trail);
    }

    /// Swaps list words in `core`, one run of letters and digits at a time (so "GPU's" and
    /// "GPU-bound" work).
    fn words(&self, core: &str, out: &mut String) {
        let mut run_start = None;
        for (i, c) in core.char_indices().chain([(core.len(), ' ')]) {
            if c.is_alphanumeric() && i < core.len() {
                run_start.get_or_insert(i);
                continue;
            }
            if let Some(s) = run_start.take() {
                let run = &core[s..i];
                match self.lookup(run) {
                    Some(spoken) => out.push_str(&spoken),
                    None => out.push_str(run),
                }
            }
            if i < core.len() {
                out.push(c);
            }
        }
    }

    fn lookup(&self, run: &str) -> Option<String> {
        if let Some(s) = self.exact.get(run) {
            return Some(s.clone());
        }
        if let Some(s) = self.folded.get(&run.to_lowercase()) {
            return Some(s.clone());
        }
        // "GPUs", "PRs": a capitals entry plus a small s.
        let stem = run.strip_suffix('s')?;
        (stem.chars().count() >= 2)
            .then(|| self.exact.get(stem))
            .flatten()
            .map(|s| format!("{s}'s"))
    }

    /// A number form written out, or `None` if `core` is not one.
    fn number(&self, core: &str) -> Option<String> {
        if let Some(n) = core.strip_suffix('%') {
            return plain_number(n).map(|w| format!("{w} percent"));
        }
        if let Some(t) = time(core) {
            return Some(t);
        }
        if let Some(w) = plain_number(core) {
            return Some(w);
        }
        // A number glued to a unit from the list: "60fps", "44GB".
        let split = core.find(|c: char| !c.is_ascii_digit())?;
        let (digits, unit) = core.split_at(split);
        if digits.is_empty() || !unit.chars().all(char::is_alphabetic) {
            return None;
        }
        let spoken = self.lookup(unit)?;
        Some(format!("{} {spoken}", plain_number(digits)?))
    }
}

const LEAD: &[char] = &['"', '\'', '(', '[', '“', '‘'];
const TRAIL: &[char] = &['"', '\'', ')', ']', '.', ',', ';', ':', '!', '?', '”', '’'];

/// Has a capital letter and no small ones.
fn is_capitals(s: &str) -> bool {
    s.chars().any(char::is_uppercase) && !s.chars().any(char::is_lowercase)
}

/// Code, paths, URLs, flags, file names, hotkeys: left exactly as written.
fn looks_like_code(core: &str) -> bool {
    if core.contains("://") || core.starts_with("www.") {
        return true;
    }
    if core.chars().any(|c| {
        matches!(
            c,
            '/' | '\\'
                | '_'
                | '`'
                | '{'
                | '}'
                | '<'
                | '>'
                | '='
                | '|'
                | '$'
                | '@'
                | '#'
                | '~'
                | '^'
                | '*'
                | '+'
                | '&'
        )
    }) {
        return true;
    }
    if core.starts_with('-') && core.chars().nth(1).is_some_and(|c| c.is_alphanumeric()) {
        return true; // a flag: -v, --mood
    }
    if core.contains("::") || core.contains("()") || core.contains("->") {
        return true;
    }
    let b = core.as_bytes();
    for i in 1..b.len().saturating_sub(1) {
        let (l, r) = (b[i - 1], b[i + 1]);
        match b[i] {
            // "core.rs", "v1.2", "e.g": a dot with a letter beside it. "3.5" is a number.
            b'.' if l.is_ascii_alphanumeric()
                && r.is_ascii_alphanumeric()
                && (l.is_ascii_alphabetic() || r.is_ascii_alphabetic()) =>
            {
                return true;
            }
            // "C:", "localhost:8080": a colon inside a word that is not a time.
            b':' if time(core).is_none() => return true,
            _ => {}
        }
    }
    false
}

/// "42", "1,234", "3.5", "0.25". `None` for anything else (versions, leading zeros, ...).
fn plain_number(s: &str) -> Option<String> {
    if let Some((int, frac)) = s.split_once('.') {
        if frac.is_empty() || !frac.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let whole = integer(int)?;
        let digits: Vec<&str> = frac
            .chars()
            .map(|c| ONES[c as usize - '0' as usize])
            .collect();
        return Some(format!("{whole} point {}", digits.join(" ")));
    }
    integer(s)
}

/// "42", "1,234" or "2026" as words.
fn integer(s: &str) -> Option<String> {
    if s.is_empty() {
        return None;
    }
    let digits: String = if s.contains(',') {
        // Groups of three after the first: 1,234,567.
        let mut parts = s.split(',');
        let first = parts.next()?;
        if first.is_empty() || first.len() > 3 {
            return None;
        }
        let mut d = first.to_owned();
        for p in parts {
            if p.len() != 3 {
                return None;
            }
            d.push_str(p);
        }
        d
    } else {
        s.to_owned()
    };
    if !digits.chars().all(|c| c.is_ascii_digit()) || digits.len() > 12 {
        return None;
    }
    if digits.len() > 1 && digits.starts_with('0') {
        return None; // "007", "0042": left to the voice
    }
    let n: u64 = digits.parse().ok()?;
    // A bare four-digit number from 1900 to 2099 reads as a year.
    if !s.contains(',') && (1900..=2099).contains(&n) {
        return Some(year(n));
    }
    Some(words(n))
}

const ONES: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const TENS: [&str; 10] = [
    "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

/// Under a hundred.
fn small(n: u64) -> String {
    let n = n as usize;
    if n < 20 {
        ONES[n].to_owned()
    } else if n.is_multiple_of(10) {
        TENS[n / 10].to_owned()
    } else {
        format!("{}-{}", TENS[n / 10], ONES[n % 10])
    }
}

/// Under a thousand, British style ("one hundred and five").
fn hundreds(n: u64) -> String {
    match (n / 100, n % 100) {
        (0, r) => small(r),
        (h, 0) => format!("{} hundred", ONES[h as usize]),
        (h, r) => format!("{} hundred and {}", ONES[h as usize], small(r)),
    }
}

/// Any number under a trillion.
pub fn words(n: u64) -> String {
    if n < 1000 {
        return hundreds(n);
    }
    let mut parts = Vec::new();
    let mut rest = n;
    for (size, name) in [
        (1_000_000_000, "billion"),
        (1_000_000, "million"),
        (1_000, "thousand"),
    ] {
        if rest >= size {
            parts.push(format!("{} {name}", hundreds(rest / size)));
            rest %= size;
        }
    }
    if rest > 0 {
        // "one thousand and five", "two thousand three hundred".
        if rest < 100 {
            parts.push(format!("and {}", small(rest)));
        } else {
            parts.push(hundreds(rest));
        }
    }
    parts.join(" ")
}

/// 1900 to 2099: "nineteen ninety-nine", "two thousand and five", "twenty twenty-six".
fn year(n: u64) -> String {
    let (hi, lo) = (n / 100, n % 100);
    match (hi, lo) {
        (20, 0) => "two thousand".into(),
        (20, 1..=9) => format!("two thousand and {}", ONES[lo as usize]),
        (_, 0) => format!("{} hundred", small(hi)),
        (_, 1..=9) => format!("{} oh {}", small(hi), ONES[lo as usize]),
        _ => format!("{} {}", small(hi), small(lo)),
    }
}

/// "9:05" -> "nine oh five", "15:42" -> "fifteen forty-two", "10:00" -> "ten o'clock",
/// "18:00" -> "eighteen hundred". Hours 0 to 23, minutes 00 to 59.
fn time(s: &str) -> Option<String> {
    let (h, m) = s.split_once(':')?;
    if h.is_empty() || h.len() > 2 || m.len() != 2 {
        return None;
    }
    if !h.chars().chain(m.chars()).all(|c| c.is_ascii_digit()) {
        return None;
    }
    let (h, m): (u64, u64) = (h.parse().ok()?, m.parse().ok()?);
    if h > 23 || m > 59 {
        return None;
    }
    let hour = small(h);
    Some(match m {
        0 if (1..=12).contains(&h) => format!("{hour} o'clock"),
        0 => format!("{hour} hundred"),
        1..=9 => format!("{hour} oh {}", ONES[m as usize]),
        _ => format!("{hour} {}", small(m)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn say(s: &str) -> String {
        Pronounce::built_in().speakable(s)
    }

    #[test]
    fn the_default_list_says_acronyms_letter_by_letter() {
        assert_eq!(say("DLSS is on."), "D L S S is on.");
        assert_eq!(
            say("The GPU and CPU share VRAM."),
            "The G P U and C P U share V RAM."
        );
        assert_eq!(say("Back up to the NAS"), "Back up to the naz");
        assert_eq!(say("MCP, WSL and CI"), "M C P, W S L and C I");
        assert_eq!(say("Your PR is merged."), "Your P R is merged.");
        assert_eq!(say("Orca says hello"), "Orka says hello");
        assert_eq!(say("orca says hello"), "Orka says hello");
    }

    #[test]
    fn matching_is_whole_word_and_case_aware() {
        // Capitals entries need the exact capitals.
        assert_eq!(say("a pr or a Pr"), "a pr or a Pr");
        assert_eq!(say("cinema and CIA"), "cinema and CIA");
        assert_eq!(say("GPUless"), "GPUless");
        // Other entries match in any case.
        assert_eq!(say("60 FPS and 30 fps"), "sixty F P S and thirty F P S");
        // Inside a word with punctuation, each run counts.
        assert_eq!(say("the GPU's fans"), "the G P U's fans");
        assert_eq!(say("GPU-bound"), "G P U-bound");
        assert_eq!(say("two PRs and three GPUs"), "two P R's and three G P U's");
        // Quotes and brackets around a word stay.
        assert_eq!(say("(DLSS)"), "(D L S S)");
    }

    #[test]
    fn numbers_percentages_and_times_become_words() {
        assert_eq!(say("3 jobs finished"), "three jobs finished");
        assert_eq!(
            say("While you were in battle: 2 jobs finished, 1 needs your decision."),
            "While you were in battle: two jobs finished, one needs your decision."
        );
        assert_eq!(say("85% done"), "eighty-five percent done");
        assert_eq!(say("12.5% left"), "twelve point five percent left");
        assert_eq!(say("delete 44 gigabytes"), "delete forty-four gigabytes");
        assert_eq!(say("44GB free"), "forty-four gigabytes free");
        assert_eq!(say("at 60fps"), "at sixty F P S");
        assert_eq!(
            say("1,234 files"),
            "one thousand two hundred and thirty-four files"
        );
        assert_eq!(say("105 tests"), "one hundred and five tests");
        assert_eq!(
            say("2005 and 2026"),
            "two thousand and five and twenty twenty-six"
        );
        assert_eq!(say("in 1999."), "in nineteen ninety-nine.");
        assert_eq!(say("at 9:05"), "at nine oh five");
        assert_eq!(say("at 15:42."), "at fifteen forty-two.");
        assert_eq!(say("at 10:00"), "at ten o'clock");
        assert_eq!(say("at 18:00"), "at eighteen hundred");
        assert_eq!(say("3.5 seconds"), "three point five seconds");
        assert_eq!(words(1_000_005), "one million and five");
        assert_eq!(words(2_300), "two thousand three hundred");
    }

    #[test]
    fn code_paths_and_urls_are_left_alone() {
        for s in [
            "Open https://github.com/owner/repo/pull/12 now",
            "See www.example.com",
            r"C:\Users\someone\AppData\Local\MachineSpirit\config.toml",
            "D:/Projects/GPU/notes",
            "core.rs and lib.rs",
            "run cargo test --workspace",
            "the ctx_000000000001 dispatch",
            "Ctrl+Alt+M",
            "version 1.2.3",
            "v1.2 and e.g.",
            "localhost:8080",
            "`GPU` in code",
            "item #12",
            "a=b",
            "RTX4090",
            "007",
            "25:99",
        ] {
            assert_eq!(say(s).replace("G P U", "GPU"), s, "{s}");
        }
        // A path keeps its acronyms; the plain word beside it still changes.
        assert_eq!(say("GPU D:/GPU/x"), "G P U D:/GPU/x");
    }

    #[test]
    fn the_owner_can_edit_the_list() {
        let p = Pronounce::parse(
            "read_numbers = false\n[words]\nOmnissiah = \"Om-niss-eye-ah\"\nPR = \"pull request\"\n\"two words\" = \"x\"\n",
        )
        .unwrap();
        assert_eq!(
            p.speakable("Praise the omnissiah, 3 PRs"),
            "Praise the Om-niss-eye-ah, 3 pull request's"
        );
        assert_eq!(p.speakable("DLSS"), "DLSS", "only the listed words");
        assert!(Pronounce::parse("words = 3").is_err());
    }

    #[test]
    fn the_file_is_written_on_first_start() {
        let home = std::env::temp_dir().join(format!("ms-pronounce-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let p = Pronounce::load_or_create(&home);
        assert_eq!(p.speakable("GPU"), "G P U");
        assert_eq!(
            std::fs::read_to_string(Pronounce::path(&home)).unwrap(),
            DEFAULT_FILE
        );
        std::fs::write(Pronounce::path(&home), "[words]\nGPU = \"graphics card\"\n").unwrap();
        assert_eq!(
            Pronounce::load_or_create(&home).speakable("GPU"),
            "graphics card"
        );
        std::fs::write(Pronounce::path(&home), "[words\n").unwrap();
        assert_eq!(Pronounce::load_or_create(&home).speakable("GPU"), "G P U");
        let _ = std::fs::remove_dir_all(&home);
    }
}
