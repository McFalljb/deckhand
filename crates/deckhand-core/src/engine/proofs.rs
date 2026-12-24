//! The engine's own promises, from frame to frame. What a real domain does with it is proved beside that domain.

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
