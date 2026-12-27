//! Another program goes on in the holder's place, or can't. `kills.rs` has what happens if somebody dies meanwhile.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use deckhand_holder_wire::launch::Role;
use deckhand_holder_wire::message::{Code, Leave, ToHolder, Whom};
use deckhand_holder_wire::record::{After, Process};
use deckhand_os::process::{self, Life};
use rustix::process::Pid;

use crate::agent::check_numbers;
use crate::children::is_gone;
use crate::core::{Core, key};
use crate::rig::{Rig, SIZE, agent, copy_signed, service, shell};

pub const TESTS: &[(&str, fn())] = &[
    ("under_load_nothing_is_lost_or_told_twice", under_load_nothing_is_lost_or_told_twice),
    ("what_cant_go_on_is_refused_and_nothing_changes", what_cant_go_on_is_refused_and_nothing_changes),
    ("one_that_is_tried_and_hangs_is_refused", one_that_is_tried_and_hangs_is_refused),
    ("if_the_new_program_fails_its_copy_goes_on", if_the_new_program_fails_its_copy_goes_on),
    ("a_file_that_is_swapped_after_the_check_gets_nothing", a_file_that_is_swapped_after_the_check_gets_nothing),
    ("a_new_program_that_hangs_is_ended_by_the_keeper", a_new_program_that_hangs_is_ended_by_the_keeper),
    ("a_new_program_that_never_comes_is_ended_too", a_new_program_that_never_comes_is_ended_too),
    ("a_copy_that_went_on_ends_with_its_children", a_copy_that_went_on_ends_with_its_children),
    ("what_an_adopted_child_leaves_ends_with_it_too", what_an_adopted_child_leaves_ends_with_it_too),
    ("a_keeper_leaves_no_trace", a_keeper_leaves_no_trace),
];

/// Five upgrades, one after the other, while two children write all the time, two are written to, and others start and end.
fn under_load_nothing_is_lost_or_told_twice() {
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    let role = service(&rig, "a");
    let mut pids = vec![
        core.start(&mut rig, 1, agent(Role::Terminal(SIZE), &["numbers", "200"])),
        core.start(&mut rig, 2, agent(Role::Stdio, &["numbers", "20"])),
        core.start(&mut rig, 3, agent(Role::Stdio, &["echo"])),
        core.start(&mut rig, 4, shell(Role::Terminal(SIZE), "stty raw -echo; echo ready; exec cat")),
        core.start(&mut rig, 5, agent(role, &["numbers", "200"])),
    ];
    core.until_text(4, "ready");
    let (mut lines, mut n) = (0, 100);
    for round in 0..5 {
        for _ in 0..300 {
            let line = format!("line {lines} {}\n", "x".repeat(lines % 700));
            core.input(3, line.as_bytes());
            core.input(4, line.as_bytes());
            lines += 1;
        }
        // these end in the moment that it happens, one with much to say
        for script in ["read x; echo bye; exit 3", "read x; head -c 50000 /dev/zero | tr '\\0' x; exit 3"] {
            n += 1;
            core.start(&mut rig, n, shell(Role::Stdio, script));
        }
        let (done, late) = (n - 1, n);
        core.input(done, b"\n");
        core.input(late, b"\n");
        let start = Instant::now();
        assert_eq!(core.upgrade(&rig.programs.holder), None, "round {round}");
        core.attach(&mut rig);
        let attached = core.attached.as_ref().unwrap();
        assert!(start.elapsed() < Duration::from_secs(5));
        assert_eq!((attached.holder.pid, attached.holder.after, &attached.holder.upgrade_failed), (rig.pid(), After::Upgrade, &None));
        assert!(rig.has_lock());
        for (n, pid) in (1..).zip(&pids) {
            assert_eq!((core.kids[&n].process(), core.kids[&n].pid()), (Process::Running, *pid), "child {n}");
        }
        assert_eq!((core.until_exit(done), core.kids[&done].text().as_str()), ((Some(3), None), "bye\n"));
        assert_eq!((core.until_exit(late), core.kids[&late].output.len()), ((Some(3), None), 50_000));
    }
    core.close_input(3);
    assert_eq!(core.until_exit(3), (Some(0), None));
    let (sent, heard) = (String::from_utf8(core.kids[&3].input.clone()).unwrap(), core.kids[&3].text());
    let heard = heard.strip_prefix("ready\n").and_then(|t| t.strip_suffix("the end\n")).unwrap();
    assert!(sent.lines().enumerate().map(|(n, line)| format!("{n} {line}")).eq(heard.lines()), "every line of input once, and in order");
    core.until("the terminal has said all of it back", |core| core.kids[&4].output.len() >= "ready\n".len() + core.kids[&4].input.len());
    assert!(core.kids[&4].output.ends_with(&core.kids[&4].input));
    core.ping();
    for n in [1, 2] {
        core.until("it wrote all the time", |core| core.kids[&n].output.len() > 20_000);
        check_numbers(&core.kids[&n].output);
    }
    // they are its children still: it alone can say how they ended
    pids.remove(2);
    for (n, _) in [1, 2, 4, 5].into_iter().zip(&pids) {
        core.signal(n, libc::SIGKILL, Whom::Group);
        assert_eq!(core.until_exit(n), (None, Some(libc::SIGKILL)));
    }
    let log = rig.read("data/services/a/current.log");
    let (_, rest) = log.split_once('\n').unwrap();
    check_numbers(rest.as_bytes());
}

/// This program in the place of the new one, with its orders.
pub fn stand_in(rig: &Rig, orders: &str) -> PathBuf {
    std::fs::write(rig.path("data/true-holder"), rig.programs.holder.to_str().unwrap()).unwrap();
    std::fs::write(rig.path("data/stand-in"), orders).unwrap();
    let its = rig.path("stand-in-copy");
    let _ = std::fs::remove_file(&its);
    copy_signed(&std::env::current_exe().unwrap(), &its, "dev.deckhand.core")
}

/// An upgrade that gets as far as it can: its file is no program any more when it is to be started for good. Why it was refused.
pub fn fails_to_start(rig: &Rig, core: &mut Core) -> String {
    std::fs::write(rig.path("data/other"), "no program").unwrap();
    let program = stand_in(rig, "dry swaps the file");
    let (code, text) = core.upgrade(&program).expect("it is refused");
    assert_eq!(code, Code::Upgrade);
    text
}

fn what_cant_go_on_is_refused_and_nothing_changes() {
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    let pid = core.start(&mut rig, 1, agent(Role::Terminal(SIZE), &["numbers", "500"]));
    core.start(&mut rig, 2, agent(Role::Stdio, &["echo"]));
    core.ping();
    let files = rig.open_files();
    let other = copy_signed(&std::env::current_exe().unwrap(), &rig.path("other"), "dev.deckhand.other");
    std::fs::set_permissions(&other, std::os::unix::fs::PermissionsExt::from_mode(0o777)).unwrap(); // Linux judges by that
    let mut n = 0;
    let mut refused = |rig: &mut Rig, core: &mut Core, program: &Path, why: &str| {
        let start = Instant::now();
        let (code, text) = core.upgrade(program).expect("it is refused");
        assert_eq!(code, Code::Upgrade, "{}: {text}", program.display());
        assert!(text.contains(why), "{}: {text}", program.display());
        assert!(start.elapsed() < Duration::from_secs(6), "{:?}", start.elapsed());
        // the same link, the same holder, the same children, and nothing left behind
        core.input(2, b"x\n");
        core.until_text(2, &format!("{n} x\n"));
        n += 1;
        let before = core.kids[&1].output.len();
        core.until("it goes on", |core| core.kids[&1].output.len() > before);
        rig.wait_until("nothing is left of it", |rig| rig.children().len() == 2 && rig.open_files() == files);
        assert!(rig.has_lock());
    };
    let not_ours = "isn't a session holder of Deckhand's";
    refused(&mut rig, &mut core, Path::new("/no/such/file"), not_ours);
    refused(&mut rig, &mut core, Path::new("/bin/sh"), not_ours);
    refused(&mut rig, &mut core, &other, not_ours);
    let couldnt = "couldn't go on";
    for (orders, why) in [
        ("dry ends", couldnt),
        ("dry ends after it took", couldnt),
        ("dry says nonsense", couldnt),
        ("dry is older", "never downgraded"),
        ("dry speaks another language", "doesn't speak this core's language"),
    ] {
        let program = stand_in(&rig, orders);
        refused(&mut rig, &mut core, &program, why);
    }
    // somebody else than the one that was checked asks for a copy of everything
    another(&rig);
    let _ = std::fs::remove_file(rig.path("data/took"));
    let program = stand_in(&rig, "dry becomes another");
    refused(&mut rig, &mut core, &program, couldnt);
    assert!(!rig.path("data/took").exists(), "it was given everything");
    // the file can't be started any more when it is to be started for good
    std::fs::set_permissions(rig.path("data/other"), std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    let program = stand_in(&rig, "dry swaps the file");
    refused(&mut rig, &mut core, &program, "couldn't be started");
    check_numbers(&core.kids[&1].output);
    assert_eq!(core.kids[&1].pid(), pid);
    // and then one that is right
    let program = stand_in(&rig, "");
    assert_eq!(core.upgrade(&program), None);
    core.attach(&mut rig);
    assert_eq!(core.kids[&1].pid(), pid);
}
/// Nobody waits for it for long, and nothing changes either.
fn one_that_is_tried_and_hangs_is_refused() {
    let mut rig = Rig::waiting(&[("dry_run", 300)]);
    let mut core = Core::new(&mut rig);
    let pid = core.start(&mut rig, 1, agent(Role::Stdio, &["echo"]));
    core.ping();
    let files = rig.open_files();
    for (n, orders) in ["dry hangs", "dry hangs after it took"].into_iter().enumerate() {
        let program = stand_in(&rig, orders);
        let (code, text) = core.upgrade(&program).expect("it is refused");
        assert!(code == Code::Upgrade && text.contains("couldn't go on"), "{orders}: {text}");
        core.input(1, b"x\n");
        core.until_text(1, &format!("{n} x\n"));
        rig.wait_until("nothing is left of it", |rig| rig.children() == [pid] && rig.open_files() == files);
        assert!(rig.has_lock());
    }
}

/// `data/other`: this program, but nobody would take it for Deckhand's. macOS judges by its name, Linux by who may write it.
fn another(rig: &Rig) {
    let other = copy_signed(&std::env::current_exe().unwrap(), &rig.path("data/other"), "dev.deckhand.other");
    std::fs::set_permissions(other, std::os::unix::fs::PermissionsExt::from_mode(0o777)).unwrap();
}

/// The holder's program was replaced, and the new one didn't come up. Everybody goes on, with the copy that the holder had
/// made of itself.
pub fn is_adopted(rig: &mut Rig, core: &mut Core, pids: &[(u64, i32)]) {
    core.attach(rig);
    let about = core.attached.as_ref().unwrap().holder.clone();
    assert_ne!(about.pid, rig.pid());
    assert!(about.upgrade_failed.is_some(), "{about:?}");
    assert!(rig.has_lock());
    for (n, pid) in pids {
        let record = core.kids[n].record.as_ref().unwrap();
        assert_eq!((&record.process, record.program.unwrap().pid, record.adopted), (&Process::Running, *pid, true), "child {n}");
    }
}

/// One of each kind, and what they do afterwards.
fn go_on(rig: &mut Rig, core: &mut Core) {
    for n in [1, 2] {
        let before = core.kids[&n].output.len();
        core.until("it goes on", |core| core.kids[&n].output.len() > before + 1000);
        check_numbers(&core.kids[&n].output);
    }
    let (code, _) = core.upgrade(&rig.programs.holder).expect("never again");
    assert_eq!(code, Code::Upgrade);
    // how it ended, only its parent hears on Linux; macOS tells anybody who asked before
    core.signal(1, libc::SIGTERM, Whom::Process);
    core.signal(2, libc::SIGTERM, Whom::Group);
    core.signal(3, libc::SIGTERM, Whom::Process);
    let how = if cfg!(target_os = "macos") { (None, Some(libc::SIGTERM)) } else { (None, None) };
    for n in [1, 2, 3] {
        assert_eq!(core.until_exit(n), how, "child {n}");
        core.release(n);
    }
    // a new one is its own
    core.start(rig, 50, shell(Role::Stdio, "read x; exit 4"));
    core.input(50, b"\n");
    assert_eq!(core.until_exit(50), (Some(4), None));
    core.release(50);
}

pub fn three(rig: &mut Rig, core: &mut Core) -> Vec<(u64, i32)> {
    let role = service(rig, "a");
    let pids = [
        (1, core.start(rig, 1, agent(Role::Terminal(SIZE), &["numbers", "200"]))),
        (2, core.start(rig, 2, agent(Role::Stdio, &["numbers", "200"]))),
        (3, core.start(rig, 3, agent(role, &["numbers", "200"]))),
    ];
    core.until("they write", |core| [1, 2].iter().all(|n| core.kids[n].output.len() > 500));
    pids.into()
}

fn if_the_new_program_fails_its_copy_goes_on() {
    for orders in ["real ends", "real ends after it took", "real says nonsense"] {
        let mut rig = Rig::new();
        let mut core = Core::new(&mut rig);
        let pids = three(&mut rig, &mut core);
        let program = stand_in(&rig, orders);
        assert_eq!(core.upgrade(&program), None, "{orders}");
        is_adopted(&mut rig, &mut core, &pids);
        rig.wait_until("the other one is gone", Rig::has_ended);
        go_on(&mut rig, &mut core);
        core.goodbye(Leave::EndAll);
    }
}

/// It has everything, and was told that it may serve, and ends. That is the holder's death: nobody else owns anything then.
/// So here it is only shown that nobody owns the children twice, and that nothing of them stays.
pub fn is_over(rig: &mut Rig, pids: &[(u64, i32)]) {
    rig.wait_until("the holder is gone", Rig::has_ended);
    rig.wait_until("nobody listens", |rig| rig.socket().is_none());
    // (what was forked of the holder for an upgrade is gone soon. The service that goes on never had it)
    rig.wait_until("nobody has its lock", |rig| !rig.has_lock());
    for (n, pid) in pids {
        let pid = Pid::from_raw(*pid).unwrap();
        match n {
            3 => assert_eq!(process::life(pid, 0), Life::Runs, "a service needs no holder"),
            _ => rig.wait_until("its terminal or its pipes are gone, and so is it", |_| process::life(pid, 0) == Life::Ended),
        }
    }
}

fn a_file_that_is_swapped_after_the_check_gets_nothing() {
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    let pids = three(&mut rig, &mut core);
    // it was tried with the right one, which puts another one in its place. That one knows what to say
    another(&rig);
    let program = stand_in(&rig, "dry swaps the file\nreal ends after it took");
    assert_eq!(core.upgrade(&program), None);
    is_adopted(&mut rig, &mut core, &pids);
    assert!(rig.log().contains("it isn't one of ours"), "{}", rig.log());
    assert!(!rig.path("data/took").exists(), "it was given everything");
    go_on(&mut rig, &mut core);

    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    let pids = three(&mut rig, &mut core);
    let program = stand_in(&rig, "real ends when it may go");
    assert_eq!(core.upgrade(&program), None);
    is_over(&mut rig, &pids);
}

fn hangs(orders: &str) {
    const HANDOFF: u64 = 400;
    // (it waits once and not twice. A busy machine only adds to that)
    let took = (0..5).map(|_| hangs_for(orders, HANDOFF)).find(|took| *took < 2 * u128::from(HANDOFF));
    assert!(took.is_some_and(|took| took >= u128::from(HANDOFF)), "{took:?}");
}
fn hangs_for(orders: &str, handoff: u64) -> u128 {
    let mut rig = Rig::waiting(&[("handoff", handoff)]);
    let mut core = Core::new(&mut rig);
    let pids = three(&mut rig, &mut core);
    let program = stand_in(&rig, orders);
    let start = Instant::now();
    assert_eq!(core.upgrade(&program), None);
    is_adopted(&mut rig, &mut core, &pids);
    let took = start.elapsed().as_millis();
    assert!(rig.has_ended(), "it can't become a second owner any more");
    assert!(!rig.path("data/let-go").exists(), "it could take the keeper for dead, and serve too");
    go_on(&mut rig, &mut core);
    took
}
fn a_new_program_that_hangs_is_ended_by_the_keeper() {
    hangs("real hangs after it took");
}
fn a_new_program_that_never_comes_is_ended_too() {
    hangs("real hangs");
}

fn a_copy_that_went_on_ends_with_its_children() {
    let mut rig = Rig::waiting(&[("idle", 300)]);
    let mut core = Core::new(&mut rig);
    let pids = three(&mut rig, &mut core);
    let program = stand_in(&rig, "real ends");
    assert_eq!(core.upgrade(&program), None);
    is_adopted(&mut rig, &mut core, &pids);
    let keeper = Pid::from_raw(core.attached.as_ref().unwrap().holder.pid).unwrap();
    let supervision = {
        core.say(&ToHolder::Supervise(deckhand_holder_wire::message::Supervise::Watch { program: "/x/deckhand-core-serve" }));
        core.answer("how the watch stands", |news| if let crate::core::News::Supervision(it) = news { Some(*it) } else { None })
    };
    assert!(supervision.gave_up, "it starts no core");
    for n in [1, 2, 3] {
        core.say(&ToHolder::Release { key: key(n) });
    }
    core.goodbye(Leave::Stay);
    let start = Instant::now();
    rig.wait_until("it ends by itself", |_| process::life(keeper, 0) == Life::Ended);
    assert!(start.elapsed() > Duration::from_millis(290), "{:?}", start.elapsed());
}

/// Somebody else reaps it. But its number stays its group's as long as one is in there, and that is asked first.
fn what_an_adopted_child_leaves_ends_with_it_too() {
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    let pid = core.start(&mut rig, 1, shell(Role::Stdio, "sleep 300 & echo $!; read x; exit 3"));
    core.until_text(1, "\n");
    let program = stand_in(&rig, "real ends");
    assert_eq!(core.upgrade(&program), None);
    is_adopted(&mut rig, &mut core, &[(1, pid)]);
    core.input(1, b"\n");
    core.until_exit(1);
    is_gone(&mut rig, &core, 1);
}

fn a_keeper_leaves_no_trace() {
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    let pid = core.start(&mut rig, 1, agent(Role::Stdio, &["echo"]));
    core.ping();
    let files = rig.open_files();
    for _ in 0..3 {
        assert_eq!(core.upgrade(&rig.programs.holder), None);
        core.attach(&mut rig);
        rig.wait_until("neither a process nor a file", |rig| {
            core.ping(); // it looks for processes that nobody else can let go of whenever something happens
            (rig.children(), rig.open_files()) == (vec![pid], files)
        });
        assert_eq!(rig.threads(), 1, "a second one, and it could start nobody any more");
    }
}
