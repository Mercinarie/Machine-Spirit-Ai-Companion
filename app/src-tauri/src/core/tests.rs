use super::*;
use ms_protocol::serde_json;

const HOLD: u64 = 10_000;

fn core() -> Core {
    Core::new(HOLD, Toggles::default(), Timing::default(), 0)
}

/// A core whose voice service is up.
fn core_with_voice() -> Core {
    let mut c = core();
    c.start(0);
    c.handle(
        Input::Voice(VoiceEvent::Ready {
            info: serde_json::Map::new(),
        }),
        0,
    );
    c
}

fn ann(source: Source, mood: Mood, text: &str) -> Announcement {
    Announcement::new(source, mood, text, 0).unwrap()
}

fn say(text: &str) -> SayRequest {
    SayRequest {
        v: 1,
        mood: Mood::Done,
        text: text.into(),
        item: None,
        dispatch: None,
        detail: None,
    }
}

fn shows(fx: &[Effect]) -> Vec<String> {
    fx.iter()
        .filter_map(|e| match e {
            Effect::Emit(BodyEvent::Show { announcement, .. }) => Some(announcement.text.clone()),
            _ => None,
        })
        .collect()
}

fn speaks(fx: &[Effect]) -> usize {
    fx.iter()
        .filter(|e| matches!(e, Effect::Voice(VoiceCommand::Speak { .. })))
        .count()
}

fn has(fx: &[Effect], want: &Effect) -> bool {
    fx.iter().any(|e| e == want)
}

/// Feeds `Ready` so queued body events flow, and returns them.
fn ready(c: &mut Core, now: u64) -> Vec<Effect> {
    c.handle(Input::Body(BodyCmd::Ready), now)
}

#[test]
fn a_popup_makes_the_body_and_waits_for_body_ready() {
    let mut c = core_with_voice();
    let fx = c.handle(
        Input::Announce(ann(Source::System, Mood::Info, "Awake.")),
        1_000,
    );
    assert!(has(&fx, &Effect::CreateBody));
    assert!(
        shows(&fx).is_empty(),
        "nothing is emitted before body_ready"
    );
    assert_eq!(speaks(&fx), 1, "speaking starts with the pop-up");
    let fx = ready(&mut c, 1_500);
    assert_eq!(shows(&fx), vec!["Awake."]);
    let Some(Effect::Emit(BodyEvent::Show { hold_ms, .. })) = fx
        .iter()
        .find(|e| matches!(e, Effect::Emit(BodyEvent::Show { .. })))
    else {
        panic!()
    };
    assert_eq!(*hold_ms, HOLD);
}

#[test]
fn one_popup_at_a_time_and_at_most_one_every_twenty_seconds() {
    let mut c = core_with_voice();
    c.handle(
        Input::Announce(ann(Source::System, Mood::Info, "First.")),
        0,
    );
    ready(&mut c, 0);
    let fx = c.handle(
        Input::Announce(ann(Source::System, Mood::Info, "Second.")),
        1_000,
    );
    assert!(shows(&fx).is_empty(), "first is still showing");
    let fx = c.handle(Input::Body(BodyCmd::Hidden), 11_000);
    assert!(
        shows(&fx).is_empty(),
        "rate limit: not before 20 s after the first"
    );
    assert_eq!(c.next_wake(), Some(20_000));
    let fx = c.tick(20_000);
    assert_eq!(shows(&fx), vec!["Second."]);
}

#[test]
fn four_or_more_waiting_lines_are_merged() {
    let mut c = core_with_voice();
    c.handle(
        Input::Announce(ann(Source::System, Mood::Info, "First.")),
        0,
    );
    ready(&mut c, 0);
    for (m, t) in [
        (Mood::Done, "a"),
        (Mood::Done, "b"),
        (Mood::Done, "c"),
        (Mood::NeedsYou, "d"),
    ] {
        c.handle(Input::Announce(ann(Source::Say, m, t)), 1_000);
    }
    c.handle(Input::Body(BodyCmd::Hidden), 11_000);
    let fx = c.tick(20_000);
    assert_eq!(
        shows(&fx),
        vec!["Four updates: three complete, one needs your decision."]
    );
    assert_eq!(c.queued(), 0);
    // The merged lines are each in the history, the summary is not.
    let texts: Vec<_> = c.history().map(|a| a.text.as_str()).collect();
    assert_eq!(texts, vec!["First.", "a", "b", "c", "d"]);
}

#[test]
fn three_waiting_lines_show_one_by_one() {
    let mut c = core_with_voice();
    for t in ["a", "b", "c"] {
        c.handle(Input::Announce(ann(Source::Say, Mood::Done, t)), 0);
    }
    ready(&mut c, 0);
    assert_eq!(c.queued(), 2);
}

#[test]
fn watcher_lines_wait_and_lose_to_say_lines() {
    let mut c = core_with_voice();
    let mut w = ann(
        Source::Watcher,
        Mood::Done,
        "Lane C is complete. The Machine Spirit is pleased.",
    );
    w.dispatch = Some("ctx_1".into());
    let fx = c.handle(Input::Announce(w), 0);
    assert!(!has(&fx, &Effect::CreateBody), "a watcher line waits 20 s");
    assert_eq!(c.next_wake(), Some(20_000));
    let mut r = say("Lane C is merged and green.");
    r.dispatch = Some("ctx_1".into());
    let (ans, fx) = c.say(r, 5_000);
    assert_eq!(ans, SayAnswer::accepted(SayState::Shown));
    assert!(has(&fx, &Effect::CreateBody));
    assert_eq!(
        c.queued(),
        0,
        "the watcher line about the same dispatch is gone"
    );
}

#[test]
fn say_answers() {
    let mut c = core_with_voice();
    let (a, _) = c.say(say("One."), 0);
    assert_eq!(a, SayAnswer::accepted(SayState::Shown));
    let (a, _) = c.say(say("Two."), 1);
    assert_eq!(a, SayAnswer::accepted(SayState::QueuedBusy));
    let (a, _) = c.say(say(""), 2);
    assert_eq!(a, SayAnswer::rejected("text is empty"));
    c.handle(Input::Gaming(true), 3);
    let (a, _) = c.say(say("Three."), 4);
    assert_eq!(a, SayAnswer::accepted(SayState::QueuedGaming));
    c.handle(Input::Toggle(Toggle::Mute), 5);
    let (a, _) = c.say(say("Four."), 6);
    assert_eq!(a, SayAnswer::accepted(SayState::Muted));
}

#[test]
fn gaming_destroys_the_body_kills_voice_queues_and_rounds_up() {
    let mut c = core_with_voice();
    c.handle(
        Input::Announce(ann(Source::System, Mood::Info, "Awake.")),
        0,
    );
    ready(&mut c, 0);
    let fx = c.handle(Input::Gaming(true), 2_000);
    assert!(has(&fx, &Effect::DestroyBody));
    assert!(has(&fx, &Effect::KillVoice));
    assert!(has(&fx, &Effect::Watcher(WatcherCtl::Pause)));
    assert!(!c.body_present());

    for (m, t) in [
        (Mood::Done, "j1"),
        (Mood::Done, "j2"),
        (Mood::NeedsYou, "n1"),
    ] {
        let fx = c.handle(Input::Announce(ann(Source::Watcher, m, t)), 30_000);
        assert!(fx.is_empty(), "nothing at all happens while gaming: {fx:?}");
    }
    assert_eq!(c.next_wake(), None, "nothing to wake for while gaming");
    let fx = c.handle(Input::Hotkey(true), 31_000);
    assert!(fx.is_empty(), "no listening while gaming");

    let fx = c.handle(Input::Gaming(false), 60_000);
    assert!(has(&fx, &Effect::StartVoice));
    assert!(has(&fx, &Effect::Watcher(WatcherCtl::Resume)));
    assert!(
        shows(&fx).is_empty(),
        "the roundup waits for the post-game poll"
    );
    // The watcher's post-game poll lands inside the grace time and joins the roundup.
    c.handle(
        Input::Announce(ann(Source::Watcher, Mood::Failed, "f1")),
        61_000,
    );
    assert_eq!(c.next_wake(), Some(60_000 + ROUNDUP_GRACE_MS));
    let fx = c.tick(60_000 + ROUNDUP_GRACE_MS);
    assert!(has(&fx, &Effect::CreateBody));
    let fx = ready(&mut c, 63_500);
    assert_eq!(
        shows(&fx),
        vec!["While you were in battle: 2 jobs finished, 1 failed, 1 needs your decision."]
    );
    assert_eq!(c.queued(), 0);
    let hist: Vec<_> = c.history().map(|a| a.text.as_str()).collect();
    assert_eq!(
        hist,
        vec!["Awake.", "j1", "j2", "n1", "f1"],
        "click for each: they are in the history"
    );
}

#[test]
fn a_single_line_after_gaming_shows_as_itself() {
    let mut c = core_with_voice();
    c.handle(Input::Gaming(true), 0);
    c.handle(
        Input::Announce(ann(Source::Watcher, Mood::Done, "Only one.")),
        1_000,
    );
    c.handle(Input::Gaming(false), 2_000);
    c.tick(2_000 + ROUNDUP_GRACE_MS);
    let fx = ready(&mut c, 6_000);
    assert_eq!(shows(&fx), vec!["Only one."]);
}

#[test]
fn nothing_after_gaming_means_no_roundup() {
    let mut c = core_with_voice();
    c.handle(Input::Gaming(true), 0);
    c.handle(Input::Gaming(false), 2_000);
    let fx = c.tick(2_000 + ROUNDUP_GRACE_MS);
    assert!(!has(&fx, &Effect::CreateBody));
}

#[test]
fn mute_sends_everything_to_the_history() {
    let mut c = core_with_voice();
    c.handle(Input::Toggle(Toggle::Mute), 0);
    let fx = c.handle(Input::Announce(ann(Source::Say, Mood::Done, "Quiet.")), 1);
    assert!(
        fx.iter()
            .all(|e| !matches!(e, Effect::CreateBody | Effect::Voice(_)))
    );
    assert_eq!(c.history().count(), 1);
    // Muting while lines wait moves them to the history too.
    let fx = c.handle(Input::Toggle(Toggle::Mute), 2);
    assert!(
        fx.iter()
            .any(|e| matches!(e, Effect::Status(st) if st.toggles == Toggles::default()))
    );
    c.handle(Input::Announce(ann(Source::Watcher, Mood::Done, "w")), 3);
    c.handle(Input::Toggle(Toggle::Mute), 4);
    assert_eq!(c.queued(), 0);
    assert_eq!(c.history().count(), 2);
}

#[test]
fn text_only_shows_without_speaking() {
    let mut c = core_with_voice();
    let fx = c.handle(Input::Toggle(Toggle::TextOnly), 0);
    assert!(
        fx.iter()
            .any(|e| matches!(e, Effect::Status(st) if st.toggles.text_only))
    );
    let fx = c.handle(
        Input::Announce(ann(Source::Say, Mood::Done, "Silent but shown.")),
        1,
    );
    assert!(has(&fx, &Effect::CreateBody));
    assert_eq!(speaks(&fx), 0);
    let fx = ready(&mut c, 2);
    assert_eq!(shows(&fx), vec!["Silent but shown."]);
}

#[test]
fn text_only_stops_a_line_being_spoken() {
    let mut c = core_with_voice();
    c.handle(
        Input::Announce(ann(Source::Say, Mood::Done, "Speaking.")),
        0,
    );
    c.handle(Input::Voice(VoiceEvent::SpeakStart { id: "x".into() }), 100);
    let fx = c.handle(Input::Toggle(Toggle::TextOnly), 200);
    assert!(has(&fx, &Effect::Voice(VoiceCommand::Stop)));
}

#[test]
fn speech_waits_for_the_voice_service() {
    let mut c = core();
    c.start(0);
    let fx = c.handle(Input::Announce(ann(Source::Say, Mood::Done, "Later.")), 0);
    assert_eq!(speaks(&fx), 0);
    let fx = c.handle(
        Input::Voice(VoiceEvent::Ready {
            info: serde_json::Map::new(),
        }),
        500,
    );
    assert!(has(&fx, &Effect::Voice(VoiceCommand::Wake { on: true })));
    assert_eq!(speaks(&fx), 1);
}

#[test]
fn hotkey_hold_to_talk_then_send_after_two_seconds() {
    let mut c = core_with_voice();
    let fx = c.handle(Input::Hotkey(true), 0);
    assert!(has(
        &fx,
        &Effect::Voice(VoiceCommand::ListenStart {
            end: ListenEnd::Manual
        })
    ));
    assert!(has(&fx, &Effect::CreateBody));
    let fx = c.handle(Input::Hotkey(true), 50);
    assert!(fx.is_empty(), "key repeat is ignored");
    let fx = c.handle(Input::Hotkey(false), 3_000);
    assert!(has(&fx, &Effect::Voice(VoiceCommand::ListenStop)));
    c.handle(
        Input::Voice(VoiceEvent::Heard {
            text: "check the".into(),
            is_final: false,
        }),
        3_100,
    );
    let fx = c.handle(
        Input::Voice(VoiceEvent::Heard {
            text: "check the build".into(),
            is_final: true,
        }),
        3_500,
    );
    assert!(
        !fx.iter().any(|e| matches!(e, Effect::Send { .. })),
        "waits 2 s for Dismiss"
    );
    assert_eq!(c.next_wake(), Some(5_500));
    let fx = c.tick(5_500);
    assert!(has(
        &fx,
        &Effect::Send {
            text: "check the build".into()
        }
    ));
    assert_eq!(c.talk(), &Talk::Sending);
    let fx = c.handle(Input::SendDone(Ok(())), 6_000);
    assert!(fx.is_empty());
    let fx = c.tick(6_000 + AFTER_TALK_HIDE_MS);
    assert!(
        fx.is_empty(),
        "body was never ready, so Hide is not queued for it"
    );
}

#[test]
fn dismiss_or_cancel_within_two_seconds_stops_the_send() {
    for cmd in [BodyCmd::Dismiss("any".into()), BodyCmd::CancelSend] {
        let mut c = core_with_voice();
        c.handle(Input::Voice(VoiceEvent::Wake), 0);
        ready(&mut c, 10);
        c.handle(
            Input::Voice(VoiceEvent::Heard {
                text: "send this please".into(),
                is_final: true,
            }),
            1_000,
        );
        c.handle(Input::Body(cmd), 2_000);
        let fx = c.tick(3_000);
        assert!(!fx.iter().any(|e| matches!(e, Effect::Send { .. })));
        assert_eq!(c.talk(), &Talk::Idle);
    }
}

#[test]
fn say_detail_reaches_the_body_but_is_not_spoken() {
    let mut c = core_with_voice();
    let mut req = say("The build has failed.");
    req.detail = Some("Job failed: build\nNeeded: a look".into());
    let (a, mut fx) = c.say(req, 0);
    assert_eq!(a, SayAnswer::accepted(SayState::Shown));
    fx.extend(ready(&mut c, 10));
    let shown = fx.iter().find_map(|e| match e {
        Effect::Emit(BodyEvent::Show { announcement, .. }) => Some(announcement.clone()),
        _ => None,
    });
    assert_eq!(
        shown.and_then(|a| a.detail).as_deref(),
        Some("Job failed: build\nNeeded: a look")
    );
    assert!(fx.iter().any(|e| matches!(e,
        Effect::Voice(VoiceCommand::Speak { text, .. }) if text == "The build has failed.")));
}

#[test]
fn watcher_detail_survives_the_queue() {
    let mut c = core_with_voice();
    let mut a = ann(Source::Watcher, Mood::Done, "Lane G is complete.");
    a.detail = Some("Job finished: Lane G".into());
    c.handle(Input::Announce(a), 0);
    let mut fx = ready(&mut c, 10);
    fx.extend(c.tick(Timing::default().watcher_delay_ms + 10));
    let d = fx.iter().find_map(|e| match e {
        Effect::Emit(BodyEvent::Show { announcement, .. }) => announcement.detail.clone(),
        _ => None,
    });
    assert_eq!(d.as_deref(), Some("Job finished: Lane G"));
}

#[test]
fn empty_or_one_word_results_are_not_sent() {
    for heard in ["", "   ", "uh", "uh.", ". ,"] {
        let mut c = core_with_voice();
        c.handle(Input::Hotkey(true), 0);
        c.handle(Input::Hotkey(false), 1_000);
        c.handle(
            Input::Voice(VoiceEvent::Heard {
                text: heard.into(),
                is_final: true,
            }),
            1_500,
        );
        let fx = c.tick(10_000);
        assert!(
            !fx.iter().any(|e| matches!(e, Effect::Send { .. })),
            "{heard:?} was sent"
        );
        assert_eq!(c.talk(), &Talk::Idle);
    }
}

#[test]
fn listening_with_nothing_heard_times_out() {
    let mut c = core_with_voice();
    c.handle(Input::Voice(VoiceEvent::Wake), 0);
    ready(&mut c, 10);
    let fx = c.tick(HEAR_TIMEOUT_MS);
    assert!(has(&fx, &Effect::Emit(BodyEvent::Listening { on: false })));
    assert_eq!(c.talk(), &Talk::Idle);
}

#[test]
fn wake_word_starts_a_listen() {
    let mut c = core_with_voice();
    let fx = c.handle(Input::Voice(VoiceEvent::Wake), 0);
    assert!(has(&fx, &Effect::CreateBody));
    assert!(matches!(c.talk(), Talk::Listening { manual: false, .. }));
}

#[test]
fn a_failed_send_says_so() {
    let mut c = core_with_voice();
    c.handle(Input::Hotkey(true), 0);
    ready(&mut c, 10);
    c.handle(Input::Hotkey(false), 50);
    c.handle(
        Input::Voice(VoiceEvent::Heard {
            text: "hello there".into(),
            is_final: true,
        }),
        100,
    );
    let fx = c.tick(100 + SEND_DELAY_MS);
    assert!(has(
        &fx,
        &Effect::Send {
            text: "hello there".into()
        }
    ));
    let fx = c.handle(Input::SendDone(Err("orca not reachable".into())), 2_500);
    assert_eq!(shows(&fx), vec!["The message did not reach the Home Chat."]);
}

#[test]
fn body_is_destroyed_two_minutes_after_the_last_popup() {
    let mut c = core_with_voice();
    c.handle(Input::Announce(ann(Source::Say, Mood::Done, "Hi.")), 0);
    ready(&mut c, 0);
    c.handle(Input::Body(BodyCmd::Hidden), 11_000);
    assert_eq!(c.next_wake(), Some(11_000 + BODY_IDLE_MS));
    let fx = c.tick(11_000 + BODY_IDLE_MS - 1);
    assert!(!has(&fx, &Effect::DestroyBody));
    let fx = c.tick(11_000 + BODY_IDLE_MS);
    assert!(has(&fx, &Effect::DestroyBody));
    assert!(!c.body_present());
    assert_eq!(c.next_wake(), None);
}

#[test]
fn a_new_popup_cancels_the_idle_timer() {
    let mut c = core_with_voice();
    c.handle(Input::Announce(ann(Source::Say, Mood::Done, "Hi.")), 0);
    ready(&mut c, 0);
    c.handle(Input::Body(BodyCmd::Hidden), 11_000);
    let fx = c.handle(
        Input::Announce(ann(Source::Say, Mood::Done, "Again.")),
        60_000,
    );
    assert_eq!(shows(&fx), vec!["Again."], "the existing body is reused");
    assert!(!has(&fx, &Effect::CreateBody));
    c.handle(Input::Body(BodyCmd::Hidden), 71_000);
    let fx = c.tick(11_000 + BODY_IDLE_MS);
    assert!(!has(&fx, &Effect::DestroyBody));
}

#[test]
fn a_body_that_never_hides_is_replaced() {
    let mut c = core_with_voice();
    c.handle(Input::Announce(ann(Source::Say, Mood::Done, "Hi.")), 0);
    ready(&mut c, 0);
    let fx = c.tick(HOLD + HIDDEN_GRACE_MS);
    assert!(has(&fx, &Effect::DestroyBody));
    assert_eq!(c.showing(), None);
    let fx = c.handle(
        Input::Announce(ann(Source::Say, Mood::Done, "Next.")),
        30_000,
    );
    assert!(has(&fx, &Effect::CreateBody));
}

#[test]
fn a_body_that_never_gets_ready_is_made_again_then_given_up() {
    let mut c = core_with_voice();
    c.handle(Input::Announce(ann(Source::Say, Mood::Done, "Hi.")), 0);
    let mut t = 0;
    for _ in 0..BODY_RETRIES {
        t += BODY_READY_TIMEOUT_MS;
        let fx = c.tick(t);
        assert!(has(&fx, &Effect::DestroyBody) && has(&fx, &Effect::CreateBody));
    }
    t += BODY_READY_TIMEOUT_MS;
    let fx = c.tick(t);
    assert!(has(&fx, &Effect::DestroyBody) && !has(&fx, &Effect::CreateBody));
    assert!(!c.body_present());
}

#[test]
fn a_body_that_vanishes_is_forgotten() {
    let mut c = core_with_voice();
    c.handle(Input::Announce(ann(Source::Say, Mood::Done, "Hi.")), 0);
    ready(&mut c, 0);
    c.handle(Input::Body(BodyCmd::Gone), 1_000);
    assert!(!c.body_present());
    assert_eq!(c.showing(), None);
}

#[test]
fn voice_service_restarts_three_times_in_five_minutes_then_warns() {
    let mut c = core_with_voice();
    let mut t = 0;
    for _ in 0..VOICE_RESTARTS {
        c.handle(Input::VoiceExited { crashed: true }, t);
        let fx = c.tick(t + VOICE_RESTART_DELAY_MS);
        assert!(has(&fx, &Effect::StartVoice));
        t += 10_000;
    }
    let fx = c.handle(Input::VoiceExited { crashed: true }, t);
    assert!(
        fx.iter()
            .any(|e| matches!(e, Effect::Status(st) if st.voice_failed))
    );
    let fx = c.tick(t + VOICE_RESTART_DELAY_MS);
    assert!(!has(&fx, &Effect::StartVoice));
    // Pause and resume is how the owner retries it.
    c.handle(Input::TogglePause, t + 5_000);
    let fx = c.handle(Input::TogglePause, t + 6_000);
    assert!(has(&fx, &Effect::StartVoice));
    assert!(
        fx.iter()
            .any(|e| matches!(e, Effect::Status(st) if !st.voice_failed))
    );
}

#[test]
fn restart_budget_slides() {
    let mut b = RestartBudget::default();
    assert!(b.allow(0) && b.allow(1) && b.allow(2));
    assert!(!b.allow(3));
    assert!(
        b.allow(VOICE_RESTART_WINDOW_MS),
        "the first restart has aged out"
    );
}

#[test]
fn a_requested_voice_stop_is_not_a_crash() {
    let mut c = core_with_voice();
    let fx = c.handle(Input::VoiceExited { crashed: false }, 0);
    assert!(fx.is_empty());
    assert_eq!(c.next_wake(), None);
}

#[test]
fn history_is_capped_and_shown_newest_first() {
    let mut c = core();
    c.handle(Input::Toggle(Toggle::Mute), 0);
    for i in 0..25 {
        c.handle(
            Input::Announce(ann(Source::Say, Mood::Done, &format!("n{i}"))),
            i,
        );
    }
    assert_eq!(c.history().count(), HISTORY_LEN);
    let fx = c.handle(Input::ShowHistory, 100);
    assert!(has(&fx, &Effect::CreateBody));
    let fx = ready(&mut c, 200);
    let Some(Effect::Emit(BodyEvent::History { items })) = fx.first() else {
        panic!("{fx:?}")
    };
    let texts: Vec<_> = items.iter().map(|a| a.text.as_str()).collect();
    assert_eq!(texts, vec!["n24", "n23", "n22", "n21", "n20"]);
}

#[test]
fn voice_glow_follows_the_service_only_while_the_body_exists() {
    let mut c = core_with_voice();
    let fx = c.handle(Input::Voice(VoiceEvent::Level { rms: 0.5 }), 0);
    assert!(fx.is_empty(), "no window is made for a level");
    c.handle(Input::Announce(ann(Source::Say, Mood::Done, "Hi.")), 0);
    ready(&mut c, 0);
    let fx = c.handle(Input::Voice(VoiceEvent::Level { rms: 0.5 }), 10);
    assert!(has(&fx, &Effect::Emit(BodyEvent::Level { rms: 0.5 })));
}

#[test]
fn wake_word_toggle_reaches_the_service() {
    let mut c = core_with_voice();
    let fx = c.handle(Input::Toggle(Toggle::WakeWord), 0);
    assert!(has(&fx, &Effect::Voice(VoiceCommand::Wake { on: false })));
}

#[test]
fn word_counting() {
    assert_eq!(word_count("hello there"), 2);
    assert_eq!(word_count(" - ok "), 1);
    assert_eq!(word_count(""), 0);
}

/// The demo file end to end: order of pop-ups, gaming, and the roundup.
#[test]
fn the_demo_inject_file_runs_in_order() {
    let lines =
        crate::inject::parse(include_str!("../../../../docs/contracts/demo.jsonl")).unwrap();
    let mut c = core_with_voice();
    let mut shown = Vec::new();
    let mut next = 0usize;
    let mut t = 0u64;
    let mut body_ready = false;
    // Step through time in 100 ms steps, playing the body's part: ready at once, hidden
    // after the hold.
    let mut hidden_at: Option<u64> = None;
    while t <= 120_000 {
        let mut fx = Vec::new();
        while next < lines.len() && lines[next].at_ms <= t {
            fx.extend(c.handle(crate::inject::to_input(lines[next].action.clone()), t));
            next += 1;
        }
        if hidden_at.is_some_and(|h| t >= h) {
            hidden_at = None;
            fx.extend(c.handle(Input::Body(BodyCmd::Hidden), t));
        }
        fx.extend(c.tick(t));
        for e in &fx {
            match e {
                Effect::CreateBody => body_ready = false,
                Effect::DestroyBody => body_ready = false,
                _ => {}
            }
        }
        if fx.contains(&Effect::CreateBody) || (!body_ready && c.body_present()) {
            fx.extend(c.handle(Input::Body(BodyCmd::Ready), t));
            body_ready = true;
        }
        for s in shows(&fx) {
            shown.push((t, s));
            hidden_at = Some(t + HOLD + 1_000);
        }
        t += 100;
    }
    let texts: Vec<_> = shown.iter().map(|(_, s)| s.as_str()).collect();
    assert_eq!(
        texts,
        vec![
            "The Machine Spirit is awake.",
            "Your decision is required: pick the voice sample.",
            "While you were in battle: 2 jobs finished, 1 failed.",
        ],
        "{shown:?}"
    );
    assert_eq!(shown[0].0, 1_000);
    assert_eq!(shown[1].0, 21_000, "rate limit");
    assert_eq!(
        shown[2].0,
        70_000 + ROUNDUP_GRACE_MS,
        "roundup after the game"
    );
}

fn status_of(fx: &[Effect]) -> Option<Status> {
    fx.iter().rev().find_map(|e| match e {
        Effect::Status(s) => Some(*s),
        _ => None,
    })
}

#[test]
fn pause_behaves_like_gaming_and_rounds_up_on_resume() {
    let mut c = core_with_voice();
    c.handle(
        Input::Announce(ann(Source::System, Mood::Info, "Awake.")),
        0,
    );
    ready(&mut c, 0);
    let fx = c.handle(Input::Pause(PauseKind::UntilResumed), 1_000);
    assert!(has(&fx, &Effect::DestroyBody));
    assert!(has(&fx, &Effect::KillVoice));
    assert!(has(&fx, &Effect::Watcher(WatcherCtl::Pause)));
    assert_eq!(status_of(&fx).unwrap().pause, PauseStatus::UntilResumed);
    assert!(c.away());
    for t in ["a", "b"] {
        let fx = c.handle(Input::Announce(ann(Source::Watcher, Mood::Done, t)), 2_000);
        assert!(fx.is_empty(), "nothing happens while paused");
    }
    assert!(
        c.handle(Input::Hotkey(true), 2_500).is_empty(),
        "no listening while paused"
    );
    let (a, _) = c.say(say("Queued."), 3_000);
    assert_eq!(a, SayAnswer::accepted(SayState::Paused));
    assert_eq!(
        c.next_wake(),
        None,
        "an open-ended pause has nothing to wake for"
    );

    let fx = c.handle(Input::TogglePause, 10_000);
    assert!(has(&fx, &Effect::StartVoice));
    assert!(has(&fx, &Effect::Watcher(WatcherCtl::Resume)));
    assert_eq!(status_of(&fx).unwrap().pause, PauseStatus::Off);
    c.tick(10_000 + ROUNDUP_GRACE_MS);
    let fx = ready(&mut c, 13_500);
    assert_eq!(
        shows(&fx),
        vec!["While you were in battle: 3 jobs finished."]
    );
}

#[test]
fn the_hour_pause_ends_by_itself() {
    let mut c = Core::new(HOLD, Toggles::default(), Timing::default(), 1_000_000);
    c.start(0);
    let fx = c.handle(Input::Pause(PauseKind::Hour), 5_000);
    assert_eq!(
        status_of(&fx).unwrap().pause,
        PauseStatus::Until {
            wall_ms: 1_000_000 + 5_000 + PAUSE_HOUR_MS
        }
    );
    assert_eq!(c.next_wake(), Some(5_000 + PAUSE_HOUR_MS));
    let fx = c.tick(5_000 + PAUSE_HOUR_MS);
    assert!(has(&fx, &Effect::StartVoice));
    assert_eq!(c.pause(), Pause::Off);
}

#[test]
fn picking_the_pause_that_is_on_resumes_and_the_other_switches() {
    let mut c = core_with_voice();
    c.handle(Input::Pause(PauseKind::Hour), 0);
    let fx = c.handle(Input::Pause(PauseKind::UntilResumed), 1);
    assert_eq!(c.pause(), Pause::UntilResumed);
    assert!(
        !has(&fx, &Effect::StartVoice),
        "still away: no voice service in between"
    );
    c.handle(Input::Pause(PauseKind::UntilResumed), 2);
    assert_eq!(c.pause(), Pause::Off);
    c.handle(Input::Pause(PauseKind::UntilResumed), 3);
    c.handle(Input::Resume, 4);
    assert_eq!(c.pause(), Pause::Off);
}

#[test]
fn pause_and_gaming_overlap() {
    let mut c = core_with_voice();
    c.handle(Input::Gaming(true), 0);
    let fx = c.handle(Input::Pause(PauseKind::UntilResumed), 1);
    assert!(!has(&fx, &Effect::KillVoice), "already away");
    let fx = c.handle(Input::Gaming(false), 2);
    assert!(
        !has(&fx, &Effect::StartVoice),
        "still paused after the game"
    );
    assert!(status_of(&fx).is_some_and(|s| !s.gaming));
    let fx = c.handle(Input::Resume, 3);
    assert!(has(&fx, &Effect::StartVoice));
}

#[test]
fn starting_paused_starts_nothing() {
    let mut c = core().with_pause(true);
    let fx = c.start(0);
    assert!(!has(&fx, &Effect::StartVoice));
    assert!(has(&fx, &Effect::Watcher(WatcherCtl::Pause)));
    assert_eq!(status_of(&fx).unwrap().pause, PauseStatus::UntilResumed);
}

// ---- the tray's "Say something" ----

fn say_core() -> Core {
    core_with_voice().with_say_lines(crate::say_something::Lines::parse(
        "One.\nTwo.\n[done] Three.\n",
    ))
}

#[test]
fn say_something_shows_and_speaks_one_line_like_a_say_line() {
    let mut c = say_core();
    let (a, fx) = c.say_something(0, 1_000);
    assert_eq!(a, SayAnswer::accepted(SayState::Shown));
    assert!(has(&fx, &Effect::CreateBody));
    assert_eq!(speaks(&fx), 1, "spoken");
    let fx = ready(&mut c, 1_500);
    assert_eq!(shows(&fx).len(), 1);
}

#[test]
fn say_something_never_repeats_the_previous_line() {
    let mut c = say_core();
    let mut prev = None;
    for i in 0..60u64 {
        // Each pop-up is dismissed and its gap passed before the next click.
        let now = i * 100_000;
        let (a, fx) = c.say_something(i.wrapping_mul(2_654_435_761), now);
        assert_eq!(a, SayAnswer::accepted(SayState::Shown), "click {i}");
        let fx2 = ready(&mut c, now + 10);
        let text = shows(&fx).into_iter().chain(shows(&fx2)).next().unwrap();
        assert_ne!(prev.as_deref(), Some(text.as_str()), "click {i}");
        prev = Some(text);
        c.tick(now + 90_000);
    }
}

#[test]
fn say_something_does_nothing_when_muted_or_paused() {
    let mut c = say_core();
    c.handle(Input::Toggle(Toggle::Mute), 0);
    let before = c.history().count();
    let (a, fx) = c.say_something(0, 1);
    assert_eq!(a, SayAnswer::accepted(SayState::Muted));
    assert!(fx.is_empty(), "no pop-up, no sound, no history");
    assert_eq!(c.history().count(), before);
    c.handle(Input::Toggle(Toggle::Mute), 2);

    c.handle(Input::Pause(PauseKind::UntilResumed), 3);
    let (a, fx) = c.say_something(0, 4);
    assert_eq!(a, SayAnswer::accepted(SayState::Paused));
    assert!(fx.is_empty());
    // Nothing waits for the roundup on resume.
    let fx = c.handle(Input::Resume, 5);
    assert!(shows(&fx).is_empty() && speaks(&fx) == 0);
    let fx = c.tick(60_000);
    assert!(shows(&fx).is_empty() && speaks(&fx) == 0);
    assert_eq!(c.history().count(), before);
}

#[test]
fn say_something_in_text_only_shows_without_sound() {
    let mut c = say_core();
    c.handle(Input::Toggle(Toggle::TextOnly), 0);
    let (a, fx) = c.say_something(1, 1_000);
    assert_eq!(a, SayAnswer::accepted(SayState::Shown));
    assert!(has(&fx, &Effect::CreateBody));
    assert_eq!(speaks(&fx), 0, "text only is silent");
    assert_eq!(shows(&ready(&mut c, 1_100)).len(), 1);
}

#[test]
fn say_something_while_gaming_goes_the_say_line_way() {
    let mut c = say_core();
    c.handle(Input::Gaming(true), 0);
    let (a, fx) = c.say_something(0, 1);
    assert_eq!(a, SayAnswer::accepted(SayState::QueuedGaming));
    assert!(!has(&fx, &Effect::CreateBody), "nothing shows while gaming");
    // Like a say line, a click while another line shows queues behind it.
    let mut c = say_core();
    c.say(say("Busy."), 0);
    let (a, _) = c.say_something(0, 1);
    assert_eq!(a, SayAnswer::accepted(SayState::QueuedBusy));
}
