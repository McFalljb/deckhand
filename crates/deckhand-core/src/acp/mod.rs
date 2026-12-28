//! Shared ACP (Agent Client Protocol) client: durable per-child stdio channel (`Kept`), raw-byte framing,
//! bidirectional JSON-RPC 2.0 requests, accumulated tool-call evidence & bound approvals, cancellation with 10 s grace,
//! `ViewName::Chat`, and `agent.interrupt`.

mod channel;
mod chat;
mod evidence;
mod framing;
mod interrupt;
mod permissions;
#[cfg(test)]
pub(crate) mod proofs;
mod wire;

use std::collections::BTreeMap;

use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_protocol::{
    agent::TurnEnd,
    error::Refusal,
    id::{AgentId, AskId},
    text::Text,
};
use serde_json::Value;

pub use channel::{
    ActiveTurn, Channel, ChannelState, ClientRequestKind, FrameGuard, HandshakeState, OutgoingRequest, QueuedFrame, SendGuard, answer_elicitation, approve_permission, can_auto_continue, cancel_turn,
    channel, channel_of_agent, close, continue_session, decline_permission, fail, in_confirmations, open, send_authenticate, send_custom_request, send_initialize, send_prompt, send_session_fork,
    send_session_new, send_session_resume, send_set_config_option, send_set_mode, set_policy,
};
pub(crate) use channel::{NativeOp, NativeRun, cancel_native, open_native, send_native_prompt};
pub use chat::{ChatLog, StreamRedactor, StreamSuppress, chat};
pub use evidence::{ActionFingerprint, ToolEvidence};
pub(crate) use framing::IncomingMessage;
pub use framing::RawBytes;

/// A native dialect translates *before* the next line, in the unit that stores this line's offset.
pub(crate) struct Dialect {
    pub translate: fn(&Model, &mut Channel, IncomingMessage, deckhand_protocol::text::Wall) -> Result<Native, ChannelError>,
    pub interrupt: fn(&mut Channel, deckhand_protocol::text::Wall) -> bool,
}
pub(crate) enum Native {
    Message(IncomingMessage),
    Bound(deckhand_protocol::activity::Seen),
    Final(String),
    Finished(TurnEnd),
    Accepted(NativeOp),
    Handled,
}
pub use permissions::{
    ApprovalBinding, AskingKind, BindingMismatch, CheckPurpose, DecisionRecord, DecisionSource, DecisionVerdict, ElicitationAnswer, ElicitationField, ElicitationFieldType, PendingServerRequest,
    PermissionMode, PermissionOption, PermissionPolicy, QueuedReply, ResolutionPolicyKey, ServerRequestPhase, VerificationKey,
};
pub use wire::{
    AUTH_REQUIRED_CODE, ChannelError, ClientInfo, ConfigOptionState, InitializeReply, METHOD_NOT_FOUND_CODE, PROTOCOL_EXCEPTIONS, ProtocolException, RESOURCE_NOT_FOUND_CODE, RpcError, RpcId,
    SIGN_IN_PREFIX, SessionConfig, WireMode, initialize_params, is_sign_in_error, parse_initialize_reply, parse_version, sign_in_link,
};

use crate::{
    activity,
    engine::{Cx, Now},
    harness, launch,
    model::{self, Domain, Model, place::Place, rows::state},
    terminal,
};

/// The choices of a native Antigravity start stay with its pipe, not with the current settings.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Antigravity {
    pub home: Place,
    pub profile: harness::SharedAccount,
    pub cli: Place,
    pub parent: Option<(String, harness::Retained)>,
    pub fork: bool,
    pub model: Option<String>,
    pub bound: bool,
    pub last_answer: Option<[u8; 32]>,
}

impl Antigravity {
    /// A late acceptance from an old program or its previous turn cannot satisfy another wait.
    pub fn receipt(child: ChildKey, turn: u64, interrupt: bool) -> String {
        format!("antigravity:{}:{turn}:{interrupt}", child.get())
    }
}

/// Unknown records must not be mistaken for an absent previous writer.
pub fn native_channels(model: &Model) -> Result<impl Iterator<Item = &Channel>, Refusal> {
    let all = &model[Acp].channels;
    if all.has_unread() {
        return Err(Refusal::new(deckhand_protocol::error::ErrorCode::CoreOutdated, "Deckhand can't read all native conversation records."));
    }
    Ok(all.iter().map(|(_, ch)| ch))
}

pub fn select(cx: &mut Cx<'_>, child: ChildKey, selection: Antigravity) {
    let ch = cx.model[Acp].channels.change(&child).expect("opened this child");
    assert!(ch.antigravity.is_none() && ch.handshake == HandshakeState::Idle);
    ch.antigravity = Some(selection);
}

pub fn confirmed(cx: &mut Cx<'_>, child: ChildKey, model: String) {
    let ch = cx.model[Acp].channels.change(&child).expect("opened this child");
    let sel = ch.antigravity.as_mut().expect("Antigravity session");
    assert!(ch.session_id.is_some() && !sel.bound);
    sel.bound = true;
    sel.model = Some(model);
}

state! {
    pub struct Acp {
        /// One durable native-channel record per holder child.
        channels: Kept<ChildKey, Channel> = "acp_channels",
        /// Durable spilled chunks of an in-progress stdout line exceeding the holder spill threshold (256 KiB),
        /// allowing lines up to `ACP_LINE_BYTES_MAX` (16 MiB) without deadlocking holder `OUTPUT_HELD_MAX` (1 MiB).
        stdout_chunks: Far<(ChildKey, u32), RawBytes> = "far/acp_partial",
        /// Unspilled tail of an incomplete stdout line (undoable `Live` so closing an agent tab never violates `can_undo()`).
        stdout_partials: Live<ChildKey, RawBytes>,
        /// Raw-byte partial stderr line buffer (undoable `Live`).
        stderr_partials: Live<ChildKey, RawBytes>,
        /// Bounded raw streaming redaction boundary per logical agent/thought stream (`Live` only: NEVER enters `Kept`, views, or logs).
        stream_buffers: Live<ChildKey, StreamRedactor>,
        /// Ephemeral, one-shot disk verification clearance valid ONLY for the immediate dispatch attempt (`Live` only: NEVER persisted).
        verified_dispatch: Live<ChildKey, BTreeMap<RpcId, VerificationKey>>,
        /// Children whose stdin is paused after holder `InputFull`/`Gap`; sibling agents continue unaffected.
        paused_input: Live<ChildKey, ()>,
        /// Live transport cursor: highest stdin byte offset offered to the holder over the current link (NOT durable acceptance).
        stdin_told: Live<ChildKey, u64>,
        /// Interrupts that settled before their caller could register its waiter. Drained on the next turn.
        settled_interrupts: Live<(ChildKey, u64), Result<(), Refusal>>,
        /// Monotonic cancel-grace deadlines for active `session/cancel` notifications.
        cancel_deadlines: Live<ChildKey, Moment>,
        /// Retry deadline when `Pool::Files` is temporarily full during permission symlink verification.
        path_check_retry: Live<ChildKey, Moment>,
    }
}

/// Lifecycle news emitted by the shared ACP client for adapters above (`agents`, `acp_harness`).
#[derive(Debug, Clone)]
pub enum News {
    Initialized { child: ChildKey, agent: AgentId, reply: InitializeReply },
    SessionBound { child: ChildKey, agent: AgentId, session_id: String },
    TurnEnded { child: ChildKey, agent: AgentId, turn: u64, how: TurnEnd },
    Response { child: ChildKey, agent: AgentId, method: String, result: Value },
    RequestFailed { child: ChildKey, agent: AgentId, method: String, error: RpcError },
    Ended { child: ChildKey, agent: AgentId, error: Option<ChannelError> },
}

/// Connects `ask.answer` in `activity` to open ACP permissions, questions, and elicitations.
pub struct Asks;

impl activity::AskHandler for Asks {
    fn answer(&self, cx: &mut Cx<'_>, ask: AskId, chosen: Vec<u32>, text: Option<Text>) -> Option<Result<(), Refusal>> {
        channel::answer_ask(cx, ask, chosen, text)
    }
}

impl Domain for Acp {
    fn start(cx: &mut Cx<'_>) {
        channel::start(cx);
    }

    fn next(model: &Model, now: Now) -> Option<Moment> {
        if model[Acp].settled_interrupts.is_empty() { channel::next(model) } else { Some(now.mono) }
    }

    fn due(cx: &mut Cx<'_>) {
        channel::due(cx);
    }

    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        if let Some(t) = news.of::<terminal::News>() {
            match t {
                terminal::News::StdioOutput { child, offset, bytes } => channel::on_stdio_output(cx, *child, *offset, bytes),
                terminal::News::StdioErrors { child, offset, bytes } => channel::on_stdio_errors(cx, *child, *offset, bytes),
                terminal::News::StdioRecord { child, record } => channel::on_stdio_record(cx, *child, record),
                terminal::News::Refused { child, code } => channel::on_refused(cx, *child, *code),
                terminal::News::HolderGone => channel::on_holder_gone(cx),
                terminal::News::HolderHasRoom => channel::on_holder_has_room(cx),
                terminal::News::Exited { child, .. } => channel::on_child_over(cx, *child),
                _ => {}
            }
            return;
        }
        if let Some(l) = news.of::<launch::News>() {
            match l {
                launch::News::Over { child, .. } | launch::News::Failed { child, .. } => channel::on_child_over(cx, *child),
                _ => {}
            }
            return;
        }
        if let Some(activity::News::Gone(agent)) = news.of() {
            channel::on_agent_gone(cx, *agent);
        }
    }

    fn check(model: &Model) {
        channel::check(model);
    }
}
