//! Pi agent step execution (`Prompt` and `FollowUp`): launch plans, JSONL stream parsing, money/turns/time limits, and safety watchdogs.

use std::{collections::BTreeMap, time::Duration};

use deckhand_holder_wire::launch::Role;
use deckhand_protocol::{
    caller::Placement,
    command::automation::{JobAccess, RunStatus, StepKind},
    id::{JobId, RunId},
};
use serde_json::Value;

use super::{
    Secrets,
    note::{Note, Step},
    script,
    state::{self, LIVE_OUTPUT_BYTES_MAX, Limits, NEEDS_YOU_MAX, Rules, Run, StepRecord},
};
use crate::{
    launch::{Env, For, LaunchPlan, Speaker, Speaks, Spec},
    model::{Model, place::Place},
};

/// Effective per-run USD limit: positive note `max_cost` overrides global default (not `min`).
pub fn effective_run_usd(note: &Note, limits: &Limits) -> f64 {
    match note.run_usd {
        Some(v) if v > 0. && v.is_finite() => v,
        _ => limits.run_usd,
    }
}

/// Effective cumulative Pi timeout in seconds: positive note `timeout` overrides global default (not `min`).
pub fn effective_run_seconds(note: &Note, limits: &Limits) -> u32 {
    match note.run_seconds {
        Some(v) if v > 0 => v,
        _ => limits.run_seconds,
    }
}

/// Effective per-run turn limit: positive note `max_turns` overrides global default (not `min`).
pub fn effective_run_turns(note: &Note, limits: &Limits) -> u32 {
    match note.run_turns {
        Some(v) if v > 0 => v,
        _ => limits.run_turns,
    }
}

/// Effective remaining Pi timeout duration given cumulative `pi_ms` already spent in earlier Pi steps.
pub fn remaining_pi_timeout(note: &Note, limits: &Limits, pi_ms: u64) -> Option<Duration> {
    let limit_secs = effective_run_seconds(note, limits);
    if limit_secs == 0 {
        return None;
    }
    let limit_ms = u64::from(limit_secs) * 1000;
    Some(Duration::from_millis(limit_ms.saturating_sub(pi_ms)))
}

/// Effective stall duration (minimum 1 second, default 600 seconds).
pub fn stall_timeout(limits: &Limits) -> Duration {
    Duration::from_secs(u64::from(limits.silent_seconds.max(1)))
}

/// Effective identical tool-call loop threshold (minimum 2, default 5).
pub fn loop_limit(limits: &Limits) -> u32 {
    limits.same_call.max(2)
}

/// Path where a `Prompt` step stores its Pi conversation file.
pub fn conversation_file(model: &Model, job: &JobId, run: &RunId, index: usize, step: &Step) -> Place {
    state::steps_dir(model, job, run).inside(&format!("{}.session.jsonl", script::step_key(index, step))).expect("valid session file")
}

/// Finds the saved conversation file from the most recent preceding `Prompt` step (required for `FollowUp`).
pub fn preceding_prompt_conversation(steps: &[StepRecord]) -> Option<Place> {
    steps.iter().rev().find(|s| s.kind == StepKind::Prompt).and_then(|s| s.conversation.clone())
}

/// Builds a `LaunchPlan` for a `Prompt` or `FollowUp` step.
pub fn launch_plan(model: &Model, rules: &Rules, run_id: &RunId, run: &Run, note: &Note, folder: Place, step: &Step) -> Result<(LaunchPlan, Place, Place), &'static str> {
    let (job, step_index, prev_steps, agent) = (&run.job, run.step, run.steps.as_slice(), run.agent);
    let out_file = script::step_output_file(model, job, run_id, step_index, step);
    let session_file = match step.kind {
        StepKind::Prompt => conversation_file(model, job, run_id, step_index, step),
        StepKind::FollowUp => preceding_prompt_conversation(prev_steps).ok_or("Follow-up step requires a preceding Prompt step's saved conversation")?,
        _ => return Err("not a Pi step"),
    };
    let vars = script::prompt_vars(note, prev_steps, &out_file);
    let prompt_text = script::substitute_once(&step.text, &vars);

    let (program, mut args) = match &rules.pi {
        Some(pi) => (pi.clone(), Vec::new()),
        None => (Place::new("/usr/bin/env").expect("/usr/bin/env"), vec!["pi".into()]),
    };
    args.extend(["--mode".into(), "json".into(), "--print".into(), "--session".into(), session_file.path().to_string_lossy().into_owned()]);
    if step.kind == StepKind::FollowUp {
        args.push("--continue".into());
    }
    if !note.model.is_empty() {
        args.extend(["--model".into(), note.model.clone()]);
    }
    if note.access == JobAccess::Read {
        args.extend(["--tools".into(), "read,grep,find,ls".into(), "--exclude-tools".into(), "mcp__*".into(), "--no-mcp".into()]);
    }
    if note.steps.get(step_index + 1).is_some_and(|next| next.kind == StepKind::Handoff) {
        args.extend([
            "--append-system-prompt".into(),
            r#"Write {"items":[{"key":"...","folder":"...","data":"..."}]} to $DECKHAND_RUN_DIR/handoff.json for the handoff, or {"items":[]} when there is nothing to do."#.into(),
        ]);
    }
    args.push("--".into());
    args.push(if prompt_text.starts_with('@') { format!("\n{prompt_text}") } else { prompt_text });

    let run_dir = state::run_dir(model, job, run_id);
    let steps_dir = state::steps_dir(model, job, run_id);
    let mut sets = BTreeMap::new();
    if note.access == JobAccess::Read {
        sets.insert("PI_KIT_READONLY".into(), Some("1".into()));
    }
    sets.insert("DECKHAND_JOB".into(), Some(job.to_string()));
    sets.insert("DECKHAND_RUN".into(), Some(run_id.to_string()));
    sets.insert("DECKHAND_RUN_DIR".into(), Some(run_dir.path().to_string_lossy().into_owned()));
    sets.insert("DECKHAND_STEPS_DIR".into(), Some(steps_dir.path().to_string_lossy().into_owned()));
    sets.insert("DECKHAND_OUT".into(), Some(out_file.path().to_string_lossy().into_owned()));

    let env = Env { is_for: For::Nobody { path: None, passes: Vec::new() }, sets };
    let speaks = (note.access == JobAccess::Full).then_some(agent).flatten().map(|agent| Speaks { speaker: Speaker::Agent(agent), tab: None, session: None });

    let plan = LaunchPlan { spec: Spec { program, args, folder, env }, role: Role::Stdio, placement: Placement::Host, speaks };
    Ok((plan, out_file, session_file))
}

/// Events extracted from a single Pi JSONL stdout line.
#[derive(Debug, Clone, PartialEq)]
pub enum PiEvent {
    ToolStart { canonical_key: String, tool: String },
    ToolEnd,
    TurnEnd,
    AssistantMessage { cost_usd: Option<f64>, cost_unknown: bool, tokens: u64, text: Option<String> },
    Other,
}

/// Parses one JSONL line emitted by Pi `--mode json`.
pub fn parse_pi_line(line: &str) -> Option<PiEvent> {
    let trimmed = line.trim();
    if trimmed.is_empty() || !trimmed.starts_with('{') {
        return None;
    }
    let val: Value = serde_json::from_str(trimmed).ok()?;
    let kind = val.get("type").and_then(Value::as_str)?;
    match kind {
        "tool_execution_start" => {
            let tool = val.get("toolName").or_else(|| val.get("tool")).and_then(Value::as_str).unwrap_or("unknown");
            let args = val.get("args").or_else(|| val.get("arguments")).unwrap_or(&Value::Null);
            let canonical_key = format!("{tool}:{}", script::canonical_json(args));
            Some(PiEvent::ToolStart { canonical_key, tool: tool.to_owned() })
        }
        "tool_execution_end" => Some(PiEvent::ToolEnd),
        "turn_end" => Some(PiEvent::TurnEnd),
        "message_end" => {
            let msg = val.get("message").unwrap_or(&val);
            let role = msg.get("role").and_then(Value::as_str).unwrap_or("");
            if role != "assistant" {
                return Some(PiEvent::Other);
            }
            let (cost_usd, cost_unknown) = extract_cost(msg, &val);
            let tokens = extract_tokens(msg, &val);
            let text = extract_text(msg);
            Some(PiEvent::AssistantMessage { cost_usd, cost_unknown, tokens, text })
        }
        _ => Some(PiEvent::Other),
    }
}

fn extract_cost(msg: &Value, root: &Value) -> (Option<f64>, bool) {
    let usage = msg.get("usage").or_else(|| root.get("usage"));
    if let Some(usage) = usage
        && let Some(cost_val) = usage.get("cost")
    {
        if let Some(total) = cost_val.get("total") {
            if total.is_null() {
                return (None, true);
            }
            if let Some(n) = total.as_f64().filter(|n| n.is_finite() && *n >= 0.) {
                return (Some(n), false);
            }
        } else if let Some(n) = cost_val.as_f64().filter(|n| n.is_finite() && *n >= 0.) {
            return (Some(n), false);
        } else if cost_val.is_null() {
            return (None, true);
        }
    }
    if let Some(c) = msg.get("cost_usd").or_else(|| root.get("cost_usd")) {
        if c.is_null() {
            return (None, true);
        }
        if let Some(n) = c.as_f64().filter(|n| n.is_finite() && *n >= 0.) {
            return (Some(n), false);
        }
    }
    if msg.get("cost_unknown").and_then(Value::as_bool) == Some(true) || root.get("cost_unknown").and_then(Value::as_bool) == Some(true) {
        return (None, true);
    }
    (None, false)
}

fn extract_tokens(msg: &Value, root: &Value) -> u64 {
    let Some(usage) = msg.get("usage").or_else(|| root.get("usage")) else { return 0 };
    if let Some(total) = usage.get("totalTokens").or_else(|| usage.get("total_tokens")).and_then(Value::as_u64) {
        return total;
    }
    let input = usage.get("input").or_else(|| usage.get("input_tokens")).and_then(Value::as_u64).unwrap_or(0);
    let output = usage.get("output").or_else(|| usage.get("output_tokens")).and_then(Value::as_u64).unwrap_or(0);
    input.saturating_add(output)
}

fn extract_text(msg: &Value) -> Option<String> {
    let content = msg.get("content")?;
    if let Some(s) = content.as_str() {
        return (!s.trim().is_empty()).then(|| s.to_owned());
    }
    if let Some(arr) = content.as_array() {
        let mut parts = Vec::new();
        for item in arr {
            if item.get("type").and_then(Value::as_str) == Some("text")
                && let Some(t) = item.get("text").and_then(Value::as_str)
                && !t.trim().is_empty()
            {
                parts.push(t);
            }
        }
        if !parts.is_empty() {
            return Some(parts.join("\n"));
        }
    }
    None
}

/// Appends a redacted `Needs you` item if not already present and under `NEEDS_YOU_MAX`.
pub fn record_needs_you(run: &mut Run, secrets: &Secrets, item: &str) {
    let clean = secrets.line(item);
    if clean.as_str().trim().is_empty() {
        return;
    }
    if run.needs_you.len() < NEEDS_YOU_MAX && !run.needs_you.contains(&clean) {
        run.needs_you.push(clean);
    }
}

/// Extracts bullet items under a `## Needs you` markdown heading from an assistant answer.
pub fn extract_needs_you_from_answer(run: &mut Run, secrets: &Secrets, answer: &str) {
    let mut in_section = false;
    for raw_line in answer.lines() {
        let trimmed = raw_line.trim();
        if let Some(heading) = trimmed.strip_prefix("## ") {
            in_section = heading.trim().eq_ignore_ascii_case("needs you");
            continue;
        }
        if in_section {
            if trimmed.starts_with("# ") {
                break;
            }
            if let Some(item) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
                record_needs_you(run, secrets, item.trim());
            }
        }
    }
}

/// Updates `run.live_output` with secrets hidden BEFORE cutting to `LIVE_OUTPUT_BYTES_MAX`.
pub fn set_live_output(run: &mut Run, secrets: &Secrets, raw: &str) {
    let clean = secrets.hide(raw);
    let trimmed = clean.trim();
    if trimmed.is_empty() {
        return;
    }
    // Keep the tail when longer than LIVE_OUTPUT_BYTES_MAX, after redacting the whole string first!
    let tail = if trimmed.len() > LIVE_OUTPUT_BYTES_MAX {
        let mut start = trimmed.len() - LIVE_OUTPUT_BYTES_MAX;
        while start < trimmed.len() && !trimmed.is_char_boundary(start) {
            start += 1;
        }
        &trimmed[start..]
    } else {
        trimmed
    };
    run.live_output = Some(tail.to_owned());
}

/// Evaluates stall vs cumulative Pi timeout at `now`: stall ALWAYS beats timeout when both are due.
pub fn check_pi_watchdogs(limits: &Limits, prior_pi_ms: u64, step_elapsed: Duration, silent_elapsed: Duration) -> Option<(RunStatus, &'static str)> {
    if silent_elapsed >= stall_timeout(limits) {
        return Some((RunStatus::Stalled, "no activity before the stall limit"));
    }
    let limit_secs = limits.run_seconds;
    if limit_secs > 0 {
        let total_ms = prior_pi_ms.saturating_add(step_elapsed.as_millis() as u64);
        if total_ms >= u64::from(limit_secs) * 1000 {
            return Some((RunStatus::Timeout, "ran past its time limit"));
        }
    }
    None
}
