//! The life of a request, by the steps of the last review: from one place to the next, and whatever comes just then.

use std::time::Duration;

use deckhand_protocol::{
    command::desk::{ConfirmAccept, ConfirmCancel, Done as Did, RequestCancel, RequestOutcome, RequestOutcomeReply},
    policy::Level,
};

use super::{
    testing::{Heard::*, *},
    *,
};
use crate::{limits, probe};

/// Nobody's, and it does nothing: for a long line of what goes on next.
#[derive(Debug, Clone, PartialEq)]
struct Wake(u8);
impl Step for Wake {
    type Came = ();
    type Reply = Did;
    fn go_on(self, _: &mut Cx<'_>, _: Result<(), Refusal>) -> Outcome<Did> {
        Ok(Did {}.into())
    }
}
impl Unasked for Wake {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}
/// Two thousand that wait, twice.
fn sleepers(d: &mut Desk) {
    d.does(|cx| (0..4 * limits::UNITS_PER_TURN_MAX).for_each(|n| cx.begin(on::word(Duration::from_secs(2)), Wake((n % 2) as u8)).unwrap()));
}
/// One half of them goes on. Of these a thousand are left for the next turn.
fn wake(d: &mut Desk, half: u8) {
    d.does(|cx| cx.end(&(), |it: &Wake| it.0 == half));
}
/// The next turn begins with a thousand units that are left of the last one.
fn backlog(d: &mut Desk) {
    sleepers(d);
    wake(d, 0);
}
fn row(d: &Desk, key: &str) -> Option<String> {
    d.core.model.probe.row(key).map(String::from)
}
fn full() -> Refusal {
    Refusal::new(ErrorCode::DiskFull, "The disk is full.")
}
fn outcome(d: &mut Desk, client: &mut Someone, of: RequestId) -> &'static str {
    let asks = d.asks(client, RequestOutcome { request: of });
    let said = d.hears(client).into_iter().find_map(|it| match it {
        CoreMessage::Result(ResultMessage { id, result: Said::Final(Finally { answer }), .. }) if id == asks => Some(answer),
        _ => None,
    });
    match said.unwrap().read::<RequestOutcome>().unwrap() {
        RequestOutcomeReply::Running(_) => "running",
        RequestOutcomeReply::Done(_) => "done",
        RequestOutcomeReply::Refused(_) => "refused",
        RequestOutcomeReply::NotRun(_) => "not run",
        RequestOutcomeReply::Unknown(_) => "unknown",
    }
}
fn accept(d: &mut Desk, w: &mut Someone, asks: Heard) {
    let Asks(ask, _, Some(token)) = asks else { panic!("{asks:?}") };
    d.asks(w, ConfirmAccept { ask, token });
}
fn started(d: &Desk, job: &str) -> bool {
    d.there.0.borrow().trail.iter().any(|it| *it == format!("start Acts(\"{job}\")") || *it == format!("start Looks(\"{job}\")"))
}
fn fill(d: &mut Desk) {
    d.does(|cx| (0..limits::workers(io::Pool::Programs).0).for_each(|n| probe::begin(cx, &format!("busy{n}"), "").unwrap()));
}
fn trouble(d: &Desk, on: bool) {
    d.there.0.borrow_mut().trouble = on.then(full);
}

/// A core before this one did these requests, each by its client and its number.
fn had_answers(d: &mut Desk, all: impl Iterator<Item = (u64, u64)>) {
    let epoch = d.core.model.engine.epoch();
    let record = Record { by: Caller::Script {}, command: deckhand_protocol::command::CommandName::TerminalSendText, end: requests::End::Over(done()) };
    let record = serde_json::to_string(&record).unwrap();
    for (client, seq) in all {
        let id = RequestId { epoch, client, seq: seq.into() };
        d.there.0.borrow_mut().store.insert(("requests".into(), serde_json::to_string(&id).unwrap()), record.clone());
    }
    d.restart(Ends::Killed);
}

// ---- 2
/// The reviewer's own steps.
#[test]
fn r02_it_is_never_said_to_be_not_run() {
    let mut d = Desk::new();
    let mut w = d.window();
    d.does(|cx| cx.model.probe.set("lost", "npm"));
    let id = d.runs(&mut w, "act x");
    let q = d.answer(&mut w);
    backlog(&mut d);
    accept(&mut d, &mut w, q);
    assert!(d.there.0.borrow().jobs.is_empty());
    assert_eq!(outcome(&mut d, &mut w, id), "running");
}
#[test]
fn r02_between_the_yes_and_its_start_it_runs() {
    let mut d = Desk::new();
    let mut w = d.window();
    d.does(|cx| cx.model.probe.set("lost", "npm"));
    let id = d.runs(&mut w, "act x");
    let q = d.answer(&mut w);
    backlog(&mut d);
    accept(&mut d, &mut w, q);
    assert!(!started(&d, "x"));
    // (one that comes twice just then isn't done twice either)
    d.says(&w, &ClientMessage::Command(Request { id, command: probe::a_script("act x") }));
    assert_eq!(outcome(&mut d, &mut w, id), "running");
    d.turn(Event::Deadline);
    assert_eq!(d.there.0.borrow().trail.iter().filter(|it| **it == "start Acts(\"x\")").count(), 1);
}
#[test]
fn r02_it_can_be_cancelled_there() {
    let mut d = Desk::new();
    let mut w = d.window();
    d.does(|cx| cx.model.probe.set("lost", "npm"));
    let id = d.runs(&mut w, "act x");
    let q = d.answer(&mut w);
    backlog(&mut d);
    accept(&mut d, &mut w, q);
    d.asks(&mut w, RequestCancel { request: id });
    d.turn(Event::Deadline);
    assert_eq!((d.heard(&mut w), started(&d, "x")), (vec![Done, Done, finished(Refused(ErrorCode::Cancelled))], false));
}

// ---- 3
#[test]
fn r03_a_part_doesnt_start_after_a_cancel() {
    for script in ["do (act x)", "do (set x 1)"] {
        let mut d = Desk::new();
        let mut w = d.window();
        backlog(&mut d);
        let id = d.runs(&mut w, script);
        d.asks(&mut w, RequestCancel { request: id });
        d.turn(Event::Deadline);
        assert_eq!((d.heard(&mut w), started(&d, "x"), row(&d, "x")), (vec![Pending, Done, finished(Refused(ErrorCode::Cancelled))], false, None), "{script}");
    }
}
#[test]
fn r03_what_only_looked_changes_nothing_after_a_cancel() {
    for script in ["look x; set changed yes", "do (look x; set changed yes)", "do (look x); set changed yes", "set before 1; do (look x); set changed yes"] {
        let mut d = Desk::new();
        let mut w = d.window();
        let id = d.runs(&mut w, script);
        d.asks(&mut w, RequestCancel { request: id });
        d.works("Looks");
        assert_eq!((d.heard(&mut w), row(&d, "changed")), (vec![Pending, Done, finished(Refused(ErrorCode::Cancelled))], None), "{script}");
    }
}
/// The read has come, and its next step stands in the line. Or a part has answered, and its whole stands in the line: then
/// it counts what the part did, and not what the whole did before.
#[test]
fn r03_not_even_if_it_came_before_the_cancel() {
    for (script, changes) in [
        ("look x; set changed yes", false),
        ("do (look x); set changed yes", false),
        ("set before 1; do (look x); set changed yes", false),
        ("do (look x; set b 1); set changed yes", true),
        ("do (set b 1); set changed yes", true),
    ] {
        let mut d = Desk::new();
        let mut w = d.window();
        let looks = script.contains("look");
        let id = if looks { d.runs(&mut w, script) } else { RequestId { epoch: w.epoch, client: w.run, seq: 1.into() } };
        backlog(&mut d);
        if looks {
            d.works("Looks")
        } else {
            _ = d.runs(&mut w, script)
        }
        // Its next step is the only thing in the line. For a part, that is done now, and the whole is behind a thousand others.
        if script.contains("do (") {
            wake(&mut d, 1);
        }
        d.asks(&mut w, RequestCancel { request: id });
        (0..2).for_each(|_| d.turn(Event::Deadline));
        let end = if changes { Done } else { Refused(ErrorCode::Cancelled) };
        assert_eq!((d.heard(&mut w), row(&d, "changed").is_some()), (vec![Pending, Done, finished(end)], changes), "{script}");
    }
}
/// What was begun and acts goes to its end, and its true result is stored. Nothing new is waited for.
#[test]
fn r03_what_acted_is_told_as_it_was() {
    let mut d = Desk::new();
    let mut w = d.window();
    let id = d.runs(&mut w, "act x; set a 1");
    d.asks(&mut w, RequestCancel { request: id });
    // (it was through before it heard that it should end)
    d.there.0.borrow_mut().cancelled.clear();
    d.works("x");
    assert_eq!((d.heard(&mut w), row(&d, "a").as_deref()), (vec![Pending, Done, finished(Done)], Some("1")));
    d.restart(Ends::Killed);
    d.comes_back(&mut w);
    assert_eq!(outcome(&mut d, &mut w, id), "done");

    let id = d.runs(&mut w, "act x; act y; set b 1");
    d.asks(&mut w, RequestCancel { request: id });
    d.there.0.borrow_mut().cancelled.clear();
    d.works("x");
    assert_eq!((d.heard(&mut w).pop(), started(&d, "y"), row(&d, "b")), (Some(finished(Refused(ErrorCode::Cancelled))), false, None));
}
/// The window can't be told to stop, and it says what became of it.
#[test]
fn r03_a_call_that_acts_goes_to_its_end() {
    let mut d = Desk::new();
    let (mut w, mut a) = (d.window(), d.agent(1, Level::Free));
    let id = d.runs(&mut a, "open https://a.example; set a 1");
    let Called(call) = d.answer(&mut w) else { panic!() };
    d.asks(&mut a, RequestCancel { request: id });
    assert_eq!(d.heard(&mut a), [Pending, Done]);
    d.answers(&w, call, done());
    assert_eq!((d.heard(&mut a), outcome(&mut d, &mut a, id)), (vec![finished(Done)], "done"));
}
/// Whoever has a full disk can still stop what they began.
#[test]
fn r03_a_cancel_counts_on_a_full_disk() {
    let mut d = Desk::new();
    let mut w = d.window();
    let id = d.runs(&mut w, "look x; set a 1");
    trouble(&d, true);
    d.asks(&mut w, RequestCancel { request: id });
    trouble(&d, false);
    d.works("x");
    assert_eq!((d.heard(&mut w), row(&d, "a")), (vec![Pending, Done, finished(Refused(ErrorCode::Cancelled))], None));
}
/// Not even by a step that would go on without what it waited for.
#[test]
fn r03_a_question_about_a_part_that_is_cancelled_begins_nothing() {
    let mut d = Desk::new();
    let mut w = d.window();
    d.does(|cx| cx.model.probe.set("lost", "npm"));
    let id = d.runs(&mut w, "of whole; do (set a 1); set c 1 or act y");
    assert_eq!((d.heard(&mut w), d.core.model.engine.asks.len()), (vec![Pending], 1));
    d.asks(&mut w, RequestCancel { request: id });
    assert_eq!((d.heard(&mut w), started(&d, "y"), row(&d, "a")), (vec![Done, finished(Refused(ErrorCode::Cancelled))], false, None));
}

// ---- 4
#[test]
fn r04_a_job_that_waited_leaves_only_from_a_store_that_the_drive_has() {
    let mut d = Desk::new();
    let mut w = d.window();
    fill(&mut d);
    let id = d.runs(&mut w, "act scheduled");
    d.runs(&mut w, "set b 1");
    trouble(&d, true);
    d.works("busy0");
    assert!(!started(&d, "scheduled"));
    assert_eq!(d.heard(&mut w).pop(), Some(finished(Refused(ErrorCode::DiskFull))));
    trouble(&d, false);
    d.restart(Ends::PowerCut);
    d.comes_back(&mut w);
    assert_eq!(outcome(&mut d, &mut w, id), "unknown");
}
#[test]
fn r04_it_waits_for_the_drive_once_and_only_if_there_is_something() {
    for (between, syncs) in [("set b 1", 1), ("look z", 0)] {
        let mut d = Desk::new();
        let mut w = d.window();
        fill(&mut d);
        d.runs(&mut w, "act scheduled");
        d.runs(&mut w, between);
        d.there.0.borrow_mut().trail.clear();
        d.works("busy0");
        let world = d.there.0.borrow();
        assert_eq!(world.trail.iter().filter(|it| *it == "commit PowerCut").count(), syncs, "{between}");
        assert!(world.trail.contains(&"start Acts(\"scheduled\")".to_string()) && world.on_drive == world.store, "{between}");
    }
}

// ---- 8
#[test]
fn r08_a_job_that_waited_too_long_doesnt_start_whoever_comes_first() {
    let mut d = Desk::new();
    let mut w = d.window();
    fill(&mut d);
    d.runs(&mut w, "act ninth");
    d.there.0.borrow_mut().now += limits::QUEUE_WAIT.as_millis() as u64 + 1;
    d.works("busy0");
    assert_eq!((started(&d, "ninth"), d.heard(&mut w)), (false, vec![Pending, finished(Refused(ErrorCode::Timeout))]));
}
#[test]
fn r08_the_owed_end_of_a_forgotten_client_is_kept_by_nobody() {
    let mut d = Desk::new();
    let mut a = d.agent(1, Level::Free);
    let id = d.runs(&mut a, "act x");
    d.leaves(&a);
    trouble(&d, true);
    d.there.0.borrow_mut().now += limits::CLIENT_WAIT.as_millis() as u64 + 1;
    d.turn(Event::Deadline);
    d.later(limits::CANCEL_WAIT);
    assert!(d.core.model.engine.requests.is_empty() && d.core.clients.0.is_empty());
    trouble(&d, false);
    d.later(limits::WRITE_AGAIN);
    assert!(!d.there.0.borrow().store.keys().any(|(table, _)| table == "requests"));
    d.comes_back(&mut a);
    assert_eq!(outcome(&mut d, &mut a, id), "unknown");
}

// ---- 9
#[test]
fn r09_after_a_restart_no_more_answers_are_kept_than_before() {
    let mut d = Desk::new();
    let mut a = d.agent(1, Level::Free);
    let ids: Vec<_> = (0..limits::ANSWERS_KEPT_MAX).map(|n| d.runs(&mut a, &format!("set a {n}"))).collect();
    d.restart(Ends::Killed);
    d.comes_back(&mut a);
    for n in 0..3 {
        d.runs(&mut a, &format!("set b {n}"));
    }
    assert_eq!(d.core.model.engine.requests.len(), limits::ANSWERS_KEPT_MAX);
    assert_eq!([ids[0], ids[2], ids[20]].map(|id| outcome(&mut d, &mut a, id)), ["unknown", "unknown", "done"]);
    // and what is confirmed goes, as always
    d.hears(&mut a);
    d.has(&a);
    assert!(d.core.model.engine.requests.len() < limits::ANSWERS_KEPT_MAX);
}
#[test]
fn r09_a_thousand_clients_that_go_together_cost_one_commit() {
    let mut d = Desk::new();
    let clients = limits::UNITS_PER_TURN_MAX as u64 + 1;
    let until = Moment((limits::CLIENT_WAIT.as_millis() as u64) * 1_000_000);
    had_answers(&mut d, (1..=clients).map(|client| (client, 1)));
    assert_eq!(d.core.clients.0.len(), clients as usize);
    d.there.0.borrow_mut().trail.clear();
    d.there.0.borrow_mut().now = until.0 / 1_000_000;
    d.turn(Event::Deadline);
    let commits = |d: &Desk| d.there.0.borrow().trail.iter().filter(|it| it.starts_with("commit")).count();
    assert_eq!(commits(&d), 1);
    // The rest is due at once.
    assert_eq!(d.core.clients.0.len(), 1);
    d.later(Duration::from_millis(1));
    assert_eq!((commits(&d), d.core.clients.0.len(), d.core.model.engine.requests.len()), (2, 0, 0));
}

// ---- 10
/// Killed after the first commit of the no, whatever it was about.
#[test]
fn r10_the_no_is_stored_with_the_end_of_the_question() {
    for script in ["set a 1", "of whole; do (set a 1)", "of whole; set b 1; do (set a 1)"] {
        let mut d = Desk::new();
        let (mut w, mut a) = (d.window(), d.agent(1, Level::Free));
        d.does(|cx| cx.model.probe.set("lost", "npm"));
        let id = d.runs(&mut a, script);
        let ask = *d.core.model.engine.asks.iter().next().unwrap().0;
        d.there.0.borrow_mut().snapshots = Some(vec![]);
        let no = d.asks(&mut w, ConfirmCancel { ask });
        {
            let mut world = d.there.0.borrow_mut();
            world.store = world.snapshots.take().unwrap().remove(0);
        }
        d.restart(Ends::Killed);
        d.comes_back(&mut w);
        d.comes_back(&mut a);
        // (one that had done something was not over yet: that it was cut off is what is true)
        let end = if script.contains("set b") { "unknown" } else { "refused" };
        assert_eq!((outcome(&mut d, &mut w, no), outcome(&mut d, &mut a, id)), ("done", end), "{script}");
    }
}
/// An end that can't be stored is said and owed: also a no.
#[test]
fn r10_a_no_counts_on_a_full_disk() {
    let mut d = Desk::new();
    let (mut w, mut a) = (d.window(), d.agent(1, Level::Free));
    d.does(|cx| cx.model.probe.set("lost", "npm"));
    let id = d.runs(&mut a, "set a 1");
    let Asks(ask, ..) = d.answer(&mut a) else { panic!() };
    trouble(&d, true);
    d.asks(&mut w, ConfirmCancel { ask });
    assert_eq!((d.heard(&mut w), d.heard(&mut a)), (vec![Done], vec![finished(Refused(ErrorCode::Declined))]));
    trouble(&d, false);
    d.later(limits::WRITE_AGAIN);
    d.restart(Ends::Killed);
    d.comes_back(&mut a);
    assert_eq!(outcome(&mut d, &mut a, id), "refused");
}

// ---- 14
#[test]
fn r14_what_is_begun_beside_a_request_is_nobodys() {
    let mut d = Desk::new();
    let mut w = d.window();
    d.runs(&mut w, "set saved yes; begin work");
    assert_eq!((d.answer(&mut w), started(&d, "work")), (Done, true));
}

// ---- what it costs
/// `cargo test --release -- --ignored --nocapture what_a_turn_costs`
#[test]
#[ignore = "a measurement"]
#[allow(clippy::disallowed_methods, clippy::disallowed_macros, reason = "a measurement")]
fn what_a_turn_costs() {
    let mut d = Desk::new();
    had_answers(&mut d, (0..10_000).map(|n| (1 + n / 200, 1 + n % 200)));
    let mut others: Vec<_> = (1..=2).map(|n| d.agent(n, Level::Free)).collect();
    let mut a = d.agent(9, Level::Free);
    others.iter_mut().for_each(|it| (0..50).for_each(|_| _ = d.runs(it, "wait")));
    let bytes = |a: &mut Someone, d: &mut Desk, script: &str| {
        // (the ids go up, and nothing is sent yet)
        let id = d.runs(a, script);
        d.hears(a);
        (id.seq.get(), script.to_string())
    };
    d.there.0.borrow_mut().measures = true;
    let (mut seq, _) = bytes(&mut a, &mut d, "set a 0");
    for (what, script) in [("answers at once", "set a 1"), ("looks, and its answer comes", "look x; set a 1")] {
        let mut best = u128::MAX;
        for _ in 0..200 {
            let rounds = 100u64;
            let all: Vec<_> = (0..rounds)
                .map(|n| {
                    let id = RequestId { epoch: a.epoch, client: a.run, seq: (seq + 1 + n).into() };
                    write(&ClientMessage::Command(Request { id, command: probe::a_script(script) }))
                })
                .collect();
            seq += rounds;
            let begun = std::time::Instant::now();
            for bytes in all {
                d.core.turn(Event::Said { link: a.link, bytes }).unwrap();
                if script.starts_with("look") {
                    let slot = *d.there.0.borrow().jobs.keys().next().unwrap();
                    d.there.0.borrow_mut().jobs.clear();
                    d.core.turn(Event::Done { slot, made: Ok(Box::new(String::new())) }).unwrap();
                }
                std::hint::black_box(d.core.next_deadline());
            }
            best = best.min(begun.elapsed().as_nanos() / u128::from(rounds));
            d.there.0.borrow_mut().trail.clear();
            let serial = d.core.clients.0[&a.run].again(Count::default()).0.get() + d.core.clients.0[&a.run].again(Count::default()).1.count() as u64;
            d.core.turn(Event::Said { link: a.link, bytes: write(&ClientMessage::Received(deckhand_protocol::message::Received { serial: Count::new(serial).unwrap() })) }).unwrap();
            d.there.0.borrow_mut().links.clear();
        }
        println!("{what}: {best} ns");
    }
}
