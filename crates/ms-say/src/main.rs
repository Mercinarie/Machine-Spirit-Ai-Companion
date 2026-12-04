//! `machine-spirit-say [--mood info|done|failed|needs-you] [--item <n>] [--dispatch <id>] [--detail "<longer text>"] "<one line>"`
//!
//! Writes one line to `\\.\pipe\machine-spirit-say` and prints the core's one-line answer.
//! Exit codes: 0 accepted, 2 bad usage, 3 companion not running, 4 rejected (or no answer).

use ms_protocol::{Mood, SAY_PROTOCOL_VERSION, validate_detail, validate_text};
use ms_say::{SayRequest, say_exit};

const USAGE: &str = "usage: machine-spirit-say [--mood info|done|failed|needs-you] [--item <n>] [--dispatch <id>] [--detail \"<longer text>\"] \"<one line>\"
  Makes the Machine Spirit companion show and speak one line (at most 300 characters).
  --detail adds longer text to the caption slate only (never spoken; at most 600
  characters; write \\n for a new line).
  Exit codes: 0 accepted, 2 bad usage, 3 companion not running, 4 rejected.";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let request = match parse(&args) {
        Ok(Some(r)) => r,
        Ok(None) => {
            println!("{USAGE}");
            std::process::exit(say_exit::ACCEPTED);
        }
        Err(msg) => {
            eprintln!("machine-spirit-say: {msg}\n{USAGE}");
            std::process::exit(say_exit::BAD_USAGE);
        }
    };
    match ms_say::send(&request) {
        Ok(answer) => {
            println!("{}", serde_json::to_string(&answer).expect("answer serialises"));
            std::process::exit(if answer.ok { say_exit::ACCEPTED } else { say_exit::REJECTED });
        }
        Err(e) => {
            eprintln!("machine-spirit-say: {e}");
            std::process::exit(e.exit_code());
        }
    }
}

/// The request the arguments describe, `None` for `--help`, or why they are wrong.
fn parse(args: &[String]) -> Result<Option<SayRequest>, String> {
    let mut mood = Mood::Info;
    let mut item = None;
    let mut dispatch = None;
    let mut detail = None;
    let mut text: Option<String> = None;
    let mut options_done = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let (flag, inline) = match a.split_once('=') {
            Some((f, v)) if !options_done && f.starts_with("--") => (f, Some(v.to_owned())),
            _ => (a.as_str(), None),
        };
        let mut value = |name: &str| -> Result<String, String> {
            inline.clone().or_else(|| it.next().cloned()).ok_or(format!("{name} needs a value"))
        };
        match flag {
            "-h" | "--help" if !options_done => return Ok(None),
            "--" if !options_done => options_done = true,
            "--mood" if !options_done => mood = value("--mood")?.parse().map_err(|e: ms_protocol::TextError| e.to_string())?,
            "--item" if !options_done => {
                let v = value("--item")?;
                item = Some(v.parse::<u64>().map_err(|_| format!("--item must be a whole number, not '{v}'"))?);
            }
            "--dispatch" if !options_done => {
                let v = value("--dispatch")?;
                if v.is_empty() || v.len() > 64 || !v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
                    return Err(format!("--dispatch must be an id like ctx_000000000001, not '{v}'"));
                }
                dispatch = Some(v);
            }
            "--detail" if !options_done => {
                let v = detail_lines(&value("--detail")?);
                validate_detail(&v).map_err(|e| format!("--detail: {e}"))?;
                detail = Some(v);
            }
            s if !options_done && s.starts_with("--") => return Err(format!("unknown option {s}")),
            _ if text.is_none() => text = Some(a.clone()),
            _ => return Err("give the line as one argument, in quotes".into()),
        }
    }
    let text = text.ok_or("no line given")?;
    validate_text(&text).map_err(|e| e.to_string())?;
    Ok(Some(SayRequest { v: SAY_PROTOCOL_VERSION, mood, text, item, dispatch, detail }))
}

/// A shell argument as detail lines: a written `\n` and real line breaks (CRLF or LF)
/// both become a line break; blank lines at either end go.
fn detail_lines(arg: &str) -> String {
    arg.replace("\r\n", "\n")
        .replace("\\n", "\n")
        .trim_matches(|c: char| c == '\n' || c == ' ')
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Option<SayRequest>, String> {
        parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn parses_the_contract_form() {
        let r = p(&["--mood", "done", "--item", "12", "--dispatch", "ctx_000000000001", "The rite is complete."]).unwrap().unwrap();
        assert_eq!(r.mood, Mood::Done);
        assert_eq!(r.item, Some(12));
        assert_eq!(r.dispatch.as_deref(), Some("ctx_000000000001"));
        assert_eq!(r.text, "The rite is complete.");
        let r = p(&["Hello."]).unwrap().unwrap();
        assert_eq!(r.mood, Mood::Info);
        let r = p(&["--mood=needs-you", "Pick one."]).unwrap().unwrap();
        assert_eq!(r.mood, Mood::NeedsYou);
        let r = p(&["--", "--not a flag"]).unwrap().unwrap();
        assert_eq!(r.text, "--not a flag");
        assert!(p(&["--help"]).unwrap().is_none());
        assert_eq!(r.detail, None);
    }

    #[test]
    fn takes_a_detail() {
        let r = p(&["--mood", "failed", "--detail", "Job failed: build\\nNeeded: a look", "The build has failed."]).unwrap().unwrap();
        assert_eq!(r.detail.as_deref(), Some("Job failed: build\nNeeded: a look"));
        assert_eq!(r.text, "The build has failed.");
        let r = p(&["--detail=one\r\ntwo\n", "Line."]).unwrap().unwrap();
        assert_eq!(r.detail.as_deref(), Some("one\ntwo"));
        assert!(p(&["--detail", "", "Line."]).is_err());
        assert!(p(&["--detail", &"x".repeat(601), "Line."]).is_err());
        assert!(p(&["--detail", "tab\there", "Line."]).is_err());
    }

    #[test]
    fn refuses_bad_usage() {
        for bad in [
            &["--mood", "sad", "Hi."][..],
            &["--mood", "needs_you", "Hi."],
            &["--item", "sixty", "Hi."],
            &["--dispatch", "ctx 1", "Hi."],
            &["two", "words"],
            &[],
            &["--mood"],
            &["--loud", "Hi."],
            &["line one\nline two"],
            &["   "],
        ] {
            assert!(p(bad).is_err(), "{bad:?} should be refused");
        }
        assert!(p(&[&"x".repeat(301)]).is_err());
        assert!(p(&[&"x".repeat(300)]).is_ok());
    }
}
