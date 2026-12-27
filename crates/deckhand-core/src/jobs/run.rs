//! Job run execution engine: step sequencing, fresh per-step tokens & revocation,
//! stdio streaming & 8 MiB bounds, Pi JSONL watchdog/charging, and stop/crash reconciliation.

use std::time::Duration;

use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_protocol::{
    activity::Exit,
    agent::Confinement,
    caller::{AgentRole, Caller},
    command::{
        CommandName,
        agents::AgentStarted,
        automation::{BlockedAction, JobAccess, RunStatus, StepKind},
        desk::{Done, ProjectReply},
    },
    error::{ErrorCode, Refusal},
    id::RunId,
    text::{Line, Text},
};

use super::{
    Jobs, Secrets, admit, agent, handoff, hash_of, script, secrets_of,
    state::{self, LiveStep, OpenedRecord, Owed, Run, StepRecord, seen},
};
use crate::{
    engine::{
        Cx, Outcome, Step as EngineStep, Unasked,
        io::{Effect, Outside, Pool, Work, files::Over},
        on, tokens,
    },
    launch::{self, MayRun, Owner},
    model::{Model, place::Place},
    policy::{self, Origin, StartedBy},
    terminal::{self, Terminals},
};

/// Earliest monotonic deadline across active step timers, handoffs, and ready launches.
pub fn next_deadline(model: &Model, now: Moment) -> Option<Moment> {
    let holder_up = model[Terminals].holder().is_some();
    let mut earliest: Option<Moment> = None;
    let mut consider = |m: Moment| earliest = Some(earliest.map_or(m, |cur| cur.min(m)));

    for (id, run) in model[Jobs].runs.iter() {
        if !run.runs() {
            continue;
        }
        if holder_up && (run.owes.contains(&Owed::Start) || run.owes.contains(&Owed::NextStep)) {
            consider(now);
            continue;
        }
        if run.stop.is_some() {
            // Already stopping — do not keep returning an expired deadline while waiting for exit.
            continue;
        }
        if let Some(live) = model[Jobs].live_steps.get(id) {
            if let Some(d) = live.deadline_mono {
                consider(d);
            }
            if let Some(rules) = state::rules(model)
                && let Some((_, s)) = seen(model, &run.job)
                && let Some(step) = s.note.steps.get(run.step)
                && matches!(step.kind, StepKind::Prompt | StepKind::FollowUp)
            {
                let stall_at = live.last_activity_mono.after(agent::stall_timeout(&rules.limits));
                consider(stall_at);
            }
        }
    }
    if let Some(h) = handoff::next_deadline(model) {
        consider(h);
    }
    earliest
}

/// Drives ready steps (`Owed::Start` / `Owed::NextStep`) when the holder is connected,
/// enforces script/Pi/stall watchdogs, and ticks active handoffs.
pub fn tick(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let holder_up = cx.model[Terminals].holder().is_some();

    // 1. Launch any ready step (`Owed::Start` or `Owed::NextStep`) once the holder is attached.
    if holder_up {
        let ready: Vec<RunId> = cx.model[Jobs].runs.iter().filter(|(_, run)| run.runs() && (run.owes.contains(&Owed::Start) || run.owes.contains(&Owed::NextStep))).map(|(id, _)| id.clone()).collect();
        for run_id in ready {
            begin_current_step(cx, &run_id);
        }
    }

    // 2. Enforce script timeout & Pi stall/cumulative-time watchdogs on active child processes.
    let active_children: Vec<(RunId, ChildKey, usize)> = cx.model[Jobs]
        .runs
        .iter()
        .filter_map(|(id, run)| Some((id.clone(), run.child?, run.step)))
        .filter(|(id, _, _)| cx.model[Jobs].runs.get(id).is_some_and(|r| r.runs() && r.stop.is_none()))
        .collect();
    let limits = state::rules(cx.model).unwrap_or_default().limits;
    for (run_id, child, step_idx) in active_children {
        let Some(run) = cx.model[Jobs].runs.get(&run_id).cloned() else { continue };
        let Some(live) = cx.model[Jobs].live_steps.get(&run_id).cloned() else { continue };
        let Some((_, note_seen)) = seen(cx.model, &run.job) else { continue };
        let Some(step) = note_seen.note.steps.get(step_idx) else { continue };

        match step.kind {
            StepKind::Script => {
                let elapsed = now.since(live.started_mono);
                if elapsed >= script::timeout(&note_seen.note) {
                    stop_child_with(cx, &run_id, child, RunStatus::Timeout, "script exceeded its time limit");
                }
            }
            StepKind::Prompt | StepKind::FollowUp => {
                let step_elapsed = now.since(live.started_mono);
                let silent_elapsed = now.since(live.last_activity_mono);
                // Stall ALWAYS beats timeout when both are due at the same instant!
                if let Some((status, why)) = agent::check_pi_watchdogs(&note_seen.note, &limits, run.pi_ms, step_elapsed, silent_elapsed) {
                    stop_child_with(cx, &run_id, child, status, why);
                }
            }
            StepKind::Handoff => {}
        }
    }

    // 3. Tick active handoffs (delivery readiness & 120s timeout).
    handoff::tick(cx);
}

/// Starts `run.step` for `run_id`, allocating a fresh job agent token for full jobs and revoking any prior token.
pub fn begin_current_step(cx: &mut Cx<'_>, run_id: &RunId) {
    // Always revoke any previous step's agent token before starting the next step!
    revoke_step_agent(cx, run_id);

    let Some(run) = cx.model[Jobs].runs.get(run_id).cloned() else { return };
    if !run.runs() {
        return;
    }
    if let Some(stop_status) = run.stop {
        admit::ends(cx, run_id, stop_status, "");
        return;
    }

    // Gate check before every step: note-change beats pause!
    if let Err((status, why)) = admit::may_go_on(cx.model, run_id) {
        admit::ends(cx, run_id, status, why);
        return;
    }
    let Some((_, note_seen)) = seen(cx.model, &run.job).map(|(p, s)| (p.clone(), s.clone())) else {
        admit::ends(cx, run_id, RunStatus::Failed, "its note disappeared while it ran");
        return;
    };
    let Some(exec_folder) = note_seen.execution.clone() else {
        admit::ends(cx, run_id, RunStatus::FolderMissing, "the folder that it runs in isn't there");
        return;
    };
    let note = &note_seen.note;
    let Some(step) = note.steps.get(run.step).cloned() else {
        let final_status = if !run.needs_you.is_empty() { RunStatus::NeedsYou } else { RunStatus::Ok };
        admit::ends(cx, run_id, final_status, "");
        return;
    };

    // Handoff step: does not launch a child process directly; reads previous step's JSON output.
    if step.kind == StepKind::Handoff {
        let prev = run.steps.last().cloned();
        let prev_kind = prev.as_ref().map_or(StepKind::Script, |s| s.kind);
        // Never fall back to prose answer for handoff JSON: use explicit step output only!
        let prev_output = prev.as_ref().and_then(|s| s.output_text.clone());
        let prev_file = prev.as_ref().and_then(|s| s.output_file.clone());
        if let Some(raw) = prev_output {
            handoff::begin(cx, run_id, note, &step, prev_kind, Some(&raw));
        } else if let Some(file) = prev_file {
            // Read the step output file from disk before parsing handoff JSON.
            // Keep `Owed::Handoff` set so `Jobs::check` sees active work while reading (`finish_if_done` skips empty `handoff`).
            let _ = cx.begin(on::work(ReadStepOutput { file }), ReadHandoffInput { run: run_id.clone(), prev_kind });
            if let Some(r) = cx.model[Jobs].runs.change(run_id) {
                r.owes.remove(&Owed::Start);
                r.owes.remove(&Owed::NextStep);
                r.owes.insert(Owed::Handoff);
            }
        } else {
            handoff::begin(cx, run_id, note, &step, prev_kind, None);
        }
        return;
    }

    let Some(rules) = state::rules(cx.model) else {
        admit::ends(cx, run_id, RunStatus::Failed, "job rules could not be read");
        return;
    };

    // Allocate a fresh per-step job agent identity for `access: full` so every step gets a fresh token!
    let step_agent = if note.access == JobAccess::Full {
        let agent_id = cx.new_id();
        let project = super::view::places(cx.model).by_folder(&exec_folder).and_then(|o| match o {
            deckhand_protocol::command::automation::JobOwner::Project(p) => Some(p.project),
            _ => None,
        });
        let origin = Origin::new(StartedBy::User { role: AgentRole::Job, asked: None }, project, Confinement::None, true);
        if let Err(why) = policy::begins(cx, agent_id, origin) {
            admit::ends(cx, run_id, RunStatus::Failed, why.message());
            return;
        }
        Some(agent_id)
    } else {
        None
    };

    let mut run_for_plan = run.clone();
    run_for_plan.agent = step_agent;
    let (plan, out_file, conv_file, deadline_mono) = match step.kind {
        StepKind::Script => {
            let out = script::step_output_file(cx.model, &run.job, run_id, run.step, &step);
            let plan = script::launch_plan(cx.model, run_id, &run_for_plan, note, exec_folder, &step, step_agent);
            let deadline = Some(cx.now().mono.after(script::timeout(note)));
            (plan, Some(out), None, deadline)
        }
        StepKind::Prompt | StepKind::FollowUp => match agent::launch_plan(cx.model, &rules, run_id, &run_for_plan, note, exec_folder, &step) {
            Ok((plan, out, conv)) => {
                let rem = agent::remaining_pi_timeout(note, &rules.limits, run.pi_ms);
                if rem == Some(Duration::ZERO) {
                    if let Some(a) = step_agent {
                        revoke_agent_id(cx, a);
                    }
                    admit::ends(cx, run_id, RunStatus::Timeout, "ran past its cumulative time limit");
                    return;
                }
                let deadline = rem.map(|d| cx.now().mono.after(d));
                (plan, Some(out), Some(conv), deadline)
            }
            Err(why) => {
                if let Some(a) = step_agent {
                    revoke_agent_id(cx, a);
                }
                admit::ends(cx, run_id, RunStatus::Failed, why);
                return;
            }
        },
        StepKind::Handoff => unreachable!(),
    };

    let child = match launch::start(cx, Owner::Run(run_id.clone()), plan) {
        Ok(child) => child,
        Err(why) => {
            // Revoke fresh token & agent identity immediately on failed launch!
            if let Some(a) = step_agent {
                revoke_agent_id(cx, a);
            }
            admit::ends(cx, run_id, RunStatus::Failed, why.message());
            return;
        }
    };

    let now = cx.now();
    let step_label = if step.name.is_empty() { format!("Step {}", run.step + 1) } else { step.name.clone() };
    let prev_live = cx.model[Jobs].live_steps.get(run_id).cloned();
    let (prev_cost, prev_unknown) = prev_live.as_ref().map_or((0., false), |l| (l.cost_usd, l.cost_unknown));
    let mut live = LiveStep::for_step(run.step, Some(child), now.mono, deadline_mono, prev_cost, prev_unknown);
    live.confirmed_offset = 0;

    cx.lasts();
    if let Some(r) = cx.model[Jobs].runs.change(run_id) {
        r.owes.remove(&Owed::Start);
        r.owes.remove(&Owed::NextStep);
        r.child = Some(child);
        r.agent = step_agent;
        r.step_started_at = Some(now.wall);
        r.same_call = None;
        r.progress = Some(Line::cleaned(&step_label));
        r.steps.push(StepRecord { kind: step.kind, name: step.name, seconds: 0, status: None, output_file: out_file, output_text: None, conversation: conv_file });
    }
    cx.model[Jobs].live_steps.insert(run_id.clone(), live);
}

/// Revokes the active step's agent token and forgets its ephemeral job-agent origin.
pub fn revoke_step_agent(cx: &mut Cx<'_>, run_id: &RunId) {
    let agent = cx.model[Jobs].runs.get(run_id).and_then(|r| r.agent);
    if let Some(agent) = agent {
        revoke_agent_id(cx, agent);
        if let Some(r) = cx.model[Jobs].runs.change(run_id) {
            r.agent = None;
        }
    }
}

fn revoke_agent_id(cx: &mut Cx<'_>, agent: deckhand_protocol::id::AgentId) {
    tokens::revoke(cx, |caller| matches!(caller, Caller::Agent { agent: id, .. } if *id == agent));
    policy::forgotten(cx, &agent);
}

/// Stops a running job run cleanly (killing its active child or cancelling handoffs).
pub fn stop_run(cx: &mut Cx<'_>, run_id: &RunId, status: RunStatus) {
    let Some(run) = cx.model[Jobs].runs.get(run_id).cloned() else { return };
    if !run.runs() {
        return;
    }
    if let Some(r) = cx.model[Jobs].runs.change(run_id) {
        r.stop.get_or_insert(status);
    }
    if let Some(child) = run.child {
        revoke_step_agent(cx, run_id);
        launch::end(cx, child);
    } else if run.owes.contains(&Owed::Handoff) {
        handoff::cleanup_provisional(cx, run_id);
        admit::ends(cx, run_id, status, "");
    } else {
        revoke_step_agent(cx, run_id);
        admit::ends(cx, run_id, status, "");
    }
}

fn stop_child_with(cx: &mut Cx<'_>, run_id: &RunId, child: ChildKey, status: RunStatus, why: &str) {
    let secrets = cx.model[Jobs].runs.get(run_id).and_then(|r| seen(cx.model, &r.job)).map_or_else(Secrets::default, |(_, s)| secrets_of(cx.model, &s.note));
    if let Some(r) = cx.model[Jobs].runs.change(run_id) {
        r.stop.get_or_insert(status);
        if !why.is_empty() && r.headline.is_none() {
            r.headline = Some(secrets.line(why));
        }
    }
    revoke_step_agent(cx, run_id);
    launch::end(cx, child);
}

/// Startup crash reconciliation: never replays uncertain starts (`Owed::Start`), reconciles any running `child`
/// via `launch::may_run`, cleans up interrupted mid-step/handoff runs without double-charging.
pub fn reconcile_startup(cx: &mut Cx<'_>) {
    let running: Vec<(RunId, Run)> = cx.model[Jobs].runs.iter().filter(|(_, r)| r.runs()).map(|(id, r)| (id.clone(), r.clone())).collect();
    for (id, run) in running {
        if run.owes.contains(&Owed::Start) {
            revoke_step_agent(cx, &id);
            admit::ends(cx, &id, RunStatus::Unknown, "Deckhand ended before it began, and it wasn't started again");
        } else if let Some(child) = run.child {
            match launch::may_run(cx.model, child) {
                MayRun::Yes => {
                    // Holder may still have it running: keep live_steps ready for `launch::News::Over`/`Failed`!
                    let now = cx.now().mono;
                    let spent = cx.model[Jobs].spending.get(&id);
                    let prev_cost = spent.and_then(|s| s.usd).unwrap_or(0.);
                    let prev_unknown = spent.is_some_and(|s| s.usd.is_none());
                    cx.model[Jobs].live_steps.insert(id.clone(), LiveStep::for_step(run.step, Some(child), now, None, prev_cost, prev_unknown));
                }
                MayRun::No | MayRun::NobodyKnows => {
                    revoke_step_agent(cx, &id);
                    launch::let_go(cx, child);
                    admit::ends(cx, &id, RunStatus::Unknown, "Deckhand restarted after its program ended");
                }
            }
        } else if run.owes.contains(&Owed::Handoff) {
            handoff::cleanup_provisional(cx, &id);
            admit::ends(cx, &id, RunStatus::Unknown, "Deckhand restarted during handoff");
        } else {
            // Crashed between steps (`Owed::NextStep`): do not replay uncertain next step.
            revoke_step_agent(cx, &id);
            admit::ends(cx, &id, RunStatus::Unknown, "Deckhand restarted between steps");
        }
    }
}

/// Handles `terminal::News` for `Kind::Stdio` children owned by active job runs.
pub fn heard_terminal(cx: &mut Cx<'_>, news: &terminal::News) {
    match news {
        terminal::News::StdioOutput { child, offset, bytes } => {
            let Some(run_id) = find_run_by_child(cx.model, *child) else { return };
            let end_offset = offset.saturating_add(bytes.len() as u64);
            terminal::confirm_stdio(cx, *child, end_offset);
            on_stdio_output(cx, &run_id, *child, end_offset, bytes);
        }
        terminal::News::StdioErrors { child, offset, bytes } => {
            let Some(run_id) = find_run_by_child(cx.model, *child) else { return };
            let end_offset = offset.saturating_add(bytes.len() as u64);
            on_stdio_errors(cx, &run_id, *child, end_offset, bytes);
        }
        terminal::News::StdioRecord { child, record } => {
            let Some(run_id) = find_run_by_child(cx.model, *child) else { return };
            let reported_bytes = match &record.process {
                deckhand_holder_wire::record::Process::Ended { out_end, .. } => (*out_end).max(record.told),
                _ => record.told,
            };
            if let Some(live) = cx.model[Jobs].live_steps.change(&run_id) {
                live.stdout_bytes = live.stdout_bytes.max(reported_bytes);
                if script::stream_exceeded(live.stdout_bytes, live.stdout_overflow) {
                    live.stdout_overflow = true;
                }
            }
        }
        _ => {}
    }
}

fn find_run_by_child(model: &Model, child: ChildKey) -> Option<RunId> {
    model[Jobs].runs.iter().find(|(_, r)| r.runs() && r.child == Some(child)).map(|(id, _)| id.clone())
}

fn on_stdio_output(cx: &mut Cx<'_>, run_id: &RunId, child: ChildKey, end_offset: u64, bytes: &[u8]) {
    let Some(run) = cx.model[Jobs].runs.get(run_id).cloned() else { return };
    let Some((_, note_seen)) = seen(cx.model, &run.job).map(|(p, s)| (p.clone(), s.clone())) else { return };
    let Some(step) = note_seen.note.steps.get(run.step).cloned() else { return };
    let secrets = secrets_of(cx.model, &note_seen.note);
    let now_mono = cx.now().mono;

    let mut overflowed = false;
    let mut lines_to_parse: Vec<String> = Vec::new();
    let mut script_tail: Option<String> = None;

    if let Some(live) = cx.model[Jobs].live_steps.change(run_id) {
        live.last_activity_mono = now_mono;
        live.confirmed_offset = live.confirmed_offset.max(end_offset);
        live.stdout_bytes = live.stdout_bytes.saturating_add(bytes.len() as u64);
        if script::stream_exceeded(live.stdout_bytes, live.stdout_overflow) {
            live.stdout_overflow = true;
            overflowed = true;
        } else if step.kind == StepKind::Script {
            live.stdout.extend_from_slice(bytes);
            let start = live.stdout.len().saturating_sub(state::LIVE_OUTPUT_BYTES_MAX + 4096);
            script_tail = Some(String::from_utf8_lossy(&live.stdout[start..]).into_owned());
        } else {
            live.jsonl_buf.extend_from_slice(bytes);
            while let Some(pos) = live.jsonl_buf.iter().position(|b| *b == b'\n') {
                let line_bytes: Vec<u8> = live.jsonl_buf.drain(..=pos).collect();
                lines_to_parse.push(String::from_utf8_lossy(&line_bytes).into_owned());
            }
        }
    }

    if overflowed {
        stop_child_with(cx, run_id, child, RunStatus::Failed, "output exceeded the 8 MiB per-stream limit");
        return;
    }
    if let Some(raw) = script_tail
        && let Some(r) = cx.model[Jobs].runs.change(run_id)
    {
        agent::set_live_output(r, &secrets, &raw);
    }
    for line in lines_to_parse {
        if let Some(ev) = agent::parse_pi_line(&line) {
            handle_pi_event(cx, run_id, child, &note_seen.note, &secrets, ev);
            if cx.model[Jobs].runs.get(run_id).is_none_or(|r| !r.runs() || r.stop.is_some()) {
                break;
            }
        }
    }
}

fn on_stdio_errors(cx: &mut Cx<'_>, run_id: &RunId, child: ChildKey, end_offset: u64, bytes: &[u8]) {
    let Some(run) = cx.model[Jobs].runs.get(run_id).cloned() else { return };
    let secrets = seen(cx.model, &run.job).map_or_else(Secrets::default, |(_, s)| secrets_of(cx.model, &s.note));
    let now_mono = cx.now().mono;
    let mut overflowed = false;
    let mut err_tail: Option<String> = None;

    if let Some(live) = cx.model[Jobs].live_steps.change(run_id) {
        live.last_activity_mono = now_mono;
        live.stderr_bytes = live.stderr_bytes.saturating_add(bytes.len() as u64).max(end_offset);
        if script::stream_exceeded(live.stderr_bytes, live.stderr_overflow) {
            live.stderr_overflow = true;
            overflowed = true;
        } else {
            const STDERR_BUF_MAX: usize = 16 * 1024;
            live.stderr.extend_from_slice(bytes);
            if live.stderr.len() > STDERR_BUF_MAX {
                let drop = live.stderr.len() - STDERR_BUF_MAX;
                live.stderr.drain(..drop);
            }
            let start = live.stderr.len().saturating_sub(state::LIVE_OUTPUT_BYTES_MAX + 4096);
            err_tail = Some(String::from_utf8_lossy(&live.stderr[start..]).into_owned());
        }
    }
    if overflowed {
        stop_child_with(cx, run_id, child, RunStatus::Failed, "stderr exceeded the 8 MiB per-stream limit");
    } else if let Some(raw) = err_tail
        && let Some(r) = cx.model[Jobs].runs.change(run_id)
    {
        agent::set_live_output(r, &secrets, &raw);
    }
}

/// Processes one parsed Pi JSONL event: loop detection, turn limit, cost charging & limit, and answer extraction.
fn handle_pi_event(cx: &mut Cx<'_>, run_id: &RunId, child: ChildKey, note: &super::note::Note, secrets: &Secrets, ev: agent::PiEvent) {
    let limits = state::rules(cx.model).unwrap_or_default().limits;
    match ev {
        agent::PiEvent::ToolStart { canonical_key, tool } => {
            let max_same = agent::loop_limit(&limits);
            let count = cx.model[Jobs].runs.change(run_id).map(|r| {
                let next = match &r.same_call {
                    Some((prev, n)) if *prev == canonical_key => n.saturating_add(1),
                    _ => 1,
                };
                r.same_call = Some((canonical_key, next));
                next
            });
            if count.is_some_and(|n| n >= max_same) {
                stop_child_with(cx, run_id, child, RunStatus::Looping, &format!("repeated identical `{tool}` call {max_same} times in a row"));
            }
        }
        agent::PiEvent::ToolEnd | agent::PiEvent::Other => {}
        agent::PiEvent::TurnEnd => {
            let turns = cx.model[Jobs].runs.change(run_id).map(|r| {
                r.turns = r.turns.saturating_add(1);
                r.turns
            });
            let max_turns = agent::effective_run_turns(note, &limits);
            if max_turns > 0 && turns.is_some_and(|t| t >= max_turns) {
                stop_child_with(cx, run_id, child, RunStatus::OverLimit, &format!("reached the {max_turns}-turn limit"));
            }
        }
        agent::PiEvent::AssistantMessage { cost_usd, cost_unknown, tokens: tok, text } => {
            if let Some(r) = cx.model[Jobs].runs.change(run_id) {
                r.tokens = r.tokens.saturating_add(tok);
                if let Some(ref raw_text) = text {
                    let clean = secrets.hide(raw_text);
                    r.answer = Some(clean.clone());
                    agent::set_live_output(r, secrets, raw_text);
                    agent::extract_needs_you_from_answer(r, secrets, &clean);
                }
            }
            // Charge assistant `message_end` via `admit::charge` (monotonically preserved on disk).
            let (total_usd, unknown) = if let Some(live) = cx.model[Jobs].live_steps.change(run_id) {
                if cost_unknown {
                    live.cost_unknown = true;
                } else if let Some(delta) = cost_usd {
                    live.cost_usd += delta;
                }
                (live.cost_usd, live.cost_unknown)
            } else {
                (cost_usd.unwrap_or(0.), cost_unknown)
            };
            if unknown {
                admit::charge(cx, run_id, None);
            } else if cost_usd.is_some() {
                admit::charge(cx, run_id, Some(total_usd));
            }
            // Stop at equality for per-run USD limit AND global day/week/month spending limits!
            let max_usd = agent::effective_run_usd(note, &limits);
            if max_usd > 0. && total_usd >= max_usd {
                stop_child_with(cx, run_id, child, RunStatus::OverLimit, &format!("reached the ${max_usd:.2} run spending limit"));
                return;
            }
            if let Some(zone) = cx.model[Jobs].folder.get(&()).and_then(|f| f.zone.clone())
                && state::limit(cx.model, &limits, &zone, cx.now().wall) == Some(state::Skip::LimitReached)
            {
                stop_child_with(cx, run_id, child, RunStatus::OverLimit, "reached a period spending limit");
            }
        }
    }
}

/// Handles observational `links::News::JobCommand`: resets stall clock on ANY command (including refused ones!),
/// records `ErrorCode::Unattended` refusals under `Needs you` & `blocked`, and tracks opened projects/sessions.
pub fn heard_job_command(cx: &mut Cx<'_>, agent_id: deckhand_protocol::id::AgentId, command: CommandName, refusal: &Option<(ErrorCode, String)>, reply: &Option<deckhand_protocol::json::Typed>) {
    let Some(run_id) = cx.model[Jobs].runs.iter().find(|(_, r)| r.runs() && r.agent == Some(agent_id)).map(|(id, _)| id.clone()) else {
        return;
    };
    // Refused commands STILL reset the stall clock!
    let now_mono = cx.now().mono;
    if let Some(live) = cx.model[Jobs].live_steps.change(&run_id) {
        live.last_activity_mono = now_mono;
    }
    let secrets = cx.model[Jobs].runs.get(&run_id).and_then(|r| seen(cx.model, &r.job)).map_or_else(Secrets::default, |(_, s)| secrets_of(cx.model, &s.note));

    if let Some((code, msg)) = refusal {
        if *code == ErrorCode::Unattended {
            let line = format!("{command}: {msg}");
            if let Some(r) = cx.model[Jobs].runs.change(&run_id) {
                agent::record_needs_you(r, &secrets, &line);
                let clean_cmd = secrets.hide(&line);
                let sha = hash_of(&clean_cmd);
                if !r.blocked.iter().any(|b| b.sha256 == sha) {
                    r.blocked.push(BlockedAction {
                        tool: Line::cleaned(&command.to_string()),
                        command: Text::new(&clean_cmd).unwrap_or_else(|_| Text::new(script::cut_utf8(&clean_cmd, 4096)).expect("text")),
                        sha256: sha,
                        folder: None,
                    });
                }
            }
        }
        return;
    }

    if let Some(typed) = reply {
        match command {
            CommandName::ProjectAdd => {
                if let Ok(pr) = typed.read::<ProjectReply>() {
                    let folder = crate::workspace::folder_of(cx.model, pr.project).ok().cloned();
                    if let Some(r) = cx.model[Jobs].runs.change(&run_id) {
                        r.opened.push(OpenedRecord { folder, project: Some(pr.project), session: None, conversation: None });
                    }
                }
            }
            CommandName::AgentStart => {
                if let Ok(started) = typed.read::<AgentStarted>()
                    && let Some(r) = cx.model[Jobs].runs.change(&run_id)
                {
                    r.opened.push(OpenedRecord { folder: None, project: None, session: started.session, conversation: None });
                }
            }
            _ => {}
        }
    }
}

/// Handles `launch::News` for job run child processes.
pub fn heard_launch(cx: &mut Cx<'_>, news: &launch::News) {
    match news {
        launch::News::Failed { child, owner: Owner::Run(run_id), why } => {
            if cx.model[Jobs].runs.get(run_id).is_none_or(|r| !r.runs() || r.child != Some(*child)) {
                return;
            }
            revoke_step_agent(cx, run_id);
            launch::let_go(cx, *child);
            cx.model[Jobs].live_steps.remove(run_id);
            admit::ends(cx, run_id, RunStatus::Failed, why.message());
        }
        launch::News::Over { child, owner: Owner::Run(run_id), exit } => {
            if cx.model[Jobs].runs.get(run_id).is_none_or(|r| !r.runs() || r.child != Some(*child)) {
                return;
            }
            on_child_over(cx, run_id, *child, *exit);
        }
        _ => {}
    }
}

fn on_child_over(cx: &mut Cx<'_>, run_id: &RunId, child: ChildKey, exit: Option<Exit>) {
    let Some(run_before) = cx.model[Jobs].runs.get(run_id).cloned() else { return };
    let note_seen = seen(cx.model, &run_before.job).map(|(p, s)| (p.clone(), s.clone()));
    let secrets = note_seen.as_ref().map_or_else(Secrets::default, |(_, s)| secrets_of(cx.model, &s.note));

    // Flush any remaining partial Pi JSONL line before tearing down.
    let trailing_line = cx.model[Jobs].live_steps.change(run_id).and_then(|live| {
        if live.jsonl_buf.is_empty() {
            None
        } else {
            let bytes = std::mem::take(&mut live.jsonl_buf);
            Some(String::from_utf8_lossy(&bytes).into_owned())
        }
    });
    if let (Some(line), Some((_, s))) = (trailing_line, &note_seen)
        && let Some(ev) = agent::parse_pi_line(&line)
    {
        handle_pi_event(cx, run_id, child, &s.note, &secrets, ev);
    }

    // Revoke step token and release child BEFORE deciding next step!
    revoke_step_agent(cx, run_id);
    launch::let_go(cx, child);

    let live = cx.model[Jobs].live_steps.get(run_id).cloned();
    let elapsed_ms = live.as_ref().map_or(0, |l| cx.now().mono.since(l.started_mono).as_millis() as u64);
    let step_secs = (elapsed_ms / 1000) as u32;

    // Re-check 8 MiB per-stream limit AGAIN after exit!
    let stream_over = live.as_ref().is_some_and(|l| script::stream_exceeded(l.stdout_bytes, l.stdout_overflow) || script::stream_exceeded(l.stderr_bytes, l.stderr_overflow));

    let Some(run) = cx.model[Jobs].runs.get(run_id).cloned() else { return };
    let Some((_, note_seen)) = note_seen else {
        admit::ends(cx, run_id, RunStatus::Failed, "its note disappeared while it ran");
        return;
    };
    let note = &note_seen.note;
    let Some(step) = note.steps.get(run.step).cloned() else {
        admit::ends(cx, run_id, RunStatus::Ok, "");
        return;
    };

    // Update cumulative Pi time (Prompt/FollowUp ONLY — never scripts!) and step record.
    if let Some(r) = cx.model[Jobs].runs.change(run_id) {
        r.child = None;
        r.exit = exit;
        if matches!(step.kind, StepKind::Prompt | StepKind::FollowUp) {
            r.pi_ms = r.pi_ms.saturating_add(elapsed_ms);
        }
        if let Some(rec) = r.steps.last_mut() {
            rec.seconds = step_secs;
        }
    }

    // If run was already told to stop (user stop, timeout, stall, loop, over-limit, stream overflow):
    if let Some(stop_status) = run.stop {
        let why = run.headline.as_ref().map(|h| h.as_str()).unwrap_or("");
        if let Some(r) = cx.model[Jobs].runs.change(run_id)
            && let Some(rec) = r.steps.last_mut()
        {
            rec.status = Some(stop_status);
        }
        cx.model[Jobs].live_steps.remove(run_id);
        admit::ends(cx, run_id, stop_status, why);
        return;
    }

    if stream_over {
        if let Some(r) = cx.model[Jobs].runs.change(run_id)
            && let Some(rec) = r.steps.last_mut()
        {
            rec.status = Some(RunStatus::Failed);
        }
        cx.model[Jobs].live_steps.remove(run_id);
        admit::ends(cx, run_id, RunStatus::Failed, "output exceeded the 8 MiB per-stream limit");
        return;
    }

    let ok_exit = exit == Some(Exit::Code(0));
    let raw_stdout = live.as_ref().map(|l| l.stdout.clone()).unwrap_or_default();
    let raw_stderr = live.as_ref().map(|l| l.stderr.clone()).unwrap_or_default();
    let stderr_tail = if raw_stderr.is_empty() {
        String::new()
    } else {
        let text = String::from_utf8_lossy(&raw_stderr);
        script::redact_and_cut(&secrets, text.trim(), 400)
    };

    match step.kind {
        StepKind::Script => {
            if !ok_exit {
                let why = if !stderr_tail.is_empty() { stderr_tail } else { format!("script exited with {:?}", exit) };
                if let Some(r) = cx.model[Jobs].runs.change(run_id)
                    && let Some(rec) = r.steps.last_mut()
                {
                    rec.status = Some(RunStatus::CheckFailed);
                }
                cx.model[Jobs].live_steps.remove(run_id);
                admit::ends(cx, run_id, RunStatus::CheckFailed, &why);
                return;
            }
            let stdout_str = String::from_utf8_lossy(&raw_stdout).into_owned();
            // Save script output file for downstream `{script_output}` / `{prev}` / `{<name>}` steps.
            let out_file = cx.model[Jobs].runs.get(run_id).and_then(|r| r.steps.last()?.output_file.clone());
            if let Some(file) = out_file {
                let _ = cx.begin(on::work(WriteStepOutput { file, bytes: raw_stdout.clone() }), WroteStepOutput);
            }
            // Only the first script (before any Pi step) suppresses unchanged/empty work.
            let is_first_before_pi = run.step == 0;

            if is_first_before_pi {
                let key = script::step_key(run.step, &step);
                let prev_base = cx.model[Jobs].jobs.get(&run.job).and_then(|j| j.script_baselines.get(&key));
                match script::evaluate_first_script(&raw_stdout, &secrets, prev_base, note.runs_unchanged) {
                    script::Suppression::Quiet => {
                        if let Some(r) = cx.model[Jobs].runs.change(run_id)
                            && let Some(rec) = r.steps.last_mut()
                        {
                            rec.status = Some(RunStatus::Quiet);
                        }
                        cx.model[Jobs].live_steps.remove(run_id);
                        admit::ends(cx, run_id, RunStatus::Quiet, "");
                        return;
                    }
                    script::Suppression::Unchanged { explanation } => {
                        let why = explanation.unwrap_or_default();
                        if let Some(r) = cx.model[Jobs].runs.change(run_id)
                            && let Some(rec) = r.steps.last_mut()
                        {
                            rec.status = Some(RunStatus::Unchanged);
                        }
                        cx.model[Jobs].live_steps.remove(run_id);
                        admit::ends(cx, run_id, RunStatus::Unchanged, &why);
                        return;
                    }
                    script::Suppression::Changed { baseline, .. } => {
                        if let Some(r) = cx.model[Jobs].runs.change(run_id) {
                            r.baseline_pending = Some((key, baseline));
                        }
                    }
                }
            }

            if let Some(r) = cx.model[Jobs].runs.change(run_id)
                && let Some(rec) = r.steps.last_mut()
            {
                rec.status = Some(RunStatus::Ok);
                rec.output_text = Some(stdout_str.clone());
            }

            // If this script was the last step (no Prompt, no Handoff):
            if run.step + 1 >= note.steps.len() {
                let trimmed = stdout_str.trim();
                cx.model[Jobs].live_steps.remove(run_id);
                if trimmed.is_empty() || script::is_empty_json_array(trimmed) {
                    admit::ends(cx, run_id, RunStatus::Quiet, "");
                } else {
                    if let Some(r) = cx.model[Jobs].runs.change(run_id) {
                        r.answer = Some(secrets.hide(trimmed));
                    }
                    admit::ends(cx, run_id, RunStatus::Ok, "");
                }
                return;
            }
        }
        StepKind::Prompt | StepKind::FollowUp => {
            if !ok_exit {
                let why = if !stderr_tail.is_empty() { stderr_tail } else { format!("agent exited with {:?}", exit) };
                if let Some(r) = cx.model[Jobs].runs.change(run_id)
                    && let Some(rec) = r.steps.last_mut()
                {
                    rec.status = Some(RunStatus::Failed);
                }
                cx.model[Jobs].live_steps.remove(run_id);
                admit::ends(cx, run_id, RunStatus::Failed, &why);
                return;
            }
            let answer_fallback = cx.model[Jobs].runs.get(run_id).and_then(|r| r.answer.clone());
            let next_step = note.steps.get(run.step + 1);
            let next_is_handoff = next_step.is_some_and(|s| s.kind == StepKind::Handoff);
            let mut fallback_write: Option<(Place, String)> = None;
            if let Some(r) = cx.model[Jobs].runs.change(run_id)
                && let Some(rec) = r.steps.last_mut()
            {
                rec.status = Some(if r.needs_you.is_empty() { RunStatus::Ok } else { RunStatus::NeedsYou });
                // Missing step output falls back to the answer EXCEPT for handoff JSON!
                if rec.output_text.is_none() && !next_is_handoff {
                    if let (Some(file), Some(ans)) = (rec.output_file.clone(), answer_fallback.clone()) {
                        fallback_write = Some((file, ans));
                    }
                    rec.output_text = answer_fallback;
                }
            }
            if let Some((file, text)) = fallback_write {
                let _ = cx.begin(on::work(WriteFallbackOutput { file, bytes: text.into_bytes() }), WroteStepOutput);
            }
            // `Needs you` stops later steps EXCEPT legacy plain `Prompt -> Handoff`!
            let needs_you_now = cx.model[Jobs].runs.get(run_id).is_some_and(|r| !r.needs_you.is_empty());
            if needs_you_now
                && let Some(next) = next_step
                && agent::needs_you_stops_next(note, next)
            {
                cx.model[Jobs].live_steps.remove(run_id);
                admit::ends(cx, run_id, RunStatus::NeedsYou, "needs your input before continuing");
                return;
            }
            if run.step + 1 >= note.steps.len() {
                cx.model[Jobs].live_steps.remove(run_id);
                let final_status = if needs_you_now { RunStatus::NeedsYou } else { RunStatus::Ok };
                admit::ends(cx, run_id, final_status, "");
                return;
            }
        }
        StepKind::Handoff => return,
    }

    // Advance to the next step (launched in `due` so `launch::start` runs outside `hear`!).
    cx.lasts();
    if let Some(r) = cx.model[Jobs].runs.change(run_id) {
        r.step += 1;
        r.owes.insert(Owed::NextStep);
    }
}

#[derive(Debug, Clone, PartialEq)]
struct WriteStepOutput {
    file: Place,
    bytes: Vec<u8>,
}
impl Work for WriteStepOutput {
    type Made = ();
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        handoff::write_job_file(outside.files(), self.file, self.bytes)
    }
}
/// Writes Pi's answer fallback to `{out}` only if the agent did not write the file itself.
#[derive(Debug, Clone, PartialEq)]
struct WriteFallbackOutput {
    file: Place,
    bytes: Vec<u8>,
}
impl Work for WriteFallbackOutput {
    type Made = ();
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        let f = outside.files();
        if f.at(&self.file, crate::engine::io::files::Last::Itself).is_ok_and(|found| found.is.is_some()) {
            return Ok(());
        }
        handoff::write_job_file(f, self.file, self.bytes)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct WroteStepOutput;
impl Unasked for WroteStepOutput {}
impl EngineStep for WroteStepOutput {
    type Came = ();
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, _: Result<(), Refusal>) -> Outcome<Done> {
        Ok(Done {}.into())
    }
}

#[derive(Debug, Clone, PartialEq)]
struct ReadStepOutput {
    file: Place,
}
impl Work for ReadStepOutput {
    type Made = Option<String>;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(15);
    fn work(self, outside: &mut dyn Outside) -> Result<Option<String>, Refusal> {
        match outside.files().read(&self.file, handoff::HANDOFF_INPUT_BYTES_MAX, Over::Refuse) {
            Ok(read) => Ok(Some(String::from_utf8_lossy(&read.bytes).into_owned())),
            Err(why) if why.code() == ErrorCode::NotFound => Ok(None),
            Err(why) => Err(why),
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
struct ReadHandoffInput {
    run: RunId,
    prev_kind: StepKind,
}
impl Unasked for ReadHandoffInput {}
impl EngineStep for ReadHandoffInput {
    type Came = Option<String>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Option<String>, Refusal>) -> Outcome<Done> {
        let Some(run) = cx.model[Jobs].runs.get(&self.run).cloned() else { return Ok(Done {}.into()) };
        if !run.runs() {
            return Ok(Done {}.into());
        }
        let Some((_, note_seen)) = seen(cx.model, &run.job).map(|(p, s)| (p.clone(), s.clone())) else {
            admit::ends(cx, &self.run, RunStatus::Failed, "its note disappeared before handoff");
            return Ok(Done {}.into());
        };
        let Some(step) = note_seen.note.steps.get(run.step).cloned() else {
            admit::ends(cx, &self.run, RunStatus::Failed, "handoff step missing");
            return Ok(Done {}.into());
        };
        match came {
            Ok(text) => handoff::begin(cx, &self.run, &note_seen.note, &step, self.prev_kind, text.as_deref()),
            Err(why) => admit::ends(cx, &self.run, RunStatus::Failed, why.message()),
        }
        Ok(Done {}.into())
    }
}
