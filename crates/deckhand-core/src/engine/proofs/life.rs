//! The life of a request: from one place to the next, and whatever comes just then.

use deckhand_protocol::command::desk::Done as Did;

use super::*;
use crate::limits;
use crate::probe::Probe;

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
pub(super) fn backlog(d: &mut Desk) {
    sleepers(d);
    wake(d, 0);
}
fn started(d: &Desk, job: &str) -> bool {
    d.there.0.borrow().trail.iter().any(|it| *it == format!("start Acts(\"{job}\")") || *it == format!("start Looks(\"{job}\")"))
}
fn fill(d: &mut Desk) {
    d.does(|cx| (0..limits::workers(io::Pool::Programs).0).for_each(|n| probe::begin(cx, &format!("busy{n}"), "").unwrap()));
}
/// And not even room to wait.
fn fill_queue(d: &mut Desk) {
    d.does(|cx| _ = (0..).take_while(|n| probe::begin(cx, &format!("queued{n}"), "").is_ok()).count());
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

// ---- between the yes and its start
#[test]
fn between_the_yes_and_its_start_it_runs() {
    let mut d = Desk::new();
    let mut w = d.window();
    d.does(|cx| cx.model[Probe].set("lost", "npm"));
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
fn it_can_be_cancelled_there() {
    let mut d = Desk::new();
    let mut w = d.window();
    d.does(|cx| cx.model[Probe].set("lost", "npm"));
    let id = d.runs(&mut w, "act x");
    let q = d.answer(&mut w);
    backlog(&mut d);
    accept(&mut d, &mut w, q);
    d.asks(&mut w, RequestCancel { request: id });
    d.turn(Event::Deadline);
    assert_eq!((d.heard(&mut w), started(&d, "x")), (vec![Done, Done, finished(Refused(ErrorCode::Cancelled))], false));
}

// ---- a cancel
#[test]
fn a_part_doesnt_start_after_a_cancel() {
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
fn what_only_looked_changes_nothing_after_a_cancel() {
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
fn what_came_before_the_cancel_counts_only_if_something_was_done() {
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
fn what_acted_is_told_as_it_was() {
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
fn a_call_that_acts_goes_to_its_end() {
    let mut d = Desk::new();
    let (mut w, mut a) = (d.window(), d.agent(1, Level::Free));
    let id = d.runs(&mut a, "open https://a.example; set a 1");
    let Called(call) = d.answer(&mut w) else { panic!() };
    d.asks(&mut a, RequestCancel { request: id });
    assert_eq!(d.heard(&mut a), [Pending, Done]);
    d.answers(&w, call, done());
    assert_eq!((d.heard(&mut a), outcome(&mut d, &mut a, id)), (vec![finished(Done)], "done"));
}
/// But not for as long as the call may take: here the user's three minutes.
#[test]
fn a_cancel_ends_a_call_that_acts_in_a_moment() {
    let mut d = Desk::new();
    let (mut w, mut a) = (d.window(), d.agent(1, Level::Free));
    let id = d.runs(&mut a, "upload; set a 1");
    let Called(call) = d.answer(&mut w) else { panic!() };
    d.asks(&mut a, RequestCancel { request: id });
    d.later(limits::CANCEL_WAIT - Duration::from_millis(1));
    assert_eq!(d.heard(&mut a), [Pending, Done]);
    d.later(Duration::from_millis(1));
    assert_eq!((d.heard(&mut a), outcome(&mut d, &mut a, id)), (vec![finished(Refused(ErrorCode::Interrupted))], "unknown"));
    d.answers(&w, call, done());
    assert_eq!((d.heard(&mut a), row(&d, "a")), (vec![], None));
}
/// Whoever has a full disk can still stop what they began.
#[test]
fn a_cancel_counts_on_a_full_disk() {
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
fn a_question_about_a_part_that_is_cancelled_begins_nothing() {
    let mut d = Desk::new();
    let mut w = d.window();
    d.does(|cx| cx.model[Probe].set("lost", "npm"));
    let id = d.runs(&mut w, "of whole; do (set a 1); set c 1 or act y");
    assert_eq!((d.heard(&mut w), d.core.model.engine.asks.len()), (vec![Pending], 1));
    d.asks(&mut w, RequestCancel { request: id });
    assert_eq!((d.heard(&mut w), started(&d, "y"), row(&d, "a")), (vec![Done, finished(Refused(ErrorCode::Cancelled))], false, None));
}

// ---- from a store that the drive has
#[test]
fn a_job_that_waited_leaves_only_from_a_store_that_the_drive_has() {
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
fn it_waits_for_the_drive_once_and_only_if_there_is_something() {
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

/// A save may be done twice, and needs no drive. But the store has to know first what else has happened.
#[test]
fn a_save_that_waited_leaves_once_nothing_is_owed() {
    for is_full in [true, false] {
        let mut d = Desk::new();
        let mut w = d.window();
        d.does(|cx| (0..limits::workers(io::Pool::Files).0).for_each(|n| probe::begin_to_save(cx, &format!("/w/busy{n}"), "x").unwrap()));
        d.runs(&mut w, "act q; refuse no");
        d.runs(&mut w, "save /w/a.md text");
        d.heard(&mut w);
        trouble(&d, true);
        d.works("Acts");
        assert_eq!((d.heard(&mut w), d.core.model.owes()), (vec![finished(Refused(ErrorCode::NotNow))], true));
        trouble(&d, is_full);
        d.works("busy0");
        let starts = d.there.0.borrow().jobs.values().any(|job| format!("{job:?}").contains("a.md"));
        assert_eq!((starts, d.core.model.owes()), (!is_full, is_full));
        assert_eq!(d.heard(&mut w), Vec::from_iter(is_full.then(|| finished(Refused(ErrorCode::DiskFull)))));
    }
}

// ---- too late
#[test]
fn a_job_that_waited_too_long_doesnt_start_whoever_comes_first() {
    let mut d = Desk::new();
    let mut w = d.window();
    fill(&mut d);
    d.runs(&mut w, "act ninth");
    d.there.0.borrow_mut().now += limits::QUEUE_WAIT.as_millis() as u64 + 1;
    d.works("busy0");
    assert_eq!((started(&d, "ninth"), d.heard(&mut w)), (false, vec![Pending, finished(Refused(ErrorCode::Timeout))]));
}
#[test]
fn the_owed_end_of_a_forgotten_client_is_kept_by_nobody() {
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

// ---- what is left of an earlier run
#[test]
fn after_a_restart_no_more_answers_are_kept_than_before() {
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
fn a_thousand_clients_that_go_together_cost_one_commit() {
    let mut d = Desk::new();
    let clients = limits::UNITS_PER_TURN_MAX as u64 + 1;
    had_answers(&mut d, (1..=clients).map(|client| (client, 1)));
    d.is_needed();
    assert_eq!(d.core.clients.0.len(), clients as usize);
    d.there.0.borrow_mut().trail.clear();
    d.there.0.borrow_mut().now += limits::CLIENT_WAIT.as_millis() as u64;
    d.turn(Event::Deadline);
    let commits = |d: &Desk| d.there.0.borrow().trail.iter().filter(|it| it.starts_with("commit")).count();
    assert_eq!(commits(&d), 1);
    // The rest is due at once.
    assert_eq!(d.core.clients.0.len(), 1);
    d.later(Duration::from_millis(1));
    assert_eq!((commits(&d), d.core.clients.0.len(), d.core.model.engine.requests.len()), (2, 0, 0));
}

// ---- a no
/// Killed after the first commit of the no, whatever it was about.
#[test]
fn the_no_is_stored_with_the_end_of_the_question() {
    for script in ["set a 1", "of whole; do (set a 1)", "of whole; set b 1; do (set a 1)"] {
        let mut d = Desk::new();
        let (mut w, mut a) = (d.window(), d.agent(1, Level::Free));
        d.does(|cx| cx.model[Probe].set("lost", "npm"));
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
fn a_no_counts_on_a_full_disk() {
    let mut d = Desk::new();
    let (mut w, mut a) = (d.window(), d.agent(1, Level::Free));
    d.does(|cx| cx.model[Probe].set("lost", "npm"));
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

// ---- a part
/// The user decided about what was there when the whole came.
#[test]
fn a_part_came_when_its_whole_did() {
    let mut d = Desk::new();
    let mut w = d.window();
    let before = format!("{:?}", d.core.unit);
    d.runs(&mut w, "after whole; look x; do (after part)");
    d.does(|cx| cx.model[Probe].set("newer", "1"));
    d.works("x");
    assert_eq!((d.heard(&mut w), row(&d, "whole"), row(&d, "part")), (vec![Pending, finished(Done)], Some(before.clone()), Some(before.clone())));
    d.runs(&mut w, "after next");
    assert_ne!(row(&d, "next"), Some(before));
}

// ---- what stands in the way of the rest
/// Whoever hears `disk_full` or `not_found` sends it again.
#[test]
fn nothing_that_was_done_is_called_undone() {
    let (gone, disk, unknown) = (ErrorCode::NotFound, ErrorCode::DiskFull, ErrorCode::Interrupted);
    for (script, if_gone, if_full) in [
        ("act x; set a 1", unknown, unknown),
        ("do (act x); set a 1", unknown, unknown),
        ("open x; set a 1", unknown, unknown),
        // (what it does then can't be stored either)
        ("act x; set a 1 or set a 2", unknown, unknown),
        ("look x; set a 1", gone, disk),
        ("do (look x); set a 1", gone, disk),
        ("copy x; set a 1", gone, disk),
        ("look x; set a 1 or set a 2", gone, disk),
    ] {
        for (is_full, end) in [(false, if_gone), (true, if_full)] {
            let mut d = Desk::new();
            let (mut w, mut a) = (d.window(), d.agent(1, Level::Free));
            let id = d.runs(&mut a, script);
            if is_full {
                trouble(&d, true)
            } else {
                d.does(|cx| cx.model[Probe].set("gone", "1"))
            }
            match d.heard(&mut w).pop() {
                Some(Called(call)) => d.answers(&w, call, done()),
                _ => d.works("x"),
            }
            assert_eq!((d.heard(&mut a), row(&d, "a")), (vec![Pending, finished(Refused(end))], None), "{script} {is_full}");
            if end == unknown {
                let record = &d.core.model.engine.requests.get(&id).unwrap().end;
                let requests::End::Over(Final::Refused(it)) = record else { panic!("{record:?}") };
                let why = if is_full { "The disk is full." } else { "There is no such thing any more." };
                assert_eq!(it.refusal.message(), format!("Something of it was done, and the rest wasn't: {why}"));
            }
        }
    }
}
/// The same, whichever of its steps did it, and whatever the engine has against the next one.
#[test]
fn what_an_earlier_step_did_isnt_called_undone_either() {
    type Then = fn(&mut Desk, &mut Someone);
    let gone: Then = |d, _| d.does(|cx| cx.model[Probe].set("gone", "1"));
    let is_full: Then = |d, _| trouble(d, true);
    let nobody: Then = |_, _| ();
    let window_leaves: Then = |d, w| d.leaves(w);
    let (no_place, asked): (Then, Then) = (|d, _| fill(d), |d, _| d.does(|cx| cx.model[Probe].set("lost.y", "npm")));
    let no_room: Then = |d, _| fill_queue(d);
    let side_ends: Then = |d, _| {
        d.works("side");
        fill_queue(d);
    };
    for (first, does, meanwhile, then, end) in [
        ("act x", true, is_full, "look y; set a 1", ErrorCode::DiskFull),
        ("act x", true, gone, "look y; set a 1", ErrorCode::NotFound),
        ("act x", true, no_place, "act y; set a 1", ErrorCode::Timeout),
        ("act x", true, window_leaves, "copy y; set a 1", ErrorCode::NoWindow),
        ("act x", true, nobody, "wait y; set a 1", ErrorCode::Timeout),
        ("act x", true, nobody, "panic", ErrorCode::Internal),
        ("set b 1; look x", true, gone, "look y; set a 1", ErrorCode::NotFound),
        ("do (act x)", true, gone, "look y; set a 1", ErrorCode::NotFound),
        ("act x", true, asked, "do (of y; act y); set a 1", ErrorCode::NotFound),
        // (nobody waits for what began beside it, whether that is over by now or still in the queue)
        ("begin side; look x", true, side_ends, "act y; set a 1", ErrorCode::QueueFull),
        ("begin side; look x", true, no_room, "act y; set a 1", ErrorCode::QueueFull),
        ("do (begin side; look x)", true, no_room, "act y; set a 1", ErrorCode::QueueFull),
        ("begin side; look x", true, nobody, "wait y; set a 1", ErrorCode::Timeout),
        ("do (set b 1); look x", true, gone, "do (look y; set a 1)", ErrorCode::NotFound),
        ("look x", false, is_full, "look y; set a 1", ErrorCode::DiskFull),
        ("look x", false, gone, "do (look y; set a 1)", ErrorCode::NotFound),
        ("look x", false, no_place, "act y; set a 1", ErrorCode::Timeout),
        ("look x", false, no_room, "act y; set a 1", ErrorCode::QueueFull),
        ("look x", false, window_leaves, "copy y; set a 1", ErrorCode::NoWindow),
        ("look x", false, nobody, "panic", ErrorCode::Internal),
        // (that the user is asked is nothing of it)
        ("look x", false, asked, "do (of y; act y); set a 1", ErrorCode::NotFound),
    ] {
        let mut d = Desk::new();
        let (mut w, mut a) = (d.window(), d.agent(1, Level::Free));
        let id = d.runs(&mut a, &format!("{first}; {then}"));
        meanwhile(&mut d, &mut w);
        _ = silently(|| d.works("(\"x\")"));
        if end == ErrorCode::NotFound {
            gone(&mut d, &mut w);
        }
        if d.there.0.borrow().jobs.values().any(|job| format!("{job:?}") == "Looks(\"y\")") {
            d.works("(\"y\")");
        }
        d.later(limits::QUEUE_WAIT);
        let last = d.hears(&mut a).pop();
        let Some(CoreMessage::Finished(crate::engine::Finished { answer: Final::Refused(it), .. })) = last else { panic!("{first}; {then}: {last:?}") };
        let (code, said) = (it.refusal.code(), it.refusal.message());
        assert_eq!((code, row(&d, "a")), (if does { ErrorCode::Interrupted } else { end }, None), "{first}; {then}: {said}");
        assert_eq!(said.starts_with("Something of it was done, and the rest wasn't: "), does, "{first}; {then}: {said}");
        trouble(&d, false);
        d.later(limits::WRITE_AGAIN);
        let known: &[&str] = if does { &["unknown"] } else { &["refused", "not run"] };
        assert!(known.contains(&outcome(&mut d, &mut a, id)), "{first}; {then}");
    }
}
/// The same, if one more question to the user is one too many, or one more request that asks. (Whatever has done something is
/// among the requests that there is room for, so of those two only the first can come later.)
#[test]
fn what_was_done_before_one_question_too_many_is_said() {
    for (first, does) in [("act x", true), ("look x", false)] {
        let mut d = Desk::new();
        let mut a = d.agent(1, Level::Free);
        d.does(|cx| ["lost.y", "lost.q"].into_iter().for_each(|key| cx.model[Probe].set(key, "npm")));
        let script = format!("{first}; do (of y; act y); set a 1");
        let id = d.runs(&mut a, &script);
        (0..limits::ASKS_PER_CALLER_MAX).for_each(|n| _ = d.runs(&mut a, &format!("of q; set q {n}")));
        d.hears(&mut a);
        d.works("x");
        let Some(CoreMessage::Finished(crate::engine::Finished { answer: Final::Refused(it), .. })) = d.hears(&mut a).pop() else { panic!("{first}: it isn't refused") };
        let why = "The user has too many of your questions to answer already.";
        let said = if does { (ErrorCode::Interrupted, format!("Something of it was done, and the rest wasn't: {why}")) } else { (ErrorCode::QueueFull, why.into()) };
        assert_eq!((it.refusal.code(), it.refusal.message().to_string(), row(&d, "a")), (said.0, said.1, None), "{first}");
        if does {
            d.says(&a, &ClientMessage::Command(Request { id, command: a_script(&script) }));
            let acted = d.there.0.borrow().trail.iter().filter(|it| it.starts_with("start Acts")).count();
            assert_eq!((d.heard(&mut a), acted, outcome(&mut d, &mut a, id)), (vec![Refused(ErrorCode::Interrupted)], 1, "unknown"));
        }
    }
    let mut d = Desk::new();
    let mut a = d.agent(1, Level::Free);
    d.does(|cx| cx.model[Probe].set("lost.y", "npm"));
    (0..limits::PENDING_PER_CLIENT_MAX).for_each(|_| _ = d.runs(&mut a, "wait"));
    d.hears(&mut a);
    d.runs(&mut a, "of y; act y");
    assert_eq!(d.heard(&mut a), [Refused(ErrorCode::QueueFull)]);
}
/// The window did it, and nobody can read what it says of it.
#[test]
fn what_a_window_did_isnt_called_undone_for_its_answer() {
    for (script, end) in [("upload; set a 1", ErrorCode::Interrupted), ("page; set a 1", ErrorCode::Internal)] {
        let mut d = Desk::new();
        let (mut w, mut a) = (d.window(), d.agent(1, Level::Free));
        let id = d.runs(&mut a, script);
        let Some(Called(call)) = d.heard(&mut w).pop() else { panic!("the window isn't asked: {script}") };
        d.answers(&w, call, Final::Ok(deckhand_protocol::message::WithReply { reply: deckhand_protocol::json::Typed::of(&"?") }));
        assert_eq!((d.heard(&mut a), row(&d, "a")), (vec![Pending, finished(Refused(end))], None), "{script}");
        assert_eq!(outcome(&mut d, &mut a, id), if end == ErrorCode::Interrupted { "unknown" } else { "not run" }, "{script}");
        // Its own words stay as they are.
        d.runs(&mut a, script);
        let Some(Called(call)) = d.heard(&mut w).pop() else { panic!("the window isn't asked: {script}") };
        d.answers(&w, call, Refusal::new(ErrorCode::NotNow, "The page is busy."));
        assert_eq!(d.heard(&mut a), [Pending, finished(Refused(ErrorCode::NotNow))], "{script}");
    }
}
/// Nothing was done by a job that never began.
#[test]
fn what_got_no_place_did_nothing() {
    let mut d = Desk::new();
    let mut w = d.window();
    fill(&mut d);
    d.runs(&mut w, "act x; set b 1 or set a 1");
    trouble(&d, true);
    d.later(limits::QUEUE_WAIT);
    assert_eq!((d.heard(&mut w), started(&d, "x")), (vec![Pending, finished(Refused(ErrorCode::DiskFull))], false));
    // The next core can't tell that.
    let mut d = Desk::new();
    let mut w = d.window();
    fill(&mut d);
    let id = d.runs(&mut w, "act x");
    d.restart(Ends::Killed);
    d.comes_back(&mut w);
    assert_eq!(outcome(&mut d, &mut w, id), "unknown");
}
/// A refusal is an end: there is nothing left to do again, only that to store.
#[test]
fn a_full_disk_doesnt_change_why_something_was_refused() {
    for script in ["act x; refuse no", "set b 1; look x; refuse no", "look x; set b 1; refuse no", "set b 1; refuse no"] {
        let mut d = Desk::new();
        let mut w = d.window();
        let mut said = vec![finished(Refused(ErrorCode::NotNow))];
        let id = if script.contains('x') {
            let id = d.runs(&mut w, script);
            said.insert(0, Pending);
            trouble(&d, true);
            d.works("x");
            id
        } else {
            trouble(&d, true);
            said = vec![Refused(ErrorCode::NotNow)];
            d.runs(&mut w, script)
        };
        assert_eq!((d.heard(&mut w), outcome(&mut d, &mut w, id)), (said, "refused"), "{script}");
        trouble(&d, false);
        d.later(limits::WRITE_AGAIN);
        d.restart(Ends::Killed);
        d.comes_back(&mut w);
        assert_eq!(outcome(&mut d, &mut w, id), "refused", "{script}");
    }
}
