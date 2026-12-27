//! Chat log for terminal-less ACP agents and the `ViewName::Chat` builder.

use std::collections::BTreeMap;

use deckhand_files::secrets;
use deckhand_protocol::{
    agent::{Todo, TodoState},
    caller::Caller,
    id::AgentId,
    number::Serial,
    table::Table,
    text::{Line, Wall},
    view::{ChatItem, ChatPlan, ChatSaid, ChatText, ChatTool},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    Acp,
    evidence::{ToolEvidence, clean_one_line},
};
use crate::{activity, harness, limits::ACP_CHAT_ITEMS_MAX, views::See};

const CHAT_TEXT_BYTES_MAX: usize = 64 * 1024;

/// Bounded per-channel chat items stored durably inside `Channel`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChatLog {
    #[serde(default = "first_serial")]
    pub next_serial: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub items: BTreeMap<Serial, ChatItem>,
    /// Maps ACP `toolCallId` to its `ChatTool` serial so `tool_call_update` updates the card in place.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tool_serials: BTreeMap<String, Serial>,
}

fn first_serial() -> u64 {
    1
}

impl ChatLog {
    fn alloc_serial(&mut self) -> Serial {
        let n = self.next_serial.max(1);
        self.next_serial = n.saturating_add(1);
        Serial::new(n).unwrap_or(Serial::MAX)
    }

    fn enforce_cap(&mut self) {
        while self.items.len() > ACP_CHAT_ITEMS_MAX {
            let Some(&oldest) = self.items.keys().next() else { break };
            self.items.remove(&oldest);
            self.tool_serials.retain(|_, serial| *serial != oldest);
        }
    }

    fn push(&mut self, at: Wall, said: ChatSaid) -> Serial {
        self.finish_streaming();
        let serial = self.alloc_serial();
        self.items.insert(serial, ChatItem { at, said });
        self.enforce_cap();
        serial
    }

    pub fn push_user(&mut self, at: Wall, prompt: &str) {
        let clean = truncate_utf8(&secrets::hidden_in_a_prompt(prompt), CHAT_TEXT_BYTES_MAX);
        self.push(at, ChatSaid::User(ChatText { text: clean, unfinished: None }));
    }

    pub fn push_note(&mut self, at: Wall, note: &str) {
        let clean = truncate_utf8(&secrets::hidden(note), CHAT_TEXT_BYTES_MAX);
        self.push(at, ChatSaid::Note(ChatText { text: clean, unfinished: None }));
    }

    /// Appends a streamed agent text or thinking chunk, coalescing into the latest unfinished item of the same kind.
    /// Redacts secrets across the concatenated item text (never only per-chunk) so split secrets are always caught.
    pub fn push_chunk(&mut self, at: Wall, is_thought: bool, chunk: &str) {
        if chunk.is_empty() {
            return;
        }
        if let Some((_, last)) = self.items.iter_mut().next_back() {
            let target = match (&mut last.said, is_thought) {
                (ChatSaid::Thinking(t), true) if t.unfinished == Some(true) => Some(t),
                (ChatSaid::Agent(t), false) if t.unfinished == Some(true) => Some(t),
                _ => None,
            };
            if let Some(t) = target {
                if t.text.len() < CHAT_TEXT_BYTES_MAX {
                    let room = CHAT_TEXT_BYTES_MAX.saturating_sub(t.text.len()).saturating_add(512);
                    let mut combined = std::mem::take(&mut t.text);
                    combined.push_str(&truncate_utf8(chunk, room));
                    let redacted = secrets::hidden(&combined);
                    t.text = truncate_utf8(&redacted, CHAT_TEXT_BYTES_MAX);
                }
                return;
            }
        }
        let cleaned = secrets::hidden(chunk);
        let text = ChatText { text: truncate_utf8(&cleaned, CHAT_TEXT_BYTES_MAX), unfinished: Some(true) };
        let said = if is_thought { ChatSaid::Thinking(text) } else { ChatSaid::Agent(text) };
        self.push(at, said);
    }

    /// Marks any trailing unfinished agent/thinking item as finished.
    pub fn finish_streaming(&mut self) {
        if let Some((_, last)) = self.items.iter_mut().next_back() {
            match &mut last.said {
                ChatSaid::Agent(t) | ChatSaid::Thinking(t) => {
                    t.unfinished = None;
                }
                _ => {}
            }
        }
    }

    /// Inserts or updates a tool-call card in the chat log.
    pub fn upsert_tool(&mut self, at: Wall, ev: &ToolEvidence, status: Option<&str>, output: Option<&str>) {
        let tool_call_id = ev.tool_call_id.as_str();
        let kind = ev.effective_kind();
        let title = ev.title.as_deref();
        let input = ev.command.as_deref();
        let name = Line::cleaned(kind.unwrap_or("tool"));
        let title_line = Line::cleaned(&secrets::hidden(title.unwrap_or(tool_call_id)));
        let failed = matches!(status, Some("failed" | "error" | "rejected" | "cancelled"));
        let running = !failed && !matches!(status, Some("completed" | "done" | "finished"));
        let clean_input = input.map(|s| truncate_utf8(&secrets::hidden(s), 4_096));
        let clean_output = output.map(|s| truncate_utf8(&secrets::hidden(s), 8_192));

        if let Some(&serial) = self.tool_serials.get(tool_call_id)
            && let Some(item) = self.items.get_mut(&serial)
            && let ChatSaid::Tool(tool) = &mut item.said
        {
            if kind.is_some() {
                tool.name = name;
            }
            if title.is_some() {
                tool.title = title_line;
            }
            if status.is_some() {
                tool.running = running;
                tool.failed = failed.then_some(true);
            }
            if clean_input.is_some() {
                tool.input = clean_input;
            }
            if clean_output.is_some() {
                tool.output = clean_output;
            }
            return;
        }

        let serial = self.push(at, ChatSaid::Tool(ChatTool { name, title: title_line, running, failed: failed.then_some(true), input: clean_input, output: clean_output }));
        self.tool_serials.insert(tool_call_id.to_owned(), serial);
    }

    /// Records an ACP `plan` update as a `ChatPlan`.
    pub fn push_plan(&mut self, at: Wall, entries: &[Value]) {
        let todos: Vec<Todo> = entries
            .iter()
            .filter_map(|e| {
                let text_str = e.get("content").or_else(|| e.get("title")).or_else(|| e.get("text")).and_then(Value::as_str)?;
                let cleaned = clean_one_line(&secrets::hidden(text_str), 240);
                if cleaned.is_empty() {
                    return None;
                }
                let state = match e.get("status").and_then(Value::as_str) {
                    Some("completed" | "done") => TodoState::Done,
                    Some("in_progress" | "working" | "running") => TodoState::Working,
                    _ => TodoState::Pending,
                };
                Some(Todo { text: Line::cleaned(&cleaned), state, doing: None })
            })
            .collect();
        if !todos.is_empty() {
            self.push(at, ChatSaid::Plan(ChatPlan { todos }));
        }
    }
}

/// Builds `ViewName::Chat`: an entry for every visible terminal-less agent from its start (even empty, signifying no terminal).
pub fn chat(see: &See<'_>) -> Option<Table<AgentId, Table<Serial, ChatItem>>> {
    if matches!(see.who, Caller::Plugin { .. }) {
        return None;
    }
    let mut out: BTreeMap<AgentId, Table<Serial, ChatItem>> = BTreeMap::new();

    // 1. Every visible terminal-less agent gets an entry from its start, even empty.
    if let Some(agents) = activity::agents(see) {
        for &agent in agents.0.keys() {
            if harness::started(see.model, agent).is_some_and(|its| !its.terminal) {
                out.entry(agent).or_default();
            }
        }
    }

    // 2. Populate items from ACP channels (active channel takes precedence over an older ended one,
    //    ordered by monotonic `open_seq` rather than random `ChildKey`).
    let mut best: BTreeMap<AgentId, (bool, u64, u64, &ChatLog)> = BTreeMap::new();
    for (child, channel) in see.model[Acp].channels.iter() {
        let agent = channel.agent;
        if !activity::is_there(see.model, agent) || !activity::is_shown(see, agent) {
            continue;
        }
        let key = (channel.is_open(), channel.open_seq, child.get());
        let replace = match best.get(&agent) {
            None => true,
            Some((prev_active, prev_seq, prev_child, _)) => key > (*prev_active, *prev_seq, *prev_child),
        };
        if replace {
            best.insert(agent, (key.0, key.1, key.2, &channel.chat));
        }
    }
    for (agent, (_, _, _, log)) in best {
        let items = log.items.iter().map(|(serial, item)| (*serial, see.all(item.clone()))).collect();
        out.insert(agent, Table(items));
    }

    Some(Table(out))
}

fn truncate_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}
