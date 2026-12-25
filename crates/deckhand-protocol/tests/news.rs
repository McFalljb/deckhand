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
    /// Something the agent waits for, something else, or a question.
    Happens(bool),
    Asks,
    Turn(bool),
    Waits {
        request: u8,
        may_come: bool,
    },
    TimesOut(u8),
    /// The first or the second of its requests: the one that is open or not.
    Dropped(u8),
    NoticeGoes,
    Hook,
    /// What was given last is shown, and that is said.
    Shown,
    /// It is shown, and then the program dies before it can say so. Or it dies before.
    Breaks {
        shown: bool,
    },
}
const STEPS: &[Step] = &[
    Step::Happens(true),
    Step::Happens(false),
    Step::Asks,
    Step::Turn(true),
    Step::Turn(false),
    Step::Waits { request: 1, may_come: true },
    Step::Waits { request: 2, may_come: true },
    Step::Waits { request: 1, may_come: false },
    Step::TimesOut(1),
    Step::TimesOut(2),
    Step::Dropped(1),
    Step::Dropped(2),
    Step::NoticeGoes,
    Step::Hook,
    Step::Shown,
    Step::Breaks { shown: true },
    Step::Breaks { shown: false },
];

/// What is true, kept beside the queue.
#[derive(Debug, Clone, Default)]
struct Truth {
    happened: u64,
    /// The agent saw everything up to here, and up to here it was said.
    shown: u64,
    said: u64,
    /// What is on its way, up to here.
    given: Option<u64>,
    /// The highest number that ever was.
    ever: u64,
    turn: bool,
    waits: Option<u8>,
}

impl Truth {
    fn takes(&mut self, news: &[News], path: &[Step]) {
        // In order, none left out, beginning with the first that wasn't said to be shown.
        let all: Vec<_> = (self.said + 1..=self.said + news.len() as u64).collect();
        assert_eq!(numbers(news), all, "{path:?}");
        if let Some(given) = self.given {
            assert_eq!(news.last().map(|news| news.seq.get()), Some(given), "{path:?}: another batch than the one on its way");
        }
        self.given = news.last().map(|news| news.seq.get()).or(self.given);
        self.ever = self.ever.max(self.given.unwrap_or_default());
    }
    fn answers(&mut self, reply: &WaitReply, path: &[Step]) {
        self.takes(&reply.news, path);
        self.waits = None;
        assert_eq!(reply.news.is_empty(), self.happened == self.said, "{path:?}: it said nothing, and there was something");
        assert_eq!(reply.last.as_ref().map(|last| last.len() as u64), (reply.news.is_empty() && reply.running.is_empty()).then_some(self.said.min(LAST_MAX as u64)), "{path:?}");
    }
}

#[test]
fn each_event_arrives_and_by_one_way() {
    const LONG: usize = 8;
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
                    let mut count = |what| *counts.entry(what).or_default() += 1;
                    match *step {
                        Step::Happens(_) | Step::Asks => {
                            let (news, ends) = if let Step::Happens(ends) = step { (time(), *ends) } else { (mail(true), false) };
                            truth.happened += 1;
                            assert_eq!(queue.happened(Wall::at(0), news, ends).get(), truth.happened);
                            let reply = queue.wait_reply(&running);
                            assert_eq!(reply.as_ref().map(|(id, _)| *id), truth.waits.filter(|_| *step != Step::Happens(false)).map(request), "{path:?}");
                            if let Some((_, reply)) = reply {
                                count("a wait ends");
                                truth.answers(&reply, &path);
                            }
                        }
                        Step::Turn(runs) => {
                            queue.turn(runs);
                            truth.turn = runs;
                        }
                        Step::Waits { request: id, may_come } => {
                            let there = truth.happened > truth.said;
                            let before = truth.waits.replace(id).filter(|before| *before != id);
                            let Closing { closed: replaced, gives: reply } = queue.open_wait(request(id), &running, may_come);
                            assert_eq!(closed(replaced, "Another `wait` took its place."), before.map(request), "{path:?}: each is answered");
                            if before.is_some() {
                                count("a wait takes the place of another");
                            }
                            assert_eq!(reply.is_some(), there || !may_come, "{path:?}");
                            if let Some(reply) = reply {
                                count(if truth.given.is_some() { "a wait gets the batch that is on its way" } else { "a wait is answered at once" });
                                assert_eq!(reply.timed_out, None);
                                truth.answers(&reply, &path);
                            }
                        }
                        Step::TimesOut(id) => {
                            let reply = queue.wait_timed_out(request(id), &running);
                            assert_eq!(reply.is_some(), truth.waits == Some(id), "{path:?}");
                            if let Some(reply) = reply {
                                count("a wait times out");
                                assert_eq!(reply.timed_out, Some(true));
                                truth.answers(&reply, &path);
                            }
                        }
                        Step::Dropped(id) => {
                            assert_eq!(queue.wait_dropped(request(id)), truth.waits == Some(id), "{path:?}");
                            truth.waits = truth.waits.filter(|open| *open != id);
                        }
                        Step::NoticeGoes => {
                            let notice = queue.notice();
                            let may = !truth.turn && truth.waits.is_none() && truth.given.is_none() && truth.happened > truth.said;
                            assert_eq!(notice.is_some(), may, "{path:?}");
                            if let Some(news) = notice {
                                count("a notice goes");
                                assert_eq!(news.len() as u64, truth.happened - truth.said, "all of it at once");
                                truth.takes(&news, &path);
                            }
                        }
                        Step::Hook => {
                            let Closing { closed: over, gives: news } = queue.for_hook();
                            assert_eq!(closed(over, "Its turn is over."), truth.waits.take().map(request), "{path:?}: nobody listens to it any more");
                            if over.is_some() {
                                count("a hook ends a wait");
                            }
                            assert_eq!(news.is_empty(), truth.happened == truth.said, "{path:?}");
                            truth.takes(&news, &path);
                        }
                        Step::Shown => {
                            // (after a break it says it on a new link, as `seen` of its next `wait`)
                            if let Some(given) = truth.given.take() {
                                count(if given <= truth.shown { "shown twice, by the same numbers" } else { "shown" });
                                truth.shown = given;
                            }
                            truth.said = truth.shown;
                            queue.seen(Count::new(truth.said).unwrap()).unwrap();
                        }
                        Step::Breaks { shown } => {
                            queue.way_broke();
                            if let Some(given) = truth.given.take()
                                && shown
                            {
                                truth.shown = truth.shown.max(given);
                            }
                        }
                    }
                    // Whatever has happened: a number that it was never given changes nothing, and once it is quiet,
                    // everything that wasn't shown comes.
                    let mut quiet = queue.clone();
                    assert_eq!(quiet.seen(Count::new(truth.ever + 1).unwrap()), Err(NeverGiven), "{path:?}");
                    assert_eq!(quiet, queue, "{path:?}");
                    quiet.way_broke();
                    _ = quiet.wait_dropped(request(1)) || quiet.wait_dropped(request(2));
                    quiet.turn(false);
                    let left = quiet.notice().unwrap_or_default();
                    assert_eq!(numbers(&left), (truth.said + 1..=truth.happened).collect::<Vec<_>>(), "{path:?}: lost, or told again after it was seen");
                    assert!(truth.said <= truth.shown, "{path:?}");

                    if truth.happened <= 4 && seen.insert(format!("{queue:?} {truth:?}")) {
                        next.push((queue, truth, path));
                    }
                }
            }
        }
        now = next;
    }
    println!("{counts:?}, {} states", seen.len());
    let all = [
        "a hook ends a wait",
        "a notice goes",
        "a wait ends",
        "a wait gets the batch that is on its way",
        "a wait is answered at once",
        "a wait takes the place of another",
        "a wait times out",
        "shown",
        "shown twice, by the same numbers",
    ];
    assert_eq!(counts.keys().copied().collect::<Vec<_>>(), all);
}

/// 1,859 waits of v1 were answered with "Nothing to wait for".
#[test]
fn a_wait_that_finds_nothing_says_how_it_ended() {
    let mut queue = Queue::default();
    for _ in 0..LAST_MAX + 2 {
        queue.happened(Wall::at(0), time(), false);
    }
    queue.notice().unwrap();
    queue.seen(Count::new(LAST_MAX as u64 + 2).unwrap()).unwrap();
    let reply = queue.open_wait(request(1), &[], false).gives.unwrap();
    assert_eq!((reply.news, reply.timed_out), (vec![], None));
    assert_eq!(numbers(&reply.last.unwrap()), (3..=LAST_MAX as u64 + 2).collect::<Vec<_>>());
    // With something that runs, it says that instead.
    assert_eq!(queue.open_wait(request(1), &runs(), true), Closing { closed: None, gives: None });
    assert_eq!(queue.wait_timed_out(request(1), &runs()).unwrap(), WaitReply { news: vec![], running: runs(), last: None, timed_out: Some(true), more: None });
}

#[test]
fn after_a_restart_the_numbers_go_on() {
    let mut queue = Queue::default();
    for _ in 0..3 {
        queue.happened(Wall::at(0), time(), false);
    }
    let sent = queue.notice().unwrap();
    queue.seen(Count::new(2).unwrap()).unwrap();
    assert_eq!(queue.notice(), None, "the batch is still on its way");

    let mut queue = Queue::again(sent[2].seq, vec![sent[2].clone()], sent[..2].to_vec());
    queue.happened(Wall::at(0), time(), false);
    assert_eq!(numbers(&queue.notice().unwrap()), [3, 4]);

    // What says that it was shown can come only now.
    let mut queue = Queue::again(sent[2].seq, vec![sent[2].clone()], sent[..2].to_vec());
    queue.seen(sent[2].seq).unwrap();
    assert_eq!(queue.notice(), None);

    // How it all ended is known as before, to whoever waits for nothing any more.
    let last = |mut queue: Queue| numbers(&queue.open_wait(request(1), &[], false).gives.unwrap().last.unwrap());
    assert_eq!(last(queue), [1, 2, 3]);
    let many: Vec<_> = (1..=LAST_MAX as u64 + 5).map(|n| News { seq: Count::new(n).unwrap(), ..sent[0].clone() }).collect();
    assert_eq!(last(Queue::again(many.last().unwrap().seq, vec![], many.clone())), (6..=LAST_MAX as u64 + 5).collect::<Vec<_>>());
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
