//! Stored per-child ACP channel state (`Kept`), bidirectional JSON-RPC lifecycle, permission & elicitation flow,
//! on-disk symlink/credential verification, dispatch-time guard revalidation, cancellation with 10 s grace timeout,
//! and atomic crash recovery.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    time::Duration,
};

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
    command::desk::Done,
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
    evidence::{ActionFingerprint, ToolEvidence, clean_one_line},
    framing::{self, IncomingMessage, RawBytes, StdoutEvent},
    permissions::{self, ApprovalBinding, DecisionRecord, DecisionSource, DecisionVerdict, ElicitationAnswer, PendingServerRequest, PermissionOption, PermissionPolicy, PolicyDecision},
    wire::{self, ChannelError, ClientInfo, InitializeReply, METHOD_NOT_FOUND_CODE, RpcError, RpcId, SessionConfig, WireMode},
};
use crate::{
    activity,
    engine::{
        Cx, Outcome, Step, Unasked,
        io::{
            Effect, Outside, Pool, Work,
            files::{Last, SignIn},
        },
        on,
    },
    launch,
    limits::{
        ACP_CANCEL_GRACE, ACP_CHAT_ITEMS_MAX, ACP_EARLY_COMMANDS_MAX, ACP_LINE_BYTES_MAX, ACP_OUTBOX_BYTES_MAX, ACP_PENDING_REQUESTS_MAX, ACP_STDERR_LINE_BYTES_MAX, ACP_TOOL_CALLS_MAX,
        ACP_TOOL_PATHS_MAX,
    },
    model::{Model, place::Place},
    terminal,
    views::See,
};

const TURN_RESULT_BYTES_MAX: usize = 32 * 1024;
const DECISIONS_NON_REFUSAL_MAX: usize = 256;
/// Spill incomplete stdout lines into `Far` (`far/acp_partial`) every 256 KiB (well below holder `OUTPUT_HELD_MAX` = 1 MiB)
/// so valid lines up to `ACP_LINE_BYTES_MAX` (16 MiB) can be confirmed atomically without deadlocking the holder.
const PARTIAL_SPILL_BYTES: usize = 256 << 10;
/// Maximum commands retained per individual session's `available_commands_update` list (distinct from `ACP_EARLY_COMMANDS_MAX` session buckets).
const AVAILABLE_COMMANDS_PER_SESSION_MAX: usize = 256;
const PATH_CHECK_RETRY_DELAY: Duration = Duration::from_millis(50);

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
    /// True if `session/cancel` could not fit in a full outbox and should be enqueued if space frees up before `ACP_CANCEL_GRACE`.
    #[serde(default)]
    pub cancel_frame_pending: bool,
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

/// Optional preconditions checked immediately before sending `session/prompt` (both at queue time AND dispatch time).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendGuard {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_model: Option<String>,
}

/// Dispatch-time guard attached to an unsent outgoing frame so pausing stdin -> approving/queuing -> mutating/cancelling
/// -> resuming stdin NEVER dispatches a stale approval, question answer, or prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FrameGuard {
    PermissionApproval { request_id: RpcId, binding: ApprovalBinding },
    QuestionAnswer { request_id: RpcId, session_id: String, turn: u64, tool_call_id: String, fingerprint: ActionFingerprint },
    Prompt { request_id: u64, turn: u64, guard: SendGuard },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedFrame {
    pub offset: u64,
    pub bytes: RawBytes,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard: Option<FrameGuard>,
}

impl QueuedFrame {
    pub fn end(&self) -> u64 {
        self.offset.saturating_add(self.bytes.len() as u64)
    }
}

/// Stored native-channel record (`Kept<ChildKey, Channel>`): one per holder child.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Channel {
    pub child: ChildKey,
    pub agent: AgentId,
    /// Monotonic channel creation order (never rely on random `ChildKey` for chronological precedence).
    #[serde(default)]
    pub open_seq: u64,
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
    /// Monotonic generation for in-flight `CheckPermissionPaths` workers.
    #[serde(default)]
    pub check_seq: u64,
    /// Antigravity early `available_commands_update` retained bounded (up to `ACP_EARLY_COMMANDS_MAX` session buckets) before `session/new` returns.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub early_commands: BTreeMap<String, Vec<String>>,
    /// FIFO insertion order for `early_commands` buckets so overflow evicts the oldest session (not lexicographically).
    #[serde(default, skip_serializing_if = "VecDeque::is_empty")]
    pub early_command_order: VecDeque<String>,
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
    /// Committed stdout byte offset of complete lines processed so far.
    #[serde(default)]
    pub stdout_offset: u64,
    /// Number of spilled partial-line chunks persisted in `far/acp_partial` (`0..stdout_partial_chunks`).
    #[serde(default)]
    pub stdout_partial_chunks: u32,
    /// Total raw bytes across the spilled partial-line chunks in `far/acp_partial`.
    #[serde(default)]
    pub stdout_partial_bytes: u64,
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
    pub fn new(child: ChildKey, agent: AgentId, open_seq: u64, wire: WireMode, policy: PermissionPolicy) -> Self {
        Self {
            child,
            agent,
            open_seq,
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
            check_seq: 0,
            early_commands: BTreeMap::new(),
            early_command_order: VecDeque::new(),
            available_commands: vec![],
            session_config: SessionConfig::default(),
            policy,
            decisions: vec![],
            last_turn_user_refused: false,
            stdout_offset: 0,
            stdout_partial_chunks: 0,
            stdout_partial_bytes: 0,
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

    pub fn confirmed_stdout_offset(&self) -> u64 {
        self.stdout_offset.saturating_add(self.stdout_partial_bytes)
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

    fn alloc_check_seq(&mut self) -> u64 {
        self.check_seq = self.check_seq.saturating_add(1);
        self.check_seq
    }

    fn enqueue_bytes(&mut self, bytes: Vec<u8>, guard: Option<FrameGuard>) -> Result<(), ChannelError> {
        if bytes.is_empty() {
            return Ok(());
        }
        if self.outbox_bytes().saturating_add(bytes.len()) > ACP_OUTBOX_BYTES_MAX {
            return Err(ChannelError::WriteQueueFull { limit: ACP_OUTBOX_BYTES_MAX });
        }
        let offset = self.stdin_next;
        self.stdin_next = self.stdin_next.saturating_add(bytes.len() as u64);
        self.outbox.push_back(QueuedFrame { offset, bytes: RawBytes(bytes), guard });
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
                    PendingServerRequest::Checking { binding, .. } | PendingServerRequest::Permission { binding, .. } => Some((binding.session_id.clone(), binding.tool_call_id.clone())),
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
        let clipped: Vec<String> = commands.into_iter().take(AVAILABLE_COMMANDS_PER_SESSION_MAX).collect();
        self.early_command_order.retain(|existing| existing != sid);
        self.early_command_order.push_back(sid.to_owned());
        self.early_commands.insert(sid.to_owned(), clipped);
        // Evict oldest session bucket (FIFO) when exceeding ACP_EARLY_COMMANDS_MAX session buckets.
        while self.early_commands.len() > ACP_EARLY_COMMANDS_MAX {
            let oldest = self.early_command_order.pop_front().or_else(|| self.early_commands.keys().next().cloned());
            let Some(key) = oldest else { break };
            self.early_commands.remove(&key);
        }
        // Keep `early_command_order` in sync with `early_commands`.
        let present: BTreeSet<&String> = self.early_commands.keys().collect();
        let mut pruned = VecDeque::with_capacity(self.early_command_order.len());
        for s in self.early_command_order.drain(..) {
            if present.contains(&s) {
                pruned.push_back(s);
            }
        }
        self.early_command_order = pruned;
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
                front.guard = None;
                break;
            } else {
                break;
            }
        }
    }

    /// Recomputes contiguous offsets for all frames starting at or after `floor` (none of which have been sent to holder).
    fn recompute_unsent_offsets(&mut self, floor: u64) {
        let mut cursor = self.stdin_accepted.max(floor);
        for frame in &mut self.outbox {
            if frame.offset < floor {
                cursor = cursor.max(frame.end());
            } else {
                frame.offset = cursor;
                cursor = cursor.saturating_add(frame.bytes.len() as u64);
            }
        }
        self.stdin_next = cursor;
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
    let spilled = model[Acp].channels.get(&child).map_or(0, |ch| ch.stdout_partial_bytes as usize);
    let tail = model[Acp].stdout_partials.get(&child).map_or(0, RawBytes::len);
    spilled.saturating_add(tail)
}

pub fn channel_of_agent(model: &Model, agent: AgentId) -> Option<&Channel> {
    model[Acp].channels.iter().filter(|(_, ch)| ch.agent == agent).max_by_key(|(child, ch)| (ch.is_open(), ch.open_seq, child.get())).map(|(_, ch)| ch)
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
    let next_seq = cx.model[Acp].channels.iter().map(|(_, ch)| ch.open_seq).max().unwrap_or(0).saturating_add(1);
    cx.model[Acp].channels.insert(child, Channel::new(child, agent, next_seq, wire, policy));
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

fn check_send_guard(ch: &Channel, guard: &SendGuard) -> Result<(), Refusal> {
    let sid = ch.session_id.as_deref().ok_or_else(|| Refusal::new(ErrorCode::NotNow, "No ACP session is bound yet."))?;
    if let Some(want) = &guard.expected_session
        && want != sid
    {
        return Err(Refusal::new(ErrorCode::Stale, "The agent's ACP session changed before the prompt was sent."));
    }
    if let Some(want_mode) = &guard.expected_mode
        && ch.session_config.current_mode.as_deref() != Some(want_mode.as_str())
    {
        return Err(Refusal::new(ErrorCode::Stale, "The agent's mode changed before the prompt was sent."));
    }
    if let Some(want_model) = &guard.expected_model
        && ch.session_config.current_model.as_deref() != Some(want_model.as_str())
    {
        return Err(Refusal::new(ErrorCode::Conflict, "The requested model is not confirmed active on this ACP session."));
    }
    Ok(())
}

/// Sends `session/prompt`, checking `SendGuard` at BOTH queue time and dispatch time (never silently substitutes).
pub fn send_prompt(cx: &mut Cx<'_>, child: ChildKey, prompt: &str, guard: SendGuard) -> Result<u64, Refusal> {
    let mut ch = open_channel(cx.model, child)?;
    let sid = ch.session_id.clone().ok_or_else(|| Refusal::new(ErrorCode::NotNow, "No ACP session is bound yet."))?;
    if ch.turn.is_some() {
        return Err(Refusal::new(ErrorCode::Busy, "A turn is already running on this ACP channel."));
    }
    check_send_guard(&ch, &guard)?;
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
    let has_guard = guard.expected_session.is_some() || guard.expected_mode.is_some() || guard.expected_model.is_some();
    let frame_guard = has_guard.then_some(FrameGuard::Prompt { request_id: req_id, turn: turn_seq, guard });
    if ch.enqueue_bytes(frame, frame_guard).is_err() {
        return Err(Refusal::new(ErrorCode::QueueFull, "The ACP child's write queue is full."));
    }

    ch.last_turn_user_refused = false;
    ch.turn = Some(ActiveTurn {
        seq: turn_seq,
        request_id: req_id,
        started_at: now,
        cancelling: false,
        cancel_at_wall: None,
        cancel_frame_pending: false,
        user_refused: false,
        last_agent_text: String::new(),
    });
    ch.client_requests.insert(req_id, OutgoingRequest { kind: ClientRequestKind::Prompt { turn: turn_seq }, sent_at: now });
    ch.chat.push_user(now, prompt);
    cx.model[Acp].channels.insert(child, ch);

    activity::prompted(cx, agent);
    let _ = activity::saw(cx, agent, child, Seen { began: None, conversation: None, facts: vec![Fact::TurnBegan(TurnBeganFact::of(prompt))] });
    flush_outbox(cx, child);
    Ok(req_id)
}

/// Sends `session/cancel`, cancels open dialogs, and ALWAYS arms the 10 s cancel grace timeout (even if the outbox is full,
/// so a non-reading child never runs indefinitely).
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
    if ch.enqueue_bytes(frame, None).is_err() {
        // Outbox is full (non-reading child): mark cancel_frame_pending so it is sent if room frees up,
        // and STILL commit `cancelling` + arm the 10 s kill deadline!
        if let Some(turn) = ch.turn.as_mut() {
            turn.cancel_frame_pending = true;
        }
    }
    cx.model[Acp].channels.insert(child, ch);
    cx.model[Acp].cancel_deadlines.insert(child, now.mono.after(ACP_CANCEL_GRACE));
    for ask in closed_asks {
        activity::answered(cx, agent, ask);
    }
    flush_outbox(cx, child);
    Ok(())
}

/// Explicitly approves an open ACP permission by `AskId`, rechecking child, session, turn, `allow_once` option,
/// and displayed action fingerprint both now and right before stdin dispatch.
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
    let current_turn = ch.turn.as_ref().filter(|t| !t.cancelling).map(|t| t.seq);
    let key = (binding.session_id.clone(), binding.tool_call_id.clone());
    let evidence = ch.tool_calls.get(&key).cloned().unwrap_or_else(|| ToolEvidence::new(binding.session_id.clone(), binding.tool_call_id.clone(), 0));
    let home = launch::users_have(cx.model, "HOME").map(str::to_owned);

    match permissions::recheck_binding(&binding, child, ch.session_id.as_deref(), current_turn, &evidence, &ch.policy, home.as_deref()) {
        Ok(option_id) => {
            ch.server_requests.remove(&req_id);
            let now = cx.now().wall;
            let frame = wire::encode_response_ok(ch.wire, &req_id, &permissions::permission_selected_result(&option_id));
            let guard = Some(FrameGuard::PermissionApproval { request_id: req_id.clone(), binding: binding.clone() });
            if ch.enqueue_bytes(frame, guard).is_err() {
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
            if ch.enqueue_bytes(frame, None).is_err() {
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
    if ch.enqueue_bytes(frame, None).is_err() {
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
    if ch.enqueue_bytes(frame, None).is_err() {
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
        PendingServerRequest::Checking { .. } => None,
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
        PendingServerRequest::Question { session_id, turn: bound_turn, tool_call_id, options, fingerprint, .. } => {
            let mut ch = match open_channel(cx.model, child) {
                Ok(ch) => ch,
                Err(err) => return Some(Err(err)),
            };
            // Revalidate session, active non-cancelling turn, and that the tool call has NOT mutated into an action!
            let active_turn = ch.turn.as_ref().filter(|t| !t.cancelling).map(|t| t.seq);
            if ch.session_id.as_deref() != Some(session_id.as_str()) || active_turn != Some(bound_turn) {
                return Some(Err(Refusal::new(ErrorCode::Stale, "This question no longer matches the active session or turn.")));
            }
            let ev = ch.tool_calls.get(&(session_id.clone(), tool_call_id.clone())).cloned().unwrap_or_else(|| ToolEvidence::new(session_id.clone(), tool_call_id.clone(), 0));
            if ev.is_action_shaped() || fingerprint.as_ref().is_some_and(|fp| fp != &ev.fingerprint()) {
                return Some(Err(Refusal::new(ErrorCode::Stale, "This question changed into an action before your answer was sent.")));
            }

            let agent = ch.agent;
            let now = cx.now().wall;
            let text_clean = text.as_ref().map(|t| t.as_str().trim()).filter(|s| !s.is_empty());
            if chosen.len() > 1 {
                return Some(Err(Refusal::new(ErrorCode::BadArguments, "Choose only one option.")));
            }
            let (result, verdict, option_id, detail, guard) = if let Some(&idx) = chosen.first() {
                let Some((opt_id, label)) = options.get(idx as usize) else {
                    return Some(Err(Refusal::new(ErrorCode::BadArguments, "That isn't the place of one of the options.")));
                };
                let g = FrameGuard::QuestionAnswer { request_id: req_id.clone(), session_id: session_id.clone(), turn: bound_turn, tool_call_id: tool_call_id.clone(), fingerprint: ev.fingerprint() };
                (permissions::permission_selected_result(opt_id), DecisionVerdict::Answered, Some(opt_id.clone()), label.clone(), Some(g))
            } else if let Some(typed) = text_clean {
                // Only match against the safe (stripped of allow_always/reject_always) options!
                if let Some((opt_id, label)) = options.iter().find(|(_, l)| l.eq_ignore_ascii_case(typed)) {
                    let g =
                        FrameGuard::QuestionAnswer { request_id: req_id.clone(), session_id: session_id.clone(), turn: bound_turn, tool_call_id: tool_call_id.clone(), fingerprint: ev.fingerprint() };
                    (permissions::permission_selected_result(opt_id), DecisionVerdict::Answered, Some(opt_id.clone()), label.clone(), Some(g))
                } else {
                    return Some(Err(Refusal::new(ErrorCode::BadArguments, "That answer does not match any safe option for this question.")));
                }
            } else {
                (permissions::permission_cancelled_result(), DecisionVerdict::Cancelled, None, "dismissed".into(), None)
            };
            ch.server_requests.remove(&req_id);
            let frame = wire::encode_response_ok(ch.wire, &req_id, &result);
            if ch.enqueue_bytes(frame, guard).is_err() {
                return Some(Err(Refusal::new(ErrorCode::QueueFull, "The ACP child's write queue is full.")));
            }
            ch.record_decision(DecisionRecord {
                request_id: req_id,
                session_id,
                turn: bound_turn,
                tool_call_id: Some(tool_call_id),
                verdict,
                source: DecisionSource::User,
                option_id,
                detail,
                at: now,
            });
            cx.model[Acp].channels.insert(child, ch);
            activity::answered(cx, agent, ask);
            flush_outbox(cx, child);
            Some(Ok(()))
        }
        PendingServerRequest::Elicitation { session_id, message, fields, current_field, mut collected, .. } => {
            let text_clean = text.as_ref().map(|t| t.as_str().trim()).filter(|s| !s.is_empty());
            if chosen.is_empty() && text_clean.is_none() {
                return Some(answer_elicitation(cx, ask, ElicitationAnswer::Cancel));
            }
            // Optional one-shot JSON object submission when at field 0 of a multi-field form.
            if fields.len() > 1
                && current_field == 0
                && chosen.is_empty()
                && let Some(raw_json) = text_clean
                && raw_json.starts_with('{')
                && let Ok(Value::Object(map)) = serde_json::from_str::<Value>(raw_json)
            {
                let content: BTreeMap<String, Value> = map.into_iter().collect();
                let answer = match permissions::validate_elicitation_content(&fields, &content) {
                    Ok(()) => ElicitationAnswer::Accept { content },
                    Err(_) => ElicitationAnswer::Decline,
                };
                return Some(answer_elicitation(cx, ask, answer));
            }
            let Some(field) = fields.get(current_field) else {
                return Some(answer_elicitation(cx, ask, ElicitationAnswer::Decline));
            };
            match permissions::coerce_field_reply(field, &chosen, text_clean) {
                Ok(maybe_val) => {
                    if let Some(val) = maybe_val {
                        collected.insert(field.name.clone(), val);
                    }
                    let next_field = current_field + 1;
                    if next_field < fields.len() {
                        // Advance to the next field in the form with a fresh AskId!
                        let mut ch = match open_channel(cx.model, child) {
                            Ok(ch) => ch,
                            Err(err) => return Some(Err(err)),
                        };
                        let agent = ch.agent;
                        let new_ask = cx.new_id();
                        let now = cx.now().wall;
                        ch.server_requests.insert(req_id, PendingServerRequest::Elicitation { ask: new_ask, at: now, session_id, message, fields, current_field: next_field, collected });
                        cx.model[Acp].channels.insert(child, ch);
                        activity::answered(cx, agent, ask);
                        activity::asked(cx, agent, NeedsUser { ask: new_ask, waits_for: Some(WaitsFor::Question) });
                        Some(Ok(()))
                    } else {
                        Some(answer_elicitation(cx, ask, ElicitationAnswer::Accept { content: collected }))
                    }
                }
                Err(_) => Some(answer_elicitation(cx, ask, ElicitationAnswer::Decline)),
            }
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
            let Some(ask) = req.ask() else { continue };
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
        cancelling: Option<Option<Wall>>,
        asks: Vec<(AskId, WaitsFor)>,
        checks: Vec<(RpcId, u64, Vec<String>, Option<String>)>,
    }

    let home = launch::users_have(cx.model, "HOME").map(str::to_owned);
    let open_channels: Vec<OpenChannel> = cx.model[Acp]
        .channels
        .iter()
        .filter(|(_, ch)| ch.is_open())
        .map(|(child, ch)| {
            let cancelling = ch.turn.as_ref().filter(|t| t.cancelling).map(|t| t.cancel_at_wall);
            let mut asks = vec![];
            let mut checks = vec![];
            for (rid, req) in &ch.server_requests {
                match req {
                    PendingServerRequest::Checking { binding, generation, .. } => {
                        let ev = ch
                            .tool_calls
                            .get(&(binding.session_id.clone(), binding.tool_call_id.clone()))
                            .cloned()
                            .unwrap_or_else(|| ToolEvidence::new(binding.session_id.clone(), binding.tool_call_id.clone(), 0));
                        let paths = permissions::disk_check_paths(&ev, ch.policy.work_dir.as_deref(), home.as_deref());
                        checks.push((rid.clone(), *generation, paths, ch.policy.work_dir.clone()));
                    }
                    PendingServerRequest::Permission { ask, .. } => asks.push((*ask, WaitsFor::Permission)),
                    PendingServerRequest::Question { ask, .. } | PendingServerRequest::Elicitation { ask, .. } => asks.push((*ask, WaitsFor::Question)),
                }
            }
            OpenChannel { child: *child, agent: ch.agent, cancelling, asks, checks }
        })
        .collect();

    let now = cx.now();
    for OpenChannel { child, agent, cancelling, asks, checks } in open_channels {
        if let Some(cancel_at_wall) = cancelling {
            let remaining = match cancel_at_wall {
                Some(started) => {
                    let elapsed_ms = now.wall.ms().saturating_sub(started.ms()).max(0) as u64;
                    ACP_CANCEL_GRACE.saturating_sub(Duration::from_millis(elapsed_ms))
                }
                None => ACP_CANCEL_GRACE,
            };
            cx.model[Acp].cancel_deadlines.insert(child, now.mono.after(remaining));
        }
        for (ask, waits_for) in asks {
            activity::asked(cx, agent, NeedsUser { ask, waits_for: Some(waits_for) });
        }
        for (rid, generation, paths, work_dir) in checks {
            schedule_path_check(cx, child, rid, generation, paths, work_dir);
        }
    }
}

pub(super) fn next(model: &Model) -> Option<Moment> {
    let cancel_min = model[Acp].cancel_deadlines.iter().map(|(_, at)| *at).min();
    let check_min = model[Acp].path_check_retry.iter().map(|(_, at)| *at).min();
    match (cancel_min, check_min) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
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

    let retry_checks: Vec<ChildKey> = cx.model[Acp].path_check_retry.iter().filter(|(_, at)| **at <= now).map(|(child, _)| *child).collect();
    let home = launch::users_have(cx.model, "HOME").map(str::to_owned);
    for child in retry_checks {
        cx.model[Acp].path_check_retry.remove(&child);
        let Some(ch) = cx.model[Acp].channels.get(&child).cloned() else { continue };
        if !ch.is_open() {
            continue;
        }
        for (rid, req) in &ch.server_requests {
            if let PendingServerRequest::Checking { binding, generation, .. } = req {
                let ev = ch
                    .tool_calls
                    .get(&(binding.session_id.clone(), binding.tool_call_id.clone()))
                    .cloned()
                    .unwrap_or_else(|| ToolEvidence::new(binding.session_id.clone(), binding.tool_call_id.clone(), 0));
                let paths = permissions::disk_check_paths(&ev, ch.policy.work_dir.as_deref(), home.as_deref());
                schedule_path_check(cx, child, rid.clone(), *generation, paths, ch.policy.work_dir.clone());
            }
        }
    }
}

pub(super) fn on_stdio_output(cx: &mut Cx<'_>, child: ChildKey, offset: u64, bytes: &[u8]) {
    let Some(mut ch) = cx.model[Acp].channels.get(&child).cloned() else { return };
    if !ch.is_open() {
        return;
    }
    let mut tail = cx.model[Acp].stdout_partials.remove(&child).unwrap_or_default();
    let prev_confirmed = ch.confirmed_stdout_offset();
    let mut spilled_bytes_cursor = ch.stdout_partial_bytes;
    let events = match framing::scan_stdout(ACP_LINE_BYTES_MAX, PARTIAL_SPILL_BYTES, prev_confirmed, &mut spilled_bytes_cursor, &mut tail, offset, bytes) {
        Ok(evs) => evs,
        Err(err) => {
            clear_stdout_chunks(cx, child, ch.stdout_partial_chunks);
            ch.stdout_partial_chunks = 0;
            ch.stdout_partial_bytes = 0;
            end_channel_with(cx, ch, Some(err));
            launch::end(cx, child);
            return;
        }
    };

    let mut messages = vec![];
    let mut decode_fatal: Option<ChannelError> = None;
    for ev in events {
        match ev {
            StdoutEvent::SpillChunk(chunk_bytes) => {
                let chunk_len = chunk_bytes.len() as u64;
                let idx = ch.stdout_partial_chunks;
                cx.model[Acp].stdout_chunks.insert((child, idx), RawBytes(chunk_bytes));
                ch.stdout_partial_chunks = idx.saturating_add(1);
                ch.stdout_partial_bytes = ch.stdout_partial_bytes.saturating_add(chunk_len);
            }
            StdoutEvent::CompleteLine { tail_bytes, total_wire_len, needs_spilled_prefix } => {
                let full_bytes = if needs_spilled_prefix {
                    match take_spilled_prefix(cx, child, ch.stdout_partial_chunks, tail_bytes) {
                        Ok(full) => {
                            ch.stdout_partial_chunks = 0;
                            ch.stdout_partial_bytes = 0;
                            full
                        }
                        Err(err) => {
                            decode_fatal = Some(err);
                            break;
                        }
                    }
                } else {
                    tail_bytes
                };
                ch.stdout_offset = ch.stdout_offset.saturating_add(total_wire_len as u64);
                match framing::decode_line(ch.wire, &full_bytes) {
                    Ok(Some(msg)) => messages.push(msg),
                    Ok(None) => {}
                    Err(err) => {
                        decode_fatal = Some(err);
                        break;
                    }
                }
            }
        }
    }

    if let Some(err) = decode_fatal {
        clear_stdout_chunks(cx, child, ch.stdout_partial_chunks);
        ch.stdout_partial_chunks = 0;
        ch.stdout_partial_bytes = 0;
        end_channel_with(cx, ch, Some(err));
        launch::end(cx, child);
        return;
    }

    if !tail.is_empty() {
        cx.model[Acp].stdout_partials.insert(child, tail);
    }

    let confirm_offset = ch.confirmed_stdout_offset();
    let tail_len = cx.model[Acp].stdout_partials.get(&child).map_or(0, RawBytes::len) as u64;
    let received_end = confirm_offset.saturating_add(tail_len);
    let reached_eof = ch.stdout_end.is_some_and(|end| received_end >= end);

    // If no complete line finished AND no partial chunk spilled, skip `Kept` write unless EOF was reached!
    if messages.is_empty() && confirm_offset == prev_confirmed {
        if reached_eof {
            finish_at_eof(cx, child);
        }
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
        clear_stdout_chunks(cx, child, ch.stdout_partial_chunks);
        ch.stdout_partial_chunks = 0;
        ch.stdout_partial_bytes = 0;
        // Close any open asks through `side_effects` FIRST so an ask created earlier in this same chunk
        // is elided cleanly rather than calling `activity::answered` before `activity::asked`!
        let agent = ch.agent;
        for req in std::mem::take(&mut ch.server_requests).into_values() {
            if let Some(ask) = req.ask() {
                side_effects.answered(agent, ask);
            }
        }
        side_effects.path_checks.clear();
        flush_side_effects(cx, side_effects);
        end_channel_with(cx, ch, Some(err));
        launch::end(cx, child);
        return;
    }

    let final_confirm = ch.confirmed_stdout_offset();
    cx.model[Acp].channels.insert(child, ch);

    // Confirm processed complete lines AND durably spilled partial chunks in the SAME commit (`Effect::Writes`).
    let _ = terminal::stdio_confirm(cx, child, final_confirm);
    flush_side_effects(cx, side_effects);
    flush_outbox(cx, child);

    if reached_eof {
        finish_at_eof(cx, child);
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
        let confirm = ch.confirmed_stdout_offset();
        let tail_len = cx.model[Acp].stdout_partials.get(&child).map_or(0, RawBytes::len) as u64;
        let received_all = confirm.saturating_add(tail_len) >= out_end;
        cx.model[Acp].channels.insert(child, ch);
        let _ = terminal::stdio_confirm(cx, child, confirm);
        if received_all {
            finish_at_eof(cx, child);
        }
        return;
    }

    if record.input.state == InputState::Broken {
        end_channel_with(cx, ch, Some(ChannelError::ProcessEnded { detail: "child stdin closed".into() }));
        return;
    }

    let confirm = ch.confirmed_stdout_offset();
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
    // Only unspilled live tails are dropped; durably spilled chunks in `far/acp_partial` stay intact!
    cx.model[Acp].stdout_partials.remove_each(|_, _| true);
    cx.model[Acp].stderr_partials.remove_each(|_, _| true);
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
    let tail_len = cx.model[Acp].stdout_partials.get(&child).map_or(0, RawBytes::len) as u64;
    let received = ch.confirmed_stdout_offset().saturating_add(tail_len);
    if ch.stdout_end.is_none_or(|end| received >= end) {
        finish_at_eof(cx, child);
    }
}

pub(super) fn on_agent_gone(cx: &mut Cx<'_>, agent: AgentId) {
    let owned: Vec<ChildKey> = cx.model[Acp].channels.iter().filter(|(_, ch)| ch.agent == agent).map(|(child, _)| *child).collect();
    for child in owned {
        if let Some(ch) = cx.model[Acp].channels.get(&child).cloned() {
            clear_stdout_chunks(cx, child, ch.stdout_partial_chunks);
            if ch.is_open() {
                end_channel_with(cx, ch, None);
            }
        }
        cx.model[Acp].channels.remove(&child);
        cx.model[Acp].stdout_partials.remove(&child);
        cx.model[Acp].stderr_partials.remove(&child);
        cx.model[Acp].cancel_deadlines.remove(&child);
        cx.model[Acp].path_check_retry.remove(&child);
        cx.model[Acp].paused_input.remove(&child);
        cx.model[Acp].stdin_told.remove(&child);
    }
}

/// Flushes any trailing unterminated stdout line when the child has reached EOF, confirms `out_end`,
/// calls `activity::was_read`, and closes the channel (withdrawing all open dialogs).
fn finish_at_eof(cx: &mut Cx<'_>, child: ChildKey) {
    let Some(mut ch) = cx.model[Acp].channels.get(&child).cloned() else { return };
    if !ch.is_open() {
        return;
    }
    let agent = ch.agent;
    let tail = cx.model[Acp].stdout_partials.remove(&child).unwrap_or_default();
    let had_trailing = ch.stdout_partial_chunks > 0 || !tail.is_empty();
    let mut side_effects = SideEffects::default();
    let mut final_error: Option<ChannelError> = None;

    if had_trailing {
        let full = if ch.stdout_partial_chunks > 0 { take_spilled_prefix(cx, child, ch.stdout_partial_chunks, tail.0).unwrap_or_default() } else { tail.0 };
        ch.stdout_partial_chunks = 0;
        ch.stdout_partial_bytes = 0;
        // If the child emitted a valid final JSON-RPC message or sign-in line without trailing `\n`, apply it cleanly;
        // truncated/malformed trailing bytes on exit simply close the channel with ProcessEnded.
        if let Ok(Some(msg)) = framing::decode_line(ch.wire, &full)
            && let Err(err) = apply_incoming(cx, &mut ch, msg, &mut side_effects)
        {
            final_error = Some(err);
        }
    }

    let confirm_end = ch.stdout_end.unwrap_or_else(|| ch.confirmed_stdout_offset()).max(ch.stdout_offset);
    ch.stdout_offset = confirm_end;
    let _ = terminal::stdio_confirm(cx, child, confirm_end);

    // Withdraw any open asks via `side_effects` before ending so same-chunk asks are elided cleanly.
    for req in std::mem::take(&mut ch.server_requests).into_values() {
        if let Some(ask) = req.ask() {
            side_effects.answered(agent, ask);
        }
    }
    side_effects.path_checks.clear();
    flush_side_effects(cx, side_effects);

    activity::was_read(cx, agent, child);
    let err = final_error.unwrap_or_else(|| ChannelError::ProcessEnded { detail: "child process exited".into() });
    end_channel_with(cx, ch, Some(err));
}

fn take_spilled_prefix(cx: &mut Cx<'_>, child: ChildKey, chunks: u32, tail: Vec<u8>) -> Result<Vec<u8>, ChannelError> {
    let mut full = Vec::new();
    for idx in 0..chunks {
        let part = cx
            .read(&cx.model[Acp].stdout_chunks, &(child, idx))
            .map_err(|_| ChannelError::ProcessEnded { detail: "failed to read spilled stdout chunk".into() })?
            .ok_or_else(|| ChannelError::StreamGap { expected: u64::from(idx), got: 0 })?;
        full.extend_from_slice(&part.0);
    }
    clear_stdout_chunks(cx, child, chunks);
    full.extend_from_slice(&tail);
    Ok(full)
}

fn clear_stdout_chunks(cx: &mut Cx<'_>, child: ChildKey, chunks: u32) {
    for idx in 0..chunks {
        cx.model[Acp].stdout_chunks.remove((child, idx));
    }
}

// ---- on-disk symlink / credential verification worker (`Pool::Files`, `Effect::Looks`)

#[derive(Debug, Clone, PartialEq, Eq)]
struct CheckPermissionPaths {
    paths: Vec<String>,
    work_dir: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CheckedPathsOutcome {
    credential_hit: Option<String>,
    all_within_work_dir: bool,
}

impl Work for CheckPermissionPaths {
    type Made = CheckedPathsOutcome;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(10);

    fn work(self, outside: &mut dyn Outside) -> Result<CheckedPathsOutcome, Refusal> {
        let files = outside.files();
        let real_work_dir = self.work_dir.as_deref().and_then(|wd| Place::new(wd).ok()).and_then(|p| files.at(&p, Last::Followed).ok()).map(|f| String::from(f.real).trim_end_matches('/').to_owned());

        let mut all_within_work_dir = true;
        for raw_path in &self.paths {
            let Ok(place) = Place::new(raw_path) else {
                return Ok(CheckedPathsOutcome { credential_hit: Some(raw_path.clone()), all_within_work_dir: false });
            };
            let place_str = String::from(place.clone());
            if files.is_secret(&place) || files.class(&place) == SignIn::Is || permissions::is_credential_path(&place_str) {
                return Ok(CheckedPathsOutcome { credential_hit: Some(raw_path.clone()), all_within_work_dir: false });
            }
            match files.at(&place, Last::Followed) {
                Ok(found) => {
                    let real_str = String::from(found.real.clone());
                    let is_cred = files.is_secret(&found.real)
                        || files.class(&found.real) == SignIn::Is
                        || found.is.as_ref().is_some_and(|thing| thing.sign_in == SignIn::Is)
                        || permissions::is_credential_path(&real_str);
                    if is_cred {
                        return Ok(CheckedPathsOutcome { credential_hit: Some(real_str), all_within_work_dir: false });
                    }
                    // Also inspect dangling symlinks (`is == None` after `Last::Followed`): a symlink pointing to a not-yet-created credential file!
                    if found.is.is_none()
                        && let Ok(itself) = files.at(&place, Last::Itself)
                        && let Some(link_target) = itself.is.as_ref().and_then(|t| t.link.as_ref())
                    {
                        let base_folder = itself.real.folder().map(String::from);
                        let target_str = link_target.to_string_lossy().into_owned();
                        if let Some(resolved_target) = permissions::resolve_candidate_path(&target_str, base_folder.as_deref(), None)
                            && (permissions::is_credential_path(&resolved_target) || Place::new(&resolved_target).ok().is_some_and(|p| files.is_secret(&p) || files.class(&p) == SignIn::Is))
                        {
                            return Ok(CheckedPathsOutcome { credential_hit: Some(resolved_target), all_within_work_dir: false });
                        }
                    }
                    if let Some(rwd) = &real_work_dir {
                        let norm_real = real_str.trim_end_matches('/');
                        if norm_real != rwd && !norm_real.starts_with(&format!("{rwd}/")) {
                            all_within_work_dir = false;
                        }
                    }
                }
                Err(why) if why.code() == ErrorCode::CredentialsFile => {
                    return Ok(CheckedPathsOutcome { credential_hit: Some(raw_path.clone()), all_within_work_dir: false });
                }
                Err(_) => {
                    // Unreadable or symlink-loop path: fail closed!
                    return Ok(CheckedPathsOutcome { credential_hit: Some(format!("unreadable path: {raw_path}")), all_within_work_dir: false });
                }
            }
        }
        Ok(CheckedPathsOutcome { credential_hit: None, all_within_work_dir })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CheckedPermissionPaths {
    child: ChildKey,
    request_id: RpcId,
    generation: u64,
}

impl Step for CheckedPermissionPaths {
    type Came = CheckedPathsOutcome;
    type Reply = Done;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<CheckedPathsOutcome, Refusal>) -> Outcome<Done> {
        let Some(mut ch) = cx.model[Acp].channels.get(&self.child).cloned() else { return Ok(Done {}.into()) };
        if !ch.is_open() {
            return Ok(Done {}.into());
        }
        let Some(PendingServerRequest::Checking { binding, options, generation, force_ask, .. }) = ch.server_requests.get(&self.request_id).cloned() else {
            return Ok(Done {}.into());
        };
        if generation != self.generation {
            return Ok(Done {}.into());
        }
        let agent = ch.agent;
        let now = cx.now().wall;
        let active_turn = ch.turn.as_ref().filter(|t| !t.cancelling).map(|t| t.seq);
        if ch.session_id.as_deref() != Some(binding.session_id.as_str()) || active_turn != Some(binding.turn) {
            ch.server_requests.remove(&self.request_id);
            let _ = ch.enqueue_bytes(wire::encode_response_ok(ch.wire, &self.request_id, &permissions::permission_cancelled_result()), None);
            ch.record_decision(DecisionRecord {
                request_id: self.request_id,
                session_id: binding.session_id,
                turn: binding.turn,
                tool_call_id: Some(binding.tool_call_id),
                verdict: DecisionVerdict::Cancelled,
                source: DecisionSource::TurnEnded,
                option_id: None,
                detail: "turn or session ended during path verification".into(),
                at: now,
            });
            cx.model[Acp].channels.insert(self.child, ch);
            flush_outbox(cx, self.child);
            return Ok(Done {}.into());
        }

        let ev =
            ch.tool_calls.get(&(binding.session_id.clone(), binding.tool_call_id.clone())).cloned().unwrap_or_else(|| ToolEvidence::new(binding.session_id.clone(), binding.tool_call_id.clone(), 0));
        let home = launch::users_have(cx.model, "HOME").map(str::to_owned);

        let outcome = match came {
            Ok(o) => o,
            Err(_) => CheckedPathsOutcome { credential_hit: Some("path verification failed".into()), all_within_work_dir: false },
        };

        if let Some(hit) = outcome.credential_hit {
            ch.server_requests.remove(&self.request_id);
            let reject_opt = permissions::pick_reject_once(&options);
            let result = reject_opt.as_deref().map(permissions::permission_selected_result).unwrap_or_else(permissions::permission_cancelled_result);
            let _ = ch.enqueue_bytes(wire::encode_response_ok(ch.wire, &self.request_id, &result), None);
            ch.record_decision(DecisionRecord {
                request_id: self.request_id,
                session_id: binding.session_id,
                turn: binding.turn,
                tool_call_id: Some(binding.tool_call_id),
                verdict: DecisionVerdict::Refused,
                source: DecisionSource::Policy,
                option_id: reject_opt,
                detail: format!("credential path refused: {}", clean_one_line(&hit, 120)),
                at: now,
            });
            cx.model[Acp].channels.insert(self.child, ch);
            flush_outbox(cx, self.child);
            return Ok(Done {}.into());
        }

        let effective_policy = if force_ask { PermissionPolicy { mode: permissions::PermissionMode::Ask, ..ch.policy.clone() } } else { ch.policy.clone() };
        let decision =
            permissions::evaluate_permission(self.child, &binding.session_id, binding.turn, &self.request_id, &ev, &options, &effective_policy, home.as_deref(), Some(outcome.all_within_work_dir));
        match decision {
            PolicyDecision::AutoAllow { option_id, detail } => {
                ch.server_requests.remove(&self.request_id);
                let frame = wire::encode_response_ok(ch.wire, &self.request_id, &permissions::permission_selected_result(&option_id));
                let guard = Some(FrameGuard::PermissionApproval {
                    request_id: self.request_id.clone(),
                    binding: ApprovalBinding {
                        child: self.child,
                        session_id: binding.session_id.clone(),
                        turn: binding.turn,
                        request_id: self.request_id.clone(),
                        tool_call_id: binding.tool_call_id.clone(),
                        allow_once_option: Some(option_id.clone()),
                        reject_once_option: permissions::pick_reject_once(&options),
                        displayed_action: ev.displayed_action(),
                        fingerprint: ev.fingerprint(),
                    },
                });
                let _ = ch.enqueue_bytes(frame, guard);
                ch.record_decision(DecisionRecord {
                    request_id: self.request_id,
                    session_id: binding.session_id,
                    turn: binding.turn,
                    tool_call_id: Some(binding.tool_call_id),
                    verdict: DecisionVerdict::ApprovedOnce,
                    source: DecisionSource::Policy,
                    option_id: Some(option_id),
                    detail,
                    at: now,
                });
                cx.model[Acp].channels.insert(self.child, ch);
                flush_outbox(cx, self.child);
            }
            PolicyDecision::AutoRefuse { option_id, detail } => {
                ch.server_requests.remove(&self.request_id);
                let result = option_id.as_deref().map(permissions::permission_selected_result).unwrap_or_else(permissions::permission_cancelled_result);
                let _ = ch.enqueue_bytes(wire::encode_response_ok(ch.wire, &self.request_id, &result), None);
                ch.record_decision(DecisionRecord {
                    request_id: self.request_id,
                    session_id: binding.session_id,
                    turn: binding.turn,
                    tool_call_id: Some(binding.tool_call_id),
                    verdict: DecisionVerdict::Refused,
                    source: DecisionSource::Policy,
                    option_id,
                    detail,
                    at: now,
                });
                cx.model[Acp].channels.insert(self.child, ch);
                flush_outbox(cx, self.child);
            }
            PolicyDecision::AskUser(final_binding) => {
                let ask = cx.new_id();
                ch.server_requests.insert(self.request_id, PendingServerRequest::Permission { ask, at: now, binding: *final_binding, superseded: false });
                cx.model[Acp].channels.insert(self.child, ch);
                activity::asked(cx, agent, NeedsUser { ask, waits_for: Some(WaitsFor::Permission) });
            }
        }
        Ok(Done {}.into())
    }
}

impl Unasked for CheckedPermissionPaths {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.model[Acp]
            .channels
            .get(&self.child)
            .is_some_and(|ch| ch.is_open() && matches!(ch.server_requests.get(&self.request_id), Some(PendingServerRequest::Checking { generation, .. }) if *generation == self.generation))
    }
}

fn schedule_path_check(cx: &mut Cx<'_>, child: ChildKey, request_id: RpcId, generation: u64, paths: Vec<String>, work_dir: Option<String>) {
    if cx.begin(on::work(CheckPermissionPaths { paths, work_dir }), CheckedPermissionPaths { child, request_id, generation }).is_err() {
        let retry_at = cx.now().mono.after(PATH_CHECK_RETRY_DELAY);
        cx.model[Acp].path_check_retry.insert(child, retry_at);
    }
}

// ---- internal message processing

enum AskEffect {
    Asked(AgentId, NeedsUser),
    Answered(AgentId, AskId),
}

struct PendingPathCheck {
    child: ChildKey,
    request_id: RpcId,
    generation: u64,
    paths: Vec<String>,
    work_dir: Option<String>,
}

#[derive(Default)]
struct SideEffects {
    ask_events: Vec<AskEffect>,
    seen: Vec<(AgentId, ChildKey, Seen)>,
    news: Vec<News>,
    clear_cancel_deadline: Option<ChildKey>,
    path_checks: Vec<PendingPathCheck>,
}

impl SideEffects {
    fn asked(&mut self, agent: AgentId, needs: NeedsUser) {
        self.ask_events.push(AskEffect::Asked(agent, needs));
    }

    fn answered(&mut self, agent: AgentId, ask: AskId) {
        // If this ask was created earlier in the SAME chunk and never emitted to `activity` yet,
        // elide it cleanly rather than emitting `answered` before `asked`!
        if let Some(pos) = self.ask_events.iter().position(|e| matches!(e, AskEffect::Asked(a, n) if *a == agent && n.ask == ask)) {
            self.ask_events.remove(pos);
        } else {
            self.ask_events.push(AskEffect::Answered(agent, ask));
        }
    }
}

fn flush_side_effects(cx: &mut Cx<'_>, effects: SideEffects) {
    if let Some(child) = effects.clear_cancel_deadline {
        cx.model[Acp].cancel_deadlines.remove(&child);
    }
    for ev in effects.ask_events {
        match ev {
            AskEffect::Asked(agent, needs) => activity::asked(cx, agent, needs),
            AskEffect::Answered(agent, ask) => activity::answered(cx, agent, ask),
        }
    }
    for (agent, child, seen) in effects.seen {
        let _ = activity::saw(cx, agent, child, seen);
    }
    for item in effects.news {
        cx.tell(item);
    }
    for check in effects.path_checks {
        schedule_path_check(cx, check.child, check.request_id, check.generation, check.paths, check.work_dir);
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
            .map(|arr| arr.iter().filter_map(|c| c.get("name").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)).take(AVAILABLE_COMMANDS_PER_SESSION_MAX).collect())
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
                    // Redact across the concatenated turn text (never only per chunk) so split secrets are caught.
                    let room = TURN_RESULT_BYTES_MAX.saturating_sub(turn.last_agent_text.len()).saturating_add(512);
                    let mut combined = std::mem::take(&mut turn.last_agent_text);
                    let mut take_end = text.len().min(room);
                    while take_end > 0 && !text.is_char_boundary(take_end) {
                        take_end -= 1;
                    }
                    combined.push_str(&text[..take_end]);
                    let redacted = secrets::hidden(&combined);
                    let mut out_end = redacted.len().min(TURN_RESULT_BYTES_MAX);
                    while out_end > 0 && !redacted.is_char_boundary(out_end) {
                        out_end -= 1;
                    }
                    turn.last_agent_text = redacted[..out_end].to_owned();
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

            if changed && let Some(ev) = ev {
                let home = launch::users_have(cx.model, "HOME").map(str::to_owned);
                // Find any open Permission, Checking, or Question bound to this `(session_id, tool_call_id)`.
                let matching: Vec<(RpcId, PendingServerRequest)> = ch
                    .server_requests
                    .iter()
                    .filter(|(_, pending)| match pending {
                        PendingServerRequest::Permission { binding, .. } | PendingServerRequest::Checking { binding, .. } => binding.session_id == effective_sid && binding.tool_call_id == tc_id,
                        PendingServerRequest::Question { session_id, tool_call_id, .. } => session_id == &effective_sid && tool_call_id == tc_id,
                        PendingServerRequest::Elicitation { .. } => false,
                    })
                    .map(|(rid, p)| (rid.clone(), p.clone()))
                    .collect();

                for (req_id, pending) in matching {
                    match pending {
                        PendingServerRequest::Permission { ask: old_ask, binding: old_binding, .. } => {
                            fx.answered(ch.agent, old_ask);
                            let opts = reconstruct_options(&old_binding);
                            re_evaluate_permission(cx, ch, req_id, &old_binding.session_id, old_binding.turn, &ev, &opts, true, home.as_deref(), now, fx)?;
                        }
                        PendingServerRequest::Checking { binding: old_binding, options, force_ask, .. } => {
                            re_evaluate_permission(cx, ch, req_id, &old_binding.session_id, old_binding.turn, &ev, &options, force_ask, home.as_deref(), now, fx)?;
                        }
                        PendingServerRequest::Question { ask: old_ask, session_id, turn, tool_call_id, raw_options, options: prev_disambig, .. } => {
                            fx.answered(ch.agent, old_ask);
                            if ev.is_action_shaped() {
                                // An initially harmless `interaction_` question mutated into an ACTION!
                                // Re-evaluate as a full Permission (never auto-allowing, rejecting if no allow_once or forbidden)!
                                let opts =
                                    if !raw_options.is_empty() { raw_options } else { prev_disambig.into_iter().map(|(id, name)| PermissionOption { option_id: id, name, kind: None }).collect() };
                                re_evaluate_permission(cx, ch, req_id, &session_id, turn, &ev, &opts, true, home.as_deref(), now, fx)?;
                            } else {
                                // Still a question (e.g. title updated): mint a fresh AskId with updated prompt & fingerprint.
                                let new_ask = cx.new_id();
                                let prompt = ev.title.as_deref().map(|t| clean_one_line(&secrets::hidden(t), 300)).unwrap_or_else(|| "Question from agent".into());
                                ch.server_requests.insert(
                                    req_id,
                                    PendingServerRequest::Question {
                                        ask: new_ask,
                                        at: now,
                                        session_id,
                                        turn,
                                        tool_call_id,
                                        prompt,
                                        options: prev_disambig,
                                        raw_options,
                                        fingerprint: Some(ev.fingerprint()),
                                    },
                                );
                                fx.asked(ch.agent, NeedsUser { ask: new_ask, waits_for: Some(WaitsFor::Question) });
                            }
                        }
                        PendingServerRequest::Elicitation { .. } => {}
                    }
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

#[allow(clippy::too_many_arguments)]
fn re_evaluate_permission(
    cx: &mut Cx<'_>,
    ch: &mut Channel,
    req_id: RpcId,
    sid: &str,
    turn_seq: u64,
    ev: &ToolEvidence,
    options: &[PermissionOption],
    force_ask: bool,
    home: Option<&str>,
    now: Wall,
    fx: &mut SideEffects,
) -> Result<(), ChannelError> {
    let effective_policy = if force_ask { PermissionPolicy { mode: permissions::PermissionMode::Ask, ..ch.policy.clone() } } else { ch.policy.clone() };
    let initial = permissions::evaluate_permission(ch.child, sid, turn_seq, &req_id, ev, options, &effective_policy, home, None);
    match initial {
        PolicyDecision::AutoRefuse { option_id, detail } => {
            ch.server_requests.remove(&req_id);
            let result = option_id.as_deref().map(permissions::permission_selected_result).unwrap_or_else(permissions::permission_cancelled_result);
            ch.enqueue_bytes(wire::encode_response_ok(ch.wire, &req_id, &result), None)?;
            ch.record_decision(DecisionRecord {
                request_id: req_id,
                session_id: sid.to_owned(),
                turn: turn_seq,
                tool_call_id: (!ev.tool_call_id.is_empty()).then(|| ev.tool_call_id.clone()),
                verdict: DecisionVerdict::Refused,
                source: DecisionSource::Policy,
                option_id,
                detail,
                at: now,
            });
            Ok(())
        }
        PolicyDecision::AutoAllow { option_id, detail } => {
            let disk_paths = permissions::disk_check_paths(ev, ch.policy.work_dir.as_deref(), home);
            if !disk_paths.is_empty() {
                let generation = ch.alloc_check_seq();
                let binding = ApprovalBinding {
                    child: ch.child,
                    session_id: sid.to_owned(),
                    turn: turn_seq,
                    request_id: req_id.clone(),
                    tool_call_id: ev.tool_call_id.clone(),
                    allow_once_option: Some(option_id),
                    reject_once_option: permissions::pick_reject_once(options),
                    displayed_action: ev.displayed_action(),
                    fingerprint: ev.fingerprint(),
                };
                ch.server_requests.insert(req_id.clone(), PendingServerRequest::Checking { at: now, binding, options: options.to_vec(), generation, force_ask });
                fx.path_checks.push(PendingPathCheck { child: ch.child, request_id: req_id, generation, paths: disk_paths, work_dir: ch.policy.work_dir.clone() });
                return Ok(());
            }
            ch.server_requests.remove(&req_id);
            let guard = Some(FrameGuard::PermissionApproval {
                request_id: req_id.clone(),
                binding: ApprovalBinding {
                    child: ch.child,
                    session_id: sid.to_owned(),
                    turn: turn_seq,
                    request_id: req_id.clone(),
                    tool_call_id: ev.tool_call_id.clone(),
                    allow_once_option: Some(option_id.clone()),
                    reject_once_option: permissions::pick_reject_once(options),
                    displayed_action: ev.displayed_action(),
                    fingerprint: ev.fingerprint(),
                },
            });
            ch.enqueue_bytes(wire::encode_response_ok(ch.wire, &req_id, &permissions::permission_selected_result(&option_id)), guard)?;
            ch.record_decision(DecisionRecord {
                request_id: req_id,
                session_id: sid.to_owned(),
                turn: turn_seq,
                tool_call_id: (!ev.tool_call_id.is_empty()).then(|| ev.tool_call_id.clone()),
                verdict: DecisionVerdict::ApprovedOnce,
                source: DecisionSource::Policy,
                option_id: Some(option_id),
                detail,
                at: now,
            });
            Ok(())
        }
        PolicyDecision::AskUser(binding) => {
            let disk_paths = permissions::disk_check_paths(ev, ch.policy.work_dir.as_deref(), home);
            if !disk_paths.is_empty() {
                let generation = ch.alloc_check_seq();
                ch.server_requests.insert(req_id.clone(), PendingServerRequest::Checking { at: now, binding: *binding, options: options.to_vec(), generation, force_ask });
                fx.path_checks.push(PendingPathCheck { child: ch.child, request_id: req_id, generation, paths: disk_paths, work_dir: ch.policy.work_dir.clone() });
                return Ok(());
            }
            let new_ask = cx.new_id();
            ch.server_requests.insert(req_id, PendingServerRequest::Permission { ask: new_ask, at: now, binding: *binding, superseded: false });
            fx.asked(ch.agent, NeedsUser { ask: new_ask, waits_for: Some(WaitsFor::Permission) });
            Ok(())
        }
    }
}

fn apply_server_request(cx: &mut Cx<'_>, ch: &mut Channel, id: RpcId, method: &str, params: &Value, fx: &mut SideEffects) -> Result<(), ChannelError> {
    if ch.server_requests.contains_key(&id) {
        return Err(ChannelError::ProtocolViolation { detail: format!("duplicate open server request id: {id:?}") });
    }
    if ch.server_requests.len() >= ACP_PENDING_REQUESTS_MAX {
        return Err(ChannelError::TooManyServerRequests { limit: ACP_PENDING_REQUESTS_MAX });
    }
    let now = cx.now().wall;
    let active_turn = ch.turn.as_ref();
    let turn_seq = active_turn.map_or(0, |t| t.seq);

    match method {
        "session/request_permission" => {
            let Some(obj) = params.as_object() else {
                return Err(ChannelError::ProtocolViolation { detail: "session/request_permission params must be an object".into() });
            };
            let param_sid = obj.get("sessionId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
            if let (Some(bound), Some(sid)) = (&ch.session_id, param_sid)
                && bound != sid
            {
                ch.enqueue_bytes(wire::encode_response_err(ch.wire, &id, -32602, "sessionId does not match bound session"), None)?;
                return Ok(());
            }
            let sid = param_sid.map(str::to_owned).or_else(|| ch.session_id.clone()).unwrap_or_default();
            let tc = obj.get("toolCall").unwrap_or(&Value::Null);
            let tc_id = tc.get("toolCallId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).unwrap_or("");
            let seq = ch.alloc_tool_seq();
            let key = (sid.clone(), tc_id.to_owned());
            let evidence = {
                let entry = ch.tool_calls.entry(key).or_insert_with(|| ToolEvidence::new(sid.clone(), tc_id.to_owned(), seq));
                entry.merge_tool_call(tc, seq);
                entry.clone()
            };
            ch.evict_tool_calls_if_needed();

            let options = permissions::parse_permission_options(params);

            // Outside an active turn (including before session binding) -> NEVER auto-approve or open a dialog!
            // Matches v1 `answerAgentRequest`: reject_once else cancelled for actions; cancelled for questions.
            if ch.session_id.is_none() || ch.turn.is_none() {
                let reject_opt = if evidence.is_question() { None } else { permissions::pick_reject_once(&options) };
                let result = reject_opt.as_deref().map(permissions::permission_selected_result).unwrap_or_else(permissions::permission_cancelled_result);
                ch.enqueue_bytes(wire::encode_response_ok(ch.wire, &id, &result), None)?;
                ch.record_decision(DecisionRecord {
                    request_id: id,
                    session_id: sid,
                    turn: 0,
                    tool_call_id: (!tc_id.is_empty()).then(|| tc_id.to_owned()),
                    verdict: if reject_opt.is_some() { DecisionVerdict::Refused } else { DecisionVerdict::Cancelled },
                    source: DecisionSource::Policy,
                    option_id: reject_opt,
                    detail: "permission request outside active turn".into(),
                    at: now,
                });
                return Ok(());
            }

            // If turn is already cancelling, cancel immediately without opening a dialog.
            if ch.turn.as_ref().is_some_and(|t| t.cancelling) {
                ch.enqueue_bytes(wire::encode_response_ok(ch.wire, &id, &permissions::permission_cancelled_result()), None)?;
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

            // ACP question: interaction_ id with NO action shape. Strip standing options (`allow_always`/`reject_always`)!
            if evidence.is_question() {
                let safe_options = permissions::filter_question_options(&options);
                if safe_options.is_empty() {
                    ch.enqueue_bytes(wire::encode_response_ok(ch.wire, &id, &permissions::permission_cancelled_result()), None)?;
                    ch.record_decision(DecisionRecord {
                        request_id: id,
                        session_id: sid,
                        turn: turn_seq,
                        tool_call_id: (!tc_id.is_empty()).then(|| tc_id.to_owned()),
                        verdict: DecisionVerdict::Cancelled,
                        source: DecisionSource::Policy,
                        option_id: None,
                        detail: "question offered no safe options".into(),
                        at: now,
                    });
                    return Ok(());
                }
                let ask = cx.new_id();
                let prompt = evidence.title.as_deref().map(|t| clean_one_line(&secrets::hidden(t), 300)).unwrap_or_else(|| "Question from agent".into());
                let disambiguated = permissions::disambiguate_options(&safe_options);
                ch.server_requests.insert(
                    id,
                    PendingServerRequest::Question {
                        ask,
                        at: now,
                        session_id: sid,
                        turn: turn_seq,
                        tool_call_id: tc_id.to_owned(),
                        prompt,
                        options: disambiguated,
                        raw_options: safe_options,
                        fingerprint: Some(evidence.fingerprint()),
                    },
                );
                fx.asked(ch.agent, NeedsUser { ask, waits_for: Some(WaitsFor::Question) });
                return Ok(());
            }

            // Action permission (including interaction_ ids that carry action shape!).
            let home = launch::users_have(cx.model, "HOME").map(str::to_owned);
            re_evaluate_permission(cx, ch, id, &sid, turn_seq, &evidence, &options, false, home.as_deref(), now, fx)
        }
        "session/elicitation" => {
            let param_sid = params.get("sessionId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
            if let (Some(bound), Some(sid)) = (&ch.session_id, param_sid)
                && bound != sid
            {
                ch.enqueue_bytes(wire::encode_response_err(ch.wire, &id, -32602, "sessionId does not match bound session"), None)?;
                return Ok(());
            }
            let sid = param_sid.map(str::to_owned).or_else(|| ch.session_id.clone()).unwrap_or_default();
            // Outside an active turn -> decline immediately (v1 `answerAgentRequest`).
            if ch.session_id.is_none() || ch.turn.is_none() {
                ch.enqueue_bytes(wire::encode_response_ok(ch.wire, &id, &permissions::elicitation_result(&ElicitationAnswer::Decline)), None)?;
                ch.record_decision(DecisionRecord {
                    request_id: id,
                    session_id: sid,
                    turn: 0,
                    tool_call_id: None,
                    verdict: DecisionVerdict::Declined,
                    source: DecisionSource::Policy,
                    option_id: None,
                    detail: "elicitation outside active turn".into(),
                    at: now,
                });
                return Ok(());
            }
            if ch.turn.as_ref().is_some_and(|t| t.cancelling) {
                ch.enqueue_bytes(wire::encode_response_ok(ch.wire, &id, &permissions::elicitation_result(&ElicitationAnswer::Cancel)), None)?;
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
                    ch.server_requests.insert(id, PendingServerRequest::Elicitation { ask, at: now, session_id: sid, message, fields, current_field: 0, collected: BTreeMap::new() });
                    fx.asked(ch.agent, NeedsUser { ask, waits_for: Some(WaitsFor::Question) });
                }
                Err(reason) => {
                    // Non-form or malformed schema -> explicit `decline` (NOT `cancel`).
                    ch.enqueue_bytes(wire::encode_response_ok(ch.wire, &id, &permissions::elicitation_result(&ElicitationAnswer::Decline)), None)?;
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
            ch.enqueue_bytes(wire::encode_response_err(ch.wire, &id, METHOD_NOT_FOUND_CODE, "method not supported"), None)?;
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
    ch.early_commands.clear();
    ch.early_command_order.clear();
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
        fx.answered(ch.agent, ask);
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
        if let Some(ask) = req.ask() {
            closed.push(ask);
        }
        let (session_id, tool_call_id, result) = match req {
            PendingServerRequest::Checking { binding, .. } | PendingServerRequest::Permission { binding, .. } => {
                (binding.session_id, Some(binding.tool_call_id), permissions::permission_cancelled_result())
            }
            PendingServerRequest::Question { session_id, tool_call_id, .. } => (session_id, Some(tool_call_id), permissions::permission_cancelled_result()),
            PendingServerRequest::Elicitation { session_id, .. } => (session_id, None, permissions::elicitation_result(&ElicitationAnswer::Cancel)),
        };
        let _ = ch.enqueue_bytes(wire::encode_response_ok(ch.wire, &req_id, &result), None);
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
    if ch.enqueue_bytes(frame, None).is_err() {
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
    clear_stdout_chunks(cx, child, ch.stdout_partial_chunks);
    ch.stdout_partial_chunks = 0;
    ch.stdout_partial_bytes = 0;
    let had_turn = ch.turn.take();
    let open_asks: Vec<AskId> = std::mem::take(&mut ch.server_requests).into_values().filter_map(|r| r.ask()).collect();
    ch.chat.finish_streaming();
    if let Some(err) = &error {
        ch.chat.push_note(now, &format!("ACP channel ended: {err:?}"));
    }
    ch.state = ChannelState::Ended { error: error.clone() };
    cx.model[Acp].channels.insert(child, ch);
    cx.model[Acp].stdout_partials.remove(&child);
    cx.model[Acp].stderr_partials.remove(&child);
    cx.model[Acp].cancel_deadlines.remove(&child);
    cx.model[Acp].path_check_retry.remove(&child);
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

/// Validates every unsent guarded frame right before writing byte 0 to stdin, recomputing offsets if any stale
/// approval, question answer, or guarded prompt is invalidated while stdin was paused.
fn flush_outbox(cx: &mut Cx<'_>, child: ChildKey) {
    if cx.model[Acp].paused_input.get(&child).is_some() {
        return;
    }
    if !cx.holder_has_room() {
        return;
    }
    let Some(mut ch) = cx.model[Acp].channels.get(&child).cloned() else { return };
    if !ch.is_open() {
        return;
    }
    let mut told = cx.model[Acp].stdin_told.get(&child).copied().unwrap_or(ch.stdin_accepted).max(ch.stdin_accepted);
    let now = cx.now().wall;
    let home = launch::users_have(cx.model, "HOME").map(str::to_owned);
    let mut mutated = false;
    let mut fx = SideEffects::default();

    // If a cancel notification couldn't fit earlier because outbox was full, try enqueueing it now.
    if ch.turn.as_ref().is_some_and(|t| t.cancelling && t.cancel_frame_pending) {
        let sid = ch.session_id.clone().unwrap_or_default();
        let frame = wire::encode_notification(ch.wire, "session/cancel", &json!({ "sessionId": sid }));
        if ch.enqueue_bytes(frame, None).is_ok() {
            if let Some(t) = ch.turn.as_mut() {
                t.cancel_frame_pending = false;
            }
            mutated = true;
        }
    }

    // Dispatch-time revalidation of all unsent frames (`frame.offset >= told`) carrying a `FrameGuard`.
    let has_unsent_guards = ch.outbox.iter().any(|f| f.offset >= told && f.guard.is_some());
    if has_unsent_guards {
        let old_frames = std::mem::take(&mut ch.outbox);
        let mut kept_frames = VecDeque::with_capacity(old_frames.len());
        let mut reask_permissions: Vec<(RpcId, ApprovalBinding)> = vec![];
        let mut invalidated_prompts: Vec<(u64, u64)> = vec![];

        for mut frame in old_frames {
            if frame.offset < told || frame.guard.is_none() {
                kept_frames.push_back(frame);
                continue;
            }
            let guard = frame.guard.take().expect("checked");
            match guard {
                FrameGuard::PermissionApproval { request_id, binding } => {
                    let active_turn = ch.turn.as_ref().filter(|t| !t.cancelling).map(|t| t.seq);
                    let ev = ch
                        .tool_calls
                        .get(&(binding.session_id.clone(), binding.tool_call_id.clone()))
                        .cloned()
                        .unwrap_or_else(|| ToolEvidence::new(binding.session_id.clone(), binding.tool_call_id.clone(), 0));
                    match permissions::recheck_binding(&binding, child, ch.session_id.as_deref(), active_turn, &ev, &ch.policy, home.as_deref()) {
                        Ok(_) => {
                            // Still valid at dispatch time! Keep frame (guard restored if we later pause before writing it).
                            frame.guard = Some(FrameGuard::PermissionApproval { request_id, binding });
                            kept_frames.push_back(frame);
                        }
                        Err(permissions::BindingMismatch::ActionChanged) if active_turn == Some(binding.turn) && ch.session_id.as_deref() == Some(binding.session_id.as_str()) => {
                            // Mutated while paused on an active turn: DROP stale allow_once and re-ask anew!
                            mutated = true;
                            reask_permissions.push((request_id, binding));
                        }
                        Err(permissions::BindingMismatch::ForbiddenNow(reason)) => {
                            mutated = true;
                            let result = binding.reject_once_option.as_deref().map(permissions::permission_selected_result).unwrap_or_else(permissions::permission_cancelled_result);
                            frame.bytes = RawBytes(wire::encode_response_ok(ch.wire, &request_id, &result));
                            ch.record_decision(DecisionRecord {
                                request_id,
                                session_id: binding.session_id,
                                turn: binding.turn,
                                tool_call_id: Some(binding.tool_call_id),
                                verdict: DecisionVerdict::Refused,
                                source: DecisionSource::Policy,
                                option_id: binding.reject_once_option,
                                detail: format!("invalidated before dispatch: {reason}"),
                                at: now,
                            });
                            kept_frames.push_back(frame);
                        }
                        Err(_) => {
                            mutated = true;
                            frame.bytes = RawBytes(wire::encode_response_ok(ch.wire, &request_id, &permissions::permission_cancelled_result()));
                            ch.record_decision(DecisionRecord {
                                request_id,
                                session_id: binding.session_id,
                                turn: binding.turn,
                                tool_call_id: Some(binding.tool_call_id),
                                verdict: DecisionVerdict::Cancelled,
                                source: DecisionSource::TurnEnded,
                                option_id: None,
                                detail: "approval invalidated before dispatch".into(),
                                at: now,
                            });
                            kept_frames.push_back(frame);
                        }
                    }
                }
                FrameGuard::QuestionAnswer { request_id, session_id, turn, tool_call_id, fingerprint } => {
                    let active_turn = ch.turn.as_ref().filter(|t| !t.cancelling).map(|t| t.seq);
                    let ev = ch.tool_calls.get(&(session_id.clone(), tool_call_id.clone())).cloned().unwrap_or_else(|| ToolEvidence::new(session_id.clone(), tool_call_id.clone(), 0));
                    let valid = ch.session_id.as_deref() == Some(session_id.as_str()) && active_turn == Some(turn) && !ev.is_action_shaped() && ev.fingerprint() == fingerprint;
                    if valid {
                        frame.guard = Some(FrameGuard::QuestionAnswer { request_id, session_id, turn, tool_call_id, fingerprint });
                        kept_frames.push_back(frame);
                    } else {
                        mutated = true;
                        frame.bytes = RawBytes(wire::encode_response_ok(ch.wire, &request_id, &permissions::permission_cancelled_result()));
                        ch.record_decision(DecisionRecord {
                            request_id,
                            session_id,
                            turn,
                            tool_call_id: Some(tool_call_id),
                            verdict: DecisionVerdict::Cancelled,
                            source: DecisionSource::TurnEnded,
                            option_id: None,
                            detail: "question answer invalidated before dispatch".into(),
                            at: now,
                        });
                        kept_frames.push_back(frame);
                    }
                }
                FrameGuard::Prompt { request_id, turn, guard } => {
                    let turn_ok = ch.turn.as_ref().is_some_and(|t| t.seq == turn && !t.cancelling);
                    if turn_ok && check_send_guard(&ch, &guard).is_ok() {
                        frame.guard = Some(FrameGuard::Prompt { request_id, turn, guard });
                        kept_frames.push_back(frame);
                    } else {
                        // Drop stale prompt frame completely so it is NEVER written to stdin!
                        mutated = true;
                        invalidated_prompts.push((request_id, turn));
                    }
                }
            }
        }
        ch.outbox = kept_frames;
        if mutated {
            ch.recompute_unsent_offsets(told);
            for (req_id, binding) in reask_permissions {
                let ev = ch
                    .tool_calls
                    .get(&(binding.session_id.clone(), binding.tool_call_id.clone()))
                    .cloned()
                    .unwrap_or_else(|| ToolEvidence::new(binding.session_id.clone(), binding.tool_call_id.clone(), 0));
                let opts = reconstruct_options(&binding);
                let _ = re_evaluate_permission(cx, &mut ch, req_id, &binding.session_id, binding.turn, &ev, &opts, true, home.as_deref(), now, &mut fx);
            }
            for (req_id, turn_seq) in invalidated_prompts {
                ch.client_requests.remove(&req_id);
                if ch.turn.as_ref().is_some_and(|t| t.seq == turn_seq) {
                    let how = if ch.turn.as_ref().is_some_and(|t| t.cancelling) { TurnEnd::Interrupted } else { TurnEnd::Failed };
                    let _ = finish_turn(&mut ch, turn_seq, how, Some("SendGuard changed before prompt was dispatched".into()), now, &mut fx);
                }
            }
        }
    }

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

    let mut actually_sent_end = told;
    let mut blocked = false;
    for (base_offset, data) in to_send {
        let mut off = base_offset;
        for piece in data.chunks(PIECE_MAX) {
            if !cx.holder_has_room() {
                blocked = true;
                break;
            }
            if terminal::stdio_input(cx, child, off, piece).is_err() {
                blocked = true;
                break;
            }
            off = off.saturating_add(piece.len() as u64);
            actually_sent_end = actually_sent_end.max(off);
        }
        if blocked {
            break;
        }
    }
    told = actually_sent_end;

    // Clear guards on frames whose bytes have already begun transmission.
    for frame in &mut ch.outbox {
        if frame.offset < told && frame.guard.is_some() {
            frame.guard = None;
            mutated = true;
        }
    }
    if mutated {
        cx.model[Acp].channels.insert(child, ch);
    }
    cx.model[Acp].stdin_told.insert(child, told);
    flush_side_effects(cx, fx);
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
            if pending.ask() == Some(ask) {
                return Some((*child, req_id.clone()));
            }
        }
    }
    None
}

fn reconstruct_options(binding: &ApprovalBinding) -> Vec<PermissionOption> {
    let mut opts = vec![];
    if let Some(id) = &binding.allow_once_option {
        opts.push(PermissionOption { option_id: id.clone(), name: "Allow once".into(), kind: Some("allow_once".into()) });
    }
    if let Some(id) = &binding.reject_once_option {
        opts.push(PermissionOption { option_id: id.clone(), name: "Refuse".into(), kind: Some("reject_once".into()) });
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
        assert!(ch.early_commands.len() <= ACP_EARLY_COMMANDS_MAX, "early_commands session buckets exceeds ACP_EARLY_COMMANDS_MAX");
        let tail_len = acp.stdout_partials.get(key).map_or(0, RawBytes::len);
        assert!((ch.stdout_partial_bytes as usize).saturating_add(tail_len) <= ACP_LINE_BYTES_MAX, "total stdout partial bytes exceeds ACP_LINE_BYTES_MAX");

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
                if let Some(ask) = pending.ask() {
                    assert!(seen_asks.insert(ask), "AskId must be unique across all open ACP requests");
                }
                if let PendingServerRequest::Permission { binding, .. } | PendingServerRequest::Checking { binding, .. } = pending {
                    assert_eq!(binding.child, *key, "approval binding child matches channel");
                    assert_eq!(&binding.request_id, req_id, "approval binding request_id matches map key");
                    assert!(ch.tool_calls.contains_key(&(binding.session_id.clone(), binding.tool_call_id.clone())), "open permission has durable tool evidence");
                }
            }
        } else {
            assert!(ch.turn.is_none(), "ended channel cannot have an active turn");
            assert!(ch.server_requests.is_empty(), "ended channel cannot have open server requests");
            assert_eq!(ch.stdout_partial_chunks, 0, "ended channel cannot retain spilled stdout chunks");
            assert_eq!(ch.stdout_partial_bytes, 0, "ended channel cannot retain spilled stdout bytes");
            assert!(acp.cancel_deadlines.get(key).is_none(), "ended channel cannot have cancel deadline");
            assert!(acp.paused_input.get(key).is_none(), "ended channel cannot be in paused_input");
            assert!(acp.stdout_partials.get(key).is_none(), "ended channel cannot retain stdout partial");
            assert!(acp.stderr_partials.get(key).is_none(), "ended channel cannot retain stderr partial");
        }
    }

    for (child, partial) in acp.stdout_partials.iter() {
        assert!(acp.channels.get(child).is_some_and(Channel::is_open), "stdout_partials belongs to an open channel");
        assert!(partial.len() <= ACP_LINE_BYTES_MAX, "live stdout partial exceeds ACP_LINE_BYTES_MAX");
    }
    for (child, partial) in acp.stderr_partials.iter() {
        assert!(acp.channels.get(child).is_some_and(Channel::is_open), "stderr_partials belongs to an open channel");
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
