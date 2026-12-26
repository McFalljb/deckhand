//! Codex: `~/.codex/sessions/<year>/<month>/<day>/rollout-….jsonl`, which it compresses with zstd when it is old.

use super::{Call, Object, Outcome, Usage, count, joined, object, text, texts};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// What a line is.
#[derive(Clone, PartialEq, Debug)]
pub enum Line<'a> {
    Start(Start<'a>),
    /// The model of the turns after it.
    Model(&'a str),
    Message(Message<'a>),
    Call(Call<'a>),
    Outcome(Outcome<'a>),
    /// All tokens so far, if it says them.
    Tokens(Option<Usage>),
    Aborted,
    Other,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Start<'a> {
    pub id: Option<&'a str>,
    pub folder: Option<&'a str>,
    pub model: Option<&'a str>,
    pub time: Option<&'a str>,
    /// What it was started from, such as `cli`.
    pub source: Option<&'a str>,
    /// Another chat started it.
    pub is_helper: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Message<'a> {
    pub is_user: bool,
    pub text: String,
    pub model: Option<&'a str>,
    /// Codex writes each message twice, as what the model got and as what it showed. See [`Turns`].
    pub is_shown: bool,
}

pub fn line(line: &Object) -> Line<'_> {
    let Some(payload) = object(line, "payload") else { return Line::Other };
    let named = |key| text(payload, key);
    let found = match text(line, "type") {
        Some("session_meta") => Some(Line::Start(Start {
            id: named("id"),
            folder: named("cwd"),
            model: named("model"),
            time: named("timestamp"),
            source: named("source"),
            is_helper: payload.get("source").is_some_and(|source| !source.is_string()),
        })),
        Some("turn_context") => named("model").map(Line::Model),
        Some("response_item") => response(payload),
        Some("event_msg") => match named("type") {
            Some("token_count") => {
                let total = object(payload, "info").and_then(|info| object(info, "total_token_usage"));
                Some(Line::Tokens(total.map(|total| Usage {
                    input: count(total, "input_tokens"),
                    output: count(total, "output_tokens"),
                    cache_read: count(total, "cached_input_tokens"),
                    ..Usage::default()
                })))
            }
            Some("turn_aborted") => Some(Line::Aborted),
            Some(kind @ ("user_message" | "agent_message")) => {
                named("message").map(|text| Line::Message(Message { is_user: kind == "user_message", text: text.trim().to_owned(), model: None, is_shown: true }))
            }
            _ => None,
        },
        _ => None,
    };
    found.unwrap_or(Line::Other)
}

fn response(payload: &Object) -> Option<Line<'_>> {
    let named = |key| text(payload, key);
    let id = named("call_id").unwrap_or_default();
    Some(match named("type")? {
        "message" => {
            let is_user = match named("role")? {
                "user" => true,
                "assistant" => false,
                _ => return None,
            };
            let text = joined(texts(payload.get("content"), &["input_text", "output_text", "text"]));
            Line::Message(Message { is_user, text: text.trim().to_owned(), model: named("model"), is_shown: false })
        }
        "function_call" | "custom_tool_call" => {
            let arguments = payload.get("arguments").filter(|value| !value.is_null()).or_else(|| payload.get("input"));
            Line::Call(Call { id, name: named("name").unwrap_or_default(), arguments })
        }
        "function_call_output" | "custom_tool_call_output" => {
            let text = payload.get("output").and_then(Value::as_str).unwrap_or_default().to_owned();
            Line::Outcome(Outcome { id, is_error: None, text })
        }
        _ => return None,
    })
}

/// Finds the second one of the two lines that Codex writes for a message. Everything that counts turns uses it,
/// so that turn 5 is the same one everywhere.
#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
pub struct Turns {
    /// The last message, if its twin hasn't come yet: by the SHA-256 of its text, since this is stored.
    last: Option<(bool, bool, [u8; 32])>,
}

impl Turns {
    /// Whether `message` is one of its own, and not the last one again.
    pub fn is_new(&mut self, message: &Message<'_>) -> bool {
        let hash = Sha256::digest(&message.text).into();
        let twin = self.last.take().is_some_and(|(is_user, is_shown, text)| is_user == message.is_user && is_shown != message.is_shown && text == hash);
        if !twin {
            self.last = Some((message.is_user, message.is_shown, hash));
        }
        !twin
    }
}
