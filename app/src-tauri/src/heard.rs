//! Cleaning what was heard: a voice turn that starts with the wake
//! name ("Machine Spirit, ...", "Hey Machine Spirit ...", "OK Machine Spirit ...") loses it,
//! with any comma or pause word after it, before it is shown on the slate and sent to Orca.
//!
//! Whisper often mishears the name ("machine spear it", "machines spirit", "machine
//! spirits"), so the leading words are compared with a small edit distance rather than
//! exactly. Only the start of the turn is looked at: the name in the middle of a sentence
//! stays.

/// Greetings that may come before the name.
const GREETINGS: &[&str] = &["hey", "hi", "hello", "ok", "okay", "oi", "yo"];
/// Pause words that may come before or after the name.
const PAUSES: &[&str] = &["um", "uh", "er", "erm", "uhm", "hmm", "ah"];
/// Marks cut after the name: commas, full stops, dashes and the like.
const AFTER: &[char] = &[',', '.', ';', ':', '!', '?', '-', '–', '—', '…'];

/// `text` without a leading wake name, with its first letter capitalised. Unchanged when it
/// does not start with the name. May be empty (only the name was said).
pub fn strip_wake_name(text: &str, phrase: &str) -> String {
    let text = text.trim();
    let target_words: Vec<String> = phrase.split_whitespace().map(norm).collect();
    let target: String = target_words.concat();
    if target.is_empty() {
        return text.to_owned();
    }
    let words = words(text);

    // Pause words, at most one greeting, pause words again.
    let mut i = 0;
    while words
        .get(i)
        .is_some_and(|w| PAUSES.contains(&w.norm.as_str()))
    {
        i += 1;
    }
    if words
        .get(i)
        .is_some_and(|w| GREETINGS.contains(&w.norm.as_str()))
    {
        i += 1;
    }
    while words
        .get(i)
        .is_some_and(|w| PAUSES.contains(&w.norm.as_str()))
    {
        i += 1;
    }

    // The name: one more word than the phrase has, at most ("spear it" for "spirit").
    let max_d = (target.chars().count() / 6).max(1);
    let first = &target_words[0];
    let mut best: Option<(usize, usize)> = None; // (distance, words used)
    for k in 1..=target_words.len() + 1 {
        let Some(cand) = words.get(i..i + k) else {
            break;
        };
        // With more than one word, the first must already be close to the phrase's first
        // ("machines" for "machine"), so "mission spirit" is not taken.
        if k > 1
            && target_words.len() > 1
            && distance(&cand[0].norm, first) > (first.chars().count() / 4).max(1)
        {
            continue;
        }
        let joined: String = cand.iter().map(|w| w.norm.as_str()).collect();
        let d = distance(&joined, &target);
        if d <= max_d && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, k));
        }
    }
    let Some((_, k)) = best else {
        return text.to_owned();
    };

    // Cut the name, then commas and pause words after it.
    let mut rest = &text[words[i + k - 1].end..];
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || AFTER.contains(&c));
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        if end > 0 && PAUSES.contains(&norm(&rest[..end]).as_str()) {
            rest = &rest[end..];
        } else {
            break;
        }
    }
    capitalise(rest)
}

struct Word {
    /// Lower case, letters and digits only.
    norm: String,
    /// Byte offset just after the word in the text.
    end: usize,
}

fn words(text: &str) -> Vec<Word> {
    let mut v = Vec::new();
    let mut at = 0;
    for w in text.split_whitespace() {
        let start = text[at..].find(w).map_or(at, |p| at + p);
        let end = start + w.len();
        at = end;
        let n = norm(w);
        // A bare dash or ellipsis between words is not a word.
        if !n.is_empty() {
            v.push(Word { norm: n, end });
        }
    }
    v
}

fn norm(w: &str) -> String {
    w.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) if f.is_lowercase() => f.to_uppercase().chain(c).collect(),
        _ => s.to_owned(),
    }
}

/// Levenshtein distance in characters.
fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(ca != cb);
            cur[j + 1] = sub.min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAME: &str = "Machine Spirit";

    fn strip(s: &str) -> String {
        strip_wake_name(s, NAME)
    }

    #[test]
    fn the_name_and_greetings_are_cut_from_the_start() {
        assert_eq!(
            strip("Machine Spirit, what is the build status?"),
            "What is the build status?"
        );
        assert_eq!(
            strip("Hey Machine Spirit, check the voice service."),
            "Check the voice service."
        );
        assert_eq!(
            strip("OK, Machine Spirit. Um, open the logs"),
            "Open the logs"
        );
        assert_eq!(strip("okay machine spirit uh what's next"), "What's next");
        assert_eq!(strip("Um, hey Machine Spirit - pause"), "Pause");
    }

    #[test]
    fn common_mishearings_are_cut_too() {
        assert_eq!(strip("Machine spear it, run the tests."), "Run the tests.");
        assert_eq!(strip("Machines spirit what time is it"), "What time is it");
        assert_eq!(
            strip("Machine spirits, pause for an hour"),
            "Pause for an hour"
        );
        assert_eq!(strip("Machinespirit status report"), "Status report");
        assert_eq!(strip("Hey machine spirit's awake now"), "Awake now");
        assert_eq!(strip("Mashine Spirit, hello"), "Hello");
    }

    #[test]
    fn only_the_name_leaves_nothing() {
        assert_eq!(strip("Machine Spirit."), "");
        assert_eq!(strip("Hey, Machine Spirit!"), "");
        assert_eq!(strip("  machine spirit, um  "), "");
    }

    #[test]
    fn near_misses_and_the_middle_of_a_sentence_are_left_alone() {
        for s in [
            "Machine learning is slow today",
            "Mission spirit is high",
            "Machine spurs are loud",
            "Tell the Machine Spirit to wait.",
            "My machine spirit is grumpy",
            "Check the logs, Machine Spirit",
            "Hey, can you check the build?",
            "Okay, run it again",
            "Machines are fine",
            "Spirit of the machine",
        ] {
            assert_eq!(strip(s), s, "{s}");
        }
    }

    #[test]
    fn another_wake_phrase_works_the_same_way() {
        assert_eq!(
            strip_wake_name("Hey computer, lights", "Computer"),
            "Lights"
        );
        assert_eq!(
            strip_wake_name("computers lights on", "Computer"),
            "Lights on"
        );
        assert_eq!(
            strip_wake_name("Complete the build", "Computer"),
            "Complete the build"
        );
        assert_eq!(strip_wake_name("Anything", ""), "Anything");
    }
}
