//! The one end of each request, and who comes back for it.

use super::*;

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
    let [CoreMessage::Finished(crate::engine::Finished { needs, .. })] = desk.hears(&mut window)[..] else { panic!() };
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
        assert_eq!(desk.core.life.requests().count(), usize::from(end == "running"), "{script}");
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
    assert_eq!(desk.core.life.requests().count(), 2);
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
pub fn of_too_many_that_are_away_the_first_goes() {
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
pub fn nothing_is_kept_of_a_client_that_doesnt_come_back() {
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
    assert!(desk.core.model.engine.requests.is_empty() && desk.core.life.requests().next().is_none());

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
