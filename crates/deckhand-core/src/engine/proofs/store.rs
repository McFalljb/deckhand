//! What is in the store when a core begins.

use deckhand_protocol::{
    command::desk::PolicySet,
    policy::{PolicyChange, PolicyPreset},
    which::{Place, Yes},
};

use super::*;

/// Whoever adds a table adds an example of its rows, and nobody changes one that is there: an older or a newer core wrote
/// it. `stored/<table>.jsonl` has a key and its row on each line.
#[test]
fn every_row_that_was_ever_written_can_be_read() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/src/stored");
    let mut model = Model::new(&crate::tables::ALL);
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

    // The user's choices for agents are such changes.
    let on_drive = |desk: &Desk| desk.there.0.borrow().on_drive == desk.there.0.borrow().store;
    let mut window = desk.window();
    let stricter = PolicyChange::Preset(PolicyPreset { preset: Level::Strict, role: None });
    desk.asks(&mut window, PolicySet { change: stricter, place: Place::Default(Yes) });
    assert!(desk.answer(&mut window) == Done && on_drive(&desk));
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
