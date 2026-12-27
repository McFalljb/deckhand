//! Read only public settings, never the account file. Server commands, arguments and addresses stay out of the result.

use crate::{
    engine::io::{Outside, files::Over},
    harness::{Has, Lists, Models},
    model::place::Place,
};
use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    text::Line,
};
use serde_json::Value;
use std::sync::LazyLock;

pub(super) fn has() -> Has<'static> {
    static MODELS: LazyLock<[Line; 3]> = LazyLock::new(|| ["sonnet", "opus", "haiku"].map(Line::cleaned));
    Has {
        words: &[("read", &["Read"]), ("search", &["Grep", "Glob"]), ("edit", &["Write", "Edit", "NotebookEdit"]), ("execute", &["Bash"]), ("web", &["WebFetch", "WebSearch"])],
        models: Models::These(&*MODELS),
        tools: None,
    }
}

pub(super) fn lists(outside: &mut dyn Outside, home: &Place) -> Result<Lists, Refusal> {
    let mut result = Lists::default();
    let name = |it: &str| (1..=128).contains(&it.len()) && it.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-@/".contains(&b)) && deckhand_files::secrets::hidden(it) == it;
    for which in ["settings.json", ".mcp.json"] {
        let bad = || Refusal::new(ErrorCode::NotReadable, format!("Claude Code's {which} isn't a settings object."));
        let at = home.inside(which).ok_or_else(bad)?;
        let read = match outside.files().read(&at, 4 << 20, Over::Refuse) {
            Err(why) if why.code() == ErrorCode::NotFound => continue,
            read => read?,
        };
        let settings: serde_json::Map<String, Value> = serde_json::from_slice(&read.bytes).map_err(|_| bad())?;
        if which == "settings.json"
            && let Some(plugins) = settings.get("enabledPlugins").and_then(Value::as_object)
        {
            result.plugins.extend(plugins.iter().filter(|(id, _)| name(id)).filter_map(|(id, on)| Some((id.clone(), on.as_bool()?))).take(256));
        }
        if let Some(servers) = settings.get("mcpServers").and_then(Value::as_object) {
            for (id, server) in servers.iter().filter(|(id, server)| name(id) && server.is_object()).take(256) {
                let word = server.get("type").and_then(Value::as_str).filter(|it| (1..=16).contains(&it.len()) && it.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)));
                let transport = word.or_else(|| server.get("command").map(|_| "stdio"));
                result.servers.insert(id.clone(), transport.map(str::to_ascii_lowercase));
            }
        }
    }
    Ok(result)
}
