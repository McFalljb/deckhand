//! Services: their log, their lock, and that they go on whatever becomes of cores and holders.

use deckhand_holder_wire::message::Whom;
use deckhand_holder_wire::record::{Process, Step};
use rustix::fs::{FlockOperation, flock};

use crate::core::Core;
use crate::rig::{Rig, agent, service, shell};

pub const TESTS: &[(&str, fn())] =
    &[("a_service_is_started_once_and_says_so_in_its_log", a_service_is_started_once_and_says_so_in_its_log), ("a_service_loses_no_line_and_keeps_its_pid", a_service_loses_no_line_and_keeps_its_pid)];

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
