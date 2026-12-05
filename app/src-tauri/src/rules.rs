//! The rule matcher (standalone plan, milestone 4): the commonest requests answered at
//! once, offline, with no model call. Timers, reminders, the time and date, and the spoken
//! controls ("mute", "pause for an hour", "stop", "say that again", "what did I miss").
//!
//! It is deliberately strict: a sentence matches only when the whole of it fits one of the
//! shapes below, so "what time is it in Tokyo" or "pause the music" still go to the brain.
//! A "remind me ..." whose time is not one of the simple shapes ("on the Friday after
//! next") comes back as [`Rule::RemindUnclear`], which the core hands to one small Haiku
//! call that returns the time in a fixed form.
//!
//! Plain Rust with no clock: times of day come back as they were said ([`When::At`]) and
//! the core turns them into a moment.

/// What a sentence asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Rule {
    /// A timer of `ms`; `label` is what it is for ("pasta"), may be empty.
    Timer {
        ms: u64,
        label: String,
    },
    /// A reminder; `what` is said back to the owner ("call your mum"), may be empty.
    Remind {
        when: When,
        what: String,
    },
    /// "Remind me ..." with a time the matcher cannot read.
    RemindUnclear,
    /// "What timers do I have", "how long is left".
    List,
    /// "Cancel the timer", "cancel all reminders", "cancel my reminder to call mum".
    Cancel {
        what: Kinds,
        all: bool,
        /// Words that name the one to cancel (lower case), may be empty.
        about: String,
    },
    Time,
    Date,
    /// Mute (true) or unmute (false).
    Mute(bool),
    /// Pause for this long, or until resumed (`None`).
    Pause(Option<u64>),
    /// Stop talking.
    Stop,
    /// Say that again.
    Repeat,
    /// What did I miss.
    Missed,
}

/// Which kind a cancel is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kinds {
    Timers,
    Reminders,
    Both,
}

/// When a reminder is for, as said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// After this many ms.
    In(u64),
    /// At a time of day: `hour` is 0-23 as said ("at 5" is 5 with `Half::Unknown`).
    At {
        hour: u32,
        minute: u32,
        day: Day,
        half: Half,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Day {
    /// The next time it comes round.
    Next,
    Today,
    Tomorrow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Half {
    Unknown,
    Am,
    Pm,
}

const SEC: u64 = 1_000;
const MIN: u64 = 60 * SEC;
const HOUR: u64 = 60 * MIN;
const DAY: u64 = 24 * HOUR;
/// The longest timer or "in ..." reminder.
pub const MAX_IN_MS: u64 = 30 * DAY;
/// The longest spoken pause.
pub const MAX_PAUSE_MS: u64 = 12 * HOUR;

/// A word as said (for reminder text) and in lower case (for matching).
#[derive(Debug, Clone)]
struct W {
    orig: String,
    low: String,
}

const UNITS: [&str; 22] = [
    "s", "sec", "secs", "second", "seconds", "m", "min", "mins", "minute", "minutes", "h", "hr",
    "hrs", "hour", "hours", "d", "day", "days", "week", "weeks", "am", "pm",
];

fn is_numberish(s: &str) -> bool {
    s.chars().next().is_some_and(|c| c.is_ascii_digit()) || word_number(s).is_some()
}

/// Splits a sentence into words: punctuation trimmed, "5pm" and "10min" split, "twenty-five"
/// and "two-minute" split, "what's" expanded.
fn words(text: &str) -> Vec<W> {
    let text = text.replace(['\u{2019}', '\u{2018}'], "'");
    let mut out = Vec::new();
    let mut push = |orig: &str| {
        if !orig.is_empty() {
            out.push(W {
                orig: orig.to_owned(),
                low: orig.to_lowercase(),
            });
        }
    };
    for raw in text.split_whitespace() {
        let t = raw.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'');
        let t = t.trim_matches('\'');
        let low = t.to_lowercase();
        if t.is_empty() {
            continue;
        }
        if low == "a.m" || low == "p.m" {
            push(&low.replace('.', ""));
            continue;
        }
        if low == "o'clock" || low == "oclock" {
            push("oclock");
            continue;
        }
        // "what's", "it's", "that's", "when's", "how's".
        if let Some(stem) = low.strip_suffix("'s")
            && matches!(
                stem,
                "what" | "it" | "that" | "when" | "how" | "where" | "there" | "who"
            )
        {
            push(&t[..stem.len()]);
            push("is");
            continue;
        }
        if low == "i'm" {
            push(&t[..1]);
            push("am");
            continue;
        }
        // Hyphens next to numbers or units: "twenty-five", "two-minute", "5-minute".
        if t.contains('-') {
            let parts: Vec<&str> = t.split('-').filter(|p| !p.is_empty()).collect();
            let joinable = parts.iter().any(|p| {
                let l = p.to_lowercase();
                is_numberish(&l) || UNITS.contains(&l.as_str())
            });
            if joinable && parts.len() > 1 {
                for p in parts {
                    split_digits(p, &mut push);
                }
                continue;
            }
        }
        split_digits(t, &mut push);
    }
    out
}

/// "5pm" -> "5" "pm", "10min" -> "10" "min", "17:30" stays.
fn split_digits(t: &str, push: &mut impl FnMut(&str)) {
    let digits = t
        .char_indices()
        .take_while(|(_, c)| c.is_ascii_digit() || *c == ':' || *c == '.')
        .last()
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(0);
    if digits > 0 && digits < t.len() {
        let rest = t[digits..].to_lowercase();
        if UNITS.contains(&rest.as_str()) {
            push(t[..digits].trim_end_matches('.'));
            push(&t[digits..]);
            return;
        }
    }
    push(t);
}

fn word_number(w: &str) -> Option<u64> {
    Some(match w {
        "zero" | "oh" | "o" => 0,
        "one" => 1,
        "two" => 2,
        "three" => 3,
        "four" => 4,
        "five" => 5,
        "six" => 6,
        "seven" => 7,
        "eight" => 8,
        "nine" => 9,
        "ten" => 10,
        "eleven" => 11,
        "twelve" => 12,
        "thirteen" => 13,
        "fourteen" => 14,
        "fifteen" => 15,
        "sixteen" => 16,
        "seventeen" => 17,
        "eighteen" => 18,
        "nineteen" => 19,
        "twenty" => 20,
        "thirty" => 30,
        "forty" | "fourty" => 40,
        "fifty" => 50,
        "sixty" => 60,
        "seventy" => 70,
        "eighty" => 80,
        "ninety" => 90,
        _ => return None,
    })
}

/// A whole number at the start: digits or words ("twenty five", "one hundred and twenty").
fn integer(t: &[&str]) -> Option<(u64, usize)> {
    let first = *t.first()?;
    if first.chars().all(|c| c.is_ascii_digit()) && !first.is_empty() {
        return first.parse().ok().map(|n| (n, 1));
    }
    let n = word_number(first)?;
    if first == "oh" || first == "o" {
        return None; // only inside a time ("five oh five")
    }
    let mut used = 1;
    let mut total = n;
    if (20..=90).contains(&n)
        && n % 10 == 0
        && let Some(u) = t.get(1).and_then(|w| word_number(w))
        && (1..=9).contains(&u)
    {
        total += u;
        used = 2;
    }
    if t.get(used) == Some(&"hundred") && total < 10 {
        total *= 100;
        used += 1;
        let mut k = used;
        if t.get(k) == Some(&"and") {
            k += 1;
        }
        if let Some((rest, n)) = integer(&t[k.min(t.len())..])
            && rest < 100
        {
            total += rest;
            used = k + n;
        }
    }
    Some((total, used))
}

/// A number at the start, with "a"/"an" as one, "a couple of" as two, "1.5", and "two and
/// a half".
fn number(t: &[&str]) -> Option<(f64, usize)> {
    match t {
        ["a", "couple", "of", ..] => return Some((2.0, 3)),
        ["a" | "an", ..] => return Some((1.0, 1)),
        _ => {}
    }
    let first = *t.first()?;
    if first.contains('.')
        && let Ok(f) = first.parse::<f64>()
    {
        return Some((f, 1));
    }
    let (n, used) = integer(t)?;
    if t.get(used..used + 3) == Some(&["and", "a", "half"]) {
        return Some((n as f64 + 0.5, used + 3));
    }
    Some((n as f64, used))
}

fn unit_ms(w: &str) -> Option<u64> {
    Some(match w {
        "s" | "sec" | "secs" | "second" | "seconds" => SEC,
        "m" | "min" | "mins" | "minute" | "minutes" => MIN,
        "h" | "hr" | "hrs" | "hour" | "hours" => HOUR,
        "day" | "days" => DAY,
        "week" | "weeks" => 7 * DAY,
        _ => return None,
    })
}

/// A length of time at the start: "two minutes", "1 hour 30 minutes", "an hour and a
/// half", "half an hour", "a quarter of an hour", "90 seconds".
fn duration(t: &[&str]) -> Option<(u64, usize)> {
    let mut i = 0;
    let mut total = 0f64;
    let mut parts = 0;
    loop {
        let rest = &t[i.min(t.len())..];
        let (ms, used) = match rest {
            ["half", "an" | "a", u, ..] if unit_ms(u).is_some() => (unit_ms(u)? as f64 / 2.0, 3),
            ["a", "quarter", "of", "an", "hour", ..] => (15.0 * MIN as f64, 5),
            ["quarter", "of", "an", "hour", ..] => (15.0 * MIN as f64, 4),
            ["a", "quarter", "hour", ..] | ["quarter", "hour", ..] => {
                (15.0 * MIN as f64, if rest[0] == "a" { 3 } else { 2 })
            }
            ["three", "quarters", "of", "an", "hour", ..] => (45.0 * MIN as f64, 5),
            _ => {
                let (n, a) = number(rest)?;
                let u = unit_ms(rest.get(a)?)?;
                let mut ms = n * u as f64;
                let mut used = a + 1;
                if rest.get(used..used + 3) == Some(&["and", "a", "half"]) {
                    ms += u as f64 / 2.0;
                    used += 3;
                }
                (ms, used)
            }
        };
        total += ms;
        parts += 1;
        i += used;
        // Another part: "1 hour 30 minutes", "1 hour and 30 minutes".
        let next = &t[i.min(t.len())..];
        let skip = usize::from(next.first() == Some(&"and"));
        if parts < 4 && duration_part_starts(&next[skip.min(next.len())..]) {
            i += skip;
            continue;
        }
        break;
    }
    let ms = total.round() as u64;
    (SEC..=MAX_IN_MS).contains(&ms).then_some((ms, i))
}

/// True when a duration part (number and unit) starts here.
fn duration_part_starts(t: &[&str]) -> bool {
    match t {
        ["half", "an" | "a", u, ..] => unit_ms(u).is_some(),
        _ => number(t).is_some_and(|(_, a)| t.get(a).and_then(|u| unit_ms(u)).is_some()),
    }
}

/// A time of day at the start: "5", "5 pm", "5:30", "17:30", "five thirty", "half past
/// five", "quarter to six", "ten past 4", "noon", "midnight", "6 oclock in the evening".
fn clock(t: &[&str]) -> Option<(u32, u32, Half, usize)> {
    let hour_of = |t: &[&str]| -> Option<(u32, usize)> {
        let (h, n) = integer(t)?;
        (h <= 23).then_some((h as u32, n))
    };
    let (hour, mut minute, half, mut i) = match t {
        ["noon" | "midday", ..] => (12, 0, Half::Pm, 1),
        ["midnight", ..] => (0, 0, Half::Am, 1),
        ["half", "past", ..] => {
            let (h, n) = hour_of(&t[2..])?;
            (h, 30, Half::Unknown, 2 + n)
        }
        ["quarter" | "a", ..] if t.get(1) == Some(&"quarter") || t[0] == "quarter" => {
            let k = usize::from(t[0] == "a");
            match t.get(k + 1) {
                Some(&"past") => {
                    let (h, n) = hour_of(&t[k + 2..])?;
                    (h, 15, Half::Unknown, k + 2 + n)
                }
                Some(&"to") => {
                    let (h, n) = hour_of(&t[k + 2..])?;
                    ((h + 23) % 24, 45, Half::Unknown, k + 2 + n)
                }
                _ => return None,
            }
        }
        _ => {
            let first = *t.first()?;
            if let Some((h, m)) = first.split_once(':').or_else(|| {
                first
                    .split_once('.')
                    .filter(|(_, m)| m.len() == 2 && m.chars().all(|c| c.is_ascii_digit()))
            }) {
                let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
                if h > 23 || m > 59 {
                    return None;
                }
                (h, m, Half::Unknown, 1)
            } else if first.len() >= 3
                && first.len() <= 4
                && first.chars().all(|c| c.is_ascii_digit())
            {
                // "1730".
                let n: u32 = first.parse().ok()?;
                let (h, m) = (n / 100, n % 100);
                if h > 23 || m > 59 {
                    return None;
                }
                (h, m, Half::Unknown, 1)
            } else {
                // "ten past 4", "20 to 6".
                if let Some((m, n)) = integer(t)
                    && m > 0
                    && m < 60
                    && let Some(&dir) =
                        t.get(n)
                            .filter(|w| **w == "past" || **w == "to")
                            .or_else(|| {
                                (t.get(n).is_some_and(|w| w.starts_with("minute"))
                                    && matches!(t.get(n + 1), Some(&"past") | Some(&"to")))
                                .then(|| t.get(n + 1).expect("checked"))
                            })
                {
                    let k = if t[n] == dir { n + 1 } else { n + 2 };
                    if let Some((h, hn)) = hour_of(&t[k.min(t.len())..]) {
                        let (h, m) = if dir == "past" {
                            (h, m as u32)
                        } else {
                            ((h + 23) % 24, 60 - m as u32)
                        };
                        return finish_clock(t, h, m, Half::Unknown, k + hn);
                    }
                }
                let (h, n) = hour_of(t)?;
                (h, 0, Half::Unknown, n)
            }
        }
    };
    // Minutes after a bare hour: "five thirty", "5 30", "five oh five", "seven fifteen".
    if minute == 0 && i == 1 && !t[0].contains(':') {
        match t.get(1..) {
            Some(["oh" | "o", m, ..]) => {
                if let Some(m) = word_number(m).filter(|m| (1..=9).contains(m)) {
                    minute = m as u32;
                    i = 3;
                }
            }
            Some(rest) => {
                if let Some((m, n)) = integer(rest)
                    && (1..60).contains(&m)
                    && !rest.get(n).is_some_and(|u| unit_ms(u).is_some())
                {
                    minute = m as u32;
                    i += n;
                }
            }
            None => {}
        }
    }
    finish_clock(t, hour, minute, half, i)
}

/// "oclock" and "am"/"pm"/"in the morning"/"in the evening" after a time.
fn finish_clock(
    t: &[&str],
    hour: u32,
    minute: u32,
    mut half: Half,
    mut i: usize,
) -> Option<(u32, u32, Half, usize)> {
    if t.get(i) == Some(&"oclock") {
        i += 1;
    }
    match t.get(i..).unwrap_or(&[]) {
        ["am", ..] => {
            half = Half::Am;
            i += 1;
        }
        ["pm", ..] => {
            half = Half::Pm;
            i += 1;
        }
        ["in", "the", "morning", ..] => {
            half = Half::Am;
            i += 3;
        }
        ["in", "the", "afternoon" | "evening", ..] => {
            half = Half::Pm;
            i += 3;
        }
        ["at", "night", ..] => {
            half = Half::Pm;
            i += 2;
        }
        _ => {}
    }
    if half != Half::Unknown && hour > 12 {
        return None; // "17 pm"
    }
    Some((hour, minute, half, i))
}

/// "today", "tomorrow", "tonight", "this evening", "tomorrow morning".
fn day_word(t: &[&str]) -> Option<(Day, Half, usize)> {
    Some(match t {
        ["tomorrow", "morning", ..] => (Day::Tomorrow, Half::Am, 2),
        ["tomorrow", "afternoon" | "evening" | "night", ..] => (Day::Tomorrow, Half::Pm, 2),
        ["tomorrow", ..] => (Day::Tomorrow, Half::Unknown, 1),
        ["today", ..] => (Day::Today, Half::Unknown, 1),
        ["tonight", ..] => (Day::Today, Half::Pm, 1),
        ["this", "morning", ..] => (Day::Today, Half::Am, 2),
        ["this", "afternoon" | "evening", ..] => (Day::Today, Half::Pm, 2),
        _ => return None,
    })
}

/// A time phrase starting at `t[0]`: "in 20 minutes", "at 5 pm", "tomorrow at 9", "at
/// 17:30 tomorrow", "tonight at 8". Returns the time and the words used.
fn when_phrase(t: &[&str], allow_for: bool) -> Option<(When, usize)> {
    let mut j = 0;
    let mut day = Day::Next;
    let mut half = Half::Unknown;
    if let Some((d, h, n)) = day_word(t) {
        day = d;
        half = h;
        j = n;
    }
    let (hour, minute, h2, used) = match t.get(j) {
        Some(&"in") | Some(&"after") if day == Day::Next => {
            let (ms, n) = duration(&t[j + 1..])?;
            return Some((When::In(ms), j + 1 + n));
        }
        Some(&"for") if allow_for && day == Day::Next => {
            if let Some((ms, n)) = duration(&t[j + 1..]) {
                return Some((When::In(ms), j + 1 + n));
            }
            let (h, m, hf, n) = clock(&t[j + 1..])?;
            (h, m, hf, j + 1 + n)
        }
        Some(&"at") => {
            let (h, m, hf, n) = clock(&t[j + 1..])?;
            (h, m, hf, j + 1 + n)
        }
        Some(_) if day != Day::Next => {
            let (h, m, hf, n) = clock(&t[j..])?;
            (h, m, hf, j + n)
        }
        _ => return None,
    };
    let mut end = used;
    if h2 != Half::Unknown {
        half = h2;
    }
    if day == Day::Next
        && let Some((d, h, n)) = day_word(&t[end..])
    {
        day = d;
        if half == Half::Unknown {
            half = h;
        }
        end += n;
    }
    Some((
        When::At {
            hour,
            minute,
            day,
            half,
        },
        end,
    ))
}

/// Whether the words, as a whole, are one of `shapes`.
fn is(t: &[&str], shapes: &[&str]) -> bool {
    let joined = t.join(" ");
    shapes.contains(&joined.as_str())
}

/// Takes off "please", "can you", "hey", "thanks" and the like at either end.
fn trim_fillers(w: &mut Vec<W>) {
    const LEAD: [&[&str]; 22] = [
        &["please"],
        &["hey"],
        &["ok"],
        &["okay"],
        &["so"],
        &["um"],
        &["uh"],
        &["erm"],
        &["and"],
        &["now"],
        &["just"],
        &["quickly"],
        &["can", "you"],
        &["could", "you"],
        &["would", "you"],
        &["will", "you"],
        &["i", "want", "you", "to"],
        &["i", "need", "you", "to"],
        &["i'd", "like", "you", "to"],
        &["go", "ahead", "and"],
        &["spirit"],
        &["machine", "spirit"],
    ];
    const TRAIL: [&[&str]; 6] = [
        &["please"],
        &["for", "me"],
        &["thanks"],
        &["thank", "you"],
        &["now", "please"],
        &["machine", "spirit"],
    ];
    loop {
        let before = w.len();
        for p in LEAD {
            if w.len() > p.len() && w.iter().zip(p.iter()).all(|(a, b)| a.low == *b) {
                w.drain(..p.len());
            }
        }
        for p in TRAIL {
            if w.len() > p.len()
                && w[w.len() - p.len()..]
                    .iter()
                    .zip(p.iter())
                    .all(|(a, b)| a.low == *b)
            {
                w.truncate(w.len() - p.len());
            }
        }
        if w.len() == before {
            break;
        }
    }
}

/// The reminder's words as said back to the owner: "my" becomes "your", "I" "you".
fn said_back(w: &[W]) -> String {
    let mut out: Vec<String> = Vec::with_capacity(w.len());
    for x in w {
        let s = match x.low.as_str() {
            "my" => "your".to_owned(),
            "me" => "you".to_owned(),
            "i" => "you".to_owned(),
            "myself" => "yourself".to_owned(),
            "mine" => "yours".to_owned(),
            "am" if out.last().is_some_and(|l| l == "you") => "are".to_owned(),
            "i've" => "you've".to_owned(),
            "i'll" => "you'll".to_owned(),
            "i'd" => "you'd".to_owned(),
            "was" if out.last().is_some_and(|l| l == "you") => "were".to_owned(),
            _ => x.orig.clone(),
        };
        out.push(s);
    }
    let s = out.join(" ");
    s.chars().take(160).collect()
}

/// What a reminder is for: "to call my mum" -> "call your mum".
fn task(w: &[W]) -> String {
    let mut w = w;
    while let Some(first) = w.first() {
        if matches!(
            first.low.as_str(),
            "to" | "about" | "that" | "of" | "and" | "then"
        ) {
            w = &w[1..];
        } else {
            break;
        }
    }
    said_back(w)
}

fn reminder(w: &[W], t: &[&str]) -> Option<Rule> {
    const LEADS: [&[&str]; 10] = [
        &["remind", "me"],
        &["set", "a", "reminder"],
        &["set", "reminder"],
        &["set", "me", "a", "reminder"],
        &["add", "a", "reminder"],
        &["create", "a", "reminder"],
        &["make", "a", "reminder"],
        &["new", "reminder"],
        &["give", "me", "a", "reminder"],
        &["reminder"],
    ];
    const ALARMS: [&[&str]; 4] = [
        &["set", "an", "alarm"],
        &["set", "alarm"],
        &["set", "me", "an", "alarm"],
        &["alarm"],
    ];
    let lead = |t: &[&str]| -> Option<(usize, bool)> {
        for l in LEADS {
            if t.starts_with(l) {
                return Some((l.len(), false));
            }
        }
        for l in ALARMS {
            if t.starts_with(l) {
                return Some((l.len(), true));
            }
        }
        None
    };
    let default_what = |alarm: bool, s: String| {
        if s.is_empty() && alarm {
            "your alarm".to_owned()
        } else {
            s
        }
    };
    // The time first: "in 10 minutes remind me to stretch".
    if let Some((when, e)) = when_phrase(t, false)
        && let Some((n, alarm)) = lead(&t[e..])
    {
        return Some(Rule::Remind {
            when,
            what: default_what(alarm, task(&w[e + n..])),
        });
    }
    let (k, alarm) = lead(t)?;
    let rest = &t[k..];
    let rw = &w[k..];
    // "remind me in 5 minutes to stretch", "remind me at 5 to call mum".
    if let Some((when, e)) = when_phrase(rest, true) {
        if alarm && matches!(when, When::In(_)) {
            return None; // "set an alarm for 10 minutes" is a timer
        }
        return Some(Rule::Remind {
            when,
            what: default_what(alarm, task(&rw[e..])),
        });
    }
    // "remind me to call mum at 5": the time phrase ends the sentence.
    for s in 1..rest.len() {
        if !matches!(
            rest[s],
            "in" | "at" | "after" | "for" | "tomorrow" | "today" | "tonight" | "this"
        ) {
            continue;
        }
        if let Some((when, e)) = when_phrase(&rest[s..], false)
            && s + e == rest.len()
        {
            return Some(Rule::Remind {
                when,
                what: default_what(alarm, task(&rw[..s])),
            });
        }
    }
    if alarm {
        None
    } else {
        Some(Rule::RemindUnclear)
    }
}

fn timer(w: &[W], t: &[&str]) -> Option<Rule> {
    const LEADS: [&[&str]; 12] = [
        &["set", "a", "timer"],
        &["set", "timer"],
        &["set", "me", "a", "timer"],
        &["start", "a", "timer"],
        &["start", "timer"],
        &["make", "a", "timer"],
        &["create", "a", "timer"],
        &["put", "a", "timer", "on"],
        &["timer"],
        &["set", "a", "countdown"],
        &["countdown"],
        &["set", "an", "alarm"],
    ];
    let label = |rest: &[W]| -> Option<String> {
        let r: Vec<&str> = rest.iter().map(|x| x.low.as_str()).collect();
        let k = match r.as_slice() {
            [] => return Some(String::new()),
            ["for" | "called" | "named" | "labelled" | "labeled", ..] => 1,
            _ => return None,
        };
        let mut lw = &rest[k..];
        if lw
            .first()
            .is_some_and(|x| matches!(x.low.as_str(), "the" | "my" | "a"))
        {
            lw = &lw[1..];
        }
        (!lw.is_empty() && lw.len() <= 6).then(|| said_back(lw))
    };
    // "set a timer for two minutes (for the pasta)".
    for l in LEADS {
        if !t.starts_with(l) {
            continue;
        }
        let mut k = l.len();
        if matches!(
            t.get(k),
            Some(&"for") | Some(&"of") | Some(&"on") | Some(&"in")
        ) {
            k += 1;
        }
        if let Some((ms, n)) = duration(&t[k..])
            && let Some(label) = label(&w[k + n..])
        {
            let alarm = l.contains(&"alarm");
            return Some(Rule::Timer {
                ms,
                label: if alarm && label.is_empty() {
                    "alarm".into()
                } else {
                    label
                },
            });
        }
    }
    // "a two minute timer", "start a 10 minute timer for the pasta", "five minute timer".
    const PRE: [&[&str]; 8] = [
        &["set", "a"],
        &["set", "an"],
        &["start", "a"],
        &["start", "an"],
        &["set"],
        &["start"],
        &["a"],
        &["an"],
    ];
    let mut starts: Vec<usize> = PRE
        .iter()
        .filter(|p| t.starts_with(p))
        .map(|p| p.len())
        .collect();
    starts.push(0);
    for k in starts {
        // "a" may be the number itself ("a minute timer").
        for k in [k, k.saturating_sub(1)] {
            if let Some((ms, n)) = duration(&t[k..])
                && t.get(k + n) == Some(&"timer")
                && let Some(label) = label(&w[k + n + 1..])
            {
                return Some(Rule::Timer { ms, label });
            }
        }
    }
    None
}

fn cancel(t: &[&str]) -> Option<Rule> {
    let verb = match t {
        ["turn" | "switch", "off", ..] => 2,
        [
            "cancel" | "delete" | "remove" | "clear" | "stop" | "kill" | "dismiss" | "forget"
            | "end" | "drop",
            ..,
        ] => 1,
        _ => return None,
    };
    let mut i = verb;
    let mut all = false;
    while let Some(&w) = t.get(i) {
        match w {
            "the" | "my" | "that" | "this" | "those" | "these" => i += 1,
            "all" | "every" | "both" => {
                all = true;
                i += 1
            }
            _ => break,
        }
    }
    let noun = |w: &str| -> Option<(Kinds, bool)> {
        Some(match w {
            "timer" => (Kinds::Timers, false),
            "timers" => (Kinds::Timers, true),
            "reminder" => (Kinds::Reminders, false),
            "reminders" => (Kinds::Reminders, true),
            "alarm" => (Kinds::Both, false),
            "alarms" => (Kinds::Both, true),
            _ => return None,
        })
    };
    // "cancel the pasta timer": a name before the noun.
    let mut named = String::new();
    let (mut what, plural) = match noun(t.get(i)?) {
        Some(x) => x,
        None => {
            let x = t.get(i + 1).and_then(|w| noun(w))?;
            named = t[i].to_owned();
            i += 1;
            x
        }
    };
    let alarm = matches!(t[i], "alarm" | "alarms");
    all |= plural;
    i += 1;
    // "cancel all timers and reminders".
    if t.get(i) == Some(&"and") {
        let mut j = i + 1;
        while matches!(t.get(j), Some(&"the") | Some(&"my") | Some(&"all")) {
            j += 1;
        }
        if let Some((w2, p2)) = t.get(j).and_then(|w| noun(w))
            && w2 != what
        {
            what = Kinds::Both;
            all |= p2;
            i = j + 1;
        }
    }
    let mut about = String::new();
    if let Some(&w) = t.get(i) {
        if !matches!(w, "to" | "about" | "for" | "called" | "named") || i + 1 >= t.len() {
            return None;
        }
        about = t[i + 1..].join(" ");
    }
    if about.is_empty() {
        about = named;
    }
    if alarm && about.is_empty() {
        about = "alarm".into();
    }
    Some(Rule::Cancel { what, all, about })
}

fn list(t: &[&str]) -> Option<Rule> {
    if is(
        t,
        &[
            "how long is left",
            "how long left",
            "how much time is left",
            "how much longer",
            "how long to go",
            "time left",
            "how long have i got",
            "how long have i got left",
            "how much time have i got",
        ],
    ) {
        return Some(Rule::List);
    }
    let mentions = t.iter().any(|w| {
        matches!(
            *w,
            "timer" | "timers" | "reminder" | "reminders" | "alarm" | "alarms"
        )
    });
    if !mentions {
        return None;
    }
    let asks = matches!(
        t,
        [
            "what" | "which" | "list" | "show" | "read" | "any" | "when" | "check" | "how",
            ..
        ] | ["tell", "me", ..]
            | ["do" | "have", "i", ..]
            | ["are", "there", ..]
            | ["is", "there", ..]
            | ["give", "me", ..]
            | ["my", "timers" | "reminders" | "timer" | "reminder"]
    );
    let acts = t.iter().any(|w| {
        matches!(
            *w,
            "set"
                | "start"
                | "cancel"
                | "delete"
                | "remove"
                | "clear"
                | "stop"
                | "make"
                | "create"
                | "add"
                | "remind"
                | "for"
                | "in"
        )
    });
    // Only small words after the last timer word: "what timers do I have", not "tell me
    // about the timer feature".
    let last = t
        .iter()
        .rposition(|w| {
            matches!(
                *w,
                "timer" | "timers" | "reminder" | "reminders" | "alarm" | "alarms"
            )
        })
        .expect("mentioned");
    let tail_ok = t[last + 1..].iter().all(|w| {
        matches!(
            *w,
            "left"
                | "set"
                | "running"
                | "going"
                | "on"
                | "do"
                | "i"
                | "have"
                | "got"
                | "are"
                | "there"
                | "is"
                | "pending"
                | "now"
                | "today"
                | "active"
                | "you"
                | "for"
                | "me"
        )
    });
    (asks && !acts && tail_ok && t.len() <= 12).then_some(Rule::List)
}

/// The rule a sentence matches, if any. `text` is what was heard or typed, with the wake
/// name already taken off.
pub fn match_rule(text: &str) -> Option<Rule> {
    let mut w = words(text);
    trim_fillers(&mut w);
    if w.is_empty() || w.len() > 30 {
        return None;
    }
    let t: Vec<&str> = w.iter().map(|x| x.low.as_str()).collect();
    let t = t.as_slice();

    if is(
        t,
        &[
            "what time is it",
            "what time is it now",
            "what is the time",
            "what is the time now",
            "what is the current time",
            "tell me the time",
            "the time",
            "time",
            "current time",
            "what time it is",
            "do you know what time it is",
            "do you have the time",
            "have you got the time",
            "time check",
        ],
    ) {
        return Some(Rule::Time);
    }
    if is(
        t,
        &[
            "what day is it",
            "what day is it today",
            "what is the date",
            "what is the date today",
            "what is today's date",
            "what date is it",
            "what date is it today",
            "what is today",
            "tell me the date",
            "today's date",
            "the date",
        ],
    ) {
        return Some(Rule::Date);
    }
    if is(
        t,
        &[
            "stop",
            "stop talking",
            "stop it",
            "be quiet",
            "quiet",
            "shut up",
            "hush",
            "silence",
            "never mind",
            "nevermind",
            "cancel",
            "forget it",
            "that is enough",
            "enough",
            "okay stop",
            "stop speaking",
        ],
    ) {
        return Some(Rule::Stop);
    }
    if is(
        t,
        &[
            "mute",
            "mute yourself",
            "go mute",
            "mute sound",
            "mute the sound",
        ],
    ) {
        return Some(Rule::Mute(true));
    }
    if is(
        t,
        &[
            "unmute",
            "unmute yourself",
            "sound on",
            "turn the sound on",
            "turn sound on",
            "un mute",
        ],
    ) {
        return Some(Rule::Mute(false));
    }
    if is(
        t,
        &[
            "pause",
            "pause yourself",
            "pause until i resume",
            "pause until i say",
            "pause until i come back",
            "go to sleep",
            "sleep",
            "pause indefinitely",
        ],
    ) {
        return Some(Rule::Pause(None));
    }
    if let ["pause" | "sleep" | "rest", "for", ..]
    | ["go", "away" | "quiet", "for", ..]
    | ["go", "to", "sleep", "for", ..]
    | ["take", "a", "break", "for", ..] = t
    {
        let k = t.iter().position(|w| *w == "for").expect("matched") + 1;
        if let Some((ms, n)) = duration(&t[k..])
            && k + n == t.len()
        {
            return Some(Rule::Pause(Some(ms.clamp(MIN, MAX_PAUSE_MS))));
        }
        return None;
    }
    if is(
        t,
        &[
            "say that again",
            "say it again",
            "repeat that",
            "repeat",
            "repeat yourself",
            "repeat that please",
            "what did you say",
            "what was that",
            "come again",
            "pardon",
            "say again",
            "sorry what",
            "once more",
        ],
    ) {
        return Some(Rule::Repeat);
    }
    if is(
        t,
        &[
            "what did i miss",
            "what have i missed",
            "did i miss anything",
            "anything new",
            "any updates",
            "catch me up",
            "what is new",
            "show me the updates",
            "what are the updates",
            "what were the updates",
            "last updates",
        ],
    ) {
        return Some(Rule::Missed);
    }
    if let Some(r) = cancel(t) {
        return Some(r);
    }
    if let Some(r) = list(t) {
        return Some(r);
    }
    if let Some(r) = timer(&w, t) {
        return Some(r);
    }
    reminder(&w, t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(hour: u32, minute: u32, day: Day, half: Half) -> When {
        When::At {
            hour,
            minute,
            day,
            half,
        }
    }

    fn timer(ms: u64, label: &str) -> Option<Rule> {
        Some(Rule::Timer {
            ms,
            label: label.into(),
        })
    }

    fn remind(when: When, what: &str) -> Option<Rule> {
        Some(Rule::Remind {
            when,
            what: what.into(),
        })
    }

    #[test]
    fn timers() {
        let table: &[(&str, Option<Rule>)] = &[
            ("Set a timer for two minutes.", timer(2 * MIN, "")),
            ("set a timer for 2 minutes", timer(2 * MIN, "")),
            (
                "Can you set a timer for 10 minutes please?",
                timer(10 * MIN, ""),
            ),
            ("timer for 90 seconds", timer(90 * SEC, "")),
            ("Timer, 5 minutes.", timer(5 * MIN, "")),
            (
                "Set a timer for one hour and thirty minutes.",
                timer(90 * MIN, ""),
            ),
            ("set a timer for an hour and a half", timer(90 * MIN, "")),
            ("set a timer for half an hour", timer(30 * MIN, "")),
            (
                "Set a timer for two and a half minutes",
                timer(150 * SEC, ""),
            ),
            ("set a timer for 1.5 hours", timer(90 * MIN, "")),
            ("set a timer for twenty-five minutes", timer(25 * MIN, "")),
            ("set a timer for twenty five minutes", timer(25 * MIN, "")),
            ("start a timer for 1 hour 15 minutes", timer(75 * MIN, "")),
            ("A two minute timer.", timer(2 * MIN, "")),
            (
                "Start a 10-minute timer for the pasta.",
                timer(10 * MIN, "pasta"),
            ),
            ("five minute timer", timer(5 * MIN, "")),
            ("set a 5 min timer", timer(5 * MIN, "")),
            ("a minute timer", timer(MIN, "")),
            (
                "set a timer for 10 minutes for the oven",
                timer(10 * MIN, "oven"),
            ),
            (
                "set a timer for 3 minutes called tea",
                timer(3 * MIN, "tea"),
            ),
            ("set a timer for a quarter of an hour", timer(15 * MIN, "")),
            ("Set an alarm for 10 minutes.", timer(10 * MIN, "alarm")),
            ("set a timer for 10min", timer(10 * MIN, "")),
            (
                "Machine Spirit, set a timer for two minutes",
                timer(2 * MIN, ""),
            ),
            // Not timers.
            ("set a timer", None),
            ("how do timers work in javascript", None),
            ("set a timer for the pasta", None),
            ("tell me about the minute timer feature", None),
        ];
        for (text, want) in table {
            assert_eq!(&match_rule(text), want, "{text}");
        }
    }

    #[test]
    fn reminders() {
        use Day::*;
        use Half::*;
        let table: &[(&str, Option<Rule>)] = &[
            (
                "Remind me to call my mum in 20 minutes.",
                remind(When::In(20 * MIN), "call your mum"),
            ),
            (
                "remind me in an hour to stretch",
                remind(When::In(HOUR), "stretch"),
            ),
            (
                "Remind me at 5 pm to call Sarah.",
                remind(at(5, 0, Next, Pm), "call Sarah"),
            ),
            (
                "remind me at 17:30 to leave",
                remind(at(17, 30, Next, Unknown), "leave"),
            ),
            (
                "remind me to take the pizza out at 6",
                remind(at(6, 0, Next, Unknown), "take the pizza out"),
            ),
            (
                "Remind me tomorrow at 9 to email the bank",
                remind(at(9, 0, Tomorrow, Unknown), "email the bank"),
            ),
            (
                "remind me to email the bank tomorrow at 9am",
                remind(at(9, 0, Tomorrow, Am), "email the bank"),
            ),
            (
                "remind me to email the bank at 9 tomorrow",
                remind(at(9, 0, Tomorrow, Unknown), "email the bank"),
            ),
            (
                "remind me at half past five to feed the cat",
                remind(at(5, 30, Next, Unknown), "feed the cat"),
            ),
            (
                "remind me at quarter to six to go",
                remind(at(5, 45, Next, Unknown), "go"),
            ),
            (
                "remind me at ten past 4 to check the oven",
                remind(at(4, 10, Next, Unknown), "check the oven"),
            ),
            (
                "remind me at five thirty to call",
                remind(at(5, 30, Next, Unknown), "call"),
            ),
            (
                "remind me at noon to eat",
                remind(at(12, 0, Next, Pm), "eat"),
            ),
            (
                "remind me tonight at 8 to call dad",
                remind(at(8, 0, Today, Pm), "call dad"),
            ),
            (
                "remind me at 7 in the evening about the bins",
                remind(at(7, 0, Next, Pm), "the bins"),
            ),
            ("remind me in 10 minutes", remind(When::In(10 * MIN), "")),
            (
                "in 10 minutes remind me to stretch",
                remind(When::In(10 * MIN), "stretch"),
            ),
            (
                "Set a reminder for 5pm to call mum.",
                remind(at(5, 0, Next, Pm), "call mum"),
            ),
            (
                "set a reminder for 30 minutes to check the washing",
                remind(When::In(30 * MIN), "check the washing"),
            ),
            (
                "remind me that I am late in 5 minutes",
                remind(When::In(5 * MIN), "you are late"),
            ),
            (
                "set an alarm for 7 am",
                remind(at(7, 0, Next, Am), "your alarm"),
            ),
            (
                "set an alarm for 6:30 tomorrow",
                remind(at(6, 30, Tomorrow, Unknown), "your alarm"),
            ),
            (
                "remind me to check in on dad at 5",
                remind(at(5, 0, Next, Unknown), "check in on dad"),
            ),
            (
                "Remind me in two days to pay rent",
                remind(When::In(2 * DAY), "pay rent"),
            ),
            (
                "Remind me to call mum at 5 p.m.",
                remind(at(5, 0, Next, Pm), "call mum"),
            ),
            // Too hard for the rules: one small model call works it out.
            (
                "remind me on the Friday after next to renew the car tax",
                Some(Rule::RemindUnclear),
            ),
            ("remind me to call mum", Some(Rule::RemindUnclear)),
            (
                "remind me next week about the dentist",
                Some(Rule::RemindUnclear),
            ),
            // Not reminders.
            ("what does remind mean", None),
            ("you remind me of a robot", None),
        ];
        for (text, want) in table {
            assert_eq!(&match_rule(text), want, "{text}");
        }
    }

    #[test]
    fn lists_and_cancels() {
        let c = |what, all, about: &str| {
            Some(Rule::Cancel {
                what,
                all,
                about: about.into(),
            })
        };
        let table: &[(&str, Option<Rule>)] = &[
            ("What timers do I have?", Some(Rule::List)),
            ("list my reminders", Some(Rule::List)),
            ("Do I have any reminders?", Some(Rule::List)),
            ("how long is left on the timer", Some(Rule::List)),
            ("How long is left?", Some(Rule::List)),
            ("when is my reminder", Some(Rule::List)),
            ("Cancel the timer.", c(Kinds::Timers, false, "")),
            ("stop the timer", c(Kinds::Timers, false, "")),
            ("cancel all timers", c(Kinds::Timers, true, "")),
            ("cancel my timers", c(Kinds::Timers, true, "")),
            ("cancel all my reminders", c(Kinds::Reminders, true, "")),
            (
                "cancel the reminder to call mum",
                c(Kinds::Reminders, false, "call mum"),
            ),
            (
                "delete my reminder about the bins",
                c(Kinds::Reminders, false, "the bins"),
            ),
            ("cancel all timers and reminders", c(Kinds::Both, true, "")),
            ("turn off the alarm", c(Kinds::Both, false, "alarm")),
            ("cancel the pasta timer", c(Kinds::Timers, false, "pasta")),
            ("cancel my subscription", None),
        ];
        for (text, want) in table {
            assert_eq!(&match_rule(text), want, "{text}");
        }
    }

    #[test]
    fn time_date_and_controls() {
        let table: &[(&str, Option<Rule>)] = &[
            ("What time is it?", Some(Rule::Time)),
            ("what's the time", Some(Rule::Time)),
            ("Hey, what time is it now?", Some(Rule::Time)),
            ("What's the date?", Some(Rule::Date)),
            ("what day is it today", Some(Rule::Date)),
            ("Stop.", Some(Rule::Stop)),
            ("be quiet", Some(Rule::Stop)),
            ("Never mind.", Some(Rule::Stop)),
            ("Mute.", Some(Rule::Mute(true))),
            ("unmute", Some(Rule::Mute(false))),
            ("Pause for an hour.", Some(Rule::Pause(Some(HOUR)))),
            ("pause for 30 minutes", Some(Rule::Pause(Some(30 * MIN)))),
            ("go away for two hours", Some(Rule::Pause(Some(2 * HOUR)))),
            ("Pause.", Some(Rule::Pause(None))),
            ("go to sleep", Some(Rule::Pause(None))),
            ("Say that again.", Some(Rule::Repeat)),
            ("repeat that please", Some(Rule::Repeat)),
            ("What did I miss?", Some(Rule::Missed)),
            ("anything new?", Some(Rule::Missed)),
            // Not rules: they go to the brain.
            ("what time is it in Tokyo", None),
            ("what time does the shop close", None),
            ("pause the music", None),
            ("stop the war", None),
            ("pause for a moment and think", None),
            ("why is the sky blue", None),
            ("tell Orca set a timer for two minutes", None),
            ("what is seventeen times three", None),
            ("", None),
        ];
        for (text, want) in table {
            assert_eq!(&match_rule(text), want, "{text}");
        }
    }

    #[test]
    fn words_split_the_way_speech_comes_out() {
        let w: Vec<String> =
            words("What's the time? 5pm, 10-minute 17:30 a.m. twenty-five o'clock")
                .into_iter()
                .map(|w| w.low)
                .collect();
        assert_eq!(
            w,
            [
                "what", "is", "the", "time", "5", "pm", "10", "minute", "17:30", "am", "twenty",
                "five", "oclock"
            ]
        );
        assert_eq!(
            said_back(&words("call my mum, I promised")),
            "call your mum you promised"
        );
    }
}
