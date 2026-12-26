//! Which file has which chat, by the way to it from the folder where an agent keeps its chats.

use super::{Clean, Harness, key, pi};
use crate::credentials::{is_secret_folder, is_secret_name};

/// A chat, as the name of its file has it. What the file says itself counts more ([`super::About::conversation`]).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Named {
    /// The harness's own name for it.
    pub conversation: String,
    /// Another chat started it, and it hangs below that one.
    pub helper: Option<Helper>,
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Helper {
    /// The way to the file with the chat that started it, from the same folder. Which chat that is, only the file says: it can have
    /// another name.
    pub of: String,
    /// What the helper is for, if the folder is named for it.
    pub role: Option<Clean>,
}

impl Harness {
    /// Where the chats are, right in the folder of an account. (Atlas's are in a folder of Deckhand's, as Pi's.)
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
            Self::Copilot => 1,
            Self::Claude => 3,
            Self::Codex => 4,
            Self::Pi => 5,
            Self::Antigravity => 0,
        }
    }
    /// Whether there may be chats in a folder, by the way to it. What a helper hands over isn't one.
    pub fn enters(self, way: &str) -> bool {
        let can_have_some = match self {
            // (beside its helpers, below a chat, are the long outputs of its programs)
            Self::Claude => way.split('/').count() < 3 || way.ends_with("/subagents"),
            _ => !way.ends_with("/subagents"),
        };
        can_have_some && !way.split('/').any(is_passed_over)
    }
    /// `None`: there is no chat in it, or one that nobody is to find: v1 passed over what is hidden, or named like a secret.
    pub fn chat_at(self, way: &str) -> Option<Named> {
        if way.split('/').any(is_passed_over) {
            return None;
        }
        let parts: Vec<&str> = way.split('/').collect();
        let (conversation, helper) = match (self, &*parts) {
            (Self::Claude, [_, file]) => (chat_file(file).filter(|name| !name.starts_with("agent-"))?.to_owned(), None),
            // (two chats can have helpers of one name)
            (Self::Claude, [folder, chat, "subagents", file]) => {
                (format!("{chat}/{}", chat_file(file).filter(|name| name.starts_with("agent-"))?), Some(Helper { of: format!("{folder}/{chat}.jsonl"), role: None }))
            }
            (Self::Codex, [.., file]) => (last_id(chat_file(file.trim_end_matches(".zst"))?.strip_prefix("rollout-")?).to_owned(), None),
            (Self::Copilot, [chat, "events.jsonl"]) => ((*chat).to_owned(), None),
            (Self::Pi, [folder, starter, run @ .., "session.jsonl"]) if run.last().is_some_and(|run| run.starts_with("run-")) => {
                (run.join("/"), Some(Helper { of: format!("{folder}/{starter}.jsonl"), role: role(run) }))
            }
            (Self::Pi, [file] | [_, file]) => (after_time(chat_file(file).filter(|_| !looks_secret(file))?).to_owned(), None),
            (Self::Antigravity, ["conversation_summaries.db", chat]) => ((*chat).to_owned(), None),
            _ => return None,
        };
        // (if nobody is to find the one that started it, nobody finds the helper. And what is cut out of a file's name can be a part of a
        // secret that no longer looks like one)
        let is_found = helper.as_ref().is_none_or(|helper| self.chat_at(&helper.of).is_some()) && parts.last().is_some_and(|file| key(file).is_some());
        key(&conversation).filter(|name| !name.is_empty() && is_found).map(|conversation| Named { conversation, helper })
    }
}

/// Files and folders of these names have no chats.
fn is_passed_over(name: &str) -> bool {
    name.starts_with('.') || is_secret_folder(name) || matches!(name, "subagent-artifacts" | "node_modules")
}
/// Pi names a chat's file as its user wants.
fn looks_secret(file: &str) -> bool {
    let name = file.to_lowercase();
    is_secret_name(&name) || ["password", "passwd", "private_key", "private-key", "api_key", "api-key"].iter().any(|word| name.contains(word))
}
fn chat_file(name: &str) -> Option<&str> {
    name.strip_suffix(".jsonl")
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
/// `deckhand.worker/run-1`, or `review-deckhand.reviewer/run-0`. One of Deckhand's own can stand there without `deckhand.`.
fn role(run: &[&str]) -> Option<Clean> {
    const OURS: [&str; 4] = ["worker", "reviewer", "researcher", "simplifier"];
    let named = |folder: &str| {
        let folder = folder.trim().to_lowercase();
        let own = || OURS.iter().map(|role| (role, format!("deckhand.{role}"))).find(|(role, full)| folder == **role || folder.contains(full)).map(|it| it.1);
        folder.starts_with("deckhand.").then(|| pi::role(&folder)).flatten().or_else(own)
    };
    run.iter().filter(|folder| !folder.starts_with("run-")).find_map(|folder| named(folder)).map(Clean::from)
}
