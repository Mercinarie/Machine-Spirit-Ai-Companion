//! Keeps secrets out of speech, the slate and the logs. Anything that looks like an API key,
//! a token or a password is replaced with a short word the voice can say ("a key").
//!
//! It works word by word (words are split at white space), so it never needs a regex:
//! - known key prefixes (`sk-`, `ghp_`, `xoxb-`, `AKIA...`, ...) followed by a long random tail;
//! - `Bearer <token>`;
//! - `password=...`, `token: ...`, `api_key=...` and other secret-named pairs;
//! - JSON web tokens (`eyJ...`), long hex strings and long base64-looking strings.

use std::borrow::Cow;

pub const KEY: &str = "a key";
pub const TOKEN: &str = "a token";
pub const PASSWORD: &str = "a password";

/// Names whose value is a secret (`name=value`, `name: value`), lower case.
const SECRET_NAMES: &[&str] = &[
    "password",
    "passwd",
    "pwd",
    "pass",
    "passphrase",
    "secret",
    "token",
    "apikey",
    "api_key",
    "api-key",
    "access_key",
    "accesskey",
    "secret_key",
    "client_secret",
    "private_key",
    "auth",
    "authorization",
];
/// A name ending in one of these after `_` or `-` is secret too (`GITHUB_TOKEN`).
const SECRET_ENDINGS: &[&str] = &["password", "secret", "token", "key", "apikey", "pwd"];

/// Key prefixes and how many random characters must follow for it to count.
const KEY_PREFIXES: &[(&str, usize)] = &[
    ("sk-", 16),
    ("ghp_", 16),
    ("gho_", 16),
    ("ghu_", 16),
    ("ghs_", 16),
    ("ghr_", 16),
    ("github_pat_", 16),
    ("xoxb-", 10),
    ("xoxp-", 10),
    ("xoxa-", 10),
    ("xoxr-", 10),
    ("xoxs-", 10),
    ("xapp-", 10),
    ("glpat-", 16),
    ("hf_", 16),
    ("npm_", 16),
    ("AIza", 20),
    ("sk_live_", 16),
    ("sk_test_", 16),
    ("rk_live_", 16),
    ("pk_live_", 16),
];
/// AWS access key ids: one of these, then 16 capitals or digits.
const AWS_PREFIXES: &[&str] = &["AKIA", "ASIA", "AGPA", "AIDA", "AROA", "ANPA"];

/// Replaces secret-looking words in `text`. Text with none comes back borrowed.
pub fn redact(text: &str) -> Cow<'_, str> {
    let words = spans(text);
    let mut out = String::new();
    let mut copied = 0; // bytes of `text` already handled
    let mut i = 0;
    while i < words.len() {
        let (start, end) = words[i];
        let w = Word::of(&text[start..end], start);
        let next = words.get(i + 1).map(|&(s, e)| Word::of(&text[s..e], s));

        // "Bearer <token>", "password: <value>" and "--password <value>": the secret is
        // the next word. ("Authorization: Bearer x" is left to the Bearer rule.)
        if let Some(n) = &next {
            let with_sep = w.with_separator();
            let pair_name = with_sep
                .strip_suffix(':')
                .or_else(|| with_sep.strip_suffix('='))
                .map(|name| name.trim_end_matches(['"', '\'']))
                .or_else(|| w.core.starts_with('-').then_some(w.core));
            let rep = if w.core.eq_ignore_ascii_case("bearer") && token_like(n.core, 16) {
                Some(TOKEN)
            } else {
                pair_name
                    .filter(|name| {
                        !n.core.is_empty()
                            && !n.core.eq_ignore_ascii_case("bearer")
                            && secret_name(name)
                    })
                    .map(replacement_for)
            };
            if let Some(rep) = rep {
                out.push_str(&text[copied..w.core_start]);
                out.push_str(rep);
                copied = n.core_end;
                i += 2;
                continue;
            }
        }
        if let Some(rep) = secret_word(w.core) {
            out.push_str(&text[copied..w.core_start]);
            out.push_str(rep);
            copied = w.core_end;
        }
        i += 1;
    }
    if copied == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[copied..]);
    Cow::Owned(out)
}

/// Byte spans of the white-space separated words.
fn spans(text: &str) -> Vec<(usize, usize)> {
    let mut v = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices() {
        match (c.is_whitespace(), start) {
            (true, Some(s)) => {
                v.push((s, i));
                start = None;
            }
            (false, None) => start = Some(i),
            _ => {}
        }
    }
    if let Some(s) = start {
        v.push((s, text.len()));
    }
    v
}

/// A word with its surrounding quotes, brackets and sentence marks cut off.
struct Word<'a> {
    whole: &'a str,
    core: &'a str,
    /// Byte offsets of `core` in the full text.
    core_start: usize,
    core_end: usize,
}

const LEAD: &[char] = &['"', '\'', '(', '[', '{', '<', '`', '“', '‘'];
const TRAIL: &[char] = &[
    '"', '\'', ')', ']', '}', '>', '`', '.', ',', ';', ':', '!', '?', '”', '’',
];

impl<'a> Word<'a> {
    fn of(whole: &'a str, at: usize) -> Self {
        let lead = whole.trim_start_matches(LEAD);
        let core = lead.trim_end_matches(TRAIL);
        let core_start = at + (whole.len() - lead.len());
        Word {
            whole,
            core,
            core_start,
            core_end: core_start + core.len(),
        }
    }

    /// The word with a trailing `:` or `=` kept (quotes and brackets still cut).
    fn with_separator(&self) -> &'a str {
        self.whole
            .trim_start_matches(LEAD)
            .trim_end_matches(['"', '\'', ')', ']', '}', '>', '`', ',', '”', '’'])
    }
}

/// True for a name like `password`, `api_key`, `--token`, `"secret"`, `GITHUB_TOKEN`, or
/// the last part of a URL query (`?api_key`).
fn secret_name(name: &str) -> bool {
    let last = name
        .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .next()
        .unwrap_or("")
        .trim_start_matches('-')
        .to_ascii_lowercase();
    if last.is_empty() {
        return false;
    }
    SECRET_NAMES.contains(&last.as_str())
        || SECRET_ENDINGS.iter().any(|e| {
            last.strip_suffix(e)
                .is_some_and(|head| head.ends_with('_') || head.ends_with('-'))
        })
}

fn replacement_for(name: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    if n.contains("pass") || n.contains("pwd") {
        PASSWORD
    } else if n.contains("token") || n.contains("auth") {
        TOKEN
    } else {
        KEY
    }
}

/// What a single word is replaced with, if it is a secret.
fn secret_word(w: &str) -> Option<&'static str> {
    if w.len() < 8 {
        return None;
    }
    // name=value in one word, including inside a URL query (`?api_key=...`).
    if (!w.contains("://") || w.contains('?'))
        && let Some((name, value)) = w.rsplit_once('=').or_else(|| w.split_once(':'))
        && !value.trim_matches(['"', '\'']).is_empty()
        && secret_name(name)
    {
        return Some(replacement_for(name));
    }
    for (prefix, min) in KEY_PREFIXES {
        if let Some(rest) = w.strip_prefix(prefix)
            && token_like(rest, *min)
        {
            return Some(KEY);
        }
    }
    if w.len() == 20
        && AWS_PREFIXES.iter().any(|p| w.starts_with(p))
        && w.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    {
        return Some(KEY);
    }
    // JSON web token: eyJ... with three dot-separated base64url parts.
    if w.starts_with("eyJ")
        && w.len() >= 30
        && w.split('.').count() == 3
        && w.split('.').all(|p| {
            !p.is_empty()
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
    {
        return Some(TOKEN);
    }
    let hex = w.strip_prefix("0x").unwrap_or(w);
    if hex.len() >= 32 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Some(KEY);
    }
    if base64_blob(w) {
        return Some(KEY);
    }
    None
}

/// At least `min` characters of a key's alphabet, with a digit among them (random keys
/// nearly always have one; words like `sk-learning-notes` do not).
fn token_like(s: &str, min: usize) -> bool {
    s.chars().count() >= min
        && s.chars().any(|c| c.is_ascii_digit())
        && s.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~' | '+' | '/' | '=')
        })
}

/// 40 or more base64 characters mixing capitals, small letters and digits, and not a path.
fn base64_blob(w: &str) -> bool {
    w.len() >= 40
        && !w.starts_with('/')
        && !w.contains("//")
        && w.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=' | '-' | '_'))
        && w.chars().any(|c| c.is_ascii_uppercase())
        && w.chars().any(|c| c.is_ascii_lowercase())
        && w.chars().filter(|c| c.is_ascii_digit()).count() >= 4
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(s: &str) -> String {
        redact(s).into_owned()
    }

    #[test]
    fn key_prefixes_become_a_key() {
        assert_eq!(
            r("Use sk-proj-4fG7hJ2kL9mN3pQ8rS1tV6wX0yZ please."),
            "Use a key please."
        );
        assert_eq!(
            r("token ghp_aB3dE5fG7hJ9kL1mN3pQ5rS7tV9wX1yZ3aB5 leaked"),
            "token a key leaked"
        );
        assert_eq!(r("xoxb-1234567890-abcdefghij"), "a key");
        assert_eq!(r("AWS id AKIAIOSFODNN7EXAMPLE."), "AWS id a key.");
        assert_eq!(r("(github_pat_11ABCDEFG0123456789abcdef)"), "(a key)");
    }

    #[test]
    fn bearer_and_jwt_become_a_token() {
        assert_eq!(
            r("Authorization: Bearer abc123DEF456ghi789JKL"),
            "Authorization: a token"
        );
        assert_eq!(
            r(
                "got eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U ok"
            ),
            "got a token ok"
        );
    }

    #[test]
    fn secret_pairs_lose_their_values() {
        assert_eq!(r("login with password=hunter2"), "login with a password");
        assert_eq!(r("password: hunter2, then go"), "a password, then go");
        assert_eq!(r("set OPENAI_API_KEY=abc"), "set a key");
        assert_eq!(r("\"token\": \"abcdef\""), "\"a token\"");
        assert_eq!(r("see https://example.com/x?api_key=1234abcd"), "see a key");
        assert_eq!(r("--password secret123 --user me"), "a password --user me");
    }

    #[test]
    fn long_blobs_become_a_key() {
        assert_eq!(
            r("hash 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08 done"),
            "hash a key done"
        );
        assert_eq!(
            r("blob Zm9vYmFyMTIzNDU2Nzg5MGFiY2RlZmdoaWprbG1ub3BxcnN0dXZ3eHl6QUJD."),
            "blob a key."
        );
    }

    #[test]
    fn ordinary_text_is_left_alone() {
        for s in [
            "The build has failed. Praise the Omnissiah.",
            "Your decision is required: delete the 44 gigabytes of 3D test tools?",
            "Job failed: port build\nCause: the runtime source is missing",
            "machine-spirit-say --mood done --item 12 --dispatch ctx_000000000001",
            "Note: the token was rotated yesterday.",
            "sk-learning-notes are in the folder",
            "Open D:/Projects/Machine Spirit/app/src-tauri/src/core.rs",
            "Read https://github.com/owner/repo/pull/12 when you can.",
            "The passport office opens at 9:30.",
            "antidisestablishmentarianism-is-a-very-long-word-indeed",
            "Commit c1c4bed is on the branch.",
        ] {
            assert!(matches!(redact(s), Cow::Borrowed(_)), "{s} -> {}", r(s));
        }
    }
}
