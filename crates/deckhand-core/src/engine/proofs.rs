//! The engine's own promises, from frame to frame. What a real domain does with it is proved beside that domain.

use std::time::Duration;

use deckhand_protocol::{
    command::{
        CommandName,
        desk::{ConfirmAccept, ConfirmCancel, NoticeKind, RequestCancel, RequestOutcome, RequestOutcomeReply},
    },
    id::AgentId,
    message::NoticePosted,
    policy::{Level, Reach},
    text::Secret,
    view::ViewName,
};

use crate::probe::{self, a_script};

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
    for (script, lasts) in [
        ("set a 1", "Crash"),
        ("set a 2; look x", "Crash"),
        ("set a 3; copy x", "Crash"),
        ("save /w/a.md x", "Crash"),
        ("save /w/b.md x; act y", "Crash"),
        ("act x", "PowerCut"),
        ("open https://a.example", "PowerCut"),
    ] {
        desk.there.0.borrow_mut().trail.clear();
        desk.runs(&mut window, script);
        assert_eq!(desk.there.0.borrow().trail[0], format!("commit {lasts}"), "{script}");
    }
}

/// Also in a step that changes nothing itself, and in work that nobody asked for. (`Desk` looks at every one that leaves.)
#[test]
fn what_acts_leaves_only_from_a_store_that_the_drive_has() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.runs(&mut window, "set a 1; look x; act y");
    desk.works("x");
    desk.works("y");
    desk.runs(&mut window, "set a 2");
    desk.does(|cx| probe::begin(cx, "z", "").unwrap());
    let trail = desk.there.0.borrow().trail.join(", ");
    assert!(trail.contains("commit PowerCut, start Acts(\"y\")") && trail.ends_with("commit PowerCut, start Acts(\"z\")"), "{trail}");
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

/// It is said, and the store has it as soon as it can be written again, whether anybody does something or not.
#[test]
fn an_answer_that_couldnt_be_stored_is_stored_later() {
    for (later, ends, end) in [(0, Ends::Killed, "unknown"), (5, Ends::Killed, "refused"), (5, Ends::PowerCut, "unknown")] {
        let mut desk = Desk::new();
        let mut window = desk.window();
        let id = desk.runs(&mut window, "act x; set a 1");
        desk.there.0.borrow_mut().trouble = Some(full());
        desk.works("x");
        assert_eq!(desk.heard(&mut window), [Pending, finished(Refused(ErrorCode::DiskFull))]);
        assert_eq!(outcome(&mut desk, &mut window, id), "refused");
        desk.there.0.borrow_mut().trouble = None;
        desk.later(Duration::from_secs(later));
        assert_eq!(desk.core.model.engine.not_saved().is_none(), later > 0);
        desk.restart(ends);
        desk.comes_back(&mut window);
        assert_eq!(outcome(&mut desk, &mut window, id), end);
    }
}

#[test]
fn a_mistake_costs_one_command_or_one_run_of_the_core() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let (broken, _) = quietly(&mut desk, &window, "panic");
    assert!(!broken);
    assert_eq!(desk.answer(&mut window), Refused(ErrorCode::Internal));
    assert_eq!(desk.there.0.borrow().notes, ["a mistake in terminal.send_text: nothing was done"]);
    let (broken, id) = quietly(&mut desk, &window, "set a 1; panic");
    assert!(broken && desk.hears(&mut window).is_empty(), "nobody is told anything that isn't so");
    desk.restart(Ends::Killed);
    desk.comes_back(&mut window);
    assert_eq!((row(&desk, "a"), outcome(&mut desk, &mut window, id)), (None, "not run"));
}

/// What breaks here is meant to, and nobody has to read of it.
fn silently<R>(what: impl FnOnce() -> R) -> std::thread::Result<R> {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(what));
    std::panic::set_hook(hook);
    done
}
/// Runs a script that a mistake is in. Whether the core has ended, and the request's id.
fn quietly(desk: &mut Desk, client: &Someone, script: &str) -> (bool, RequestId) {
    let id = RequestId { epoch: client.epoch, client: client.run, seq: (900 + script.len() as u64).into() };
    let bytes = write(&ClientMessage::Command(Request { id, command: a_script(script) }));
    let ran = silently(|| desk.core.turn(Event::Said { link: client.link, bytes })).unwrap();
    (ran.is_err(), id)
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

/// From the browser as well, and also when it was about a part. Whoever sends it again hears the same, and the user isn't
/// asked twice.
#[test]
fn a_no_is_recorded() {
    let mut desk = Desk::new();
    let mut agent = desk.agent(1, Level::Free);
    for (script, here) in [("set a 1", true), ("of whole; do (set a 1)", false)] {
        let mut user = if here { desk.window() } else { desk.browser() };
        desk.does(|cx| cx.model.probe.set("lost", "npm"));
        let id = desk.runs(&mut agent, script);
        let ask = *desk.core.model.engine.asks.iter().next().unwrap().0;
        desk.asks(&mut user, ConfirmCancel { ask });
        desk.asks(&mut user, ConfirmCancel { ask });
        assert_eq!(desk.heard(&mut user), [Done, Refused(ErrorCode::AlreadyAnswered)]);
        desk.restart(Ends::Killed);
        desk.does(|cx| cx.model.probe.unset("lost"));
        desk.comes_back(&mut agent);
        assert_eq!(outcome(&mut desk, &mut agent, id), "refused", "{script}");
        desk.says(&agent, &ClientMessage::Command(Request { id, command: a_script(script) }));
        assert_eq!((desk.answer(&mut agent), row(&desk, "a")), (Refused(ErrorCode::Declined), None));
    }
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
    let again = desk.core.model.engine.asks.iter().map(|(ask, it)| (*ask, it.seen.lost.clone())).collect::<Vec<_>>();
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].1, ["\"make\""]);

    // After a wait there is nobody to ask, so what isn't as it was agreed to is refused.
    desk.asks(&mut window, ConfirmCancel { ask: again[0].0 });
    assert_eq!(desk.heard(&mut window), [Done, finished(Refused(ErrorCode::Declined))]);
    desk.runs(&mut window, "look x; set a 1");
    let asks = desk.answer(&mut window);
    accept(&mut desk, &mut window, asks);
    desk.hears(&mut window);
    desk.does(|cx| cx.model.probe.set("lost", "cargo"));
    desk.works("x");
    assert_eq!((desk.answer(&mut window), row(&desk, "a")), (finished(Refused(ErrorCode::Stale)), None));
}

/// The thing itself, and not only what would be lost with it.
#[test]
fn a_yes_is_to_the_very_thing() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.does(|cx| cx.model.probe.set("lost", "npm"));
    desk.runs(&mut window, "set a 1");
    let asks = desk.answer(&mut window);
    desk.does(|cx| cx.model.probe.set("far", "1"));
    accept(&mut desk, &mut window, asks);
    assert_eq!((desk.answer(&mut window), row(&desk, "a"), desk.core.model.engine.asks.len()), (Done, None, 1), "it is asked again");
}

#[test]
fn who_asks_the_same_again_is_asked_about_once() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let (mut agent, mut other) = (desk.agent(1, Level::Free), desk.agent(2, Level::Free));
    desk.does(|cx| cx.model.probe.set("lost", "npm"));
    let shown = |window: &Someone| window.views.views().confirmations.as_ref().unwrap().0.values().cloned().collect::<Vec<_>>();
    let first = desk.runs(&mut agent, "bell x");
    let Asks(ask, ..) = desk.answer(&mut agent) else { panic!() };
    desk.hears(&mut window);
    let before = shown(&window);
    let second = desk.runs(&mut agent, "bell x");
    let said = desk.heard(&mut agent);
    assert!(matches!(&said[..], [Asks(same, ..), Finished(how)] | [Finished(how), Asks(same, ..)] if *same == ask && **how == Refused(ErrorCode::Cancelled)), "{said:?}");
    desk.hears(&mut window);
    assert_eq!(shown(&window), before, "id, place and token are the same");
    // Something else, and somebody else, is another question.
    desk.runs(&mut agent, "bell y");
    desk.runs(&mut other, "bell x");
    desk.hears(&mut window);
    assert_eq!((desk.core.model.engine.asks.len(), shown(&window).len()), (3, 3));
    let deckhand_protocol::view::Asked::Confirm(asked) = &before[0].asked else { panic!() };
    desk.asks(&mut window, ConfirmAccept { ask, token: asked.token.clone().unwrap() });
    desk.hears(&mut window);
    assert_eq!((unread(&window), [first, second].map(|id| outcome(&mut desk, &mut agent, id))), (1, ["refused", "done"]));
}

#[test]
fn a_question_goes_with_its_thing_and_with_the_rights_of_whoever_asked() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let mut agent = desk.agent(1, Level::Free);
    desk.does(|cx| ["lost", "lost.b", "lost.c"].iter().for_each(|it| cx.model.probe.set(it, "npm")));
    desk.runs(&mut window, "set a 1");
    desk.runs(&mut window, "of b; set a 1");
    desk.runs(&mut agent, "of c; set a 1");
    desk.runs(&mut agent, "of d; do (of c; set a 2)");
    [&window, &agent].into_iter().for_each(|client| desk.has(client));
    let left = |desk: &mut Desk, window: &mut Someone| {
        desk.hears(window);
        (desk.core.model.engine.asks.len(), window.views.views().confirmations.as_ref().unwrap().0.len())
    };
    assert_eq!(left(&mut desk, &mut window), (4, 4));
    desk.hears(&mut agent);
    desk.does(|cx| ["gone.b", "gone.d"].iter().for_each(|it| cx.model.probe.set(it, "1")));
    assert_eq!(left(&mut desk, &mut window), (2, 2), "one is gone, and one is a part of what is");
    assert_eq!(desk.answer(&mut agent), finished(Refused(ErrorCode::NotFound)));
    desk.does(|cx| tokens::revoke(cx, |caller| matches!(caller, Caller::Agent { .. })));
    assert_eq!((left(&mut desk, &mut window), row(&desk, "a")), ((1, 1), None));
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
    assert_eq!(desk.heard(&mut agent), [Done, finished(Refused(ErrorCode::Cancelled))]);
    desk.does(|cx| cx.model.probe.unset("lost"));

    // What has begun is told to stop, and says how far it was.
    let id = desk.runs(&mut agent, "act x; set a 1");
    desk.asks(&mut agent, RequestCancel { request: id });
    assert_eq!(desk.heard(&mut agent), [Pending, Done]);
    desk.works("x");
    assert_eq!((desk.answer(&mut agent), row(&desk, "a")), (finished(Refused(ErrorCode::Interrupted)), None));
}

// ---- waiting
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
        assert_eq!(desk.answer(&mut agent), finished(Refused(late)), "{script}");
    }
    desk.hears(&mut window);
    for (script, gone) in [("copy x", ErrorCode::NoWindow), ("open https://a.example", ErrorCode::Interrupted)] {
        desk.runs(&mut agent, script);
        desk.leaves(&window);
        assert_eq!(desk.heard(&mut agent), [Pending, finished(Refused(gone))], "{script}");
        desk.comes_back(&mut window);
    }
}

/// What a command asks for, or what somebody has to agree to, takes longer than an answer that is there.
#[test]
fn a_call_has_as_long_as_what_it_does_takes() {
    let mut desk = Desk::new();
    let (mut window, mut agent) = (desk.window(), desk.agent(1, Level::Free));
    for (script, seconds) in [("copy x", 10), ("page 30000", 40), ("page", 70), ("page 0", 70), ("page 1000", 11), ("page 4000000", 610), ("upload", 190)] {
        desk.runs(&mut agent, script);
        assert_eq!(desk.answer(&mut agent), Pending);
        desk.later(Duration::from_secs(seconds - 1));
        assert_eq!(desk.hears(&mut agent), [], "{script}");
        desk.later(Duration::from_secs(1));
        assert!(matches!(desk.answer(&mut agent), Finished(_)), "{script}");
    }
    desk.hears(&mut window);
}

/// A worker that hangs costs its own place, and nobody waits for that place for ever: `QUEUE_WAIT`.
#[test]
fn whoever_gets_no_place_is_told_so() {
    let mut desk = Desk::new();
    let mut agent = desk.agent(1, Level::Free);
    let (places, _) = crate::limits::workers(io::Pool::Programs);
    desk.does(|cx| (0..places).for_each(|n| probe::begin(cx, &format!("hangs{n}"), "").unwrap()));
    let id = desk.runs(&mut agent, "act x; set a 1");
    desk.later(crate::limits::QUEUE_WAIT - Duration::from_secs(1));
    assert_eq!(desk.heard(&mut agent), [Pending]);
    desk.later(Duration::from_secs(1));
    assert_eq!((desk.answer(&mut agent), outcome(&mut desk, &mut agent, id)), (finished(Refused(ErrorCode::Timeout)), "refused"));
    assert_eq!(desk.there.0.borrow().jobs.len(), places);
}

/// One turn does `UNITS_PER_TURN_MAX` units. Whoever begins itself again and again costs the others that, and no more.
#[test]
fn what_never_ends_lets_the_others_go_on() {
    let mut desk = Desk::new();
    let mut agent = desk.agent(1, Level::Free);
    desk.does(|cx| (0..2).for_each(|_| probe::does(cx, "round")));
    desk.does(|cx| probe::does(cx, "round"));
    assert_eq!(desk.core.next_deadline(), Some(desk.core.io.now().mono), "it goes on at once");
    let waits = desk.core.waits.with::<probe::Rest<String>>().next().unwrap().0;
    desk.runs(&mut agent, "set a 1; look x; set b 1");
    desk.works("x");
    desk.turn(Event::Deadline);
    assert_eq!((desk.heard(&mut agent), row(&desk, "b").as_deref()), (vec![Pending, finished(Done)], Some("1")));
    let units = desk.core.waits.with::<probe::Rest<String>>().next().unwrap().0 - waits;
    assert!((1..=3 * crate::limits::UNITS_PER_TURN_MAX as u64 + 9).contains(&units), "{units} in three turns");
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
    assert_eq!(desk.heard(&mut agent).pop(), Some(Refused(ErrorCode::QueueFull)));
    assert_eq!(desk.there.0.borrow().jobs.len(), places);
    desk.later(Duration::from_secs(20));
    assert_eq!((desk.there.0.borrow().cancelled.len(), desk.there.0.borrow().jobs.len()), (places, places), "none begins before one has ended");
    desk.later(Duration::from_secs(5));
    assert_eq!(desk.there.0.borrow().jobs.len(), places);
    for late in 0..places {
        let next = late + places;
        desk.works(&format!("n{late}."));
        assert_eq!((row(&desk, &format!("n{late}")), desk.there.0.borrow().jobs.len()), (None, places), "the next one has its place");
        desk.works(&format!("n{next}."));
        assert_eq!(row(&desk, &format!("n{next}")).as_deref(), Some("1"));
    }
}

/// So much can have changed while it waited for its place. For a part, what it is a part of is looked at, too.
#[test]
fn a_job_that_waited_for_its_place_is_looked_at_again() {
    let places = crate::limits::workers(io::Pool::Programs).0;
    for (script, change, end) in [
        ("act q", "gone", Some(ErrorCode::NotFound)),
        ("act q", "far", Some(ErrorCode::OutOfReach)),
        ("act q", "lost", Some(ErrorCode::Stale)),
        ("of a; do (of b; act q)", "gone.a", Some(ErrorCode::NotFound)),
        ("of a; do (of b; act q)", "gone.b", Some(ErrorCode::NotFound)),
        ("act q", "other", None),
    ] {
        let mut desk = Desk::new();
        let mut agent = desk.agent(1, Level::Balanced);
        desk.does(|cx| (0..places).for_each(|n| probe::begin(cx, &format!("n{n}."), "").unwrap()));
        desk.does(|cx| probe::begin(cx, "unwanted", "").unwrap());
        desk.runs(&mut agent, script);
        desk.does(|cx| ["unwanted", change].iter().for_each(|it| cx.model.probe.set(it, "1")));
        assert_eq!(desk.heard(&mut agent), [Pending]);
        desk.works("n0.");
        let started = desk.there.0.borrow().trail.iter().any(|it| it == "start Acts(\"q\")");
        assert_eq!((started, desk.heard(&mut agent)), (end.is_none(), end.map(|code| finished(Refused(code))).into_iter().collect()), "{script}, {change}");
        assert!(!desk.there.0.borrow().trail.iter().any(|it| it.contains("unwanted")));
        assert_eq!(desk.there.0.borrow().jobs.len(), places - usize::from(!started));
    }
}

#[test]
fn a_part_goes_on_only_with_its_whole() {
    let mut desk = Desk::new();
    let mut agent = desk.agent(1, Level::Free);
    desk.runs(&mut agent, "of a; do (of b; look x; act y)");
    desk.does(|cx| cx.model.probe.set("gone.a", "1"));
    desk.works("x");
    assert_eq!((desk.heard(&mut agent), desk.there.0.borrow().jobs.len()), (vec![Pending, finished(Refused(ErrorCode::NotFound))], 0));
}

#[test]
fn an_answer_beside_a_wait_is_a_mistake() {
    let mut desk = Desk::new();
    let window = desk.window();
    assert!(quietly(&mut desk, &window, "forgets").0);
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
    assert_eq!((desk.heard(&mut agent), desk.heard(&mut window)), (vec![Pending, finished(Done)], vec![Pending, Pending, Done, finished(Done)]));
    assert_eq!((row(&desk, "w1"), row(&desk, "w2"), row(&desk, "other")), (Some("1".into()), Some("1".into()), None));
}

/// The store knows before it starts, and doesn't wait for the drive: the file does that itself.
#[test]
fn a_file_is_saved_between_two_commits() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.there.0.borrow_mut().trail.clear();
    desk.runs(&mut window, "save /w/a.md text; set a 2");
    desk.works("Save");
    assert_eq!(desk.there.0.borrow().trail, ["commit Crash", "start Save(Place(…/a.md))", "result 1", "commit Crash", "finished 1"]);
    assert_eq!((desk.heard(&mut window), row(&desk, "a").as_deref()), (vec![Pending, finished(Done)], Some("2")));
    // What was done before it stays, whatever comes of the file.
    desk.runs(&mut window, "set a 3; save /w/b.md more; refuse no");
    desk.works("Save");
    assert_eq!((desk.heard(&mut window), row(&desk, "a").as_deref()), (vec![Pending, finished(Refused(ErrorCode::NotNow))], Some("3")));
    assert_eq!(desk.there.0.borrow().files["/w/b.md"], b"more");
}

/// On a network folder that doesn't answer, for example. It costs that request, and nobody can say what became of the file.
#[test]
fn a_file_that_hangs_costs_nobody_else_anything() {
    let mut desk = Desk::new();
    let (mut window, mut agent) = (desk.window(), desk.agent(1, Level::Free));
    let id = desk.runs(&mut window, "save /w/a.md text");
    desk.runs(&mut agent, "set a 1");
    assert_eq!((desk.heard(&mut window), desk.answer(&mut agent)), (vec![Pending], Done));
    desk.later(Duration::from_secs(36));
    assert_eq!((desk.answer(&mut window), outcome(&mut desk, &mut window, id)), (finished(Refused(ErrorCode::Interrupted)), "unknown"));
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

/// The same is one, by its value and not by what the log calls it. So it needs no room of its own.
#[test]
fn the_same_work_needs_no_other_place() {
    let mut desk = Desk::new();
    let count = |desk: &Desk, pool| desk.core.waits.queued(pool).count();
    let (places, queue) = crate::limits::workers(io::Pool::Files);
    desk.does(|cx| (0..places).for_each(|n| probe::begin_to_save(cx, &format!("/w/{n}"), "x").unwrap()));
    desk.does(|cx| ["a", "b", "a"].iter().for_each(|text| probe::begin_to_save(cx, "/w/same", text).unwrap()));
    desk.does(|cx| probe::begin_to_save(cx, "/w/same", "b").unwrap());
    assert_eq!(count(&desk, io::Pool::Files), 2);
    desk.does(|cx| (2..queue).for_each(|n| probe::begin_to_save(cx, &format!("/v/{n}"), "x").unwrap()));
    let mut full = [None, None];
    desk.does(|cx| full = [("/w/same", "a"), ("/w/same", "c")].map(|(to, text)| probe::begin_to_save(cx, to, text).err().map(|refusal| refusal.code())));
    assert_eq!((full, count(&desk, io::Pool::Files)), ([None, Some(ErrorCode::QueueFull)], queue));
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

/// Whoever does its parts, and however far one was: the request has done what they did.
#[test]
fn a_request_has_one_record_with_its_parts() {
    for script in ["do (act x)", "do (set b 1; look x)", "do (save /w/a.md text; look x)", "do (look y; act x)"] {
        let mut desk = Desk::new();
        let mut window = desk.window();
        let id = desk.runs(&mut window, script);
        if script.contains('y') {
            desk.works("y");
        }
        desk.restart(Ends::Killed);
        desk.comes_back(&mut window);
        assert_eq!(outcome(&mut desk, &mut window, id), "unknown", "{script}");
        desk.says(&window, &ClientMessage::Command(Request { id, command: a_script(script) }));
        assert_eq!(desk.answer(&mut window), Refused(ErrorCode::Interrupted), "{script}: it isn't done again");
    }
    // Its parts don't end it, and a stored command can't name itself.
    let mut desk = Desk::new();
    let mut window = desk.window();
    let id = desk.runs(&mut window, "do (set b 1); look x");
    assert_eq!((outcome(&mut desk, &mut window, id), row(&desk, "b").as_deref()), ("running", Some("1")));
    desk.works("x");
    assert_eq!(outcome(&mut desk, &mut window, id), "done");
    desk.runs(&mut window, "do (do again)");
    assert_eq!(desk.heard(&mut window).pop(), Some(finished(Refused(ErrorCode::WrongKind))));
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
    assert_eq!((desk.heard(&mut window), unread(&window)), (vec![Done, Done], 1));
    // One that waits has had its first answer: it comes again with the next link, and not because somebody asks twice.
    let waits = desk.runs(&mut window, "look x");
    desk.says(&window, &ClientMessage::Command(Request { id: waits, command: a_script("look x") }));
    desk.works("x");
    assert_eq!(desk.heard(&mut window), [Pending, finished(Done)]);
    // also when the core has ended meanwhile, or was told that the answer arrived
    desk.restart(Ends::Killed);
    desk.comes_back(&mut window);
    again(&mut desk, &window, "set a 1; bell x");
    assert_eq!((desk.heard(&mut window), unread(&window)), (vec![Done], 1));
    desk.has(&window);
    again(&mut desk, &window, "set a 1; bell x");
    assert_eq!((desk.heard(&mut window), unread(&window)), (vec![Refused(ErrorCode::Interrupted)], 1));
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
    assert_eq!(desk.heard(&mut window), [Pending]);
    desk.leaves(&window);
    desk.works("x");
    desk.comes_back(&mut window);
    assert_eq!(desk.heard(&mut window), [finished(Done)]);
    // It has said that it has it, so it doesn't come a third time.
    desk.comes_back(&mut window);
    assert_eq!(desk.heard(&mut window), []);
    desk.runs(&mut window, "set a 1");
    assert_eq!(desk.answer(&mut window), Done, "the numbers go on where they were");
}

/// What an answer speaks of is on the screen before the answer. What happened while a client was away, or has no views on its
/// new link yet, is only in the next ones it gets.
#[test]
fn an_answer_waits_for_the_view_that_the_next_link_brings() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.runs(&mut window, "look x; bell new");
    assert_eq!(desk.heard(&mut window), [Pending]);
    let before = window.views.clone();
    desk.leaves(&window);
    desk.works("x");
    desk.comes_back(&mut window);
    let [CoreMessage::Finished(super::Finished { needs, .. })] = desk.hears(&mut window)[..] else { panic!() };
    assert_eq!((before.covers(needs), window.views.covers(needs), unread(&window)), (false, true, 1));
    let (before, watches) = (window.views.clone(), std::mem::take(&mut window.watches));
    desk.comes_back(&mut window);
    desk.runs(&mut window, "bell another");
    let [CoreMessage::Result(ResultMessage { needs, .. })] = desk.hears(&mut window)[..] else { panic!() };
    desk.watch(&mut window, &watches);
    assert_eq!((before.covers(needs), window.views.covers(needs), unread(&window)), (false, true, 2));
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

/// Nobody is there for the answer any more. A tool that gives a command line up after a minute leaves no page behind that is
/// waited for.
#[test]
fn what_a_program_only_waits_for_ends_with_it() {
    // (all places for programs are taken, so `act` is still in the queue)
    for (script, by_them, end) in [
        ("copy x; set a 1", true, "not run"),
        ("wait w; set a 1", true, "not run"),
        ("of b; do (wait w; set a 1)", true, "not run"),
        ("open https://a.example; set a 1", true, "unknown"),
        ("look x; set a 1", true, "done"),
        ("act x; set a 1", true, "done"),
        ("copy x; set a 1", false, "running"),
        ("wait w; set a 1", false, "running"),
    ] {
        let mut desk = Desk::new();
        let (_window, mut agent) = (desk.window(), desk.agent(1, Level::Free));
        let places = crate::limits::workers(io::Pool::Programs).0;
        desk.does(|cx| (0..places).for_each(|n| probe::begin(cx, &format!("n{n}."), "").unwrap()));
        let id = desk.runs(&mut agent, script);
        if by_them {
            desk.hangs_up(&agent)
        } else {
            desk.leaves(&agent)
        }
        if end == "done" {
            desk.works("n0.");
            desk.works("\"x\"");
        }
        assert_eq!(desk.core.waits.of_requests().count(), usize::from(end == "running"), "{script}");
        // (its next command line asks)
        let mut next = desk.agent(1, Level::Free);
        assert_eq!((outcome(&mut desk, &mut next, id), row(&desk, "a").is_some()), (end, end == "done"), "{script}");
    }
    // The window and a browser come back, and so does an agent's integration.
    let mut desk = Desk::new();
    for user in [desk.window(), desk.browser()] {
        let mut user = user;
        desk.runs(&mut user, "wait w");
        desk.hangs_up(&user);
    }
    assert_eq!(desk.core.waits.of_requests().count(), 2);
}

/// The user is seldom back at the desk by the time that a command line is given up. What they are asked is the command itself.
#[test]
fn a_question_stays_when_the_program_that_asked_has_ended() {
    let mut desk = Desk::new();
    let (mut window, mut agent) = (desk.window(), desk.agent(1, Level::Free));
    desk.does(|cx| cx.model.probe.set("lost", "npm"));
    let id = desk.runs(&mut agent, "set a 1; bell Done");
    desk.hangs_up(&agent);
    let (ask, _, token) = desk.question(&mut window).unwrap();
    for end in [Done, Refused(ErrorCode::AlreadyAnswered)] {
        desk.asks(&mut window, ConfirmAccept { ask, token: token.clone() });
        assert_eq!(desk.answer(&mut window), end);
    }
    let mut next = desk.agent(1, Level::Free);
    assert_eq!((outcome(&mut desk, &mut next, id), row(&desk, "a").as_deref(), unread(&window)), ("done", Some("1"), 1));
}

/// It hung up, and its work and its question stay. Once its token is taken back, neither does anything any more.
#[test]
fn what_a_program_left_behind_goes_with_its_token() {
    let places = crate::limits::workers(io::Pool::Programs).0;
    for (caller, revoked) in [(Caller::Script {}, false), (Caller::Script {}, true), (an_agent(), false), (an_agent(), true)] {
        let mut desk = Desk::new();
        let mut window = desk.window();
        let mut program = if caller == (Caller::Script {}) {
            desk.program(Token { caller: caller.clone(), gets: tokens::Gets::Nothing, tab: None, session: None, good: tokens::Good::Anywhere })
        } else {
            desk.agent(1, Level::Free)
        };
        desk.does(|cx| (0..places).for_each(|n| probe::begin(cx, &format!("n{n}."), "").unwrap()));
        desk.does(|cx| cx.model.probe.set("lost.r", "npm"));
        desk.runs(&mut program, "act q");
        desk.runs(&mut program, "of r; act r");
        desk.hangs_up(&program);
        let (ask, _, token) = desk.question(&mut window).unwrap();
        if revoked {
            desk.does(|cx| tokens::revoke(cx, |of| *of == caller));
        }
        desk.asks(&mut window, ConfirmAccept { ask, token });
        assert_eq!(desk.answer(&mut window), if revoked { Refused(ErrorCode::AlreadyAnswered) } else { Done });
        ["n0.", "n1."].iter().for_each(|job| desk.works(job));
        let starts = |job: &str| desk.there.0.borrow().trail.contains(&format!("start Acts(\"{job}\")"));
        assert_eq!([starts("q"), starts("r")], [!revoked; 2], "{caller:?}, taken back: {revoked}");
    }
}
fn an_agent() -> Caller {
    Caller::Agent { agent: "agt_1".parse().unwrap(), role: deckhand_protocol::caller::AgentRole::TabAgent }
}

/// What nobody waits for is no part of the request beside which it began, and can start when that is over.
#[test]
fn work_that_began_beside_a_request_is_nobodys() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let id = desk.runs(&mut window, "set a 1; begin work");
    assert_eq!((desk.answer(&mut window), outcome(&mut desk, &mut window, id)), (Done, "done"));
    desk.works("work");
    // Also of whoever isn't known any more.
    let mut agent = desk.agent(1, Level::Free);
    desk.runs(&mut agent, "look x; set b 1 or set b 2; begin more");
    desk.leaves(&agent);
    desk.later(crate::limits::CLIENT_WAIT);
    desk.works("Looks");
    assert_eq!((row(&desk, "b").as_deref(), desk.there.0.borrow().jobs.len()), (Some("2"), 1));
}

/// That is nearly every command of the CLI: it has its answer, and ends.
#[test]
fn a_client_with_nothing_to_come_back_for_is_forgotten_at_once() {
    for (script, reads, stays) in [("set a 1", true, false), ("set a 1", false, true), ("wait", true, true), ("of lost; set a 1", true, true)] {
        let mut desk = Desk::new();
        let mut agent = desk.agent(1, Level::Free);
        desk.does(|cx| cx.model.probe.set("lost.lost", "x"));
        let id = desk.runs(&mut agent, script);
        if reads {
            desk.hears(&mut agent);
            desk.has(&agent);
        }
        desk.leaves(&agent);
        assert_eq!(desk.core.clients.0.len(), usize::from(stays), "{script}");
        desk.comes_back(&mut agent);
        assert_ne!(outcome(&mut desk, &mut agent, id), "not run", "{script}");
    }
    // Whoever has views comes back to them.
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.runs(&mut window, "set a 1");
    desk.hears(&mut window);
    desk.has(&window);
    desk.leaves(&window);
    assert_eq!(desk.core.clients.0.len(), 1);
}

/// `CLIENTS_AWAY_MAX`: the one that has been away the longest goes as if its hour were over.
#[test]
fn of_too_many_that_are_away_the_first_goes() {
    let mut desk = Desk::new();
    let mut clients: Vec<_> = (1..4).map(|n| desk.agent(n, Level::Free)).collect();
    clients.iter_mut().for_each(|client| _ = desk.runs(client, "set a 1"));
    let away = || Client::from_before(Caller::Script {}, StoreEpoch(1), Moment(u64::MAX));
    // (its clock has begun long after the others')
    desk.there.0.borrow_mut().now = 1_000;
    (3..=crate::limits::CLIENTS_AWAY_MAX as u64).for_each(|n| _ = desk.core.clients.0.insert(n, away()));
    clients.iter().for_each(|client| desk.leaves(client));
    let there = clients.iter().map(|client| desk.core.clients.0.contains_key(&client.run)).collect::<Vec<_>>();
    assert_eq!((there, desk.core.clients.0.len()), (vec![false, true, true], crate::limits::CLIENTS_AWAY_MAX));
    assert_eq!(desk.core.model.engine.requests.len(), 2, "with what was kept for it");
}

/// Whatever the disk says, a client whose hour is over is gone, and so is what it asked. The store follows.
#[test]
fn a_full_disk_keeps_nobody() {
    let mut desk = Desk::new();
    let (mut window, mut agent) = (desk.window(), desk.agent(1, Level::Free));
    desk.does(|cx| cx.model.probe.set("lost.x", "npm"));
    desk.runs(&mut agent, "set b 1");
    desk.runs(&mut agent, "of x; set a 1");
    desk.hears(&mut window);
    let shown = window.views.views().confirmations.as_ref().unwrap().0.iter().map(|(ask, row)| (*ask, row.clone())).next().unwrap();
    let deckhand_protocol::view::Asked::Confirm(asked) = shown.1.asked else { panic!() };
    desk.leaves(&agent);
    desk.there.0.borrow_mut().trouble = Some(full());
    desk.later(crate::limits::CLIENT_WAIT);
    let kept = |desk: &Desk| desk.there.0.borrow().store.keys().filter(|(table, _)| table == "requests").count();
    assert_eq!((desk.core.model.engine.requests.len(), kept(&desk)), (0, 1));
    desk.there.0.borrow_mut().trouble = None;
    desk.later(crate::limits::WRITE_AGAIN);
    assert_eq!(kept(&desk), 0, "nobody had to do anything for it");
    desk.asks(&mut window, ConfirmAccept { ask: shown.0, token: asked.token.unwrap() });
    assert_eq!((desk.answer(&mut window), row(&desk, "a")), (Refused(ErrorCode::AlreadyAnswered), None));

    // The same for answers that arrived.
    desk.runs(&mut window, "set c 1");
    desk.hears(&mut window);
    desk.there.0.borrow_mut().trouble = Some(full());
    desk.has(&window);
    desk.there.0.borrow_mut().trouble = None;
    desk.later(crate::limits::WRITE_AGAIN);
    assert_eq!(kept(&desk), 0);
}

/// Nobody asks what became of them any more: they end, and take no room for ever.
#[test]
fn nothing_is_kept_of_a_client_that_doesnt_come_back() {
    let mut desk = Desk::new();
    let mut agent = desk.agent(1, Level::Free);
    desk.does(|cx| cx.model.probe.set("lost", "x"));
    desk.runs(&mut agent, "set a 1");
    desk.does(|cx| cx.model.probe.unset("lost"));
    desk.runs(&mut agent, "act x; set b 1");
    desk.leaves(&agent);
    desk.later(crate::limits::CLIENT_WAIT);
    assert_eq!((desk.core.model.engine.asks.len(), row(&desk, "a")), (0, None));
    // (it ran for longer than an hour after all)
    desk.does(|cx| cx.model.engine.requests.change_each(|_, _| {}));
    assert!(desk.core.model.engine.requests.is_empty() && desk.core.waits.of_requests().next().is_none());

    let mut agent = desk.agent(1, Level::Free);
    desk.runs(&mut agent, "set a 1");
    desk.restart(Ends::Killed);
    assert_eq!(desk.core.model.engine.requests.len(), 1);
    desk.later(crate::limits::CLIENT_WAIT);
    assert!(desk.core.model.engine.requests.is_empty() && desk.core.clients.0.is_empty());
}

/// It is one client, and asks for its user and for its agents.
#[test]
fn a_machine_comes_back_after_a_restart_whatever_its_agents_asked() {
    let mut desk = Desk::new();
    let there = MachineId([7; 8]);
    let agent = Caller::Agent { agent: deckhand_protocol::id::AgentId::on(there, 1), role: deckhand_protocol::caller::AgentRole::TabAgent };
    let id = RequestId { epoch: desk.core.model.engine.epoch(), client: 0x1001, seq: 1.into() };
    let record = Record { by: agent, command: CommandName::TerminalSendText, end: requests::End::Over(done()) };
    desk.there.0.borrow_mut().store.insert(("requests".into(), serde_json::to_string(&id).unwrap()), serde_json::to_string(&record).unwrap());
    for (caller, theirs) in [(Caller::UserHere {}, false), (Caller::UserElsewhere { machine: MachineId([8; 8]) }, false), (Caller::UserElsewhere { machine: there }, true)] {
        desk.restart(Ends::Killed);
        let mut machine = desk.browser();
        desk.does(|cx| cx.model.engine.links.change(&machine.link).unwrap().caller = Some(caller.clone()));
        machine.run = id.client;
        desk.asks(&mut machine, RequestOutcome { request: id });
        assert_eq!(desk.hears(&mut machine).len(), usize::from(theirs), "{caller:?}");
        if theirs {
            // It speaks for its agent, and isn't it: the answer to the agent's own request isn't for its user.
            desk.says(&machine, &ClientMessage::Command(Request { id, command: a_script("set a 1") }));
            assert_eq!((desk.answer(&mut machine), row(&desk, "a")), (Refused(ErrorCode::RequestReused), None));
        }
    }
}

/// Nobody gets somebody else's answers by saying to be them.
#[test]
fn a_client_is_taken_up_again_only_by_itself() {
    let mut desk = Desk::new();
    let (mut agent, mut other) = (desk.agent(1, Level::Free), desk.agent(2, Level::Free));
    let id = desk.runs(&mut agent, "look x; set a 1");
    desk.leaves(&agent);
    let run = std::mem::replace(&mut other.run, agent.run);
    desk.comes_back(&mut other);
    assert_eq!(other.welcome.answers_from, None);
    desk.works("x");
    assert_eq!(desk.hears(&mut other), []);
    desk.says(&other, &ClientMessage::Command(Request { id: RequestId { seq: 9.into(), ..id }, command: a_script("set b 1") }));
    assert_eq!((desk.hears(&mut other), row(&desk, "b")), (vec![], None));
    other.run = run;
    desk.comes_back(&mut agent);
    assert_eq!(desk.heard(&mut agent), [Pending, finished(Done)]);
}

// ---- a command that was stored
#[test]
fn a_stored_command_is_done_by_the_rights_of_whoever_has_it_done() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let mut agent = desk.agent(1, Level::Free);
    let id = desk.runs(&mut window, "set a 1; do (look x; set b 1); set c 1");
    assert_eq!((desk.heard(&mut window), row(&desk, "a").as_deref(), row(&desk, "c")), (vec![Pending], Some("1"), None));
    assert_eq!(outcome(&mut desk, &mut window, id), "running");
    desk.works("x");
    assert_eq!((desk.heard(&mut window), row(&desk, "b").as_deref(), row(&desk, "c").as_deref()), (vec![finished(Done)], Some("1"), Some("1")));

    // What would be lost is asked about before it, and a no ends the whole.
    for (yes, end) in [(true, Done), (false, Refused(ErrorCode::Declined))] {
        let id = desk.runs(&mut window, "of whole; set lost npm; do (unset lost; set d 1); set e 1");
        assert_eq!((desk.answer(&mut window), row(&desk, "d")), (Pending, None));
        let (ask, question) = desk.core.model.engine.asks.iter().next().map(|(ask, it)| (*ask, it.clone())).unwrap();
        let token = question.told(&See { model: &desk.core.model, who: &window.welcome.caller }).1.unwrap();
        if yes {
            desk.asks(&mut window, ConfirmAccept { ask, token })
        } else {
            desk.asks(&mut window, ConfirmCancel { ask })
        };
        assert_eq!(desk.heard(&mut window), [Done, finished(end)]);
        assert_eq!((row(&desk, "d").is_some(), row(&desk, "e").is_some(), outcome(&mut desk, &mut window, id)), (yes, yes, if yes { "done" } else { "refused" }));
        desk.does(|cx| ["d", "e", "lost"].iter().for_each(|it| cx.model.probe.unset(it)));
    }
    for (script, cancelled) in [("do (act y; set f 1); set g 1", false), ("do (act y; set f 1); set g 1", true)] {
        let id = desk.runs(&mut agent, script);
        if cancelled {
            desk.asks(&mut agent, RequestCancel { request: id });
        }
        desk.works("y");
        let end = if cancelled { finished(Refused(ErrorCode::Interrupted)) } else { finished(Done) };
        assert_eq!(desk.heard(&mut agent).pop(), Some(end));
        assert_eq!((row(&desk, "f").is_some(), row(&desk, "g").is_some()), (!cancelled, !cancelled));
        desk.does(|cx| ["f", "g"].iter().for_each(|it| cx.model.probe.unset(it)));
    }
}

// ---- who is there
#[test]
fn only_who_proves_it_gets_in() {
    use deckhand_protocol::hello::{AppHello, Client as Kind, IntegrationHello, PluginHello, ProgramHello, WindowHello};
    let mut desk = Desk::new();
    let token = |caller, gets| Token { caller, gets, tab: None, session: None, good: tokens::Good::Anywhere };
    let agent = Caller::Agent { agent: "agt_1".parse().unwrap(), role: deckhand_protocol::caller::AgentRole::TabAgent };
    let plugin = Caller::Plugin { plugin: "notes".parse().unwrap() };
    let package = Sha256([5; 32]);
    let app = Caller::App { tab: "tab_1".parse().unwrap() };
    let mut secrets = vec![];
    desk.does(|cx| {
        secrets = vec![
            tokens::give(cx, token(agent.clone(), tokens::Gets::Nothing)),
            tokens::give(cx, token(plugin.clone(), tokens::Gets::Plugin { package, may: vec![] })),
            tokens::give(cx, token(app.clone(), tokens::Gets::Nothing)),
            tokens::give(cx, token(Caller::Script {}, tokens::Gets::Nothing)),
        ];
    });
    let [of_agent, of_plugin, of_app, of_script] = &secrets[..] else { panic!() };
    let integration = || deckhand_protocol::agent::Integration { harness: "pi".parse().unwrap(), version: Line::new("1").unwrap(), tools: vec![], abilities: vec![] };
    let window = |token: &str| Kind::Window(WindowHello { token: Secret::new(token) });
    let program = |token: &Secret| Kind::Program(ProgramHello { token: token.clone() });
    let here = |ours| Peer::Program { line: vec![testing::program(9)], ours };
    let ((browser, a_key), (machine, a_name)) = (a_browser(), a_machine());
    use ErrorCode::*;
    for (peer, kind, want) in [
        (here(true), window(WINDOW), Ok(Caller::UserHere {})),
        (here(false), window(WINDOW), Err(NotDeckhand)),
        (here(true), window("another"), Err(UnknownToken)),
        (browser.clone(), window(WINDOW), Err(NotDeckhand)),
        (here(true), a_key.clone(), Err(NotDeckhand)),
        (here(true), a_name.clone(), Err(NotDeckhand)),
        (machine.clone(), a_key.clone(), Err(NotDeckhand)),
        (browser.clone(), a_key, Err(NotAccepting)),
        (machine.clone(), a_name, Err(NotAccepting)),
        (here(false), program(of_agent), Ok(agent.clone())),
        (here(false), program(of_script), Ok(Caller::Script {})),
        (here(false), program(of_app), Err(UnknownToken)),
        (here(false), program(&Secret::new("guess")), Err(UnknownToken)),
        (browser, program(of_script), Err(UnknownToken)),
        (machine, program(of_agent), Err(UnknownToken)),
        (here(false), Kind::Integration(IntegrationHello { token: of_agent.clone(), integration: integration() }), Ok(agent)),
        (here(false), Kind::Integration(IntegrationHello { token: of_script.clone(), integration: integration() }), Err(UnknownToken)),
        (here(false), Kind::Plugin(PluginHello { token: of_plugin.clone(), package }), Ok(plugin)),
        (here(false), Kind::Plugin(PluginHello { token: of_plugin.clone(), package: Sha256([6; 32]) }), Err(UnknownToken)),
        (here(false), Kind::App(AppHello { token: of_app.clone() }), Ok(app)),
    ] {
        let said = format!("{kind:?} of {peer:?}");
        assert_eq!(desk.opens(peer, kind).map(|it| it.welcome.caller).map_err(|refusal| refusal.code()), want, "{said}");
    }
    // Nobody finds a token in the store.
    let store = format!("{:?}", desk.there.0.borrow().store);
    assert!(secrets.iter().all(|secret| !store.contains(secret.reveal())) && !store.contains(WINDOW));
}

fn opens_a_window(desk: &mut Desk, pid: u32, started: u64) -> Result<Someone, ErrorCode> {
    let kind = deckhand_protocol::hello::Client::Window(deckhand_protocol::hello::WindowHello { token: Secret::new(WINDOW) });
    desk.there.0.borrow_mut().runs.insert(io::ProcessId { pid, started });
    desk.opens(Peer::Program { line: vec![io::ProcessId { pid, started }, program(1)], ours: true }, kind).map_err(|refusal| refusal.code())
}
/// It gets what was on its way, and then its last word. The view that it had no room for it gets no more.
#[test]
fn an_older_window_that_doesnt_read_is_told_to_close_too() {
    let mut desk = Desk::new();
    let mut older = opens_a_window(&mut desk, 50, 5).unwrap();
    desk.watch(&mut older, &[ViewName::Notifications]);
    while !desk.core.shown[&older.link].waits() {
        desk.does(|cx| crate::activity::post(cx, NoticeKind::Finished, &"x".repeat(900), None));
    }
    let mut newer = opens_a_window(&mut desk, 50, 6).unwrap();
    desk.watch(&mut newer, &[ViewName::Notifications]);
    let said = desk.hears(&mut older);
    assert!(matches!(said[..], [CoreMessage::Call(Call { what: deckhand_protocol::message::CallWhat::CloseWindow(_), .. })]), "{said:?}");
    assert!(unread(&newer) > 0 && !desk.there.0.borrow().dropped.contains(&newer.link));
}

/// The newer one wins, in whichever order they come. The older is told to close, and doesn't push it out again.
#[test]
fn there_is_one_window_and_it_is_the_newer_one() {
    let mut desk = Desk::new();
    let opens = opens_a_window;
    let mut older = opens(&mut desk, 50, 5).unwrap();
    let mut newer = opens(&mut desk, 40, 6).unwrap();
    let said = desk.hears(&mut older);
    let [CoreMessage::Call(Call { what: deckhand_protocol::message::CallWhat::CloseWindow(_), .. })] = said[..] else { panic!("{said:?}") };
    let dropped = |desk: &Desk, client: &Someone| desk.there.0.borrow().dropped.contains(&client.link);
    assert_eq!((dropped(&desk, &older), opens(&mut desk, 50, 5).err()), (true, Some(ErrorCode::AlreadyExists)));
    desk.leaves(&older);

    // One that only lost its link hears nothing of this, though the core hasn't seen the old link end.
    let mut lost = newer.clone();
    desk.runs(&mut newer, "set a 1");
    desk.comes_back(&mut newer);
    assert_eq!((desk.heard(&mut newer), desk.heard(&mut lost), dropped(&desk, &lost), dropped(&desk, &newer)), (vec![Done], vec![Done], true, false));
    // (the older one is the first at the next core)
    desk.restart(Ends::Killed);
    let mut older = opens(&mut desk, 50, 5).unwrap();
    desk.comes_back(&mut newer);
    assert!(matches!(desk.heard(&mut older)[..], [Called(_)]) && !dropped(&desk, &newer));
    // Once the newer one has ended, the one that is left is the window.
    desk.there.0.borrow_mut().runs.remove(&io::ProcessId { pid: 40, started: 6 });
    assert!(opens(&mut desk, 50, 5).is_ok());
}

/// A client that is older or newer than this core, for example. It hears which command it was, and goes on.
#[test]
fn a_message_that_cant_be_read_costs_only_itself() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let id = desk.runs(&mut window, "set a 1");
    assert_eq!(desk.answer(&mut window), Done);
    let store = desk.there.0.borrow().store.clone();
    let next = RequestId { seq: (id.seq.get() + 1).into(), ..id };
    let old = format!(r#"{{"type":"command","id":"{next}","command":{{"type":"set_pi_inline","on":false}}}}"#);
    for (bytes, said) in [(old.as_str(), vec![Refused(ErrorCode::UnknownCommand)]), ("no JSON", vec![]), (r#"{"type":"term.prompts"}"#, vec![])] {
        desk.turn(Event::Said { link: window.link, bytes: bytes.into() });
        assert_eq!(desk.heard(&mut window), said, "{bytes}");
    }
    assert!(desk.there.0.borrow().store == store);
    desk.runs(&mut window, "set b 1");
    assert_eq!((desk.answer(&mut window), row(&desk, "b").as_deref()), (Done, Some("1")));
}

#[test]
fn before_its_hello_a_link_is_nobody() {
    let mut desk = Desk::new();
    let link = LinkId(1);
    desk.turn(Event::Opened { link, peer: a_browser().0 });
    let id = RequestId { epoch: StoreEpoch(1), client: 1, seq: 1.into() };
    desk.turn(Event::Said { link, bytes: write(&ClientMessage::Command(Request { id, command: a_script("set a 1") })) });
    assert!(desk.there.0.borrow().dropped.contains(&link) && row(&desk, "a").is_none());
    let silent = LinkId(2);
    desk.turn(Event::Opened { link: silent, peer: a_browser().0 });
    desk.later(crate::limits::HELLO_WAIT);
    assert!(desk.there.0.borrow().dropped.contains(&silent));
    desk.turn(Event::Closed { link: silent, by_them: false });
}

/// Also what they had sent before that isn't done any more.
#[test]
fn a_token_ends_with_its_program_and_so_does_its_link() {
    let mut desk = Desk::new();
    let caller = Caller::Script {};
    let give = |desk: &mut Desk, good| {
        let mut secret = None;
        desk.does(|cx| secret = Some(tokens::give(cx, Token { caller: caller.clone(), gets: tokens::Gets::Nothing, tab: None, session: None, good })));
        secret.unwrap()
    };
    let (of_running, of_inside) = (give(&mut desk, tokens::Good::While(vec![])), give(&mut desk, tokens::Good::Inside(vec![])));
    let opens = |desk: &mut Desk, token: &Secret, line: &[u32]| {
        let line = line.iter().map(|pid| program(*pid)).collect();
        desk.opens(Peer::Program { line, ours: false }, deckhand_protocol::hello::Client::Program(deckhand_protocol::hello::ProgramHello { token: token.clone() }))
    };
    assert!(opens(&mut desk, &of_running, &[7]).is_err(), "for nobody yet");
    desk.there.0.borrow_mut().runs.insert(program(7));
    desk.does(|cx| tokens::bind(cx, &caller, program(7)));
    assert!(opens(&mut desk, &of_running, &[30]).is_ok() && opens(&mut desk, &of_inside, &[30]).is_err() && opens(&mut desk, &of_inside, &[31, 7, 1]).is_ok());

    let mut it = opens(&mut desk, &of_running, &[7]).unwrap();
    desk.restart(Ends::Killed);
    desk.comes_back(&mut it);
    desk.does(|cx| tokens::revoke(cx, |of| *of == Caller::Script {}));
    desk.runs(&mut it, "set a 1");
    assert!(desk.there.0.borrow().dropped.contains(&it.link) && row(&desk, "a").is_none());
    assert!(opens(&mut desk, &of_running, &[7]).is_err());

    let left = give(&mut desk, tokens::Good::While(vec![program(8)]));
    desk.there.0.borrow_mut().runs.insert(program(8));
    assert!(opens(&mut desk, &left, &[8]).is_ok());
    desk.there.0.borrow_mut().runs.clear();
    assert!(opens(&mut desk, &left, &[8]).is_err(), "its program has ended");
    desk.restart(Ends::Killed);
    assert!(desk.core.model.engine.tokens.is_empty());
}

#[test]
fn a_change_of_rights_counts_at_once() {
    let mut desk = Desk::new();
    let mut agent = desk.agent(1, Level::Free);
    desk.runs(&mut agent, "look x; set a 1");
    let none = deckhand_protocol::policy::Policies::new(deckhand_protocol::policy::Policy::preset(Level::Free));
    let less = none.rights(None, deckhand_protocol::caller::AgentRole::TabAgent, deckhand_protocol::agent::Confinement::None, true).unwrap();
    desk.does(|cx| tokens::change_rights(cx, &"agt_1".parse().unwrap(), &less));
    desk.works("x");
    assert_eq!((desk.heard(&mut agent), row(&desk, "a")), (vec![Pending, finished(Refused(ErrorCode::NotPermitted))], None));
}

// ---- what may be said to whom
#[test]
fn whoever_isnt_here_is_told_no_folders() {
    let mut desk = Desk::new();
    let (mut window, mut browser) = (desk.window(), desk.browser());
    let refused = |desk: &mut Desk, to: &mut Someone| {
        desk.runs(to, "refuse /home/ada/work/a.md is locked");
        let said = desk.hears(to).pop();
        let Some(CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer: Final::Refused(it) }), .. })) = said else { panic!("{said:?}") };
        it.refusal.message().to_string()
    };
    assert_eq!((refused(&mut desk, &mut window), refused(&mut desk, &mut browser)), ("/home/ada/work/a.md is locked".into(), "a.md is locked".into()));

    // (the world looks through all that a browser is sent)
    desk.watch(&mut browser, &[ViewName::Confirmations]);
    desk.does(|cx| {
        cx.model.probe.set("lost", "x");
        cx.model.probe.set("title", "/home/ada/work/b.md");
    });
    desk.runs(&mut window, "set a 1");
    let rows = |client: &Someone| {
        let Some((_, row)) = client.views.views().confirmations.as_ref().unwrap().0.first_key_value() else { panic!() };
        let deckhand_protocol::view::Asked::Confirm(it) = &row.asked else { panic!() };
        (it.summary.as_str().to_string(), it.token.is_some())
    };
    desk.hears(&mut window);
    desk.hears(&mut browser);
    assert_eq!(rows(&window), ("Do it? /home/ada/work/b.md would be lost.".into(), true));
    assert_eq!(rows(&browser), ("Do it? b.md would be lost.".into(), true));

    // Nor when it is said again, or asked for later, nor in what others said.
    desk.does(|cx| ["lost", "title"].iter().for_each(|row| cx.model.probe.unset(row)));
    let id = desk.runs(&mut browser, "set a 1; look x; refuse /srv/work/c.md is locked");
    desk.works("x");
    desk.hears(&mut browser);
    desk.says(&browser, &ClientMessage::Command(Request { id, command: a_script("x") }));
    desk.asks(&mut browser, RequestOutcome { request: id });
    let said = desk.hears(&mut browser);
    assert!(said.len() == 2 && said.iter().all(|it| format!("{it:?}").contains("c.md is locked")), "{said:?}");
    desk.watch(&mut browser, &[ViewName::Notifications]);
    desk.says(&browser, &ClientMessage::EventsSubscribe(listens()));
    let posted = NoticePosted { kind: NoticeKind::Finished, title: Line::new("/tmp/d.md is done").unwrap(), summary: None, session: None, tab: None };
    desk.does(|cx| {
        crate::activity::post(cx, NoticeKind::Finished, "/tmp/d.md is done", None);
        cx.happened(Happened::NoticePosted(posted));
    });
    let [CoreMessage::Event(ref event)] = desk.hears(&mut browser)[..] else { panic!() };
    let Happened::NoticePosted(it) = &event.what else { panic!() };
    let bell = &browser.views.views().notifications.as_ref().unwrap().rows[0];
    assert_eq!((it.title.as_str(), bell.title.as_str()), ("d.md is done", "d.md is done"));

    // What they name is one of the folders they were shown.
    let work = Place::new("/home/ada/work").unwrap();
    desk.does(|cx| cx.show_folder(&work));
    let (here, there) = (Caller::UserHere {}, Caller::UserInBrowser { device: "dev_a1".parse().unwrap() });
    let see = |who| See { model: &desk.core.model, who };
    let file = work.inside("src/b.md").unwrap();
    let handle = see(&there).file(&file);
    assert!(handle.as_str().starts_with('@') && handle.as_str().ends_with("/src/b.md"));
    assert_eq!((see(&there).place(&handle, None), see(&here).place(&handle, None)), (Ok(file.clone()), Ok(file.clone())));
    assert_eq!(see(&here).file(&file).as_str(), "/home/ada/work/src/b.md");
    let outside = Place::new("/home/ada/private.md").unwrap();
    assert_eq!((see(&there).file(&outside).as_str(), see(&there).host(&outside)), ("private.md", None));
    let agent = an_agent();
    let told = |who| (see(who).here(1), see(who).only_here(1).map(|it| *it.get()));
    assert_eq!([&here, &agent, &there].map(told), [(Some(1), Some(1)), (Some(1), None), (None, None)]);
    let root = handle.as_str().strip_suffix("/src/b.md").unwrap();
    for no in ["/home/ada/work/src/b.md".into(), "~/work/src/b.md".into(), format!("{root}/../private.md"), format!("@{}/a", "0".repeat(32)), "src/b.md".into()] {
        assert_eq!(see(&there).place(&no.parse().unwrap(), None).map_err(|refusal| refusal.code()), Err(ErrorCode::NotFound), "{no}");
    }
    assert_eq!(see(&there).place(&"src/b.md".parse().unwrap(), Some(&work)), Ok(file), "in the folder of their session");
}

#[test]
fn nobody_sees_or_is_asked_what_isnt_for_them() {
    use deckhand_protocol::{
        hello::{Client as Kind, PluginHello},
        plugin::PluginCapability,
    };
    let mut desk = Desk::new();
    let package = Sha256([5; 32]);
    let mut plugin = |name: &str, may| {
        let (mut secret, caller) = (None, Caller::Plugin { plugin: name.parse().unwrap() });
        let given = Token { caller, gets: tokens::Gets::Plugin { package, may }, tab: None, session: None, good: tokens::Good::Anywhere };
        desk.does(|cx| secret = Some(tokens::give(cx, given)));
        let hello = Kind::Plugin(PluginHello { package, token: secret.unwrap() });
        desk.opens(Peer::Program { line: vec![testing::program(9)], ours: false }, hello).unwrap()
    };
    let (reads, displays) = (plugin("notes", vec![PluginCapability::ReadState]), plugin("clock", vec![PluginCapability::Display]));
    let (window, browser, mut agent) = (desk.window(), desk.browser(), desk.agent(1, Level::Free));
    let sees = |client: &Someone| (client.views.views().notifications.is_some(), client.views.views().confirmations.is_some());
    for (client, bell, questions) in [(&window, true, true), (&browser, true, true), (&agent, false, false), (&reads, true, false), (&displays, false, false)] {
        let mut client = client.clone();
        desk.watch(&mut client, &[ViewName::Notifications, ViewName::Confirmations]);
        assert_eq!(sees(&client), (bell, questions), "{:?}", client.welcome.caller);
    }
    // An agent sees the desk as soon as it reaches that far.
    desk.does(|cx| tokens::change_rights(cx, &AgentId::here(1), &rights(Level::Free, Some(Reach::AllLocal))));
    assert_eq!((desk.hears(&mut agent), sees(&agent)), (vec![], (true, true)));
    // What only this machine's window is for goes to no other, whoever is named.
    let mut agent = desk.agent(3, Level::Free);
    let mut window = desk.window();
    let there = browser.link.0;
    desk.runs(&mut agent, &format!("secret {there}"));
    let [Called(call)] = desk.heard(&mut window)[..] else { panic!("the window has it") };
    desk.answers(&window, call, done());
    assert_eq!(desk.heard(&mut agent), [Pending, finished(Done)]);
    desk.leaves(&window);
    desk.runs(&mut agent, &format!("secret {there}"));
    assert_eq!(desk.answer(&mut agent), Refused(ErrorCode::NoWindow));
    assert!(!desk.there.0.borrow().trail.contains(&format!("call {there}")));
}

fn listens() -> EventsSubscribe {
    EventsSubscribe { only: None, session: None, project: None, harness: None, since: None }
}
fn events(said: Vec<CoreMessage>) -> Vec<deckhand_protocol::message::Event> {
    said.into_iter().filter_map(|it| if let CoreMessage::Event(event) = it { Some(event) } else { None }).collect()
}

#[test]
fn others_hear_of_each_command_that_is_meant_to_change_something() {
    let mut desk = Desk::new();
    let (mut window, mut browser) = (desk.window(), desk.browser());
    let mut agent = desk.agent(1, Level::Free);
    for client in [&window, &browser, &agent] {
        desk.says(client, &ClientMessage::EventsSubscribe(listens()));
    }
    // Done, refused, and refused before it began. Not what only looks, nor what was sent twice.
    desk.runs(&mut agent, "look x; set a 2");
    desk.runs(&mut agent, "refuse the user's words");
    desk.asks(&mut agent, deckhand_protocol::command::desk::NoticeList { limit: None, after: None });
    desk.does(|cx| cx.model.probe.set("gone", "1"));
    let id = desk.runs(&mut agent, "set a 3");
    desk.does(|cx| cx.model.probe.unset("gone"));
    desk.works("x");
    let again = RequestId { seq: 1.into(), ..id };
    desk.says(&agent, &ClientMessage::Command(Request { id: again, command: a_script("look x; set a 2") }));
    let event = |ok: bool, code: Option<&str>| {
        let mut it = serde_json::json!({ "command": "terminal.send_text", "by": { "kind": "agent", "agent": "agt_1", "role": "tab_agent" }, "ok": ok, "arguments": { "tab": "tab_1" } });
        code.into_iter().for_each(|code| it["code"] = code.into());
        it
    };
    let all = [event(false, Some("not_now")), event(false, Some("not_found")), event(true, None)];
    let command = |event: &deckhand_protocol::message::Event| {
        let Happened::Command(it) = &event.what else { panic!("{event:?}") };
        serde_json::to_value(it).unwrap()
    };
    let heard = events(desk.hears(&mut window));
    assert_eq!(heard.iter().map(command).collect::<Vec<_>>(), all);
    let less = all.clone().map(|mut it| {
        it.as_object_mut().unwrap().remove("arguments");
        it
    });
    assert_eq!(events(desk.hears(&mut browser)).iter().map(command).collect::<Vec<_>>(), less, "whose ids they are nobody elsewhere can tell");
    assert_eq!(events(desk.hears(&mut agent)), [], "it isn't told of its own");
    // The log has each of them once.
    assert_eq!(desk.there.0.borrow().happened, heard.iter().map(|event| serde_json::to_string(event).unwrap()).collect::<Vec<_>>());
}

#[test]
fn whoever_listens_hears_every_30_seconds_that_time_goes_on() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.later(Duration::from_secs(120));
    assert_eq!(desk.core.next_deadline(), None, "nobody is woken for nothing");
    desk.says(&window, &ClientMessage::EventsSubscribe(listens()));
    let ticks = |desk: &mut Desk, window: &mut Someone, seconds| {
        desk.later(Duration::from_secs(seconds));
        events(desk.hears(window)).iter().filter(|event| matches!(event.what, Happened::Tick(_))).count()
    };
    assert_eq!([29, 1, 29, 1].map(|seconds| ticks(&mut desk, &mut window, seconds)), [0, 1, 0, 1]);
}

/// Two agents that heard of themselves would talk to themselves for ever. It is the same now and later.
#[test]
fn nobody_hears_of_themselves() {
    use deckhand_protocol::{
        activity::{Exit, Outcome as Ended},
        id::{SessionId, TabId},
        message::{SessionClosed, SessionFocused, TabChanged, TabExited},
        view::Mark,
    };
    let mut desk = Desk::new();
    let script =
        |tab: u64, session: u64| Token { caller: Caller::Script {}, gets: tokens::Gets::Nothing, tab: Some(TabId::here(tab)), session: Some(SessionId::here(session)), good: tokens::Good::Anywhere };
    let agent = Token { caller: an_agent(), gets: tokens::Gets::Rights(Box::new(rights(Level::Free, Some(Reach::AllLocal)))), ..script(1, 1) };
    // (the agent has two clients: its CLI is another one than its integration)
    let mut all = [desk.window(), desk.program(agent.clone()), desk.program(agent), desk.program(script(2, 1)), desk.program(script(3, 2))];
    all.iter().for_each(|client| desk.says(client, &ClientMessage::EventsSubscribe(listens())));
    let title = Line::new("site").unwrap();
    desk.does(|cx| {
        cx.model.sessions.put(TabId::here(1), crate::sessions::Tab { session: SessionId::here(1), title: title.clone(), child: None });
        cx.happened(Happened::SessionFocused(SessionFocused { session: SessionId::here(2), title: title.clone() }));
        cx.happened(Happened::TabExited(TabExited { tab: TabId::here(1), session: SessionId::here(1), outcome: Ended::Lost(deckhand_protocol::activity::Lost {}), exit: Some(Exit::Code(0)) }));
    });
    for n in [0, 1, 3, 4] {
        // (it is about the tab 1, which is in session 1)
        desk.runs(&mut all[n], "set a 1");
    }
    // By their number: 1 and 2 as above, then a command of the window, the agent, the script in tab 2 and the one in tab 3.
    for (n, want) in [vec![1, 2, 4, 5, 6], vec![1], vec![1], vec![1], vec![2, 3, 4, 5]].into_iter().enumerate() {
        let live = numbers(desk.hears(&mut all[n]));
        desk.says(&all[n], &ClientMessage::EventsSubscribe(listens_since(&desk, 0)));
        assert_eq!((live, numbers(desk.hears(&mut all[n]))), (want.clone(), want), "{n}");
    }
    // Nor of another session than the one that they asked for, or of another kind.
    let all_there_are = listens_since(&desk, 0);
    let only = |only, session| EventsSubscribe { only, session, ..all_there_are.clone() };
    for (asks, want) in [(only(None, Some(SessionId::here(2))), vec![1]), (only(Some(vec![deckhand_protocol::message::EventName::TabExited]), None), vec![2])] {
        desk.says(&all[0], &ClientMessage::EventsSubscribe(asks));
        assert_eq!(numbers(desk.hears(&mut all[0])), want);
    }
    // A tab whose dot moves is about that tab, too, and it and the end of a session are of a harness.
    let [pi, claude] = ["pi", "claude"].map(|id| Some(id.parse().unwrap()));
    desk.says(&all[0], &ClientMessage::EventsSubscribe(listens()));
    desk.does(|cx| {
        cx.happened(Happened::TabChanged(TabChanged { tab: TabId::here(1), session: SessionId::here(1), from: Mark::Quiet, to: Mark::Working, agent: None, harness: pi.clone(), waits_for: None }));
        let (session, by) = (SessionId::here(2), Caller::UserHere {});
        cx.happened(Happened::SessionClosed(SessionClosed { session, by, emptied: true, project: None, harness: claude.clone(), conversation: None }));
    });
    for (n, want) in [vec![7, 8], vec![8], vec![8], vec![8], vec![7]].into_iter().enumerate() {
        assert_eq!(numbers(desk.hears(&mut all[n])), want, "{n}");
    }
    for (harness, want) in [(pi, vec![7]), (claude, vec![8])] {
        desk.says(&all[0], &ClientMessage::EventsSubscribe(EventsSubscribe { harness, ..all_there_are.clone() }));
        assert_eq!(numbers(desk.hears(&mut all[0])), want);
    }
}
/// Though nothing has happened since, or as much as before, and though the clock was set back.
#[test]
fn after_a_restart_whoever_listened_hears_that_they_missed_some() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.later(Duration::from_secs(1));
    for happens in [0, 3] {
        desk.does(|cx| (0..3).for_each(|_| cx.happened(Happened::Tick(Tick {}))));
        let heard = listens_since(&desk, 3);
        desk.there.0.borrow_mut().now -= 5;
        desk.restart(Ends::Killed);
        desk.comes_back(&mut window);
        desk.does(|cx| (0..happens).for_each(|_| cx.happened(Happened::Tick(Tick {}))));
        desk.says(&window, &ClientMessage::EventsSubscribe(heard.clone()));
        let said = desk.hears(&mut window);
        let [CoreMessage::Missed(missed), events @ ..] = &said[..] else { panic!("{said:?}") };
        assert_eq!((Some(missed.since), Some(missed.to), events.len()), (heard.since, listens_since(&desk, 0).since, happens));
    }
}
/// What a command names is known by its type. Else a text that looks like an id would be told, and the names in what goes
/// through to an app.
#[test]
fn a_command_is_told_of_without_its_texts_whatever_they_look_like() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    for (command, told) in [
        (r#"{"type":"browser.type","tab":"tab_1","text":"tab_42","clear":true}"#, r#"{"clear":true,"tab":"tab_1"}"#),
        (r#"{"type":"app.call","tab":"tab_1@3f9a0c11d2e4b5a6","method":"tab_2","params":{"tab_3":4,"pin":1234,"on":true},"timeout_ms":9}"#, r#"{"tab":"tab_1@3f9a0c11d2e4b5a6","timeout_ms":9}"#),
        (r#"{"type":"app.input","tab":"tab_1","events":[{"key":1},{"doc_1":true}]}"#, r#"{"tab":"tab_1"}"#),
        (r#"{"type":"tab.close","tab":"tab_1","unsaved":[{"doc":"doc_1","rev":3,"then":"save"}]}"#, r#"{"tab":"tab_1","unsaved":[{"doc":"doc_1"}]}"#),
        (r#"{"type":"plugin.store","set":{"note_91":7}}"#, "null"),
        (r#"{"type":"job.run","job":"tests"}"#, r#"{"job":"tests"}"#),
    ] {
        desk.asks(&mut window, serde_json::from_str::<Command>(command).unwrap());
        desk.hears(&mut window);
        let line = desk.there.0.borrow_mut().happened.pop().expect("each is told");
        let line: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(line["what"]["arguments"].to_string(), told, "{command}");
    }
}

/// Once it is done, nobody could tell any more whose the tab was that it closed.
#[test]
fn a_command_is_about_what_was_there_when_it_came() {
    use deckhand_protocol::{
        activity::{ActivityState, NotStarted},
        command::{agents::AgentStop, desk::TabClose},
        id::{AgentId, SessionId, TabId},
        message::AgentChanged,
    };
    let mut desk = Desk::new();
    let session = SessionId::here(1);
    desk.does(|cx| [7, 8].map(TabId::here).into_iter().for_each(|tab| cx.model.sessions.put(tab, crate::sessions::Tab { session, title: Line::new("sh").unwrap(), child: None })));
    let beside = Token { caller: Caller::Script {}, gets: tokens::Gets::Nothing, tab: Some(TabId::here(8)), session: Some(session), good: tokens::Good::Anywhere };
    // (it is in no tab)
    let agent = Token { caller: an_agent(), gets: tokens::Gets::Rights(Box::new(rights(Level::Free, Some(Reach::AllLocal)))), tab: None, session: None, good: tokens::Good::Anywhere };
    let mut all = [desk.window(), desk.program(beside), desk.another_user(), desk.program(agent)];
    for client in &all {
        let session = (client.link == all[2].link).then_some(session);
        desk.says(client, &ClientMessage::EventsSubscribe(EventsSubscribe { session, ..listens() }));
    }
    desk.asks(&mut all[0], TabClose { tab: TabId::here(7), comments: None, unsaved: None });
    assert!(desk.heard(&mut all[0]).contains(&Done) && desk.model().sessions.tab(TabId::here(7)).is_err());
    desk.asks(&mut all[0], AgentStop { agent: deckhand_protocol::agent::AgentRef::Agent(AgentId::here(1)) });
    let changed = |agent| AgentChanged {
        agent: AgentId::here(agent),
        harness: "pi".parse().unwrap(),
        from: ActivityState::NotStarted(NotStarted {}),
        to: ActivityState::NotStarted(NotStarted {}),
        tab: None,
        session: None,
    };
    desk.does(|cx| [1, 2].map(changed).into_iter().for_each(|it| cx.happened(Happened::AgentChanged(it))));
    // By their number: the tab, the agent that is to stop, and what two agents do.
    for (n, want) in [(1, vec![2, 3, 4]), (2, vec![1]), (3, vec![1, 4])] {
        let live = numbers(desk.hears(&mut all[n]));
        let again = EventsSubscribe { session: (n == 2).then_some(session), ..listens_since(&desk, 0) };
        desk.says(&all[n], &ClientMessage::EventsSubscribe(again));
        assert_eq!((live, numbers(desk.hears(&mut all[n]))), (want.clone(), want), "{n}");
    }
}
fn numbers(said: Vec<CoreMessage>) -> Vec<u64> {
    events(said).iter().map(|event| event.place.seq.get()).collect()
}
/// From after the event `seq` of this run on.
fn listens_since(desk: &Desk, seq: u64) -> EventsSubscribe {
    EventsSubscribe { since: Some(deckhand_protocol::message::EventPlace { epoch: desk.core.run(), seq: Count::new(seq).unwrap() }), ..listens() }
}

/// The change belongs to the undo group of the grant that answered for the user, and not of one that nobody needed.
#[test]
fn a_handler_knows_that_a_grant_answered() {
    let write: Command = serde_json::from_str(r#"{"type":"skill.scope","skill":"tidy","scope":{"all":true}}"#).unwrap();
    for (level, granted, want) in [(Level::Balanced, true, "true"), (Level::Balanced, false, "false"), (Level::Free, true, "false")] {
        let mut desk = Desk::new();
        let (mut window, mut agent) = (desk.window(), desk.agent(1, level));
        if granted {
            desk.does(|cx| cx.model.probe.set("grant", "1"));
        }
        desk.asks(&mut agent, write.clone());
        desk.heard(&mut agent);
        let question = desk.question(&mut window);
        assert_eq!(question.is_some(), level == Level::Balanced && !granted);
        if let Some((ask, _, token)) = question {
            desk.asks(&mut window, ConfirmAccept { ask, token });
        }
        desk.works("skill");
        assert_eq!([row(&desk, "at first"), row(&desk, "then")], [Some(want.into()), Some(want.into())], "{level:?} {granted}");
    }
}

/// This side's own rules come first, whatever the other machine would say.
#[test]
fn a_command_for_another_machine_passes_this_sides_gate_first() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let (mut agent, mut script) = (desk.agent(1, Level::Free), desk.browser());
    let on = |tabs: &str| -> Command { serde_json::from_str(&format!(r#"{{"type":"terminal.send_text","text":"set a 1",{tabs}}}"#)).unwrap() };
    let there = on(r#""tab":"tab_1@0707070707070707""#);
    desk.asks(&mut window, there.clone());
    assert_eq!(desk.answer(&mut window), Refused(ErrorCode::NotAccepting), "it was to be passed on");
    desk.asks(&mut agent, there.clone());
    assert_eq!(desk.answer(&mut agent), Refused(ErrorCode::OutOfReach));
    desk.asks(&mut script, there);
    assert_eq!((desk.answer(&mut script), row(&desk, "a")), (Refused(ErrorCode::NotAccepting), None));
    // What it shows here is copied here.
    desk.asks(&mut window, serde_json::from_str::<Command>(r#"{"type":"terminal.copy_selection","tab":"tab_1@0707070707070707"}"#).unwrap());
    assert_ne!(desk.answer(&mut window), Refused(ErrorCode::NotAccepting));
    // And a conversation of this machine goes to a project of the other. All others name things of one.
    let copy = r#"{"type":"conversation.resume_copy","conversation":"conv_1","to":"0707070707070707","project":"prj_2@0707070707070707","core":"1"}"#;
    let mixed = r#"{"type":"tab.move","tab":"tab_1","pane":"pane_1@0707070707070707"}"#;
    for (command, want) in [(copy, ErrorCode::Unsupported), (mixed, ErrorCode::MixedMachines)] {
        desk.asks(&mut window, serde_json::from_str::<Command>(command).unwrap());
        assert_eq!(desk.answer(&mut window), Refused(want), "{command}");
    }
}

// ---- views
/// Each fills in what is its own, and the view moves with each of them. What the user is asked has ids of one kind, whoever
/// asks, and nobody can answer one of another.
#[test]
fn a_view_can_be_of_several_domains() {
    let mut desk = Desk::new();
    let (mut window, mut agent) = (desk.window(), desk.agent(1, Level::Balanced));
    let asks = |window: &Someone| window.views.views().confirmations.as_ref().unwrap().0.keys().copied().collect::<Vec<_>>();
    desk.does(|cx| {
        let ask: AskId = cx.new_id();
        cx.model.probe.set("question", &ask.to_string());
        cx.model.probe.set("lost", "x");
    });
    desk.hears(&mut window);
    let [its] = asks(&window)[..] else { panic!() };
    desk.runs(&mut agent, "set a 1");
    desk.hears(&mut window);
    assert!(asks(&window).len() == 2 && asks(&window).contains(&its));
    desk.asks(&mut window, ConfirmCancel { ask: its });
    assert_eq!((desk.answer(&mut window), asks(&window).len()), (Refused(ErrorCode::AlreadyAnswered), 2));
    desk.does(|cx| cx.model.probe.unset("question"));
    desk.hears(&mut window);
    assert!(asks(&window).len() == 1 && !asks(&window).contains(&its));
}

/// Like the files, while no checkout is chosen. Nobody subscribes anew for it.
#[test]
fn a_view_that_wasnt_there_and_now_is_comes_whole() {
    let mut desk = Desk::new();
    let (window, agent) = (desk.window(), desk.agent(1, Level::Free));
    let rights = rights(Level::Free, Some(Reach::AllLocal));
    let mut all = [window, agent];
    desk.does(|cx| cx.model.probe.set("recoverable", "no"));
    // (who sees what is looked at again for the agent, when its rights are written down)
    for rights_too in [false, true] {
        desk.does(|cx| tokens::change_rights(cx, &AgentId::here(1), &rights));
        all.iter_mut().for_each(|client| desk.watch(client, &[ViewName::Recoverable, ViewName::Notifications]));
        for (is_there, bells) in [("yes", 1), ("yes", 2), ("no", 3), ("yes", 4), ("no", 5)] {
            desk.does(|cx| {
                cx.model.probe.set("recoverable", is_there);
                crate::activity::post(cx, NoticeKind::Finished, "x", None);
                if rights_too {
                    tokens::change_rights(cx, &AgentId::here(1), &rights);
                }
            });
            for client in &mut all {
                assert_eq!(desk.hears(client), []);
                assert_eq!((client.views.views().recoverable.is_some(), unread(client)), (is_there == "yes", bells + if rights_too { 5 } else { 0 }), "{:?}", client.welcome.caller);
            }
        }
    }
}

#[test]
fn a_slow_reader_gets_one_whole_view_and_every_answer() {
    let mut desk = Desk::new();
    let (mut window, mut other) = (desk.window(), desk.another_user());
    desk.does(|cx| (0..200).for_each(|n| crate::activity::post(cx, NoticeKind::Finished, &format!("{n} {}", "x".repeat(400)), None)));
    let (mut said, mut sent) = (0, 0);
    while sent < 2 * crate::limits::OUTBOX_VIEW_BYTES_MAX {
        desk.runs(&mut window, "bell one more");
        desk.hears(&mut other);
        (said, sent) = (said + 1, sent + 200 * 400);
    }
    assert!(desk.core.shown[&window.link].waits() && !desk.core.shown[&other.link].waits());
    // It asks for other views while it has no room, and even for none.
    let trail = desk.there.0.borrow().trail.len();
    for views in [vec![], vec![ViewName::Notifications]] {
        window.watches = views.clone();
        let views = views.into_iter().map(|view| Selector::View(deckhand_protocol::view::OneView { view })).collect();
        desk.says(&window, &ClientMessage::ViewSubscribe(deckhand_protocol::message::ViewSubscribe { views }));
    }
    assert_eq!(desk.there.0.borrow().trail.len(), trail);
    window.has_views = false;
    assert_eq!(desk.heard(&mut window), vec![Done; said]);
    assert_eq!((unread(&window), &window.views.views().notifications), (200 + said as u64, &other.views.views().notifications));
}

/// However slow the window is. Else a click could come to a page that has changed since.
#[test]
fn what_a_window_is_asked_for_comes_with_the_view_of_that_moment() {
    let mut desk = Desk::new();
    let (mut window, mut agent) = (desk.window(), desk.agent(1, Level::Free));
    let one_more = |desk: &mut Desk| desk.does(|cx| crate::activity::post(cx, NoticeKind::Finished, &"x".repeat(900), None));
    for calls in [1, 2] {
        // (it has no room any more, and asked the core for a view)
        while !desk.core.shown[&window.link].waits() {
            one_more(&mut desk);
        }
        let mut then = vec![];
        for _ in 0..calls {
            one_more(&mut desk);
            desk.runs(&mut agent, "copy x");
            one_more(&mut desk);
        }
        for _ in 0..calls {
            desk.hears_until(&mut window, |it| matches!(it, CoreMessage::Call(_)));
            then.push(unread(&window));
        }
        desk.hears(&mut window);
        let now = unread(&window);
        assert_eq!(then, (0..calls as u64).map(|n| now - 2 * (calls as u64 - n) + 1).collect::<Vec<_>>());
    }
}

#[test]
fn whoever_reads_nothing_at_all_is_dropped_and_can_come_back() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.watch(&mut window, &[]);
    let text = "x".repeat(200 << 10);
    let mut asked = 0;
    while !desk.there.0.borrow().dropped.contains(&window.link) {
        desk.does(|cx| {
            cx.send(
                window.link,
                CoreMessage::Call(Call {
                    call: 1.into(),
                    what: deckhand_protocol::message::CallWhat::CopyText(deckhand_protocol::message::CopyText { text: deckhand_protocol::text::Text::new(&*text).unwrap() }),
                }),
            )
        });
        asked += 1;
        assert!(asked < 200);
    }
    let last = desk.runs(&mut window, "set a 1");
    desk.leaves(&window);
    desk.comes_back(&mut window);
    assert_eq!((desk.heard(&mut window).pop(), outcome(&mut desk, &mut window, last)), (Some(Done), "done"));
}

#[test]
fn only_what_moved_is_built_again() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let mut built = |desk: &mut Desk, what: &dyn Fn(&mut Cx<'_>)| {
        desk.core.shown.get_mut(&window.link).unwrap().built.clear();
        desk.does(what);
        desk.hears(&mut window);
        desk.core.shown[&window.link].built.clone()
    };
    let tab = |cx: &mut Cx<'_>| {
        cx.model.sessions.put(deckhand_protocol::id::TabId::here(1), crate::sessions::Tab { session: deckhand_protocol::id::SessionId::here(1), title: Line::new("sh").unwrap(), child: None })
    };
    let bell = |cx: &mut Cx<'_>| crate::activity::post(cx, NoticeKind::Finished, "x", None);
    assert_eq!(built(&mut desk, &tab), [], "nobody looks at tabs here");
    assert_eq!(built(&mut desk, &bell), [ViewName::Notifications]);
    // (a domain that only fills something in counts as well)
    assert_eq!(built(&mut desk, &|cx| cx.model.probe.set("a", "1")), [ViewName::Confirmations]);

    // It is sent once for each time that it moved, and not when nothing did.
    let mut agent = desk.agent(1, Level::Free);
    let sent = |desk: &Desk| desk.there.0.borrow().trail.iter().filter(|it| **it == format!("view.delta {}", window.link.0)).count();
    for (script, moves) in [("bell x", 1), ("set a 1", 0), ("bell y; refuse no", 0), ("look x", 0), ("bell y", 1)] {
        let before = sent(&desk);
        desk.runs(&mut agent, script);
        assert_eq!(sent(&desk) - before, moves, "{script}");
    }
}

// ---- the store
/// Whoever adds a table adds an example of its rows, and nobody changes one that is there: an older or a newer core wrote
/// it. `stored/<table>.jsonl` has a key and its row on each line.
#[test]
fn every_row_that_was_ever_written_can_be_read() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/src/stored");
    let mut model = Model::default();
    let mut names = std::collections::BTreeSet::new();
    for table in model.tables_mut() {
        let Some(name) = table.kept().filter(|name| *name != "probe") else { continue };
        assert!(names.insert(name.to_string()), "two tables are called {name}");
        let lines = std::fs::read_to_string(format!("{folder}/{name}.jsonl")).unwrap_or_else(|_| panic!("there is no example of {name}: stored/{name}.jsonl"));
        assert!(!lines.is_empty(), "{name} has no example");
        for line in lines.lines() {
            let [key, row]: [Box<serde_json::value::RawValue>; 2] = serde_json::from_str(line).unwrap();
            assert!(table.load(key.get(), row.get()), "{name} can't be read any more: {line}");
        }
    }
    let files = std::fs::read_dir(folder).unwrap().map(|file| file.unwrap().path().file_stem().unwrap().to_str().unwrap().to_string());
    assert_eq!(files.collect::<std::collections::BTreeSet<_>>(), names);
}

/// A newer core wrote something that this one doesn't know. It goes on without it, and leaves it.
#[test]
fn what_cant_be_read_is_left_as_it_is() {
    let mut desk = Desk::new();
    let id = desk.agent(1, Level::Free);
    let newer =
        [("requests", format!("\"{}\"", RequestId { epoch: id.epoch, client: 77, seq: 1.into() }), "{\"by\":\"a ghost\"}"), ("probe", "\"a\"".into(), "{\"new\":1}"), ("of_later", "1".into(), "2")];
    for (table, key, row) in &newer {
        desk.there.0.borrow_mut().store.insert((table.to_string(), key.clone()), row.to_string());
    }
    desk.restart(Ends::Killed);
    let mut window = desk.window();
    assert_eq!(desk.there.0.borrow().notes.len(), 2, "{:?}", desk.there.0.borrow().notes);
    desk.runs(&mut window, "set b 1; set a 1");
    assert_eq!((desk.answer(&mut window), row(&desk, "a"), row(&desk, "b")), (Refused(ErrorCode::CoreOutdated), None, None));
    desk.runs(&mut window, "set b 1");
    assert_eq!(desk.answer(&mut window), Done);
    assert!(newer.iter().all(|(table, key, row)| desk.there.0.borrow().store[&(table.to_string(), key.clone())] == *row));
    // Nobody is told that a request never ran whose row can't be read.
    window.run = 77;
    window.epoch = id.epoch;
    let unread = RequestId { epoch: id.epoch, client: 77, seq: 1.into() };
    assert!(!desk.core.model.engine.never_ran(unread) && desk.core.model.engine.never_ran(RequestId { seq: 2.into(), ..unread }));
}

#[test]
fn a_store_that_cant_be_read_ends_the_start() {
    let there = There::default();
    there.0.borrow_mut().unreadable = true;
    assert!(testing::start(&there).is_err());
    // (or its own row is one that this core doesn't know)
    let newer = There::default();
    newer.0.borrow_mut().store.insert(("store".into(), "null".into()), "{\"new\":1}".into());
    assert!(testing::start(&newer).is_err());
    assert!(there.0.borrow().trail.is_empty() && newer.0.borrow().trail.is_empty(), "nothing was written over it");
}

/// Whoever has a full disk needs Deckhand to say so. The start's own changes are stored once there is room.
#[test]
fn a_full_disk_doesnt_keep_it_from_starting() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let mut runs = vec![window.welcome.core.epoch];
    desk.there.0.borrow_mut().trouble = Some(full());
    for ends in [Ends::Killed, Ends::PowerCut] {
        desk.later(Duration::from_secs(1));
        desk.restart(ends);
        desk.comes_back(&mut window);
        runs.push(window.welcome.core.epoch);
        desk.runs(&mut window, "set a 1");
        assert_eq!((desk.answer(&mut window), row(&desk, "a")), (Refused(ErrorCode::DiskFull), None));
        assert!(desk.core.model.engine.not_saved().is_some());
    }
    assert!(runs.is_sorted_by(|a, b| a < b), "each has a number of its own: {runs:?}");
    desk.there.0.borrow_mut().trouble = None;
    desk.later(crate::limits::WRITE_AGAIN);
    let epoch = window.epoch;
    desk.runs(&mut window, "set a 1");
    assert_eq!(desk.answer(&mut window), Done);
    desk.restart(Ends::Killed);
    desk.comes_back(&mut window);
    assert_eq!((window.epoch, row(&desk, "a").as_deref()), (epoch, Some("1")), "the epoch that it began then is in the store");
}

/// A terminal's screen can't be copied, so nothing takes back what was drawn on it. So no request may draw, done or not.
#[test]
fn what_the_world_did_stays_and_no_command_does_it() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.there.0.borrow_mut().trouble = Some(full());
    desk.core.news(None, |cx| probe::does(cx, "loose screen x; set a 1")).unwrap();
    assert_eq!((desk.core.model.probe.loose("screen"), row(&desk, "a").as_deref()), (Some("x"), Some("1")));
    desk.there.0.borrow_mut().trouble = None;
    desk.hears(&mut window);
    assert!(quietly(&mut desk, &window, "loose screen y").0, "a mistake of whoever wrote it");
}

// ---- limits: each when it is full
#[test]
fn one_client_too_many_is_told_so() {
    let mut desk = Desk::new();
    let mut agent = desk.agent(1, Level::Free);
    let row = desk.core.model.engine.links.get(&agent.link).unwrap().clone();
    let more: Vec<_> = (0..crate::limits::LINKS_MAX as u64 - 1).map(|n| LinkId(1000 + n)).collect();
    desk.does(|cx| {
        for link in &more {
            cx.model.engine.links.insert(*link, Link { client: None, ..row.clone() });
        }
    });
    let kind = deckhand_protocol::hello::Client::Window(deckhand_protocol::hello::WindowHello { token: Secret::new(WINDOW) });
    let full = desk.opens(Peer::Program { line: vec![], ours: true }, kind).err().map(|refusal| refusal.code());
    assert_eq!(full, Some(ErrorCode::TooManyLinks));
    desk.turn(Event::Closed { link: more[0], by_them: false });
    desk.window();
    desk.runs(&mut agent, "set a 1");
    assert_eq!(desk.answer(&mut agent), Done);
}

#[test]
fn a_client_and_a_caller_have_so_many_things_open_at_once() {
    use crate::limits::{ASKS_PER_CALLER_MAX, PENDING_PER_CLIENT_MAX};
    let mut desk = Desk::new();
    let mut window = desk.window();
    let (mut agent, mut other) = (desk.agent(1, Level::Free), desk.agent(2, Level::Free));
    let id = desk.runs(&mut agent, "wait");
    (1..PENDING_PER_CLIENT_MAX).for_each(|_| _ = desk.runs(&mut agent, "wait"));
    assert_eq!(desk.heard(&mut agent), vec![Pending; PENDING_PER_CLIENT_MAX]);
    desk.runs(&mut agent, "set a 1; wait");
    assert_eq!((desk.answer(&mut agent), row(&desk, "a")), (Refused(ErrorCode::QueueFull), None));
    desk.runs(&mut other, "wait");
    assert_eq!(desk.answer(&mut other), Pending, "it is each client's own");
    desk.asks(&mut agent, RequestCancel { request: id });
    desk.runs(&mut agent, "wait");
    assert_eq!(desk.heard(&mut agent), [Done, finished(Refused(ErrorCode::Cancelled)), Pending]);

    // A caller that comes with new clients doesn't get more questions to the user by that.
    desk.does(|cx| cx.model.probe.set("lost", "x"));
    let mut first = desk.agent(3, Level::Free);
    (0..ASKS_PER_CALLER_MAX).for_each(|n| _ = desk.runs(&mut first, &format!("set a {n}")));
    assert!(desk.heard(&mut first).iter().all(|it| matches!(it, Asks(..))));
    let mut second = desk.agent(3, Level::Free);
    desk.runs(&mut second, "set b 1");
    assert_eq!(desk.answer(&mut second), Refused(ErrorCode::QueueFull));
    (0..=ASKS_PER_CALLER_MAX).for_each(|n| _ = desk.runs(&mut window, &format!("set a {n}")));
    assert!(desk.heard(&mut window).iter().all(|it| matches!(it, Asks(..))), "the user may ask themselves");
}

#[test]
fn answers_are_kept_for_so_long_and_no_longer() {
    use crate::limits::{ANSWER_STORED_BYTES_MAX, ANSWERS_KEPT_MAX};
    let mut desk = Desk::new();
    let mut agent = desk.agent(1, Level::Free);
    let ids: Vec<_> = (0..=ANSWERS_KEPT_MAX).map(|_| desk.runs(&mut agent, "set a 1")).collect();
    let client = |desk: &Desk| desk.core.clients.0[&agent.run].again(Count::default()).1.count();
    assert_eq!(client(&desk), ANSWERS_KEPT_MAX);
    let mut away = agent.clone();
    desk.comes_back(&mut away);
    assert_eq!(away.welcome.answers_from, Some(1.into()), "the first one is gone, and it is told so");
    assert_eq!([ids[0], ids[1]].map(|id| outcome_of(&desk, &agent, id)), ["unknown", "done"]);

    // One that is too large for the store is said once, and later only that it was done.
    let asked = |id| Asked::new(&Model::default(), id, agent.welcome.caller.clone(), None, a_script("x"), UnitNo::default());
    let answer = |bytes: usize| Final::Ok(deckhand_protocol::message::WithReply { reply: deckhand_protocol::json::Typed::of(&"x".repeat(bytes)) });
    let id = RequestId { epoch: StoreEpoch(1), client: 1, seq: 1.into() };
    for (bytes, end) in [(ANSWER_STORED_BYTES_MAX - 2, false), (ANSWER_STORED_BYTES_MAX, true)] {
        let record = Record::over(&asked(id), &answer(bytes), true);
        assert_eq!((record.end == requests::End::Untold, matches!(record.again(), Some(Final::Refused(it)) if it.refusal.code() == ErrorCode::AlreadyDone)), (end, end));
    }
}
fn outcome_of(desk: &Desk, client: &Someone, id: RequestId) -> &'static str {
    match desk.core.model.engine.requests.get(&id).map(|record| (record.by == client.welcome.caller, &record.end)) {
        Some((true, requests::End::Over(Final::Ok(_)))) => "done",
        None if !desk.core.model.engine.never_ran(id) => "unknown",
        other => panic!("{other:?}"),
    }
}

#[test]
fn of_too_many_clients_the_store_forgets_the_old_ones_and_says_so() {
    let mut desk = Desk::new();
    let (mut agent, mut old) = (desk.agent(1, Level::Free), desk.agent(2, Level::Free));
    let before = desk.runs(&mut old, "set a 1");
    let mine = desk.runs(&mut agent, "set a 1");
    desk.hears(&mut agent);
    desk.leaves(&old);
    desk.does(|cx| {
        for client in 0..crate::limits::CLIENTS_KEPT_MAX as u64 {
            cx.model.engine.let_go.insert(1 << 32 | client, LetGo { up_to: 1 });
        }
    });
    desk.later(crate::limits::CLIENT_WAIT);
    assert!(desk.core.model.engine.let_go.len() < 2);
    desk.runs(&mut agent, "set a 2");
    assert_eq!((desk.answer(&mut agent), outcome(&mut desk, &mut agent, mine)), (Done, "done"), "whoever is here goes on as before");
    desk.comes_back(&mut old);
    assert_eq!(outcome(&mut desk, &mut old, before), "unknown");
}

/// What is known of whoever can still come back stays, whether they are connected or not. Else they would be told that
/// nothing was done.
#[test]
fn a_new_epoch_forgets_nobody_who_can_come_back() {
    let mut desk = Desk::new();
    let (mut away, mut gone) = (desk.agent(1, Level::Free), desk.agent(2, Level::Free));
    let id = desk.runs(&mut away, "set a 1");
    desk.hears(&mut away);
    desk.has(&away);
    desk.runs(&mut away, "wait");
    desk.runs(&mut gone, "set a 1");
    desk.leaves(&gone);
    desk.later(Duration::from_secs(1));
    desk.leaves(&away);
    let silent = desk.agent(3, Level::Free);
    desk.does(|cx| (0..crate::limits::CLIENTS_KEPT_MAX as u64).for_each(|n| _ = cx.model.engine.let_go.insert(1 << 32 | n, LetGo { up_to: 1 })));
    let epoch = desk.core.model.engine.epoch();
    desk.later(crate::limits::CLIENT_WAIT - Duration::from_secs(1));
    assert_ne!(desk.core.model.engine.epoch(), epoch);
    assert!(desk.there.0.borrow().dropped.contains(&silent.link), "it could be anybody");
    desk.comes_back(&mut away);
    assert_eq!(outcome(&mut desk, &mut away, id), "unknown");
    // One that can't be read counts as everything.
    desk.does(|cx| _ = cx.model.engine.let_go.insert(77, LetGo { up_to: 1 }));
    desk.there.0.borrow_mut().store.insert(("let_go".into(), "77".into()), "{}".into());
    desk.restart(Ends::Killed);
    let epoch = desk.core.model.engine.epoch();
    assert!(!desk.core.model.engine.never_ran(RequestId { epoch, client: 77, seq: 9.into() }));
}

/// Whoever adds a limit names the test here that shows what happens when it is full. It doesn't build without.
const _: fn(crate::limits::Which) -> fn() = |of| {
    use crate::limits::Which as W;
    match of {
        W::LINKS_MAX => one_client_too_many_is_told_so,
        W::INBOX_MESSAGES_MAX | W::INBOX_BYTES_MAX => inbox::tests::a_full_queue_stops_its_own_link_only,
        W::OUTBOX_VIEW_BYTES_MAX => outbox::tests::the_whole_view_comes_where_the_first_change_was,
        W::OUTBOX_BYTES_MAX => outbox::tests::one_large_message_always_fits,
        W::PENDING_PER_CLIENT_MAX | W::ASKS_PER_CALLER_MAX => a_client_and_a_caller_have_so_many_things_open_at_once,
        W::ANSWERS_KEPT_MAX | W::ANSWER_STORED_BYTES_MAX => answers_are_kept_for_so_long_and_no_longer,
        W::ANSWERS_KEPT_BYTES_MAX => links::tests::the_oldest_answers_go_when_all_are_too_large,
        W::EVENTS_KEPT_MAX => events::tests::whoever_missed_some_is_told_which,
        W::EVENTS_KEPT_BYTES_MAX => events::tests::many_large_ones_push_each_other_out,
        W::CLIENTS_KEPT_MAX => of_too_many_clients_the_store_forgets_the_old_ones_and_says_so,
        W::CLIENTS_AWAY_MAX => of_too_many_that_are_away_the_first_goes,
        W::UNITS_PER_TURN_MAX => what_never_ends_lets_the_others_go_on,
        W::HELLO_WAIT => before_its_hello_a_link_is_nobody,
        W::CALL_WAIT | W::PAGE_WAIT | W::PERSON_WAIT | W::ASKED_WAIT_MAX => a_call_has_as_long_as_what_it_does_takes,
        W::QUEUE_WAIT => whoever_gets_no_place_is_told_so,
        W::CANCEL_WAIT => a_job_is_cancelled_and_its_place_is_its_own_until_it_ends,
        W::CLIENT_WAIT => nothing_is_kept_of_a_client_that_doesnt_come_back,
        W::WRITE_AGAIN => work_that_nobody_asked_for_is_done_once_and_a_failing_disk_doesnt_make_it_spin,
    }
};

// ---- all of it, again and again
/// The same events give the same bytes, in every message, file and row.
#[test]
fn a_run_can_be_repeated() {
    let run = || {
        let mut desk = Desk::new();
        let mut window = desk.window();
        let mut agent = desk.agent(1, Level::Free);
        desk.runs(&mut agent, "look a; set b 1; save /w/a.md x; act c");
        desk.works("Looks");
        desk.works("Save");
        desk.works("Acts");
        desk.runs(&mut window, "open https://a.example; bell x");
        desk.hears(&mut window);
        desk.later(Duration::from_secs(40));
        desk.restart(Ends::Killed);
        desk.comes_back(&mut agent);
        let mut world = desk.there.0.borrow_mut();
        let world = &mut *world;
        assert_eq!(world.files["/w/a.md"], b"x");
        (std::mem::take(&mut world.said), std::mem::take(&mut world.trail), world.store.clone(), world.on_drive.clone(), world.happened.clone())
    };
    assert!(run() == run());
}

/// What `check` holds, it sees when it isn't so. Each time a core that is as it should be, but for one thing.
#[test]
fn what_doesnt_fit_together_is_seen() {
    let id = |client, seq: u64| RequestId { epoch: StoreEpoch(1), client, seq: seq.into() };
    let record = |end| requests::Record { by: Caller::UserHere {}, command: deckhand_protocol::command::CommandName::TabClose, end };
    type Breaks<'a> = (&'a str, &'a dyn Fn(&mut Core));
    let many_ask = |core: &mut Core| {
        let one = core.model.engine.asks.iter().next().unwrap().1.clone();
        for n in 1..=crate::limits::ASKS_PER_CALLER_MAX as u64 {
            let mut one = one.clone();
            one.asked.id.seq = (100 + n).into();
            core.model.engine.asks.insert(AskId::here(100 + n), one);
        }
    };
    let many_away = |core: &mut Core| {
        let one = |n| (1000 + n, Client::from_before(Caller::UserHere {}, StoreEpoch(1), Moment(u64::MAX)));
        core.clients.0.extend((0..=crate::limits::CLIENTS_AWAY_MAX as u64).map(one));
    };
    let many_links = |core: &mut Core| {
        let one = core.model.engine.links.iter().next().unwrap().1.clone();
        (0..crate::limits::LINKS_MAX as u64).for_each(|n| drop(core.model.engine.links.insert(LinkId(1000 + n), Link { client: None, ..one.clone() })));
    };
    let breaks: &[Breaks<'_>] = &[
        ("has no record", &|core| drop(core.model.engine.requests.remove_each(|_, record| record.end == requests::End::Running))),
        ("nothing will end it", &|core| drop(core.model.engine.requests.insert(id(1, 77), record(requests::End::Running)))),
        ("nobody comes for the answer", &|core| drop(core.model.engine.requests.insert(id(88, 1), record(requests::End::Untold)))),
        ("nobody knows", &|core| core.clients.0.clear()),
        ("waits for a part that isn't there", &|core| core.waits.lose(|asked| asked.part_of.is_some())),
        ("is a part of nothing", &|core| core.waits.lose(|asked| asked.part_of.is_none())),
        ("its store and its setup", &|core| drop(core.model.engine.setup.remove_each(|_, _| true))),
        ("too many questions", &many_ask),
        ("too many clients are away", &many_away),
        ("too many links", &many_links),
        ("sees something old", &|core| drop(core.model.engine.asks.remove(&AskId::here(1)))),
    ];
    for (what, breaks) in breaks {
        let mut desk = Desk::new();
        let (mut window, mut agent) = (desk.window(), desk.agent(1, Level::Free));
        desk.does(|cx| cx.model.probe.set("lost.x", "npm"));
        desk.runs(&mut window, "do (act a)");
        desk.runs(&mut agent, "of x; set a 1");
        desk.core.check();
        breaks(&mut desk.core);
        desk.core.model.settle();
        let seen = silently(|| desk.core.check()).expect_err(what);
        let seen = seen.downcast_ref::<String>().map(String::as_str).or(seen.downcast_ref::<&str>().copied()).unwrap();
        assert!(seen.contains(what), "{what}: {seen}");
    }
}

/// Two links, three requests, and everything that can come between, in every order.
mod every_order {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Then {
        LookEnds,
        WindowAnswers,
        ActEnds,
        CancelLook,
        CancelCall,
        CancelAct,
        AllLate,
        TargetGone,
        WindowLeaves,
        /// Or it comes back.
        AgentLeaves,
        /// Or there is room again.
        DiskFull,
        Killed,
    }
    use Then::*;
    const ALL: [Then; 12] = [LookEnds, WindowAnswers, ActEnds, CancelLook, CancelCall, CancelAct, AllLate, TargetGone, WindowLeaves, AgentLeaves, DiskFull, Killed];
    /// What each does, and what is there once it is done.
    const REQUESTS: [(&str, &str); 3] = [("look a; set x 1", "x"), ("copy b; set y 1", "y"), ("act c; set z 1", "z")];

    /// The core, and beside it what the judge knows from the events alone.
    struct Seen {
        desk: Desk,
        window: Someone,
        agent: Someone,
        agent_is_here: bool,
        ids: [RequestId; 3],
        call: Count,
        /// Nothing has ended the wait of each yet.
        waits: [bool; 3],
        /// What did, if that wasn't what it waited for, or if the rest couldn't be done then. Only the first counts.
        why: [Option<ErrorCode>; 3],
        gone: bool,
        killed: bool,
        /// What it waited for came in time, and nothing stood in the way of the rest: it has to be done.
        in_time: [bool; 3],
        /// The one end that each was told of.
        ends: [Option<Final>; 3],
    }
    impl Seen {
        fn new() -> Self {
            let mut desk = Desk::new();
            let (mut window, mut agent) = (desk.window(), desk.agent(1, Level::Free));
            let ids = REQUESTS.map(|(script, _)| desk.runs(&mut agent, script));
            assert_eq!(desk.heard(&mut agent), [Pending, Pending, Pending]);
            let Called(call) = desk.answer(&mut window) else { panic!() };
            let (waits, ends) = ([true; 3], [const { None }; 3]);
            Self { desk, window, agent, agent_is_here: true, ids, call, waits, why: [None; 3], gone: false, killed: false, in_time: [false; 3], ends }
        }
        fn hears(&mut self) {
            if !self.agent_is_here {
                return;
            }
            for message in self.desk.hears(&mut self.agent) {
                match message {
                    // (the answer to a cancel, or to one that came too late)
                    CoreMessage::Result(ResultMessage { id, .. }) => assert!(!self.ids.contains(&id), "it was told already that it waits"),
                    CoreMessage::Finished(super::super::Finished { id, answer, .. }) => {
                        let n = self.ids.iter().position(|it| *it == id).expect("one of the three");
                        assert!(self.ends[n].replace(answer).is_none(), "it ended twice");
                    }
                    other => panic!("{other:?}"),
                }
            }
        }
        /// What this request waited for has come.
        fn came(&mut self, n: usize) {
            let is_full = self.desk.there.0.borrow().trouble.is_some();
            let stands_in_the_way = self.gone.then_some(ErrorCode::NotFound).or(is_full.then(|| full().code()));
            self.in_time[n] |= self.waits[n] && stands_in_the_way.is_none();
            self.ends(n, stands_in_the_way);
        }
        fn ends(&mut self, n: usize, why: Option<ErrorCode>) {
            if std::mem::take(&mut self.waits[n]) {
                self.why[n] = why;
            }
        }
        fn does(&mut self, then: Then) {
            let desk = &mut self.desk;
            let runs = |desk: &Desk, job: &str| desk.there.0.borrow().jobs.values().any(|it| format!("{it:?}").contains(job));
            match then {
                LookEnds if runs(desk, "Looks") => {
                    desk.works("Looks");
                    self.came(0);
                }
                ActEnds if runs(desk, "Acts") => {
                    desk.works("Acts");
                    self.came(2);
                }
                LookEnds | ActEnds => {}
                WindowAnswers => {
                    desk.answers(&self.window, self.call, done());
                    self.came(1);
                }
                CancelLook | CancelCall | CancelAct if !self.agent_is_here => {}
                CancelLook | CancelCall | CancelAct => {
                    let n = then as usize - CancelLook as usize;
                    desk.asks(&mut self.agent, RequestCancel { request: self.ids[n] });
                    if desk.there.0.borrow().trouble.is_some() {
                        return self.hears(); // (it was refused)
                    }
                    // (a worker that acts stops where it is, and can't tell how far that was)
                    self.ends(n, Some(if n < 2 { ErrorCode::Cancelled } else { ErrorCode::Interrupted }));
                }
                AllLate => {
                    desk.later(Duration::from_secs(60));
                    // (what acts can have been done)
                    [ErrorCode::Timeout, ErrorCode::Timeout, ErrorCode::Interrupted].into_iter().enumerate().for_each(|(n, why)| self.ends(n, Some(why)));
                }
                TargetGone => {
                    // (a disk that is full keeps this out of the model, too)
                    desk.does(|cx| cx.model.probe.set("gone", "1"));
                    self.gone |= row(desk, "gone").is_some();
                }
                WindowLeaves => {
                    desk.leaves(&self.window);
                    self.ends(1, Some(ErrorCode::NoWindow));
                }
                AgentLeaves => {
                    self.agent_is_here = !self.agent_is_here;
                    if self.agent_is_here { desk.comes_back(&mut self.agent) } else { desk.leaves(&self.agent) }
                }
                DiskFull => {
                    let mut world = desk.there.0.borrow_mut();
                    world.trouble = if world.trouble.is_some() { None } else { Some(full()) };
                }
                Killed => {
                    desk.restart(Ends::Killed);
                    desk.comes_back(&mut self.window);
                    desk.comes_back(&mut self.agent);
                    (self.waits, self.agent_is_here, self.killed) = ([false; 3], true, true);
                }
            }
            self.hears();
        }
    }

    fn holds(then: &[Then]) -> [&'static str; 3] {
        let mut seen = Seen::new();
        then.iter().for_each(|it| seen.does(*it));
        // Everything comes to an end by itself, once there is room and the agent is back.
        if !seen.agent_is_here {
            seen.does(AgentLeaves);
        }
        seen.desk.there.0.borrow_mut().trouble = None;
        [AllLate, LookEnds, ActEnds].into_iter().for_each(|it| seen.does(it));
        assert!(seen.desk.core.waits.of_requests().next().is_none(), "something waits for ever");
        let outcomes = seen.ids.map(|id| outcome(&mut seen.desk, &mut seen.agent, id));
        for (n, outcome) in outcomes.iter().enumerate() {
            let there = row(&seen.desk, REQUESTS[n].1).is_some();
            let refused = seen.ends[n].as_ref().map(|end| if let Final::Refused(it) = end { Some(it.refusal.code()) } else { None });
            let said = refused.map(|code| code.map_or("done", ErrorCode::as_str));
            let fits = match (*outcome, said) {
                ("done", Some("done")) => there,
                // it has its answer, and said so: nobody keeps it any longer
                ("unknown", Some("done")) => there && then.iter().any(|it| [AgentLeaves, Killed].contains(it)),
                ("unknown", Some(_)) => !there,
                ("refused" | "not run", Some(said)) => !there && said != "interrupted" && said != "done",
                // Only whoever was killed can owe somebody the end.
                ("done", None) => there && seen.killed,
                ("unknown" | "refused" | "not run", None) => !there && seen.killed,
                _ => false,
            };
            assert!(fits, "request {n} is {outcome}, was told {said:?}, and did something: {there}");
            assert!(!seen.in_time[n] || there, "what request {n} waited for came in time, and it wasn't done: {said:?}");
            // Two mistakes are known, and stay until a request is in one place while it lives: what only looked and comes after
            // a cancel is still taken, and a refusal that can't be stored is told as `disk_full`.
            let open = n == 0 && then.contains(&CancelLook) || n == 2 && said == Some("disk_full");
            assert!(open || refused.is_none_or(|code| code == seen.why[n]), "request {n} was told {said:?}, and it ended because of {:?}", seen.why[n]);
            assert!(open || !there || seen.in_time[n], "request {n} did something after it had ended because of {:?}", seen.why[n]);
            // What may have been done is never called undone.
            assert!(n != 2 || *outcome != "not run", "it had begun");
        }
        outcomes
    }

    /// How many things come between. (With 4 it takes half a minute, and is for whoever changes the engine.)
    const MOST: usize = 3;

    fn each(first: usize) {
        fn look(then: &mut Vec<Then>, ends: &mut std::collections::BTreeSet<(usize, &'static str)>) {
            let ended = std::panic::catch_unwind(|| holds(then)).unwrap_or_else(|_| panic!("in this order: {then:?}"));
            ends.extend(ended.into_iter().enumerate());
            for next in ALL {
                if then.len() < MOST {
                    then.push(next);
                    look(then, ends);
                    then.pop();
                }
            }
        }
        let mut ends = Default::default();
        ALL.into_iter().skip(first).step_by(4).for_each(|it| look(&mut vec![it], &mut ends));
        // It got to every end that there is.
        for end in [(0, "done"), (0, "not run"), (1, "done"), (1, "not run"), (2, "done"), (2, "unknown")] {
            assert!(ends.contains(&end), "{end:?} never came: {ends:?}");
        }
    }
    #[test]
    fn a() {
        each(0);
    }
    #[test]
    fn b() {
        each(1);
    }
    #[test]
    fn c() {
        each(2);
    }
    #[test]
    fn d() {
        each(3);
    }
}
