//! Copilot: `~/.copilot/session-state/<chat>/events.jsonl`.

use super::{Call, Object, Outcome, filled, key, object, text};
use serde_json::Value;

/// What a line is.
#[derive(Clone, PartialEq, Debug)]
pub enum Line<'a> {
    Start(Start<'a>),
    /// The model of the turns after it.
    Model(&'a str),
    User(&'a str),
    /// An answer in this chat. One of a helper that it started is [`Line::Other`].
    Answer {
        text: &'a str,
        model: Option<&'a str>,
    },
    Call(Call<'a>),
    Outcome(Outcome<'a>),
    Skill {
        name: &'a str,
        path: Option<&'a str>,
    },
    Aborted,
    Other,
}

/// The start of a chat, or of going on with it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Start<'a> {
    pub is_resumed: bool,
    pub id: Option<&'a str>,
    pub folder: Option<&'a str>,
    pub model: Option<&'a str>,
    pub time: Option<&'a str>,
}

pub fn line(line: &Object) -> Line<'_> {
    let Some(data) = object(line, "data") else { return Line::Other };
    let named = |key| text(data, key);
    let said = || named("content").unwrap_or_default().trim();
    let id = named("toolCallId").unwrap_or_default();
    match text(line, "type").unwrap_or_default() {
        kind @ ("session.start" | "session.resume") => Line::Start(Start {
            is_resumed: kind == "session.resume",
            id: named("sessionId").map(str::trim),
            folder: [object(data, "context"), Some(data)].into_iter().flatten().filter_map(|of| text(of, "cwd")).find(|folder| folder.starts_with('/')),
            model: named("selectedModel"),
            time: named("startTime"),
        }),
        "session.model_change" => named("newModel").map_or(Line::Other, Line::Model),
        "abort" => Line::Aborted,
        "user.message" => Line::User(said()),
        "assistant.message" if filled(data, "parentToolCallId").is_none() => Line::Answer { text: said(), model: named("model") },
        "tool.execution_start" => {
            let name = filled(data, "toolName").or(named("name")).unwrap_or_default();
            Line::Call(Call { id, name, arguments: data.get("arguments") })
        }
        "tool.execution_complete" => Line::Outcome(outcome(data, id)),
        "skill.invoked" => named("name").map_or(Line::Other, |name| Line::Skill { name, path: named("path") }),
        _ => Line::Other,
    }
}

fn outcome<'a>(data: &'a Object, id: &'a str) -> Outcome<'a> {
    let result = object(data, "result").map_or_else(|| text(data, "result"), |result| text(result, "content"));
    let error = match data.get("error") {
        Some(Value::Object(error)) => Some(filled(error, "message")),
        Some(Value::String(error)) if !error.is_empty() => Some(Some(error.as_str())),
        _ => None,
    };
    let is_error = if error.is_some() { Some(true) } else { data.get("success").and_then(Value::as_bool).map(|success| !success) };
    Outcome { id, is_error, text: error.flatten().or(result).unwrap_or_default().to_owned() }
}

/// Where a chat is, from the `workspace.yaml` beside its file: an old one doesn't say it itself. A path that YAML writes with escapes
/// isn't guessed, and one with a secret in it isn't told.
pub fn folder_of_workspace(file: &str) -> Option<String> {
    let folder = file.lines().find_map(|line| line.strip_prefix("cwd:"))?.trim();
    let plain = |quote| folder.strip_prefix(quote).and_then(|rest| rest.strip_suffix(quote)).filter(|path| !path.contains('\\'));
    let folder = plain('"').or_else(|| plain('\'')).unwrap_or(folder);
    key(folder).filter(|folder| folder.starts_with('/') && !folder.contains(char::is_control))
}
