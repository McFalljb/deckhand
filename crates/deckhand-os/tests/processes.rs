//! Real processes: noticing an end, and telling one from another. Starting them is in `alone.rs`.
#![cfg(unix)]

use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use deckhand_os::poll;
use deckhand_os::process::{Ends, Exit, Life, born, group_cpu, life, program, reap};
use rustix::process::{Pid, Signal, kill_process, kill_process_group};

const SOON: Option<Duration> = Some(Duration::from_secs(20));

fn pid(child: &Child) -> Pid {
    Pid::from_child(child)
}
fn readable(fd: &impl AsFd) -> bool {
    !poll::wait(&[poll::Want { name: (), fd: fd.as_fd(), read: true, write: false }], SOON).unwrap().is_empty()
}
fn started(command: &mut Command) -> Child {
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap()
}

fn ended(child: Pid) -> Exit {
    let mut ends = Ends::new().unwrap();
    if ends.watch(child).is_ok() {
        assert!(readable(&ends));
    }
    // it may be told a moment before it can be reaped
    let start = Instant::now();
    loop {
        if let Some(exit) = reap(child).unwrap() {
            return exit;
        }
        assert!(start.elapsed() < SOON.unwrap());
    }
}

#[test]
fn the_end_of_a_child_is_noticed_and_reaped_once() {
    for (script, want) in [("read x; exit 3", Exit { code: Some(3), signal: None }), ("read x; kill -9 $$", Exit { code: None, signal: Some(9) })] {
        let mut child = started(Command::new("/bin/sh").args(["-c", script]));
        let (id, mut ends) = (pid(&child), Ends::new().unwrap());
        ends.watch(id).unwrap();
        assert_eq!((reap(id).unwrap(), ends.read().unwrap()), (None, vec![]), "it runs");
        let birth = born(id).unwrap();
        assert_eq!(life(id, birth), Life::Runs);
        child.stdin.take().unwrap().write_all(b"\n").unwrap();
        assert!(readable(&ends));
        let told = ends.read().unwrap();
        assert_eq!(told, [(id, cfg!(target_os = "macos").then_some(want))]);
        assert_eq!(ends.read().unwrap(), [], "once");
        assert_eq!(ended(id), want);
        assert_eq!(life(id, birth), Life::Ended);
        assert!(child.wait().is_err() && reap(id).is_err(), "never taken for running, or for ended with nothing known");
        assert!(ends.watch(id).is_err());
    }
}

/// As a keeper has them: processes that somebody else started. (A shell gives what it starts with `&` an empty input,
/// so ours goes along as 3.)
#[test]
fn the_end_of_an_adopted_process_is_noticed() {
    let mut parent = started(Command::new("/bin/sh").args(["-c", "exec 3<&0; /bin/sh -c 'read y; exit 5' <&3 & echo $!; wait"]));
    let mut line = String::new();
    let mut out = parent.stdout.take().unwrap();
    while !line.ends_with('\n') {
        let mut byte = [0];
        out.read_exact(&mut byte).unwrap();
        line.push(byte[0] as char);
    }
    let adopted = Pid::from_raw(line.trim().parse().unwrap()).unwrap();
    let birth = born(adopted).unwrap();
    let mut ends = Ends::new().unwrap();
    ends.watch(adopted).unwrap();
    assert!(reap(adopted).is_err() && life(adopted, birth) == Life::Runs);
    assert_eq!(ends.read().unwrap(), [], "it waits for us");
    parent.stdin.take().unwrap().write_all(b"\n").unwrap();
    assert!(readable(&ends));
    let told = ends.read().unwrap();
    assert_eq!(told, [(adopted, cfg!(target_os = "macos").then_some(Exit { code: Some(5), signal: None }))]);
    parent.wait().unwrap();
    assert_eq!(life(adopted, birth), Life::Ended);
}

#[test]
fn a_number_that_is_another_process_now_is_an_end() {
    let mut child = started(&mut Command::new("/bin/cat"));
    let birth = born(pid(&child)).unwrap();
    assert_eq!(life(pid(&child), birth + 1), Life::Ended);
    assert_eq!(life(pid(&child), 0), Life::Runs, "nobody wrote down when it began");
    kill_process(pid(&child), Signal::KILL).unwrap();
    // dead, and not reaped yet: its number is still taken, and yet it has ended
    let start = Instant::now();
    while life(pid(&child), birth) != Life::Ended {
        assert!(start.elapsed() < SOON.unwrap());
    }
    child.wait().unwrap();
    // the first process is somebody else's: what can't be read is no proof of an end
    assert_ne!(life(Pid::INIT, 0), Life::Ended);
}

#[test]
fn another_program_is_noticed() {
    let mut child = started(Command::new("/bin/sh").args(["-c", "read x; exec /bin/cat"]));
    let id = pid(&child);
    let (before, birth) = (program(id).unwrap(), born(id));
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(b"\nx").unwrap();
    child.stdout.take().unwrap().read_exact(&mut [0]).unwrap();
    assert_ne!(program(id).unwrap(), before);
    assert_eq!(born(id), birth, "and it is the same process");
    drop(stdin);
    child.wait().unwrap();
    assert_eq!(program(id), None);
}

/// Two busy processes and an idle one in a group, and a busy one outside.
#[test]
fn the_processor_time_of_a_group() {
    const BUSY: &str = "while :; do :; done";
    let mut leader = Command::new("/bin/sh").args(["-c", &format!("({BUSY}) & ({BUSY}) & read x")]).stdin(Stdio::piped()).process_group(0).spawn().unwrap();
    let mut other = Command::new("/bin/sh").args(["-c", BUSY]).process_group(0).spawn().unwrap();
    let (group, start) = (pid(&leader), Instant::now());
    let mut before = Duration::ZERO;
    while before < Duration::from_millis(600) {
        let used = group_cpu(group).unwrap();
        assert!(used >= before, "they all live, so it only rises");
        before = used;
        assert!(start.elapsed() < SOON.unwrap(), "{before:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
    // two at most, and each on one processor. A wrong unit is off by far more than this
    assert!(before <= start.elapsed() * 5 / 2, "{before:?} in {:?}", start.elapsed());
    kill_process_group(group, Signal::KILL).unwrap();
    other.kill().unwrap();
    other.wait().unwrap();
    leader.wait().unwrap();
    while group_cpu(group).is_some_and(|t| t > Duration::ZERO) {
        assert!(start.elapsed() < 2 * SOON.unwrap());
    }
}
