//! Children of every kind: what they are given, how their start is told, what is heard of them, and their ends.

use std::collections::BTreeMap;
use std::os::fd::AsRawFd;
use std::os::unix::fs::symlink;
use std::time::{Duration, Instant};

use deckhand_holder_wire::launch::{Launch, Role, Size};
use deckhand_holder_wire::message::{InputResult, Leave, Needs, ToHolder, Whom};
use deckhand_holder_wire::record::{Process, Step};
use deckhand_os::process::{self, Life};
use rustix::process::{Pid, Resource, Rlimit};

use crate::core::{Core, News, key};
use crate::rig::{Rig, SIZE, agent, before, service, shell};
use crate::upgrades::fails_to_start;

pub const TESTS: &[(&str, fn())] = &[
    ("a_child_is_given_what_was_asked_for_and_nothing_else", a_child_is_given_what_was_asked_for_and_nothing_else),
    ("a_start_that_fails_says_where_and_leaves_nothing", a_start_that_fails_says_where_and_leaves_nothing),
    ("a_start_that_hangs_costs_only_that_child", a_start_that_hangs_costs_only_that_child),
    ("a_terminal_from_start_to_end", a_terminal_from_start_to_end),
    ("a_terminal_goes_on_without_a_core_and_its_last_mebibyte_is_kept", a_terminal_goes_on_without_a_core_and_its_last_mebibyte_is_kept),
    ("a_stdio_child_from_start_to_end", a_stdio_child_from_start_to_end),
    ("a_signal_reaches_the_process_or_its_group", a_signal_reaches_the_process_or_its_group),
    ("text_for_an_idle_shell_is_written_only_there", text_for_an_idle_shell_is_written_only_there),
    ("the_end_is_told_though_somebody_still_has_the_output", the_end_is_told_though_somebody_still_has_the_output),
    ("what_a_child_leaves_in_its_group_ends_with_it", what_a_child_leaves_in_its_group_ends_with_it),
    ("last_words_are_never_lost", last_words_are_never_lost),
    ("a_stdio_child_waits_for_the_core_and_loses_nothing", a_stdio_child_waits_for_the_core_and_loses_nothing),
];

/// What `agent about` said, by its names.
fn said(text: &str) -> BTreeMap<&str, &str> {
    text.lines().filter_map(|line| line.split_once('=')).collect()
}

/// For each kind, and the same after an upgrade that failed at the last step and after one that didn't: files, limits, environment, folder, mask, session, terminal and signals.
/// The holder itself was started by somebody careless.
fn a_child_is_given_what_was_asked_for_and_nothing_else() {
    let (leaked, _other) = rustix::pipe::pipe().unwrap();
    let given = leaked.as_raw_fd();
    let mut rig = Rig::with(|command| {
        command.env("SECRET", "of the holder's");
        before(command, move || {
            // SAFETY: system calls that need no code of ours, and a set of zeros is an empty one.
            unsafe {
                libc::fcntl(given, libc::F_SETFD, 0);
                libc::signal(libc::SIGHUP, libc::SIG_IGN);
                libc::signal(libc::SIGPIPE, libc::SIG_IGN);
                libc::signal(libc::SIGQUIT, libc::SIG_IGN);
                let mut held: libc::sigset_t = std::mem::zeroed();
                libc::sigaddset(&mut held, libc::SIGUSR2);
                libc::sigprocmask(libc::SIG_BLOCK, &held, std::ptr::null_mut());
                libc::umask(0o027);
            }
            Ok(rustix::process::setrlimit(Resource::Nofile, Rlimit { current: Some(300), maximum: Some(4000) })?)
        });
    });
    let mut core = Core::new(&mut rig);
    core.keep_lock(&std::fs::File::create(rig.path("data/lock")).unwrap().into());
    for round in 0..3 {
        // one that has a terminal, and pipes, which are nobody else's
        core.start(&mut rig, 10 * round + 9, agent(Role::Terminal(SIZE), &["numbers", "10000"]));
        core.start(&mut rig, 10 * round + 8, agent(Role::Stdio, &["echo"]));
        let roles = [(1, Role::Terminal(SIZE)), (2, Role::Stdio), (3, service(&rig, "a"))];
        for (n, role) in roles {
            let (n, kind) = (10 * round + n, format!("{role:?}, round {round}"));
            let is_a_service = matches!(role, Role::Service(_));
            core.start(&mut rig, n, Launch { cwd: "/usr".into(), ..agent(role, &["about"]) });
            assert_eq!(core.until_exit(n), (Some(0), None), "{kind}: {}", core.kids[&n].text());
            let text = if is_a_service {
                rig.wait_until("the writer drained the service", |rig| rig.read("data/services/a/current.log").contains("signals="));
                rig.read("data/services/a/current.log")
            } else {
                core.kids[&n].text().replace('\r', "")
            };
            let said = said(&text);
            assert_eq!(said["open"], if is_a_service { "[0, 1, 2, 100]" } else { "[0, 1, 2]" }, "{kind}");
            assert!(!said["waits"].contains("false"), "{kind}: {}", said["waits"]);
            assert_eq!(said["files"], if is_a_service { "Some(4000) of Some(4000)" } else { "Some(300) of Some(4000)" }, "{kind}");
            assert_eq!(said["env"], "HERE=yes,PATH=/usr/bin:/bin", "{kind}");
            assert_eq!((said["folder"], said["mask"], said["leads"], said["signals"]), ("/usr", "027", "true", "[]"), "{kind}");
            assert_eq!(said["terminal"], (n % 10 == 1).to_string(), "{kind}");
            assert_eq!(said.get("size").copied(), (n % 10 == 1).then_some("90x30 900x600"), "{kind}");
            core.release(n);
            if is_a_service {
                std::fs::remove_file(rig.path("data/services/a/current.log")).unwrap();
            }
        }
        // the agent can't tell this one: Rust itself ignores it
        core.start(&mut rig, 10 * round + 4, shell(Role::Stdio, "(yes; echo \"yes $?\" >&2) | head -c 1 >/dev/null"));
        core.until_exit(10 * round + 4);
        let errors = String::from_utf8_lossy(&core.kids[&(10 * round + 4)].errors).into_owned();
        assert_eq!(errors, format!("yes {}\n", 128 + libc::SIGPIPE), "a shell's SIGPIPE ends a program as ever");
        if round == 0 {
            assert!(fails_to_start(&rig, &mut core).contains("couldn't be started"));
            // and the holder itself may still have more files open than they
            for n in 1000..1110 {
                core.start(&mut rig, n, shell(Role::Stdio, "exec sleep 60"));
            }
            (1000..1110).for_each(|n| core.release(n));
        } else {
            assert_eq!(core.upgrade(&rig.programs.holder), None);
            core.attach(&mut rig);
        }
    }
}

/// As v1 kept it, to the byte.
fn a_terminal_goes_on_without_a_core_and_its_last_mebibyte_is_kept() {
    const KEPT: usize = 1 << 20;
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    let (go, done) = (rig.text("data/go"), rig.text("data/done"));
    let script = format!("stty raw -echo; echo ready; while [ ! -e {go} ]; do sleep 0.02; done; seq 1 400000; echo > {done}; exec sleep 60");
    core.start(&mut rig, 1, shell(Role::Terminal(SIZE), &script));
    core.until_text(1, "ready\n");
    core.leave();
    rig.wait_until("nobody is there", |rig| rig.log().contains("the core is gone"));
    std::fs::write(go, "").unwrap();
    rig.wait_until("it has written all of it", |_| std::fs::exists(&done).unwrap());
    let all = (1..=400_000).fold(String::from("ready\n"), |all, n| all + &format!("{n}\n"));
    rig.wait_until("the holder has read it", |rig| {
        core.attach(rig);
        core.attached.as_ref().unwrap().children[0].2.output_base as usize == all.len() - KEPT
    });
    core.until("the end of it", |core| core.kids[&1].end() as usize == all.len());
    assert!(core.kids[&1].output == all.as_bytes()[all.len() - KEPT..]);
}

fn a_start_that_fails_says_where_and_leaves_nothing() {
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    core.ping();
    let (files, place) = (rig.open_files(), rig.path("data/services/x"));
    std::fs::write(rig.path("data/text"), "#!/bin/sh\n").unwrap();
    let ran = rig.text("data/ran");
    let touch = |role: Role| shell(role, &format!("echo ran > {ran}"));
    let program = |path: &str| Launch { argv: vec![path.into()], ..touch(Role::Stdio) };
    let folder = |path: &str, role: Role| Launch { cwd: path.into(), ..touch(role) };
    let its = service(&rig, "x");
    let mut fails = |key: u64, launch: Launch, step: Step, errno: i32| {
        core.spawn(key, launch);
        core.until("it has failed", |core| !matches!(core.kids[&key].process(), Process::Starting));
        assert_eq!(core.kids[&key].process(), Process::Failed { step, errno }, "child {key}");
        core.release(key);
        core.ping();
    };
    fails(1, program("/no/such/program"), Step::Program, libc::ENOENT);
    fails(2, program(&rig.text("data/text")), Step::Program, libc::EACCES);
    fails(3, folder("/no/such/folder", Role::Terminal(SIZE)), Step::Folder, libc::ENOENT);
    fails(4, folder("/bin/sh", Role::Stdio), Step::Folder, libc::ENOTDIR);
    // a link in place of a service's log could have anything written over
    symlink(rig.path("data/text"), place.join("current.log")).unwrap();
    fails(5, touch(its.clone()), Step::Log, libc::ELOOP);
    std::fs::remove_file(place.join("current.log")).unwrap();
    rustix::fs::mknodat(rustix::fs::CWD, place.join("current.log"), rustix::fs::FileType::Fifo, rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR, 0).unwrap();
    fails(8, touch(its.clone()), Step::Log, libc::EINVAL);
    std::fs::remove_file(place.join("current.log")).unwrap();
    // The child now takes the run lock before asking the writer to open (or migrate) the log.
    std::fs::remove_file(place.join("run.lock")).unwrap();
    symlink(rig.path("data/text"), place.join("run.lock")).unwrap();
    fails(6, touch(its.clone()), Step::Lock, libc::ELOOP);
    rig.wait_until("the lock failure", |rig| rig.read("data/services/x/current.log").ends_with('\n'));
    assert_eq!(std::fs::read_to_string(place.join("current.log")).unwrap(), format!("— could not take its run lock: error {}\n", libc::ELOOP));
    std::fs::remove_file(place.join("run.lock")).unwrap();
    fails(7, Launch { argv: vec!["/no/such/program".into()], ..touch(its) }, Step::Program, libc::ENOENT);
    rig.wait_until("the program failure", |rig| rig.read("data/services/x/current.log").contains("could not start its program"));
    let log = std::fs::read_to_string(place.join("current.log")).unwrap();
    assert!(log.ends_with(&format!("— could not start its program: error {}\n", libc::ENOENT)), "{log}");
    // the last one can still be on its way out when its end is told
    assert_eq!(rig.read("data/text"), "#!/bin/sh\n");
    assert!(!rig.path("data/ran").exists());
    rig.wait_until("the last writer ended", |rig| rig.children().is_empty());
    assert_eq!(rig.open_files(), files);
}

/// Waiting for another writer costs only that child, as a slow disk must too.
fn a_start_that_hangs_costs_only_that_child() {
    let mut rig = Rig::waiting(&[("start", 1200)]);
    let mut core = Core::new(&mut rig);
    for n in [8, 9] {
        core.start(&mut rig, n, agent(Role::Stdio, &["echo"]));
    }
    let busy = |name: &str| {
        let role = service(&rig, name);
        let dir = std::fs::File::open(rig.path("data/services").join(name)).unwrap();
        rustix::fs::flock(&dir, rustix::fs::FlockOperation::NonBlockingLockExclusive).unwrap();
        (role, dir)
    };
    let ((late, late_log), (never, _busy)) = (busy("late"), busy("never"));
    let start = Instant::now();
    core.spawn(1, shell(late, "echo it runs; exec sleep 60"));
    core.spawn(2, shell(never, "echo it runs"));
    for n in 0..20 {
        core.input(9, b"x\n");
        core.until_text(9, &format!("{n} x\n"));
    }
    assert!(start.elapsed() < Duration::from_millis(1100), "the others don't wait: {:?}", start.elapsed());
    assert_eq!((core.kids[&1].process(), core.kids[&2].process()), (Process::Starting, Process::Starting));
    // they hold nobody else's pipes open: this one ends when its input does
    core.close_input(8);
    assert_eq!(core.until_exit(8), (Some(0), None));
    assert!(start.elapsed() < Duration::from_millis(1200), "only when the others were gone: {:?}", start.elapsed());
    // nothing is replaced meanwhile
    let (code, _) = core.upgrade(&rig.programs.holder).expect("refused");
    assert_eq!(code, deckhand_holder_wire::message::Code::Busy);

    drop(late_log);
    core.until("the one runs", |core| core.kids[&1].process() == Process::Running);
    rig.guard(core.kids[&1].pid());
    core.until("the other is given up", |core| core.kids[&2].process() != Process::Starting);
    assert!(matches!(core.kids[&2].process(), Process::Failed { step: Step::Time, .. }), "{:?}", core.kids[&2].process());
    assert!((1200..6000).contains(&start.elapsed().as_millis()), "{:?}", start.elapsed());
    core.signal(1, libc::SIGKILL, Whom::Group);
    assert_eq!(core.until_exit(1), (None, Some(libc::SIGKILL)));
    let left = [core.kids[&9].pid()];
    rig.wait_until("nothing is left of it", |rig| rig.children().iter().all(|c| left.contains(c)));
}

fn a_terminal_from_start_to_end() {
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    let script = "stty size; read x; echo \"got $x\"; read x; stty size; exit 7";
    let pid = core.start(&mut rig, 1, shell(Role::Terminal(SIZE), script));
    core.until_text(1, "30 90");
    core.input(1, b"hello\n");
    core.until_text(1, "got hello");
    let front = core.front(1);
    assert!((front.group, front.own, front.same_program, front.line_editing) == (pid, true, true, false), "{front:?}");
    core.say(&ToHolder::Resize { key: key(1), size: Size { columns: 100, rows: 40, width: 0, height: 0 } });
    core.input(1, b"\n");
    core.until_text(1, "40 100");
    assert_eq!(core.until_exit(1), (Some(7), None));
    // its number may be somebody else's by now
    core.signal(1, libc::SIGKILL, Whom::Group);
    core.ping();
    assert_eq!(rig.children(), Vec::<i32>::new(), "it was reaped");

    // one that is let go of is hung up
    let pid = core.start(&mut rig, 2, shell(Role::Terminal(SIZE), "exec sleep 60"));
    let born = process::born(Pid::from_raw(pid).unwrap()).unwrap();
    core.release(2);
    rig.wait_until("it is hung up", |_| process::life(Pid::from_raw(pid).unwrap(), born) == Life::Ended);

    // another program in the same process, and one that takes its keys one by one
    core.start(&mut rig, 3, shell(Role::Terminal(SIZE), "stty -icanon; echo on; exec sleep 60"));
    core.until_text(3, "on");
    rig.wait_until("it is another program", |_| !core.front(3).same_program);
    assert!(core.front(3).line_editing && core.front(3).own);
    // also one that becomes another program at once, before anybody has looked
    for n in 10..20 {
        core.start(&mut rig, n, shell(Role::Terminal(SIZE), "exec sleep 60"));
        rig.wait_until("it is another program", |_| !core.front(n).same_program);
    }
    // a script is what the system runs for it
    let script = rig.path("data/script");
    std::fs::write(&script, "#!/bin/sh\necho runs; read x\n").unwrap();
    std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    core.start(&mut rig, 4, Launch { argv: vec![script.to_str().unwrap().into()], ..shell(Role::Terminal(SIZE), "") });
    core.until_text(4, "runs");
    assert!(core.front(4).same_program);
}

fn a_stdio_child_from_start_to_end() {
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    core.start(&mut rig, 1, agent(Role::Stdio, &["echo"]));
    core.input(1, b"a\nb\n");
    core.until_text(1, "1 b");
    core.close_input(1);
    assert_eq!(core.until_exit(1), (Some(0), None));
    assert_eq!(core.kids[&1].text(), "ready\n0 a\n1 b\nthe end\n");
    // error output comes too, also the last of it, and it may close its output long before it ends
    core.start(&mut rig, 2, shell(Role::Stdio, "echo out; exec >&-; echo one >&2; read x; echo two >&2; kill -TERM $$"));
    core.until_text(2, "out");
    core.input(2, b"\n");
    assert_eq!(core.until_exit(2), (None, Some(libc::SIGTERM)));
    assert_eq!(core.kids[&2].errors, b"one\ntwo\n");
}

fn a_signal_reaches_the_process_or_its_group() {
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    // the other says it itself: until it is a program of its own, the shell's trap is its too
    let two = "trap 'echo told' TERM; sh -c 'echo \"other $$\"; exec sleep 60' & while :; do wait; done";
    for (n, role) in [(1, Role::Terminal(SIZE)), (2, Role::Stdio)] {
        core.start(&mut rig, n, shell(role, two));
        core.until("both run", |core| core.kids[&n].text().ends_with('\n'));
        let other = core.kids[&n].text().trim().strip_prefix("other ").unwrap().parse().unwrap();
        rig.guard(other);
        let runs = || process::life(Pid::from_raw(other).unwrap(), 0) == Life::Runs;
        core.signal(n, libc::SIGTERM, Whom::Process);
        core.until_text(n, "told");
        assert!(runs(), "only the first was told");
        core.signal(n, libc::SIGTERM, Whom::Group);
        rig.wait_until("the other is told too", |_| !runs());
        core.signal(n, libc::SIGKILL, Whom::Process);
        assert_eq!(core.until_exit(n), (None, Some(libc::SIGKILL)));
    }
    if cfg!(target_os = "macos") {
        core.start(&mut rig, 3, shell(Role::Stdio, "exec sleep 60"));
        core.signal(3, 40, Whom::Process); // Linux has that one
        core.refusal();
    }
}

fn text_for_an_idle_shell_is_written_only_there() {
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    let mut ask = 100;
    let mut type_in = |core: &mut Core, n: u64, needs: Needs, text: &str| {
        ask += 1;
        core.say(&ToHolder::InputIfIdle { key: key(n), ask, needs, text: text.as_bytes() });
        core.answer("what became of it", |news| if let News::InputResult(a, result) = news { (*a == ask).then_some(*result) } else { None })
    };
    core.start(&mut rig, 1, shell(Role::Terminal(SIZE), "echo ready; read x; echo \"got $x\"; stty -icanon; echo raw; read y; echo \"and $y\"; read z"));
    core.until_text(1, "ready");
    assert_eq!(type_in(&mut core, 1, Needs::LineEditing, "no\n"), InputResult::Busy, "it takes whole lines, so it isn't at a prompt");
    assert_eq!(type_in(&mut core, 1, Needs::InFront, "one\n"), InputResult::Written);
    core.until_text(1, "raw");
    assert_eq!(type_in(&mut core, 1, Needs::LineEditing, "two\n"), InputResult::Written);
    core.until_text(1, "and two");
    assert!(core.kids[&1].text().contains("got one"));

    // another program in front, in a group of its own
    let pid = core.start(&mut rig, 2, shell(Role::Terminal(SIZE), "set -m; echo ready; sleep 60; echo after; read x; echo \"got $x\"; read x"));
    core.until_text(2, "ready");
    rig.wait_until("the other is in front", |_| ![0, pid].contains(&core.front(2).group));
    let front = core.front(2);
    assert!(!front.own);
    assert_eq!(type_in(&mut core, 2, Needs::InFront, "no\n"), InputResult::Busy);
    process::signal_group(Pid::from_raw(front.group).unwrap(), libc::SIGTERM).unwrap();
    core.until_text(2, "after");
    core.input(2, b"later\n");
    core.until_text(2, "got later");

    // what was typed before still waits
    core.start(&mut rig, 3, shell(Role::Terminal(SIZE), "stty -icanon -echo; echo ready; exec sleep 60"));
    core.until_text(3, "ready");
    core.input(3, &[b'x'; 256 << 10]);
    assert_eq!(type_in(&mut core, 3, Needs::InFront, "no\n"), InputResult::Busy);

    core.signal(1, libc::SIGKILL, Whom::Process);
    core.until_exit(1);
    assert_eq!(type_in(&mut core, 1, Needs::InFront, "no\n"), InputResult::Gone);
}

/// The first process ends at once, and one that it started goes on and writes, for as long as it can.
fn the_end_is_told_though_somebody_still_has_the_output() {
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    let ways: [(_, _, &[&str]); 3] = [(1, Role::Terminal(SIZE), &["leaves", "0"]), (2, Role::Terminal(SIZE), &["leaves", "300"]), (3, Role::Stdio, &["leaves", "300", "in a group of its own"])];
    for (n, role, words) in ways {
        let (start, late) = (Instant::now(), words[1]);
        core.start(&mut rig, n, agent(role, words));
        assert_eq!(core.until_exit(n), (Some(0), None));
        assert!(start.elapsed() < Duration::from_secs(3), "child {n}: nobody waits for the other one: {:?}", start.elapsed());
        let (first, all) = ("the first says this\n", core.kids[&n].text().replace('\r', ""));
        let rest = all.strip_prefix(first).unwrap_or_else(|| panic!("child {n}: {all:?}"));
        // on a terminal nobody can tell whose bytes are whose, if both have written by then
        assert!(rest.is_empty() || (late == "0" && rest.replace("the second says this\n", "").len() < 21), "child {n}: {all:?}");
        let length = core.kids[&n].output.len();
        core.ping();
        std::thread::sleep(Duration::from_millis(400));
        core.ping();
        assert_eq!(core.kids[&n].output.len(), length, "child {n}: nothing comes after the end");
    }
    let other = String::from_utf8_lossy(&core.kids[&3].errors).trim().parse().unwrap();
    rig.guard(other);
    assert_eq!(process::life(Pid::from_raw(other).unwrap(), 0), Life::Runs, "whoever leads a group of its own goes on");
}

/// v1's own case: `mod_exec_times_out_and_kills_the_group`. Its number is its group's until the holder has reaped it.
fn what_a_child_leaves_in_its_group_ends_with_it() {
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    for n in 1..=20 {
        core.start(&mut rig, n, shell(Role::Stdio, "sleep 300 & echo $!"));
        assert_eq!(core.until_exit(n), (Some(0), None));
        is_gone(&mut rig, &core, n);
    }
    // And when the system ends the holder: the first does as it is told, and the other doesn't.
    core.start(&mut rig, 21, shell(Role::Stdio, "trap '' TERM; sleep 300 & trap - TERM; echo $!; wait"));
    core.until_text(21, "\n");
    process::signal(Pid::from_raw(rig.pid()).unwrap(), libc::SIGTERM).unwrap();
    is_gone(&mut rig, &core, 21);
}
/// The other one, whose number this child has printed.
pub fn is_gone(rig: &mut Rig, core: &Core, n: u64) {
    let other = core.kids[&n].text().trim().parse().unwrap();
    rig.guard(other);
    rig.wait_until("what it left is gone", |_| process::life(Pid::from_raw(other).unwrap(), 0) == Life::Ended);
}

/// Many that write as much as fits, and end in the same moment, while a core is there, and while none is.
fn last_words_are_never_lost() {
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    let mut n = 0;
    for with_a_core in [true, false] {
        let sizes = [0, 1, 500, 3_000, 4_096, 12_000, 60_000];
        let mut asked = vec![];
        for size in sizes {
            for role in [Role::Terminal(SIZE), Role::Stdio] {
                for _ in 0..3 {
                    n += 1;
                    let script = format!("read x; head -c {size} /dev/zero | tr '\\0' x; exit 5");
                    core.start(&mut rig, n, shell(role.clone(), &script));
                    asked.push((n, size));
                }
            }
        }
        for (n, _) in &asked {
            core.input(*n, b"\n");
        }
        if !with_a_core {
            core.ping();
            core.leave();
            std::thread::sleep(Duration::from_millis(500));
            core.attach(&mut rig);
        }
        for (n, size) in asked {
            assert_eq!(core.until_exit(n), (Some(5), None));
            let printed = core.kids[&n].output.iter().filter(|b| **b == b'x').count();
            assert_eq!(printed, size, "child {n}, {:?}, with a core: {with_a_core}", core.kids[&n].kind);
            core.release(n);
        }
    }
}

fn a_stdio_child_waits_for_the_core_and_loses_nothing() {
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    core.silent = true;
    core.start(&mut rig, 1, agent(Role::Stdio, &["numbers", "0"]));
    core.start(&mut rig, 2, agent(Role::Stdio, &["echo"]));
    let held = deckhand_holder_wire::limits::OUTPUT_HELD_MAX;
    core.until("its buffer is full", |core| core.kids[&1].output.len() == held);
    for n in 0..20 {
        core.input(2, b"x\n");
        core.until_text(2, &format!("{n} x\n"));
    }
    assert_eq!(core.kids[&1].output.len(), held, "it waits, and nobody else does");
    // a new core that has stored nothing of the last piece
    core.leave();
    core.kids.get_mut(&1).unwrap().output.truncate(held / 2);
    core.silent = false;
    core.attach(&mut rig);
    core.until("it goes on", |core| core.kids[&1].output.len() > 4 * held);
    crate::agent::check_numbers(&core.kids[&1].output);
    // input that nobody reads: what fits is taken, and what doesn't is refused whole
    let pid = core.start(&mut rig, 3, shell(Role::Stdio, "exec sleep 60"));
    let most = deckhand_holder_wire::limits::INPUT_HELD_MAX;
    core.input(3, &vec![b'x'; most + (1 << 20)]);
    assert_eq!(core.refusal().0, deckhand_holder_wire::message::Code::InputFull);
    core.ping();
    core.leave();
    core.kids.get_mut(&3).unwrap().input.clear();
    core.attach(&mut rig);
    let taken = core.kids[&3].record.as_ref().unwrap().input.accepted as usize;
    assert!((most - (64 << 10)..=most + (64 << 10)).contains(&taken), "{taken}");
    // and the end of everything doesn't wait for it
    core.goodbye(Leave::EndAll);
    rig.wait_until("it ends", Rig::has_ended);
    assert_eq!(process::life(Pid::from_raw(pid).unwrap(), 0), Life::Ended);
}
