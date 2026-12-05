//! Timers and reminders (standalone plan, milestone 4): the list the core keeps, saved to
//! `%LOCALAPPDATA%\MachineSpirit\brain\reminders.json` so they survive a restart, and the
//! local-time words he reads them back with.
//!
//! Times are Unix ms (wall clock), so a reminder set for 17:30 fires at 17:30 even across
//! a restart. A timer is a length of time, so when the PC's clock is changed the core moves
//! timers by the same jump ([`Reminders::shift_timers`]) and they still end on time.
//!
//! Plain Rust with no clock: the local time comes in as an offset function
//! ([`LocalOffset`], Windows' own time zone rules in the app, UTC in tests).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::rules::{Day, Half, Kinds};

/// Local time minus UTC at a Unix ms time, in ms.
pub type LocalOffset = fn(u64) -> i64;

/// UTC: for tests and before the app sets Windows' rules.
pub fn utc(_wall: u64) -> i64 {
    0
}

const MIN: u64 = 60_000;
const HOUR: u64 = 60 * MIN;
const DAY: u64 = 24 * HOUR;

/// At most this many waiting at once.
pub const MAX_PENDING: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Timer,
    Reminder,
}

/// One timer or reminder that has not fired.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reminder {
    pub id: u64,
    pub kind: Kind,
    /// When it fires (Unix ms).
    pub due_ms: u64,
    /// When it was set (Unix ms).
    pub set_ms: u64,
    /// A reminder's words said back ("call your mum"), or a timer's label ("pasta"). May be
    /// empty. Secrets are taken out before it is kept.
    #[serde(default)]
    pub text: String,
    /// A timer's length.
    #[serde(default)]
    pub length_ms: u64,
}

impl Reminder {
    /// "your 2 minute timer", "your pasta timer", "your reminder to call your mum".
    pub fn name(&self) -> String {
        match self.kind {
            Kind::Timer if !self.text.is_empty() => format!("your {} timer", self.text),
            Kind::Timer => format!(
                "your {} timer",
                duration_words(self.length_ms)
                    .replace("seconds", "second")
                    .replace("minutes", "minute")
                    .replace("hours", "hour")
                    .replace("days", "day")
            ),
            Kind::Reminder if !self.text.is_empty() => format!("your reminder to {}", self.text),
            Kind::Reminder => "your reminder".into(),
        }
    }

    /// What he says when it fires; `late` when it came due while he was off.
    pub fn fired_text(&self, late: bool, off: LocalOffset) -> String {
        let at = hhmm(self.due_ms, off);
        let s = match (self.kind, late) {
            (Kind::Timer, false) => format!("{} is done.", capital(&self.name())),
            (Kind::Timer, true) => {
                format!("{} ended at {at}, while I was away.", capital(&self.name()))
            }
            (Kind::Reminder, false) if self.text.is_empty() => "Your reminder is due.".into(),
            (Kind::Reminder, false) => format!("Reminder: {}.", self.text),
            (Kind::Reminder, true) if self.text.is_empty() => {
                format!("Your reminder for {at} came due while I was away.")
            }
            (Kind::Reminder, true) => {
                format!("Reminder from {at}, while I was away: {}.", self.text)
            }
        };
        fit(&s)
    }
}

/// Within the slate's 300 characters.
pub fn fit(s: &str) -> String {
    if s.chars().count() <= ms_protocol::MAX_TEXT_CHARS {
        return s.to_owned();
    }
    let mut t: String = s.chars().take(ms_protocol::MAX_TEXT_CHARS - 1).collect();
    t.push('…');
    t
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// The waiting timers and reminders.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reminders {
    #[serde(default)]
    next_id: u64,
    #[serde(default)]
    items: Vec<Reminder>,
}

impl Reminders {
    pub fn items(&self) -> &[Reminder] {
        &self.items
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Adds one; `None` when [`MAX_PENDING`] are already waiting.
    pub fn add(
        &mut self,
        kind: Kind,
        due_ms: u64,
        set_ms: u64,
        text: String,
        length_ms: u64,
    ) -> Option<Reminder> {
        if self.items.len() >= MAX_PENDING {
            return None;
        }
        self.next_id += 1;
        let r = Reminder {
            id: self.next_id,
            kind,
            due_ms,
            set_ms,
            text,
            length_ms,
        };
        self.items.push(r.clone());
        self.items.sort_by_key(|r| (r.due_ms, r.id));
        Some(r)
    }

    /// The earliest due time.
    pub fn next_due(&self) -> Option<u64> {
        self.items.first().map(|r| r.due_ms)
    }

    /// Takes out every one due at `wall`, oldest first.
    pub fn take_due(&mut self, wall: u64) -> Vec<Reminder> {
        let n = self.items.iter().take_while(|r| r.due_ms <= wall).count();
        self.items.drain(..n).collect()
    }

    /// Cancels and returns: all of a kind, or the ones whose words contain `about`, or
    /// (with neither) the one set last.
    pub fn cancel(&mut self, what: Kinds, all: bool, about: &str) -> Vec<Reminder> {
        let kind_ok = |r: &Reminder| match what {
            Kinds::Timers => r.kind == Kind::Timer,
            Kinds::Reminders => r.kind == Kind::Reminder,
            Kinds::Both => true,
        };
        let about = about.trim().to_lowercase();
        let about = about
            .strip_prefix("the ")
            .or_else(|| about.strip_prefix("my "))
            .unwrap_or(&about)
            .to_owned();
        let picked: Vec<u64> = if !about.is_empty() {
            let mine = about.replace("my ", "your ");
            self.items
                .iter()
                .filter(|r| kind_ok(r))
                .filter(|r| {
                    let t = r.text.to_lowercase();
                    t.contains(&about) || t.contains(&mine)
                })
                .map(|r| r.id)
                .take(if all { usize::MAX } else { 1 })
                .collect()
        } else if all {
            self.items
                .iter()
                .filter(|r| kind_ok(r))
                .map(|r| r.id)
                .collect()
        } else {
            self.items
                .iter()
                .filter(|r| kind_ok(r))
                .max_by_key(|r| (r.set_ms, r.id))
                .map(|r| vec![r.id])
                .unwrap_or_default()
        };
        let mut out = Vec::new();
        self.items.retain(|r| {
            if picked.contains(&r.id) {
                out.push(r.clone());
                false
            } else {
                true
            }
        });
        out
    }

    /// Moves every timer by `delta` ms (the PC's clock jumped by that much): a timer is a
    /// length of time, so it still ends when it should. Reminders stay at their time of day.
    pub fn shift_timers(&mut self, delta: i64) -> bool {
        let mut any = false;
        for r in self.items.iter_mut().filter(|r| r.kind == Kind::Timer) {
            r.due_ms = (r.due_ms as i64 + delta).max(0) as u64;
            r.set_ms = (r.set_ms as i64 + delta).max(0) as u64;
            any = true;
        }
        self.items.sort_by_key(|r| (r.due_ms, r.id));
        any
    }

    /// Forgets every one (tests).
    pub fn clear(&mut self) {
        self.items.clear();
    }
}

/// `brain\reminders.json` under the companion's folder.
pub fn path(home: &Path) -> PathBuf {
    home.join("brain").join("reminders.json")
}

/// Reads the file; a missing or broken one is an empty list (a broken one is kept aside as
/// `reminders.json.bad`).
pub fn load(path: &Path) -> Reminders {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Reminders::default();
    };
    match serde_json::from_str::<Reminders>(&text) {
        Ok(mut r) => {
            r.items.sort_by_key(|r| (r.due_ms, r.id));
            r.next_id = r
                .next_id
                .max(r.items.iter().map(|i| i.id).max().unwrap_or(0));
            r
        }
        Err(e) => {
            log::error!(
                "{} does not parse ({e}); starting with no reminders",
                path.display()
            );
            let _ = std::fs::rename(path, path.with_extension("json.bad"));
            Reminders::default()
        }
    }
}

pub fn save(path: &Path, r: &Reminders) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let body = serde_json::to_string_pretty(r).map_err(std::io::Error::other)?;
    crate::settings::write_atomic(path, &body)
}

// ---- local time, in plain arithmetic ----

/// Days since 1970-01-01 to (year, month, day). (Howard Hinnant's civil-from-days.)
pub fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// (year, month, day) to days since 1970-01-01.
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

const WEEKDAYS: [&str; 7] = [
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

fn local_ms(wall: u64, off: LocalOffset) -> i64 {
    wall as i64 + off(wall)
}

/// The Unix ms time of a local time given in "local ms" (local wall time counted as if it
/// were UTC).
pub fn wall_of_local(local: i64, off: LocalOffset) -> u64 {
    let guess = (local - off(local.max(0) as u64)).max(0) as u64;
    (local - off(guess)).max(0) as u64
}

/// "17:30".
pub fn hhmm(wall: u64, off: LocalOffset) -> String {
    let m = local_ms(wall, off).rem_euclid(DAY as i64) / MIN as i64;
    format!("{:02}:{:02}", m / 60, m % 60)
}

/// "Saturday 5 December 2026".
pub fn date_words(wall: u64, off: LocalOffset) -> String {
    let days = local_ms(wall, off).div_euclid(DAY as i64);
    let (y, m, d) = civil(days);
    format!(
        "{} {d} {} {y}",
        WEEKDAYS[days.rem_euclid(7) as usize],
        MONTHS[(m - 1) as usize]
    )
}

/// "17:30" today, "tomorrow at 09:00", "Monday at 17:00" within the week, else "7
/// December at 17:00".
pub fn when_words(due: u64, now: u64, off: LocalOffset) -> String {
    let (dd, nd) = (
        local_ms(due, off).div_euclid(DAY as i64),
        local_ms(now, off).div_euclid(DAY as i64),
    );
    let t = hhmm(due, off);
    match dd - nd {
        0 => t,
        1 => format!("tomorrow at {t}"),
        2..=6 => format!("{} at {t}", WEEKDAYS[dd.rem_euclid(7) as usize]),
        _ => {
            let (_, m, d) = civil(dd);
            format!("{d} {} at {t}", MONTHS[(m - 1) as usize])
        }
    }
}

/// "2 minutes", "1 hour 30 minutes", "45 seconds", "1 minute 30 seconds", "2 days 3 hours".
pub fn duration_words(ms: u64) -> String {
    let secs = (ms + 500) / 1000;
    let unit = |n: u64, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    let (d, h, m, s) = (
        secs / 86_400,
        (secs / 3600) % 24,
        (secs / 60) % 60,
        secs % 60,
    );
    let mut parts = Vec::new();
    if d > 0 {
        parts.push(unit(d, "day"));
    }
    if h > 0 {
        parts.push(unit(h, "hour"));
    }
    if m > 0 && d == 0 {
        parts.push(unit(m, "minute"));
    }
    if s > 0 && d == 0 && h == 0 {
        parts.push(unit(s, "second"));
    }
    if parts.is_empty() {
        return "0 seconds".into();
    }
    parts.truncate(2);
    parts.join(" ")
}

/// The moment a time of day means, after `now`: "at 5" is the next 5:00 or 17:00, "at 9
/// tomorrow" is tomorrow; `None` when today's time has already passed ("tonight at 8" at
/// 21:00).
pub fn resolve_at(
    hour: u32,
    minute: u32,
    day: Day,
    half: Half,
    now: u64,
    off: LocalOffset,
) -> Option<u64> {
    let local_now = local_ms(now, off);
    let today = local_now.div_euclid(DAY as i64) * DAY as i64;
    let hours: Vec<u32> = match half {
        Half::Am => vec![hour % 12],
        Half::Pm => vec![hour % 12 + 12],
        Half::Unknown if hour == 0 || hour > 12 => vec![hour],
        // Tomorrow, an hour without am or pm is read the way people mean it: 7 to 11 in
        // the morning, 12 at noon, 1 to 6 in the afternoon.
        Half::Unknown if day == Day::Tomorrow => vec![if (7..=12).contains(&hour) {
            hour
        } else {
            hour % 12 + 12
        }],
        Half::Unknown => vec![hour % 12, hour % 12 + 12],
    };
    let at = |base: i64, h: u32| base + (h as i64 * 60 + minute as i64) * MIN as i64;
    let soon = local_now + 30_000;
    let local = match day {
        Day::Tomorrow => hours.iter().map(|&h| at(today + DAY as i64, h)).min()?,
        Day::Today => hours
            .iter()
            .map(|&h| at(today, h))
            .filter(|&t| t > soon)
            .min()?,
        Day::Next => [today, today + DAY as i64]
            .iter()
            .flat_map(|&b| hours.iter().map(move |&h| at(b, h)))
            .filter(|&t| t > soon)
            .min()?,
    };
    Some(wall_of_local(local, off))
}

/// The answer of the time-working-out call: `2026-12-11 17:00 | call your mum`, or
/// `NONE`. Returns the moment and the words.
pub fn parse_when_answer(answer: &str, off: LocalOffset) -> Option<(u64, String)> {
    let line = answer.lines().map(str::trim).find(|l| !l.is_empty())?;
    let line = line.trim_matches('`').trim();
    if line.eq_ignore_ascii_case("none") {
        return None;
    }
    let (when, what) = match line.split_once('|') {
        Some((a, b)) => (a.trim(), b.trim()),
        None => (line, ""),
    };
    let (date, time) = when.split_once([' ', 'T'])?;
    let mut d = date.split('-');
    let (y, m, dd) = (
        d.next()?.parse::<i64>().ok()?,
        d.next()?.parse::<u32>().ok()?,
        d.next()?.parse::<u32>().ok()?,
    );
    let (h, mi) = time.trim().split_once(':')?;
    let (h, mi) = (h.parse::<u32>().ok()?, mi.get(..2)?.parse::<u32>().ok()?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&dd) || h > 23 || mi > 59 {
        return None;
    }
    let local = days_from_civil(y, m, dd) * DAY as i64 + (h as i64 * 60 + mi as i64) * MIN as i64;
    let what: String = what.trim_end_matches('.').chars().take(160).collect();
    Some((wall_of_local(local, off), what))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-05 13:20 UTC, a Saturday.
    const NOW: u64 = 1_796_428_800_000 + 13 * HOUR + 20 * MIN;

    fn plus_one(_w: u64) -> i64 {
        HOUR as i64
    }

    #[test]
    fn civil_dates_round_trip() {
        assert_eq!(civil(0), (1970, 1, 1));
        let d = days_from_civil(2026, 12, 5);
        assert_eq!(civil(d), (2026, 12, 5));
        assert_eq!(d * DAY as i64, 1_796_428_800_000);
        assert_eq!(date_words(NOW, utc), "Saturday 5 December 2026");
        assert_eq!(hhmm(NOW, utc), "13:20");
        assert_eq!(hhmm(NOW, plus_one), "14:20");
    }

    #[test]
    fn times_of_day_mean_the_next_one() {
        let at = |h, m, day, half| {
            resolve_at(h, m, day, half, NOW, utc).map(|w| (hhmm(w, utc), when_words(w, NOW, utc)))
        };
        assert_eq!(at(5, 0, Day::Next, Half::Unknown).unwrap().0, "17:00");
        assert_eq!(at(9, 0, Day::Next, Half::Unknown).unwrap().0, "21:00");
        assert_eq!(at(14, 30, Day::Next, Half::Unknown).unwrap().1, "14:30");
        assert_eq!(
            at(13, 0, Day::Next, Half::Unknown).unwrap().1,
            "tomorrow at 13:00"
        );
        assert_eq!(
            at(9, 0, Day::Next, Half::Am).unwrap().1,
            "tomorrow at 09:00"
        );
        assert_eq!(
            at(9, 0, Day::Tomorrow, Half::Unknown).unwrap().1,
            "tomorrow at 09:00"
        );
        assert_eq!(
            at(5, 0, Day::Tomorrow, Half::Unknown).unwrap().1,
            "tomorrow at 17:00"
        );
        assert_eq!(at(8, 0, Day::Today, Half::Pm).unwrap().1, "20:00");
        assert_eq!(
            at(11, 0, Day::Today, Half::Am),
            None,
            "already passed today"
        );
        assert_eq!(
            at(12, 0, Day::Next, Half::Pm).unwrap().1,
            "tomorrow at 12:00"
        );
        assert_eq!(
            at(0, 0, Day::Next, Half::Am).unwrap().1,
            "tomorrow at 00:00"
        );
        // In a time zone an hour ahead, "at 5" is 17:00 local, 16:00 UTC.
        let w = resolve_at(5, 0, Day::Next, Half::Pm, NOW, plus_one).unwrap();
        assert_eq!(
            (hhmm(w, plus_one), hhmm(w, utc)),
            ("17:00".into(), "16:00".into())
        );
    }

    #[test]
    fn words_for_lengths_and_days() {
        assert_eq!(duration_words(2 * MIN), "2 minutes");
        assert_eq!(duration_words(90 * MIN), "1 hour 30 minutes");
        assert_eq!(duration_words(45_000), "45 seconds");
        assert_eq!(duration_words(90_000), "1 minute 30 seconds");
        assert_eq!(duration_words(DAY + 3 * HOUR + 5 * MIN), "1 day 3 hours");
        assert_eq!(when_words(NOW + 3 * DAY, NOW, utc), "Tuesday at 13:20");
        assert_eq!(when_words(NOW + 20 * DAY, NOW, utc), "25 December at 13:20");
    }

    #[test]
    fn the_model_s_answer_is_read() {
        let (w, what) = parse_when_answer("2026-12-11 17:00 | renew the car tax", utc).unwrap();
        assert_eq!(when_words(w, NOW, utc), "Friday at 17:00");
        assert_eq!(what, "renew the car tax");
        let (w, _) = parse_when_answer("`2026-12-11 17:00 | x`", plus_one).unwrap();
        assert_eq!(hhmm(w, plus_one), "17:00");
        assert!(parse_when_answer("NONE", utc).is_none());
        assert!(parse_when_answer("next friday", utc).is_none());
        assert!(parse_when_answer("2026-13-40 25:00 | x", utc).is_none());
    }

    #[test]
    fn the_list_adds_fires_cancels_and_moves_timers() {
        let mut r = Reminders::default();
        let t = r
            .add(Kind::Timer, NOW + 2 * MIN, NOW, String::new(), 2 * MIN)
            .unwrap();
        r.add(Kind::Reminder, NOW + HOUR, NOW, "call your mum".into(), 0)
            .unwrap();
        r.add(Kind::Timer, NOW + MIN, NOW + 1, "tea".into(), MIN)
            .unwrap();
        assert_eq!(r.next_due(), Some(NOW + MIN));
        assert_eq!(t.name(), "your 2 minute timer");
        assert_eq!(t.fired_text(false, utc), "Your 2 minute timer is done.");
        // A clock jump forward moves the timers, not the reminder.
        assert!(r.shift_timers(HOUR as i64));
        assert_eq!(r.next_due(), Some(NOW + HOUR));
        assert_eq!(r.items()[0].kind, Kind::Reminder);
        r.shift_timers(-(HOUR as i64));
        let due = r.take_due(NOW + MIN);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].fired_text(false, utc), "Your tea timer is done.");
        // "Cancel the timer" takes the one set last; "about" matches the words.
        r.add(Kind::Timer, NOW + 5 * MIN, NOW + 9, String::new(), 5 * MIN)
            .unwrap();
        let c = r.cancel(Kinds::Timers, false, "");
        assert_eq!(c[0].length_ms, 5 * MIN);
        let c = r.cancel(Kinds::Reminders, false, "call my mum");
        assert_eq!(c.len(), 1);
        assert_eq!(r.items().len(), 1);
        assert!(r.cancel(Kinds::Reminders, true, "").is_empty());
        assert_eq!(r.cancel(Kinds::Both, true, "").len(), 1);
        assert!(r.is_empty());
    }

    #[test]
    fn late_lines_say_when() {
        let r = Reminder {
            id: 1,
            kind: Kind::Reminder,
            due_ms: NOW,
            set_ms: NOW - HOUR,
            text: "call your mum".into(),
            length_ms: 0,
        };
        assert_eq!(r.fired_text(false, utc), "Reminder: call your mum.");
        assert_eq!(
            r.fired_text(true, utc),
            "Reminder from 13:20, while I was away: call your mum."
        );
        assert!(fit(&"x".repeat(400)).chars().count() <= ms_protocol::MAX_TEXT_CHARS);
    }

    #[test]
    fn the_file_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("ms-reminders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = dir.join("brain").join("reminders.json");
        let mut r = Reminders::default();
        r.add(Kind::Reminder, NOW + HOUR, NOW, "stretch".into(), 0)
            .unwrap();
        save(&p, &r).unwrap();
        let back = load(&p);
        assert_eq!(back, r);
        let mut back = back;
        assert_eq!(
            back.add(Kind::Timer, NOW, NOW, String::new(), 1)
                .unwrap()
                .id,
            2
        );
        std::fs::write(&p, "{ not json").unwrap();
        assert!(load(&p).is_empty());
        assert!(p.with_extension("json.bad").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
