//! The announce policy (plan section 3) against hand-written fixtures in Orca's shape.

use ms_orca::rows::{parse_items, parse_work};
use ms_orca::{ItemRow, Snapshot, Update, WorkRow, advance, result_of};
use ms_protocol::{Mood, Source};
use serde_json::Value;

const T0: u64 = 1_800_000_000_000;

fn fixture(name: &str) -> Value {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name);
    serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap()
}

fn items(name: &str) -> Vec<ItemRow> {
    parse_items(result_of(&fixture(name)).unwrap()).unwrap()
}

fn work(name: &str) -> Vec<WorkRow> {
    parse_work(result_of(&fixture(name)).unwrap()).unwrap()
}

fn base() -> Snapshot {
    let step = advance(None, items("items-base.json"), work("work-base.json"), T0);
    assert!(step.updates.is_empty());
    step.snapshot
}

fn lines(updates: &[Update]) -> Vec<(Mood, String, Option<u64>, Option<String>)> {
    updates
        .iter()
        .map(|u| (u.announcement.mood, u.announcement.text.clone(), u.announcement.item, u.announcement.dispatch.clone()))
        .collect()
}

fn set_item(rows: &mut [ItemRow], number: u64, status: &str) {
    rows.iter_mut().find(|i| i.number == number).unwrap().status = status.into();
}

fn set_work(rows: &mut [WorkRow], id: &str, state: &str) {
    rows.iter_mut().find(|w| w.id == id).unwrap().state = state.into();
}

#[test]
fn first_run_only_records_a_snapshot() {
    // Even with things that would be announced between two polls.
    let step = advance(None, items("items-later.json"), work("work-later.json"), T0);
    assert!(step.updates.is_empty());
    assert_eq!(step.snapshot.items.len(), 9);
    assert_eq!(step.snapshot.work.len(), 6);
    assert_eq!(step.snapshot.taken_ms, T0);
}

#[test]
fn unchanged_state_is_quiet() {
    let s = base();
    let step = advance(Some(&s), items("items-base.json"), work("work-base.json"), T0 + 15_000);
    assert!(step.updates.is_empty());
    assert!(step.snapshot.held.is_empty());
}

#[test]
fn each_announced_change_and_each_quiet_change() {
    let s = base();
    let step = advance(Some(&s), items("items-later.json"), work("work-later.json"), T0 + 15_000);
    let got = lines(&step.updates);
    let want = vec![
        // Item to needs-you, new item with a question: announced, item order as listed.
        (Mood::NeedsYou, "Your decision is required: Allow the companion through the firewall.".to_owned(), Some(209), None),
        // Item to done.
        (Mood::Done, "Archive the old build logs is done. Praise the Omnissiah.".to_owned(), Some(206), None),
        // Hyphen spelling of needs-you.
        (Mood::NeedsYou, "Your decision is required: Swap the stand-in model for the cleaned one.".to_owned(), Some(205), None),
        // Underscore spelling of needs-you.
        (Mood::NeedsYou, "Your decision is required: Pick the wake word sensitivity.".to_owned(), Some(202), None),
        // Work to completed, not linked to an item.
        (Mood::Done, "Caption bubble layout is complete. The Machine Spirit is pleased.".to_owned(), None, Some("ctx_caption001".to_owned())),
        // Work to failed.
        (Mood::Failed, "Gaming detector probe has failed. The rite must be repeated.".to_owned(), None, Some("ctx_gaming001".to_owned())),
    ];
    assert_eq!(got, want);
    // Quiet: waiting → in progress (203), new planned item (208), unchanged done (204) and
    // canceled (207), new working job (w-0006), unknown state "paused" (w-0004).
    // The voice job completed while its item 201 is open, so it is held, not said.
    assert_eq!(step.snapshot.held.len(), 1);
    assert_eq!(step.snapshot.held[0].dispatch, "ctx_voice0001");
    assert_eq!(step.unknown, vec!["work state 'paused'".to_owned()]);
    assert!(step.updates.iter().all(|u| u.announcement.source == Source::Watcher));
    for u in &step.updates {
        u.announcement.validate().unwrap();
    }
}

#[test]
fn details_name_the_job_what_happened_and_what_is_needed() {
    let s = base();
    let step = advance(Some(&s), items("items-later.json"), work("work-later.json"), T0 + 15_000);
    let detail = |n: usize| step.updates[n].detail.clone().unwrap();
    assert_eq!(detail(0), "Item 209: Allow the companion through the firewall\nNeeded: Allow it on private networks only?");
    assert_eq!(detail(1), "Item 206: Archive the old build logs — done.\nNote: Old logs are now archived every night at 02:00.");
    assert_eq!(detail(2), "Item 205: Swap the stand-in model for the cleaned one\nNeeded: Use the cleaned model now, or wait for the new hoses?");
    assert_eq!(detail(4), "Job finished: Caption bubble layout");
    assert_eq!(detail(5), "Job failed: Gaming detector probe\nNeeded: look at the report and decide whether to run it again.");
    // The held line names its item by title and carries the worker's report.
    let held = step.snapshot.held[0].update.detail.clone().unwrap();
    assert_eq!(
        held,
        "Job finished: Voice service: Kokoro and the vox filter\nFor Item 201: Companion voice: speak in the tech-priest voice\nReport: Voice service done: speaks, hears, nothing goes online"
    );
}

#[test]
fn item_done_within_60_s_of_its_worker_is_announced_once_as_the_item() {
    let s = base();
    let s2 = advance(Some(&s), items("items-later.json"), work("work-later.json"), T0 + 15_000).snapshot;
    let mut i3 = items("items-later.json");
    set_item(&mut i3, 201, "done");
    let step = advance(Some(&s2), i3, work("work-later.json"), T0 + 30_000);
    assert_eq!(
        lines(&step.updates),
        vec![(
            Mood::Done,
            "Companion voice: speak in the tech-priest voice is done. Praise the Omnissiah.".to_owned(),
            Some(201),
            Some("ctx_voice0001".to_owned())
        )]
    );
    assert!(step.snapshot.held.is_empty());
    let d = step.updates[0].detail.clone().unwrap();
    assert!(d.contains("Job: Voice service: Kokoro and the vox filter"), "{d}");
    assert!(d.contains("Report: Voice service done"), "{d}");
}

#[test]
fn held_worker_is_said_after_60_s_if_its_item_stays_open() {
    let s = base();
    let s2 = advance(Some(&s), items("items-later.json"), work("work-later.json"), T0 + 15_000).snapshot;
    let s3 = advance(Some(&s2), items("items-later.json"), work("work-later.json"), T0 + 30_000);
    assert!(s3.updates.is_empty(), "still inside the window");
    let s4 = advance(Some(&s3.snapshot), items("items-later.json"), work("work-later.json"), T0 + 75_000);
    assert_eq!(
        lines(&s4.updates),
        vec![(
            Mood::Done,
            "Voice service: Kokoro and the vox filter is complete. The Machine Spirit is pleased.".to_owned(),
            Some(201),
            Some("ctx_voice0001".to_owned())
        )]
    );
    assert!(s4.snapshot.held.is_empty());
    // And the item closing later is still its own line.
    let mut i5 = items("items-later.json");
    set_item(&mut i5, 201, "done");
    let s5 = advance(Some(&s4.snapshot), i5, work("work-later.json"), T0 + 90_000);
    assert_eq!(s5.updates.len(), 1);
    assert_eq!(s5.updates[0].announcement.item, Some(201));
}

#[test]
fn item_done_first_then_worker_completes_within_60_s_is_one_line() {
    let s = base();
    let mut i2 = items("items-base.json");
    set_item(&mut i2, 201, "done");
    let s2 = advance(Some(&s), i2.clone(), work("work-base.json"), T0 + 15_000);
    assert_eq!(s2.updates.len(), 1);
    assert_eq!(s2.updates[0].announcement.item, Some(201));
    let mut w3 = work("work-base.json");
    set_work(&mut w3, "w-0001", "completed");
    let s3 = advance(Some(&s2.snapshot), i2.clone(), w3.clone(), T0 + 30_000);
    assert!(s3.updates.is_empty(), "the worker is covered by the item line");
    // Outside the window, a worker of a done item is said again.
    let mut w4 = w3.clone();
    set_work(&mut w4, "w-0001", "failed");
    let s4 = advance(Some(&s3.snapshot), i2, w4, T0 + 200_000);
    assert_eq!(s4.updates.len(), 1);
    assert_eq!(s4.updates[0].announcement.mood, Mood::Failed);
}

#[test]
fn item_and_worker_in_the_same_poll_is_one_line() {
    let s = base();
    let mut i2 = items("items-base.json");
    set_item(&mut i2, 201, "done");
    let mut w2 = work("work-base.json");
    set_work(&mut w2, "w-0001", "completed");
    let step = advance(Some(&s), i2, w2, T0 + 15_000);
    assert_eq!(lines(&step.updates).len(), 1);
    assert_eq!(step.updates[0].announcement.item, Some(201));
    assert_eq!(step.updates[0].announcement.dispatch.as_deref(), Some("ctx_voice0001"));
}

#[test]
fn after_a_long_gap_nothing_is_held_the_roundup_gets_it_all() {
    let s = base();
    let step = advance(Some(&s), items("items-later.json"), work("work-later.json"), T0 + 45 * 60_000);
    assert!(step.snapshot.held.is_empty());
    assert_eq!(step.updates.len(), 7, "six lines plus the voice job");
    assert!(step.updates.iter().any(|u| u.announcement.dispatch.as_deref() == Some("ctx_voice0001")));
}

#[test]
fn an_old_row_coming_back_is_not_news_but_a_question_is() {
    let s = base();
    let mut i2 = items("items-base.json");
    // Two old items the snapshot never saw (beyond the 50-row window at the first poll).
    let mut old_done = i2[3].clone();
    old_done.number = 150;
    old_done.title = "Something finished long ago".into();
    let mut old_question = i2[1].clone();
    old_question.number = 151;
    old_question.title = "An old item that now asks something".into();
    old_question.status = "needs_you".into();
    i2.push(old_done);
    i2.push(old_question);
    let step = advance(Some(&s), i2, work("work-base.json"), T0 + 15_000);
    assert_eq!(lines(&step.updates).len(), 1);
    assert_eq!(step.updates[0].announcement.item, Some(151));
}

#[test]
fn rows_that_drop_out_of_the_list_are_remembered() {
    let s = base();
    // Item 204 drops out of the 50-row window, then comes back unchanged.
    let mut i2 = items("items-base.json");
    i2.retain(|i| i.number != 204);
    let s2 = advance(Some(&s), i2, work("work-base.json"), T0 + 15_000);
    assert!(s2.updates.is_empty());
    assert!(s2.snapshot.items.iter().any(|i| i.number == 204));
    let s3 = advance(Some(&s2.snapshot), items("items-base.json"), work("work-base.json"), T0 + 30_000);
    assert!(s3.updates.is_empty());
}

#[test]
fn snapshot_survives_state_json_round_trip() {
    let s = base();
    let s2 = advance(Some(&s), items("items-later.json"), work("work-later.json"), T0 + 15_000).snapshot;
    assert_eq!(s2.held.len(), 1);
    let text = serde_json::to_string(&s2).unwrap();
    let back: Snapshot = serde_json::from_str(&text).unwrap();
    assert_eq!(back, s2);
    // A snapshot written without the optional memory still reads.
    let bare: Snapshot = serde_json::from_str(r#"{"items":[],"work":[],"taken_ms":5}"#).unwrap();
    assert_eq!(bare.taken_ms, 5);
}

#[test]
fn titles_are_cut_to_eight_words_never_a_number_alone() {
    let s = base();
    let mut i2 = items("items-base.json");
    let i = i2.iter_mut().find(|i| i.number == 206).unwrap();
    i.title = "Move every one of the old nightly build logs into the archive at last".into();
    i.status = "done".into();
    let step = advance(Some(&s), i2.clone(), work("work-base.json"), T0 + 15_000);
    assert_eq!(step.updates[0].announcement.text, "Move every one of the old nightly build is done. Praise the Omnissiah.");
    // An item with no title is still never just a number.
    let mut i3 = items("items-base.json");
    let i = i3.iter_mut().find(|i| i.number == 206).unwrap();
    i.title = String::new();
    i.status = "done".into();
    let step = advance(Some(&s), i3, work("work-base.json"), T0 + 15_000);
    assert_eq!(step.updates[0].announcement.text, "Unnamed work is done. Praise the Omnissiah.");
    assert!(!step.updates[0].announcement.text.contains("206"));
}
