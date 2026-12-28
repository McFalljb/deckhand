//! Services: their log, their lock, and that they go on whatever becomes of cores and holders.

use std::path::Path;

use deckhand_holder_wire::launch::{self, Launch, Role};
use deckhand_holder_wire::message::Whom;
use deckhand_holder_wire::record::{Process, Step};
use deckhand_os::process::{self, Life};
use deckhand_os::receipt::{Attempt, Decision, WITNESS, WITNESS_FD};
use rustix::fs::{FlockOperation, flock};
use rustix::process::Pid;

use crate::core::Core;
use crate::rig::{Rig, agent, service, shell};

pub const TESTS: &[(&str, fn())] = &[
    ("receipt_fences_exec", receipt_fences_exec),
    ("receipt_survives_holder_loss_without_either_descriptor", receipt_survives_holder_loss_without_either_descriptor),
    ("receipt_distinguishes_a_detached_inheritor_from_a_later_occupant", receipt_distinguishes_a_detached_inheritor_from_a_later_occupant),
    ("a_service_is_started_once_and_says_so_in_its_log", a_service_is_started_once_and_says_so_in_its_log),
    ("a_service_loses_no_line_and_keeps_its_pid", a_service_loses_no_line_and_keeps_its_pid),
];

fn a_service_is_started_once_and_says_so_in_its_log() {
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    let role = service(&rig, "a");
    let log = "data/services/a/current.log";
    std::fs::write(rig.path(log), "from before\n").unwrap();
    // what it starts goes on after it, and has the lock too
    let pid = core.start(&mut rig, 1, shell(role.clone(), "echo out; echo err >&2; cat; sleep 60 & echo \"left $!\"; exit 3"));
    assert_eq!(core.until_exit(1), (Some(3), None));
    let text = rig.read(log);
    let left = text.lines().last().unwrap().strip_prefix("left ").unwrap().parse().unwrap();
    rig.guard(left);
    assert_eq!(text, format!("from before\n— started pid {pid}, spec abc123…\nout\nerr\nleft {left}\n"));

    let lock = std::fs::File::open(rig.path("data/services/a/run.lock")).unwrap();
    let is_free = || flock(&lock, FlockOperation::NonBlockingLockExclusive).map(|()| flock(&lock, FlockOperation::Unlock).unwrap()).is_ok();
    assert!(!is_free(), "somebody of it still runs");
    core.spawn(2, shell(role.clone(), "echo again"));
    core.until("it is told", |core| core.kids[&2].process() != Process::Starting);
    assert_eq!(core.kids[&2].process(), Process::Failed { step: Step::Lock, errno: libc::EWOULDBLOCK });
    assert_eq!(rig.read(log), format!("{text}— already running: another one of this service has its run lock\n"));

    // SAFETY: a system call with numbers only; the process is one of this test's.
    unsafe { libc::kill(left, libc::SIGKILL) };
    rig.wait_until("nobody of it runs", |_| is_free());
    core.start(&mut rig, 3, shell(role, "echo again; exec sleep 60"));
    rig.wait_until("it runs again", |rig| rig.read(log).ends_with("again\n"));
}

/// It writes a line every 200 microseconds, while the core dies and comes again and the holder is replaced three times.
fn a_service_loses_no_line_and_keeps_its_pid() {
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    let role = service(&rig, "a");
    let pid = core.start(&mut rig, 1, agent(role, &["numbers", "200"]));
    let log = "data/services/a/current.log";
    let goes_on = |rig: &mut Rig| {
        let before = rig.read(log).len();
        rig.wait_until("it goes on writing", |rig| rig.read(log).len() > before + 100);
    };
    for round in 0..3 {
        core.leave();
        goes_on(&mut rig);
        core.attach(&mut rig);
        assert_eq!(core.upgrade(&rig.programs.holder), None, "round {round}");
        goes_on(&mut rig);
        core.attach(&mut rig);
        assert_eq!((core.kids[&1].process(), core.kids[&1].pid()), (Process::Running, pid));
    }
    core.signal(1, libc::SIGTERM, Whom::Group);
    assert_eq!(core.until_exit(1), (None, Some(libc::SIGTERM)));
    let text = rig.read(log);
    let (first, lines) = text.split_once('\n').unwrap();
    assert_eq!(first, format!("— started pid {pid}, spec abc123…"));
    crate::agent::check_numbers(lines.as_bytes());
}

fn isolated() -> Rig {
    Rig::with(|command| {
        let home = command.get_args().last().unwrap().to_owned();
        command.env_clear().env("HOME", home).env("PATH", "/usr/bin:/bin");
    })
}

fn receipted(rig: &Rig, id: u64, action: &[&str]) -> (Attempt, Launch) {
    let Role::Service(files) = service(rig, "proof") else { unreachable!() };
    let directory = rig.text(&format!("data/attempt-{id}"));
    let receipt = Attempt::create(Path::new(&directory), id).unwrap();
    let wire = launch::Attempt { directory, device: receipt.device, inode: receipt.inode, attempt: id };
    let mut launch = agent(Role::ReceiptedService(files, wire), action);
    launch.env.push(format!("HOME={}", rig.text("data")));
    (receipt, launch)
}

fn receipt_fences_exec() {
    let mut rig = isolated();
    let mut core = Core::new(&mut rig);
    assert!(core.attached.as_ref().unwrap().holder.revision >= launch::SERVICE_RECEIPT_REVISION);
    let log = "data/services/proof/current.log";
    for n in 1..=5 {
        let (attempt, mut launch) = receipted(&rig, n, &["about"]);
        let path = rig.path(&format!("data/attempt-{n}"));
        let _occupant = if n == 1 || n == 4 {
            let lock = std::fs::File::create(rig.path("data/services/proof/run.lock")).unwrap();
            flock(&lock, FlockOperation::NonBlockingLockExclusive).unwrap();
            Some(lock)
        } else {
            None
        };
        match n {
            1 => {
                assert_eq!(attempt.cancel(n), Ok(Decision::Cancelled));
                std::fs::write(rig.path(log), "replacement\n").unwrap();
            }
            2 => std::fs::write(path.join("prepared"), "partial").unwrap(),
            3 => {
                std::fs::rename(&path, rig.path("data/old")).unwrap();
                Attempt::create(&path, n).unwrap();
            }
            4 => {}
            _ => launch.argv[0] = rig.text("data/no-program"),
        }
        core.spawn(n, launch);
        core.until("failed before exec", |core| core.kids[&n].process() != Process::Starting);
        let Process::Failed { step, .. } = core.kids[&n].process() else { panic!("attempt {n} ran") };
        if n < 4 {
            assert_eq!(rig.read(log), "replacement\n", "an unpublished attempt touched the log");
            assert_eq!(step, Step::Prepare);
        } else if n == 4 {
            assert_eq!(step, Step::Lock);
            assert!(rig.read(log).contains("already running"));
            assert!(matches!(attempt.read(n), Ok(Some(Decision::Prepared(_)))));
        } else {
            assert_eq!(step, Step::Program);
            assert!(matches!(attempt.cancel(n), Ok(Decision::Prepared(_))), "publication before even a failed exec");
        }
        core.release(n);
    }
}

fn receipt_survives_holder_loss_without_either_descriptor() {
    let mut rig = isolated();
    let mut core = Core::new(&mut rig);
    let dir = rig.path("data/attempt-1");
    let (attempt, launch) = receipted(&rig, 1, &["close-locks", dir.to_str().unwrap()]);
    core.spawn(23, launch); // never read the PID from the holder
    rig.wait_until("the program ran", |_| std::fs::metadata(dir.join("executed")).is_ok_and(|m| m.len() > 0));
    let pid = rig.read("data/attempt-1/executed").parse().unwrap();
    rig.guard(pid);
    rig.holder.kill().unwrap();
    rig.holder.wait().unwrap();
    let Decision::Prepared(ready) = attempt.cancel(23).unwrap() else { panic!("ran without a recoverable identity") };
    assert_eq!(ready.pid, Pid::from_raw(pid).unwrap());
    assert_ne!(ready.born, 0);
    assert_eq!(process::life(ready.pid, ready.born), Life::Runs);
    assert!(rig.read("data/services/proof/current.log").contains("open=[0, 1, 2, 100, 101]"));
    let run = rig.path("data/services/proof/run.lock");
    assert!(!ready.inherited_by(ready.pid, ready.born, &run, &dir));
    for path in [run, dir.join(WITNESS)] {
        flock(std::fs::File::open(path).unwrap(), FlockOperation::NonBlockingLockExclusive).unwrap();
    }
}

fn receipt_distinguishes_a_detached_inheritor_from_a_later_occupant() {
    let mut rig = isolated();
    let mut core = Core::new(&mut rig);
    let (first, launch) = receipted(&rig, 1, &["leaves", "30", "in a group of its own"]);
    let leader = core.start(&mut rig, 11, launch);
    assert_eq!(core.until_exit(11), (Some(0), None));
    let left = rig.read("data/services/proof/current.log").lines().find_map(|line| line.parse().ok()).unwrap();
    rig.guard(left);
    let left = Pid::from_raw(left).unwrap();
    let born = process::born(left).unwrap();
    let run = rig.path("data/services/proof/run.lock");
    let dir = rig.path("data/attempt-1");
    let Some(Decision::Prepared(ready)) = first.read(11).unwrap() else { unreachable!() };
    assert_eq!(ready.pid, Pid::from_raw(leader).unwrap());
    assert_eq!(Some(ready.born), core.kids[&11].record.as_ref().unwrap().program.map(|p| p.born));
    assert!(ready.inherited_by(left, born, &run, &dir));
    for wrong in [0, born + 1] {
        assert!(!ready.inherited_by(left, wrong, &run, &dir));
    }
    let (dev, ino) = ready.witness;
    process::signal_fd_flock_holder(left, born, WITNESS_FD, &dir.join(WITNESS), dev, ino, libc::SIGTERM).unwrap();
    rig.wait_until("the inheritor ended", |_| process::life(left, born) == Life::Ended);
    let (second, launch) = receipted(&rig, 2, &["numbers", "20000"]);
    let later = Pid::from_raw(core.start(&mut rig, 12, launch)).unwrap();
    let Some(Decision::Prepared(other)) = second.read(12).unwrap() else { unreachable!() };
    assert_eq!(other.run, ready.run);
    assert!(other.inherited_by(later, other.born, &run, &rig.path("data/attempt-2")));
    assert!(!ready.inherited_by(later, other.born, &run, &dir));
    assert_eq!(process::life(later, other.born), Life::Runs);
}
