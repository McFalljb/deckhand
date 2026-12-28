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
        automation::{BlockedAction, JobAccess, JobOwner, RunStatus, StepKind},
        desk::{Done, ProjectReply},
    },
    error::{ErrorCode, Refusal},
    id::RunId,
    text::{HarnessId, Line, Text},
};

use super::{
    Jobs, Secrets, admit, agent, handoff, hash_of, script, secrets_of,
    state::{self, LiveStep, OpenedRecord, Owed, Run, StepRecord, seen},
};
use crate::{
    engine::{
        Cx, GivenUp, Outcome, Step as EngineStep, Unasked,
        io::{
            Effect, Outside, Pool, Work,
            files::{self, Id, Kind, Last, New, NewFolder, Over},
        },
        on, tokens,
    },
    launch::{self, MayRun, Owner},
    library::{self, GiveRequest},
    model::{Model, place::Place},
    policy::{self, Origin, StartedBy},
    sessions::{self, Prepared},
    terminal::{self, Terminals},
};

/// Earliest monotonic deadline across active step timers, handoffs, and ready launches.
pub fn next_deadline(model: &Model, now: Moment) -> Option<Moment> {
    let holder_up = model[Terminals].holder().is_some();
    let mut earliest: Option<Moment> = None;
    let mut consider = |m: Moment| earliest = Some(earliest.map_or(m, |cur| cur.min(m)));

    for (_, run) in model[Jobs].runs.iter() {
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
        if let Some(active) = &run.active {
            if let Some(d) = active.deadline {
                consider(d);
            }
            if run.steps.last().is_some_and(|s| matches!(s.kind, StepKind::Prompt | StepKind::FollowUp)) {
                let stall_at = active.activity.after(agent::stall_timeout(&active.limits));
                consider(stall_at);
            }
        } else if run.child.is_some() {
            consider(now);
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
            prepare(cx, &run_id);
        }
    }

    // 2. Enforce script timeout & Pi stall/cumulative-time watchdogs on active child processes.
    let active_children: Vec<(RunId, ChildKey, usize)> = cx.model[Jobs]
        .runs
        .iter()
        .filter_map(|(id, run)| Some((id.clone(), run.child?, run.step)))
        .filter(|(id, _, _)| cx.model[Jobs].runs.get(id).is_some_and(|r| r.runs() && r.stop.is_none()))
        .collect();
    for (run_id, child, step_idx) in active_children {
        let run = cx.model[Jobs].runs.get(&run_id).unwrap();
        let Some(active) = &run.active else {
            stop_child_with(cx, &run_id, child, RunStatus::Unknown, "The launched step has no saved limits");
            continue;
        };
        if run.steps[step_idx].kind == StepKind::Script {
            if active.deadline.is_some_and(|at| at <= now) {
                stop_child_with(cx, &run_id, child, RunStatus::Timeout, "script exceeded its time limit");
            }
        } else if let Some((status, why)) = agent::check_pi_watchdogs(&active.limits, run.pi_ms, now.since(active.started), now.since(active.activity)) {
            stop_child_with(cx, &run_id, child, status, why);
        }
    }

    // 3. Tick active handoffs (delivery readiness & 120s timeout).
    handoff::tick(cx);
}

/// Every file continuation has a durable owner. Refusal and a rolled-back continuation both end it.
pub(super) fn worker_failed(cx: &mut Cx<'_>, id: &RunId, why: &Refusal) {
    if let Some(run) = cx.model[Jobs].runs.get(id).filter(|r| r.runs() && r.child.is_none()) {
        if run.owes.contains(&Owed::Handoff) {
            handoff::cleanup_provisional(cx, id);
        }
        admit::ends(cx, id, RunStatus::Failed, why.message());
    }
}

fn prepare(cx: &mut Cx<'_>, id: &RunId) {
    let run = cx.model[Jobs].runs.get(id).unwrap();
    let follow = seen(cx.model, &run.job).and_then(|(_, s)| s.note.steps.get(run.step)).is_some_and(|s| s.kind == StepKind::FollowUp);
    if run.directory.is_some() && !follow {
        return begin_current_step(cx, id);
    }
    let work = PrepareStep { dir: state::run_dir(cx.model, &run.job, id), directory: run.directory, conversation: follow.then(|| agent::preceding_prompt_conversation(&run.steps)).flatten() };
    cx.model[Jobs].runs.change(id).unwrap().owes = [Owed::Files].into();
    if let Err(why) = cx.begin(on::work(work), PreparedStep(id.clone())) {
        worker_failed(cx, id, &why);
    }
}

#[derive(Debug, Clone, PartialEq)]
struct PrepareStep {
    dir: Place,
    directory: Option<Id>,
    conversation: Option<Place>,
}
impl Work for PrepareStep {
    type Made = Id;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Id, Refusal> {
        let f = outside.files();
        if let Some(id) = self.directory {
            let saved = self.conversation.as_ref().ok_or_else(|| Refusal::new(ErrorCode::NotFound, "No saved conversation for Follow-up"))?;
            let found = f.at(saved, Last::Itself)?;
            if found.real != *saved || !found.is.is_some_and(|t| t.kind == Kind::File && t.size > 0) {
                return Err(Refusal::new(ErrorCode::NotFound, "Pi did not save its conversation for Follow-up"));
            }
            return Ok(id);
        }
        files::folders_above(f, &self.dir).1.map_err(|why| files::not_made("run", &why))?;
        let folder = New::Folder(NewFolder { mode: 0o700, files: vec![] });
        let made = f.make(&self.dir, &folder).map_err(|why| files::not_made("run", &why))?;
        f.make(&self.dir.inside("steps").unwrap(), &folder).map_err(|why| files::not_made("steps", &why))?;
        Ok(made.is.id)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct PreparedStep(RunId);
impl Unasked for PreparedStep {}
impl EngineStep for PreparedStep {
    type Came = Id;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Id, Refusal>) -> Outcome<Done> {
        if let Some(run) = cx.model[Jobs].runs.change(&self.0).filter(|r| r.runs()) {
            run.directory = Some(came?);
            run.owes.clear();
            begin_current_step(cx, &self.0);
        }
        Ok(Done {}.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, said: &Refusal) {
        worker_failed(cx, &self.0, said);
    }
}

/// Starts `run.step` for `run_id`, allocating a fresh job agent token for full jobs and revoking any prior token.
pub fn begin_current_step(cx: &mut Cx<'_>, run_id: &RunId) {
    // Always revoke any previous step's agent token before starting the next step!
    revoke_step_agent(cx, run_id);

    if let Err(why) = start_step(cx, run_id, None) {
        worker_failed(cx, run_id, &why);
    }
}

#[derive(Debug, Clone, PartialEq)]
struct WithLibrary(RunId, usize, GiveRequest);
impl Unasked for WithLibrary {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.model[Jobs].runs.get(&self.0).is_some_and(|r| r.runs() && r.step == self.1 && r.child.is_none() && r.owes.contains(&Owed::Files))
    }
}
impl EngineStep for WithLibrary {
    type Came = Option<Prepared>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        if !self.still(cx) {
            return Ok(Done {}.into());
        }
        start_step(cx, &self.0, Some((self.2, came?)))
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, said: &Refusal) {
        if self.still(cx) {
            worker_failed(cx, &self.0, said);
        }
    }
}

// Repeat all admission and note checks after file work, before granting a job identity.
fn start_step(cx: &mut Cx<'_>, run_id: &RunId, ready: Option<(GiveRequest, Option<Prepared>)>) -> Outcome<Done> {
    let Some(run) = cx.model[Jobs].runs.get(run_id).cloned() else { return Ok(Done {}.into()) };
    if !run.runs() {
        return Ok(Done {}.into());
    }
    if let Some(stop_status) = run.stop {
        admit::ends(cx, run_id, stop_status, "");
        return Ok(Done {}.into());
    }

    // Gate check before every step: note-change beats pause!
    if let Err((status, why)) = admit::may_go_on(cx.model, run_id) {
        admit::ends(cx, run_id, status, why);
        return Ok(Done {}.into());
    }
    let Some((_, note_seen)) = seen(cx.model, &run.job).map(|(p, s)| (p.clone(), s.clone())) else {
        admit::ends(cx, run_id, RunStatus::Failed, "its note disappeared while it ran");
        return Ok(Done {}.into());
    };
    let Some(exec_folder) = note_seen.execution.clone() else {
        admit::ends(cx, run_id, RunStatus::FolderMissing, "the folder that it runs in isn't there");
        return Ok(Done {}.into());
    };
    let note = &note_seen.note;
    let Some(step) = note.steps.get(run.step).cloned() else {
        let final_status = if !run.needs_you.is_empty() { RunStatus::NeedsYou } else { RunStatus::Ok };
        admit::ends(cx, run_id, final_status, "");
        return Ok(Done {}.into());
    };

    // Handoff step: does not launch a child process directly; reads previous step's JSON output.
    if step.kind == StepKind::Handoff {
        let Some(prev) = run.steps.last() else {
            admit::ends(cx, run_id, RunStatus::Failed, "Missing handoff input");
            return Ok(Done {}.into());
        };
        let file = if prev.kind == StepKind::Script { prev.output_file.clone() } else { state::run_dir(cx.model, &run.job, run_id).inside("handoff.json") };
        let Some(file) = file else {
            admit::ends(cx, run_id, RunStatus::Failed, "Missing handoff input");
            return Ok(Done {}.into());
        };
        cx.model[Jobs].runs.change(run_id).unwrap().owes = [Owed::Handoff].into();
        if let Err(why) = cx.begin(on::work(ReadStepOutput { file }), ReadHandoffInput { run: run_id.clone(), prev_kind: prev.kind }) {
            worker_failed(cx, run_id, &why);
        }
        return Ok(Done {}.into());
    }

    let Some(rules) = state::rules(cx.model) else {
        admit::ends(cx, run_id, RunStatus::Failed, "job rules could not be read");
        return Ok(Done {}.into());
    };

    let owner = super::view::places(cx.model).by_folder(&exec_folder);
    let project = match &owner {
        Some(JobOwner::Project(p)) => Some(p.project),
        _ => None,
    };
    let pi = HarnessId::new("pi").expect("Pi");
    let prepared = if step.kind != StepKind::Script && (ready.is_some() || library::managed(cx.model, project, &pi)) {
        let req = GiveRequest {
            harness: pi,
            project,
            folder: exec_folder.clone(),
            account: None,
            // Unlike interactive Pi, For::Nobody inherits no PI_CODING_AGENT_DIR.
            pi_home: cx.model.engine.home().and_then(|home| home.inside(".pi/agent")),
            model: (!note.model.is_empty()).then(|| Line::cleaned(&note.model)),
            is_chat: matches!(owner, Some(JobOwner::Chats(_))),
            is_atlas: false,
            shared_profile: false,
            user_args: if note.access == JobAccess::Read { vec!["--no-mcp".into()] } else { vec![] },
            codex_version: None,
            mcp_problem: None,
            claude_has_managed_mcp: false,
            codex_mcp_server_ids: vec![],
            copilot_mcp_server_ids: vec![],
        };
        let Some((expected, prepared)) = ready else {
            cx.model[Jobs].runs.change(run_id).unwrap().owes = [Owed::Files].into();
            return sessions::prepare_library(cx, req.clone(), WithLibrary(run_id.clone(), run.step, req));
        };
        if expected != req {
            return Err(Refusal::new(ErrorCode::Stale, "The job's library scope changed."));
        }
        prepared
    } else {
        None
    };

    // Allocate a fresh per-step job agent identity for `access: full` so every step gets a fresh token!
    let step_agent = if note.access == JobAccess::Full {
        let agent_id = cx.new_id();
        let origin = Origin::new(StartedBy::User { role: AgentRole::Job, asked: None }, project, Confinement::None, true);
        if let Err(why) = policy::begins(cx, agent_id, origin) {
            admit::ends(cx, run_id, RunStatus::Failed, why.message());
            return Ok(Done {}.into());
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
                    return Ok(Done {}.into());
                }
                let deadline = rem.map(|d| cx.now().mono.after(d));
                (plan, Some(out), Some(conv), deadline)
            }
            Err(why) => {
                if let Some(a) = step_agent {
                    revoke_agent_id(cx, a);
                }
                admit::ends(cx, run_id, RunStatus::Failed, why);
                return Ok(Done {}.into());
            }
        },
        StepKind::Handoff => unreachable!(),
    };

    let owner = Owner::Run(run_id.clone());
    let child = if let Some(prepared) = prepared {
        prepared.pin(cx, &owner, |cx, inputs| {
            let mut plan = plan;
            crate::pi::give_job(&mut plan.spec, inputs)?;
            let child = launch::start(cx, owner.clone(), plan)?;
            Ok((Some(child), child))
        })?
    } else {
        match launch::start(cx, owner, plan) {
            Ok(child) => child,
            Err(why) => {
                if let Some(a) = step_agent {
                    revoke_agent_id(cx, a);
                }
                admit::ends(cx, run_id, RunStatus::Failed, why.message());
                return Ok(Done {}.into());
            }
        }
    };

    let now = cx.now();
    let step_label = if step.name.is_empty() { format!("Step {}", run.step + 1) } else { step.name.clone() };
    let spent = cx.model[Jobs].spending.get(run_id);
    let live = LiveStep { cost_usd: spent.and_then(|s| s.usd).unwrap_or_default(), cost_unknown: spent.is_some_and(|s| s.usd.is_none()), secrets: secrets_of(cx.model, note), ..Default::default() };
    let mut limits = rules.limits;
    limits.run_seconds = agent::effective_run_seconds(note, &limits);
    limits.run_turns = agent::effective_run_turns(note, &limits);
    limits.run_usd = agent::effective_run_usd(note, &limits);

    cx.lasts();
    if let Some(r) = cx.model[Jobs].runs.change(run_id) {
        r.owes.remove(&Owed::Files);
        r.owes.remove(&Owed::Start);
        r.owes.remove(&Owed::NextStep);
        r.child = Some(child);
        r.active = Some(state::Active {
            limits,
            script_env: note.script_env.clone(),
            runs_unchanged: note.runs_unchanged,
            plain: note.is_plain,
            next: note.steps.get(run.step + 1).map(|s| s.kind),
            started: now.mono,
            activity: now.mono,
            deadline: deadline_mono,
            offset: 0,
            pending: String::new(),
            errors: String::new(),
            error_offset: 0,
        });
        if step.kind != StepKind::Script {
            r.answer = None;
        }
        r.agent = step_agent;
        r.step_started_at = Some(now.wall);
        r.same_call = None;
        r.progress = Some(Line::cleaned(&step_label));
        r.steps.push(StepRecord { kind: step.kind, name: step.name, seconds: 0, status: None, output_file: out_file, output_text: None, conversation: conv_file });
    }
    cx.model[Jobs].live_steps.insert(run_id.clone(), live);
    Ok(Done {}.into())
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
    let secrets = step_secrets(cx.model, run_id);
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
                    let spent = cx.model[Jobs].spending.get(&id);
                    let prev_cost = spent.and_then(|s| s.usd).unwrap_or(0.);
                    let prev_unknown = spent.is_some_and(|s| s.usd.is_none());
                    let mut live = LiveStep { cost_usd: prev_cost, cost_unknown: prev_unknown, ..Default::default() };
                    if let Some(active) = run.active {
                        live.stdout_bytes = active.offset;
                        live.stderr_bytes = active.error_offset;
                        live.stderr = active.errors.into_bytes();
                        if run.steps.last().is_some_and(|s| s.kind == StepKind::Script) {
                            live.stdout = active.pending.into_bytes();
                        } else {
                            live.jsonl_buf = active.pending.into_bytes();
                        }
                    }
                    cx.model[Jobs].live_steps.insert(id.clone(), live);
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

fn step_secrets(model: &Model, id: &RunId) -> Secrets {
    let mut secrets = model[Jobs].live_steps.get(id).map(|l| l.secrets.clone()).unwrap_or_default();
    if let Some(active) = model[Jobs].runs.get(id).and_then(|r| r.active.as_ref()) {
        secrets.0.extend(Secrets::new(active.script_env.iter().filter_map(|name| launch::users_have(model, name))).0);
    }
    secrets.with_escapes()
}

/// Only acknowledge the prefix represented by the same store transaction as the parsed events.
pub fn heard_terminal(cx: &mut Cx<'_>, news: &terminal::News) {
    let (child, offset, bytes, errors) = match news {
        terminal::News::StdioRecord { child, record } => {
            let Some(id) = find_run_by_child(cx.model, *child) else { return };
            let confirmed = cx.model[Jobs].runs.get(&id).and_then(|r| r.active.as_ref()).map_or(0, |a| a.offset);
            terminal::confirm_stdio(cx, *child, confirmed.max(record.output_base));
            if record.output_base > confirmed {
                stop_child_with(cx, &id, *child, RunStatus::Failed, "The holder lost unconfirmed output");
            } else if let deckhand_holder_wire::record::Process::Ended { out_end, .. } = record.process
                && out_end > script::STREAM_BYTES_MAX
            {
                cx.model[Jobs].live_steps.change(&id).unwrap().stdout_overflow = true;
                stop_child_with(cx, &id, *child, RunStatus::Failed, "output exceeded the 8 MiB per-stream limit");
            }
            return;
        }
        terminal::News::StdioOutput { child, offset, bytes } => (*child, *offset, bytes, false),
        terminal::News::StdioErrors { child, offset, bytes } => (*child, *offset, bytes, true),
        _ => return,
    };
    let Some(id) = find_run_by_child(cx.model, child) else { return };
    let secrets = step_secrets(cx.model, &id);
    let now = cx.now().mono;
    let jobs = &mut cx.model[Jobs];
    let Some(run) = jobs.runs.change(&id) else { return };
    let Some(active) = run.active.as_mut() else {
        if !errors {
            terminal::confirm_stdio(cx, child, offset + bytes.len() as u64);
        }
        return;
    };
    let Some(live) = jobs.live_steps.change(&id) else { return };
    let end = offset + bytes.len() as u64;
    let at = if errors { live.stderr_bytes } else { live.stdout_bytes };
    if end <= at {
        return;
    }
    let fresh = &bytes[at.saturating_sub(offset) as usize..];
    active.activity = now;
    let mut lines = Vec::new();
    let over = end > script::STREAM_BYTES_MAX || (!errors && live.stdout_overflow);
    if errors {
        live.stderr_bytes = end;
        live.stderr_overflow = over;
        active.error_offset = end;
        if !over {
            live.stderr.extend_from_slice(fresh);
            let (text, held) = secrets.checkpoint(&live.stderr);
            active.error_offset -= held as u64;
            agent::set_live_output(run, &secrets, &text);
            let start = text.floor_char_boundary(text.len().saturating_sub(16 * 1024));
            run.active.as_mut().unwrap().errors = text[start..].into();
        }
    } else {
        live.stdout_bytes = end;
        live.stdout_overflow = over;
        let script = run.steps.last().unwrap().kind == StepKind::Script;
        let held = if over {
            0
        } else {
            let pending = if script { &mut live.stdout } else { &mut live.jsonl_buf };
            pending.extend_from_slice(fresh);
            if !script && let Some(pos) = pending.iter().rposition(|b| *b == b'\n') {
                lines = String::from_utf8_lossy(&pending[..=pos]).lines().filter_map(agent::parse_pi_line).collect();
                pending.drain(..=pos);
            }
            let (text, held) = secrets.checkpoint(pending);
            active.pending = text;
            held
        };
        active.offset = end - held as u64;
        let confirm = active.offset;
        if script && !over {
            let text = active.pending.clone();
            agent::set_live_output(run, &secrets, &text);
        }
        terminal::confirm_stdio(cx, child, confirm);
    }
    if over && cx.model[Jobs].runs.get(&id).unwrap().stop.is_none() {
        stop_child_with(cx, &id, child, RunStatus::Failed, "output exceeded the 8 MiB per-stream limit");
    }
    for ev in lines {
        handle_pi_event(cx, &id, child, &secrets, ev);
    }
}

fn find_run_by_child(model: &Model, child: ChildKey) -> Option<RunId> {
    model[Jobs].runs.iter().find(|(_, r)| r.runs() && r.child == Some(child)).map(|(id, _)| id.clone())
}

/// Processes one parsed Pi JSONL event: loop detection, turn limit, cost charging & limit, and answer extraction.
fn handle_pi_event(cx: &mut Cx<'_>, run_id: &RunId, child: ChildKey, secrets: &Secrets, ev: agent::PiEvent) {
    let Some(limits) = cx.model[Jobs].runs.get(run_id).and_then(|r| r.active.as_ref()).map(|a| a.limits.clone()) else { return };
    match ev {
        agent::PiEvent::ToolStart { canonical_key, tool } => {
            let canonical_key = hash_of(&canonical_key).to_string();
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
            let max_turns = limits.run_turns;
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
            let max_usd = limits.run_usd;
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
    if let Some(active) = cx.model[Jobs].runs.change(&run_id).and_then(|r| r.active.as_mut()) {
        active.activity = now_mono;
    }
    let secrets = step_secrets(cx.model, &run_id);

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
    let secrets = step_secrets(cx.model, run_id);

    // Flush any remaining partial Pi JSONL line before tearing down.
    let trailing_line = cx.model[Jobs].live_steps.change(run_id).and_then(|live| {
        if live.jsonl_buf.is_empty() {
            None
        } else {
            let bytes = std::mem::take(&mut live.jsonl_buf);
            Some(String::from_utf8_lossy(&bytes).into_owned())
        }
    });
    if let Some(line) = trailing_line
        && let Some(ev) = agent::parse_pi_line(&line)
    {
        handle_pi_event(cx, run_id, child, &secrets, ev);
    }

    // Revoke step token and release child BEFORE deciding next step!
    revoke_step_agent(cx, run_id);
    launch::let_go(cx, child);

    let live = cx.model[Jobs].live_steps.remove(run_id);

    // Re-check 8 MiB per-stream limit AGAIN after exit!
    let stream_over = live.as_ref().is_some_and(|l| script::stream_exceeded(l.stdout_bytes, l.stdout_overflow) || script::stream_exceeded(l.stderr_bytes, l.stderr_overflow));

    let Some(run) = cx.model[Jobs].runs.get(run_id).cloned() else { return };
    let (Some(active), Some(step)) = (&run.active, run.steps.last()) else {
        return admit::ends(cx, run_id, RunStatus::Unknown, "Missing saved step");
    };

    let elapsed_ms = cx.now().mono.since(active.started).as_millis() as u64;
    let step_secs = (elapsed_ms / 1000) as u32;
    // Update cumulative Pi time (Prompt/FollowUp ONLY — never scripts!) and step record.
    if let Some(r) = cx.model[Jobs].runs.change(run_id) {
        r.child = None;
        r.active = None;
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
        admit::ends(cx, run_id, stop_status, why);
        return;
    }

    if stream_over {
        if let Some(r) = cx.model[Jobs].runs.change(run_id)
            && let Some(rec) = r.steps.last_mut()
        {
            rec.status = Some(RunStatus::Failed);
        }
        admit::ends(cx, run_id, RunStatus::Failed, "output exceeded the 8 MiB per-stream limit");
        return;
    }

    let ok_exit = exit == Some(Exit::Code(0));
    let raw_stdout = live.as_ref().map_or(&[][..], |l| l.stdout.as_slice());
    let raw_stderr = live.as_ref().map_or(&[][..], |l| l.stderr.as_slice());
    let stderr_tail = if raw_stderr.is_empty() {
        String::new()
    } else {
        let text = String::from_utf8_lossy(raw_stderr);
        script::redact_and_cut(&secrets, text.trim(), 400)
    };

    let script = step.kind == StepKind::Script;
    if !ok_exit {
        let status = if script { RunStatus::CheckFailed } else { RunStatus::Failed };
        let why = if stderr_tail.is_empty() { format!("{} exited with {exit:?}", if script { "script" } else { "agent" }) } else { stderr_tail };
        return finish_step(cx, run_id, status, &why);
    }
    let last = active.next.is_none();
    let mut final_status = last.then_some(RunStatus::Ok);
    let output = if script {
        let raw = String::from_utf8_lossy(raw_stdout);
        if raw.trim().is_empty() || script::is_empty_json_array(raw.trim()) {
            return finish_step(cx, run_id, RunStatus::Quiet, "The script produced no items");
        }
        if run.step == 0 {
            let key = if step.name.is_empty() { "step-1".into() } else { step.name.to_ascii_lowercase() };
            let prev = cx.model[Jobs].jobs.get(&run.job).and_then(|j| j.script_baselines.get(&key));
            match script::evaluate_first_script(raw_stdout, &secrets, prev, active.runs_unchanged) {
                script::Suppression::Quiet => return finish_step(cx, run_id, RunStatus::Quiet, "The script produced no items"),
                script::Suppression::Unchanged { explanation } => return finish_step(cx, run_id, RunStatus::Unchanged, explanation.as_deref().unwrap_or("The script output was unchanged")),
                script::Suppression::Changed { baseline, .. } => cx.model[Jobs].runs.change(run_id).unwrap().baseline_pending = Some((key, baseline)),
            }
        }
        let clean = secrets.hide(&raw);
        if last {
            cx.model[Jobs].runs.change(run_id).unwrap().answer = Some(clean.trim().into());
        }
        clean
    } else {
        if !run.needs_you.is_empty() && !(active.plain && active.next == Some(StepKind::Handoff)) {
            final_status = Some(RunStatus::NeedsYou);
        }
        run.answer.unwrap_or_default()
    };
    let r = cx.model[Jobs].runs.change(run_id).unwrap();
    r.owes = [Owed::Files].into();
    let work = WriteStepOutput { file: step.output_file.clone().unwrap(), bytes: output.into_bytes(), fallback: !script };
    if let Err(why) = cx.begin(on::work(work), WroteStepOutput { run: run_id.clone(), final_status }) {
        worker_failed(cx, run_id, &why);
    }
}

fn finish_step(cx: &mut Cx<'_>, run_id: &RunId, status: RunStatus, why: &str) {
    cx.model[Jobs].runs.change(run_id).unwrap().steps.last_mut().unwrap().status = Some(status);
    admit::ends(cx, run_id, status, why);
}

#[derive(Debug, Clone, PartialEq)]
struct WriteStepOutput {
    file: Place,
    bytes: Vec<u8>,
    fallback: bool,
}
impl Work for WriteStepOutput {
    type Made = ();
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        let f = outside.files();
        if self.fallback
            && let Some(existing) = f.at(&self.file, Last::Itself)?.is
        {
            if existing.kind == Kind::File {
                return Ok(());
            }
            return Err(Refusal::new(ErrorCode::WrongKind, "Step output isn't a file"));
        }
        handoff::write_job_file(f, self.file, self.bytes)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct WroteStepOutput {
    run: RunId,
    final_status: Option<RunStatus>,
}
impl Unasked for WroteStepOutput {}
impl EngineStep for WroteStepOutput {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        came?;
        if let Some(run) = cx.model[Jobs].runs.change(&self.run).filter(|r| r.runs()) {
            if let Some(status) = self.final_status {
                finish_step(cx, &self.run, status, "");
            } else {
                run.steps.last_mut().unwrap().status = Some(RunStatus::Ok);
                run.step += 1;
                run.owes = [Owed::NextStep].into();
                cx.lasts();
            }
        }
        Ok(Done {}.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, said: &Refusal) {
        worker_failed(cx, &self.run, said);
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
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, said: &Refusal) {
        worker_failed(cx, &self.run, said);
    }
    type Came = Option<String>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Option<String>, Refusal>) -> Outcome<Done> {
        let Some(run) = cx.model[Jobs].runs.get(&self.run).cloned() else { return Ok(Done {}.into()) };
        if !run.runs() {
            return Ok(Done {}.into());
        }
        if let Err((status, why)) = admit::may_go_on(cx.model, &self.run) {
            admit::ends(cx, &self.run, status, why);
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
