//! Hooks are programs side by side: one can overtake another, and come twice. Two rules, for everything they say:
//!
//! - **Order doesn't matter.** Once all are there, it is as if they had come in the order in which they began.
//! - **A repeat changes nothing.**
//!
//! What the core says itself (a prompt, a child, a question of `ask_user`) is known at once, so no hook that began later
//! came before it. What the order can change: only which of the ids a task gets.

use deckhand_protocol::{
    activity::{Activity, NewIds, Now, OVERTAKEN_MAX, Odd, Report, Reporter},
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

/// What is reported, and whether by a hook.
type Said = (&'static str, bool, Report);

fn hook(name: &'static str, fact: Value) -> Said {
    (name, true, Report::Saw { fact: serde_json::from_value(fact).unwrap(), began: None })
}
fn task(name: &str, kind: &str) -> Value {
    json!({ "task": name, "kind": kind, "title": name })
}
fn begins(says: &'static str, name: &str, kind: &str) -> Said {
    let mut fact = task(name, kind);
    fact["fact"] = "task_began".into();
    hook(says, fact)
}
fn core(name: &'static str, report: Report) -> Said {
    (name, false, report)
}

/// One task and everything that can be said of it.
fn of_tasks() -> Vec<Said> {
    vec![
        begins("t begins", "t", "command"),
        hook("t ends badly", json!({ "fact": "task_ended", "task": "t", "exit": { "code": 1 }, "message": "no such file" })),
        hook("t ends with a result", json!({ "fact": "task_ended", "task": "t", "exit": { "code": 1 }, "result": "42" })),
        hook("t runs, says a list", json!({ "fact": "tasks", "running": [task("t", "command")] })),
        hook("nothing runs, says a list", json!({ "fact": "tasks", "running": [] })),
        begins("u begins", "u", "watch"),
    ]
}
fn of_turns() -> Vec<Said> {
    vec![
        hook("a turn begins", json!({ "fact": "turn_began" })),
        hook("a turn ends", json!({ "fact": "turn_ended", "how": "finished" })),
        hook("a turn fails", json!({ "fact": "turn_ended", "how": "failed", "message": "overloaded" })),
        hook("a turn gives a result", json!({ "fact": "turn_ended", "how": "finished", "result": "42" })),
        hook("a dialog opens", json!({ "fact": "dialog_opened", "dialog": "d", "question": "?" })),
        hook("a dialog closes", json!({ "fact": "dialog_closed", "dialog": "d" })),
        hook("no room", json!({ "fact": "quota_exhausted" })),
        hook("model a", json!({ "fact": "model", "model": "a" })),
        hook("model b", json!({ "fact": "model", "model": "b" })),
        core("prompted", Report::Prompted),
    ]
}
/// The end of its program is the last of them.
fn of_everything() -> Vec<Said> {
    let agent = || "agt_2".parse().unwrap();
    let mut all = of_tasks();
    all.extend(of_turns());
    all.extend([
        hook("t prints", json!({ "fact": "task_output", "task": "t" })),
        begins("a subagent begins", "s", "subagent"),
        begins("a server begins", "server", "detached"),
        begins("a timer begins", "timer", "timer"),
        hook("a subagent is asked for", json!({ "fact": "subagent_asked", "agent_type": "Explore", "title": "Find the port" })),
        hook("one is there", json!({ "fact": "task_began", "task": "e", "kind": "subagent", "title": "Explore", "agent_type": "Explore" })),
        core("a child starts", Report::ChildStarted { agent: agent(), title: Line::new("a child").unwrap() }),
        core("a child ends", Report::ChildEnded { agent: agent(), outcome: serde_json::from_value(json!({ "result": "done", "warnings": [] })).unwrap() }),
        core("a child goes on", Report::ChildGoesOn { agent: agent(), title: Line::new("a child").unwrap() }),
        core("it ends", Report::Ended { exit: None }),
    ]);
    all
}

/// All of it that others see. Which id a task has is a matter of who came first.
fn seen(activity: &Activity) -> impl PartialEq + std::fmt::Debug + use<> {
    let rows: Vec<TaskRow> = activity.tasks().cloned().collect();
    let mut state = format!("{:?} {:?}", activity.state(Wall::at(1000)), activity.state(Wall::at(1_000_000)));
    let mut held = String::new();
    for (i, row) in rows.iter().enumerate() {
        state = state.replace(&format!("{:?}", row.task), &format!("#{i}"));
        held += if activity.held().any(|held| held == row.task) { "held " } else { "- " };
    }
    let rows: Vec<_> = rows.into_iter().map(|row| TaskRow { task: "task_1".parse().unwrap(), ..row }).collect();
    (state, held, rows, activity.changes_at())
}

/// By both clocks, in milliseconds.
fn now(ms: usize) -> Now {
    Now { wall: Wall::at(ms as i64), clock: Serial::new(ms as u64 * 1_000_000).unwrap() }
}

/// A hook that began at `began` comes in whenever it does. What the core says it says at once.
fn say(activity: &mut Activity, ids: &mut Ids, i: usize, (_, _, report): &Said) -> Result<Vec<TaskId>, Odd> {
    let mut report = report.clone();
    let mut at = now(i);
    if let Report::Saw { began, .. } = &mut report {
        (*began, at) = (Some(at.clock), now(1000));
    }
    let done = activity.report(at, report, ids);
    activity.check().unwrap();
    done
}

/// Every order in which these can come. `left`: which aren't there yet.
fn each_order(activity: &Activity, ids: &Ids, said: &[&Said], left: &mut Vec<usize>, order: &mut Vec<usize>, then: &mut impl FnMut(&Activity, &[usize])) {
    if left.is_empty() {
        return then(activity, order);
    }
    for at in 0..left.len() {
        // (what the core says is there before every hook that began later)
        if left[..at].iter().any(|i| !said[*i].1) {
            break;
        }
        let i = left.remove(at);
        let (mut next, mut ids) = (activity.clone(), ids.clone());
        _ = say(&mut next, &mut ids, i + 1, said[i]);
        order.push(i);
        each_order(&next, &ids, said, left, order, then);
        order.pop();
        left.insert(at, i);
    }
}

/// Every way to say `LONG` things of these, one after the other.
fn each_story(of: &[Said], long: usize, look: impl Fn(&Activity, &[&Said]) + Sync) {
    let harness = HarnessId::new("claude").unwrap();
    std::thread::scope(|threads| {
        for first in of {
            let (look, harness) = (&look, &harness);
            threads.spawn(move || {
                let mut activity = Activity::new("agt_1".parse().unwrap(), AgentRole::TabAgent, harness.clone(), None, Reporter::Hooks, false);
                _ = activity.report(now(0), Report::Started, &mut Ids::default());
                for n in 0..of.len().pow(long as u32 - 1) {
                    let rest = (0..long as u32 - 1).map(|digit| &of[n / of.len().pow(digit) % of.len()]);
                    look(&activity, &std::iter::once(first).chain(rest).collect::<Vec<_>>());
                }
            });
        }
    });
}

fn order_doesnt_matter(of: &[Said], long: usize) {
    let wrong = std::sync::Mutex::new(std::collections::BTreeMap::new());
    each_story(of, long, |activity, said| {
        let mut wanted = None;
        let (left, names) = (&mut (0..said.len()).collect(), said.iter().map(|said| said.0).collect::<Vec<_>>());
        each_order(activity, &Ids::default(), said, left, &mut vec![], &mut |activity, order| {
            let seen = seen(activity);
            // (the first order is the one in which they began)
            let wanted = wanted.get_or_insert_with(|| self::seen(activity));
            if seen != *wanted {
                wrong.lock().unwrap().entry(format!("{names:?}")).or_insert_with(|| format!("came as {order:?}\n   {seen:?}\n   {wanted:?}"));
            }
        });
    });
    let wrong = wrong.into_inner().unwrap();
    wrong.iter().take(12).for_each(|(names, why)| println!("{names} {why}"));
    assert_eq!(wrong.len(), 0, "stories that depend on the order");
}

#[test]
fn it_doesnt_matter_in_which_order_hooks_come() {
    order_doesnt_matter(&of_tasks(), 5);
    order_doesnt_matter(&of_turns(), 4);
    order_doesnt_matter(&of_everything(), 3);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    /// The same over a long time: only the last reports are kept, and what they build on.
    #[test]
    fn nor_does_it_over_a_long_time(story in vec((0..of_everything().len() - 1, 0..OVERTAKEN_MAX / 3), 600)) {
        let all = of_everything();
        let run = |late: bool| {
            let mut order: Vec<_> = (0..story.len()).collect();
            order.sort_by_key(|i| if late && all[story[*i].0].1 { i + story[*i].1 } else { *i });
            let (mut activity, mut ids) = (Activity::new("agt_1".parse().unwrap(), AgentRole::TabAgent, HarnessId::new("claude").unwrap(), None, Reporter::Hooks, false), Ids::default());
            activity.report(now(0), Report::Started, &mut ids).unwrap();
            order.into_iter().for_each(|i| _ = say(&mut activity, &mut ids, i + 1, &all[story[i].0]));
            seen(&activity)
        };
        prop_assert_eq!(run(true), run(false));
    }
}

#[test]
fn a_repeat_changes_nothing() {
    each_story(&of_everything(), 3, |activity, said| {
        let (mut activity, mut ids) = (activity.clone(), Ids::default());
        for (i, now) in said.iter().enumerate() {
            _ = say(&mut activity, &mut ids, i + 1, now);
            for (i, before) in said[..=i].iter().enumerate().filter(|(_, said)| said.1) {
                let mut again = activity.clone();
                _ = say(&mut again, &mut ids, i + 1, before);
                assert_eq!(activity, again, "{:?}: {} came again", said.iter().map(|said| said.0).collect::<Vec<_>>(), before.0);
            }
        }
    });
}

/// What was said of a task stays said, also when what comes late is put in its place.
#[test]
fn a_task_keeps_its_id_and_its_end_is_told_once() {
    let (mut activity, mut ids) = (Activity::new("agt_1".parse().unwrap(), AgentRole::TabAgent, HarnessId::new("claude").unwrap(), None, Reporter::Hooks, false), Ids::default());
    activity.report(now(0), Report::Started, &mut ids).unwrap();
    let [begins, ends_badly, ends, listed] = &of_tasks()[..4] else { panic!() };
    let one = |n: u32| vec![format!("task_{n}").parse::<TaskId>().unwrap()];

    assert_eq!(say(&mut activity, &mut ids, 5, listed), Ok(vec![]));
    assert_eq!(activity.stalled(one(1)[0], Wall::at(0), Wall::at(2000), 60), Some(Wall::at(5)));
    assert_eq!(say(&mut activity, &mut ids, 4, begins), Ok(vec![]), "it is the one in the list");
    assert_eq!(activity.held().collect::<Vec<_>>(), one(1));
    assert_eq!(activity.stalled(one(1)[0], Wall::at(0), Wall::at(2000), 60), None, "that was said");
    assert_eq!(say(&mut activity, &mut ids, 8, ends_badly), Ok(one(1)));
    // Another end overtook this one, which is the first, so it counts. That is worth telling.
    assert_eq!(say(&mut activity, &mut ids, 7, ends), Ok(one(1)));
    assert_eq!(say(&mut activity, &mut ids, 7, ends), Ok(vec![]), "it came twice");
    assert_eq!(say(&mut activity, &mut ids, 9, ends_badly), Err(Odd::Ended));

    // A child that is lost was lost once. If it goes on, it is waited for again, and ends again.
    let agent = "agt_2".parse().unwrap();
    let title = || Line::new("a child").unwrap();
    let child_ends = |outcome: Value| core("a child ends", Report::ChildEnded { agent, outcome: serde_json::from_value(outcome).unwrap() });
    let (lost, done) = (child_ends(json!({ "result": "lost" })), child_ends(json!({ "result": "done", "warnings": [] })));
    let goes_on = core("it goes on", Report::ChildGoesOn { agent, title: title() });
    let gone = say(&mut activity, &mut ids, 9, &lost).unwrap();
    assert_eq!((gone.len(), say(&mut activity, &mut ids, 9, &lost)), (1, Err(Odd::Ended)));
    let before: Vec<_> = activity.held().collect();
    assert_eq!(say(&mut activity, &mut ids, 9, &goes_on), Ok(vec![]));
    let again: Vec<_> = activity.held().filter(|task| !before.contains(task)).collect();
    assert_eq!((again.len(), say(&mut activity, &mut ids, 9, &goes_on)), (1, Err(Odd::Started)));
    assert!(!gone.contains(&again[0]));
    assert_eq!(say(&mut activity, &mut ids, 9, &core("its start", Report::ChildStarted { agent, title: title() })), Ok(vec![]));
    assert_eq!(say(&mut activity, &mut ids, 9, &done), Ok(again));

    // Too many have overtaken this one.
    for i in 10..10 + OVERTAKEN_MAX {
        _ = say(&mut activity, &mut ids, i, listed);
    }
    let before = activity.clone();
    assert_eq!(say(&mut activity, &mut ids, 6, ends), Err(Odd::Older));
    assert_eq!(activity, before);
}
