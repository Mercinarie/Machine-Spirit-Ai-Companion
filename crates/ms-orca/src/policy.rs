//! The announce policy of plan section 3, as pure functions over parsed rows.
//!
//! | Change between two polls      | Mood      | Line |
//! |-------------------------------|-----------|------|
//! | work to `completed`           | done      | "{title} is complete. The Machine Spirit is pleased." |
//! | work to `failed`              | failed    | "{title} has failed. The rite must be repeated." |
//! | item to needs-you             | needs-you | "Your decision is required: {title}." |
//! | item to `done`                | done      | "{title} is done. Praise the Omnissiah." |
//!
//! Everything else is quiet. The first poll only records a snapshot. An item that is done
//! within 60 s of its worker completing is announced once, as the item: a completed
//! worker whose item is still open is held for up to 60 s, and dropped if the item is
//! done in that time. The say-beats-watcher wait, the rate limit and merging are the
//! core's queue (Lane B), not this module.

use std::collections::{HashMap, HashSet};

use ms_protocol::{Announcement, Mood, Source};
use serde::{Deserialize, Serialize};

use crate::rows::{ItemRow, ItemStatus, WorkRow, WorkState, cut_chars, one_line};

/// How long a completed worker waits for its item to be done (plan section 3).
pub const MERGE_WINDOW_MS: u64 = 60_000;

/// Words kept from a title in the spoken line.
pub const TITLE_WORDS: usize = 8;

/// Rows remembered after they drop out of Orca's list, so an old row coming back is
/// compared with what it was rather than taken as new.
const MAX_REMEMBERED: usize = 300;

/// Longest detail text, in characters.
const MAX_DETAIL_CHARS: usize = ms_protocol::MAX_DETAIL_CHARS;

/// One announcement plus the longer text for the caption slate.
///
/// `announcement.text` is the short spoken line, `detail` names the job, what finished or
/// failed, and what is needed. Lines in `detail` are separated by `\n`.
/// [`Update::into_announcement`] puts the detail in the announcement's own `detail` field
/// (contract 2.2), which is how it travels through the core to the body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Update {
    pub announcement: Announcement,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl Update {
    /// The announcement with `detail` filled in.
    pub fn into_announcement(self) -> Announcement {
        let mut a = self.announcement;
        a.detail = self.detail.filter(|d| ms_protocol::validate_detail(d).is_ok());
        a
    }
}

/// A completed worker's announcement held back while its item may still be done.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Held {
    pub dispatch: String,
    pub items: Vec<u64>,
    pub until_ms: u64,
    pub update: Update,
}

/// An item announced as done, remembered for [`MERGE_WINDOW_MS`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecentDone {
    pub item: u64,
    pub at_ms: u64,
}

/// What Orca looked like at one poll, plus the watcher's short memory. The core keeps the
/// last one in `state.json`, so it stays serialisable; the fields after `taken_ms` are
/// optional when read back.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub items: Vec<ItemRow>,
    pub work: Vec<WorkRow>,
    pub taken_ms: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<Held>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent_done: Vec<RecentDone>,
}

/// The result of one poll's comparison.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    /// The snapshot to keep for the next poll.
    pub snapshot: Snapshot,
    /// What to announce now, oldest first.
    pub updates: Vec<Update>,
    /// Work states or item statuses this build does not know (treated as still going).
    pub unknown: Vec<String>,
}

/// Compares a poll's rows with the previous snapshot. `prev = None` (first run) only
/// records a snapshot.
pub fn advance(prev: Option<&Snapshot>, items: Vec<ItemRow>, work: Vec<WorkRow>, now_ms: u64) -> Step {
    let mut unknown = Vec::new();
    for i in &items {
        if ItemStatus::parse(&i.status) == ItemStatus::Other {
            unknown.push(format!("item status '{}'", i.status));
        }
    }
    for w in &work {
        if WorkState::parse(&w.state) == WorkState::Other {
            unknown.push(format!("work state '{}'", w.state));
        }
    }

    let Some(prev) = prev else {
        return Step {
            snapshot: Snapshot { items, work, taken_ms: now_ms, ..Default::default() },
            updates: Vec::new(),
            unknown,
        };
    };

    // After a long gap (gaming, Orca closed) everything goes out at once as the roundup;
    // holding only makes sense between regular polls.
    let regular = now_ms.saturating_sub(prev.taken_ms) <= MERGE_WINDOW_MS;

    let prev_items: HashMap<u64, &ItemRow> = prev.items.iter().map(|i| (i.number, i)).collect();
    let prev_work: HashMap<&str, &WorkRow> = prev.work.iter().map(|w| (w.id.as_str(), w)).collect();

    let mut released = Vec::new();
    let mut held = Vec::new();
    for h in &prev.held {
        if h.until_ms <= now_ms || !regular { released.push(h.update.clone()) } else { held.push(h.clone()) }
    }
    let mut recent: Vec<RecentDone> = prev
        .recent_done
        .iter()
        .filter(|r| now_ms.saturating_sub(r.at_ms) < MERGE_WINDOW_MS)
        .cloned()
        .collect();

    let mut fresh: Vec<Update> = Vec::new();
    let mut done_now: HashMap<u64, usize> = HashMap::new(); // item → index in `fresh`

    // Items first, so a worker completing in the same poll knows its item is done.
    for item in &items {
        let status = ItemStatus::parse(&item.status);
        let before = prev_items.get(&item.number).map(|p| ItemStatus::parse(&p.status));
        let is_new = item.created_at.is_some_and(|c| c > prev.taken_ms);
        let became = |s: ItemStatus| match before {
            Some(b) => b != s && status == s,
            // Never seen: a question is always worth saying; "done" only when the item
            // was made since the last poll (an old row coming back is not news).
            None => status == s && (s == ItemStatus::NeedsYou || is_new),
        };
        if became(ItemStatus::NeedsYou) {
            fresh.push(needs_you(item, now_ms));
        } else if became(ItemStatus::Done) {
            // Workers of this item held back are covered by this line.
            let mut covered: Option<String> = None;
            held.retain(|h| {
                if h.items.contains(&item.number) {
                    covered.get_or_insert_with(|| h.dispatch.clone());
                    false
                } else {
                    true
                }
            });
            recent.retain(|r| r.item != item.number);
            recent.push(RecentDone { item: item.number, at_ms: now_ms });
            done_now.insert(item.number, fresh.len());
            fresh.push(item_done(item, covered, now_ms));
        }
    }

    // The items each dispatch belongs to, across everything remembered.
    let all_items: Vec<&ItemRow> = items.iter().chain(
        prev.items.iter().filter(|p| !items.iter().any(|i| i.number == p.number)),
    ).collect();
    let items_of = |dispatch: &str| -> Vec<&ItemRow> {
        all_items.iter().copied().filter(|i| i.links.iter().any(|l| l.names_dispatch(dispatch))).collect()
    };

    for w in &work {
        let state = WorkState::parse(&w.state);
        let before = prev_work.get(w.id.as_str()).map(|p| WorkState::parse(&p.state));
        let is_new = w.started_at.is_some_and(|s| s > prev.taken_ms);
        let became = |s: WorkState| match before {
            Some(b) => b != s && state == s,
            None => state == s && is_new,
        };
        let dispatch = w.dispatch_id.as_deref().unwrap_or("");
        let linked = if dispatch.is_empty() { Vec::new() } else { items_of(dispatch) };
        if became(WorkState::Failed) {
            fresh.push(work_line(w, &linked, Mood::Failed, now_ms));
        } else if became(WorkState::Completed) {
            if let Some(&idx) = linked.iter().find_map(|i| done_now.get(&i.number)) {
                // Its item is done in this same poll: one line, as the item.
                let d = &mut fresh[idx].announcement.dispatch;
                if d.is_none() && !dispatch.is_empty() {
                    *d = Some(dispatch.to_owned());
                }
            } else if linked.iter().any(|i| recent.iter().any(|r| r.item == i.number)) {
                // Its item was announced done within the last 60 s.
            } else if regular && linked.iter().any(|i| ItemStatus::parse(&i.status).is_open()) {
                held.push(Held {
                    dispatch: dispatch.to_owned(),
                    items: linked.iter().map(|i| i.number).collect(),
                    until_ms: now_ms + MERGE_WINDOW_MS,
                    update: work_line(w, &linked, Mood::Done, now_ms),
                });
            } else {
                fresh.push(work_line(w, &linked, Mood::Done, now_ms));
            }
        }
    }

    let mut updates = released;
    updates.extend(fresh);

    Step {
        snapshot: Snapshot {
            items: remember(items, &prev.items, |i| i.number),
            work: remember(work, &prev.work, |w| w.id.clone()),
            taken_ms: now_ms,
            held,
            recent_done: recent,
        },
        updates,
        unknown,
    }
}

/// The plain comparison with no held state carried over: what [`advance`] would announce
/// now. The watcher uses [`advance`]; this is kept for callers that only want the lines.
pub fn diff(prev: &Snapshot, next: &Snapshot, now_ms: u64) -> Vec<Announcement> {
    advance(Some(prev), next.items.clone(), next.work.clone(), now_ms)
        .updates
        .into_iter()
        .map(|u| u.announcement)
        .collect()
}

/// This poll's rows first, then remembered rows that were not in it, up to a limit.
fn remember<T: Clone, K: std::hash::Hash + Eq>(now: Vec<T>, before: &[T], key: impl Fn(&T) -> K) -> Vec<T> {
    let seen: HashSet<K> = now.iter().map(&key).collect();
    let mut out = now;
    out.extend(before.iter().filter(|r| !seen.contains(&key(r))).cloned());
    out.truncate(MAX_REMEMBERED);
    out
}

/// A title as spoken: first [`TITLE_WORDS`] words, one line, no trailing punctuation.
pub fn spoken_title(title: &str) -> String {
    let line = one_line(title);
    let t = line.split(' ').take(TITLE_WORDS).collect::<Vec<_>>().join(" ");
    let t = t.trim_end_matches(|c: char| ".,;:!?-–—(".contains(c)).trim_end();
    let t = cut_chars(t, 160);
    if t.is_empty() { "Unnamed work".into() } else { t }
}

fn announcement(mood: Mood, text: String, item: Option<u64>, dispatch: Option<String>, now_ms: u64) -> Announcement {
    // The text is built from a cut title and a fixed phrase, so it always passes; fall
    // back to a shorter form rather than panic if a title ever slips past the cut.
    let mut a = Announcement::new(Source::Watcher, mood, text, now_ms)
        .or_else(|_| Announcement::new(Source::Watcher, mood, "An update has arrived.", now_ms))
        .expect("fixed text is valid");
    a.item = item;
    a.dispatch = dispatch.filter(|d| !d.is_empty());
    a
}

fn detail(lines: Vec<String>) -> Option<String> {
    let lines: Vec<String> = lines.into_iter().filter(|l| !l.trim().is_empty()).collect();
    if lines.is_empty() { None } else { Some(cut_chars(&lines.join("\n"), MAX_DETAIL_CHARS)) }
}

fn item_label(i: &ItemRow) -> String {
    format!("Item {}: {}", i.number, if i.title.is_empty() { "(no title)" } else { &i.title })
}

fn needs_you(i: &ItemRow, now_ms: u64) -> Update {
    let text = format!("Your decision is required: {}.", spoken_title(&i.title));
    Update {
        announcement: announcement(Mood::NeedsYou, text, Some(i.number), None, now_ms),
        detail: detail(vec![
            item_label(i),
            i.question.as_ref().map(|q| format!("Needed: {q}")).unwrap_or_else(|| "Needed: your decision.".into()),
        ]),
    }
}

fn item_done(i: &ItemRow, covered: Option<String>, now_ms: u64) -> Update {
    let text = format!("{} is done. Praise the Omnissiah.", spoken_title(&i.title));
    // The worker named on the item: the one this line covers, else the last that finished.
    let link = covered
        .as_deref()
        .and_then(|d| i.links.iter().find(|l| l.names_dispatch(d)))
        .or_else(|| i.links.iter().rev().find(|l| l.kind == "dispatch" && l.state.as_deref() == Some("completed")));
    let dispatch = covered.or_else(|| link.map(|l| l.latest.clone().unwrap_or_else(|| l.reference.clone())));
    let mut lines = vec![format!("{} — done.", item_label(i))];
    if let Some(l) = link {
        lines.push(format!("Job: {}", l.title.as_deref().unwrap_or(&l.reference)));
        if let Some(r) = &l.report {
            lines.push(format!("Report: {r}"));
        }
    }
    if let Some(n) = &i.close_note {
        lines.push(format!("Note: {n}"));
    }
    Update { announcement: announcement(Mood::Done, text, Some(i.number), dispatch, now_ms), detail: detail(lines) }
}

fn work_line(w: &WorkRow, linked: &[&ItemRow], mood: Mood, now_ms: u64) -> Update {
    let t = spoken_title(&w.title);
    let (text, what) = match mood {
        Mood::Failed => (format!("{t} has failed. The rite must be repeated."), "failed"),
        _ => (format!("{t} is complete. The Machine Spirit is pleased."), "finished"),
    };
    let dispatch = w.dispatch_id.clone();
    let item = linked.first();
    let mut lines = vec![format!("Job {what}: {}", if w.title.is_empty() { &w.id } else { &w.title })];
    if let Some(i) = item {
        lines.push(format!("For {}", item_label(i)));
        let report = dispatch
            .as_deref()
            .and_then(|d| i.links.iter().find(|l| l.names_dispatch(d)))
            .and_then(|l| l.report.as_deref());
        if let Some(r) = report {
            lines.push(format!("Report: {r}"));
        }
    }
    if mood == Mood::Failed {
        lines.push("Needed: look at the report and decide whether to run it again.".into());
    }
    Update {
        announcement: announcement(mood, text, item.map(|i| i.number), dispatch, now_ms),
        detail: detail(lines),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_are_cut_to_eight_words_without_trailing_punctuation() {
        assert_eq!(spoken_title("One two three four five six seven eight nine ten"), "One two three four five six seven eight");
        assert_eq!(spoken_title("Fix it:"), "Fix it");
        assert_eq!(spoken_title("Multi\nline   title."), "Multi line title");
        assert_eq!(spoken_title("   "), "Unnamed work");
    }
}
