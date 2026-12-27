//! Pi model catalog: thinking-level parsing, JSON5 `settings.json` reading, `pi --list-models`
//! table parsing, production catalog refresh, and priority-preserving merge.
//!
//! Never reads `models.json`, `auth.json`, or credential fields, and never starts a real `pi` in
//! tests.

use std::{collections::BTreeMap, time::Duration};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{command::desk::Done, error::Refusal, json, limits, text::HarnessId};
use serde_json::Value;

use crate::{
    engine::{
        Cx, Outcome, Step, Unasked,
        io::{
            Effect, Outside, Pool, Work,
            files::{Files, Kind, Last, Over},
        },
        on,
    },
    harness,
    launch::{self, Env, For, Look, Spec},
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
/// Cache lifetime for `pi --list-models` results.
const CLI_MODELS_TTL: Duration = Duration::from_secs(5 * 60);
/// Upper bound on waiting for `pi --list-models`.
const LIST_MODELS_WAIT: Duration = Duration::from_secs(10);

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
    pub refreshing: bool,
}

/// Returns the merged Pi model catalog (local settings priority models first, then sorted CLI extras),
/// capped at `MODELS_WIRE_MAX`.
pub fn catalog(model: &Model) -> Vec<ModelEntry> {
    let Some(cat) = model[Pi].models.get(&()) else {
        return vec![];
    };
    let mut merged = merge_models(&cat.local.entries, &cat.cli);
    merged.truncate(MODELS_WIRE_MAX);
    merged
}

/// Updates the local (`settings.json`) portion of Pi's cached model catalog.
pub(super) fn set_local_models(cx: &mut Cx<'_>, local: SettingsModels) {
    let mut cat = cx.model[Pi].models.get(&()).cloned().unwrap_or_default();
    cat.local = local;
    cx.model[Pi].models.insert((), cat);
}

/// Next moment to refresh `pi --list-models` when Pi is installed and no refresh is in flight.
pub(super) fn next(model: &Model, now: crate::engine::Now) -> Option<Moment> {
    let pi_id: HarnessId = "pi".parse().expect("valid harness id");
    harness::installed(model, &pi_id).and_then(|i| i.program)?;
    model.engine.home()?;
    match model[Pi].models.get(&()) {
        Some(cat) if cat.refreshing => None,
        Some(cat) => Some(cat.fetched_at.map_or(now.mono, |at| at.after(CLI_MODELS_TTL))),
        None => Some(now.mono),
    }
}

/// Refreshes the CLI (`pi --list-models`) portion of Pi's model catalog when Pi is installed
/// and the cached list is absent or stale.
pub(super) fn maybe_refresh_cli_models(cx: &mut Cx<'_>) {
    if cx.waiting::<ModelsListed>().next().is_some() {
        return;
    }
    let now = cx.now().mono;
    if cx.model[Pi].models.get(&()).and_then(|c| c.fetched_at).is_some_and(|at| now.since(at) < CLI_MODELS_TTL) {
        return;
    }
    let pi_id: HarnessId = "pi".parse().expect("valid harness id");
    let Some(program) = harness::installed(cx.model, &pi_id).and_then(|i| i.program).cloned() else {
        return;
    };
    let Some(folder) = cx.model.engine.home().cloned() else {
        return;
    };
    let spec = Spec { program: program.at, args: vec!["--list-models".into()], folder, env: Env { is_for: For::User, sets: BTreeMap::new() } };
    let mut cat = cx.model[Pi].models.get(&()).cloned().unwrap_or_default();
    let Ok(look) = launch::look(cx, spec) else {
        cat.fetched_at = Some(now);
        cx.model[Pi].models.insert((), cat);
        return;
    };
    if cx.begin(on::work(ListModels(look)), ModelsListed).is_ok() {
        cat.refreshing = true;
    } else {
        cat.fetched_at = Some(now);
    }
    cx.model[Pi].models.insert((), cat);
}

#[derive(Debug, PartialEq)]
struct ListModels(Look);
impl Work for ListModels {
    type Made = Vec<ModelEntry>;
    const POOL: Pool = Pool::Programs;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = LIST_MODELS_WAIT;
    fn work(self, outside: &mut dyn Outside) -> Result<Vec<ModelEntry>, Refusal> {
        let looked = outside.look(&self.0)?;
        let text = String::from_utf8_lossy(&looked.out);
        Ok(parse_list_models(&text))
    }
}

#[derive(Debug, Clone, PartialEq)]
struct ModelsListed;
impl Step for ModelsListed {
    type Came = Vec<ModelEntry>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Vec<ModelEntry>, Refusal>) -> Outcome<Done> {
        let mut cat = cx.model[Pi].models.get(&()).cloned().unwrap_or_default();
        if let Ok(cli) = came {
            cat.cli = cli;
        }
        cat.refreshing = false;
        cat.fetched_at = Some(cx.now().mono);
        cx.model[Pi].models.insert((), cat);
        Ok(Done {}.into())
    }
}
impl Unasked for ModelsListed {
    fn still(&self, _cx: &Cx<'_>) -> bool {
        true
    }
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

/// Parses `<pi_agent_dir>/settings.json` (supporting JSON5: comments, trailing commas, unquoted
/// keys, and single-quoted strings).
///
/// Reads ONLY `defaultProvider`, `defaultModel`, and `enabledModels`. Skips glob patterns
/// containing `*`, `?`, or `[`. Ignores all other fields (such as API keys or credentials).
pub fn parse_settings_models(bytes: &[u8]) -> Option<SettingsModels> {
    let text = std::str::from_utf8(bytes).ok()?;
    let normalized = json5_to_json(text)?;
    let value: Value = json::read(normalized.as_bytes(), limits::JSON).ok()?;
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
    // Only confirmed absence clears the local list. A read or parse error keeps the last good one.
    let Some(info) = found.is else { return Some(SettingsModels::default()) };
    if info.kind != Kind::File || info.size > SETTINGS_BYTES_MAX as u64 {
        return None;
    }
    let read = files.read(&path, SETTINGS_BYTES_MAX, Over::Refuse).ok()?;
    parse_settings_models(&read.bytes)
}

fn has_glob(s: &str) -> bool {
    s.contains(['*', '?', '['])
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$'
}

fn is_ident_cont(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

fn skip_ws_and_comments(bytes: &[u8], mut i: usize) -> usize {
    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        break;
    }
    i
}

/// Converts JSON5 (comments, trailing commas, unquoted object keys, single-quoted strings,
/// leading `+` / `.` on numbers) into strict JSON for `deckhand_protocol::json::read`.
fn json5_to_json(input: &str) -> Option<String> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Container {
        Object { expect_key: bool },
        Array,
    }

    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len() + 32);
    let mut stack: Vec<Container> = Vec::new();
    let mut i = 0;

    while i < bytes.len() {
        i = skip_ws_and_comments(bytes, i);
        if i >= bytes.len() {
            break;
        }
        let b = bytes[i];

        // String literal: double-quoted or JSON5 single-quoted.
        if b == b'"' || b == b'\'' {
            let quote = b;
            i += 1;
            out.push(b'"');
            let mut closed = false;
            while i < bytes.len() {
                let c = bytes[i];
                if c == b'\\' {
                    i += 1;
                    if i >= bytes.len() {
                        return None;
                    }
                    let esc = bytes[i];
                    // JSON5 line continuation: \<LF> or \<CR><LF>
                    if esc == b'\n' {
                        i += 1;
                        continue;
                    }
                    if esc == b'\r' {
                        i += 1;
                        if i < bytes.len() && bytes[i] == b'\n' {
                            i += 1;
                        }
                        continue;
                    }
                    match esc {
                        b'\'' => {
                            out.push(b'\'');
                            i += 1;
                        }
                        b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => {
                            out.push(b'\\');
                            out.push(esc);
                            i += 1;
                        }
                        b'u' => {
                            out.push(b'\\');
                            out.push(b'u');
                            i += 1;
                        }
                        b'x' if i + 2 < bytes.len() => {
                            out.extend_from_slice(b"\\u00");
                            out.push(bytes[i + 1]);
                            out.push(bytes[i + 2]);
                            i += 3;
                        }
                        other => {
                            out.push(other);
                            i += 1;
                        }
                    }
                    continue;
                }
                if c == quote {
                    out.push(b'"');
                    i += 1;
                    closed = true;
                    break;
                }
                if c == b'"' && quote == b'\'' {
                    out.extend_from_slice(b"\\\"");
                } else {
                    out.push(c);
                }
                i += 1;
            }
            if !closed {
                return None;
            }
            if let Some(Container::Object { expect_key }) = stack.last_mut() {
                *expect_key = false;
            }
            continue;
        }

        // Unquoted object key (identifier immediately after `{` or `,` in an object).
        if matches!(stack.last(), Some(Container::Object { expect_key: true })) && is_ident_start(b) {
            let start = i;
            i += 1;
            while i < bytes.len() && is_ident_cont(bytes[i]) {
                i += 1;
            }
            let after = skip_ws_and_comments(bytes, i);
            if after < bytes.len() && bytes[after] == b':' {
                out.push(b'"');
                out.extend_from_slice(&bytes[start..i]);
                out.push(b'"');
                if let Some(Container::Object { expect_key }) = stack.last_mut() {
                    *expect_key = false;
                }
                continue;
            }
            // Not followed by `:`, emit literally so serde_json rejects invalid syntax.
            out.extend_from_slice(&bytes[start..i]);
            continue;
        }

        // Model settings only use strings. Validate a hex number, then discard its magnitude
        // without imposing a machine integer limit on unrelated settings.
        let number = i + usize::from(matches!(b, b'+' | b'-'));
        if matches!(bytes.get(number..number + 2), Some(b"0x" | b"0X")) {
            if !matches!(out.last(), Some(b':' | b'[' | b',')) {
                return None;
            }
            let digits = number + 2;
            i = digits;
            while bytes.get(i).is_some_and(u8::is_ascii_hexdigit) {
                i += 1;
            }
            if i == digits || !matches!(bytes.get(skip_ws_and_comments(bytes, i)), Some(b',' | b']' | b'}')) {
                return None;
            }
            out.push(b'0');
            continue;
        }

        match b {
            b'{' => {
                stack.push(Container::Object { expect_key: true });
                out.push(b);
                i += 1;
            }
            b'[' => {
                stack.push(Container::Array);
                out.push(b);
                i += 1;
            }
            b'}' | b']' => {
                stack.pop();
                out.push(b);
                i += 1;
            }
            b',' => {
                let next = skip_ws_and_comments(bytes, i + 1);
                if next < bytes.len() && matches!(bytes[next], b'}' | b']') {
                    // Drop trailing comma.
                    i += 1;
                    continue;
                }
                if let Some(Container::Object { expect_key }) = stack.last_mut() {
                    *expect_key = true;
                }
                out.push(b);
                i += 1;
            }
            b'+' => {
                // JSON5 allows leading `+` on numbers; drop it before digits/dot.
                if i + 1 < bytes.len() && (bytes[i + 1].is_ascii_digit() || bytes[i + 1] == b'.') {
                    i += 1;
                } else {
                    out.push(b);
                    i += 1;
                }
            }
            b'.' if i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() && !out.last().is_some_and(u8::is_ascii_digit) => {
                // JSON5 leading decimal point `.5` -> `0.5`
                out.extend_from_slice(b"0.");
                i += 1;
            }
            _ => {
                out.push(b);
                i += 1;
                // JSON5 trailing decimal point `5.` -> `5.0`
                if b == b'.' && (i >= bytes.len() || !bytes[i].is_ascii_digit()) {
                    out.push(b'0');
                }
            }
        }
    }

    String::from_utf8(out).ok()
}

pub(super) fn check(model: &Model) {
    if let Some(catalog) = model[Pi].models.get(&()) {
        assert!(catalog.cli.len() <= MODELS_PARSE_MAX, "pi cli model catalog exceeds cap");
        assert!(catalog.local.entries.len() <= MODELS_PARSE_MAX, "pi local model catalog exceeds cap");
    }
}
