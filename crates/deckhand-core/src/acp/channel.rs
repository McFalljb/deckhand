//! Stored per-child ACP channel state (`Kept`), bidirectional JSON-RPC lifecycle, unified 5-phase server-request
//! state machine (`Checking -> Asking -> ReplyDue -> AwaitingAcceptance -> Complete`), on-disk symlink/credential
//! verification before every positive dispatch, strict separation of delivery intent (`stdin_told`) from holder
//! acceptance (`stdin_accepted`), single raw streaming redaction boundary, cancellation with 10 s grace timeout,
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
    Acp, Dialect, Native, News,
    chat::{ChatLog, STREAM_RAW_CONTEXT_MAX, STREAM_RAW_PENDING_MAX, StreamRedactor, StreamSuppress, truncate_utf8},
    evidence::{ActionFingerprint, ToolEvidence, clean_one_line},
    framing::{self, IncomingMessage, RawBytes, StdoutEvent},
    permissions::{
        self, ApprovalBinding, AskingKind, CheckPurpose, DecisionRecord, DecisionSource, DecisionVerdict, ElicitationAnswer, InspectionOutcome, PendingServerRequest, PermissionPolicy, PolicyDecision,
        QueuedReply, ResolutionPolicyKey, ServerRequestPhase, VerificationKey,
    },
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
    /// A native server acknowledges the prompt with an id before it reports completion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_id: Option<String>,
    #[serde(default)]
    pub remote_started: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interrupt_request: Option<u64>,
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
    Authenticate {
        method_id: String,
    },
    SessionNew {
        #[serde(default)]
        cwd: String,
    },
    SessionResume {
        session_id: String,
        #[serde(default)]
        cwd: String,
    },
    SessionFork {
        #[serde(default)]
        cwd: String,
    },
    SetMode {
        mode_id: String,
    },
    SetConfigOption {
        config_id: String,
        value: String,
    },
    Prompt {
        turn: u64,
    },
    Custom {
        method: String,
    },
}

impl ClientRequestKind {
    pub fn method_name(&self) -> &str {
        match self {
            Self::Initialize => "initialize",
            Self::Authenticate { .. } => "authenticate",
            Self::SessionNew { .. } => "session/new",
            Self::SessionResume { .. } => "session/resume",
            Self::SessionFork { .. } => "session/fork",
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

/// Dispatch-time guard kept on every guarded outbox frame until holder confirms acceptance (`stdin_accepted`).
/// NEVER cleared upon `terminal::stdio_input`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FrameGuard {
    /// Links this outbox frame to its single durable owner in `Channel::server_requests`.
    ServerReply { request_id: RpcId },
    /// Preconditions for a guarded `session/prompt`.
    Prompt { request_id: u64, turn: u64, guard: SendGuard },
    /// Legacy persisted approval frame (always treated as unverified; never grandfathered).
    PermissionApproval { request_id: RpcId, binding: ApprovalBinding },
    /// Legacy persisted question answer frame (always treated as unverified; never grandfathered).
    QuestionAnswer { request_id: RpcId, session_id: String, turn: u64, tool_call_id: String, fingerprint: ActionFingerprint },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedFrame {
    pub offset: u64,
    pub bytes: RawBytes,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard: Option<FrameGuard>,
    /// True ONLY once holder's `record.input.accepted` confirms a strict non-empty prefix of this frame.
    /// Once true, bytes are immutable: if an invalidated positive frame cannot safely finish, fail the channel closed.
    #[serde(default)]
    pub prefix_confirmed: bool,
}

impl QueuedFrame {
    pub fn end(&self) -> u64 {
        self.offset.saturating_add(self.bytes.len() as u64)
    }
}

/// Set only by open_native. Framing and handshake state do not identify a dialect.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct NativeRun {
    pub home: Place,
    pub one_shot: bool,
}
#[derive(Debug, Clone, Copy)]
pub(crate) enum NativeOp {
    Prompt,
    Interrupt,
}
impl NativeOp {
    pub fn key(self, child: ChildKey, turn: u64) -> String {
        format!("native:{}:{turn}:{self:?}", child.get())
    }
}

/// Stored native-channel record (`Kept<ChildKey, Channel>`): one per holder child.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Channel {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub antigravity: Option<super::Antigravity>,
    pub child: ChildKey,
    pub agent: AgentId,
    /// Monotonic channel creation order (never rely on random `ChildKey` for chronological precedence).
    #[serde(default)]
    pub open_seq: u64,
    pub wire: WireMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) native: Option<NativeRun>,
    pub state: ChannelState,
    #[serde(default)]
    pub handshake: HandshakeState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Session working directory passed to `session/new`, `session/resume`, or `session/fork`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<ActiveTurn>,
    #[serde(default = "first_seq")]
    pub next_turn_seq: u64,
    #[serde(default = "first_seq")]
    pub next_client_id: u64,
    /// Open client -> server requests, keyed ONLY by client-chosen integer id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub client_requests: BTreeMap<u64, OutgoingRequest>,
    /// Open server -> client requests (`Checking -> Asking -> ReplyDue -> AwaitingAcceptance`), keyed ONLY by server-chosen `RpcId`.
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
    /// True FIFO insertion order for `early_commands` buckets (ID appended ONLY on first insertion).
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
    /// Durable commit boundary: highest stdin byte offset confirmed accepted by the holder.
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
    /// Non-secret continuation marker persisted when a raw secret-bearing tail is withheld in `Live`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_suppress: Option<StreamSuppress>,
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
            native: None,
            state: ChannelState::Open,
            antigravity: None,
            handshake: HandshakeState::Idle,
            session_id: None,
            session_cwd: None,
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
            stream_suppress: None,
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

    fn native(&self) -> bool {
        self.native.is_some()
    }
    pub(crate) fn notify(&mut self, method: &str, params: &Value) -> Result<(), ChannelError> {
        self.enqueue_bytes(wire::encode_notification(self.wire, method, params), None).map(drop)
    }
    pub(crate) fn request(&mut self, method: &str, params: &Value, now: Wall) -> Result<u64, ChannelError> {
        if self.client_requests.len() >= ACP_PENDING_REQUESTS_MAX {
            return Err(ChannelError::ProtocolViolation { detail: "too many pending requests".into() });
        }
        let id = self.alloc_client_id();
        self.enqueue_bytes(wire::encode_request(self.wire, id, method, params), None)?;
        self.client_requests.insert(id, OutgoingRequest { kind: ClientRequestKind::Custom { method: method.into() }, sent_at: now });
        Ok(id)
    }
    fn interrupt(&mut self, model: &Model, now: Wall) -> bool {
        if self.native() {
            return (model.given::<Dialect>().interrupt)(self, now);
        }
        self.notify("session/cancel", &json!({"sessionId":self.session_id})).is_ok()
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

    fn enqueue_bytes(&mut self, bytes: Vec<u8>, guard: Option<FrameGuard>) -> Result<(u64, u64), ChannelError> {
        if bytes.is_empty() {
            return Ok((self.stdin_next, self.stdin_next));
        }
        if self.outbox_bytes().saturating_add(bytes.len()) > ACP_OUTBOX_BYTES_MAX {
            return Err(ChannelError::WriteQueueFull { limit: ACP_OUTBOX_BYTES_MAX });
        }
        let offset = self.stdin_next;
        let end = offset.saturating_add(bytes.len() as u64);
        self.stdin_next = end;
        self.outbox.push_back(QueuedFrame { offset, bytes: RawBytes(bytes), guard, prefix_confirmed: false });
        Ok((offset, end))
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
            let protected: BTreeSet<(String, String)> = self.server_requests.values().filter_map(|req| req.tool_call_id.as_ref().map(|tc| (req.session_id.clone(), tc.clone()))).collect();
            let oldest = self.tool_calls.iter().filter(|(k, _)| !protected.contains(*k)).min_by_key(|(_, ev)| ev.seq).map(|(k, _)| k.clone());
            let Some(key) = oldest else { break };
            self.tool_calls.remove(&key);
        }
    }

    /// True FIFO early-commands buffer: appends `sid` to `early_command_order` ONLY on first insertion.
    fn store_early_commands(&mut self, sid: &str, commands: Vec<String>) {
        if sid.is_empty() {
            return;
        }
        let clipped: Vec<String> = commands.into_iter().take(AVAILABLE_COMMANDS_PER_SESSION_MAX).collect();
        if !self.early_commands.contains_key(sid) {
            self.early_command_order.push_back(sid.to_owned());
        }
        self.early_commands.insert(sid.to_owned(), clipped);
        while self.early_commands.len() > ACP_EARLY_COMMANDS_MAX {
            let Some(oldest) = self.early_command_order.pop_front().or_else(|| self.early_commands.keys().next().cloned()) else {
                break;
            };
            self.early_commands.remove(&oldest);
        }
    }

    /// Advances durable `stdin_accepted` to `accepted`, popping fully accepted frames and marking any
    /// partially accepted front frame `prefix_confirmed = true`.
    /// Returns the list of `FrameGuard::ServerReply` request ids whose entire frame has now been accepted by the holder.
    fn drop_accepted_outbox(&mut self, accepted: u64) -> Vec<RpcId> {
        if accepted <= self.stdin_accepted {
            return vec![];
        }
        self.stdin_accepted = accepted;
        let mut completed = vec![];
        while let Some(front) = self.outbox.front_mut() {
            if front.end() <= accepted {
                let popped = self.outbox.pop_front().expect("front exists");
                if let Some(FrameGuard::ServerReply { request_id }) = popped.guard {
                    completed.push(request_id);
                }
            } else if front.offset < accepted {
                let trim = (accepted - front.offset) as usize;
                front.bytes.0.drain(..trim);
                front.offset = accepted;
                front.prefix_confirmed = true;
                break;
            } else {
                break;
            }
        }
        if self.outbox.is_empty() {
            self.stdin_next = self.stdin_next.max(self.stdin_accepted);
        }
        completed
    }

    /// Removes the unaccepted (`!prefix_confirmed`) outbox frame belonging to `req_id` and recomputes contiguous
    /// offsets for all remaining unsent frames + updates every remaining `AwaitingAcceptance` request's offset bounds.
    fn remove_unaccepted_server_frame(&mut self, req_id: &RpcId) -> bool {
        let Some(pos) = self.outbox.iter().position(|f| !f.prefix_confirmed && matches!(&f.guard, Some(FrameGuard::ServerReply { request_id }) if request_id == req_id)) else {
            return false;
        };
        let removed_offset = self.outbox[pos].offset;
        self.outbox.remove(pos);
        self.recompute_unsent_offsets(removed_offset);
        true
    }

    /// Recomputes contiguous offsets for all frames starting at or after `floor` (none of which have `prefix_confirmed`),
    /// and keeps `AwaitingAcceptance` frame offsets synchronized with `self.outbox`.
    fn recompute_unsent_offsets(&mut self, floor: u64) {
        let mut cursor = self.stdin_accepted.max(floor);
        for frame in &mut self.outbox {
            if frame.offset < floor || frame.prefix_confirmed {
                cursor = cursor.max(frame.end());
            } else {
                frame.offset = cursor;
                cursor = cursor.saturating_add(frame.bytes.len() as u64);
                if let Some(FrameGuard::ServerReply { request_id }) = &frame.guard
                    && let Some(req) = self.server_requests.get_mut(request_id)
                    && let ServerRequestPhase::AwaitingAcceptance { frame_offset, frame_end, .. } = &mut req.phase
                {
                    *frame_offset = frame.offset;
                    *frame_end = frame.end();
                }
            }
        }
        self.stdin_next = cursor;
    }

    fn outbox_frame_prefix_confirmed(&self, req_id: &RpcId) -> bool {
        self.outbox.iter().any(|f| f.prefix_confirmed && matches!(&f.guard, Some(FrameGuard::ServerReply { request_id }) if request_id == req_id))
    }

    fn append_sanitized_turn_text(&mut self, sanitized: &str) {
        if sanitized.is_empty() {
            return;
        }
        if let Some(turn) = &mut self.turn
            && turn.last_agent_text.len() < TURN_RESULT_BYTES_MAX
        {
            let room = TURN_RESULT_BYTES_MAX - turn.last_agent_text.len();
            turn.last_agent_text.push_str(&truncate_utf8(sanitized, room));
        }
    }
}

// ---- Live streaming redaction boundary helpers (single source of sanitized text for ChatLog & ActiveTurn)

fn push_stream_chunk(cx: &mut Cx<'_>, ch: &mut Channel, at: Wall, is_thought: bool, raw_chunk: &str) {
    if raw_chunk.is_empty() {
        return;
    }
    // Switching between agent text and thought flushes the previous logical stream first.
    let wrong_live_kind = cx.model[Acp].stream_buffers.get(&ch.child).is_some_and(|b| b.is_thought != is_thought);
    let wrong_kept_kind = ch.stream_suppress.is_some_and(|m| m.is_thought != is_thought);
    if wrong_live_kind || wrong_kept_kind {
        flush_stream(cx, ch, at);
    }

    let mut redactor = cx.model[Acp].stream_buffers.remove(&ch.child).unwrap_or_else(|| match ch.stream_suppress {
        Some(marker) if marker.is_thought == is_thought => StreamRedactor::from_suppressed(marker),
        _ => StreamRedactor::new(is_thought),
    });
    let (sanitized, marker) = redactor.push(raw_chunk);
    ch.stream_suppress = marker;
    if !redactor.raw_context.is_empty() || !redactor.raw_pending.is_empty() || redactor.suppress_until_boundary {
        cx.model[Acp].stream_buffers.insert(ch.child, redactor);
    }

    if !sanitized.is_empty() {
        ch.chat.push_sanitized_chunk(at, is_thought, &sanitized);
        if !is_thought {
            ch.append_sanitized_turn_text(&sanitized);
        }
    }
}

fn flush_stream(cx: &mut Cx<'_>, ch: &mut Channel, at: Wall) {
    if let Some(mut redactor) = cx.model[Acp].stream_buffers.remove(&ch.child) {
        let is_thought = redactor.is_thought;
        let tail = redactor.flush();
        if !tail.is_empty() {
            ch.chat.push_sanitized_chunk(at, is_thought, &tail);
            if !is_thought {
                ch.append_sanitized_turn_text(&tail);
            }
        }
    }
    ch.stream_suppress = None;
    ch.chat.finish_streaming();
}

// ---- Live one-shot disk verification clearance helpers (NEVER persisted)

fn set_verified_dispatch(cx: &mut Cx<'_>, child: ChildKey, req_id: RpcId, key: VerificationKey) {
    let mut map = cx.model[Acp].verified_dispatch.remove(&child).unwrap_or_default();
    map.insert(req_id, key);
    cx.model[Acp].verified_dispatch.insert(child, map);
}

fn take_verified_dispatch(cx: &mut Cx<'_>, child: ChildKey, req_id: &RpcId, expected: &VerificationKey) -> bool {
    let Some(mut map) = cx.model[Acp].verified_dispatch.remove(&child) else {
        return false;
    };
    let ok = map.remove(req_id).is_some_and(|got| got.matches_inputs(expected));
    if !map.is_empty() {
        cx.model[Acp].verified_dispatch.insert(child, map);
    }
    ok
}

fn clear_verified_dispatch(cx: &mut Cx<'_>, child: ChildKey) {
    cx.model[Acp].verified_dispatch.remove(&child);
}

fn clear_verified_dispatch_for(cx: &mut Cx<'_>, child: ChildKey, req_id: &RpcId) {
    let Some(mut map) = cx.model[Acp].verified_dispatch.remove(&child) else {
        return;
    };
    map.remove(req_id);
    if !map.is_empty() {
        cx.model[Acp].verified_dispatch.insert(child, map);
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

/// Store the hello with the launch. The first holder record will drain it, including after a crash.
pub(crate) fn open_native(cx: &mut Cx<'_>, child: ChildKey, agent: AgentId, policy: PermissionPolicy, native: NativeRun, params: Value) -> Result<(), Refusal> {
    open(cx, child, agent, WireMode::BareJsonl, policy)?;
    let now = cx.now().wall;
    let ch = cx.model[Acp].channels.change(&child).expect("just opened");
    ch.native = Some(native);
    let request_id = ch.request("initialize", &params, now).map_err(|_| Refusal::new(ErrorCode::QueueFull, "No room for the app-server hello."))?;
    ch.handshake = HandshakeState::Initializing { request_id };
    Ok(())
}

/// Updates the permission policy for an open channel, invalidating ephemeral dispatch clearance
/// and pulling back any unoffered positive approval frames for fresh re-verification under the new policy.
pub fn set_policy(cx: &mut Cx<'_>, child: ChildKey, policy: PermissionPolicy) -> Result<(), Refusal> {
    let mut ch = open_channel(cx.model, child)?;
    ch.policy = policy;
    let now = cx.now().wall;
    if let Some(&told) = cx.model[Acp].stdin_told.get(&child) {
        let floor = told.max(ch.stdin_accepted);
        pull_back_unoffered_positive_frames(&mut ch, floor, now);
    }
    cx.model[Acp].channels.insert(child, ch);
    clear_verified_dispatch(cx, child);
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
    send_client_request(cx, child, ClientRequestKind::SessionNew { cwd: cwd.to_owned() }, Value::Object(obj))
}

/// Sends `session/resume` for an existing ACP `session_id`.
pub fn send_session_resume(cx: &mut Cx<'_>, child: ChildKey, session_id: &str, cwd: &str) -> Result<u64, Refusal> {
    send_client_request(cx, child, ClientRequestKind::SessionResume { session_id: session_id.to_owned(), cwd: cwd.to_owned() }, json!({ "sessionId": session_id, "cwd": cwd, "mcpServers": [] }))
}

/// Sends `session/fork` from an existing ACP `session_id`.
pub fn send_session_fork(cx: &mut Cx<'_>, child: ChildKey, session_id: &str, cwd: &str) -> Result<u64, Refusal> {
    send_client_request(cx, child, ClientRequestKind::SessionFork { cwd: cwd.to_owned() }, json!({ "sessionId": session_id, "cwd": cwd, "mcpServers": [] }))
}

/// Resume and fork mount exactly the same native servers as session/new.
pub fn continue_session(cx: &mut Cx<'_>, child: ChildKey, session_id: &str, cwd: &str, fork: bool, servers: Value) -> Result<u64, Refusal> {
    let kind = if fork { ClientRequestKind::SessionFork { cwd: cwd.into() } } else { ClientRequestKind::SessionResume { session_id: session_id.into(), cwd: cwd.into() } };
    send_client_request(cx, child, kind, json!({ "sessionId": session_id, "cwd": cwd, "mcpServers": servers }))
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
    let sid = channel(cx.model, child).and_then(|ch| ch.session_id.as_ref());
    let params = json!({"sessionId":sid,"prompt":[{"type":"text","text":prompt}]});
    send_native_prompt(cx, child, prompt, guard, "session/prompt", params)
}

pub(crate) fn send_native_prompt(cx: &mut Cx<'_>, child: ChildKey, prompt: &str, guard: SendGuard, method: &str, params: Value) -> Result<u64, Refusal> {
    let mut ch = open_channel(cx.model, child)?;
    ch.session_id.as_ref().ok_or_else(|| Refusal::new(ErrorCode::NotNow, "No ACP session is bound yet."))?;
    if ch.turn.is_some() {
        return Err(Refusal::new(ErrorCode::Busy, "A turn is already running on this ACP channel."));
    }
    check_send_guard(&ch, &guard)?;
    if ch.client_requests.len() >= ACP_PENDING_REQUESTS_MAX {
        return Err(Refusal::new(ErrorCode::QueueFull, "Too many in-flight requests on this ACP channel."));
    }

    let now = cx.now().wall;
    flush_stream(cx, &mut ch, now);
    let turn_seq = ch.alloc_turn_seq();
    let req_id = ch.alloc_client_id();
    let wire = ch.wire;
    let agent = ch.agent;

    let frame = wire::encode_request(wire, req_id, method, &params);
    let has_guard = guard.expected_session.is_some() || guard.expected_mode.is_some() || guard.expected_model.is_some();
    let frame_guard = has_guard.then_some(FrameGuard::Prompt { request_id: req_id, turn: turn_seq, guard });
    if ch.enqueue_bytes(frame, frame_guard).is_err() {
        return Err(Refusal::new(ErrorCode::QueueFull, "The ACP child's write queue is full."));
    }

    if let Some(agy) = &mut ch.antigravity {
        agy.last_answer = None;
    }
    ch.last_turn_user_refused = false;
    ch.turn = Some(ActiveTurn {
        seq: turn_seq,
        request_id: req_id,
        started_at: now,
        remote_id: None,
        remote_started: false,
        interrupt_request: None,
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

/// A native interrupt can withdraw an unsent prompt or close a broken channel synchronously.
/// Commit that change first: `end_of` only sees waiters registered by earlier units.
pub(crate) fn cancel_native(cx: &mut Cx<'_>, child: ChildKey, turn: u64) -> Result<(), Refusal> {
    if cx.model[Acp].settled_interrupts.len() >= ACP_PENDING_REQUESTS_MAX {
        return Err(Refusal::new(ErrorCode::QueueFull, "Too many interrupts are waiting to be reported."));
    }
    cancel_turn(cx, child)?;
    let ch = channel(cx.model, child).expect("cancel keeps the channel record");
    if ch.turn.is_none() {
        let result = if ch.is_open() { Ok(()) } else { Err(Refusal::new(ErrorCode::Interrupted, "The app-server stopped.")) };
        cx.model[Acp].settled_interrupts.insert((child, turn), result);
    }
    Ok(())
}

/// Sends `session/cancel`, transitions all open server requests to durable cancellation (`ReplyDue`),
/// and ALWAYS arms the 10 s cancel grace timeout (even if the outbox is full).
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
    let home = launch::users_have(cx.model, "HOME").map(str::to_owned);
    let mut fx = SideEffects::default();

    if let Err(fatal) = cancel_all_open_server_requests(cx, &mut ch, now.wall, DecisionSource::TurnEnded, "turn cancelled", home.as_deref(), &mut fx) {
        flush_side_effects(cx, fx);
        end_channel_with(cx, ch, Some(fatal));
        launch::end(cx, child);
        return Ok(());
    }

    if !ch.interrupt(cx.model, now.wall)
        && let Some(turn) = ch.turn.as_mut()
    {
        turn.cancel_frame_pending = true;
    }

    drain_due_replies(cx, &mut ch, now.wall, home.as_deref(), &mut fx);
    cx.model[Acp].channels.insert(child, ch);
    cx.model[Acp].cancel_deadlines.insert(child, now.mono.after(ACP_CANCEL_GRACE));
    flush_side_effects(cx, fx);
    flush_outbox(cx, child);
    Ok(())
}

/// Explicitly approves an open ACP permission by `AskId`, rechecking child, session, turn, `action_rev`,
/// `allow_once` option, and displayed action fingerprint, and requiring fresh disk verification before byte 0.
/// Does NOT record `DecisionVerdict::ApprovedOnce` before holder acceptance.
pub fn approve_permission(cx: &mut Cx<'_>, ask: AskId) -> Result<(), Refusal> {
    let Some((child, req_id)) = find_pending_by_ask(cx.model, ask) else {
        return Err(Refusal::new(ErrorCode::AlreadyAnswered, "This permission was already answered or is no longer open."));
    };
    let mut ch = open_channel(cx.model, child)?;
    let Some(req) = ch.server_requests.get(&req_id) else {
        return Err(Refusal::new(ErrorCode::AlreadyAnswered, "This permission was already answered or is no longer open."));
    };
    if !matches!(req.phase, ServerRequestPhase::Asking { kind: AskingKind::Permission { .. }, .. }) {
        return Err(Refusal::new(ErrorCode::BadArguments, "That request is not a permission."));
    }
    let now = cx.now().wall;
    let home = launch::users_have(cx.model, "HOME").map(str::to_owned);
    let mut fx = SideEffects::default();
    let outcome = drive_server_request(cx, &mut ch, &req_id, ServerRequestEvent::UserApprove, now, home.as_deref(), &mut fx);
    drain_due_replies(cx, &mut ch, now, home.as_deref(), &mut fx);
    cx.model[Acp].channels.insert(child, ch);
    flush_side_effects(cx, fx);
    flush_outbox(cx, child);
    match outcome {
        Ok(DriveResult::Ok) => Ok(()),
        Ok(DriveResult::Refuse(err)) => Err(err),
        Err(fatal) => {
            if let Some(ch) = cx.model[Acp].channels.get(&child).cloned()
                && ch.is_open()
            {
                end_channel_with(cx, ch, Some(fatal));
                launch::end(cx, child);
            }
            Err(Refusal::new(ErrorCode::Gone, "The ACP channel closed due to an invalidated partial response."))
        }
    }
}

/// Refuses an open ACP permission by `AskId`. Records user refusal IMMEDIATELY so sibling approvals
/// never erase it and `can_auto_continue` stays false even if the outbox is temporarily full.
pub fn decline_permission(cx: &mut Cx<'_>, ask: AskId) -> Result<(), Refusal> {
    let Some((child, req_id)) = find_pending_by_ask(cx.model, ask) else {
        return Err(Refusal::new(ErrorCode::AlreadyAnswered, "This permission was already answered or is no longer open."));
    };
    let mut ch = open_channel(cx.model, child)?;
    let Some(req) = ch.server_requests.get(&req_id) else {
        return Err(Refusal::new(ErrorCode::AlreadyAnswered, "This permission was already answered or is no longer open."));
    };
    if !matches!(req.phase, ServerRequestPhase::Asking { kind: AskingKind::Permission { .. }, .. }) {
        return Err(Refusal::new(ErrorCode::BadArguments, "That request is not a permission."));
    }
    let now = cx.now().wall;
    let home = launch::users_have(cx.model, "HOME").map(str::to_owned);
    let mut fx = SideEffects::default();
    let _ = drive_server_request(cx, &mut ch, &req_id, ServerRequestEvent::UserDecline, now, home.as_deref(), &mut fx);
    drain_due_replies(cx, &mut ch, now, home.as_deref(), &mut fx);
    cx.model[Acp].channels.insert(child, ch);
    flush_side_effects(cx, fx);
    flush_outbox(cx, child);
    Ok(())
}

/// Answers an open ACP elicitation with a typed `Accept`, `Decline`, or `Cancel`.
pub fn answer_elicitation(cx: &mut Cx<'_>, ask: AskId, answer: ElicitationAnswer) -> Result<(), Refusal> {
    let Some((child, req_id)) = find_pending_by_ask(cx.model, ask) else {
        return Err(Refusal::new(ErrorCode::AlreadyAnswered, "This elicitation was already answered or is no longer open."));
    };
    let mut ch = open_channel(cx.model, child)?;
    let Some(req) = ch.server_requests.get(&req_id) else {
        return Err(Refusal::new(ErrorCode::AlreadyAnswered, "This elicitation was already answered or is no longer open."));
    };
    if !matches!(req.phase, ServerRequestPhase::Asking { kind: AskingKind::Elicitation { .. }, .. }) {
        return Err(Refusal::new(ErrorCode::BadArguments, "That request is not an elicitation."));
    }
    let now = cx.now().wall;
    let home = launch::users_have(cx.model, "HOME").map(str::to_owned);
    let mut fx = SideEffects::default();
    let _ = drive_server_request(cx, &mut ch, &req_id, ServerRequestEvent::UserAnswerElicitation { answer }, now, home.as_deref(), &mut fx);
    drain_due_replies(cx, &mut ch, now, home.as_deref(), &mut fx);
    cx.model[Acp].channels.insert(child, ch);
    flush_side_effects(cx, fx);
    flush_outbox(cx, child);
    Ok(())
}

/// Handles `ask.answer` routed from `activity::AskAnswer` via `AskHandler`.
pub(super) fn answer_ask(cx: &mut Cx<'_>, ask: AskId, chosen: Vec<u32>, text: Option<Text>) -> Option<Result<(), Refusal>> {
    let (child, req_id) = find_pending_by_ask(cx.model, ask)?;
    let pending = cx.model[Acp].channels.get(&child)?.server_requests.get(&req_id)?.clone();
    let ServerRequestPhase::Asking { kind, .. } = pending.phase else {
        return None;
    };
    match kind {
        AskingKind::Permission { binding } => {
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
        AskingKind::Question { options, .. } => {
            let text_clean = text.as_ref().map(|t| t.as_str().trim()).filter(|s| !s.is_empty());
            if chosen.len() > 1 {
                return Some(Err(Refusal::new(ErrorCode::BadArguments, "Choose only one option.")));
            }
            let choice = if let Some(&idx) = chosen.first() {
                let Some(pair) = options.get(idx as usize) else {
                    return Some(Err(Refusal::new(ErrorCode::BadArguments, "That isn't the place of one of the options.")));
                };
                Some(pair.clone())
            } else if let Some(typed) = text_clean {
                if let Some(pair) = options.iter().find(|(_, l)| l.eq_ignore_ascii_case(typed)) {
                    Some(pair.clone())
                } else {
                    return Some(Err(Refusal::new(ErrorCode::BadArguments, "That answer does not match any safe option for this question.")));
                }
            } else {
                None
            };
            let mut ch = match open_channel(cx.model, child) {
                Ok(ch) => ch,
                Err(err) => return Some(Err(err)),
            };
            let now = cx.now().wall;
            let home = launch::users_have(cx.model, "HOME").map(str::to_owned);
            let mut fx = SideEffects::default();
            let outcome = drive_server_request(cx, &mut ch, &req_id, ServerRequestEvent::UserAnswerQuestion { choice }, now, home.as_deref(), &mut fx);
            drain_due_replies(cx, &mut ch, now, home.as_deref(), &mut fx);
            cx.model[Acp].channels.insert(child, ch);
            flush_side_effects(cx, fx);
            flush_outbox(cx, child);
            match outcome {
                Ok(DriveResult::Ok) => Some(Ok(())),
                Ok(DriveResult::Refuse(err)) => Some(Err(err)),
                Err(fatal) => {
                    if let Some(ch) = cx.model[Acp].channels.get(&child).cloned()
                        && ch.is_open()
                    {
                        end_channel_with(cx, ch, Some(fatal));
                        launch::end(cx, child);
                    }
                    Some(Err(Refusal::new(ErrorCode::Gone, "The ACP channel closed.")))
                }
            }
        }
        AskingKind::Elicitation { message, fields, current_field, mut collected } => {
            let text_clean = text.as_ref().map(|t| t.as_str().trim()).filter(|s| !s.is_empty());
            if chosen.is_empty() && text_clean.is_none() {
                return Some(answer_elicitation(cx, ask, ElicitationAnswer::Cancel));
            }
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
                        let mut ch = match open_channel(cx.model, child) {
                            Ok(ch) => ch,
                            Err(err) => return Some(Err(err)),
                        };
                        let agent = ch.agent;
                        let new_ask = cx.new_id();
                        let now = cx.now().wall;
                        if let Some(req) = ch.server_requests.get_mut(&req_id) {
                            req.at = now;
                            req.phase = ServerRequestPhase::Asking { ask: new_ask, kind: AskingKind::Elicitation { message, fields, current_field: next_field, collected } };
                        }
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

/// An adapter could not confirm this session. No more input may reach it.
pub fn fail(cx: &mut Cx<'_>, child: ChildKey, error: ChannelError) {
    if let Ok(ch) = open_channel(cx.model, child) {
        end_channel_with(cx, ch, Some(error));
        launch::end(cx, child);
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
    let home = launch::users_have(cx.model, "HOME").map(str::to_owned);
    let now = cx.now();
    let open_children: Vec<ChildKey> = cx.model[Acp].channels.iter().filter(|(_, ch)| ch.is_open()).map(|(child, _)| *child).collect();

    for child in open_children {
        let Some(mut ch) = cx.model[Acp].channels.get(&child).cloned() else { continue };
        let mut mutated = false;
        let mut fx = SideEffects::default();

        // 1. Restore cancel grace timer using persisted wall clock time.
        if let Some(turn) = ch.turn.as_ref().filter(|t| t.cancelling) {
            let remaining = match turn.cancel_at_wall {
                Some(started) => {
                    let elapsed_ms = now.wall.ms().saturating_sub(started.ms()).max(0) as u64;
                    ACP_CANCEL_GRACE.saturating_sub(Duration::from_millis(elapsed_ms))
                }
                None => ACP_CANCEL_GRACE,
            };
            cx.model[Acp].cancel_deadlines.insert(child, now.mono.after(remaining));
        }

        // 2. Keep persisted outbox frames and byte offsets intact until the holder reattaches and reports
        //    its true `record.input.accepted` offset in `on_stdio_record`. Pausing stdin prevents any flush
        //    or offset shift before reconciliation, so already-accepted approvals are never resent and
        //    subsequent frame offsets stay exact.
        if !ch.outbox.is_empty() {
            cx.model[Acp].paused_input.insert(child, ());
        }

        // 3. Recover every open server request; legacy unverified bindings (`action_rev == 0`) are NEVER grandfathered!
        let req_ids: Vec<RpcId> = ch.server_requests.keys().cloned().collect();
        for rid in req_ids {
            let Some(req) = ch.server_requests.get(&rid).cloned() else { continue };
            if matches!(req.phase, ServerRequestPhase::AwaitingAcceptance { .. }) {
                continue;
            }
            let ev_legacy = req.tool_call_id.as_ref().is_some_and(|tc| ch.tool_calls.get(&(req.session_id.clone(), tc.clone())).is_some_and(|e| e.action_rev == 0));

            if req.is_legacy_unverified() || ev_legacy {
                mutated = true;
                if let Some(tc_id) = &req.tool_call_id
                    && let Some(ev) = ch.tool_calls.get_mut(&(req.session_id.clone(), tc_id.clone()))
                    && ev.action_rev == 0
                {
                    ev.action_rev = 1;
                }
                let _ = drive_server_request(cx, &mut ch, &rid, ServerRequestEvent::RecoverLegacy { force_ask: true }, now.wall, home.as_deref(), &mut fx);
                continue;
            }

            match req.phase {
                ServerRequestPhase::Checking { .. } => {
                    mutated = true;
                    let _ = drive_server_request(cx, &mut ch, &rid, ServerRequestEvent::RecoverChecking, now.wall, home.as_deref(), &mut fx);
                }
                ServerRequestPhase::Asking { ask, kind } => {
                    let waits_for = match kind {
                        AskingKind::Permission { .. } => WaitsFor::Permission,
                        AskingKind::Question { .. } | AskingKind::Elicitation { .. } => WaitsFor::Question,
                    };
                    fx.asked(ch.agent, NeedsUser { ask, waits_for: Some(waits_for) });
                }
                ServerRequestPhase::ReplyDue { .. } => {
                    mutated = true;
                }
                ServerRequestPhase::AwaitingAcceptance { .. } => {}
            }
        }

        // 4. Normalize any remaining legacy `action_rev == 0` tool evidence (loaded without an open request)
        //    so subsequent ID-only permission requests never enter an endless revision-0 disk-check loop.
        for ev in ch.tool_calls.values_mut() {
            if ev.action_rev == 0 {
                ev.action_rev = 1;
                mutated = true;
            }
        }

        if drain_due_replies(cx, &mut ch, now.wall, home.as_deref(), &mut fx) {
            mutated = true;
        }
        if mutated {
            cx.model[Acp].channels.insert(child, ch);
        }
        flush_side_effects(cx, fx);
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
    let settled: Vec<_> = cx.model[Acp].settled_interrupts.iter().map(|(key, _)| *key).collect();
    for (child, turn) in settled {
        let result = cx.model[Acp].settled_interrupts.remove(&(child, turn)).expect("just listed");
        cx.end_of(&NativeOp::Interrupt.key(child, turn), &result);
    }
    let now = cx.now();
    let timed_out: Vec<ChildKey> = cx.model[Acp].cancel_deadlines.iter().filter(|(_, at)| **at <= now.mono).map(|(child, _)| *child).collect();
    for child in timed_out {
        cx.model[Acp].cancel_deadlines.remove(&child);
        let Some(ch) = cx.model[Acp].channels.get(&child).cloned() else { continue };
        if ch.is_open() && ch.turn.as_ref().is_some_and(|t| t.cancelling) {
            end_channel_with(cx, ch, Some(ChannelError::CancelTimeout));
            launch::end(cx, child);
        }
    }

    let retry_checks: Vec<ChildKey> = cx.model[Acp].path_check_retry.iter().filter(|(_, at)| **at <= now.mono).map(|(child, _)| *child).collect();
    let home = launch::users_have(cx.model, "HOME").map(str::to_owned);
    for child in retry_checks {
        cx.model[Acp].path_check_retry.remove(&child);
        let Some(mut ch) = cx.model[Acp].channels.get(&child).cloned() else { continue };
        if !ch.is_open() {
            continue;
        }
        let mut fx = SideEffects::default();
        let rids: Vec<RpcId> = ch.server_requests.iter().filter(|(_, r)| matches!(r.phase, ServerRequestPhase::Checking { .. })).map(|(id, _)| id.clone()).collect();
        for rid in rids {
            let _ = drive_server_request(cx, &mut ch, &rid, ServerRequestEvent::RecoverChecking, now.wall, home.as_deref(), &mut fx);
        }
        drain_due_replies(cx, &mut ch, now.wall, home.as_deref(), &mut fx);
        cx.model[Acp].channels.insert(child, ch);
        flush_side_effects(cx, fx);
        flush_outbox(cx, child);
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

    let now = cx.now().wall;
    let home = launch::users_have(cx.model, "HOME").map(str::to_owned);
    drain_due_replies(cx, &mut ch, now, home.as_deref(), &mut side_effects);

    let final_confirm = ch.confirmed_stdout_offset();
    cx.model[Acp].channels.insert(child, ch);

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
    let now = cx.now().wall;
    let home = launch::users_have(cx.model, "HOME").map(str::to_owned);
    let mut fx = SideEffects::default();

    // 1. Advance durable `stdin_accepted` and complete fully accepted server replies (recording ApprovedOnce ONLY now!).
    if ch.antigravity.is_some() {
        for frame in ch.outbox.iter().take_while(|f| f.end() <= record.input.accepted) {
            if let Some(FrameGuard::Prompt { turn, .. }) = frame.guard {
                cx.end_of(&super::Antigravity::receipt(child, turn, false), &Ok(()));
            }
        }
    }
    let completed = ch.drop_accepted_outbox(record.input.accepted);
    for rid in completed {
        if let Some(req) = ch.server_requests.remove(&rid)
            && let ServerRequestPhase::AwaitingAcceptance { reply, .. } = req.phase
            && !reply.decision_recorded()
        {
            ch.record_decision(reply.to_decision_record(rid, req.session_id, req.turn, req.tool_call_id, now));
        }
    }

    // 2. Check if any partially-confirmed (`prefix_confirmed`) positive frame was invalidated -> MUST fail channel closed!
    if let Err(fatal) = check_confirmed_prefix_invalidation(&ch, home.as_deref()) {
        end_channel_with(cx, ch, Some(fatal));
        launch::end(cx, child);
        return;
    }

    // 3. Reconcile live `stdin_told` against holder's actual accepted offset on resume/reconnect!
    let was_paused = cx.model[Acp].paused_input.remove(&child).is_some();
    let was_untracked = cx.model[Acp].stdin_told.get(&child).is_none();
    if was_paused || was_untracked {
        clear_verified_dispatch(cx, child);
        cx.model[Acp].stdin_told.insert(child, ch.stdin_accepted);
        // Pull back ALL unaccepted positive frames so approvals, questions, and prompts MUST revalidate
        // (and positive approvals MUST re-run disk verification) before offering byte 0 again!
        pull_back_unaccepted_positive_frames(&mut ch, now);
        let accepted = ch.stdin_accepted;
        revalidate_unaccepted_prompts(&mut ch, accepted, now, &mut fx);
    } else if let Some(&told) = cx.model[Acp].stdin_told.get(&child)
        && told < ch.stdin_accepted
    {
        cx.model[Acp].stdin_told.insert(child, ch.stdin_accepted);
    }

    if let Process::Ended { out_end, .. } = record.process {
        ch.stdout_end = Some(out_end);
        let confirm = ch.confirmed_stdout_offset();
        let tail_len = cx.model[Acp].stdout_partials.get(&child).map_or(0, RawBytes::len) as u64;
        let received_all = confirm.saturating_add(tail_len) >= out_end;
        cx.model[Acp].channels.insert(child, ch);
        flush_side_effects(cx, fx);
        terminal::confirm_stdio(cx, child, confirm);
        if received_all {
            finish_at_eof(cx, child);
        }
        return;
    }

    if ch.stdin_closed && record.input.state == InputState::Closed {
        terminal::confirm_stdio(cx, child, ch.confirmed_stdout_offset());
        cx.model[Acp].channels.insert(child, ch);
        flush_side_effects(cx, fx);
        return;
    }
    if record.input.state == InputState::Broken {
        flush_side_effects(cx, fx);
        end_channel_with(cx, ch, Some(ChannelError::ProcessEnded { detail: "child stdin closed".into() }));
        return;
    }

    // 4. Drain any `ReplyDue` requests now that holder confirmed accepted bytes (freeing outbox room) or resumed!
    drain_due_replies(cx, &mut ch, now, home.as_deref(), &mut fx);

    // After reattachment there may be no more output. Restore the terminal's drain cursor too, or it never reports exit.
    let confirm = ch.confirmed_stdout_offset();
    let agent = ch.agent;
    let in_turn = ch.turn.is_some();
    cx.model[Acp].channels.insert(child, ch);
    flush_side_effects(cx, fx);
    if cx.model[Acp].channels.get(&child).is_some_and(|ch| ch.is_open() && (!ch.native() || ch.session_id.is_some())) && matches!(activity::does(cx.model, agent), Some((ActivityState::Unknown(_), _)))
    {
        let _ = activity::saw(cx, agent, child, Seen { began: None, conversation: None, facts: vec![Fact::Now(NowFact { turn: in_turn, running: vec![], dialogs: vec![] })] });
    }
    terminal::confirm_stdio(cx, child, confirm);
    flush_outbox(cx, child);
}

pub(super) fn on_refused(cx: &mut Cx<'_>, child: ChildKey, code: Code) {
    if !matches!(code, Code::InputFull | Code::Gap) {
        return;
    }
    if cx.model[Acp].channels.get(&child).is_some_and(Channel::is_open) {
        // Pause ONLY this non-reading child; clear live transport cursor and ephemeral disk clearance.
        cx.model[Acp].paused_input.insert(child, ());
        cx.model[Acp].stdin_told.remove(&child);
        clear_verified_dispatch(cx, child);
    }
}

pub(super) fn on_holder_gone(cx: &mut Cx<'_>) {
    // Only unspilled live tails and live transport/verification state are dropped; spilled `Far` chunks stay intact!
    cx.model[Acp].stdout_partials.remove_each(|_, _| true);
    cx.model[Acp].stderr_partials.remove_each(|_, _| true);
    cx.model[Acp].stdin_told.remove_each(|_, _| true);
    cx.model[Acp].paused_input.remove_each(|_, _| true);
    cx.model[Acp].verified_dispatch.remove_each(|_, _| true);
    let with_outbox: Vec<ChildKey> = cx.model[Acp].channels.iter().filter(|(_, ch)| ch.is_open() && !ch.outbox.is_empty()).map(|(child, _)| *child).collect();
    for child in with_outbox {
        cx.model[Acp].paused_input.insert(child, ());
    }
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
        cx.model[Acp].stream_buffers.remove(&child);
        cx.model[Acp].verified_dispatch.remove(&child);
        cx.model[Acp].cancel_deadlines.remove(&child);
        cx.model[Acp].path_check_retry.remove(&child);
        cx.model[Acp].paused_input.remove(&child);
        cx.model[Acp].stdin_told.remove(&child);
    }
}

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
        if let Ok(Some(msg)) = framing::decode_line(ch.wire, &full)
            && let Err(err) = apply_incoming(cx, &mut ch, msg, &mut side_effects)
        {
            final_error = Some(err);
        }
    }

    let confirm_end = ch.stdout_end.unwrap_or_else(|| ch.confirmed_stdout_offset()).max(ch.stdout_offset);
    ch.stdout_offset = confirm_end;
    let _ = terminal::stdio_confirm(cx, child, confirm_end);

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
            if files.is_secret(&place) || files.class(&place) == SignIn::Is || permissions::is_credential_path_str(&place_str) {
                return Ok(CheckedPathsOutcome { credential_hit: Some(raw_path.clone()), all_within_work_dir: false });
            }
            match files.at(&place, Last::Followed) {
                Ok(found) => {
                    let real_str = String::from(found.real.clone());
                    let is_cred = files.is_secret(&found.real)
                        || files.class(&found.real) == SignIn::Is
                        || found.is.as_ref().is_some_and(|thing| thing.sign_in == SignIn::Is)
                        || permissions::is_credential_path_str(&real_str);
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
                        if let Some(resolved_target) = permissions::resolve_decoded_path(&target_str, base_folder.as_deref(), None)
                            && (permissions::is_credential_path_str(&resolved_target) || Place::new(&resolved_target).ok().is_some_and(|p| files.is_secret(&p) || files.class(&p) == SignIn::Is))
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
                    return Ok(CheckedPathsOutcome { credential_hit: Some(format!("unreadable path: {raw_path}")), all_within_work_dir: false });
                }
            }
        }
        Ok(CheckedPathsOutcome { credential_hit: None, all_within_work_dir })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CheckedPermissionPaths {
    check_key: VerificationKey,
}

impl Step for CheckedPermissionPaths {
    type Came = CheckedPathsOutcome;
    type Reply = Done;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<CheckedPathsOutcome, Refusal>) -> Outcome<Done> {
        let child = self.check_key.child;
        let req_id = self.check_key.request_id.clone();
        let Some(mut ch) = cx.model[Acp].channels.get(&child).cloned() else { return Ok(Done {}.into()) };
        if !ch.is_open() {
            return Ok(Done {}.into());
        }
        let outcome = match came {
            Ok(o) => o,
            Err(_) => CheckedPathsOutcome { credential_hit: Some("path verification failed".into()), all_within_work_dir: false },
        };
        let now = cx.now().wall;
        let home = launch::users_have(cx.model, "HOME").map(str::to_owned);
        let mut fx = SideEffects::default();

        if let Err(fatal) = drive_server_request(cx, &mut ch, &req_id, ServerRequestEvent::DiskCheckDone { check_key: self.check_key, outcome }, now, home.as_deref(), &mut fx) {
            flush_side_effects(cx, fx);
            end_channel_with(cx, ch, Some(fatal));
            launch::end(cx, child);
            return Ok(Done {}.into());
        }

        drain_due_replies(cx, &mut ch, now, home.as_deref(), &mut fx);
        cx.model[Acp].channels.insert(child, ch);
        flush_side_effects(cx, fx);
        flush_outbox(cx, child);
        Ok(Done {}.into())
    }
}

impl Unasked for CheckedPermissionPaths {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.model[Acp].channels.get(&self.check_key.child).is_some_and(|ch| {
            ch.is_open()
                && matches!(
                    ch.server_requests.get(&self.check_key.request_id),
                    Some(PendingServerRequest { phase: ServerRequestPhase::Checking { check_key, .. }, .. }) if *check_key == self.check_key
                )
        })
    }
}

fn schedule_path_check(cx: &mut Cx<'_>, check_key: VerificationKey, paths: Vec<String>) {
    let child = check_key.child;
    let work_dir = check_key.policy_key.work_dir.clone();
    if cx.begin(on::work(CheckPermissionPaths { paths, work_dir }), CheckedPermissionPaths { check_key }).is_err() {
        let retry_at = cx.now().mono.after(PATH_CHECK_RETRY_DELAY);
        cx.model[Acp].path_check_retry.insert(child, retry_at);
    }
}

// ---- ONE unified 5-phase server-request transition machine ----

enum ServerRequestEvent<'a> {
    Evaluate {
        force_ask: bool,
    },
    /// Re-evaluates a legacy unverified persisted request during `Acp::start` before `activity` has registered prior asks.
    RecoverLegacy {
        force_ask: bool,
    },
    RecoverChecking,
    EvidenceMutated,
    DiskCheckDone {
        check_key: VerificationKey,
        outcome: CheckedPathsOutcome,
    },
    UserApprove,
    UserDecline,
    UserAnswerQuestion {
        choice: Option<(String, String)>,
    },
    UserAnswerElicitation {
        answer: ElicitationAnswer,
    },
    Cancel {
        source: DecisionSource,
        detail: &'a str,
    },
}

enum DriveResult {
    Ok,
    Refuse(Refusal),
}

fn build_verification_key(ch: &Channel, req_id: &RpcId, turn: u64, ev: &ToolEvidence, home: Option<&str>, generation: u64) -> VerificationKey {
    VerificationKey {
        child: ch.child,
        session_id: ev.session_id.clone(),
        turn,
        request_id: req_id.clone(),
        tool_call_id: ev.tool_call_id.clone(),
        action_rev: ev.action_rev,
        policy_key: ResolutionPolicyKey::from_inputs(&ch.policy, ch.session_cwd.as_deref(), home),
        generation,
    }
}

/// ONE transition function driving `PendingServerRequest` across `Checking -> Asking -> ReplyDue -> AwaitingAcceptance -> Complete`.
/// Handles initial evaluation, evidence mutation, disk worker completion, user action, cancellation, and recovery.
fn drive_server_request(cx: &mut Cx<'_>, ch: &mut Channel, req_id: &RpcId, event: ServerRequestEvent<'_>, now: Wall, home: Option<&str>, fx: &mut SideEffects) -> Result<DriveResult, ChannelError> {
    let Some(req) = ch.server_requests.get(req_id).cloned() else {
        return Ok(DriveResult::Ok);
    };

    match event {
        ServerRequestEvent::Evaluate { force_ask } | ServerRequestEvent::RecoverLegacy { force_ask } => {
            if matches!(event, ServerRequestEvent::Evaluate { .. })
                && let ServerRequestPhase::Asking { ask, .. } = &req.phase
            {
                fx.answered(ch.agent, *ask);
            }
            if req.is_elicitation {
                return Ok(DriveResult::Ok);
            }
            let tc_id = req.tool_call_id.clone().unwrap_or_default();
            if let Some(ev_mut) = ch.tool_calls.get_mut(&(req.session_id.clone(), tc_id.clone()))
                && ev_mut.action_rev == 0
            {
                ev_mut.action_rev = 1;
            }
            let ev = ch.tool_calls.get(&(req.session_id.clone(), tc_id.clone())).cloned().unwrap_or_else(|| ToolEvidence::new(req.session_id.clone(), tc_id.clone(), 0));
            let active_turn = ch.turn.as_ref().filter(|t| !t.cancelling).map(|t| t.seq);

            // Outside active turn or wrong session -> negative ReplyDue immediately.
            if ch.session_id.as_deref() != Some(req.session_id.as_str()) || active_turn != Some(req.turn) || req.turn == 0 {
                let (verdict, source, option_id, detail) = if ch.turn.as_ref().is_some_and(|t| t.cancelling) {
                    (DecisionVerdict::Cancelled, DecisionSource::TurnEnded, None, "cancelled during turn cancellation".into())
                } else {
                    let reject_opt = if ev.is_question() { None } else { permissions::pick_reject_once(&req.options) };
                    let v = if reject_opt.is_some() { DecisionVerdict::Refused } else { DecisionVerdict::Cancelled };
                    (v, DecisionSource::Policy, reject_opt, "permission request outside active turn".into())
                };
                set_request_phase(ch, req_id, now, ServerRequestPhase::ReplyDue { reply: QueuedReply::RefuseOrCancelPermission { option_id, verdict, source, detail, decision_recorded: false } });
                return Ok(DriveResult::Ok);
            }

            // Harmless ACP question (`interaction_*` without action shape).
            if ev.is_question() {
                let safe_options = permissions::filter_question_options(&req.options);
                if safe_options.is_empty() {
                    set_request_phase(
                        ch,
                        req_id,
                        now,
                        ServerRequestPhase::ReplyDue {
                            reply: QueuedReply::RefuseOrCancelPermission {
                                option_id: None,
                                verdict: DecisionVerdict::Cancelled,
                                source: DecisionSource::Policy,
                                detail: "question offered no safe options".into(),
                                decision_recorded: false,
                            },
                        },
                    );
                    return Ok(DriveResult::Ok);
                }
                let ask = cx.new_id();
                let prompt = ev.title.as_deref().map(|t| clean_one_line(&secrets::hidden(t), 300)).unwrap_or_else(|| "Question from agent".into());
                let disambiguated = permissions::disambiguate_options(&safe_options);
                set_request_phase(
                    ch,
                    req_id,
                    now,
                    ServerRequestPhase::Asking { ask, kind: AskingKind::Question { prompt, options: disambiguated, action_rev: ev.action_rev, fingerprint: Some(ev.fingerprint()) } },
                );
                fx.asked(ch.agent, NeedsUser { ask, waits_for: Some(WaitsFor::Question) });
                return Ok(DriveResult::Ok);
            }

            // Action permission (including `interaction_` ids that carry action shape).
            let effective_policy = if force_ask { PermissionPolicy { mode: permissions::PermissionMode::Ask, ..ch.policy.clone() } } else { ch.policy.clone() };
            match permissions::evaluate_permission(ch.child, &req.session_id, req.turn, req_id, &ev, &req.options, &effective_policy, ch.session_cwd.as_deref(), home, None) {
                PolicyDecision::AutoRefuse { option_id, detail } => {
                    set_request_phase(
                        ch,
                        req_id,
                        now,
                        ServerRequestPhase::ReplyDue {
                            reply: QueuedReply::RefuseOrCancelPermission { option_id, verdict: DecisionVerdict::Refused, source: DecisionSource::Policy, detail, decision_recorded: false },
                        },
                    );
                }
                PolicyDecision::AutoAllow { binding, option_id, detail, resolved_paths } => {
                    if !resolved_paths.is_empty() {
                        let generation = ch.alloc_check_seq();
                        let check_key = build_verification_key(ch, req_id, req.turn, &ev, home, generation);
                        set_request_phase(ch, req_id, now, ServerRequestPhase::Checking { generation, purpose: CheckPurpose::InitialEvaluate { force_ask }, check_key: check_key.clone() });
                        fx.path_checks.push(PendingPathCheck { check_key, paths: resolved_paths });
                    } else {
                        set_request_phase(
                            ch,
                            req_id,
                            now,
                            ServerRequestPhase::ReplyDue { reply: QueuedReply::ApprovePermission { binding: *binding, option_id, source: DecisionSource::Policy, detail } },
                        );
                    }
                }
                PolicyDecision::AskUser { binding, resolved_paths } => {
                    if !resolved_paths.is_empty() {
                        let generation = ch.alloc_check_seq();
                        let check_key = build_verification_key(ch, req_id, req.turn, &ev, home, generation);
                        set_request_phase(ch, req_id, now, ServerRequestPhase::Checking { generation, purpose: CheckPurpose::InitialEvaluate { force_ask }, check_key: check_key.clone() });
                        fx.path_checks.push(PendingPathCheck { check_key, paths: resolved_paths });
                    } else {
                        let ask = cx.new_id();
                        set_request_phase(ch, req_id, now, ServerRequestPhase::Asking { ask, kind: AskingKind::Permission { binding: *binding } });
                        fx.asked(ch.agent, NeedsUser { ask, waits_for: Some(WaitsFor::Permission) });
                    }
                }
            }
            Ok(DriveResult::Ok)
        }

        ServerRequestEvent::RecoverChecking => {
            let ServerRequestPhase::Checking { purpose, .. } = req.phase else {
                return Ok(DriveResult::Ok);
            };
            let active_turn = ch.turn.as_ref().filter(|t| !t.cancelling).map(|t| t.seq);
            if ch.session_id.as_deref() != Some(req.session_id.as_str()) || active_turn != Some(req.turn) || req.turn == 0 {
                set_request_phase(
                    ch,
                    req_id,
                    now,
                    ServerRequestPhase::ReplyDue {
                        reply: QueuedReply::RefuseOrCancelPermission {
                            option_id: None,
                            verdict: DecisionVerdict::Cancelled,
                            source: DecisionSource::TurnEnded,
                            detail: "turn or session ended during recovery path check".into(),
                            decision_recorded: false,
                        },
                    },
                );
                return Ok(DriveResult::Ok);
            }
            let tc_id = req.tool_call_id.clone().unwrap_or_default();
            if let Some(ev_mut) = ch.tool_calls.get_mut(&(req.session_id.clone(), tc_id.clone()))
                && ev_mut.action_rev == 0
            {
                ev_mut.action_rev = 1;
            }
            let ev = ch.tool_calls.get(&(req.session_id.clone(), tc_id.clone())).cloned().unwrap_or_else(|| ToolEvidence::new(req.session_id.clone(), tc_id.clone(), 0));
            match permissions::inspect_evidence(&ev, &ch.policy, ch.session_cwd.as_deref(), home) {
                InspectionOutcome::Refused { reason } => {
                    let option_id = permissions::pick_reject_once(&req.options);
                    set_request_phase(
                        ch,
                        req_id,
                        now,
                        ServerRequestPhase::ReplyDue {
                            reply: QueuedReply::RefuseOrCancelPermission { option_id, verdict: DecisionVerdict::Refused, source: DecisionSource::Policy, detail: reason, decision_recorded: false },
                        },
                    );
                }
                InspectionOutcome::Complete { resolved_paths } => {
                    if resolved_paths.is_empty() {
                        match purpose {
                            CheckPurpose::InitialEvaluate { force_ask } => {
                                return drive_server_request(cx, ch, req_id, ServerRequestEvent::Evaluate { force_ask }, now, home, fx);
                            }
                            CheckPurpose::ApproveDispatch { binding, option_id, source, detail } => {
                                set_request_phase(ch, req_id, now, ServerRequestPhase::ReplyDue { reply: QueuedReply::ApprovePermission { binding: *binding, option_id, source, detail } });
                            }
                        }
                    } else {
                        let generation = ch.alloc_check_seq();
                        let check_key = build_verification_key(ch, req_id, req.turn, &ev, home, generation);
                        set_request_phase(ch, req_id, now, ServerRequestPhase::Checking { generation, purpose, check_key: check_key.clone() });
                        fx.path_checks.push(PendingPathCheck { check_key, paths: resolved_paths });
                    }
                }
            }
            Ok(DriveResult::Ok)
        }

        ServerRequestEvent::EvidenceMutated => {
            clear_verified_dispatch(cx, ch.child);
            match req.phase {
                ServerRequestPhase::Checking { purpose, .. } => {
                    let force_ask = match purpose {
                        CheckPurpose::InitialEvaluate { force_ask } => force_ask,
                        CheckPurpose::ApproveDispatch { .. } => true,
                    };
                    drive_server_request(cx, ch, req_id, ServerRequestEvent::Evaluate { force_ask }, now, home, fx)
                }
                ServerRequestPhase::Asking { .. } => drive_server_request(cx, ch, req_id, ServerRequestEvent::Evaluate { force_ask: true }, now, home, fx),
                ServerRequestPhase::ReplyDue { reply } => {
                    if reply.is_positive() {
                        drive_server_request(cx, ch, req_id, ServerRequestEvent::Evaluate { force_ask: true }, now, home, fx)
                    } else {
                        Ok(DriveResult::Ok)
                    }
                }
                ServerRequestPhase::AwaitingAcceptance { reply, frame_offset, .. } => {
                    if !reply.is_positive() {
                        return Ok(DriveResult::Ok);
                    }
                    if ch.outbox_frame_prefix_confirmed(req_id) || ch.stdin_accepted > frame_offset {
                        return Err(ChannelError::ProtocolViolation { detail: "invalidated partial positive frame after prefix acceptance".into() });
                    }
                    if cx.model[Acp].stdin_told.get(&ch.child).is_some_and(|&told| told <= frame_offset) {
                        ch.remove_unaccepted_server_frame(req_id);
                        drive_server_request(cx, ch, req_id, ServerRequestEvent::Evaluate { force_ask: true }, now, home, fx)
                    } else {
                        // Bytes were handed to `stdio_input` without confirmation yet: mark invalidated so `on_stdio_record`
                        // either drops it cleanly (if `accepted <= frame_offset`) or fails closed (if `prefix_confirmed`)!
                        if let Some(r) = ch.server_requests.get_mut(req_id)
                            && let ServerRequestPhase::AwaitingAcceptance { invalidated, .. } = &mut r.phase
                        {
                            *invalidated = true;
                        }
                        Ok(DriveResult::Ok)
                    }
                }
            }
        }

        ServerRequestEvent::DiskCheckDone { check_key, outcome } => {
            let ServerRequestPhase::Checking { purpose, check_key: expected_key, .. } = req.phase else {
                return Ok(DriveResult::Ok);
            };
            // Verification results are valid ONLY for exact `(child, session, active turn, RPC id, tool id, action_rev, policy/resolution inputs, worker generation)`!
            if check_key != expected_key {
                return Ok(DriveResult::Ok);
            }
            let active_turn = ch.turn.as_ref().filter(|t| !t.cancelling).map(|t| t.seq);
            if ch.session_id.as_deref() != Some(expected_key.session_id.as_str()) || active_turn != Some(expected_key.turn) {
                set_request_phase(
                    ch,
                    req_id,
                    now,
                    ServerRequestPhase::ReplyDue {
                        reply: QueuedReply::RefuseOrCancelPermission {
                            option_id: None,
                            verdict: DecisionVerdict::Cancelled,
                            source: DecisionSource::TurnEnded,
                            detail: "turn or session ended during path verification".into(),
                            decision_recorded: false,
                        },
                    },
                );
                return Ok(DriveResult::Ok);
            }

            let tc_id = expected_key.tool_call_id.clone();
            let ev = ch.tool_calls.get(&(expected_key.session_id.clone(), tc_id.clone())).cloned().unwrap_or_else(|| ToolEvidence::new(expected_key.session_id.clone(), tc_id.clone(), 0));
            let current_key = build_verification_key(ch, req_id, expected_key.turn, &ev, home, expected_key.generation);
            if current_key != expected_key || ev.action_rev == 0 {
                // Evidence or policy/resolution inputs drifted while worker ran -> re-evaluate from scratch!
                let force_ask = matches!(purpose, CheckPurpose::ApproveDispatch { .. } | CheckPurpose::InitialEvaluate { force_ask: true });
                return drive_server_request(cx, ch, req_id, ServerRequestEvent::Evaluate { force_ask }, now, home, fx);
            }

            if let Some(hit) = outcome.credential_hit {
                let option_id = permissions::pick_reject_once(&req.options);
                set_request_phase(
                    ch,
                    req_id,
                    now,
                    ServerRequestPhase::ReplyDue {
                        reply: QueuedReply::RefuseOrCancelPermission {
                            option_id,
                            verdict: DecisionVerdict::Refused,
                            source: DecisionSource::Policy,
                            detail: format!("credential path refused: {}", clean_one_line(&hit, 120)),
                            decision_recorded: false,
                        },
                    },
                );
                return Ok(DriveResult::Ok);
            }

            match purpose {
                CheckPurpose::InitialEvaluate { force_ask } => {
                    let effective_policy = if force_ask { PermissionPolicy { mode: permissions::PermissionMode::Ask, ..ch.policy.clone() } } else { ch.policy.clone() };
                    match permissions::evaluate_permission(
                        ch.child,
                        &expected_key.session_id,
                        expected_key.turn,
                        req_id,
                        &ev,
                        &req.options,
                        &effective_policy,
                        ch.session_cwd.as_deref(),
                        home,
                        Some(outcome.all_within_work_dir),
                    ) {
                        PolicyDecision::AutoAllow { binding, option_id, detail, .. } => {
                            set_verified_dispatch(cx, ch.child, req_id.clone(), expected_key);
                            set_request_phase(
                                ch,
                                req_id,
                                now,
                                ServerRequestPhase::ReplyDue { reply: QueuedReply::ApprovePermission { binding: *binding, option_id, source: DecisionSource::Policy, detail } },
                            );
                        }
                        PolicyDecision::AutoRefuse { option_id, detail } => {
                            set_request_phase(
                                ch,
                                req_id,
                                now,
                                ServerRequestPhase::ReplyDue {
                                    reply: QueuedReply::RefuseOrCancelPermission { option_id, verdict: DecisionVerdict::Refused, source: DecisionSource::Policy, detail, decision_recorded: false },
                                },
                            );
                        }
                        PolicyDecision::AskUser { binding, .. } => {
                            let ask = cx.new_id();
                            set_request_phase(ch, req_id, now, ServerRequestPhase::Asking { ask, kind: AskingKind::Permission { binding: *binding } });
                            fx.asked(ch.agent, NeedsUser { ask, waits_for: Some(WaitsFor::Permission) });
                        }
                    }
                }
                CheckPurpose::ApproveDispatch { binding, option_id, source, detail } => {
                    // For Policy auto-allow re-verified after pause/retry/restart, `all_within_work_dir` must ALSO still hold!
                    if source == DecisionSource::Policy && !outcome.all_within_work_dir {
                        return drive_server_request(cx, ch, req_id, ServerRequestEvent::Evaluate { force_ask: ch.policy.mode == permissions::PermissionMode::AllowKnown }, now, home, fx);
                    }
                    match permissions::recheck_binding(&binding, ch.child, ch.session_id.as_deref(), active_turn, &ev, &ch.policy, ch.session_cwd.as_deref(), home) {
                        Ok((opt, _)) if opt == option_id => {
                            set_verified_dispatch(cx, ch.child, req_id.clone(), expected_key);
                            set_request_phase(ch, req_id, now, ServerRequestPhase::ReplyDue { reply: QueuedReply::ApprovePermission { binding: *binding, option_id, source, detail } });
                        }
                        Ok(_) | Err(permissions::BindingMismatch::ActionChanged | permissions::BindingMismatch::UnverifiedLegacy) => {
                            return drive_server_request(cx, ch, req_id, ServerRequestEvent::Evaluate { force_ask: true }, now, home, fx);
                        }
                        Err(permissions::BindingMismatch::ForbiddenNow(reason)) => {
                            let reject_opt = permissions::pick_reject_once(&req.options);
                            set_request_phase(
                                ch,
                                req_id,
                                now,
                                ServerRequestPhase::ReplyDue {
                                    reply: QueuedReply::RefuseOrCancelPermission {
                                        option_id: reject_opt,
                                        verdict: DecisionVerdict::Refused,
                                        source: DecisionSource::Policy,
                                        detail: reason,
                                        decision_recorded: false,
                                    },
                                },
                            );
                        }
                        Err(_) => {
                            set_request_phase(
                                ch,
                                req_id,
                                now,
                                ServerRequestPhase::ReplyDue {
                                    reply: QueuedReply::RefuseOrCancelPermission {
                                        option_id: None,
                                        verdict: DecisionVerdict::Cancelled,
                                        source: DecisionSource::TurnEnded,
                                        detail: "approval invalidated during pre-dispatch verification".into(),
                                        decision_recorded: false,
                                    },
                                },
                            );
                        }
                    }
                }
            }
            Ok(DriveResult::Ok)
        }

        ServerRequestEvent::UserApprove => {
            let ServerRequestPhase::Asking { ask, kind: AskingKind::Permission { binding } } = req.phase else {
                return Ok(DriveResult::Refuse(Refusal::new(ErrorCode::BadArguments, "That request is not an open permission.")));
            };
            let active_turn = ch.turn.as_ref().filter(|t| !t.cancelling).map(|t| t.seq);
            let ev = ch
                .tool_calls
                .get(&(binding.session_id.clone(), binding.tool_call_id.clone()))
                .cloned()
                .unwrap_or_else(|| ToolEvidence::new(binding.session_id.clone(), binding.tool_call_id.clone(), 0));

            match permissions::recheck_binding(&binding, ch.child, ch.session_id.as_deref(), active_turn, &ev, &ch.policy, ch.session_cwd.as_deref(), home) {
                Ok((option_id, resolved_paths)) => {
                    fx.answered(ch.agent, ask);
                    if !resolved_paths.is_empty() {
                        // Disk verification is a mandatory prerequisite before offering byte 0 of manual approval!
                        let generation = ch.alloc_check_seq();
                        let check_key = build_verification_key(ch, req_id, binding.turn, &ev, home, generation);
                        let detail = binding.displayed_action.clone();
                        set_request_phase(
                            ch,
                            req_id,
                            now,
                            ServerRequestPhase::Checking {
                                generation,
                                purpose: CheckPurpose::ApproveDispatch { binding: Box::new(binding), option_id, source: DecisionSource::User, detail },
                                check_key: check_key.clone(),
                            },
                        );
                        fx.path_checks.push(PendingPathCheck { check_key, paths: resolved_paths });
                    } else {
                        let detail = binding.displayed_action.clone();
                        set_request_phase(ch, req_id, now, ServerRequestPhase::ReplyDue { reply: QueuedReply::ApprovePermission { binding, option_id, source: DecisionSource::User, detail } });
                    }
                    Ok(DriveResult::Ok)
                }
                Err(permissions::BindingMismatch::ActionChanged | permissions::BindingMismatch::UnverifiedLegacy) => {
                    if let Some(e) = ch.tool_calls.get_mut(&(binding.session_id.clone(), binding.tool_call_id.clone()))
                        && e.action_rev == 0
                    {
                        e.action_rev = 1;
                    }
                    drive_server_request(cx, ch, req_id, ServerRequestEvent::Evaluate { force_ask: true }, now, home, fx)?;
                    Ok(DriveResult::Refuse(Refusal::new(ErrorCode::Stale, "The tool action changed or was unverified; asked again.")))
                }
                Err(permissions::BindingMismatch::ForbiddenNow(reason)) => {
                    fx.answered(ch.agent, ask);
                    let reject_opt = permissions::pick_reject_once(&req.options);
                    set_request_phase(
                        ch,
                        req_id,
                        now,
                        ServerRequestPhase::ReplyDue {
                            reply: QueuedReply::RefuseOrCancelPermission {
                                option_id: reject_opt,
                                verdict: DecisionVerdict::Refused,
                                source: DecisionSource::Policy,
                                detail: reason.clone(),
                                decision_recorded: false,
                            },
                        },
                    );
                    Ok(DriveResult::Refuse(Refusal::new(ErrorCode::Declined, reason)))
                }
                Err(permissions::BindingMismatch::NoAllowOnceOption) => {
                    Ok(DriveResult::Refuse(Refusal::new(ErrorCode::Declined, "This request offers no allow_once option; allow_always is never used.")))
                }
                Err(permissions::BindingMismatch::ChildChanged | permissions::BindingMismatch::SessionChanged | permissions::BindingMismatch::TurnChanged) => {
                    Ok(DriveResult::Refuse(Refusal::new(ErrorCode::Stale, "This approval no longer matches the active session or turn.")))
                }
            }
        }

        ServerRequestEvent::UserDecline => {
            let ServerRequestPhase::Asking { ask, kind: AskingKind::Permission { binding } } = req.phase else {
                return Ok(DriveResult::Refuse(Refusal::new(ErrorCode::BadArguments, "That request is not an open permission.")));
            };
            fx.answered(ch.agent, ask);
            let reject_opt = permissions::pick_reject_once(&req.options);
            // Record user refusal IMMEDIATELY (even if outbox is full, auto-continue is blocked right away!).
            ch.record_decision(DecisionRecord {
                request_id: req_id.clone(),
                session_id: binding.session_id,
                turn: binding.turn,
                tool_call_id: Some(binding.tool_call_id),
                verdict: DecisionVerdict::Refused,
                source: DecisionSource::User,
                option_id: reject_opt.clone(),
                detail: binding.displayed_action.clone(),
                at: now,
            });
            set_request_phase(
                ch,
                req_id,
                now,
                ServerRequestPhase::ReplyDue {
                    reply: QueuedReply::RefuseOrCancelPermission {
                        option_id: reject_opt,
                        verdict: DecisionVerdict::Refused,
                        source: DecisionSource::User,
                        detail: binding.displayed_action,
                        decision_recorded: true,
                    },
                },
            );
            Ok(DriveResult::Ok)
        }

        ServerRequestEvent::UserAnswerQuestion { choice } => {
            let ServerRequestPhase::Asking { ask, kind: AskingKind::Question { action_rev, fingerprint, .. } } = req.phase else {
                return Ok(DriveResult::Refuse(Refusal::new(ErrorCode::BadArguments, "That request is not an open question.")));
            };
            let active_turn = ch.turn.as_ref().filter(|t| !t.cancelling).map(|t| t.seq);
            if ch.session_id.as_deref() != Some(req.session_id.as_str()) || active_turn != Some(req.turn) {
                return Ok(DriveResult::Refuse(Refusal::new(ErrorCode::Stale, "This question no longer matches the active session or turn.")));
            }
            let tc_id = req.tool_call_id.clone().unwrap_or_default();
            let ev = ch.tool_calls.get(&(req.session_id.clone(), tc_id.clone())).cloned().unwrap_or_else(|| ToolEvidence::new(req.session_id.clone(), tc_id, 0));
            if ev.is_action_shaped() || action_rev == 0 || ev.action_rev != action_rev || fingerprint.as_ref().is_some_and(|fp| fp != &ev.fingerprint()) {
                return Ok(DriveResult::Refuse(Refusal::new(ErrorCode::Stale, "This question changed into an action before your answer was sent.")));
            }
            fx.answered(ch.agent, ask);
            let reply = match choice {
                Some((option_id, label)) => QueuedReply::AnswerQuestion { option_id, label, action_rev: ev.action_rev, fingerprint: ev.fingerprint() },
                None => {
                    QueuedReply::RefuseOrCancelPermission { option_id: None, verdict: DecisionVerdict::Cancelled, source: DecisionSource::User, detail: "dismissed".into(), decision_recorded: false }
                }
            };
            set_request_phase(ch, req_id, now, ServerRequestPhase::ReplyDue { reply });
            Ok(DriveResult::Ok)
        }

        ServerRequestEvent::UserAnswerElicitation { answer } => {
            let ServerRequestPhase::Asking { ask, kind: AskingKind::Elicitation { fields, .. } } = req.phase else {
                return Ok(DriveResult::Refuse(Refusal::new(ErrorCode::BadArguments, "That request is not an open elicitation.")));
            };
            let final_answer = match answer {
                ElicitationAnswer::Accept { content } => match permissions::validate_elicitation_content(&fields, &content) {
                    Ok(()) => ElicitationAnswer::Accept { content },
                    Err(_) => ElicitationAnswer::Decline,
                },
                other => other,
            };
            let verdict = match final_answer {
                ElicitationAnswer::Accept { .. } => DecisionVerdict::Elicited,
                ElicitationAnswer::Decline => DecisionVerdict::Declined,
                ElicitationAnswer::Cancel => DecisionVerdict::Cancelled,
            };
            fx.answered(ch.agent, ask);
            set_request_phase(
                ch,
                req_id,
                now,
                ServerRequestPhase::ReplyDue {
                    reply: QueuedReply::AnswerElicitation { answer: final_answer, verdict, source: DecisionSource::User, detail: "elicitation".into(), decision_recorded: false },
                },
            );
            Ok(DriveResult::Ok)
        }

        ServerRequestEvent::Cancel { source, detail } => {
            let cancel_reply = if req.is_elicitation {
                QueuedReply::AnswerElicitation { answer: ElicitationAnswer::Cancel, verdict: DecisionVerdict::Cancelled, source, detail: detail.to_owned(), decision_recorded: false }
            } else {
                QueuedReply::RefuseOrCancelPermission { option_id: None, verdict: DecisionVerdict::Cancelled, source, detail: detail.to_owned(), decision_recorded: false }
            };
            match req.phase {
                ServerRequestPhase::Checking { .. } => {
                    set_request_phase(ch, req_id, now, ServerRequestPhase::ReplyDue { reply: cancel_reply });
                    Ok(DriveResult::Ok)
                }
                ServerRequestPhase::Asking { ask, .. } => {
                    fx.answered(ch.agent, ask);
                    set_request_phase(ch, req_id, now, ServerRequestPhase::ReplyDue { reply: cancel_reply });
                    Ok(DriveResult::Ok)
                }
                ServerRequestPhase::ReplyDue { reply } => {
                    if reply.is_positive() {
                        set_request_phase(ch, req_id, now, ServerRequestPhase::ReplyDue { reply: cancel_reply });
                    }
                    Ok(DriveResult::Ok)
                }
                ServerRequestPhase::AwaitingAcceptance { reply, frame_offset, .. } => {
                    if !reply.is_positive() {
                        return Ok(DriveResult::Ok);
                    }
                    if ch.outbox_frame_prefix_confirmed(req_id) || ch.stdin_accepted > frame_offset {
                        return Err(ChannelError::ProtocolViolation { detail: "invalidated partial positive frame after prefix acceptance".into() });
                    }
                    if cx.model[Acp].stdin_told.get(&ch.child).is_some_and(|&told| told <= frame_offset) {
                        ch.remove_unaccepted_server_frame(req_id);
                        set_request_phase(ch, req_id, now, ServerRequestPhase::ReplyDue { reply: cancel_reply });
                    } else if let Some(r) = ch.server_requests.get_mut(req_id)
                        && let ServerRequestPhase::AwaitingAcceptance { invalidated, .. } = &mut r.phase
                    {
                        *invalidated = true;
                    }
                    Ok(DriveResult::Ok)
                }
            }
        }
    }
}

fn set_request_phase(ch: &mut Channel, req_id: &RpcId, at: Wall, phase: ServerRequestPhase) {
    if let Some(req) = ch.server_requests.get_mut(req_id) {
        req.at = at;
        req.phase = phase;
    }
}

/// Drains `ReplyDue` requests into `ch.outbox` (`AwaitingAcceptance`), enforcing pre-dispatch revalidation and
/// fresh on-disk symlink verification before offering byte 0 of any positive permission approval.
/// Leaves requests durably in `ReplyDue` whenever outbox is full (ZERO ignored `enqueue_bytes` errors!).
fn drain_due_replies(cx: &mut Cx<'_>, ch: &mut Channel, now: Wall, home: Option<&str>, fx: &mut SideEffects) -> bool {
    let mut mutated = false;
    let due_ids: Vec<RpcId> = ch.server_requests.iter().filter(|(_, r)| matches!(r.phase, ServerRequestPhase::ReplyDue { .. })).map(|(id, _)| id.clone()).collect();

    for req_id in due_ids {
        let Some(req) = ch.server_requests.get(&req_id).cloned() else { continue };
        let ServerRequestPhase::ReplyDue { reply } = req.phase else { continue };

        match reply {
            QueuedReply::ApprovePermission { binding, option_id, source, detail } => {
                let active_turn = ch.turn.as_ref().filter(|t| !t.cancelling).map(|t| t.seq);
                let ev = ch
                    .tool_calls
                    .get(&(binding.session_id.clone(), binding.tool_call_id.clone()))
                    .cloned()
                    .unwrap_or_else(|| ToolEvidence::new(binding.session_id.clone(), binding.tool_call_id.clone(), 0));

                match permissions::recheck_binding(&binding, ch.child, ch.session_id.as_deref(), active_turn, &ev, &ch.policy, ch.session_cwd.as_deref(), home) {
                    Ok((checked_opt, resolved_paths)) if checked_opt == option_id => {
                        let reply = QueuedReply::ApprovePermission { binding, option_id, source, detail };
                        let frame = permissions::encode_queued_reply(ch, &req_id, &reply);
                        if frame.len() > ACP_OUTBOX_BYTES_MAX {
                            clear_verified_dispatch_for(cx, ch.child, &req_id);
                            let fatal = handle_oversized_reply(ch, &req_id, req.is_elicitation, now, "approval reply exceeds outbox limit", fx);
                            mutated = true;
                            if fatal {
                                break;
                            }
                            continue;
                        }
                        // Do not enqueue, schedule, or consume live verification while outbox lacks room,
                        // stdin is paused, or holder lacks room: keep durable in `ReplyDue` until capacity frees!
                        let outbox_has_room = ch.outbox_bytes().saturating_add(frame.len()) <= ACP_OUTBOX_BYTES_MAX;
                        let can_offer_now = outbox_has_room && cx.model[Acp].paused_input.get(&ch.child).is_none() && cx.holder_has_room();
                        if !can_offer_now {
                            clear_verified_dispatch_for(cx, ch.child, &req_id);
                            continue;
                        }
                        if !resolved_paths.is_empty() {
                            let QueuedReply::ApprovePermission { binding, option_id, source, detail } = reply else { unreachable!() };
                            let expected_key = build_verification_key(ch, &req_id, binding.turn, &ev, home, 0);
                            if !take_verified_dispatch(cx, ch.child, &req_id, &expected_key) {
                                // Must re-verify on disk before offering byte 0!
                                let generation = ch.alloc_check_seq();
                                let check_key = build_verification_key(ch, &req_id, binding.turn, &ev, home, generation);
                                set_request_phase(
                                    ch,
                                    &req_id,
                                    now,
                                    ServerRequestPhase::Checking {
                                        generation,
                                        purpose: CheckPurpose::ApproveDispatch { binding: Box::new(binding), option_id, source, detail },
                                        check_key: check_key.clone(),
                                    },
                                );
                                fx.path_checks.push(PendingPathCheck { check_key, paths: resolved_paths });
                                mutated = true;
                                continue;
                            }
                            let reply = QueuedReply::ApprovePermission { binding, option_id, source, detail };
                            if let Ok((frame_offset, frame_end)) = ch.enqueue_bytes(frame, Some(FrameGuard::ServerReply { request_id: req_id.clone() })) {
                                set_request_phase(ch, &req_id, now, ServerRequestPhase::AwaitingAcceptance { reply, frame_offset, frame_end, invalidated: false });
                                mutated = true;
                            }
                        } else if let Ok((frame_offset, frame_end)) = ch.enqueue_bytes(frame, Some(FrameGuard::ServerReply { request_id: req_id.clone() })) {
                            set_request_phase(ch, &req_id, now, ServerRequestPhase::AwaitingAcceptance { reply, frame_offset, frame_end, invalidated: false });
                            mutated = true;
                        }
                    }
                    Ok(_) | Err(permissions::BindingMismatch::ActionChanged | permissions::BindingMismatch::UnverifiedLegacy) => {
                        let _ = drive_server_request(cx, ch, &req_id, ServerRequestEvent::Evaluate { force_ask: true }, now, home, fx);
                        mutated = true;
                    }
                    Err(permissions::BindingMismatch::ForbiddenNow(reason)) => {
                        let reject_opt = permissions::pick_reject_once(&req.options);
                        let neg = QueuedReply::RefuseOrCancelPermission {
                            option_id: reject_opt,
                            verdict: DecisionVerdict::Refused,
                            source: DecisionSource::Policy,
                            detail: format!("invalidated before dispatch: {reason}"),
                            decision_recorded: false,
                        };
                        let frame = permissions::encode_queued_reply(ch, &req_id, &neg);
                        if frame.len() > ACP_OUTBOX_BYTES_MAX {
                            if handle_oversized_reply(ch, &req_id, req.is_elicitation, now, "refusal reply exceeds outbox limit", fx) {
                                mutated = true;
                                break;
                            }
                        } else if let Ok((frame_offset, frame_end)) = ch.enqueue_bytes(frame, Some(FrameGuard::ServerReply { request_id: req_id.clone() })) {
                            set_request_phase(ch, &req_id, now, ServerRequestPhase::AwaitingAcceptance { reply: neg, frame_offset, frame_end, invalidated: false });
                        } else {
                            set_request_phase(ch, &req_id, now, ServerRequestPhase::ReplyDue { reply: neg });
                        }
                        mutated = true;
                    }
                    Err(_) => {
                        let neg = QueuedReply::RefuseOrCancelPermission {
                            option_id: None,
                            verdict: DecisionVerdict::Cancelled,
                            source: DecisionSource::TurnEnded,
                            detail: "approval invalidated before dispatch".into(),
                            decision_recorded: false,
                        };
                        let frame = permissions::encode_queued_reply(ch, &req_id, &neg);
                        if frame.len() > ACP_OUTBOX_BYTES_MAX {
                            if handle_oversized_reply(ch, &req_id, req.is_elicitation, now, "cancellation reply exceeds outbox limit", fx) {
                                mutated = true;
                                break;
                            }
                        } else if let Ok((frame_offset, frame_end)) = ch.enqueue_bytes(frame, Some(FrameGuard::ServerReply { request_id: req_id.clone() })) {
                            set_request_phase(ch, &req_id, now, ServerRequestPhase::AwaitingAcceptance { reply: neg, frame_offset, frame_end, invalidated: false });
                        } else {
                            set_request_phase(ch, &req_id, now, ServerRequestPhase::ReplyDue { reply: neg });
                        }
                        mutated = true;
                    }
                }
            }

            QueuedReply::AnswerQuestion { option_id, label, action_rev, fingerprint } => {
                let active_turn = ch.turn.as_ref().filter(|t| !t.cancelling).map(|t| t.seq);
                let tc_id = req.tool_call_id.clone().unwrap_or_default();
                let ev = ch.tool_calls.get(&(req.session_id.clone(), tc_id.clone())).cloned().unwrap_or_else(|| ToolEvidence::new(req.session_id.clone(), tc_id, 0));
                let valid = ch.session_id.as_deref() == Some(req.session_id.as_str())
                    && active_turn == Some(req.turn)
                    && !ev.is_action_shaped()
                    && action_rev >= 1
                    && ev.action_rev == action_rev
                    && ev.fingerprint() == fingerprint;
                if valid {
                    let reply = QueuedReply::AnswerQuestion { option_id, label, action_rev, fingerprint };
                    let frame = permissions::encode_queued_reply(ch, &req_id, &reply);
                    if frame.len() > ACP_OUTBOX_BYTES_MAX {
                        let fatal = handle_oversized_reply(ch, &req_id, req.is_elicitation, now, "question reply exceeds outbox limit", fx);
                        mutated = true;
                        if fatal {
                            break;
                        }
                    } else if let Ok((frame_offset, frame_end)) = ch.enqueue_bytes(frame, Some(FrameGuard::ServerReply { request_id: req_id.clone() })) {
                        set_request_phase(ch, &req_id, now, ServerRequestPhase::AwaitingAcceptance { reply, frame_offset, frame_end, invalidated: false });
                        mutated = true;
                    }
                } else {
                    let neg = QueuedReply::RefuseOrCancelPermission {
                        option_id: None,
                        verdict: DecisionVerdict::Cancelled,
                        source: DecisionSource::TurnEnded,
                        detail: "question answer invalidated before dispatch".into(),
                        decision_recorded: false,
                    };
                    let frame = permissions::encode_queued_reply(ch, &req_id, &neg);
                    if frame.len() > ACP_OUTBOX_BYTES_MAX {
                        if handle_oversized_reply(ch, &req_id, req.is_elicitation, now, "question cancellation exceeds outbox limit", fx) {
                            mutated = true;
                            break;
                        }
                    } else if let Ok((frame_offset, frame_end)) = ch.enqueue_bytes(frame, Some(FrameGuard::ServerReply { request_id: req_id.clone() })) {
                        set_request_phase(ch, &req_id, now, ServerRequestPhase::AwaitingAcceptance { reply: neg, frame_offset, frame_end, invalidated: false });
                    } else {
                        set_request_phase(ch, &req_id, now, ServerRequestPhase::ReplyDue { reply: neg });
                    }
                    mutated = true;
                }
            }

            reply @ (QueuedReply::RefuseOrCancelPermission { .. } | QueuedReply::AnswerElicitation { .. }) => {
                let frame = permissions::encode_queued_reply(ch, &req_id, &reply);
                if frame.len() > ACP_OUTBOX_BYTES_MAX {
                    let fatal = handle_oversized_reply(ch, &req_id, req.is_elicitation, now, "response exceeds outbox limit", fx);
                    mutated = true;
                    if fatal {
                        break;
                    }
                } else if let Ok((frame_offset, frame_end)) = ch.enqueue_bytes(frame, Some(FrameGuard::ServerReply { request_id: req_id.clone() })) {
                    set_request_phase(ch, &req_id, now, ServerRequestPhase::AwaitingAcceptance { reply, frame_offset, frame_end, invalidated: false });
                    mutated = true;
                }
            }
        }
    }
    mutated
}

/// Replaces an encoded `ReplyDue` frame that exceeds the 4 MiB `ACP_OUTBOX_BYTES_MAX` hard cap with a minimal
/// cancellation frame, or records cancellation and requests fatal channel termination if even the minimal
/// cancel frame cannot fit in the 4 MiB outbox (preventing the peer from hanging forever without a reply).
fn handle_oversized_reply(ch: &mut Channel, req_id: &RpcId, is_elicitation: bool, now: Wall, detail: &str, fx: &mut SideEffects) -> bool {
    let cancel_reply = if is_elicitation {
        QueuedReply::AnswerElicitation { answer: ElicitationAnswer::Cancel, verdict: DecisionVerdict::Cancelled, source: DecisionSource::Policy, detail: detail.to_owned(), decision_recorded: false }
    } else {
        QueuedReply::RefuseOrCancelPermission { option_id: None, verdict: DecisionVerdict::Cancelled, source: DecisionSource::Policy, detail: detail.to_owned(), decision_recorded: false }
    };
    let cancel_frame = permissions::encode_queued_reply(ch, req_id, &cancel_reply);
    if cancel_frame.len() > ACP_OUTBOX_BYTES_MAX {
        if let Some(removed) = ch.server_requests.remove(req_id) {
            ch.record_decision(cancel_reply.to_decision_record(req_id.clone(), removed.session_id, removed.turn, removed.tool_call_id, now));
        }
        fx.fatal_error.get_or_insert((ch.child, ChannelError::WriteQueueFull { limit: ACP_OUTBOX_BYTES_MAX }));
        true
    } else if let Ok((frame_offset, frame_end)) = ch.enqueue_bytes(cancel_frame, Some(FrameGuard::ServerReply { request_id: req_id.clone() })) {
        set_request_phase(ch, req_id, now, ServerRequestPhase::AwaitingAcceptance { reply: cancel_reply, frame_offset, frame_end, invalidated: false });
        false
    } else {
        set_request_phase(ch, req_id, now, ServerRequestPhase::ReplyDue { reply: cancel_reply });
        false
    }
}

/// Pulls back all UNACCEPTED (`!prefix_confirmed`) positive `AwaitingAcceptance` frames (and any legacy guarded
/// frames) from `ch.outbox` back into `ReplyDue` (removing their bytes and recomputing contiguous offsets)
/// so retries after `InputFull`/`Gap`/reconnect/restart ALWAYS revalidate and re-verify on disk before byte 0.
fn pull_back_unaccepted_positive_frames(ch: &mut Channel, now: Wall) -> bool {
    pull_back_unoffered_positive_frames(ch, ch.stdin_accepted, now)
}

/// Pulls back all UNOFFERED (`frame.offset >= floor && !prefix_confirmed`) positive `AwaitingAcceptance` frames
/// (and any legacy guarded frames) from `ch.outbox` back into `ReplyDue` so retries after `InputFull`/`Gap`/
/// reconnect/restart/backpressure ALWAYS revalidate and re-verify on disk before byte 0.
fn pull_back_unoffered_positive_frames(ch: &mut Channel, floor: u64, now: Wall) -> bool {
    let old = std::mem::take(&mut ch.outbox);
    let mut kept = VecDeque::with_capacity(old.len());
    let mut mutated = false;
    let mut first_removed_offset: Option<u64> = None;

    for frame in old {
        if frame.prefix_confirmed || frame.offset < floor {
            kept.push_back(frame);
            continue;
        }
        match &frame.guard {
            Some(FrameGuard::ServerReply { request_id }) => {
                let pull_back = ch.server_requests.get(request_id).is_some_and(|r| match &r.phase {
                    ServerRequestPhase::AwaitingAcceptance { reply, invalidated, .. } => reply.is_positive() || *invalidated,
                    _ => true,
                });
                if pull_back {
                    first_removed_offset = Some(first_removed_offset.map_or(frame.offset, |prev| prev.min(frame.offset)));
                    mutated = true;
                    if let Some(req) = ch.server_requests.get_mut(request_id)
                        && let ServerRequestPhase::AwaitingAcceptance { reply, invalidated, .. } = req.phase.clone()
                    {
                        if invalidated && reply.is_positive() {
                            // Invalidated while in-flight, and holder confirmed 0 bytes accepted -> convert to cancelled or re-eval!
                            let active_turn = ch.turn.as_ref().filter(|t| !t.cancelling).map(|t| t.seq);
                            if ch.session_id.as_deref() == Some(req.session_id.as_str()) && active_turn == Some(req.turn) {
                                // Put back in ReplyDue(reply) so drain_due_replies sees ActionChanged/mismatch and re-asks or cancels cleanly!
                                req.phase = ServerRequestPhase::ReplyDue { reply };
                            } else {
                                req.phase = ServerRequestPhase::ReplyDue {
                                    reply: QueuedReply::RefuseOrCancelPermission {
                                        option_id: None,
                                        verdict: DecisionVerdict::Cancelled,
                                        source: DecisionSource::TurnEnded,
                                        detail: "invalidated before holder acceptance".into(),
                                        decision_recorded: false,
                                    },
                                };
                            }
                        } else {
                            req.phase = ServerRequestPhase::ReplyDue { reply };
                        }
                    }
                    continue;
                }
                kept.push_back(frame);
            }
            Some(FrameGuard::PermissionApproval { request_id, binding }) => {
                // Legacy persisted approval frame: NEVER grandfather; replace with cancellation!
                first_removed_offset = Some(first_removed_offset.map_or(frame.offset, |prev| prev.min(frame.offset)));
                mutated = true;
                let rid = request_id.clone();
                let binding = binding.clone();
                ch.server_requests.entry(rid.clone()).or_insert_with(|| PendingServerRequest {
                    at: now,
                    session_id: binding.session_id,
                    turn: binding.turn,
                    tool_call_id: Some(binding.tool_call_id),
                    options: vec![],
                    is_elicitation: false,
                    phase: ServerRequestPhase::ReplyDue {
                        reply: QueuedReply::RefuseOrCancelPermission {
                            option_id: binding.reject_once_option,
                            verdict: DecisionVerdict::Cancelled,
                            source: DecisionSource::TurnEnded,
                            detail: "legacy unverified approval frame dropped on recovery".into(),
                            decision_recorded: false,
                        },
                    },
                });
            }
            Some(FrameGuard::QuestionAnswer { request_id, session_id, turn, tool_call_id, .. }) => {
                first_removed_offset = Some(first_removed_offset.map_or(frame.offset, |prev| prev.min(frame.offset)));
                mutated = true;
                let rid = request_id.clone();
                ch.server_requests.entry(rid).or_insert_with(|| PendingServerRequest {
                    at: now,
                    session_id: session_id.clone(),
                    turn: *turn,
                    tool_call_id: Some(tool_call_id.clone()),
                    options: vec![],
                    is_elicitation: false,
                    phase: ServerRequestPhase::ReplyDue {
                        reply: QueuedReply::RefuseOrCancelPermission {
                            option_id: None,
                            verdict: DecisionVerdict::Cancelled,
                            source: DecisionSource::TurnEnded,
                            detail: "legacy unverified question frame dropped on recovery".into(),
                            decision_recorded: false,
                        },
                    },
                });
            }
            _ => kept.push_back(frame),
        }
    }

    ch.outbox = kept;
    if let Some(floor) = first_removed_offset {
        ch.recompute_unsent_offsets(floor);
    }
    mutated
}

/// Checks whether any `prefix_confirmed` frame in `ch.outbox` is an invalidated positive frame
/// (approval, question answer, or guarded prompt). Once a prefix is confirmed, bytes are immutable;
/// an invalidated partial positive frame MUST fail the channel closed rather than splice another response.
fn check_confirmed_prefix_invalidation(ch: &Channel, home: Option<&str>) -> Result<(), ChannelError> {
    let active_turn = ch.turn.as_ref().filter(|t| !t.cancelling).map(|t| t.seq);
    for frame in &ch.outbox {
        if !frame.prefix_confirmed {
            continue;
        }
        match &frame.guard {
            Some(FrameGuard::ServerReply { request_id }) => {
                let Some(req) = ch.server_requests.get(request_id) else { continue };
                let ServerRequestPhase::AwaitingAcceptance { reply, invalidated, .. } = &req.phase else { continue };
                if !reply.is_positive() {
                    continue;
                }
                if *invalidated {
                    return Err(ChannelError::ProtocolViolation { detail: "invalidated partial positive frame after prefix acceptance".into() });
                }
                match reply {
                    QueuedReply::ApprovePermission { binding, .. } => {
                        let ev = ch
                            .tool_calls
                            .get(&(binding.session_id.clone(), binding.tool_call_id.clone()))
                            .cloned()
                            .unwrap_or_else(|| ToolEvidence::new(binding.session_id.clone(), binding.tool_call_id.clone(), 0));
                        if permissions::recheck_binding(binding, ch.child, ch.session_id.as_deref(), active_turn, &ev, &ch.policy, ch.session_cwd.as_deref(), home).is_err() {
                            return Err(ChannelError::ProtocolViolation { detail: "invalidated partial positive approval after prefix acceptance".into() });
                        }
                    }
                    QueuedReply::AnswerQuestion { action_rev, fingerprint, .. } => {
                        let tc_id = req.tool_call_id.clone().unwrap_or_default();
                        let ev = ch.tool_calls.get(&(req.session_id.clone(), tc_id.clone())).cloned().unwrap_or_else(|| ToolEvidence::new(req.session_id.clone(), tc_id, 0));
                        let valid = ch.session_id.as_deref() == Some(req.session_id.as_str())
                            && active_turn == Some(req.turn)
                            && !ev.is_action_shaped()
                            && *action_rev >= 1
                            && ev.action_rev == *action_rev
                            && &ev.fingerprint() == fingerprint;
                        if !valid {
                            return Err(ChannelError::ProtocolViolation { detail: "invalidated partial question answer after prefix acceptance".into() });
                        }
                    }
                    _ => {}
                }
            }
            Some(FrameGuard::Prompt { turn, guard, .. }) => {
                let turn_ok = ch.turn.as_ref().is_some_and(|t| t.seq == *turn && !t.cancelling);
                if !turn_ok || check_send_guard(ch, guard).is_err() {
                    return Err(ChannelError::ProtocolViolation { detail: "invalidated partial guarded prompt after prefix acceptance".into() });
                }
            }
            Some(FrameGuard::PermissionApproval { .. } | FrameGuard::QuestionAnswer { .. }) => {
                return Err(ChannelError::ProtocolViolation { detail: "legacy partial positive frame after prefix acceptance".into() });
            }
            None => {}
        }
    }
    Ok(())
}

/// Drops any unaccepted `FrameGuard::Prompt` whose `SendGuard` or turn is no longer valid and ends its turn cleanly.
fn revalidate_unaccepted_prompts(ch: &mut Channel, told: u64, now: Wall, fx: &mut SideEffects) -> bool {
    let old = std::mem::take(&mut ch.outbox);
    let mut kept = VecDeque::with_capacity(old.len());
    let mut invalidated_prompts: Vec<(u64, u64)> = vec![];
    let mut first_removed_offset: Option<u64> = None;

    for frame in old {
        if frame.offset >= told
            && !frame.prefix_confirmed
            && let Some(FrameGuard::Prompt { request_id, turn, guard }) = &frame.guard
        {
            let turn_ok = ch.turn.as_ref().is_some_and(|t| t.seq == *turn && !t.cancelling);
            if !turn_ok || check_send_guard(ch, guard).is_err() {
                first_removed_offset = Some(first_removed_offset.map_or(frame.offset, |prev| prev.min(frame.offset)));
                invalidated_prompts.push((*request_id, *turn));
                continue;
            }
        }
        kept.push_back(frame);
    }
    ch.outbox = kept;
    if let Some(floor) = first_removed_offset {
        ch.recompute_unsent_offsets(floor);
    }
    let mutated = !invalidated_prompts.is_empty();
    for (req_id, turn_seq) in invalidated_prompts {
        ch.client_requests.remove(&req_id);
        if ch.turn.as_ref().is_some_and(|t| t.seq == turn_seq) {
            let how = if ch.turn.as_ref().is_some_and(|t| t.cancelling) { TurnEnd::Interrupted } else { TurnEnd::Failed };
            // Finish turn inline without needing Cx (no stream flush needed for an unsent prompt).
            let active = ch.turn.take();
            if let Some(t) = &active {
                ch.last_turn_user_refused = t.user_refused;
            }
            if ch.native() {
                fx.invalidated = Some((ch.child, turn_seq, how));
            }
            fx.clear_cancel_deadline = Some(ch.child);
            let msg = "SendGuard changed before prompt was dispatched";
            ch.chat.push_note(now, msg);
            fx.seen.push((
                ch.agent,
                ch.child,
                Seen { began: None, conversation: None, facts: vec![Fact::TurnEnded(TurnEndedFact { how: Some(how), message: Some(Line::cleaned(msg)), result: None })] },
            ));
            fx.news.push(News::TurnEnded { child: ch.child, agent: ch.agent, turn: turn_seq, how });
        }
    }
    mutated
}

// ---- ONE channel-level evidence merge operation ----

/// Merges `tc_val` (from `tool_call`, `tool_call_update`, OR `session/request_permission.toolCall`)
/// into `ch.tool_calls[(sid, tc_id)]`, and whenever `action_rev` advances, invalidates EVERY matching
/// outstanding check, ask, and unaccepted positive response!
#[allow(clippy::too_many_arguments)]
fn merge_tool_evidence(
    cx: &mut Cx<'_>,
    ch: &mut Channel,
    sid: &str,
    tc_id: &str,
    tc_val: &Value,
    exclude_req_id: Option<&RpcId>,
    now: Wall,
    home: Option<&str>,
    fx: &mut SideEffects,
) -> Result<(ToolEvidence, bool), ChannelError> {
    let seq = ch.alloc_tool_seq();
    let key = (sid.to_owned(), tc_id.to_owned());
    let (ev, changed) = {
        let entry = ch.tool_calls.entry(key.clone()).or_insert_with(|| ToolEvidence::new(sid.to_owned(), tc_id.to_owned(), seq));
        let changed = entry.merge_tool_call(tc_val, seq);
        (entry.clone(), changed)
    };
    ch.evict_tool_calls_if_needed();

    if changed {
        let matching: Vec<RpcId> = ch
            .server_requests
            .iter()
            .filter(|(rid, req)| exclude_req_id != Some(*rid) && !req.is_elicitation && req.session_id == sid && req.tool_call_id.as_deref() == Some(tc_id))
            .map(|(rid, _)| rid.clone())
            .collect();

        for req_id in matching {
            drive_server_request(cx, ch, &req_id, ServerRequestEvent::EvidenceMutated, now, home, fx)?;
        }
    }

    Ok((ev, changed))
}

// ---- internal message processing

enum AskEffect {
    Asked(AgentId, NeedsUser),
    Answered(AgentId, AskId),
}

struct PendingPathCheck {
    check_key: VerificationKey,
    paths: Vec<String>,
}

#[derive(Default)]
struct SideEffects {
    ask_events: Vec<AskEffect>,
    seen: Vec<(AgentId, ChildKey, Seen)>,
    news: Vec<News>,
    clear_cancel_deadline: Option<ChildKey>,
    invalidated: Option<(ChildKey, u64, TurnEnd)>,
    path_checks: Vec<PendingPathCheck>,
    fatal_error: Option<(ChildKey, ChannelError)>,
}

impl SideEffects {
    fn asked(&mut self, agent: AgentId, needs: NeedsUser) {
        self.ask_events.push(AskEffect::Asked(agent, needs));
    }

    fn answered(&mut self, agent: AgentId, ask: AskId) {
        if let Some(pos) = self.ask_events.iter().position(|e| matches!(e, AskEffect::Asked(a, n) if *a == agent && n.ask == ask)) {
            self.ask_events.remove(pos);
        } else {
            self.ask_events.push(AskEffect::Answered(agent, ask));
        }
    }
}

fn flush_side_effects(cx: &mut Cx<'_>, effects: SideEffects) {
    if let Some((child, turn, how)) = effects.invalidated {
        cx.end_of::<()>(&NativeOp::Prompt.key(child, turn), &Err(Refusal::new(ErrorCode::Interrupted, "The prompt was withdrawn before it was sent.")));
        if how == TurnEnd::Interrupted {
            cx.end_of(&NativeOp::Interrupt.key(child, turn), &Ok(()));
        }
    }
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
    if let Some((child, err)) = effects.fatal_error {
        if let Some(ch) = cx.model[Acp].channels.get(&child).cloned()
            && ch.is_open()
        {
            end_channel_with(cx, ch, Some(err));
            launch::end(cx, child);
        }
        return;
    }
    for check in effects.path_checks {
        schedule_path_check(cx, check.check_key, check.paths);
    }
}

fn apply_incoming(cx: &mut Cx<'_>, ch: &mut Channel, msg: IncomingMessage, fx: &mut SideEffects) -> Result<(), ChannelError> {
    let msg = if ch.native() {
        let now = cx.now().wall;
        match (cx.model.given::<Dialect>().translate)(cx.model, ch, msg, now)? {
            Native::Message(msg) => msg,
            Native::Bound(seen) => {
                fx.seen.push((ch.agent, ch.child, seen));
                fx.news.push(News::SessionBound { agent: ch.agent, child: ch.child, session_id: ch.session_id.clone().expect("bound") });
                return Ok(());
            }
            Native::Accepted(op) => {
                let turn = ch.turn.as_ref().expect("matched native request");
                cx.end_of(&op.key(ch.child, turn.seq), &Ok(()));
                return Ok(());
            }
            Native::Final(text) => {
                // A complete native item supersedes its deltas, including a redaction tail lost with the previous core.
                cx.model[Acp].stream_buffers.remove(&ch.child);
                ch.stream_suppress = None;
                let clean = secrets::hidden(&text);
                ch.chat.complete_agent(now, &clean);
                ch.turn.as_mut().expect("matched active turn").last_agent_text = truncate_utf8(&clean, TURN_RESULT_BYTES_MAX);
                return Ok(());
            }
            Native::Finished(how) => {
                let turn = ch.turn.as_ref().expect("matched active turn");
                if turn.cancelling && (turn.interrupt_request.is_some() || turn.cancel_frame_pending) {
                    let outcome = if how == TurnEnd::Interrupted { Ok(()) } else { Err(Refusal::new(ErrorCode::Interrupted, "The turn failed before the interrupt was confirmed.")) };
                    cx.end_of(&NativeOp::Interrupt.key(ch.child, turn.seq), &outcome);
                }
                ch.client_requests.remove(&turn.request_id);
                return finish_turn(cx, ch, turn.seq, how, None, now, fx);
            }
            Native::Handled => return Ok(()),
        }
    } else {
        msg
    };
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

    if ch.antigravity.is_some() && (param_sid.is_none() || param_sid != ch.session_id.as_deref()) {
        return Err(ChannelError::ProtocolViolation { detail: "Antigravity updated an unbound session.".into() });
    }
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
                let home = launch::users_have(cx.model, "HOME").map(str::to_owned);
                check_confirmed_prefix_invalidation(ch, home.as_deref())?;
            }
        }
        "config_option_update" => {
            if let Some(opts) = update.get("configOptions").and_then(Value::as_array) {
                ch.session_config.apply_config_options(opts);
            } else if let (Some(cid), Some(val)) = (update.get("configId").and_then(Value::as_str), update.get("value").and_then(Value::as_str)) {
                ch.session_config.apply_single_config_value(cid, val);
            }
            let home = launch::users_have(cx.model, "HOME").map(str::to_owned);
            check_confirmed_prefix_invalidation(ch, home.as_deref())?;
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
                push_stream_chunk(cx, ch, now, is_thought, &text);
            }
        }
        "tool_call" | "tool_call_update" => {
            let Some(tc_id) = update.get("toolCallId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
                return Ok(());
            };
            flush_stream(cx, ch, now);
            let tc_val = Value::Object(update.clone());
            let home = launch::users_have(cx.model, "HOME").map(str::to_owned);
            let (ev, _) = merge_tool_evidence(cx, ch, &effective_sid, tc_id, &tc_val, None, now, home.as_deref(), fx)?;
            let status = update.get("status").and_then(Value::as_str);
            let output = extract_tool_output(update.get("content"));
            ch.chat.upsert_tool(now, &ev, status, output.as_deref());
        }
        "plan" => {
            if let Some(entries) = update.get("entries").and_then(Value::as_array) {
                flush_stream(cx, ch, now);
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
            if ch.antigravity.is_some() && (param_sid.is_none() || param_sid != ch.session_id.as_deref()) {
                return Err(ChannelError::ProtocolViolation { detail: "Antigravity updated an unbound session.".into() });
            }
            if let (Some(bound), Some(sid)) = (&ch.session_id, param_sid)
                && bound != sid
            {
                ch.enqueue_bytes(wire::encode_response_err(ch.wire, &id, -32602, "sessionId does not match bound session"), None)?;
                return Ok(());
            }
            let sid = param_sid.map(str::to_owned).or_else(|| ch.session_id.clone()).unwrap_or_default();
            let tc = obj.get("toolCall").unwrap_or(&Value::Null);
            let tc_id = tc.get("toolCallId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).unwrap_or("");
            let home = launch::users_have(cx.model, "HOME").map(str::to_owned);

            // Route through the EXACT SAME channel-level merge operation so concurrent permission requests
            // for the same tool_call_id invalidate EVERY matching outstanding check, ask, and unaccepted reply!
            let _ = merge_tool_evidence(cx, ch, &sid, tc_id, tc, Some(&id), now, home.as_deref(), fx)?;

            let options = permissions::parse_permission_options(params);
            // Create the durable request owner in `server_requests` retaining the original options,
            // then drive it through the ONE transition function!
            ch.server_requests.insert(
                id.clone(),
                PendingServerRequest {
                    at: now,
                    session_id: sid,
                    turn: turn_seq,
                    tool_call_id: Some(tc_id.to_owned()),
                    options,
                    is_elicitation: false,
                    phase: ServerRequestPhase::ReplyDue {
                        reply: QueuedReply::RefuseOrCancelPermission {
                            option_id: None,
                            verdict: DecisionVerdict::Cancelled,
                            source: DecisionSource::Policy,
                            detail: "evaluating".into(),
                            decision_recorded: false,
                        },
                    },
                },
            );
            drive_server_request(cx, ch, &id, ServerRequestEvent::Evaluate { force_ask: false }, now, home.as_deref(), fx)?;
            Ok(())
        }
        "session/elicitation" => {
            let param_sid = params.get("sessionId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
            if ch.antigravity.is_some() && (param_sid.is_none() || param_sid != ch.session_id.as_deref()) {
                return Err(ChannelError::ProtocolViolation { detail: "Antigravity updated an unbound session.".into() });
            }
            if let (Some(bound), Some(sid)) = (&ch.session_id, param_sid)
                && bound != sid
            {
                ch.enqueue_bytes(wire::encode_response_err(ch.wire, &id, -32602, "sessionId does not match bound session"), None)?;
                return Ok(());
            }
            let sid = param_sid.map(str::to_owned).or_else(|| ch.session_id.clone()).unwrap_or_default();
            let phase = if ch.session_id.is_none() || ch.turn.is_none() {
                ServerRequestPhase::ReplyDue {
                    reply: QueuedReply::AnswerElicitation {
                        answer: ElicitationAnswer::Decline,
                        verdict: DecisionVerdict::Declined,
                        source: DecisionSource::Policy,
                        detail: "elicitation outside active turn".into(),
                        decision_recorded: false,
                    },
                }
            } else if ch.turn.as_ref().is_some_and(|t| t.cancelling) {
                ServerRequestPhase::ReplyDue {
                    reply: QueuedReply::AnswerElicitation {
                        answer: ElicitationAnswer::Cancel,
                        verdict: DecisionVerdict::Cancelled,
                        source: DecisionSource::TurnEnded,
                        detail: "cancelled during turn cancellation".into(),
                        decision_recorded: false,
                    },
                }
            } else {
                match permissions::parse_elicitation_form(params) {
                    Ok((message, fields)) => {
                        let ask = cx.new_id();
                        fx.asked(ch.agent, NeedsUser { ask, waits_for: Some(WaitsFor::Question) });
                        ServerRequestPhase::Asking { ask, kind: AskingKind::Elicitation { message, fields, current_field: 0, collected: BTreeMap::new() } }
                    }
                    Err(reason) => ServerRequestPhase::ReplyDue {
                        reply: QueuedReply::AnswerElicitation {
                            answer: ElicitationAnswer::Decline,
                            verdict: DecisionVerdict::Declined,
                            source: DecisionSource::Policy,
                            detail: reason,
                            decision_recorded: false,
                        },
                    },
                }
            };
            ch.server_requests.insert(id, PendingServerRequest { at: now, session_id: sid, turn: turn_seq, tool_call_id: None, options: vec![], is_elicitation: true, phase });
            Ok(())
        }
        _ => {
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
                finish_turn(cx, ch, turn, TurnEnd::Failed, Some(rpc_err.message.clone()), now, fx)?;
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
            ClientRequestKind::SessionNew { cwd } | ClientRequestKind::SessionFork { cwd } => {
                let Some(sid) = result.get("sessionId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
                    return Err(ChannelError::ProtocolViolation { detail: "session response missing sessionId".into() });
                };
                bind_session(ch, sid.to_owned(), (!cwd.trim().is_empty()).then_some(cwd), &result, fx);
                Ok(())
            }
            ClientRequestKind::SessionResume { session_id, cwd } => {
                if ch.antigravity.is_some() && result.get("sessionId").is_some_and(|id| id != &session_id) {
                    return Err(ChannelError::ProtocolViolation { detail: "Antigravity didn't confirm the resumed session id.".into() });
                }
                let sid = result.get("sessionId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).unwrap_or(&session_id).to_owned();
                bind_session(ch, sid, (!cwd.trim().is_empty()).then_some(cwd), &result, fx);
                Ok(())
            }
            ClientRequestKind::SetMode { mode_id } => {
                if ch.antigravity.is_some() {
                    if !result.is_object() || result.get("currentModeId").is_some_and(|id| id != &mode_id) {
                        return Err(ChannelError::ProtocolViolation { detail: "Antigravity didn't confirm the selected mode.".into() });
                    }
                    fx.news.push(News::Response { child: ch.child, agent: ch.agent, method: "session/set_mode".into(), result });
                }
                ch.session_config.apply_mode_update(&mode_id);
                Ok(())
            }
            ClientRequestKind::SetConfigOption { config_id, value } => {
                if let Some(opts) = result.get("configOptions").and_then(Value::as_array) {
                    ch.session_config.apply_config_options(opts);
                    if let Some(selection) = &ch.antigravity {
                        // Mode is confirmed before binding the conversation; only then can we select its model.
                        let cfg = &ch.session_config;
                        let (category, active) = if selection.bound { ("model", &cfg.current_model) } else { ("mode", &cfg.current_mode) };
                        let confirmed = cfg.options.get(&config_id).is_some_and(|opt| opt.category.as_deref().unwrap_or(&config_id) == category && opt.current_value.as_ref() == Some(&value));
                        if !confirmed || active.as_ref() != Some(&value) {
                            return Err(ChannelError::ProtocolViolation { detail: format!("Antigravity selected a different {category}.") });
                        }
                        if !selection.bound {
                            fx.news.push(News::Response { child: ch.child, agent: ch.agent, method: "session/set_config_option".into(), result });
                            return Ok(());
                        }
                        let model = Line::new(&value).map_err(|_| ChannelError::ProtocolViolation { detail: "Invalid model name.".into() })?;
                        fx.seen.push((
                            ch.agent,
                            ch.child,
                            Seen { began: None, conversation: None, facts: vec![Fact::Model(deckhand_protocol::agent::ModelFact { model, provider: None, thinking: None })] },
                        ));
                    }
                } else if ch.antigravity.is_some() {
                    return Err(ChannelError::ProtocolViolation { detail: "Antigravity didn't confirm the selected option.".into() });
                } else {
                    ch.session_config.apply_single_config_value(&config_id, &value);
                }
                Ok(())
            }
            ClientRequestKind::Prompt { turn } => {
                let stop_reason = result.get("stopReason").and_then(Value::as_str);
                let how = if stop_reason == Some("cancelled") || ch.turn.as_ref().is_some_and(|t| t.cancelling) { TurnEnd::Interrupted } else { TurnEnd::Finished };
                finish_turn(cx, ch, turn, how, None, now, fx)
            }
            ClientRequestKind::Authenticate { .. } | ClientRequestKind::Custom { .. } => {
                fx.news.push(News::Response { child: ch.child, agent: ch.agent, method: req.kind.method_name().to_owned(), result });
                Ok(())
            }
        },
    }
}

/// Explicitly replaces session-scoped configuration (`SessionConfig::from_setup`) and `available_commands`
/// on each successful `session/new`, `session/fork`, or `session/resume`.
fn bind_session(ch: &mut Channel, sid: String, session_cwd: Option<String>, result: &Value, fx: &mut SideEffects) {
    ch.session_id = Some(sid.clone());
    ch.session_cwd = session_cwd;
    ch.session_config = SessionConfig::from_setup(result);
    ch.available_commands = ch.early_commands.remove(&sid).unwrap_or_default();
    ch.early_commands.clear();
    ch.early_command_order.clear();
    fx.news.push(News::SessionBound { child: ch.child, agent: ch.agent, session_id: sid });
}

fn finish_turn(cx: &mut Cx<'_>, ch: &mut Channel, turn_seq: u64, how: TurnEnd, error_msg: Option<String>, now: Wall, fx: &mut SideEffects) -> Result<(), ChannelError> {
    flush_stream(cx, ch, now);
    let active = ch.turn.take();
    if let Some(t) = &active {
        ch.last_turn_user_refused = t.user_refused;
    }
    fx.clear_cancel_deadline = Some(ch.child);
    let home = launch::users_have(cx.model, "HOME").map(str::to_owned);
    cancel_all_open_server_requests(cx, ch, now, DecisionSource::TurnEnded, "turn ended", home.as_deref(), fx)?;
    let result_text = active.as_ref().filter(|_| how == TurnEnd::Finished).map(|t| t.last_agent_text.trim()).filter(|s| !s.is_empty()).map(permissions::text);
    if let Some(agy) = &mut ch.antigravity {
        use sha2::{Digest, Sha256};
        agy.last_answer = result_text.as_ref().filter(|_| !ch.last_turn_user_refused).map(|text| Sha256::digest(text.as_str().as_bytes()).into());
    }
    let message = error_msg.as_deref().map(|m| Line::cleaned(&secrets::hidden(m)));
    if let Some(err) = &error_msg {
        ch.chat.push_note(now, err);
    }
    fx.seen.push((ch.agent, ch.child, Seen { began: None, conversation: None, facts: vec![Fact::TurnEnded(TurnEndedFact { how: Some(how), message, result: result_text })] }));
    fx.news.push(News::TurnEnded { child: ch.child, agent: ch.agent, turn: turn_seq, how });
    Ok(())
}

fn cancel_all_open_server_requests(cx: &mut Cx<'_>, ch: &mut Channel, now: Wall, source: DecisionSource, detail: &str, home: Option<&str>, fx: &mut SideEffects) -> Result<(), ChannelError> {
    let ids: Vec<RpcId> = ch.server_requests.keys().cloned().collect();
    for req_id in ids {
        drive_server_request(cx, ch, &req_id, ServerRequestEvent::Cancel { source, detail }, now, home, fx)?;
    }
    Ok(())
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
    flush_stream(cx, &mut ch, now);
    clear_stdout_chunks(cx, child, ch.stdout_partial_chunks);
    ch.stdout_partial_chunks = 0;
    ch.stdout_partial_bytes = 0;
    let had_turn = ch.turn.take();
    let open_asks: Vec<AskId> = std::mem::take(&mut ch.server_requests).into_values().filter_map(|r| r.ask()).collect();
    if ch.native()
        && let Some(turn) = &had_turn
    {
        let why = Err::<(), _>(Refusal::new(ErrorCode::Interrupted, "The app-server stopped."));
        if turn.remote_id.is_none() {
            cx.end_of(&NativeOp::Prompt.key(child, turn.seq), &why);
        }
        if turn.cancelling {
            cx.end_of(&NativeOp::Interrupt.key(child, turn.seq), &why);
        }
    }
    if let Some(err) = &error {
        ch.chat.push_note(now, &format!("ACP channel ended: {err:?}"));
    }
    let antigravity = ch.antigravity.is_some();
    ch.state = ChannelState::Ended { error: error.clone() };
    cx.model[Acp].channels.insert(child, ch);
    cx.model[Acp].stdout_partials.remove(&child);
    cx.model[Acp].stderr_partials.remove(&child);
    cx.model[Acp].stream_buffers.remove(&child);
    cx.model[Acp].verified_dispatch.remove(&child);
    cx.model[Acp].cancel_deadlines.remove(&child);
    cx.model[Acp].path_check_retry.remove(&child);
    cx.model[Acp].paused_input.remove(&child);
    cx.model[Acp].stdin_told.remove(&child);

    for ask in open_asks {
        activity::answered(cx, agent, ask);
    }
    if let Some(turn) = had_turn {
        if antigravity {
            for interrupt in [true, false] {
                cx.end_of::<()>(&super::Antigravity::receipt(child, turn.seq, interrupt), &Err(Refusal::new(ErrorCode::Interrupted, "Antigravity stopped.")));
            }
        }
        let how = if turn.cancelling { TurnEnd::Interrupted } else { TurnEnd::Failed };
        let msg = error.as_ref().map(|e| Line::cleaned(&format!("{e:?}")));
        let _ = activity::saw(cx, agent, child, Seen { began: None, conversation: None, facts: vec![Fact::TurnEnded(TurnEndedFact { how: Some(how), message: msg, result: None })] });
    }
    cx.tell(News::Ended { child, agent, error });
}

/// Drains `ReplyDue` entries, revalidates unaccepted guarded frames before offering byte 0, and hands bytes
/// to `terminal::stdio_input` advancing ONLY the live `stdin_told` cursor.
/// NEVER clears `FrameGuard` and NEVER interprets `terminal::stdio_input` as holder acceptance!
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
    let now = cx.now().wall;
    let home = launch::users_have(cx.model, "HOME").map(str::to_owned);
    let mut mutated = false;
    let mut fx = SideEffects::default();

    // If a cancel notification couldn't fit earlier because outbox was full, try enqueueing it now.
    if ch.turn.as_ref().is_some_and(|t| t.cancelling && t.cancel_frame_pending) && ch.interrupt(cx.model, now) {
        if let Some(t) = ch.turn.as_mut() {
            t.cancel_frame_pending = false;
        }
        mutated = true;
    }

    // Drain any durable `ReplyDue` responses now that outbox may have capacity.
    if drain_due_replies(cx, &mut ch, now, home.as_deref(), &mut fx) {
        mutated = true;
    }
    if fx.fatal_error.is_some() {
        cx.model[Acp].channels.insert(child, ch);
        flush_side_effects(cx, fx);
        return;
    }

    if let Some(selection) = &ch.antigravity
        && ch.outbox.iter().any(|f| matches!(f.guard, Some(FrameGuard::Prompt { .. })))
    {
        let matches = crate::harness::started(cx.model, ch.agent).is_some_and(|it| {
            it.child == ch.child && it.account.as_ref().is_some_and(|a| a.folder == selection.home) && it.conversation.as_ref().map(|id| id.local.as_str()) == ch.session_id.as_deref()
        });
        if !matches {
            end_channel_with(cx, ch, Some(ChannelError::ProtocolViolation { detail: "Antigravity's account or conversation changed before delivery.".into() }));
            launch::end(cx, child);
            return;
        }
    }
    let mut told = cx.model[Acp].stdin_told.get(&child).copied().unwrap_or(ch.stdin_accepted).max(ch.stdin_accepted);

    // Revalidate any unaccepted (`frame.offset >= told && !prefix_confirmed`) guarded prompts right before offering byte 0.
    if ch.outbox.iter().any(|f| f.offset >= told && !f.prefix_confirmed && matches!(f.guard, Some(FrameGuard::Prompt { .. }))) && revalidate_unaccepted_prompts(&mut ch, told, now, &mut fx) {
        mutated = true;
    }

    let to_send: Vec<(u64, Vec<u8>)> = ch
        .outbox
        .iter()
        .filter_map(|frame| {
            if frame.end() <= told {
                return None;
            }
            // Never transmit further bytes of a frame whose request was already marked invalidated!
            if let Some(FrameGuard::ServerReply { request_id }) = &frame.guard
                && ch.server_requests.get(request_id).is_some_and(|r| matches!(r.phase, ServerRequestPhase::AwaitingAcceptance { invalidated: true, .. }))
            {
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
    if blocked {
        clear_verified_dispatch(cx, child);
        if pull_back_unoffered_positive_frames(&mut ch, told, now) {
            mutated = true;
        }
    }

    if ch.stdin_closed && told == ch.stdin_next && ch.server_requests.is_empty() && cx.holder_has_room() {
        let _ = terminal::stdio_close_input(cx, child, told);
    }

    // FrameGuard is intentionally KEPT until holder confirms acceptance via `StdioRecord` (`record.input.accepted`)!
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
        if let Some(sel) = &ch.antigravity {
            assert_eq!(ch.wire, WireMode::JsonRpc2);
            assert!(!sel.bound || ch.session_id.is_some() && sel.model.is_some());
            assert!(sel.last_answer.is_none() || sel.bound && ch.turn.is_none());
        }
        assert!(ch.server_requests.len() <= ACP_PENDING_REQUESTS_MAX, "server_requests exceeds ACP_PENDING_REQUESTS_MAX");
        assert!(ch.client_requests.len() <= ACP_PENDING_REQUESTS_MAX, "client_requests exceeds ACP_PENDING_REQUESTS_MAX");
        assert!(ch.tool_calls.len() <= ACP_TOOL_CALLS_MAX, "tool_calls exceeds ACP_TOOL_CALLS_MAX");
        assert!(ch.chat.items.len() <= ACP_CHAT_ITEMS_MAX, "chat items exceeds ACP_CHAT_ITEMS_MAX");
        assert!(ch.outbox_bytes() <= ACP_OUTBOX_BYTES_MAX, "outbox exceeds ACP_OUTBOX_BYTES_MAX");
        assert!(ch.stdin_accepted <= ch.stdin_next, "stdin_accepted must not exceed stdin_next");
        assert!(ch.early_commands.len() <= ACP_EARLY_COMMANDS_MAX, "early_commands session buckets exceeds ACP_EARLY_COMMANDS_MAX");
        let unique_order: BTreeSet<&String> = ch.early_command_order.iter().collect();
        assert_eq!(unique_order.len(), ch.early_command_order.len(), "early_command_order must not contain duplicates");
        let tail_len = acp.stdout_partials.get(key).map_or(0, RawBytes::len);
        assert!((ch.stdout_partial_bytes as usize).saturating_add(tail_len) <= ACP_LINE_BYTES_MAX, "total stdout partial bytes exceeds ACP_LINE_BYTES_MAX");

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
                assert!(!turn.remote_started || turn.remote_id.is_some(), "a native turn starts only after acknowledgement");
                if let Some(id) = turn.interrupt_request {
                    assert!(ch.native() && turn.cancelling && turn.remote_id.is_some() && !turn.cancel_frame_pending);
                    assert!(ch.client_requests.contains_key(&id) && id != turn.request_id);
                }
                let req = ch.client_requests.get(&turn.request_id).expect("active turn has open client prompt request");
                assert_eq!(req.kind, ClientRequestKind::Prompt { turn: turn.seq }, "turn request kind matches turn seq");
            }
            for (req_id, pending) in &ch.server_requests {
                if let Some(ask) = pending.ask() {
                    assert!(seen_asks.insert(ask), "AskId must be unique across all open ACP requests");
                }
                if let Some(binding) = pending.permission_binding() {
                    assert_eq!(binding.child, *key, "approval binding child matches channel");
                    assert_eq!(&binding.request_id, req_id, "approval binding request_id matches map key");
                    assert!(ch.tool_calls.contains_key(&(binding.session_id.clone(), binding.tool_call_id.clone())), "open permission has durable tool evidence");
                }
                if let ServerRequestPhase::AwaitingAcceptance { frame_end, .. } = &pending.phase {
                    let has_frame = ch.outbox.iter().any(|f| f.end() == *frame_end && matches!(&f.guard, Some(FrameGuard::ServerReply { request_id }) if request_id == req_id));
                    assert!(has_frame, "AwaitingAcceptance request {req_id:?} must have matching frame in outbox");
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
            assert!(acp.stream_buffers.get(key).is_none(), "ended channel cannot retain live stream buffer");
            assert!(acp.verified_dispatch.get(key).is_none(), "ended channel cannot retain live verified dispatch");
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
    for (child, buf) in acp.stream_buffers.iter() {
        assert!(acp.channels.get(child).is_some_and(Channel::is_open), "stream_buffers belongs to an open channel");
        assert!(buf.raw_pending.len() <= STREAM_RAW_PENDING_MAX, "live raw_pending exceeds STREAM_RAW_PENDING_MAX");
        assert!(buf.raw_context.len() <= STREAM_RAW_CONTEXT_MAX, "live raw_context exceeds STREAM_RAW_CONTEXT_MAX");
    }
    for (child, _) in acp.verified_dispatch.iter() {
        assert!(acp.channels.get(child).is_some_and(Channel::is_open), "verified_dispatch belongs to an open channel");
    }
    for (child, _) in acp.cancel_deadlines.iter() {
        let ch = acp.channels.get(child).expect("cancel_deadline belongs to a channel");
        assert!(ch.is_open() && ch.turn.as_ref().is_some_and(|t| t.cancelling), "cancel_deadline requires open cancelling turn");
    }
    for (child, _) in acp.paused_input.iter() {
        assert!(acp.channels.get(child).is_some_and(Channel::is_open), "paused_input belongs to an open channel");
    }
}
