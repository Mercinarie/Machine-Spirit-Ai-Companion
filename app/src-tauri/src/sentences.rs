//! The sentence cutter (standalone plan 1, "Streaming into the slate and into Kokoro"): it
//! collects the brain's answer as it streams in and lets go of whole sentences, so the
//! voice starts on the first sentence instead of waiting for the whole answer.
//!
//! A sentence ends at `.`, `!`, `?` or `…` followed by white space, or at a line break. A
//! cut needs a minimum length, and never falls after a common abbreviation ("e.g.") or a
//! lone letter or number ("U.S.", "3."), so those do not cut early. At most about
//! [`SPOKEN_CAP`] characters are spoken; the rest is only shown.

/// Shortest piece released at a sentence end (a line break always cuts).
pub const MIN_SENTENCE: usize = 16;
/// Spoken characters per answer, about; the slate shows the rest.
pub const SPOKEN_CAP: usize = 600;

const ABBREVIATIONS: &[&str] = &[
    "e.g", "i.e", "etc", "vs", "mr", "mrs", "ms", "dr", "st", "no", "approx", "fig", "cf",
];

#[derive(Debug, Default)]
pub struct Cutter {
    buf: String,
    spoken: usize,
    /// The cap was reached: nothing more is let go.
    full: bool,
}

impl Cutter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a piece of the answer and returns the sentences now complete.
    pub fn push(&mut self, piece: &str) -> Vec<String> {
        self.buf.push_str(piece);
        let mut out = Vec::new();
        while let Some(end) = self.cut_at() {
            let rest = self.buf.split_off(end);
            let s = std::mem::replace(&mut self.buf, rest);
            self.release(&s, &mut out);
        }
        out
    }

    /// The answer has ended: whatever is left, if anything.
    pub fn finish(&mut self) -> Option<String> {
        let s = std::mem::take(&mut self.buf);
        let mut out = Vec::new();
        self.release(&s, &mut out);
        out.pop()
    }

    fn release(&mut self, raw: &str, out: &mut Vec<String>) {
        let s = clean(raw);
        if s.is_empty() || self.full {
            return;
        }
        let n = s.chars().count();
        if self.spoken > 0 && self.spoken + n > SPOKEN_CAP {
            self.full = true;
            return;
        }
        self.spoken += n;
        out.push(s);
    }

    /// Byte index just after the first sentence end in the buffer, if there is one.
    fn cut_at(&self) -> Option<usize> {
        let b = &self.buf;
        let mut it = b.char_indices().peekable();
        while let Some((i, c)) = it.next() {
            let after = i + c.len_utf8();
            if c == '\n' {
                if !b[..i].trim().is_empty() {
                    return Some(after);
                }
                continue;
            }
            if !matches!(c, '.' | '!' | '?' | '…') {
                continue;
            }
            // Only at white space after the mark (more text must have arrived to know).
            let &(_, next) = it.peek()?;
            if !next.is_whitespace() {
                continue;
            }
            if b[..after].trim().chars().count() < MIN_SENTENCE {
                continue;
            }
            if c == '.' && !ends_sentence(&b[..i]) {
                continue;
            }
            return Some(after);
        }
        None
    }
}

/// False when the word before a full stop is an abbreviation or a lone letter or digits.
fn ends_sentence(before: &str) -> bool {
    let word = before
        .rsplit(|c: char| c.is_whitespace() || c == '(')
        .next()
        .unwrap_or("")
        .to_lowercase();
    if word.chars().count() == 1 && word.chars().all(char::is_alphanumeric) {
        return false;
    }
    // Dotted initials: "U.S.", "e.g.".
    if word.contains('.')
        && word
            .split('.')
            .all(|p| p.chars().count() <= 2 && p.chars().all(char::is_alphabetic))
    {
        return false;
    }
    // "1." starting a numbered line; "the answer is 51." does end a sentence.
    let line = before
        .rsplit('\n')
        .next()
        .unwrap_or("")
        .trim()
        .to_lowercase();
    if line == word && !word.is_empty() && word.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    !ABBREVIATIONS.contains(&word.as_str())
}

/// Markdown marks the persona asks the model not to use, taken out of speech anyway.
fn clean(s: &str) -> String {
    let s = s.replace("**", "").replace("__", "").replace('`', "");
    let s = s.trim().trim_start_matches(['#', '-', '*', '>']).trim();
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(pieces: &[&str]) -> Vec<String> {
        let mut c = Cutter::new();
        let mut out: Vec<String> = pieces.iter().flat_map(|p| c.push(p)).collect();
        out.extend(c.finish());
        out
    }

    #[test]
    fn cuts_whole_sentences_as_they_arrive() {
        let mut c = Cutter::new();
        assert!(c.push("Seventeen times three is f").is_empty());
        assert!(
            c.push("ifty-one.").is_empty(),
            "no cut until the next word shows it ended"
        );
        assert_eq!(
            c.push(" The Omnissiah approves."),
            ["Seventeen times three is fifty-one."]
        );
        assert_eq!(c.finish().as_deref(), Some("The Omnissiah approves."));
        assert_eq!(c.finish(), None);
    }

    #[test]
    fn short_pieces_and_abbreviations_do_not_cut() {
        assert_eq!(
            feed(&["Yes. It is done, e.g. the backup and the logs are kept. Next one."]),
            [
                "Yes. It is done, e.g. the backup and the logs are kept.",
                "Next one."
            ]
        );
        assert_eq!(
            feed(&["Version 2.1 is out in the U.S. today, sir. Good."]),
            ["Version 2.1 is out in the U.S. today, sir.", "Good."]
        );
        assert_eq!(
            feed(&["The answer is 51. That is all for now."]),
            ["The answer is 51.", "That is all for now."]
        );
    }

    #[test]
    fn line_breaks_cut_and_markdown_is_not_spoken() {
        assert_eq!(
            feed(&["**Done**\n", "- first thing\n", "## Heading\nlast `code`"]),
            ["Done", "first thing", "Heading", "last code"]
        );
    }

    #[test]
    fn questions_and_exclamations_cut() {
        assert_eq!(
            feed(&["Shall I keep watch over it? Praise the Machine God! Yes"]),
            [
                "Shall I keep watch over it?",
                "Praise the Machine God!",
                "Yes"
            ]
        );
    }

    #[test]
    fn speech_stops_at_the_cap() {
        let s = "This sentence is exactly fifty characters long ok. ";
        let text = s.repeat(20);
        let out = feed(&[&text]);
        let spoken: usize = out.iter().map(|x| x.chars().count()).sum();
        assert!(spoken <= SPOKEN_CAP, "{spoken}");
        assert!(spoken > SPOKEN_CAP - 60);
        // A first sentence longer than the cap is still spoken.
        let long = "word ".repeat(200) + ".";
        assert_eq!(feed(&[&long]).len(), 1);
    }
}
