//! Chat log for terminal-less ACP agents, the single raw streaming redaction boundary (`StreamRedactor`),
//! and the `ViewName::Chat` builder.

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
pub(super) const STREAM_RAW_PENDING_MAX: usize = 8 * 1024;
pub(super) const STREAM_RAW_CONTEXT_MAX: usize = 256;

const SHAPED_SECRET_PREFIXES: &[&str] = &["AKIA", "ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_", "xox", "AIza", "sk-", "rk_", "pk_", "glpat-", "hf_", "npm_", "eyJ", "-----"];

/// Non-secret continuation/suppression marker persisted in `Kept` when an unresolved secret-bearing tail
/// is withheld in `Live` (`StreamRedactor`), so a core restart that loses raw `Live` state never exposes
/// the post-restart suffix of that secret. Contains ZERO raw or secret bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamSuppress {
    pub is_thought: bool,
    #[serde(default)]
    pub emitted_marker: bool,
    /// True when persisting immediately after a secret introducer (`token:`, `password=`, `Bearer`, etc.)
    /// before any value byte arrived, so post-restart suppression skips leading separating `' '`/`'\t'`
    /// before detecting the end of the pending secret value.
    #[serde(default = "default_true")]
    pub skip_leading_hspace: bool,
}

fn default_true() -> bool {
    true
}

/// One bounded raw streaming redaction boundary per logical agent/thought stream, kept strictly in `Live` state.
/// Redacts from raw input BEFORE publishing — never concatenates against `[REDACTED]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StreamRedactor {
    pub is_thought: bool,
    /// Bounded raw lookbehind of already-published non-secret text (used solely to detect `key=val` splits across chunks).
    pub raw_context: String,
    /// Bounded raw withheld tail not yet published because a secret may still be open or forming.
    pub raw_pending: String,
    /// True after restart mid-secret or after `raw_pending` overflow mid-secret; suppresses bytes until next boundary.
    pub suppress_until_boundary: bool,
    /// True if `[REDACTED]` has already been emitted for the current suppressed run.
    pub suppress_emitted: bool,
    /// True while awaiting the first non-horizontal-whitespace byte of a suppressed value after an introducer.
    pub suppress_skip_leading_hspace: bool,
}

impl StreamRedactor {
    pub fn new(is_thought: bool) -> Self {
        Self { is_thought, raw_context: String::new(), raw_pending: String::new(), suppress_until_boundary: false, suppress_emitted: false, suppress_skip_leading_hspace: false }
    }

    pub fn from_suppressed(marker: StreamSuppress) -> Self {
        Self {
            is_thought: marker.is_thought,
            raw_context: String::new(),
            raw_pending: String::new(),
            suppress_until_boundary: true,
            suppress_emitted: marker.emitted_marker,
            suppress_skip_leading_hspace: marker.skip_leading_hspace,
        }
    }

    fn consume_suppression<'a>(&mut self, mut input: &'a str, published: &mut String) -> &'a str {
        if self.suppress_skip_leading_hspace {
            let trimmed = input.trim_start_matches([' ', '\t']);
            let skipped = input.len() - trimmed.len();
            if skipped > 0 {
                published.push_str(&input[..skipped]);
                input = trimmed;
            }
            if input.is_empty() {
                return "";
            }
            self.suppress_skip_leading_hspace = false;
        }
        if let Some(boundary) = find_suppression_boundary(input) {
            if !self.suppress_emitted {
                published.push_str(REDACTED_WORD);
                self.suppress_emitted = true;
            }
            self.suppress_until_boundary = false;
            self.suppress_emitted = false;
            &input[boundary..]
        } else {
            if !self.suppress_emitted {
                published.push_str(REDACTED_WORD);
                self.suppress_emitted = true;
            }
            ""
        }
    }

    /// Feeds raw streamed text into this boundary and returns `(sanitized_output, durable_non_secret_marker)`.
    /// Both `ChatLog` and `ActiveTurn.last_agent_text` consume the exact same returned `sanitized_output`.
    pub fn push(&mut self, chunk: &str) -> (String, Option<StreamSuppress>) {
        if chunk.is_empty() {
            return (String::new(), self.durable_marker());
        }
        let mut published = String::new();
        let mut rest = chunk;

        // Process in bounded slices so huge chunks (e.g. multi-MiB lines) never blow up `raw_pending`.
        let step_cap = STREAM_RAW_PENDING_MAX / 2;
        while !rest.is_empty() {
            let take = slice_utf8_end(rest, step_cap);
            let piece = &rest[..take];
            rest = &rest[take..];

            if self.suppress_until_boundary {
                let after = self.consume_suppression(piece, &mut published);
                if !after.is_empty() {
                    self.push_piece(after, &mut published);
                }
                continue;
            }

            self.push_piece(piece, &mut published);
        }

        (published, self.durable_marker())
    }

    fn push_piece(&mut self, piece: &str, published: &mut String) {
        if piece.is_empty() {
            return;
        }
        // Strip terminal escapes on the incoming piece (preserving any incomplete trailing ESC sequence in `raw_pending`).
        let clean_piece = secrets::plain(piece);
        if clean_piece.is_empty() {
            return;
        }

        let ctx_len = self.raw_context.len();
        let mut combined = String::with_capacity(ctx_len + self.raw_pending.len() + clean_piece.len());
        combined.push_str(&self.raw_context);
        combined.push_str(&self.raw_pending);
        combined.push_str(&clean_piece);

        let found = secrets::found(&combined);
        let mut hold_from = combined.len();

        // 1. Any secret match reaching the end of `combined` (or open private key without END) MUST be withheld!
        for f in &found {
            if f.at.end == combined.len() || (f.kind == secrets::Kind::PrivateKey && !combined[f.at.clone()].contains("-----END")) {
                hold_from = hold_from.min(f.at.start.max(ctx_len));
            }
        }

        // 2. Also withhold trailing unresolved shaped-secret prefixes or values forming after a secret introducer.
        if let Some(tail_hold) = unresolved_tail_start(&combined, ctx_len) {
            hold_from = hold_from.min(tail_hold);
        }

        // Ensure `hold_from` never splits a UTF-8 char or an already-matched secret inside `ctx_len..hold_from`.
        hold_from = hold_from.max(ctx_len);
        while hold_from > ctx_len && !combined.is_char_boundary(hold_from) {
            hold_from -= 1;
        }
        for f in &found {
            if f.at.start < hold_from && hold_from < f.at.end {
                hold_from = f.at.start.max(ctx_len);
            }
        }

        // Publish sanitized `ctx_len..hold_from`.
        if hold_from > ctx_len {
            render_sanitized_range(&combined, ctx_len, hold_from, &found, published);
        }

        // Update bounded `raw_context` (from the already-published prefix, keeping NO finished secret bytes!).
        let safe_ctx_start = found.iter().filter(|f| f.at.end <= hold_from).map(|f| f.at.end).max().unwrap_or(0);
        let safe_published_tail = &combined[safe_ctx_start..hold_from];
        self.raw_context = tail_utf8(safe_published_tail, STREAM_RAW_CONTEXT_MAX).to_owned();

        // Update bounded `raw_pending`.
        let next_pending = &combined[hold_from..];
        if next_pending.len() > STREAM_RAW_PENDING_MAX {
            // Bounded cap exceeded mid-secret: emit `[REDACTED]` once and suppress until next safe boundary!
            self.raw_pending.clear();
            self.raw_context.clear();
            self.suppress_until_boundary = true;
            if !self.suppress_emitted {
                published.push_str(REDACTED_WORD);
                self.suppress_emitted = true;
            }
        } else {
            self.raw_pending = next_pending.to_owned();
        }
    }

    /// Flushes any withheld raw pending text at a logical stream end (turn end, tool call, plan, switch, or close).
    pub fn flush(&mut self) -> String {
        let mut out = String::new();
        if !self.raw_pending.is_empty() {
            let ctx_len = self.raw_context.len();
            let mut combined = String::with_capacity(ctx_len + self.raw_pending.len());
            combined.push_str(&self.raw_context);
            combined.push_str(&self.raw_pending);
            let found = secrets::found(&combined);
            render_sanitized_range(&combined, ctx_len, combined.len(), &found, &mut out);
        } else if self.suppress_until_boundary && !self.suppress_emitted {
            out.push_str(REDACTED_WORD);
        }
        self.raw_context.clear();
        self.raw_pending.clear();
        self.suppress_until_boundary = false;
        self.suppress_emitted = false;
        self.suppress_skip_leading_hspace = false;
        out
    }

    pub fn durable_marker(&self) -> Option<StreamSuppress> {
        if self.suppress_until_boundary {
            Some(StreamSuppress { is_thought: self.is_thought, emitted_marker: self.suppress_emitted, skip_leading_hspace: self.suppress_skip_leading_hspace })
        } else if !self.raw_pending.is_empty() {
            Some(StreamSuppress { is_thought: self.is_thought, emitted_marker: self.suppress_emitted, skip_leading_hspace: false })
        } else if ends_with_secret_introducer(&self.raw_context) {
            Some(StreamSuppress { is_thought: self.is_thought, emitted_marker: false, skip_leading_hspace: true })
        } else {
            None
        }
    }
}

const REDACTED_WORD: &str = concat!("[REDA", "CTED]");
const REDACTED_JWT_WORD: &str = concat!("[REDA", "CTED JWT]");
const REDACTED_KEY_WORD: &str = concat!("[REDA", "CTED PRIVATE KEY]");

fn kind_word(kind: secrets::Kind) -> &'static str {
    match kind {
        secrets::Kind::Plain => REDACTED_WORD,
        secrets::Kind::Jwt => REDACTED_JWT_WORD,
        secrets::Kind::PrivateKey => REDACTED_KEY_WORD,
    }
}

fn render_sanitized_range(text: &str, start: usize, end: usize, found: &[secrets::Found], out: &mut String) {
    let mut cursor = start;
    for f in found {
        if f.at.end <= start {
            continue;
        }
        if f.at.start >= end {
            break;
        }
        let s = f.at.start.max(cursor);
        let e = f.at.end.min(end);
        if s > cursor {
            out.push_str(&text[cursor..s]);
        }
        out.push_str(kind_word(f.kind));
        cursor = e;
    }
    if cursor < end {
        out.push_str(&text[cursor..end]);
    }
}

fn find_suppression_boundary(s: &str) -> Option<usize> {
    if let Some(pos) = s.find("-----END ")
        && let Some(end_rel) = s[pos + "-----END ".len()..].find("-----")
    {
        let after = pos + "-----END ".len() + end_rel + 5;
        return Some(after.min(s.len()));
    }
    s.find(['\n', '\r'])
}

fn ends_with_secret_introducer(ctx: &str) -> bool {
    let tail = ctx.trim_end_matches([' ', '\t', '"', '\'']);
    if tail.is_empty() {
        return false;
    }
    if tail.ends_with('=') || tail.ends_with(':') || tail.ends_with("://") {
        // Check if the identifier before `=` or `:` looks like a secret key/header or URL auth.
        let word_part = tail.trim_end_matches(['=', ':', '/', '"', '\'']);
        let last_word = word_part.rsplit(|c: char| c.is_ascii_whitespace() || matches!(c, ',' | ';' | '{' | '[' | '(' | '?' | '&')).next().unwrap_or("");
        let lower = last_word.to_ascii_lowercase();
        if tail.ends_with("://") || is_secret_key_hint(&lower) {
            return true;
        }
    }
    let last_word = tail.rsplit(|c: char| c.is_ascii_whitespace()).next().unwrap_or("").to_ascii_lowercase();
    matches!(last_word.as_str(), "bearer" | "basic" | "digest")
}

fn is_secret_key_hint(lower: &str) -> bool {
    ["pass", "secret", "token", "key", "auth", "cred", "cookie", "pwd"].iter().any(|k| lower.contains(k))
}

/// Detects an unresolved trailing token in `combined[ctx_len..]` that could turn into a secret on the next chunk:
/// - open `-----BEGIN` or trailing `---` PEM prefix
/// - trailing token starting with a shaped-secret prefix (`sk-`, `ghp_`, `eyJ`, `AKIA`, etc.)
/// - trailing short value immediately following a secret introducer (`password: ab`, `Bearer ey`, `https://user:pa`)
fn unresolved_tail_start(combined: &str, ctx_len: usize) -> Option<usize> {
    let line_start = combined.rfind('\n').map_or(0, |n| n + 1);
    let line = &combined[line_start..];

    // 1. Open PEM private key block or partial header on the current line.
    if line.contains("-----BEGIN") && !line.contains("-----END") {
        return Some(line_start.max(ctx_len));
    }

    // 2. Inspect trailing non-whitespace token.
    let token_start = combined.rfind(|c: char| c.is_ascii_whitespace()).map_or(0, |pos| pos + 1);
    if token_start >= combined.len() {
        return None;
    }
    let token = &combined[token_start..];
    let stripped_token = token.trim_start_matches(['"', '\'', '(', '[', '{', '<']);
    let stripped_offset = token_start + (token.len() - stripped_token.len());

    // Shaped-secret prefix (exact prefix match or partial >=2-byte prefix of a shaped marker like `ghp_`, `sk-`, `-----`).
    if SHAPED_SECRET_PREFIXES.iter().any(|p| stripped_token.starts_with(p) || (stripped_token.len() >= 2 && p.starts_with(stripped_token))) {
        return Some(stripped_offset.max(ctx_len));
    }

    // Key=val or key:val inside the current trailing token where value has started.
    if let Some(eq_rel) = stripped_token.rfind(['=', ':']) {
        let before_delim = &stripped_token[..eq_rel];
        let after_delim = &stripped_token[eq_rel + 1..];
        let key_lower = before_delim.trim_matches(['"', '\'', '?']).to_ascii_lowercase();
        if !after_delim.is_empty() && (is_secret_key_hint(&key_lower) || stripped_token.contains("://")) {
            let val_start = stripped_offset + eq_rel + 1;
            return Some(val_start.max(ctx_len));
        }
    }

    // Short value right after a space-separated secret introducer.
    if token_start > line_start && ends_with_secret_introducer(&combined[line_start..token_start]) {
        return Some(token_start.max(ctx_len));
    }

    None
}

fn tail_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut start = s.len() - max_bytes;
    while start < s.len() && !s.is_char_boundary(start) {
        start += 1;
    }
    &s[start..]
}

fn slice_utf8_end(s: &str, max_bytes: usize) -> usize {
    if s.len() <= max_bytes {
        return s.len();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    end.max(s.chars().next().map_or(0, char::len_utf8))
}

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

    /// Appends ALREADY-sanitized text emitted by `StreamRedactor` (never re-redacts against `[REDACTED]`).
    pub fn push_sanitized_chunk(&mut self, at: Wall, is_thought: bool, sanitized: &str) {
        if sanitized.is_empty() {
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
                    let room = CHAT_TEXT_BYTES_MAX - t.text.len();
                    let end = slice_utf8_end_floor(sanitized, room);
                    t.text.push_str(&sanitized[..end]);
                }
                return;
            }
        }
        let text = ChatText { text: truncate_utf8(sanitized, CHAT_TEXT_BYTES_MAX), unfinished: Some(true) };
        let said = if is_thought { ChatSaid::Thinking(text) } else { ChatSaid::Agent(text) };
        self.push(at, said);
    }

    pub(super) fn complete_agent(&mut self, at: Wall, text: &str) {
        if let Some((_, last)) = self.items.iter_mut().next_back()
            && let ChatSaid::Agent(it) = &mut last.said
            && it.unfinished == Some(true)
        {
            it.text = truncate_utf8(text, CHAT_TEXT_BYTES_MAX);
        } else {
            self.push_sanitized_chunk(at, false, text);
        }
        self.finish_streaming();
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

fn slice_utf8_end_floor(s: &str, max_bytes: usize) -> usize {
    if s.len() <= max_bytes {
        return s.len();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    end
}

pub(super) fn truncate_utf8(s: &str, max_bytes: usize) -> String {
    let end = slice_utf8_end_floor(s, max_bytes);
    s[..end].to_owned()
}
