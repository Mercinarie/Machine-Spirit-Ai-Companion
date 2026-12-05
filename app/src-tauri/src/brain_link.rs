//! The app's side of the brain (standalone plan, milestone 1): the `[brain]` settings, the
//! plan lane built from them and put behind the router with the other lanes (milestone 5,
//! `lanes`), what the companion says when the link fails, and the local time given to the
//! model. The brain itself is `crates/ms-brain`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ms_brain::claude::{ClaudeCli, ClaudeConfig, find_claude};
use ms_brain::router::{Lane, LaneKind, Router};
use ms_brain::{Brain, Failure, Files};
use serde::{Deserialize, Serialize};

/// `[brain]` in `config.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrainSettings {
    /// What the owner says goes to the brain. Off: everything goes to Orca's Home Chat, as
    /// before the brain existed.
    pub enabled: bool,
    /// Path to `claude.exe`; empty means find it (PATH, then `%USERPROFILE%\.local\bin`).
    pub claude_exe: String,
    /// The Claude Code profile folder whose login is used. Empty means Claude Code's own
    /// default (`%USERPROFILE%\.claude`). It must be signed in with the plan login
    /// (`claude auth status` shows `"authMethod": "claude.ai"`).
    pub claude_config_dir: String,
    /// Model for chat turns: an alias ("haiku", "sonnet") or a full name.
    pub model: String,
    /// Effort for chat turns: low, medium, high.
    pub effort: String,
    /// No first word in this many seconds: the turn is given up.
    pub first_word_seconds: u64,
}

impl Default for BrainSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            claude_exe: String::new(),
            claude_config_dir: String::new(),
            model: "haiku".into(),
            effort: "low".into(),
            first_word_seconds: 20,
        }
    }
}

/// The brain's folder: `%LOCALAPPDATA%\MachineSpirit\brain`.
pub fn brain_dir(home: &Path) -> PathBuf {
    home.join("brain")
}

/// The brain: the lanes in `[lanes] order` behind the router (standalone plan, milestone
/// 5), with the plan lane built from `[brain]`. `Err` when the brain is switched off or no
/// lane could be set up (the companion then says so on the first question). Claude Code
/// not being found is not an error while the local model is in the order: he answers from
/// it once it is downloaded.
pub fn open(
    home: &Path,
    s: &BrainSettings,
    lanes: &crate::lanes::LanesSettings,
    local: Option<Arc<ms_brain::local::LocalModel>>,
    now_ms: u64,
) -> Result<(Brain, Arc<Router>), String> {
    if !s.enabled {
        return Err("switched off in config.toml".into());
    }
    let files = Files::new(brain_dir(home));
    let _ = files.prepare();
    let mut built: Vec<Lane> = Vec::new();
    let mut why_not = String::new();
    // The plan lane's settings also make the small helper calls (milestone 4).
    let mut task_cfg = None;
    for kind in lanes.kinds() {
        match kind {
            LaneKind::ClaudePlan => match plan_lane(s, &files) {
                Ok((cli, cfg)) => {
                    task_cfg = Some(cfg);
                    built.push(Lane {
                        kind,
                        provider: Arc::new(cli),
                    })
                }
                Err(e) => {
                    log::warn!("brain: no plan lane: {e}");
                    why_not = e;
                }
            },
            LaneKind::Local => {
                if let Some(m) = &local {
                    built.push(Lane {
                        kind,
                        provider: m.clone(),
                    });
                }
            }
            LaneKind::ClaudeApi => {}
        }
    }
    if built.is_empty() {
        return Err(if why_not.is_empty() {
            "no lane in [lanes] order".into()
        } else {
            why_not
        });
    }
    log::info!(
        "brain: lanes {}",
        built
            .iter()
            .map(|l| l.kind.name())
            .collect::<Vec<_>>()
            .join(", then ")
    );
    let router = Arc::new(Router::new(
        built,
        lanes.router_config(),
        Arc::new(crate::shell::wall_ms),
    ));
    router.seed_from_ledger(&files.ledger());
    let redact: ms_brain::Redactor = Arc::new(|t: &str| crate::redact::redact(t).into_owned());
    let mut brain = Brain::open(files, router.clone(), redact, now_ms);
    // The carry note's rewrite and reminder times: small Haiku calls (milestone 4). They
    // go to Claude only; Local only stops them in `assistant`.
    if let Some(cfg) = task_cfg {
        brain = brain.with_tasks(crate::assistant::task_factory(cfg));
    }
    Ok((brain, router))
}

/// The plan lane: Claude Code headless on the plan login.
fn plan_lane(s: &BrainSettings, files: &Files) -> Result<(ClaudeCli, ClaudeConfig), String> {
    let exe = find_claude(&s.claude_exe).ok_or_else(|| {
        if s.claude_exe.trim().is_empty() {
            "claude.exe not found on PATH or in %USERPROFILE%\\.local\\bin".to_owned()
        } else {
            format!("claude.exe not found at {}", s.claude_exe.trim())
        }
    })?;
    let config_dir = Some(s.claude_config_dir.trim())
        .filter(|d| !d.is_empty())
        .map(PathBuf::from);
    log::info!(
        "brain: {} with model {} at {} effort, profile {}",
        exe.display(),
        s.model,
        s.effort,
        config_dir.as_ref().map_or_else(
            || "Claude Code's default".to_owned(),
            |d| d.display().to_string()
        )
    );
    let cfg = ClaudeConfig {
        exe,
        model: s.model.trim().to_owned(),
        effort: s.effort.trim().to_owned(),
        config_dir,
        workspace: files.workspace(),
        persona_file: files.persona(),
        first_word_timeout: Duration::from_secs(s.first_word_seconds.clamp(5, 120)),
        turn_timeout: Duration::from_secs(120),
    };
    let cli = ClaudeCli::new(cfg.clone());
    // The sign-in, checked once at start for the log (each turn checks it again from the
    // stream): signed in, with the plan login, and which plan. Never the e-mail address.
    match cli.auth_status() {
        Ok(a) if a.on_plan() => log::info!("brain: signed in with the plan login ({})", a.plan),
        Ok(a) if a.logged_in => log::warn!(
            "brain: signed in with {}, not a plan login; turns will be refused",
            a.method
        ),
        Ok(_) => log::warn!("brain: Claude Code is not signed in"),
        Err(e) => log::warn!("brain: could not check the sign-in: {e}"),
    }
    Ok((cli, cfg))
}

/// What he says when a turn fails, in one line (shown and spoken).
pub fn failure_line(f: &Failure) -> String {
    match f {
        Failure::NotInstalled(_) => "I cannot find Claude Code on this PC, so I have no answer.".into(),
        Failure::NotSignedIn(_) => {
            "My link to Claude is not signed in. Run claude and log in with your plan.".into()
        }
        Failure::WrongSignIn(_) => {
            "My link to Claude is signed in with a key, not your plan. I stopped before it cost anything.".into()
        }
        Failure::Limit { resets_at, .. } => match resets_at {
            Some(t) => format!(
                "My link to Claude is spent until {}.",
                local_when(t * 1000, crate::shell::wall_ms())
            ),
            None => "My link to Claude is spent for now.".into(),
        },
        Failure::NoAnswer => "My link to Claude is not answering.".into(),
        Failure::Crashed(_) | Failure::Api(_) => "My link to Claude broke off.".into(),
        Failure::Cancelled { .. } => String::new(),
    }
}

/// The local date parts of a Unix ms time.
struct Local {
    weekday: u16,
    day: u16,
    month: u16,
    year: u16,
    hour: u16,
    minute: u16,
}

fn local(unix_ms: u64) -> Option<Local> {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    let ticks = unix_ms * 10_000 + 116_444_736_000_000_000;
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    // SAFETY: plain Win32 conversions on stack values.
    unsafe {
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        let mut l: SYSTEMTIME = std::mem::zeroed();
        if FileTimeToSystemTime(&ft, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut l) == 0
        {
            return None;
        }
        Some(Local {
            weekday: l.wDayOfWeek,
            day: l.wDay,
            month: l.wMonth,
            year: l.wYear,
            hour: l.wHour,
            minute: l.wMinute,
        })
    }
}

const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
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

/// "Saturday 5 December 2026, 13:20", for the prompt.
pub fn local_time_words(unix_ms: u64) -> String {
    match local(unix_ms) {
        Some(l) => format!(
            "{} {} {} {}, {:02}:{:02}",
            WEEKDAYS[(l.weekday % 7) as usize],
            l.day,
            MONTHS[(l.month.clamp(1, 12) - 1) as usize],
            l.year,
            l.hour,
            l.minute
        ),
        None => String::new(),
    }
}

/// "15:40" today, else "Monday 17:00" within the week, else "7 December, 17:00".
pub fn local_when(unix_ms: u64, now_ms: u64) -> String {
    let (Some(t), Some(n)) = (local(unix_ms), local(now_ms)) else {
        return "later".into();
    };
    let hhmm = format!("{:02}:{:02}", t.hour, t.minute);
    let ahead = unix_ms.saturating_sub(now_ms);
    if (t.day, t.month, t.year) == (n.day, n.month, n.year) {
        hhmm
    } else if ahead < 6 * 24 * 3_600_000 {
        format!("{} {hhmm}", WEEKDAYS[(t.weekday % 7) as usize])
    } else {
        format!(
            "{} {}, {hhmm}",
            t.day,
            MONTHS[(t.month.clamp(1, 12) - 1) as usize]
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_time_reads_as_words() {
        let w = local_time_words(1_796_351_832_527);
        assert!(w.contains("2026"), "{w}");
        assert!(WEEKDAYS.iter().any(|d| w.starts_with(d)));
        assert_eq!(&w[w.len() - 3..w.len() - 2], ":");
    }

    #[test]
    fn reset_times_are_short() {
        let now = 1_796_351_832_527;
        assert_eq!(local_when(now + 60_000, now).len(), 5);
        let in_two_days = local_when(now + 2 * 24 * 3_600_000, now);
        assert!(
            WEEKDAYS.iter().any(|d| in_two_days.starts_with(d)),
            "{in_two_days}"
        );
        let far = local_when(now + 20 * 24 * 3_600_000, now);
        assert!(MONTHS.iter().any(|m| far.contains(m)), "{far}");
    }

    #[test]
    fn failures_have_one_short_line() {
        let all = [
            Failure::NotInstalled("x".into()),
            Failure::NotSignedIn("x".into()),
            Failure::WrongSignIn("ANTHROPIC_API_KEY".into()),
            Failure::Limit {
                resets_at: Some(1_796_623_200),
                message: "x".into(),
            },
            Failure::Limit {
                resets_at: None,
                message: "x".into(),
            },
            Failure::NoAnswer,
            Failure::Crashed("x".into()),
            Failure::Api("x".into()),
        ];
        for f in all {
            let l = failure_line(&f);
            assert!(
                ms_protocol::validate_text(&l).is_ok() && l.len() < 120,
                "{l}"
            );
        }
    }

    #[test]
    fn settings_default_to_haiku_at_low_effort() {
        let s = BrainSettings::default();
        assert!(s.enabled);
        assert_eq!((s.model.as_str(), s.effort.as_str()), ("haiku", "low"));
        let parsed: BrainSettings = toml::from_str("model = \"sonnet\"").unwrap();
        assert_eq!(parsed.model, "sonnet");
        assert_eq!(parsed.effort, "low");
    }
}
