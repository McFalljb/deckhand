//! ACP permission judging, approval binding, question disambiguation, credential & command guards,
//! and single-/multi-field form elicitation handling.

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
    wire::RpcId,
};

const SECRET_DIRS: &[&str] =
    &[".ssh", ".aws", ".gnupg", ".kube", ".docker", ".git", ".password-store", ".config/gh", "library/keychains", ".pi/agent/intercom", "antigravity-acp", "mcp-oauth-config", "mcp-secrets"];
const EXTRA_SIGN_IN_NAMES: &[&str] = &["oauth.json", "mcp-auth.json", "models-store.json"];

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

/// One option offered in an ACP `session/request_permission` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionOption {
    pub option_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

/// What a permission approval is bound to. Every field is rechecked before dispatching `allow_once`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalBinding {
    pub child: ChildKey,
    pub session_id: String,
    pub turn: u64,
    pub request_id: RpcId,
    pub tool_call_id: String,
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

/// An open server -> client request waiting for verification or a user decision (persisted in `Kept`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PendingServerRequest {
    /// Waiting on a `Pool::Files` symlink/credential verification worker before auto-allowing or asking the user.
    Checking {
        at: Wall,
        binding: ApprovalBinding,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        options: Vec<PermissionOption>,
        #[serde(default)]
        generation: u64,
        /// If true (e.g. re-evaluated after tool mutation), never auto-allow even if `AllowKnown`/`ReadOnly`.
        #[serde(default)]
        force_ask: bool,
    },
    Permission {
        ask: AskId,
        at: Wall,
        binding: ApprovalBinding,
        /// Set when a later `tool_call_update` changed the action while waiting; forces a fresh ask.
        #[serde(default)]
        superseded: bool,
    },
    Question {
        ask: AskId,
        at: Wall,
        session_id: String,
        #[serde(default)]
        turn: u64,
        tool_call_id: String,
        prompt: String,
        /// `(option_id, disambiguated_label)` in server order (stripped of `allow_always`/`reject_always`).
        options: Vec<(String, String)>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        raw_options: Vec<PermissionOption>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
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
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        collected: BTreeMap<String, Value>,
    },
}

impl PendingServerRequest {
    pub fn ask(&self) -> Option<AskId> {
        match self {
            Self::Checking { .. } => None,
            Self::Permission { ask, .. } | Self::Question { ask, .. } | Self::Elicitation { ask, .. } => Some(*ask),
        }
    }
    pub fn at(&self) -> Wall {
        match self {
            Self::Checking { at, .. } | Self::Permission { at, .. } | Self::Question { at, .. } | Self::Elicitation { at, .. } => *at,
        }
    }
    pub fn question_text(&self) -> String {
        match self {
            Self::Checking { binding, .. } => format!("Checking tool call: {}", binding.displayed_action),
            Self::Permission { binding, .. } => format!("Allow tool call? {}", binding.displayed_action),
            Self::Question { prompt, .. } => prompt.clone(),
            Self::Elicitation { message, fields, current_field, .. } => {
                if let Some(field) = fields.get(*current_field) {
                    let label = field.title.as_deref().unwrap_or(&field.name);
                    if fields.len() > 1 { format!("{message} ({}/{}: {label})", current_field + 1, fields.len()) } else { format!("{message} ({label})") }
                } else {
                    message.clone()
                }
            }
        }
    }
    pub fn ask_options(&self) -> (Vec<AskOption>, bool) {
        match self {
            Self::Checking { .. } => (vec![], false),
            Self::Permission { binding, .. } => {
                let mut opts = vec![];
                if binding.allow_once_option.is_some() {
                    opts.push(AskOption { label: line("Allow once"), about: None });
                }
                opts.push(AskOption { label: line("Refuse"), about: None });
                (opts, false)
            }
            Self::Question { options, .. } => {
                let opts = options.iter().take(OPTIONS_MAX).map(|(_, label)| AskOption { label: line(label), about: None }).collect();
                (opts, false)
            }
            Self::Elicitation { fields, current_field, .. } => {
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

/// Outcome of evaluating a permission request against accumulated evidence and policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PolicyDecision {
    /// Auto-allow immediately using this `allow_once` option id.
    AutoAllow { option_id: String, detail: String },
    /// Auto-refuse immediately (e.g. `switch_mode`, credential path, incomplete paths, missing `allow_once`, or `ReadOnly` mutation).
    AutoRefuse { option_id: Option<String>, detail: String },
    /// Must ask the user with this bound approval.
    AskUser(Box<ApprovalBinding>),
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

/// Checks unconditional hard refusals (mode switches, credential paths, incomplete/overflowed paths,
/// credentials named in commands, and policy-blocked command guardrails).
pub(super) fn check_hard_refusal(evidence: &ToolEvidence, policy: &PermissionPolicy, home: Option<&str>) -> Option<String> {
    if evidence.effective_kind() == Some("switch_mode") {
        return Some("mode switches are not allowed".into());
    }
    if evidence.saw_credential_path {
        let detail = evidence.credential_path_detail.as_deref().map(|p| clean_one_line(p, 120)).unwrap_or_else(|| "protected path".into());
        return Some(format!("credential path refused: {detail}"));
    }
    if !evidence.paths_complete {
        return Some("incomplete or overflowed tool paths refused".into());
    }
    let cwd = evidence.command_cwd.as_deref().or(policy.work_dir.as_deref());
    if let Some(secret_path) = evidence.paths.iter().find(|p| is_credential_path(p) || resolve_candidate_path(p, cwd, home).is_some_and(|r| is_credential_path(&r))) {
        return Some(format!("credential path refused: {}", clean_one_line(secret_path, 120)));
    }
    if let Some(cmd) = &evidence.command {
        if let Some(cred) = credentials_in_command(cmd, cwd, home) {
            return Some(format!("command names protected credential file: {}", clean_one_line(&secrets::hidden(&cred), 120)));
        }
        if let Some(rule) = matched_blocked_command(cmd, &policy.blocked_commands) {
            return Some(format!("command blocked by guardrail: {}", clean_one_line(rule, 80)));
        }
    } else if evidence.effective_kind() == Some("execute") {
        let mut haystacks = evidence.raw_input_strings();
        if let Some(title) = &evidence.title {
            haystacks.push(title.clone());
        }
        for text in &haystacks {
            if let Some(cred) = credentials_in_command(text, cwd, home) {
                return Some(format!("command names protected credential file: {}", clean_one_line(&secrets::hidden(&cred), 120)));
            }
            if let Some(rule) = matched_blocked_command(text, &policy.blocked_commands) {
                return Some(format!("command blocked by guardrail: {}", clean_one_line(rule, 80)));
            }
        }
    }
    None
}

/// Evaluates accumulated `evidence` under `policy` and produces `AutoAllow`, `AutoRefuse`, or `AskUser`.
/// `all_resolved_within_work_dir` carries the optional on-disk symlink-checked verdict (when `Some(false)`, treats as outside `work_dir`).
#[allow(clippy::too_many_arguments)]
pub(super) fn evaluate_permission(
    child: ChildKey,
    session_id: &str,
    turn: u64,
    request_id: &RpcId,
    evidence: &ToolEvidence,
    options: &[PermissionOption],
    policy: &PermissionPolicy,
    home: Option<&str>,
    all_resolved_within_work_dir: Option<bool>,
) -> PolicyDecision {
    let allow_once = pick_allow_once(options);
    let reject_once = pick_reject_once(options);
    let displayed = evidence.displayed_action();

    // 1. Hard refusals: mode switches, credential files/commands, incomplete/overflowed paths, and blocked commands.
    if let Some(reason) = check_hard_refusal(evidence, policy, home) {
        return PolicyDecision::AutoRefuse { option_id: reject_once, detail: reason };
    }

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
        return PolicyDecision::AskUser(make_binding());
    }

    // 4. Mode-specific auto-decisions (only when evidence is known & allow_once exists).
    let is_read_only_kind = matches!(evidence.effective_kind(), Some("read" | "search" | "fetch" | "think")) && evidence.command.is_none() && !evidence.has_diff;
    let cwd = evidence.command_cwd.as_deref().or(policy.work_dir.as_deref());
    let lexical_within_work_dir = policy.work_dir.as_deref().is_none_or(|root| {
        let explicit_ok = evidence.paths.iter().all(|p| path_inside(root, p, home));
        let cmd_ok = evidence.command.as_deref().is_none_or(|cmd| command_path_candidates(cmd, cwd, home).iter().all(|p| path_inside(root, p, home)));
        explicit_ok && cmd_ok
    });
    let paths_within_work_dir = lexical_within_work_dir && all_resolved_within_work_dir.unwrap_or(true);

    match policy.mode {
        PermissionMode::ReadOnly => {
            if is_read_only_kind && paths_within_work_dir {
                return PolicyDecision::AutoAllow { option_id: allow_opt, detail: format!("read-only auto-allow: {displayed}") };
            }
            PolicyDecision::AutoRefuse { option_id: reject_once, detail: format!("read-only policy refused: {displayed}") }
        }
        PermissionMode::AllowKnown => {
            if paths_within_work_dir {
                return PolicyDecision::AutoAllow { option_id: allow_opt, detail: format!("policy auto-allow: {displayed}") };
            }
            PolicyDecision::AskUser(make_binding())
        }
        PermissionMode::Ask => PolicyDecision::AskUser(make_binding()),
    }
}

/// Collects every resolved candidate absolute path from `evidence` (explicit paths + command path tokens)
/// for on-disk symlink/credential inspection via `Pool::Files`.
pub(super) fn disk_check_paths(evidence: &ToolEvidence, work_dir: Option<&str>, home: Option<&str>) -> Vec<String> {
    let cwd = evidence.command_cwd.as_deref().or(work_dir);
    let mut out = vec![];
    let mut add = |raw: &str| {
        if let Some(resolved) = resolve_candidate_path(raw, cwd, home)
            && !out.contains(&resolved)
        {
            out.push(resolved);
        }
    };
    for p in &evidence.paths {
        add(p);
    }
    if let Some(cmd) = &evidence.command {
        for p in command_path_candidates(cmd, cwd, home) {
            add(&p);
        }
    }
    out
}

/// Why an approval binding failed its pre-dispatch recheck.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindingMismatch {
    ChildChanged,
    SessionChanged,
    TurnChanged,
    NoAllowOnceOption,
    ActionChanged,
    ForbiddenNow(String),
}

/// Rechecks every bound field right before dispatching `allow_once` to the child.
pub(super) fn recheck_binding(
    binding: &ApprovalBinding,
    child: ChildKey,
    session_id: Option<&str>,
    turn: Option<u64>,
    evidence: &ToolEvidence,
    policy: &PermissionPolicy,
    home: Option<&str>,
) -> Result<String, BindingMismatch> {
    if binding.child != child {
        return Err(BindingMismatch::ChildChanged);
    }
    if session_id != Some(binding.session_id.as_str()) {
        return Err(BindingMismatch::SessionChanged);
    }
    if turn != Some(binding.turn) {
        return Err(BindingMismatch::TurnChanged);
    }
    if let Some(reason) = check_hard_refusal(evidence, policy, home) {
        return Err(BindingMismatch::ForbiddenNow(reason));
    }
    if evidence.fingerprint() != binding.fingerprint {
        return Err(BindingMismatch::ActionChanged);
    }
    binding.allow_once_option.clone().ok_or(BindingMismatch::NoAllowOnceOption)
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

/// Decodes a `file://` URL (including percent-encoding and optional `localhost` authority) into a path string.
/// Plain non-URL paths are returned trimmed. Returns `None` on malformed percent-encoding, invalid UTF-8, or `\0`.
pub(super) fn decode_path_value(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    if trimmed.len() >= 7 && trimmed[..7].eq_ignore_ascii_case("file://") {
        let rest = &trimmed[7..];
        let path_part = if let Some(after_host) = rest.strip_prefix("localhost/") {
            format!("/{after_host}")
        } else if rest.starts_with('/') {
            rest.to_owned()
        } else if let Some((_, p)) = rest.split_once('/') {
            format!("/{p}")
        } else {
            return None;
        };
        let decoded = percent_decode(&path_part)?;
        if decoded.is_empty() || decoded.contains('\0') {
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

/// Resolves a path (decoding `file://`, expanding `~` against `home`, and resolving relative paths against `base`)
/// into a lexically normalized absolute path.
pub(super) fn resolve_candidate_path(path: &str, base: Option<&str>, home: Option<&str>) -> Option<String> {
    let decoded = decode_path_value(path)?;
    let expanded = if decoded == "~" {
        home?.to_owned()
    } else if let Some(rest) = decoded.strip_prefix("~/") {
        let h = home?;
        format!("{}/{}", h.trim_end_matches('/'), rest)
    } else if decoded.starts_with('~') {
        return None;
    } else {
        decoded
    };
    let normalized_slashes = expanded.replace('\\', "/");
    if normalized_slashes.starts_with('/') {
        Some(normalize_lexical(&normalized_slashes))
    } else if let Some(root) = base {
        let root_norm = normalize_lexical(root);
        Some(normalize_lexical(&format!("{root_norm}/{normalized_slashes}")))
    } else {
        None
    }
}

/// Whether a path points to a credential or secret file (after `file://` percent-decoding and lexical `..` normalization).
pub(super) fn is_credential_path(path: &str) -> bool {
    let Some(decoded) = decode_path_value(path) else {
        return true; // malformed file:// URL or NUL byte -> fail closed!
    };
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
    if is_secret_dir_path(trimmed) {
        return true;
    }
    false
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

/// Extracts candidate path words from a shell command (handling `$'...'`, `$HOME`/`${HOME}`, quotes, backslashes, and `{a,b}` braces).
fn extract_command_words(cmd: &str, home: Option<&str>) -> Vec<String> {
    let home_val = home.unwrap_or("/home/user");
    let unescaped_ansi = expand_ansi_c_quotes(cmd);
    let expanded_home = unescaped_ansi.replace("${HOME}", home_val).replace("$HOME", home_val);
    let mut words = vec![];
    for raw in expanded_home.split(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '|' | '<' | '>' | '(' | ')' | '`' | '=')) {
        let stripped: String = raw.chars().filter(|&c| !matches!(c, '"' | '\'' | '\\')).collect();
        if stripped.is_empty() || stripped.starts_with('-') {
            continue;
        }
        for expanded in expand_braces(&stripped, 64) {
            if expanded.chars().any(|c| matches!(c, '.' | '/' | '~' | '*' | '?' | '[')) && !expanded.starts_with('-') {
                words.push(expanded);
                if words.len() >= 512 {
                    return words;
                }
            }
        }
    }
    words
}

/// Checks if a shell command names any protected credential file or pure secret folder (matching v1 `credentialsInCommand`).
pub(super) fn credentials_in_command(cmd: &str, cwd: Option<&str>, home: Option<&str>) -> Option<String> {
    for w in extract_command_words(cmd, home) {
        if let Some(glob_pos) = w.find(['*', '?', '[']) {
            let prefix = &w[..glob_pos];
            let dir_part = prefix.rsplit_once('/').map_or(".", |(d, _)| if d.is_empty() { "/" } else { d });
            let lit = prefix.rsplit('/').next().unwrap_or("");
            if let Some(resolved_dir) = resolve_candidate_path(dir_part, cwd, home) {
                let lower_dir = resolved_dir.to_ascii_lowercase();
                if is_secret_dir_path(lower_dir.trim_end_matches('/')) {
                    return Some(w);
                }
                if !lit.is_empty() && is_credential_path(&format!("{resolved_dir}/{lit}")) {
                    return Some(w);
                }
            } else if is_secret_dir_path(&dir_part.to_ascii_lowercase()) || (!lit.is_empty() && is_credential_path(prefix)) {
                return Some(w);
            }
            continue;
        }
        if is_credential_path(&w) {
            return Some(w);
        }
        if let Some(resolved) = resolve_candidate_path(&w, cwd, home)
            && is_credential_path(&resolved)
        {
            return Some(w);
        }
    }
    None
}

/// Extracts non-glob path candidates referenced inside a command for `work_dir` and on-disk symlink checks.
pub(super) fn command_path_candidates(cmd: &str, cwd: Option<&str>, home: Option<&str>) -> Vec<String> {
    let mut out = vec![];
    for w in extract_command_words(cmd, home) {
        if w.contains(['*', '?', '[']) {
            continue;
        }
        if (w.contains('/') || w.starts_with('~') || w.starts_with('.'))
            && let Some(resolved) = resolve_candidate_path(&w, cwd, home)
            && !out.contains(&resolved)
        {
            out.push(resolved);
        }
    }
    out
}

fn expand_ansi_c_quotes(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'$' && bytes[i + 1] == b'\'' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\'' {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 1;
                    match bytes[i] {
                        b'x' if i + 2 < bytes.len() => {
                            if let (Some(h), Some(l)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                                out.push(((h << 4) | l) as char);
                                i += 3;
                                continue;
                            }
                        }
                        b'n' => {
                            out.push('\n');
                            i += 1;
                            continue;
                        }
                        b't' => {
                            out.push('\t');
                            i += 1;
                            continue;
                        }
                        b'r' => {
                            out.push('\r');
                            i += 1;
                            continue;
                        }
                        other => {
                            out.push(other as char);
                            i += 1;
                            continue;
                        }
                    }
                }
                if let Some(ch) = s[i..].chars().next() {
                    out.push(ch);
                    i += ch.len_utf8();
                } else {
                    break;
                }
            }
            if i < bytes.len() && bytes[i] == b'\'' {
                i += 1;
            }
        } else if let Some(ch) = s[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn expand_braces(word: &str, max: usize) -> Vec<String> {
    let Some(open) = word.find('{') else {
        return vec![word.to_owned()];
    };
    let bytes = word.as_bytes();
    let mut depth = 0usize;
    let mut commas = vec![];
    for (i, &b) in bytes.iter().enumerate().skip(open) {
        if b == b'{' {
            depth += 1;
        } else if b == b'}' {
            depth -= 1;
            if depth == 0 {
                if commas.is_empty() {
                    return vec![word.to_owned()];
                }
                let mut bounds = vec![open];
                bounds.extend_from_slice(&commas);
                bounds.push(i);
                let mut out = vec![];
                for pair in bounds.windows(2) {
                    let part = &word[pair[0] + 1..pair[1]];
                    let combined = format!("{}{}{}", &word[..open], part, &word[i + 1..]);
                    for sub in expand_braces(&combined, max) {
                        if out.len() < max {
                            out.push(sub);
                        }
                    }
                }
                return out;
            }
        } else if b == b',' && depth == 1 {
            commas.push(i);
        }
    }
    vec![word.to_owned()]
}

/// Pure lexical check that `path` stays inside `root` (decoding `file://`, normalizing `.` and `..`; relative paths resolve against `root`).
pub(super) fn path_inside(root: &str, path: &str, home: Option<&str>) -> bool {
    let Some(candidate) = resolve_candidate_path(path, Some(root), home) else {
        return false;
    };
    let root_norm = normalize_lexical(root);
    candidate == root_norm || candidate.starts_with(&format!("{root_norm}/"))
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
