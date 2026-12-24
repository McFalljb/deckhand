//! What an agent is told reaches it once by one way, whatever breaks (docs/plans/rust-core-rewrite.md §3.14 D). Every
//! order of what can happen up to a length, with somebody at the other end who keeps count.

use std::collections::{BTreeMap, HashSet};

use deckhand_protocol::{
    agent::{News, NewsItem, TaskRow, WaitFor},
    command::agents::WaitReply,
    news::{LAST_MAX, Queue},
    number::Count,
    text::Wall,
};
use serde_json::{Value, json};

fn item(news: Value) -> NewsItem {
    serde_json::from_value(news).unwrap()
}
fn time() -> NewsItem {
    item(json!({ "kind": "time" }))
}
fn mail(expects_reply: bool) -> NewsItem {
    item(json!({ "kind": "mail", "mail": "mail_1", "from": "agt_2", "title": "a", "text": "b", "expects_reply": expects_reply }))
}
fn runs() -> Vec<TaskRow> {
    vec![serde_json::from_value(json!({ "task": "task_1", "kind": "command", "title": "a build", "started": 0 })).unwrap()]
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
        may_come: bool,
    },
    TimesOut,
    Dropped,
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
    Step::Waits { may_come: true },
    Step::Waits { may_come: false },
    Step::TimesOut,
    Step::Dropped,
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
    turn: bool,
    waits: bool,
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
    }
    fn answers(&mut self, reply: &WaitReply, path: &[Step]) {
        self.takes(&reply.news, path);
        self.waits = false;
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
                            assert_eq!(reply.is_some(), truth.waits && *step != Step::Happens(false), "{path:?}");
                            if let Some(reply) = reply {
                                count("a wait ends");
                                truth.answers(&reply, &path);
                            }
                        }
                        Step::Turn(runs) => {
                            queue.turn(runs);
                            truth.turn = runs;
                        }
                        Step::Waits { may_come } => {
                            let there = truth.happened > truth.said;
                            truth.waits = true;
                            let reply = queue.open_wait(&running, may_come);
                            assert_eq!(reply.is_some(), there || !may_come, "{path:?}");
                            if let Some(reply) = reply {
                                count(if truth.given.is_some() { "a wait gets the batch that is on its way" } else { "a wait is answered at once" });
                                assert_eq!(reply.timed_out, None);
                                truth.answers(&reply, &path);
                            }
                        }
                        Step::TimesOut => {
                            let reply = queue.wait_timed_out(&running);
                            assert_eq!(reply.is_some(), truth.waits, "{path:?}");
                            if let Some(reply) = reply {
                                count("a wait times out");
                                assert_eq!(reply.timed_out, Some(true));
                                truth.answers(&reply, &path);
                            }
                        }
                        Step::Dropped => {
                            queue.wait_dropped();
                            truth.waits = false;
                        }
                        Step::NoticeGoes => {
                            let notice = queue.notice();
                            let may = !truth.turn && !truth.waits && truth.given.is_none() && truth.happened > truth.said;
                            assert_eq!(notice.is_some(), may, "{path:?}");
                            if let Some(news) = notice {
                                count("a notice goes");
                                assert_eq!(news.len() as u64, truth.happened - truth.said, "all of it at once");
                                truth.takes(&news, &path);
                            }
                        }
                        Step::Hook => {
                            let news = queue.for_hook();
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
                            queue.seen(Count::new(truth.said).unwrap());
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
                    // Whatever has happened: once it is quiet, everything that wasn't shown comes.
                    let mut quiet = queue.clone();
                    quiet.way_broke();
                    quiet.wait_dropped();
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
    let all = ["a notice goes", "a wait ends", "a wait gets the batch that is on its way", "a wait is answered at once", "a wait times out", "shown", "shown twice, by the same numbers"];
    assert_eq!(counts.keys().copied().collect::<Vec<_>>(), all);
}

#[test]
fn what_wasnt_given_cant_have_been_seen() {
    let mut queue = Queue::default();
    queue.happened(Wall::at(0), time(), false);
    queue.seen(Count::MAX);
    assert_eq!(numbers(&queue.notice().unwrap()), [1]);
}

/// 1,859 waits of v1 were answered with "Nothing to wait for".
#[test]
fn a_wait_that_finds_nothing_says_how_it_ended() {
    let mut queue = Queue::default();
    for _ in 0..LAST_MAX + 2 {
        queue.happened(Wall::at(0), time(), false);
    }
    queue.notice().unwrap();
    queue.seen(Count::MAX);
    let reply = queue.open_wait(&[], false).unwrap();
    assert_eq!((reply.news, reply.timed_out), (vec![], None));
    assert_eq!(numbers(&reply.last.unwrap()), (3..=LAST_MAX as u64 + 2).collect::<Vec<_>>());
    // With something that runs, it says that instead.
    assert_eq!(queue.open_wait(&runs(), true), None);
    assert_eq!(queue.wait_timed_out(&runs()).unwrap(), WaitReply { news: vec![], running: runs(), last: None, timed_out: Some(true) });
}

#[test]
fn after_a_restart_the_numbers_go_on() {
    let mut queue = Queue::default();
    for _ in 0..3 {
        queue.happened(Wall::at(0), time(), false);
    }
    let sent = queue.notice().unwrap();
    queue.seen(Count::new(2).unwrap());
    assert_eq!(queue.notice(), None, "the batch is still on its way");

    let mut queue = Queue::again(sent[2].seq, vec![sent[2].clone()]);
    queue.happened(Wall::at(0), time(), false);
    assert_eq!(numbers(&queue.notice().unwrap()), [3, 4]);

    // What says that it was shown can come only now.
    let mut queue = Queue::again(sent[2].seq, vec![sent[2].clone()]);
    queue.seen(sent[2].seq);
    assert_eq!(queue.notice(), None);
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
    let who = |_| Some("agt_2".parse().unwrap());
    for (wait, ends, doesnt) in [
        (wait(json!({ "kind": "task", "task": "task_1" })), vec![task("task", "task_1"), task("stalled", "task_1")], vec![task("task", "task_2"), agent("agt_2"), time()]),
        (wait(json!({ "kind": "agent", "agent": "tab_7" })), vec![agent("agt_2"), item(json!({ "kind": "watch", "agent": "agt_2", "title": "a" }))], vec![agent("agt_3"), mail(false)]),
        (
            wait(json!({ "kind": "reply", "mail": "mail_1" })),
            vec![item(json!({ "kind": "reply", "mail": "mail_1", "from": "agt_2", "text": "a" }))],
            vec![mail(true), item(json!({ "kind": "reply", "mail": "mail_2", "from": "agt_2", "text": "a" }))],
        ),
        (wait(json!({ "kind": "time", "ms": 5 })), vec![time()], vec![task("task", "task_1")]),
    ] {
        assert!(ends.iter().all(|news| wait.is_ended_by(news, who)), "{wait:?}");
        assert!(!doesnt.iter().any(|news| wait.is_ended_by(news, who)), "{wait:?}");
    }
}
