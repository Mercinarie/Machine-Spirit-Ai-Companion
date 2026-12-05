//! Useful by itself (standalone plan, milestone 4), the core's side: the rule matcher's
//! answers, timers and reminders firing (a chime and the roundup while gaming or paused),
//! the clock check, "Forget everything", and when the carry note is rewritten.
//!
//! Kept apart from `core.rs` so the state machine's main file only gains the hooks.

use super::*;
use crate::reminders::{self, Kind, LocalOffset, Reminder, Reminders};
use crate::rules::{self, Kinds, Rule, When};

/// Reminders that came due while he was off wait this long after start, so the gaming
/// detector's first answer is in (a game running at start holds them for the roundup).
pub const STARTUP_HOLD_MS: u64 = 5_000;
/// While anything is waiting, the core wakes at least this often, so a change of the PC's
/// clock is noticed.
pub const CLOCK_CHECK_MS: u64 = 60_000;
/// A clock that moved more than this against the core's own time was changed.
pub const CLOCK_JUMP_MS: i64 = 2_000;
/// Fired this long after it was due: he says it is late.
pub const LATE_MS: u64 = 60_000;
/// The carry note is rewritten when a conversation has been quiet this long.
pub const CARRY_QUIET_MS: u64 = 5 * 60_000 + 5_000;

/// What he says when a "remind me" could not be worked out.
pub const WHEN_UNCLEAR: &str =
    "I could not work out when. Say it like: remind me to stretch in twenty minutes.";

#[derive(Debug)]
pub struct Useful {
    reminders: Reminders,
    offset: LocalOffset,
    /// What he said last (shown or spoken), for "say that again".
    pub(super) last_said: Option<String>,
    /// When the carry note is due to be rewritten (core time).
    carry_due: Option<u64>,
    /// A "remind me" whose time one small model call is working out: (turn, words, origin).
    when_turn: Option<(u64, String, Origin)>,
    /// The last time the clock was looked at (core time).
    clock_at: u64,
}

impl Default for Useful {
    fn default() -> Self {
        Self {
            reminders: Reminders::default(),
            offset: reminders::utc,
            last_said: None,
            carry_due: None,
            when_turn: None,
            clock_at: 0,
        }
    }
}

fn rule_name(r: &Rule) -> &'static str {
    match r {
        Rule::Timer { .. } => "timer",
        Rule::Remind { .. } => "reminder",
        Rule::RemindUnclear => "reminder (time to work out)",
        Rule::List => "list timers",
        Rule::Cancel { .. } => "cancel",
        Rule::Time => "time",
        Rule::Date => "date",
        Rule::Mute(_) => "mute",
        Rule::Pause(_) => "pause",
        Rule::Stop => "stop",
        Rule::Repeat => "say again",
        Rule::Missed => "what did I miss",
    }
}

/// "3 minutes ago", "just now", "2 hours ago", "yesterday".
fn ago(ms: u64) -> String {
    let m = ms / 60_000;
    match m {
        0 => "just now".into(),
        1 => "a minute ago".into(),
        2..=59 => format!("{m} minutes ago"),
        60..=119 => "an hour ago".into(),
        120..=1439 => format!("{} hours ago", m / 60),
        1440..=2879 => "yesterday".into(),
        _ => format!("{} days ago", m / 1440),
    }
}

impl Core {
    /// How local time is worked out (Windows' time zone rules in the app).
    pub fn with_local_offset(mut self, f: LocalOffset) -> Self {
        self.set_local_offset(f);
        self
    }

    pub fn set_local_offset(&mut self, f: LocalOffset) {
        self.useful.offset = f;
    }

    /// The timers and reminders saved before the last quit. Any that came due while he was
    /// off fire shortly after start.
    pub fn restore_reminders(&mut self, r: Reminders) {
        if !r.is_empty() {
            log::info!("{} timers and reminders waiting", r.items().len());
        }
        self.useful.reminders = r;
    }

    pub fn reminders(&self) -> &Reminders {
        &self.useful.reminders
    }

    /// The PC's clock now. If it moved against the core's own steady time (the owner or
    /// Windows changed it), timers move with it so they still end on time; reminders keep
    /// their time of day. Call before each input.
    pub fn sync_clock(&mut self, wall_now: u64, now: u64) -> Vec<Effect> {
        let mut fx = Vec::new();
        self.useful.clock_at = now;
        let new = wall_now.saturating_sub(now);
        let delta = new as i64 - self.wall_offset as i64;
        if delta.abs() > CLOCK_JUMP_MS {
            log::info!("the PC's clock moved by {} s", delta / 1000);
            if self.useful.reminders.shift_timers(delta) {
                fx.push(Effect::RemindersChanged);
            }
        }
        self.wall_offset = new;
        fx
    }

    /// What the brain is told about the companion itself when it gets a status block.
    pub fn facts(&self, now: u64) -> Vec<String> {
        let wall = self.wall(now);
        let mut out = Vec::new();
        let sound = if self.toggles.mute {
            "muted"
        } else if self.toggles.text_only {
            "text only (no speech)"
        } else {
            "sound on"
        };
        let voice = if self.voice_given_up {
            "voice service stopped"
        } else if self.voice == VoiceLife::Ready {
            "voice service running"
        } else {
            "voice service starting"
        };
        out.push(format!(
            "Companion: {}; {voice}; wake word {}; {sound}.",
            if self.mode == Mode::Gaming {
                "a game is running"
            } else {
                "on the desktop, no game running"
            },
            if self.toggles.wake_word { "on" } else { "off" },
        ));
        let r = self.useful.reminders.items();
        if r.is_empty() {
            out.push("Timers and reminders: none set.".into());
        } else {
            let list: Vec<String> = r
                .iter()
                .take(6)
                .map(|x| match x.kind {
                    Kind::Timer => format!(
                        "{} ({} left)",
                        x.name(),
                        reminders::duration_words(x.due_ms.saturating_sub(wall))
                    ),
                    Kind::Reminder => format!(
                        "{} ({})",
                        x.name(),
                        reminders::when_words(x.due_ms, wall, self.useful.offset)
                    ),
                })
                .collect();
            out.push(format!("Timers and reminders: {}.", list.join("; ")));
        }
        out
    }

    pub(super) fn useful_wake(&self) -> Option<u64> {
        let mut t: Option<u64> = None;
        if let Some(due) = self.useful.reminders.next_due() {
            let at = due.saturating_sub(self.wall_offset).max(STARTUP_HOLD_MS);
            t = Some(at.min(self.useful.clock_at + CLOCK_CHECK_MS));
        }
        if !self.away()
            && let Some(c) = self.useful.carry_due
        {
            t = Some(t.map_or(c, |t| t.min(c)));
        }
        t
    }

    pub(super) fn useful_due(&mut self, now: u64, fx: &mut Vec<Effect>) {
        self.useful.clock_at = self.useful.clock_at.max(now);
        if now >= STARTUP_HOLD_MS {
            let wall = self.wall(now);
            let due = self.useful.reminders.take_due(wall);
            if !due.is_empty() {
                fx.push(Effect::RemindersChanged);
            }
            for r in due {
                self.fire(r, wall, now, fx);
            }
        }
        if !self.away() && self.useful.carry_due.is_some_and(|t| now >= t) {
            self.useful.carry_due = None;
            fx.push(Effect::RewriteCarry);
        }
    }

    /// A timer or reminder is due: a chime, and the words now on the desktop or in the
    /// roundup while gaming or paused (by design). Muted, it goes to the history only.
    fn fire(&mut self, r: Reminder, wall: u64, now: u64, fx: &mut Vec<Effect>) {
        let late = wall > r.due_ms + LATE_MS;
        log::info!(
            "{} {} fired{}",
            match r.kind {
                Kind::Timer => "timer",
                Kind::Reminder => "reminder",
            },
            r.id,
            if late { " late" } else { "" }
        );
        let a = self.system(Mood::NeedsYou, &r.fired_text(late, self.useful.offset), now);
        if self.toggles.mute {
            self.remember(redacted(a));
            fx.push(Effect::HistoryChanged);
            return;
        }
        fx.push(Effect::Chime);
        if self.free_to_show() {
            // He was asked for it: no waiting for the gap between pop-ups.
            let a = redacted(a);
            self.remember(a.clone());
            fx.push(Effect::HistoryChanged);
            self.show(a, now, fx);
        } else {
            self.announce(a, now, fx);
        }
    }

    /// The conversation moved on: the carry note is rewritten once it has been quiet.
    pub(super) fn after_exchange(&mut self, now: u64) {
        self.useful.carry_due = Some(now + CARRY_QUIET_MS);
    }

    /// Answers at once, the way the brain's answers show: on the slate (and the chat
    /// panel), spoken unless muted or text only.
    pub(super) fn answer_now(
        &mut self,
        text: &str,
        origin: Origin,
        now: u64,
        fx: &mut Vec<Effect>,
    ) {
        self.next_turn += 1;
        let turn = self.next_turn;
        let id = reply_id(turn);
        self.talk = Talk::Idle;
        self.hide_at = None;
        let shown = redact(text).into_owned();
        self.reply = Some(ReplyState {
            turn,
            raw: text.to_owned(),
            shown: shown.clone(),
            cutter: Cutter::new(),
            spoken: 0,
            ended: true,
            origin,
            local: false,
        });
        self.emit(BodyEvent::ReplyStart { id: id.clone() }, now, fx);
        fx.push(Effect::PanelNote(PanelNote::Lane {
            id: id.clone(),
            lane: AnswerLane::Rules,
        }));
        self.emit(
            BodyEvent::ReplyDelta {
                id: id.clone(),
                text: shown.clone(),
            },
            now,
            fx,
        );
        self.emit(BodyEvent::ReplyEnd { id }, now, fx);
        self.speak_reply(turn, text, fx);
        self.hold_reply(now);
        self.useful.last_said = Some(shown);
    }

    fn noted(&mut self, said: &str, answer: &str, origin: Origin, now: u64, fx: &mut Vec<Effect>) {
        fx.push(Effect::Note {
            said: said.to_owned(),
            answer: answer.to_owned(),
            origin,
        });
        self.after_exchange(now);
    }

    /// "at 17:30", "tomorrow at 09:00", "Monday at 17:00".
    fn at_words(&self, due: u64, wall: u64) -> String {
        let w = reminders::when_words(due, wall, self.useful.offset);
        if w.len() == 5 {
            format!("at {w}")
        } else if w.starts_with("tomorrow") {
            w
        } else {
            format!("on {w}")
        }
    }

    fn remind_line(&self, what: &str, due: u64, wall: u64, in_ms: Option<u64>) -> String {
        let when = match in_ms {
            Some(ms) if ms < 6 * 3_600_000 => format!("in {}", reminders::duration_words(ms)),
            _ => self.at_words(due, wall),
        };
        if what.is_empty() {
            format!("I will remind you {when}.")
        } else {
            reminders::fit(&format!("I will remind you to {what} {when}."))
        }
    }

    fn add_reminder(&mut self, due: u64, what: &str, wall: u64, fx: &mut Vec<Effect>) -> bool {
        let what = redact(what).into_owned();
        if self
            .useful
            .reminders
            .add(Kind::Reminder, due, wall, what, 0)
            .is_some()
        {
            fx.push(Effect::RemindersChanged);
            true
        } else {
            false
        }
    }

    fn list_line(&self, wall: u64) -> String {
        let r = self.useful.reminders.items();
        if r.is_empty() {
            return "No timers or reminders are set.".into();
        }
        let mut parts: Vec<String> = r
            .iter()
            .take(5)
            .map(|x| {
                let name = {
                    let n = x.name();
                    let mut c = n.chars();
                    c.next().map_or(String::new(), |f| {
                        f.to_uppercase().collect::<String>() + c.as_str()
                    })
                };
                match x.kind {
                    Kind::Timer => format!(
                        "{name} has {} left.",
                        reminders::duration_words(x.due_ms.saturating_sub(wall))
                    ),
                    Kind::Reminder => format!("{name} is {}.", self.at_words(x.due_ms, wall)),
                }
            })
            .collect();
        if r.len() > 5 {
            parts.push(format!("And {} more.", r.len() - 5));
        }
        parts.join(" ")
    }

    fn missed_line(&self, wall: u64) -> String {
        if self.history.is_empty() {
            return "Nothing new. All is quiet.".into();
        }
        let items: Vec<String> = self
            .history
            .iter()
            .rev()
            .take(5)
            .map(|a| {
                let t = a.text.trim_end_matches(['.', '!']);
                format!("{t}, {}.", ago(wall.saturating_sub(a.created_ms)))
            })
            .collect();
        format!("Newest first. {}", items.join(" "))
    }

    /// The rule matcher, first stop for every finished heard or typed text. True when it
    /// answered (or acted) and the text goes no further.
    pub(super) fn try_rule(
        &mut self,
        text: &str,
        origin: Origin,
        now: u64,
        fx: &mut Vec<Effect>,
    ) -> bool {
        let Some(rule) = rules::match_rule(text) else {
            return false;
        };
        log::info!("answered by the rules ({}), no model", rule_name(&rule));
        let wall = self.wall(now);
        match rule {
            Rule::Timer { ms, label } => {
                let label = redact(&label).into_owned();
                let line =
                    match self
                        .useful
                        .reminders
                        .add(Kind::Timer, wall + ms, wall, label.clone(), ms)
                    {
                        Some(_) => {
                            fx.push(Effect::RemindersChanged);
                            if label.is_empty() {
                                format!("Timer set for {}.", reminders::duration_words(ms))
                            } else {
                                reminders::fit(&format!(
                                    "Timer for {label} set for {}.",
                                    reminders::duration_words(ms)
                                ))
                            }
                        }
                        None => {
                            "I already hold fifty timers and reminders. Cancel some first.".into()
                        }
                    };
                self.answer_now(&line, origin, now, fx);
                self.noted(text, &line, origin, now, fx);
            }
            Rule::Remind { when, what } => {
                let (due, in_ms) = match when {
                    When::In(ms) => (Some(wall + ms), Some(ms)),
                    When::At {
                        hour,
                        minute,
                        day,
                        half,
                    } => (
                        reminders::resolve_at(hour, minute, day, half, wall, self.useful.offset),
                        None,
                    ),
                };
                let line = match due {
                    None => "That time has already passed today.".to_owned(),
                    Some(due) if self.add_reminder(due, &what, wall, fx) => {
                        let what = redact(&what).into_owned();
                        self.remind_line(&what, due, wall, in_ms)
                    }
                    Some(_) => {
                        "I already hold fifty timers and reminders. Cancel some first.".into()
                    }
                };
                self.answer_now(&line, origin, now, fx);
                self.noted(text, &line, origin, now, fx);
            }
            Rule::RemindUnclear => {
                // One small model call works out the time; he shows he is thinking.
                self.next_turn += 1;
                let turn = self.next_turn;
                self.talk = Talk::Asking { turn };
                self.hide_at = None;
                self.reply = Some(ReplyState {
                    turn,
                    raw: String::new(),
                    shown: String::new(),
                    cutter: Cutter::new(),
                    spoken: 0,
                    ended: false,
                    origin,
                    local: false,
                });
                self.useful.when_turn = Some((turn, text.to_owned(), origin));
                fx.push(Effect::WorkOutWhen {
                    turn,
                    text: redact(text).into_owned(),
                });
                self.emit(BodyEvent::ReplyStart { id: reply_id(turn) }, now, fx);
                // The rules answer; one small Claude call only reads the time.
                fx.push(Effect::PanelNote(PanelNote::Lane {
                    id: reply_id(turn),
                    lane: AnswerLane::Rules,
                }));
            }
            Rule::List => {
                let line = self.list_line(wall);
                self.answer_now(&line, origin, now, fx);
            }
            Rule::Cancel { what, all, about } => {
                let gone = self.useful.reminders.cancel(what, all, &about);
                let line = match gone.len() {
                    0 => match what {
                        Kinds::Timers => "There is no timer like that to cancel.",
                        Kinds::Reminders => "There is no reminder like that to cancel.",
                        Kinds::Both => "There is nothing like that to cancel.",
                    }
                    .to_owned(),
                    1 => reminders::fit(&format!("Cancelled {}.", gone[0].name())),
                    n => format!(
                        "Cancelled {n} {}.",
                        match what {
                            Kinds::Timers => "timers",
                            Kinds::Reminders => "reminders",
                            Kinds::Both => "timers and reminders",
                        }
                    ),
                };
                if !gone.is_empty() {
                    fx.push(Effect::RemindersChanged);
                }
                self.answer_now(&line, origin, now, fx);
                self.noted(text, &line, origin, now, fx);
            }
            Rule::Time => {
                let line = format!("It is {}.", reminders::hhmm(wall, self.useful.offset));
                self.answer_now(&line, origin, now, fx);
            }
            Rule::Date => {
                let line = format!("It is {}.", reminders::date_words(wall, self.useful.offset));
                self.answer_now(&line, origin, now, fx);
            }
            Rule::Mute(on) => {
                if on != self.toggles.mute {
                    self.on_toggle(Toggle::Mute, now, fx);
                }
                if on {
                    self.talk = Talk::Idle;
                    self.hide_at = None;
                    self.emit_if_present(BodyEvent::Hide, fx);
                } else {
                    self.answer_now("Sound is back on.", origin, now, fx);
                }
            }
            Rule::Pause(len) => {
                self.talk = Talk::Idle;
                let p = match len {
                    Some(ms) => Pause::Until(now + ms),
                    None => Pause::UntilResumed,
                };
                self.set_pause(p, now, fx);
            }
            Rule::Stop => {
                self.cancel_turn(fx);
                self.stop_speaking(fx);
                self.reply = None;
                self.talk = Talk::Idle;
                self.hide_at = None;
                self.emit_if_present(BodyEvent::Hide, fx);
            }
            Rule::Repeat => {
                let line = self
                    .useful
                    .last_said
                    .clone()
                    .unwrap_or_else(|| "I have not said anything yet.".into());
                self.answer_now(&line, origin, now, fx);
            }
            Rule::Missed => {
                let line = self.missed_line(wall);
                self.answer_now(&line, origin, now, fx);
            }
        }
        true
    }

    /// The answer of the call that works out a "remind me" time (`None`: it failed).
    pub(super) fn on_when_worked_out(
        &mut self,
        turn: u64,
        answer: Option<String>,
        now: u64,
        fx: &mut Vec<Effect>,
    ) {
        let Some((t, text, origin)) = self.useful.when_turn.take() else {
            return;
        };
        if t != turn || self.talk != (Talk::Asking { turn }) {
            log::debug!("a worked-out time for turn {turn}, which is over; ignored");
            return;
        }
        let wall = self.wall(now);
        let parsed = answer
            .as_deref()
            .and_then(|a| reminders::parse_when_answer(a, self.useful.offset));
        let understood = parsed.is_some();
        let line = match parsed {
            Some((due, _)) if due <= wall + 30_000 => "That time has already passed.".to_owned(),
            Some((due, _)) if due > wall + 400 * 86_400_000 => {
                "That is too far ahead for me to hold.".to_owned()
            }
            Some((due, what)) => {
                if self.add_reminder(due, &what, wall, fx) {
                    let what = redact(&what).into_owned();
                    self.remind_line(&what, due, wall, None)
                } else {
                    "I already hold fifty timers and reminders. Cancel some first.".into()
                }
            }
            None => WHEN_UNCLEAR.to_owned(),
        };
        log::info!(
            "reminder time worked out: {}",
            if understood { "yes" } else { "no" }
        );
        self.on_reply(turn, Reply::Delta(line.clone()), now, fx);
        self.on_reply(turn, Reply::Done, now, fx);
        self.noted(&text, &line, origin, now, fx);
    }

    /// "Forget everything": the conversation and the carry note are wiped (timers and
    /// reminders stay).
    pub(super) fn on_forget(&mut self, now: u64, fx: &mut Vec<Effect>) {
        log::info!("forget everything");
        self.cancel_turn(fx);
        self.useful.last_said = None;
        self.useful.carry_due = None;
        self.useful.when_turn = None;
        fx.push(Effect::Forget);
        // An open chat panel drops the conversation it shows (before the line saying so).
        fx.push(Effect::PanelNote(PanelNote::Forgotten));
        if !self.away() {
            self.stop_speaking(fx);
            self.answer_now(
                "I have forgotten our conversation and my carry note.",
                Origin::Voice, // a tray action: confirmed aloud, as before
                now,
                fx,
            );
            self.useful.last_said = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::Timing;
    use ms_protocol::serde_json;

    /// 2026-12-05 13:20 UTC.
    const WALL0: u64 = 1_796_428_800_000 + 13 * 3_600_000 + 20 * 60_000;
    const MIN: u64 = 60_000;

    fn core() -> Core {
        let mut c =
            Core::new(10_000, Toggles::default(), Timing::default(), WALL0).with_brain(true);
        c.start(0);
        c.handle(
            Input::Voice(VoiceEvent::Ready {
                info: serde_json::Map::new(),
            }),
            0,
        );
        c.handle(Input::Body(BodyCmd::Ready), 0);
        c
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

    fn reply_text(fx: &[Effect]) -> Option<String> {
        fx.iter().rev().find_map(|e| match e {
            Effect::Emit(BodyEvent::ReplyDelta { text, .. }) => Some(text.clone()),
            _ => None,
        })
    }

    fn shows(fx: &[Effect]) -> Vec<String> {
        fx.iter()
            .filter_map(|e| match e {
                Effect::Emit(BodyEvent::Show { announcement, .. }) => {
                    Some(announcement.text.clone())
                }
                _ => None,
            })
            .collect()
    }

    fn asked(fx: &[Effect]) -> bool {
        fx.iter().any(|e| matches!(e, Effect::Ask { .. }))
    }

    #[test]
    fn a_two_minute_timer_fires_on_time_with_no_model_call() {
        let mut c = core();
        let fx = typed(&mut c, "Set a timer for two minutes", 10_000);
        assert!(!asked(&fx), "no brain turn");
        assert_eq!(reply_text(&fx).as_deref(), Some("Timer set for 2 minutes."));
        assert!(fx.contains(&Effect::RemindersChanged));
        assert!(fx.iter().any(|e| matches!(e, Effect::Note { .. })));
        assert_eq!(c.reminders().items().len(), 1);
        // The answer fades; the core sleeps until the timer.
        c.handle(Input::Body(BodyCmd::Hidden), 25_000);
        let wake = c.next_wake().unwrap();
        assert!(wake <= 10_000 + 2 * MIN, "{wake}");
        assert!(
            c.tick(10_000 + 2 * MIN - 1)
                .iter()
                .all(|e| *e != Effect::Chime)
        );
        let fx = c.tick(10_000 + 2 * MIN);
        assert!(fx.contains(&Effect::Chime));
        assert_eq!(shows(&fx), vec!["Your 2 minute timer is done."]);
        assert!(c.reminders().is_empty());
    }

    #[test]
    fn during_a_game_a_timer_chimes_and_waits_for_the_roundup() {
        let mut c = core();
        typed(&mut c, "set a timer for 1 minute", 1_000);
        c.handle(Input::Body(BodyCmd::Hidden), 12_000);
        c.handle(Input::Gaming(true), 20_000);
        let fx = c.tick(1_000 + MIN);
        assert!(fx.contains(&Effect::Chime), "a short chime");
        assert!(shows(&fx).is_empty(), "no window, no voice");
        assert!(!fx.contains(&Effect::CreateBody));
        assert!(
            !fx.iter()
                .any(|e| matches!(e, Effect::Voice(VoiceCommand::Speak { .. })))
        );
        assert_eq!(c.queued(), 1, "the words wait for the roundup");
        let fx = c.handle(Input::Gaming(false), 200_000);
        assert!(fx.contains(&Effect::StartVoice));
        let fx = c.tick(200_000 + ROUNDUP_GRACE_MS);
        assert!(fx.contains(&Effect::CreateBody));
        let fx = c.handle(Input::Body(BodyCmd::Ready), 200_000 + ROUNDUP_GRACE_MS + 10);
        assert_eq!(shows(&fx), vec!["Your 1 minute timer is done."]);
    }

    #[test]
    fn muted_a_timer_goes_to_the_history_without_a_chime() {
        let mut c = core();
        typed(&mut c, "set a timer for 1 minute", 1_000);
        c.handle(Input::Toggle(Toggle::Mute), 2_000);
        let fx = c.tick(1_000 + MIN);
        assert!(!fx.contains(&Effect::Chime));
        assert!(fx.contains(&Effect::HistoryChanged));
        assert_eq!(
            c.history().last().unwrap().text,
            "Your 1 minute timer is done."
        );
    }

    #[test]
    fn reminders_survive_a_restart_and_late_ones_fire_after_start() {
        let mut c = core();
        typed(&mut c, "remind me to call my mum in 20 minutes", 1_000);
        let saved = c.reminders().clone();
        assert_eq!(saved.items()[0].text, "call your mum");
        // Quit, and start again 30 minutes later (core time starts again at 0).
        let mut c2 = Core::new(
            10_000,
            Toggles::default(),
            Timing::default(),
            WALL0 + 30 * MIN,
        );
        c2.restore_reminders(saved);
        c2.start(0);
        assert_eq!(c2.next_wake(), Some(STARTUP_HOLD_MS));
        assert!(
            c2.tick(1_000).iter().all(|e| *e != Effect::Chime),
            "waits for the gaming detector"
        );
        let fx = c2.tick(STARTUP_HOLD_MS);
        assert!(fx.contains(&Effect::Chime));
        let fx = c2.handle(Input::Body(BodyCmd::Ready), STARTUP_HOLD_MS + 10);
        assert_eq!(
            shows(&fx),
            vec!["Reminder from 13:40, while I was away: call your mum."]
        );
    }

    #[test]
    fn a_clock_change_moves_timers_but_not_reminders() {
        let mut c = core();
        typed(&mut c, "set a timer for 10 minutes", 0);
        typed(&mut c, "remind me at 14:00 to stretch", 0);
        // The clock is put forward an hour at core time 1 minute.
        let fx = c.sync_clock(WALL0 + MIN + 3_600_000, MIN);
        assert!(fx.contains(&Effect::RemindersChanged));
        // The reminder (14:00, now in the past by the new clock) fires; the timer still has
        // 9 minutes to go.
        let fx = c.tick(MIN);
        assert!(fx.contains(&Effect::Chime));
        assert_eq!(c.reminders().items().len(), 1);
        assert_eq!(c.reminders().items()[0].kind, Kind::Timer);
        let left = c.reminders().items()[0].due_ms - (WALL0 + MIN + 3_600_000);
        assert_eq!(left, 9 * MIN);
        // A small drift moves nothing.
        assert!(
            c.sync_clock(WALL0 + 3_600_000 + 2 * MIN + 500, 2 * MIN)
                .is_empty()
        );
    }

    #[test]
    fn time_list_cancel_repeat_and_missed() {
        let mut c = core();
        let fx = typed(&mut c, "what time is it", 0);
        assert_eq!(reply_text(&fx).as_deref(), Some("It is 13:20."));
        let fx = typed(&mut c, "what's the date", 100);
        assert_eq!(
            reply_text(&fx).as_deref(),
            Some("It is Saturday 5 December 2026.")
        );
        let fx = typed(&mut c, "say that again", 200);
        assert_eq!(
            reply_text(&fx).as_deref(),
            Some("It is Saturday 5 December 2026.")
        );
        typed(&mut c, "set a timer for 5 minutes for the pasta", 300);
        let fx = typed(&mut c, "how long is left", 60_300);
        assert_eq!(
            reply_text(&fx).as_deref(),
            Some("Your pasta timer has 4 minutes left.")
        );
        let fx = typed(&mut c, "cancel the pasta timer", 61_000);
        assert_eq!(
            reply_text(&fx).as_deref(),
            Some("Cancelled your pasta timer.")
        );
        assert!(c.reminders().is_empty());
        let fx = typed(&mut c, "cancel the timer", 62_000);
        assert_eq!(
            reply_text(&fx).as_deref(),
            Some("There is no timer like that to cancel.")
        );
        let fx = typed(&mut c, "what did I miss", 63_000);
        assert_eq!(
            reply_text(&fx).as_deref(),
            Some("Nothing new. All is quiet.")
        );
        c.handle(
            Input::Announce(
                Announcement::new(Source::Say, Mood::Done, "Build finished.", WALL0).unwrap(),
            ),
            64_000,
        );
        c.handle(Input::Body(BodyCmd::Hidden), 80_000);
        let fx = typed(&mut c, "what did I miss", 5 * MIN);
        assert_eq!(
            reply_text(&fx).as_deref(),
            Some("Newest first. Build finished, 5 minutes ago.")
        );
    }

    #[test]
    fn spoken_controls_need_no_model() {
        let mut c = core();
        // One word is enough for a control.
        c.handle(Input::Hotkey(true), 0);
        c.handle(Input::Hotkey(false), 500);
        let fx = c.handle(
            Input::Voice(VoiceEvent::Heard {
                text: "Mute.".into(),
                is_final: true,
            }),
            1_000,
        );
        assert!(c.toggles().mute);
        assert!(!asked(&fx));
        typed(&mut c, "unmute", 2_000);
        assert!(!c.toggles().mute);
        let fx = typed(&mut c, "pause for an hour", 3_000);
        assert!(fx.contains(&Effect::KillVoice));
        assert!(matches!(c.pause(), Pause::Until(t) if t == 3_000 + PAUSE_HOUR_MS));
    }

    #[test]
    fn a_hard_reminder_time_is_worked_out_by_one_small_call() {
        let mut c = core();
        let fx = typed(
            &mut c,
            "remind me on the Friday after next to renew the car tax",
            0,
        );
        assert!(!asked(&fx), "not a chat turn");
        let Some(Effect::WorkOutWhen { turn, .. }) = fx
            .iter()
            .find(|e| matches!(e, Effect::WorkOutWhen { .. }))
            .cloned()
        else {
            panic!("no WorkOutWhen in {fx:?}");
        };
        let fx = c.handle(
            Input::WhenWorkedOut {
                turn,
                answer: Some("2026-12-18 09:00 | renew the car tax".into()),
            },
            3_000,
        );
        assert_eq!(
            reply_text(&fx).as_deref(),
            Some("I will remind you to renew the car tax on 18 December at 09:00.")
        );
        assert_eq!(c.reminders().items().len(), 1);
        // A failed call says so in one line.
        let fx = typed(&mut c, "remind me to call mum", 20_000);
        let turn = fx
            .iter()
            .find_map(|e| match e {
                Effect::WorkOutWhen { turn, .. } => Some(*turn),
                _ => None,
            })
            .unwrap();
        let fx = c.handle(Input::WhenWorkedOut { turn, answer: None }, 21_000);
        assert_eq!(reply_text(&fx).as_deref(), Some(WHEN_UNCLEAR));
    }

    #[test]
    fn the_carry_note_is_rewritten_after_a_quiet_spell_not_while_gaming() {
        let mut c = core();
        let fx = typed(&mut c, "why is the sky blue", 0);
        let turn = fx
            .iter()
            .find_map(|e| match e {
                Effect::Ask { turn, .. } => Some(*turn),
                _ => None,
            })
            .unwrap();
        c.handle(
            Input::Reply {
                turn,
                reply: Reply::Delta("Scattering. ".into()),
            },
            1_000,
        );
        c.handle(
            Input::Reply {
                turn,
                reply: Reply::Done,
            },
            1_500,
        );
        assert!(
            !c.tick(1_500 + CARRY_QUIET_MS - 1)
                .contains(&Effect::RewriteCarry)
        );
        c.handle(Input::Gaming(true), 100_000);
        assert!(
            !c.tick(1_500 + CARRY_QUIET_MS)
                .contains(&Effect::RewriteCarry)
        );
        let fx = c.handle(Input::Gaming(false), 400_000);
        assert!(
            fx.contains(&Effect::RewriteCarry),
            "once back on the desktop"
        );
        assert!(!c.tick(800_000).contains(&Effect::RewriteCarry), "once");
    }

    #[test]
    fn forget_everything_wipes_and_says_so() {
        let mut c = core();
        typed(&mut c, "what time is it", 0);
        typed(&mut c, "set a timer for 5 minutes", 100);
        let fx = c.handle(Input::Forget, 200);
        assert!(fx.contains(&Effect::Forget));
        assert_eq!(
            reply_text(&fx).as_deref(),
            Some("I have forgotten our conversation and my carry note.")
        );
        let fx = typed(&mut c, "say that again", 300);
        assert_eq!(
            reply_text(&fx).as_deref(),
            Some("I have not said anything yet.")
        );
        assert_eq!(c.reminders().items().len(), 1, "timers stay");
    }

    #[test]
    fn the_status_facts_say_what_he_knows() {
        let mut c = core();
        typed(&mut c, "set a timer for 2 minutes", 0);
        let f = c.facts(60_000).join("\n");
        assert!(f.contains("on the desktop, no game running"), "{f}");
        assert!(f.contains("your 2 minute timer (1 minute left)"), "{f}");
    }

    #[test]
    fn questions_that_are_not_rules_still_go_to_the_brain() {
        let mut c = core();
        let fx = typed(&mut c, "what time is it in Tokyo", 0);
        assert!(asked(&fx));
        let mut c = core();
        let fx = typed(&mut c, "tell Orca set a timer for two minutes", 0);
        assert!(!asked(&fx));
        assert!(
            matches!(c.talk(), Talk::Pending { .. }),
            "forwarded to Orca"
        );
    }
}
