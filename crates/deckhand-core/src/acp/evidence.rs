//! Durable accumulated tool-call evidence (kind, command, raw input digest, diff digest, and all paths named so far)
//! across updates and restarts.

use std::collections::BTreeMap;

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
const DIFF_DIGESTS_MAX: usize = 64;

/// Fingerprint of the action shown to the user for an approval; if any part changes (including rawInput or diff content),
/// the approval must be asked anew.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionFingerprint {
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

/// Accumulated evidence for one tool call in one ACP session. Persisted in `Kept` so core restarts never lose it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolEvidence {
    pub session_id: String,
    pub tool_call_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_cwd: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub raw_input: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    /// False if any path entry was unreadable/malformed or exceeded `ACP_TOOL_PATHS_MAX`.
    pub paths_complete: bool,
    #[serde(default)]
    pub has_diff: bool,
    /// Canonical SHA-256 digests of diff content entries seen so far (bounded).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diff_digests: Vec<String>,
    /// True if ANY path seen on this call (even beyond `ACP_TOOL_PATHS_MAX`) matched a credential path.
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
            title: None,
            kind: None,
            command: None,
            command_cwd: None,
            raw_input: BTreeMap::new(),
            paths: vec![],
            paths_complete: true,
            has_diff: false,
            diff_digests: vec![],
            saw_credential_path: false,
            credential_path_detail: None,
            seq,
        }
    }

    /// Applies an ACP `tool_call`, `tool_call_update`, or `session/request_permission`'s `toolCall` object.
    ///
    /// - Paths are ALWAYS **added** to `self.paths`, never substituted.
    /// - `kind` NEVER downgrades an accumulated executable/mutating/mode-switch kind to a lower-risk kind (e.g. `read`).
    /// - `rawInput` and diff contents are tracked in `ActionFingerprint` so mutating edit contents invalidates approvals.
    /// - Returns `true` if the effective `ActionFingerprint` changed.
    pub fn merge_tool_call(&mut self, tc: &Value, seq: u64) -> bool {
        let before = self.fingerprint();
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
        if let Some(raw) = obj.get("rawInput").and_then(Value::as_object) {
            for (k, v) in raw {
                if !v.is_null() {
                    self.raw_input.insert(k.clone(), v.clone());
                }
            }
            if let Some(cmd) = extract_first_str(raw, COMMAND_FIELDS) {
                self.command = Some(cmd.to_owned());
            }
            if let Some(cwd) = extract_first_str(raw, CWD_FIELDS) {
                self.command_cwd = Some(cwd.to_owned());
            }
        }
        if let Some(content) = obj.get("content").and_then(Value::as_array) {
            for entry in content {
                if entry.get("type").and_then(Value::as_str) == Some("diff") {
                    self.has_diff = true;
                    let digest = canonical_value_sha256(entry);
                    if !self.diff_digests.contains(&digest) {
                        if self.diff_digests.len() < DIFF_DIGESTS_MAX {
                            self.diff_digests.push(digest);
                        } else if let Some(last) = self.diff_digests.last_mut() {
                            let mut h = Sha256::new();
                            h.update(last.as_bytes());
                            h.update(b":");
                            h.update(digest.as_bytes());
                            *last = hex_lower(&h.finalize());
                        }
                    }
                }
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
        self.fingerprint() != before
    }

    /// Whether this call carries concrete action shape (kind, command, rawInput, paths, or diff).
    /// An `interaction_` id carrying any of these is STILL judged as an action, not a harmless question.
    pub fn is_action_shaped(&self) -> bool {
        self.kind.is_some() || self.command.is_some() || !self.raw_input.is_empty() || !self.paths.is_empty() || self.has_diff || !self.paths_complete || self.saw_credential_path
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
        let raw_input_digest = (!self.raw_input.is_empty()).then(|| canonical_map_sha256(&self.raw_input));
        let diff_digest = if !self.diff_digests.is_empty() {
            let mut h = Sha256::new();
            for d in &self.diff_digests {
                h.update(d.as_bytes());
                h.update(b"\n");
            }
            Some(hex_lower(&h.finalize()))
        } else {
            None
        };
        ActionFingerprint {
            kind: self.effective_kind().map(str::to_owned),
            title: self.title.clone(),
            command: self.command.clone(),
            command_cwd: self.command_cwd.clone(),
            paths: self.paths.clone(),
            paths_complete: self.paths_complete,
            has_diff: self.has_diff,
            raw_input_digest,
            diff_digest,
        }
    }

    /// Collects all string values inside `raw_input` (bounded) for fallback scanning when `command` is absent.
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
        for val in self.raw_input.values() {
            walk(val, 0, &mut out);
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

fn canonical_map_sha256(map: &BTreeMap<String, Value>) -> String {
    let mut h = Sha256::new();
    h.update(b"{");
    for (k, v) in map {
        h.update((k.len() as u64).to_le_bytes());
        h.update(k.as_bytes());
        h.update(b":");
        hash_canonical(&mut h, v);
        h.update(b",");
    }
    h.update(b"}");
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
/// Checks EVERY path against credential rules even past `ACP_TOOL_PATHS_MAX` so no credential path can hide past index 256.
pub(super) fn extract_paths(tc: &Value) -> (Vec<String>, bool, Option<String>) {
    let mut paths = vec![];
    let mut complete = true;
    let mut cred_hit: Option<String> = None;
    let mut want = |v: Option<&Value>| match v {
        Some(Value::String(s)) if !s.trim().is_empty() && !s.contains('\0') => {
            let trimmed = s.trim();
            let decoded = match permissions::decode_path_value(trimmed) {
                Some(d) => d,
                None => {
                    complete = false;
                    return;
                }
            };
            if cred_hit.is_none() && (permissions::is_credential_path(trimmed) || permissions::is_credential_path(&decoded)) {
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
            && !url.trim().to_ascii_lowercase().starts_with("file://")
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
