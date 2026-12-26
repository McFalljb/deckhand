//! When a core ends that nothing went wrong in, and what it says before.

use deckhand_holder_wire::{ChildKey, message::Leave};
use deckhand_protocol::{
    caller::Caller,
    command::{
        desk::{DocDecision, RequestCancel, SettingSet, UnsavedFate},
        files::{DiskHasNothing, OnDisk},
    },
    id::{DocId, TabId},
    message::{Call, CallWhat, Ping},
    settings::Setting,
};

use super::*;
use crate::{
    docs,
    engine::{ends, testing::holder::Asked},
    launch,
};

const MINUTE: Duration = Duration::from_secs(60);

/// What it is needed for, each by itself: it doesn't end while that lasts, and ten minutes after it.
#[test]
pub fn a_core_that_nobody_needs_ends_after_ten_minutes_without_a_break() {
    type Does = fn(&mut Desk);
    let window: Does = |desk| _ = desk.window();
    let request: Does = |desk| {
        // (whoever asked has hung up, and the user can still say yes: for an hour)
        desk.does(|cx| cx.model.probe.set("lost", "x"));
        let mut agent = desk.agent(1, Level::Free);
        desk.runs(&mut agent, "set a 1");
        desk.hangs_up(&agent);
    };
    let program: Does = |desk| {
        desk.attaches();
        desk.does(|cx| {
            launch::users_environment(cx, [("HOME".to_string(), HOME.to_string())].into());
            probe::launch(cx, "child.1", launch::LaunchPlan { speaks: None, ..probe::plan(launch::Speaker::Script) }).unwrap();
        });
        // (nobody can ask the holder now, and it may live on)
        desk.cuts(1);
    };
    let owed: Does = |desk| {
        desk.there.0.borrow_mut().trouble = Some(full());
        desk.happens(|cx| cx.model.probe.set("a", "1"));
    };
    let text: Does = |desk| {
        desk.does(|cx| cx.model.docs.put(DocId::here(1), Place::new("/w/a.md").unwrap(), "text", 3, OnDisk::Nothing(DiskHasNothing {}), TabId::here(1)));
    };
    let of_a_domain: Does = Desk::is_needed;
    let ends: [(&str, Does, Does); 6] = [
        ("a client", window, |desk| {
            let link = desk.model().engine.window().unwrap();
            desk.turn(Event::Closed { link, by_them: true });
        }),
        ("a request", request, |desk| desk.does(|cx| cx.model.probe.set("gone", "x"))),
        ("a program", program, |desk| {
            desk.holder_dies();
            desk.attaches();
        }),
        ("what isn't stored", owed, |desk| desk.there.0.borrow_mut().trouble = None),
        ("text that isn't saved", text, |desk| {
            desk.does(|cx| docs::save(cx, DocId::here(1)).unwrap());
            desk.works("Save");
        }),
        ("a domain", of_a_domain, |desk| desk.does(|cx| cx.model.probe.unset("awake"))),
    ];
    for (what, begins, is_over) in ends {
        let mut desk = Desk::new();
        desk.later(REST - MINUTE);
        begins(&mut desk);
        (0..50).for_each(|_| desk.later(MINUTE));
        assert_eq!(desk.core.ending(), None, "{what}");
        is_over(&mut desk);
        desk.later(REST - Duration::from_secs(1));
        assert_eq!(desk.core.ending(), None, "{what}: not without a break");
        desk.later(Duration::from_secs(6)); // (what is owed waits 5 s for the disk)
        assert_eq!(desk.core.ending(), Some(Ending::Rest), "{what}");
        assert!(desk.core.next_deadline().is_none(), "{what}: it is said once");
    }
}
/// Of a program that no holder will ever say anything of, a core can only wait for the user. It does nothing meanwhile, and rests. Nor
/// does it with a record that only a newer one can read.
#[test]
fn what_nobody_will_ever_know_keeps_no_core() {
    let mut desk = Desk::new();
    desk.attaches();
    let mut child = None;
    desk.does(|cx| {
        launch::users_environment(cx, [("HOME".to_string(), HOME.to_string())].into());
        let plan = launch::LaunchPlan { speaks: None, ..probe::plan(launch::Speaker::Script) };
        child = Some(probe::launch(cx, "child.1", plan).unwrap());
    });
    desk.does(|cx| _ = probe::closes(cx, "child.1"));
    desk.there.0.borrow_mut().store.insert(("starts".into(), "5".into()), r#"{"new":1}"#.into());
    desk.restart(Ends::Killed);
    desk.there.0.borrow_mut().holder.dies();
    desk.attaches();
    for child in [child.unwrap(), ChildKey::new(5).unwrap()] {
        assert_eq!(launch::may_run(desk.model(), child), launch::MayRun::NobodyKnows);
    }
    let begun = desk.there.0.borrow().trail.len();
    desk.later(REST - Duration::from_secs(1));
    assert_eq!((desk.core.ending(), desk.there.0.borrow().trail.len()), (None, begun));
    desk.later(Duration::from_secs(1));
    assert_eq!(desk.core.ending(), Some(Ending::Rest));
}

/// Whoever has asked hears that it is done, and then the window is told to close. Nobody else hears a word, and with a signal
/// nobody does: whoever loses a link comes back.
#[test]
fn each_end_is_told_to_those_it_is_for() {
    for how in [Ending::Quit, Ending::StopAll, Ending::Signal, Ending::Successor] {
        let mut desk = Desk::new();
        let (mut window, mut agent) = (desk.window(), desk.agent(1, Level::Free));
        desk.runs(&mut agent, "wait");
        desk.heard(&mut agent);
        desk.runs(&mut window, "set a 1");
        desk.core.end(how);
        desk.core.check();
        assert_eq!(desk.core.ending(), Some(how));
        let closes = |message: &CoreMessage| matches!(message, CoreMessage::Call(Call { what: CallWhat::CloseWindow(_), .. }));
        let said = desk.hears(&mut window);
        assert_eq!((said.len(), said.iter().position(closes)), if matches!(how, Ending::Quit | Ending::StopAll) { (2, Some(1)) } else { (1, None) }, "{how:?}: {said:?}");
        assert_eq!(desk.hears(&mut agent), [], "{how:?}");
    }
}

/// What comes in the same round after that. Whoever asks for something hears nothing, and the next core says that none of it ran.
/// What has happened counts, and whoever waited for it is told.
#[test]
fn an_end_is_an_end() {
    let mut desk = Desk::new();
    let (mut window, mut agent) = (desk.window(), desk.agent(1, Level::Free));
    desk.attaches();
    let mut child = None;
    desk.does(|cx| {
        launch::users_environment(cx, [("HOME".to_string(), HOME.to_string())].into());
        child = Some(probe::launch(cx, "child.1", launch::LaunchPlan { speaks: None, ..probe::plan(launch::Speaker::Script) }).unwrap());
    });
    desk.holder(|holder| holder.reads_all());
    desk.holder(|holder| vec![holder.starts(child.unwrap())]);
    let acts = desk.runs(&mut agent, "act x; set a 1");
    assert_eq!(desk.heard(&mut agent), [Pending]);
    desk.does(|cx| {
        cx.model.probe.set("due", "set b 1");
        cx.caller = &Caller::UserHere {};
        ends::quit(cx, &[]).unwrap();
    });

    desk.turn(Event::Deadline);
    assert_eq!(row(&desk, "b"), None, "nothing is begun");
    let too_late = desk.runs(&mut window, "set c 1");
    desk.says(&window, &ClientMessage::Ping(Ping { n: 1.into() }));
    assert_eq!((desk.hears(&mut window), row(&desk, "c")), (vec![], None));
    let another = desk.connects(&a_browser().0);
    assert!(desk.model().engine.links.get(&another).is_none(), "nobody new comes in");

    desk.works("x");
    assert_eq!((desk.heard(&mut agent), row(&desk, "a").as_deref()), (vec![finished(Done)], Some("1")));
    desk.holder(|holder| vec![holder.ends(child.unwrap(), Some(0))]);
    assert_eq!(row(&desk, "child.1"), None, "it has ended");
    desk.leaves(&agent);
    assert!(desk.model().engine.links.get(&agent.link).is_none());
    assert_eq!(desk.core.ending(), Some(Ending::Quit));

    desk.restart(Ends::Killed);
    desk.comes_back(&mut agent);
    desk.comes_back(&mut window);
    assert_eq!((outcome(&mut desk, &mut agent, acts), outcome(&mut desk, &mut window, too_late)), ("done", "not run"));
    assert_eq!(row(&desk, "a").as_deref(), Some("1"));
}

/// The two commands' own part. It says nothing of a document that isn't saved only if the user has let go of that very text.
#[test]
fn nothing_that_isnt_saved_goes_with_a_quit() {
    let (doc, tab) = (DocId::here(1), TabId::here(1));
    type By = fn(&mut Cx<'_>, &[DocDecision]) -> Result<(), Refusal>;
    // (both are the user's, and only they give up what somebody else wrote)
    let asks = |cx: &mut Cx<'_>, by: By, decided: &[DocDecision]| {
        cx.caller = &Caller::UserHere {};
        by(cx, decided)
    };
    for (by, leave) in [(ends::quit as By, Leave::Stay), (ends::stop_all, Leave::EndAll)] {
        let mut desk = Desk::new();
        desk.does(|cx| {
            cx.model.workspace.allow(Place::new("/w").unwrap(), true, false);
            cx.model.docs.put(doc, Place::new("/w/a.md").unwrap(), "text", 3, OnDisk::Nothing(DiskHasNothing {}), tab);
        });
        let decided = |rev: u32, then| vec![DocDecision { doc, rev: rev.into(), then }];
        for not_enough in [vec![], decided(2, UnsavedFate::Discard), decided(3, UnsavedFate::Save)] {
            desk.does(|cx| assert_eq!(asks(cx, by, &not_enough).unwrap_err().code(), ErrorCode::UnsavedChanges, "{not_enough:?}"));
        }
        assert_eq!(desk.core.ending(), None);
        desk.does(|cx| asks(cx, by, &decided(3, UnsavedFate::Discard)).unwrap());
        assert_eq!(desk.core.ending().map(Ending::leave), Some(Some(leave)));
    }
}

/// It isn't only said that the disk is full: what has happened is stored as soon as it can be, at the very end too. If it can't be,
/// no program is let go of for that. And a signal says in the log what isn't saved.
#[test]
fn what_is_owed_is_paid_before_the_end() {
    for is_full in [false, true] {
        let mut desk = Desk::new();
        desk.window();
        desk.attaches();
        desk.does(|cx| {
            launch::users_environment(cx, [("HOME".to_string(), HOME.to_string())].into());
            probe::launch(cx, "child.1", launch::LaunchPlan { speaks: None, ..probe::plan(launch::Speaker::Script) }).unwrap();
        });
        desk.does(|cx| cx.model.docs.put(DocId::here(1), Place::new("/w/a.md").unwrap(), "text", 3, OnDisk::Nothing(DiskHasNothing {}), TabId::here(1)));
        desk.there.0.borrow_mut().trouble = Some(full());
        desk.happens(|cx| cx.model.probe.set("a", "1"));
        if !is_full {
            desk.there.0.borrow_mut().trouble = None;
        }
        desk.core.end(Ending::Signal);
        let world = desk.there.0.borrow();
        assert_eq!(world.store.contains_key(&("probe".into(), "\"a\"".into())), !is_full);
        assert!(!world.holder.asked.iter().chain(&world.holder.on_its_way()).any(|asked| matches!(asked, Asked::Release(_))));
        assert_eq!(world.notes.iter().filter(|note| note.contains("can't be stored")).count(), usize::from(is_full));
        assert!(world.notes.iter().any(|note| note.contains("1 documents") && note.contains("its window hasn't sent")), "{:?}", world.notes);
    }
}

/// What another version waits for that is to take over, and that whoever asked for work hears why that was cut short.
#[test]
fn another_version_waits_for_text_and_work() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let stands = |desk: &Desk| (desk.core.has_unsaved(), desk.core.is_at_work());
    desk.runs(&mut window, "look a");
    desk.runs(&mut window, "wait");
    assert_eq!(stands(&desk), (false, false), "nothing is lost with those");
    desk.does(|cx| cx.model.docs.put(DocId::here(1), Place::new("/w/a.md").unwrap(), "text", 3, OnDisk::Nothing(DiskHasNothing {}), TabId::here(1)));
    assert_eq!(stands(&desk), (true, false));
    desk.heard(&mut window);
    // (as many as run at once, and one that waits for its turn)
    let places = crate::limits::workers(crate::engine::io::Pool::Programs).0;
    (0..=places).for_each(|n| _ = desk.runs(&mut window, &format!("act x{n}; set a{n} 1")));
    desk.heard(&mut window);
    assert_eq!(stands(&desk), (true, true));
    desk.core.interrupts_work();
    desk.turn(Event::Deadline);
    assert_eq!(desk.heard(&mut window), [finished(Refused(ErrorCode::Interrupted))], "that one never began");
    assert_eq!(stands(&desk), (true, true));
    // One had done it in time. The others only say that they were cancelled, as jobs do that heard it
    desk.works_in(slot(&desk, "x0"), true);
    assert_eq!((desk.heard(&mut window), row(&desk, "a0").as_deref()), (vec![finished(Done)], Some("1")));
    for n in 1..places {
        let slot = slot(&desk, &format!("x{n}"));
        desk.there.0.borrow_mut().jobs.remove(&slot);
        desk.turn(Event::Done { slot, made: Err(Refusal::new(ErrorCode::Cancelled, "It was stopped.")) });
        assert_eq!(desk.heard(&mut window), [finished(Refused(ErrorCode::Interrupted))]);
    }
    assert_eq!(stands(&desk), (true, false));
}
/// Whoever was told to end has its time to say how far it was, also if another version waits by then. What has begun later is told, too.
#[test]
fn giving_way_doesnt_cancel_an_acting_job_twice() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let id = desk.runs(&mut window, "act x; set a 1");
    desk.asks(&mut window, RequestCancel { request: id });
    desk.runs(&mut window, "act y; set b 1");
    desk.heard(&mut window);
    (0..2).for_each(|_| desk.core.interrupts_work());
    desk.turn(Event::Deadline);
    assert_eq!((desk.heard(&mut window), desk.there.0.borrow().cancelled.len()), (vec![], 2));
    desk.works_in(slot(&desk, "x"), true);
    assert_eq!((desk.heard(&mut window), row(&desk, "a").as_deref()), (vec![finished(Done)], Some("1")));
}
/// The disk is full: the next core wouldn't know of what has happened.
#[test]
fn an_unpaid_change_is_not_a_quiet_moment() {
    let mut desk = Desk::new();
    desk.there.0.borrow_mut().trouble = Some(full());
    desk.happens(|cx| cx.model.probe.set("owed", "1"));
    assert!(desk.core.is_at_work());
    desk.there.0.borrow_mut().trouble = None;
    desk.later(Duration::from_secs(6));
    assert_eq!((desk.core.is_at_work(), row(&desk, "owed").as_deref()), (false, Some("1")));
}
fn slot(desk: &Desk, job: &str) -> crate::engine::io::Slot {
    let world = desk.there.0.borrow();
    *world.jobs.iter().find(|(_, it)| format!("{it:?}").contains(job)).expect("it runs").0
}

/// While a version is on trial it can crash, and nothing may be lost with that. Whether the user wants anything kept is told once it
/// has worked, and also which version didn't.
#[test]
fn what_runs_is_kept_while_a_version_is_on_trial() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.asks(&mut window, SettingSet { setting: Setting::KeepSessions(false) });
    desk.core.knows_of_versions(true, None);
    let told = |desk: &Desk| desk.there.0.borrow().holder.keeps.clone();
    desk.attaches();
    for keeps in [true, false] {
        desk.asks(&mut window, SettingSet { setting: Setting::KeepSessions(keeps) });
    }
    assert_eq!(told(&desk), [true; 3]);
    desk.core.knows_of_versions(true, None);
    assert_eq!(told(&desk), [true; 3], "it knows that");
    let failed = Some(Line::cleaned("2.0.0"));
    desk.core.knows_of_versions(false, failed.clone());
    assert_eq!((told(&desk), &desk.model().engine.setup().failed_version), (vec![true, true, true, false], &failed));
}

/// The user's choice is stored, shown, and said to the holder: when it changes, and first of all on each link.
#[test]
fn whether_programs_go_on_is_told_to_every_holder() {
    let set = |keeps| SettingSet { setting: Setting::KeepSessions(keeps) };
    let mut desk = Desk::new();
    let mut window = desk.window();
    let told = |desk: &Desk| desk.there.0.borrow().holder.keeps.clone();
    desk.asks(&mut window, set(false));
    assert_eq!((desk.answer(&mut window), told(&desk)), (Done, vec![]), "nobody is there");
    desk.attaches();
    assert_eq!(told(&desk), [false]);
    // (what is so already isn't said again)
    for keeps in [false, true, true, false] {
        desk.asks(&mut window, set(keeps));
        assert_eq!((desk.answer(&mut window), desk.model().settings.keeps_sessions()), (Done, keeps));
    }
    assert_eq!(told(&desk), [false, true, false]);
    // It is changed for good, or it isn't.
    desk.there.0.borrow_mut().trouble = Some(full());
    desk.asks(&mut window, set(true));
    assert_eq!((desk.answer(&mut window), told(&desk).len()), (Refused(ErrorCode::DiskFull), 3));
    desk.there.0.borrow_mut().trouble = None;
    desk.restart(Ends::Killed);
    desk.attaches();
    assert_eq!(told(&desk), [false]);
    // Another setting is nothing to the holder.
    let mut window = desk.window();
    desk.asks(&mut window, SettingSet { setting: Setting::DimPanes(false) });
    assert_eq!((desk.answer(&mut window), told(&desk)), (Done, vec![false]));
}

/// The holder was told of every commit. So a store that has fewer than it knows of, or that is another one, was put back, whatever
/// the store itself says; and then nobody is told of a request that it doesn't know that it never ran.
#[test]
fn a_store_that_was_put_back_is_known_by_what_the_holder_was_told() {
    use io::Marked as T;
    let mut desk = Desk::new();
    desk.does(|cx| cx.model.probe.set("a", "1"));
    let (epoch, revision) = (desk.core.model.engine.epoch(), desk.there.0.borrow().revision);
    let mark = |epoch, revision| T::Last(Mark { epoch, revision });
    assert_eq!(T::read(Mark { epoch, revision }.text().as_bytes()), mark(epoch, revision));
    let other = StoreEpoch(epoch.0 ^ 1);
    let cases = [
        (T::read(b""), false),
        (mark(epoch, revision), false),
        // (the last core was killed before it could say it)
        (mark(epoch, revision - 1), false),
        (mark(epoch, revision + 1), true),
        (mark(other, revision), true),
        (mark(other, 1), true),
        (T::Unknown, true),
        (T::read(b"of a later core"), true),
        (T::read(&[0xff]), true),
    ];
    let before = desk.there.0.borrow().store.clone();
    for (told, may_lack) in cases {
        {
            let mut world = desk.there.0.borrow_mut();
            (world.store, world.revision, world.marked_before) = (before.clone(), revision, told);
        }
        desk.restart(Ends::Killed);
        assert_eq!(desk.core.model.engine.epoch() != epoch, may_lack, "{told:?}");
    }
    // Nothing is there any more, and the holder knows that something was.
    assert!(T::Unknown.knows_of_more(None) && mark(epoch, 1).knows_of_more(None) && !T::Nothing.knows_of_more(None));
}
