//! Pi model catalog: thinking-level parsing, local `settings.json` reading, `pi --list-models`
//! table parsing, and priority-preserving merge.
//!
//! Never reads `models.json`, `auth.json`, or credential fields, and never starts a real `pi` in
//! tests.

use std::collections::BTreeMap;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{json, limits};
use serde_json::Value;

use crate::{
    engine::io::files::{Files, Kind, Last, Over},
    model::{Model, place::Place},
};

use super::Pi;

/// Pi's recognized thinking levels (lowercase canonical forms).
pub const THINKING_LEVELS: [&str; 6] = ["off", "minimal", "low", "medium", "high", "xhigh"];
/// Maximum length of a `provider/model` identifier in bytes.
pub const MODEL_ID_MAX: usize = 256;
/// Internal parse cap so late-alphabet providers survive until merge.
pub const MODELS_PARSE_MAX: usize = 2000;
/// Cap for wire responses after prioritization.
pub const MODELS_WIRE_MAX: usize = 250;
/// Maximum size of `<pi_agent_dir>/settings.json` we are willing to read (4 MiB).
const SETTINGS_BYTES_MAX: usize = 4 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelEntry {
    /// Base `provider/model` without any `:thinking` suffix.
    pub id: String,
    pub thinking: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsModels {
    pub default_model: Option<String>,
    pub entries: Vec<ModelEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Catalog {
    pub local: SettingsModels,
    pub cli: Vec<ModelEntry>,
    pub fetched_at: Option<Moment>,
}

/// Whether `s` (case-insensitive) is one of Pi's thinking levels.
pub fn is_valid_thinking(s: &str) -> bool {
    let low = s.to_ascii_lowercase();
    THINKING_LEVELS.contains(&low.as_str())
}

/// Whether `m` is a syntactically valid `provider/model` identifier.
pub fn is_valid_model_id(m: &str) -> bool {
    if m.len() > MODEL_ID_MAX || m.contains("://") {
        return false;
    }
    let Some(slash) = m.find('/') else {
        return false;
    };
    if slash == 0 || slash == m.len() - 1 {
        return false;
    }
    !m.bytes().any(|b| b <= b' ' || b == 0x7f)
}

/// Splits `"provider/id[:thinking]"` into its base `"provider/id"` and normalized thinking level.
///
/// Only splits on `:` **after** `/` and only when the trailing suffix is a known thinking level,
/// so provider names with colons (`custom:provider/model`) and model tags (`ollama/llama3:8b`)
/// stay intact.
pub fn split_model(full: &str) -> (String, Option<String>) {
    let s = full.trim();
    if s.is_empty() {
        return (String::new(), None);
    }
    let Some(slash) = s.find('/') else {
        return (s.to_owned(), None);
    };
    let after = &s[slash + 1..];
    let Some(colon) = after.rfind(':') else {
        return (s.to_owned(), None);
    };
    let suffix = &after[colon + 1..];
    if !is_valid_thinking(suffix) {
        return (s.to_owned(), None);
    }
    (s[..slash + 1 + colon].to_owned(), Some(suffix.to_ascii_lowercase()))
}

/// Composes `"provider/id"` and an optional thinking level into `"provider/id[:thinking]"`.
/// Never produces `":thinking"` without a non-empty base model.
pub fn join_model(base: &str, thinking: Option<&str>) -> String {
    let b = base.trim();
    if b.is_empty() {
        return String::new();
    }
    let Some(t) = thinking.map(str::trim).filter(|t| !t.is_empty()) else {
        return b.to_owned();
    };
    format!("{b}:{t}")
}

fn is_yes_no(s: &str) -> bool {
    s.eq_ignore_ascii_case("yes") || s.eq_ignore_ascii_case("no")
}

/// Parses the tabular output of `pi --list-models`.
///
/// Only parses rows after the header line (`provider model ... thinking images`), requires `>= 6`
/// whitespace-separated columns with `yes`/`no` in columns 4 and 5, deduplicates by base
/// `provider/model`, and preserves `thinking = true` if any row reports it.
pub fn parse_list_models(text: &str) -> Vec<ModelEntry> {
    let mut out: Vec<ModelEntry> = Vec::new();
    let mut index: BTreeMap<String, usize> = BTreeMap::new();
    let mut saw_header = false;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 6 {
            continue;
        }
        let (prov, model) = (fields[0], fields[1]);
        if !saw_header {
            if prov.eq_ignore_ascii_case("provider") && model.eq_ignore_ascii_case("model") && fields[4].eq_ignore_ascii_case("thinking") && fields[5].eq_ignore_ascii_case("images") {
                saw_header = true;
            }
            continue;
        }
        if prov.starts_with('-') || prov.starts_with('=') {
            continue;
        }
        if !is_yes_no(fields[4]) || !is_yes_no(fields[5]) {
            continue;
        }
        let full = format!("{prov}/{model}");
        if !is_valid_model_id(&full) {
            continue;
        }
        let (base, _) = split_model(&full);
        if !is_valid_model_id(&base) {
            continue;
        }
        let thinking = fields[4].eq_ignore_ascii_case("yes");
        if let Some(&idx) = index.get(&base) {
            if thinking {
                out[idx].thinking = true;
            }
            continue;
        }
        if out.len() >= MODELS_PARSE_MAX {
            break;
        }
        index.insert(base.clone(), out.len());
        out.push(ModelEntry { id: base, thinking });
    }
    out
}

/// Merges priority models (settings `enabledModels`, defaults, active sessions) with extra models
/// (such as `pi --list-models`).
///
/// Keeps priority models first in their original order, deduplicates by base `provider/model`,
/// upgrades `thinking = true` when any source reports it, and sorts remaining extra models
/// alphabetically by `id`.
pub fn merge_models(priority: &[ModelEntry], extra: &[ModelEntry]) -> Vec<ModelEntry> {
    let mut out: Vec<ModelEntry> = Vec::new();
    let mut index: BTreeMap<String, usize> = BTreeMap::new();

    for entry in priority {
        let (base, _) = split_model(&entry.id);
        if !is_valid_model_id(&base) {
            continue;
        }
        if let Some(&idx) = index.get(&base) {
            if entry.thinking {
                out[idx].thinking = true;
            }
            continue;
        }
        if out.len() >= MODELS_PARSE_MAX {
            break;
        }
        index.insert(base.clone(), out.len());
        out.push(ModelEntry { id: base, thinking: entry.thinking });
    }

    let mut rest: BTreeMap<String, bool> = BTreeMap::new();
    for entry in extra {
        let (base, _) = split_model(&entry.id);
        if !is_valid_model_id(&base) {
            continue;
        }
        if let Some(&idx) = index.get(&base) {
            if entry.thinking {
                out[idx].thinking = true;
            }
            continue;
        }
        rest.entry(base).and_modify(|th| *th |= entry.thinking).or_insert(entry.thinking);
    }

    for (id, thinking) in rest {
        if out.len() >= MODELS_PARSE_MAX {
            break;
        }
        out.push(ModelEntry { id, thinking });
    }
    out
}

/// Parses `<pi_agent_dir>/settings.json` (allowing JSON5 comments and trailing commas).
///
/// Reads ONLY `defaultProvider`, `defaultModel`, and `enabledModels`. Skips glob patterns
/// containing `*`, `?`, or `[`. Ignores all other fields (such as API keys or credentials).
pub fn parse_settings_models(bytes: &[u8]) -> Option<SettingsModels> {
    let text = std::str::from_utf8(bytes).ok()?;
    let stripped = strip_json5_comments_and_trailing_commas(text);
    let value: Value = json::read(stripped.as_bytes(), limits::JSON).ok()?;
    let root = value.as_object()?;

    let mut result = SettingsModels::default();

    let default_provider = root.get("defaultProvider").and_then(Value::as_str).unwrap_or("");
    let default_model = root.get("defaultModel").and_then(Value::as_str).unwrap_or("");
    if !default_provider.is_empty() && !default_model.is_empty() {
        let joined = format!("{default_provider}/{default_model}");
        let (base, th) = split_model(&joined);
        if is_valid_model_id(&base) && !has_glob(&base) {
            let thinking = th.as_deref().is_some_and(|t| t != "off");
            result.default_model = Some(base.clone());
            result.entries.push(ModelEntry { id: base, thinking });
        }
    }

    if let Some(enabled) = root.get("enabledModels").and_then(Value::as_array) {
        for item in enabled {
            let Some(raw) = item.as_str() else {
                continue;
            };
            if has_glob(raw) {
                continue;
            }
            let (base, th) = split_model(raw);
            if is_valid_model_id(&base) {
                let thinking = th.as_deref().is_some_and(|t| t != "off");
                result.entries.push(ModelEntry { id: base, thinking });
            }
        }
    }

    Some(result)
}

/// Reads `<home>/settings.json` directly from `files` (never `models.json`, never `auth.json`,
/// never follows a symlink for `settings.json`).
pub fn read_settings_models(files: &mut dyn Files, home: &Place) -> Option<SettingsModels> {
    let path = home.inside("settings.json")?;
    let found = files.at(&path, Last::Itself).ok()?;
    let info = found.is?;
    if info.kind != Kind::File || info.size > SETTINGS_BYTES_MAX as u64 {
        return None;
    }
    let read = files.read(&path, SETTINGS_BYTES_MAX, Over::Refuse).ok()?;
    parse_settings_models(&read.bytes)
}

fn has_glob(s: &str) -> bool {
    s.contains(['*', '?', '['])
}

/// Strips `//` line comments, `/* ... */` block comments, and trailing commas before `}` or `]`
/// outside JSON string literals so JSON5-style `settings.json` files parse cleanly with `serde_json`.
fn strip_json5_comments_and_trailing_commas(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut no_comments = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let mut in_string = false;
    let mut escaped = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            no_comments.push(b);
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_string = true;
            no_comments.push(b);
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        no_comments.push(b);
        i += 1;
    }

    // Second pass: remove trailing commas before `}` or `]` outside strings.
    let mut out = Vec::with_capacity(no_comments.len());
    let mut j = 0;
    in_string = false;
    escaped = false;
    while j < no_comments.len() {
        let b = no_comments[j];
        if in_string {
            out.push(b);
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            j += 1;
            continue;
        }
        if b == b'"' {
            in_string = true;
            out.push(b);
            j += 1;
            continue;
        }
        if b == b',' {
            let mut look = j + 1;
            while look < no_comments.len() && no_comments[look].is_ascii_whitespace() {
                look += 1;
            }
            if look < no_comments.len() && matches!(no_comments[look], b'}' | b']') {
                j += 1;
                continue;
            }
        }
        out.push(b);
        j += 1;
    }

    String::from_utf8(out).unwrap_or_default()
}

pub(super) fn check(model: &Model) {
    if let Some(catalog) = model[Pi].models.get(&()) {
        assert!(catalog.cli.len() <= MODELS_PARSE_MAX, "pi cli model catalog exceeds cap");
        assert!(catalog.local.entries.len() <= MODELS_PARSE_MAX, "pi local model catalog exceeds cap");
    }
}
