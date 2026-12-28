//! Somebody is killed in the middle of an upgrade. What must be true then, whoever it was and whenever:
//!
//! - One holder goes on with every child, and no byte is lost or told twice. Or there is none, and then nobody has the
//!   children's terminals and pipes any more: a program on a terminal is hung up, one with pipes finds them closed.
//! - Never two, and never a holder that has only a part of it.
//! - A service notices nothing at all.
//!
//! There is none only if the holder's process was killed while nobody else had everything (before the keeper, or after its
//! last word), or the keeper before the new program had it.

use std::time::Duration;

use deckhand_holder_wire::message::ToHolder;
use deckhand_holder_wire::record::{After, Process};
use deckhand_os::process::{self, Life};
use rustix::process::Pid;

use crate::agent::check_numbers;
use crate::core::Core;
use crate::rig::Rig;
use crate::upgrades::{is_adopted, is_over, stand_in, three};

pub const TESTS: &[(&str, fn())] = &[
    ("the_holder_is_killed_while_the_new_one_is_tried", the_holder_is_killed_while_the_new_one_is_tried),
    ("one_that_is_tried_and_hangs_has_no_lock", one_that_is_tried_and_hangs_has_no_lock),
    ("the_new_one_is_killed_while_it_is_tried", the_new_one_is_killed_while_it_is_tried),
    ("the_new_one_is_killed_before_it_takes_anything", the_new_one_is_killed_before_it_takes_anything),
    ("the_new_one_is_killed_when_it_has_everything", the_new_one_is_killed_when_it_has_everything),
    ("the_new_one_is_killed_when_it_has_said_so", the_new_one_is_killed_when_it_has_said_so),
    ("the_keeper_is_killed_before_it_gave_anything", the_keeper_is_killed_before_it_gave_anything),
    ("the_keeper_sleeps_and_there_is_still_one_owner", the_keeper_sleeps_and_there_is_still_one_owner),
    ("the_core_is_killed_while_it_waits", the_core_is_killed_while_it_waits),
    ("told_to_end_during_an_upgrade_it_ends", told_to_end_during_an_upgrade_it_ends),
    ("killed_in_the_moment_that_the_program_changes", killed_in_the_moment_that_the_program_changes),
    ("killed_while_everything_is_handed_over", killed_while_everything_is_handed_over),
];

fn kill(process: i32, signal: i32) {
    process::signal(Pid::from_raw(process).unwrap(), signal).unwrap();
}

struct Scene {
    rig: Rig,
    core: Core,
    pids: Vec<(u64, i32)>,
}

impl Scene {
    /// Three children, and an upgrade that was asked for and stops at the stand-in's first place.
    fn new(orders: &str) -> Self {
        Self::waiting(&[], orders)
    }
    fn waiting(waits: &[(&str, u64)], orders: &str) -> Self {
        let mut rig = Rig::waiting(waits);
        let mut core = Core::new(&mut rig);
        let pids = three(&mut rig, &mut core);
        let program = stand_in(&rig, orders);
        core.say(&ToHolder::Upgrade { wire: deckhand_holder_wire::limits::WIRE, program: program.to_str().unwrap() });
        Self { rig, core, pids }
    }
    /// With a core that reads meanwhile, or there would be no upgrade.
    fn wait_until(&mut self, what: &str, mut is_so: impl FnMut(&mut Rig) -> bool) {
        let Self { rig, core, .. } = self;
        rig.wait_until(what, |rig| {
            let _ = core.turn(Duration::ZERO); // its link may be closed by now
            is_so(rig)
        });
    }
    /// Waits until the stand-in is at that place. Its keeper's number, or 0.
    fn at(&mut self, place: &str) -> i32 {
        let file = self.rig.path(&format!("data/at-{place}"));
        self.wait_until(place, |_| std::fs::read_to_string(&file).is_ok_and(|text| text.ends_with('\n')));
        let text = std::fs::read_to_string(&file).unwrap();
        let (its, keeper) = text.trim().split_once(' ').unwrap();
        let (its, keeper) = (its.parse().unwrap(), keeper.parse().unwrap());
        let others = [0, self.rig.pid()];
        for pid in [its, keeper].into_iter().filter(|pid| !others.contains(pid)) {
            self.rig.guard(pid);
        }
        keeper
    }
    fn go(&self, place: &str) {
        std::fs::write(self.rig.path(&format!("data/go-{place}")), "").unwrap();
    }

    fn is_adopted(&mut self) {
        is_adopted(&mut self.rig, &mut self.core, &self.pids);
        self.go_on();
    }
    /// The same process goes on as the holder.
    fn is_upgraded(&mut self) {
        self.core.attach(&mut self.rig);
        let about = self.core.attached.as_ref().unwrap().holder.clone();
        assert_eq!((about.pid, about.after, about.upgrade_failed), (self.rig.pid(), After::Upgrade, None));
        assert!(self.rig.has_lock());
        for (n, pid) in &self.pids {
            assert_eq!((self.core.kids[n].process(), self.core.kids[n].pid()), (Process::Running, *pid));
        }
        self.go_on();
    }
    /// Everybody still writes, and all that was written is here.
    fn go_on(&mut self) {
        for n in [1, 2] {
            let before = self.core.kids[&n].output.len();
            self.core.until("it goes on", |core| core.kids[&n].output.len() > before + 200);
            check_numbers(&self.core.kids[&n].output);
        }
        self.service_goes_on();
    }
    fn is_over(&mut self) {
        is_over(&mut self.rig, &self.pids);
        self.service_goes_on();
    }
    fn service_goes_on(&mut self) {
        let log = || std::fs::read_to_string(self.rig.path("data/services/a/current.log")).unwrap();
        let before = log().len();
        let start = std::time::Instant::now();
        while log().len() < before + 100 {
            assert!(start.elapsed() < Duration::from_secs(5), "the service stands still");
            std::thread::sleep(Duration::from_millis(2));
        }
        check_numbers(log().split_once('\n').unwrap().1.as_bytes());
    }
    /// Whatever became of it: one of the ways that are right. What it was.
    fn some_way(&mut self) -> Way {
        let mut way = None;
        self.wait_until("it is decided", |rig| {
            way = match rig.has_ended() {
                true if rig.log().contains("the keeper goes on as the holder") => Some(Way::Adopted),
                // (a keeper that hasn't come so far yet has its lock already, though nobody answers)
                true => (!rig.has_lock()).then_some(Way::Over),
                false => rig.log().contains("goes on from an older holder").then_some(Way::Upgraded),
            };
            way.is_some()
        });
        match way {
            Some(Way::Over) => self.is_over(),
            Some(Way::Adopted) => self.is_adopted(),
            _ => self.is_upgraded(),
        }
        way.unwrap()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    Upgraded,
    Adopted,
    Over,
}

/// The system asks only once, and the program that it asked may be gone before it could do anything about it.
fn told_to_end_during_an_upgrade_it_ends() {
    for orders in ["dry waits before it takes", "real waits before it takes"] {
        let mut it = Scene::new(orders);
        it.at("begin");
        kill(it.rig.pid(), libc::SIGTERM);
        std::thread::sleep(Duration::from_millis(50));
        it.go("begin");
        it.rig.wait_until("it ends", Rig::has_ended);
        assert!(it.rig.log().contains("the system tells it to end: so do its 3 children"), "{orders}: {}", it.rig.log());
        assert_eq!(it.rig.socket(), None, "and nobody goes on: {orders}");
        for (n, pid) in &it.pids {
            assert_eq!(process::life(Pid::from_raw(*pid).unwrap(), 0), Life::Ended, "child {n}, {orders}");
        }
    }
}

fn the_holder_is_killed_while_the_new_one_is_tried() {
    let mut it = Scene::new("dry waits before it takes");
    it.at("begin");
    kill(it.rig.pid(), libc::SIGKILL);
    it.go("begin"); // the one that is tried is alone now, and gives up
    it.is_over();
    let data = it.rig.text("data");
    it.rig.wait_until("it has ended too", |_| {
        let listed = std::process::Command::new("/bin/ps").args(["-A", "-ww", "-o", "command="]).output().unwrap().stdout;
        !String::from_utf8_lossy(&listed).contains(&format!("--data {data} --dry-run-resume"))
    });
}

/// It has everything else by then. The holder is killed, and the next one doesn't have to wait for it.
fn one_that_is_tried_and_hangs_has_no_lock() {
    let mut it = Scene::new("dry waits when it took");
    it.at("took");
    assert!(it.rig.has_lock());
    kill(it.rig.pid(), libc::SIGKILL);
    it.rig.wait_until("nobody has the lock", |rig| !rig.has_lock());
    let mut next = it.rig.another();
    it.rig.wait_until("the next one listens", |rig| rig.log().matches("listens on").count() == 2);
    assert!(next.0.try_wait().unwrap().is_none() && it.rig.has_lock());
    ["took", "done"].iter().for_each(|place| it.go(place));
}

fn the_new_one_is_killed_while_it_is_tried() {
    let mut it = Scene::new("dry waits before it takes");
    it.at("begin");
    // Its own marker names the dry run, not the independent service writer.
    let tried = it.rig.read("data/at-begin").split_once(' ').unwrap().0.parse().unwrap();
    assert!(it.rig.children().contains(&tried));
    kill(tried, libc::SIGKILL);
    let (code, _) = it.core.refusal();
    assert_eq!(code, deckhand_holder_wire::message::Code::Upgrade);
    it.go_on();
    assert_eq!(it.core.upgrade(&it.rig.programs.holder.clone()), None, "the next one works");
    it.is_upgraded();
}

fn the_new_one_is_killed_before_it_takes_anything() {
    let mut it = Scene::new("real waits before it takes");
    it.at("begin");
    kill(it.rig.pid(), libc::SIGKILL);
    it.is_adopted();
}

fn the_new_one_is_killed_when_it_has_everything() {
    let mut it = Scene::new("real waits when it took");
    it.at("took");
    kill(it.rig.pid(), libc::SIGKILL);
    it.is_adopted();
}

/// Its last words are read when it is dead already, and count for nothing.
fn the_new_one_is_killed_when_it_has_said_so() {
    let mut it = Scene::new("real waits when it took");
    let keeper = it.at("took");
    kill(keeper, libc::SIGSTOP);
    it.go("took");
    it.at("done");
    kill(it.rig.pid(), libc::SIGKILL);
    it.rig.wait_until("it is gone", Rig::has_ended);
    kill(keeper, libc::SIGCONT);
    it.is_adopted();
}

fn the_keeper_is_killed_before_it_gave_anything() {
    let mut it = Scene::new("real waits before it takes");
    let keeper = it.at("begin");
    kill(keeper, libc::SIGKILL);
    it.go("begin");
    it.is_over();
}

/// Longer than the new program waits. That gives up then, and nobody ever serves beside the keeper.
fn the_keeper_sleeps_and_there_is_still_one_owner() {
    let mut it = Scene::waiting(&[("handoff", 300)], "real waits before it takes");
    let keeper = it.at("begin");
    kill(keeper, libc::SIGSTOP);
    it.go("begin");
    it.rig.wait_until("the new one gives up", Rig::has_ended);
    assert_eq!(process::life(Pid::from_raw(keeper).unwrap(), 0), Life::Runs);
    kill(keeper, libc::SIGCONT);
    it.is_adopted();
}

fn the_core_is_killed_while_it_waits() {
    for orders in ["dry waits before it takes", "real waits before it takes"] {
        let mut it = Scene::new(orders);
        it.at("begin");
        it.core.leave();
        it.go("begin");
        it.is_upgraded();
    }
}

fn some_time(most: Duration) {
    let mut some = [0; 4];
    // SAFETY: it is writable for its length.
    unsafe { libc::getentropy(some.as_mut_ptr().cast(), some.len()) };
    let until = std::time::Instant::now() + most.mul_f64(f64::from(u32::from_ne_bytes(some)) / f64::from(u32::MAX));
    while std::time::Instant::now() < until {
        std::hint::spin_loop();
    }
}

/// Between the last step of the old program and the first ones of the new one: the fork, `execve`, and what the new one does
/// before it asks for anything.
fn killed_in_the_moment_that_the_program_changes() {
    let mut ways = vec![];
    for _ in 0..8 {
        let mut it = Scene::new("");
        it.wait_until("the last step begins", |rig| rig.log().contains("the new program can go on with it"));
        some_time(Duration::from_millis(5));
        kill(it.rig.pid(), libc::SIGKILL);
        it.rig.wait_until("it is gone", Rig::has_ended);
        ways.push(it.some_way());
        assert_ne!(ways.last(), Some(&Way::Upgraded));
    }
    println!("{ways:?}");
}

/// The true new program takes over, and it or its keeper is killed at some time of that.
fn killed_while_everything_is_handed_over() {
    let mut ways = vec![];
    for round in 0..8 {
        let mut it = Scene::new("real waits before it takes");
        let keeper = it.at("begin");
        it.go("begin");
        some_time(Duration::from_millis(12));
        if round % 2 == 0 {
            kill(it.rig.pid(), libc::SIGKILL);
            it.rig.wait_until("it is gone", Rig::has_ended);
        } else {
            let _ = process::signal(Pid::from_raw(keeper).unwrap(), libc::SIGKILL); // or it is done
        }
        ways.push((round % 2 == 0, it.some_way()));
        assert_ne!(ways.last(), Some(&(true, Way::Upgraded)), "it was killed");
        assert_ne!(ways.last(), Some(&(false, Way::Adopted)), "the keeper was killed");
    }
    println!("{ways:?}");
}
