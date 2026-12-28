//! The same running programs across a warm core update, a holder exec, and both, with and without a core crash.

use std::{fs, os::unix::fs::MetadataExt, path::Path};

use deckhand_holder_wire::{
    limits::WIRE,
    message::{Code, ToCore, ToHolder},
    record::After,
};
use deckhand_os::{framed::Framed, places, process};
use rustix::process::Pid;
use serde_json::json;

use crate::{
    core,
    everything::{All, hear, leave, prompt},
    rig::Rig,
    stand_in::{attach, say},
    trials,
};

#[derive(Clone, Copy, PartialEq)]
enum Update {
    Core,
    Holder,
    Both,
    DuringStart,
}
use Update::*;

pub const TESTS: &[(&str, fn())] = &[
    ("core_update", || exchange(Core, false)),
    ("core_update_killed", || exchange(Core, true)),
    ("holder_upgrade", || exchange(Holder, false)),
    ("holder_upgrade_killed", || exchange(Holder, true)),
    ("both", || exchange(Both, false)),
    ("both_killed", || exchange(Both, true)),
    ("both_during_start", || exchange(DuringStart, false)),
    ("both_during_start_killed", || exchange(DuringStart, true)),
];

/// Only the attached core can speak to the holder. Keep the real one from reconnecting during our turn.
struct Paused(Pid, u64);
impl Paused {
    fn new(rig: &Rig) -> Self {
        let pid = rig.core();
        let paused = Self(pid, process::born(pid).unwrap());
        process::signal(pid, libc::SIGSTOP).unwrap();
        paused
    }
}
impl Drop for Paused {
    fn drop(&mut self) {
        if process::life(self.0, self.1) == process::Life::Runs {
            let _ = process::signal(self.0, libc::SIGCONT);
        }
    }
}

fn runs(pid: Pid, program: &Path) -> bool {
    let file = program.metadata().unwrap();
    process::program(pid) == Some((file.dev(), file.ino()))
}

fn update(rig: &Rig, all: &All, two: &str, killed: bool) {
    let old = rig.core();
    let program = rig.cores().program(two, places::CORE);
    // Stop at the new entry point *after* the real exec and before opening the store, not at a guessed time.
    rig.play(json!({ "cores": { two: "serves when told" } }));
    std::thread::scope(|scope| {
        let launch = scope.spawn(|| rig.launch());
        rig.wait_until("the same process is now version two", || runs(old, &program) && rig.trial() == Some((two.to_owned(), 1)));
        let positions = all.positions();
        rig.wait_until("terminal, agent and service write during the core exchange", || all.advanced(positions));
        if killed {
            rig.kill(old);
        }
        fs::write(rig.data.join("go-on"), "").unwrap();
        let said = launch.join().unwrap();
        if !killed {
            said.unwrap();
        }
    });
    trials::waits_for(rig, two);
    rig.wait_until("the trial succeeds", || rig.links()[0].as_deref() == Some(two));
    assert_eq!(rig.core() != old, killed);
}

fn upgrade(rig: &Rig, all: &mut All, mut link: Framed, two: &str, starting: bool, kill: bool) -> Framed {
    let holder = all.holder;
    let next = rig.cores().program(two, places::HOLDER);
    assert!(!runs(holder, &next));
    let ask = ToHolder::Upgrade { wire: WIRE, program: next.to_str().unwrap() };
    if starting {
        say(&mut link, &ask);
        let mut busy = false;
        rig.wait_until("the holder refuses to exchange during a start", || {
            assert!(hear(&mut link, |said| if let ToCore::Refused { code, text, .. } = said {
                assert_eq!(code, Code::Busy, "{text}");
                busy = true;
            }));
            busy
        });
        all.starts(rig);
    }
    let before = all.positions();
    say(&mut link, &ask);
    if kill {
        rig.kill(rig.core());
    }
    rig.wait_until("the holder exchanges its program and closes the old link", || {
        !hear(&mut link, |said| {
            assert!(!matches!(said, ToCore::Refused { .. }), "{said:?}");
        })
    });
    let (link, list) = attach(&rig.run, None);
    assert_eq!((list.holder.after, &list.holder.upgrade_failed), (After::Upgrade, &None));
    assert!(runs(holder, &next));
    all.check(&list, false);
    rig.wait_until("terminal, agent and service write over the holder exchange", || all.advanced(before));
    link
}

fn exchange(which: Update, killed: bool) {
    let rig = Rig::new();
    rig.play(json!({ "core": "serves", "trial": trials::PATIENT }));
    rig.holder_waits(json!({"start": 20_000}));
    let [first, second] = ["one", "two"].map(|mark| rig.package(mark));
    let one = rig.install(&first);
    rig.launch().unwrap();
    rig.wait_until("the first core is attached", || rig.log("core.log").contains("attached to the session holder"));
    core::end(&rig);
    let starting = which == DuringStart;
    let mut all = All::begin(&rig, starting);
    rig.launch().unwrap();
    trials::waits_for(&rig, &one);
    let two = rig.install(&second);
    assert_ne!(one, two);
    if which == Holder {
        // Leave the core alone, even when the crash requires a fresh launch.
        assert_eq!(rig.use_previous_from(&["--from", &two]).unwrap(), one);
    }
    let mut paused = Paused::new(&rig);
    let (mut link, list) = attach(&rig.run, None);
    all.check(&list, starting);
    prompt(&mut link, 2);
    if which != Holder {
        leave(&rig, link);
        drop(paused);
        update(&rig, &all, &two, killed);
        paused = Paused::new(&rig);
        let list;
        (link, list) = attach(&rig.run, None);
        all.check(&list, starting);
    }
    if which != Core {
        link = upgrade(&rig, &mut all, link, &two, starting, which == Holder && killed);
    }
    prompt(&mut link, 3);
    leave(&rig, link);
    fs::write(rig.root.path().join("finish"), "").unwrap();
    drop(paused);
    if which == Holder && killed {
        rig.launch().unwrap();
    }
    trials::waits_for(&rig, if which == Holder { &one } else { &two });
    all.finish(&rig);
}
