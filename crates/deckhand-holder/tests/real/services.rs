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
    ("service_log_refused_duplicate_cannot_rotate_live_output", service_log_refused_duplicate_cannot_rotate_live_output),
    ("service_log_restart_preserves_oversized_output_and_refuses_busy_migration", service_log_restart_preserves_oversized_output_and_refuses_busy_migration),
    ("service_log_failure_is_retold_after_the_holder_log_recovers", service_log_failure_is_retold_after_the_holder_log_recovers),
    ("service_log_writer_exit_behind_a_tracked_child_is_not_stranded", service_log_writer_exit_behind_a_tracked_child_is_not_stranded),
    ("service_log_writer_death_is_reported_while_the_service_lives", service_log_writer_death_is_reported_while_the_service_lives),
    ("service_log_is_one_pipe_until_the_last_descendant", service_log_is_one_pipe_until_the_last_descendant),
    ("service_log_refuses_aliases_before_exec", service_log_refuses_aliases_before_exec),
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
    rig.wait_until("the descendant was named", |rig| rig.read(log).contains("left "));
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
    rig.wait_until("the refusal was logged", |rig| rig.read(log).contains("already running"));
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
    assert!(core.attached.as_ref().unwrap().holder.revision >= launch::SERVICE_LOG_WRITER_REVISION);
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
            rig.wait_until("the refusal was logged", |rig| rig.read(log).contains("already running"));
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
    rig.wait_until("the writer drained the descriptor list", |rig| rig.read("data/services/proof/current.log").contains("open=[0, 1, 2, 100, 101]"));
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
    rig.wait_until("the inheritor was named", |rig| rig.read("data/services/proof/current.log").lines().any(|line| line.parse::<i32>().is_ok()));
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

fn service_log_is_one_pipe_until_the_last_descendant() {
    let mut rig = isolated();
    let mut core = Core::new(&mut rig);
    let gate = rig.text("data/after");
    rustix::fs::mknodat(rustix::fs::CWD, gate.as_str(), rustix::fs::FileType::Fifo, rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR, 0).unwrap();
    let mut release = std::fs::File::options().read(true).write(true).open(&gate).unwrap();
    let (_, launch) = receipted(&rig, 1, &["log-after", &gate]);
    let log = "data/services/proof/current.log";
    // A sparse fixture leaves only four bytes before the real boundary. Even our first line must split.
    let old = std::fs::File::create(rig.path(log)).unwrap();
    let limit = 10 << 20;
    old.set_len(limit - 4).unwrap();
    let pid = core.start(&mut rig, 1, launch);
    assert_eq!(core.until_exit(1), (Some(0), None));
    rig.wait_until("a descendant", |rig| rig.path("data/after-ready").exists() && old.metadata().unwrap().len() == limit && std::fs::read_to_string(rig.path(log)).is_ok_and(|s| s.contains("child=")));
    let child = rig.read(log).split_once("child=").unwrap().1.trim().parse().unwrap();
    rig.guard(child);
    core.release(1);
    assert_eq!(core.upgrade(&rig.programs.holder), None);
    core.attach(&mut rig);
    let (_, mut launch) = receipted(&rig, 2, &["about"]);
    launch.argv = vec!["/bin/sh".into(), "-c".into(), "echo next".into()];
    let next = core.start(&mut rig, 2, launch);
    assert_eq!(core.until_exit(2), (Some(0), None));
    rig.wait_until("both writers shared the directory", |rig| rig.read(log).ends_with("next\n"));
    std::io::Write::write_all(&mut release, &[1]).unwrap();
    rig.wait_until("the final byte after the leader was reaped", |rig| rig.read(log).ends_with("tail\n"));
    assert_eq!(old.metadata().unwrap().len(), limit);
    let mut prefix = [0; 4];
    let sealed = std::fs::File::open(rig.path(&format!("{log}.1"))).unwrap();
    std::os::unix::fs::FileExt::read_exact_at(&sealed, &mut prefix, limit - 4).unwrap();
    assert_eq!(prefix, "— ".as_bytes());
    assert_eq!(rig.read(log), format!("started pid {pid}, spec abc123…\nchild={child}\n— started pid {next}, spec abc123…\nnext\ntail\n"));
    rig.wait_until("writer reaped on EOF", |rig| {
        core.ping();
        rig.children().is_empty()
    });
}

fn service_log_refuses_aliases_before_exec() {
    let mut rig = isolated();
    let mut core = Core::new(&mut rig);
    let role = service(&rig, "a");
    let outside = rig.path("data/outside");
    std::fs::write(&outside, "untouched").unwrap();
    for (key, name) in [(1, "current.log"), (2, "current.log.1"), (3, "current.log.2")] {
        let alias = rig.path("data/services/a").join(name);
        std::fs::hard_link(&outside, &alias).unwrap();
        core.spawn(key, shell(role.clone(), "echo must-not-run"));
        core.until("refused", |core| core.kids[&key].process() != Process::Starting);
        assert!(matches!(core.kids[&key].process(), Process::Failed { step: Step::Log, .. }));
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "untouched");
        std::fs::remove_file(alias).unwrap();
        core.release(key);
    }
}

fn service_log_writer_death_is_reported_while_the_service_lives() {
    let mut rig = isolated();
    let mut core = Core::new(&mut rig);
    let (attempt, launch) = receipted(&rig, 1, &["close-locks", &rig.text("data")]);
    let pid = core.start(&mut rig, 5, launch);
    rig.wait_until("service closed both locks", |rig| rig.path("data/executed").exists());
    let Some(Decision::Prepared(proof)) = attempt.read(5).unwrap() else { unreachable!() };
    for lock in ["data/services/proof/run.lock", "data/attempt-1/witness"] {
        flock(std::fs::File::open(rig.path(lock)).unwrap(), FlockOperation::NonBlockingLockExclusive).unwrap();
    }
    let writers: Vec<_> = rig.children().into_iter().filter(|child| *child != pid).collect();
    assert_eq!(writers.len(), 1);
    let writer = Pid::from_raw(writers[0]).unwrap();
    #[cfg(target_os = "linux")]
    assert_eq!(std::fs::read_to_string(format!("/proc/{}/cmdline", writers[0])).unwrap().split('\0').nth(1), Some("write-log"));
    process::signal(writer, libc::SIGKILL).unwrap();
    rig.wait_until("writer death reported", |rig| rig.log().contains("buffered output may be lost"));
    assert_eq!(process::life(proof.pid, proof.born), Life::Runs);
    assert!(!rig.log().contains("open=["));
}

fn service_log_refused_duplicate_cannot_rotate_live_output() {
    use std::os::unix::fs::MetadataExt;
    let mut rig = isolated();
    let mut core = Core::new(&mut rig);
    let role = service(&rig, "a");
    let current = rig.path("data/services/a/current.log");
    // Stand in for a live direct-append service: keep both the lock and the original inode open.
    let lock = std::fs::File::create(rig.path("data/services/a/run.lock")).unwrap();
    flock(&lock, FlockOperation::NonBlockingLockExclusive).unwrap();
    let live = std::fs::File::options().create(true).append(true).open(&current).unwrap();
    let original = live.metadata().unwrap().ino();
    for (key, size) in [(1, 10 << 20), (2, (10 << 20) - 1)] {
        live.set_len(size).unwrap();
        core.spawn(key, shell(role.clone(), "exit 9"));
        core.until("lock refused", |core| core.kids[&key].process() != Process::Starting);
        assert_eq!(core.kids[&key].process(), Process::Failed { step: Step::Lock, errno: libc::EWOULDBLOCK });
        rig.wait_until("refusal drained", |rig| rig.children().is_empty());
        let log = current.metadata().unwrap();
        assert_eq!((log.ino(), log.len()), (original, size));
        assert!(!current.with_extension("log.1").exists());
    }
}

fn service_log_restart_preserves_oversized_output_and_refuses_busy_migration() {
    use std::os::unix::fs::FileExt;
    let mut rig = isolated();
    let mut core = Core::new(&mut rig);
    let role = service(&rig, "a");
    let log = "data/services/a/current.log";
    let old = std::fs::File::create(rig.path(log)).unwrap();
    let limit = 10 << 20;
    old.write_all_at(b"last", limit + 1).unwrap();
    let lock = std::fs::File::create(rig.path("data/services/a/run.lock")).unwrap();
    flock(&lock, FlockOperation::NonBlockingLockExclusive).unwrap();
    core.spawn(1, shell(role.clone(), "exit 9"));
    core.until("refused", |core| core.kids[&1].process() != Process::Starting);
    assert_eq!(core.kids[&1].process(), Process::Failed { step: Step::Lock, errno: libc::EWOULDBLOCK });
    assert_eq!(rig.path(log).metadata().unwrap().len(), limit + 5);
    drop(lock);
    core.start(&mut rig, 2, shell(role, "echo replacement"));
    assert_eq!(core.until_exit(2), (Some(0), None));
    rig.wait_until("writer drained", |rig| rig.read(log).ends_with("replacement\n"));
    let previous = std::fs::File::open(rig.path(&format!("{log}.1"))).unwrap();
    assert_eq!(previous.metadata().unwrap().len(), limit);
    let mut tail = [0; 4];
    previous.read_exact_at(&mut tail, limit - 4).unwrap();
    assert_eq!(&tail, b"last");
    assert_eq!(old.metadata().unwrap().len(), limit + 5);
}

fn service_log_writer_exit_behind_a_tracked_child_is_not_stranded() {
    let mut rig = isolated();
    let mut core = Core::new(&mut rig);
    let first = core.start(&mut rig, 1, agent(Role::Stdio, &["echo"]));
    let role = service(&rig, "a");
    let service = core.start(&mut rig, 2, shell(role, "exec sleep 30"));
    let writers: Vec<_> = rig.children().into_iter().filter(|child| ![first, service].contains(child)).collect();
    assert_eq!(writers.len(), 1);
    let writer = writers[0];
    core.leave();
    rig.wait_until("no core", |rig| rig.log().contains("the core is gone"));
    let holder = Pid::from_raw(rig.pid()).unwrap();
    process::signal(holder, libc::SIGSTOP).unwrap();
    assert!(rustix::process::waitpid(Some(holder), rustix::process::WaitOptions::UNTRACED).unwrap().unwrap().1.stopped());
    for child in [first, writer] {
        let pid = Pid::from_raw(child).unwrap();
        process::signal(pid, libc::SIGKILL).unwrap();
        rig.wait_until("both ends before one wake", |_| process::life(pid, 0) == Life::Ended);
    }
    process::signal(holder, libc::SIGCONT).unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(1);
    rig.wait_until("both reaped without a connection", |rig| {
        assert!(std::time::Instant::now() < until, "lost writer wake: {:?}", rig.children());
        rig.log().contains("buffered output may be lost") && rig.children() == [service]
    });
}

fn service_log_failure_is_retold_after_the_holder_log_recovers() {
    let mut rig = isolated();
    let mut core = Core::new(&mut rig);
    let role = service(&rig, "a");
    let leader = core.start(&mut rig, 1, agent(role, &["numbers", "20000"]));
    rig.wait_until("output started", |rig| rig.read("data/services/a/current.log").contains("line 0"));
    let writers: Vec<_> = rig.children().into_iter().filter(|pid| *pid != leader).collect();
    assert_eq!(writers.len(), 1);
    let writer = writers[0];
    // Neither process can append to holder.log. A new alias forces a runtime writer error (exit 1).
    let reports = rig.path("run/v2/holder.log");
    std::fs::rename(&reports, rig.path("data/old-reports")).unwrap();
    std::fs::create_dir(&reports).unwrap();
    std::fs::hard_link(rig.path("data/services/a/current.log"), rig.path("data/alias")).unwrap();
    rig.wait_until("writer reaped", |rig| !rig.children().contains(&writer));
    std::fs::remove_dir(reports).unwrap();
    core.leave();
    rig.wait_until("holder can report again", |rig| rig.log().contains("the core is gone"));
    let log = rig.log();
    assert!(log.contains(&format!("{writer} ended unexpectedly")) && log.contains("buffered output may be lost"), "{log}");
    assert!(!log.contains("line 0"));
}
