//! What an agent is said to be doing, against the rules of docs/plans/rust-core-rewrite.md §3.14 A: every order of
//! reports up to a length, beside a second, much simpler account of the same (`Plain`).

use std::collections::{BTreeMap, BTreeSet, HashSet};

use deckhand_protocol::{
    activity::{Activity, ActivityState, Came, ENDED_MAX, Exit, HOOK_MAX_MS, Kept, NeedsUser, NewIds, Now, Odd, OutOfRoom, Outcome, RUNNING_MAX, Report, Reporter, Seen, TURN_WAIT_MS},
    agent::{Fact, Fit, Integration, TaskKind, WaitsFor},
    caller::{AgentRole, Caller},
    error::ErrorCode,
    id::{AgentId, AskId, TaskId},
    number::Serial,
    text::{HarnessId, Line, Wall},
};
use serde_json::{Value, json};

/// The ids are counted up, as the core does.
#[derive(Clone, Default)]
struct Ids(u64);
impl NewIds for Ids {
    fn task(&mut self, _: &Line) -> TaskId {
        self.0 += 1;
        format!("task_{}", self.0).parse().unwrap()
    }
    fn ask(&mut self, _: &Line) -> AskId {
        self.0 += 1;
        format!("ask_{}", self.0).parse().unwrap()
    }
}

fn line(text: &str) -> Line {
    Line::new(text).unwrap()
}
fn fact(fact: Value) -> Fact {
    serde_json::from_value(fact).unwrap()
}
fn saw(what: Value) -> Report {
    Report::Saw(Seen { began: None, conversation: None, facts: vec![fact(what)] })
}
/// It names the conversation that is in it.
fn talks(resumed: Option<bool>) -> Report {
    let names = json!({ "conversation": "conv_a", "resumed": resumed });
    Report::Saw(Seen { began: None, conversation: serde_json::from_value(names).unwrap(), facts: vec![] })
}
fn task(name: &str, kind: TaskKind) -> Value {
    json!({ "task": name, "kind": kind, "title": name })
}
fn began(name: &str, kind: TaskKind) -> Value {
    let mut fact = task(name, kind);
    fact["fact"] = "task_began".into();
    fact
}
fn agent(id: u32) -> AgentId {
    format!("agt_{id}").parse().unwrap()
}
fn ask() -> AskId {
    "ask_1000".parse().unwrap()
}
fn one(reporter: Reporter, answers: bool) -> Activity {
    Activity::new(agent(1), AgentRole::TabAgent, HarnessId::new("pi").unwrap(), reporter, answers)
}
fn at(ms: i64) -> Wall {
    Wall::at(ms)
}
fn now(ms: u32) -> Now {
    Now { wall: at(ms.into()), clock: Serial::new(u64::from(ms) * 1_000_000).unwrap() }
}
/// What comes of these reports, each a second after the one before.
fn after(reporter: Reporter, answers: bool, reports: impl IntoIterator<Item = Report>) -> (Activity, Vec<Result<usize, Odd>>) {
    let (mut activity, mut ids) = (one(reporter, answers), Ids::default());
    let said = reports.into_iter().enumerate().map(|(i, report)| activity.report(now(i as u32 * 1000), report, &mut ids).map(ended));
    let said = said.collect();
    (activity, said)
}
/// How many tasks ended by it.
fn ended(came: Vec<Came>) -> usize {
    came.into_iter().filter(|came| matches!(came, Came::Task(_))).count()
}
fn word(state: &ActivityState) -> String {
    let state = serde_json::to_value(state).unwrap();
    match state["outcome"]["result"].as_str() {
        Some(result) => format!("{} {result}{}", state["state"].as_str().unwrap(), if state["outcome"]["warnings"].as_array().is_some_and(|w| !w.is_empty()) { " with warnings" } else { "" }),
        None => state["state"].as_str().unwrap().into(),
    }
}

/// Everything that can happen, said once for the program and once for `Plain`.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    GoesOn,
    Started,
    /// Its conversation begins, or begins anew under the same id.
    Clear,
    Now,
    LinkLost,
    Prompted,
    TurnBegan,
    TurnEnded,
    Result,
    Began(usize),
    Ended(usize),
    AllGone,
    Asked,
    AskEnded,
    Dialog,
    DialogClosed,
    Quota,
    Stopping,
    Exits(bool),
    Vanishes,
}
/// With the child that it can have that is every kind. (Of the harness's own subagents `order.rs` has what is different.)
const TASKS: [(&str, TaskKind); 4] = [("watch", TaskKind::Watch), ("command", TaskKind::Command), ("timer", TaskKind::Timer), ("server", TaskKind::Detached)];

const STEPS: &[Step] = {
    use Step::*;
    &[
        GoesOn,
        Started,
        Clear,
        Now,
        LinkLost,
        Prompted,
        TurnBegan,
        TurnEnded,
        Result,
        Began(0),
        Began(1),
        Began(2),
        Began(3),
        Ended(0),
        Ended(1),
        Ended(2),
        Ended(3),
        AllGone,
        Asked,
        AskEnded,
        Dialog,
        DialogClosed,
        Quota,
        Stopping,
        Exits(true),
        Exits(false),
        Vanishes,
    ]
};

impl Step {
    fn report(self) -> Report {
        match self {
            Self::GoesOn => Report::GoesOn { anew: false },
            Self::Started => Report::Started,
            Self::Clear => talks(Some(false)),
            Self::Now => saw(json!({ "fact": "now", "turn": false, "running": [], "dialogs": [] })),
            Self::LinkLost => Report::LinkLost,
            Self::Prompted => Report::Prompted,
            Self::TurnBegan => saw(json!({ "fact": "turn_began" })),
            Self::TurnEnded => saw(json!({ "fact": "turn_ended", "how": "finished" })),
            Self::Result => saw(json!({ "fact": "turn_ended", "how": "finished", "result": "42" })),
            Self::Began(i) => saw(began(TASKS[i].0, TASKS[i].1)),
            Self::Ended(i) => saw(json!({ "fact": "task_ended", "task": TASKS[i].0, "exit": { "code": 0 } })),
            Self::AllGone => saw(json!({ "fact": "tasks", "running": [] })),
            Self::Asked => Report::Asked(NeedsUser { ask: ask(), waits_for: Some(WaitsFor::Question) }),
            Self::AskEnded => Report::AskEnded(ask()),
            Self::Dialog => saw(json!({ "fact": "dialog_opened", "dialog": "d", "question": "May it?" })),
            Self::DialogClosed => saw(json!({ "fact": "dialog_closed", "dialog": "d" })),
            Self::Quota => saw(json!({ "fact": "quota_exhausted" })),
            Self::Stopping => Report::Stopping { by: Caller::UserHere {}, why: None },
            Self::Exits(true) => Report::Ended { exit: Some(Exit::Code(0)) },
            Self::Exits(false) => Report::Ended { exit: Some(Exit::Code(3)) },
            Self::Vanishes => Report::Ended { exit: None },
        }
    }
}

/// The same agent, as one would keep it on a sheet of paper: no names, no times, no ids.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
struct Plain {
    hooks: bool,
    answers: bool,
    started: bool,
    over: Option<&'static str>,
    silent: bool,
    talks: bool,
    turn: bool,
    prompted: bool,
    asked: bool,
    dialog: bool,
    quota: bool,
    result: bool,
    stopped: bool,
    /// By which it will be woken: the watch, the command.
    held: [bool; 2],
    /// Which of them ended with it.
    lost: [bool; 2],
}

impl Plain {
    fn step(&mut self, step: Step) {
        let runs = self.started && self.over.is_none();
        match step {
            Step::Asked => self.asked = true,
            Step::AskEnded => self.asked = false,
            Step::Started => *self = Self { hooks: self.hooks, answers: self.answers, asked: self.asked, started: true, silent: true, ..Self::default() },
            Step::GoesOn if !runs => *self = Self { hooks: self.hooks, answers: self.answers, asked: self.asked, ..Self::default() },
            _ => {}
        }
        if !self.started || self.over.is_some() {
            return;
        }
        let from_hook = !matches!(step, Step::GoesOn | Step::Started | Step::LinkLost | Step::Prompted | Step::Asked | Step::AskEnded | Step::Stopping | Step::Exits(_) | Step::Vanishes);
        self.silent &= !(self.hooks && from_hook);
        match step {
            Step::GoesOn | Step::Started | Step::Asked | Step::AskEnded | Step::Began(2 | 3) | Step::Ended(2 | 3) => {}
            Step::Clear if self.talks => (self.turn, self.prompted, self.dialog, self.result, self.held) = (false, false, false, false, [false; 2]),
            Step::Clear => self.talks = true,
            Step::Now => {
                (self.silent, self.turn, self.prompted, self.dialog) = (false, false, false, false);
                self.held = [false; 2];
            }
            Step::LinkLost => self.silent = true,
            Step::Prompted => self.prompted |= !self.turn,
            Step::TurnBegan => (self.turn, self.prompted, self.dialog, self.quota) = (true, false, false, false),
            Step::TurnEnded => (self.turn, self.prompted, self.dialog) = (false, false, false),
            Step::Result => (self.turn, self.prompted, self.dialog, self.result) = (false, false, false, true),
            Step::Began(i) => self.held[i] = true,
            Step::Ended(i) => self.held[i] = false,
            Step::AllGone => self.held = [false; 2],
            Step::Dialog => self.dialog = true,
            Step::DialogClosed => self.dialog = false,
            Step::Quota => self.quota = true,
            Step::Stopping => self.stopped = true,
            Step::Exits(_) | Step::Vanishes => {
                (self.lost, self.held) = (self.held, [false; 2]);
                self.over = Some(if step == Step::Exits(true) {
                    "good"
                } else if step == Step::Exits(false) {
                    "bad"
                } else {
                    "nobody knows"
                });
            }
        }
    }
    /// `late`: long after everything. `child`: one that it started runs.
    fn word(&self, late: bool, child: bool) -> &'static str {
        match self.over {
            _ if !self.started => "not_started",
            Some(exit) if self.result => {
                if self.lost != [false; 2] || exit == "bad" && !self.stopped {
                    "exited done with warnings"
                } else {
                    "exited done"
                }
            }
            Some(_) if self.stopped => "exited stopped",
            Some("nobody knows") => "exited lost",
            Some("good") if !self.answers && !self.quota => {
                if self.lost != [false; 2] {
                    "exited done with warnings"
                } else {
                    "exited done"
                }
            }
            Some(_) => "exited failed",
            None if self.silent || self.prompted && late && self.hooks => "unknown",
            None if self.asked || self.dialog => "needs_user",
            None if self.quota => "parked",
            None if self.turn || self.prompted && !late => "working",
            None if child || self.held != [false; 2] => "waiting_on_background",
            None => "idle",
        }
    }
}

#[test]
fn every_order_of_reports_follows_the_rules() {
    every_order(Reporter::Link, true, 4);
}
#[test]
fn every_order_of_reports_follows_the_rules_with_hooks() {
    every_order(Reporter::Hooks, false, 4);
}
#[test]
#[ignore = "the same for long: with two reports more"]
fn every_order_of_two_reports_more_follows_them_too() {
    every_order(Reporter::Link, true, 6);
}
#[test]
#[ignore = "the same for long: with two reports more"]
fn every_order_of_two_reports_more_follows_them_too_with_hooks() {
    every_order(Reporter::Hooks, false, 6);
}
/// Every order of up to `long` reports, from every state that is reached, with a child that runs and without one. Two orders that
/// leave everything the same go on as one.
fn every_order(reporter: Reporter, answers: bool, long: usize) {
    let mut reached = BTreeMap::<String, usize>::new();
    let mut odd = BTreeSet::new();
    let mut looked = 0_usize;
    let child = ["task_1000".parse().unwrap()];
    let plain = Plain { hooks: reporter == Reporter::Hooks, answers, ..Plain::default() };
    let mut here = vec![(one(reporter, answers), Ids::default(), plain, vec![])];
    let mut seen = HashSet::new();
    for _ in 0..long {
        let mut next = vec![];
        for (activity, ids, plain, path) in &here {
            for step in STEPS {
                let (mut then, mut ids, mut plain_then) = (activity.clone(), ids.clone(), plain.clone());
                let mut path = Vec::clone(path);
                path.push(*step);
                let said = then.report(now(0), step.report(), &mut ids);
                plain_then.step(*step);
                looked += 1;
                if let Err(why) = said {
                    odd.insert(format!("{why:?}"));
                    let is_as_before = then.kept() == activity.kept() && [1, TURN_WAIT_MS].iter().all(|ms| then.state(at(*ms), &child) == activity.state(at(*ms), &child));
                    assert!(is_as_before && plain_then == *plain, "{path:?}: {why:?} changed it");
                    continue;
                }
                let (activity, plain) = (then, plain_then);
                for (late, children) in [(false, &[][..]), (false, &child), (true, &[]), (true, &child)] {
                    let state = activity.state(at(if late { TURN_WAIT_MS } else { 1 }), children);
                    let said = word(&state);
                    assert_eq!(said, plain.word(late, !children.is_empty()), "{path:?}, late: {late}, children: {children:?}");
                    // proof 9, in the plan's own words
                    let held = activity.tasks().any(|task| task.ended.is_none() && matches!(task.kind, TaskKind::Command | TaskKind::Watch | TaskKind::Subagent));
                    assert!(!(held && (said == "idle" || said.starts_with("exited"))), "{path:?}: {said} with work that holds it");
                    assert_eq!(held, activity.held().next().is_some());
                    if let ActivityState::WaitingOnBackground(waits) = &state {
                        assert_eq!(waits.what.as_slice(), activity.held().chain(children.iter().copied()).collect::<Vec<_>>());
                    }
                    *reached.entry(said).or_default() += 1;
                }
                if seen.insert(all_that_counts(&activity, &plain)) {
                    goes_on_after_a_restart(&activity, &ids, !plain.asked).unwrap_or_else(|why| panic!("{path:?}: {why}"));
                    next.push((activity, ids, plain, path));
                }
            }
        }
        here = next;
    }
    println!("{looked} reports, {} states: {reached:?}, {odd:?}", seen.len());
    let all =
        ["exited done", "exited done with warnings", "exited failed", "exited lost", "exited stopped", "idle", "needs_user", "not_started", "parked", "unknown", "waiting_on_background", "working"];
    assert_eq!(reached.keys().map(String::as_str).collect::<Vec<_>>(), all, "every state was there");
    assert_eq!(odd.into_iter().collect::<Vec<_>>(), ["NotStarted", "Over", "Started", "Unknown"]);
    // (`Before` only a hook can be: `order.rs`)
}

/// What can make a difference to anything that is still to come. Its ids and times don't, nor what is remembered only for a hook that
/// comes late: here none does.
fn all_that_counts(activity: &Activity, plain: &Plain) -> String {
    let mut kept = serde_json::to_value(activity.kept()).unwrap();
    let mut only = |list: &str, what: &str| kept.pointer_mut(list).and_then(Value::as_array_mut).into_iter().for_each(|all| all.retain(|one| !one[what].is_null()));
    only("/tasks/all", "row");
    only("/dialogs", "open");
    format!("{plain:?} {:?} {kept}", activity.state(at(1), &[])).replace(|c: char| c.is_ascii_digit(), "")
}
/// As the next core finds it.
fn stored(activity: &Activity) -> Kept {
    serde_json::from_str(&serde_json::to_string(activity.kept()).unwrap()).unwrap()
}
/// The next core knows who it is and what it had started, and claims nothing. Once its integration has said how everything is,
/// it is as if there had been no other core. `says_all`: nothing is asked that only the old core knew of.
fn goes_on_after_a_restart(before: &Activity, ids: &Ids, says_all: bool) -> Result<(), String> {
    fn same<T: PartialEq + std::fmt::Debug>(what: &str, was: T, is: T) -> Result<(), String> {
        if was == is { Ok(()) } else { Err(format!("after a restart its {what} is {is:?}, and was {was:?}")) }
    }
    let row = serde_json::to_string(before.kept()).unwrap();
    let mut again = Activity::again(serde_json::from_str(&row).unwrap(), now(1));
    let is = serde_json::to_string(again.kept()).unwrap();
    same("row", &row, &is)?;
    let (was, is) = (before.state(at(1), &[]), again.state(at(1), &[]));
    match was {
        ActivityState::NotStarted(_) | ActivityState::Exited(_) => same("state", was, is)?,
        _ => same("state", "unknown", &word(&is))?,
    }
    same("model", before.model(), again.model())?;

    let running = |activity: &Activity| activity.tasks().filter(|task| task.ended.is_none()).cloned().collect::<Vec<_>>();
    same("tasks", running(before), running(&again))?;
    let own: Vec<_> = running(before).iter().map(|row| task(row.title.as_str(), row.kind)).collect();
    let all = json!({ "fact": "now", "turn": before.in_turn(), "running": own, "dialogs": [] });
    let (mut before, mut ids, mut ids_too) = (before.clone(), ids.clone(), ids.clone());
    let told = before.report(now(2), saw(all.clone()), &mut ids);
    same("last word", told, again.report(now(2), saw(all), &mut ids_too))?;
    if says_all { same("state in the end", before.state(at(2), &[]), again.state(at(2), &[])) } else { Ok(()) }
}

/// Of a start that failed it is known why, also by the next core. The machine began anew since, and its clock with it.
#[test]
fn a_program_that_never_ran_says_why() {
    let why = serde_json::from_value(json!({ "code": "not_installed", "message": "There is no pi." })).unwrap();
    let (activity, said) = after(Reporter::Link, true, [Report::Started, Report::NeverRan(why), Step::Exits(true).report()]);
    assert_eq!(said, [Ok(0), Ok(0), Err(Odd::Over)]);
    let again = Activity::again(stored(&activity), now(0));
    for activity in [activity, again] {
        let state = serde_json::to_value(activity.state(at(0), &[])).unwrap();
        assert_eq!(state, json!({ "state": "exited", "outcome": { "result": "failed", "code": "not_installed", "message": "There is no pi." } }));
    }
}

/// What the store has can be wrong: whatever it says, the next core goes on, and what its clock said before counts for nothing.
/// It is to begin another conversation, so that this one comes is nothing that happened to it.
#[test]
fn whoever_begins_anew_is_still_the_same() {
    let other = || match talks(Some(false)) {
        Report::Saw(mut seen) => {
            seen.conversation.as_mut().unwrap().conversation = "conv_other".parse().unwrap();
            Report::Saw(seen)
        }
        other => panic!("{other:?}"),
    };
    for anew in [true, false] {
        let (mut activity, _) = after(Reporter::Link, true, [Report::Started, talks(Some(false)), Report::Ended { exit: Some(Exit::Code(0)) }, Report::GoesOn { anew }, Report::Started]);
        let came = activity.report(now(9_000), other(), &mut Ids::default()).unwrap();
        assert_eq!(came.iter().any(|came| matches!(came, Came::Anew { .. })), !anew);
        assert_eq!(activity.conversation().unwrap().to_string(), "conv_other");
    }
}
#[test]
fn a_new_core_takes_whatever_is_stored() {
    // (one of them has a name that was used before)
    let steps = [Step::Started, Step::Now, Step::TurnBegan, Step::Began(1), Step::Began(0), Step::Ended(0), Step::Began(0)];
    let mut kept = serde_json::to_value(after(Reporter::Link, false, steps.map(Step::report)).0.kept()).unwrap();
    let twice = kept["tasks"]["all"][0].clone();
    kept["tasks"]["all"].as_array_mut().unwrap().push(twice);
    let mut again = Activity::again(serde_json::from_value(kept).unwrap(), now(1));
    assert_eq!(again.held().count(), 2);
    let ended = again.report(now(1), Step::Now.report(), &mut Ids::default()).unwrap();
    assert_eq!((self::ended(ended), word(&again.state(at(1), &[]))), (2, "idle".into()), "a turn from a time that this clock hasn't reached yet");
}

/// A harness can also list only what runs in the background, as when one of its subagents stops. Those in front of the turn go on.
#[test]
fn a_list_of_the_background_ends_nobody_in_front() {
    let (mut activity, mut ids) = (one(Reporter::Hooks, false), Ids::default());
    let mut ms = 0;
    let mut says = |report: Report| {
        ms += 1_000;
        activity.report(now(ms), report, &mut ids).unwrap();
        activity.tasks().filter(|task| task.ended.is_none()).map(|task| task.title.as_str().to_string()).collect::<Vec<_>>().join(" ")
    };
    let list = |running: &[&str], background: bool| {
        let running: Vec<_> = running.iter().map(|name| task(name, if *name == "shell" { TaskKind::Command } else { TaskKind::Subagent })).collect();
        saw(json!({ "fact": "tasks", "running": running, "background": background }))
    };
    says(Report::Started);
    ["a", "b", "c"].into_iter().for_each(|name| _ = says(saw(began(name, TaskKind::Subagent))));
    says(saw(began("shell", TaskKind::Command)));
    says(saw(json!({ "fact": "task_ended", "task": "a", "result": "42" })));
    assert_eq!(says(list(&["shell"], true)), "b c shell", "one of three stopped");
    assert_eq!(says(list(&["b", "shell"], true)), "b c shell", "one goes on in the background");
    assert_eq!(says(list(&["shell"], true)), "c shell", "it was there, and isn't any more");
    assert_eq!(says(list(&[], true)), "c", "a command is never in front");
    assert_eq!(says(list(&[], false)), "", "the turn is over, and nothing is in front of it");
}

/// What happens in a turn or a task is nothing to store, however often it is said.
#[test]
fn only_a_beginning_and_an_end_are_stored() {
    let kept = |reports: Vec<Report>| {
        let before = [Report::Started, Step::Now.report(), Step::Clear.report(), Step::TurnBegan.report(), Step::Began(1).report(), saw(json!({ "fact": "model", "model": "opus" }))];
        serde_json::to_string(&after(Reporter::Link, false, before.into_iter().chain(reports)).0.kept()).unwrap()
    };
    let quiet = [
        json!({ "fact": "task_output", "task": "command" }),
        json!({ "fact": "model", "model": "opus" }),
        json!({ "fact": "context", "used": 1, "window": 2 }),
        json!({ "fact": "tasks", "running": [task("command", TaskKind::Command)] }),
        json!({ "fact": "todos", "todos": [] }),
    ];
    assert_eq!(kept(quiet.map(saw).into_iter().chain([talks(None)]).collect()), kept(vec![]));
    for lasts in [Step::TurnEnded, Step::Began(0), Step::Ended(1), Step::Prompted, Step::Dialog, Step::Clear, Step::Quota, Step::Exits(true)] {
        assert_ne!(kept(vec![lasts.report()]), kept(vec![]), "{lasts:?}");
    }
}

/// Everything else that a task prints stays with its harness. What it printed at its end can come after that.
#[test]
fn lines_that_somebody_watches_for_are_told_with_their_task() {
    let mut activity = after(Reporter::Link, false, [Report::Started, Step::Now.report(), Step::Began(0).report()]).0;
    let id = activity.tasks().next().unwrap().task;
    assert_eq!((activity.task(&line("watch")), activity.task(&line("other"))), (Some(id), None));
    let before = stored(&activity);
    let mut prints = |output: Value| {
        let mut fact = json!({ "fact": "task_output" });
        fact.as_object_mut().unwrap().extend(output.as_object().unwrap().clone());
        let told = |came| if let Came::Matched { task, lines, more } = came { (task.task, lines, more) } else { panic!("{came:?}") };
        activity.report(now(9_000), saw(fact), &mut Ids::default()).unwrap().into_iter().map(told).collect::<Vec<_>>()
    };
    let ready = || vec![line("ready"), line("ready again")];
    assert_eq!(prints(json!({ "task": "watch", "matched": ["ready", "ready again"], "more_matched": 3 })), [(id, ready(), Some(3.into()))]);
    for nothing in [json!({ "task": "watch" }), json!({ "task": "watch", "matched": [] }), json!({ "task": "nobody's", "matched": ["ready"] })] {
        assert_eq!(prints(nothing.clone()), [], "{nothing}");
    }
    assert_eq!(stored(&activity), before, "nothing of it is stored");
    activity.report(now(9_001), Step::Ended(0).report(), &mut Ids::default()).unwrap();
    let late = activity.report(now(9_002), saw(json!({ "fact": "task_output", "task": "watch", "matched": ["done"] })), &mut Ids::default()).unwrap();
    assert!(matches!(&late[..], [Came::Matched { task, .. }] if task.task == id && task.ended.is_some()), "{late:?}");
    // More than are told at once are only counted, by whoever reports.
    let many = |n: usize| serde_json::from_value::<Fact>(json!({ "fact": "task_output", "task": "watch", "matched": vec!["ready"; n] }));
    assert!(many(20).is_ok() && many(21).unwrap_err().to_string().contains("20"));
}

/// How its last turn ended is said for as long as nothing new begins. An integration that comes back can't know it.
#[test]
fn an_idle_agent_says_how_its_turn_ended() {
    let ends = |how: &str| saw(json!({ "fact": "turn_ended", "how": how, "message": "overloaded" }));
    let state = |reports: Vec<Report>| {
        let (activity, _) = after(Reporter::Link, false, [Report::Started, Step::Now.report(), Step::TurnBegan.report()].into_iter().chain(reports));
        let ActivityState::Idle(idle) = activity.state(at(0), &[]) else { return ("not idle".into(), None) };
        let after = idle.after.map_or("nobody knows".into(), |after| format!("{after:?}"));
        (after, activity.last_words().map(|line| line.as_str().to_string()))
    };
    for (how, after) in [("finished", "Finished"), ("question", "Question"), ("failed", "Failed"), ("interrupted", "Interrupted")] {
        assert_eq!(state(vec![ends(how)]), (after.into(), Some("overloaded".into())));
    }
    assert_eq!(state(vec![ends("failed"), Step::Now.report()]).0, "Failed", "said once more that none runs");
    assert_eq!(state(vec![Step::Now.report()]), ("nobody knows".into(), None), "it ended while the link was gone");
    assert_eq!(state(vec![ends("failed"), Step::TurnBegan.report(), Step::Now.report()]), ("nobody knows".into(), None));
}

/// Each state with everything on that comes after it in the order: the first one is told.
#[test]
fn the_first_that_fits_is_told() {
    let everything = [Step::Started, Step::Now, Step::Began(1), Step::TurnBegan, Step::Quota, Step::Asked, Step::LinkLost, Step::Exits(false)];
    let told = |n: usize| word(&after(Reporter::Link, true, everything[..n].iter().map(|step| step.report())).0.state(at(8000), &[]));
    let told: Vec<_> = (0..=everything.len()).map(told).collect();
    assert_eq!(told, ["not_started", "unknown", "idle", "waiting_on_background", "working", "parked", "needs_user", "unknown", "exited failed"]);
}

/// It says for what, of the question that was asked first. One that is told again is the same one.
#[test]
fn who_needs_the_user_says_for_what() {
    let opens = |dialog: &str, waits_for: Value| saw(json!({ "fact": "dialog_opened", "dialog": dialog, "question": "?", "waits_for": waits_for }));
    let closes = |dialog: &str| saw(json!({ "fact": "dialog_closed", "dialog": dialog }));
    let asks = || Report::Asked(NeedsUser { ask: ask(), waits_for: Some(WaitsFor::Question) });
    let needs = |reports: Vec<Report>| match after(Reporter::Link, false, [Report::Started, Step::Now.report()].into_iter().chain(reports)).0.state(at(0), &[]) {
        ActivityState::NeedsUser(needs) => Some((needs.ask == ask(), needs.waits_for)),
        _ => None,
    };
    let permission = || opens("d", json!("permission"));
    assert_eq!(needs(vec![permission()]), Some((false, Some(WaitsFor::Permission))));
    assert_eq!(needs(vec![opens("d", Value::Null), asks()]), Some((false, None)), "nobody said for what");
    assert_eq!(needs(vec![asks(), permission()]), Some((true, Some(WaitsFor::Question))));
    assert_eq!(needs(vec![permission(), asks(), closes("d")]), Some((true, Some(WaitsFor::Question))));
    assert_eq!(needs(vec![permission(), closes("d")]), None);
    // One that a snapshot has twice is one.
    let snapshot = || {
        saw(json!({ "fact": "now", "turn": true, "running": [], "dialogs": [{ "dialog": "d", "question": "?", "waits_for": "sign_in" }, { "dialog": "d", "question": "?", "waits_for": "sign_in" }] }))
    };
    assert_eq!(needs(vec![snapshot()]), Some((false, Some(WaitsFor::SignIn))));
    assert_eq!(needs(vec![snapshot(), closes("d")]), None);
    assert_eq!(needs(vec![permission(), snapshot(), closes("d")]), None);
    // What it asks stands beside it, and since when: as it was told first, in the words of the last time.
    let asks = |reports: Vec<Report>| {
        let activity = after(Reporter::Link, false, [Report::Started, Step::Now.report()].into_iter().chain(reports)).0;
        let again = Activity::again(stored(&activity), now(9_000));
        assert!(activity.dialogs().eq(again.dialogs()), "the next core knows as much");
        activity.dialogs().map(|(_, question, since)| (question.as_str().to_string(), since.ms())).collect::<Vec<_>>()
    };
    let says = |question: &str| saw(json!({ "fact": "dialog_opened", "dialog": "d", "question": question }));
    assert_eq!(asks(vec![says("May it?"), says("May it now?")]), [("May it now?".into(), 2_000)]);
    assert_eq!(asks(vec![says("May it?"), closes("d"), says("Once more?")]), [("Once more?".into(), 4_000)]);
    assert_eq!(asks(vec![says("May it?"), closes("d")]), []);

    // One turn can ask for as many permissions as it likes, one after the other.
    let many = (0..100).flat_map(|i| [opens(&format!("d{i}"), json!("permission")), closes(&format!("d{i}"))]);
    assert_eq!(needs(many.chain([permission()]).collect()), Some((false, Some(WaitsFor::Permission))));
}

/// The two rules for a harness without a link.
#[test]
fn a_silent_hook_claims_nothing() {
    let state = |reports: Vec<Report>, now: i64| word(&after(Reporter::Hooks, false, reports).0.state(at(now), &[]));
    let first = || talks(None);
    assert_eq!(state(vec![Report::Started], 1_000_000), "unknown", "no hook ever came");
    assert_eq!(state(vec![Report::Started, first()], 1_000_000), "idle");

    let prompted = || vec![Report::Started, first(), Report::Prompted];
    assert_eq!(state(prompted(), 2000 + TURN_WAIT_MS - 1), "working", "its turn is about to begin");
    assert_eq!(state(prompted(), 2000 + TURN_WAIT_MS), "unknown", "its hook should have come");
    assert_eq!(after(Reporter::Hooks, false, prompted()).0.changes_at(), Some(at(2000 + TURN_WAIT_MS)));
    let late = prompted().into_iter().chain([saw(json!({ "fact": "turn_began" }))]).collect();
    assert_eq!(state(late, 1_000_000), "working", "it came late");
    // (what a hook says of something else is no sign of the turn)
    let other = prompted().into_iter().chain([saw(json!({ "fact": "context", "used": 1, "window": 2 }))]).collect();
    assert_eq!(state(other, 1_000_000), "unknown");
}

/// 58 of 76 failures of v1 held a finished result.
#[test]
fn whoever_gave_a_result_is_done() {
    let ended = |end: Value| {
        let (activity, _) = after(Reporter::Link, false, [Report::Started, Step::Now.report(), saw(began("t", TaskKind::Subagent)), saw(end)]);
        activity.tasks().next().unwrap().outcome.clone().unwrap()
    };
    let end = |more: Value| {
        let mut end = json!({ "fact": "task_ended", "task": "t" });
        end.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        ended(end)
    };
    let with = end(json!({ "exit": { "code": 1 }, "failed": true, "message": "no such tool", "result": "All is well.", "warnings": ["`lint` wasn't there."] }));
    assert_eq!(serde_json::to_value(with).unwrap(), json!({ "result": "done", "warnings": ["`lint` wasn't there.", "no such tool", "Its program ended with code 1 after that."] }));
    // However many there are, an outcome has as many as one may have, and how it ended is among them.
    let many: Vec<_> = (0..32).map(|n| n.to_string()).collect();
    let over = end(json!({ "exit": { "code": 1 }, "failed": true, "message": "no such tool", "result": "All is well.", "warnings": many }));
    let Outcome::Done(done) = serde_json::from_value(serde_json::to_value(over).unwrap()).unwrap() else { panic!() };
    let last = done.warnings.iter().map(|it| it.to_string()).collect::<Vec<_>>();
    assert_eq!((last.len(), &last[29..]), (32, &["29", "no such tool", "Its program ended with code 1 after that."].map(String::from)[..]));
    assert!(serde_json::from_value::<Outcome>(json!({ "result": "done", "warnings": vec!["w"; 33] })).is_err());
    assert!(matches!(end(json!({ "failed": true })), Outcome::Failed(why) if why.code == ErrorCode::ProgramFailed));
    assert!(matches!(end(json!({ "exit": { "signal": 9 } })), Outcome::Failed(_)));
    assert!(matches!(end(json!({ "exit": { "signal": 15 }, "stopped": true })), Outcome::Stopped(by) if by.by == Some(Caller::Agent { agent: agent(1), role: AgentRole::TabAgent })));
    assert!(matches!(end(json!({})), Outcome::Done(_)));
    // What a command printed is no result.
    assert!(matches!(end(json!({ "exit": { "code": 1 }, "output": "3 tests failed" })), Outcome::Failed(_)));

    // An account without room isn't a failure of the program.
    let (activity, _) = after(Reporter::Link, true, [Step::Started, Step::Now, Step::Quota, Step::Exits(false)].map(Step::report));
    assert!(matches!(activity.state(at(0), &[]), ActivityState::Exited(over) if matches!(&over.outcome, Outcome::Failed(why) if why.code == ErrorCode::QuotaExhausted)));
}

/// What ended with it.
#[test]
fn a_warning_says_only_what_was_so() {
    let runs = [Report::Started, Step::Now.report(), saw(began("build", TaskKind::Command))];
    let (activity, _) = after(Reporter::Link, false, runs);
    assert!(serde_json::to_value(activity.kept()).unwrap().get("warnings").is_none(), "nothing went wrong yet");
    let mut over = Activity::again(stored(&activity), now(10));
    over.report(now(11), Step::Exits(true).report(), &mut Ids(100)).unwrap();
    let ActivityState::Exited(it) = over.state(at(11), &[]) else { panic!() };
    assert_eq!(serde_json::to_value(it.outcome).unwrap()["warnings"], json!(["“build” was still running and ended with it."]));
}

#[test]
fn a_subagent_has_the_title_it_was_asked_for_with() {
    let asked = || saw(json!({ "fact": "subagent_asked", "agent_type": "Explore", "title": "Find the port" }));
    let begins = |name: &str| saw(json!({ "fact": "task_began", "task": name, "kind": "subagent", "title": "Explore", "agent_type": "Explore" }));
    for reports in [vec![asked(), begins("a"), begins("b")], vec![begins("a"), asked(), begins("b")]] {
        let (activity, _) = after(Reporter::Link, false, [Report::Started, Step::Now.report()].into_iter().chain(reports));
        assert_eq!(activity.tasks().map(|task| task.title.as_str()).collect::<Vec<_>>(), ["Find the port", "Explore"]);
    }
}

#[test]
fn it_stays_small_and_forgets_nothing_that_runs() {
    let (mut activity, mut ids) = (one(Reporter::Link, false), Ids::default());
    let mut say = |report| activity.report(now(0), report, &mut ids).map(ended);
    for step in [Step::Started, Step::Now] {
        say(step.report()).unwrap();
    }
    for i in 0..RUNNING_MAX {
        assert_eq!(say(saw(began(&format!("t{i}"), TaskKind::Command))), Ok(0));
    }
    assert_eq!(say(saw(began("one more", TaskKind::Command))), Ok(0));
    assert_eq!(activity.held().count(), RUNNING_MAX);
    let mut say = |report| activity.report(now(0), report, &mut ids).map(ended);
    // All that a list ends is there to be read, and gone when no hook can speak of it any more.
    assert_eq!(say(saw(json!({ "fact": "tasks", "running": [task("t0", TaskKind::Command)] }))), Ok(RUNNING_MAX - 1));
    activity.report(now(2 * HOOK_MAX_MS as u32), Report::Warned(line("later")), &mut ids).unwrap();
    assert_eq!(activity.tasks().count(), RUNNING_MAX);
    activity.report(now(2 * HOOK_MAX_MS as u32 + 1), Report::Warned(line("later")), &mut ids).unwrap();
    assert_eq!((activity.tasks().count(), activity.held().count()), (ENDED_MAX + 1, 1));
}

/// 3,077 notices of v1 said only that a command had been open for four minutes.
#[test]
fn a_stall_takes_evidence_and_is_told_once() {
    const QUIET: u32 = 60_000;
    let start = |kind: &str, more: Value| {
        let mut fact = json!({ "fact": "task_began", "task": "t", "kind": kind, "title": "t" });
        fact.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let (activity, _) = after(Reporter::Link, false, [Report::Started, Step::Now.report(), saw(fact)]);
        let task = activity.tasks().next().unwrap().task;
        (activity, task)
    };
    // (it began at 2 s)
    let (mut activity, task) = start("command", json!({}));
    assert_eq!(activity.stalled(task, at(0), at(61_999), QUIET), None, "not long enough");
    assert_eq!(activity.stalled(task, at(50_000), at(62_000), QUIET), None, "it computes");
    assert_eq!(activity.stalled(task, at(50_000), at(109_999), QUIET), None);
    assert_eq!(activity.stalled(task, at(50_000), at(110_000), QUIET), Some(at(50_000)));
    assert_eq!(activity.stalled(task, at(50_000), at(500_000), QUIET), None, "once");
    activity.report(now(500_000), saw(json!({ "fact": "task_output", "task": "t" })), &mut Ids::default()).unwrap();
    assert_eq!(activity.stalled(task, at(50_000), at(559_999), QUIET), None, "it printed something");
    assert_eq!(activity.stalled(task, at(50_000), at(560_000), QUIET), Some(at(500_000)), "and is quiet again");
    activity.report(now(600_000), saw(json!({ "fact": "task_ended", "task": "t" })), &mut Ids::default()).unwrap();
    assert_eq!(activity.stalled(task, at(590_000), at(900_000), QUIET), None, "it ended");

    for (kind, more, stalls) in
        [("watch", json!({}), true), ("subagent", json!({}), true), ("timer", json!({}), false), ("detached", json!({}), false), ("command", json!({ "elsewhere": true }), false)]
    {
        let (mut activity, task) = start(kind, more);
        assert_eq!(activity.stalled(task, at(0), at(900_000), QUIET).is_some(), stalls, "{kind}");
        // The next core doesn't tell it again. It asks again whether nothing happens, from when it began.
        let mut again = Activity::again(stored(&activity), now(900_000));
        assert_eq!(again.stalled(task, at(0), at(9_000_000), QUIET), None, "{kind}");
        assert_eq!(again.stalled(task, at(1_000_000), at(9_000_000), QUIET).is_some(), stalls, "{kind}, after it computed again");
    }
    let (activity, task) = start("command", json!({}));
    let mut again = Activity::again(stored(&activity), now(900_000));
    assert_eq!([at(959_999), at(960_000)].map(|at| again.stalled(task, Wall::at(0), at, QUIET)), [None, Some(at(900_000))]);
    let (mut activity, task) = start("command", json!({ "timeout_ms": 600_000 }));
    assert_eq!(activity.stalled(task, at(0), at(601_999), QUIET), None, "its own limit isn't over");
    assert!(activity.stalled(task, at(0), at(602_000), QUIET).is_some());
}

#[test]
fn only_the_users_own_choice_replaces_a_model() {
    let (activity, _) = after(Reporter::Link, false, [Step::Started, Step::Now, Step::Quota].map(Step::report));
    let ActivityState::Parked(parked) = activity.state(at(0), &[]) else { panic!() };
    let (a, b) = (line("a"), line("b"));
    let park = OutOfRoom::Park(parked.clone());
    for (using, fallback, can_switch, then) in [
        (Some(&a), Some(&b), true, OutOfRoom::GoOnWith(b.clone())),
        (Some(&a), None, true, park.clone()),
        (Some(&b), Some(&b), true, park.clone()), // the fallback has no room, either
        (Some(&a), Some(&b), false, park),
    ] {
        assert_eq!(parked.clone().or_fallback(using, fallback, can_switch), then);
    }
    // The fallback works: the agent isn't parked any more. The same model said again changes nothing.
    let model = |model: &str| saw(json!({ "fact": "model", "model": model }));
    let after_model = |models: [&str; 2]| {
        let (activity, _) = after(Reporter::Link, false, [Report::Started, Step::Now.report(), model(models[0]), Step::Quota.report(), model(models[1])]);
        word(&activity.state(at(0), &[]))
    };
    assert_eq!([after_model(["a", "a"]), after_model(["a", "b"])], ["parked", "idle"]);
}

/// An old core once told its workers to call a tool that a new version of an extension had renamed.
#[test]
fn an_integration_is_compared_with_what_is_counted_on() {
    let said: Integration = serde_json::from_value(json!({ "harness": "pi", "version": "2.0.1", "tools": ["wait", "agent_send"], "abilities": [] })).unwrap();
    let fit = |version: &str, tools: &[&str]| said.fit(&line(version), &tools.iter().map(|tool| line(tool)).collect::<Vec<_>>());
    assert_eq!(fit("2.0.1", &["wait"]), Fit::Fits);
    assert_eq!(fit("2.0.2", &["wait"]), Fit::Restart { missing: vec![] });
    assert_eq!(fit("2.0.2", &["wait", "bg_wait", "bg_wait"]), Fit::Restart { missing: vec![line("bg_wait")] });
    assert_eq!(fit("2.0.1", &["lint"]), Fit::Lacks { missing: vec![line("lint")] });
}

#[test]
fn a_cut_list_can_add_work_but_never_end_it() {
    let partial = saw(json!({"fact":"tasks", "background":true, "cut":true, "running":[task("new", TaskKind::Watch)]}));
    let (it, _) = after(Reporter::Hooks, false, [Report::Started, saw(began("first", TaskKind::Command)), partial]);
    assert_eq!(it.held().count(), 2);
}
