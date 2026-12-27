//! Hooks are programs side by side: one can overtake another, and come twice. Of each thing the newest word counts, by when
//! its hook began. An end that was told stays.
//!
//! So what runs, and what the agent does, is in the end the same as if each had come at once, but for what is `WEAK`. What the
//! core says itself (a prompt, a question of `ask_user`) is known at once, so no hook that began later came before it.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

use deckhand_protocol::{
    activity::{Activity, Came, NewIds, Now, Odd, RUNNING_MAX, Report, Reporter, Seen},
    agent::TaskRow,
    caller::AgentRole,
    id::{AskId, TaskId},
    number::Serial,
    text::{HarnessId, Line, Wall},
};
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

/// By both clocks, in milliseconds.
fn now(ms: u64) -> Now {
    Now { wall: Wall::at(ms as i64), clock: Serial::new(ms * 1_000_000).unwrap() }
}
fn one() -> Activity {
    let mut activity = Activity::new("agt_1".parse().unwrap(), AgentRole::TabAgent, HarnessId::new("claude").unwrap(), Reporter::Hooks, false);
    activity.report(now(0), Report::Started, &mut Ids::default()).unwrap();
    activity
}

/// Whoever is told what ends, and keeps it.
#[derive(Clone, Default)]
struct Listener {
    ids: Ids,
    told: BTreeMap<TaskId, TaskRow>,
    runs: BTreeSet<TaskId>,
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
                Came::Matched { task, .. } => assert!(self.runs.contains(&task.task) || self.told.contains_key(&task.task), "of a task that nobody knows: {task:?}"),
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
    /// All of it that others see: what it does and what runs, what ended, both with their times, and which turns were told.
    fn all(&self, activity: &Activity) -> [String; 4] {
        let mut ended = self.ended.clone();
        ended.sort();
        let knows = self.knows(activity, false);
        let (is, told) = knows.split_once("told").unwrap();
        [is.into(), told.into(), self.knows(activity, true), format!("{} turns began, and ended: {ended:?}", self.began)]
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
            let state = format!("{:?}", activity.state(Wall::at(at), &[]));
            if state.starts_with("WaitingOnBackground") { "WaitingOnBackground".into() } else { state }
        };
        let talks = (activity.conversation(), activity.model(), activity.context().map(|it| it.used), activity.last_words());
        format!("{} | {} | {:?}, held: {}, {talks:?}\n     runs {runs:#?}\n     told {told:#?}", state(10_000), state(9_000_000), activity.changes_at(), activity.held().count())
    }
}

// ---- one task

/// What a harness says of one task. A list of the background can only lack one that isn't in front of its turn.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
enum Word {
    ListLacks { background: bool },
    ListHas { background: bool },
    Begins,
    Ends,
}
const WORDS: [Word; 6] =
    [Word::Begins, Word::Ends, Word::ListHas { background: false }, Word::ListLacks { background: false }, Word::ListHas { background: true }, Word::ListLacks { background: true }];
impl Word {
    fn said(self, kind: &str) -> Said {
        match self {
            Self::Begins => begins("t", kind),
            Self::Ends => hook(json!({ "fact": "task_ended", "task": "t", "exit": { "code": 1 }, "message": "no such file" })),
            Self::ListHas { background } => hook(json!({ "fact": "tasks", "running": [task("t", kind)], "background": background })),
            Self::ListLacks { background } => hook(json!({ "fact": "tasks", "running": [], "background": background })),
        }
    }
    /// Of the same moment: this one was first. (They are so told apart in `activity::tasks`.)
    fn can_be_before(self, next: Self) -> bool {
        let rank = |word| match word {
            Self::ListLacks { .. } => 0,
            Self::ListHas { .. } => 1,
            Self::Begins => 2,
            Self::Ends => 3,
        };
        rank(self) < rank(next)
    }
}
/// **What is so,** kept as the harness itself would: how many of its runs are over, and whether one goes on. None: no harness
/// says these in this order.
fn truth(words: &[Word], is_subagent: bool) -> Option<(usize, bool)> {
    let (mut over, mut runs, mut in_front, mut just_ended) = (0, false, false, false);
    for word in words {
        match word {
            Word::Begins if runs => return None,
            Word::Begins => (runs, in_front) = (true, is_subagent),
            Word::Ends if !runs => return None,
            Word::Ends => (runs, over) = (false, over + 1),
            // (what no turn waits for any more, a list has)
            Word::ListHas { .. } if runs => in_front = false,
            // (the hook that says that it stopped sends a list right after that)
            Word::ListHas { .. } if !just_ended => return None,
            Word::ListHas { .. } => {}
            // (its end was lost)
            Word::ListLacks { background } if runs && !(*background && in_front) => (runs, over) = (false, over + 1),
            Word::ListLacks { .. } => {}
        }
        just_ended = *word == Word::Ends;
    }
    Some((over, runs))
}
/// Every way to say so many words, one after the other or at the same moment.
fn each_moment(words: &[Word], look: &mut impl FnMut(&[u64])) {
    let gaps: Vec<_> = (1..words.len()).filter(|i| words[i - 1].can_be_before(words[*i])).collect();
    for at_once in 0..1_u32 << gaps.len() {
        let mut ms = 1;
        let moments = (0..words.len()).map(|i| {
            let same = gaps.iter().position(|gap| *gap == i).is_some_and(|gap| at_once >> gap & 1 == 1);
            ms += u64::from(i > 0 && !same);
            ms
        });
        look(&moments.collect::<Vec<_>>());
    }
}
/// **Whether a task runs is never a matter of which hook came first,** and it is what is so. Every story of up to so many words that a
/// harness can say of a name, also one that is used again, in every order.
#[test]
fn a_task_runs_if_it_does() {
    a_task_runs(4);
}
#[test]
#[ignore = "the same for long: with one word more"]
fn a_task_runs_if_it_does_with_one_word_more_too() {
    a_task_runs(5);
}
fn a_task_runs(long: u32) {
    let looked = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|threads| {
        for (kind, first) in ["subagent", "command"].into_iter().flat_map(|kind| WORDS.map(|first| (kind, first))) {
            let looked = &looked;
            threads.spawn(move || {
                for (long, n) in (0..long).flat_map(|long| (0..6_usize.pow(long)).map(move |n| (long, n))) {
                    let words: Vec<_> = std::iter::once(first).chain((0..long).map(|digit| WORDS[n / 6_usize.pow(digit) % 6])).collect();
                    let Some((over, runs)) = truth(&words, kind == "subagent") else { continue };
                    let said: Vec<_> = words.iter().map(|word| word.said(kind)).collect();
                    each_moment(&words, &mut |moments| {
                        let said: Vec<_> = moments.iter().copied().zip(&said).collect();
                        each_order_at(&one(), &Listener::default(), &said, &mut (0..said.len()).collect(), &mut vec![], &mut |activity, l, order| {
                            assert_eq!(activity.held().count() == 1, runs, "{kind}: {words:?} at {moments:?}, came as {order:?}");
                            // (used again, and with only a list that says so before anybody heard that it had ended, one can look like two)
                            let is_used_again = words.iter().filter(|word| **word == Word::Begins).count() > 1;
                            assert!(l.told.len() <= over || is_used_again, "{kind}: {words:?} at {moments:?}, came as {order:?}: told {:?}", l.told);
                            assert!(!order.is_sorted() || l.told.len() == over, "{kind}: {words:?} at {moments:?}: an end that nobody was told of");
                            looked.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        });
                    });
                }
            });
        }
    });
    println!("{looked:?} orders");
}

/// What everybody was told, and under which id. Each word: when its hook began, and how much later it came.
#[test]
fn an_end_that_was_told_stays() {
    let id = |n: u32| format!("task_{n}").parse::<TaskId>().unwrap();
    let story = |kind: &str, said: &[(u64, u64, Word)]| {
        let (mut activity, mut l) = (one(), Listener::default());
        said.iter().for_each(|(ms, late, word)| _ = l.hears(&mut activity, *ms, *late, &word.said(kind)));
        (l.told.values().map(|row| (row.task, row.ended.unwrap().ms())).collect::<Vec<_>>(), activity.held().collect::<Vec<_>>())
    };
    let (begins, ends, has, lacks) = (Word::Begins, Word::Ends, Word::ListHas { background: false }, Word::ListLacks { background: true });
    assert_eq!(story("command", &[(1, 9, begins), (2, 9, ends), (4, 9, has), (3, 20, begins)]), (vec![(id(1), 2)], vec![id(2)]), "another run is another task");
    assert_eq!(story("subagent", &[(1, 9, begins), (3, 9, lacks), (2, 20, has)]), (vec![(id(1), 3)], vec![]), "it was in the background, and then it was gone");
    // Two that ran under one name, and nobody had heard of the first one's end before the second one began: one goes on.
    assert_eq!(story("command", &[(1, 9, begins), (3, 9, begins), (2, 20, ends)]), (vec![], vec![id(1)]));
    // Its end was faster than its beginning: nobody is told.
    assert_eq!(story("command", &[(2, 9, ends), (1, 20, begins)]), (vec![], vec![]));

    // A list that still has it counts from 20 s after its end on, by when each was seen, however late it comes.
    assert_eq!(story("subagent", &[(1, 0, begins), (2, 0, ends), (20_001, 19_000, has)]), (vec![(id(1), 2)], vec![]));
    assert_eq!(story("subagent", &[(1, 0, begins), (2, 0, ends), (30_000, 0, Word::ListLacks { background: false }), (20_001, 19_999, has)]), (vec![(id(1), 2)], vec![]));
    assert_eq!(story("subagent", &[(1, 0, begins), (2, 0, ends), (20_002, 0, has)]), (vec![(id(1), 2)], vec![id(2)]));
}

/// A name whose end is all that was heard of it is used again after a `/clear`, and the hook of the `/clear` comes last: a list that
/// had it by then still counts.
#[test]
fn what_was_listed_since_another_conversation_began_stays_known() {
    let (mut activity, mut l) = (one(), Listener::default());
    let named = |resumed: Option<bool>, facts: &[Value]| {
        let conversation = serde_json::from_value(json!({ "conversation": "conv_1", "resumed": resumed })).unwrap();
        core(Report::Saw(Seen { conversation: Some(conversation), ..seen(facts) }))
    };
    let mut begins = task("t", "command");
    begins["fact"] = "task_began".into();
    let lists = named(None, &[json!({ "fact": "tasks", "running": [task("t", "command")] })]);
    l.hears(&mut activity, 1, 0, &named(Some(false), &[])).unwrap();
    l.hears(&mut activity, 2, 0, &named(None, &[json!({ "fact": "task_ended", "task": "t", "exit": { "code": 0 } })])).unwrap();
    l.hears(&mut activity, 4, 0, &lists).unwrap();
    assert_eq!(activity.held().count(), 0, "so soon after its end a list isn't believed");
    l.hears(&mut activity, 3, 9, &named(Some(false), &[begins])).unwrap();
    assert_eq!(activity.held().count(), 1, "another conversation began, and in that one it runs");
}

/// Among many, one that runs is never forgotten, and what ended last is the last to be: else a list from right after its end begins it
/// again.
#[test]
fn whatever_else_ends_a_task_is_the_same_one() {
    let (mut activity, mut l) = (one(), Listener::default());
    let lists = |many: usize| hook(json!({ "fact": "tasks", "running": (0..many).map(|i| task(&format!("m{many}_{i}"), "watch")).chain([task("t", "command")]).collect::<Vec<_>>() }));
    l.hears(&mut activity, 1, 0, &Word::Begins.said("command")).unwrap();
    let its = activity.held().collect::<Vec<_>>();
    (2..).zip([lists(RUNNING_MAX - 1), lists(0), lists(33), lists(0)]).for_each(|(ms, said)| _ = l.hears(&mut activity, ms, 0, &said));
    assert_eq!(activity.held().collect::<Vec<_>>(), its);
    let kept = serde_json::from_value(serde_json::to_value(activity.kept()).unwrap()).unwrap();
    let mut activity = Activity::again(kept, now(6));
    assert_eq!(activity.held().collect::<Vec<_>>(), its, "and the next core has it, too");
    (7..).zip([Word::Ends.said("command"), lists(0)]).for_each(|(ms, said)| _ = l.hears(&mut activity, ms, 0, &said));
    assert_eq!((activity.held().count(), l.told.len()), (0, RUNNING_MAX - 1 + 33 + 1));
}

// ---- everything

fn of_turns() -> Vec<Said> {
    let asked = json!({ "ask": "ask_1000", "waits_for": "question" });
    vec![
        hook(json!({ "fact": "turn_began" })),
        hook(json!({ "fact": "turn_ended", "how": "finished" })),
        hook(json!({ "fact": "turn_ended", "how": "failed", "message": "overloaded" })),
        hook(json!({ "fact": "turn_ended", "how": "finished", "result": "42" })),
        hook(json!({ "fact": "turn_ended" })),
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
    let mut all = of_turns();
    all.extend(WORDS[..4].iter().map(|word| word.said("command")));
    all.extend([
        hook(json!({ "fact": "task_ended", "task": "t", "exit": { "code": 1 }, "result": "42" })),
        begins("u", "watch"),
        hook(json!({ "fact": "task_output", "task": "t", "matched": ["ready"] })),
        begins("s", "subagent"),
        hook(json!({ "fact": "tasks", "running": [task("s", "subagent")], "background": true })),
        hook(json!({ "fact": "tasks", "running": [], "background": true })),
        begins("server", "detached"),
        begins("timer", "timer"),
        hook(json!({ "fact": "subagent_asked", "agent_type": "Explore", "title": "Find the port" })),
        explores("e"),
        explores("f"),
    ]);
    all
}

/// What can still depend on the order in which these came, and why it is left so.
type Weak = (&'static str, Part, fn(&[&Said], &[usize]) -> bool);
#[derive(Debug, Clone, Copy, PartialEq)]
enum Part {
    /// What it does, and what runs in it.
    What,
    /// What was told as ended.
    Told,
    /// Only when something was.
    When,
    Turns,
}
use Part::{Told, Turns, What, When};
const WEAK: [Weak; 9] = [
    ("the title of a subagent that ended before the hook came that asked for it", Told, |said, _| has(said, "subagent_asked") > 0 && each_task(said, &[], |t| t.contains("B-"))),
    ("two subagents of one type at once: nobody says which of them was asked for", What, |said, _| has(said, "subagent_asked") > 0 && has(said, "Explore\",\"fact\":\"task_began") > 1),
    ("two changes of the model beside a spent quota: which of them it was exhausted with", What, |said, _| has(said, "quota_exhausted") > 0 && has(said, "\"fact\":\"model\"") > 2),
    ("how a turn ended, if a later hook that only says that none runs came first", What, |said, order| has(said, "\"turn_ended\"}") > 0 && !in_order(said, order, "\"turn_")),
    ("two different ends of one task: the first that comes was told, and stays", Told, |said, _| each_task(said, &[], |t| t.matches('E').count() > 1)),
    ("a task whose end came before its beginning, or after the next one's: nobody is told of that end", Told, |said, order| each_task(said, order, |t| t.contains('!'))),
    ("when it began, if its beginning comes after its end was told, or never: by the first word on it that came", When, |said, order| {
        each_task(said, order, |t| t.matches('L').count() > 1 || t.contains('!') && t.matches(['B', 'L']).count() > 1)
    }),
    ("when it ended, if more than one says so: by the first that comes, and by its end once that comes", When, |said, _| each_task(said, &[], |t| t.matches(['E', '-']).count() > 1)),
    ("of two words on a turn the first, if it comes after the second: nothing is told of it", Turns, |said, order| !in_order(said, order, "\"turn_")),
];
/// Whether those that say something of `what` came in their order.
fn in_order(said: &[&Said], order: &[usize], what: &str) -> bool {
    order.iter().filter(|i| said[**i].fact.to_string().contains(what)).is_sorted()
}
fn has(said: &[&Said], what: &str) -> usize {
    said.iter().filter(|said| said.fact.to_string().contains(what)).count()
}
/// Of each task what is said of it: `B`egins, `E`nds, `L`isted, and `-` for a list without it. `!`: of one that says that it runs and one
/// that says that it doesn't, the later one came first.
fn each_task(said: &[&Said], order: &[usize], look: fn(&str) -> bool) -> bool {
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
        let says: Vec<_> = said.iter().map(&mut says).collect();
        let runs = |i: usize| says[i].map(|word| "BL".contains(word));
        let turned = |a: usize, b: usize| order[a] > order[b] && runs(order[a]).zip(runs(order[b])).is_some_and(|(a, b)| a != b);
        let is_turned = (0..order.len()).any(|b| (0..b).any(|a| turned(a, b)));
        look(&says.iter().flatten().chain(is_turned.then_some(&'!')).collect::<String>())
    })
}

/// Every order in which these can come. `left`: which aren't there yet.
fn each_order(said: &[&Said], then: &mut impl FnMut(&Activity, &Listener, &[usize])) {
    let said: Vec<_> = (1..).zip(said.iter().copied()).collect();
    each_order_at(&one(), &Listener::default(), &said, &mut (0..said.len()).collect(), &mut vec![], then);
}
/// The same of what was said at such moments.
fn each_order_at(activity: &Activity, l: &Listener, said: &[(u64, &Said)], left: &mut Vec<usize>, order: &mut Vec<usize>, then: &mut impl FnMut(&Activity, &Listener, &[usize])) {
    if left.is_empty() {
        return then(activity, l, order);
    }
    for at in 0..left.len() {
        // (what the core says is there before every hook that began later)
        if left[..at].iter().any(|i| !said[*i].1.by_hook) {
            break;
        }
        let i = left.remove(at);
        let (mut next, mut l) = (activity.clone(), l.clone());
        _ = l.hears(&mut next, said[i].0, if said[i].1.by_hook { 100 } else { 0 }, said[i].1);
        order.push(i);
        each_order_at(&next, &l, said, left, order, then);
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

/// Every story that depends on the order does so for a reason that is named. In the long one each reason is one of some story, too.
#[test]
fn only_what_is_named_depends_on_the_order() {
    let needed = only_named(&[(of_everything(), 3)]);
    // (what needs a word more has its turn in the long one)
    assert!(needed.iter().filter(|needed| **needed > 0).count() > WEAK.len() / 2, "{needed:?}");
}
#[test]
#[ignore = "the same for long: with one word more on a turn"]
fn only_what_is_named_depends_on_the_order_with_one_word_more_too() {
    let needed = only_named(&[(of_everything(), 3), (of_turns(), 4)]);
    WEAK.iter().zip(needed).for_each(|((why, ..), needed)| assert!(needed > 0, "nothing depends on this: {why}"));
}
/// Every story of so many of these words. How often each reason was needed.
fn only_named(all: &[(Vec<Said>, usize)]) -> [usize; WEAK.len()] {
    let (unnamed, needed) = (Mutex::new(BTreeMap::new()), Mutex::new([0; WEAK.len()]));
    let stories = |of: &[Said], long| {
        each_story(of, long, |said| {
            let mut wanted = None;
            // (the first order is the one in which they began)
            each_order(said, &mut |activity, l, order| {
                let knows = l.all(activity);
                let wanted: &[String; 4] = wanted.get_or_insert_with(|| knows.clone());
                let differs = |part: Part| knows[part as usize] != wanted[part as usize];
                // (whatever makes something else of it makes it of another time, and of another title)
                let parts = [What, Told, When, Turns].into_iter().filter(|part| differs(*part) && !(*part == When && (differs(What) || differs(Told))));
                for part in parts {
                    let why: Vec<_> = (0..WEAK.len()).filter(|i| (WEAK[*i].1 == part || [Told, When].contains(&part) && WEAK[*i].1 == What) && WEAK[*i].2(said, order)).collect();
                    match why[..] {
                        [] => _ = unnamed.lock().unwrap().entry(names(said)).or_insert_with(|| format!("came as {order:?}\n   {}\n   in order {}", knows[part as usize], wanted[part as usize])),
                        [why] => needed.lock().unwrap()[why] += 1,
                        _ => {}
                    }
                }
            });
        });
    };
    all.iter().for_each(|(of, long)| stories(of, *long));
    let (unnamed, needed) = (unnamed.into_inner().unwrap(), needed.into_inner().unwrap());
    unnamed.iter().take(5).for_each(|(names, why)| println!("{names:#?} {why}"));
    assert_eq!(unnamed.len(), 0, "stories that depend on the order, and nobody says why");
    needed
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
    another_begins(3);
}
#[test]
#[ignore = "the same for long: with one word more"]
fn another_conversation_begins_with_nothing_with_one_word_more_too() {
    another_begins(4);
}
fn another_begins(long: usize) {
    let unlike = Mutex::new(BTreeMap::new());
    each_story(&of_conversations(), long, |said| {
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
            l.knows(&plain, false).split("runs").next().unwrap().to_string()
        });
        each_order(said, &mut |activity, l, order| {
            let mut twice = (activity.clone(), l.clone());
            for i in (0..said.len()).filter(|i| said[*i].by_hook) {
                assert_eq!(twice.1.hears(&mut twice.0, i as u64 + 1, 100, said[i]).unwrap_or(0), 0);
            }
            let in_order = order.is_sorted();
            for (activity, l) in [(activity, l), (&twice.0, &twice.1)] {
                let knows = l.knows(activity, false).split("runs").next().unwrap().to_string();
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
        serde_json::to_value(activity.state(Wall::at(10), &[])).unwrap()["state"].as_str().unwrap().to_string()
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
        serde_json::to_value(activity.state(Wall::at(ms as i64), &[])).unwrap()["state"].clone()
    };
    assert_eq!(says(1, 90_000, json!({ "fact": "turn_began" })), "working");
    assert_eq!(says(2, 2, json!({ "fact": "turn_ended", "how": "finished" })), "idle");
}

#[test]
fn recent_ends_never_take_the_place_of_running_work_on_restore() {
    use deckhand_protocol::activity::ActivityState;
    let (mut a, mut ids) = (one(), Ids::default());
    let list = |ms, running: Vec<Value>| Report::Saw(Seen { began: Some(now(ms).clock), ..seen(&[json!({ "fact": "tasks", "running": running })]) });
    let first = (0..RUNNING_MAX).map(|n| task(&format!("old{n}"), "command")).collect();
    a.report(now(10), list(10, first), &mut ids).unwrap();
    a.report(now(20), list(20, vec![]), &mut ids).unwrap();
    let next = (0..32).map(|n| task(&format!("server{n}"), "detached")).chain([task("build", "command")]).collect();
    a.report(now(30), list(30, next), &mut ids).unwrap();
    let held = a.held().collect::<Vec<_>>();
    assert_eq!(held.len(), 1);

    let kept = serde_json::to_string(&a.kept()).unwrap();
    let mut b = Activity::again(serde_json::from_str(&kept).unwrap(), now(40));
    b.report(now(50), Report::Saw(Seen { began: Some(now(50).clock), ..seen(&[json!({ "fact": "context", "used": 1, "window": 2 })]) }), &mut ids).unwrap();
    assert_eq!(b.held().collect::<Vec<_>>(), held);
    assert!(matches!(b.state(now(50).wall, &[]), ActivityState::WaitingOnBackground(_)));
}
