//! Pi: `<its folder>/sessions/<folder>/<time>_<chat>.jsonl`.

use super::{Call, Object, Outcome, Usage, as_count, cost, count, filled, joined, milliseconds, object, objects, output, text, texts};
use serde_json::Value;

/// What a line is.
#[derive(Clone, PartialEq, Debug)]
pub enum Line<'a> {
    Start(Header<'a>),
    /// The name that the user gave the chat.
    Name(&'a str),
    Model {
        provider: Option<&'a str>,
        model: Option<&'a str>,
    },
    /// The chat so far was replaced by a summary.
    Compacted {
        summary: Option<&'a str>,
        tokens_before: u64,
        usage: Option<Usage>,
    },
    BranchSummary {
        usage: Option<Usage>,
    },
    /// What an extension wrote down.
    Custom {
        kind: &'a str,
        data: Option<&'a Object>,
    },
    Message(Message<'a>),
    /// What the model was told and nobody said. All that is read in it is the role of a helper agent
    /// ([`active_agent`]), which may be in a message of the user's too.
    Instructions {
        role: Option<String>,
    },
    /// What a program that Pi started gave back.
    Outcome {
        tool: &'a str,
        outcome: Outcome<'a>,
        /// Milliseconds since 1970.
        time: Option<u64>,
        /// How long it took.
        milliseconds: Option<u64>,
    },
    Other,
}

/// The first line of a chat.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Header<'a> {
    pub id: Option<&'a str>,
    pub folder: Option<&'a str>,
    pub time: Option<&'a str>,
    pub provider: Option<&'a str>,
    pub model: Option<&'a str>,
}

/// What the user or the model said.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Message<'a> {
    pub is_user: bool,
    pub provider: Option<&'a str>,
    pub model: Option<&'a str>,
    pub stop_reason: Option<&'a str>,
    pub error: Option<&'a str>,
    /// Milliseconds since 1970.
    pub time: Option<u64>,
    /// Only for an answer.
    pub usage: Option<Usage>,
    content: Option<&'a Value>,
}

impl Header<'_> {
    /// `provider/model`, or the part that there is.
    pub fn full_model(&self) -> Option<String> {
        let model = self.model?;
        Some(self.provider.map_or_else(|| model.to_owned(), |provider| format!("{provider}/{model}")))
    }
}

/// The header of a chat, from its first line.
pub fn header(line: &Object) -> Option<Header<'_>> {
    let named = |key| text(line, key);
    // a full name has its provider in it
    let full = filled(line, "model");
    (named("type") == Some("session")).then(|| Header {
        id: named("id"),
        folder: named("cwd"),
        time: named("timestamp"),
        provider: filled(line, "provider").filter(|_| full.is_none()),
        model: full.or_else(|| filled(line, "modelId")),
    })
}

/// Where a chat was, from its first line, which in an old Pi's file doesn't say that it is the header.
pub fn folder(line: &Object) -> Option<&str> {
    text(line, "cwd")
}

pub fn line(line: &Object) -> Line<'_> {
    let named = |key| text(line, key);
    let summed = || object(line, "usage").map(usage);
    let found = match named("type") {
        Some("session") => header(line).map(Line::Start),
        Some("session_info") => named("name").map(Line::Name),
        Some("model_change") => Some(Line::Model { provider: named("provider"), model: named("modelId") }),
        Some("compaction") => Some(Line::Compacted { summary: named("summary"), tokens_before: count(line, "tokensBefore"), usage: summed() }),
        Some("branch_summary") => Some(Line::BranchSummary { usage: summed() }),
        Some("custom") => named("customType").map(|kind| Line::Custom { kind, data: object(line, "data") }),
        Some("message") => object(line, "message").and_then(message),
        _ => None,
    };
    found.unwrap_or(Line::Other)
}

fn message(message: &Object) -> Option<Line<'_>> {
    let named = |key| text(message, key);
    let content = message.get("content");
    let is_user = match named("role")? {
        "user" => true,
        "assistant" => false,
        "system" | "developer" => return Some(Line::Instructions { role: texts(content, &[]).find_map(active_agent) }),
        "toolResult" => {
            let took = |of: &Object| of.get("durationMs").filter(|value| value.as_f64().is_some_and(|n| n >= 0.0)).and_then(as_count);
            return Some(Line::Outcome {
                tool: named("toolName").unwrap_or_default(),
                outcome: Outcome { id: named("toolCallId").unwrap_or_default(), is_error: message.get("isError").and_then(Value::as_bool), text: output(content) },
                time: milliseconds(message, "timestamp"),
                milliseconds: took(message).or_else(|| took(object(message, "details")?)),
            });
        }
        _ => return None,
    };
    let usage = object(message, "usage").filter(|_| !is_user).map(|of| {
        let usage = usage(of);
        Usage { cost: if usage.cost > 0.0 { usage.cost } else { cost(message, "costUSD") }, ..usage }
    });
    Some(Line::Message(Message {
        is_user,
        provider: named("provider"),
        model: named("model"),
        stop_reason: named("stopReason"),
        error: named("errorMessage"),
        time: milliseconds(message, "timestamp"),
        usage,
        content,
    }))
}

impl<'a> Message<'a> {
    /// Its parts of text, or its only one.
    pub fn texts(&self) -> impl Iterator<Item = &'a str> {
        texts(self.content, &["text"])
    }

    /// All of its text.
    pub fn text(&self) -> String {
        joined(self.texts())
    }

    pub fn calls(&self) -> impl Iterator<Item = Call<'a>> {
        let parts = objects(self.content.filter(|_| !self.is_user)).filter(|part| matches!(text(part, "type"), Some("toolCall" | "tool_use")));
        parts.map(|part| Call {
            id: text(part, "id").unwrap_or_default(),
            name: text(part, "name").unwrap_or_default(),
            arguments: part.get("arguments").filter(|value| !value.is_null()).or_else(|| part.get("input")),
        })
    }
}

/// The usage of an answer. `agyActual` has the real counts where Antigravity shows other ones, each by itself.
fn usage(of: &Object) -> Usage {
    let actual = object(of, "agyActual");
    let read = |key: &str, other: &str| {
        let shown = Some(count(of, key)).filter(|n| *n > 0).unwrap_or_else(|| count(of, other));
        actual.and_then(|actual| as_count(actual.get(key)?)).unwrap_or(shown)
    };
    let total = object(of, "cost").map_or(0.0, |of| cost(of, "total"));
    Usage {
        input: read("input", "input_tokens"),
        output: read("output", "output_tokens"),
        cache_read: read("cacheRead", "cache_read_input_tokens"),
        cache_write: read("cacheWrite", "cache_creation_input_tokens"),
        cost: if total > 0.0 { total } else { cost(of, "costUSD") },
    }
}

/// The role of a helper agent, from the header of its chat or from what an extension wrote down: by its name, or by its instructions.
pub fn role_of(it: &Object) -> Option<String> {
    const NAMES: [&str; 7] = ["agentRole", "agent_role", "subagentRole", "subagent_role", "subagent", "agent", "role"];
    const INSTRUCTIONS: [&str; 4] = ["systemPrompt", "system_prompt", "customPrompt", "prompt"];
    let named = NAMES.iter().find_map(|key| role(text(it, key)?));
    named.or_else(|| INSTRUCTIONS.iter().find_map(|key| active_agent(text(it, key)?)))
}

/// The role of a helper agent, such as `deckhand.worker`, from the `<active_agent name="…"/>` in its instructions.
pub fn active_agent(text: &str) -> Option<String> {
    let mut rest = text;
    while let Some((_, after)) = rest.split_once("<active_agent") {
        let tag;
        (tag, rest) = after.split_once('>')?;
        let name = tag.split_once("name=").and_then(|(_, value)| {
            let value = value.trim_start();
            let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            role(value[1..].split_once(quote)?.0)
        });
        if name.is_some() {
            return name;
        }
    }
    None
}

/// The name of a role as it is written, or `None` if it says nothing: `user`, or another agent's name.
pub fn role(name: &str) -> Option<String> {
    const NOT_ROLES: [&str; 13] = ["pi", "claude", "codex", "copilot", "system", "user", "assistant", "tool", "developer", "true", "false", "subagent", ""];
    let name = name.trim().to_lowercase();
    let name = name.trim_matches(|c| "\"'`<>()[]{}:;,".contains(c));
    let is_plain = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || b".-_".contains(&c);
    let is_role = name.len() <= 64 && !NOT_ROLES.contains(&name) && !name.contains("..") && name.bytes().all(is_plain) && !name.starts_with(['.', '-', '_']);
    is_role.then(|| name.to_owned())
}
