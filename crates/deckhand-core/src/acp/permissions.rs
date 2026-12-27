//! ACP permission judging, approval binding, question disambiguation, and form elicitation handling.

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

const SECRET_DIRS: &[&str] = &[".ssh", ".aws", ".gnupg", ".kube", ".docker", ".git", ".password-store", ".config/gh", "library/keychains"];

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
    /// Auto-allow known non-secret read-only actions (`read`, `search`, `fetch`, `think`) and refuse mutations/unknowns.
    ReadOnly,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionPolicy {
    #[serde(default)]
    pub mode: PermissionMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_dir: Option<String>,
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

/// An open server -> client request waiting for a user decision (persisted in `Kept`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PendingServerRequest {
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
        tool_call_id: String,
        prompt: String,
        /// `(option_id, disambiguated_label)` in server order.
        options: Vec<(String, String)>,
    },
    Elicitation {
        ask: AskId,
        at: Wall,
        session_id: String,
        message: String,
        fields: Vec<ElicitationField>,
    },
}

impl PendingServerRequest {
    pub fn ask(&self) -> AskId {
        match self {
            Self::Permission { ask, .. } | Self::Question { ask, .. } | Self::Elicitation { ask, .. } => *ask,
        }
    }
    pub fn at(&self) -> Wall {
        match self {
            Self::Permission { at, .. } | Self::Question { at, .. } | Self::Elicitation { at, .. } => *at,
        }
    }
    pub fn question_text(&self) -> String {
        match self {
            Self::Permission { binding, .. } => format!("Allow tool call? {}", binding.displayed_action),
            Self::Question { prompt, .. } => prompt.clone(),
            Self::Elicitation { message, fields, .. } => {
                if fields.is_empty() {
                    message.clone()
                } else {
                    let names: Vec<_> = fields.iter().map(|f| f.title.as_deref().unwrap_or(&f.name)).collect();
                    format!("{message} ({})", names.join(", "))
                }
            }
        }
    }
    pub fn ask_options(&self) -> (Vec<AskOption>, bool) {
        match self {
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
                (opts, true)
            }
            Self::Elicitation { fields, .. } => {
                if fields.len() == 1 && !fields[0].enum_values.is_empty() {
                    let opts = fields[0].enum_values.iter().take(OPTIONS_MAX).map(|v| AskOption { label: line(v), about: None }).collect();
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
    /// Auto-refuse immediately (e.g. `switch_mode`, credential path, or `ReadOnly` mutation).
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

/// Finds the `allow_once` option id. NEVER returns `allow_always`.
pub(super) fn pick_allow_once(options: &[PermissionOption]) -> Option<String> {
    options.iter().find(|o| o.kind.as_deref() == Some("allow_once")).map(|o| o.option_id.clone())
}

/// Finds the `reject_once` option id (falling back to any `reject*` option, never `allow*`).
pub(super) fn pick_reject(options: &[PermissionOption]) -> Option<String> {
    options.iter().find(|o| o.kind.as_deref() == Some("reject_once")).or_else(|| options.iter().find(|o| o.kind.as_deref().is_some_and(|k| k.starts_with("reject")))).map(|o| o.option_id.clone())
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

/// Evaluates accumulated `evidence` under `policy` and produces `AutoAllow`, `AutoRefuse`, or `AskUser`.
pub(super) fn evaluate_permission(
    child: ChildKey,
    session_id: &str,
    turn: u64,
    request_id: &RpcId,
    evidence: &ToolEvidence,
    options: &[PermissionOption],
    policy: &PermissionPolicy,
) -> PolicyDecision {
    let allow_once = pick_allow_once(options);
    let reject_once = pick_reject(options);
    let displayed = evidence.displayed_action();

    // 1. Hard refusals: mode switches and credential/secret files are NEVER allowed.
    if evidence.effective_kind() == Some("switch_mode") {
        return PolicyDecision::AutoRefuse { option_id: reject_once, detail: "mode switches are not allowed".into() };
    }
    if let Some(secret_path) = evidence.paths.iter().find(|p| is_credential_path(p)) {
        return PolicyDecision::AutoRefuse { option_id: reject_once, detail: format!("credential path refused: {}", clean_one_line(secret_path, 120)) };
    }

    // 2. Unknown evidence: NEVER auto-answered yes under any setting.
    if !evidence.is_known() {
        if policy.mode == PermissionMode::ReadOnly {
            return PolicyDecision::AutoRefuse { option_id: reject_once, detail: format!("read-only policy refused unknown action ({displayed})") };
        }
        return PolicyDecision::AskUser(Box::new(ApprovalBinding {
            child,
            session_id: session_id.to_owned(),
            turn,
            request_id: request_id.clone(),
            tool_call_id: evidence.tool_call_id.clone(),
            allow_once_option: allow_once,
            reject_once_option: reject_once,
            displayed_action: displayed,
            fingerprint: evidence.fingerprint(),
        }));
    }

    // 3. Mode-specific auto-decisions (only when evidence is known & allow_once exists).
    let is_read_only_kind = matches!(evidence.effective_kind(), Some("read" | "search" | "fetch" | "think"));
    let paths_within_work_dir = policy.work_dir.as_deref().is_none_or(|root| evidence.paths.iter().all(|p| path_inside(root, p)));

    match policy.mode {
        PermissionMode::ReadOnly => {
            if is_read_only_kind
                && paths_within_work_dir
                && let Some(opt) = allow_once
            {
                return PolicyDecision::AutoAllow { option_id: opt, detail: format!("read-only auto-allow: {displayed}") };
            }
            PolicyDecision::AutoRefuse { option_id: reject_once, detail: format!("read-only policy refused: {displayed}") }
        }
        PermissionMode::AllowKnown => {
            if paths_within_work_dir && let Some(opt) = allow_once {
                return PolicyDecision::AutoAllow { option_id: opt, detail: format!("policy auto-allow: {displayed}") };
            }
            PolicyDecision::AskUser(Box::new(ApprovalBinding {
                child,
                session_id: session_id.to_owned(),
                turn,
                request_id: request_id.clone(),
                tool_call_id: evidence.tool_call_id.clone(),
                allow_once_option: allow_once,
                reject_once_option: reject_once,
                displayed_action: displayed,
                fingerprint: evidence.fingerprint(),
            }))
        }
        PermissionMode::Ask => PolicyDecision::AskUser(Box::new(ApprovalBinding {
            child,
            session_id: session_id.to_owned(),
            turn,
            request_id: request_id.clone(),
            tool_call_id: evidence.tool_call_id.clone(),
            allow_once_option: allow_once,
            reject_once_option: reject_once,
            displayed_action: displayed,
            fingerprint: evidence.fingerprint(),
        })),
    }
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
pub(super) fn recheck_binding(binding: &ApprovalBinding, child: ChildKey, session_id: Option<&str>, turn: Option<u64>, evidence: &ToolEvidence) -> Result<String, BindingMismatch> {
    if binding.child != child {
        return Err(BindingMismatch::ChildChanged);
    }
    if session_id != Some(binding.session_id.as_str()) {
        return Err(BindingMismatch::SessionChanged);
    }
    if turn != Some(binding.turn) {
        return Err(BindingMismatch::TurnChanged);
    }
    if evidence.effective_kind() == Some("switch_mode") {
        return Err(BindingMismatch::ForbiddenNow("mode switches are not allowed".into()));
    }
    if let Some(secret_path) = evidence.paths.iter().find(|p| is_credential_path(p)) {
        return Err(BindingMismatch::ForbiddenNow(format!("credential path refused: {}", clean_one_line(secret_path, 120))));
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
    let required: Vec<String> = schema.get("required").and_then(Value::as_array).map(|arr| arr.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default();

    let mut fields = vec![];
    for (name, spec) in props {
        let Some(spec_obj) = spec.as_object() else {
            return Err(format!("elicitation property '{name}' must be an object"));
        };
        let field_type = match spec_obj.get("type").and_then(Value::as_str) {
            Some("string") => ElicitationFieldType::String,
            Some("integer") => ElicitationFieldType::Integer,
            Some("number") => ElicitationFieldType::Number,
            Some("boolean") => ElicitationFieldType::Boolean,
            other => return Err(format!("unsupported elicitation field type for '{name}': {other:?}")),
        };
        let title = spec_obj.get("title").and_then(Value::as_str).map(|s| clean_one_line(&secrets::hidden(s), 120));
        let enum_values = spec_obj.get("enum").and_then(Value::as_array).map(|arr| arr.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default();
        fields.push(ElicitationField { name: name.clone(), field_type, required: required.contains(name), title, enum_values });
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

/// Converts a single-field user text/choice reply into a typed elicitation map, or `Err` if coercion fails (e.g. non-numeric text for required number).
pub(super) fn coerce_single_field_reply(fields: &[ElicitationField], chosen_label: Option<&str>, text: Option<&str>) -> Result<BTreeMap<String, Value>, String> {
    if fields.len() != 1 {
        return Err("multi-field elicitation requires structured answer".into());
    }
    let field = &fields[0];
    let raw = chosen_label.or(text).map(str::trim).filter(|s| !s.is_empty());
    let Some(raw) = raw else {
        return if field.required { Err(format!("missing required field '{}'", field.name)) } else { Ok(BTreeMap::new()) };
    };
    let val = match field.field_type {
        ElicitationFieldType::String => Value::String(raw.to_owned()),
        ElicitationFieldType::Integer => raw.parse::<i64>().map(Value::from).map_err(|_| format!("invalid integer for '{}'", field.name))?,
        ElicitationFieldType::Number => {
            let n: f64 = raw.parse().map_err(|_| format!("invalid number for '{}'", field.name))?;
            serde_json::Number::from_f64(n).map(Value::Number).ok_or_else(|| format!("non-finite number for '{}'", field.name))?
        }
        ElicitationFieldType::Boolean => match raw.to_ascii_lowercase().as_str() {
            "true" | "yes" | "1" => Value::Bool(true),
            "false" | "no" | "0" => Value::Bool(false),
            _ => return Err(format!("invalid boolean for '{}'", field.name)),
        },
    };
    let mut map = BTreeMap::new();
    map.insert(field.name.clone(), val);
    validate_elicitation_content(fields, &map)?;
    Ok(map)
}

/// Whether a path points to a credential or secret file (by pure path/filename inspection).
pub(super) fn is_credential_path(path: &str) -> bool {
    let cleaned = path.strip_prefix("file://").unwrap_or(path).trim().replace('\\', "/");
    let lower = cleaned.to_ascii_lowercase();
    let trimmed = lower.trim_end_matches('/');
    let file_name = trimmed.rsplit('/').next().unwrap_or("");
    if credentials::is_secret_name(file_name) {
        return true;
    }
    if credentials::SIGN_INS.contains(&file_name) {
        return true;
    }
    for dir in SECRET_DIRS {
        if trimmed == *dir || trimmed.starts_with(&format!("{dir}/")) || trimmed.contains(&format!("/{dir}/")) || trimmed.ends_with(&format!("/{dir}")) {
            return true;
        }
    }
    false
}

/// Pure lexical check that `path` stays inside `root` (normalizing `.` and `..`; relative paths resolve against `root`).
fn path_inside(root: &str, path: &str) -> bool {
    let raw = path.strip_prefix("file://").unwrap_or(path).trim();
    if raw.is_empty() || raw.contains('\0') {
        return false;
    }
    let root_norm = normalize_lexical(root);
    let candidate = if raw.starts_with('/') { normalize_lexical(raw) } else { normalize_lexical(&format!("{root_norm}/{raw}")) };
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

pub(super) fn line(text: &str) -> Line {
    Line::cleaned(text)
}

pub(super) fn text(raw: &str) -> Text {
    Text::new(raw).unwrap_or_else(|_| Text::new(clean_one_line(raw, 4_000)).expect("cleaned fits"))
}
