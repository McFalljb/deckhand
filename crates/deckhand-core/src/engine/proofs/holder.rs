//! What goes to the session holder and what comes from it.

use deckhand_holder_wire::{
    ChildKey, Instance,
    launch::{Confinement, Kind, Launch, Role, Size},
    message::{Code, ToHolder},
    record::Step,
};

use super::*;
use crate::{
    launch,
    probe::Probe,
    terminal::{self, Fate},
};
use testing::holder::Asked;

fn key(n: u64) -> ChildKey {
    ChildKey::new(n).unwrap()
}
fn starts(desk: &mut Desk, n: u64) {
    desk.does(|cx| cx.start_child(launch::Sole::of_a_test(), key(n), a_shell()).unwrap());
}
fn a_shell() -> Launch {
    let size = Size { columns: 80, rows: 24, width: 0, height: 0 };
    Launch { argv: vec!["/bin/sh".into()], env: vec![], cwd: String::new(), label: "1.0-ab".into(), role: Role::Terminal(size), confinement: Confinement }
}
/// What `terminal` told the domains above it, in short.
fn heard(desk: &Desk) -> Vec<String> {
    desk.core.model[Probe].live("holder").map_or(vec![], |all| all.lines().map(String::from).collect())
}

#[test]
fn what_the_holder_is_told_comes_after_the_commit_and_in_its_order() {
    let mut desk = Desk::new();
    desk.attaches();
    desk.does(|cx| {
        cx.model[Probe].set("a", "1");
        cx.start_child(launch::Sole::of_a_test(), key(1), a_shell()).unwrap();
        cx.release_child(launch::Sole::of_a_test(), key(2));
    });
    let trail = desk.there.0.borrow().trail.clone();
    assert_eq!(trail[trail.len() - 3..], ["commit PowerCut", "holder", "holder"], "it acts, so the drive has it first");
    desk.holder(|holder| holder.reads_all());
    assert_eq!(desk.there.0.borrow().holder.asked, [Asked::Spawn(key(1)), Asked::Release(key(2))]);
    // Refused, it says nothing.
    let too_long = ToHolder::Upgrade { wire: deckhand_holder_wire::limits::WIRE, program: "no path" };
    desk.does(|cx| assert!(cx.tell_holder(terminal::Sole::of_a_test(), &too_long, Effect::Acts).is_err()));
    assert_eq!(desk.there.0.borrow().holder.unread(), 0);
}

/// Whoever has something started, and loses their token before it is known to run, isn't told that nothing was done.
#[test]
fn a_start_that_left_counts_as_done() {
    let mut desk = Desk::new();
    desk.attaches();
    desk.does(|cx| {
        launch::users_environment(cx, [].into());
        testing::may(cx, crate::probe::AGENT, Level::Free, None);
    });
    let mut agent = desk.agent(1, Level::Free);
    let id = desk.runs(&mut agent, "start child.1");
    assert_eq!(desk.answer(&mut agent), Pending);
    desk.does(|cx| cx.model[Probe].set("gone", "1"));
    desk.holder(|holder| holder.reads_all());
    desk.holder(|holder| holder.starting().into_iter().map(|key| holder.starts(key)).collect());
    assert_eq!((desk.answer(&mut agent), outcome(&mut desk, &mut agent, id)), (finished(Refused(ErrorCode::Interrupted)), "unknown"));
}

#[test]
fn what_the_holder_says_is_news() {
    let mut desk = Desk::new();
    desk.attaches();
    starts(&mut desk, 1);
    starts(&mut desk, 2);
    starts(&mut desk, 3);
    desk.holder(|holder| [holder.reads().unwrap(), holder.reads().unwrap(), vec![holder.turns_away(Code::NoRoom)]].concat());
    assert_eq!(desk.there.0.borrow().holder.starting(), [key(1), key(2)]);
    desk.holder(|holder| vec![holder.starts(key(1)), holder.fails(key(2), Step::Program, 2), vec![9; 40], holder.ends(key(1), Some(3))]);
    let ran = io::ProcessId { pid: 1000, started: 1 };
    let all = [
        terminal::News::Attached { holder: Instance([1; 16]), children: vec![] },
        terminal::News::Started { child: key(1), fate: Fate::Starting },
        terminal::News::Started { child: key(2), fate: Fate::Starting },
        terminal::News::Refused { child: key(3), code: Code::NoRoom },
        terminal::News::Started { child: key(1), fate: Fate::Ran(ran) },
        terminal::News::Accepted(key(1)),
        terminal::News::Started { child: key(2), fate: Fate::Failed { step: Step::Program, errno: 2 } },
        terminal::News::Started { child: key(1), fate: Fate::Ended(ran) },
        terminal::News::Accepted(key(1)),
        terminal::News::Exited { child: key(1), exit: Some(deckhand_protocol::activity::Exit::Code(3)) },
    ];
    assert_eq!(heard(&desk), all.map(|news| format!("{news:?}")));
    let world = desk.there.0.borrow();
    let ran: Vec<_> = world.holder.ran.iter().map(|it| (it.key, it.program.pid, it.launch.label.as_str(), it.runs)).collect();
    assert_eq!((ran, world.holder.running()), (vec![(key(1), 1000, "1.0-ab", false)], vec![]));
    assert_eq!(world.notes.len(), 1, "what can't be read costs one frame, and is noted");
}

/// Of what was on its way, some arrives. The next list says which, and one that has ended is in it with its end.
#[test]
fn a_new_link_brings_all_that_there_is() {
    let mut desk = Desk::new();
    desk.attaches();
    (1..=3).for_each(|n| starts(&mut desk, n));
    desk.cuts(2);
    starts(&mut desk, 4);
    desk.there.0.borrow_mut().holder.starts(key(1));
    desk.there.0.borrow_mut().holder.ends(key(1), None);
    desk.does(|cx| cx.model[Probe].forget("holder"));
    desk.attaches();
    let children = [key(1), key(2)].map(|key| (key, Kind::Terminal, desk.there.0.borrow_mut().holder.record(key)));
    assert_eq!(children.each_ref().map(|(.., record)| terminal::fate(record)), [Fate::Ended(io::ProcessId { pid: 1000, started: 1 }), Fate::Starting]);
    let all = [terminal::News::Attached { holder: Instance([1; 16]), children: children.into() }, terminal::News::Exited { child: key(1), exit: None }];
    assert_eq!(heard(&desk), all.map(|news| format!("{news:?}")));
}

/// The disk was full, and what comes next is stored without a sync. That is enough for a command, and not for a start.
#[test]
fn a_start_waits_for_a_store_that_the_drive_has() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.attaches();
    desk.there.0.borrow_mut().trouble = Some(full());
    desk.happens(|cx| cx.start_child(launch::Sole::of_a_test(), key(1), a_shell()).unwrap());
    desk.there.0.borrow_mut().trouble = None;
    desk.runs(&mut window, "set a 1");
    assert_eq!((desk.answer(&mut window), desk.there.0.borrow().holder.on_its_way()), (Done, vec![]));
    desk.later(crate::limits::WRITE_AGAIN);
    assert_eq!(desk.there.0.borrow().holder.on_its_way(), [Asked::Spawn(key(1))]);
}

/// The world did something, and the disk is full. What only looks goes to the holder, and so does what is about another child.
/// The rest waits, in its order, until the store has what led to it: else a core that is killed now would take it that the
/// child never ran.
#[test]
fn what_does_something_waits_for_the_store_and_what_follows_it_too() {
    let resize = |cx: &mut Cx<'_>, n: u64| {
        let size = Size { columns: 80, rows: 24, width: 0, height: 0 };
        cx.tell_holder(terminal::Sole::of_a_test(), &ToHolder::Resize { key: key(n), size }, Effect::Looks).unwrap();
    };
    for link_goes in [false, true] {
        let mut desk = Desk::new();
        desk.attaches();
        desk.there.0.borrow_mut().trouble = Some(full());
        desk.happens(|cx| {
            cx.model[Probe].set("a", "1");
            resize(cx, 1);
            cx.release_child(launch::Sole::of_a_test(), key(1));
            resize(cx, 1);
            resize(cx, 2);
        });
        let resized = |n: u64| Asked::Other(format!("Resize {{ key: ChildKey({n}), size: Size {{ columns: 80, rows: 24, width: 0, height: 0 }} }}"));
        let on_its_way = |desk: &Desk| desk.there.0.borrow().holder.on_its_way();
        assert_eq!(on_its_way(&desk), [resized(1), resized(2)]);
        if link_goes {
            desk.cuts(0);
            desk.attaches();
        }
        desk.there.0.borrow_mut().trouble = None;
        desk.later(crate::limits::WRITE_AGAIN);
        let all = if link_goes { vec![] } else { vec![resized(1), resized(2), Asked::Release(key(1)), resized(1)] };
        assert_eq!((on_its_way(&desk), desk.owes_nothing()), (all, true), "and for another link it isn't said again: its list is newer");
    }
}
