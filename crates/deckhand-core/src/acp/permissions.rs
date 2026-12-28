//! ACP permission judging, unified 5-phase server-request lifecycle, bounded completeness inspection,
//! approval binding, question disambiguation, credential & command guards, and form elicitation handling.

use std::collections::BTreeMap;

use deckhand_files::{credentials, secrets};
use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    command::agents::{AskOption, OPTIONS_MAX},
    id::AskId,
    text::{Line, Text, Wall},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    evidence::{ActionFingerprint, ToolEvidence, clean_one_line},
    wire::{self, RpcId},
};
use crate::limits::ACP_TOOL_PATHS_MAX;

const SECRET_DIRS: &[&str] =
    &[".ssh", ".aws", ".gnupg", ".kube", ".docker", ".git", ".password-store", ".config/gh", "library/keychains", ".pi/agent/intercom", "antigravity-acp", "mcp-oauth-config", "mcp-secrets"];
const EXTRA_SIGN_IN_NAMES: &[&str] = &["oauth.json", "mcp-auth.json", "models-store.json"];
const COMMAND_MAX_BYTES: usize = 16 * 1024;
const COMMAND_MAX_WORDS: usize = 256;

/// Automatic permission policy for an ACP channel.
/// Note: unknown actions are NEVER auto-allowed under any mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionMode {
    /// Ask the user for every non-forbidden action.
    #[default]
    Ask,
    /// Auto-allow known non-secret actions (within `work_dir` when configured) using `allow_once` only.
    AllowKnown,
    /// Auto-allow known non-secret read-only actions (`read`, `search`, `fetch`, `think`) and refuse mutations/executions/unknowns.
    ReadOnly,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionPolicy {
    #[serde(default)]
    pub mode: PermissionMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_dir: Option<String>,
    /// Optional command substrings blocked by policy guardrails (hard-refused even in `Ask` or `AllowKnown` mode).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_commands: Vec<String>,
}

/// Snapshot of policy & path-resolution inputs bound to a disk verification result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolutionPolicyKey {
    pub mode: PermissionMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_commands: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<String>,
}

impl ResolutionPolicyKey {
    pub fn from_inputs(policy: &PermissionPolicy, session_cwd: Option<&str>, home: Option<&str>) -> Self {
        Self { mode: policy.mode, work_dir: policy.work_dir.clone(), blocked_commands: policy.blocked_commands.clone(), session_cwd: session_cwd.map(str::to_owned), home: home.map(str::to_owned) }
    }
}

/// Exact key binding a `CheckPermissionPaths` disk verification worker to one specific
/// `(child, session, active turn, RPC id, tool id, action_rev, policy/resolution inputs, worker generation)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationKey {
    pub child: ChildKey,
    pub session_id: String,
    pub turn: u64,
    pub request_id: RpcId,
    pub tool_call_id: String,
    pub action_rev: u64,
    pub policy_key: ResolutionPolicyKey,
    pub generation: u64,
}

impl VerificationKey {
    /// Checks whether all non-generation inputs match (used to verify live one-shot dispatch clearance).
    pub fn matches_inputs(&self, other: &Self) -> bool {
        self.action_rev >= 1
            && self.child == other.child
            && self.session_id == other.session_id
            && self.turn == other.turn
            && self.request_id == other.request_id
            && self.tool_call_id == other.tool_call_id
            && self.action_rev == other.action_rev
            && self.policy_key == other.policy_key
    }
}

/// One option offered in an ACP `session/request_permission` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionOption {
    pub option_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

/// What a permission approval is bound to. Every field (including durable `action_rev`) is rechecked before dispatching `allow_once`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalBinding {
    pub child: ChildKey,
    pub session_id: String,
    pub turn: u64,
    pub request_id: RpcId,
    pub tool_call_id: String,
    /// Durable action revision (`>= 1` for verified bindings; `0` indicates legacy unverified persisted state).
    #[serde(default)]
    pub action_rev: u64,
    /// Only `allow_once` is ever stored here; `allow_always` is never selected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_once_option: Option<String>,
    /// Only `reject_once` is ever stored here; `reject_always` is never selected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reject_once_option: Option<String>,
    pub displayed_action: String,
    pub fingerprint: ActionFingerprint,
}

/// One field parsed from a `session/elicitation` form schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ElicitationField {
    pub name: String,
    pub field_type: ElicitationFieldType,
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enum_values: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enum_labels: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElicitationFieldType {
    String,
    Integer,
    Number,
    Boolean,
}

/// An elicitation response action (`accept`, `decline`, or `cancel`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ElicitationAnswer {
    Accept { content: BTreeMap<String, Value> },
    Decline,
    Cancel,
}

/// Why a `Checking` phase is running `CheckPermissionPaths`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "purpose", rename_all = "snake_case")]
pub enum CheckPurpose {
    /// Initial (or re-evaluated) policy check before auto-allowing or opening a user dialog.
    InitialEvaluate {
        #[serde(default)]
        force_ask: bool,
    },
    /// Mandatory pre-dispatch disk verification before offering byte 0 of a positive `allow_once` reply
    /// (for manual approval, or after pause/retry/restart/outbox-block).
    ApproveDispatch { binding: Box<ApprovalBinding>, option_id: String, source: DecisionSource, detail: String },
}

/// What user dialog is currently displayed in `Asking` phase.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ask_kind", rename_all = "snake_case")]
pub enum AskingKind {
    Permission {
        binding: ApprovalBinding,
    },
    Question {
        prompt: String,
        /// `(option_id, disambiguated_label)` in server order (stripped of `allow_always`/`reject_always`).
        options: Vec<(String, String)>,
        #[serde(default)]
        action_rev: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fingerprint: Option<ActionFingerprint>,
    },
    Elicitation {
        message: String,
        fields: Vec<ElicitationField>,
        #[serde(default)]
        current_field: usize,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        collected: BTreeMap<String, Value>,
    },
}

/// A decided server-request response waiting in `ReplyDue` or `AwaitingAcceptance`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "reply_kind", rename_all = "snake_case")]
pub enum QueuedReply {
    /// Positive `allow_once` permission reply (MUST pass fresh disk verification before offering byte 0).
    ApprovePermission { binding: ApprovalBinding, option_id: String, source: DecisionSource, detail: String },
    /// Negative permission/question reply (`reject_once` or `cancelled`).
    RefuseOrCancelPermission {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        option_id: Option<String>,
        verdict: DecisionVerdict,
        source: DecisionSource,
        detail: String,
        #[serde(default)]
        decision_recorded: bool,
    },
    /// Positive question answer bound to `(session_id, turn, tool_call_id, action_rev, fingerprint)`.
    AnswerQuestion { option_id: String, label: String, action_rev: u64, fingerprint: ActionFingerprint },
    /// Elicitation response (`Accept`, `Decline`, or `Cancel`).
    AnswerElicitation {
        answer: ElicitationAnswer,
        verdict: DecisionVerdict,
        source: DecisionSource,
        detail: String,
        #[serde(default)]
        decision_recorded: bool,
    },
}

impl QueuedReply {
    pub fn is_positive(&self) -> bool {
        matches!(self, Self::ApprovePermission { .. } | Self::AnswerQuestion { .. })
    }

    pub fn decision_recorded(&self) -> bool {
        match self {
            Self::ApprovePermission { .. } | Self::AnswerQuestion { .. } => false,
            Self::RefuseOrCancelPermission { decision_recorded, .. } | Self::AnswerElicitation { decision_recorded, .. } => *decision_recorded,
        }
    }

    pub fn to_decision_record(&self, request_id: RpcId, session_id: String, turn: u64, tool_call_id: Option<String>, at: Wall) -> DecisionRecord {
        match self {
            Self::ApprovePermission { option_id, source, detail, .. } => {
                DecisionRecord { request_id, session_id, turn, tool_call_id, verdict: DecisionVerdict::ApprovedOnce, source: *source, option_id: Some(option_id.clone()), detail: detail.clone(), at }
            }
            Self::RefuseOrCancelPermission { option_id, verdict, source, detail, .. } => {
                DecisionRecord { request_id, session_id, turn, tool_call_id, verdict: *verdict, source: *source, option_id: option_id.clone(), detail: detail.clone(), at }
            }
            Self::AnswerQuestion { option_id, label, .. } => DecisionRecord {
                request_id,
                session_id,
                turn,
                tool_call_id,
                verdict: DecisionVerdict::Answered,
                source: DecisionSource::User,
                option_id: Some(option_id.clone()),
                detail: label.clone(),
                at,
            },
            Self::AnswerElicitation { verdict, source, detail, .. } => {
                DecisionRecord { request_id, session_id, turn, tool_call_id: None, verdict: *verdict, source: *source, option_id: None, detail: detail.clone(), at }
            }
        }
    }
}

/// Encodes ANY `QueuedReply` into its wire JSON-RPC response line (single source of truth for response framing).
pub(super) fn encode_queued_reply(ch: &super::Channel, request_id: &RpcId, reply: &QueuedReply) -> Vec<u8> {
    let wire = ch.wire;
    if ch.native.is_some() {
        let decision = match reply {
            QueuedReply::ApprovePermission { option_id, .. } => option_id.as_str(),
            QueuedReply::RefuseOrCancelPermission { option_id: Some(id), .. } => id.as_str(),
            _ => "cancel",
        };
        return wire::encode_response_ok(wire, request_id, &json!({"decision":decision}));
    }
    let result = match reply {
        QueuedReply::ApprovePermission { option_id, .. } | QueuedReply::AnswerQuestion { option_id, .. } => permission_selected_result(option_id),
        QueuedReply::RefuseOrCancelPermission { option_id, .. } => option_id.as_deref().map(permission_selected_result).unwrap_or_else(permission_cancelled_result),
        QueuedReply::AnswerElicitation { answer, .. } => elicitation_result(answer),
    };
    wire::encode_response_ok(wire, request_id, &result)
}

/// Phase in the unified 5-phase lifecycle (`Checking -> Asking -> ReplyDue -> AwaitingAcceptance -> Complete`).
/// (`Complete` is terminal and removes the entry from `Channel::server_requests`.)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum ServerRequestPhase {
    Checking {
        generation: u64,
        purpose: CheckPurpose,
        check_key: VerificationKey,
    },
    Asking {
        ask: AskId,
        kind: AskingKind,
    },
    ReplyDue {
        reply: QueuedReply,
    },
    AwaitingAcceptance {
        reply: QueuedReply,
        frame_offset: u64,
        frame_end: u64,
        /// Set if an invalidation arrived while bytes were already in flight to holder before `StdioRecord` confirmed offset.
        #[serde(default)]
        invalidated: bool,
    },
}

/// One durable server -> client request owner (`Checking -> Asking -> ReplyDue -> AwaitingAcceptance -> Complete`).
/// Retains the original safe options offered by the server so options are never reconstructed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "PendingServerRequestWire")]
pub struct PendingServerRequest {
    pub at: Wall,
    pub session_id: String,
    #[serde(default)]
    pub turn: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// Original options offered by the server (never reconstructed at runtime).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<PermissionOption>,
    /// True if this request is an elicitation (rather than a permission/question).
    #[serde(default)]
    pub is_elicitation: bool,
    pub phase: ServerRequestPhase,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum PendingServerRequestWire {
    Current {
        at: Wall,
        session_id: String,
        #[serde(default)]
        turn: u64,
        #[serde(default)]
        tool_call_id: Option<String>,
        #[serde(default)]
        options: Vec<PermissionOption>,
        #[serde(default)]
        is_elicitation: bool,
        phase: Box<ServerRequestPhase>,
    },
    Legacy(Box<LegacyPendingServerRequest>),
}

/// Deserializer compatibility for legacy `Kept` rows (e.g. `stored/acp_channels.jsonl`) written before the 5-phase lifecycle.
/// Legacy bindings carry `action_rev == 0` and are ALWAYS treated as unverified and rechecked on recovery.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum LegacyPendingServerRequest {
    Checking {
        at: Wall,
        binding: ApprovalBinding,
        #[serde(default)]
        options: Vec<PermissionOption>,
        #[serde(default)]
        generation: u64,
        #[serde(default)]
        force_ask: bool,
    },
    Permission {
        ask: AskId,
        at: Wall,
        binding: ApprovalBinding,
    },
    Question {
        ask: AskId,
        at: Wall,
        session_id: String,
        #[serde(default)]
        turn: u64,
        tool_call_id: String,
        prompt: String,
        options: Vec<(String, String)>,
        #[serde(default)]
        raw_options: Vec<PermissionOption>,
        #[serde(default)]
        fingerprint: Option<ActionFingerprint>,
    },
    Elicitation {
        ask: AskId,
        at: Wall,
        session_id: String,
        message: String,
        fields: Vec<ElicitationField>,
        #[serde(default)]
        current_field: usize,
        #[serde(default)]
        collected: BTreeMap<String, Value>,
    },
}

impl From<PendingServerRequestWire> for PendingServerRequest {
    fn from(wire: PendingServerRequestWire) -> Self {
        match wire {
            PendingServerRequestWire::Current { at, session_id, turn, tool_call_id, options, is_elicitation, phase } => {
                Self { at, session_id, turn, tool_call_id, options, is_elicitation, phase: *phase }
            }
            PendingServerRequestWire::Legacy(legacy) => match *legacy {
                LegacyPendingServerRequest::Checking { at, mut binding, options, generation, force_ask } => {
                    binding.action_rev = 0; // force unverified recheck on recovery
                    let session_id = binding.session_id.clone();
                    let turn = binding.turn;
                    let tool_call_id = binding.tool_call_id.clone();
                    let check_key = VerificationKey {
                        child: binding.child,
                        session_id: session_id.clone(),
                        turn,
                        request_id: binding.request_id.clone(),
                        tool_call_id: tool_call_id.clone(),
                        action_rev: 0,
                        policy_key: ResolutionPolicyKey { mode: PermissionMode::Ask, work_dir: None, blocked_commands: vec![], session_cwd: None, home: None },
                        generation,
                    };
                    Self {
                        at,
                        session_id,
                        turn,
                        tool_call_id: Some(tool_call_id),
                        options,
                        is_elicitation: false,
                        phase: ServerRequestPhase::Checking { generation, purpose: CheckPurpose::InitialEvaluate { force_ask }, check_key },
                    }
                }
                LegacyPendingServerRequest::Permission { ask, at, mut binding } => {
                    binding.action_rev = 0; // legacy binding has no trustworthy revision state -> recheck on recovery!
                    let mut opts = vec![];
                    if let Some(id) = &binding.allow_once_option {
                        opts.push(PermissionOption { option_id: id.clone(), name: "Allow once".into(), kind: Some("allow_once".into()) });
                    }
                    if let Some(id) = &binding.reject_once_option {
                        opts.push(PermissionOption { option_id: id.clone(), name: "Refuse".into(), kind: Some("reject_once".into()) });
                    }
                    Self {
                        at,
                        session_id: binding.session_id.clone(),
                        turn: binding.turn,
                        tool_call_id: Some(binding.tool_call_id.clone()),
                        options: opts,
                        is_elicitation: false,
                        phase: ServerRequestPhase::Asking { ask, kind: AskingKind::Permission { binding } },
                    }
                }
                LegacyPendingServerRequest::Question { ask, at, session_id, turn, tool_call_id, prompt, options, raw_options, fingerprint } => {
                    let stored_options =
                        if !raw_options.is_empty() { raw_options } else { options.iter().map(|(id, name)| PermissionOption { option_id: id.clone(), name: name.clone(), kind: None }).collect() };
                    Self {
                        at,
                        session_id,
                        turn,
                        tool_call_id: Some(tool_call_id),
                        options: stored_options,
                        is_elicitation: false,
                        phase: ServerRequestPhase::Asking { ask, kind: AskingKind::Question { prompt, options, action_rev: 0, fingerprint } },
                    }
                }
                LegacyPendingServerRequest::Elicitation { ask, at, session_id, message, fields, current_field, collected } => Self {
                    at,
                    session_id,
                    turn: 0,
                    tool_call_id: None,
                    options: vec![],
                    is_elicitation: true,
                    phase: ServerRequestPhase::Asking { ask, kind: AskingKind::Elicitation { message, fields, current_field, collected } },
                },
            },
        }
    }
}

impl PendingServerRequest {
    pub fn ask(&self) -> Option<AskId> {
        match &self.phase {
            ServerRequestPhase::Asking { ask, .. } => Some(*ask),
            _ => None,
        }
    }

    pub fn at(&self) -> Wall {
        self.at
    }

    pub fn permission_binding(&self) -> Option<&ApprovalBinding> {
        match &self.phase {
            ServerRequestPhase::Asking { kind: AskingKind::Permission { binding }, .. } => Some(binding),
            ServerRequestPhase::Checking { purpose: CheckPurpose::ApproveDispatch { binding, .. }, .. } => Some(binding),
            ServerRequestPhase::ReplyDue { reply: QueuedReply::ApprovePermission { binding, .. } }
            | ServerRequestPhase::AwaitingAcceptance { reply: QueuedReply::ApprovePermission { binding, .. }, .. } => Some(binding),
            _ => None,
        }
    }

    /// True if this request carries a legacy/unverified revision (`action_rev == 0`) that must be rechecked on recovery.
    pub fn is_legacy_unverified(&self) -> bool {
        match &self.phase {
            ServerRequestPhase::Asking { kind: AskingKind::Permission { binding }, .. } => binding.action_rev == 0,
            ServerRequestPhase::Asking { kind: AskingKind::Question { action_rev, .. }, .. } => *action_rev == 0,
            ServerRequestPhase::Checking { check_key, .. } => check_key.action_rev == 0,
            ServerRequestPhase::ReplyDue { reply: QueuedReply::ApprovePermission { binding, .. } }
            | ServerRequestPhase::AwaitingAcceptance { reply: QueuedReply::ApprovePermission { binding, .. }, .. } => binding.action_rev == 0,
            ServerRequestPhase::ReplyDue { reply: QueuedReply::AnswerQuestion { action_rev, .. } }
            | ServerRequestPhase::AwaitingAcceptance { reply: QueuedReply::AnswerQuestion { action_rev, .. }, .. } => *action_rev == 0,
            _ => false,
        }
    }

    pub fn question_text(&self) -> String {
        match &self.phase {
            ServerRequestPhase::Asking { kind: AskingKind::Permission { binding }, .. } => format!("Allow tool call? {}", binding.displayed_action),
            ServerRequestPhase::Asking { kind: AskingKind::Question { prompt, .. }, .. } => prompt.clone(),
            ServerRequestPhase::Asking { kind: AskingKind::Elicitation { message, fields, current_field, .. }, .. } => {
                if let Some(field) = fields.get(*current_field) {
                    let label = field.title.as_deref().unwrap_or(&field.name);
                    if fields.len() > 1 { format!("{message} ({}/{}: {label})", current_field + 1, fields.len()) } else { format!("{message} ({label})") }
                } else {
                    message.clone()
                }
            }
            _ => String::new(),
        }
    }

    pub fn ask_options(&self) -> (Vec<AskOption>, bool) {
        match &self.phase {
            ServerRequestPhase::Asking { kind: AskingKind::Permission { binding }, .. } => {
                let mut opts = vec![];
                if binding.allow_once_option.is_some() {
                    opts.push(AskOption { label: line("Allow once"), about: None });
                }
                opts.push(AskOption { label: line("Refuse"), about: None });
                (opts, false)
            }
            ServerRequestPhase::Asking { kind: AskingKind::Question { options, .. }, .. } => {
                let opts = options.iter().take(OPTIONS_MAX).map(|(_, label)| AskOption { label: line(label), about: None }).collect();
                (opts, false)
            }
            ServerRequestPhase::Asking { kind: AskingKind::Elicitation { fields, current_field, .. }, .. } => {
                let Some(field) = fields.get(*current_field) else {
                    return (vec![], true);
                };
                if field.field_type == ElicitationFieldType::Boolean {
                    (vec![AskOption { label: line("Yes"), about: None }, AskOption { label: line("No"), about: None }], false)
                } else if !field.enum_values.is_empty() {
                    let labels = if field.enum_labels.len() == field.enum_values.len() { &field.enum_labels } else { &field.enum_values };
                    let opts = labels.iter().take(OPTIONS_MAX).map(|v| AskOption { label: line(v), about: None }).collect();
                    (opts, false)
                } else {
                    (vec![], true)
                }
            }
            _ => (vec![], false),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionVerdict {
    ApprovedOnce,
    Refused,
    Cancelled,
    Answered,
    Elicited,
    Declined,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionSource {
    Policy,
    User,
    TurnEnded,
}

/// Durable record of a permission, question, or elicitation decision.
/// Sibling approvals NEVER remove or overwrite an earlier refusal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionRecord {
    pub request_id: RpcId,
    pub session_id: String,
    pub turn: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    pub verdict: DecisionVerdict,
    pub source: DecisionSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option_id: Option<String>,
    pub detail: String,
    pub at: Wall,
}

/// Single bounded inspection result shared by lexical policy AND on-disk symlink verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum InspectionOutcome {
    /// Every path operand and explicit path resolved cleanly within limits and passed lexical credential/guardrail rules.
    Complete { resolved_paths: Vec<String> },
    /// Unconditional hard refusal: forbidden kind, credential path, blocked command, malformed URL/path,
    /// unsupported shell expansion/substitution/composition, ambiguous option/path encoding, unknown command/operand semantics,
    /// unresolved base/HOME, or path-limit overflow. NEVER downgraded to a manual ask.
    Refused { reason: String },
}

/// Outcome of evaluating a permission request against accumulated evidence, policy, and the single inspection result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PolicyDecision {
    /// Auto-allow using this `allow_once` option id (still requires fresh disk verification when `resolved_paths` is non-empty).
    AutoAllow { binding: Box<ApprovalBinding>, option_id: String, detail: String, resolved_paths: Vec<String> },
    /// Auto-refuse immediately (hard refusal, missing `allow_once`, or `ReadOnly` mutation).
    AutoRefuse { option_id: Option<String>, detail: String },
    /// Ask the user with this bound approval (still requires disk verification first when `resolved_paths` is non-empty).
    AskUser { binding: Box<ApprovalBinding>, resolved_paths: Vec<String> },
}

/// Extracts `options` from a `session/request_permission` params object.
pub(super) fn parse_permission_options(params: &Value) -> Vec<PermissionOption> {
    let Some(arr) = params.get("options").and_then(Value::as_array) else { return vec![] };
    arr.iter()
        .filter_map(|opt| {
            let option_id = opt.get("optionId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())?.to_owned();
            let name = opt.get("name").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).unwrap_or(&option_id).to_owned();
            let kind = opt.get("kind").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
            Some(PermissionOption { option_id, name, kind })
        })
        .collect()
}

/// Strips standing approval/rejection options (`allow_always`, `reject_always`) from question choices.
pub(super) fn filter_question_options(options: &[PermissionOption]) -> Vec<PermissionOption> {
    options.iter().filter(|o| !matches!(o.kind.as_deref(), Some("allow_always" | "reject_always"))).cloned().collect()
}

/// Finds the `allow_once` option id. NEVER returns `allow_always`.
pub(super) fn pick_allow_once(options: &[PermissionOption]) -> Option<String> {
    options.iter().find(|o| o.kind.as_deref() == Some("allow_once")).map(|o| o.option_id.clone())
}

/// Finds ONLY the `reject_once` option id. NEVER falls back to `reject_always` (caller sends `cancelled` when `None`).
pub(super) fn pick_reject_once(options: &[PermissionOption]) -> Option<String> {
    options.iter().find(|o| o.kind.as_deref() == Some("reject_once")).map(|o| o.option_id.clone())
}

/// Disambiguates duplicate option labels by appending ` (1)`, ` (2)`, etc.
pub(super) fn disambiguate_options(options: &[PermissionOption]) -> Vec<(String, String)> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let cleaned: Vec<(String, String)> = options.iter().map(|o| (o.option_id.clone(), clean_one_line(&secrets::hidden(&o.name), 120))).collect();
    for (_, label) in &cleaned {
        *counts.entry(label.clone()).or_insert(0) += 1;
    }
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    cleaned
        .into_iter()
        .map(|(id, label)| {
            if counts.get(&label).copied().unwrap_or(0) > 1 {
                let n = seen.entry(label.clone()).or_insert(0);
                *n += 1;
                (id, format!("{label} ({n})"))
            } else {
                (id, label)
            }
        })
        .collect()
}

/// Single bounded inspection of `evidence` shared by lexical policy AND on-disk symlink verification.
///
/// - Enforces hard refusals (`switch_mode`, credential paths, overflow/malformed paths, blocked command guardrails).
/// - Accepts ONLY a deliberately small literal command grammar with unambiguous executable/operand semantics.
/// - Inspects EVERY possible filename operand including bare names and ordinary relative filenames.
/// - Refuses unsupported expansion, substitutions, shell composition, ambiguous option/path encodings,
///   unknown operand semantics, unresolved bases, missing `HOME`, and overflow past `ACP_TOOL_PATHS_MAX`.
pub(super) fn inspect_evidence(evidence: &ToolEvidence, policy: &PermissionPolicy, session_cwd: Option<&str>, home: Option<&str>) -> InspectionOutcome {
    if evidence.effective_kind() == Some("switch_mode") {
        return InspectionOutcome::Refused { reason: "mode switches are not allowed".into() };
    }
    if evidence.saw_credential_path {
        let detail = evidence.credential_path_detail.as_deref().map(|p| clean_one_line(p, 120)).unwrap_or_else(|| "protected path".into());
        return InspectionOutcome::Refused { reason: format!("credential path refused: {detail}") };
    }
    if !evidence.paths_complete {
        return InspectionOutcome::Refused { reason: "incomplete or overflowed tool paths refused".into() };
    }

    // Resolve base directories for relative paths (NEVER fabricate HOME).
    let bases = match resolve_bases(evidence.command_cwd.as_deref(), policy.work_dir.as_deref(), session_cwd, home) {
        Ok(b) => b,
        Err(reason) => return InspectionOutcome::Refused { reason },
    };

    let mut resolved_paths: Vec<String> = vec![];

    // 1. Inspect every accumulated explicit path (already decoded once during `extract_paths`).
    for path in &evidence.paths {
        if let Err(reason) = push_candidate_path(&mut resolved_paths, path, true, &bases, home) {
            return InspectionOutcome::Refused { reason };
        }
    }

    // 2. Inspect command (if present) using the strict literal grammar, or refuse uninspectable execute inputs.
    if let Some(cmd) = &evidence.command {
        if let Some(rule) = matched_blocked_command(cmd, &policy.blocked_commands) {
            return InspectionOutcome::Refused { reason: format!("command blocked by guardrail: {}", clean_one_line(rule, 80)) };
        }
        let operands = match inspect_literal_command(cmd) {
            Ok(ops) => ops,
            Err(reason) => return InspectionOutcome::Refused { reason },
        };
        for operand in operands {
            if let Err(reason) = push_candidate_path(&mut resolved_paths, &operand, false, &bases, home) {
                return InspectionOutcome::Refused { reason };
            }
        }
    } else if evidence.effective_kind() == Some("execute") {
        for text in evidence.raw_input_strings().iter().chain(evidence.title.iter()) {
            if let Some(rule) = matched_blocked_command(text, &policy.blocked_commands) {
                return InspectionOutcome::Refused { reason: format!("command blocked by guardrail: {}", clean_one_line(rule, 80)) };
            }
        }
        if evidence.has_uninspectable_execute_raw_input() {
            return InspectionOutcome::Refused { reason: "execute tool call has uninspectable rawInput without a literal command".into() };
        }
    }

    InspectionOutcome::Complete { resolved_paths }
}

fn resolve_bases(command_cwd: Option<&str>, work_dir: Option<&str>, session_cwd: Option<&str>, home: Option<&str>) -> Result<Vec<String>, String> {
    let normalize_abs = |raw: &str, decode: bool| -> Result<String, String> {
        let s = if decode {
            decode_path_value(raw).ok_or_else(|| "malformed base directory path".to_owned())?
        } else {
            let t = raw.trim();
            if t.is_empty() || t.contains('\0') {
                return Err("malformed base directory path".into());
            }
            t.to_owned()
        };
        let resolved = resolve_decoded_path(&s, None, home).ok_or_else(|| "unresolved base directory path".to_owned())?;
        if is_credential_path_str(&resolved) {
            return Err(format!("credential directory refused: {}", clean_one_line(&resolved, 120)));
        }
        Ok(resolved)
    };

    let mut fallback_bases = vec![];
    for candidate in [work_dir, session_cwd].into_iter().flatten() {
        let trimmed = candidate.trim();
        if trimmed.is_empty() {
            continue;
        }
        let resolved = normalize_abs(trimmed, false)?;
        if !fallback_bases.contains(&resolved) {
            fallback_bases.push(resolved);
        }
    }

    if let Some(raw_cwd) = command_cwd {
        let decoded = decode_path_value(raw_cwd).ok_or_else(|| "malformed command working directory".to_owned())?;
        let base_for_cwd = fallback_bases.first().map(String::as_str);
        let resolved = resolve_decoded_path(&decoded, base_for_cwd, home).ok_or_else(|| "unresolved command working directory".to_owned())?;
        if is_credential_path_str(&resolved) {
            return Err(format!("credential working directory refused: {}", clean_one_line(&resolved, 120)));
        }
        return Ok(vec![resolved]);
    }

    Ok(fallback_bases)
}

fn push_candidate_path(out: &mut Vec<String>, raw: &str, already_decoded: bool, bases: &[String], home: Option<&str>) -> Result<(), String> {
    let decoded = if already_decoded {
        let t = raw.trim();
        if t.is_empty() || t.contains('\0') {
            return Err("malformed path value".into());
        }
        t.to_owned()
    } else {
        decode_path_value(raw).ok_or_else(|| format!("malformed path or file:// URL: {}", clean_one_line(&secrets::hidden(raw), 120)))?
    };

    if is_credential_path_str(&decoded) {
        return Err(format!("credential path refused: {}", clean_one_line(&secrets::hidden(&decoded), 120)));
    }

    let expanded = if decoded == "~" {
        let Some(h) = home.map(str::trim).filter(|s| !s.is_empty()) else {
            return Err("unresolved HOME for tilde path".into());
        };
        h.to_owned()
    } else if let Some(rest) = decoded.strip_prefix("~/") {
        let Some(h) = home.map(str::trim).filter(|s| !s.is_empty()) else {
            return Err("unresolved HOME for tilde path".into());
        };
        format!("{}/{}", h.trim_end_matches('/'), rest)
    } else if decoded.starts_with('~') {
        return Err("unsupported tilde user expansion".into());
    } else {
        decoded
    };

    let slashes = expanded.replace('\\', "/");
    let resolved_list = if slashes.starts_with('/') {
        vec![normalize_lexical(&slashes)]
    } else {
        if bases.is_empty() {
            return Err(format!("unresolved base directory for relative path: {}", clean_one_line(&secrets::hidden(&slashes), 120)));
        }
        bases.iter().map(|b| normalize_lexical(&format!("{b}/{slashes}"))).collect()
    };

    for resolved in resolved_list {
        if is_credential_path_str(&resolved) {
            return Err(format!("credential path refused: {}", clean_one_line(&secrets::hidden(&resolved), 120)));
        }
        if !out.contains(&resolved) {
            if out.len() >= ACP_TOOL_PATHS_MAX {
                return Err("tool path inspection limit exceeded".into());
            }
            out.push(resolved);
        }
    }
    Ok(())
}

/// Evaluates accumulated `evidence` under `policy` using the SINGLE bounded `inspect_evidence` result.
/// `all_resolved_within_work_dir` carries the optional on-disk symlink-checked verdict.
#[allow(clippy::too_many_arguments)]
pub(super) fn evaluate_permission(
    child: ChildKey,
    session_id: &str,
    turn: u64,
    request_id: &RpcId,
    evidence: &ToolEvidence,
    options: &[PermissionOption],
    policy: &PermissionPolicy,
    session_cwd: Option<&str>,
    home: Option<&str>,
    all_resolved_within_work_dir: Option<bool>,
) -> PolicyDecision {
    let allow_once = pick_allow_once(options);
    let reject_once = pick_reject_once(options);
    let displayed = evidence.displayed_action();

    // 1. Single bounded inspection (hard refusals + resolved path candidates).
    let resolved_paths = match inspect_evidence(evidence, policy, session_cwd, home) {
        InspectionOutcome::Complete { resolved_paths } => resolved_paths,
        InspectionOutcome::Refused { reason } => {
            return PolicyDecision::AutoRefuse { option_id: reject_once, detail: reason };
        }
    };

    // 2. If the agent offered no one-time `allow_once` option (e.g. only `allow_always` + `reject_once`), refuse immediately!
    let Some(allow_opt) = allow_once else {
        return PolicyDecision::AutoRefuse { option_id: reject_once, detail: "agent offered no one-time approval (allow_once)".into() };
    };

    let make_binding = || {
        Box::new(ApprovalBinding {
            child,
            session_id: session_id.to_owned(),
            turn,
            request_id: request_id.clone(),
            tool_call_id: evidence.tool_call_id.clone(),
            action_rev: evidence.action_rev,
            allow_once_option: Some(allow_opt.clone()),
            reject_once_option: reject_once.clone(),
            displayed_action: displayed.clone(),
            fingerprint: evidence.fingerprint(),
        })
    };

    // 3. Unknown evidence: NEVER auto-answered yes under any setting.
    if !evidence.is_known() {
        if policy.mode == PermissionMode::ReadOnly {
            return PolicyDecision::AutoRefuse { option_id: reject_once, detail: format!("read-only policy refused unknown action ({displayed})") };
        }
        return PolicyDecision::AskUser { binding: make_binding(), resolved_paths };
    }

    // 4. Mode-specific auto-decisions (using the EXACT SAME `resolved_paths` checked by disk verification!).
    let is_read_only_kind = matches!(evidence.effective_kind(), Some("read" | "search" | "fetch" | "think")) && evidence.command.is_none() && !evidence.has_diff;
    let lexical_within_work_dir = policy.work_dir.as_deref().is_none_or(|root| {
        let root_norm = normalize_lexical(root);
        resolved_paths.iter().all(|p| p == &root_norm || p.starts_with(&format!("{root_norm}/")))
    });
    let paths_within_work_dir = lexical_within_work_dir && all_resolved_within_work_dir.unwrap_or(true);

    match policy.mode {
        PermissionMode::ReadOnly => {
            if is_read_only_kind && paths_within_work_dir {
                return PolicyDecision::AutoAllow { binding: make_binding(), option_id: allow_opt, detail: format!("read-only auto-allow: {displayed}"), resolved_paths };
            }
            PolicyDecision::AutoRefuse { option_id: reject_once, detail: format!("read-only policy refused: {displayed}") }
        }
        PermissionMode::AllowKnown => {
            if paths_within_work_dir {
                return PolicyDecision::AutoAllow { binding: make_binding(), option_id: allow_opt, detail: format!("policy auto-allow: {displayed}"), resolved_paths };
            }
            PolicyDecision::AskUser { binding: make_binding(), resolved_paths }
        }
        PermissionMode::Ask => PolicyDecision::AskUser { binding: make_binding(), resolved_paths },
    }
}

/// Why an approval binding failed its pre-dispatch recheck.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindingMismatch {
    ChildChanged,
    SessionChanged,
    TurnChanged,
    UnverifiedLegacy,
    NoAllowOnceOption,
    ActionChanged,
    ForbiddenNow(String),
}

/// Rechecks every bound field (including `action_rev >= 1` and single bounded inspection)
/// and returns `(allow_once_option_id, resolved_paths_for_disk_check)`.
#[allow(clippy::too_many_arguments)]
pub(super) fn recheck_binding(
    binding: &ApprovalBinding,
    child: ChildKey,
    session_id: Option<&str>,
    turn: Option<u64>,
    evidence: &ToolEvidence,
    policy: &PermissionPolicy,
    session_cwd: Option<&str>,
    home: Option<&str>,
) -> Result<(String, Vec<String>), BindingMismatch> {
    if binding.child != child {
        return Err(BindingMismatch::ChildChanged);
    }
    if session_id != Some(binding.session_id.as_str()) {
        return Err(BindingMismatch::SessionChanged);
    }
    if turn != Some(binding.turn) {
        return Err(BindingMismatch::TurnChanged);
    }
    let resolved_paths = match inspect_evidence(evidence, policy, session_cwd, home) {
        InspectionOutcome::Complete { resolved_paths } => resolved_paths,
        InspectionOutcome::Refused { reason } => return Err(BindingMismatch::ForbiddenNow(reason)),
    };
    if binding.action_rev == 0 || evidence.action_rev == 0 {
        return Err(BindingMismatch::UnverifiedLegacy);
    }
    if binding.action_rev != evidence.action_rev || evidence.fingerprint() != binding.fingerprint {
        return Err(BindingMismatch::ActionChanged);
    }
    let option_id = binding.allow_once_option.clone().ok_or(BindingMismatch::NoAllowOnceOption)?;
    Ok((option_id, resolved_paths))
}

/// Encodes an ACP `session/request_permission` selected outcome.
pub(super) fn permission_selected_result(option_id: &str) -> Value {
    json!({
        "outcome": {
            "outcome": "selected",
            "optionId": option_id,
        }
    })
}

/// Encodes an ACP `session/request_permission` cancelled outcome.
pub(super) fn permission_cancelled_result() -> Value {
    json!({
        "outcome": {
            "outcome": "cancelled",
        }
    })
}

/// Encodes an ACP `session/elicitation` response.
pub(super) fn elicitation_result(answer: &ElicitationAnswer) -> Value {
    match answer {
        ElicitationAnswer::Accept { content } => json!({ "action": "accept", "content": content }),
        ElicitationAnswer::Decline => json!({ "action": "decline" }),
        ElicitationAnswer::Cancel => json!({ "action": "cancel" }),
    }
}

/// Parses a `session/elicitation` form request. Returns `Err(reason)` if it is non-form or has an unsupported/malformed schema (caller replies `decline`).
/// Supports untyped text fields (no `type` key -> `String`), `enum`, `oneOf` (`[{ const, title? }]`), `boolean`, `integer`, `number`, and `string`.
pub(super) fn parse_elicitation_form(params: &Value) -> Result<(String, Vec<ElicitationField>), String> {
    let Some(obj) = params.as_object() else {
        return Err("elicitation params must be an object".into());
    };
    if let Some(mode) = obj.get("mode").and_then(Value::as_str)
        && mode != "form"
    {
        return Err(format!("unsupported elicitation mode: {mode}"));
    }
    let message = obj.get("message").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).unwrap_or("Input requested");
    let message = clean_one_line(&secrets::hidden(message), 300);

    let Some(schema) = obj.get("requestedSchema").and_then(Value::as_object) else {
        return Err("elicitation missing requestedSchema".into());
    };
    if schema.get("type").and_then(Value::as_str) != Some("object") {
        return Err("elicitation requestedSchema.type must be object".into());
    }
    let Some(props) = schema.get("properties").and_then(Value::as_object) else {
        return Err("elicitation requestedSchema missing properties".into());
    };
    if props.is_empty() {
        return Err("elicitation requestedSchema has no properties".into());
    }
    let required: Vec<String> = schema.get("required").and_then(Value::as_array).map(|arr| arr.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default();

    let mut fields = vec![];
    for (name, spec) in props {
        let Some(spec_obj) = spec.as_object() else {
            return Err(format!("elicitation property '{name}' must be an object"));
        };
        let field_type = match spec_obj.get("type").and_then(Value::as_str) {
            None | Some("string") => ElicitationFieldType::String,
            Some("integer") => ElicitationFieldType::Integer,
            Some("number") => ElicitationFieldType::Number,
            Some("boolean") => ElicitationFieldType::Boolean,
            other => return Err(format!("unsupported elicitation field type for '{name}': {other:?}")),
        };
        let title = spec_obj.get("title").or_else(|| spec_obj.get("description")).and_then(Value::as_str).map(|s| clean_one_line(&secrets::hidden(s), 120)).filter(|s| !s.is_empty());

        let mut enum_values = vec![];
        let mut enum_labels = vec![];
        if let Some(one_of) = spec_obj.get("oneOf").and_then(Value::as_array) {
            for item in one_of {
                if let Some(c) = item.get("const").and_then(Value::as_str) {
                    let lbl = item.get("title").and_then(Value::as_str).map(|s| clean_one_line(&secrets::hidden(s), 120)).filter(|s| !s.is_empty()).unwrap_or_else(|| clean_one_line(c, 120));
                    enum_values.push(c.to_owned());
                    enum_labels.push(lbl);
                }
            }
            if enum_values.is_empty() {
                return Err(format!("elicitation property '{name}' has empty oneOf choices"));
            }
        } else if let Some(arr) = spec_obj.get("enum").and_then(Value::as_array) {
            for v in arr {
                if let Some(s) = v.as_str() {
                    enum_values.push(s.to_owned());
                    enum_labels.push(clean_one_line(&secrets::hidden(s), 120));
                }
            }
            if enum_values.is_empty() {
                return Err(format!("elicitation property '{name}' has empty enum choices"));
            }
        }
        fields.push(ElicitationField { name: name.clone(), field_type, required: required.contains(name), title, enum_values, enum_labels });
    }
    Ok((message, fields))
}

/// Validates an elicitation `Accept` content map against `fields`. Returns `Err(reason)` if any required field is missing or typed wrongly.
pub(super) fn validate_elicitation_content(fields: &[ElicitationField], content: &BTreeMap<String, Value>) -> Result<(), String> {
    for field in fields {
        let Some(val) = content.get(&field.name) else {
            if field.required {
                return Err(format!("missing required field '{}'", field.name));
            }
            continue;
        };
        match field.field_type {
            ElicitationFieldType::String => {
                let Some(s) = val.as_str() else {
                    return Err(format!("field '{}' must be a string", field.name));
                };
                if !field.enum_values.is_empty() && !field.enum_values.iter().any(|allowed| allowed == s) {
                    return Err(format!("field '{}' value is not in allowed enum", field.name));
                }
            }
            ElicitationFieldType::Integer => {
                if val.as_i64().is_none() && val.as_u64().is_none() {
                    return Err(format!("field '{}' must be an integer", field.name));
                }
            }
            ElicitationFieldType::Number => {
                if val.as_f64().is_none_or(|n| !n.is_finite()) {
                    return Err(format!("field '{}' must be a finite number", field.name));
                }
            }
            ElicitationFieldType::Boolean => {
                if !val.is_boolean() {
                    return Err(format!("field '{}' must be a boolean", field.name));
                }
            }
        }
    }
    Ok(())
}

/// Coerces one user `ask.answer` reply for a single active elicitation `field`.
/// Returns `Ok(Some(val))` for a valid value, `Ok(None)` to omit an optional empty/invalid field, or `Err(reason)` when a required field fails validation.
pub(super) fn coerce_field_reply(field: &ElicitationField, chosen: &[u32], text: Option<&str>) -> Result<Option<Value>, String> {
    match field.field_type {
        ElicitationFieldType::Boolean => {
            if let Some(&idx) = chosen.first() {
                return match idx {
                    0 => Ok(Some(Value::Bool(true))),
                    1 => Ok(Some(Value::Bool(false))),
                    _ => Err(format!("invalid boolean choice for '{}'", field.name)),
                };
            }
            let Some(raw) = text.map(str::trim).filter(|s| !s.is_empty()) else {
                return if field.required { Err(format!("missing required field '{}'", field.name)) } else { Ok(None) };
            };
            match raw.to_ascii_lowercase().as_str() {
                "true" | "yes" | "1" => Ok(Some(Value::Bool(true))),
                "false" | "no" | "0" => Ok(Some(Value::Bool(false))),
                _ => Err(format!("invalid boolean for '{}'", field.name)),
            }
        }
        ElicitationFieldType::String if !field.enum_values.is_empty() => {
            if let Some(&idx) = chosen.first() {
                let Some(val) = field.enum_values.get(idx as usize) else {
                    return Err(format!("choice out of range for '{}'", field.name));
                };
                return Ok(Some(Value::String(val.clone())));
            }
            let Some(raw) = text.map(str::trim).filter(|s| !s.is_empty()) else {
                return if field.required { Err(format!("missing required field '{}'", field.name)) } else { Ok(None) };
            };
            if let Some(val) = field.enum_values.iter().find(|v| v.as_str() == raw) {
                return Ok(Some(Value::String(val.clone())));
            }
            if let Some(pos) = field.enum_labels.iter().position(|l| l.eq_ignore_ascii_case(raw)) {
                return Ok(Some(Value::String(field.enum_values[pos].clone())));
            }
            Err(format!("field '{}' value is not in allowed enum", field.name))
        }
        ElicitationFieldType::String => {
            let Some(raw) = text.map(str::trim).filter(|s| !s.is_empty()) else {
                return if field.required { Err(format!("missing required field '{}'", field.name)) } else { Ok(None) };
            };
            Ok(Some(Value::String(raw.to_owned())))
        }
        ElicitationFieldType::Integer => {
            let Some(raw) = text.map(str::trim).filter(|s| !s.is_empty()) else {
                return if field.required { Err(format!("missing required field '{}'", field.name)) } else { Ok(None) };
            };
            match raw.parse::<i64>() {
                Ok(n) => Ok(Some(Value::from(n))),
                Err(_) if !field.required => Ok(None),
                Err(_) => Err(format!("invalid integer for '{}'", field.name)),
            }
        }
        ElicitationFieldType::Number => {
            let Some(raw) = text.map(str::trim).filter(|s| !s.is_empty()) else {
                return if field.required { Err(format!("missing required field '{}'", field.name)) } else { Ok(None) };
            };
            match raw.parse::<f64>().ok().and_then(serde_json::Number::from_f64) {
                Some(n) => Ok(Some(Value::Number(n))),
                None if !field.required => Ok(None),
                None => Err(format!("invalid number for '{}'", field.name)),
            }
        }
    }
}

/// Decodes a local `file://` URL ONCE with UTF-8-safe prefix handling, validating local authority (`""` or `"localhost"`),
/// rejecting unencoded `?`/`#`, invalid percent-encoding, invalid UTF-8, non-local authorities, malformed `file:` URLs, and `\0`.
/// Plain non-URL paths are returned trimmed.
pub(super) fn decode_path_value(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    let bytes = trimmed.as_bytes();
    if bytes.get(..5).is_some_and(|p| p.eq_ignore_ascii_case(b"file:")) {
        if !bytes.get(..7).is_some_and(|p| p.eq_ignore_ascii_case(b"file://")) {
            return None;
        }
        // Safe: bytes 0..7 are ASCII "file://" so index 7 is guaranteed to be a UTF-8 char boundary.
        let rest = &trimmed[7..];
        if rest.contains('?') || rest.contains('#') {
            return None;
        }
        let path_part = if rest.starts_with('/') {
            rest
        } else if rest.as_bytes().get(..10).is_some_and(|p| p.eq_ignore_ascii_case(b"localhost/")) {
            &rest[9..] // starts with '/'
        } else {
            return None; // reject non-local authority or missing path
        };
        let decoded = percent_decode(path_part)?;
        if decoded.is_empty() || decoded.contains('\0') || !decoded.starts_with('/') {
            return None;
        }
        Some(decoded)
    } else {
        Some(trimmed.to_owned())
    }
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = hex_nibble(bytes[i + 1])?;
            let lo = hex_nibble(bytes[i + 2])?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Resolves an ALREADY-decoded path (expanding `~` ONLY against real `home`, never fabricated, and resolving relative paths against `base`)
/// into a lexically normalized absolute path.
pub(super) fn resolve_decoded_path(decoded: &str, base: Option<&str>, home: Option<&str>) -> Option<String> {
    if decoded.is_empty() || decoded.contains('\0') {
        return None;
    }
    let expanded = if decoded == "~" {
        home.map(str::trim).filter(|s| !s.is_empty())?.to_owned()
    } else if let Some(rest) = decoded.strip_prefix("~/") {
        let h = home.map(str::trim).filter(|s| !s.is_empty())?;
        format!("{}/{}", h.trim_end_matches('/'), rest)
    } else if decoded.starts_with('~') {
        return None;
    } else {
        decoded.to_owned()
    };
    let normalized_slashes = expanded.replace('\\', "/");
    if normalized_slashes.starts_with('/') {
        Some(normalize_lexical(&normalized_slashes))
    } else if let Some(root) = base {
        let root_slashes = root.replace('\\', "/");
        if !root_slashes.starts_with('/') {
            return None;
        }
        let root_norm = normalize_lexical(&root_slashes);
        Some(normalize_lexical(&format!("{root_norm}/{normalized_slashes}")))
    } else {
        None
    }
}

/// Checks whether an ALREADY-decoded path string points to a credential or secret file (after lexical `..` normalization).
pub(super) fn is_credential_path_str(decoded: &str) -> bool {
    if decoded.is_empty() || decoded.contains('\0') {
        return true;
    }
    let cleaned = decoded.replace('\\', "/");
    let normalized = if cleaned.starts_with('/') { normalize_lexical(&cleaned) } else { normalize_relative(&cleaned) };
    let lower = normalized.to_ascii_lowercase();
    let trimmed = lower.trim_end_matches('/');
    let file_name = trimmed.rsplit('/').next().unwrap_or("");
    if credentials::is_secret_name(file_name) || credentials::SIGN_INS.contains(&file_name) || EXTRA_SIGN_IN_NAMES.contains(&file_name) {
        return true;
    }
    if file_name.starts_with("cursor-sdk") && file_name.ends_with(".json") {
        return true;
    }
    is_secret_dir_path(trimmed)
}

fn is_secret_dir_path(trimmed_lower: &str) -> bool {
    for dir in SECRET_DIRS {
        if trimmed_lower == *dir || trimmed_lower.starts_with(&format!("{dir}/")) || trimmed_lower.contains(&format!("/{dir}/")) || trimmed_lower.ends_with(&format!("/{dir}")) {
            return true;
        }
    }
    false
}

fn matched_blocked_command<'a>(text: &str, patterns: &'a [String]) -> Option<&'a str> {
    let lower = text.to_ascii_lowercase();
    patterns.iter().map(String::as_str).find(|pat| !pat.trim().is_empty() && lower.contains(&pat.to_ascii_lowercase()))
}

// ---- Strict literal command grammar & unambiguous executable/operand semantics ----

#[derive(Debug, Clone)]
struct LiteralWord {
    text: String,
    quoted: bool,
}

/// Tokenizes a single simple literal command without shell emulation.
/// Refuses control chars, unclosed quotes, composition (`;`, `&`, `|`, `<`, `>`, `(`, `)`),
/// expansions/substitutions/globs/escapes (`$`, `` ` ``, `{`, `}`, `*`, `?`, `[`, `]`, `\`, `#`, `!`).
fn tokenize_literal_command(cmd: &str) -> Result<Vec<LiteralWord>, String> {
    if cmd.len() > COMMAND_MAX_BYTES {
        return Err("command exceeds inspection byte limit".into());
    }
    if cmd.chars().any(char::is_control) {
        return Err("command contains control characters or multiple lines".into());
    }
    let mut words = vec![];
    let mut chars = cmd.chars().peekable();

    while let Some(&ch) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
            continue;
        }
        if words.len() >= COMMAND_MAX_WORDS {
            return Err("command exceeds inspection argument limit".into());
        }
        let mut word = String::new();
        let mut quoted = false;
        while let Some(&c) = chars.peek() {
            if c.is_whitespace() {
                break;
            }
            match c {
                '\'' => {
                    quoted = true;
                    chars.next();
                    let mut closed = false;
                    for qc in chars.by_ref() {
                        if qc == '\'' {
                            closed = true;
                            break;
                        }
                        word.push(qc);
                    }
                    if !closed {
                        return Err("unclosed single quote in command".into());
                    }
                }
                '"' => {
                    quoted = true;
                    chars.next();
                    let mut closed = false;
                    for qc in chars.by_ref() {
                        if qc == '"' {
                            closed = true;
                            break;
                        }
                        if matches!(qc, '$' | '`' | '\\' | '!') {
                            return Err("unsupported expansion or escape inside double-quoted command argument".into());
                        }
                        word.push(qc);
                    }
                    if !closed {
                        return Err("unclosed double quote in command".into());
                    }
                }
                ';' | '&' | '|' | '<' | '>' | '(' | ')' => {
                    return Err(format!("unsupported shell composition or redirection '{c}'"));
                }
                '{' | '}' => {
                    return Err("unsupported shell brace expansion".into());
                }
                '$' | '`' => {
                    return Err("unsupported shell variable or command substitution".into());
                }
                '*' | '?' | '[' | ']' => {
                    return Err("unsupported shell glob expansion".into());
                }
                '\\' | '#' | '!' => {
                    return Err(format!("unsupported shell syntax '{c}'"));
                }
                other => {
                    chars.next();
                    word.push(other);
                }
            }
        }
        if word.is_empty() {
            return Err("ambiguous empty command argument".into());
        }
        words.push(LiteralWord { text: word, quoted });
    }
    if words.is_empty() {
        return Err("empty command refused".into());
    }
    Ok(words)
}

/// Inspects a literal command under a deliberately small table of executables with unambiguous operand semantics.
/// Returns EVERY possible filename operand (including bare names and ordinary relative filenames),
/// or `Err(reason)` whenever operand semantics are unknown, options are ambiguous, or syntax is unsupported.
fn inspect_literal_command(cmd: &str) -> Result<Vec<String>, String> {
    let words = tokenize_literal_command(cmd)?;
    let exe = &words[0];
    if exe.quoted || exe.text.contains('/') || exe.text.contains('=') || exe.text.starts_with('-') || exe.text.starts_with('~') {
        return Err(format!("unsupported or uninspectable executable: {}", clean_one_line(&secrets::hidden(&exe.text), 80)));
    }
    let args = &words[1..];

    match exe.text.as_str() {
        "echo" => {
            for (i, w) in args.iter().enumerate() {
                if i == 0 && w.text == "-n" {
                    continue;
                }
                if w.text.starts_with('-') {
                    return Err(format!("unsupported echo option: {}", clean_one_line(&w.text, 40)));
                }
            }
            Ok(vec![])
        }
        "true" | "false" | "pwd" => {
            if !args.is_empty() {
                return Err(format!("unexpected arguments to {}", exe.text));
            }
            Ok(vec![])
        }
        "sleep" => {
            if args.len() != 1 || !is_non_negative_number(&args[0].text) {
                return Err("sleep requires a single numeric duration".into());
            }
            Ok(vec![])
        }
        "ls" => {
            let mut paths = parse_bool_flags_and_paths(args, "aAlh1RrtSdFG", &["--all", "--human-readable", "--classify", "--directory", "--recursive", "--reverse"])?;
            if paths.is_empty() {
                paths.push(".".into());
            }
            Ok(paths)
        }
        "cat" => parse_bool_flags_and_paths(args, "nbETsAvet", &["--number"]),
        "head" | "tail" => parse_head_tail(args),
        "wc" => parse_bool_flags_and_paths(args, "lwcmL", &[]),
        "stat" | "file" | "realpath" | "dirname" | "basename" => parse_bool_flags_and_paths(args, "", &[]),
        "readlink" => parse_bool_flags_and_paths(args, "f", &[]),
        "touch" => parse_bool_flags_and_paths(args, "acm", &[]),
        "mkdir" => parse_bool_flags_and_paths(args, "pv", &["--parents"]),
        "rm" => parse_bool_flags_and_paths(args, "rRfivd", &["--recursive", "--force", "--dir"]),
        "cp" | "mv" => parse_bool_flags_and_paths(args, "rRfinvpa", &[]),
        "diff" => parse_bool_flags_and_paths(args, "urqNawb", &["--unified", "--recursive", "--brief"]),
        "grep" => parse_pattern_then_paths(args, "inrRlHhcVwFxEqo", &[], true),
        "rg" => parse_pattern_then_paths(args, "inlcvwFS", &["--hidden", "--no-ignore"], false),
        "cargo" => parse_cargo_command(args),
        other => Err(format!("unsupported executable with unknown operand semantics: {}", clean_one_line(&secrets::hidden(other), 80))),
    }
}

fn is_non_negative_number(s: &str) -> bool {
    let mut seen_dot = false;
    let mut seen_digit = false;
    for c in s.chars() {
        if c.is_ascii_digit() {
            seen_digit = true;
        } else if c == '.' && !seen_dot {
            seen_dot = true;
        } else {
            return false;
        }
    }
    seen_digit
}

fn is_safe_short_bundle(flag: &str, allowed_short: &str) -> bool {
    let Some(rest) = flag.strip_prefix('-') else { return false };
    !rest.is_empty() && !rest.starts_with('-') && rest.chars().all(|c| allowed_short.contains(c))
}

fn parse_bool_flags_and_paths(args: &[LiteralWord], allowed_short: &str, allowed_long: &[&str]) -> Result<Vec<String>, String> {
    let mut after_sep = false;
    let mut paths = vec![];
    for w in args {
        if !after_sep && w.text == "--" {
            after_sep = true;
            continue;
        }
        if !after_sep && w.text.starts_with('-') && w.text != "-" {
            if allowed_long.contains(&w.text.as_str()) || is_safe_short_bundle(&w.text, allowed_short) {
                continue;
            }
            return Err(format!("ambiguous or unsupported command option: {}", clean_one_line(&secrets::hidden(&w.text), 60)));
        }
        if w.text != "-" {
            paths.push(w.text.clone());
        }
    }
    Ok(paths)
}

fn parse_head_tail(args: &[LiteralWord]) -> Result<Vec<String>, String> {
    let mut after_sep = false;
    let mut paths = vec![];
    let mut i = 0;
    while i < args.len() {
        let w = &args[i];
        if !after_sep && w.text == "--" {
            after_sep = true;
            i += 1;
            continue;
        }
        if !after_sep && matches!(w.text.as_str(), "-n" | "-c" | "--lines" | "--bytes") {
            let Some(next) = args.get(i + 1) else {
                return Err(format!("missing numeric value for {}", w.text));
            };
            let val = next.text.strip_prefix('+').unwrap_or(&next.text);
            if val.is_empty() || !val.bytes().all(|b| b.is_ascii_digit()) {
                return Err(format!("non-numeric value for {}", w.text));
            }
            i += 2;
            continue;
        }
        if !after_sep && w.text.starts_with('-') && w.text != "-" {
            return Err(format!("ambiguous or unsupported command option: {}", clean_one_line(&secrets::hidden(&w.text), 60)));
        }
        if w.text != "-" {
            paths.push(w.text.clone());
        }
        i += 1;
    }
    Ok(paths)
}

fn parse_pattern_then_paths(args: &[LiteralWord], allowed_short: &str, allowed_long: &[&str], grep_mode: bool) -> Result<Vec<String>, String> {
    let mut after_sep = false;
    let mut recursive = !grep_mode;
    let mut positionals = vec![];
    for w in args {
        if !after_sep && w.text == "--" {
            after_sep = true;
            continue;
        }
        if !after_sep && w.text.starts_with('-') && w.text != "-" {
            if allowed_long.contains(&w.text.as_str()) || is_safe_short_bundle(&w.text, allowed_short) {
                if grep_mode && (w.text.contains('r') || w.text.contains('R')) {
                    recursive = true;
                }
                continue;
            }
            return Err(format!("ambiguous or unsupported search option: {}", clean_one_line(&secrets::hidden(&w.text), 60)));
        }
        positionals.push(w.text.clone());
    }
    if positionals.is_empty() {
        return Err("missing search pattern".into());
    }
    let mut paths: Vec<String> = positionals.into_iter().skip(1).filter(|p| p != "-").collect();
    if paths.is_empty() && recursive {
        paths.push(".".into());
    }
    Ok(paths)
}

fn parse_cargo_command(args: &[LiteralWord]) -> Result<Vec<String>, String> {
    const SAFE_SUBCOMMANDS: &[&str] = &["test", "check", "build", "clippy", "fmt", "doc", "metadata", "tree", "bench", "nextest"];
    const SAFE_BOOL_FLAGS: &[&str] = &[
        "--lib",
        "--bins",
        "--tests",
        "--all-targets",
        "--all-features",
        "--no-default-features",
        "--locked",
        "--offline",
        "--release",
        "--workspace",
        "--check",
        "--quiet",
        "-q",
        "--verbose",
        "-v",
        "--no-run",
        "--all",
    ];
    const SAFE_IDENT_FLAGS: &[&str] = &["-p", "--package", "-F", "--features", "-j", "--jobs", "--bin", "--test", "--example"];

    let Some(sub) = args.first() else {
        return Err("cargo requires a subcommand".into());
    };
    if sub.quoted || !SAFE_SUBCOMMANDS.contains(&sub.text.as_str()) {
        return Err(format!("unsupported cargo subcommand: {}", clean_one_line(&secrets::hidden(&sub.text), 60)));
    }
    let mut paths = vec![".".into()];
    let mut i = 1;
    while i < args.len() {
        let w = &args[i];
        if w.text == "--manifest-path" {
            let Some(p) = args.get(i + 1) else {
                return Err("missing value for --manifest-path".into());
            };
            paths.push(p.text.clone());
            i += 2;
            continue;
        }
        if SAFE_BOOL_FLAGS.contains(&w.text.as_str()) {
            i += 1;
            continue;
        }
        if SAFE_IDENT_FLAGS.contains(&w.text.as_str()) {
            let Some(val) = args.get(i + 1) else {
                return Err(format!("missing value for {}", w.text));
            };
            if val.text.contains('/') || val.text.contains('\\') || val.text.contains("..") || val.text.starts_with('~') {
                return Err(format!("path-like value refused for {}", w.text));
            }
            i += 2;
            continue;
        }
        if w.text.starts_with('-') {
            return Err(format!("unsupported cargo option: {}", clean_one_line(&secrets::hidden(&w.text), 60)));
        }
        // Test filter identifier (reject path-like operands).
        if w.text.contains('/') || w.text.contains('\\') || w.text.contains("..") || w.text.starts_with('~') {
            return Err("path-like positional cargo operand refused".into());
        }
        i += 1;
    }
    Ok(paths)
}

fn normalize_lexical(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let mut parts: Vec<&str> = vec![];
    for seg in normalized.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    format!("/{}", parts.join("/"))
}

fn normalize_relative(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let mut parts: Vec<&str> = vec![];
    for seg in normalized.split('/') {
        match seg {
            "" | "." => {}
            ".." if !parts.is_empty() && parts.last() != Some(&"..") => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

pub(super) fn line(text: &str) -> Line {
    Line::cleaned(text)
}

pub(super) fn text(raw: &str) -> Text {
    Text::new(raw).unwrap_or_else(|_| Text::new(clean_one_line(raw, 4_000)).expect("cleaned fits"))
}
