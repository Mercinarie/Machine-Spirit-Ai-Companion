//! The router between lanes (standalone plan, milestone 5): "never struck dumb".
//!
//! It tries the lanes in the order the owner set (`[lanes] order`) and moves down on a
//! failure, but only before the first word of an answer: a lane that breaks off mid-answer
//! keeps what it said and the turn ends there, with no second voice.
//!
//! Around the plan lane it keeps:
//!
//! - **The share guard.** Every plan turn reports how full the five-hour and weekly windows
//!   are. Past the shares (80% and 90% by default) the plan lane is skipped until the window
//!   resets, so the user's own work keeps the rest. It applies only when a later lane can
//!   answer; with nothing to fall to, being struck dumb is worse.
//! - **Rest and return.** A limit hit rests the lane until the reset time it gave, or for 15
//!   minutes doubling up to an hour. A lane that does not answer rests 2 minutes doubling
//!   up to 15, so each question does not wait out the first-word timeout again. After the
//!   rest it is tried again by itself; a good answer clears every back-off.
//! - **Tell once.** The first answer that comes from the local lane because the plan lane
//!   is spent, guarded or down carries one [`BrainEvent::Notice`]. No other notice comes
//!   until the plan lane has answered again.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::stream::Limits;
use crate::{BrainEvent, Failure, Provider, Sink, TurnDone, TurnHandle};

/// The kinds of lane, in the names `[lanes] order` uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LaneKind {
    /// Claude Code headless on the plan login (milestone 1).
    ClaudePlan,
    /// Claude Code with an API key (milestone 9; named in the order, not built yet).
    ClaudeApi,
    /// llama.cpp's `llama-server` with a small model, on the PC (milestone 5).
    Local,
}

impl LaneKind {
    /// The name in `config.toml`.
    pub fn name(self) -> &'static str {
        match self {
            LaneKind::ClaudePlan => "claude",
            LaneKind::ClaudeApi => "claude-api",
            LaneKind::Local => "local",
        }
    }

    /// The name in `ledger.jsonl`.
    pub fn ledger_name(self) -> &'static str {
        match self {
            LaneKind::ClaudePlan => "claude-plan",
            LaneKind::ClaudeApi => "claude-api",
            LaneKind::Local => "local",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "claude" | "claude-plan" | "plan" => Some(LaneKind::ClaudePlan),
            "claude-api" | "api" | "api-key" => Some(LaneKind::ClaudeApi),
            "local" => Some(LaneKind::Local),
            _ => None,
        }
    }

    pub fn is_claude(self) -> bool {
        matches!(self, LaneKind::ClaudePlan | LaneKind::ClaudeApi)
    }
}

/// Why a turn did not go to the plan lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FallbackWhy {
    /// The plan's limit is reached.
    Limit,
    /// The share guard: the plan is nearly spent and the rest is left for the owner.
    Guard,
    /// No answer, or the link broke (no network, Claude's side failing).
    Unreachable,
    /// Not installed, not signed in, or signed in the wrong way.
    Down,
}

/// The notice for the one answer that tells the owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fallback {
    pub why: FallbackWhy,
    /// When the plan lane is back, Unix ms, if known.
    pub until_ms: Option<u64>,
}

/// The router's settings.
#[derive(Debug, Clone)]
pub struct RouterConfig {
    /// Skip the plan lane when the five-hour window is this full (0.0 to 1.0; above 1.0
    /// turns the guard off).
    pub five_hour_share: f64,
    /// The same for the weekly window.
    pub seven_day_share: f64,
    /// Rest after a limit hit with no reset time, doubling up to `rest_max`.
    pub rest_first: Duration,
    pub rest_max: Duration,
    /// Rest after no answer or a broken link, doubling up to `unreachable_max`.
    pub unreachable_first: Duration,
    pub unreachable_max: Duration,
    /// How long a reading with no reset time counts.
    pub reading_life: Duration,
}

impl Default for RouterConfig {
    fn default() -> Self {
        Self {
            five_hour_share: 0.8,
            seven_day_share: 0.9,
            rest_first: Duration::from_secs(15 * 60),
            rest_max: Duration::from_secs(60 * 60),
            unreachable_first: Duration::from_secs(2 * 60),
            unreachable_max: Duration::from_secs(15 * 60),
            reading_life: Duration::from_secs(15 * 60),
        }
    }
}

/// One lane.
pub struct Lane {
    pub kind: LaneKind,
    pub provider: Arc<dyn Provider>,
}

/// The latest reading of how full the plan's windows are.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub limits: Limits,
    /// When it was taken, Unix ms.
    pub at_ms: u64,
}

/// A lane resting until a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rest {
    pub until_ms: u64,
    pub why: FallbackWhy,
}

/// What the tray shows.
#[derive(Debug, Clone, PartialEq)]
pub struct RouterStatus {
    /// The lane the next question would go to, and its label; `None` when none can answer.
    pub next: Option<(LaneKind, String)>,
    /// The lane that gave the last answer.
    pub last: Option<LaneKind>,
    /// Why the plan lane is skipped, and until when (a rest, or the share guard).
    pub claude_rest: Option<Rest>,
    pub reading: Option<Reading>,
    /// Lanes in the order, as set up.
    pub order: Vec<LaneKind>,
    /// The user's "Local only": no Claude lane is tried.
    pub local_only: bool,
}

/// Unix ms.
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

#[derive(Default)]
struct State {
    reading: Option<Reading>,
    rests: HashMap<LaneKind, Rest>,
    /// The next rest's length, per lane and kind of trouble.
    backoff: HashMap<(LaneKind, bool), Duration>,
    /// The owner has been told about the current fallback.
    told: bool,
    notices: u32,
    last: Option<LaneKind>,
    /// The user's "Local only" switch: every Claude lane is skipped.
    local_only: bool,
}

struct Inner {
    lanes: Vec<Lane>,
    cfg: RouterConfig,
    clock: Clock,
    state: Mutex<State>,
}

/// The router: itself a [`Provider`], so the brain does not know there are lanes.
pub struct Router {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Router {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label())
    }
}

impl Router {
    pub fn new(lanes: Vec<Lane>, cfg: RouterConfig, clock: Clock) -> Self {
        Self {
            inner: Arc::new(Inner {
                lanes,
                cfg,
                clock,
                state: Mutex::new(State::default()),
            }),
        }
    }

    /// Takes the latest limit reading from `ledger.jsonl`, so a restart does not forget
    /// that the plan is nearly spent.
    pub fn seed_from_ledger(&self, ledger: &Path) {
        if let Some(r) = last_reading(ledger) {
            log::info!(
                "router: last plan reading five-hour {:?}, week {:?}",
                r.limits.five_hour,
                r.limits.seven_day
            );
            self.inner.state.lock().expect("router state").reading = Some(r);
        }
    }

    /// Sets the reading (tests, and the ledger seed).
    pub fn set_reading(&self, r: Reading) {
        self.inner.state.lock().expect("router state").reading = Some(r);
    }

    /// The user's "Local only" switch: while on, no Claude lane is tried (the local lane
    /// still answers, with no fallback notice: the owner chose it).
    pub fn set_local_only(&self, on: bool) {
        self.inner.state.lock().expect("router state").local_only = on;
    }

    /// How many notices have been given (for the tell-once test).
    pub fn notices(&self) -> u32 {
        self.inner.state.lock().expect("router state").notices
    }

    pub fn status(&self) -> RouterStatus {
        let now = (self.inner.clock)();
        let plan = self.inner.plan(now);
        let st = self.inner.state.lock().expect("router state");
        let claude_rest = self
            .inner
            .lanes
            .iter()
            .find(|l| l.kind == LaneKind::ClaudePlan)
            .and_then(|_| {
                let rest = st
                    .rests
                    .get(&LaneKind::ClaudePlan)
                    .copied()
                    .filter(|r| r.until_ms > now);
                let guard = guard_until(st.reading.as_ref(), &self.inner.cfg, now).map(|u| Rest {
                    until_ms: u,
                    why: FallbackWhy::Guard,
                });
                match (rest, guard) {
                    (Some(r), Some(g)) => Some(if g.until_ms > r.until_ms { g } else { r }),
                    (r, g) => r.or(g),
                }
            });
        RouterStatus {
            next: plan.steps.first().map(|&i| {
                let l = &self.inner.lanes[i];
                (l.kind, l.provider.label())
            }),
            last: st.last,
            claude_rest,
            reading: st.reading.clone(),
            order: self.inner.lanes.iter().map(|l| l.kind).collect(),
            local_only: st.local_only,
        }
    }
}

/// The lanes to try for one turn.
struct Plan {
    steps: Vec<usize>,
    /// Why lanes before the first step were skipped (for the notice).
    skipped: Option<Fallback>,
    /// When no lane can be tried: the failure to report (the plan's limit).
    refusal: Option<Failure>,
}

impl Inner {
    fn plan(&self, now: u64) -> Plan {
        let st = self.state.lock().expect("router state");
        let ready: Vec<bool> = self
            .lanes
            .iter()
            .map(|l| l.kind.is_claude() || l.provider.available().is_ok())
            .collect();
        let later_ready = |i: usize| ready[i + 1..].iter().any(|r| *r);
        let mut plan = Plan {
            steps: Vec::new(),
            skipped: None,
            refusal: None,
        };
        for (i, lane) in self.lanes.iter().enumerate() {
            if !ready[i] || (st.local_only && lane.kind.is_claude()) {
                continue;
            }
            if lane.kind.is_claude() {
                if let Some(r) = st.rests.get(&lane.kind).filter(|r| r.until_ms > now) {
                    if later_ready(i) {
                        plan.skipped.get_or_insert(Fallback {
                            why: r.why,
                            until_ms: Some(r.until_ms),
                        });
                        continue;
                    }
                    if r.why == FallbackWhy::Limit {
                        // Nothing to fall to, and asking again only gets the same "spent".
                        plan.refusal = Some(Failure::Limit {
                            resets_at: Some(r.until_ms / 1000),
                            message: "resting until the plan's limit resets".into(),
                        });
                        continue;
                    }
                    // Maybe it is back: with nothing else to try, try it.
                }
                if lane.kind == LaneKind::ClaudePlan
                    && let Some(until) = guard_until(st.reading.as_ref(), &self.cfg, now)
                    && later_ready(i)
                {
                    plan.skipped.get_or_insert(Fallback {
                        why: FallbackWhy::Guard,
                        until_ms: Some(until),
                    });
                    continue;
                }
            }
            plan.steps.push(i);
        }
        plan
    }

    /// A lane failed before answering: rest it if that will not mend by itself at once.
    fn note_failure(&self, idx: usize, f: &Failure, now: u64) -> Option<Fallback> {
        let kind = self.lanes[idx].kind;
        if !kind.is_claude() {
            return None;
        }
        let (why, limit_time) = match f {
            Failure::Cancelled { .. } => return None,
            Failure::Limit { resets_at, .. } => (FallbackWhy::Limit, *resets_at),
            Failure::NoAnswer | Failure::Crashed(_) | Failure::Api(_) => {
                (FallbackWhy::Unreachable, None)
            }
            Failure::NotInstalled(_) | Failure::NotSignedIn(_) | Failure::WrongSignIn(_) => {
                (FallbackWhy::Down, None)
            }
        };
        let mut st = self.state.lock().expect("router state");
        let until_ms = match limit_time.map(|s| s * 1000).filter(|&t| t > now) {
            Some(t) => t,
            None => {
                let unreachable = why == FallbackWhy::Unreachable;
                let (first, max) = if unreachable {
                    (self.cfg.unreachable_first, self.cfg.unreachable_max)
                } else {
                    (self.cfg.rest_first, self.cfg.rest_max)
                };
                let b = st.backoff.entry((kind, unreachable)).or_insert(first);
                let this = *b;
                *b = (*b * 2).min(max);
                now + this.as_millis() as u64
            }
        };
        log::info!(
            "router: {} rests for {} s ({why:?})",
            kind.name(),
            until_ms.saturating_sub(now) / 1000
        );
        st.rests.insert(kind, Rest { until_ms, why });
        Some(Fallback {
            why,
            until_ms: Some(until_ms),
        })
    }

    fn note_success(&self, idx: usize, d: &TurnDone, now: u64) {
        let kind = self.lanes[idx].kind;
        let mut st = self.state.lock().expect("router state");
        st.last = Some(kind);
        if kind.is_claude() {
            if st.rests.remove(&kind).is_some() {
                log::info!("router: {} is back", kind.name());
            }
            st.backoff.retain(|(k, _), _| *k != kind);
            st.told = false;
            if let Some(l) = &d.limits {
                st.reading = Some(Reading {
                    limits: l.clone(),
                    at_ms: now,
                });
            }
        }
    }

    /// True when this notice should be given now (once per fallback).
    fn take_notice(&self) -> bool {
        let mut st = self.state.lock().expect("router state");
        if st.told {
            return false;
        }
        st.told = true;
        st.notices += 1;
        true
    }
}

/// Until when the share guard holds the plan lane back, if it does.
fn guard_until(reading: Option<&Reading>, cfg: &RouterConfig, now: u64) -> Option<u64> {
    let r = reading?;
    let life = r.at_ms + cfg.reading_life.as_millis() as u64;
    let window = |used: Option<f64>, share: f64, resets: Option<u64>| -> Option<u64> {
        let used = used?;
        if share > 1.0 || used < share {
            return None;
        }
        let until = resets.map(|s| s * 1000).unwrap_or(life);
        (until > now).then_some(until)
    };
    let a = window(
        r.limits.five_hour,
        cfg.five_hour_share,
        r.limits.five_hour_resets_at,
    );
    let b = window(
        r.limits.seven_day,
        cfg.seven_day_share,
        r.limits.seven_day_resets_at,
    );
    a.max(b)
}

/// The newest reading in `ledger.jsonl` (its last 64 KB).
pub fn last_reading(ledger: &Path) -> Option<Reading> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(ledger).ok()?;
    let len = f.metadata().ok()?.len();
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(64 * 1024)));
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    text.lines().rev().find_map(|l| {
        let v: serde_json::Value = serde_json::from_str(l).ok()?;
        let five = v["five_hour"].as_f64();
        let week = v["seven_day"].as_f64();
        if five.is_none() && week.is_none() {
            return None;
        }
        Some(Reading {
            limits: Limits {
                status: String::new(),
                five_hour: five,
                seven_day: week,
                resets_at: None,
                kind: None,
                five_hour_resets_at: v["five_hour_resets"].as_u64(),
                seven_day_resets_at: v["seven_day_resets"].as_u64(),
            },
            at_ms: v["t"].as_u64()?,
        })
    })
}

/// One turn going through the lanes.
struct Turn {
    router: Arc<Inner>,
    prompt: String,
    steps: Vec<usize>,
    ctl: Mutex<Ctl>,
}

struct Ctl {
    /// Taken when the turn is over.
    sink: Option<Sink>,
    next: usize,
    /// Bumped per attempt; events from an earlier attempt are dropped.
    attempt: u32,
    current: Option<TurnHandle>,
    cancelled: bool,
    answered: bool,
    reason: Option<Fallback>,
    first_failure: Option<Failure>,
}

impl Ctl {
    fn send(&mut self, ev: BrainEvent) {
        if let Some(s) = self.sink.as_mut() {
            s(ev);
        }
    }
    fn finish(&mut self, ev: BrainEvent) {
        self.send(ev);
        self.sink = None;
        self.current = None;
    }
}

impl Turn {
    /// Starts the next lane, or ends the turn when none is left.
    fn try_next(self: &Arc<Self>) {
        loop {
            let (idx, attempt) = {
                let mut c = self.ctl.lock().expect("turn lock");
                if c.sink.is_none() {
                    return;
                }
                if c.cancelled {
                    c.finish(
                        Failure::Cancelled {
                            partial: String::new(),
                        }
                        .into(),
                    );
                    return;
                }
                if c.next >= self.steps.len() {
                    let f = c
                        .first_failure
                        .take()
                        .unwrap_or_else(|| Failure::NotInstalled("no lane could answer".into()));
                    c.finish(f.into());
                    return;
                }
                let i = self.steps[c.next];
                c.next += 1;
                c.attempt += 1;
                let lane = &self.router.lanes[i];
                c.send(BrainEvent::Lane {
                    kind: lane.kind,
                    label: lane.provider.label(),
                });
                (i, c.attempt)
            };
            let lane = &self.router.lanes[idx];
            log::info!("router: turn goes to {}", lane.kind.name());
            let me = self.clone();
            let sink: Sink = Box::new(move |ev| me.on_event(attempt, idx, ev));
            match lane.provider.start(self.prompt.clone(), sink) {
                Ok(h) => {
                    let mut c = self.ctl.lock().expect("turn lock");
                    if c.cancelled {
                        drop(c);
                        h.cancel();
                    } else if c.attempt == attempt && c.sink.is_some() {
                        c.current = Some(h);
                    }
                    return;
                }
                Err(f) => {
                    log::warn!(
                        "router: {} could not start: {}",
                        lane.kind.name(),
                        crate::failure_log(&f)
                    );
                    self.failed_before_answer(idx, f);
                }
            }
        }
    }

    fn failed_before_answer(&self, idx: usize, f: Failure) {
        let fb = self.router.note_failure(idx, &f, (self.router.clock)());
        let mut c = self.ctl.lock().expect("turn lock");
        if c.reason.is_none() {
            c.reason = fb;
        }
        if c.first_failure.is_none() {
            c.first_failure = Some(f);
        }
    }

    fn on_event(self: &Arc<Self>, attempt: u32, idx: usize, ev: BrainEvent) {
        let kind = self.router.lanes[idx].kind;
        let mut c = self.ctl.lock().expect("turn lock");
        if attempt != c.attempt || c.sink.is_none() {
            return;
        }
        match ev {
            BrainEvent::Delta(t) => {
                if !c.answered {
                    c.answered = true;
                    if !kind.is_claude()
                        && let Some(fb) = c.reason
                        && self.router.take_notice()
                    {
                        log::info!("router: telling the owner once ({:?})", fb.why);
                        c.send(BrainEvent::Notice(fb));
                    }
                }
                c.send(BrainEvent::Delta(t));
            }
            BrainEvent::Done(d) => {
                self.router.note_success(idx, &d, (self.router.clock)());
                c.finish(BrainEvent::Done(d));
            }
            BrainEvent::Failed(Failure::Cancelled { partial }) => {
                c.finish(Failure::Cancelled { partial }.into());
            }
            BrainEvent::Failed(f) if c.answered || c.cancelled => {
                // Mid-answer: keep what was said; no second voice.
                c.finish(f.into());
            }
            BrainEvent::Failed(f) => {
                log::info!(
                    "router: {} failed before answering: {}",
                    kind.name(),
                    crate::failure_log(&f)
                );
                c.current = None;
                drop(c);
                self.failed_before_answer(idx, f);
                // Off this provider's thread, which may still hold its own locks.
                let me = self.clone();
                std::thread::spawn(move || me.try_next());
            }
            other => c.send(other),
        }
    }

    fn cancel(&self) {
        let h = {
            let mut c = self.ctl.lock().expect("turn lock");
            c.cancelled = true;
            c.current.take()
        };
        if let Some(h) = h {
            h.cancel();
        }
    }
}

impl Provider for Router {
    fn label(&self) -> String {
        let names: Vec<&str> = self.inner.lanes.iter().map(|l| l.kind.name()).collect();
        format!("router ({})", names.join(", then "))
    }

    fn start(&self, prompt: String, sink: Sink) -> Result<TurnHandle, Failure> {
        let now = (self.inner.clock)();
        let plan = self.inner.plan(now);
        if plan.steps.is_empty() {
            return Err(plan
                .refusal
                .unwrap_or_else(|| Failure::NotInstalled("no brain lane is set up".into())));
        }
        let turn = Arc::new(Turn {
            router: self.inner.clone(),
            prompt,
            steps: plan.steps,
            ctl: Mutex::new(Ctl {
                sink: Some(sink),
                next: 0,
                attempt: 0,
                current: None,
                cancelled: false,
                answered: false,
                reason: plan.skipped,
                first_failure: None,
            }),
        });
        turn.try_next();
        let t = turn.clone();
        Ok(TurnHandle::new(Box::new(move || t.cancel())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Usage;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::mpsc;

    /// What a fake lane does with a turn.
    #[derive(Clone)]
    enum Script {
        Answer(&'static str),
        Fail(Failure),
        /// Some words, then a failure.
        Drop(&'static str, Failure),
        /// Never answers until cancelled.
        Hang,
        /// `start` itself fails.
        Refuse(Failure),
    }

    struct FakeLane {
        name: &'static str,
        script: Mutex<Script>,
        available: Mutex<bool>,
        starts: AtomicU64,
        limits: Mutex<Option<Limits>>,
    }

    impl FakeLane {
        fn new(name: &'static str, script: Script) -> Arc<Self> {
            Arc::new(Self {
                name,
                script: Mutex::new(script),
                available: Mutex::new(true),
                starts: AtomicU64::new(0),
                limits: Mutex::new(None),
            })
        }
        fn set(&self, s: Script) {
            *self.script.lock().unwrap() = s;
        }
        fn starts(&self) -> u64 {
            self.starts.load(Ordering::SeqCst)
        }
    }

    impl Provider for FakeLane {
        fn label(&self) -> String {
            self.name.into()
        }
        fn available(&self) -> Result<(), String> {
            if *self.available.lock().unwrap() {
                Ok(())
            } else {
                Err("not set up".into())
            }
        }
        fn start(&self, _prompt: String, mut sink: Sink) -> Result<TurnHandle, Failure> {
            self.starts.fetch_add(1, Ordering::SeqCst);
            let script = self.script.lock().unwrap().clone();
            let limits = self.limits.lock().unwrap().clone();
            let model = self.name.to_owned();
            let (ctx, crx) = mpsc::channel::<()>();
            if let Script::Refuse(f) = script {
                return Err(f);
            }
            std::thread::spawn(move || {
                let done = |text: &str| {
                    BrainEvent::Done(TurnDone {
                        text: text.into(),
                        model: model.clone(),
                        usage: Usage::default(),
                        cost_usd: 0.0,
                        first_word_ms: 1,
                        total_ms: 2,
                        limits: limits.clone(),
                    })
                };
                sink(BrainEvent::Started {
                    model: model.clone(),
                });
                match script {
                    Script::Answer(t) => {
                        sink(BrainEvent::Delta(t.into()));
                        sink(done(t));
                    }
                    Script::Fail(f) => sink(BrainEvent::Failed(f)),
                    Script::Drop(t, f) => {
                        sink(BrainEvent::Delta(t.into()));
                        sink(BrainEvent::Failed(f));
                    }
                    Script::Hang => {
                        let _ = crx.recv();
                        sink(BrainEvent::Failed(Failure::Cancelled {
                            partial: String::new(),
                        }));
                    }
                    Script::Refuse(_) => unreachable!(),
                }
            });
            Ok(TurnHandle::new(Box::new(move || {
                let _ = ctx.send(());
            })))
        }
    }

    struct Rig {
        router: Router,
        claude: Arc<FakeLane>,
        local: Arc<FakeLane>,
        now: Arc<AtomicU64>,
    }

    const T0: u64 = 1_796_400_000_000;

    fn rig(claude: Script, local: Script) -> Rig {
        let claude = FakeLane::new("Claude (haiku)", claude);
        let local = FakeLane::new("Local (test)", local);
        let now = Arc::new(AtomicU64::new(T0));
        let n = now.clone();
        let router = Router::new(
            vec![
                Lane {
                    kind: LaneKind::ClaudePlan,
                    provider: claude.clone(),
                },
                Lane {
                    kind: LaneKind::Local,
                    provider: local.clone(),
                },
            ],
            RouterConfig::default(),
            Arc::new(move || n.load(Ordering::SeqCst)),
        );
        Rig {
            router,
            claude,
            local,
            now,
        }
    }

    impl Rig {
        /// One turn to its end: every event, in order.
        fn turn(&self) -> Vec<BrainEvent> {
            let (tx, rx) = mpsc::channel();
            match self
                .router
                .start("q".into(), Box::new(move |ev| tx.send(ev).unwrap()))
            {
                Ok(_h) => {
                    let mut out = Vec::new();
                    loop {
                        let ev = rx.recv_timeout(Duration::from_secs(5)).expect("an event");
                        let end = matches!(ev, BrainEvent::Done(_) | BrainEvent::Failed(_));
                        out.push(ev);
                        if end {
                            return out;
                        }
                    }
                }
                Err(f) => vec![BrainEvent::Failed(f)],
            }
        }
        fn advance(&self, ms: u64) {
            self.now.fetch_add(ms, Ordering::SeqCst);
        }
    }

    fn answered_by(evs: &[BrainEvent]) -> Option<String> {
        match evs.last() {
            Some(BrainEvent::Done(d)) => Some(d.model.clone()),
            _ => None,
        }
    }

    fn notice(evs: &[BrainEvent]) -> Option<Fallback> {
        evs.iter().find_map(|e| match e {
            BrainEvent::Notice(f) => Some(*f),
            _ => None,
        })
    }

    fn text(evs: &[BrainEvent]) -> String {
        evs.iter()
            .filter_map(|e| match e {
                BrainEvent::Delta(t) => Some(t.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn claude_answers_when_it_can() {
        let r = rig(Script::Answer("51."), Script::Answer("local"));
        let evs = r.turn();
        assert_eq!(answered_by(&evs).as_deref(), Some("Claude (haiku)"));
        assert_eq!(r.local.starts(), 0);
        assert!(notice(&evs).is_none());
        assert!(matches!(
            evs[0],
            BrainEvent::Lane {
                kind: LaneKind::ClaudePlan,
                ..
            }
        ));
    }

    #[test]
    fn no_network_falls_to_local_with_one_notice() {
        let r = rig(
            Script::Fail(Failure::Crashed("connection refused".into())),
            Script::Answer("Fifty-one."),
        );
        let evs = r.turn();
        assert_eq!(answered_by(&evs).as_deref(), Some("Local (test)"));
        let n = notice(&evs).expect("told once");
        assert_eq!(n.why, FallbackWhy::Unreachable);
        // The notice comes just before the first word, after the local lane started.
        let lanes: Vec<LaneKind> = evs
            .iter()
            .filter_map(|e| match e {
                BrainEvent::Lane { kind, .. } => Some(*kind),
                _ => None,
            })
            .collect();
        assert_eq!(lanes, [LaneKind::ClaudePlan, LaneKind::Local]);
        let pos_notice = evs
            .iter()
            .position(|e| matches!(e, BrainEvent::Notice(_)))
            .unwrap();
        let pos_delta = evs
            .iter()
            .position(|e| matches!(e, BrainEvent::Delta(_)))
            .unwrap();
        assert_eq!(pos_notice + 1, pos_delta);
        // Claude rests 2 minutes: the next turn goes straight to local, without a notice.
        let evs = r.turn();
        assert_eq!(answered_by(&evs).as_deref(), Some("Local (test)"));
        assert_eq!(r.claude.starts(), 1);
        assert!(notice(&evs).is_none());
        // After the rest, Claude is tried again; it is back, and says nothing about it.
        r.claude.set(Script::Answer("51."));
        r.advance(2 * 60_000 + 1);
        let evs = r.turn();
        assert_eq!(answered_by(&evs).as_deref(), Some("Claude (haiku)"));
        assert!(notice(&evs).is_none());
        assert_eq!(r.router.notices(), 1);
    }

    #[test]
    fn a_limit_hit_rests_until_the_reset_and_tells_once() {
        let reset_s = (T0 + 3 * 3_600_000) / 1000;
        let r = rig(
            Script::Fail(Failure::Limit {
                resets_at: Some(reset_s),
                message: "You've hit your limit".into(),
            }),
            Script::Answer("local answer"),
        );
        for i in 0..10 {
            let evs = r.turn();
            assert_eq!(
                answered_by(&evs).as_deref(),
                Some("Local (test)"),
                "turn {i}"
            );
            if i == 0 {
                assert_eq!(
                    notice(&evs),
                    Some(Fallback {
                        why: FallbackWhy::Limit,
                        until_ms: Some(reset_s * 1000)
                    })
                );
            } else {
                assert!(notice(&evs).is_none(), "turn {i} told again");
            }
            r.advance(10 * 60_000);
        }
        assert_eq!(
            r.claude.starts(),
            1,
            "resting: not asked again before the reset"
        );
        assert_eq!(r.router.notices(), 1, "told exactly once");
        let st = r.router.status();
        assert_eq!(st.next.as_ref().map(|n| n.0), Some(LaneKind::Local));
        assert_eq!(st.claude_rest.map(|r| r.why), Some(FallbackWhy::Limit));
        // Past the reset: back to Claude by itself.
        r.claude.set(Script::Answer("51."));
        r.now.store(reset_s * 1000 + 1, Ordering::SeqCst);
        let evs = r.turn();
        assert_eq!(answered_by(&evs).as_deref(), Some("Claude (haiku)"));
        assert!(r.router.status().claude_rest.is_none());
    }

    #[test]
    fn a_limit_without_a_time_backs_off_15_minutes_doubling_to_an_hour() {
        let r = rig(
            Script::Fail(Failure::Limit {
                resets_at: None,
                message: "x".into(),
            }),
            Script::Answer("local"),
        );
        let mut rests = Vec::new();
        for _ in 0..4 {
            r.turn();
            let rest = r.router.status().claude_rest.unwrap();
            rests.push((rest.until_ms - r.now.load(Ordering::SeqCst)) / 60_000);
            r.now.store(rest.until_ms + 1, Ordering::SeqCst);
        }
        assert_eq!(rests, [15, 30, 60, 60]);
    }

    #[test]
    fn a_slow_first_word_moves_to_the_next_lane() {
        let r = rig(Script::Fail(Failure::NoAnswer), Script::Answer("local"));
        let evs = r.turn();
        assert_eq!(answered_by(&evs).as_deref(), Some("Local (test)"));
        assert_eq!(notice(&evs).unwrap().why, FallbackWhy::Unreachable);
    }

    #[test]
    fn a_mid_answer_drop_keeps_what_was_said_and_does_not_fall_back() {
        let r = rig(
            Script::Drop("Seventeen times ", Failure::Crashed("broke".into())),
            Script::Answer("local"),
        );
        let evs = r.turn();
        assert!(matches!(
            evs.last(),
            Some(BrainEvent::Failed(Failure::Crashed(_)))
        ));
        assert_eq!(text(&evs), "Seventeen times ");
        assert_eq!(r.local.starts(), 0, "no second voice");
    }

    #[test]
    fn the_share_guard_leaves_the_rest_of_the_plan() {
        let r = rig(Script::Answer("51."), Script::Answer("local"));
        let resets = (T0 + 3_600_000) / 1000;
        *r.claude.limits.lock().unwrap() = Some(Limits {
            status: "allowed_warning".into(),
            five_hour: Some(0.83),
            seven_day: Some(0.4),
            five_hour_resets_at: Some(resets),
            ..Limits::default()
        });
        // The answer that reports 83% still comes from Claude.
        assert_eq!(answered_by(&r.turn()).as_deref(), Some("Claude (haiku)"));
        // The next goes to local, with one notice, until the window resets.
        let evs = r.turn();
        assert_eq!(answered_by(&evs).as_deref(), Some("Local (test)"));
        assert_eq!(
            notice(&evs),
            Some(Fallback {
                why: FallbackWhy::Guard,
                until_ms: Some(resets * 1000)
            })
        );
        assert!(notice(&r.turn()).is_none());
        assert_eq!(r.claude.starts(), 1);
        r.now.store(resets * 1000 + 1, Ordering::SeqCst);
        assert_eq!(answered_by(&r.turn()).as_deref(), Some("Claude (haiku)"));
    }

    #[test]
    fn the_weekly_share_counts_too_and_shares_above_one_turn_the_guard_off() {
        let r = rig(Script::Answer("51."), Script::Answer("local"));
        let limits = Limits {
            five_hour: Some(0.1),
            seven_day: Some(0.92),
            seven_day_resets_at: Some((T0 + 86_400_000) / 1000),
            ..Limits::default()
        };
        r.router.set_reading(Reading {
            limits: limits.clone(),
            at_ms: T0,
        });
        assert_eq!(answered_by(&r.turn()).as_deref(), Some("Local (test)"));
        let cfg = RouterConfig {
            seven_day_share: 1.5,
            ..RouterConfig::default()
        };
        let reading = Reading { limits, at_ms: T0 };
        assert_eq!(guard_until(Some(&reading), &cfg, T0), None);
        // A reading with no reset time counts for 15 minutes, then the plan is asked again.
        let old = Reading {
            limits: Limits {
                five_hour: Some(0.95),
                ..Limits::default()
            },
            at_ms: T0,
        };
        let d = RouterConfig::default();
        assert_eq!(
            guard_until(Some(&old), &d, T0 + 60_000),
            Some(T0 + 15 * 60_000)
        );
        assert_eq!(guard_until(Some(&old), &d, T0 + 16 * 60_000), None);
    }

    #[test]
    fn without_a_local_model_the_guard_does_not_strike_him_dumb() {
        let r = rig(Script::Answer("51."), Script::Answer("local"));
        *r.local.available.lock().unwrap() = false;
        r.router.set_reading(Reading {
            limits: Limits {
                five_hour: Some(0.95),
                five_hour_resets_at: Some((T0 + 3_600_000) / 1000),
                ..Limits::default()
            },
            at_ms: T0,
        });
        assert_eq!(answered_by(&r.turn()).as_deref(), Some("Claude (haiku)"));
        // But a spent plan with nothing to fall to says so at once, without asking.
        r.claude.set(Script::Fail(Failure::Limit {
            resets_at: Some((T0 + 3_600_000) / 1000),
            message: "x".into(),
        }));
        r.turn();
        let evs = r.turn();
        assert!(matches!(
            evs.last(),
            Some(BrainEvent::Failed(Failure::Limit {
                resets_at: Some(_),
                ..
            }))
        ));
        assert_eq!(r.claude.starts(), 2);
    }

    #[test]
    fn when_every_lane_fails_the_first_failure_is_reported() {
        let r = rig(
            Script::Fail(Failure::NotSignedIn("x".into())),
            Script::Refuse(Failure::Crashed("did not load".into())),
        );
        let evs = r.turn();
        assert!(matches!(
            evs.last(),
            Some(BrainEvent::Failed(Failure::NotSignedIn(_)))
        ));
        assert_eq!(
            r.router.notices(),
            0,
            "nothing answered, so nothing to tell"
        );
    }

    #[test]
    fn cancel_stops_the_lane_in_use() {
        let r = rig(Script::Hang, Script::Answer("local"));
        let (tx, rx) = mpsc::channel();
        let h = r
            .router
            .start("q".into(), Box::new(move |ev| tx.send(ev).unwrap()))
            .unwrap();
        std::thread::sleep(Duration::from_millis(50));
        h.cancel();
        let mut last = None;
        while let Ok(ev) = rx.recv_timeout(Duration::from_secs(2)) {
            last = Some(ev);
        }
        assert!(matches!(
            last,
            Some(BrainEvent::Failed(Failure::Cancelled { .. }))
        ));
        assert_eq!(r.local.starts(), 0);
    }

    #[test]
    fn the_order_can_put_local_first() {
        let claude = FakeLane::new("Claude (haiku)", Script::Answer("51."));
        let local = FakeLane::new("Local (test)", Script::Answer("local"));
        let router = Router::new(
            vec![
                Lane {
                    kind: LaneKind::Local,
                    provider: local.clone(),
                },
                Lane {
                    kind: LaneKind::ClaudePlan,
                    provider: claude.clone(),
                },
            ],
            RouterConfig::default(),
            Arc::new(|| T0),
        );
        let (tx, rx) = mpsc::channel();
        let _h = router
            .start("q".into(), Box::new(move |ev| tx.send(ev).unwrap()))
            .unwrap();
        let mut evs = Vec::new();
        while let Ok(ev) = rx.recv_timeout(Duration::from_secs(2)) {
            let end = matches!(ev, BrainEvent::Done(_));
            evs.push(ev);
            if end {
                break;
            }
        }
        assert_eq!(answered_by(&evs).as_deref(), Some("Local (test)"));
        assert!(
            notice(&evs).is_none(),
            "the user's own choice needs no notice"
        );
        assert_eq!(claude.starts(), 0);
    }

    #[test]
    fn local_only_never_tries_claude_but_the_local_lane_answers() {
        let r = rig(Script::Answer("51."), Script::Answer("local"));
        r.router.set_local_only(true);
        let evs = r.turn();
        assert_eq!(answered_by(&evs).as_deref(), Some("Local (test)"));
        assert!(
            notice(&evs).is_none(),
            "the user's own choice needs no notice"
        );
        assert_eq!(r.claude.starts(), 0);
        let st = r.router.status();
        assert!(st.local_only);
        assert_eq!(st.next.map(|(k, _)| k), Some(LaneKind::Local));
        // With no local model there is nothing to answer, and still no Claude.
        *r.local.available.lock().unwrap() = false;
        let evs = r.turn();
        assert!(matches!(evs.last(), Some(BrainEvent::Failed(_))), "{evs:?}");
        assert_eq!(r.claude.starts(), 0);
        assert_eq!(r.router.status().next, None);
        // Off again: Claude first, as before.
        *r.local.available.lock().unwrap() = true;
        r.router.set_local_only(false);
        let evs = r.turn();
        assert_eq!(answered_by(&evs).as_deref(), Some("Claude (haiku)"));
        assert_eq!(r.claude.starts(), 1);
    }

    #[test]
    fn lane_names_parse() {
        assert_eq!(LaneKind::parse("Claude"), Some(LaneKind::ClaudePlan));
        assert_eq!(LaneKind::parse("claude-api"), Some(LaneKind::ClaudeApi));
        assert_eq!(LaneKind::parse(" local "), Some(LaneKind::Local));
        assert_eq!(LaneKind::parse("ollama"), None);
        for k in [LaneKind::ClaudePlan, LaneKind::ClaudeApi, LaneKind::Local] {
            assert_eq!(LaneKind::parse(k.name()), Some(k));
            assert_eq!(LaneKind::parse(k.ledger_name()), Some(k));
        }
    }

    #[test]
    fn the_ledger_seeds_the_reading() {
        let dir = std::env::temp_dir().join(format!("ms-router-ledger-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("ledger.jsonl");
        std::fs::write(
            &p,
            "{\"t\":1,\"lane\":\"claude-plan\",\"outcome\":\"done\",\"five_hour\":0.5,\"seven_day\":0.1}\n\
             {\"t\":2,\"lane\":\"claude-plan\",\"outcome\":\"done\",\"five_hour\":0.85,\"seven_day\":0.2,\"five_hour_resets\":99}\n\
             {\"t\":3,\"lane\":\"local\",\"outcome\":\"done\"}\n",
        )
        .unwrap();
        let r = last_reading(&p).unwrap();
        assert_eq!(r.at_ms, 2);
        assert_eq!(r.limits.five_hour, Some(0.85));
        assert_eq!(r.limits.five_hour_resets_at, Some(99));
        assert!(last_reading(&dir.join("none.jsonl")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
