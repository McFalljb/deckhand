//! ACP JSON-RPC 2.0 wire types, dual-dialect initialization, sign-in classification, and the explicit table of named protocol exceptions.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Prefix printed on stdout or stderr by Antigravity when no sign-in is available.
pub const SIGN_IN_PREFIX: &str = "Open the following link to authenticate the ACP server: ";

/// ACP `auth_required` JSON-RPC error code.
pub const AUTH_REQUIRED_CODE: i64 = -32000;
/// ACP `resource_not_found` JSON-RPC error code.
pub const RESOURCE_NOT_FOUND_CODE: i64 = -32002;
/// JSON-RPC `method_not_found` error code.
pub const METHOD_NOT_FOUND_CODE: i64 = -32601;

/// One named exception to strict JSON-RPC 2.0 / ordering rules, with its source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProtocolException {
    pub name: &'static str,
    pub source: &'static str,
    pub summary: &'static str,
}

/// Every protocol exception this ACP client accepts, in one explicit table.
pub const PROTOCOL_EXCEPTIONS: &[ProtocolException] = &[
    ProtocolException {
        name: "antigravity_early_available_commands_update",
        source: "integrations/pi/lib/agy.ts:213-215,253-269",
        summary: "Antigravity emits session/update (available_commands_update) for the new sessionId before session/new returns; retained bounded per sessionId until binding completes.",
    },
    ProtocolException {
        name: "antigravity_sign_in_line",
        source: "integrations/pi/lib/acp.ts:21-22,37,181-186,388",
        summary: "Antigravity prints a plain-text sign-in link line on stdout or stderr; mapped to SignInRequired instead of malformed JSON-RPC.",
    },
    ProtocolException {
        name: "acp_dual_initialize_dialect",
        source: "integrations/pi/lib/acp.ts:14-17,478-486",
        summary: "initialize sends both v2 (info/capabilities) and v1 (clientInfo/clientCapabilities, advertising neither fs nor terminal) shapes, and reads either agentInfo/info and agentCapabilities/capabilities.",
    },
    ProtocolException {
        name: "antigravity_auth_error_codes",
        source: "integrations/pi/lib/acp.ts:160; integrations/pi/lib/agy.ts:169-175",
        summary: "JSON-RPC -32000 (auth_required), -32603 with 'No browser is available here', and -32602 with 'GEMINI_API_KEY is not set' map to SignInRequired.",
    },
    ProtocolException {
        name: "codex_bare_jsonl_framing",
        source: "docs/CODEX.md:467-481",
        summary: "WireMode::BareJsonl allows JSON objects without a jsonrpc field for Codex app-server reuse; WireMode::JsonRpc2 requires jsonrpc == '2.0'.",
    },
];

/// Wire framing mode for a stdio native channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireMode {
    /// Strict ACP JSON-RPC 2.0: every JSON message must carry `"jsonrpc": "2.0"`.
    JsonRpc2,
    /// Bare JSON-lines without `"jsonrpc"` (used by Codex app-server sharing the channel record).
    BareJsonl,
}

/// A JSON-RPC 2.0 request id (integer or string). Kept distinct per direction in `Channel`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RpcId {
    Int(i64),
    Str(String),
}

impl RpcId {
    pub fn to_json(&self) -> Value {
        match self {
            Self::Int(n) => Value::from(*n),
            Self::Str(s) => Value::from(s.as_str()),
        }
    }
    pub fn from_json(value: &Value) -> Option<Self> {
        value.as_i64().map(Self::Int).or_else(|| value.as_str().map(|s| Self::Str(s.to_owned())))
    }
}

/// A JSON-RPC 2.0 error object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

/// Typed terminal errors that end *this* ACP channel and nothing else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChannelError {
    /// A single line exceeded `ACP_LINE_BYTES_MAX` (newline included).
    LineTooLong { limit: usize, got: usize },
    /// Complete line bytes were not valid UTF-8.
    InvalidUtf8,
    /// Stdout offset skipped forward (bytes lost before being read).
    StreamGap { expected: u64, got: u64 },
    /// Line on stdout was not valid JSON (and not a named sign-in line exception).
    MalformedJson { detail: String },
    /// Valid JSON broke the JSON-RPC 2.0 / ACP protocol contract.
    ProtocolViolation { detail: String },
    /// Response id did not match any open client -> server request.
    UnexpectedResponse { id: RpcId },
    /// Server sent more concurrent requests than `ACP_PENDING_REQUESTS_MAX`.
    TooManyServerRequests { limit: usize },
    /// Outgoing write buffer exceeded `ACP_OUTBOX_BYTES_MAX`.
    WriteQueueFull { limit: usize },
    /// The agent requires user sign-in (`-32000`, sign-in link, or auth error).
    SignInRequired {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        detail: String,
    },
    /// Server did not finish the cancelled turn within `ACP_CANCEL_GRACE` (10 s).
    CancelTimeout,
    /// Underlying child process exited unexpectedly or broke stdin.
    ProcessEnded { detail: String },
}

/// Client identity sent in both ACP initialize dialects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientInfo {
    pub name: String,
    pub title: String,
    pub version: String,
}

impl Default for ClientInfo {
    fn default() -> Self {
        Self { name: "deckhand".into(), title: "Deckhand".into(), version: "0.1.0".into() }
    }
}

/// Builds the dual-dialect `initialize` params (v2 `info`/`capabilities` + v1 `clientInfo`/`clientCapabilities`).
/// Advertises neither filesystem nor terminal capabilities so the agent uses its own tools under ACP permissions.
pub fn initialize_params(info: &ClientInfo) -> Value {
    let info_val = json!({
        "name": info.name,
        "title": info.title,
        "version": info.version,
    });
    json!({
        "protocolVersion": 2,
        "info": info_val,
        "capabilities": {},
        "clientInfo": info_val,
        "clientCapabilities": {
            "fs": { "readTextFile": false, "writeTextFile": false },
            "terminal": false,
        },
    })
}

/// Negotiated capabilities parsed from either v1 (`agentInfo`/`agentCapabilities`) or v2 (`info`/`capabilities`) replies.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InitializeReply {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol_version: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_version: Option<String>,
    #[serde(default)]
    pub can_resume: bool,
    #[serde(default)]
    pub can_fork: bool,
    #[serde(default)]
    pub can_append_system_prompt: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub auth_methods: Vec<String>,
}

/// Parses an `initialize` result in either ACP v1 or v2 dialect.
pub fn parse_initialize_reply(result: &Value) -> Result<InitializeReply, ChannelError> {
    let Some(obj) = result.as_object() else {
        return Err(ChannelError::ProtocolViolation { detail: "initialize result must be a JSON object".into() });
    };
    let protocol_version = obj.get("protocolVersion").and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok());
    let info = obj.get("agentInfo").or_else(|| obj.get("info")).and_then(Value::as_object);
    let agent_name = info.and_then(|i| i.get("name")).and_then(Value::as_str).map(str::to_owned);
    let agent_version = info.and_then(|i| i.get("version")).and_then(Value::as_str).map(str::to_owned);
    let caps = obj.get("agentCapabilities").or_else(|| obj.get("capabilities")).and_then(Value::as_object);
    let session_caps = caps.and_then(|c| c.get("sessionCapabilities")).and_then(Value::as_object);
    let can_resume = session_caps.and_then(|s| s.get("resume")).is_some_and(|v| !v.is_null() && v != &Value::Bool(false));
    let can_fork = session_caps.and_then(|s| s.get("fork")).is_some_and(|v| !v.is_null() && v != &Value::Bool(false));
    let can_append_system_prompt =
        caps.and_then(|c| c.get("_meta")).and_then(|m| m.get("antigravity")).and_then(|a| a.get("systemPrompt")).and_then(|s| s.get("append")).and_then(Value::as_bool).unwrap_or(false);
    let auth_methods = obj
        .get("authMethods")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(|m| m.get("id").and_then(Value::as_str).or_else(|| m.as_str()).map(str::to_owned)).collect())
        .unwrap_or_default();
    Ok(InitializeReply { protocol_version, agent_name, agent_version, can_resume, can_fork, can_append_system_prompt, auth_methods })
}

/// Parses a version string with optional `v` or `agy_acp_server_` prefix (`1.5.18`, `v1.5.12`, `agy_acp_server_1.5.12`).
pub fn parse_version(raw: &str) -> Option<(u32, u32, u32)> {
    let trimmed = raw.trim();
    let rest = trimmed.strip_prefix("agy_acp_server_").or_else(|| trimmed.strip_prefix('v')).unwrap_or(trimmed);
    let mut parts = rest.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch_part = parts.next()?;
    let digits: String = patch_part.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return None;
    }
    let patch = digits.parse::<u32>().ok()?;
    Some((major, minor, patch))
}

/// Checks whether a JSON-RPC error represents sign-in required (named exception `antigravity_auth_error_codes`).
pub fn is_sign_in_error(err: &RpcError) -> bool {
    if err.code == AUTH_REQUIRED_CODE {
        return true;
    }
    let data_text = err.data.as_ref().map(|d| d.as_str().map(str::to_owned).unwrap_or_else(|| d.to_string())).unwrap_or_default();
    if err.code == -32603 && (err.message.contains("No browser is available here") || data_text.contains("No browser is available here")) {
        return true;
    }
    if err.code == -32602 && (err.message.contains("GEMINI_API_KEY is not set") || data_text.contains("GEMINI_API_KEY is not set")) {
        return true;
    }
    false
}

/// Extracts a sign-in URL from a plain-text line if it matches `SIGN_IN_PREFIX`.
pub fn sign_in_link(line: &str) -> Option<String> {
    let trimmed = line.trim();
    trimmed.strip_prefix(SIGN_IN_PREFIX).map(|rest| rest.trim().to_owned()).filter(|url| !url.is_empty())
}

/// Current mode, model, and config options tracked continuously (outside turns too).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub available_modes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_model: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub available_models: Vec<String>,
    /// Keyed by config option `id`: `(category, current_value, allowed_values)`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub options: BTreeMap<String, ConfigOptionState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_used: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigOptionState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_value: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<String>,
}

impl SessionConfig {
    /// Constructs a fresh `SessionConfig` for a newly bound session (`session/new`, `session/resume`, or `session/fork`),
    /// preferring `configOptions` for model/mode, then legacy `models.currentModelId` / `modes.currentModeId`, else `None`.
    pub fn from_setup(value: &Value) -> Self {
        let mut cfg = Self::default();
        cfg.apply_setup(value);
        cfg
    }

    /// Applies `configOptions`, `modes`, and `models` onto this `SessionConfig`.
    pub fn apply_setup(&mut self, value: &Value) {
        if let Some(opts) = value.get("configOptions").and_then(Value::as_array) {
            self.apply_config_options(opts);
        }
        if let Some(modes) = value.get("modes").and_then(Value::as_object) {
            if self.current_mode.is_none()
                && let Some(cur) = modes.get("currentModeId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
            {
                self.current_mode = Some(cur.to_owned());
            }
            if self.available_modes.is_empty()
                && let Some(avail) = modes.get("availableModes").and_then(Value::as_array)
            {
                self.available_modes = avail.iter().filter_map(|m| m.get("id").and_then(Value::as_str).map(str::to_owned)).collect();
            }
        }
        if let Some(models) = value.get("models").and_then(Value::as_object) {
            if self.current_model.is_none()
                && let Some(cur) = models.get("currentModelId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
            {
                self.current_model = Some(cur.to_owned());
            }
            if self.available_models.is_empty()
                && let Some(avail) = models.get("availableModels").and_then(Value::as_array)
            {
                self.available_models = avail.iter().filter_map(|m| m.get("modelId").and_then(Value::as_str).map(str::to_owned)).collect();
            }
        }
    }

    pub fn apply_config_options(&mut self, opts: &[Value]) {
        self.options.clear();
        for opt in opts {
            let Some(id) = opt.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) else { continue };
            let category = opt.get("category").and_then(Value::as_str).map(str::to_owned);
            let current_value = opt.get("currentValue").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
            let values = flatten_select_values(opt);
            if id == "mode" || category.as_deref() == Some("mode") {
                self.current_mode = current_value.clone();
                if !values.is_empty() {
                    self.available_modes = values.clone();
                }
            }
            if id == "model" || category.as_deref() == Some("model") {
                self.current_model = current_value.clone();
                if !values.is_empty() {
                    self.available_models = values.clone();
                }
            }
            self.options.insert(id.to_owned(), ConfigOptionState { category, current_value, values });
        }
    }

    pub fn apply_mode_update(&mut self, mode_id: &str) {
        if mode_id.is_empty() {
            return;
        }
        self.current_mode = Some(mode_id.to_owned());
        for opt in self.options.values_mut() {
            if opt.category.as_deref() == Some("mode") {
                opt.current_value = Some(mode_id.to_owned());
            }
        }
    }

    pub fn apply_single_config_value(&mut self, config_id: &str, value: &str) {
        if let Some(opt) = self.options.get_mut(config_id) {
            opt.current_value = Some(value.to_owned());
            if config_id == "mode" || opt.category.as_deref() == Some("mode") {
                self.current_mode = Some(value.to_owned());
            }
            if config_id == "model" || opt.category.as_deref() == Some("model") {
                self.current_model = Some(value.to_owned());
            }
        }
    }
}

fn flatten_select_values(opt: &Value) -> Vec<String> {
    if opt.get("type").and_then(Value::as_str) != Some("select") {
        return vec![];
    }
    let Some(items) = opt.get("options").and_then(Value::as_array) else { return vec![] };
    let mut out = vec![];
    for item in items {
        if let Some(v) = item.get("value").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            out.push(v.to_owned());
        } else if let Some(group) = item.get("options").and_then(Value::as_array) {
            for sub in group {
                if let Some(v) = sub.get("value").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    out.push(v.to_owned());
                }
            }
        }
    }
    out
}

/// Serializes an outgoing JSON-RPC 2.0 (or bare JSONL) line with trailing `\n`.
pub fn encode_request(wire: WireMode, id: u64, method: &str, params: &Value) -> Vec<u8> {
    let mut obj = serde_json::Map::new();
    if wire == WireMode::JsonRpc2 {
        obj.insert("jsonrpc".into(), Value::String("2.0".into()));
    }
    obj.insert("id".into(), Value::from(id));
    obj.insert("method".into(), Value::String(method.into()));
    if !params.is_null() {
        obj.insert("params".into(), params.clone());
    }
    let mut out = serde_json::to_vec(&Value::Object(obj)).expect("JSON object always serializes");
    out.push(b'\n');
    out
}

pub fn encode_notification(wire: WireMode, method: &str, params: &Value) -> Vec<u8> {
    let mut obj = serde_json::Map::new();
    if wire == WireMode::JsonRpc2 {
        obj.insert("jsonrpc".into(), Value::String("2.0".into()));
    }
    obj.insert("method".into(), Value::String(method.into()));
    if !params.is_null() {
        obj.insert("params".into(), params.clone());
    }
    let mut out = serde_json::to_vec(&Value::Object(obj)).expect("JSON object always serializes");
    out.push(b'\n');
    out
}

pub fn encode_response_ok(wire: WireMode, id: &RpcId, result: &Value) -> Vec<u8> {
    let mut obj = serde_json::Map::new();
    if wire == WireMode::JsonRpc2 {
        obj.insert("jsonrpc".into(), Value::String("2.0".into()));
    }
    obj.insert("id".into(), id.to_json());
    obj.insert("result".into(), result.clone());
    let mut out = serde_json::to_vec(&Value::Object(obj)).expect("JSON object always serializes");
    out.push(b'\n');
    out
}

pub fn encode_response_err(wire: WireMode, id: &RpcId, code: i64, message: &str) -> Vec<u8> {
    let mut obj = serde_json::Map::new();
    if wire == WireMode::JsonRpc2 {
        obj.insert("jsonrpc".into(), Value::String("2.0".into()));
    }
    obj.insert("id".into(), id.to_json());
    obj.insert("error".into(), json!({ "code": code, "message": message }));
    let mut out = serde_json::to_vec(&Value::Object(obj)).expect("JSON object always serializes");
    out.push(b'\n');
    out
}
