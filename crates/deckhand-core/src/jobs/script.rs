//! Script step execution, stream bounding, single-pass placeholder substitution, and first-script unchanged suppression.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use deckhand_holder_wire::launch::Role;
use deckhand_protocol::{
    caller::Placement,
    command::automation::{JobAccess, StepKind},
    id::{AgentId, JobId, RunId},
    text::Sha256,
};
use jiff::Timestamp;

use super::{
    Secrets, hash_of, hash_of_bytes,
    note::{Note, Step},
    state::{self, ScriptBaseline, StepRecord},
};
use crate::{
    launch::{Env, For, LaunchPlan, Speaker, Speaks, Spec},
    model::{Model, place::Place},
};

/// Default script timeout: 5 minutes.
pub const DEFAULT_SCRIPT_TIMEOUT: Duration = Duration::from_secs(300);
/// Hard cap per output stream (stdout and stderr checked independently): 8 MiB.
pub const STREAM_BYTES_MAX: u64 = 8 * 1024 * 1024;
/// Maximum redacted diff size for first-script change summaries: 4 KiB.
pub const DIFF_BYTES_MAX: usize = 4 * 1024;

/// Effective timeout for a script step.
pub fn timeout(note: &Note) -> Duration {
    note.script_seconds.filter(|s| *s > 0).map_or(DEFAULT_SCRIPT_TIMEOUT, |s| Duration::from_secs(u64::from(s)))
}

/// Stable key for a step's output file and script baseline.
pub fn step_key(index: usize, step: &Step) -> String {
    if step.name.is_empty() { format!("step-{}", index + 1) } else { step.name.to_ascii_lowercase() }
}

/// Path where a step writes its output (`<run_dir>/steps/<key>.out`).
pub fn step_output_file(model: &Model, job: &JobId, run: &RunId, index: usize, step: &Step) -> Place {
    state::steps_dir(model, job, run).inside(&format!("{}.out", step_key(index, step))).expect("valid step output file")
}

/// Builds a `LaunchPlan` for running a script step via `/bin/sh -c <script>`.
/// Never substitutes `{...}` placeholders inside shell text.
/// Full jobs receive a fresh job-agent Deckhand token (`Speaks`); read-only jobs get none.
pub fn launch_plan(model: &Model, run_id: &RunId, run: &state::Run, note: &Note, folder: Place, step: &Step, agent: Option<AgentId>) -> LaunchPlan {
    let job = &run.job;
    let prev_file = run.steps.last().and_then(|s| s.output_file.as_ref());
    let run_dir = state::run_dir(model, job, run_id);
    let steps_dir = state::steps_dir(model, job, run_id);
    let mut sets = BTreeMap::new();
    sets.insert("DECKHAND_JOB".into(), Some(job.to_string()));
    sets.insert("DECKHAND_RUN".into(), Some(run_id.to_string()));
    sets.insert("DECKHAND_RUN_DIR".into(), Some(run_dir.path().to_string_lossy().into_owned()));
    sets.insert("DECKHAND_STEPS_DIR".into(), Some(steps_dir.path().to_string_lossy().into_owned()));
    if let Some(due) = run.due {
        let iso = Timestamp::from_millisecond(due.ms()).map(|ts| ts.to_string()).unwrap_or_else(|_| due.ms().to_string());
        sets.insert("DECKHAND_SCHEDULED_AT".into(), Some(iso));
    }
    if let Some(prev) = prev_file {
        sets.insert("DECKHAND_PREV".into(), Some(prev.path().to_string_lossy().into_owned()));
    }
    if let Some(cli) = crate::launch::users_have(model, "DECKHAND_CLI") {
        sets.insert("DECKHAND_CLI".into(), Some(cli.to_owned()));
    }
    let env = Env { is_for: For::Nobody { path: None, passes: note.script_env.clone() }, sets };
    let speaks = (note.access == JobAccess::Full).then_some(agent).flatten().map(|agent| Speaks { speaker: Speaker::Agent(agent), tab: None, session: None });
    LaunchPlan { spec: Spec { program: Place::new("/bin/sh").expect("/bin/sh"), args: vec!["-c".into(), step.text.clone()], folder, env }, role: Role::Stdio, placement: Placement::Host, speaks }
}

/// Checks whether a stream has exceeded the 8 MiB per-stream limit (used both during streaming and after exit).
pub fn stream_exceeded(bytes: u64, overflowed: bool) -> bool {
    overflowed || bytes > STREAM_BYTES_MAX
}

/// Hides secrets FIRST (before cutting!) and then truncates to `max_bytes` on a UTF-8 char boundary.
pub fn redact_and_cut(secrets: &Secrets, raw: &str, max_bytes: usize) -> String {
    let clean = secrets.hide(raw);
    cut_utf8(&clean, max_bytes)
}

/// Truncates a string to at most `max_bytes` bytes on a UTF-8 character boundary.
pub fn cut_utf8(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// Substitutes `{...}` placeholders ONCE in a single left-to-right scan (never re-scanning substituted values).
/// Must NEVER be called on shell script text — only on Prompt / Follow-up / Handoff templates.
pub fn substitute_once(template: &str, vars: &BTreeMap<String, String>) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        if let Some(close) = after.find('}') {
            let token = &after[..close];
            let key = token.to_ascii_lowercase();
            if let Some(val) = vars.get(&key) {
                out.push_str(val);
                rest = &after[close + 1..];
                continue;
            }
        }
        out.push('{');
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Builds the placeholder map for a Prompt or Follow-up step from earlier step records.
/// Plain unnamed notes expose only `{script_output}`; named/multi-step notes also expose `{prev}`, `{out}`, and `{<step_name>}`.
pub fn prompt_vars(note: &Note, steps: &[StepRecord], out_file: &Place) -> BTreeMap<String, String> {
    let mut vars = BTreeMap::new();
    let path_str = |p: &Place| p.path().to_string_lossy().into_owned();
    if let Some(first_script) = steps.iter().find(|s| s.kind == StepKind::Script).and_then(|s| s.output_file.as_ref()) {
        vars.insert("script_output".into(), path_str(first_script));
    }
    if note.is_plain {
        return vars;
    }
    vars.insert("out".into(), path_str(out_file));
    if let Some(prev) = steps.last().and_then(|s| s.output_file.as_ref()) {
        vars.insert("prev".into(), path_str(prev));
    }
    for s in steps {
        if !s.name.is_empty()
            && let Some(file) = &s.output_file
        {
            vars.insert(s.name.to_ascii_lowercase(), path_str(file));
        }
    }
    vars
}

/// Outcome of evaluating first-script output before a Pi step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Suppression {
    /// Output is empty or `[]`: quiet even with `run_agent: always`.
    Quiet,
    /// Output matches previous delivered baseline (exact or reorder/repeat-only).
    Unchanged { explanation: Option<String> },
    /// Output has genuinely changed (or `run_agent: always` with non-empty output).
    Changed { baseline: ScriptBaseline, diff: Option<String> },
}

/// Evaluates whether a first script before Pi suppresses downstream work.
/// Caller must only invoke this when `step_index == 0` AND a later `Prompt` step exists.
pub fn evaluate_first_script(raw_stdout: &[u8], secrets: &Secrets, prev: Option<&ScriptBaseline>, runs_unchanged: bool) -> Suppression {
    let text = String::from_utf8_lossy(raw_stdout);
    let trimmed = text.trim();
    if trimmed.is_empty() || is_empty_json_array(trimmed) {
        return Suppression::Quiet;
    }
    let content_hash = hash_of_bytes(trimmed.as_bytes());
    let set_sig = canonical_set_signature(trimmed);
    let redacted_preview = redact_and_cut(secrets, trimmed, DIFF_BYTES_MAX);
    let baseline = ScriptBaseline { hash: content_hash, multiset_hash: Some(set_sig), text: redacted_preview.clone(), run: None };

    if let Some(old) = prev {
        if old.hash == content_hash {
            if runs_unchanged {
                return Suppression::Changed { baseline, diff: None };
            }
            return Suppression::Unchanged { explanation: None };
        }
        if old.multiset_hash == Some(set_sig) {
            if runs_unchanged {
                return Suppression::Changed { baseline, diff: Some("Script output only reordered or repeated items.".into()) };
            }
            return Suppression::Unchanged { explanation: Some("only order or duplicates changed".into()) };
        }
        let diff = compute_redacted_diff(&old.text, &redacted_preview, secrets);
        return Suppression::Changed { baseline, diff };
    }
    Suppression::Changed { baseline, diff: None }
}

/// Returns `true` when `trimmed` is a JSON array with zero elements (e.g. `[]`, `[ ]`, `[\n]`).
pub fn is_empty_json_array(trimmed: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(trimmed).is_ok_and(|v| v.as_array().is_some_and(Vec::is_empty))
}

/// Order- and duplicate-insensitive canonical hash of either JSON array elements or trimmed non-empty lines.
fn canonical_set_signature(trimmed: &str) -> Sha256 {
    if let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(trimmed) {
        let unique: BTreeSet<String> = items.iter().map(canonical_json).collect();
        let joined = unique.into_iter().collect::<Vec<_>>().join("\n");
        return hash_of(&joined);
    }
    let unique: BTreeSet<&str> = trimmed.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let joined = unique.into_iter().collect::<Vec<_>>().join("\n");
    hash_of(&joined)
}

/// Recursively sorts JSON object keys into canonical form.
pub fn canonical_json(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Object(map) => {
            let sorted: BTreeMap<&str, &serde_json::Value> = map.iter().map(|(k, v)| (k.as_str(), v)).collect();
            let parts: Vec<String> = sorted.into_iter().map(|(k, v)| format!("{}:{}", serde_json::to_string(k).unwrap_or_default(), canonical_json(v))).collect();
            format!("{{{}}}", parts.join(","))
        }
        serde_json::Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(canonical_json).collect();
            format!("[{}]", parts.join(","))
        }
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

/// Computes a concise line diff between previous and current redacted previews, hiding secrets before cutting to 4 KiB.
fn compute_redacted_diff(old: &str, new: &str, secrets: &Secrets) -> Option<String> {
    let old_set: BTreeSet<&str> = old.lines().collect();
    let new_set: BTreeSet<&str> = new.lines().collect();
    let mut lines = Vec::new();
    for line in old.lines() {
        if !new_set.contains(line) {
            lines.push(format!("- {line}"));
        }
    }
    for line in new.lines() {
        if !old_set.contains(line) {
            lines.push(format!("+ {line}"));
        }
    }
    if lines.is_empty() {
        return None;
    }
    let joined = lines.join("\n");
    Some(redact_and_cut(secrets, &joined, DIFF_BYTES_MAX))
}
