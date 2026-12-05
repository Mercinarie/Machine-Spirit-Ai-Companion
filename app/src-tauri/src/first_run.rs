//! First-run checks (standalone plan, milestone 6): what a fresh PC may be missing.
//!
//! A few seconds after start, on a thread, the companion checks:
//!
//! - **WebView2**, which draws the body and the chat panel. Missing, nothing of him can
//!   show, so a Windows message box says so (at every start: there is no other way to tell).
//! - **Claude Code**: installed, signed in, and with the plan login. If not, he says how to
//!   sign in, and that the rules (timers, reminders, the time) and the local model still
//!   answer meanwhile.
//! - **A microphone**, and whether Windows lets desktop programs use it. If not, he says
//!   to type to him instead, or which switch to turn on.
//!
//! Everything is logged at every start; what he *says* is said once per version
//! (`first-run.json` in the data folder keeps which version last checked), so a problem
//! is not repeated at every login. The very first start also says hello with the keys.

use std::path::Path;
use std::time::Duration;

use ms_protocol::{Announcement, Mood, Source};
use serde::{Deserialize, Serialize};

use crate::settings::Settings;

/// `first-run.json`: the version whose first start has been checked.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Record {
    version: String,
}

const FILE: &str = "first-run.json";

/// What the Claude Code check found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Claude {
    Ready,
    NotInstalled,
    NotSignedIn,
    /// Signed in another way (an API key): his turns are refused before any cost.
    NotPlan,
    /// `claude auth status` could not be read.
    Unknown(String),
    /// The brain is off or Local only is on: Claude is not wanted.
    NotWanted,
}

/// What the microphone check found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mic {
    Ready,
    None,
    /// Windows' privacy switch blocks desktop programs from the microphone.
    Blocked,
}

/// Everything the checks found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Findings {
    pub webview: Option<String>,
    pub claude: Claude,
    pub mic: Mic,
}

/// Lines for the log.
pub fn log_lines(f: &Findings) -> Vec<String> {
    vec![
        match &f.webview {
            Some(v) => format!("first-run check: WebView2 {v}"),
            None => "first-run check: WebView2 is missing".into(),
        },
        format!("first-run check: Claude Code {:?}", f.claude),
        format!("first-run check: microphone {:?}", f.mic),
    ]
}

/// What he says about the findings: (text, detail) pairs. `first_ever` adds the hello.
pub fn lines(f: &Findings, s: &Settings, first_ever: bool) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let chat_key = s.chat.hotkey.trim();
    if first_ever {
        out.push((
            format!(
                "I am installed and awake. Hold {} to talk to me, or press {} to type.",
                s.hotkey.trim(),
                if chat_key.is_empty() { "Chat in my tray menu" } else { chat_key }
            ),
            None,
        ));
    }
    let still = "Until then my rules still answer: timers, reminders, the time, and the local model if you download it from my tray.";
    match &f.claude {
        Claude::Ready | Claude::NotWanted => {}
        Claude::NotInstalled => out.push((
            "Claude Code is not installed, so my mind is limited to my rules and the local model.".into(),
            Some(format!(
                "To give me Claude: install Claude Code from claude.com/claude-code, then open a terminal, run claude, and log in with your Claude plan.\n{still}"
            )),
        )),
        Claude::NotSignedIn => out.push((
            "Claude Code is not signed in. Open a terminal, run claude, and log in with your plan.".into(),
            Some(format!(
                "In the terminal: claude, then /login, and pick your Claude subscription (not an API key).\n{still}"
            )),
        )),
        Claude::NotPlan => out.push((
            "Claude Code is signed in with a key, not your plan, so I will not use it.".into(),
            Some(format!(
                "In a terminal: claude, then /login, and pick your Claude subscription. Turns on a key would be billed, so I stop before any cost.\n{still}"
            )),
        )),
        Claude::Unknown(_) => {}
    }
    match f.mic {
        Mic::Ready => {}
        Mic::None => out.push((
            "I cannot find a microphone. Type to me instead.".into(),
            Some(format!(
                "{} opens the chat panel, as does Chat in my tray menu. Plug in a microphone and I hear you again.",
                if chat_key.is_empty() { "The chat key" } else { chat_key }
            )),
        )),
        Mic::Blocked => out.push((
            "Windows is keeping me from the microphone.".into(),
            Some("Settings, Privacy and security, Microphone: turn on Microphone access and Let desktop apps access your microphone. Until then, type to me in the chat panel.".into()),
        )),
    }
    out
}

/// Runs the checks (a second or two: `claude auth status` starts a program).
pub fn check(s: &Settings, home: &Path) -> Findings {
    Findings {
        webview: tauri::webview_version().ok(),
        claude: check_claude(s, home),
        mic: check_mic(),
    }
}

fn check_claude(s: &Settings, home: &Path) -> Claude {
    if !s.brain.enabled || s.assistant.local_only || !s.lanes.kinds().contains(&ms_brain::router::LaneKind::ClaudePlan) {
        return Claude::NotWanted;
    }
    let Some(exe) = ms_brain::claude::find_claude(&s.brain.claude_exe) else {
        return Claude::NotInstalled;
    };
    let files = ms_brain::Files::new(crate::brain_link::brain_dir(home));
    let _ = files.prepare();
    let cfg = ms_brain::claude::ClaudeConfig {
        exe,
        model: s.brain.model.clone(),
        effort: s.brain.effort.clone(),
        config_dir: Some(s.brain.claude_config_dir.trim())
            .filter(|d| !d.is_empty())
            .map(Into::into),
        workspace: files.workspace(),
        persona_file: files.persona(),
        first_word_timeout: Duration::from_secs(20),
        turn_timeout: Duration::from_secs(20),
    };
    match ms_brain::claude::ClaudeCli::new(cfg).auth_status() {
        Ok(a) if a.on_plan() => Claude::Ready,
        Ok(a) if a.logged_in => Claude::NotPlan,
        Ok(_) => Claude::NotSignedIn,
        Err(e) => Claude::Unknown(e),
    }
}

/// Capture devices Windows knows of, and the privacy switches for desktop programs.
fn check_mic() -> Mic {
    use crate::startup::reg;
    const STORE: &str =
        r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
    let denied = |key: &str| {
        matches!(reg::get_string(key, "Value"), Ok(Some((v, _))) if v.eq_ignore_ascii_case("Deny"))
    };
    if denied(STORE) || denied(&format!(r"{STORE}\NonPackaged")) {
        return Mic::Blocked;
    }
    // SAFETY: a plain count query.
    let n = unsafe { windows_sys::Win32::Media::Audio::waveInGetNumDevs() };
    if n == 0 { Mic::None } else { Mic::Ready }
}

/// Whether this version's first start is still to be checked aloud, and whether this is
/// the very first start; writes the record. `version` is the app's (the installer's).
fn first_of_version(home: &Path, version: &str) -> (bool, bool) {
    let path = home.join(FILE);
    let old: Option<Record> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());
    let first_ever = old.is_none();
    let first = old.as_ref().is_none_or(|r| r.version != version);
    if first {
        let r = Record {
            version: version.into(),
        };
        if let Err(e) = std::fs::write(&path, serde_json::to_string(&r).unwrap_or_default()) {
            log::warn!("first-run check: could not write {}: {e}", path.display());
        }
    }
    (first, first_ever)
}

/// Starts the checks on a thread, `delay` after start. Findings to say go to `say`.
pub fn start(
    settings: Settings,
    home: std::path::PathBuf,
    version: String,
    delay: Duration,
    say: impl Fn(Announcement) + Send + 'static,
) {
    let _ = std::thread::Builder::new()
        .name("first-run".into())
        .spawn(move || {
            std::thread::sleep(delay);
            let f = check(&settings, &home);
            for l in log_lines(&f) {
                log::info!("{l}");
            }
            if f.webview.is_none() {
                message(
                    "Machine Spirit needs Microsoft Edge WebView2 to show himself, and it is not on this PC.\n\nGet the \"Evergreen Bootstrapper\" from https://developer.microsoft.com/microsoft-edge/webview2/ and run it, then start Machine Spirit again. Until then he can only speak.",
                );
            }
            let (first, first_ever) = first_of_version(&home, &version);
            if !first {
                return;
            }
            for (text, detail) in lines(&f, &settings, first_ever) {
                match Announcement::new(Source::System, Mood::NeedsYou, text, crate::shell::wall_ms()) {
                    Ok(mut a) => {
                        a.detail = detail;
                        say(a);
                    }
                    Err(e) => log::warn!("first-run check: a line did not pass: {e:?}"),
                }
            }
        });
}

fn message(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MessageBoxW,
    };
    let (t, c) = (crate::startup::reg::wide(text), crate::startup::reg::wide("Machine Spirit"));
    // SAFETY: both strings are NUL-terminated and outlive the call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            t.as_ptr(),
            c.as_ptr(),
            MB_OK | MB_ICONWARNING | MB_SETFOREGROUND,
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok() -> Findings {
        Findings {
            webview: Some("140.0".into()),
            claude: Claude::Ready,
            mic: Mic::Ready,
        }
    }

    #[test]
    fn nothing_to_say_when_all_is_well_after_the_first_start() {
        assert!(lines(&ok(), &Settings::default(), false).is_empty());
    }

    #[test]
    fn the_first_start_says_hello_with_the_keys() {
        let l = lines(&ok(), &Settings::default(), true);
        assert_eq!(l.len(), 1);
        assert!(l[0].0.contains("Ctrl+Alt+M"), "{}", l[0].0);
        assert!(l[0].0.contains("Ctrl+Alt+Space"), "{}", l[0].0);
    }

    #[test]
    fn claude_not_signed_in_says_how_and_that_the_rules_still_work() {
        let f = Findings {
            claude: Claude::NotSignedIn,
            ..ok()
        };
        let l = lines(&f, &Settings::default(), false);
        assert_eq!(l.len(), 1);
        assert!(l[0].0.contains("run claude"));
        let d = l[0].1.as_deref().unwrap();
        assert!(d.contains("/login") && d.contains("rules") && d.contains("local model"), "{d}");
        for c in [Claude::NotInstalled, Claude::NotPlan] {
            let f = Findings { claude: c, ..ok() };
            assert_eq!(lines(&f, &Settings::default(), false).len(), 1);
        }
        for c in [Claude::NotWanted, Claude::Unknown("x".into())] {
            let f = Findings { claude: c, ..ok() };
            assert!(lines(&f, &Settings::default(), false).is_empty());
        }
    }

    #[test]
    fn no_microphone_points_to_the_chat_panel() {
        let f = Findings { mic: Mic::None, ..ok() };
        let l = lines(&f, &Settings::default(), false);
        assert!(l[0].1.as_deref().unwrap().contains("Ctrl+Alt+Space"));
        let f = Findings { mic: Mic::Blocked, ..ok() };
        let l = lines(&f, &Settings::default(), false);
        assert!(l[0].1.as_deref().unwrap().contains("Let desktop apps"));
    }

    #[test]
    fn every_line_fits_an_announcement() {
        let all = Findings {
            webview: None,
            claude: Claude::NotPlan,
            mic: Mic::Blocked,
        };
        for c in [Claude::NotInstalled, Claude::NotSignedIn, Claude::NotPlan] {
            for m in [Mic::None, Mic::Blocked] {
                let f = Findings { claude: c.clone(), mic: m, ..all.clone() };
                for (t, d) in lines(&f, &Settings::default(), true) {
                    let mut a = Announcement::new(Source::System, Mood::NeedsYou, t, 0).unwrap();
                    a.detail = d;
                    assert!(a.validate().is_ok(), "{a:?}");
                }
            }
        }
    }

    #[test]
    fn said_once_per_version() {
        let home = std::env::temp_dir().join(format!("ms-first-run-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        assert_eq!(first_of_version(&home, "0.1.0"), (true, true));
        assert_eq!(first_of_version(&home, "0.1.0"), (false, false));
        assert_eq!(first_of_version(&home, "0.1.1"), (true, false), "an upgrade checks again");
        assert_eq!(first_of_version(&home, "0.1.1"), (false, false));
        let _ = std::fs::remove_dir_all(&home);
    }
}
