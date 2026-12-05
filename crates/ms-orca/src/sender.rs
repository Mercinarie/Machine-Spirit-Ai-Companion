//! Sending what the owner said to Machine Spirit's Home Chat (plan section 3):
//!
//! ```text
//! orca.exe bot chats --bot "Machine Spirit" --json
//! orca.exe agent send orca_session_id:<id> "[voice] <heard text>" --json
//! ```
//!
//! The text is one argument with no shell in between, and always starts with its marker
//! (`[voice]`), so it can never be read as a flag or a command.

use serde_json::Value;

use crate::rows::one_line;
use crate::runner::{Runner, result_of};
use crate::OrcaError;

/// Longest text sent, in characters (well under the Windows command-line limit).
pub const MAX_SEND_CHARS: usize = 4000;

/// How the text reached the companion. The marker tells Machine Spirit how far to trust
/// the words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendKind {
    /// Transcribed speech; may contain mishearings. One line.
    Voice,
    /// Typed by the owner in the companion (`/orca ...` or "tell Orca ..." in the chat
    /// panel): the words are exactly what the owner wrote.
    Typed,
    /// A clearly marked test line (Lane C's one live send).
    Test,
}

impl SendKind {
    pub fn marker(self) -> &'static str {
        match self {
            SendKind::Voice => "[voice]",
            SendKind::Typed => "[typed]",
            SendKind::Test => "[companion test]",
        }
    }
}

/// What `agent send` answered.
#[derive(Debug, Clone, PartialEq)]
pub struct SendReceipt {
    /// For `--retry-request` if a later answer is lost.
    pub request_id: Option<String>,
    /// The Home Chat the text went to.
    pub chat_id: String,
    /// `result.status` (`accepted` means the chat took it, not that it was answered).
    pub status: Option<String>,
    pub raw: Value,
}

/// Sends text to Machine Spirit's Home Chat.
#[derive(Debug, Clone)]
pub struct Sender {
    runner: Runner,
}

impl Sender {
    pub fn new(runner: Runner) -> Self {
        Self { runner }
    }

    /// Sends heard speech as `[voice] <text>`.
    pub fn send_heard(&self, text: &str) -> Result<SendReceipt, OrcaError> {
        self.send(SendKind::Voice, text)
    }

    /// Looks up the open Home Chat (every time: a new Home Chat replaces the old one), then
    /// sends. If Orca refuses with a request id and a code that may pass, the send is
    /// replayed once with `--retry-request`, which never sends twice. A send whose answer
    /// is lost entirely (timeout, unreadable) is reported as [`OrcaError::SendUncertain`]
    /// and is not repeated, because it may have arrived.
    pub fn send(&self, kind: SendKind, text: &str) -> Result<SendReceipt, OrcaError> {
        let message = message(kind, text)?;
        let chat_id = self.home_chat()?;
        let args = send_args(&chat_id, &message, None);
        match self.run(&args) {
            Ok(v) => Ok(receipt(chat_id, v)),
            Err(OrcaError::Refused { code, message: m, raw }) => match request_id(&raw) {
                Some(rid) if retryable(&code) => {
                    let args = send_args(&chat_id, &message, Some(&rid));
                    self.run(&args).map(|v| receipt(chat_id, v))
                }
                _ => Err(OrcaError::Refused { code, message: m, raw }),
            },
            Err(e @ (OrcaError::Timeout | OrcaError::BadJson(_))) => {
                Err(OrcaError::SendUncertain(e.to_string()))
            }
            Err(e) => Err(e),
        }
    }

    /// Replays an earlier send by its request id (`--retry-request`); never sends twice.
    pub fn retry(&self, chat_id: &str, kind: SendKind, text: &str, request_id: &str) -> Result<SendReceipt, OrcaError> {
        let message = message(kind, text)?;
        let v = self.run(&send_args(chat_id, &message, Some(request_id)))?;
        Ok(receipt(chat_id.to_owned(), v))
    }

    /// `bot chats --bot <bot> --json` → the `id` of the row with `home: true` and
    /// `closed: false` (the most recently active one if there are several).
    pub fn home_chat(&self) -> Result<String, OrcaError> {
        let bot = self.runner.config.bot.clone();
        let answer = self.runner.run_json(&["bot", "chats", "--bot", &bot, "--json"])?;
        home_chat_id(result_of(&answer)?)
    }

    /// The exact argument list `send_heard` would run for this chat and text.
    pub fn dry_run(&self, home_chat_id: &str, text: &str) -> Vec<String> {
        self.dry_run_kind(SendKind::Voice, home_chat_id, text)
    }

    /// The exact argument list [`Sender::send`] would run.
    pub fn dry_run_kind(&self, kind: SendKind, home_chat_id: &str, text: &str) -> Vec<String> {
        match message(kind, text) {
            Ok(m) => send_args(home_chat_id, &m, None),
            Err(_) => Vec::new(),
        }
    }

    pub fn runner(&self) -> &Runner {
        &self.runner
    }

    fn run(&self, args: &[String]) -> Result<Value, OrcaError> {
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        self.runner.run_json(&refs)
    }
}

/// The marked text, checked: not blank, at most [`MAX_SEND_CHARS`], made one line.
/// The marker says how it reached the companion (`[voice]` or `[typed]`).
pub fn message(kind: SendKind, text: &str) -> Result<String, OrcaError> {
    let body = one_line(text);
    if body.is_empty() {
        return Err(OrcaError::BadText("text is empty".into()));
    }
    let n = body.chars().count();
    if n > MAX_SEND_CHARS {
        return Err(OrcaError::BadText(format!("text is {n} characters; the limit is {MAX_SEND_CHARS}")));
    }
    Ok(format!("{} {body}", kind.marker()))
}

fn send_args(chat_id: &str, message: &str, retry: Option<&str>) -> Vec<String> {
    let mut a = vec![
        "agent".to_owned(),
        "send".to_owned(),
        format!("orca_session_id:{chat_id}"),
        message.to_owned(),
    ];
    if let Some(r) = retry {
        a.push("--retry-request".into());
        a.push(r.to_owned());
    }
    a.push("--json".into());
    a
}

/// The Home Chat's id from `result` of `bot chats --json`.
pub fn home_chat_id(result: &Value) -> Result<String, OrcaError> {
    let chats = result
        .get("chats")
        .and_then(Value::as_array)
        .ok_or_else(|| OrcaError::BadJson("bot chats has no result.chats array".into()))?;
    chats
        .iter()
        .filter(|c| c.get("home").and_then(Value::as_bool) == Some(true))
        .filter(|c| c.get("closed").and_then(Value::as_bool) != Some(true))
        .max_by_key(|c| c.get("lastActivityAt").and_then(Value::as_u64).unwrap_or(0))
        .and_then(|c| c.get("id").and_then(Value::as_str))
        .filter(|id| !id.is_empty() && id.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'))
        .map(str::to_owned)
        .ok_or(OrcaError::NoHomeChat)
}

/// The request id in a send answer. Orca 1.4.287 puts it at `result.mutation.requestId`
/// (and again at `result.receipt.requestId`); see `tests/fixtures/send-accepted.json`.
pub fn request_id(v: &Value) -> Option<String> {
    [
        "/result/mutation/requestId",
        "/result/receipt/requestId",
        "/result/requestId",
        "/error/requestId",
        "/error/mutation/requestId",
    ]
        .iter()
        .find_map(|p| v.pointer(p).and_then(Value::as_str))
        .map(str::to_owned)
}

/// Codes worth one replay: anything but a refusal about the request itself.
fn retryable(code: &str) -> bool {
    !matches!(code, "invalid_argument" | "not_found" | "unauthorized" | "forbidden" | "refused")
}

fn receipt(chat_id: String, raw: Value) -> SendReceipt {
    let status = raw.pointer("/result/status").and_then(Value::as_str).map(str::to_owned);
    SendReceipt { request_id: request_id(&raw), chat_id, status, raw }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn markers_and_text_rules() {
        assert_eq!(message(SendKind::Voice, "  run the\ntests ").unwrap(), "[voice] run the tests");
        assert_eq!(message(SendKind::Test, "hello").unwrap(), "[companion test] hello");
        assert_eq!(message(SendKind::Typed, "run\nthe tests").unwrap(), "[typed] run the tests");
        assert!(matches!(message(SendKind::Voice, " \n "), Err(OrcaError::BadText(_))));
        assert!(matches!(message(SendKind::Voice, &"x".repeat(MAX_SEND_CHARS + 1)), Err(OrcaError::BadText(_))));
        // A text that looks like a flag stays behind its marker.
        assert_eq!(message(SendKind::Voice, "--now delete").unwrap(), "[voice] --now delete");
    }

    #[test]
    fn home_chat_is_the_open_home_row() {
        let r = json!({"chats": [
            {"id": "old-home", "home": true, "closed": true, "lastActivityAt": 9},
            {"id": "side", "home": false, "closed": false, "lastActivityAt": 8},
            {"id": "home-1", "home": true, "closed": false, "lastActivityAt": 5}
        ]});
        assert_eq!(home_chat_id(&r).unwrap(), "home-1");
        assert!(matches!(home_chat_id(&json!({"chats": []})), Err(OrcaError::NoHomeChat)));
        // An id that is not a plain id is refused rather than pasted into a command.
        let odd = json!({"chats": [{"id": "x y", "home": true, "closed": false}]});
        assert!(matches!(home_chat_id(&odd), Err(OrcaError::NoHomeChat)));
    }

    #[test]
    fn request_id_from_the_live_answer() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/send-accepted.json");
        let v: Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
        assert_eq!(request_id(&v).as_deref(), Some("00000000-0000-4000-8000-00000000beef"));
        let r = receipt("c".into(), v);
        assert_eq!(r.status.as_deref(), Some("accepted"));
    }

    #[test]
    fn send_arguments() {
        let a = send_args("abc", "[voice] hi", None);
        assert_eq!(a, ["agent", "send", "orca_session_id:abc", "[voice] hi", "--json"]);
        let a = send_args("abc", "[voice] hi", Some("r1"));
        assert_eq!(a, ["agent", "send", "orca_session_id:abc", "[voice] hi", "--retry-request", "r1", "--json"]);
    }
}
