//! One turn: what is done together, in which order it leaves, and what a mistake costs.

use super::*;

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

    // Nobody waits for this one, so it says what to do then. It has to know that the job was done: else it would begin it again.
    desk.there.0.borrow_mut().trouble = None;
    desk.does(|cx| probe::begin(cx, "y", "set a 1 or live why WHY").unwrap());
    desk.there.0.borrow_mut().trouble = Some(full());
    desk.works("y");
    assert_eq!((row(&desk, "a"), desk.core.model[Probe].live("why")), (None, Some("interrupted")));
}

/// Something has happened, and with a full disk the window isn't called for it. Whoever wanted that hears so at once.
#[test]
fn a_call_that_may_not_leave_is_refused() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.there.0.borrow_mut().trouble = Some(full());
    desk.happens(|cx| {
        cx.model[Probe].set("a", "1");
        probe::begin_to_open(cx, "https://a.example", "live why none or live why WHY").unwrap();
    });
    let is_called = desk.hears(&mut window).iter().any(|it| matches!(it, CoreMessage::Call(_)));
    assert_eq!((is_called, desk.core.model[Probe].live("why")), (false, Some("disk_full")));
}

/// It is said, and the store has it as soon as it can be written again, whether anybody does something or not.
#[test]
fn an_answer_that_couldnt_be_stored_is_stored_later() {
    for (later, ends, end) in [(0, Ends::Killed, "unknown"), (5, Ends::Killed, "refused"), (5, Ends::PowerCut, "unknown")] {
        let mut desk = Desk::new();
        let mut window = desk.window();
        let id = desk.runs(&mut window, "set b 1; look x; refuse no");
        desk.there.0.borrow_mut().trouble = Some(full());
        desk.works("x");
        assert_eq!(desk.heard(&mut window), [Pending, finished(Refused(ErrorCode::NotNow))]);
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
