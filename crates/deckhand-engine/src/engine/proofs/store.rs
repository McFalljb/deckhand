//! What is in the store when a core begins.

use super::*;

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
    assert!(testing::start(&there, setup(), &CAST).is_err());
    // (or its own row is one that this core doesn't know)
    let newer = There::default();
    newer.0.borrow_mut().store.insert(("store".into(), "null".into()), "{\"new\":1}".into());
    assert!(testing::start(&newer, setup(), &CAST).is_err());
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
    assert_eq!((desk.core.model[Probe].loose("screen"), row(&desk, "a").as_deref()), (Some("x"), Some("1")));
    desk.there.0.borrow_mut().trouble = None;
    desk.hears(&mut window);
    assert!(quietly(&mut desk, &window, "loose screen y").0, "a mistake of whoever wrote it");
}

/// What takes something away from somebody is on the drive before they are told. Any other change can be lost with the power.
#[test]
fn a_power_cut_gives_nothing_back() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let trail = |desk: &Desk| std::mem::take(&mut desk.there.0.borrow_mut().trail);
    for (script, how) in [("set a 1", "commit Crash"), ("set b 1; lasts", "commit PowerCut")] {
        trail(&desk);
        desk.runs(&mut window, script);
        assert_eq!(trail(&desk).iter().take(2).map(|it| &**it).collect::<Vec<_>>(), [how, &format!("result {}", window.link.0)], "{script}");
        assert_eq!(desk.answer(&mut window), Done);
    }
    desk.runs(&mut window, "set b 2");
    desk.restart(Ends::PowerCut);
    assert_eq!((row(&desk, "a").as_deref(), row(&desk, "b").as_deref()), (Some("1"), Some("1")));
}
/// What a newer core wrote of a client's requests says enough for all of them: nobody can tell. So once it isn't waited for any more, all
/// that was kept for it goes, and what can't be read stays as it is.
#[test]
fn a_client_of_which_something_cant_be_read_is_forgotten_like_any_other() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let kept = |desk: &Desk| desk.there.0.borrow().store.keys().filter(|(table, _)| table == "requests").count();
    desk.runs(&mut window, "set b 1");
    assert_eq!((desk.answer(&mut window), kept(&desk)), (Done, 1));
    let key = ("let_go".to_string(), window.run.to_string());
    desk.there.0.borrow_mut().store.insert(key.clone(), "{\"of_later\":1}".into());
    desk.restart(Ends::Killed);
    desk.is_needed();
    desk.later(crate::limits::CLIENT_WAIT + Duration::from_secs(1));
    assert_eq!((kept(&desk), desk.there.0.borrow().store[&key].as_str()), (0, "{\"of_later\":1}"));
}

/// The same of every domain's tables: `deckhand-core`, where all of them are.
#[test]
fn no_change_is_missed_whichever_table_it_is_in() {
    let mut desk = Desk::new();
    desk.core.news(None, |cx| probe::does(cx, "loose screen x; set a 1; live b 2")).unwrap();
    assert_eq!(desk.core.model.follows_each_change(), ["probe"]);
}

/// What is only in the store is there with its unit, or not at all, whatever becomes of that: in every order of five things. A unit writes a
/// row that is in memory, too, so the two always say the same.
#[test]
fn a_far_row_is_there_with_its_unit_or_not_at_all() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Then {
        Done,
        /// And it is on the drive.
        Lasts,
        Refused,
        /// The disk is full, and somebody wanted it.
        Full,
        /// The same, and it has happened.
        Owed,
        Ends(Ends),
    }
    const ALL: [Then; 7] = [Then::Done, Then::Lasts, Then::Refused, Then::Full, Then::Owed, Then::Ends(Ends::Killed), Then::Ends(Ends::PowerCut)];
    const LONG: u32 = 4;
    fn there(cx: &Cx<'_>) -> [Option<String>; 2] {
        [Probe::read_far(cx, "a").unwrap(), cx.model[Probe].row("a").map(String::from)]
    }
    let mut lost = 0;
    for nth in 0..ALL.len().pow(LONG) {
        let order: Vec<_> = (0..LONG).map(|at| ALL[nth / ALL.len().pow(at) % ALL.len()]).collect();
        let mut desk = Desk::new();
        // What it says, the store has, and the drive.
        let [mut now, mut stored, mut on_drive] = [const { None::<usize> }; 3];
        for (n, then) in order.iter().enumerate() {
            let is_full = matches!(then, Then::Full | Then::Owed);
            desk.there.0.borrow_mut().trouble = is_full.then(full);
            let write = |cx: &mut Cx<'_>| {
                // (each other time it goes)
                let row = (n % 2 == 0).then(|| n.to_string());
                match &row {
                    Some(row) => cx.model[Probe].far().insert("a".into(), row.clone()),
                    None => cx.model[Probe].far().remove("a".into()),
                }
                if let Some(row) = &row {
                    cx.model[Probe].set("a", row)
                } else {
                    cx.model[Probe].unset("a")
                }
                assert_eq!(there(cx), [row.clone(), row], "a unit reads what it has written");
            };
            let is_there = (n % 2 == 0).then_some(n);
            match then {
                Then::Done | Then::Lasts => {
                    desk.does(|cx| {
                        write(cx);
                        if *then == Then::Lasts {
                            cx.lasts();
                        }
                    });
                    (now, stored) = (is_there, is_there);
                    on_drive = if *then == Then::Lasts { is_there } else { on_drive };
                }
                Then::Refused | Then::Full => {
                    let refused = desk.tries(|cx| {
                        write(cx);
                        if *then == Then::Full { Ok(()) } else { Err(full()) }
                    });
                    assert_eq!(refused.is_ok(), *then == Then::Full, "what the unit itself said");
                }
                Then::Owed => {
                    desk.happens(write);
                    now = is_there;
                }
                Then::Ends(how) => {
                    lost += usize::from(now != stored || *how == Ends::PowerCut && stored != on_drive);
                    desk.restart(*how);
                    stored = if *how == Ends::PowerCut { on_drive } else { stored };
                    now = stored;
                }
            }
            desk.there.0.borrow_mut().trouble = None;
            desk.does(|cx| assert_eq!(there(cx), [now.map(|n| n.to_string()), now.map(|n| n.to_string())], "{order:?}, {n}"));
        }
    }
    assert!(lost > 100, "{lost}");
}

/// Whoever took that for *nothing there* would write over it. The core goes on, and reads it once it can.
#[test]
fn a_far_row_that_cant_be_read_is_said_to_be_that() {
    let mut desk = Desk::new();
    desk.does(|cx| cx.model[Probe].far().insert("a".into(), "1".into()));
    desk.there.0.borrow_mut().store.insert(("far/probe".into(), "\"b\"".into()), "{\"new\":1}".into());
    desk.restart(Ends::Killed);
    assert!(desk.there.0.borrow().notes.is_empty(), "the start doesn't look");
    let reads = |desk: &mut Desk, key: &str| desk.tries(|cx| Probe::read_far(cx, key)).map_err(|why| why.code());
    assert_eq!([reads(&mut desk, "a"), reads(&mut desk, "b"), reads(&mut desk, "c")], [Ok(Some("1".into())), Err(ErrorCode::CoreOutdated), Ok(None)]);
    desk.there.0.borrow_mut().is_broken = true;
    assert_eq!([reads(&mut desk, "a"), reads(&mut desk, "c")], [Err(ErrorCode::NoAccess), Err(ErrorCode::NoAccess)]);
    desk.there.0.borrow_mut().is_broken = false;
    assert_eq!(reads(&mut desk, "a"), Ok(Some("1".into())));
}
