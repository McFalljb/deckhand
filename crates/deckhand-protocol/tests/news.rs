//! What an agent is told reaches it once by one way, whatever breaks (docs/plans/rust-core-rewrite.md §3.14 D). Every
//! order of what can happen up to a length, with somebody at the other end who keeps count.

use std::collections::{BTreeMap, HashSet};

use deckhand_protocol::{
    agent::{News, NewsItem, TaskRow, WaitFor, Watched, WatchedFor},
    command::agents::{WaitReply, WatchRow},
    error::{ErrorCode, Refusal},
    id::RequestId,
    news::{Closed, Closing, LAST_MAX, NeverGiven, Queue},
    number::Count,
    text::Wall,
    view::Mark,
};
use serde_json::{Value, json};

fn item(news: Value) -> NewsItem {
    serde_json::from_value(news).unwrap()
}
fn time() -> NewsItem {
    item(json!({ "kind": "time" }))
}
fn mail(expects_reply: bool) -> NewsItem {
    item(json!({ "kind": "mail", "mail": "mail_1", "from": { "agent": "agt_2", "harness": "pi", "title": "a" }, "text": "b", "expects_reply": expects_reply }))
}
fn runs() -> Vec<TaskRow> {
    vec![serde_json::from_value(json!({ "task": "task_1", "kind": "command", "title": "a build", "started": 0 })).unwrap()]
}
fn request(n: u8) -> RequestId {
    format!("req_{:016x}_{:016x}_{n}", 1, 1).parse().unwrap()
}
/// Which `wait` was closed, by a refusal that says why.
fn closed(closed: Option<Closed>, why: &str) -> Option<RequestId> {
    closed.map(|closed| {
        let refusal = Refusal::from(closed);
        assert_eq!((refusal.code(), refusal.message()), (ErrorCode::Cancelled, why));
        closed.0
    })
}
fn numbers(news: &[News]) -> Vec<u64> {
    news.iter().map(|news| news.seq.get()).collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    /// Something that a `wait` is for, or something else. `quiet`: it begins nothing.
    Happens {
        is_for: bool,
        quiet: bool,
    },
    /// Somebody asks something, and waits for it.
    Asks,
    /// Whoever told the first thing that a `wait` is for takes it back.
    Withdraws,
    Turn(bool),
    /// The first request has room for everything, the second only for one piece.
    Waits {
        request: u8,
        may_come: bool,
    },
    TimesOut(u8),
    /// The first or the second of its requests: the one that is open or not.
    Dropped(u8),
    NoticeGoes {
        room: usize,
    },
    Hook,
    /// What was given last is shown, and that is said.
    Shown,
    /// It is shown, and then the program dies before it can say so. Or it dies before.
    Breaks {
        shown: bool,
    },
    /// Its program ends, and another one goes on with the same conversation.
    Ends,
    /// Another conversation begins.
    Anew,
}
const STEPS: &[Step] = &[
    Step::Happens { is_for: true, quiet: false },
    Step::Happens { is_for: false, quiet: false },
    Step::Happens { is_for: true, quiet: true },
    Step::Happens { is_for: false, quiet: true },
    Step::Asks,
    Step::Withdraws,
    Step::Turn(true),
    Step::Turn(false),
    Step::Waits { request: 1, may_come: true },
    Step::Waits { request: 2, may_come: true },
    Step::Waits { request: 1, may_come: false },
    Step::TimesOut(1),
    Step::TimesOut(2),
    Step::Dropped(1),
    Step::Dropped(2),
    Step::NoticeGoes { room: ALL },
    Step::NoticeGoes { room: 0 },
    Step::Hook,
    Step::Shown,
    Step::Breaks { shown: true },
    Step::Breaks { shown: false },
    Step::Ends,
    Step::Anew,
];
const ALL: usize = 1 << 20;
fn room(request: u8) -> usize {
    if request == 1 { ALL } else { 0 }
}

/// Something that the agent hasn't said yet that it saw.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Held {
    seq: u64,
    is_for: bool,
    quiet: bool,
}
/// What is true, as whoever reads it keeps it beside the queue.
#[derive(Debug, Clone, Default)]
struct Truth {
    last: u64,
    held: Vec<Held>,
    /// The highest that the agent saw, and the last ones that it said so of.
    shown: u64,
    said: Vec<u64>,
    /// What is on its way, up to here.
    given: Option<u64>,
    /// The highest number that ever was given.
    ever: u64,
    turn: bool,
    /// Which request, whether anything can come, and whether it is to be answered.
    waits: Option<(u8, bool, bool)>,
}

impl Truth {
    fn happens(&mut self, is_for: bool, quiet: bool, ends: bool) {
        self.last += 1;
        self.held.push(Held { seq: self.last, is_for, quiet });
        self.waits.iter_mut().for_each(|(_, _, over)| *over |= ends);
    }
    /// It is given these: the oldest that it holds, as many as there is room for, and the very batch that is on its way.
    fn takes(&mut self, news: &[News], room: usize, path: &[Step]) {
        let there = self.held.iter().filter(|held| self.given.is_none_or(|given| held.seq <= given)).count();
        let fit = if room == 0 { there.min(1) } else { there };
        assert_eq!(numbers(news), self.held[..fit].iter().map(|held| held.seq).collect::<Vec<_>>(), "{path:?}");
        assert!(news.iter().zip(&self.held).all(|(news, held)| news.quiet == held.quiet.then_some(true)), "{path:?}");
        self.given = news.last().map(|news| news.seq.get()).or(self.given);
        self.ever = self.ever.max(self.given.unwrap_or_default());
    }
    fn answers(&mut self, reply: &WaitReply, path: &[Step]) {
        let (request, may_come, over) = self.waits.take().expect("it is open");
        self.takes(&reply.news, room(request), path);
        assert_eq!(reply.timed_out, (!over).then_some(true), "{path:?}");
        assert_eq!(reply.news.is_empty(), self.held.is_empty(), "{path:?}: it said nothing, and there was something");
        assert_eq!(reply.more, (self.held.len() > reply.news.len()).then_some(true), "{path:?}");
        let last = if request == 1 { self.said.clone() } else { vec![] };
        assert_eq!(reply.last.as_deref().map(numbers), (reply.news.is_empty() && (reply.running.is_empty() || !may_come)).then_some(last), "{path:?}");
    }
    fn sees(&mut self) {
        let seen = self.held.extract_if(.., |held| held.seq <= self.shown).map(|held| held.seq);
        self.said.extend(seen);
        self.said.drain(..self.said.len().saturating_sub(LAST_MAX));
    }
}

/// `queue` and `truth` after one more step. What was reached by it is counted.
fn goes(queue: &mut Queue, truth: &mut Truth, step: Step, running: &[TaskRow], path: &[Step], count: &mut impl FnMut(&'static str)) {
    match step {
        Step::Happens { is_for, quiet } => {
            truth.happens(is_for, quiet, is_for);
            assert_eq!(queue.happened(Wall::at(0), if is_for { time() } else { mail(false) }, quiet, is_for).get(), truth.last);
            count(if quiet && truth.waits.is_some_and(|(_, _, over)| !over) { "something quiet lets it wait" } else { "something happens" });
        }
        Step::Asks => {
            truth.happens(false, false, true);
            queue.happened(Wall::at(0), mail(true), false, false);
        }
        Step::Withdraws => {
            let held = truth.held.iter().position(|held| held.is_for && held.seq > truth.ever);
            let is_there = truth.held.iter().any(|held| held.is_for);
            assert_eq!(queue.withdraw(|news| *news == time()).is_some(), held.is_some(), "{path:?}");
            count(if held.is_some() {
                "taken back"
            } else if is_there {
                "too late to take it back"
            } else {
                "nothing to take back"
            });
            held.map(|at| truth.held.remove(at));
        }
        Step::Turn(runs) => {
            queue.turn(runs);
            truth.turn = runs;
        }
        Step::Waits { request: id, may_come } => {
            let over = truth.held.iter().any(|held| held.is_for || !held.quiet) || !may_come;
            let before = truth.waits.replace((id, may_come, over)).map(|(before, ..)| before).filter(|before| *before != id);
            let replaced = queue.open_wait(request(id), |news| *news == time(), may_come);
            assert_eq!(closed(replaced, "Another `wait` took its place."), before.map(request), "{path:?}: each is answered");
            if before.is_some() {
                count("a wait takes the place of another");
            }
            if over {
                count(if truth.given.is_some() { "a wait gets the batch that is on its way" } else { "a wait is answered at once" });
            }
        }
        Step::TimesOut(id) => {
            let is_open = truth.waits.is_some_and(|(open, ..)| open == id);
            let reply = queue.answer(request(id), running.to_vec(), room(id));
            assert_eq!(reply.is_some(), is_open, "{path:?}");
            if let Some(reply) = reply {
                count("a wait times out");
                truth.answers(&reply, path);
            }
        }
        Step::Dropped(id) => {
            assert_eq!(queue.wait_dropped(request(id)), truth.waits.is_some_and(|(open, ..)| open == id), "{path:?}");
            truth.waits = truth.waits.filter(|(open, ..)| *open != id);
        }
        Step::NoticeGoes { room } => {
            let notice = queue.notice(room);
            let may = !truth.turn && truth.waits.is_none() && truth.given.is_none() && truth.held.iter().any(|held| !held.quiet);
            assert_eq!(notice.is_some(), may, "{path:?}");
            if let Some(news) = notice {
                count(if news.len() < truth.held.len() { "a notice goes with what there is room for" } else { "a notice goes" });
                truth.takes(&news, room, path);
            }
        }
        Step::Hook => {
            let Closing { closed: over, gives: news } = queue.for_hook(ALL);
            assert_eq!(closed(over, "Its turn is over."), truth.waits.take().map(|(open, ..)| request(open)), "{path:?}: nobody listens to it any more");
            count(if over.is_some() { "a hook ends a wait" } else { "a hook" });
            truth.takes(&news, ALL, path);
        }
        Step::Shown => {
            // (after a break it says it on a new link, as `seen` of its next `wait`)
            if let Some(given) = truth.given.take() {
                count(if given <= truth.shown { "shown twice, by the same numbers" } else { "shown" });
                truth.shown = given;
            }
            truth.sees();
            queue.seen(Count::new(truth.shown).unwrap()).unwrap();
        }
        Step::Breaks { shown } => {
            queue.way_broke();
            if let Some(given) = truth.given.take()
                && shown
            {
                truth.shown = truth.shown.max(given);
            }
        }
        Step::Ends => {
            let open = truth.waits.take().map(|(open, ..)| request(open));
            assert_eq!(closed(queue.program_ended(), "The agent that waited has ended."), open, "{path:?}");
            (truth.given, truth.turn) = (None, false);
        }
        Step::Anew => {
            let open = truth.waits.take().map(|(open, ..)| request(open));
            assert_eq!(closed(queue.begins_anew(), "Another conversation runs here now."), open, "{path:?}");
            count(if truth.held.is_empty() { "another conversation" } else { "another conversation, and something was left" });
            (truth.held, truth.said, truth.given, truth.ever) = (vec![], vec![], None, truth.last);
        }
    }
    assert_eq!(queue.over(), truth.waits.filter(|(_, _, over)| *over).map(|(open, ..)| request(open)), "{path:?}");
    if let Some((id, _, true)) = truth.waits {
        let reply = queue.answer(request(id), running.to_vec(), room(id)).expect("it is open");
        count("a wait ends");
        truth.answers(&reply, path);
    }
}
/// Whatever has happened: a number that it was never given changes nothing, the next core knows as much, and once it is quiet, everything
/// comes that wasn't shown.
fn nothing_is_lost(queue: &Queue, truth: &Truth, path: &[Step]) {
    assert_eq!(queue.check(), Ok(()), "{path:?}");
    let mut left = queue.clone();
    assert_eq!(left.seen(Count::new(truth.ever + 1).unwrap()), Err(NeverGiven), "{path:?}");
    assert_eq!(left, *queue, "{path:?}");
    left.way_broke();
    _ = left.wait_dropped(request(1)) || left.wait_dropped(request(2));
    left.turn(false);
    let mut again = Queue::again(queue.last(), queue.given(), queue.waiting().cloned().collect(), queue.shown().cloned().collect());
    assert_eq!(again, left, "{path:?}: the next core knows something else");
    let all: Vec<_> = truth.held.iter().map(|held| held.seq).collect();
    let is_loud = truth.held.iter().any(|held| !held.quiet);
    assert_eq!(left.notice(ALL).as_deref().map(numbers), is_loud.then(|| all.clone()), "{path:?}: lost, or told again after it was seen");
    assert_eq!(numbers(&again.for_hook(ALL).gives), all, "{path:?}: what is quiet is lost");
}

#[test]
fn each_event_arrives_and_by_one_way() {
    const LONG: usize = 6;
    let mut counts = BTreeMap::<&str, usize>::new();
    let mut now = vec![(Queue::default(), Truth::default(), vec![])];
    let mut seen = HashSet::new();
    for _ in 0..LONG {
        let mut next = vec![];
        for (queue, truth, path) in &now {
            for step in STEPS {
                for running in [vec![], runs()] {
                    let (mut queue, mut truth, mut path) = (queue.clone(), truth.clone(), Vec::clone(path));
                    path.push(*step);
                    goes(&mut queue, &mut truth, *step, &running, &path, &mut |what| *counts.entry(what).or_default() += 1);
                    nothing_is_lost(&queue, &truth, &path);
                    if truth.last <= 4 && seen.insert(format!("{queue:?} {truth:?}")) {
                        next.push((queue, truth, path));
                    }
                }
            }
        }
        now = next;
    }
    println!("{counts:?}, {} states", seen.len());
    let all = [
        "a hook",
        "a hook ends a wait",
        "a notice goes",
        "a notice goes with what there is room for",
        "a wait ends",
        "a wait gets the batch that is on its way",
        "a wait is answered at once",
        "a wait takes the place of another",
        "a wait times out",
        "another conversation",
        "another conversation, and something was left",
        "nothing to take back",
        "shown",
        "shown twice, by the same numbers",
        "something happens",
        "something quiet lets it wait",
        "taken back",
        "too late to take it back",
    ];
    assert_eq!(counts.keys().copied().collect::<Vec<_>>(), all);
}

/// 1,859 waits of v1 were answered with "Nothing to wait for".
#[test]
fn a_wait_that_finds_nothing_says_how_it_ended() {
    let mut queue = Queue::default();
    for _ in 0..LAST_MAX + 2 {
        queue.happened(Wall::at(0), time(), false, false);
    }
    queue.notice(ALL).unwrap();
    queue.seen(Count::new(LAST_MAX as u64 + 2).unwrap()).unwrap();
    assert_eq!(queue.open_wait(request(1), |_| true, false), None);
    let reply = queue.answer(request(1), vec![], ALL).unwrap();
    assert_eq!((reply.news, reply.timed_out), (vec![], None));
    assert_eq!(numbers(&reply.last.unwrap()), (3..=LAST_MAX as u64 + 2).collect::<Vec<_>>());
    // With something that runs, and that can come, it says that instead.
    let mut waits = |may_come| {
        assert_eq!(queue.open_wait(request(1), |_| true, may_come), None);
        (queue.over(), queue.answer(request(1), runs(), 200).unwrap())
    };
    assert_eq!(waits(true), (None, WaitReply { news: vec![], running: runs(), last: None, timed_out: Some(true), more: None }));
    // What runs isn't what it waits for: then it hears of both, of the last as many as there is room for.
    let (over, reply) = waits(false);
    assert_eq!((over, reply.running, reply.timed_out), (Some(request(1)), runs(), None));
    let last = numbers(&reply.last.unwrap());
    assert!(last.len() > 1 && last.len() < LAST_MAX && last.ends_with(&[LAST_MAX as u64 + 2]), "{last:?}");
}

/// As it is sent: with the escapes, which can be six times as long as the text.
#[test]
fn a_batch_is_as_large_as_there_is_room() {
    let news = |text: &str| item(json!({ "kind": "reply", "mail": "mail_1", "from": "agt_2", "text": text }));
    for text in ["plain", "\"\"\"\"\"", "\u{1}\u{1}\u{1}", "ääää"] {
        let mut queue = Queue::default();
        (0..9).for_each(|_| _ = queue.happened(Wall::at(0), news(text), false, false));
        let one = serde_json::to_vec(queue.waiting().next().unwrap()).unwrap().len();
        for room in [0, 1, one + 1, 3 * (one + 1), 3 * (one + 1) - 1, 100 * one] {
            let sent = queue.clone().notice(room).unwrap();
            let bytes = serde_json::to_vec(&sent).unwrap().len();
            assert_eq!(sent.len(), (room / (one + 1)).clamp(1, 9), "{text:?} in {room}");
            assert!(sent.len() == 1 || bytes <= room + 1, "{text:?}: {bytes} bytes in {room}");
        }
    }
}

#[test]
fn a_wait_is_ended_by_what_it_is_for() {
    let wait = |wait: Value| serde_json::from_value::<WaitFor>(wait).unwrap();
    let task = |kind: &str, task: &str| {
        let mut news = json!({ "kind": kind, "task": { "task": task, "kind": "command", "title": "a", "started": 0 } });
        if kind == "stalled" {
            news["since"] = 0.into();
        }
        item(news)
    };
    let agent = |agent: &str| item(json!({ "kind": "agent", "agent": agent, "title": "a", "activity": { "state": "idle" } }));
    let watch = |what: Value| item(json!({ "kind": "watch", "what": what, "title": "a" }));
    // (the line of a child among its starter's tasks is that agent, and this one's own is of nobody else)
    let who = |wait: &WaitFor| match wait {
        WaitFor::Agent(_) => Some("agt_2".parse().unwrap()),
        WaitFor::Task(wait) if wait.task == "task_5".parse().unwrap() => Some("agt_5".parse().unwrap()),
        _ => None,
    };
    let matched = |task: &str| item(json!({ "kind": "matched", "task": { "task": task, "kind": "command", "title": "a", "started": 0 }, "lines": ["ready"] }));
    let gone = watch(json!({ "agent": "agt_5" }));
    let nobody = item(json!({ "kind": "reply", "mail": "mail_1", "from": "agt_2", "without": "expired" }));
    for (wait, ends, doesnt) in [
        (
            wait(json!({ "kind": "task", "task": "task_1" })),
            vec![task("task", "task_1"), task("stalled", "task_1"), matched("task_1")],
            vec![task("task", "task_2"), matched("task_2"), agent("agt_2"), time()],
        ),
        (wait(json!({ "kind": "task", "task": "task_5" })), vec![task("task", "task_5"), agent("agt_5"), gone], vec![task("task", "task_1"), agent("agt_2")]),
        (
            wait(json!({ "kind": "agent", "agent": "tab_7" })),
            vec![agent("agt_2"), watch(json!({ "agent": "agt_2" })), watch(json!({ "tab": "tab_7" }))],
            vec![agent("agt_3"), watch(json!({ "agent": "agt_3" })), watch(json!({ "tab": "tab_8" })), mail(false)],
        ),
        (
            wait(json!({ "kind": "reply", "mail": "mail_1" })),
            vec![item(json!({ "kind": "reply", "mail": "mail_1", "from": "agt_2", "text": "a" })), nobody],
            vec![mail(true), item(json!({ "kind": "reply", "mail": "mail_2", "from": "agt_2", "text": "a" }))],
        ),
        (wait(json!({ "kind": "time", "ms": 60_000 })), vec![time()], vec![task("task", "task_1")]),
    ] {
        assert!(ends.iter().all(|news| wait.is_ended_by(news, who)), "{wait:?}");
        assert!(!doesnt.iter().any(|news| wait.is_ended_by(news, who)), "{wait:?}");
    }
}

/// Atlas follows a tab without an agent, too, by its dot. v1, too, told of a run that ended with a question or an error.
#[test]
fn a_tab_without_an_agent_is_watched_by_its_dot() {
    let told = |on: &[WatchedFor], from, to| WatchRow { what: Watched::Tab("tab_7".parse().unwrap()), on: on.to_vec() }.told_by(from, to);
    let (finished, needs_user, exited) = (Some(WatchedFor::Finished), Some(WatchedFor::NeedsUser), Some(WatchedFor::Exited));
    // What whoever watches for all of it is told, and then for each alone.
    for (from, to, all, each) in [
        (Mark::Working, Mark::Quiet, finished, [finished, None, None]),
        (Mark::Working, Mark::Unseen, finished, [finished, None, None]),
        (Mark::Working, Mark::Error, finished, [finished, None, None]),
        (Mark::Working, Mark::Question, needs_user, [finished, needs_user, None]),
        (Mark::Working, Mark::Waiting, needs_user, [None, needs_user, None]),
        (Mark::Working, Mark::Exited, exited, [finished, None, exited]),
        (Mark::Quiet, Mark::Waiting, needs_user, [None, needs_user, None]),
        (Mark::Quiet, Mark::Question, needs_user, [None, needs_user, None]),
        (Mark::Quiet, Mark::Exited, exited, [None, None, exited]),
        (Mark::Waiting, Mark::Working, None, [None; 3]),
        (Mark::Quiet, Mark::Working, None, [None; 3]),
        (Mark::Quiet, Mark::Unseen, None, [None; 3]),
        (Mark::Unseen, Mark::Quiet, None, [None; 3]),
        (Mark::Working, Mark::Working, None, [None; 3]),
    ] {
        assert_eq!(told(WatchedFor::ALL, from, to), all, "{from:?} {to:?}");
        assert_eq!(WatchedFor::ALL.iter().map(|wish| told(&[*wish], from, to)).collect::<Vec<_>>(), each, "{from:?} {to:?}");
    }
}
