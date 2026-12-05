//! Command-line flags of `machine-spirit.exe`.

use std::path::PathBuf;

pub const USAGE: &str = "usage: machine-spirit [--inject <file.jsonl>] [--keep-alive | --no-keep-alive]
  --inject <file>    feed announcements and gaming changes from a file (debug; docs/contracts/demo.jsonl)
  --keep-alive       start a guard that brings the core back if it is killed (default in release builds)
  --no-keep-alive    no guard (default in debug builds)
  --pause | --pause-hour | --resume | --toggle-pause | --say-something | --quit
                     control the running companion (the same as its tray menu)
  --chat             open the chat panel of the running companion (the tray's \"Chat\")
  --ask <question>   ask the running companion, as if spoken (quote it): he answers on the slate and aloud
Internal: --guard <pid> runs as the guard of core <pid>; --guarded-by <pid> adopts guard <pid>;
  --installer quit|after-install|before-uninstall|delete-data is run by the installer.";

/// A command for the companion that is already running (passed to it by the second start).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Control {
    Pause,
    PauseHour,
    Resume,
    TogglePause,
    /// The tray's "Say something".
    SaySomething,
    Quit,
    /// A question, as if spoken (`--ask "..."`).
    Ask(String),
    /// Open the chat panel (the tray's "Chat").
    Chat,
}

impl Control {
    pub fn from_flag(flag: &str) -> Option<Self> {
        Some(match flag {
            "--pause" => Control::Pause,
            "--pause-hour" => Control::PauseHour,
            "--resume" => Control::Resume,
            "--toggle-pause" => Control::TogglePause,
            "--say-something" => Control::SaySomething,
            "--quit" => Control::Quit,
            "--chat" => Control::Chat,
            _ => return None,
        })
    }

    /// The first control flag in a second start's arguments.
    pub fn find(args: &[String]) -> Option<Self> {
        let mut it = args.iter();
        while let Some(a) = it.next() {
            if a == "--ask" {
                return it.next().map(|q| Control::Ask(q.clone()));
            }
            if let Some(c) = Control::from_flag(a) {
                return Some(c);
            }
        }
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub inject: Option<PathBuf>,
    pub keep_alive: bool,
    pub guarded_by: Option<u32>,
    /// Run as the guard of this core pid instead of as the app.
    pub guard: Option<u32>,
    /// Run one installer step instead of the app (`install`).
    pub installer: Option<crate::install::Step>,
    pub control: Option<Control>,
    /// The arguments a restarted core gets: everything but the inject file and the
    /// guard flags.
    pub restart_args: Vec<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            inject: None,
            keep_alive: !cfg!(debug_assertions),
            guarded_by: None,
            guard: None,
            installer: None,
            control: None,
            restart_args: Vec::new(),
        }
    }
}

impl Options {
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut o = Options::default();
        let mut it = args.into_iter();
        let pid = |flag: &str, v: Option<String>| -> Result<u32, String> {
            let v = v.ok_or_else(|| format!("{flag} needs a process id"))?;
            v.parse()
                .map_err(|_| format!("{flag}: '{v}' is not a process id"))
        };
        while let Some(flag) = it.next() {
            match flag.as_str() {
                "--inject" => {
                    o.inject = Some(it.next().ok_or("--inject needs a file")?.into());
                }
                "--keep-alive" => {
                    o.keep_alive = true;
                    o.restart_args.push(flag);
                }
                "--no-keep-alive" => {
                    o.keep_alive = false;
                    o.restart_args.push(flag);
                }
                "--guarded-by" => o.guarded_by = Some(pid("--guarded-by", it.next())?),
                "--guard" => o.guard = Some(pid("--guard", it.next())?),
                "--installer" => {
                    let step = it.next().ok_or("--installer needs a step")?;
                    o.installer = Some(
                        crate::install::Step::parse(&step)
                            .ok_or_else(|| format!("--installer: unknown step '{step}'"))?,
                    );
                }
                "--ask" => {
                    let q = it.next().ok_or("--ask needs a question")?;
                    o.control = Some(Control::Ask(q));
                }
                other => match Control::from_flag(other) {
                    Some(c) => o.control = Some(c),
                    None => return Err(format!("unknown argument '{other}'")),
                },
            }
        }
        // A core started by its guard always keeps the guard going.
        if o.guarded_by.is_some() {
            o.keep_alive = true;
        }
        Ok(o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn parses_flags() {
        let o = Options::parse(args("--inject docs/contracts/demo.jsonl --keep-alive")).unwrap();
        assert_eq!(o.inject, Some(PathBuf::from("docs/contracts/demo.jsonl")));
        assert!(o.keep_alive);
        assert_eq!(
            o.restart_args,
            args("--keep-alive"),
            "the inject file is not replayed on restart"
        );
        let o = Options::parse(args("--guard 1234 --no-keep-alive")).unwrap();
        assert_eq!(o.guard, Some(1234));
        let o = Options::parse(args("--no-keep-alive --guarded-by 99")).unwrap();
        assert!(o.keep_alive);
        assert_eq!(o.guarded_by, Some(99));
        let o = Options::parse(args("--pause-hour")).unwrap();
        assert_eq!(o.control, Some(Control::PauseHour));
        assert!(o.restart_args.is_empty());
        assert_eq!(
            Control::find(&args("C:/x/machine-spirit.exe --quit")),
            Some(Control::Quit)
        );
        assert_eq!(
            Control::find(&args("C:/x/machine-spirit.exe --say-something")),
            Some(Control::SaySomething)
        );
        assert_eq!(Control::find(&args("C:/x/machine-spirit.exe")), None);
        let ask: Vec<String> = [
            "C:/x/machine-spirit.exe",
            "--ask",
            "what is seventeen times three",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            Control::find(&ask),
            Some(Control::Ask("what is seventeen times three".into()))
        );
        let o = Options::parse(ask.into_iter().skip(1)).unwrap();
        assert_eq!(
            o.control,
            Some(Control::Ask("what is seventeen times three".into()))
        );
        assert!(Options::parse(args("--ask")).is_err());
    }

    #[test]
    fn installer_steps() {
        let o = Options::parse(args("--installer after-install")).unwrap();
        assert_eq!(o.installer, Some(crate::install::Step::AfterInstall));
        assert!(Options::parse(args("--installer")).is_err());
        assert!(Options::parse(args("--installer nope")).is_err());
    }

    #[test]
    fn refuses_bad_flags() {
        assert!(Options::parse(args("--inject")).is_err());
        assert!(Options::parse(args("--guard x")).is_err());
        assert!(Options::parse(args("--frobnicate")).is_err());
    }
}
