//! Real processes: noticing an end, and telling one from another. Starting them is in `alone.rs`.
#![cfg(unix)]

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use deckhand_os::poll;
use deckhand_os::process::{self, Ends, Exit, Life, born, group_cpu, group_life, hold_back, let_through, life, line, program, reap};
use deckhand_os::start::Start;
use rustix::process::{Pid, Signal, kill_process, kill_process_group};

use crate::started::Guard;

const SOON: Option<Duration> = Some(Duration::from_secs(20));

fn pid(child: &Child) -> Pid {
    Pid::from_child(child)
}
fn readable(fd: &impl AsFd) -> bool {
    !poll::wait(&[poll::Want { name: (), fd: fd.as_fd(), read: true, write: false }], SOON).unwrap().is_empty()
}
/// Everything that is started here ends with its input, or has a limit of its own.
fn start(command: &mut Command) -> (Guard, Child) {
    let child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).process_group(0).spawn().unwrap();
    (Guard(pid(&child)), child)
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
        let (_guard, mut child) = start(Command::new("/bin/sh").args(["-c", script]));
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
    let (_guard, mut parent) = start(Command::new("/bin/sh").args(["-c", "exec 3<&0; /bin/sh -c 'read y; exit 5' <&3 & echo $!; wait"]));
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

/// Before it ends, and after that but before it was asked.
#[test]
fn nothing_is_told_of_one_that_isnt_watched_any_more() {
    for first in [true, false] {
        let (_guard, mut child) = start(&mut Command::new("/bin/cat"));
        let mut ends = Ends::new().unwrap();
        ends.watch(pid(&child)).unwrap();
        if first {
            ends.unwatch(pid(&child));
            ends.unwatch(pid(&child));
        }
        drop(child.stdin.take());
        ended(pid(&child));
        assert_eq!(poll::wait(&[poll::Want { name: (), fd: ends.as_fd(), read: true, write: false }], Some(Duration::ZERO)).unwrap().is_empty(), first);
        ends.unwatch(pid(&child));
        assert_eq!(ends.read().unwrap(), []);
    }
}

#[test]
fn a_number_that_is_another_process_now_is_an_end() {
    let (_guard, mut child) = start(&mut Command::new("/bin/cat"));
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
    let (_guard, mut child) = start(Command::new("/bin/sh").args(["-c", "read x; exec /bin/cat"]));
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
    // Each ends by itself: with who started it, and after 5 seconds of processor time. A time that is counted too low
    // never gets to what is awaited before that; the clock says little, since on a busy machine they hardly run
    const LONG: Duration = Duration::from_secs(50);
    const LIMIT: &str = "ulimit -t 5";
    const BUSY: &str = "while kill -0 $$ 2>/dev/null; do :; done";
    let (_guard, mut leader) = start(Command::new("/bin/sh").args(["-c", &format!("{LIMIT}; ({BUSY}) & ({BUSY}) & read x")]));
    let (_other, _) = start(Command::new("/bin/sh").args(["-c", &format!("{LIMIT}; while kill -0 $PPID; do :; done")]));
    let (group, start) = (pid(&leader), Instant::now());
    let mut before = Duration::ZERO;
    while before < Duration::from_millis(600) {
        let used = group_cpu(group).unwrap();
        assert!(used >= before, "they all live, so it only rises");
        before = used;
        assert!(start.elapsed() < LONG, "{before:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
    // two at most, and each on one processor. A wrong unit is off by far more than this
    assert!(before <= start.elapsed() * 5 / 2, "{before:?} in {:?}", start.elapsed());
    assert_eq!(group_life(group), Life::Runs);
    kill_process_group(group, Signal::KILL).unwrap();
    leader.wait().unwrap();
    while group_cpu(group).is_some() || group_life(group) != Life::Ended {
        assert!(start.elapsed() < LONG);
    }
}

/// It, what it started, and somebody else's: that one is there too, also if little can be told of it.
#[test]
fn all_that_live_in_one_look() {
    let (_guard, mut leader) = start(Command::new("/bin/sh").args(["-c", "exec 3<&0; /bin/sh -c 'i=0; while [ $i -lt 50000 ]; do i=$((i+1)); done; echo $$; read x' <&3 & wait"]));
    let mut hears = std::io::BufReader::new(leader.stdout.take().unwrap());
    let mut line = String::new();
    std::io::BufRead::read_line(&mut hears, &mut line).unwrap();
    let command = Pid::from_raw(line.trim().parse().unwrap()).unwrap();
    let number = |pid: Pid| pid.as_raw_nonzero().get().unsigned_abs();
    let find = |pid: u32| process::all().unwrap().into_iter().find(|it| it.pid == pid);
    let its = find(number(command)).unwrap();
    assert_eq!((its.born, its.parent, its.group), (born(command).unwrap(), number(pid(&leader)), number(pid(&leader))));
    assert!(its.cpu.is_some_and(|cpu| cpu > Duration::ZERO && Some(cpu) <= group_cpu(pid(&leader))), "{its:?}");
    assert_eq!(find(number(pid(&leader))).unwrap().parent, std::process::id());
    let first = find(1).unwrap();
    assert!(first.cpu.is_some() == cfg!(target_os = "linux") && first.parent == 0, "{first:?}");
    kill_process(pid(&leader), Signal::KILL).unwrap();
    let start = Instant::now();
    while find(number(pid(&leader))).is_some() {
        assert!(start.elapsed() < SOON.unwrap(), "it waits to be reaped, so it doesn't live");
    }
    // (it gets another parent, in its own time)
    while find(number(command)).expect("it goes on").parent == number(pid(&leader)) {
        assert!(start.elapsed() < SOON.unwrap());
    }
    // (`wait` would close what the command reads, and it would end by itself)
    kill_process(command, Signal::KILL).unwrap();
    while find(number(command)).is_some() {
        assert!(start.elapsed() < SOON.unwrap());
    }
    leader.wait().unwrap();
}

/// So a shell works whose compilers all come and go between two looks.
#[test]
fn what_a_child_used_counts_as_its_parents_once_it_has_ended() {
    let (_guard, mut shell) = start(Command::new("/bin/sh").args(["-c", "(n=0; while [ $n -lt 300000 ]; do n=$((n+1)); done); echo; read x"]));
    shell.stdout.as_mut().unwrap().read_exact(&mut [0]).unwrap();
    let its = process::all().unwrap().into_iter().find(|it| it.pid == shell.id()).unwrap();
    let used = its.cpu.unwrap();
    assert!(used > Duration::from_millis(40) && used < Duration::from_secs(5), "{used:?}");
    drop(shell.stdin.take());
    shell.wait().unwrap();
}

/// Each has a child and ends. So whoever goes through the list meanwhile can find that one gone, and the child wasn't there yet.
#[test]
fn a_group_lives_on_while_one_of_it_follows_the_other() {
    let (_guard, mut child) = start(Command::new("/bin/sh").args(["-c", "exec 3<&0; next() { { echo; read x <&3 && next; } & }; next"]));
    let (group, start) = (pid(&child), Instant::now());
    let (mut says, mut hears) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    hears.read_exact(&mut [0]).unwrap();
    while life(group, 0) != Life::Ended {
        assert!(start.elapsed() < SOON.unwrap());
    }
    // (the first one waits to be reaped, so there is always somebody who has ended)
    for round in 0..25 {
        says.write_all(b"\n").unwrap();
        let mut is_up = false;
        while !is_up {
            assert_ne!(group_life(group), Life::Ended, "round {round}");
            is_up = !poll::wait(&[poll::Want { name: (), fd: hears.as_fd(), read: true, write: false }], Some(Duration::ZERO)).unwrap().is_empty();
        }
        hears.read_exact(&mut [0]).unwrap();
    }
    drop(says);
    while group_life(group) != Life::Ended {
        assert!(start.elapsed() < SOON.unwrap());
    }
}

/// Nobody has asked yet how it ended, so it keeps its number, its group and, on Linux, the time it used.
#[test]
fn who_has_ended_uses_no_processor_time() {
    let (_guard, mut child) = start(Command::new("/bin/sh").args(["-c", "i=0; while [ $i -lt 50000 ]; do i=$((i+1)); done; echo done; read x"]));
    let id = pid(&child);
    child.stdout.as_mut().unwrap().read_exact(&mut [0; 5]).unwrap();
    assert!(group_cpu(id).is_some_and(|t| t > Duration::ZERO), "it lives, and has worked");
    drop(child.stdin.take());
    let start = Instant::now();
    while life(id, 0) != Life::Ended {
        assert!(start.elapsed() < SOON.unwrap());
    }
    assert_eq!((group_cpu(id), group_life(id)), (None, Life::Ended));
    child.wait().unwrap();
}

/// Whatever this process has made of itself: a program that goes on by itself has nothing of that.
#[test]
fn a_program_that_goes_on_by_itself_has_only_what_it_is_given() {
    hold_back(libc::SIGTERM);
    // SAFETY: ignoring a signal needs no code of ours. The program must not inherit it.
    unsafe { libc::signal(libc::SIGINT, libc::SIG_IGN) };
    let leaked = rustix::io::fcntl_dupfd_cloexec(std::io::stderr(), 70).unwrap();
    rustix::io::fcntl_setfd(&leaked, rustix::io::FdFlags::empty()).unwrap();
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path().canonicalize().unwrap();
    let run = |script: &str, program: &str| {
        let (input, mut says) = std::io::pipe().unwrap();
        let (mut hears, output) = std::io::pipe().unwrap();
        let (mut hears_errors, errors) = std::io::pipe().unwrap();
        let start = Start {
            program: program.as_ref(),
            arguments: &["-c".as_ref(), script.as_ref(), "it".as_ref(), OsStr::new("a word's \"end\"")],
            environment: &[("PATH", OsStr::new("/usr/bin:/bin")), ("SAID", OsStr::new("a=b c"))],
            folder: &folder,
            input: input.as_fd(),
            output: output.as_fd(),
            errors: errors.as_fd(),
        };
        let guard = Guard(start.alone()?);
        assert_eq!(rustix::process::getsid(Some(guard.0)).unwrap(), guard.0, "it leads a session");
        drop((input, output, errors));
        says.write_all(b"go\n").unwrap();
        let mut said = [String::new(), String::new()];
        hears.read_to_string(&mut said[0]).unwrap();
        hears_errors.read_to_string(&mut said[1]).unwrap();
        std::io::Result::Ok((said, ended(guard.0)))
    };
    let ([said, errors], end) = run("read x; echo $x; echo \"$1\" >&2; pwd; echo \"$SAID\"; env | grep -c HOME; ls /dev/fd; kill -INT $$; echo it goes on", "/bin/sh").unwrap();
    let lines: Vec<_> = said.lines().collect();
    assert_eq!((&lines[..4], errors.as_str()), (&["go", folder.to_str().unwrap(), "a=b c", "0"][..], "a word's \"end\"\n"));
    // three streams, and what `ls` reads the folder with
    assert!(lines[4..].iter().all(|n| n.parse::<i32>().unwrap() < 70), "{lines:?}");
    assert_eq!(end, Exit { code: None, signal: Some(libc::SIGINT) }, "it isn't ignored there");
    assert_eq!(run("read x; kill -TERM $$; echo it goes on", "/bin/sh").unwrap(), (Default::default(), Exit { code: None, signal: Some(libc::SIGTERM) }), "nor held back");
    let_through(libc::SIGTERM);
    assert_eq!(run("", "/nonexistent").unwrap_err().kind(), std::io::ErrorKind::NotFound);
    assert_eq!(run("", "/etc/hosts").unwrap_err().kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(run("a\0b", "/bin/sh").unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
}

/// A grandchild's line leads through its parent to this process and on, and each has the birth that `born` says.
#[test]
fn a_line_leads_to_whoever_started_it_all() {
    let (_guard, mut shell) = start(Command::new("/bin/sh").args(["-c", "/bin/sh -c 'echo $$; read x; :'; :"]));
    let mut said = String::new();
    std::io::BufRead::read_line(&mut std::io::BufReader::new(shell.stdout.take().unwrap()), &mut said).unwrap();
    let grandchild = Pid::from_raw(said.trim().parse().unwrap()).unwrap();
    let me = rustix::process::getpid();
    let all = line(grandchild);
    assert_eq!(all[..3].iter().map(|(process, _)| *process).collect::<Vec<_>>(), [grandchild, pid(&shell), me]);
    assert_eq!(all[1..], [vec![(pid(&shell), born(pid(&shell)).unwrap())], line(me)].concat());
    assert!(all.iter().all(|(process, birth)| born(*process) == Some(*birth)), "{all:?}");
    drop(shell.stdin.take());
    let gone = pid(&shell);
    ended(gone);
    assert_eq!(line(gone), [], "whoever is gone has none");
}

/// As in a process that was started without an input: the first file that it opens gets the number 0.
#[test]
fn a_stream_on_descriptor_zero_is_not_overwritten_by_input() {
    const CHILD: &str = "DECKHAND_OS_START_FD0";
    if std::env::var_os(CHILD).is_some() {
        let (input, mut says) = std::io::pipe().unwrap();
        let zero = std::io::stdin();
        let start = Start {
            program: "/bin/sh".as_ref(),
            arguments: &["-c".as_ref(), "read x; echo got:$x".as_ref()],
            environment: &[("PATH", OsStr::new("/usr/bin:/bin"))],
            folder: "/".as_ref(),
            input: input.as_fd(),
            output: zero.as_fd(),
            errors: zero.as_fd(),
        };
        let guard = Guard(start.alone().unwrap());
        drop(input);
        says.write_all(b"ok\n").unwrap();
        drop(says);
        assert_eq!(ended(guard.0), Exit { code: Some(0), signal: None });
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("out");
    let both = std::fs::File::options().read(true).write(true).create(true).truncate(true).open(&file).unwrap();
    let done = Command::new(std::env::current_exe().unwrap())
        .args(["processes::a_stream_on_descriptor_zero_is_not_overwritten_by_input", "--exact", "--test-threads=1"])
        .env(CHILD, "1")
        .stdin(Stdio::from(both))
        .output()
        .unwrap();
    assert!(done.status.success(), "{done:?}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "got:ok\n");
}

#[test]
fn a_stopped_child_has_not_ended_and_one_that_has_can_still_be_reaped() {
    let (_guard, mut child) = start(Command::new("/bin/sh").args(["-c", "kill -STOP $$; read x; exit 3"]));
    let id = pid(&child);
    let until = |what: &str, is_so: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !is_so() {
            assert!(start.elapsed() < SOON.unwrap(), "never: {what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    until("it stops", &|| String::from_utf8(Command::new("ps").args(["-o", "stat=", "-p", &child.id().to_string()]).output().unwrap().stdout).unwrap().starts_with('T'));
    assert_eq!(process::ended(id).unwrap(), None);
    kill_process(id, Signal::CONT).unwrap();
    child.stdin.take().unwrap().write_all(b"\n").unwrap();
    until("it ends", &|| process::ended(id).unwrap().is_some());
    let exit = Exit { code: Some(3), signal: None };
    assert_eq!((process::ended(id).unwrap(), reap(id).unwrap()), (Some(exit), Some(exit)));
    assert!(process::ended(id).is_err(), "nobody can say it any more");
}
