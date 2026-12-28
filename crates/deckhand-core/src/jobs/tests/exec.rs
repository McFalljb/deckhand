//! J3 execution engine tests: script & Pi runners, fresh per-step tokens, secret redaction before cutting,
//! single-pass substitution, first-script suppression, Prompt/Follow-up conversations, money/turns/time limits,
//! safety stops (loop, stall beats timeout, refused commands reset stall, unattended dedup), and crash/disk-full recovery.

use std::{collections::BTreeMap, time::Duration};

use deckhand_holder_wire::{ChildKey, record::Step as HolderStep};
use deckhand_protocol::{
    command::automation::{JobPause, JobReport, JobRuns, JobSetLimits, RunStatus},
    error::ErrorCode,
    hello::{Client, ProgramHello},
    message::{ClientMessage, CoreMessage, EventsSubscribe, Happened},
    text::Secret,
    view::ViewName,
    which::{OneJob, OrAll},
};
use proptest::prelude::*;

use super::{
    super::{
        Jobs, Secrets,
        agent::{effective_run_seconds, effective_run_turns, effective_run_usd},
        note::Note,
        script::{redact_and_cut, substitute_once},
        state::{self, Limits, Owed},
    },
    SECRET, by_day,
    desk::{NO_LIMITS, Room, id},
};
use crate::{
    engine::{
        io::{Peer, ProcessId},
        testing::{Ends, Someone, holder::Asked, program},
    },
    workspace::testing::files,
};

const LOOK: Duration = Duration::from_secs(11);

/// Attaches the scripted holder to `room` so real `launch::start` executes steps.
fn with_holder() -> Room {
    let mut room = Room::new();
    room.desk.attaches();
    room
}

/// Drains holder spawns, starts the newly spawned child, and returns its `(ChildKey, Launch)`.
fn spawn_and_start(room: &mut Room) -> (ChildKey, deckhand_holder_wire::launch::Launch) {
    room.passes(Duration::from_millis(10));
    let mut spawned = None;
    room.desk.holder(|h| {
        let mut out = h.reads_all();
        if let Some(&key) = h.starting().first() {
            out.push(h.starts(key));
            spawned = Some((key, h.launch(key)));
        }
        out
    });
    room.passes(Duration::ZERO);
    spawned.unwrap_or_else(|| {
        panic!(
            "expected a spawned child on the holder; runs={:?}",
            room.desk.model()[Jobs].runs.iter().map(|(id, r)| (id.to_string(), r.phase.clone(), r.step, r.owes.clone(), r.headline.clone())).collect::<Vec<_>>()
        )
    })
}

fn child_pid(room: &Room, child: ChildKey) -> ProcessId {
    room.desk.there.0.borrow().holder.ran.iter().find(|r| r.key == child).expect("child pid").id()
}

fn connect_with_token(room: &mut Room, pid: ProcessId, tok: &str) -> Result<Someone, deckhand_protocol::error::Refusal> {
    room.desk.opens(Peer::Program { line: vec![pid], ours: None }, Client::Program(ProgramHello { token: Secret::new(tok.to_owned()) }))
}

/// Sends stdout bytes for `child`, drains confirm frames, and advances zero time.
fn send_stdout(room: &mut Room, child: ChildKey, data: &[u8]) {
    room.desk.holder(|h| {
        h.prints(child, data);
        let mut frames = h.sends(child);
        frames.extend(h.reads_all());
        frames
    });
    room.passes(Duration::ZERO);
}

/// Sends stderr bytes for `child` at `offset`.
fn send_stderr(room: &mut Room, child: ChildKey, offset: u64, data: &[u8]) {
    room.desk.holder(|h| h.sends_err(child, offset, data));
    room.passes(Duration::ZERO);
}

/// Ends `child` with exit code `code` and drains holder release frames.
fn exit_child(room: &mut Room, child: ChildKey, code: Option<i32>) {
    room.desk.holder(|h| {
        let mut frames = vec![h.ends(child, code)];
        frames.extend(h.reads_all());
        frames
    });
    room.passes(Duration::ZERO);
    room.desk.holder(|h| h.reads_all());
    room.passes(Duration::ZERO);
}

fn pi_assistant(text: &str, cost: Option<f64>, tokens: u64) -> String {
    let usage = match cost {
        Some(c) => serde_json::json!({ "cost": { "total": c }, "totalTokens": tokens }),
        None => serde_json::json!({ "totalTokens": tokens }),
    };
    let line = serde_json::json!({
        "type": "message_end",
        "message": {
            "role": "assistant",
            "usage": usage,
            "content": [{ "type": "text", "text": text }]
        }
    });
    format!("{line}\n")
}

fn pi_turn_end() -> String {
    "{\"type\":\"turn_end\"}\n".into()
}

fn pi_tool_start(name: &str, args: serde_json::Value) -> String {
    let line = serde_json::json!({
        "type": "tool_execution_start",
        "toolName": name,
        "args": args
    });
    format!("{line}\n")
}

fn env_of(launch: &deckhand_holder_wire::launch::Launch, key: &str) -> Option<String> {
    let prefix = format!("{key}=");
    launch.env.iter().find_map(|entry| entry.strip_prefix(&prefix).map(ToOwned::to_owned))
}

#[test]
fn script_runs_with_env_redaction_substitution_and_stream_caps() {
    // 1. Script env vars, raw shell text (NO `{...}` substitution), secret redaction before cutting, and confirm_stdio.
    let mut room = with_holder();
    room.has(
        "s1",
        "---\nid: s1\nenabled: true\nschedule: manual\nfolder: /w/site\nscript_env: [GH_TOKEN]\nscript_timeout: 45s\n---\n# s1\n\n## Script\n```sh\necho \"{script_output}\" \"$GH_TOKEN\"\n```\n",
    );
    room.passes(LOOK);
    let run_id = room.runs_now("s1").unwrap().run.unwrap();
    let (child, launch) = spawn_and_start(&mut room);
    // Shell text must NEVER undergo `{...}` substitution!
    assert_eq!(launch.argv, ["/bin/sh", "-c", "echo \"{script_output}\" \"$GH_TOKEN\""]);
    assert_eq!(env_of(&launch, "DECKHAND_JOB").as_deref(), Some("s1"));
    assert_eq!(env_of(&launch, "DECKHAND_RUN").as_deref(), Some(run_id.to_string().as_str()));
    assert!(env_of(&launch, "DECKHAND_RUN_DIR").is_some());
    assert!(env_of(&launch, "DECKHAND_STEPS_DIR").is_some());
    assert_eq!(env_of(&launch, "GH_TOKEN").as_deref(), Some(SECRET));
    // Read-only job gets NO control token.
    assert!(env_of(&launch, "DECKHAND_TOKEN").is_none());

    // Emit output containing the secret near the cut boundary -> secret MUST be hidden BEFORE cutting!
    let secret_payload = format!("prefix {} suffix\n", SECRET);
    send_stdout(&mut room, child, secret_payload.as_bytes());
    // Holder received confirm_stdio for the stdout bytes.
    assert!(room.desk.there.0.borrow().holder.confirms.contains(&(child, secret_payload.len() as u64)));
    // Live output never contains the secret.
    let live = room.row("s1").current.unwrap().output.unwrap();
    assert!(!live.as_str().contains(SECRET), "secret leaked in live output: {live}");

    exit_child(&mut room, child, Some(0));
    assert_eq!(room.ended("s1"), [RunStatus::Ok]);
    let rep = room.asks(JobReport { job: id("s1"), run: Some(run_id.clone()) }).unwrap();
    assert!(!rep.text.as_str().contains(SECRET), "secret leaked in report: {}", rep.text);

    // 2. Custom script_timeout (45s) fires before default 5m.
    let run2 = room.runs_now("s1").unwrap().run.unwrap();
    let (child2, _) = spawn_and_start(&mut room);
    room.passes(Duration::from_secs(46));
    assert_eq!(room.desk.model()[Jobs].runs.get(&run2).unwrap().stop, Some(RunStatus::Timeout));
    exit_child(&mut room, child2, None);
    assert_eq!(room.ended("s1").last(), Some(&RunStatus::Timeout));

    // 3. 8 MiB per-stream cap checked during streaming (stderr independent of stdout).
    room.has("cap", "---\nid: cap\nenabled: true\nschedule: manual\nfolder: /w/site\n---\n# cap\n\n## Script\n```sh\nyes\n```\n");
    room.passes(LOOK);
    let cap_run = room.runs_now("cap").unwrap().run.unwrap();
    let (cap_child, _) = spawn_and_start(&mut room);
    send_stderr(&mut room, cap_child, 4 * 1024 * 1024, b"half-way\n");
    assert_eq!(room.desk.model()[Jobs].runs.get(&cap_run).unwrap().stop, None);
    send_stderr(&mut room, cap_child, 8 * 1024 * 1024, b"over-limit\n");
    assert_eq!(room.desk.model()[Jobs].runs.get(&cap_run).unwrap().stop, Some(RunStatus::Failed));
    exit_child(&mut room, cap_child, Some(0));
    assert_eq!(room.ended("cap"), [RunStatus::Failed]);

    // 4. 8 MiB per-stream cap re-checked AFTER exit via StdioRecord (`out_end > 8 MiB`).
    let cap_run2 = room.runs_now("cap").unwrap().run.unwrap();
    let (cap_child2, _) = spawn_and_start(&mut room);
    room.desk.holder(|h| {
        // Print > 8 MiB on holder and exit immediately without streaming all chunks first.
        let over = vec![b'x'; 8 * 1024 * 1024 + 32];
        h.prints(cap_child2, &over);
        vec![h.ends(cap_child2, Some(0))]
    });
    assert_eq!(room.desk.model()[Jobs].runs.get(&cap_run2).unwrap().stop, Some(RunStatus::Failed));
    room.desk.holder(|h| h.sends(cap_child2));
    room.passes(Duration::ZERO);
    assert_eq!(room.desk.model()[Jobs].runs.get(&cap_run2).unwrap().phase.status(), Some(RunStatus::Failed));
}

#[test]
fn first_script_suppression_quiet_unchanged_reorder_and_baseline() {
    let mut room = with_holder();
    room.has("watch", "---\nid: watch\nenabled: true\nschedule: manual\nfolder: /w/site\nrun_agent: always\n---\n# watch\n\n## Script\n```sh\ncheck\n```\n\n## Prompt\nRead {script_output}\n");
    room.passes(LOOK);

    // Empty and `[]` are Quiet EVEN WITH `run_agent: always`, and never start Pi.
    for empty in ["", "   \n", "[]\n", " [ ] \n"] {
        let r = room.runs_now("watch").unwrap().run.unwrap();
        let (child, _) = spawn_and_start(&mut room);
        send_stdout(&mut room, child, empty.as_bytes());
        exit_child(&mut room, child, Some(0));
        assert_eq!(room.desk.model()[Jobs].runs.get(&r).unwrap().phase.status(), Some(RunStatus::Quiet), "for {empty:?}");
    }

    // Now test normal suppression (`run_agent: changed`, default).
    room.has("sup", "---\nid: sup\nenabled: true\nschedule: manual\nfolder: /w/site\n---\n# sup\n\n## Script\n```sh\ncheck\n```\n\n## Prompt\nRead {script_output}\n");
    room.passes(LOOK);

    // Run 1: script emits "alpha\nbeta\n", Pi FAILS -> baseline MUST NOT advance!
    let r1 = room.runs_now("sup").unwrap().run.unwrap();
    let (s1, _) = spawn_and_start(&mut room);
    send_stdout(&mut room, s1, b"alpha\nbeta\n");
    exit_child(&mut room, s1, Some(0));
    let (p1, p1_launch) = spawn_and_start(&mut room);
    assert!(p1_launch.argv.last().unwrap().contains("step-1.out"), "prompt must substitute {{script_output}}: {:?}", p1_launch.argv);
    exit_child(&mut room, p1, Some(1));
    assert_eq!(room.desk.model()[Jobs].runs.get(&r1).unwrap().phase.status(), Some(RunStatus::Failed));
    assert!(room.desk.model()[Jobs].jobs.get(&id("sup")).unwrap().script_baselines.is_empty());

    // Run 2: same output "alpha\nbeta\n" STILL runs Pi (because Run 1 failed), Pi succeeds -> baseline advances!
    let r2 = room.runs_now("sup").unwrap().run.unwrap();
    let (s2, _) = spawn_and_start(&mut room);
    send_stdout(&mut room, s2, b"alpha\nbeta\n");
    exit_child(&mut room, s2, Some(0));
    let (p2, _) = spawn_and_start(&mut room);
    send_stdout(&mut room, p2, pi_assistant("Handled alpha and beta", Some(0.05), 100).as_bytes());
    exit_child(&mut room, p2, Some(0));
    assert_eq!(room.desk.model()[Jobs].runs.get(&r2).unwrap().phase.status(), Some(RunStatus::Ok));
    assert!(!room.desk.model()[Jobs].jobs.get(&id("sup")).unwrap().script_baselines.is_empty());

    // Run 3: exact identical output -> Unchanged, NO Pi launched!
    let r3 = room.runs_now("sup").unwrap().run.unwrap();
    let (s3, _) = spawn_and_start(&mut room);
    send_stdout(&mut room, s3, b"alpha\nbeta\n");
    exit_child(&mut room, s3, Some(0));
    assert_eq!(room.desk.model()[Jobs].runs.get(&r3).unwrap().phase.status(), Some(RunStatus::Unchanged));

    // Run 4: reorder + repeat only ("beta\nalpha\nalpha\n") -> Unchanged WITH explanation!
    let r4 = room.runs_now("sup").unwrap().run.unwrap();
    let (s4, _) = spawn_and_start(&mut room);
    send_stdout(&mut room, s4, b"beta\nalpha\nalpha\n");
    exit_child(&mut room, s4, Some(0));
    let run4 = room.desk.model()[Jobs].runs.get(&r4).unwrap();
    assert_eq!(run4.phase.status(), Some(RunStatus::Unchanged));
    let why4 = run4.headline.as_ref().unwrap().as_str();
    assert!(why4.contains("order") || why4.contains("repeats"), "expected reorder/repeat explanation, got: {why4}");

    // Script AFTER Pi (`Prompt -> Script`) NEVER suppresses unchanged!
    room.has("afterpi", "---\nid: afterpi\nenabled: true\nschedule: manual\nfolder: /w/site\n---\n# afterpi\n\n## Prompt: plan\nPlan it.\n\n## Script: verify\n```sh\necho same\n```\n");
    room.passes(LOOK);
    for _ in 0..2 {
        let r = room.runs_now("afterpi").unwrap().run.unwrap();
        let (p, _) = spawn_and_start(&mut room);
        send_stdout(&mut room, p, pi_assistant("planned", Some(0.01), 10).as_bytes());
        exit_child(&mut room, p, Some(0));
        let (s, _) = spawn_and_start(&mut room);
        send_stdout(&mut room, s, b"same\n");
        exit_child(&mut room, s, Some(0));
        assert_eq!(room.desk.model()[Jobs].runs.get(&r).unwrap().phase.status(), Some(RunStatus::Ok));
    }
}

#[test]
fn full_job_gets_fresh_token_per_step_revoked_between_steps_and_on_failed_launch() {
    let mut room = with_holder();
    room.has("full", "---\nid: full\nenabled: true\nschedule: manual\nfolder: /w/site\naccess: full\n---\n# full\n\n## Script\n```sh\necho go\n```\n\n## Prompt\nDo {script_output}\n");
    room.passes(LOOK);

    let run_id = room.runs_now("full").unwrap().run.unwrap();
    let (c1, l1) = spawn_and_start(&mut room);
    let pid1 = child_pid(&room, c1);
    let agent1 = room.desk.model()[Jobs].runs.get(&run_id).unwrap().agent.expect("script step of full job gets fresh agent");
    let tok1 = env_of(&l1, "DECKHAND_TOKEN").expect("full script step gets fresh token");
    assert!(crate::policy::origin(room.desk.model(), &agent1).is_some(), "step 0 agent origin must exist while running");
    let mut link1 = connect_with_token(&mut room, pid1, &tok1).expect("step 0 token must authenticate while step 0 runs");
    room.desk.asks(&mut link1, deckhand_protocol::command::automation::JobList { job: None, unread_only: None });
    assert!(!room.desk.hears(&mut link1).is_empty(), "step 0 link must work while step 0 runs");

    send_stdout(&mut room, c1, b"work item\n");
    exit_child(&mut room, c1, Some(0));
    // Step 0's token & policy origin are REVOKED before Step 1 starts (existing open link is dropped too)!
    let (c2, l2) = spawn_and_start(&mut room);
    let pid2 = child_pid(&room, c2);
    let agent2 = room.desk.model()[Jobs].runs.get(&run_id).unwrap().agent.expect("prompt step gets fresh agent");
    let tok2 = env_of(&l2, "DECKHAND_TOKEN").expect("full prompt step gets fresh token");
    assert_ne!(agent1, agent2, "every step must get a fresh agent identity");
    assert_ne!(tok1, tok2, "every step must get a fresh token");
    assert!(crate::policy::origin(room.desk.model(), &agent1).is_none(), "step 0 agent origin must be forgotten before step 1");
    assert!(connect_with_token(&mut room, pid1, &tok1).is_err(), "step 0 token must be revoked before step 1");
    let mut link2 = connect_with_token(&mut room, pid2, &tok2).expect("step 1 token must authenticate while step 1 runs");
    room.desk.asks(&mut link2, deckhand_protocol::command::automation::JobList { job: None, unread_only: None });
    assert!(!room.desk.hears(&mut link2).is_empty(), "step 1 link must work while step 1 runs");

    send_stdout(&mut room, c2, pi_assistant("done", Some(0.02), 50).as_bytes());
    exit_child(&mut room, c2, Some(0));
    assert!(crate::policy::origin(room.desk.model(), &agent2).is_none(), "step 1 agent origin must be forgotten at end");
    assert!(connect_with_token(&mut room, pid2, &tok2).is_err(), "step 1 token must be revoked at end");

    // Failed launch ALSO revokes the fresh token & forgets its agent origin immediately!
    let run2 = room.runs_now("full").unwrap().run.unwrap();
    room.passes(Duration::from_millis(10));
    let agent_failed = room.desk.model()[Jobs].runs.get(&run2).unwrap().agent.expect("failed launch allocated fresh agent");
    assert!(crate::policy::origin(room.desk.model(), &agent_failed).is_some());
    let mut tok_failed = None;
    room.desk.holder(|h| {
        let mut out = h.reads_all();
        let key = h.starting()[0];
        tok_failed = env_of(&h.launch(key), "DECKHAND_TOKEN");
        out.push(h.fails(key, HolderStep::Program, 2));
        out
    });
    room.passes(Duration::from_millis(10));
    let tok_failed = tok_failed.expect("failed launch had a token");
    assert_eq!(room.desk.model()[Jobs].runs.get(&run2).unwrap().phase.status(), Some(RunStatus::Failed));
    assert!(crate::policy::origin(room.desk.model(), &agent_failed).is_none(), "failed launch agent origin must be forgotten");
    assert!(connect_with_token(&mut room, program(999), &tok_failed).is_err(), "failed launch token must be revoked");

    // Read-only Pi step passes `--tools read,grep,find,ls` and gets NO token.
    room.has("ro", "---\nid: ro\nenabled: true\nschedule: manual\nfolder: /w/site\naccess: read\n---\n# ro\n\n## Prompt\nLook.\n");
    room.passes(LOOK);
    room.runs_now("ro").unwrap();
    let (rc, rl) = spawn_and_start(&mut room);
    assert!(rl.argv.windows(2).any(|w| w == ["--tools", "read,grep,find,ls"]), "read-only Pi argv: {:?}", rl.argv);
    assert!(env_of(&rl, "DECKHAND_TOKEN").is_none());
    exit_child(&mut room, rc, Some(0));
}

#[test]
fn prompt_followup_conversation_fallback_and_needs_you_gate() {
    let mut room = with_holder();
    // Named steps: Prompt: a -> Follow-up: b.
    room.has("pipe", "---\nid: pipe\nenabled: true\nschedule: manual\nfolder: /w/site\n---\n# pipe\n\n## Prompt: a\nFirst.\n\n## Follow-up: b\nContinue from {prev} and {a} -> {out}\n");
    room.passes(LOOK);
    let r = room.runs_now("pipe").unwrap().run.unwrap();
    let (c1, l1) = spawn_and_start(&mut room);
    let sess_pos = l1.argv.iter().position(|a| a == "--session").unwrap();
    let session_path = l1.argv[sess_pos + 1].clone();
    assert!(!l1.argv.contains(&"--continue".to_string()));
    files(&room.desk).put(&session_path, b"{}\n");
    // Pi does NOT write {out} itself; answer fallback populates {out} on disk for non-handoff next step!
    send_stdout(&mut room, c1, pi_assistant("step-a answer", Some(0.01), 20).as_bytes());
    exit_child(&mut room, c1, Some(0));

    let (c2, l2) = spawn_and_start(&mut room);
    let sess_pos2 = l2.argv.iter().position(|a| a == "--session").unwrap();
    assert_eq!(l2.argv[sess_pos2 + 1], session_path, "Follow-up must reuse preceding Prompt's saved conversation");
    assert!(l2.argv.contains(&"--continue".to_string()));
    let prompt2 = l2.argv.last().unwrap();
    assert!(prompt2.contains("a.out") && prompt2.contains("b.out"), "prompt2: {prompt2}");
    // Verify fallback wrote step-a's answer to a.out on disk!
    let a_out = room.desk.model()[Jobs].runs.get(&r).unwrap().steps[0].output_file.clone().unwrap();
    assert_eq!(String::from_utf8(files(&room.desk).get(a_out.path().to_str().unwrap()).unwrap()).unwrap(), "step-a answer");
    send_stdout(&mut room, c2, pi_assistant("step-b answer", Some(0.01), 20).as_bytes());
    exit_child(&mut room, c2, Some(0));
    assert_eq!(room.desk.model()[Jobs].runs.get(&r).unwrap().phase.status(), Some(RunStatus::Ok));

    let missing = room.runs_now("pipe").unwrap().run.unwrap();
    let (child, _) = spawn_and_start(&mut room);
    send_stdout(&mut room, child, pi_assistant("No conversation", None, 1).as_bytes());
    exit_child(&mut room, child, Some(0));
    let failed = room.desk.model()[Jobs].runs.get(&missing).unwrap();
    assert_eq!(failed.phase.status(), Some(RunStatus::Failed));
    assert_eq!(failed.steps.len(), 1);

    // `Needs you` stops later named steps (`Prompt: a -> Follow-up: b`).
    let r_ny = room.runs_now("pipe").unwrap().run.unwrap();
    let (c1, _) = spawn_and_start(&mut room);
    send_stdout(&mut room, c1, pi_assistant("Done.\n\n## Needs you\n- Please approve deploy\n", Some(0.01), 20).as_bytes());
    exit_child(&mut room, c1, Some(0));
    assert_eq!(room.desk.model()[Jobs].runs.get(&r_ny).unwrap().phase.status(), Some(RunStatus::NeedsYou));
    assert_eq!(room.desk.model()[Jobs].runs.get(&r_ny).unwrap().steps.len(), 1, "Follow-up must NOT run after Needs you");

    // Legacy plain `Prompt -> Handoff`: `Needs you` does NOT block handoff, AND missing {out} does NOT fall back to prose answer!
    room.has("legacy", "---\nid: legacy\nenabled: true\nschedule: manual\nfolder: /w/site\naccess: full\n---\n# legacy\n\n## Prompt\nFind items.\n\n## Handoff\nFix {key}\n");
    room.passes(LOOK);
    let r_leg = room.runs_now("legacy").unwrap().run.unwrap();
    let (cl, _) = spawn_and_start(&mut room);
    // Prose answer looks like JSON ONLY if erroneously used as fallback, plus has Needs you!
    send_stdout(&mut room, cl, pi_assistant("{\"items\":[]}\n## Needs you\n- Check this\n", Some(0.01), 20).as_bytes());
    exit_child(&mut room, cl, Some(0));
    // Handoff ran (did not stop at Needs you) AND saw NO output file (did NOT fall back to answer!) -> Failed with missing handoff output.
    let leg = room.desk.model()[Jobs].runs.get(&r_leg).unwrap();
    assert_eq!(leg.phase.status(), Some(RunStatus::Failed), "leg={leg:?}");
    assert!(leg.headline.as_ref().unwrap().as_str().contains("JSON input"), "headline: {:?}", leg.headline);
}

#[test]
fn money_turns_time_limits_override_and_cumulative_pi_time() {
    let mut room = with_holder();
    // Global run_usd = $0.10, run_turns = 2, run_seconds = 60.
    // Note overrides HIGHER: max_cost = $0.50, max_turns = 4, timeout = 3m (180s).
    room.limits(JobSetLimits { run_usd: Some(0.10), run_turns: Some(2), run_seconds: Some(60), ..NO_LIMITS });
    room.has(
        "big",
        "---\nid: big\nenabled: true\nschedule: manual\nfolder: /w/site\nmax_cost: $0.50\nmax_turns: 4\ntimeout: 3m\n---\n# big\n\n## Script: prep\n```sh\nsleep 1\n```\n\n## Prompt: one\nGo.\n\n## Follow-up: two\nMore.\n",
    );
    room.passes(LOOK);

    let r1 = room.runs_now("big").unwrap().run.unwrap();
    // Script takes 120s — MUST NOT count toward Pi's 180s cumulative timeout!
    let (sc, _) = spawn_and_start(&mut room);
    room.passes(Duration::from_secs(120));
    send_stdout(&mut room, sc, b"ok\n");
    exit_child(&mut room, sc, Some(0));
    assert_eq!(room.desk.model()[Jobs].runs.get(&r1).unwrap().pi_ms, 0, "script time must not count toward pi_ms");

    // Pi Step 1 spends $0.25 (> global $0.10, < note $0.50!), 2 turns (= global 2, < note 4!), and 100s (> global 60s, < note 180s!).
    let (p1, plan) = spawn_and_start(&mut room);
    files(&room.desk).put(&plan.argv[plan.argv.iter().position(|a| a == "--session").unwrap() + 1], b"{}\n");
    room.passes(Duration::from_secs(100));
    send_stdout(&mut room, p1, format!("{}{}{}", pi_assistant("step1", Some(0.25), 100), pi_turn_end(), pi_turn_end()).as_bytes());
    assert_eq!(room.desk.model()[Jobs].runs.get(&r1).unwrap().stop, None, "positive note limits must override lower global defaults");
    exit_child(&mut room, p1, Some(0));
    assert!(room.desk.model()[Jobs].runs.get(&r1).unwrap().pi_ms >= 100_000);

    // Pi Step 2 has only 80s remaining (180s - 100s). After 81s -> cumulative Timeout!
    let (p2, _) = spawn_and_start(&mut room);
    room.passes(Duration::from_secs(81));
    assert_eq!(room.desk.model()[Jobs].runs.get(&r1).unwrap().stop, Some(RunStatus::Timeout));
    exit_child(&mut room, p2, None);
    assert_eq!(room.desk.model()[Jobs].runs.get(&r1).unwrap().phase.status(), Some(RunStatus::Timeout));

    // Stop at EXACT equality for `max_cost` ($0.50) -> `OverLimit` does NOT increment failure streak!
    let prev_failures = room.desk.model()[Jobs].jobs.get(&id("big")).unwrap().failures;
    let r2 = room.runs_now("big").unwrap().run.unwrap();
    let (sc2, _) = spawn_and_start(&mut room);
    send_stdout(&mut room, sc2, b"changed\n");
    exit_child(&mut room, sc2, Some(0));
    let (p2a, _) = spawn_and_start(&mut room);
    send_stdout(&mut room, p2a, pi_assistant("half", Some(0.50), 200).as_bytes());
    assert_eq!(room.desk.model()[Jobs].runs.get(&r2).unwrap().stop, Some(RunStatus::OverLimit));
    exit_child(&mut room, p2a, None);
    assert_eq!(room.desk.model()[Jobs].runs.get(&r2).unwrap().phase.status(), Some(RunStatus::OverLimit));
    assert_eq!(room.desk.model()[Jobs].jobs.get(&id("big")).unwrap().failures, prev_failures, "OverLimit must not increment failures");

    // Stop at EXACT equality for `max_turns` (4 turns).
    let r3 = room.runs_now("big").unwrap().run.unwrap();
    let (sc3, _) = spawn_and_start(&mut room);
    send_stdout(&mut room, sc3, b"changed2\n");
    exit_child(&mut room, sc3, Some(0));
    let (p3a, _) = spawn_and_start(&mut room);
    send_stdout(&mut room, p3a, format!("{}{}{}{}", pi_turn_end(), pi_turn_end(), pi_turn_end(), pi_turn_end()).as_bytes());
    assert_eq!(room.desk.model()[Jobs].runs.get(&r3).unwrap().stop, Some(RunStatus::OverLimit));
    exit_child(&mut room, p3a, None);
    assert_eq!(room.desk.model()[Jobs].runs.get(&r3).unwrap().phase.status(), Some(RunStatus::OverLimit));
}

#[test]
fn safety_stops_loop_stall_beats_timeout_refused_resets_stall_and_unattended() {
    let mut room = with_holder();
    room.has("safe", "---\nid: safe\nenabled: true\nschedule: manual\nfolder: /w/site\naccess: full\ntimeout: 2m\n---\n# safe\n\n## Prompt\nWork.\n");
    room.passes(LOOK);

    // 1. 5 identical tool + sorted-arguments calls (with keys in different orders!) -> `Looping`.
    let r1 = room.runs_now("safe").unwrap().run.unwrap();
    let (c1, _) = spawn_and_start(&mut room);
    for i in 0..5 {
        let args = if i % 2 == 0 { serde_json::json!({ "b": 2, "a": 1 }) } else { serde_json::json!({ "a": 1, "b": 2 }) };
        send_stdout(&mut room, c1, pi_tool_start("read", args).as_bytes());
    }
    assert_eq!(room.desk.model()[Jobs].runs.get(&r1).unwrap().stop, Some(RunStatus::Looping));
    exit_child(&mut room, c1, None);
    assert_eq!(room.desk.model()[Jobs].runs.get(&r1).unwrap().phase.status(), Some(RunStatus::Looping));

    // 2. Stall beats Timeout at the exact same moment (both 120s)!
    room.limits(JobSetLimits { silent_seconds: Some(120), run_seconds: Some(120), ..NO_LIMITS });
    let r2 = room.runs_now("safe").unwrap().run.unwrap();
    let (c2, _) = spawn_and_start(&mut room);
    room.passes(Duration::from_secs(120));
    assert_eq!(room.desk.model()[Jobs].runs.get(&r2).unwrap().stop, Some(RunStatus::Stalled), "stall must beat timeout at same instant");
    exit_child(&mut room, c2, None);
    assert_eq!(room.desk.model()[Jobs].runs.get(&r2).unwrap().phase.status(), Some(RunStatus::Stalled));

    // 3. Refused command from job agent STILL resets the stall clock!
    room.limits(JobSetLimits { silent_seconds: Some(60), run_seconds: Some(300), failures: Some(10), ..NO_LIMITS });
    room.has("refused", "---\nid: refused\nenabled: true\nschedule: manual\nfolder: /w/site\naccess: full\ntimeout: 5m\n---\n# refused\n\n## Prompt\nWork.\n");
    room.passes(LOOK);
    let r3 = room.runs_now("refused").unwrap().run.unwrap();
    let (c3, l3) = spawn_and_start(&mut room);
    let pid3 = child_pid(&room, c3);
    let tok3 = env_of(&l3, "DECKHAND_TOKEN").unwrap();
    let mut job_client = connect_with_token(&mut room, pid3, &tok3).unwrap();
    // Advance 45s (< 60s stall), then send a forbidden job command (`JobSetLimits`) -> refused, MUST reset stall clock!
    room.passes(Duration::from_secs(45));
    let refusal = room.asked(&mut job_client, JobSetLimits { run_usd: Some(99.), ..NO_LIMITS }).unwrap_err();
    assert_eq!(refusal.code(), ErrorCode::UserOnly);
    // Advance another 45s (90s total since start, but only 45s since refused command!) -> NOT stalled!
    room.passes(Duration::from_secs(45));
    assert_eq!(room.desk.model()[Jobs].runs.get(&r3).unwrap().stop, None, "refused command must reset stall clock");
    // Advance 20s more (65s since last activity) -> NOW stalls!
    room.passes(Duration::from_secs(20));
    assert_eq!(room.desk.model()[Jobs].runs.get(&r3).unwrap().stop, Some(RunStatus::Stalled));
    exit_child(&mut room, c3, None);

    // 4. `ErrorCode::Unattended` questions are deduplicated and capped at 20.
    let r4 = room.runs_now("refused").unwrap().run.unwrap();
    let (c4, _) = spawn_and_start(&mut room);
    let agent4 = room.desk.model()[Jobs].runs.get(&r4).unwrap().agent.unwrap();
    room.desk.does(|cx| {
        for i in 0..25 {
            // Send each message twice to verify dedup AND cap at 20.
            let msg = format!("Confirm action #{i}");
            let r = Some((ErrorCode::Unattended, msg));
            super::super::run::heard_job_command(cx, agent4, deckhand_protocol::command::CommandName::AgentStart, &r, &None);
            super::super::run::heard_job_command(cx, agent4, deckhand_protocol::command::CommandName::AgentStart, &r, &None);
        }
    });
    let run4 = room.desk.model()[Jobs].runs.get(&r4).unwrap();
    assert!(run4.needs_you[19].as_str().ends_with("#19"));
    assert_eq!(run4.needs_you.len(), 20, "unattended questions must be deduped and capped at 20");
    exit_child(&mut room, c4, Some(0));
    assert_eq!(room.desk.model()[Jobs].runs.get(&r4).unwrap().phase.status(), Some(RunStatus::NeedsYou));

    // 5. Note-changed beats pause between steps!
    room.has("gate", "---\nid: gate\nenabled: true\nschedule: manual\nfolder: /w/site\n---\n# gate\n\n## Script\n```sh\necho hi\n```\n\n## Prompt\nDo it.\n");
    room.passes(LOOK);
    let rg = room.runs_now("gate").unwrap().run.unwrap();
    let (cg, _) = spawn_and_start(&mut room);
    room.asks(JobPause { which: OrAll::This(OneJob { job: id("gate") }) }).unwrap();
    let old_note = room.says("gate").unwrap();
    room.has("gate", old_note.replace("## Prompt\n", "## Prompt: renamed\n"));
    room.passes(LOOK);
    send_stdout(&mut room, cg, b"something\n");
    exit_child(&mut room, cg, Some(0));
    assert_eq!(room.desk.model()[Jobs].runs.get(&rg).unwrap().phase.status(), Some(RunStatus::Failed), "note change must beat pause");
}

#[test]
fn crash_restart_reconciliation_and_disk_full_report_retry() {
    // 1. Running child survives core restart -> reconciled WITHOUT re-spawning or double-charging!
    let mut room = with_holder();
    room.has("surv", "---\nid: surv\nenabled: true\nschedule: manual\nfolder: /w/site\n---\n# surv\n\n## Prompt\nRun.\n");
    room.passes(LOOK);
    let r1 = room.runs_now("surv").unwrap().run.unwrap();
    let (c1, _) = spawn_and_start(&mut room);
    send_stdout(&mut room, c1, pi_assistant("partial", Some(0.15), 50).as_bytes());
    let spawns_before = room.desk.there.0.borrow().holder.asked.iter().filter(|a| matches!(a, Asked::Spawn(_))).count();

    room.desk.restart(Ends::Killed);
    room.desk.attaches();
    room.window = room.desk.window();
    room.knows();
    room.passes(Duration::ZERO);
    let spawns_after = room.desk.there.0.borrow().holder.asked.iter().filter(|a| matches!(a, Asked::Spawn(_))).count();
    assert_eq!(spawns_before, spawns_after, "restart must reconcile alive child without re-spawning");
    assert_eq!(room.running(), ["surv"]);
    // Complete the reconciled child; cost stays $0.15 (not doubled!).
    exit_child(&mut room, c1, Some(0));
    assert_eq!(room.desk.model()[Jobs].runs.get(&r1).unwrap().phase.status(), Some(RunStatus::Ok));
    assert_eq!(room.desk.model()[Jobs].spending.get(&r1).and_then(|s| s.usd), Some(0.15));

    // 2. Disk-full report write retries via `Owed::Report` WITHOUT double-charging or double-notifying!
    let mut room2 = with_holder();
    room2.desk.watch(&mut room2.window, &[ViewName::Notifications]);
    room2.desk.says(&room2.window, &ClientMessage::EventsSubscribe(EventsSubscribe { only: None, session: None, project: None, harness: None, since: None }));
    room2.passes(Duration::ZERO);
    room2.has("disk", "---\nid: disk\nenabled: true\nschedule: manual\nfolder: /w/site\n---\n# disk\n\n## Prompt\nRun.\n");
    room2.passes(LOOK);
    let r2 = room2.runs_now("disk").unwrap().run.unwrap();
    let (c2, _) = spawn_and_start(&mut room2);
    send_stdout(&mut room2, c2, pi_assistant("finished text", Some(0.25), 80).as_bytes());

    // Make the run's report directory read-only (`0o500`) BEFORE the child exits so `WriteReport` fails!
    let run_dir = state::run_dir(room2.desk.model(), &id("disk"), &r2);
    files(&room2.desk).folder(run_dir.path().to_str().unwrap());
    files(&room2.desk).mode(run_dir.path().to_str().unwrap(), 0o500);

    let _ = room2.desk.hears(&mut room2.window);
    exit_child(&mut room2, c2, Some(0));
    let events_first: usize = room2.desk.hears(&mut room2.window).into_iter().filter(|m| matches!(m, CoreMessage::Event(ev) if matches!(ev.what, Happened::JobFinished(_)))).count();
    assert_eq!(events_first, 1, "job.finished must be emitted once on end");
    assert!(room2.desk.model()[Jobs].runs.get(&r2).unwrap().owes.contains(&Owed::Report), "failed disk write must retain Owed::Report");

    // Restore permissions and advance past the 15s retry timer -> report now writes cleanly, NO second notification or charge!
    files(&room2.desk).mode(run_dir.path().to_str().unwrap(), 0o755);
    room2.passes(Duration::from_secs(20));
    let events_retry: usize = room2.desk.hears(&mut room2.window).into_iter().filter(|m| matches!(m, CoreMessage::Event(ev) if matches!(ev.what, Happened::JobFinished(_)))).count();
    assert_eq!(events_retry, 0, "report write retry must NEVER notify twice");
    assert!(!room2.desk.model()[Jobs].runs.get(&r2).unwrap().owes.contains(&Owed::Report), "report retry must clear Owed::Report");
    assert_eq!(room2.desk.model()[Jobs].spending.get(&r2).and_then(|s| s.usd), Some(0.25));
    let report_file = state::report_path(room2.desk.model(), &id("disk"), &r2);
    let on_disk = String::from_utf8(files(&room2.desk).get(report_file.path().to_str().unwrap()).unwrap()).unwrap();
    assert!(on_disk.contains("finished text"), "summary.md on disk: {on_disk}");
    assert_eq!(room2.asks(JobRuns { job: id("disk"), limit: None }).unwrap().runs.len(), 1);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(by_day(16)))]
    /// Secret redaction ALWAYS runs before cutting (even for overlapping secrets and arbitrary byte cuts),
    /// single-pass substitution NEVER re-expands substituted `{...}`, and positive note limits always override globals.
    #[test]
    fn proptest_redaction_substitution_and_limit_overrides(
        base in "[a-z0-9]{6,12}",
        extra in "[a-z0-9]{4,8}",
        prefix in "[a-z ]{0,10}",
        cut in 0usize..40,
        global_usd in 0.01f64..10.0,
        note_usd in 0.01f64..25.0,
        global_turns in 1u32..20,
        note_turns in 1u32..50,
        global_secs in 10u32..600,
        note_secs in 10u32..1800,
    ) {
        // Overlapping secret values + multiline secret with >=4 byte line.
        let s1 = format!("{base}{extra}");
        let s2 = format!("{base}\n{extra}");
        let secrets = Secrets::new([s1.as_str(), s2.as_str()]);
        let raw = format!("{prefix}{s1} middle {extra} end");
        let cut_out = redact_and_cut(&secrets, &raw, cut);
        prop_assert!(cut_out.len() <= cut);
        prop_assert!(!cut_out.contains(&base), "leaked base {base} in {cut_out:?}");
        prop_assert!(!cut_out.contains(&extra), "leaked extra {extra} in {cut_out:?}");

        // Single-pass substitution never re-expands `{b}` produced by expanding `{a}`.
        let mut vars = BTreeMap::new();
        vars.insert("a".into(), "{b}".into());
        vars.insert("b".into(), "REPLACED".into());
        let sub = substitute_once("x={a} y={b}", &vars);
        prop_assert_eq!(sub, "x={b} y=REPLACED");

        // Positive note limits override global defaults (even when higher than global!).
        let limits = Limits { run_usd: global_usd, run_turns: global_turns, run_seconds: global_secs, ..Limits::default() };
        let note_text = format!("---\nid: p\nschedule: manual\nmax_cost: {note_usd:.2}\nmax_turns: {note_turns}\ntimeout: {note_secs}s\n---\n## Prompt\nhi\n");
        let note = Note::read(&note_text, "");
        prop_assert!((effective_run_usd(&note, &limits) - note.run_usd.unwrap()).abs() < 1e-9);
        prop_assert_eq!(effective_run_turns(&note, &limits), note_turns);
        prop_assert_eq!(effective_run_seconds(&note, &limits), note_secs);
    }
}

#[test]
fn literal_prompts_and_read_only_tools() {
    let mut room = with_holder();
    for (access, prompt) in [("full", "@input"), ("read", "--help")] {
        room.has(access, format!("---\nid: {access}\nenabled: true\nschedule: manual\nfolder: /w/site\naccess: {access}\n---\n## Prompt\n{prompt}\n"));
        room.passes(LOOK);
        room.runs_now(access).unwrap();
        let (child, launch) = spawn_and_start(&mut room);
        let argv = &launch.argv;
        assert_eq!(argv[argv.len() - 2], "--");
        assert_eq!(argv.last().unwrap().trim_start_matches('\n'), prompt);
        assert!(!argv.last().unwrap().starts_with('@'));
        assert_eq!(argv.windows(5).any(|w| w == ["--tools", "read,grep,find,ls", "--exclude-tools", "mcp__*", "--no-mcp"]), access == "read");
        assert_eq!(argv.iter().any(|a| a == "--tools"), access == "read");
        assert_eq!(argv.iter().any(|a| a == "--no-mcp"), access == "read");
        assert_eq!(env_of(&launch, "PI_KIT_READONLY").as_deref(), (access == "read").then_some("1"));
        exit_child(&mut room, child, Some(0));
    }
}

#[test]
fn exit_waits_for_both_streams() {
    let mut room = with_holder();
    room.has("short", "---\nid: short\nenabled: true\nschedule: manual\nfolder: /w/site\n---\n## Prompt\nGo.\n");
    room.passes(LOOK);
    let id = room.runs_now("short").unwrap().run.unwrap();
    let (child, _) = spawn_and_start(&mut room);
    room.desk.holder(|h| {
        h.prints(child, pi_assistant("done", Some(0.5), 42).as_bytes());
        let errors = h.sends_err(child, 0, b"last error");
        let mut frames = vec![h.ends(child, Some(1))];
        frames.extend(h.sends(child));
        frames.extend(errors);
        frames
    });
    room.passes(Duration::ZERO);
    let run = room.desk.model()[Jobs].runs.get(&id).unwrap();
    assert_eq!(run.tokens, 42);
    assert_eq!(run.headline.as_ref().unwrap().as_str(), "last error");
    assert_eq!(room.desk.model()[Jobs].spending.get(&id).unwrap().usd, Some(0.5));
}

#[test]
fn report_reuses_its_directory_after_running_out_of_space_before_step_zero() {
    let mut room = Room::new(); // No holder yet, so PrepareStep has not created the run directory.
    let job = room.job("early", "manual", "");
    room.passes(LOOK);
    let rid = room.runs_now("early").unwrap().run.unwrap();
    let dir = state::run_dir(room.desk.model(), &job, &rid);
    let disk = files(&room.desk);
    disk.folder(dir.folder().unwrap().path());
    disk.has_room(Some(16)); // Enough for the directory, but not summary.md.
    room.ends("early", RunStatus::Failed);
    let owned = disk.about(dir.path()).unwrap().id;
    let run = room.desk.model()[Jobs].runs.get(&rid).unwrap();
    assert!(run.directory.is_none() && run.owes.contains(&Owed::Report));
    assert!(disk.get(dir.path().join("summary.md")).is_none());

    disk.has_room(None);
    let saved = dir.folder().unwrap().inside("saved").unwrap();
    disk.rename(&dir, &saved);
    disk.link(&dir, &saved);
    room.passes(Duration::from_secs(20));
    assert!(disk.get(saved.path().join("summary.md")).is_none());
    disk.mount(&dir);
    room.passes(Duration::from_secs(20));
    assert!(disk.get(dir.path().join("summary.md")).is_none());
    disk.rename(&saved, &dir);
    room.passes(Duration::from_secs(20));
    let run = room.desk.model()[Jobs].runs.get(&rid).unwrap();
    assert_eq!(run.directory, Some(owned));
    assert!(!run.owes.contains(&Owed::Report));
    for file in ["summary.md", "meta.json"] {
        assert!(!disk.get(dir.path().join(file)).unwrap().is_empty());
    }
}

#[test]
fn a_redacted_suffix_is_not_replayed_after_restart() {
    let mut room = with_holder();
    room.has("overlap", "---\nid: overlap\nenabled: true\nschedule: manual\nfolder: /w/site\nscript_env: [TOK]\n---\n## Script\n```sh\nscan\n```\n");
    let env = |cx: &mut crate::engine::Cx<'_>| crate::launch::users_environment(cx, [("PATH".into(), "/bin".into()), ("TOK".into(), "tok_tok".into())].into());
    room.desk.does(env);
    room.passes(LOOK);
    let rid = room.runs_now("overlap").unwrap().run.unwrap();
    let (child, _) = spawn_and_start(&mut room);
    send_stdout(&mut room, child, b"tok_tok");
    room.desk.holder(|h| h.reads_all());
    room.desk.restart(Ends::Killed);
    room.desk.attaches();
    room.window = room.desk.window();
    room.knows();
    room.desk.does(env);
    room.desk.holder(|h| h.reads_all());
    send_stdout(&mut room, child, b" done\n");
    exit_child(&mut room, child, Some(0));
    let text = room.desk.model()[Jobs].runs.get(&rid).unwrap().report_text.as_ref().unwrap();
    assert!(text.contains(concat!("[REDA", "CTED] done")), "{text}");
}

#[test]
fn uncommitted_bytes_stay_with_holder_and_restart_continues_script() {
    let mut room = with_holder();
    room.has("resume", "---\nid: resume\nenabled: true\nschedule: manual\nfolder: /w/site\n---\n## Script\n```sh\nscan\n```\n");
    room.passes(LOOK);
    let id = room.runs_now("resume").unwrap().run.unwrap();
    let (child, _) = spawn_and_start(&mut room);
    send_stdout(&mut room, child, b"first ");
    room.desk.holder(|h| h.reads_all());
    room.desk.there.0.borrow_mut().trouble = Some(deckhand_protocol::error::Refusal::new(ErrorCode::NotNow, "full"));
    room.desk.holder(|h| {
        h.prints(child, b"second");
        h.sends(child)
    });
    assert!(room.desk.there.0.borrow().holder.confirms.is_empty());
    room.desk.there.0.borrow_mut().trouble = None;
    room.desk.restart(Ends::Killed);
    room.desk.attaches();
    room.window = room.desk.window();
    room.knows();
    assert!(room.desk.there.0.borrow().holder.confirms.contains(&(child, 6)));
    room.desk.holder(|h| h.reads_all());
    exit_child(&mut room, child, Some(0));
    assert!(room.desk.model()[Jobs].runs.get(&id).unwrap().report_text.as_ref().unwrap().contains("first second"));
}

#[test]
fn restart_preserves_partial_json_and_watchdog_age_despite_note_change() {
    let mut room = with_holder();
    room.has("keep", "---\nid: keep\nenabled: true\nschedule: manual\nfolder: /w/site\ntimeout: 40s\n---\n## Prompt\nGo.\n");
    room.passes(LOOK);
    let id = room.runs_now("keep").unwrap().run.unwrap();
    let (child, _) = spawn_and_start(&mut room);
    let line = pi_assistant("done", Some(0.5), 42);
    send_stdout(&mut room, child, &line.as_bytes()[..21]);
    room.passes(Duration::from_secs(20));
    room.desk.restart(Ends::Killed);
    room.desk.attaches();
    room.window = room.desk.window();
    room.knows();
    files(&room.desk).delete(format!("{}/keep.md", super::desk::NOTES));
    room.passes(LOOK);
    room.desk.holder(|h| h.reads_all());
    send_stdout(&mut room, child, &line.as_bytes()[21..]);
    assert_eq!(room.desk.model()[Jobs].spending.get(&id).unwrap().usd, Some(0.5));
    room.passes(LOOK);
    assert_eq!(room.desk.model()[Jobs].runs.get(&id).unwrap().stop, Some(RunStatus::Timeout));
}

#[test]
fn step_files_are_a_barrier_and_empty_intermediate_script_is_quiet() {
    let mut room = with_holder();
    room.has("chain", "---\nid: chain\nenabled: true\nschedule: manual\nfolder: /w/site\n---\n## Prompt: first\nStart.\n## Script: middle\n```sh\nscan\n```\n## Prompt: last\nGo.\n");
    room.passes(LOOK);
    let id = room.runs_now("chain").unwrap().run.unwrap();
    let (child, _) = spawn_and_start(&mut room);
    send_stdout(&mut room, child, pi_assistant("start", None, 0).as_bytes());
    room.desk.holder(|h| vec![h.ends(child, Some(0))]);
    room.desk.later(Duration::ZERO);
    assert!(room.desk.is_at_work("Write"));
    assert!(room.desk.model()[Jobs].runs.get(&id).unwrap().child.is_none());
    let (script, _) = spawn_and_start(&mut room);
    send_stdout(&mut room, script, b"[]");
    exit_child(&mut room, script, Some(0));
    let run = room.desk.model()[Jobs].runs.get(&id).unwrap();
    assert_eq!(run.phase.status(), Some(RunStatus::Quiet));
    assert!(run.headline.is_some());
    assert_eq!(run.steps.len(), 2);
}

#[test]
fn failed_and_abandoned_step_writes_release_the_slot() {
    for store in [false, true] {
        let mut room = with_holder();
        room.has("write", "---\nid: write\nenabled: true\nschedule: manual\nfolder: /w/site\n---\n## Script\n```sh\nscan\n```\n## Prompt\nGo.\n");
        room.passes(LOOK);
        let id = room.runs_now("write").unwrap().run.unwrap();
        let (child, launch) = spawn_and_start(&mut room);
        let dir = env_of(&launch, "DECKHAND_STEPS_DIR").unwrap();
        assert!(files(&room.desk).about(&dir).is_some());
        send_stdout(&mut room, child, b"input");
        room.desk.holder(|h| vec![h.ends(child, Some(0))]);
        if store {
            room.desk.there.0.borrow_mut().trouble = Some(deckhand_protocol::error::Refusal::new(ErrorCode::NotNow, "full"));
        } else {
            files(&room.desk).mode(&dir, 0o500);
        }
        room.desk.works("WriteStepOutput");
        room.desk.there.0.borrow_mut().trouble = None;
        room.passes(LOOK);
        assert_eq!(room.desk.model()[Jobs].runs.get(&id).unwrap().phase.status(), Some(RunStatus::Failed));
    }
}

#[test]
fn split_secret_is_not_published_or_kept_and_output_has_one_copy() {
    let mut room = with_holder();
    room.has("hide", "---\nid: hide\nenabled: true\nschedule: manual\nfolder: /w/site\nscript_env: [GH_TOKEN]\n---\n## Script\n```sh\nscan\n```\n");
    room.passes(LOOK);
    let id = room.runs_now("hide").unwrap().run.unwrap();
    let (child, _) = spawn_and_start(&mut room);
    send_stdout(&mut room, child, format!("public-marker {}", &SECRET[..8]).as_bytes());
    assert!(!serde_json::to_string(room.desk.model()[Jobs].runs.get(&id).unwrap()).unwrap().contains(&SECRET[..8]));
    room.has("hide", room.says("hide").unwrap().replace("script_env: [GH_TOKEN]", ""));
    room.passes(LOOK);
    send_stdout(&mut room, child, &SECRET.as_bytes()[8..]);
    exit_child(&mut room, child, Some(0));
    let row = serde_json::to_string(room.desk.model()[Jobs].runs.get(&id).unwrap()).unwrap();
    assert!(!row.contains(SECRET));
    assert_eq!(row.matches("public-marker").count(), 1, "only the report retains output");
}

#[test]
fn a_full_worker_queue_cannot_strand_a_step() {
    let mut room = with_holder();
    room.has("busy", "---\nid: busy\nenabled: true\nschedule: manual\nfolder: /w/site\n---\n## Script\n```sh\nscan\n```\n## Handoff\nFix {key}\n");
    room.passes(LOOK);
    let run = room.runs_now("busy").unwrap().run.unwrap();
    let (child, _) = spawn_and_start(&mut room);
    send_stdout(&mut room, child, br#"{"items":[{"key":"a","folder":"/w/site"}]}"#);
    room.desk.does(|cx| {
        let (workers, queued) = crate::limits::workers(crate::engine::io::Pool::Files);
        for n in 0..workers + queued {
            crate::engine::testing::probe::begin_to_look(cx, &n.to_string(), "").unwrap();
        }
        assert_eq!(crate::engine::testing::probe::begin_to_look(cx, "overflow", "").unwrap_err().code(), ErrorCode::QueueFull);
    });
    room.desk.holder(|h| vec![h.ends(child, Some(0))]);
    let ended = room.desk.model()[Jobs].runs.get(&run).unwrap();
    assert_eq!(ended.phase.status(), Some(RunStatus::Failed));
    assert!(ended.owes.contains(&Owed::Report));
}

#[test]
fn live_delivery_read_job_keeps_isolation_and_its_literal_prompt() {
    use crate::library::{self, Folders, LiveMount};
    let mut room = with_holder();
    let root = super::desk::place("/w/skills");
    files(&room.desk).put("/w/skills/alpha/SKILL.md", "---\nname: alpha\ndescription: Alpha\n---\n\n# Alpha\n\nLearn alpha.\n");
    room.desk.does(|cx| library::reads_from(cx, Folders { skills: Some(root), ..Folders::default() }));
    room.has("read", "---\nid: read\nenabled: true\nschedule: manual\nfolder: /w/site\naccess: read\n---\n## Prompt\n--help\n");
    room.passes(LOOK);
    room.runs_now("read").unwrap();
    let (child, launch) = spawn_and_start(&mut room);
    let key = ("library_mounts".into(), child.get().to_string());
    let mount: LiveMount = serde_json::from_str(room.desk.there.0.borrow().store.get(&key).expect("job pin")).unwrap();
    assert!(mount.agent.is_none());
    let dir = mount.stage_dir.inside("skills").unwrap();
    assert!(launch.argv.windows(2).any(|w| w == ["--skill", dir.told().as_str()]));
    assert!(launch.argv.ends_with(&["--".into(), "--help".into()]));
    assert!(launch.argv.iter().any(|w| w == "--no-mcp"));
    assert_eq!(env_of(&launch, "PI_KIT_READONLY").as_deref(), Some("1"));
    assert!(env_of(&launch, "DECKHAND_TOKEN").is_none());
    exit_child(&mut room, child, Some(0));
    assert!(!room.desk.there.0.borrow().store.contains_key(&key));
}
