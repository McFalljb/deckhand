//! Claude Code: `~/.claude/projects/<folder>/<chat>.jsonl`.

use super::{Call, Object, Outcome, Usage, cost, count, filled, is_set, joined, object, objects, output, text, texts};
use serde_json::Value;

/// Whether a person started a chat, or a program: a helper agent, or one that uses the SDK.
///
/// Only the first lines of the conversation decide. A chat of a person's often has attachments further down that
/// an SDK wrote, and it is still theirs.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Origin {
    helper: Option<bool>,
    sdk: Option<bool>,
}

impl Origin {
    /// Takes the next line into account. False if it is a helper's and so not a part of this chat.
    pub fn see(&mut self, line: &Object) -> bool {
        if let Some(is_helper) = line.get("isSidechain").and_then(Value::as_bool) {
            self.helper.get_or_insert(is_helper);
            if is_helper {
                return false;
            }
        }
        if is_turn(line) {
            let is_sdk = filled(line, "entrypoint") == Some("sdk-ts");
            // one line that isn't the SDK's is enough
            self.sdk = Some(self.sdk.unwrap_or(true) && (is_sdk || (self.sdk.is_some() && filled(line, "entrypoint").is_none())));
        }
        true
    }

    /// Whether a person has it, and not a helper or a program over the SDK. `None`: only a program so far. One line that isn't the SDK's
    /// makes it a person's.
    pub fn is_a_persons(self) -> Option<bool> {
        match self {
            Self { helper: Some(true), .. } => Some(false),
            Self { sdk: Some(true), .. } => None,
            _ => Some(true),
        }
    }
}

/// A line of what was said, and not one that Claude Code added or a summary.
fn is_turn(line: &Object) -> bool {
    matches!(text(line, "type"), Some("user" | "assistant")) && !is_set(line, "isMeta") && !is_set(line, "isCompactSummary")
}

/// What a line is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Line<'a> {
    /// The title that the user gave the chat.
    OwnTitle(&'a str),
    /// One that a model did.
    Title(&'a str),
    Summary(&'a str),
    /// The chat so far was replaced by a summary.
    Compacted,
    Message(Message<'a>),
    Other,
}

/// A line with a message in it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Message<'a> {
    pub is_user: bool,
    /// Whether it was said. The other ones, such as a summary or a kind that isn't known, only count for their usage,
    /// and nothing of their content is given.
    pub is_turn: bool,
    pub id: Option<&'a str>,
    pub model: Option<&'a str>,
    pub stop_reason: Option<&'a str>,
    /// What went wrong, in Claude Code's word for it.
    pub error: Option<&'a str>,
    pub is_api_error: bool,
    /// Only for an answer.
    pub usage: Option<Usage>,
    pub has_thinking: bool,
    /// Only if it was said.
    content: Option<&'a Value>,
}

pub fn line(line: &Object) -> Line<'_> {
    let named = |key| text(line, key);
    let found = match named("type") {
        Some("custom-title") => named("customTitle").map(Line::OwnTitle),
        Some("ai-title") => named("aiTitle").map(Line::Title),
        Some("summary") => named("summary").map(Line::Summary),
        Some("system") => (named("subtype") == Some("compact_boundary")).then_some(Line::Compacted),
        _ => message(line).map(Line::Message),
    };
    found.unwrap_or(Line::Other)
}

fn message(line: &Object) -> Option<Message<'_>> {
    let message = object(line, "message")?;
    let is_user = match text(message, "role")? {
        "user" => true,
        "assistant" => false,
        _ => return None,
    };
    let usage = object(message, "usage").filter(|_| !is_user).map(|usage| Usage {
        input: count(usage, "input_tokens"),
        output: count(usage, "output_tokens"),
        cache_read: count(usage, "cache_read_input_tokens"),
        cache_write: count(usage, "cache_creation_input_tokens"),
        cost: Some(cost(line, "costUSD")).filter(|cost| *cost > 0.0).unwrap_or_else(|| cost(message, "costUSD")),
    });
    let is_turn = is_turn(line);
    let content = message.get("content");
    Some(Message {
        is_user,
        is_turn,
        id: text(message, "id"),
        model: text(message, "model"),
        stop_reason: text(message, "stop_reason"),
        error: text(line, "error"),
        is_api_error: is_set(line, "isApiErrorMessage"),
        usage,
        has_thinking: !is_user && objects(content).any(|part| matches!(text(part, "type"), Some("thinking" | "redacted_thinking"))),
        content: content.filter(|_| is_turn),
    })
}

impl<'a> Message<'a> {
    fn parts(&self, kind: &'static str) -> impl Iterator<Item = &'a Object> {
        objects(self.content).filter(move |part| text(part, "type") == Some(kind))
    }

    /// Its parts of text, or its only one.
    pub fn texts(&self) -> impl Iterator<Item = &'a str> {
        texts(self.content, &["text"])
    }

    /// All of its text.
    pub fn text(&self) -> String {
        joined(self.texts()).trim().to_owned()
    }

    pub fn calls(&self) -> impl Iterator<Item = Call<'a>> {
        self.parts("tool_use").map(|part| Call { id: text(part, "id").unwrap_or_default(), name: text(part, "name").unwrap_or_default(), arguments: part.get("input") })
    }

    pub fn outcomes(&self) -> impl Iterator<Item = Outcome<'a>> {
        self.parts("tool_result").map(|part| Outcome { id: text(part, "tool_use_id").unwrap_or_default(), is_error: part.get("is_error").and_then(Value::as_bool), text: output(part.get("content")) })
    }
}
