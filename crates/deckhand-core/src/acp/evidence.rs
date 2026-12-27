//! Durable accumulated tool-call evidence across updates and restarts, cleanly separating
//! non-downgradable historical risk (accumulated paths, sticky credential/overflow flags, monotonic kind/diff risk)
//! from current action identity tracked by a durable `action_rev`.

use deckhand_files::secrets;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use super::permissions;
use crate::limits::ACP_TOOL_PATHS_MAX;

const COMMAND_FIELDS: &[&str] = &["CommandLine", "command_line", "commandLine", "command"];
const CWD_FIELDS: &[&str] = &["Cwd", "WorkingDirectory", "working_dir", "workingDir", "cwd"];
const PATH_FIELDS: &[&str] =
    &["path", "filePath", "file_path", "Path", "TargetFile", "AbsolutePath", "File", "DirectoryPath", "SearchPath", "SearchDirectory", "Url", "paths", "Paths", "files", "Files"];

/// Fingerprint of the action shown to the user for an approval; includes durable `action_rev`
/// so `A -> B -> A` produces distinct revisions and invalidates prior approvals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionFingerprint {
    /// Durable action revision (`>= 1` for newly created records; `0` indicates a legacy unverified record).
    #[serde(default)]
    pub action_rev: u64,
    pub kind: Option<String>,
    pub title: Option<String>,
    pub command: Option<String>,
    pub command_cwd: Option<String>,
    pub paths: Vec<String>,
    pub paths_complete: bool,
    pub has_diff: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_input_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_digest: Option<String>,
}

/// Approval-relevant identity snapshot (everything except `action_rev` itself) used to detect
/// whether a `tool_call`, `tool_call_update`, or `request_permission.toolCall` changed action identity.
#[derive(Debug, Clone, PartialEq, Eq)]
struct IdentitySnapshot {
    effective_kind: Option<String>,
    title: Option<String>,
    command: Option<String>,
    command_cwd: Option<String>,
    paths: Vec<String>,
    paths_complete: bool,
    has_diff: bool,
    saw_credential_path: bool,
    raw_input_supplied: bool,
    raw_input_digest: Option<String>,
    latest_diff_digest: Option<String>,
}

/// Accumulated evidence for one tool call in one ACP session. Persisted in `Kept` so core restarts never lose it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolEvidence {
    pub session_id: String,
    pub tool_call_id: String,
    /// Durable action revision advancing whenever approval-relevant identity changes (`A -> B -> A` yields 3 distinct revisions).
    /// `0` indicates a legacy persisted record without trustworthy revision state.
    #[serde(default)]
    pub action_rev: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_cwd: Option<String>,
    /// Latest supplied `rawInput` JSON value (object, array, scalar, or explicit `null`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_input: Option<Value>,
    /// True if `rawInput` was explicitly supplied (distinguishes supplied `null` from omitted `rawInput` across JSON round-trips).
    #[serde(default)]
    pub raw_input_supplied: bool,
    /// Canonical SHA-256 digest of the current `rawInput` JSON value (including arrays, scalars, `null`, and `null`-valued object members).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_input_digest: Option<String>,
    /// Historical accumulated paths seen across all updates (deduplicated, never removed, bounded by `ACP_TOOL_PATHS_MAX`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    /// Sticky flag: false if any path entry was unreadable/malformed or exceeded `ACP_TOOL_PATHS_MAX`.
    pub paths_complete: bool,
    /// Sticky historical risk: true if any update carried a diff payload.
    #[serde(default)]
    pub has_diff: bool,
    /// Canonical SHA-256 digest of the **latest supplied ordered diff payload** (replaces set-of-digests so `A -> B -> A` advances `action_rev`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_diff_digest: Option<String>,
    /// Sticky historical risk: true if ANY path seen on this call (even beyond `ACP_TOOL_PATHS_MAX`) matched a credential path.
    #[serde(default)]
    pub saw_credential_path: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_path_detail: Option<String>,
    /// Monotonic update counter (used for LRU eviction when `ACP_TOOL_CALLS_MAX` is reached).
    pub seq: u64,
}

impl ToolEvidence {
    pub fn new(session_id: String, tool_call_id: String, seq: u64) -> Self {
        Self {
            session_id,
            tool_call_id,
            action_rev: 1,
            title: None,
            kind: None,
            command: None,
            command_cwd: None,
            raw_input: None,
            raw_input_supplied: false,
            raw_input_digest: None,
            paths: vec![],
            paths_complete: true,
            has_diff: false,
            latest_diff_digest: None,
            saw_credential_path: false,
            credential_path_detail: None,
            seq,
        }
    }

    fn effective_raw_input_digest(&self) -> Option<String> {
        if let Some(d) = &self.raw_input_digest {
            return Some(d.clone());
        }
        if let Some(v) = &self.raw_input {
            return Some(canonical_value_sha256(v));
        }
        if self.raw_input_supplied {
            return Some(canonical_value_sha256(&Value::Null));
        }
        None
    }

    fn identity_snapshot(&self) -> IdentitySnapshot {
        IdentitySnapshot {
            effective_kind: self.effective_kind().map(str::to_owned),
            title: self.title.clone(),
            command: self.command.clone(),
            command_cwd: self.command_cwd.clone(),
            paths: self.paths.clone(),
            paths_complete: self.paths_complete,
            has_diff: self.has_diff,
            saw_credential_path: self.saw_credential_path,
            raw_input_supplied: self.raw_input_supplied || self.raw_input.is_some(),
            raw_input_digest: self.effective_raw_input_digest(),
            latest_diff_digest: self.latest_diff_digest.clone(),
        }
    }

    /// Applies an ACP `tool_call`, `tool_call_update`, or `session/request_permission`'s `toolCall` object.
    ///
    /// - Historical risk is monotonic: `paths` are always added (never removed), `saw_credential_path` and `!paths_complete`
    ///   and `has_diff` are sticky, and `kind` never downgrades to a lower-risk kind.
    /// - Current identity tracks canonical `rawInput` (including arrays, scalars, `null`, and `null`-valued object members)
    ///   and the canonical digest of the latest supplied ordered diff payload.
    /// - Advances `action_rev` and returns `true` iff approval-relevant identity changed (status-only updates return `false`).
    pub fn merge_tool_call(&mut self, tc: &Value, seq: u64) -> bool {
        let before = self.identity_snapshot();
        self.seq = seq;
        let Some(obj) = tc.as_object() else {
            return false;
        };

        if let Some(title) = non_empty_str(obj.get("title")) {
            self.title = Some(title.to_owned());
        }
        if let Some(kind) = non_empty_str(obj.get("kind")) {
            let allow_replace = self.kind.as_deref().is_none_or(|prev| kind_rank(kind) >= kind_rank(prev));
            if allow_replace {
                self.kind = Some(kind.to_owned());
            }
        }

        if let Some(raw_val) = obj.get("rawInput") {
            self.raw_input_supplied = true;
            match (self.raw_input.as_mut(), raw_val) {
                (Some(Value::Object(prev)), Value::Object(next)) => {
                    for (k, v) in next {
                        prev.insert(k.clone(), v.clone());
                    }
                }
                (_, other) => {
                    self.raw_input = Some(other.clone());
                }
            }
            self.raw_input_digest = Some(canonical_value_sha256(self.raw_input.as_ref().unwrap_or(&Value::Null)));
            if let Some(raw_obj) = raw_val.as_object() {
                if let Some(cmd) = extract_first_str(raw_obj, COMMAND_FIELDS) {
                    self.command = Some(cmd.to_owned());
                }
                if let Some(cwd) = extract_first_str(raw_obj, CWD_FIELDS) {
                    self.command_cwd = Some(cwd.to_owned());
                }
            }
        }

        if let Some(content) = obj.get("content").and_then(Value::as_array) {
            let diffs: Vec<&Value> = content.iter().filter(|entry| entry.get("type").and_then(Value::as_str) == Some("diff")).collect();
            if !diffs.is_empty() {
                self.has_diff = true;
                self.latest_diff_digest = Some(canonical_slice_sha256(&diffs));
            }
        }

        let (added_paths, complete, cred_hit) = extract_paths(tc);
        if !complete {
            self.paths_complete = false;
        }
        if let Some(cred) = cred_hit {
            self.saw_credential_path = true;
            if self.credential_path_detail.is_none() {
                self.credential_path_detail = Some(cred);
            }
        }
        for path in added_paths {
            if !self.paths.contains(&path) {
                if self.paths.len() < ACP_TOOL_PATHS_MAX {
                    self.paths.push(path);
                } else {
                    self.paths_complete = false;
                }
            }
        }

        let after = self.identity_snapshot();
        if after != before {
            self.action_rev = self.action_rev.saturating_add(1).max(1);
            true
        } else {
            false
        }
    }

    /// Whether this call carries concrete action shape (kind, command, rawInput, paths, or diff).
    /// An `interaction_` id carrying any of these is STILL judged as an action, not a harmless question.
    pub fn is_action_shaped(&self) -> bool {
        self.kind.is_some()
            || self.command.is_some()
            || self.raw_input_supplied
            || self.raw_input.is_some()
            || !self.paths.is_empty()
            || self.has_diff
            || !self.paths_complete
            || self.saw_credential_path
    }

    /// True if this is an ACP question (`interaction_…` id without any action shape).
    pub fn is_question(&self) -> bool {
        self.tool_call_id.starts_with("interaction_") && !self.is_action_shaped()
    }

    /// Effective kind. Contradictory evidence ALWAYS overrides a safer declared kind:
    /// - `switch_mode` stays `switch_mode` (always refused)
    /// - carrying a `command` is ALWAYS `"execute"` (never `"read"`)
    /// - carrying a diff is NEVER `"read"` (at least `"edit"`)
    pub fn effective_kind(&self) -> Option<&str> {
        if self.kind.as_deref() == Some("switch_mode") {
            return Some("switch_mode");
        }
        if self.command.is_some() {
            return Some("execute");
        }
        if self.has_diff {
            return match self.kind.as_deref() {
                Some("execute" | "delete" | "move") => self.kind.as_deref(),
                _ => Some("edit"),
            };
        }
        self.kind.as_deref()
    }

    /// Whether enough is known about this tool call for an automatic policy to judge it safely.
    /// If false, the user question says "not known" and NO setting auto-answers yes.
    pub fn is_known(&self) -> bool {
        if !self.paths_complete {
            return false;
        }
        match self.effective_kind() {
            None => false,
            Some("execute") => self.command.is_some(),
            Some("edit" | "delete" | "move") => !self.paths.is_empty(),
            Some("read" | "search" | "fetch" | "think") => self.command.is_none() && !self.has_diff,
            Some("switch_mode") => true,
            Some(_) => false,
        }
    }

    pub fn fingerprint(&self) -> ActionFingerprint {
        ActionFingerprint {
            action_rev: self.action_rev,
            kind: self.effective_kind().map(str::to_owned),
            title: self.title.clone(),
            command: self.command.clone(),
            command_cwd: self.command_cwd.clone(),
            paths: self.paths.clone(),
            paths_complete: self.paths_complete,
            has_diff: self.has_diff,
            raw_input_digest: self.effective_raw_input_digest(),
            diff_digest: self.latest_diff_digest.clone(),
        }
    }

    /// True if `rawInput` carries non-path / non-cwd payloads that cannot be inspected as a literal command.
    pub(super) fn has_uninspectable_execute_raw_input(&self) -> bool {
        if !self.raw_input_supplied && self.raw_input.is_none() {
            return false;
        }
        match &self.raw_input {
            None => true,
            Some(Value::Object(obj)) => obj.keys().any(|k| !PATH_FIELDS.contains(&k.as_str()) && !CWD_FIELDS.contains(&k.as_str())),
            Some(_) => true,
        }
    }

    /// Collects all string values inside `raw_input` (bounded) for guardrail matching when `command` is absent.
    pub(super) fn raw_input_strings(&self) -> Vec<String> {
        let mut out = vec![];
        fn walk(v: &Value, depth: usize, out: &mut Vec<String>) {
            if out.len() >= 256 || depth > 8 {
                return;
            }
            match v {
                Value::String(s) if !s.trim().is_empty() => out.push(s.clone()),
                Value::Array(arr) => {
                    for item in arr {
                        walk(item, depth + 1, out);
                    }
                }
                Value::Object(obj) => {
                    for val in obj.values() {
                        walk(val, depth + 1, out);
                    }
                }
                _ => {}
            }
        }
        if let Some(raw) = &self.raw_input {
            walk(raw, 0, &mut out);
        }
        out
    }

    /// Human-readable description of the action shown to the user (redacted of secrets).
    /// Explicitly says "not known" whenever the kind, command, or complete path set is unknown.
    pub fn displayed_action(&self) -> String {
        let mut parts = vec![];
        if let Some(kind) = self.effective_kind() {
            parts.push(format!("kind: {kind}"));
        } else {
            parts.push("action: not known".into());
        }
        if let Some(cmd) = &self.command {
            parts.push(format!("command: {}", clean_one_line(&secrets::hidden(cmd), 200)));
        } else if self.effective_kind() == Some("execute") {
            parts.push("command: not known".into());
        }
        if !self.paths.is_empty() {
            let shown: Vec<_> = self.paths.iter().take(8).map(|p| clean_one_line(p, 160)).collect();
            let more = if self.paths.len() > 8 { format!(" (+{} more)", self.paths.len() - 8) } else { String::new() };
            parts.push(format!("paths: {}{more}", shown.join(", ")));
        }
        if !self.paths_complete {
            parts.push("paths: not known (incomplete)".into());
        }
        if let Some(title) = &self.title
            && self.command.is_none()
        {
            parts.push(format!("title: {}", clean_one_line(&secrets::hidden(title), 120)));
        }
        if !self.is_known() && !parts.iter().any(|p| p.contains("not known")) {
            parts.push("details: not known".into());
        }
        parts.join("; ")
    }
}

fn kind_rank(kind: &str) -> u8 {
    match kind {
        "read" | "search" | "fetch" | "think" => 1,
        "edit" | "delete" | "move" => 3,
        "execute" => 4,
        "switch_mode" => 5,
        _ => 2,
    }
}

fn canonical_value_sha256(val: &Value) -> String {
    let mut h = Sha256::new();
    hash_canonical(&mut h, val);
    hex_lower(&h.finalize())
}

fn canonical_slice_sha256(vals: &[&Value]) -> String {
    let mut h = Sha256::new();
    h.update(b"[");
    h.update((vals.len() as u64).to_le_bytes());
    for val in vals {
        hash_canonical(&mut h, val);
        h.update(b",");
    }
    h.update(b"]");
    hex_lower(&h.finalize())
}

fn hash_canonical(h: &mut Sha256, val: &Value) {
    match val {
        Value::Null => h.update(b"N"),
        Value::Bool(b) => h.update(if *b { b"T" } else { b"F" }),
        Value::Number(n) => {
            h.update(b"#");
            let s = n.to_string();
            h.update((s.len() as u64).to_le_bytes());
            h.update(s.as_bytes());
        }
        Value::String(s) => {
            h.update(b"S");
            h.update((s.len() as u64).to_le_bytes());
            h.update(s.as_bytes());
        }
        Value::Array(arr) => {
            h.update(b"[");
            h.update((arr.len() as u64).to_le_bytes());
            for item in arr {
                hash_canonical(h, item);
                h.update(b",");
            }
            h.update(b"]");
        }
        Value::Object(obj) => {
            h.update(b"{");
            let mut keys: Vec<&String> = obj.keys().collect();
            keys.sort();
            h.update((keys.len() as u64).to_le_bytes());
            for k in keys {
                h.update((k.len() as u64).to_le_bytes());
                h.update(k.as_bytes());
                h.update(b":");
                hash_canonical(h, &obj[k]);
                h.update(b",");
            }
            h.update(b"}");
        }
    }
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub(super) fn clean_one_line(text: &str, max_chars: usize) -> String {
    let cleaned: String = text.chars().filter(|&c| !c.is_control() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() > max_chars {
        let head: String = collapsed.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{head}…")
    } else {
        collapsed
    }
}

fn non_empty_str(val: Option<&Value>) -> Option<&str> {
    val.and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn extract_first_str<'a>(obj: &'a serde_json::Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|&k| non_empty_str(obj.get(k)))
}

/// Extracts every path named in `locations`, `content` diffs, and `rawInput` path fields (plus one nested level).
/// Decodes local `file://` URLs ONCE with UTF-8-safe prefix handling, and checks EVERY path against credential rules
/// even past `ACP_TOOL_PATHS_MAX` so no credential path can hide past index 256.
pub(super) fn extract_paths(tc: &Value) -> (Vec<String>, bool, Option<String>) {
    let mut paths = vec![];
    let mut complete = true;
    let mut cred_hit: Option<String> = None;
    let mut want = |v: Option<&Value>| match v {
        Some(Value::String(s)) if !s.trim().is_empty() && !s.contains('\0') => {
            let trimmed = s.trim();
            let Some(decoded) = permissions::decode_path_value(trimmed) else {
                complete = false;
                return;
            };
            if cred_hit.is_none() && permissions::is_credential_path_str(&decoded) {
                cred_hit = Some(decoded.clone());
            }
            if !paths.contains(&decoded) {
                if paths.len() < ACP_TOOL_PATHS_MAX {
                    paths.push(decoded);
                } else {
                    complete = false;
                }
            }
        }
        _ => complete = false,
    };

    if let Some(locations) = tc.get("locations") {
        if let Some(arr) = locations.as_array() {
            for loc in arr {
                want(loc.get("path"));
            }
        } else if !locations.is_null() {
            want(None);
        }
    }
    if let Some(content) = tc.get("content").and_then(Value::as_array) {
        for entry in content {
            if entry.get("type").and_then(Value::as_str) != Some("diff") {
                continue;
            }
            if let Some(p) = entry.get("path")
                && !p.is_null()
            {
                want(Some(p));
            }
            if let Some(changes) = entry.get("changes").and_then(Value::as_array) {
                for ch in changes {
                    for key in ["path", "oldPath"] {
                        if let Some(p) = ch.get(key)
                            && !p.is_null()
                        {
                            want(Some(p));
                        }
                    }
                }
            }
        }
    }
    if let Some(raw) = tc.get("rawInput").and_then(Value::as_object) {
        extract_raw_path_fields(raw, true, &mut want);
        for (k, v) in raw {
            if PATH_FIELDS.contains(&k.as_str()) {
                continue;
            }
            if let Some(nested) = v.as_object() {
                extract_raw_path_fields(nested, false, &mut want);
            } else if let Some(arr) = v.as_array() {
                for item in arr {
                    if let Some(nested) = item.as_object() {
                        extract_raw_path_fields(nested, false, &mut want);
                    }
                }
            }
        }
    }
    (paths, complete, cred_hit)
}

fn extract_raw_path_fields(obj: &serde_json::Map<String, Value>, deep: bool, want: &mut impl FnMut(Option<&Value>)) {
    for &key in PATH_FIELDS {
        let Some(val) = obj.get(key) else { continue };
        if val.is_null() {
            continue;
        }
        if key == "Url"
            && let Some(url) = val.as_str()
            && !url.trim().as_bytes().get(..5).is_some_and(|b| b.eq_ignore_ascii_case(b"file:"))
        {
            continue;
        }
        match val {
            Value::Array(arr) => {
                for item in arr {
                    if deep && let Some(nested) = item.as_object() {
                        extract_raw_path_fields(nested, false, want);
                    } else {
                        want(Some(item));
                    }
                }
            }
            Value::Object(nested) if deep => extract_raw_path_fields(nested, false, want),
            other => want(Some(other)),
        }
    }
}
