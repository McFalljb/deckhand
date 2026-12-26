//! What is waited for, and the workers.

use deckhand_protocol::command::desk::Done as Did;

use super::*;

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
pub fn a_call_has_as_long_as_what_it_does_takes() {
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
pub fn whoever_gets_no_place_is_told_so() {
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

/// Writes down what it hears of its work. (In the store only if that is sure.)
#[derive(Debug, Clone, PartialEq)]
struct Tells;
impl Step for Tells {
    type Came = String;
    type Reply = Did;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<String, Refusal>) -> Outcome<Did> {
        let how = match came {
            Err(_) if cx.never_left() => "it never left",
            Err(_) => "nobody knows",
            Ok(_) => "done",
        };
        if how != "nobody knows" {
            cx.model.probe.set("told", how);
        }
        cx.model.probe.set_live("told", how);
        Ok(Did {}.into())
    }
}
impl Unasked for Tells {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.model.probe.row("unwanted").is_none()
    }
}
/// Whoever begins something hears whether it ever left. Once a worker has it, or if the store can't take what they make of it, nobody says so.
#[test]
fn a_step_hears_whether_its_work_ever_left() {
    /// Its place is free at once, or once another one is through.
    fn begun(is_free: bool) -> Desk {
        let (mut desk, places) = (Desk::new(), crate::limits::workers(io::Pool::Programs).0);
        let taken = if is_free { 0 } else { places };
        desk.does(|cx| (0..taken).for_each(|n| probe::begin(cx, &format!("n{n}."), "").unwrap()));
        desk.does(|cx| cx.begin(on::work(probe::Acts("it".into())), Tells).unwrap());
        desk
    }
    let told = |desk: Desk| desk.model().probe.live("told").map(String::from);
    let tells = |how: &str| Some(how.to_string());

    let mut desk = begun(true);
    desk.works("it");
    assert_eq!(told(desk), tells("done"));
    // Told to end, a worker says itself that it did, or it says nothing.
    for ends in [true, false] {
        let mut desk = begun(true);
        desk.later(Duration::from_secs(20));
        if ends {
            desk.works("it")
        } else {
            desk.later(crate::limits::CANCEL_WAIT)
        }
        assert_eq!(told(desk), tells("nobody knows"), "it ends: {ends}");
    }

    let mut desk = begun(false);
    desk.later(crate::limits::QUEUE_WAIT);
    assert_eq!(told(desk), tells("it never left"));
    for is_full in [false, true] {
        let mut desk = begun(false);
        desk.does(|cx| cx.model.probe.set("unwanted", "1"));
        desk.there.0.borrow_mut().trouble = is_full.then(full);
        desk.works("n0.");
        assert_eq!(told(desk), tells(if is_full { "nobody knows" } else { "it never left" }));
    }
}

/// One turn does `UNITS_PER_TURN_MAX` units. Whoever begins itself again and again costs the others that, and no more.
#[test]
pub fn what_never_ends_lets_the_others_go_on() {
    let mut desk = Desk::new();
    let mut agent = desk.agent(1, Level::Free);
    desk.does(|cx| (0..2).for_each(|_| probe::does(cx, "round")));
    desk.does(|cx| probe::does(cx, "round"));
    assert_eq!(desk.core.next_deadline(), Some(desk.core.io.now().mono), "it goes on at once");
    let waits = desk.core.life.with::<probe::Rest<String>>().next().unwrap().0;
    desk.runs(&mut agent, "set a 1; look x; set b 1");
    desk.works("x");
    desk.turn(Event::Deadline);
    assert_eq!((desk.heard(&mut agent), row(&desk, "b").as_deref()), (vec![Pending, finished(Done)], Some("1")));
    let units = desk.core.life.with::<probe::Rest<String>>().next().unwrap().0 - waits;
    assert!((1..=3 * crate::limits::UNITS_PER_TURN_MAX as u64 + 9).contains(&units), "{units} in three turns");
}

/// The place of a job that was given up is free once it has really ended, and its late result is nobody's.
#[test]
pub fn a_job_is_cancelled_and_its_place_is_its_own_until_it_ends() {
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
    assert_eq!(desk.there.0.borrow().files.get("/w/b.md").as_deref(), Some(&b"more"[..]));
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
pub fn work_that_nobody_asked_for_is_done_once_and_a_failing_disk_doesnt_make_it_spin() {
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
    let count = |desk: &Desk, pool| desk.core.life.queued(pool).count();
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
        let token = question.told(&See { model: &desk.core.model, who: &window.welcome.caller, client: None }).token.unwrap();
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

/// A domain does something in a job of its own, for whoever waits for the end of that. It leaves only if they still want it and may
/// have it. Once it has left it goes to its end, and the domain knows whether anybody waits for that, and whether the worker is
/// still at it.
#[test]
fn what_a_domain_does_for_somebody_leaves_only_if_they_still_may_have_it() {
    let places = crate::limits::workers(io::Pool::Programs).0;
    let live = |desk: &Desk, key: &str| desk.core.model.probe.live(key).map(String::from);
    let is_at_work = |desk: &mut Desk| {
        let mut is = false;
        desk.does(|cx| is = cx.is_at_work(|step: &probe::Part| step.0 == "x"));
        is
    };
    // While it waits for its place, somebody changes their mind, or it isn't theirs any more.
    for (what, code) in [("nothing", None), ("cancel", Some(ErrorCode::Cancelled)), ("gone", Some(ErrorCode::NotFound)), ("hangs up", None)] {
        let mut desk = Desk::new();
        let mut agent = desk.agent(1, Level::Free);
        desk.does(|cx| (0..places).for_each(|n| probe::begin(cx, &format!("before{n}."), "").unwrap()));
        let id = desk.runs(&mut agent, "part x; set a 1");
        assert_eq!(desk.answer(&mut agent), Pending);
        match what {
            "cancel" => _ = desk.asks(&mut agent, RequestCancel { request: id }),
            "gone" => desk.does(|cx| cx.model.probe.set("gone", "x")),
            "hangs up" => desk.hangs_up(&agent),
            _ => {}
        }
        desk.works("before0.");
        assert_eq!(desk.is_at_work("Acts(\"x\")"), code.is_none(), "{what}");
        if let Some(code) = code {
            assert!(desk.heard(&mut agent).contains(&finished(Refused(code))), "{what}");
            assert_eq!(live(&desk, "x"), Some(format!("{}, awaited: {}", if what == "gone" { "not_found" } else { "cancelled" }, what == "gone")));
        } else {
            assert!(is_at_work(&mut desk));
            desk.works("Acts(\"x\")");
            assert_eq!((live(&desk, "x").as_deref(), row(&desk, "a").as_deref(), is_at_work(&mut desk)), (Some("done, awaited: true"), Some("1"), false), "{what}");
        }
    }
    // It has left, and nobody wants it any more: they hear that at once, and it goes on to its end.
    let mut desk = Desk::new();
    let mut agent = desk.agent(1, Level::Free);
    let id = desk.runs(&mut agent, "part x; set a 1");
    desk.asks(&mut agent, RequestCancel { request: id });
    assert_eq!(desk.heard(&mut agent), [Pending, Done, finished(Refused(ErrorCode::Cancelled))]);
    assert!(is_at_work(&mut desk) && desk.there.0.borrow().cancelled.is_empty());
    desk.works("Acts(\"x\")");
    assert_eq!((live(&desk, "x").as_deref(), row(&desk, "a")), (Some("done, awaited: false"), None));
    // A worker that hangs isn't gone because nobody waits for it any more.
    desk.runs(&mut agent, "part x; set a 1");
    desk.later(Duration::from_secs(25));
    assert_eq!((live(&desk, "x").as_deref(), is_at_work(&mut desk)), (Some("interrupted, awaited: true"), true));
    desk.works("Acts(\"x\")");
    assert_eq!((row(&desk, "a"), is_at_work(&mut desk)), (None, false));
}

/// Whoever only watches hears how it ends. But it isn't done for them: it never starts once nobody else wants it or may have it, and what
/// they hear if they may no more themselves isn't that they did something.
#[test]
fn whoever_only_watches_keeps_nothing_alive() {
    let live = |desk: &Desk| desk.core.model.probe.live("x").map(String::from);
    for (what, code) in [("nothing", None), ("cancel", Some("cancelled")), ("gone.a", Some("not_found")), ("gone.b", None)] {
        let mut desk = Desk::new();
        let (mut agent, mut other) = (desk.agent(1, Level::Free), desk.agent(2, Level::Free));
        desk.does(|cx| (0..crate::limits::workers(io::Pool::Programs).0).for_each(|n| probe::begin(cx, &format!("before{n}."), "").unwrap()));
        let id = desk.runs(&mut agent, "of a; part x; set a 1");
        desk.runs(&mut other, "of b; watch x; set b 1 or set b WHY");
        match what {
            "cancel" => _ = desk.asks(&mut agent, RequestCancel { request: id }),
            "nothing" => {}
            gone => desk.does(|cx| cx.model.probe.set(gone, "x")),
        }
        desk.works("before0.");
        assert_eq!(desk.is_at_work("Acts(\"x\")"), code.is_none(), "{what}");
        if code.is_none() {
            desk.works("Acts(\"x\")");
        }
        let awaited = what != "cancel";
        assert_eq!(live(&desk), Some(format!("{}, awaited: {awaited}", code.unwrap_or("done"))), "{what}");
        assert_eq!(row(&desk, "a").as_deref(), code.is_none().then_some("1"), "{what}");
        assert_eq!(row(&desk, "b").as_deref(), if what == "gone.b" { None } else { Some(code.unwrap_or("1")) }, "{what}");
        let refused = finished(Refused(ErrorCode::NotFound));
        assert_eq!(desk.heard(&mut other).contains(&refused), what == "gone.b", "{what}");
    }
}

/// A command can take away the very thing that it is about. If its domain knows that, its next step goes on all the same, and no new
/// command does.
#[test]
fn what_a_command_took_away_itself_doesnt_end_it() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.runs(&mut window, "set gone once begun; look x; set a 1");
    desk.works("Looks");
    assert_eq!((desk.heard(&mut window), row(&desk, "a").as_deref()), (vec![Pending, finished(Done)], Some("1")));
    desk.runs(&mut window, "set a 2");
    assert_eq!((desk.answer(&mut window), row(&desk, "a").as_deref()), (Refused(ErrorCode::NotFound), Some("1")));
    // (without that word it ends, whoever took it away)
    desk.does(|cx| cx.model.probe.unset("gone"));
    desk.runs(&mut window, "set gone 1; look x; set a 2");
    assert_eq!((desk.heard(&mut window), row(&desk, "a").as_deref()), (vec![Pending, finished(Refused(ErrorCode::Interrupted))], Some("1")));
}

/// The request that has it done was told that it waits. That says nothing of the command: at its own first look it hasn't begun.
#[test]
fn a_stored_command_has_a_first_look_of_its_own() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.does(|cx| cx.model.probe.set("gone.child", "once begun"));

    desk.runs(&mut window, "do (of child; set ran yes)");
    assert_eq!(row(&desk, "ran"), None);
    assert_eq!(desk.heard(&mut window), [Pending, finished(Refused(ErrorCode::NotFound))]);
}
