//! Stored per-child ACP channel state (`Kept`), bidirectional JSON-RPC lifecycle, permission & elicitation flow,
//! cancellation with 10 s grace timeout, and atomic crash recovery.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use deckhand_files::secrets;
use deckhand_holder_wire::{
    ChildKey, Moment,
    limits::PIECE_MAX,
    message::Code,
    record::{ChildRecord, InputState, Process},
};
use deckhand_protocol::{
    activity::{ActivityState, NeedsUser, Seen},
    agent::{ContextFact, Fact, NowFact, Todo, TodoState, TodosFact, TurnBeganFact, TurnEnd, TurnEndedFact, WaitsFor},
    caller::{AgentRole, Caller},
    error::{ErrorCode, Refusal},
    id::{AgentId, AskId},
    number::Count,
    table::Table,
    text::{Line, Text, Wall},
    view::{AskRow, Asked, AskedByAgent},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Acp, News,
    chat::ChatLog,
    evidence::{ToolEvidence, clean_one_line},
    framing::{self, IncomingMessage, RawBytes},
    permissions::{self, DecisionRecord, DecisionSource, DecisionVerdict, ElicitationAnswer, PendingServerRequest, PermissionPolicy, PolicyDecision},
    wire::{self, ChannelError, ClientInfo, InitializeReply, METHOD_NOT_FOUND_CODE, RpcError, RpcId, SessionConfig, WireMode},
};
use crate::{
    activity,
    engine::Cx,
    launch,
    limits::{
        ACP_CANCEL_GRACE, ACP_CHAT_ITEMS_MAX, ACP_EARLY_COMMANDS_MAX, ACP_LINE_BYTES_MAX, ACP_OUTBOX_BYTES_MAX, ACP_PENDING_REQUESTS_MAX, ACP_STDERR_LINE_BYTES_MAX, ACP_TOOL_CALLS_MAX,
        ACP_TOOL_PATHS_MAX,
    },
    model::Model,
    terminal,
    views::See,
};

const TURN_RESULT_BYTES_MAX: usize = 32 * 1024;
const DECISIONS_NON_REFUSAL_MAX: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ChannelState {
    Open,
    Ended {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<ChannelError>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum HandshakeState {
    #[default]
    Idle,
    Initializing {
        request_id: u64,
    },
    Ready(InitializeReply),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveTurn {
    pub seq: u64,
    pub request_id: u64,
    pub started_at: Wall,
    #[serde(default)]
    pub cancelling: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancel_at_wall: Option<Wall>,
    #[serde(default)]
    pub user_refused: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub last_agent_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClientRequestKind {
    Initialize,
    Authenticate { method_id: String },
    SessionNew,
    SessionResume { session_id: String },
    SessionFork,
    SetMode { mode_id: String },
    SetConfigOption { config_id: String, value: String },
    Prompt { turn: u64 },
    Custom { method: String },
}

impl ClientRequestKind {
    pub fn method_name(&self) -> &str {
        match self {
            Self::Initialize => "initialize",
            Self::Authenticate { .. } => "authenticate",
            Self::SessionNew => "session/new",
            Self::SessionResume { .. } => "session/resume",
            Self::SessionFork => "session/fork",
            Self::SetMode { .. } => "session/set_mode",
            Self::SetConfigOption { .. } => "session/set_config_option",
            Self::Prompt { .. } => "session/prompt",
            Self::Custom { method } => method,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutgoingRequest {
    pub kind: ClientRequestKind,
    pub sent_at: Wall,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedFrame {
    pub offset: u64,
    pub bytes: RawBytes,
}

impl QueuedFrame {
    pub fn end(&self) -> u64 {
        self.offset.saturating_add(self.bytes.len() as u64)
    }
}

/// Optional preconditions checked immediately before sending `session/prompt` (never silently substitutes).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SendGuard {
    pub expected_session: Option<String>,
    pub expected_mode: Option<String>,
    pub expected_model: Option<String>,
}

/// Stored native-channel record (`Kept<ChildKey, Channel>`): one per holder child.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Channel {
    pub child: ChildKey,
    pub agent: AgentId,
    pub wire: WireMode,
    pub state: ChannelState,
    #[serde(default)]
    pub handshake: HandshakeState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<ActiveTurn>,
    #[serde(default = "first_seq")]
    pub next_turn_seq: u64,
    #[serde(default = "first_seq")]
    pub next_client_id: u64,
    /// Open client -> server requests, keyed ONLY by client-chosen integer id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub client_requests: BTreeMap<u64, OutgoingRequest>,
    /// Open server -> client requests, keyed ONLY by server-chosen `RpcId`. Never mixes with `client_requests`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty", with = "btree_entries")]
    pub server_requests: BTreeMap<RpcId, PendingServerRequest>,
    /// Durable accumulated tool-call evidence keyed by `(session_id, tool_call_id)`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty", with = "btree_entries")]
    pub tool_calls: BTreeMap<(String, String), ToolEvidence>,
    #[serde(default)]
    pub tool_seq: u64,
    /// Antigravity early `available_commands_update` retained bounded before `session/new` returns.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub early_commands: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub available_commands: Vec<String>,
    #[serde(default)]
    pub session_config: SessionConfig,
    #[serde(default)]
    pub policy: PermissionPolicy,
    /// Persisted decisions; sibling approvals never remove earlier refusals.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<DecisionRecord>,
    /// Persisted flag: true after a user refusal until the user starts a fresh prompt.
    #[serde(default)]
    pub last_turn_user_refused: bool,
    /// Committed stdout byte offset processed so far.
    #[serde(default)]
    pub stdout_offset: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdout_end: Option<u64>,
    #[serde(default)]
    pub stderr_offset: u64,
    /// Highest stdin byte offset confirmed accepted by the holder.
    #[serde(default)]
    pub stdin_accepted: u64,
    /// Next stdin byte offset to assign when enqueuing outgoing bytes.
    #[serde(default)]
    pub stdin_next: u64,
    #[serde(default, skip_serializing_if = "VecDeque::is_empty")]
    pub outbox: VecDeque<QueuedFrame>,
    #[serde(default)]
    pub stdin_closed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in_url: Option<String>,
    #[serde(default)]
    pub chat: ChatLog,
}

fn first_seq() -> u64 {
    1
}

mod btree_entries {
    use std::collections::BTreeMap;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<K: Serialize, V: Serialize, S: Serializer>(map: &BTreeMap<K, V>, s: S) -> Result<S::Ok, S::Error> {
        let entries: Vec<(&K, &V)> = map.iter().collect();
        entries.serialize(s)
    }

    pub fn deserialize<'de, K: Ord + Deserialize<'de>, V: Deserialize<'de>, D: Deserializer<'de>>(d: D) -> Result<BTreeMap<K, V>, D::Error> {
        let entries = Vec::<(K, V)>::deserialize(d)?;
        Ok(entries.into_iter().collect())
    }
}

impl Channel {
    pub fn new(child: ChildKey, agent: AgentId, wire: WireMode, policy: PermissionPolicy) -> Self {
        Self {
            child,
            agent,
            wire,
            state: ChannelState::Open,
            handshake: HandshakeState::Idle,
            session_id: None,
            turn: None,
            next_turn_seq: 1,
            next_client_id: 1,
            client_requests: BTreeMap::new(),
            server_requests: BTreeMap::new(),
            tool_calls: BTreeMap::new(),
            tool_seq: 0,
            early_commands: BTreeMap::new(),
            available_commands: vec![],
            session_config: SessionConfig::default(),
            policy,
            decisions: vec![],
            last_turn_user_refused: false,
            stdout_offset: 0,
            stdout_end: None,
            stderr_offset: 0,
            stdin_accepted: 0,
            stdin_next: 0,
            outbox: VecDeque::new(),
            stdin_closed: false,
            sign_in_url: None,
            chat: ChatLog::default(),
        }
    }

    pub fn is_open(&self) -> bool {
        matches!(self.state, ChannelState::Open)
    }

    pub fn error(&self) -> Option<&ChannelError> {
        match &self.state {
            ChannelState::Open => None,
            ChannelState::Ended { error } => error.as_ref(),
        }
    }

    pub fn outbox_bytes(&self) -> usize {
        self.outbox.iter().map(|f| f.bytes.len()).sum()
    }

    fn alloc_client_id(&mut self) -> u64 {
        let id = self.next_client_id.max(1);
        self.next_client_id = id.saturating_add(1);
        id
    }

    fn alloc_turn_seq(&mut self) -> u64 {
        let seq = self.next_turn_seq.max(1);
        self.next_turn_seq = seq.saturating_add(1);
        seq
    }

    fn alloc_tool_seq(&mut self) -> u64 {
        self.tool_seq = self.tool_seq.saturating_add(1);
        self.tool_seq
    }

    fn enqueue_bytes(&mut self, bytes: Vec<u8>) -> Result<(), ChannelError> {
        if bytes.is_empty() {
            return Ok(());
        }
        if self.outbox_bytes().saturating_add(bytes.len()) > ACP_OUTBOX_BYTES_MAX {
            return Err(ChannelError::WriteQueueFull { limit: ACP_OUTBOX_BYTES_MAX });
        }
        let offset = self.stdin_next;
        self.stdin_next = self.stdin_next.saturating_add(bytes.len() as u64);
        self.outbox.push_back(QueuedFrame { offset, bytes: RawBytes(bytes) });
        Ok(())
    }

    fn record_decision(&mut self, record: DecisionRecord) {
        if record.verdict == DecisionVerdict::Refused && record.source == DecisionSource::User {
            if let Some(turn) = &mut self.turn {
                turn.user_refused = true;
            }
            self.last_turn_user_refused = true;
        }
        self.decisions.push(record);
        // Bound non-refusal decisions while NEVER evicting any Refused record.
        let non_refusals = self.decisions.iter().filter(|d| d.verdict != DecisionVerdict::Refused).count();
        if non_refusals > DECISIONS_NON_REFUSAL_MAX {
            let mut to_drop = non_refusals - DECISIONS_NON_REFUSAL_MAX;
            self.decisions.retain(|d| {
                if to_drop > 0 && d.verdict != DecisionVerdict::Refused {
                    to_drop -= 1;
                    false
                } else {
                    true
                }
            });
        }
    }

    fn evict_tool_calls_if_needed(&mut self) {
        while self.tool_calls.len() > ACP_TOOL_CALLS_MAX {
            let protected: BTreeSet<(String, String)> = self
                .server_requests
                .values()
                .filter_map(|req| match req {
                    PendingServerRequest::Permission { binding, .. } => Some((binding.session_id.clone(), binding.tool_call_id.clone())),
                    PendingServerRequest::Question { session_id, tool_call_id, .. } => Some((session_id.clone(), tool_call_id.clone())),
                    PendingServerRequest::Elicitation { .. } => None,
                })
                .collect();
            let oldest = self.tool_calls.iter().filter(|(k, _)| !protected.contains(*k)).min_by_key(|(_, ev)| ev.seq).map(|(k, _)| k.clone());
            let Some(key) = oldest else { break };
            self.tool_calls.remove(&key);
        }
    }

    fn store_early_commands(&mut self, sid: &str, commands: Vec<String>) {
        if sid.is_empty() {
            return;
        }
        let clipped: Vec<String> = commands.into_iter().take(ACP_EARLY_COMMANDS_MAX).collect();
        self.early_commands.insert(sid.to_owned(), clipped);
        // Bound total early command entries across all sessions to ACP_EARLY_COMMANDS_MAX.
        while self.early_commands.len() > ACP_EARLY_COMMANDS_MAX {
            let Some(first) = self.early_commands.keys().next().cloned() else { break };
            self.early_commands.remove(&first);
        }
        let mut total: usize = self.early_commands.values().map(Vec::len).sum();
        while total > ACP_EARLY_COMMANDS_MAX {
            let Some((key, list)) = self.early_commands.iter_mut().next() else { break };
            let key = key.clone();
            if list.len() > 1 {
                list.pop();
                total -= 1;
            } else {
                total = total.saturating_sub(list.len());
                self.early_commands.remove(&key);
            }
        }
    }

    fn drop_accepted_outbox(&mut self, accepted: u64) {
        if accepted <= self.stdin_accepted {
            return;
        }
        self.stdin_accepted = accepted;
        while let Some(front) = self.outbox.front_mut() {
            if front.end() <= accepted {
                self.outbox.pop_front();
            } else if front.offset < accepted {
                let trim = (accepted - front.offset) as usize;
                front.bytes.0.drain(..trim);
                front.offset = accepted;
                break;
            } else {
                break;
            }
        }
    }
}

// ---- public front-door operations (re-exported from acp/mod.rs)

pub fn channel(model: &Model, child: ChildKey) -> Option<&Channel> {
    model[Acp].channels.get(&child)
}

#[cfg(test)]
pub(super) fn pending_stderr_bytes(model: &Model, child: ChildKey) -> usize {
    model[Acp].stderr_partials.get(&child).map_or(0, RawBytes::len)
}

#[cfg(test)]
pub(super) fn pending_stdout_bytes(model: &Model, child: ChildKey) -> usize {
    model[Acp].stdout_partials.get(&child).map_or(0, RawBytes::len)
}

pub fn channel_of_agent(model: &Model, agent: AgentId) -> Option<&Channel> {
    model[Acp].channels.iter().filter(|(_, ch)| ch.agent == agent).max_by_key(|(child, ch)| (ch.is_open(), child.get())).map(|(_, ch)| ch)
}

/// False if the user refused a permission in the current or last turn (never auto-continue after user's no).
pub fn can_auto_continue(model: &Model, child: ChildKey) -> bool {
    model[Acp].channels.get(&child).is_some_and(|ch| ch.is_open() && !ch.last_turn_user_refused && !ch.turn.as_ref().is_some_and(|t| t.user_refused))
}

/// Opens a stored native-channel record for `child` owned by `agent`.
pub fn open(cx: &mut Cx<'_>, child: ChildKey, agent: AgentId, wire: WireMode, policy: PermissionPolicy) -> Result<(), Refusal> {
    if cx.model[Acp].channels.get(&child).is_some() {
        return Err(Refusal::new(ErrorCode::Conflict, "This child already has an ACP channel."));
    }
    cx.model[Acp].channels.insert(child, Channel::new(child, agent, wire, policy));
    Ok(())
}

/// Updates the permission policy for an open channel.
pub fn set_policy(cx: &mut Cx<'_>, child: ChildKey, policy: PermissionPolicy) -> Result<(), Refusal> {
    let mut ch = open_channel(cx.model, child)?;
    ch.policy = policy;
    cx.model[Acp].channels.insert(child, ch);
    Ok(())
}

/// Sends dual-dialect `initialize` (advertising neither filesystem nor terminal capabilities).
pub fn send_initialize(cx: &mut Cx<'_>, child: ChildKey, info: &ClientInfo) -> Result<u64, Refusal> {
    let params = wire::initialize_params(info);
    let id = send_client_request(cx, child, ClientRequestKind::Initialize, params)?;
    if let Some(ch) = cx.model[Acp].channels.change(&child) {
        ch.handshake = HandshakeState::Initializing { request_id: id };
    }
    Ok(id)
}

/// Sends `authenticate` with the chosen `method_id`.
pub fn send_authenticate(cx: &mut Cx<'_>, child: ChildKey, method_id: &str) -> Result<u64, Refusal> {
    send_client_request(cx, child, ClientRequestKind::Authenticate { method_id: method_id.to_owned() }, json!({ "methodId": method_id }))
}

/// Sends `session/new`.
pub fn send_session_new(cx: &mut Cx<'_>, child: ChildKey, cwd: &str, extra_params: Option<Value>) -> Result<u64, Refusal> {
    let mut obj = serde_json::Map::new();
    obj.insert("cwd".into(), Value::String(cwd.to_owned()));
    obj.insert("mcpServers".into(), Value::Array(vec![]));
    if let Some(Value::Object(extra)) = extra_params {
        for (k, v) in extra {
            obj.insert(k, v);
        }
    }
    send_client_request(cx, child, ClientRequestKind::SessionNew, Value::Object(obj))
}

/// Sends `session/resume` for an existing ACP `session_id`.
pub fn send_session_resume(cx: &mut Cx<'_>, child: ChildKey, session_id: &str, cwd: &str) -> Result<u64, Refusal> {
    send_client_request(cx, child, ClientRequestKind::SessionResume { session_id: session_id.to_owned() }, json!({ "sessionId": session_id, "cwd": cwd, "mcpServers": [] }))
}

/// Sends `session/fork` from an existing ACP `session_id`.
pub fn send_session_fork(cx: &mut Cx<'_>, child: ChildKey, session_id: &str, cwd: &str) -> Result<u64, Refusal> {
    send_client_request(cx, child, ClientRequestKind::SessionFork, json!({ "sessionId": session_id, "cwd": cwd, "mcpServers": [] }))
}

/// Sends `session/set_mode`.
pub fn send_set_mode(cx: &mut Cx<'_>, child: ChildKey, mode_id: &str) -> Result<u64, Refusal> {
    let ch = open_channel(cx.model, child)?;
    let sid = ch.session_id.clone().ok_or_else(|| Refusal::new(ErrorCode::NotNow, "No ACP session is bound yet."))?;
    send_client_request(cx, child, ClientRequestKind::SetMode { mode_id: mode_id.to_owned() }, json!({ "sessionId": sid, "modeId": mode_id }))
}

/// Sends `session/set_config_option`.
pub fn send_set_config_option(cx: &mut Cx<'_>, child: ChildKey, config_id: &str, value: &str) -> Result<u64, Refusal> {
    let ch = open_channel(cx.model, child)?;
    let sid = ch.session_id.clone().ok_or_else(|| Refusal::new(ErrorCode::NotNow, "No ACP session is bound yet."))?;
    send_client_request(cx, child, ClientRequestKind::SetConfigOption { config_id: config_id.to_owned(), value: value.to_owned() }, json!({ "sessionId": sid, "configId": config_id, "value": value }))
}

/// Sends a custom JSON-RPC request (e.g. for Codex app-server reuse over `WireMode::BareJsonl`).
pub fn send_custom_request(cx: &mut Cx<'_>, child: ChildKey, method: &str, params: Value) -> Result<u64, Refusal> {
    send_client_request(cx, child, ClientRequestKind::Custom { method: method.to_owned() }, params)
}

/// Sends `session/prompt`, checking `SendGuard` first (mode, model, session — never silently substitutes).
pub fn send_prompt(cx: &mut Cx<'_>, child: ChildKey, prompt: &str, guard: SendGuard) -> Result<u64, Refusal> {
    let mut ch = open_channel(cx.model, child)?;
    let sid = ch.session_id.clone().ok_or_else(|| Refusal::new(ErrorCode::NotNow, "No ACP session is bound yet."))?;
    if let Some(want) = &guard.expected_session
        && want != &sid
    {
        return Err(Refusal::new(ErrorCode::Stale, "The agent's ACP session changed before the prompt was sent."));
    }
    if ch.turn.is_some() {
        return Err(Refusal::new(ErrorCode::Busy, "A turn is already running on this ACP channel."));
    }
    if let Some(want_mode) = &guard.expected_mode
        && ch.session_config.current_mode.as_deref() != Some(want_mode.as_str())
    {
        return Err(Refusal::new(ErrorCode::Stale, "The agent's mode changed before the prompt was sent."));
    }
    if let Some(want_model) = &guard.expected_model {
        let mismatch = match &ch.session_config.current_model {
            Some(cur) => cur != want_model,
            None => !ch.session_config.available_models.is_empty() && !ch.session_config.available_models.iter().any(|m| m == want_model),
        };
        if mismatch {
            return Err(Refusal::new(ErrorCode::Conflict, "The requested model is not active on this ACP session."));
        }
    }
    if ch.client_requests.len() >= ACP_PENDING_REQUESTS_MAX {
        return Err(Refusal::new(ErrorCode::QueueFull, "Too many in-flight requests on this ACP channel."));
    }

    let now = cx.now().wall;
    let turn_seq = ch.alloc_turn_seq();
    let req_id = ch.alloc_client_id();
    let wire = ch.wire;
    let agent = ch.agent;

    let params = json!({
        "sessionId": sid,
        "prompt": [{ "type": "text", "text": prompt }],
    });
    let frame = wire::encode_request(wire, req_id, "session/prompt", &params);
    if ch.enqueue_bytes(frame).is_err() {
        return Err(Refusal::new(ErrorCode::QueueFull, "The ACP child's write queue is full."));
    }

    ch.last_turn_user_refused = false;
    ch.turn = Some(ActiveTurn { seq: turn_seq, request_id: req_id, started_at: now, cancelling: false, cancel_at_wall: None, user_refused: false, last_agent_text: String::new() });
    ch.client_requests.insert(req_id, OutgoingRequest { kind: ClientRequestKind::Prompt { turn: turn_seq }, sent_at: now });
    ch.chat.push_user(now, prompt);
    cx.model[Acp].channels.insert(child, ch);

    activity::prompted(cx, agent);
    let _ = activity::saw(cx, agent, child, Seen { began: None, conversation: None, facts: vec![Fact::TurnBegan(TurnBeganFact::of(prompt))] });
    flush_outbox(cx, child);
    Ok(req_id)
}

/// Sends `session/cancel`, cancels open dialogs, and arms the 10 s cancel grace timeout.
/// The turn stays active until the server finishes `session/prompt`, or 10 s elapses (then `launch::end`).
pub fn cancel_turn(cx: &mut Cx<'_>, child: ChildKey) -> Result<(), Refusal> {
    let mut ch = open_channel(cx.model, child)?;
    let Some(turn) = ch.turn.as_mut() else {
        return Err(Refusal::new(ErrorCode::NotNow, "No turn is running on this ACP channel."));
    };
    if turn.cancelling {
        return Ok(());
    }
    let now = cx.now();
    turn.cancelling = true;
    turn.cancel_at_wall = Some(now.wall);
    let sid = ch.session_id.clone().unwrap_or_default();
    let agent = ch.agent;
    let wire = ch.wire;

    let closed_asks = cancel_all_open_server_requests(&mut ch, now.wall, DecisionSource::TurnEnded, "turn cancelled");
    let frame = wire::encode_notification(wire, "session/cancel", &json!({ "sessionId": sid }));
    if ch.enqueue_bytes(frame).is_err() {
        return Err(Refusal::new(ErrorCode::QueueFull, "The ACP child's write queue is full."));
    }
    cx.model[Acp].channels.insert(child, ch);
    cx.model[Acp].cancel_deadlines.insert(child, now.mono.after(ACP_CANCEL_GRACE));
    for ask in closed_asks {
        activity::answered(cx, agent, ask);
    }
    flush_outbox(cx, child);
    Ok(())
}

/// Explicitly approves an open ACP permission by `AskId`, rechecking child, session, turn, `allow_once` option, and displayed action fingerprint before dispatch.
pub fn approve_permission(cx: &mut Cx<'_>, ask: AskId) -> Result<(), Refusal> {
    let Some((child, req_id)) = find_pending_by_ask(cx.model, ask) else {
        return Err(Refusal::new(ErrorCode::AlreadyAnswered, "This permission was already answered or is no longer open."));
    };
    let mut ch = open_channel(cx.model, child)?;
    let Some(PendingServerRequest::Permission { binding, superseded, .. }) = ch.server_requests.get(&req_id).cloned() else {
        return Err(Refusal::new(ErrorCode::BadArguments, "That request is not a permission."));
    };
    if superseded {
        return Err(Refusal::new(ErrorCode::Stale, "The tool action changed after this question was shown."));
    }
    let agent = ch.agent;
    let current_turn = ch.turn.as_ref().map(|t| t.seq);
    let key = (binding.session_id.clone(), binding.tool_call_id.clone());
    let evidence = ch.tool_calls.get(&key).cloned().unwrap_or_else(|| ToolEvidence::new(binding.session_id.clone(), binding.tool_call_id.clone(), 0));

    match permissions::recheck_binding(&binding, child, ch.session_id.as_deref(), current_turn, &evidence) {
        Ok(option_id) => {
            ch.server_requests.remove(&req_id);
            let now = cx.now().wall;
            let frame = wire::encode_response_ok(ch.wire, &req_id, &permissions::permission_selected_result(&option_id));
            if ch.enqueue_bytes(frame).is_err() {
                return Err(Refusal::new(ErrorCode::QueueFull, "The ACP child's write queue is full."));
            }
            ch.record_decision(DecisionRecord {
                request_id: req_id,
                session_id: binding.session_id,
                turn: binding.turn,
                tool_call_id: Some(binding.tool_call_id),
                verdict: DecisionVerdict::ApprovedOnce,
                source: DecisionSource::User,
                option_id: Some(option_id),
                detail: binding.displayed_action,
                at: now,
            });
            cx.model[Acp].channels.insert(child, ch);
            activity::answered(cx, agent, ask);
            flush_outbox(cx, child);
            Ok(())
        }
        Err(permissions::BindingMismatch::ActionChanged) => {
            // Re-ask with a fresh AskId reflecting the changed evidence!
            let new_ask = cx.new_id();
            let now = cx.now().wall;
            let mut updated = binding.clone();
            updated.displayed_action = evidence.displayed_action();
            updated.fingerprint = evidence.fingerprint();
            ch.server_requests.insert(req_id, PendingServerRequest::Permission { ask: new_ask, at: now, binding: updated, superseded: false });
            cx.model[Acp].channels.insert(child, ch);
            activity::answered(cx, agent, ask);
            activity::asked(cx, agent, NeedsUser { ask: new_ask, waits_for: Some(WaitsFor::Permission) });
            Err(Refusal::new(ErrorCode::Stale, "The tool action changed before approval was sent; asked again."))
        }
        Err(permissions::BindingMismatch::ForbiddenNow(reason)) => {
            ch.server_requests.remove(&req_id);
            let now = cx.now().wall;
            let result = binding.reject_once_option.as_deref().map(permissions::permission_selected_result).unwrap_or_else(permissions::permission_cancelled_result);
            let frame = wire::encode_response_ok(ch.wire, &req_id, &result);
            if ch.enqueue_bytes(frame).is_err() {
                return Err(Refusal::new(ErrorCode::QueueFull, "The ACP child's write queue is full."));
            }
            ch.record_decision(DecisionRecord {
                request_id: req_id,
                session_id: binding.session_id,
                turn: binding.turn,
                tool_call_id: Some(binding.tool_call_id),
                verdict: DecisionVerdict::Refused,
                source: DecisionSource::Policy,
                option_id: binding.reject_once_option,
                detail: reason.clone(),
                at: now,
            });
            cx.model[Acp].channels.insert(child, ch);
            activity::answered(cx, agent, ask);
            flush_outbox(cx, child);
            Err(Refusal::new(ErrorCode::Declined, reason))
        }
        Err(permissions::BindingMismatch::NoAllowOnceOption) => Err(Refusal::new(ErrorCode::Declined, "This request offers no allow_once option; allow_always is never used.")),
        Err(permissions::BindingMismatch::ChildChanged | permissions::BindingMismatch::SessionChanged | permissions::BindingMismatch::TurnChanged) => {
            Err(Refusal::new(ErrorCode::Stale, "This approval no longer matches the active session or turn."))
        }
    }
}

/// Refuses an open ACP permission by `AskId`. Persists the refusal so sibling approvals never erase it and auto-continue stays blocked.
pub fn decline_permission(cx: &mut Cx<'_>, ask: AskId) -> Result<(), Refusal> {
    let Some((child, req_id)) = find_pending_by_ask(cx.model, ask) else {
        return Err(Refusal::new(ErrorCode::AlreadyAnswered, "This permission was already answered or is no longer open."));
    };
    let mut ch = open_channel(cx.model, child)?;
    let Some(PendingServerRequest::Permission { binding, .. }) = ch.server_requests.remove(&req_id) else {
        return Err(Refusal::new(ErrorCode::BadArguments, "That request is not a permission."));
    };
    let agent = ch.agent;
    let now = cx.now().wall;
    let result = binding.reject_once_option.as_deref().map(permissions::permission_selected_result).unwrap_or_else(permissions::permission_cancelled_result);
    let frame = wire::encode_response_ok(ch.wire, &req_id, &result);
    if ch.enqueue_bytes(frame).is_err() {
        return Err(Refusal::new(ErrorCode::QueueFull, "The ACP child's write queue is full."));
    }
    ch.record_decision(DecisionRecord {
        request_id: req_id,
        session_id: binding.session_id,
        turn: binding.turn,
        tool_call_id: Some(binding.tool_call_id),
        verdict: DecisionVerdict::Refused,
        source: DecisionSource::User,
        option_id: binding.reject_once_option,
        detail: binding.displayed_action,
        at: now,
    });
    cx.model[Acp].channels.insert(child, ch);
    activity::answered(cx, agent, ask);
    flush_outbox(cx, child);
    Ok(())
}

/// Answers an open ACP elicitation with a typed `Accept`, `Decline`, or `Cancel`.
pub fn answer_elicitation(cx: &mut Cx<'_>, ask: AskId, answer: ElicitationAnswer) -> Result<(), Refusal> {
    let Some((child, req_id)) = find_pending_by_ask(cx.model, ask) else {
        return Err(Refusal::new(ErrorCode::AlreadyAnswered, "This elicitation was already answered or is no longer open."));
    };
    let mut ch = open_channel(cx.model, child)?;
    let Some(PendingServerRequest::Elicitation { session_id, fields, .. }) = ch.server_requests.get(&req_id).cloned() else {
        return Err(Refusal::new(ErrorCode::BadArguments, "That request is not an elicitation."));
    };
    let final_answer = match answer {
        ElicitationAnswer::Accept { content } => match permissions::validate_elicitation_content(&fields, &content) {
            Ok(()) => ElicitationAnswer::Accept { content },
            Err(_) => ElicitationAnswer::Decline,
        },
        other => other,
    };
    ch.server_requests.remove(&req_id);
    let agent = ch.agent;
    let now = cx.now().wall;
    let turn = ch.turn.as_ref().map_or(0, |t| t.seq);
    let frame = wire::encode_response_ok(ch.wire, &req_id, &permissions::elicitation_result(&final_answer));
    if ch.enqueue_bytes(frame).is_err() {
        return Err(Refusal::new(ErrorCode::QueueFull, "The ACP child's write queue is full."));
    }
    let verdict = match final_answer {
        ElicitationAnswer::Accept { .. } => DecisionVerdict::Elicited,
        ElicitationAnswer::Decline => DecisionVerdict::Declined,
        ElicitationAnswer::Cancel => DecisionVerdict::Cancelled,
    };
    ch.record_decision(DecisionRecord { request_id: req_id, session_id, turn, tool_call_id: None, verdict, source: DecisionSource::User, option_id: None, detail: "elicitation".into(), at: now });
    cx.model[Acp].channels.insert(child, ch);
    activity::answered(cx, agent, ask);
    flush_outbox(cx, child);
    Ok(())
}

/// Handles `ask.answer` routed from `activity::AskAnswer` via `AskHandler`.
pub(super) fn answer_ask(cx: &mut Cx<'_>, ask: AskId, chosen: Vec<u32>, text: Option<Text>) -> Option<Result<(), Refusal>> {
    let (child, req_id) = find_pending_by_ask(cx.model, ask)?;
    let pending = cx.model[Acp].channels.get(&child)?.server_requests.get(&req_id)?.clone();
    match pending {
        PendingServerRequest::Permission { binding, .. } => {
            if chosen.is_empty() && text.is_none() {
                return Some(decline_permission(cx, ask));
            }
            if chosen.len() > 1 {
                return Some(Err(Refusal::new(ErrorCode::BadArguments, "Choose either Allow once or Refuse.")));
            }
            let has_allow = binding.allow_once_option.is_some();
            match chosen.first().copied() {
                Some(0) if has_allow => Some(approve_permission(cx, ask)),
                Some(1) if has_allow => Some(decline_permission(cx, ask)),
                Some(0) if !has_allow => Some(decline_permission(cx, ask)),
                _ => Some(Err(Refusal::new(ErrorCode::BadArguments, "That isn't one of the permission options."))),
            }
        }
        PendingServerRequest::Question { session_id, tool_call_id, options, .. } => {
            let mut ch = match open_channel(cx.model, child) {
                Ok(ch) => ch,
                Err(err) => return Some(Err(err)),
            };
            let agent = ch.agent;
            let now = cx.now().wall;
            let turn = ch.turn.as_ref().map_or(0, |t| t.seq);
            let text_clean = text.as_ref().map(|t| t.as_str().trim()).filter(|s| !s.is_empty());
            if chosen.len() > 1 {
                return Some(Err(Refusal::new(ErrorCode::BadArguments, "Choose only one option.")));
            }
            let (result, verdict, option_id, detail) = if let Some(&idx) = chosen.first() {
                let Some((opt_id, label)) = options.get(idx as usize) else {
                    return Some(Err(Refusal::new(ErrorCode::BadArguments, "That isn't the place of one of the options.")));
                };
                (permissions::permission_selected_result(opt_id), DecisionVerdict::Answered, Some(opt_id.clone()), label.clone())
            } else if let Some(typed) = text_clean {
                // Match typed label against disambiguated options if possible, else return cancelled if no option exists.
                if let Some((opt_id, label)) = options.iter().find(|(_, l)| l.eq_ignore_ascii_case(typed)) {
                    (permissions::permission_selected_result(opt_id), DecisionVerdict::Answered, Some(opt_id.clone()), label.clone())
                } else {
                    (json!({ "outcome": { "outcome": "selected", "optionId": typed } }), DecisionVerdict::Answered, Some(typed.to_owned()), clean_one_line(&secrets::hidden(typed), 120))
                }
            } else {
                (permissions::permission_cancelled_result(), DecisionVerdict::Cancelled, None, "dismissed".into())
            };
            ch.server_requests.remove(&req_id);
            let frame = wire::encode_response_ok(ch.wire, &req_id, &result);
            if ch.enqueue_bytes(frame).is_err() {
                return Some(Err(Refusal::new(ErrorCode::QueueFull, "The ACP child's write queue is full.")));
            }
            ch.record_decision(DecisionRecord { request_id: req_id, session_id, turn, tool_call_id: Some(tool_call_id), verdict, source: DecisionSource::User, option_id, detail, at: now });
            cx.model[Acp].channels.insert(child, ch);
            activity::answered(cx, agent, ask);
            flush_outbox(cx, child);
            Some(Ok(()))
        }
        PendingServerRequest::Elicitation { fields, .. } => {
            let text_clean = text.as_ref().map(|t| t.as_str().trim()).filter(|s| !s.is_empty());
            if chosen.is_empty() && text_clean.is_none() {
                return Some(answer_elicitation(cx, ask, ElicitationAnswer::Cancel));
            }
            let chosen_label = chosen.first().and_then(|&idx| fields.first()?.enum_values.get(idx as usize).map(String::as_str));
            let answer = match permissions::coerce_single_field_reply(&fields, chosen_label, text_clean) {
                Ok(content) => ElicitationAnswer::Accept { content },
                Err(_) => ElicitationAnswer::Decline,
            };
            Some(answer_elicitation(cx, ask, answer))
        }
    }
}

/// Closes a channel cleanly from the core side (e.g. when the adapter stops the agent).
pub fn close(cx: &mut Cx<'_>, child: ChildKey) {
    let Some(ch) = cx.model[Acp].channels.get(&child).cloned() else { return };
    if ch.is_open() {
        end_channel_with(cx, ch, None);
    }
}

/// Publishes open ACP permissions, questions, and elicitations into `ViewName::Confirmations`.
pub fn in_confirmations(see: &See<'_>, all: &mut Table<AskId, AskRow>) {
    if matches!(see.who, Caller::Plugin { .. }) {
        return;
    }
    let agents_view = activity::agents(see);
    for (_, ch) in see.model[Acp].channels.iter() {
        if !ch.is_open() || !activity::is_there(see.model, ch.agent) || !activity::is_shown(see, ch.agent) {
            continue;
        }
        let agent_row = agents_view.as_ref().and_then(|t| t.0.get(&ch.agent));
        let role = agent_row.map_or(AgentRole::TabAgent, |r| r.role);
        let session = agent_row.and_then(|r| r.session);
        let tab = agent_row.and_then(|r| r.tab);
        let by = Caller::Agent { agent: ch.agent, role };
        for req in ch.server_requests.values() {
            let ask = req.ask();
            let (options, free_text) = req.ask_options();
            let asked = Asked::Question(AskedByAgent { question: permissions::text(&req.question_text()), options, several: false, free_text });
            let row = AskRow { ask, by: by.clone(), at: req.at(), asked, until: None, project: None, session, tab };
            all.0.insert(ask, see.all(row));
        }
    }
}

// ---- Domain lifecycle hooks (called from acp/mod.rs)

pub(super) fn start(cx: &mut Cx<'_>) {
    struct OpenChannel {
        child: ChildKey,
        agent: AgentId,
        cancelling: bool,
        asks: Vec<(AskId, WaitsFor)>,
    }

    let open_channels: Vec<OpenChannel> = cx.model[Acp]
        .channels
        .iter()
        .filter(|(_, ch)| ch.is_open())
        .map(|(child, ch)| {
            let cancelling = ch.turn.as_ref().is_some_and(|t| t.cancelling);
            let asks = ch
                .server_requests
                .values()
                .map(|req| {
                    let waits = match req {
                        PendingServerRequest::Permission { .. } => WaitsFor::Permission,
                        PendingServerRequest::Question { .. } | PendingServerRequest::Elicitation { .. } => WaitsFor::Question,
                    };
                    (req.ask(), waits)
                })
                .collect();
            OpenChannel { child: *child, agent: ch.agent, cancelling, asks }
        })
        .collect();

    let now = cx.now();
    for OpenChannel { child, agent, cancelling, asks } in open_channels {
        if cancelling {
            cx.model[Acp].cancel_deadlines.insert(child, now.mono.after(ACP_CANCEL_GRACE));
        }
        for (ask, waits_for) in asks {
            activity::asked(cx, agent, NeedsUser { ask, waits_for: Some(waits_for) });
        }
    }
}

pub(super) fn next(model: &Model) -> Option<Moment> {
    model[Acp].cancel_deadlines.iter().map(|(_, at)| *at).min()
}

pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let timed_out: Vec<ChildKey> = cx.model[Acp].cancel_deadlines.iter().filter(|(_, at)| **at <= now).map(|(child, _)| *child).collect();
    for child in timed_out {
        cx.model[Acp].cancel_deadlines.remove(&child);
        let Some(ch) = cx.model[Acp].channels.get(&child).cloned() else { continue };
        if ch.is_open() && ch.turn.as_ref().is_some_and(|t| t.cancelling) {
            end_channel_with(cx, ch, Some(ChannelError::CancelTimeout));
            launch::end(cx, child);
        }
    }
}

pub(super) fn on_stdio_output(cx: &mut Cx<'_>, child: ChildKey, offset: u64, bytes: &[u8]) {
    let Some(mut ch) = cx.model[Acp].channels.get(&child).cloned() else { return };
    if !ch.is_open() {
        return;
    }
    let mut partial = cx.model[Acp].stdout_partials.remove(&child).unwrap_or_default();
    let prev_offset = ch.stdout_offset;
    let messages = match framing::feed_stdout(ch.wire, ACP_LINE_BYTES_MAX, &mut ch.stdout_offset, &mut partial, offset, bytes) {
        Ok(msgs) => msgs,
        Err(err) => {
            end_channel_with(cx, ch, Some(err));
            launch::end(cx, child);
            return;
        }
    };
    if !partial.is_empty() {
        cx.model[Acp].stdout_partials.insert(child, partial);
    }

    // If no complete line finished in this chunk, do not advance stdout_offset, write Kept, or confirm uncompleted bytes.
    if messages.is_empty() && ch.stdout_offset == prev_offset {
        return;
    }

    let mut side_effects = SideEffects::default();
    let mut fatal: Option<ChannelError> = None;
    for msg in messages {
        if let Err(err) = apply_incoming(cx, &mut ch, msg, &mut side_effects) {
            fatal = Some(err);
            break;
        }
    }

    if let Some(err) = fatal {
        cx.model[Acp].stdout_partials.remove(&child);
        end_channel_with(cx, ch, Some(err));
        flush_side_effects(cx, side_effects);
        launch::end(cx, child);
        return;
    }

    let confirm_offset = ch.stdout_offset;
    let finished_eof = ch.stdout_end.is_some_and(|end| confirm_offset >= end);
    let agent = ch.agent;
    cx.model[Acp].channels.insert(child, ch);

    // Confirm processed complete lines in the SAME commit as the stored channel update (Effect::Writes).
    let _ = terminal::stdio_confirm(cx, child, confirm_offset);
    flush_side_effects(cx, side_effects);
    flush_outbox(cx, child);

    if finished_eof {
        activity::was_read(cx, agent, child);
        if let Some(ch) = cx.model[Acp].channels.get(&child).cloned()
            && ch.is_open()
        {
            end_channel_with(cx, ch, Some(ChannelError::ProcessEnded { detail: "child process exited".into() }));
        }
    }
}

pub(super) fn on_stdio_errors(cx: &mut Cx<'_>, child: ChildKey, offset: u64, bytes: &[u8]) {
    let Some(mut ch) = cx.model[Acp].channels.get(&child).cloned() else { return };
    if !ch.is_open() {
        return;
    }
    let mut partial = cx.model[Acp].stderr_partials.remove(&child).unwrap_or_default();
    let links = framing::feed_stderr(ACP_STDERR_LINE_BYTES_MAX, &mut ch.stderr_offset, &mut partial, offset, bytes);
    if !partial.is_empty() {
        cx.model[Acp].stderr_partials.insert(child, partial);
    }
    if let Some(url) = links.into_iter().next() {
        ch.sign_in_url = Some(url.clone());
        end_channel_with(cx, ch, Some(ChannelError::SignInRequired { url: Some(url), detail: "sign-in required (from stderr)".into() }));
        launch::end(cx, child);
        return;
    }
    cx.model[Acp].channels.insert(child, ch);
}

pub(super) fn on_stdio_record(cx: &mut Cx<'_>, child: ChildKey, record: &ChildRecord) {
    let Some(mut ch) = cx.model[Acp].channels.get(&child).cloned() else { return };
    if !ch.is_open() {
        return;
    }
    ch.drop_accepted_outbox(record.input.accepted);
    let was_paused = cx.model[Acp].paused_input.remove(&child).is_some();
    if was_paused || cx.model[Acp].stdin_told.get(&child).is_none() {
        cx.model[Acp].stdin_told.insert(child, ch.stdin_accepted);
    }

    if let Process::Ended { out_end, .. } = record.process {
        ch.stdout_end = Some(out_end);
        let read_all = ch.stdout_offset >= out_end;
        let agent = ch.agent;
        let confirm = ch.stdout_offset;
        cx.model[Acp].channels.insert(child, ch);
        let _ = terminal::stdio_confirm(cx, child, confirm);
        if read_all {
            activity::was_read(cx, agent, child);
            if let Some(ch) = cx.model[Acp].channels.get(&child).cloned()
                && ch.is_open()
            {
                end_channel_with(cx, ch, Some(ChannelError::ProcessEnded { detail: "child process exited".into() }));
            }
        }
        return;
    }

    if record.input.state == InputState::Broken {
        end_channel_with(cx, ch, Some(ChannelError::ProcessEnded { detail: "child stdin closed".into() }));
        return;
    }

    let confirm = ch.stdout_offset;
    let agent = ch.agent;
    let in_turn = ch.turn.is_some();
    cx.model[Acp].channels.insert(child, ch);
    if matches!(activity::does(cx.model, agent), Some((ActivityState::Unknown(_), _))) {
        let _ = activity::saw(cx, agent, child, Seen { began: None, conversation: None, facts: vec![Fact::Now(NowFact { turn: in_turn, running: vec![], dialogs: vec![] })] });
    }
    let _ = terminal::stdio_confirm(cx, child, confirm);
    flush_outbox(cx, child);
}

pub(super) fn on_refused(cx: &mut Cx<'_>, child: ChildKey, code: Code) {
    if !matches!(code, Code::InputFull | Code::Gap) {
        return;
    }
    if cx.model[Acp].channels.get(&child).is_some_and(Channel::is_open) {
        // Pause ONLY this non-reading child; sibling agents keep flowing freely.
        cx.model[Acp].paused_input.insert(child, ());
        cx.model[Acp].stdin_told.remove(&child);
    }
}

pub(super) fn on_holder_gone(cx: &mut Cx<'_>) {
    cx.model[Acp].stdout_partials.clear();
    cx.model[Acp].stderr_partials.clear();
    cx.model[Acp].stdin_told.remove_each(|_, _| true);
    cx.model[Acp].paused_input.remove_each(|_, _| true);
}

pub(super) fn on_holder_has_room(cx: &mut Cx<'_>) {
    let children: Vec<ChildKey> = cx.model[Acp].channels.iter().filter(|(child, ch)| ch.is_open() && cx.model[Acp].paused_input.get(child).is_none()).map(|(child, _)| *child).collect();
    for child in children {
        flush_outbox(cx, child);
    }
}

pub(super) fn on_child_over(cx: &mut Cx<'_>, child: ChildKey) {
    let Some(ch) = cx.model[Acp].channels.get(&child).cloned() else { return };
    if !ch.is_open() {
        return;
    }
    if ch.stdout_end.is_none_or(|end| ch.stdout_offset >= end) {
        activity::was_read(cx, ch.agent, child);
        end_channel_with(cx, ch, Some(ChannelError::ProcessEnded { detail: "child process ended".into() }));
    }
}

pub(super) fn on_agent_gone(cx: &mut Cx<'_>, agent: AgentId) {
    let owned: Vec<ChildKey> = cx.model[Acp].channels.iter().filter(|(_, ch)| ch.agent == agent).map(|(child, _)| *child).collect();
    for child in owned {
        if let Some(ch) = cx.model[Acp].channels.get(&child).cloned()
            && ch.is_open()
        {
            end_channel_with(cx, ch, None);
        }
        cx.model[Acp].channels.remove(&child);
        cx.model[Acp].stdout_partials.remove(&child);
        cx.model[Acp].stderr_partials.remove(&child);
        cx.model[Acp].cancel_deadlines.remove(&child);
        cx.model[Acp].paused_input.remove(&child);
        cx.model[Acp].stdin_told.remove(&child);
    }
}

// ---- internal message processing

#[derive(Default)]
struct SideEffects {
    asked: Vec<(AgentId, NeedsUser)>,
    answered: Vec<(AgentId, AskId)>,
    seen: Vec<(AgentId, ChildKey, Seen)>,
    news: Vec<News>,
    clear_cancel_deadline: Option<ChildKey>,
}

fn flush_side_effects(cx: &mut Cx<'_>, effects: SideEffects) {
    if let Some(child) = effects.clear_cancel_deadline {
        cx.model[Acp].cancel_deadlines.remove(&child);
    }
    for (agent, ask) in effects.answered {
        activity::answered(cx, agent, ask);
    }
    for (agent, needs) in effects.asked {
        activity::asked(cx, agent, needs);
    }
    for (agent, child, seen) in effects.seen {
        let _ = activity::saw(cx, agent, child, seen);
    }
    for item in effects.news {
        cx.tell(item);
    }
}

fn apply_incoming(cx: &mut Cx<'_>, ch: &mut Channel, msg: IncomingMessage, fx: &mut SideEffects) -> Result<(), ChannelError> {
    match msg {
        IncomingMessage::SignInLine(url) => {
            ch.sign_in_url = Some(url.clone());
            Err(ChannelError::SignInRequired { url: Some(url), detail: "sign-in required (from stdout)".into() })
        }
        IncomingMessage::Notification { method, params } => apply_notification(cx, ch, &method, &params, fx),
        IncomingMessage::ServerRequest { id, method, params } => apply_server_request(cx, ch, id, &method, &params, fx),
        IncomingMessage::Response { id, outcome } => apply_response(cx, ch, id, outcome, fx),
    }
}

fn apply_notification(cx: &mut Cx<'_>, ch: &mut Channel, method: &str, params: &Value, fx: &mut SideEffects) -> Result<(), ChannelError> {
    if method != "session/update" {
        return Ok(());
    }
    let Some(obj) = params.as_object() else {
        return Err(ChannelError::ProtocolViolation { detail: "session/update params must be an object".into() });
    };
    let Some(update) = obj.get("update").and_then(Value::as_object) else {
        return Err(ChannelError::ProtocolViolation { detail: "session/update missing update object".into() });
    };
    let kind = update.get("sessionUpdate").and_then(Value::as_str).unwrap_or("");
    let param_sid = obj.get("sessionId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());

    // Named exception: Antigravity early available_commands_update before session/new returns.
    if kind == "available_commands_update" {
        let names: Vec<String> = update
            .get("availableCommands")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(|c| c.get("name").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)).take(ACP_EARLY_COMMANDS_MAX).collect())
            .unwrap_or_default();
        match (&ch.session_id, param_sid) {
            (Some(bound), Some(sid)) if bound == sid => {
                ch.available_commands = names;
            }
            (Some(_), None) => {
                ch.available_commands = names;
            }
            (None, Some(sid)) => {
                ch.store_early_commands(sid, names);
            }
            _ => {}
        }
        return Ok(());
    }

    // Ignore updates belonging to a different session once bound.
    if let (Some(bound), Some(sid)) = (&ch.session_id, param_sid)
        && bound != sid
    {
        return Ok(());
    }

    let now = cx.now().wall;
    let effective_sid = param_sid.map(str::to_owned).or_else(|| ch.session_id.clone()).unwrap_or_default();

    match kind {
        "current_mode_update" => {
            if let Some(mode_id) = update.get("currentModeId").or_else(|| update.get("modeId")).and_then(Value::as_str) {
                ch.session_config.apply_mode_update(mode_id);
            }
        }
        "config_option_update" => {
            if let Some(opts) = update.get("configOptions").and_then(Value::as_array) {
                ch.session_config.apply_config_options(opts);
            } else if let (Some(cid), Some(val)) = (update.get("configId").and_then(Value::as_str), update.get("value").and_then(Value::as_str)) {
                ch.session_config.apply_single_config_value(cid, val);
            }
        }
        "usage_update" => {
            let used = update.get("used").and_then(Value::as_u64);
            let window = update.get("size").or_else(|| update.get("window")).and_then(Value::as_u64);
            if let Some(u) = used {
                ch.session_config.context_used = Some(u);
            }
            if let Some(w) = window {
                ch.session_config.context_window = Some(w);
            }
            if let (Some(u), Some(w)) = (used, window)
                && let (Some(uc), Some(wc)) = (Count::new(u), Count::new(w))
            {
                fx.seen.push((ch.agent, ch.child, Seen { began: None, conversation: None, facts: vec![Fact::Context(ContextFact { used: uc, window: wc })] }));
            }
        }
        "agent_message_chunk" | "agent_thought_chunk" => {
            let is_thought = kind == "agent_thought_chunk";
            let text = extract_chunk_text(update.get("content"));
            if !text.is_empty() {
                ch.chat.push_chunk(now, is_thought, &text);
                if !is_thought
                    && let Some(turn) = &mut ch.turn
                    && turn.last_agent_text.len() < TURN_RESULT_BYTES_MAX
                {
                    let cleaned = secrets::hidden(&text);
                    let room = TURN_RESULT_BYTES_MAX - turn.last_agent_text.len();
                    let mut end = cleaned.len().min(room);
                    while end > 0 && !cleaned.is_char_boundary(end) {
                        end -= 1;
                    }
                    turn.last_agent_text.push_str(&cleaned[..end]);
                }
            }
        }
        "tool_call" | "tool_call_update" => {
            let Some(tc_id) = update.get("toolCallId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
                return Ok(());
            };
            let seq = ch.alloc_tool_seq();
            let tc_val = Value::Object(update.clone());
            let key = (effective_sid.clone(), tc_id.to_owned());
            let changed = ch.tool_calls.entry(key.clone()).or_insert_with(|| ToolEvidence::new(effective_sid.clone(), tc_id.to_owned(), seq)).merge_tool_call(&tc_val, seq);
            ch.evict_tool_calls_if_needed();

            let ev = ch.tool_calls.get(&key).cloned();
            if let Some(ev) = &ev {
                let status = update.get("status").and_then(Value::as_str);
                let output = extract_tool_output(update.get("content"));
                ch.chat.upsert_tool(now, ev, status, output.as_deref());
            }

            // If an open permission waits on this tool call and its fingerprint changed, invalidate old AskId and re-ask (or auto-refuse if now forbidden)!
            if changed
                && let Some(ev) = ev
                && let Some((req_id, old_ask, old_binding)) = ch.server_requests.iter().find_map(|(rid, pending)| match pending {
                    PendingServerRequest::Permission { ask, binding, .. } if binding.session_id == effective_sid && binding.tool_call_id == tc_id => Some((rid.clone(), *ask, binding.clone())),
                    _ => None,
                })
            {
                fx.answered.push((ch.agent, old_ask));
                let re_eval = permissions::evaluate_permission(
                    ch.child,
                    &old_binding.session_id,
                    old_binding.turn,
                    &req_id,
                    &ev,
                    &reconstruct_options(&old_binding),
                    &PermissionPolicy { mode: permissions::PermissionMode::Ask, work_dir: ch.policy.work_dir.clone() },
                );
                match re_eval {
                    PolicyDecision::AutoRefuse { option_id, detail } => {
                        ch.server_requests.remove(&req_id);
                        let result = option_id.as_deref().map(permissions::permission_selected_result).unwrap_or_else(permissions::permission_cancelled_result);
                        ch.enqueue_bytes(wire::encode_response_ok(ch.wire, &req_id, &result))?;
                        ch.record_decision(DecisionRecord {
                            request_id: req_id,
                            session_id: old_binding.session_id,
                            turn: old_binding.turn,
                            tool_call_id: Some(old_binding.tool_call_id),
                            verdict: DecisionVerdict::Refused,
                            source: DecisionSource::Policy,
                            option_id,
                            detail,
                            at: now,
                        });
                    }
                    PolicyDecision::AskUser(new_binding) => {
                        let new_ask = cx.new_id();
                        ch.server_requests.insert(req_id, PendingServerRequest::Permission { ask: new_ask, at: now, binding: *new_binding, superseded: false });
                        fx.asked.push((ch.agent, NeedsUser { ask: new_ask, waits_for: Some(WaitsFor::Permission) }));
                    }
                    PolicyDecision::AutoAllow { .. } => unreachable!("re-eval runs in Ask mode"),
                }
            }
        }
        "plan" => {
            if let Some(entries) = update.get("entries").and_then(Value::as_array) {
                ch.chat.push_plan(now, entries);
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
                    fx.seen.push((ch.agent, ch.child, Seen { began: None, conversation: None, facts: vec![Fact::Todos(TodosFact { todos, subagent: None })] }));
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn apply_server_request(cx: &mut Cx<'_>, ch: &mut Channel, id: RpcId, method: &str, params: &Value, fx: &mut SideEffects) -> Result<(), ChannelError> {
    if ch.server_requests.contains_key(&id) {
        return Err(ChannelError::ProtocolViolation { detail: format!("duplicate open server request id: {id:?}") });
    }
    if ch.server_requests.len() >= ACP_PENDING_REQUESTS_MAX {
        return Err(ChannelError::TooManyServerRequests { limit: ACP_PENDING_REQUESTS_MAX });
    }
    let now = cx.now().wall;
    let turn_seq = ch.turn.as_ref().map_or(0, |t| t.seq);

    match method {
        "session/request_permission" => {
            let Some(obj) = params.as_object() else {
                return Err(ChannelError::ProtocolViolation { detail: "session/request_permission params must be an object".into() });
            };
            let param_sid = obj.get("sessionId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
            if let (Some(bound), Some(sid)) = (&ch.session_id, param_sid)
                && bound != sid
            {
                ch.enqueue_bytes(wire::encode_response_err(ch.wire, &id, -32602, "sessionId does not match bound session"))?;
                return Ok(());
            }
            let sid = param_sid.map(str::to_owned).or_else(|| ch.session_id.clone()).unwrap_or_default();
            let tc = obj.get("toolCall").unwrap_or(&Value::Null);
            let tc_id = tc.get("toolCallId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).unwrap_or("");
            let seq = ch.alloc_tool_seq();
            let key = (sid.clone(), tc_id.to_owned());
            // Accumulate evidence: add request's toolCall paths/fields into durable ToolEvidence (NEVER substitute!).
            let evidence = {
                let entry = ch.tool_calls.entry(key).or_insert_with(|| ToolEvidence::new(sid.clone(), tc_id.to_owned(), seq));
                entry.merge_tool_call(tc, seq);
                entry.clone()
            };
            ch.evict_tool_calls_if_needed();

            let options = permissions::parse_permission_options(params);

            // If turn is already cancelling, cancel immediately without opening a dialog.
            if ch.turn.as_ref().is_some_and(|t| t.cancelling) {
                ch.enqueue_bytes(wire::encode_response_ok(ch.wire, &id, &permissions::permission_cancelled_result()))?;
                ch.record_decision(DecisionRecord {
                    request_id: id,
                    session_id: sid,
                    turn: turn_seq,
                    tool_call_id: (!tc_id.is_empty()).then(|| tc_id.to_owned()),
                    verdict: DecisionVerdict::Cancelled,
                    source: DecisionSource::TurnEnded,
                    option_id: None,
                    detail: "cancelled during turn cancellation".into(),
                    at: now,
                });
                return Ok(());
            }

            // ACP question: interaction_ id with NO action shape.
            if evidence.is_question() {
                let ask = cx.new_id();
                let prompt = evidence.title.as_deref().map(|t| clean_one_line(&secrets::hidden(t), 300)).unwrap_or_else(|| "Question from agent".into());
                let disambiguated = permissions::disambiguate_options(&options);
                ch.server_requests.insert(id, PendingServerRequest::Question { ask, at: now, session_id: sid, tool_call_id: tc_id.to_owned(), prompt, options: disambiguated });
                fx.asked.push((ch.agent, NeedsUser { ask, waits_for: Some(WaitsFor::Question) }));
                return Ok(());
            }

            // Action permission (including interaction_ ids that carry action shape!).
            match permissions::evaluate_permission(ch.child, &sid, turn_seq, &id, &evidence, &options, &ch.policy) {
                PolicyDecision::AutoAllow { option_id, detail } => {
                    ch.enqueue_bytes(wire::encode_response_ok(ch.wire, &id, &permissions::permission_selected_result(&option_id)))?;
                    ch.record_decision(DecisionRecord {
                        request_id: id,
                        session_id: sid,
                        turn: turn_seq,
                        tool_call_id: (!tc_id.is_empty()).then(|| tc_id.to_owned()),
                        verdict: DecisionVerdict::ApprovedOnce,
                        source: DecisionSource::Policy,
                        option_id: Some(option_id),
                        detail,
                        at: now,
                    });
                }
                PolicyDecision::AutoRefuse { option_id, detail } => {
                    let result = option_id.as_deref().map(permissions::permission_selected_result).unwrap_or_else(permissions::permission_cancelled_result);
                    ch.enqueue_bytes(wire::encode_response_ok(ch.wire, &id, &result))?;
                    ch.record_decision(DecisionRecord {
                        request_id: id,
                        session_id: sid,
                        turn: turn_seq,
                        tool_call_id: (!tc_id.is_empty()).then(|| tc_id.to_owned()),
                        verdict: DecisionVerdict::Refused,
                        source: DecisionSource::Policy,
                        option_id,
                        detail,
                        at: now,
                    });
                }
                PolicyDecision::AskUser(binding) => {
                    let ask = cx.new_id();
                    ch.server_requests.insert(id, PendingServerRequest::Permission { ask, at: now, binding: *binding, superseded: false });
                    fx.asked.push((ch.agent, NeedsUser { ask, waits_for: Some(WaitsFor::Permission) }));
                }
            }
            Ok(())
        }
        "session/elicitation" => {
            let param_sid = params.get("sessionId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
            if let (Some(bound), Some(sid)) = (&ch.session_id, param_sid)
                && bound != sid
            {
                ch.enqueue_bytes(wire::encode_response_err(ch.wire, &id, -32602, "sessionId does not match bound session"))?;
                return Ok(());
            }
            let sid = param_sid.map(str::to_owned).or_else(|| ch.session_id.clone()).unwrap_or_default();
            if ch.turn.as_ref().is_some_and(|t| t.cancelling) {
                ch.enqueue_bytes(wire::encode_response_ok(ch.wire, &id, &permissions::elicitation_result(&ElicitationAnswer::Cancel)))?;
                ch.record_decision(DecisionRecord {
                    request_id: id,
                    session_id: sid,
                    turn: turn_seq,
                    tool_call_id: None,
                    verdict: DecisionVerdict::Cancelled,
                    source: DecisionSource::TurnEnded,
                    option_id: None,
                    detail: "cancelled during turn cancellation".into(),
                    at: now,
                });
                return Ok(());
            }
            match permissions::parse_elicitation_form(params) {
                Ok((message, fields)) => {
                    let ask = cx.new_id();
                    ch.server_requests.insert(id, PendingServerRequest::Elicitation { ask, at: now, session_id: sid, message, fields });
                    fx.asked.push((ch.agent, NeedsUser { ask, waits_for: Some(WaitsFor::Question) }));
                }
                Err(reason) => {
                    // Non-form or malformed schema -> explicit `decline` (NOT `cancel`).
                    ch.enqueue_bytes(wire::encode_response_ok(ch.wire, &id, &permissions::elicitation_result(&ElicitationAnswer::Decline)))?;
                    ch.record_decision(DecisionRecord {
                        request_id: id,
                        session_id: sid,
                        turn: turn_seq,
                        tool_call_id: None,
                        verdict: DecisionVerdict::Declined,
                        source: DecisionSource::Policy,
                        option_id: None,
                        detail: reason,
                        at: now,
                    });
                }
            }
            Ok(())
        }
        _ => {
            // We advertised neither fs nor terminal capabilities; refuse unknown server methods cleanly.
            ch.enqueue_bytes(wire::encode_response_err(ch.wire, &id, METHOD_NOT_FOUND_CODE, "method not supported"))?;
            Ok(())
        }
    }
}

fn apply_response(cx: &mut Cx<'_>, ch: &mut Channel, id: RpcId, outcome: Result<Value, RpcError>, fx: &mut SideEffects) -> Result<(), ChannelError> {
    let client_id = match &id {
        RpcId::Int(n) if *n > 0 => *n as u64,
        _ => return Err(ChannelError::UnexpectedResponse { id }),
    };
    let Some(req) = ch.client_requests.remove(&client_id) else {
        return Err(ChannelError::UnexpectedResponse { id });
    };
    let now = cx.now().wall;

    match outcome {
        Err(rpc_err) => {
            if wire::is_sign_in_error(&rpc_err) {
                return Err(ChannelError::SignInRequired { url: ch.sign_in_url.clone(), detail: rpc_err.message });
            }
            if let ClientRequestKind::Prompt { turn } = req.kind {
                finish_turn(ch, turn, TurnEnd::Failed, Some(rpc_err.message.clone()), now, fx)?;
            } else {
                fx.news.push(News::RequestFailed { child: ch.child, agent: ch.agent, method: req.kind.method_name().to_owned(), error: rpc_err });
            }
            Ok(())
        }
        Ok(result) => match req.kind {
            ClientRequestKind::Initialize => {
                let parsed = wire::parse_initialize_reply(&result)?;
                ch.handshake = HandshakeState::Ready(parsed.clone());
                fx.news.push(News::Initialized { child: ch.child, agent: ch.agent, reply: parsed });
                Ok(())
            }
            ClientRequestKind::SessionNew | ClientRequestKind::SessionFork => {
                let Some(sid) = result.get("sessionId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
                    return Err(ChannelError::ProtocolViolation { detail: "session response missing sessionId".into() });
                };
                bind_session(ch, sid.to_owned(), &result, fx);
                Ok(())
            }
            ClientRequestKind::SessionResume { session_id } => {
                let sid = result.get("sessionId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).unwrap_or(&session_id).to_owned();
                bind_session(ch, sid, &result, fx);
                Ok(())
            }
            ClientRequestKind::SetMode { mode_id } => {
                ch.session_config.apply_mode_update(&mode_id);
                Ok(())
            }
            ClientRequestKind::SetConfigOption { config_id, value } => {
                if let Some(opts) = result.get("configOptions").and_then(Value::as_array) {
                    ch.session_config.apply_config_options(opts);
                } else {
                    ch.session_config.apply_single_config_value(&config_id, &value);
                }
                Ok(())
            }
            ClientRequestKind::Prompt { turn } => {
                let stop_reason = result.get("stopReason").and_then(Value::as_str);
                let how = if stop_reason == Some("cancelled") || ch.turn.as_ref().is_some_and(|t| t.cancelling) { TurnEnd::Interrupted } else { TurnEnd::Finished };
                finish_turn(ch, turn, how, None, now, fx)
            }
            ClientRequestKind::Authenticate { .. } | ClientRequestKind::Custom { .. } => {
                fx.news.push(News::Response { child: ch.child, agent: ch.agent, method: req.kind.method_name().to_owned(), result });
                Ok(())
            }
        },
    }
}

fn bind_session(ch: &mut Channel, sid: String, result: &Value, fx: &mut SideEffects) {
    ch.session_id = Some(sid.clone());
    ch.session_config.apply_setup(result);
    if let Some(early) = ch.early_commands.remove(&sid) {
        ch.available_commands = early;
    }
    fx.news.push(News::SessionBound { child: ch.child, agent: ch.agent, session_id: sid });
}

fn finish_turn(ch: &mut Channel, turn_seq: u64, how: TurnEnd, error_msg: Option<String>, now: Wall, fx: &mut SideEffects) -> Result<(), ChannelError> {
    ch.chat.finish_streaming();
    let active = ch.turn.take();
    if let Some(t) = &active {
        ch.last_turn_user_refused = t.user_refused;
    }
    fx.clear_cancel_deadline = Some(ch.child);
    let closed_asks = cancel_all_open_server_requests(ch, now, DecisionSource::TurnEnded, "turn ended");
    for ask in closed_asks {
        fx.answered.push((ch.agent, ask));
    }
    let result_text = active.as_ref().map(|t| t.last_agent_text.trim()).filter(|s| !s.is_empty()).map(permissions::text);
    let message = error_msg.as_deref().map(|m| Line::cleaned(&secrets::hidden(m)));
    if let Some(err) = &error_msg {
        ch.chat.push_note(now, err);
    }
    fx.seen.push((ch.agent, ch.child, Seen { began: None, conversation: None, facts: vec![Fact::TurnEnded(TurnEndedFact { how: Some(how), message, result: result_text })] }));
    fx.news.push(News::TurnEnded { child: ch.child, agent: ch.agent, turn: turn_seq, how });
    Ok(())
}

fn cancel_all_open_server_requests(ch: &mut Channel, now: Wall, source: DecisionSource, detail: &str) -> Vec<AskId> {
    let pending = std::mem::take(&mut ch.server_requests);
    let turn = ch.turn.as_ref().map_or(0, |t| t.seq);
    let mut closed = vec![];
    for (req_id, req) in pending {
        closed.push(req.ask());
        let (session_id, tool_call_id, result) = match req {
            PendingServerRequest::Permission { binding, .. } => (binding.session_id, Some(binding.tool_call_id), permissions::permission_cancelled_result()),
            PendingServerRequest::Question { session_id, tool_call_id, .. } => (session_id, Some(tool_call_id), permissions::permission_cancelled_result()),
            PendingServerRequest::Elicitation { session_id, .. } => (session_id, None, permissions::elicitation_result(&ElicitationAnswer::Cancel)),
        };
        let _ = ch.enqueue_bytes(wire::encode_response_ok(ch.wire, &req_id, &result));
        ch.record_decision(DecisionRecord { request_id: req_id, session_id, turn, tool_call_id, verdict: DecisionVerdict::Cancelled, source, option_id: None, detail: detail.into(), at: now });
    }
    closed
}

fn send_client_request(cx: &mut Cx<'_>, child: ChildKey, kind: ClientRequestKind, params: Value) -> Result<u64, Refusal> {
    let mut ch = open_channel(cx.model, child)?;
    if ch.client_requests.len() >= ACP_PENDING_REQUESTS_MAX {
        return Err(Refusal::new(ErrorCode::QueueFull, "Too many in-flight requests on this ACP channel."));
    }
    let id = ch.alloc_client_id();
    let frame = wire::encode_request(ch.wire, id, kind.method_name(), &params);
    if ch.enqueue_bytes(frame).is_err() {
        return Err(Refusal::new(ErrorCode::QueueFull, "The ACP child's write queue is full."));
    }
    ch.client_requests.insert(id, OutgoingRequest { kind, sent_at: cx.now().wall });
    cx.model[Acp].channels.insert(child, ch);
    flush_outbox(cx, child);
    Ok(id)
}

fn end_channel_with(cx: &mut Cx<'_>, mut ch: Channel, error: Option<ChannelError>) {
    let child = ch.child;
    let agent = ch.agent;
    let now = cx.now().wall;
    let had_turn = ch.turn.take();
    let open_asks: Vec<AskId> = std::mem::take(&mut ch.server_requests).into_values().map(|r| r.ask()).collect();
    ch.chat.finish_streaming();
    if let Some(err) = &error {
        ch.chat.push_note(now, &format!("ACP channel ended: {err:?}"));
    }
    ch.state = ChannelState::Ended { error: error.clone() };
    cx.model[Acp].channels.insert(child, ch);
    cx.model[Acp].cancel_deadlines.remove(&child);
    cx.model[Acp].paused_input.remove(&child);
    cx.model[Acp].stdin_told.remove(&child);

    for ask in open_asks {
        activity::answered(cx, agent, ask);
    }
    if let Some(turn) = had_turn {
        let how = if turn.cancelling { TurnEnd::Interrupted } else { TurnEnd::Failed };
        let msg = error.as_ref().map(|e| Line::cleaned(&format!("{e:?}")));
        let _ = activity::saw(cx, agent, child, Seen { began: None, conversation: None, facts: vec![Fact::TurnEnded(TurnEndedFact { how: Some(how), message: msg, result: None })] });
    }
    cx.tell(News::Ended { child, agent, error });
}

fn flush_outbox(cx: &mut Cx<'_>, child: ChildKey) {
    if cx.model[Acp].paused_input.get(&child).is_some() {
        return;
    }
    if !cx.holder_has_room() {
        return;
    }
    let Some(ch) = cx.model[Acp].channels.get(&child) else { return };
    if !ch.is_open() {
        return;
    }
    let mut told = cx.model[Acp].stdin_told.get(&child).copied().unwrap_or(ch.stdin_accepted).max(ch.stdin_accepted);
    let to_send: Vec<(u64, Vec<u8>)> = ch
        .outbox
        .iter()
        .filter_map(|frame| {
            if frame.end() <= told {
                return None;
            }
            let skip = told.saturating_sub(frame.offset) as usize;
            let slice = frame.bytes.0.get(skip..)?;
            if slice.is_empty() {
                return None;
            }
            Some((frame.offset + skip as u64, slice.to_vec()))
        })
        .collect();

    for (base_offset, data) in to_send {
        let mut off = base_offset;
        for piece in data.chunks(PIECE_MAX) {
            if !cx.holder_has_room() {
                cx.model[Acp].stdin_told.insert(child, told);
                return;
            }
            if terminal::stdio_input(cx, child, off, piece).is_err() {
                cx.model[Acp].stdin_told.insert(child, told);
                return;
            }
            off = off.saturating_add(piece.len() as u64);
            told = told.max(off);
        }
    }
    cx.model[Acp].stdin_told.insert(child, told);
}

fn open_channel(model: &Model, child: ChildKey) -> Result<Channel, Refusal> {
    let Some(ch) = model[Acp].channels.get(&child) else {
        return Err(Refusal::new(ErrorCode::NotFound, "There is no ACP channel for this child."));
    };
    if !ch.is_open() {
        return Err(Refusal::new(ErrorCode::Gone, "This ACP channel has already ended."));
    }
    Ok(ch.clone())
}

fn find_pending_by_ask(model: &Model, ask: AskId) -> Option<(ChildKey, RpcId)> {
    for (child, ch) in model[Acp].channels.iter() {
        if !ch.is_open() {
            continue;
        }
        for (req_id, pending) in &ch.server_requests {
            if pending.ask() == ask {
                return Some((*child, req_id.clone()));
            }
        }
    }
    None
}

fn reconstruct_options(binding: &permissions::ApprovalBinding) -> Vec<permissions::PermissionOption> {
    let mut opts = vec![];
    if let Some(id) = &binding.allow_once_option {
        opts.push(permissions::PermissionOption { option_id: id.clone(), name: "Allow once".into(), kind: Some("allow_once".into()) });
    }
    if let Some(id) = &binding.reject_once_option {
        opts.push(permissions::PermissionOption { option_id: id.clone(), name: "Refuse".into(), kind: Some("reject_once".into()) });
    }
    opts
}

fn extract_chunk_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::Object(obj)) => obj.get("text").and_then(Value::as_str).unwrap_or("").to_owned(),
        Some(Value::Array(arr)) => arr.iter().filter_map(|item| item.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join(""),
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

fn extract_tool_output(content: Option<&Value>) -> Option<String> {
    let arr = content?.as_array()?;
    let mut parts = vec![];
    for entry in arr {
        if let Some(text) = entry.get("text").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            parts.push(text.to_owned());
        } else if let Some(inner) = entry.get("content").and_then(|c| c.get("text")).and_then(Value::as_str).filter(|s| !s.is_empty()) {
            parts.push(inner.to_owned());
        }
    }
    (!parts.is_empty()).then(|| parts.join("\n"))
}

// ---- Production invariant checker (run automatically in tests and simulations)

pub(super) fn check(model: &Model) {
    let acp = &model[Acp];
    let mut seen_asks: BTreeSet<AskId> = BTreeSet::new();

    for (key, ch) in acp.channels.iter() {
        assert_eq!(ch.child, *key, "channel key matches stored child");
        assert!(ch.server_requests.len() <= ACP_PENDING_REQUESTS_MAX, "server_requests exceeds ACP_PENDING_REQUESTS_MAX");
        assert!(ch.client_requests.len() <= ACP_PENDING_REQUESTS_MAX, "client_requests exceeds ACP_PENDING_REQUESTS_MAX");
        assert!(ch.tool_calls.len() <= ACP_TOOL_CALLS_MAX, "tool_calls exceeds ACP_TOOL_CALLS_MAX");
        assert!(ch.chat.items.len() <= ACP_CHAT_ITEMS_MAX, "chat items exceeds ACP_CHAT_ITEMS_MAX");
        assert!(ch.outbox_bytes() <= ACP_OUTBOX_BYTES_MAX, "outbox exceeds ACP_OUTBOX_BYTES_MAX");
        assert!(ch.stdin_accepted <= ch.stdin_next, "stdin_accepted must not exceed stdin_next");
        assert!(ch.early_commands.values().map(Vec::len).sum::<usize>() <= ACP_EARLY_COMMANDS_MAX, "early_commands exceeds ACP_EARLY_COMMANDS_MAX");

        // Outbox frames must be non-empty, contiguous, and end at stdin_next.
        let mut prev_end: Option<u64> = None;
        for frame in &ch.outbox {
            assert!(!frame.bytes.is_empty(), "outbox frame must be non-empty");
            assert!(frame.offset >= ch.stdin_accepted, "outbox frame starts before stdin_accepted");
            if let Some(pe) = prev_end {
                assert_eq!(frame.offset, pe, "outbox frames must be contiguous");
            }
            prev_end = Some(frame.end());
        }
        if let Some(last_end) = prev_end {
            assert_eq!(last_end, ch.stdin_next, "outbox ends at stdin_next");
        }

        for ev in ch.tool_calls.values() {
            assert!(ev.paths.len() <= ACP_TOOL_PATHS_MAX, "tool_call paths exceeds ACP_TOOL_PATHS_MAX");
        }

        if ch.is_open() {
            if let Some(turn) = &ch.turn {
                let req = ch.client_requests.get(&turn.request_id).expect("active turn has open client prompt request");
                assert_eq!(req.kind, ClientRequestKind::Prompt { turn: turn.seq }, "turn request kind matches turn seq");
            }
            for (req_id, pending) in &ch.server_requests {
                assert!(seen_asks.insert(pending.ask()), "AskId must be unique across all open ACP requests");
                if let PendingServerRequest::Permission { binding, .. } = pending {
                    assert_eq!(binding.child, *key, "approval binding child matches channel");
                    assert_eq!(&binding.request_id, req_id, "approval binding request_id matches map key");
                    assert!(ch.tool_calls.contains_key(&(binding.session_id.clone(), binding.tool_call_id.clone())), "open permission has durable tool evidence");
                }
            }
        } else {
            assert!(ch.turn.is_none(), "ended channel cannot have an active turn");
            assert!(ch.server_requests.is_empty(), "ended channel cannot have open server requests");
            assert!(acp.cancel_deadlines.get(key).is_none(), "ended channel cannot have cancel deadline");
            assert!(acp.paused_input.get(key).is_none(), "ended channel cannot be in paused_input");
        }
    }

    for partial in acp.stdout_partials.values() {
        assert!(partial.len() <= ACP_LINE_BYTES_MAX, "live stdout partial exceeds ACP_LINE_BYTES_MAX");
    }
    for partial in acp.stderr_partials.values() {
        assert!(partial.len() <= ACP_STDERR_LINE_BYTES_MAX, "live stderr partial exceeds ACP_STDERR_LINE_BYTES_MAX");
    }
    for (child, _) in acp.cancel_deadlines.iter() {
        let ch = acp.channels.get(child).expect("cancel_deadline belongs to a channel");
        assert!(ch.is_open() && ch.turn.as_ref().is_some_and(|t| t.cancelling), "cancel_deadline requires open cancelling turn");
    }
    for (child, _) in acp.paused_input.iter() {
        assert!(acp.channels.get(child).is_some_and(Channel::is_open), "paused_input belongs to an open channel");
    }
}
