//! The engine's own promises, from frame to frame. What a real domain does with it is proved beside that domain.

use std::time::Duration;

use deckhand_protocol::{
    command::desk::{ConfirmAccept, ConfirmCancel, RequestCancel, RequestOutcome, RequestOutcomeReply},
    policy::Level,
};

use crate::probe;

use super::{
    testing::{Heard::*, *},
    *,
};

fn row(desk: &Desk, key: &str) -> Option<String> {
    desk.core.model.probe.row(key).map(String::from)
}
fn unread(client: &Someone) -> u64 {
    client.views.views().notifications.as_ref().unwrap().unread.get()
}
fn accept(desk: &mut Desk, client: &mut Someone, asks: Heard) {
    let Asks(ask, _, Some(token)) = asks else { panic!("{asks:?} isn't a question for them") };
    desk.asks(client, ConfirmAccept { ask, token });
}
fn outcome(desk: &mut Desk, client: &mut Someone, of: RequestId) -> &'static str {
    desk.asks(client, RequestOutcome { request: of });
    let said = desk.hears(client).pop().unwrap();
    let CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) = said else { panic!("{said:?}") };
    match answer.read::<RequestOutcome>().unwrap() {
        RequestOutcomeReply::Running(_) => "running",
        RequestOutcomeReply::Done(_) => "done",
        RequestOutcomeReply::Refused(_) => "refused",
        RequestOutcomeReply::NotRun(_) => "not run",
        RequestOutcomeReply::Unknown(_) => "unknown",
    }
}
fn full() -> Refusal {
    Refusal::new(ErrorCode::DiskFull, "The disk is full.")
}

// ---- one turn
#[test]
fn a_command_is_stored_shown_and_answered_in_this_order() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.there.0.borrow_mut().trail.clear();
    desk.runs(&mut window, "set a 1; bell Done; open https://a.example");
    assert_eq!(desk.there.0.borrow().trail, ["commit PowerCut", "view.delta 1", "call 1", "result 1"]);
    assert!(matches!(desk.hears(&mut window)[..], [CoreMessage::Call(_), CoreMessage::Result(_)]) && unread(&window) == 1);
}

#[test]
fn only_what_acts_waits_for_the_drive() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    for (script, lasts) in
        [("set a 1", "Crash"), ("set a 2; look x", "Crash"), ("set a 3; copy x", "Crash"), ("save /w/a.md x", "Crash"), ("act x", "PowerCut"), ("open https://a.example", "PowerCut")]
    {
        desk.there.0.borrow_mut().trail.clear();
        desk.runs(&mut window, script);
        assert_eq!(desk.there.0.borrow().trail[0], format!("commit {lasts}"), "{script}");
    }
}

#[test]
fn a_refused_command_has_changed_nothing() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.runs(&mut window, "set a 1; bell One");
    desk.hears(&mut window);
    let before = desk.there.0.borrow().store.iter().filter(|((table, _), _)| table != "requests").map(|it| format!("{it:?}")).collect::<Vec<_>>();
    desk.runs(&mut window, "set a 2; unset a; live b 1; bell Two; begin x; refuse no");
    assert_eq!(desk.answer(&mut window), Refused(ErrorCode::NotNow));
    let after = desk.there.0.borrow().store.iter().filter(|((table, _), _)| table != "requests").map(|it| format!("{it:?}")).collect::<Vec<_>>();
    assert_eq!((row(&desk, "a").as_deref(), unread(&window), before), (Some("1"), 1, after));
    assert!(desk.there.0.borrow().jobs.is_empty(), "nothing has left either");
}

#[test]
fn what_cant_be_stored_didnt_happen_and_the_core_goes_on() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.there.0.borrow_mut().trouble = Some(full());
    desk.runs(&mut window, "set a 1; bell One; act x");
    assert_eq!((desk.answer(&mut window), row(&desk, "a"), unread(&window)), (Refused(ErrorCode::DiskFull), None, 0));
    assert!(desk.there.0.borrow().jobs.is_empty() && desk.core.model.engine.not_saved().is_some());
    desk.there.0.borrow_mut().trouble = None;
    desk.runs(&mut window, "set a 1");
    assert_eq!((desk.answer(&mut window), row(&desk, "a").as_deref()), (Done, Some("1")));
    assert!(desk.core.model.engine.not_saved().is_none());
}

#[test]
fn a_step_that_cant_be_stored_is_told_so() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.runs(&mut window, "look x; set a 1 or live why 1");
    assert_eq!(desk.answer(&mut window), Pending);
    desk.there.0.borrow_mut().trouble = Some(full());
    desk.works("x");
    assert_eq!((desk.answer(&mut window), row(&desk, "a")), (finished(Refused(ErrorCode::DiskFull)), None), "its answer can't be stored either");

    // Nobody waits for this one, so it says what to do then.
    desk.there.0.borrow_mut().trouble = None;
    desk.does(|cx| probe::begin(cx, "y", "set a 1 or live why full").unwrap());
    desk.there.0.borrow_mut().trouble = Some(full());
    desk.works("y");
    assert_eq!((row(&desk, "a"), desk.core.model.probe.live("why")), (None, Some("full")));
}

/// It is over, and the store will know once it can be written again.
#[test]
fn an_answer_that_couldnt_be_stored_is_stored_later() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let id = desk.runs(&mut window, "act x; set a 1");
    desk.there.0.borrow_mut().trouble = Some(full());
    desk.works("x");
    assert_eq!(desk.hears(&mut window).into_iter().map(Heard::of).collect::<Vec<_>>(), [Pending, finished(Refused(ErrorCode::DiskFull))]);
    desk.there.0.borrow_mut().trouble = None;
    desk.runs(&mut window, "set b 1");
    desk.hears(&mut window);
    desk.restart(Ends::PowerCut);
    desk.comes_back(&mut window);
    assert_eq!(outcome(&mut desk, &mut window, id), "unknown", "the power went before that was on the drive");
}

#[test]
fn a_mistake_costs_one_command_or_one_run_of_the_core() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    desk.runs(&mut window, "panic");
    assert_eq!(desk.answer(&mut window), Refused(ErrorCode::Internal));
    let id = RequestId { epoch: window.epoch, client: window.run, seq: 9.into() };
    let bytes = write(&ClientMessage::Command(Request { id, command: a_script("set a 1; panic") }));
    let broken = desk.core.turn(Event::Said { link: window.link, bytes });
    std::panic::set_hook(hook);
    assert!(broken.is_err() && desk.hears(&mut window).is_empty(), "nobody is told anything that isn't so");
    desk.restart(Ends::Killed);
    desk.comes_back(&mut window);
    assert_eq!((row(&desk, "a"), outcome(&mut desk, &mut window, id)), (None, "not run"));
}

// ---- questions
#[test]
fn the_user_is_asked_before_something_is_lost() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let mut agent = desk.agent(1, Level::Free);
    desk.runs(&mut window, "set lost npm; set title site");
    desk.hears(&mut window);
    let id = desk.runs(&mut agent, "set a 1");
    let Asks(ask, words, None) = desk.answer(&mut agent) else { panic!("an agent gets no token") };
    assert_eq!((words.as_str(), row(&desk, "a")), ("Do it? site would be lost.", None));
    assert_eq!(outcome(&mut desk, &mut agent, id), "running");

    // What it is called moves on while they read, and it is the same thing.
    desk.does(|cx| cx.model.probe.set("title", "site *"));
    desk.hears(&mut window);
    let shown = &window.views.views().confirmations.as_ref().unwrap().0[&ask];
    let deckhand_protocol::view::Asked::Confirm(asked) = &shown.asked else { panic!("{shown:?}") };
    let token = asked.token.clone().expect("the user may answer");
    desk.asks(&mut agent, ConfirmAccept { ask, token: token.clone() });
    assert_eq!(desk.answer(&mut agent), Refused(ErrorCode::UserOnly), "not even with the token");
    desk.asks(&mut window, ConfirmAccept { ask, token: token.clone() });
    assert_eq!((desk.answer(&mut window), desk.answer(&mut agent)), (Done, finished(Done)));
    assert_eq!((row(&desk, "a").as_deref(), outcome(&mut desk, &mut agent, id)), (Some("1"), "done"));
    assert!(window.views.views().confirmations.as_ref().unwrap().0.is_empty());
    desk.asks(&mut window, ConfirmAccept { ask, token });
    assert_eq!(desk.answer(&mut window), Refused(ErrorCode::AlreadyAnswered));
}

#[test]
fn a_yes_is_to_what_was_shown() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.runs(&mut window, "set lost npm");
    desk.hears(&mut window);
    desk.runs(&mut window, "set a 1");
    let asks = desk.answer(&mut window);
    desk.does(|cx| cx.model.probe.set("lost", "make"));
    accept(&mut desk, &mut window, asks);
    // it is asked again, about what it is now
    assert_eq!((desk.answer(&mut window), row(&desk, "a")), (Done, None));
    let again = desk.core.model.engine.asks.iter().map(|(ask, it)| (*ask, it.what.clone())).collect::<Vec<_>>();
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].1.as_deref(), Some("\"make\""));

    // After a wait there is nobody to ask, so what isn't as it was agreed to is refused.
    desk.asks(&mut window, ConfirmCancel { ask: again[0].0 });
    assert_eq!(desk.hears(&mut window).into_iter().map(Heard::of).collect::<Vec<_>>(), [Done, finished(Refused(ErrorCode::Declined))]);
    desk.runs(&mut window, "look x; set a 1");
    let asks = desk.answer(&mut window);
    accept(&mut desk, &mut window, asks);
    desk.hears(&mut window);
    desk.does(|cx| cx.model.probe.set("lost", "cargo"));
    desk.works("x");
    assert_eq!((desk.answer(&mut window), row(&desk, "a")), (finished(Refused(ErrorCode::Stale)), None));
}

#[test]
fn who_may_what_is_asked_again_after_every_wait() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let mut agent = desk.agent(1, Level::Balanced);
    for gone in ["far", "gone"] {
        desk.runs(&mut agent, "look x; set a 1");
        assert_eq!(desk.answer(&mut agent), Pending);
        desk.runs(&mut window, &format!("set {gone} 1"));
        desk.works("x");
        let Finished(how) = desk.answer(&mut agent) else { panic!() };
        assert_eq!((*how, row(&desk, "a")), (Refused(if gone == "far" { ErrorCode::OutOfReach } else { ErrorCode::NotFound }), None));
        desk.does(|cx| cx.model.probe.unset(gone));
    }
}

#[test]
fn whoever_asked_can_take_it_back() {
    let mut desk = Desk::new();
    let (mut agent, mut other) = (desk.agent(1, Level::Free), desk.agent(2, Level::Free));
    desk.does(|cx| cx.model.probe.set("lost", "npm"));
    let id = desk.runs(&mut agent, "set a 1");
    let Asks(ask, ..) = desk.answer(&mut agent) else { panic!() };
    desk.asks(&mut other, ConfirmCancel { ask });
    assert_eq!(desk.answer(&mut other), Refused(ErrorCode::UserOnly));
    desk.asks(&mut other, RequestCancel { request: id });
    assert_eq!(desk.answer(&mut other), Refused(ErrorCode::NotFound), "it isn't told that there is one");
    assert_eq!(outcome(&mut desk, &mut other, id), "unknown");
    desk.asks(&mut agent, RequestCancel { request: id });
    assert_eq!(desk.hears(&mut agent).into_iter().map(Heard::of).collect::<Vec<_>>(), [Done, finished(Refused(ErrorCode::Cancelled))]);
    desk.does(|cx| cx.model.probe.unset("lost"));

    // What has begun is told to stop, and says how far it was.
    let id = desk.runs(&mut agent, "act x; set a 1");
    desk.asks(&mut agent, RequestCancel { request: id });
    assert_eq!(desk.hears(&mut agent).into_iter().map(Heard::of).collect::<Vec<_>>(), [Pending, Done]);
    desk.works("x");
    assert_eq!((desk.answer(&mut agent), row(&desk, "a")), (finished(Refused(ErrorCode::Interrupted)), None));
}

// ---- waiting
fn all(desk: &mut Desk, client: &mut Someone) -> Vec<Heard> {
    desk.hears(client).into_iter().map(Heard::of).collect()
}

#[test]
fn a_call_is_answered_by_the_one_who_was_asked_and_once() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let mut agent = desk.agent(1, Level::Free);
    desk.runs(&mut agent, "copy x; set a 1");
    let Called(call) = desk.answer(&mut window) else { panic!() };
    desk.answers(&agent, call, done());
    assert_eq!((desk.answer(&mut agent), row(&desk, "a")), (Pending, None), "somebody else can't answer it");
    desk.answers(&window, call, done());
    assert_eq!((desk.answer(&mut agent), row(&desk, "a").as_deref()), (finished(Done), Some("1")));
    desk.does(|cx| cx.model.probe.unset("a"));
    desk.answers(&window, call, done());
    assert_eq!((desk.hears(&mut agent), row(&desk, "a")), (vec![], None), "again");
}

#[test]
fn whoever_doesnt_answer_is_given_up() {
    let mut desk = Desk::new();
    let mut agent = desk.agent(1, Level::Free);
    desk.runs(&mut agent, "copy x");
    assert_eq!(desk.answer(&mut agent), Refused(ErrorCode::NoWindow));
    let mut window = desk.window();
    // What only looked didn't happen. What acts may have, and nobody says that it didn't.
    for (script, late) in [("copy x", ErrorCode::Timeout), ("open https://a.example", ErrorCode::Interrupted), ("wait w", ErrorCode::Timeout), ("look x", ErrorCode::Timeout)] {
        desk.runs(&mut agent, script);
        assert_eq!(desk.answer(&mut agent), Pending, "{script}");
        desk.later(Duration::from_secs(9));
        assert_eq!(desk.hears(&mut agent), [], "{script}");
        desk.later(Duration::from_secs(21));
        if script.starts_with("look") {
            assert_eq!(desk.hears(&mut agent).len(), 0 + 1, "a job that doesn't end is given up, too");
        } else {
            assert_eq!(desk.answer(&mut agent), finished(Refused(late)), "{script}");
        }
    }
    desk.hears(&mut window);
    for (script, gone) in [("copy x", ErrorCode::Gone), ("open https://a.example", ErrorCode::Interrupted)] {
        desk.runs(&mut agent, script);
        desk.leaves(&window);
        assert_eq!(all(&mut desk, &mut agent), [Pending, finished(Refused(gone))], "{script}");
        desk.comes_back(&mut window);
    }
}

/// The place of a job that was given up is free once it has really ended, and its late result is nobody's.
#[test]
fn a_job_is_cancelled_and_its_place_is_its_own_until_it_ends() {
    let mut desk = Desk::new();
    let mut agent = desk.agent(1, Level::Free);
    let (places, queue) = crate::limits::workers(io::Pool::Files);
    for n in 0..places + queue {
        desk.runs(&mut agent, &format!("look n{n}.; set n{n} 1"));
        if n % 32 == 31 {
            agent = desk.agent(n as u64, Level::Free);
        }
    }
    desk.runs(&mut agent, "look more");
    assert_eq!(all(&mut desk, &mut agent).pop(), Some(Refused(ErrorCode::QueueFull)));
    assert_eq!(desk.there.0.borrow().jobs.len(), places);
    desk.later(Duration::from_secs(20));
    assert_eq!((desk.there.0.borrow().cancelled.len(), desk.there.0.borrow().jobs.len()), (places, places), "none begins before one has ended");
    desk.later(Duration::from_secs(5));
    assert_eq!(desk.there.0.borrow().jobs.len(), places);
    desk.works("n0.");
    assert_eq!((row(&desk, "n0"), desk.there.0.borrow().jobs.len()), (None, places), "the next one has its place");
    desk.works("n4.");
    assert_eq!(row(&desk, "n4").as_deref(), Some("1"));
}

#[test]
fn everybody_who_waited_hears_of_it() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let mut agent = desk.agent(1, Level::Free);
    desk.runs(&mut agent, "wait; set w1 1");
    desk.runs(&mut window, "wait; set w2 1");
    desk.runs(&mut window, "wait; set other 1");
    desk.runs(&mut window, "end set w");
    assert_eq!((all(&mut desk, &mut agent), all(&mut desk, &mut window)), (vec![Pending, finished(Done)], vec![Pending, Pending, Done, finished(Done)]));
    assert_eq!((row(&desk, "w1"), row(&desk, "w2"), row(&desk, "other")), (Some("1".into()), Some("1".into()), None));
}

#[test]
fn a_file_is_saved_between_two_commits() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.there.0.borrow_mut().trail.clear();
    desk.runs(&mut window, "set a 1; save /w/a.md text; set a 2");
    assert_eq!(desk.there.0.borrow().trail, ["commit Crash", "save /w/a.md", "result 1", "commit Crash", "finished 1"]);
    assert_eq!((all(&mut desk, &mut window), row(&desk, "a").as_deref()), (vec![Pending, finished(Done)], Some("2")));
    // What was done before it stays, whatever comes of the file.
    desk.runs(&mut window, "set a 3; save /w/a.md more; refuse no");
    assert_eq!((all(&mut desk, &mut window), row(&desk, "a").as_deref()), (vec![Pending, finished(Refused(ErrorCode::NotNow))], Some("3")));
    assert_eq!(desk.there.0.borrow().files["/w/a.md"], b"more");
}

#[test]
fn work_that_nobody_asked_for_is_done_once_and_a_failing_disk_doesnt_make_it_spin() {
    let mut desk = Desk::new();
    desk.does(|cx| {
        probe::begin(cx, "x", "").unwrap();
        probe::begin(cx, "x", "").unwrap();
    });
    assert_eq!(desk.there.0.borrow().jobs.len(), 1);
    desk.works("x");

    desk.does(|cx| cx.model.probe.set("due", "set a 1"));
    desk.there.0.borrow_mut().trouble = Some(full());
    desk.later(Duration::from_secs(20)); // (it would panic if it were tried all the time)
    assert_eq!((row(&desk, "a"), row(&desk, "due").as_deref()), (None, Some("set a 1")));
    desk.there.0.borrow_mut().trouble = None;
    desk.later(Duration::from_secs(5));
    assert_eq!((row(&desk, "a").as_deref(), row(&desk, "due")), (Some("1"), None));
}

// ---- the end of a request
#[test]
fn after_a_kill_every_request_has_one_true_end() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let done = desk.runs(&mut window, "set a 1");
    let refused = desk.runs(&mut window, "set a 2; look x; refuse no");
    desk.works("x");
    let ran = desk.runs(&mut window, "set a 3; look y");
    let looked = desk.runs(&mut window, "look z");
    let lost = RequestId { seq: 50.into(), ..done };
    desk.restart(Ends::Killed);
    desk.comes_back(&mut window);
    let all: Vec<_> = [done, refused, ran, looked, lost].map(|id| outcome(&mut desk, &mut window, id)).into();
    assert_eq!(all, ["done", "refused", "unknown", "not run", "not run"]);
    assert_eq!(row(&desk, "a").as_deref(), Some("3"));
}

/// The commits since the last one that was on the drive are gone, and the store says so of nobody's request.
#[test]
fn after_a_power_cut_nobody_is_told_that_nothing_ran() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let done = desk.runs(&mut window, "set a 1");
    let ran = desk.runs(&mut window, "act x");
    let gone = desk.runs(&mut window, "set a 2");
    desk.restart(Ends::PowerCut);
    desk.comes_back(&mut window);
    assert_eq!([done, ran, gone].map(|id| outcome(&mut desk, &mut window, id)), ["done", "unknown", "unknown"]);
    let new = RequestId { epoch: window.epoch, seq: 70.into(), ..done };
    assert_eq!((outcome(&mut desk, &mut window, new), window.epoch == done.epoch), ("not run", false));
}

#[test]
fn a_request_that_comes_twice_is_done_once() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let first = desk.runs(&mut window, "set a 1; bell x");
    let again = |desk: &mut Desk, window: &Someone, script: &str| desk.says(window, &ClientMessage::Command(Request { id: first, command: a_script(script) }));
    again(&mut desk, &window, "set a 1; bell x");
    assert_eq!((all(&mut desk, &mut window), unread(&window)), (vec![Done, Done], 1));
    // also when the core has ended meanwhile, or was told that the answer arrived
    desk.restart(Ends::Killed);
    desk.comes_back(&mut window);
    again(&mut desk, &window, "set a 1; bell x");
    assert_eq!((all(&mut desk, &mut window), unread(&window)), (vec![Done], 1));
    desk.has(&window);
    again(&mut desk, &window, "set a 1; bell x");
    assert_eq!((all(&mut desk, &mut window), unread(&window)), (vec![Refused(ErrorCode::Interrupted)], 1));
    assert_eq!(outcome(&mut desk, &mut window, first), "unknown");

    // and nobody uses another client's id
    let mut other = desk.agent(1, Level::Free);
    desk.says(&other, &ClientMessage::Command(Request { id: RequestId { seq: 40.into(), ..first }, command: a_script("set b 1") }));
    assert_eq!((desk.hears(&mut other), row(&desk, "b")), (vec![], None));
}

#[test]
fn an_answer_that_a_lost_link_took_with_it_comes_again() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.runs(&mut window, "look x");
    assert_eq!(all(&mut desk, &mut window), [Pending]);
    desk.leaves(&window);
    desk.works("x");
    desk.comes_back(&mut window);
    assert_eq!(all(&mut desk, &mut window), [finished(Done)]);
    // It has said that it has it, so it doesn't come a third time.
    desk.comes_back(&mut window);
    assert_eq!(all(&mut desk, &mut window), []);
    desk.runs(&mut window, "set a 1");
    assert_eq!(desk.answer(&mut window), Done, "the numbers go on where they were");
}

#[test]
fn a_command_whose_sender_went_is_done_once_and_nobody_else_hears_of_it() {
    let mut desk = Desk::new();
    let (mut agent, mut other) = (desk.agent(1, Level::Free), desk.agent(2, Level::Free));
    let id = desk.runs(&mut agent, "look x; set a 1; bell x");
    desk.leaves(&agent);
    desk.works("x");
    assert_eq!((row(&desk, "a").as_deref(), desk.hears(&mut other)), (Some("1"), vec![]));
    // After an hour nobody expects it back.
    desk.runs(&mut other, "wait");
    desk.later(Duration::from_secs(3601));
    assert_eq!(desk.core.clients.0.len(), 1);
    desk.comes_back(&mut agent);
    assert_eq!(outcome(&mut desk, &mut agent, id), "unknown");
}
