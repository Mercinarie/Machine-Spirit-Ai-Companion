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
    assert!(has(&fx, &Effect::Plugins(PluginCtl::Pause)));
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
    assert!(has(&fx, &Effect::Plugins(PluginCtl::Resume)));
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
        !fx.iter().any(|e| matches!(e, Effect::Forward { .. })),
        "waits 2 s for Dismiss"
    );
    assert_eq!(c.next_wake(), Some(5_500));
    let fx = c.tick(5_500);
    assert!(has(
        &fx,
        &Effect::Forward {
            text: "check the build".into(),
            origin: Origin::Voice
        }
    ));
    assert_eq!(c.talk(), &Talk::Forwarding);
    let fx = c.handle(Input::ForwardDone(Ok(())), 6_000);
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
        assert!(!fx.iter().any(|e| matches!(e, Effect::Forward { .. })));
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
            !fx.iter().any(|e| matches!(e, Effect::Forward { .. })),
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
        &Effect::Forward {
            text: "hello there".into(),
            origin: Origin::Voice
        }
    ));
    // The plug-in words the line; the core shows it as it is.
    let fx = c.handle(
        Input::ForwardDone(Err("The message did not reach the Home Chat.".into())),
        2_500,
    );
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
    assert!(has(&fx, &Effect::Plugins(PluginCtl::Pause)));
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
    assert!(has(&fx, &Effect::Plugins(PluginCtl::Resume)));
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
    assert!(has(&fx, &Effect::Plugins(PluginCtl::Pause)));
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

fn spoken(fx: &[Effect]) -> Vec<String> {
    fx.iter()
        .filter_map(|e| match e {
            Effect::Voice(VoiceCommand::Speak { text, .. }) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn heard_on_slate(fx: &[Effect]) -> Vec<String> {
    fx.iter()
        .filter_map(|e| match e {
            Effect::Emit(BodyEvent::Heard { text, .. }) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_voice_gets_the_pronounced_line_and_the_slate_the_written_one() {
    let mut c = core_with_voice();
    let (_, mut fx) = c.say(say("The GPU is at 85% after 3 PRs."), 0);
    assert_eq!(
        spoken(&fx),
        vec!["The G P U is at eighty-five percent after three P R's."]
    );
    fx.extend(ready(&mut c, 10));
    assert_eq!(shows(&fx), vec!["The GPU is at 85% after 3 PRs."]);
}

#[test]
fn the_owners_pronunciation_list_is_used() {
    let p = crate::speech::Pronounce::parse("[words]\nOrca = \"killer whale\"\n").unwrap();
    let mut c = core_with_voice().with_pronounce(p);
    let (_, fx) = c.say(say("Orca is back."), 0);
    assert_eq!(spoken(&fx), vec!["killer whale is back."]);
}

#[test]
fn secrets_are_never_shown_spoken_or_kept() {
    let mut c = core_with_voice();
    let mut req = say("The key sk-proj-4fG7hJ2kL9mN3pQ8rS1tV6wX0yZ is in the log.");
    req.detail = Some("Found password=hunter2 in config".into());
    let (_, mut fx) = c.say(req, 0);
    assert_eq!(spoken(&fx), vec!["The key a key is in the log."]);
    fx.extend(ready(&mut c, 10));
    let shown = fx
        .iter()
        .find_map(|e| match e {
            Effect::Emit(BodyEvent::Show { announcement, .. }) => Some(announcement.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(shown.text, "The key a key is in the log.");
    assert_eq!(shown.detail.as_deref(), Some("Found a password in config"));
    let kept = c.history().last().unwrap();
    assert_eq!(kept.text, "The key a key is in the log.");

    // History restored from an older state.json is cleaned too.
    let mut c = core();
    c.restore_history(vec![ann(
        Source::Say,
        Mood::Info,
        "Token ghp_aB3dE5fG7hJ9kL1mN3pQ5rS7tV9wX1yZ3aB5 here",
    )]);
    assert_eq!(c.history().last().unwrap().text, "Token a key here");
}

#[test]
fn the_wake_name_is_cut_before_the_slate_and_orca() {
    let mut c = core_with_voice();
    c.handle(Input::Voice(VoiceEvent::Wake), 0);
    ready(&mut c, 10);
    let fx = c.handle(
        Input::Voice(VoiceEvent::Heard {
            text: "Machine spear it, check".into(),
            is_final: false,
        }),
        500,
    );
    assert_eq!(heard_on_slate(&fx), vec!["Check"]);
    let fx = c.handle(
        Input::Voice(VoiceEvent::Heard {
            text: "Machine spear it, check the build.".into(),
            is_final: true,
        }),
        1_000,
    );
    assert_eq!(heard_on_slate(&fx), vec!["Check the build."]);
    let fx = c.tick(1_000 + SEND_DELAY_MS);
    assert!(has(
        &fx,
        &Effect::Forward {
            text: "Check the build.".into(),
            origin: Origin::Voice
        }
    ));
}

#[test]
fn only_the_wake_name_is_an_empty_turn() {
    for heard in ["Hey Machine Spirit.", "Machine spirits, um"] {
        let mut c = core_with_voice();
        c.handle(Input::Hotkey(true), 0);
        ready(&mut c, 10);
        c.handle(Input::Hotkey(false), 1_000);
        let fx = c.handle(
            Input::Voice(VoiceEvent::Heard {
                text: heard.into(),
                is_final: true,
            }),
            1_500,
        );
        assert!(heard_on_slate(&fx).is_empty(), "{heard:?}");
        let fx = c.tick(10_000);
        assert!(
            !fx.iter().any(|e| matches!(e, Effect::Forward { .. })),
            "{heard:?} was sent"
        );
        assert_eq!(c.talk(), &Talk::Idle);
    }
}

#[test]
fn the_name_mid_sentence_is_sent_as_said() {
    let mut c = core_with_voice();
    c.handle(Input::Voice(VoiceEvent::Wake), 0);
    c.handle(
        Input::Voice(VoiceEvent::Heard {
            text: "tell the Machine Spirit to wait".into(),
            is_final: true,
        }),
        1_000,
    );
    let fx = c.tick(1_000 + SEND_DELAY_MS);
    assert!(has(
        &fx,
        &Effect::Forward {
            text: "tell the Machine Spirit to wait".into(),
            origin: Origin::Voice
        }
    ));
}

#[test]
fn a_taken_talk_key_is_said_once_a_moment_after_start() {
    let mut c = core_with_voice();
    let hk = Input::TalkKeyTaken {
        hotkey: "Ctrl+Alt+M".into(),
    };
    let fx = c.handle(hk.clone(), 0);
    assert!(shows(&fx).is_empty() && !has(&fx, &Effect::CreateBody));
    assert_eq!(c.next_wake(), Some(TALK_KEY_WARN_DELAY_MS));
    let mut fx = c.tick(TALK_KEY_WARN_DELAY_MS);
    assert!(has(&fx, &Effect::CreateBody));
    fx.extend(ready(&mut c, TALK_KEY_WARN_DELAY_MS + 10));
    let shown = fx
        .iter()
        .find_map(|e| match e {
            Effect::Emit(BodyEvent::Show { announcement, .. }) => Some(announcement.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(shown.text, TALK_KEY_TAKEN);
    assert_eq!(shown.mood, Mood::NeedsYou);
    assert!(shown.validate().is_ok());
    let detail = shown.detail.unwrap();
    assert!(
        detail.contains("Ctrl+Alt+M") && detail.contains("F9"),
        "{detail}"
    );
    // Once per start.
    c.handle(Input::Body(BodyCmd::Hidden), 20_000);
    c.handle(hk, 30_000);
    assert!(shows(&c.tick(60_000)).is_empty());
    assert_eq!(c.queued(), 0);
}

#[test]
fn a_taken_talk_key_waits_for_the_roundup_while_gaming() {
    let mut c = core_with_voice();
    c.handle(Input::Gaming(true), 0);
    c.handle(
        Input::TalkKeyTaken {
            hotkey: "F9".into(),
        },
        100,
    );
    let fx = c.tick(TALK_KEY_WARN_DELAY_MS + 100);
    assert!(!has(&fx, &Effect::CreateBody), "nothing shows while gaming");
    assert_eq!(c.queued(), 1);
    c.handle(Input::Gaming(false), 60_000);
    c.tick(60_000 + ROUNDUP_GRACE_MS);
    let fx = ready(&mut c, 64_000);
    assert_eq!(shows(&fx), vec![TALK_KEY_TAKEN]);
}

// ---- the brain (standalone plan, milestone 1) ----

fn brain_core() -> Core {
    let mut c = core().with_brain(true);
    c.start(0);
    c.handle(
        Input::Voice(VoiceEvent::Ready {
            info: serde_json::Map::new(),
        }),
        0,
    );
    c
}

/// Hold the talk key, say `text`, let go; returns the effects of the final `heard`, with
/// the body ready.
fn say_to_him(c: &mut Core, text: &str, now: u64) -> Vec<Effect> {
    c.handle(Input::Hotkey(true), now);
    ready(c, now + 10);
    c.handle(Input::Hotkey(false), now + 1_000);
    c.handle(
        Input::Voice(VoiceEvent::Heard {
            text: text.into(),
            is_final: true,
        }),
        now + 1_500,
    )
}

fn reply(c: &mut Core, turn: u64, r: Reply, now: u64) -> Vec<Effect> {
    c.handle(Input::Reply { turn, reply: r }, now)
}

fn slate_reply(fx: &[Effect]) -> Vec<String> {
    fx.iter()
        .filter_map(|e| match e {
            Effect::Emit(BodyEvent::ReplyDelta { text, .. }) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn heard_text_goes_to_the_brain_at_once() {
    let mut c = brain_core();
    let fx = say_to_him(&mut c, "what is seventeen times three", 0);
    assert!(has(
        &fx,
        &Effect::Ask {
            turn: 1,
            text: "what is seventeen times three".into(),
            origin: Origin::Voice
        }
    ));
    assert!(has(
        &fx,
        &Effect::Emit(BodyEvent::ReplyStart {
            id: "reply-1".into()
        })
    ));
    assert_eq!(c.talk(), &Talk::Asking { turn: 1 });
    // No 2-second wait and no send to Orca.
    let fx = c.tick(1_500 + SEND_DELAY_MS);
    assert!(!fx.iter().any(|e| matches!(e, Effect::Forward { .. })));
}

#[test]
fn the_answer_streams_to_the_slate_and_to_the_voice_a_sentence_at_a_time() {
    let mut c = brain_core();
    say_to_him(&mut c, "what is seventeen times three", 0);
    let fx = reply(
        &mut c,
        1,
        Reply::Delta("Seventeen times three is f".into()),
        2_000,
    );
    assert_eq!(slate_reply(&fx), ["Seventeen times three is"]);
    assert_eq!(speaks(&fx), 0);
    let fx = reply(&mut c, 1, Reply::Delta("ifty-one. The".into()), 2_100);
    assert_eq!(slate_reply(&fx), ["Seventeen times three is fifty-one."]);
    assert_eq!(spoken(&fx), ["Seventeen times three is fifty-one."]);
    let fx = reply(
        &mut c,
        1,
        Reply::Delta(" Omnissiah approves.".into()),
        2_200,
    );
    assert_eq!(speaks(&fx), 0, "the last sentence waits for the end");
    let fx = reply(&mut c, 1, Reply::Done, 2_300);
    assert_eq!(
        slate_reply(&fx),
        ["Seventeen times three is fifty-one. The Omnissiah approves."]
    );
    assert_eq!(spoken(&fx), ["The Omnissiah approves."]);
    assert!(has(
        &fx,
        &Effect::Emit(BodyEvent::ReplyEnd {
            id: "reply-1".into()
        })
    ));
    assert_eq!(c.talk(), &Talk::Idle);
    // Held while spoken, then hidden a hold after the voice ends.
    c.handle(
        Input::Voice(VoiceEvent::SpeakStart {
            id: "reply-1-2".into(),
        }),
        2_400,
    );
    assert!(c.tick(2_300 + HOLD).is_empty(), "still speaking");
    c.handle(
        Input::Voice(VoiceEvent::SpeakEnd {
            id: "reply-1-2".into(),
        }),
        5_000,
    );
    let fx = c.tick(5_000 + HOLD);
    assert!(has(&fx, &Effect::Emit(BodyEvent::Hide)));
}

#[test]
fn text_only_and_mute_answer_without_sound() {
    for t in [Toggle::TextOnly, Toggle::Mute] {
        let mut c = brain_core();
        c.handle(Input::Toggle(t), 0);
        say_to_him(&mut c, "what is seventeen times three", 0);
        let fx = reply(
            &mut c,
            1,
            Reply::Delta("Seventeen times three is fifty-one. Yes".into()),
            2_000,
        );
        assert_eq!(speaks(&fx), 0);
        assert_eq!(slate_reply(&fx), ["Seventeen times three is fifty-one."]);
        let fx = reply(&mut c, 1, Reply::Done, 2_100);
        assert_eq!(speaks(&fx), 0);
    }
}

#[test]
fn talking_over_him_stops_the_answer_and_listens() {
    let mut c = brain_core();
    say_to_him(&mut c, "tell me a long story", 0);
    let fx = reply(
        &mut c,
        1,
        Reply::Delta("Once upon a time in the forge. There".into()),
        2_000,
    );
    assert_eq!(speaks(&fx), 1);
    let fx = c.handle(Input::Hotkey(true), 2_500);
    assert!(has(&fx, &Effect::CancelAsk { turn: 1 }));
    assert!(
        has(&fx, &Effect::Voice(VoiceCommand::Stop)),
        "queued sentences are cut"
    );
    assert!(has(
        &fx,
        &Effect::Voice(VoiceCommand::ListenStart {
            end: ListenEnd::Manual
        })
    ));
    // What was still on its way is dropped.
    let fx = reply(&mut c, 1, Reply::Delta(" was a servitor.".into()), 2_600);
    assert!(fx.is_empty());
    let fx = reply(&mut c, 1, Reply::Done, 2_700);
    assert!(fx.is_empty());
    // The wake word does the same.
    let mut c = brain_core();
    say_to_him(&mut c, "tell me a long story", 0);
    let fx = c.handle(Input::Voice(VoiceEvent::Wake), 2_000);
    assert!(has(&fx, &Effect::CancelAsk { turn: 1 }));
    assert!(matches!(c.talk(), Talk::Listening { .. }));
}

#[test]
fn dismiss_stops_the_answer() {
    let mut c = brain_core();
    say_to_him(&mut c, "tell me a long story", 0);
    reply(
        &mut c,
        1,
        Reply::Delta("Once upon a time in the forge. There".into()),
        2_000,
    );
    let fx = c.handle(Input::Body(BodyCmd::Dismiss("reply-1".into())), 2_500);
    assert!(has(&fx, &Effect::CancelAsk { turn: 1 }));
    assert!(has(&fx, &Effect::Voice(VoiceCommand::Stop)));
    assert!(has(&fx, &Effect::Emit(BodyEvent::Hide)));
    assert_eq!(c.talk(), &Talk::Idle);
}

#[test]
fn a_game_mid_answer_stops_it_and_he_vanishes() {
    let mut c = brain_core();
    say_to_him(&mut c, "tell me a long story", 0);
    reply(&mut c, 1, Reply::Delta("Once upon a time".into()), 2_000);
    let fx = c.handle(Input::Gaming(true), 2_500);
    assert!(has(&fx, &Effect::CancelAsk { turn: 1 }));
    assert!(has(&fx, &Effect::DestroyBody));
    assert!(has(&fx, &Effect::KillVoice));
    assert_eq!(c.talk(), &Talk::Idle);
    assert!(reply(&mut c, 1, Reply::Done, 2_600).is_empty());
}

#[test]
fn a_failed_turn_says_why_in_one_line() {
    let mut c = brain_core();
    say_to_him(&mut c, "what is seventeen times three", 0);
    let fx = reply(
        &mut c,
        1,
        Reply::Failed("My link to Claude is spent until 17:00.".into()),
        2_000,
    );
    assert_eq!(shows(&fx), ["My link to Claude is spent until 17:00."]);
    assert_eq!(speaks(&fx), 1);
    assert!(has(
        &fx,
        &Effect::Emit(BodyEvent::ReplyEnd {
            id: "reply-1".into()
        })
    ));
    assert_eq!(c.talk(), &Talk::Idle);
    // Cut off mid-answer: what was said stays, with a short note, and no second voice.
    let mut c = brain_core();
    say_to_him(&mut c, "what is seventeen times three", 0);
    reply(
        &mut c,
        1,
        Reply::Delta("Seventeen times three is ".into()),
        2_000,
    );
    let fx = reply(
        &mut c,
        1,
        Reply::Failed("My link to Claude broke off.".into()),
        2_100,
    );
    assert!(shows(&fx).is_empty());
    assert_eq!(speaks(&fx), 0);
    let s = slate_reply(&fx);
    assert!(
        s[0].starts_with("Seventeen times three is") && s[0].contains("broke off"),
        "{s:?}"
    );
}

#[test]
fn tell_orca_forwards_the_rest_to_the_home_chat() {
    let mut c = brain_core();
    say_to_him(&mut c, "Tell Orca, that the build is green", 0);
    assert!(
        matches!(c.talk(), Talk::Pending { .. }),
        "the 2-second cancel window stays"
    );
    let fx = c.tick(1_500 + SEND_DELAY_MS);
    assert!(has(
        &fx,
        &Effect::Forward {
            text: "the build is green".into(),
            origin: Origin::Voice
        }
    ));
    assert!(!fx.iter().any(|e| matches!(e, Effect::Ask { .. })));
}

#[test]
fn tell_orca_is_recognised_only_at_the_start() {
    assert_eq!(
        tell_orca("tell Orca start the bake").as_deref(),
        Some("start the bake")
    );
    assert_eq!(
        tell_orca("  Tell orca: run the tests").as_deref(),
        Some("run the tests")
    );
    assert_eq!(tell_orca("tell orca").as_deref(), Some(""));
    assert_eq!(tell_orca("tell orcas are whales"), None);
    assert_eq!(tell_orca("please tell Orca hello"), None);
    assert_eq!(tell_orca("what is seventeen times three"), None);
}

#[test]
fn typed_text_is_forwarded_with_slash_orca_or_tell_orca_and_marked_typed() {
    for (typed, rest) in [
        ("/orca run the tests", "run the tests"),
        ("  /orca   start the bake ", "start the bake"),
        ("tell Orca the build is green", "the build is green"),
    ] {
        let mut c = brain_core();
        c.handle(
            Input::Ask {
                text: typed.into(),
                origin: Origin::Typed,
            },
            0,
        );
        assert!(
            matches!(
                c.talk(),
                Talk::Pending {
                    origin: Origin::Typed,
                    ..
                }
            ),
            "{typed:?}: the cancel window holds typed forwards too"
        );
        let fx = c.tick(SEND_DELAY_MS);
        assert!(
            has(
                &fx,
                &Effect::Forward {
                    text: rest.into(),
                    origin: Origin::Typed
                }
            ),
            "{typed:?}: {fx:?}"
        );
    }
}

#[test]
fn slash_orca_is_only_for_typed_text_and_only_as_a_word() {
    assert_eq!(
        addressed_to_orca("/orca hello", Origin::Typed).as_deref(),
        Some("hello")
    );
    assert_eq!(
        addressed_to_orca("/orca", Origin::Typed).as_deref(),
        Some("")
    );
    assert_eq!(addressed_to_orca("/orcas hello", Origin::Typed), None);
    assert_eq!(addressed_to_orca("/orca hello", Origin::Voice), None);
    assert_eq!(
        addressed_to_orca("tell orca hello", Origin::Voice).as_deref(),
        Some("hello")
    );
    // Anything else typed goes to the brain, marked typed (the time itself
    // is answered by the rules, milestone 4).
    let mut c = brain_core();
    let fx = c.handle(
        Input::Ask {
            text: "what is the capital of France".into(),
            origin: Origin::Typed,
        },
        0,
    );
    assert!(
        fx.iter().any(|e| matches!(
            e,
            Effect::Ask {
                origin: Origin::Typed,
                ..
            }
        )),
        "{fx:?}"
    );
}

#[test]
fn a_forward_the_plug_in_refused_shows_its_line() {
    let mut c = brain_core();
    say_to_him(&mut c, "tell Orca start the bake", 0);
    c.tick(1_500 + SEND_DELAY_MS);
    assert_eq!(c.talk(), &Talk::Forwarding);
    let fx = c.handle(
        Input::ForwardDone(Err(
            "Orca is not running, so that did not reach the Home Chat.".into(),
        )),
        3_600,
    );
    assert_eq!(c.talk(), &Talk::Idle);
    assert_eq!(
        shows(&fx),
        vec!["Orca is not running, so that did not reach the Home Chat."]
    );
}

#[test]
fn with_the_brain_off_everything_goes_to_orca_as_before() {
    let mut c = core_with_voice();
    say_to_him(&mut c, "what is seventeen times three", 0);
    let fx = c.tick(1_500 + SEND_DELAY_MS);
    assert!(has(
        &fx,
        &Effect::Forward {
            text: "what is seventeen times three".into(),
            origin: Origin::Voice
        }
    ));
}

#[test]
fn a_typed_question_takes_the_same_route() {
    let mut c = brain_core();
    let fx = c.handle(
        Input::Ask {
            text: "what is seventeen times three".into(),
            origin: Origin::Voice,
        },
        0,
    );
    assert!(has(&fx, &Effect::CreateBody));
    assert!(has(
        &fx,
        &Effect::Ask {
            turn: 1,
            text: "what is seventeen times three".into(),
            origin: Origin::Voice
        }
    ));
    let fx = ready(&mut c, 100);
    assert_eq!(heard_on_slate(&fx), ["what is seventeen times three"]);
    assert!(has(
        &fx,
        &Effect::Emit(BodyEvent::ReplyStart {
            id: "reply-1".into()
        })
    ));
    // A second question replaces the first.
    let fx = c.handle(
        Input::Ask {
            text: "never mind that".into(),
            origin: Origin::Typed,
        },
        200,
    );
    assert!(has(&fx, &Effect::CancelAsk { turn: 1 }));
    assert_eq!(c.talk(), &Talk::Asking { turn: 2 });
    // Nothing while away.
    c.handle(Input::Gaming(true), 300);
    let fx = c.handle(
        Input::Ask {
            text: "are you there".into(),
            origin: Origin::Typed,
        },
        400,
    );
    assert!(!fx.iter().any(|e| matches!(e, Effect::Ask { .. })));
}

#[test]
fn updates_wait_while_he_answers() {
    let mut c = brain_core();
    say_to_him(&mut c, "what is seventeen times three", 0);
    let fx = c.handle(
        Input::Announce(ann(Source::Say, Mood::Done, "Build done.")),
        2_000,
    );
    assert!(shows(&fx).is_empty());
    reply(&mut c, 1, Reply::Delta("Fifty-one.".into()), 2_100);
    let fx = reply(&mut c, 1, Reply::Done, 2_200);
    assert!(shows(&fx).is_empty(), "the answer is still on the slate");
    // When the answer's hold ends it makes way for the update.
    let fx = c.tick(2_200 + HOLD);
    assert!(has(&fx, &Effect::Emit(BodyEvent::Hide)));
    assert_eq!(shows(&fx), ["Build done."]);
}

#[test]
fn secrets_in_an_answer_are_neither_shown_nor_spoken() {
    let mut c = brain_core();
    say_to_him(&mut c, "what was that key again", 0);
    let fx = reply(
        &mut c,
        1,
        Reply::Delta("Your key is sk-ant-api03-abcdefghijklmnopqrstuvwx. Keep it safe.".into()),
        2_000,
    );
    let shown = slate_reply(&fx).concat();
    let said = spoken(&fx).concat();
    assert!(
        !shown.contains("sk-ant") && shown.contains("a key"),
        "{shown}"
    );
    assert!(!said.contains("sk-ant") && said.contains("a key"), "{said}");
}

#[test]
fn a_long_first_sentence_still_being_spoken_keeps_the_slate_up() {
    let mut c = brain_core();
    say_to_him(&mut c, "describe the forge", 0);
    reply(
        &mut c,
        1,
        Reply::Delta("The forge is a long and holy place of work. Then".into()),
        2_000,
    );
    // The voice starts before the answer has finished arriving.
    c.handle(
        Input::Voice(VoiceEvent::SpeakStart {
            id: "reply-1-1".into(),
        }),
        2_200,
    );
    reply(&mut c, 1, Reply::Done, 2_500);
    assert_eq!(
        c.next_wake().filter(|t| *t <= 2_500 + HOLD),
        None,
        "no hide while speaking"
    );
    assert!(!has(&c.tick(2_500 + HOLD), &Effect::Emit(BodyEvent::Hide)));
    c.handle(
        Input::Voice(VoiceEvent::SpeakEnd {
            id: "reply-1-1".into(),
        }),
        20_000,
    );
    assert!(has(&c.tick(20_000 + HOLD), &Effect::Emit(BodyEvent::Hide)));
    // And if the voice service dies mid-sentence the slate still goes.
    let mut c = brain_core();
    say_to_him(&mut c, "describe the forge", 0);
    reply(
        &mut c,
        1,
        Reply::Delta("The forge is a long and holy place of work. Then".into()),
        2_000,
    );
    c.handle(
        Input::Voice(VoiceEvent::SpeakStart {
            id: "reply-1-1".into(),
        }),
        2_200,
    );
    reply(&mut c, 1, Reply::Done, 2_500);
    c.handle(Input::VoiceExited { crashed: true }, 3_000);
    assert!(has(&c.tick(3_000 + HOLD), &Effect::Emit(BodyEvent::Hide)));
}

// ---- the chat panel (standalone plan, milestone 3) ----

fn to_panel(fx: &[Effect]) -> Vec<&BodyEvent> {
    fx.iter()
        .filter_map(|e| match e {
            Effect::ToPanel(ev) => Some(ev),
            _ => None,
        })
        .collect()
}

fn typed(c: &mut Core, text: &str, now: u64) -> Vec<Effect> {
    c.handle(
        Input::Ask {
            text: text.into(),
            origin: Origin::Typed,
        },
        now,
    )
}

#[test]
fn the_panel_opens_from_the_tray_the_key_and_the_character() {
    let mut c = brain_core();
    assert!(!c.panel_open());
    let fx = c.handle(Input::Panel(PanelIn::Open), 0);
    assert_eq!(fx, vec![Effect::OpenPanel]);
    assert!(c.panel_open());
    // Open again brings it forward (the shell focuses the window that is there).
    assert_eq!(
        c.handle(Input::Panel(PanelIn::Open), 10),
        vec![Effect::OpenPanel]
    );
    // The chat key toggles.
    assert_eq!(
        c.handle(Input::Panel(PanelIn::Toggle), 20),
        vec![Effect::ClosePanel]
    );
    assert!(!c.panel_open());
    assert_eq!(
        c.handle(Input::Panel(PanelIn::Toggle), 30),
        vec![Effect::OpenPanel]
    );
    // The owner closed it (Esc, the window's close): nothing more to do.
    assert!(c.handle(Input::Panel(PanelIn::Closed), 40).is_empty());
    assert!(!c.panel_open());
    // A click on the character opens it (it shows the last updates too).
    let fx = c.handle(Input::Body(BodyCmd::OpenHistory), 50);
    assert!(has(&fx, &Effect::OpenPanel));
    assert!(!fx.iter().any(|e| matches!(e, Effect::CreateBody)));
}

#[test]
fn the_panel_never_opens_while_away_and_goes_with_the_body() {
    let mut c = brain_core();
    c.handle(Input::Panel(PanelIn::Open), 0);
    let fx = c.handle(Input::Gaming(true), 100);
    assert!(has(&fx, &Effect::ClosePanel));
    assert!(!c.panel_open());
    assert!(c.handle(Input::Panel(PanelIn::Open), 200).is_empty());
    assert!(c.handle(Input::Panel(PanelIn::Toggle), 300).is_empty());
    c.handle(Input::Gaming(false), 400);
    c.handle(Input::Pause(PauseKind::UntilResumed), 500);
    assert!(c.handle(Input::Panel(PanelIn::Open), 600).is_empty());
    c.handle(Input::Resume, 700);
    assert_eq!(
        c.handle(Input::Panel(PanelIn::Open), 800),
        vec![Effect::OpenPanel]
    );
    let fx = c.handle(Input::Pause(PauseKind::Hour), 900);
    assert!(has(&fx, &Effect::ClosePanel));
}

#[test]
fn a_typed_question_streams_into_the_panel_at_once() {
    let mut c = brain_core();
    c.handle(Input::Panel(PanelIn::Open), 0);
    let fx = typed(&mut c, "what is seventeen times three", 100);
    // The body is still being made, but the panel has the question and the start now.
    assert!(has(&fx, &Effect::CreateBody));
    assert_eq!(
        to_panel(&fx),
        [
            &BodyEvent::Heard {
                text: "what is seventeen times three".into(),
                is_final: true
            },
            &BodyEvent::ReplyStart {
                id: "reply-1".into()
            }
        ]
    );
    let fx = reply(&mut c, 1, Reply::Delta("Fifty-one, ".into()), 900);
    assert_eq!(
        to_panel(&fx),
        [&BodyEvent::ReplyDelta {
            id: "reply-1".into(),
            text: "Fifty-one,".into()
        }]
    );
    let fx = ready(&mut c, 1_000);
    assert!(
        to_panel(&fx).is_empty(),
        "the body's queued events are not sent to the panel twice"
    );
    let fx = reply(&mut c, 1, Reply::Done, 1_100);
    assert!(to_panel(&fx).contains(&&BodyEvent::ReplyEnd {
        id: "reply-1".into()
    }));
    // Hide, levels and speech marks are the body's alone.
    let fx = c.tick(1_100 + HOLD);
    assert!(has(&fx, &Effect::Emit(BodyEvent::Hide)));
    assert!(to_panel(&fx).is_empty());
}

#[test]
fn nothing_goes_to_a_closed_panel() {
    let mut c = brain_core();
    let fx = typed(&mut c, "what is seventeen times three", 100);
    assert!(to_panel(&fx).is_empty());
    let fx = c.handle(
        Input::Announce(ann(Source::Say, Mood::Done, "Build passed.")),
        200,
    );
    assert!(to_panel(&fx).is_empty());
}

#[test]
fn announcements_and_heard_words_show_in_the_panel() {
    let mut c = brain_core();
    c.handle(Input::Panel(PanelIn::Open), 0);
    c.handle(
        Input::Announce(ann(Source::Say, Mood::Done, "Build passed.")),
        100,
    );
    let fx = ready(&mut c, 200);
    // Shown on the body only once it is ready; the panel got it when it was shown.
    assert_eq!(shows(&fx), vec!["Build passed."]);
    let fx = c.handle(Input::Body(BodyCmd::Hidden), 15_000);
    assert!(to_panel(&fx).is_empty());
    let fx = c.handle(
        Input::Announce(ann(Source::Say, Mood::Info, "Second.")),
        30_000,
    );
    assert_eq!(to_panel(&fx).len(), 1);
    c.handle(Input::Body(BodyCmd::Hidden), 45_000);
    // Partial words stay on the slate; the final ones reach the panel.
    c.handle(Input::Hotkey(true), 50_000);
    let fx = c.handle(
        Input::Voice(VoiceEvent::Heard {
            text: "what is".into(),
            is_final: false,
        }),
        50_500,
    );
    assert!(to_panel(&fx).is_empty());
    c.handle(Input::Hotkey(false), 51_000);
    let fx = c.handle(
        Input::Voice(VoiceEvent::Heard {
            text: "what is the time".into(),
            is_final: true,
        }),
        51_500,
    );
    assert!(to_panel(&fx).contains(&&BodyEvent::Heard {
        text: "what is the time".into(),
        is_final: true
    }));
}

#[test]
fn typed_answers_are_silent_unless_speak_replies_is_on() {
    let mut c = brain_core();
    c.handle(Input::Panel(PanelIn::Open), 0);
    typed(&mut c, "what is seventeen times three", 100);
    ready(&mut c, 200);
    let fx = reply(&mut c, 1, Reply::Delta("Fifty-one. It is. ".into()), 300);
    assert_eq!(speaks(&fx), 0, "typed: text only by default");
    reply(&mut c, 1, Reply::Done, 400);
    // A spoken question is still answered aloud.
    let fx = say_to_him(&mut c, "and times four", 1_000);
    assert!(has(
        &fx,
        &Effect::Ask {
            turn: 2,
            text: "and times four".into(),
            origin: Origin::Voice
        }
    ));
    let fx = reply(&mut c, 2, Reply::Delta("Sixty-eight. Yes. ".into()), 3_000);
    assert_eq!(speaks(&fx), 1);
    reply(&mut c, 2, Reply::Done, 3_100);
    // Speak replies on: typed answers are spoken too.
    c.handle(Input::Panel(PanelIn::SpeakReplies(true)), 4_000);
    typed(&mut c, "and times five", 4_100);
    let fx = reply(&mut c, 3, Reply::Delta("Eighty-five. Yes. ".into()), 4_200);
    assert_eq!(speaks(&fx), 1);
    // Turned off mid-answer: he stops.
    let fx = c.handle(Input::Panel(PanelIn::SpeakReplies(false)), 4_300);
    assert!(has(&fx, &Effect::Voice(VoiceCommand::Stop)));
    let fx = reply(&mut c, 3, Reply::Delta("More. ".into()), 4_400);
    assert_eq!(speaks(&fx), 0);
    // The setting at start.
    let c = brain_core().with_speak_typed(true);
    assert!(c.speak_typed);
}

#[test]
fn an_unused_panel_closes_by_itself() {
    let mut c = brain_core();
    c.handle(Input::Panel(PanelIn::Open), 0);
    c.handle(Input::Panel(PanelIn::Focus(true)), 100);
    assert_eq!(c.next_wake(), None, "never while it has the keyboard");
    c.handle(Input::Panel(PanelIn::Focus(false)), 1_000);
    assert_eq!(c.next_wake(), Some(1_000 + PANEL_IDLE_MS));
    // Back to it: the clock stops.
    c.handle(Input::Panel(PanelIn::Focus(true)), 2_000);
    assert_eq!(c.next_wake(), None);
    c.handle(Input::Panel(PanelIn::Focus(false)), 3_000);
    // An update shown in it counts as use.
    c.handle(
        Input::Announce(ann(Source::Say, Mood::Done, "Build passed.")),
        4_000,
    );
    ready(&mut c, 4_100);
    c.handle(Input::Body(BodyCmd::Hidden), 15_000);
    assert!(
        !has(&c.tick(3_000 + PANEL_IDLE_MS), &Effect::ClosePanel),
        "pushed back by the update"
    );
    let fx = c.tick(4_000 + PANEL_IDLE_MS);
    assert!(has(&fx, &Effect::ClosePanel));
    assert!(!c.panel_open());
}

#[test]
fn an_unused_panel_waits_for_an_answer_on_show() {
    let mut c = brain_core();
    c.handle(Input::Panel(PanelIn::Open), 0);
    c.handle(Input::Panel(PanelIn::Focus(false)), 0);
    typed(&mut c, "tell me a long story", PANEL_IDLE_MS - 10);
    let fx = c.tick(2 * PANEL_IDLE_MS - 20);
    assert!(!has(&fx, &Effect::ClosePanel), "the answer is still coming");
    reply(&mut c, 1, Reply::Done, 2 * PANEL_IDLE_MS);
    c.tick(2 * PANEL_IDLE_MS + HOLD);
    let fx = c.tick(4 * PANEL_IDLE_MS);
    assert!(has(&fx, &Effect::ClosePanel));
}

// ---- milestone 5: the local model and its mark ----

#[test]
fn going_away_kills_the_local_model_next_to_the_voice_and_coming_back_allows_it() {
    let mut c = brain_core();
    say_to_him(&mut c, "what is seventeen times three", 0);
    reply(&mut c, 1, Reply::Lane { local: true }, 1_600);
    reply(&mut c, 1, Reply::Delta("Fifty".into()), 1_700);
    let fx = c.handle(Input::Gaming(true), 2_000);
    // The turn is cancelled first, then the voice and the local model are killed.
    let at = |want: &Effect| fx.iter().position(|e| e == want);
    let cancel = at(&Effect::CancelAsk { turn: 1 }).expect("cancelled");
    let voice = at(&Effect::KillVoice).expect("voice killed");
    let local = at(&Effect::LocalModel(LocalCtl::Unload)).expect("local model killed");
    let plugins = at(&Effect::Plugins(PluginCtl::Pause)).expect("plug-ins paused");
    assert!(cancel < local && voice < local && local < plugins, "{fx:?}");
    // Paused on top of gaming: still away, nothing new.
    let fx = c.handle(Input::Pause(PauseKind::UntilResumed), 3_000);
    assert!(!has(&fx, &Effect::LocalModel(LocalCtl::Allow)));
    c.handle(Input::Resume, 3_500);
    let fx = c.handle(Input::Gaming(false), 4_000);
    assert!(has(&fx, &Effect::LocalModel(LocalCtl::Allow)));
    // The user's pause does the same.
    let fx = c.handle(Input::Pause(PauseKind::Hour), 5_000);
    assert!(has(&fx, &Effect::LocalModel(LocalCtl::Unload)));
}

#[test]
fn the_local_model_starts_forbidden_when_he_starts_away() {
    let mut c = core().with_pause(true);
    let fx = c.start(0);
    assert!(has(&fx, &Effect::LocalModel(LocalCtl::Unload)));
    assert!(!has(&fx, &Effect::LocalModel(LocalCtl::Allow)));
    let mut c = core();
    assert!(has(&c.start(0), &Effect::LocalModel(LocalCtl::Allow)));
}

#[test]
fn a_local_answer_carries_a_mark_on_the_slate_but_not_in_the_voice() {
    let mut c = brain_core();
    say_to_him(&mut c, "what is seventeen times three", 0);
    // Claude was tried first, then the router fell to the local model.
    reply(&mut c, 1, Reply::Lane { local: false }, 1_600);
    reply(&mut c, 1, Reply::Lane { local: true }, 1_700);
    let fx = reply(
        &mut c,
        1,
        Reply::Delta("My link to Claude is not answering, so this is local thought. Fif".into()),
        2_000,
    );
    assert_eq!(
        slate_reply(&fx),
        ["(local) My link to Claude is not answering, so this is local thought."]
    );
    assert_eq!(
        spoken(&fx),
        ["My link to Claude is not answering, so this is local thought."]
    );
    let fx = reply(&mut c, 1, Reply::Delta("ty-one.".into()), 2_100);
    assert!(slate_reply(&fx).is_empty(), "the last word waits");
    let fx = reply(&mut c, 1, Reply::Done, 2_200);
    assert_eq!(
        slate_reply(&fx),
        ["(local) My link to Claude is not answering, so this is local thought. Fifty-one."]
    );
    assert_eq!(spoken(&fx), ["Fifty-one."]);
    // A local answer cut off keeps its mark and says which link broke.
    let mut c = brain_core();
    say_to_him(&mut c, "tell me a story", 0);
    reply(&mut c, 1, Reply::Lane { local: true }, 1_600);
    reply(&mut c, 1, Reply::Delta("Once upon a time ".into()), 2_000);
    let fx = reply(&mut c, 1, Reply::Failed("x".into()), 2_100);
    let s = slate_reply(&fx);
    assert!(
        s[0].starts_with("(local) Once upon a time") && s[0].ends_with("(local thought broke off)"),
        "{s:?}"
    );
    // A Claude answer has no mark.
    let mut c = brain_core();
    say_to_him(&mut c, "what is seventeen times three", 0);
    reply(&mut c, 1, Reply::Lane { local: false }, 1_600);
    let fx = reply(&mut c, 1, Reply::Delta("Fifty-one. ".into()), 2_000);
    assert_eq!(slate_reply(&fx), ["Fifty-one."]);
}

// ---- the merge of milestones 3, 4 and 5 ----

#[test]
fn a_typed_question_from_the_panel_goes_through_the_rules_like_speech() {
    let mut c = brain_core();
    c.handle(Input::Panel(PanelIn::Open), 0);
    let fx = typed(&mut c, "set a timer for 10 minutes", 100);
    assert!(
        !fx.iter().any(|e| matches!(e, Effect::Ask { .. })),
        "answered by the rules, no model: {fx:?}"
    );
    assert!(has(&fx, &Effect::RemindersChanged));
    assert!(
        to_panel(&fx).iter().any(|e| matches!(
            e,
            BodyEvent::ReplyDelta { text, .. } if text.starts_with("Timer set for 10 minutes")
        )),
        "{fx:?}"
    );
    assert_eq!(speaks(&fx), 0, "a typed rule answer is text only");
    // Anything the rules do not take still asks the brain.
    let fx = typed(&mut c, "what is the capital of France", 30_000);
    assert!(fx.iter().any(|e| matches!(
        e,
        Effect::Ask {
            origin: Origin::Typed,
            ..
        }
    )));
}

// ---- the panel's status line and Forget (after the merge) ----

fn lane_notes(fx: &[Effect]) -> Vec<(String, AnswerLane)> {
    fx.iter()
        .filter_map(|e| match e {
            Effect::PanelNote(PanelNote::Lane { id, lane }) => Some((id.clone(), *lane)),
            _ => None,
        })
        .collect()
}

#[test]
fn each_answer_tells_the_panel_which_lane_gave_it() {
    let mut c = brain_core();
    c.handle(Input::Panel(PanelIn::Open), 0);
    // The rules: no model.
    let fx = typed(&mut c, "set a timer for 10 minutes", 100);
    assert_eq!(lane_notes(&fx), [("reply-1".to_owned(), AnswerLane::Rules)]);
    // A brain turn: Claude first, then the router falls to the local model.
    typed(&mut c, "what is the capital of France", 30_000);
    let fx = reply(&mut c, 2, Reply::Lane { local: false }, 30_100);
    assert_eq!(
        lane_notes(&fx),
        [("reply-2".to_owned(), AnswerLane::Claude)]
    );
    let fx = reply(&mut c, 2, Reply::Lane { local: true }, 30_200);
    assert_eq!(lane_notes(&fx), [("reply-2".to_owned(), AnswerLane::Local)]);
    reply(&mut c, 2, Reply::Done, 30_300);
    // A spoken question answered by Claude says so too.
    let fx = say_to_him(&mut c, "and of Spain", 60_000);
    assert!(
        lane_notes(&fx).is_empty(),
        "not known until the router picks"
    );
    let fx = reply(&mut c, 3, Reply::Lane { local: false }, 61_000);
    assert_eq!(
        lane_notes(&fx),
        [("reply-3".to_owned(), AnswerLane::Claude)]
    );
}

#[test]
fn forget_everything_clears_the_panel_before_saying_so() {
    let mut c = brain_core();
    c.handle(Input::Panel(PanelIn::Open), 0);
    typed(&mut c, "what is the capital of France", 100);
    reply(&mut c, 1, Reply::Lane { local: false }, 200);
    reply(&mut c, 1, Reply::Done, 300);
    let fx = c.handle(Input::Forget, 1_000);
    let at = |want: &dyn Fn(&Effect) -> bool| fx.iter().position(want);
    let forgot = at(&|e| *e == Effect::Forget).expect("forgotten on disk");
    let cleared = at(&|e| *e == Effect::PanelNote(PanelNote::Forgotten)).expect("panel cleared");
    let said = at(&|e| matches!(e, Effect::ToPanel(BodyEvent::ReplyStart { .. })))
        .expect("the confirmation reaches the panel");
    assert!(forgot < cleared && cleared < said, "{fx:?}");
    assert_eq!(lane_notes(&fx), [("reply-2".to_owned(), AnswerLane::Rules)]);
}
