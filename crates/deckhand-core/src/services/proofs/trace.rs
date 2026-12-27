//! Replays the pinned Quint trace `tests/formal/traces/service_supervisor.itf.json` through the real
//! supervisor state machine (`Machine::step` + `Machine::check`) and proves deliberate mutants fail RED.

use std::collections::BTreeMap;

use deckhand_protocol::{
    activity::Exit,
    plugin::{RestartPolicy, StartPolicy},
};
use serde_json::Value;

use crate::services::{Claim, Effects, Event, Facts, HolderState, Machine, Status, StopIntent};

const TRACE: &str = include_str!("../../../../../tests/formal/traces/service_supervisor.itf.json");
const APPROVED: u64 = 0x00ab_cdef;

#[derive(Debug, Clone)]
struct ItfStep {
    holder: String,
    core: String,
    ev: String,
    status: String,
    intent: String,
    live: bool,
    prev: bool,
    stopped_by_user: bool,
}

#[derive(Debug, Clone, Copy)]
enum Mutant {
    CorruptTraceStatus,
    ForgetStoppedByUser,
    SpawnBesidePrev,
}

fn parse_trace(raw: &str) -> Vec<ItfStep> {
    let root: Value = serde_json::from_str(raw).expect("valid ITF JSON");
    let states = root["states"].as_array().expect("ITF states array");
    states
        .iter()
        .map(|s| {
            let w = &s["w"];
            let m = &w["m"];
            ItfStep {
                holder: w["holder"].as_str().unwrap().to_owned(),
                core: w["core"].as_str().unwrap().to_owned(),
                ev: w["lastEvent"].as_str().unwrap().to_owned(),
                status: m["status"].as_str().unwrap().to_owned(),
                intent: m["intent"].as_str().unwrap().to_owned(),
                live: m["live"].as_bool().unwrap(),
                prev: m["prev"].as_bool().unwrap(),
                stopped_by_user: m["stoppedByUser"].as_bool().unwrap(),
            }
        })
        .collect()
}

fn fresh_machine() -> Machine {
    Machine::new(APPROVED, RestartPolicy::OnFailure, StartPolicy::Deckhand, true)
}

fn facts_of(step: &ItfStep, now: u64) -> Facts {
    let holder = match step.holder.as_str() {
        "up" => HolderState::Attached,
        "hung" => HolderState::Away,
        _ => HolderState::None,
    };
    Facts { now, holder, env_ready: true }
}

fn status_name(s: Status) -> &'static str {
    match s {
        Status::Stopped => "Stopped",
        Status::Waiting => "Waiting",
        Status::Starting => "Starting",
        Status::Running => "Running",
        Status::Unhealthy => "Unhealthy",
        Status::Stopping => "Stopping",
        Status::Backoff => "Backoff",
        Status::Away => "Away",
        Status::Failed => "Failed",
    }
}

fn intent_name(status: Status, intent: StopIntent) -> &'static str {
    if status != Status::Stopping {
        return "None";
    }
    match intent {
        StopIntent::None => "None",
        StopIntent::Stop => "Stop",
        StopIntent::Restart => "Restart",
        StopIntent::Replace => "Replace",
        StopIntent::Recover => "Recover",
        StopIntent::Delete => "Delete",
    }
}

fn feed(m: &mut Machine, ev: Event, f: Facts, mutant: Option<Mutant>, depth: u8) {
    let Ok(fx) = m.step(ev, f) else {
        return;
    };
    if let Some(Mutant::ForgetStoppedByUser) = mutant
        && matches!(ev, Event::Stop)
    {
        m.stopped_by_user = false;
    }
    if depth > 6 {
        return;
    }
    if fx.contains(Effects::CLEANUP) {
        if matches!(mutant, Some(Mutant::SpawnBesidePrev)) {
            // Deliberately drop the Draining fence and start a live generation without proving the old group gone!
            m.slot = crate::services::GenerationSlot::Vacant;
            let _ = m.step(Event::Start, f);
            return;
        }
        feed(m, Event::GroupGone { generation: m.active_gen() }, f, mutant, depth + 1);
    }
    if fx.contains(Effects::SPAWN) {
        feed(m, Event::Spawned { hash: APPROVED, generation: m.generation }, f, mutant, depth + 1);
    }
}

fn replay_trace(mut states: Vec<ItfStep>, mutant: Option<Mutant>) -> Result<BTreeMap<String, usize>, String> {
    if matches!(mutant, Some(Mutant::CorruptTraceStatus))
        && let Some(step) = states.get_mut(2)
    {
        step.status = "Running".to_owned();
    }
    if states.is_empty() || states[0].ev != "init" {
        return Err("trace does not start with init".into());
    }
    let mut m = fresh_machine();
    let mut now: u64 = 1;
    let mut hits: BTreeMap<String, usize> = BTreeMap::new();

    for i in 1..states.len() {
        let prev = &states[i - 1];
        let cur = &states[i];
        now += 1;
        let f = facts_of(cur, now);
        match cur.ev.as_str() {
            "start" => feed(&mut m, Event::Start, f, mutant, 0),
            "stop" => feed(&mut m, Event::Stop, f, mutant, 0),
            "health_ok" => {
                let generation = m.active_gen();
                feed(&mut m, Event::HealthOk { generation }, f, mutant, 0);
            }
            "crash" => {
                let generation = m.active_gen();
                feed(&mut m, Event::Exited { exit: Some(Exit::Code(1)), port_held: false, generation }, f, mutant, 0);
            }
            "stop_done" => {
                if m.is_live() {
                    let generation = m.active_gen();
                    feed(&mut m, Event::Exited { exit: Some(Exit::Signal(15)), port_held: false, generation }, f, mutant, 0);
                }
                if m.is_prev() {
                    let prev_gen = m.active_gen();
                    feed(&mut m, Event::GroupGone { generation: prev_gen }, f, mutant, 0);
                }
            }
            "tick" => {
                if let Some(at) = m.backoff_at
                    && at > now
                {
                    now = at;
                }
                feed(&mut m, Event::Tick, facts_of(cur, now), mutant, 0);
            }
            "holder_hang" => {
                if cur.core == "up" {
                    feed(&mut m, Event::HolderAway, f, mutant, 0);
                }
            }
            "holder_die" | "holder_die_orphan" => {
                if prev.core == "up" {
                    feed(&mut m, Event::HolderGone, f, mutant, 0);
                }
            }
            "holder_resume" | "holder_launch" | "core_down" => {}
            "boot" | "boot_claimed" | "boot_away" | "boot_dead" => {
                // Reconstruct a new core's machine solely from durable `Record` + `Life` fields.
                let mut kept = fresh_machine();
                kept.stopped_by_user = m.stopped_by_user;
                kept.restarts = m.restarts;
                kept.last_exit = m.last_exit;
                kept.slot = m.slot.clone();
                kept.desired = m.desired;
                kept.generation = m.generation;
                m = kept;
                let claim = match cur.ev.as_str() {
                    "boot_claimed" => Claim::Claimed,
                    "boot_away" => Claim::Away,
                    "boot_dead" => Claim::Dead,
                    _ => Claim::None,
                };
                feed(&mut m, Event::Boot { claim }, f, mutant, 0);
            }
            "stop_all" => {
                feed(&mut m, Event::StopAll, f, mutant, 0);
                if m.is_live() {
                    let generation = m.active_gen();
                    feed(&mut m, Event::Exited { exit: None, port_held: false, generation }, f, mutant, 0);
                }
                if m.is_prev() {
                    let prev_gen = m.active_gen();
                    feed(&mut m, Event::GroupGone { generation: prev_gen }, f, mutant, 0);
                }
                m.shutting_down = false;
            }
            other => return Err(format!("step {i}: unknown Quint event {other:?}")),
        }
        *hits.entry(cur.ev.clone()).or_default() += 1;
        if let Err(why) = m.check() {
            return Err(format!("step {i} ({}): Machine::check failed: {why}", cur.ev));
        }
        let got_status = status_name(m.status());
        let got_intent = intent_name(m.status(), m.stop_intent());
        let want_intent = if cur.status == "Stopping" { cur.intent.as_str() } else { "None" };
        if got_status != cur.status || got_intent != want_intent || m.is_live() != cur.live || m.is_prev() != cur.prev || m.stopped_by_user != cur.stopped_by_user {
            return Err(format!(
                "step {i} ({}): code has {got_status}/{got_intent} live={} prev={} stopped={}; Quint model has {}/{want_intent} live={} prev={} stopped={}",
                cur.ev,
                m.is_live(),
                m.is_prev(),
                m.stopped_by_user,
                cur.status,
                cur.live,
                cur.prev,
                cur.stopped_by_user
            ));
        }
    }
    Ok(hits)
}

#[test]
fn formal_itf_replay_service_supervisor() {
    let states = parse_trace(TRACE);
    let hits = replay_trace(states, None).expect("pinned Quint trace must match real Machine::step");
    for required in ["start", "stop", "crash", "stop_done", "tick", "boot_claimed", "boot_away", "boot_dead", "holder_hang", "holder_die_orphan", "stop_all"] {
        assert!(hits.get(required).copied().unwrap_or(0) > 0, "pinned trace never hit {required}: {hits:?}");
    }
}

#[test]
fn formal_itf_replay_catches_mutants() {
    let states = parse_trace(TRACE);
    for mutant in [Mutant::CorruptTraceStatus, Mutant::ForgetStoppedByUser, Mutant::SpawnBesidePrev] {
        let err = replay_trace(states.clone(), Some(mutant)).expect_err(&format!("mutant {mutant:?} must fail RED"));
        assert!(!err.is_empty());
    }
}
