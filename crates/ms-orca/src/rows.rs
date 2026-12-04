//! The rows the watcher reads from `bot item list --all --json` and `bot work list --json`,
//! parsed leniently from the shapes in plan section 3 (checked against Orca 1.4.287).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::OrcaError;

/// Longest free text kept from Orca (question, close note, report subject), in characters.
const KEEP_CHARS: usize = 400;

/// One item row (only the fields the watcher uses).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemRow {
    pub number: u64,
    pub title: String,
    /// As Orca spells it (`in_progress`, `needs_you`, `done`, …). See [`ItemStatus`].
    pub status: String,
    /// The question's text when the item needs a decision (Orca gives an object; its
    /// `text`, else `gist`, is kept).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_note: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<LinkRow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<u64>,
}

/// One entry of an item's `links[]`. Workers are `kind: "dispatch"` with `ref` = the
/// dispatch id; `latest` is a newer dispatch that took over from it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkRow {
    pub kind: String,
    #[serde(rename = "ref")]
    pub reference: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// The worker's report subject, if it sent one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<String>,
}

impl LinkRow {
    /// Does this link point at the worker with this dispatch id?
    pub fn names_dispatch(&self, dispatch: &str) -> bool {
        self.kind == "dispatch"
            && (self.reference == dispatch || self.latest.as_deref() == Some(dispatch))
    }
}

/// One work row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkRow {
    pub id: String,
    pub title: String,
    /// As Orca spells it (`working`, `completed`, `failed`). See [`WorkState`].
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispatch_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
}

/// An item's status, accepting both hyphen and underscore spellings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemStatus {
    Planned,
    InProgress,
    Waiting,
    NeedsYou,
    Done,
    Canceled,
    Other,
}

impl ItemStatus {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "planned" => Self::Planned,
            "in_progress" => Self::InProgress,
            "waiting" => Self::Waiting,
            "needs_you" => Self::NeedsYou,
            "done" => Self::Done,
            "canceled" | "cancelled" => Self::Canceled,
            _ => Self::Other,
        }
    }

    /// Still being worked on or waiting (not done or canceled).
    pub fn is_open(self) -> bool {
        !matches!(self, Self::Done | Self::Canceled)
    }
}

/// A worker's state. Anything unknown counts as still going.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkState {
    Working,
    Completed,
    Failed,
    /// Stopped by hand (seen on item links as `stopped`). Quiet.
    Stopped,
    Other,
}

impl WorkState {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "working" => Self::Working,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            "stopped" => Self::Stopped,
            _ => Self::Other,
        }
    }
}

/// `result.items[]` of `bot item list --json`, as item rows. Rows without a number are
/// skipped; a missing `items` array is an error.
pub fn parse_items(result: &Value) -> Result<Vec<ItemRow>, OrcaError> {
    let rows = result
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| OrcaError::BadJson("item list has no result.items array".into()))?;
    Ok(rows.iter().filter_map(parse_item).collect())
}

/// `result.items[]` of `bot work list --json`, as work rows.
pub fn parse_work(result: &Value) -> Result<Vec<WorkRow>, OrcaError> {
    let rows = result
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| OrcaError::BadJson("work list has no result.items array".into()))?;
    Ok(rows.iter().filter_map(parse_work_row).collect())
}

fn parse_item(v: &Value) -> Option<ItemRow> {
    Some(ItemRow {
        number: v.get("number")?.as_u64()?,
        title: text(v.get("title")).unwrap_or_default(),
        status: text(v.get("status")).unwrap_or_default(),
        question: question_text(v.get("question")),
        close_note: text(v.get("closeNote")),
        links: v
            .get("links")
            .and_then(Value::as_array)
            .map(|ls| ls.iter().filter_map(parse_link).collect())
            .unwrap_or_default(),
        created_at: v.get("createdAt").and_then(Value::as_u64),
        updated_at: v.get("updatedAt").and_then(Value::as_u64),
    })
}

fn parse_link(v: &Value) -> Option<LinkRow> {
    Some(LinkRow {
        kind: text(v.get("kind"))?,
        reference: text(v.get("ref"))?,
        latest: text(v.get("latest")),
        title: text(v.get("title")),
        state: text(v.get("state")),
        report: match v.get("report") {
            Some(Value::Object(r)) => text(r.get("subject")),
            other => text(other),
        },
    })
}

fn parse_work_row(v: &Value) -> Option<WorkRow> {
    Some(WorkRow {
        id: text(v.get("id"))?,
        title: text(v.get("title")).unwrap_or_default(),
        state: text(v.get("state")).unwrap_or_default(),
        dispatch_id: text(v.get("dispatchId")),
        started_at: v.get("startedAt").and_then(Value::as_u64),
    })
}

/// The question as one string: a plain string, or an object's first decision question,
/// else its `gist`, else its `text`.
fn question_text(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::Object(q) => {
            let decision = q
                .get("decisions")
                .and_then(Value::as_array)
                .and_then(|d| d.first())
                .and_then(|d| text(d.get("question")));
            decision.or_else(|| text(q.get("gist"))).or_else(|| text(q.get("text")))
        }
        other => text(Some(other)),
    }
}

/// A non-empty string value, made one line and cut to [`KEEP_CHARS`].
fn text(v: Option<&Value>) -> Option<String> {
    let s = one_line(v?.as_str()?);
    if s.is_empty() { None } else { Some(cut_chars(&s, KEEP_CHARS)) }
}

/// Control characters (newlines included) become spaces; runs of spaces collapse.
pub fn one_line(s: &str) -> String {
    s.split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// At most `n` characters, ending in `…` when cut.
pub fn cut_chars(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_owned()
    } else {
        let mut out: String = s.chars().take(n.saturating_sub(1)).collect();
        out = out.trim_end().to_owned();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_spellings_of_statuses() {
        assert_eq!(ItemStatus::parse("needs_you"), ItemStatus::NeedsYou);
        assert_eq!(ItemStatus::parse("needs-you"), ItemStatus::NeedsYou);
        assert_eq!(ItemStatus::parse("in-progress"), ItemStatus::InProgress);
        assert_eq!(ItemStatus::parse("in_progress"), ItemStatus::InProgress);
        assert_eq!(ItemStatus::parse("waiting"), ItemStatus::Waiting);
        assert_eq!(ItemStatus::parse("archived"), ItemStatus::Other);
        assert_eq!(WorkState::parse("paused"), WorkState::Other);
    }

    #[test]
    fn question_object_and_string() {
        let q = serde_json::json!({"text": "Long\ntext", "gist": "Gist", "decisions": [{"question": "Pick one?"}]});
        assert_eq!(question_text(Some(&q)).as_deref(), Some("Pick one?"));
        let q = serde_json::json!({"text": "Long\ntext"});
        assert_eq!(question_text(Some(&q)).as_deref(), Some("Long text"));
        assert_eq!(question_text(Some(&serde_json::json!("Plain?"))).as_deref(), Some("Plain?"));
        assert_eq!(question_text(Some(&Value::Null)), None);
    }

    #[test]
    fn cut_and_one_line() {
        assert_eq!(one_line(" a\n\tb  c "), "a b c");
        assert_eq!(cut_chars("abcdef", 4), "abc…");
        assert_eq!(cut_chars("abc", 4), "abc");
    }
}
