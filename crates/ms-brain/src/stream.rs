//! Reads Claude Code's `--output-format stream-json --verbose --include-partial-messages`
//! output, one JSON object per line. Anything it does not know is skipped, so a newer
//! Claude Code that adds events does not break it. Recorded output from the test PC is in
//! `tests/fixtures/`.

use serde_json::Value;

/// Token counts of one run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl Usage {
    /// Everything the model read or wrote, cached or not.
    pub fn total(&self) -> u64 {
        self.input + self.output + self.cache_read + self.cache_write
    }

    fn of(v: &Value) -> Self {
        let n = |k: &str| v[k].as_u64().unwrap_or(0);
        Usage {
            input: n("input_tokens"),
            output: n("output_tokens"),
            cache_read: n("cache_read_input_tokens"),
            cache_write: n("cache_creation_input_tokens"),
        }
    }
}

/// How full the plan's windows are (`rate_limit_event`). Optional: a later Claude Code may
/// drop it.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct Limits {
    /// "allowed", "allowed_warning" or "rejected".
    pub status: String,
    /// 0.0 to 1.0.
    pub five_hour: Option<f64>,
    pub seven_day: Option<f64>,
    /// Unix seconds when the window named in `kind` resets.
    pub resets_at: Option<u64>,
    pub kind: Option<String>,
    /// Unix seconds when each window resets (the share guard rests until then).
    pub five_hour_resets_at: Option<u64>,
    pub seven_day_resets_at: Option<u64>,
}

/// The run's last line.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunResult {
    pub is_error: bool,
    pub text: String,
    pub usage: Usage,
    pub cost_usd: f64,
    /// e.g. "usage_limit_reached", "no_credential".
    pub api_error: Option<String>,
    pub api_error_status: Option<u64>,
    pub duration_ms: u64,
}

/// One line of the stream, as far as the companion cares.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// The first event: how the run is signed in and which model it uses.
    Init {
        model: String,
        /// "none" means the claude.ai (plan) login; anything else is an API key or token.
        api_key_source: String,
        version: String,
    },
    /// A piece of the answer's text.
    Delta(String),
    Limits(Limits),
    /// An error message in place of an answer (`error`: "rate_limit",
    /// "authentication_failed", ...).
    ApiError {
        error: String,
        message: String,
        resets_at: Option<u64>,
    },
    Result(RunResult),
    Other,
}

/// Parses one line. Blank lines, non-JSON and unknown events are [`Item::Other`].
pub fn parse_line(line: &str) -> Item {
    let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
        return Item::Other;
    };
    // Only the main conversation, never a sub-agent's (there are none with no tools).
    if !v["parent_tool_use_id"].is_null() {
        return Item::Other;
    }
    let s = |v: &Value| v.as_str().unwrap_or("").to_owned();
    match v["type"].as_str() {
        Some("system") if v["subtype"] == "init" => Item::Init {
            model: s(&v["model"]),
            api_key_source: s(&v["apiKeySource"]),
            version: s(&v["claude_code_version"]),
        },
        Some("stream_event") => {
            let e = &v["event"];
            if e["type"] == "content_block_delta" && e["delta"]["type"] == "text_delta" {
                let t = s(&e["delta"]["text"]);
                if !t.is_empty() {
                    return Item::Delta(t);
                }
            }
            Item::Other
        }
        Some("rate_limit_event") => {
            let i = &v["rate_limit_info"];
            let w = &i["unifiedWindows"];
            Item::Limits(Limits {
                status: s(&i["status"]),
                five_hour: w["five_hour"]["utilization"].as_f64(),
                seven_day: w["seven_day"]["utilization"].as_f64(),
                resets_at: i["resetsAt"].as_u64(),
                kind: i["rateLimitType"].as_str().map(str::to_owned),
                five_hour_resets_at: w["five_hour"]["resetsAt"].as_u64(),
                seven_day_resets_at: w["seven_day"]["resetsAt"].as_u64(),
            })
        }
        Some("assistant") if v["error"].is_string() || v["is_api_error_message"] == true => {
            let message = v["message"]["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c["text"].as_str())
                .collect::<Vec<_>>()
                .join(" ");
            Item::ApiError {
                error: s(&v["error"]),
                message,
                resets_at: v["api_error_params"]["rate_limit_info"]["resetsAt"].as_u64(),
            }
        }
        Some("result") => Item::Result(RunResult {
            is_error: v["is_error"].as_bool().unwrap_or(false),
            text: s(&v["result"]),
            usage: Usage::of(&v["usage"]),
            cost_usd: v["total_cost_usd"].as_f64().unwrap_or(0.0),
            api_error: v["api_error"].as_str().map(str::to_owned),
            api_error_status: v["api_error_status"].as_u64(),
            duration_ms: v["duration_ms"].as_u64().unwrap_or(0),
        }),
        _ => Item::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(fixture: &str) -> Vec<Item> {
        fixture
            .lines()
            .map(parse_line)
            .filter(|i| *i != Item::Other)
            .collect()
    }

    #[test]
    fn a_recorded_answer() {
        let it = items(include_str!("../tests/fixtures/answer.jsonl"));
        assert_eq!(
            it[0],
            Item::Init {
                model: "claude-haiku-5-5".into(),
                api_key_source: "none".into(),
                version: "2.1.337".into()
            }
        );
        let text: String = it
            .iter()
            .filter_map(|i| match i {
                Item::Delta(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "17 times 3 is 51.");
        let Some(Item::Limits(l)) = it.iter().find(|i| matches!(i, Item::Limits(_))) else {
            panic!("no limits")
        };
        assert_eq!(l.status, "allowed");
        assert_eq!(l.five_hour, Some(0.27));
        assert!(l.five_hour_resets_at.is_some() && l.seven_day_resets_at.is_some());
        let Some(Item::Result(r)) = it.last() else {
            panic!("no result")
        };
        assert!(!r.is_error);
        assert_eq!(r.text, "17 times 3 is 51.");
        assert_eq!(
            r.usage,
            Usage {
                input: 2,
                output: 12,
                cache_read: 0,
                cache_write: 687
            }
        );
        assert!(r.cost_usd > 0.0 && r.cost_usd < 0.001);
    }

    #[test]
    fn a_recorded_usage_limit() {
        let it = items(include_str!("../tests/fixtures/limit.jsonl"));
        assert!(
            it.iter()
                .any(|i| matches!(i, Item::Limits(l) if l.status == "rejected"))
        );
        assert!(it.iter().any(|i| matches!(
            i,
            Item::ApiError { error, resets_at: Some(1_796_623_200), .. } if error == "rate_limit"
        )));
        let Some(Item::Result(r)) = it.last() else {
            panic!("no result")
        };
        assert!(r.is_error);
        assert_eq!(r.api_error.as_deref(), Some("usage_limit_reached"));
        assert_eq!(r.api_error_status, Some(429));
        assert!(!it.iter().any(|i| matches!(i, Item::Delta(_))));
    }

    #[test]
    fn a_recorded_missing_login() {
        let it = items(include_str!("../tests/fixtures/not-signed-in.jsonl"));
        assert!(it.iter().any(
            |i| matches!(i, Item::ApiError { error, .. } if error == "authentication_failed")
        ));
        let Some(Item::Result(r)) = it.last() else {
            panic!("no result")
        };
        assert!(r.is_error);
        assert_eq!(r.api_error.as_deref(), Some("no_credential"));
    }

    #[test]
    fn junk_and_sub_agents_are_skipped() {
        assert_eq!(parse_line(""), Item::Other);
        assert_eq!(parse_line("not json"), Item::Other);
        assert_eq!(parse_line(r#"{"type":"brand_new_event"}"#), Item::Other);
        let sub = r#"{"type":"stream_event","parent_tool_use_id":"x","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"hi"}}}"#;
        assert_eq!(parse_line(sub), Item::Other);
        let main = sub.replace(r#""x""#, "null");
        assert_eq!(parse_line(&main), Item::Delta("hi".into()));
    }
}
