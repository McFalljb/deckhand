//! How a holder's life goes and ends, its log, and the core that it starts again.

use std::time::{Duration, Instant};

use deckhand_holder_wire::launch::Role;
use deckhand_holder_wire::message::{Leave, Supervise, ToHolder};
use deckhand_os::places::{self, Cores};
use deckhand_os::process::{self, Life};
use deckhand_os::sock;
use rustix::process::Pid;

use crate::core::{Core, News};
use crate::rig::{Rig, SIZE, copy_signed, service, shell};
use crate::upgrades::fails_to_start;

pub const TESTS: &[(&str, fn())] = &[
    ("a_test_that_is_killed_leaves_nothing", a_test_that_is_killed_leaves_nothing),
    ("everything_ends_when_a_core_says_so", everything_ends_when_a_core_says_so),
    ("everything_ends_when_the_system_says_so", everything_ends_when_the_system_says_so),
    ("who_says_much_while_it_cleans_up_can_do_so", who_says_much_while_it_cleans_up_can_do_so),
    ("it_ends_by_itself_when_nobody_needs_it", it_ends_by_itself_when_nobody_needs_it),
    ("a_second_holder_ends_and_says_so", a_second_holder_ends_and_says_so),
    ("the_next_holder_waits_for_one_that_is_ending", the_next_holder_waits_for_one_that_is_ending),
    ("who_started_it_isnt_kept_waiting", who_started_it_isnt_kept_waiting),
    ("its_log_is_bounded_and_goes_on_if_somebody_takes_it_away", its_log_is_bounded_and_goes_on_if_somebody_takes_it_away),
    ("a_crashed_core_is_started_again_and_is_nobodys_child", a_crashed_core_is_started_again_and_is_nobodys_child),
    ("a_program_that_is_no_core_is_never_started", a_program_that_is_no_core_is_never_started),
    ("one_that_never_ran_doesnt_hold_up_the_end", one_that_never_ran_doesnt_hold_up_the_end),
    #[cfg(target_os = "linux")]
    ("a_core_that_couldnt_be_forked_is_tried_again", a_core_that_couldnt_be_forked_is_tried_again),
];

/// The holder, one that doesn't care, and one with another one that nobody knows of.
fn a_test_that_is_killed_leaves_nothing() {
    crate::guard::a_test_that_is_killed_leaves_nothing(4);
}
pub fn is_killed() -> ! {
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    let stays = "trap '' HUP TERM; echo on; while :; do sleep 1; done";
    let waits = format!("(while [ ! -e {} ]; do sleep 1; done) >/dev/null 2>&1 & echo on; read x", rig.text("data/go"));
    core.start(&mut rig, 1, shell(Role::Terminal(SIZE), stays));
    core.start(&mut rig, 2, shell(Role::Stdio, &waits));
    core.until("they are ready", |core| [1, 2].iter().all(|n| core.kids[n].text().contains("on")));
    crate::guard::is_killed(rig.folder.path())
}

/// One that doesn't care, one that cleans up, and a service.
fn three(rig: &mut Rig, core: &mut Core) -> Vec<(Pid, u64)> {
    let role = service(rig, "a");
    // a shell says so when a program of its own is ended, and that has to go somewhere
    let cleans = |what: &str| format!("trap 'echo {what} >> {}; exit 0' TERM; echo on; while :; do sleep 0.05; done", rig.text("data/said"));
    let (one, two) = (cleans("stdio"), cleans("service"));
    let pids = [
        core.start(rig, 1, shell(Role::Terminal(SIZE), "trap '' HUP TERM; echo on; while :; do sleep 0.05; done")),
        core.start(rig, 2, shell(Role::Stdio, &one)),
        core.start(rig, 3, shell(role, &two)),
    ];
    core.until("they are ready", |core| [1, 2].iter().all(|n| core.kids[n].text().contains("on")));
    rig.wait_until("the service too", |rig| rig.read("data/services/a/current.log").ends_with("on\n"));
    pids.map(|pid| Pid::from_raw(pid).map(|pid| (pid, process::born(pid).unwrap())).unwrap()).into()
}

fn have_ended(rig: &Rig, pids: &[(Pid, u64)]) {
    assert!(pids.iter().all(|(pid, born)| process::life(*pid, *born) == Life::Ended));
    assert_eq!(rig.socket(), None);
    assert_eq!(std::fs::read_dir(rig.path("run/v2")).unwrap().filter(|e| e.as_ref().unwrap().path().extension().unwrap() == "sock").count(), 0, "its socket is gone");
    let mut said: Vec<_> = rig.read("data/said").lines().map(String::from).collect();
    said.sort_unstable();
    assert_eq!(said, ["service", "stdio"], "they could clean up");
}

fn everything_ends_when_a_core_says_so() {
    let mut rig = Rig::waiting(&[("end", 300)]);
    let mut core = Core::new(&mut rig);
    let pids = three(&mut rig, &mut core);
    let start = Instant::now();
    core.goodbye(Leave::EndAll);
    rig.wait_until("it ends", Rig::has_ended);
    assert!((300..1800).contains(&start.elapsed().as_millis()), "one didn't want to, and has 300 ms: {:?}", start.elapsed());
    have_ended(&rig, &pids);
    assert!(rig.holder.wait().unwrap().success());
}

/// At a logout, or by `launchctl bootout` and `systemctl stop`. An upgrade before it changes nothing, nor one that failed.
fn everything_ends_when_the_system_says_so() {
    let mut rig = Rig::waiting(&[("end", 300)]);
    let mut core = Core::new(&mut rig);
    let pids = three(&mut rig, &mut core);
    assert_eq!(core.upgrade(&rig.programs.holder), None);
    core.attach(&mut rig);
    fails_to_start(&rig, &mut core);
    process::signal(Pid::from_raw(rig.pid()).unwrap(), libc::SIGTERM).unwrap();
    let start = Instant::now();
    rig.wait_until("it ends", Rig::has_ended);
    assert!(start.elapsed() < Duration::from_millis(2500), "{:?}", start.elapsed());
    have_ended(&rig, &pids);
    assert!(rig.holder.wait().unwrap().success());
}

/// More than its pipes hold and the holder keeps, on both. Nobody wants it, but it has to go somewhere, or it never comes to
/// its end.
fn who_says_much_while_it_cleans_up_can_do_so() {
    for system in [true, false] {
        let mut rig = Rig::new();
        let mut core = Core::new(&mut rig);
        let much = "head -c 3000000 /dev/zero";
        let script = format!("trap '{much}; {much} >&2; echo done > {}; exit 0' TERM; echo on; while :; do sleep 0.02; done", rig.text("data/said"));
        core.start(&mut rig, 1, shell(Role::Stdio, &script));
        core.until_text(1, "on");
        if system {
            process::signal(Pid::from_raw(rig.pid()).unwrap(), libc::SIGTERM).unwrap();
        } else {
            core.goodbye(Leave::EndAll);
        }
        rig.wait_until("it ends", Rig::has_ended);
        assert!(rig.path("data/said").exists(), "it was ended before it had cleaned up; the system asked: {system}");
    }
}

fn it_ends_by_itself_when_nobody_needs_it() {
    let mut rig = Rig::waiting(&[("idle", 300)]);
    let mut core = Core::new(&mut rig);
    core.start(&mut rig, 1, shell(Role::Terminal(SIZE), "read x"));
    core.goodbye(Leave::Stay);
    std::thread::sleep(Duration::from_millis(400));
    assert!(!rig.has_ended(), "a child runs");
    core.attach(&mut rig);
    core.input(1, b"\n");
    core.until_exit(1);
    core.release(1);
    core.goodbye(Leave::Stay);
    let start = Instant::now();
    rig.wait_until("it ends", Rig::has_ended);
    assert!((290..3300).contains(&start.elapsed().as_millis()), "{:?}", start.elapsed());
    assert_eq!(rig.socket(), None);
    assert!(rig.holder.wait().unwrap().success());
}

/// For the end of a pipe that it left open for the holder by mistake: that would come only when the holder ends.
fn who_started_it_isnt_kept_waiting() {
    let (mut ours, left_open) = std::io::pipe().unwrap();
    let mut rig = Rig::with(|command| crate::rig::before(command, move || deckhand_os::fd::pass_on(&left_open)));
    assert!(crate::rig::readable(&ours, Duration::from_secs(5)), "it is still open");
    assert_eq!(std::io::Read::read(&mut ours, &mut [0]).unwrap(), 0);
    assert!(!rig.has_ended());
}

fn its_log_is_bounded_and_goes_on_if_somebody_takes_it_away() {
    let mut rig = Rig::with(|_| {});
    let place = rig.path("run/v2");
    let mut core = Core::new(&mut rig);
    // another holder left a full file; this one goes on in it
    std::fs::write(place.join("holder.log"), vec![b'x'; (1 << 20) + 5]).unwrap();
    core.leave();
    core.attach(&mut rig);
    rig.wait_until("it wrote something", |rig| rig.log().contains("a core attached"));
    assert!(rig.log().len() < 10_000 && rig.log().lines().all(|line| line.contains("deckhand-core[")), "{}", rig.log());
    assert_eq!(std::fs::metadata(place.join("holder.log.1")).unwrap().len(), (1 << 20) + 5);
    // somebody took it away
    std::fs::remove_file(place.join("holder.log")).unwrap();
    core.leave();
    core.attach(&mut rig);
    rig.wait_until("there is a new one", |rig| rig.log().contains("a core attached"));
}

const ONE: &str = "1.0-00000000000a";
const TWO: &str = "2.0-00000000000b";

/// As an installer leaves it.
fn install(rig: &Rig, version: &str, name: &str) -> std::path::PathBuf {
    let program = Cores::of(&rig.path("data")).program(version, places::CORE);
    std::fs::create_dir_all(program.parent().unwrap()).unwrap();
    copy_signed(&std::env::current_exe().unwrap(), &program, name)
}
fn watch(core: &mut Core, program: &str) -> deckhand_holder_wire::record::Supervision {
    core.say(&ToHolder::Supervise(Supervise::Watch { program }));
    core.answer("how the watch stands", |news| if let News::Supervision(it) = news { Some(*it) } else { None })
}

fn a_crashed_core_is_started_again_and_is_nobodys_child() {
    let mut rig = Rig::waiting(&[("again", 100)]);
    let mut core = Core::new(&mut rig);
    for version in [ONE, TWO] {
        install(&rig, version, "dev.deckhand.core");
    }
    let cores = Cores::of(&rig.path("data"));
    let choose = |choice: &str, links: &[(&str, &str)]| {
        std::fs::create_dir(cores.folder().join(choice)).unwrap();
        for (name, version) in links {
            std::os::unix::fs::symlink(format!("../{version}"), cores.folder().join(choice).join(name)).unwrap();
        }
        let _ = std::fs::remove_file(cores.folder().join("chosen"));
        std::os::unix::fs::symlink(choice, cores.folder().join("chosen")).unwrap();
    };
    choose("choice-0000000000000001", &[("current", TWO)]);
    assert!(!watch(&mut core, "/no/longer/there/deckhand-core-serve").previous);
    let launched = |rig: &mut Rig, times: usize| {
        rig.wait_until("a core is started", |rig| std::fs::read_to_string(rig.path("data/launched")).unwrap_or_default().lines().count() >= times);
        rig.read("data/launched").lines().last().unwrap().to_owned()
    };
    let start = Instant::now();
    core.leave();
    let line = launched(&mut rig, 1);
    assert!((100..1600).contains(&start.elapsed().as_millis()), "{:?}", start.elapsed());
    let program = cores.program(TWO, places::CORE);
    let rest = line.strip_prefix(&format!("{} parent=", program.display())).unwrap_or_else(|| panic!("{line}"));
    let (parent, rest) = rest.split_once(' ').unwrap();
    assert_ne!(parent.parse::<i32>().unwrap(), rig.pid(), "it isn't the holder's child");
    assert_eq!(rest, format!("leads=true open=[0, 1, 2] run={}", rig.text("run")));
    assert_eq!(rig.children(), Vec::<i32>::new());
    assert_eq!(rig.read("run/v2/core.log"), "a core's own words\n");

    // the user goes back to the one before, while the holder runs
    choose("choice-0000000000000002", &[("current", TWO), ("previous", ONE)]);
    core.attach(&mut rig);
    assert!(watch(&mut core, "/no/longer/there/deckhand-core-serve").previous);
    choose("choice-0000000000000003", &[("current", ONE), ("previous", TWO), ("turned-away", TWO)]);
    core.leave();
    let line = launched(&mut rig, 2);
    assert!(line.starts_with(&cores.program(ONE, places::CORE).display().to_string()), "{line}");
}

/// Also while the first one is upgraded, when its lock goes from one program to the next.
fn a_second_holder_ends_and_says_so() {
    let mut rig = Rig::waiting(&[("other", 300)]);
    let mut core = Core::new(&mut rig);
    core.ping();
    let start = Instant::now();
    let mut second = rig.another();
    while second.0.try_wait().unwrap().is_none() {
        assert!(start.elapsed() < crate::rig::SOON);
        assert_eq!(core.upgrade(&rig.programs.holder), None);
        core.attach(&mut rig);
    }
    assert_eq!(second.0.wait().unwrap().code(), Some(3));
    assert!(start.elapsed() >= Duration::from_millis(300), "one that is ending would have had this time: {:?}", start.elapsed());
    assert!(rig.log().contains("a session holder runs here already, so this one ends"), "{}", rig.log());
    assert_eq!((rig.has_lock(), places::holder_sockets(&rig.path("run")).unwrap().len()), (true, 1));
    core.ping();

    // where nobody can say that it is the only one, there is no holder either
    let folder = crate::rig::folder();
    std::fs::create_dir(folder.path().join("run/elsewhere")).unwrap();
    std::os::unix::fs::symlink("elsewhere", folder.path().join("run/v2")).unwrap();
    let mut without = std::process::Command::new(&rig.programs.holder);
    without.args(["hold", "--run"]).arg(folder.path().join("run")).arg("--data").arg(folder.path().join("data"));
    assert_eq!(without.output().unwrap().status.code(), Some(1));
    assert_eq!(std::fs::read_dir(folder.path().join("run/elsewhere")).unwrap().count(), 0);
}

/// It was told to end by the system, and one of its programs takes its time. The next one listens only when it is gone, and
/// takes away what others left that were killed.
fn the_next_holder_waits_for_one_that_is_ending() {
    let mut rig = Rig::waiting(&[("end", 300)]);
    let mut core = Core::new(&mut rig);
    drop(sock::listen(&rig.path("run/v2/holder-00000001.sock")).unwrap()); // a dead one's
    core.start(&mut rig, 1, shell(Role::Stdio, "trap '' TERM; echo ready; while :; do sleep 0.05; done"));
    core.until_text(1, "ready\n");
    let first = rig.socket().unwrap();
    let [slow] = rig.children()[..] else { panic!("it has one program: {:?}", rig.children()) };
    let slow = Pid::from_raw(slow).unwrap();
    let born = process::born(slow).unwrap();
    process::signal(Pid::from_raw(rig.pid()).unwrap(), libc::SIGTERM).unwrap();
    let mut second = rig.another();
    rig.wait_until("the second one listens", |rig| {
        let is_there = places::holder_sockets(&rig.path("run")).unwrap().iter().any(|path| *path != first && sock::connect(path).is_ok());
        // (the first one's lock goes a moment before its process counts as ended. Its program goes before both.)
        assert!(!is_there || process::life(slow, born) == process::Life::Ended, "both of them are there");
        is_there
    });
    rig.wait_until("the first one has ended", Rig::has_ended);
    assert!(second.0.try_wait().unwrap().is_none());
    assert_eq!((rig.has_lock(), places::holder_sockets(&rig.path("run")).unwrap().len()), (true, 1));
}

/// Its start hangs, and is over as soon as it is told to end.
fn one_that_never_ran_doesnt_hold_up_the_end() {
    let mut rig = Rig::waiting(&[("end", 10_000)]);
    let mut core = Core::new(&mut rig);
    let role = service(&rig, "hangs");
    let owner = rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR;
    rustix::fs::mknodat(rustix::fs::CWD, rig.path("data/services/hangs/current.log"), rustix::fs::FileType::Fifo, owner, 0).unwrap();
    core.spawn(1, shell(role, "echo never"));
    core.ping();
    rig.wait_until("it is being started", |rig| rig.children().len() == 1);
    let start = Instant::now();
    process::signal(Pid::from_raw(rig.pid()).unwrap(), libc::SIGTERM).unwrap();
    rig.wait_until("it ends", Rig::has_ended);
    assert!(start.elapsed().as_millis() < 5000, "it was waited for, which takes ten seconds: {:?}", start.elapsed());
}

/// The holder may have one more process than itself: enough for the one that starts the core, and not for the core.
#[cfg(target_os = "linux")]
fn a_core_that_couldnt_be_forked_is_tried_again() {
    use rustix::process::{Resource, Rlimit, setrlimit};
    let mut rig = Rig::begun(&[("again", 100)], |command| {
        crate::rig::before(command, || {
            // Those of this user are counted, but in a namespace of its own only the ones that are in it
            // SAFETY: a system call with a number only.
            if unsafe { libc::unshare(libc::CLONE_NEWUSER) } == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(setrlimit(Resource::Nproc, Rlimit { current: Some(2), maximum: Some(2) })?)
        });
    });
    let mut core = Core::new(&mut rig);
    let program = install(&rig, ONE, "dev.deckhand.core");
    watch(&mut core, program.to_str().unwrap());
    let start = Instant::now();
    core.leave();
    rig.wait_until("it is tried twice", |rig| rig.log().matches("the core couldn't be started").count() == 2);
    assert!((300..1800).contains(&start.elapsed().as_millis()), "after 100 ms and 200 more: {:?}", start.elapsed());
    assert!(!rig.log().contains("started the core again") && rig.log().contains("os error 11"), "{}", rig.log());
}

fn a_program_that_is_no_core_is_never_started() {
    let mut rig = Rig::waiting(&[("again", 20)]);
    let mut core = Core::new(&mut rig);
    // right by its name, and wrong by what it is
    let program = install(&rig, ONE, "dev.deckhand.other");
    if cfg!(target_os = "linux") {
        std::fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o777)).unwrap(); // anybody could have written it
    }
    watch(&mut core, program.to_str().unwrap());
    core.leave();
    rig.wait_until("it is refused", |rig| rig.log().contains("it isn't one of ours"));
    assert!(!rig.path("data/launched").exists());
    // and one with another name isn't even looked at
    core.attach(&mut rig);
    watch(&mut core, "/bin/sh");
    core.leave();
    rig.wait_until("it is refused", |rig| rig.log().contains("/bin/sh isn't a deckhand-core-serve"));
}
