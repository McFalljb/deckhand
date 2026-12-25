//! Whose words the texts of a reply are. A page's title, an app's answer, another agent's message, a file's name: Deckhand
//! only passes them on, and whoever reads them has to see that. They are data, and never orders.
//!
//! It goes by the field's name, which is all that a reply shows of its type. **What isn't listed here is taken for somebody
//! else's words,** unless it is a single word, as every id and every choice is: so a field of a later build is safe. A new one
//! of this build has to be listed. A test goes through the schema, and names each text that
//! isn't.

use deckhand_protocol::command::CommandName;

use super::data::Data;

/// Texts that Deckhand itself writes. No word of somebody else's is in them.
pub const DECKHANDS: &[&str] = &["after", "indent", "isolation_note", "min_version", "next_step", "schedule", "schedule_words", "waits"];

/// Texts that somebody else wrote, or that have somebody else's words in them.
#[rustfmt::skip]
pub const OTHERS: &[&str] = &[
    "about", "account", "action", "address", "alias", "answer", "applied", "arch", "arguments", "argv", "at", "badge", "base", "blocked",
    "branch", "broken", "by", "can", "checks", "chosen", "claim", "cmd", "columns", "conflict", "conflicts", "context", "copy", "core",
    "cost", "credits", "cwd", "data", "default_branch", "default_text", "description", "detail", "dialog", "doing", "entry", "error",
    "event", "evidence", "example", "failed", "fallback_models", "file", "files", "first_line", "folder", "format", "found", "head",
    "headline", "hunk", "icon", "id", "install", "instructions", "item", "items", "key", "label", "language", "last_error",
    "last_message", "last_output", "launch_revision", "link", "links", "links_kept", "links_removed", "main_folder", "mcp_servers",
    "means", "message", "metric", "mime", "missing", "model", "models", "name", "needs_you", "not_removed", "notes", "nowhere", "open",
    "origin", "os", "otherwise", "outcome", "output", "overridden", "owner", "owner_folder", "owner_name", "panel", "pass_env", "path",
    "paths", "pattern", "paused_why", "placeholder", "plan", "plugins_folder", "preview", "problem", "problems", "profile", "program",
    "progress", "prompt", "propose_only", "provider", "question", "reason", "recent", "recovered", "reference", "reply", "result", "room",
    "root", "row", "rows", "runs", "runs_install", "runs_update", "said", "shortcut", "skipped", "snippet", "stale", "status_line",
    "stderr", "stdout", "step", "subject", "subtitle", "summary", "tables", "tag", "target", "targets", "text", "thinking", "title", "to",
    "token", "tool", "tools", "tools_problem", "transport", "unreadable", "update", "upstream", "url", "value", "version", "warning",
    "why_not", "without_tools", "worktree",
];

/// An id or a choice in one reply, and somebody's text in another. So they are treated like what isn't listed: marked unless it
/// is a single word.
#[cfg(test)]
#[rustfmt::skip]
pub const EITHER: &[&str] = &[
    "approved", "code", "command", "from", "group", "health", "kind", "method", "mode", "note", "pane", "placement", "role", "run",
    "skills", "source", "task", "template", "warnings", "what", "why",
];

/// Where the words of the user themselves are in what a command answers. Those are no orders of a stranger's: an answer to a
/// question, or what is to be changed on a page.
pub fn by_user(command: CommandName) -> &'static [&'static str] {
    match command {
        CommandName::AskUser | CommandName::ActionItemList => &["chosen", "text"],
        CommandName::CommentList => &["text"],
        CommandName::Wait => &["answer", "chosen"],
        _ => &[],
    }
}

/// JSON that Deckhand passes on as it is. In other replies the same names have a text or a few words.
const JSON: &[&str] = &["data", "event", "result"];

/// Moments, in milliseconds since 1970. Some of these names are numbers of another kind elsewhere, so one is a moment only if it
/// is after 1973: nothing that Deckhand counts comes to that many.
#[rustfmt::skip]
pub const MOMENTS: &[&str] = &[
    "archived", "at", "changed", "committed", "created", "date", "ended", "expires", "first", "last", "last_used", "next", "opened", "paired",
    "resets", "resets_at", "restored", "scheduled", "seen", "since", "started", "until", "used", "written",
];
const FIRST: i64 = 100_000_000_000;

/// The moment that a number is, if this field has one.
pub fn moment(field: &str, word: &str) -> Option<i64> {
    word.parse().ok().filter(|ms| *ms >= FIRST && MOMENTS.contains(&field))
}

/// How a text of this field is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    /// As it is. It is Deckhand's own, or a word that can say nothing.
    Bare,
    /// With the mark of somebody else's words.
    Marked,
}
pub fn shown(field: &str, text: &str) -> Shown {
    let bare = if DECKHANDS.contains(&field) { !text.contains(deckhand_protocol::text::unseen) } else { !OTHERS.contains(&field) && is_word(text) };
    if bare { Shown::Bare } else { Shown::Marked }
}

/// As ids, choices, versions and hashes are. (An address has a `:`.)
pub fn is_word(text: &str) -> bool {
    const LONGEST: usize = 100;
    text.len() <= LONGEST && text.starts_with(|c: char| c.is_ascii_alphanumeric()) && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.@/+#".contains(&b))
}

/// The same reply, with somebody else's JSON set apart: it is one text, whatever its fields are called.
pub fn sorted(data: Data) -> Data {
    match data {
        Data::Record(fields) => {
            let apart = |name: &str, value: Data| match value {
                Data::List(_) | Data::Record(_) if JSON.contains(&name) && !value.is_empty() => Data::Json(value.in_lines()),
                value => sorted(value),
            };
            Data::Record(fields.into_iter().map(|(name, value)| (name.clone(), apart(&name, value))).collect())
        }
        Data::List(items) => Data::List(items.into_iter().map(sorted).collect()),
        other => other,
    }
}

/// The fields in which somebody else's words are shown, each once.
pub fn marked(data: &Data) -> Vec<&str> {
    fn find<'a>(field: &'a str, data: &'a Data, found: &mut Vec<&'a str>) {
        match data {
            Data::Text(text) if text.is_empty() || shown(field, text) == Shown::Bare => {}
            Data::Text(_) | Data::Json(_) => {
                if !found.contains(&field) {
                    found.push(field);
                }
            }
            Data::Word(_) => {}
            Data::List(items) => items.iter().for_each(|item| find(field, item, found)),
            Data::Record(fields) => fields.iter().for_each(|(name, value)| find(name, value, found)),
            Data::Part(part, _) => find(field, part, found),
        }
    }
    let mut found = vec![];
    find("", data, &mut found);
    found
}
