//! Hooks are programs side by side: one can overtake another, and come twice. Of each thing the newest word counts, by when
//! its hook began. A task has a beginning and an end, in whichever order they come. An end that was told stays.
//!
//! So whoever listens knows the same in the end as if each had come at once, but for what is `WEAK`. What the core says
//! itself (a prompt, a child, a question of `ask_user`) is known at once, so no hook that began later came before it.
//!
//! And a core that is killed on the way, wherever that is, makes no difference: `a_new_core_knows_what_the_old_one_would`.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

use deckhand_protocol::{
    activity::{Activity, Came, NewIds, Now, Odd, Report, Reporter, Seen},
    agent::TaskRow,
    caller::AgentRole,
    id::{AskId, TaskId},
    number::Serial,
    text::{HarnessId, Line, Wall},
};
use proptest::{collection::vec, prelude::*};
use serde_json::{Value, json};

/// Tasks are counted up. A question has the same id whenever it is asked.
#[derive(Clone, Default)]
struct Ids(u64);
impl NewIds for Ids {
    fn task(&mut self, _: &Line) -> TaskId {
        self.0 += 1;
        format!("task_{}", self.0).parse().unwrap()
    }
    fn ask(&mut self, dialog: &Line) -> AskId {
        format!("ask_{}", dialog.as_str().len()).parse().unwrap()
    }
}

/// What is reported, and by whom.
#[derive(Clone)]
struct Said {
    fact: Value,
    by_hook: bool,
    report: Report,
    /// The conversation that this hook names beside.
    of: Option<Value>,
}
fn seen(facts: &[Value]) -> Seen {
    Seen { began: None, conversation: None, facts: facts.iter().map(|fact| serde_json::from_value(fact.clone()).unwrap()).collect() }
}
fn hook(fact: Value) -> Said {
    Said { report: Report::Saw(seen(std::slice::from_ref(&fact))), fact, by_hook: true, of: None }
}
fn core(report: Report) -> Said {
    Said { fact: json!(format!("{report:?}")), by_hook: false, report, of: None }
}
fn task(name: &str, kind: &str) -> Value {
    json!({ "task": name, "kind": kind, "title": name })
}
fn begins(name: &str, kind: &str) -> Said {
    let mut fact = task(name, kind);
    fact["fact"] = "task_began".into();
    hook(fact)
}
fn child(agent: u32, runs: bool) -> Said {
    let agent = format!("agt_{agent}").parse().unwrap();
    let done = || serde_json::from_value(json!({ "result": "done", "warnings": [] })).unwrap();
    core(if runs { Report::ChildRuns { agent, title: Line::new("a child").unwrap() } } else { Report::ChildEnded { agent, outcome: done() } })
}

/// By both clocks, in milliseconds.
fn now(ms: u64) -> Now {
    Now { wall: Wall::at(ms as i64), clock: Serial::new(ms * 1_000_000).unwrap() }
}
fn one() -> Activity {
    let mut activity = Activity::new("agt_1".parse().unwrap(), AgentRole::TabAgent, HarnessId::new("claude").unwrap(), None, Reporter::Hooks, false);
    activity.report(now(0), Report::Started, &mut Ids::default()).unwrap();
    activity
}

/// Whoever is told what ends, and keeps it.
#[derive(Clone, Default)]
struct Listener {
    ids: Ids,
    told: BTreeMap<TaskId, TaskRow>,
    runs: BTreeSet<TaskId>,
    stalls: BTreeMap<TaskId, Wall>,
    /// The turns: how many began, and how each ended.
    began: usize,
    ended: Vec<String>,
}
impl Listener {
    /// `said` at `ms`, and `late` it comes later than that.
    fn hears(&mut self, activity: &mut Activity, ms: u64, late: u64, said: &Said) -> Result<usize, Odd> {
        let mut report = said.report.clone();
        if let Report::Saw(seen) = &mut report {
            seen.began = Some(now(ms).clock);
            seen.conversation = seen.conversation.take().or_else(|| said.of.as_ref().map(|id| serde_json::from_value(json!({ "conversation": id })).unwrap()));
        }
        let came = activity.report(now(ms + late), report, &mut self.ids);
        activity.check().unwrap();
        for came in came.iter().flatten() {
            match came {
                Came::Task(row) => {
                    assert!(row.ended.is_some(), "told as ended, and it runs: {row:?}");
                    assert_ne!(self.told.insert(row.task, row.clone()).as_ref(), Some(row), "told twice");
                    self.runs.remove(&row.task);
                }
                Came::Began { .. } => self.began += 1,
                Came::Ended { how, message, result } => self.ended.push(format!("{how:?} {message:?} {result:?}")),
                Came::Anew { .. } => self.runs.clear(),
            }
        }
        for row in activity.tasks() {
            match self.told.get(&row.task) {
                // (the next core doesn't have what it printed any more)
                Some(told) => assert_eq!(TaskRow { last_output: row.last_output.clone().and(told.last_output.clone()), ..told.clone() }, *row, "it is something else than was told"),
                None => assert!(row.ended.is_none(), "it ended, and nobody was told: {row:?}"),
            }
            if row.ended.is_none() {
                self.runs.insert(row.task);
            }
        }
        for task in &self.runs {
            assert!(activity.tasks().any(|row| row.task == *task), "{task:?} is gone, and nobody was told");
        }
        came.map(|came| came.iter().filter(|came| matches!(came, Came::Task(_))).count())
    }
    /// Asks of each task whether it stalls.
    fn looks(&mut self, activity: &mut Activity, at: Wall) {
        for task in activity.held().collect::<Vec<_>>() {
            if let Some(since) = activity.stalled(task, Wall::at(0), at, 60) {
                assert!(self.stalls.insert(task, since).is_none_or(|before| before < since), "the same stall again");
            }
        }
    }
    /// All of it that others see: without the times, with them, and which turns were told.
    fn all(&self, activity: &Activity) -> [String; 3] {
        let mut ended = self.ended.clone();
        ended.sort();
        [self.knows(activity, false), self.knows(activity, true), format!("{} turns began, and ended: {ended:?}", self.began)]
    }
    /// Which id a task has, and which of them comes first, is a matter of who came first.
    fn knows(&self, activity: &Activity, times: bool) -> String {
        let when = |at: Wall| if times { at } else { Wall::at(0) };
        let plain = |row: &TaskRow| format!("{:?}", TaskRow { task: "task_1".parse().unwrap(), started: when(row.started), ended: row.ended.map(when), ..row.clone() });
        let mut told: Vec<_> = self.told.values().map(plain).collect();
        let mut runs: Vec<_> = activity.tasks().filter(|row| row.ended.is_none()).map(plain).collect();
        told.sort();
        runs.sort();
        let state = |at| {
            let state = format!("{:?}", activity.state(Wall::at(at)));
            if state.starts_with("WaitingOnBackground") { "WaitingOnBackground".into() } else { state }
        };
        let talks = (activity.conversation(), activity.model(), activity.context().map(|it| it.used), activity.last_words());
        format!("{} | {} | {:?}, held: {}, {talks:?}\n     told {told:#?}\n     runs {runs:#?}", state(10_000), state(9_000_000), activity.changes_at(), activity.held().count())
    }
}

/// One task and everything that can be said of it.
fn of_tasks() -> Vec<Said> {
    vec![
        begins("t", "command"),
        hook(json!({ "fact": "task_ended", "task": "t", "exit": { "code": 1 }, "message": "no such file" })),
        hook(json!({ "fact": "task_ended", "task": "t", "exit": { "code": 1 }, "result": "42" })),
        hook(json!({ "fact": "tasks", "running": [task("t", "command")] })),
        hook(json!({ "fact": "tasks", "running": [] })),
        begins("u", "watch"),
    ]
}
fn of_turns() -> Vec<Said> {
    let asked = json!({ "ask": "ask_1000", "waits_for": "question" });
    vec![
        hook(json!({ "fact": "turn_began" })),
        hook(json!({ "fact": "turn_ended", "how": "finished" })),
        hook(json!({ "fact": "turn_ended", "how": "failed", "message": "overloaded" })),
        hook(json!({ "fact": "turn_ended", "how": "finished", "result": "42" })),
        hook(json!({ "fact": "dialog_opened", "dialog": "d", "question": "?", "waits_for": "permission" })),
        hook(json!({ "fact": "dialog_closed", "dialog": "d" })),
        hook(json!({ "fact": "quota_exhausted" })),
        hook(json!({ "fact": "model", "model": "a" })),
        hook(json!({ "fact": "model", "model": "b" })),
        core(Report::Prompted),
        core(Report::Asked(serde_json::from_value(asked).unwrap())),
        core(Report::AskEnded("ask_1000".parse().unwrap())),
    ]
}
fn of_everything() -> Vec<Said> {
    let explores = |name: &str| hook(json!({ "fact": "task_began", "task": name, "kind": "subagent", "title": "Explore", "agent_type": "Explore" }));
    let mut all = of_tasks();
    all.extend(of_turns());
    all.extend([
        hook(json!({ "fact": "task_output", "task": "t" })),
        begins("s", "subagent"),
        hook(json!({ "fact": "tasks", "running": [task("s", "subagent")], "background": true })),
        hook(json!({ "fact": "tasks", "running": [], "background": true })),
        begins("server", "detached"),
        begins("timer", "timer"),
        hook(json!({ "fact": "subagent_asked", "agent_type": "Explore", "title": "Find the port" })),
        explores("e"),
        explores("f"),
        child(2, true),
        child(2, false),
    ]);
    all
}

/// What can still depend on the order, and why it is left so.
type Weak = (&'static str, Part, fn(&[&Said]) -> bool);
#[derive(Clone, Copy, PartialEq)]
enum Part {
    What,
    /// Only when something was.
    When,
    Turns,
}
use Part::{Turns, What, When};
const WEAK: [Weak; 8] = [
    ("two different ends of one task: the first that comes was told, and stays", What, |said| each_task(said, |t| t.matches('E').count() > 1)),
    ("a name that is used again at once, or of which a list says something else: two runs look like one", What, |said| {
        each_task(said, |t| {
            t.find('B').is_some_and(|begins| begins > 0 && !t[..begins].bytes().all(|c| c == b'-')) || t.matches('B').count() > 1 || t.find('-').is_some_and(|gone| t[gone..].contains('L'))
        })
    }),
    ("the title of a subagent that ended before the hook came that asked for it", What, |said| has(said, "subagent_asked") > 0 && each_task(said, |t| t.contains('B') && t.ends_with('-'))),
    ("two subagents of one type at once: nobody says which of them was asked for", What, |said| has(said, "subagent_asked") > 0 && has(said, "Explore\",\"fact\":\"task_began") > 1),
    ("two changes of the model beside a spent quota: which of them it was exhausted with", What, |said| has(said, "quota_exhausted") > 0 && has(said, "\"fact\":\"model\"") > 2),
    ("when it began, if a list had it and its end was told before its beginning came", When, |said| each_task(said, |t| t.contains('L') && (t.contains('B') || t.contains("LL")))),
    ("when it ended, if more than one says so: by the first that comes", When, |said| each_task(said, |t| t.contains("-E") || t.contains("--"))),
    ("the first of two turns that began, or ended, if it comes after the second: only the newer is told", Turns, |said| has(said, "turn_began") > 1 || has(said, "turn_ended") > 1),
];
fn has(said: &[&Said], what: &str) -> usize {
    said.iter().filter(|said| said.fact.to_string().contains(what)).count()
}
/// Of each task what is said of it: `B`egins, `E`nds, `L`isted, and `-` for a list without it.
fn each_task(said: &[&Said], look: fn(&str) -> bool) -> bool {
    ["t", "u", "s", "server", "timer", "e", "f"].into_iter().any(|name| {
        let is_subagent = !["t", "u", "server", "timer"].contains(&name);
        let mut was_listed = false;
        let mut says = |said: &&Said| match said.fact["fact"].as_str() {
            Some("task_began") if said.fact["task"] == name => Some('B'),
            Some("task_ended") if said.fact["task"] == name => Some('E'),
            Some("tasks") if said.fact["running"].as_array().unwrap().iter().any(|task| task["task"] == name) => {
                was_listed = true;
                Some('L')
            }
            // (a list of the background says nothing of a subagent that no list had)
            Some("tasks") => (said.fact["background"] != true || !is_subagent || was_listed).then_some('-'),
            _ => None,
        };
        look(&said.iter().filter_map(&mut says).collect::<String>())
    })
}

/// Every order in which these can come. `left`: which aren't there yet.
fn each_order(activity: &Activity, l: &Listener, said: &[&Said], left: &mut Vec<usize>, order: &mut Vec<usize>, then: &mut impl FnMut(&Activity, &Listener, &[usize])) {
    if left.is_empty() {
        return then(activity, l, order);
    }
    for at in 0..left.len() {
        // (what the core says is there before every hook that began later)
        if left[..at].iter().any(|i| !said[*i].by_hook) {
            break;
        }
        let i = left.remove(at);
        let (mut next, mut l) = (activity.clone(), l.clone());
        _ = l.hears(&mut next, i as u64 + 1, if said[i].by_hook { 100 } else { 0 }, said[i]);
        order.push(i);
        each_order(&next, &l, said, left, order, then);
        order.pop();
        left.insert(at, i);
    }
}
/// Every way to say `long` things of these, one after the other.
fn each_story(of: &[Said], long: usize, look: impl Fn(&[&Said]) + Sync) {
    std::thread::scope(|threads| {
        for first in of {
            let look = &look;
            threads.spawn(move || {
                for n in 0..of.len().pow(long as u32 - 1) {
                    let rest = (0..long as u32 - 1).map(|digit| &of[n / of.len().pow(digit) % of.len()]);
                    look(&std::iter::once(first).chain(rest).collect::<Vec<_>>());
                }
            });
        }
    });
}
fn names(said: &[&Said]) -> Vec<String> {
    said.iter().map(|said| said.fact.to_string()).collect()
}

/// Every story that depends on the order does so for a reason that is named, and each reason is one of some story.
#[test]
fn only_what_is_named_depends_on_the_order() {
    let (unnamed, needed) = (Mutex::new(BTreeMap::new()), Mutex::new([0; WEAK.len()]));
    let stories = |of: &[Said], long| {
        each_story(of, long, |said| {
            let mut wanted = None;
            // (the first order is the one in which they began)
            each_order(&one(), &Listener::default(), said, &mut (0..said.len()).collect(), &mut vec![], &mut |activity, l, order| {
                let knows = l.all(activity);
                let wanted: &[String; 3] = wanted.get_or_insert_with(|| knows.clone());
                let differs = |part: Part| knows[part as usize] != wanted[part as usize];
                // (whatever makes something else of it makes it of another time)
                let parts = [What, When, Turns].into_iter().filter(|part| differs(*part) && !(*part == When && differs(What)));
                for part in parts {
                    let why: Vec<_> = (0..WEAK.len()).filter(|i| (WEAK[*i].1 == part || part == When && WEAK[*i].1 == What) && WEAK[*i].2(said)).collect();
                    match why[..] {
                        [] => _ = unnamed.lock().unwrap().entry(names(said)).or_insert_with(|| format!("came as {order:?}\n   {}\n   in order {}", knows[part as usize], wanted[part as usize])),
                        [why] => needed.lock().unwrap()[why] += 1,
                        _ => {}
                    }
                }
            });
        });
    };
    stories(&of_tasks(), 5);
    stories(&of_turns(), 4);
    stories(&of_everything(), 3);
    let (unnamed, needed) = (unnamed.into_inner().unwrap(), needed.into_inner().unwrap());
    unnamed.iter().take(5).for_each(|(names, why)| println!("{names:#?} {why}"));
    assert_eq!(unnamed.len(), 0, "stories that depend on the order, and nobody says why");
    WEAK.iter().zip(needed).for_each(|((why, ..), needed)| assert!(needed > 0, "nothing depends on this: {why}"));
}

#[test]
fn a_repeat_changes_nothing() {
    each_story(&of_everything(), 3, |said| {
        let (mut activity, mut l) = (one(), Listener::default());
        for (i, now) in said.iter().enumerate() {
            _ = l.hears(&mut activity, i as u64 + 1, 0, now);
            for (j, before) in said[..=i].iter().enumerate().filter(|(_, said)| said.by_hook) {
                let (mut again, mut l2) = (activity.clone(), l.clone());
                _ = l2.hears(&mut again, j as u64 + 1, 100, before);
                assert_eq!(l.all(&activity), l2.all(&again), "{:?}: {} came again", names(said), before.fact);
            }
        }
    });
}

fn talks(id: &str, resumed: Option<bool>) -> Said {
    let names = json!({ "conversation": id, "resumed": resumed });
    let report = Report::Saw(Seen { conversation: serde_json::from_value(names.clone()).unwrap(), ..seen(&[]) });
    Said { report, fact: json!({ "fact": "conversation", "conversation": id, "resumed": resumed }), by_hook: true, of: None }
}
fn of_conversations() -> Vec<Said> {
    vec![
        talks("conv_a", Some(false)),
        talks("conv_a", None),
        talks("conv_b", Some(true)),
        talks("conv_b", None),
        hook(json!({ "fact": "turn_began" })),
        hook(json!({ "fact": "turn_ended", "how": "failed", "message": "overloaded", "result": "42" })),
        begins("t", "command"),
        hook(json!({ "fact": "tasks", "running": [task("t", "command")] })),
        hook(json!({ "fact": "dialog_opened", "dialog": "d", "question": "?" })),
        hook(json!({ "fact": "context", "used": 7, "window": 9 })),
        hook(json!({ "fact": "model", "model": "a" })),
    ]
}
/// **Of what was seen before another conversation began nothing is left, in whichever order it comes,** but for what is the
/// program's. The same start said twice is one start. (Each hook names the conversation that it is of, as Claude's do.)
#[test]
fn another_conversation_begins_with_nothing() {
    let unlike = Mutex::new(BTreeMap::new());
    each_story(&of_conversations(), 4, |said| {
        // Said by hand: what comes before the first that is named is of that one, too. Another id is another one, and so is the same that
        // begins again.
        let first = said.iter().find(|said| said.fact["fact"] == "conversation").map(|said| said.fact["conversation"].clone());
        let (mut id, mut since) = (first, 0);
        let mut said: Vec<Said> = said.iter().copied().cloned().collect();
        for (i, said) in said.iter_mut().enumerate() {
            if said.fact["fact"] == "conversation" {
                let its = Some(said.fact["conversation"].clone());
                if id != its || said.fact["resumed"].is_boolean() {
                    since = i;
                }
                id = its;
            } else {
                said.of = id.clone();
            }
        }
        let said = &said.iter().collect::<Vec<_>>()[..];
        // (There and back: if both are named within one moment, and nobody says that the first goes on, it can look as if the second
        // had come last.)
        let ids: Vec<_> = said.iter().filter(|said| said.fact["fact"] == "conversation").map(|said| (said.fact["conversation"].clone(), said.fact["resumed"].is_boolean())).collect();
        let there_and_back = ids.iter().enumerate().any(|(i, back)| !back.1 && ids[..i].iter().skip_while(|there| there.0 != back.0).any(|there| there.0 != back.0));
        // What one would know that was never told of anything before, and of which only the program's is left. (Unless the hook
        // that says that comes late: it says nothing any more.)
        let wanted = [true, false].map(|with_the_programs| {
            let (mut plain, mut l) = (one(), Listener::default());
            for (i, said) in said.iter().enumerate().filter(|(i, said)| *i >= since || with_the_programs && said.fact["fact"] == "model") {
                _ = l.hears(&mut plain, i as u64 + 1, if said.by_hook { 100 } else { 0 }, said);
            }
            l.knows(&plain, false).split("told").next().unwrap().to_string()
        });
        each_order(&one(), &Listener::default(), said, &mut (0..said.len()).collect(), &mut vec![], &mut |activity, l, order| {
            let mut twice = (activity.clone(), l.clone());
            for i in (0..said.len()).filter(|i| said[*i].by_hook) {
                assert_eq!(twice.1.hears(&mut twice.0, i as u64 + 1, 100, said[i]).unwrap_or(0), 0);
            }
            let in_order = order.is_sorted();
            for (activity, l) in [(activity, l), (&twice.0, &twice.1)] {
                let knows = l.knows(activity, false).split("told").next().unwrap().to_string();
                if !wanted[..if in_order { 1 } else { 2 }].contains(&knows) && (in_order || !there_and_back) {
                    unlike.lock().unwrap().entry(names(said)).or_insert_with(|| format!("came as {order:?}\n   {knows}\n   and not {}", wanted[0]));
                }
            }
        });
    });
    let unlike = unlike.into_inner().unwrap();
    unlike.iter().take(5).for_each(|(names, why)| println!("{names:#?} {why}"));
    assert_eq!(unlike.len(), 0, "stories in which something is left, or missing");
}

/// All that one hook reports counts in the order in which it says it, also if it comes again.
#[test]
fn what_one_hook_says_counts_in_its_order() {
    let state = |facts: &[Value]| {
        let (mut activity, mut l) = (one(), Listener::default());
        let all = Said { report: Report::Saw(seen(facts)), ..hook(facts[0].clone()) };
        [0, 7].into_iter().for_each(|late| _ = l.hears(&mut activity, 5, late, &all).unwrap());
        serde_json::to_value(activity.state(Wall::at(10))).unwrap()["state"].as_str().unwrap().to_string()
    };
    let task_begins = begins("t", "command").fact;
    let turn = |what: &str| if what == "began" { json!({ "fact": "turn_began" }) } else { json!({ "fact": "turn_ended", "how": "finished" }) };
    let dialog = |what: &str| if what == "opened" { json!({ "fact": "dialog_opened", "dialog": "d", "question": "?" }) } else { json!({ "fact": "dialog_closed", "dialog": "d" }) };
    let ends = json!({ "fact": "task_ended", "task": "t" });
    let lists = json!({ "fact": "tasks", "running": [task("t", "command")] });
    assert_eq!([state(&[turn("began"), turn("ended")]), state(&[turn("ended"), turn("began"), turn("ended"), turn("began")])], ["idle", "working"]);
    let (spent, nothing_runs) = (json!({ "fact": "quota_exhausted" }), json!({ "fact": "now", "turn": false, "running": [], "dialogs": [] }));
    assert_eq!([state(&[spent.clone(), turn("began")]), state(&[turn("began"), spent])], ["working", "parked"]);
    assert_eq!(state(&[nothing_runs, task_begins.clone()]), "waiting_on_background");
    assert_eq!([state(&[turn("began"), dialog("opened")]), state(&[turn("began"), dialog("opened"), dialog("closed")])], ["needs_user", "working"]);
    assert_eq!([state(&[task_begins.clone(), lists.clone()]), state(&[task_begins, ends, lists])], ["waiting_on_background", "idle"]);
}

/// A hook whose clock is ahead counts as of the moment when it came. Otherwise nothing that is said after it would count.
#[test]
fn no_hook_speaks_from_the_future() {
    let (mut activity, mut ids) = (one(), Ids::default());
    let mut says = |ms: u64, began: u64, fact: Value| {
        let report = Report::Saw(Seen { began: Some(now(began).clock), ..seen(&[fact]) });
        activity.report(now(ms), report, &mut ids).unwrap();
        serde_json::to_value(activity.state(Wall::at(ms as i64))).unwrap()["state"].clone()
    };
    assert_eq!(says(1, 90_000, json!({ "fact": "turn_began" })), "working");
    assert_eq!(says(2, 2, json!({ "fact": "turn_ended", "how": "finished" })), "idle");
}

/// A subagent can be asked something more after it stopped, and goes on under its name.
#[test]
fn an_id_stays_with_the_run_it_was_given_to() {
    let [begins, ends, _, listed, gone, _] = &of_tasks()[..] else { panic!() };
    let id = |n: u32| format!("task_{n}").parse::<TaskId>().unwrap();
    // Each: when its hook began. What comes is what is told then, and what runs in the end.
    let story = |said: &[(u64, &Said)]| {
        let (mut activity, mut l) = (one(), Listener::default());
        said.iter().for_each(|(ms, said)| _ = l.hears(&mut activity, *ms, 100, said));
        (l.told.values().map(|row| (row.task, row.ended.unwrap().ms())).collect::<Vec<_>>(), activity.held().collect::<Vec<_>>())
    };
    assert_eq!(story(&[(1, begins), (2, ends), (3, begins)]), (vec![(id(1), 2)], vec![id(2)]));
    assert_eq!(story(&[(1, begins), (3, begins), (2, ends)]), (vec![(id(1), 2)], vec![id(2)]), "its first end comes late");
    assert_eq!(story(&[(3, begins), (2, ends), (1, begins)]), (vec![(id(2), 2)], vec![id(1)]), "and so does its first beginning");
    assert_eq!(story(&[(1, begins), (2, ends), (4, ends), (3, begins)]), (vec![(id(1), 2), (id(2), 4)], vec![]), "its second end comes early");
    assert_eq!(story(&[(1, begins), (2, ends), (3, ends), (4, begins)]), (vec![(id(1), 2)], vec![id(2)]), "it was said twice that it ended");
    assert_eq!(story(&[(1, begins), (3, begins), (2, gone), (4, ends)]), (vec![(id(1), 4)], vec![]), "a list from between");

    // The hook that says it stopped sends a list right after that, and it is still in there.
    assert_eq!(story(&[(1, begins), (2, ends), (3, listed), (20_001, listed)]), (vec![(id(1), 2)], vec![]));
    assert_eq!(story(&[(1, begins), (3, listed), (2, ends)]), (vec![(id(1), 2)], vec![]));
    assert_eq!(story(&[(1, begins), (2, ends), (20_002, listed)]), (vec![(id(1), 2)], vec![id(2)]), "no hook is that slow");
    assert_eq!(story(&[(1, begins), (2, gone), (3, listed)]), (vec![(id(1), 2)], vec![id(2)]), "a list against a list: the newer one");
}

/// What a harness can do: a small world, in which each name is used once. One task never ends. `twice`: another end comes for
/// some. From 16 on: what begins another conversation, and what ends with one. Each with when it is said.
fn world(steps: &[(u8, u8)], twice: bool) -> Vec<(u64, Said)> {
    let (mut runs, mut in_front, mut children, mut gone) = (vec![], BTreeSet::new(), vec![], vec![]);
    let (mut last, mut just_ended, mut turn, mut id, mut n, mut ms) = (None, None, false, None, 1, 1);
    let mut all = vec![(1, begins("forever", "command"))];
    for (what, which) in steps {
        let which = usize::from(*which);
        // (the core can say several things at once, and two hooks begin at two moments)
        ms += u64::from(!(13..16).contains(what));
        let mut said = match what {
            0..=2 => {
                n += 1;
                let new = (format!("t{n}"), ["command", "watch", "subagent"][which % 3]);
                runs.push(new.clone());
                if new.1 == "subagent" && which % 2 == 0 {
                    in_front.insert(new.0.clone());
                }
                begins(&new.0, new.1)
            }
            3..=5 if !runs.is_empty() => {
                let (name, kind) = runs.remove(which % runs.len());
                (last, just_ended) = (Some(name.clone()), Some((name.clone(), kind)));
                hook(json!({ "fact": "task_ended", "task": name, "exit": { "code": which % 2 }, "result": format!("of {name}") }))
            }
            6 => hook(json!({ "fact": "task_output", "task": runs.get(which).map_or("forever", |(name, _)| name) })),
            // Now and then a list that lacks all but one. And the next list after an end can still have what ended. One of the
            // background lacks the subagents in front of the turn, and once one of those goes there. One of everything is made
            // when the turn is over, and nothing is in front of it.
            7 => {
                let background = which % 3 == 0;
                if which % 5 == 0 {
                    in_front.pop_first();
                }
                runs.retain(|(name, _)| if in_front.contains(name) { background } else { which % 4 != 0 });
                let still = just_ended.take().filter(|_| which % 4 == 1);
                let there = runs.iter().filter(|(name, _)| !in_front.contains(name)).chain(&still);
                let running: Vec<_> = there.map(|(name, kind)| task(name, kind)).chain([task("forever", "command")]).collect();
                hook(json!({ "fact": "tasks", "running": running, "background": background }))
            }
            8 | 9 => {
                turn = !turn;
                hook(if turn { json!({ "fact": "turn_began" }) } else { json!({ "fact": "turn_ended", "how": "failed", "message": format!("at {ms}") }) })
            }
            10 => hook(json!({ "fact": "quota_exhausted" })),
            11 if twice && last.is_some() => hook(json!({ "fact": "task_ended", "task": last.take().unwrap(), "result": "something else" })),
            // Nothing for so long that what ended is let go of.
            12 if which < 8 => {
                ms += 25_000;
                core(Report::Prompted)
            }
            13 => {
                n += 1;
                children.push(n);
                child(n, true)
            }
            14 if !children.is_empty() => {
                gone.push(children.remove(which % children.len()));
                child(gone[gone.len() - 1], false)
            }
            15 if !gone.is_empty() => {
                children.push(gone.remove(which % gone.len()));
                child(children[children.len() - 1], true)
            }
            16 => {
                (runs, children, turn) = (vec![], vec![], false);
                id = Some(json!(["conv_a", "conv_b"][which % 2]));
                talks(["conv_a", "conv_b"][which % 2], Some(which % 3 == 0))
            }
            17 => hook(json!({ "fact": "dialog_opened", "dialog": "d".repeat(1 + which % 3), "question": "?" })),
            18 => hook(json!({ "fact": "dialog_closed", "dialog": "d".repeat(1 + which % 3) })),
            19 => hook(json!({ "fact": "turn_ended", "how": "finished", "result": format!("{n}") })),
            20 => {
                n += 1;
                let name = format!("t{n}");
                runs.push((name.clone(), "subagent"));
                hook(json!({ "fact": "task_began", "task": name, "kind": "subagent", "title": "Explore", "agent_type": "Explore" }))
            }
            21 => hook(json!({ "fact": "subagent_asked", "agent_type": "Explore", "title": format!("Find {which}") })),
            _ => core(Report::Prompted),
        };
        said.of = id.clone().filter(|_| said.by_hook && *what != 16);
        all.push((ms, said));
    }
    all
}

/// When each comes, of which moment it is, and what is said. `late`: by so much, and whether it comes once more.
fn comes(all: &[(u64, Said)], late: Option<&[(u64, bool)]>) -> Vec<(u64, u64, Said)> {
    let mut comes = vec![];
    for (i, (ms, said)) in all.iter().enumerate() {
        let (by, again) = late.filter(|_| said.by_hook && i > 0).map_or((0, false), |late| late[i - 1]);
        comes.push((ms + by, i));
        comes.extend(again.then_some((ms + by + 7, i)));
    }
    // (at one moment: what the core says, and then the hooks)
    comes.sort_by_key(|(at, i)| (*at, all[*i].1.by_hook, *i));
    comes.into_iter().map(|(at, i)| (at, all[i].0, all[i].1.clone())).collect()
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 100, ..ProptestConfig::default() })]
    /// **A core that is killed at any step, with hooks that come late or twice after that, knows in the end what one that went on
    /// would know,** and has told the same, each thing once and under the same id.
    #[test]
    fn a_new_core_knows_what_the_old_one_would(steps in vec((0..22u8, any::<u8>()), 1..200), late in vec((0..90u64, any::<bool>()), 200), restarts in vec(0..8u8, 400), twice in any::<bool>()) {
        let comes = comes(&world(&steps, twice), Some(&late));
        let run = |restarts: Option<&[u8]>| {
            let (mut activity, mut l) = (one(), Listener::default());
            for (i, (at, ms, said)) in comes.iter().enumerate() {
                _ = l.hears(&mut activity, *ms, at - ms, said);
                l.looks(&mut activity, Wall::at(*at as i64));
                // (a core takes some time to start: nothing before that or after it is of the same moment)
                let is_moment = comes.get(i + 1).is_none_or(|next| next.0 > *at);
                if is_moment && restarts.is_some_and(|restarts| restarts[i] == 0) {
                    let stored = serde_json::to_string(&activity.kept()).unwrap();
                    let later = Now { wall: Wall::at(*at as i64), clock: Serial::new(at * 1_000_000 + 500_000).unwrap() };
                    activity = Activity::again(serde_json::from_str(&stored).unwrap(), later);
                }
            }
            // (a hook that says nothing of all this: the hooks work)
            let last = comes[comes.len() - 1].0;
            l.hears(&mut activity, last, 0, &hook(json!({ "fact": "context", "used": 1, "window": 2 }))).unwrap();
            (l.all(&activity), l.runs, l.told)
        };
        let (with, without) = (run(Some(&restarts)), run(None));
        prop_assert_eq!(with.0, without.0);
        prop_assert_eq!(with.1, without.1);
        prop_assert_eq!(with.2, without.2);
    }

    /// The same over a long time. On the way nothing is told twice, neither an end nor a stall, and nothing is lost.
    #[test]
    fn who_listens_knows_the_same(steps in vec((0..16u8, any::<u8>()), 1..600), late in vec((0..90u64, any::<bool>()), 600), twice in any::<bool>()) {
        let all = world(&steps, twice);
        let run = |late: Option<&[(u64, bool)]>| {
            let (mut activity, mut l) = (one(), Listener::default());
            for (at, ms, said) in comes(&all, late) {
                _ = l.hears(&mut activity, ms, at - ms, &said);
                l.looks(&mut activity, Wall::at(at as i64));
            }
            let knows = l.knows(&activity, false);
            // (which of two ends was told is weak, and then so is what it said)
            if twice { knows.split("exit: ").map(|part| part.split_once("last_output: ").map_or(part, |(_, rest)| rest.split_once(" }").unwrap().1)).collect() } else { knows }
        };
        prop_assert_eq!(run(Some(&late)), run(None));
    }
}
