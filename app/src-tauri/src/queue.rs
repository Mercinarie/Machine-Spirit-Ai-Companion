//! The waiting line of announcements and the wording of merged lines (plan section 3,
//! Lane B task 1). Plain Rust with no window code.
//!
//! Rules kept here:
//! - A watcher line waits [`Timing::watcher_delay_ms`] (20 s) before it may show, and is
//!   dropped if a "say" line names the same item or dispatch during that wait or in the
//!   [`Timing::say_lookback_ms`] (60 s) before it arrived: Machine Spirit's own wording wins.
//! - Four or more lines ready at once are merged into one count
//!   ("Four updates: three complete, one needs your decision.").
//! - The roundup after gaming ("While you were in battle: 2 jobs finished, 1 needs your
//!   decision.").
//!
//! The rate limit (one pop-up every 20 s) lives in the state machine, which knows when the
//! last pop-up was shown.

use ms_protocol::{Announcement, MAX_TEXT_CHARS, Mood, Source};

/// The numbers of the rules, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    /// How long a watcher line waits before it may show.
    pub watcher_delay_ms: u64,
    /// How far back a "say" line still beats a watcher line about the same thing.
    pub say_lookback_ms: u64,
    /// Least time between the starts of two pop-ups.
    pub min_gap_ms: u64,
    /// This many lines ready at once are merged into one.
    pub merge_at: usize,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            watcher_delay_ms: 20_000,
            say_lookback_ms: 60_000,
            min_gap_ms: 20_000,
            merge_at: 4,
        }
    }
}

#[derive(Debug, Clone)]
struct Waiting {
    announcement: Announcement,
    ready_at: u64,
}

#[derive(Debug, Clone)]
struct RecentSay {
    at: u64,
    item: Option<u64>,
    dispatch: Option<String>,
}

/// What [`Queue::push`] did with a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pushed {
    Queued,
    /// A watcher line beaten by a recent "say" line about the same item or dispatch.
    DroppedForSay,
}

/// Announcements waiting to be shown, in arrival order.
#[derive(Debug, Clone, Default)]
pub struct Queue {
    timing: Timing,
    waiting: Vec<Waiting>,
    says: Vec<RecentSay>,
}

/// True when both name the same Orca item or the same dispatch.
fn same_subject(item: Option<u64>, dispatch: Option<&str>, a: &Announcement) -> bool {
    (item.is_some() && item == a.item) || (dispatch.is_some() && dispatch == a.dispatch.as_deref())
}

impl Queue {
    pub fn new(timing: Timing) -> Self {
        Self {
            timing,
            waiting: Vec::new(),
            says: Vec::new(),
        }
    }

    pub fn timing(&self) -> Timing {
        self.timing
    }

    pub fn len(&self) -> usize {
        self.waiting.len()
    }

    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    /// Adds a line that arrived at `now` (core time, ms).
    pub fn push(&mut self, a: Announcement, now: u64) -> (Pushed, Vec<Announcement>) {
        self.says
            .retain(|s| now.saturating_sub(s.at) <= self.timing.say_lookback_ms);
        let mut beaten = Vec::new();
        let ready_at = match a.source {
            Source::Say => {
                // Drop watcher lines about the same thing that are still waiting.
                let (item, dispatch) = (a.item, a.dispatch.clone());
                if item.is_some() || dispatch.is_some() {
                    let mut kept = Vec::with_capacity(self.waiting.len());
                    for w in self.waiting.drain(..) {
                        if w.announcement.source == Source::Watcher
                            && same_subject(item, dispatch.as_deref(), &w.announcement)
                        {
                            beaten.push(w.announcement);
                        } else {
                            kept.push(w);
                        }
                    }
                    self.waiting = kept;
                    self.says.push(RecentSay {
                        at: now,
                        item,
                        dispatch,
                    });
                }
                now
            }
            Source::Watcher => {
                if self
                    .says
                    .iter()
                    .any(|s| same_subject(s.item, s.dispatch.as_deref(), &a))
                {
                    return (Pushed::DroppedForSay, beaten);
                }
                now + self.timing.watcher_delay_ms
            }
            Source::Roundup | Source::System => now,
        };
        self.waiting.push(Waiting {
            announcement: a,
            ready_at,
        });
        (Pushed::Queued, beaten)
    }

    /// How many lines may show at `now`.
    pub fn ready_count(&self, now: u64) -> usize {
        self.waiting.iter().filter(|w| w.ready_at <= now).count()
    }

    /// When the earliest line becomes ready, if any is waiting.
    pub fn next_ready_at(&self) -> Option<u64> {
        self.waiting.iter().map(|w| w.ready_at).min()
    }

    /// Takes the first ready line.
    pub fn pop_ready(&mut self, now: u64) -> Option<Announcement> {
        let i = self.waiting.iter().position(|w| w.ready_at <= now)?;
        Some(self.waiting.remove(i).announcement)
    }

    /// Takes every ready line, in arrival order.
    pub fn take_ready(&mut self, now: u64) -> Vec<Announcement> {
        let (ready, rest): (Vec<_>, Vec<_>) =
            self.waiting.drain(..).partition(|w| w.ready_at <= now);
        self.waiting = rest;
        ready.into_iter().map(|w| w.announcement).collect()
    }

    /// Takes every line, ready or not (the roundup, and mute).
    pub fn take_all(&mut self) -> Vec<Announcement> {
        self.waiting.drain(..).map(|w| w.announcement).collect()
    }
}

// ---------------------------------------------------------------------------------------
// Wording
// ---------------------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub done: usize,
    pub failed: usize,
    pub needs_you: usize,
    pub info: usize,
}

impl Counts {
    pub fn of(items: &[Announcement]) -> Self {
        let mut c = Counts::default();
        for a in items {
            match a.mood {
                Mood::Done => c.done += 1,
                Mood::Failed => c.failed += 1,
                Mood::NeedsYou => c.needs_you += 1,
                Mood::Info => c.info += 1,
            }
        }
        c
    }

    pub fn total(&self) -> usize {
        self.done + self.failed + self.needs_you + self.info
    }

    /// The mood a summary plays: the most pressing one among the lines.
    pub fn mood(&self) -> Mood {
        if self.needs_you > 0 {
            Mood::NeedsYou
        } else if self.failed > 0 {
            Mood::Failed
        } else if self.done > 0 {
            Mood::Done
        } else {
            Mood::Info
        }
    }
}

/// "one" to "twenty", then digits.
pub fn number_word(n: usize) -> String {
    const WORDS: [&str; 21] = [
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
        "twenty",
    ];
    WORDS
        .get(n)
        .map(|w| (*w).to_owned())
        .unwrap_or_else(|| n.to_string())
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

fn cap_len(mut s: String) -> String {
    if s.chars().count() > MAX_TEXT_CHARS {
        s = s.chars().take(MAX_TEXT_CHARS - 1).collect::<String>() + "…";
    }
    s
}

/// The caption detail of a merged line or a roundup: each line it stands for, oldest
/// first, cut to the contract's detail limit.
pub fn list_detail(items: &[Announcement]) -> Option<String> {
    if items.is_empty() {
        return None;
    }
    let mut out = String::new();
    for a in items {
        let line = format!("• {}", a.text);
        let used = out.chars().count();
        let need = line.chars().count() + usize::from(!out.is_empty());
        // Two characters stay free for the "\n…" that says lines were left out.
        if used + need > ms_protocol::MAX_DETAIL_CHARS - 2 {
            out.push_str("\n…");
            break;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&line);
    }
    (!out.is_empty()).then_some(out)
}

/// "Four updates: three complete, one needs your decision."
pub fn merge_text(c: &Counts) -> String {
    let mut parts = Vec::new();
    if c.done > 0 {
        parts.push(format!("{} complete", number_word(c.done)));
    }
    if c.failed > 0 {
        parts.push(format!("{} failed", number_word(c.failed)));
    }
    if c.needs_you > 0 {
        let verb = if c.needs_you == 1 { "needs" } else { "need" };
        parts.push(format!("{} {verb} your decision", number_word(c.needs_you)));
    }
    if c.info > 0 {
        parts.push(format!("{} other", number_word(c.info)));
    }
    cap_len(format!(
        "{} updates: {}.",
        capitalise(&number_word(c.total())),
        parts.join(", ")
    ))
}

/// "While you were in battle: 2 jobs finished, 1 needs your decision."
pub fn roundup_text(c: &Counts) -> String {
    let mut parts = Vec::new();
    if c.done > 0 {
        let noun = if c.done == 1 { "job" } else { "jobs" };
        parts.push(format!("{} {noun} finished", c.done));
    }
    if c.failed > 0 {
        parts.push(format!("{} failed", c.failed));
    }
    if c.needs_you > 0 {
        let verb = if c.needs_you == 1 { "needs" } else { "need" };
        parts.push(format!("{} {verb} your decision", c.needs_you));
    }
    if c.info > 0 {
        let noun = if c.info == 1 {
            "other update"
        } else {
            "other updates"
        };
        parts.push(format!("{} {noun}", c.info));
    }
    cap_len(format!("While you were in battle: {}.", parts.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ann(source: Source, mood: Mood, item: Option<u64>, dispatch: Option<&str>) -> Announcement {
        let mut a = Announcement::new(source, mood, "A line.", 0).unwrap();
        a.item = item;
        a.dispatch = dispatch.map(String::from);
        a
    }

    #[test]
    fn watcher_lines_wait_twenty_seconds() {
        let mut q = Queue::new(Timing::default());
        q.push(ann(Source::Watcher, Mood::Done, Some(1), None), 1_000);
        assert_eq!(q.ready_count(20_999), 0);
        assert_eq!(q.next_ready_at(), Some(21_000));
        assert!(q.pop_ready(21_000).is_some());
    }

    #[test]
    fn say_and_system_lines_are_ready_at_once() {
        let mut q = Queue::new(Timing::default());
        q.push(ann(Source::Say, Mood::Done, None, None), 5);
        q.push(ann(Source::System, Mood::Info, None, None), 5);
        assert_eq!(q.ready_count(5), 2);
    }

    #[test]
    fn say_beats_a_waiting_watcher_line_about_the_same_item() {
        let mut q = Queue::new(Timing::default());
        q.push(ann(Source::Watcher, Mood::Done, Some(12), None), 0);
        q.push(ann(Source::Watcher, Mood::Done, Some(70), None), 0);
        let (r, beaten) = q.push(ann(Source::Say, Mood::Done, Some(12), None), 10_000);
        assert_eq!(r, Pushed::Queued);
        assert_eq!(beaten.len(), 1);
        assert_eq!(beaten[0].item, Some(12));
        assert_eq!(q.len(), 2, "the say line and the other watcher line remain");
    }

    #[test]
    fn say_beats_a_later_watcher_line_within_sixty_seconds() {
        let mut q = Queue::new(Timing::default());
        q.push(ann(Source::Say, Mood::Done, None, Some("ctx_1")), 0);
        q.pop_ready(0);
        let (r, _) = q.push(
            ann(Source::Watcher, Mood::Done, Some(5), Some("ctx_1")),
            60_000,
        );
        assert_eq!(r, Pushed::DroppedForSay);
        // After 60 s the say line no longer counts.
        let (r, _) = q.push(
            ann(Source::Watcher, Mood::Done, None, Some("ctx_1")),
            60_001,
        );
        assert_eq!(r, Pushed::Queued);
    }

    #[test]
    fn say_without_item_or_dispatch_beats_nothing() {
        let mut q = Queue::new(Timing::default());
        q.push(ann(Source::Watcher, Mood::Done, None, None), 0);
        let (_, beaten) = q.push(ann(Source::Say, Mood::Done, None, None), 1);
        assert!(beaten.is_empty());
        let (r, _) = q.push(ann(Source::Watcher, Mood::Done, Some(3), None), 2);
        assert_eq!(r, Pushed::Queued);
    }

    #[test]
    fn take_ready_keeps_the_rest() {
        let mut q = Queue::new(Timing::default());
        q.push(ann(Source::Say, Mood::Done, None, None), 0);
        q.push(ann(Source::Watcher, Mood::Done, None, None), 0);
        assert_eq!(q.take_ready(0).len(), 1);
        assert_eq!(q.len(), 1);
        assert_eq!(q.take_all().len(), 1);
        assert!(q.is_empty());
    }

    #[test]
    fn list_detail_names_each_line_within_the_limit() {
        let a = ann(Source::Watcher, Mood::Done, None, None);
        let d = list_detail(&[a.clone(), a.clone()]).unwrap();
        assert_eq!(d, "• A line.\n• A line.");
        ms_protocol::validate_detail(&d).unwrap();
        let many = vec![a; 200];
        let d = list_detail(&many).unwrap();
        assert!(d.chars().count() <= ms_protocol::MAX_DETAIL_CHARS);
        assert!(d.ends_with('…'));
        ms_protocol::validate_detail(&d).unwrap();
        assert_eq!(list_detail(&[]), None);
    }

    #[test]
    fn merge_wording() {
        let c = Counts {
            done: 3,
            needs_you: 1,
            ..Default::default()
        };
        assert_eq!(
            merge_text(&c),
            "Four updates: three complete, one needs your decision."
        );
        let c = Counts {
            done: 1,
            failed: 2,
            needs_you: 2,
            info: 1,
        };
        assert_eq!(
            merge_text(&c),
            "Six updates: one complete, two failed, two need your decision, one other."
        );
        assert_eq!(c.mood(), Mood::NeedsYou);
        assert_eq!(number_word(25), "25");
    }

    #[test]
    fn roundup_wording() {
        let c = Counts {
            done: 2,
            needs_you: 1,
            ..Default::default()
        };
        assert_eq!(
            roundup_text(&c),
            "While you were in battle: 2 jobs finished, 1 needs your decision."
        );
        let c = Counts {
            done: 1,
            failed: 1,
            info: 2,
            ..Default::default()
        };
        assert_eq!(
            roundup_text(&c),
            "While you were in battle: 1 job finished, 1 failed, 2 other updates."
        );
        assert_eq!(c.mood(), Mood::Failed);
        ms_protocol::validate_text(&roundup_text(&c)).unwrap();
    }
}
