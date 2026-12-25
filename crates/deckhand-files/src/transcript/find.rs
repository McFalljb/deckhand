//! Which file has which chat, by the way to it from the folder where an agent keeps its chats.

use super::Harness;

/// A chat, as the name of its file has it. What the file says itself counts more ([`super::About::conversation`]).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Named {
    /// The harness's own name for it.
    pub conversation: String,
    /// The chat that started this one, a helper's.
    pub parent: Option<String>,
}

impl Harness {
    /// Where the chats are, in the folder of an account. (Atlas's are in a folder of Deckhand's, as Pi's.)
    pub const fn chats_in(self) -> &'static str {
        match self {
            Self::Claude => "projects",
            Self::Codex | Self::Pi => "sessions",
            Self::Copilot => "session-state",
            Self::Antigravity => "antigravity-cli",
        }
    }
    /// Folders within folders, as far down as chats are.
    pub const fn depth(self) -> usize {
        match self {
            Self::Claude | Self::Copilot => 1,
            Self::Codex => 3,
            Self::Pi => 5,
            Self::Antigravity => 0,
        }
    }
    /// Whether there may be chats in a folder of this name. What a helper of Pi's hands over isn't one.
    pub fn enters(self, name: &str) -> bool {
        !name.starts_with('.') && !matches!(name, "subagent-artifacts" | "subagents" | "node_modules")
    }
    /// `None`: there is no chat in it, or one that belongs to another file, like those of Claude Code's helpers.
    pub fn chat_at(self, way: &str) -> Option<Named> {
        let parts: Vec<&str> = way.split('/').collect();
        let rollout = |file: &str| Some(last_id(file.strip_prefix("rollout-")?.trim_end_matches(".zst").strip_suffix(".jsonl")?).to_owned());
        let named = |conversation: &str, parent| Some(Named { conversation: conversation.into(), parent }).filter(|it| !it.conversation.is_empty());
        match (self, &*parts) {
            (Self::Claude, [_, file]) => named(file.strip_suffix(".jsonl").filter(|name| !name.starts_with("agent-"))?, None),
            (Self::Codex, [.., file]) => named(&rollout(file)?, None),
            (Self::Copilot, [chat, "events.jsonl"]) => named(chat, None),
            (Self::Pi, [_, starter, run @ .., "session.jsonl"]) if run.last().is_some_and(|run| run.starts_with("run-")) => named(&run.join("/"), Some(after_time(starter).into())),
            (Self::Pi, [file] | [_, file]) => named(after_time(file.strip_suffix(".jsonl")?), None),
            (Self::Antigravity, ["conversation_summaries.db", chat]) => named(chat, None),
            _ => None,
        }
    }
}

/// `2026-12-01T10-00-00-<id>`, where the id is a UUID in every file that Codex makes.
fn last_id(name: &str) -> &str {
    const UUID: usize = 36;
    name.len().checked_sub(UUID).and_then(|at| name.get(at..)).filter(|id| id.bytes().all(|byte| byte.is_ascii_hexdigit() || byte == b'-')).unwrap_or(name)
}
/// `<time>_<id>`
fn after_time(name: &str) -> &str {
    name.rsplit_once('_').map_or(name, |(_, id)| id)
}
