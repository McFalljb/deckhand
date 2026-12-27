//! With shells of our own. Each ends by itself too, and what is left of it when a test fails is killed.

use std::{
    cell::RefCell,
    fs,
    os::unix::process::CommandExt,
    path::Path,
    process::{Child, Command},
    sync::atomic::Ordering::Relaxed,
    thread,
};

use deckhand_holder_wire::launch::{Confinement, Role};
use deckhand_os::process::is_taken;
use rustix::process::{WaitOptions, getsid, waitpid};

use super::*;

/// A shell that leads a group of its own, unless it is told to be in ours. It is killed with that at the end.
struct Shell {
    child: Child,
    it: ProcessId,
    has_group: bool,
}
impl Shell {
    fn new(script: &str, has_group: bool) -> Self {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        if has_group {
            command.process_group(0);
        }
        let child = command.spawn().unwrap();
        let pid = Pid::from_child(&child);
        Self { it: ProcessId { pid: child.id(), started: born(pid).unwrap() }, child, has_group }
    }
    fn pid(&self) -> Pid {
        Pid::from_child(&self.child)
    }
    fn itself(&self) -> It {
        It { pid: self.pid(), born: self.it.started, group: getpgid(Some(self.pid())).ok() }
    }
}
impl Drop for Shell {
    fn drop(&mut self) {
        let pid = self.pid();
        // (a test may have reaped it, and then its number is its own only as long as somebody is in its group)
        if born(pid) == Some(self.it.started) || self.has_group && !is_taken(pid) {
            let _ = if self.has_group { signal_group(pid, libc::SIGKILL) } else { signal(pid, libc::SIGKILL) };
        }
        let _ = self.child.wait();
    }
}
fn is_there(path: &Path) {
    let begun = Instant::now();
    while !path.exists() {
        assert!(begun.elapsed() < Duration::from_secs(30), "never: {}", path.display());
        sleep(Duration::from_millis(5));
    }
}
/// Longer than any test here, and then it ends by itself: nobody else ends it if the test's own program is killed.
const FOR_A_WHILE: &str = "i=0; while [ $i -lt 2000 ]; do i=$((i+1)); sleep 0.01; done";
const SOON: Duration = Duration::from_millis(400);

#[test]
fn a_program_is_asked_to_end_and_all_that_is_left_is_killed() {
    let folder = tempfile::tempdir().unwrap();
    let at = |name: &str| folder.path().join(name);
    let say = |name: &str| format!("echo > '{}'", at(name).display());
    // it is asked, and has the time to tidy up
    let tidy = Shell::new(&format!("trap \"{}; exit\" TERM; {}; {FOR_A_WHILE}", say("tidy"), say("a")), true);
    is_there(&at("a"));
    end(tidy.it).unwrap();
    assert!(at("tidy").exists() && life(tidy.pid(), tidy.it.started) == Life::Ended);
    // it goes, and another one of its group doesn't
    let leaves = Shell::new(&format!("(trap '' TERM; {}; {FOR_A_WHILE}) & wait", say("b")), true);
    is_there(&at("b"));
    let begun = Instant::now();
    end_it(&leaves.itself(), [SOON, KILLED]).unwrap();
    assert!(begun.elapsed() >= SOON && group_life(leaves.pid()) == Life::Ended, "it had its time, and nobody is left");
    // the same if its parent has heard of its end
    let reaped = Shell::new(&format!("(trap '' TERM; {}; {FOR_A_WHILE}) & wait", say("c")), true);
    is_there(&at("c"));
    let (it, pid) = (reaped.itself(), reaped.pid());
    let ends = thread::spawn(move || end_it(&it, [SOON, KILLED]));
    waitpid(Some(pid), WaitOptions::empty()).unwrap();
    ends.join().unwrap().unwrap();
    assert!(group_life(pid) == Life::Ended);
}

#[test]
fn a_program_that_isnt_there_any_more_harms_nobody() {
    let mut other = Shell::new("exec sleep 20", true);
    // it has the number, and began at another time
    for started in [other.it.started - 1, other.it.started + 1] {
        end(ProcessId { started, ..other.it }).unwrap();
    }
    assert!(end(ProcessId { started: 0, ..other.it }).is_err(), "nobody can tell which one is meant");
    assert!(end_it(&It { group: None, ..other.itself() }, [SOON, SOON]).is_err(), "nor whose group it is in");
    assert!(other.child.try_wait().unwrap().is_none() && end(ProcessId { pid: 0, started: 1 }).is_err());
    // it has ended, and somebody of its group lives
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a");
    let ended = Shell::new(&format!("(echo > '{}'; exec sleep 20) &", path.display()), true);
    is_there(&path);
    while life(ended.pid(), ended.it.started) != Life::Ended {
        sleep(Duration::from_millis(5));
    }
    waitpid(Some(ended.pid()), WaitOptions::empty()).unwrap();
    end(ended.it).unwrap();
    assert!(group_life(ended.pid()) == Life::Runs, "whose group that is now, nobody knows");
    // it is in somebody else's group, which is ours here
    let guest = Shell::new("exec sleep 20", false);
    end(guest.it).unwrap();
    assert!(life(guest.pid(), guest.it.started) == Life::Ended && other.child.try_wait().unwrap().is_none());
}

/// What is said of the program at first, and then of all that is to be gone: before any signal and after each. The last one stays.
struct MadeUp {
    first: Life,
    then: Vec<Life>,
    got: RefCell<Vec<i32>>,
}
impl Ends for MadeUp {
    fn own_life(&self) -> Life {
        self.first
    }
    fn life(&self) -> Life {
        self.then[self.got.borrow().len().min(self.then.len() - 1)]
    }
    fn gets(&self, signal: i32) {
        self.got.borrow_mut().push(signal);
    }
}

/// The core forgets what is gone. So nothing counts as that which may still be there.
#[test]
fn only_what_is_surely_gone_counts_as_ended() {
    let (term, kill) = (libc::SIGTERM, libc::SIGKILL);
    for (first, then, is_gone, gets) in [
        (Life::Runs, vec![Life::Runs, Life::Ended], true, vec![term]),
        (Life::Runs, vec![Life::Runs, Life::Runs, Life::Ended], true, vec![term, kill]),
        // it may not be signalled, or stays whatever it gets
        (Life::Runs, vec![Life::Runs], false, vec![term, kill]),
        // whoever can't be looked at is never signalled: it may be another one
        (Life::Runs, vec![Life::Unknown], false, vec![]),
        (Life::Runs, vec![Life::Runs, Life::Unknown], false, vec![term]),
        (Life::Runs, vec![Life::Runs, Life::Runs, Life::Unknown], false, vec![term, kill]),
        // it was gone before, and whoever lives in its group may be anybody
        (Life::Ended, vec![Life::Runs], true, vec![]),
        (Life::Unknown, vec![Life::Runs], false, vec![]),
        (Life::Unknown, vec![Life::Ended], false, vec![]),
    ] {
        let it = MadeUp { first, then: then.clone(), got: RefCell::default() };
        assert_eq!((end_it(&it, [Duration::from_millis(30); 2]).is_ok(), it.got.take()), (is_gone, gets), "{first:?} {then:?}");
    }
}

fn launch(script: &str, folder: &Path) -> Launch {
    let argv = ["/bin/sh", "-c", script].map(String::from).to_vec();
    let env = ["PATH=/usr/bin:/bin:/run/current-system/sw/bin", "SAYS=a=b"].map(String::from).to_vec();
    Launch { argv, env, cwd: folder.to_str().unwrap().into(), label: String::new(), role: Role::Stdio, confinement: Confinement }
}

#[test]
fn a_look_says_all_that_it_saw_and_leaves_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path().canonicalize().unwrap();
    let go = AtomicBool::new(false);
    let see = |script: &str| look(&launch(script, &folder), &go).unwrap();
    let seen = see("pwd; echo \"$SAYS\"; echo \"${HOME-none}\"; cat; echo wrong >&2; exit 3");
    assert_eq!((seen.exit, String::from_utf8(seen.out).unwrap()), (Exit::Code(3), format!("{}\na=b\nnone\n", folder.display())));
    assert_eq!(seen.err, b"wrong\n");
    assert_eq!(see("kill -9 $$").exit, Exit::Signal(9));
    // more than counts, on both sides
    let seen = see("head -c 5000000 /dev/zero; head -c 5000000 /dev/zero >&2; exit 4");
    assert_eq!((seen.exit, seen.out.len(), seen.err.len(), seen.cut), (Exit::Code(4), SAYS_MOST, SAYS_MOST, true));
    // (what it says is wrong isn't its answer)
    let seen = see("head -c 5000000 /dev/zero >&2; head -c 4194304 /dev/zero");
    assert_eq!((seen.out.len(), seen.cut), (SAYS_MOST, false));
    // what it began, and left behind
    let left = see("(trap '' TERM; exec sleep 20) >&- 2>&- & echo $!");
    let pid: i32 = String::from_utf8(left.out).unwrap().trim().parse().unwrap();
    let begun = Instant::now();
    while life(Pid::from_raw(pid).unwrap(), 0) != Life::Ended {
        assert!(begun.elapsed() < Duration::from_secs(10), "it still runs");
        sleep(Duration::from_millis(5));
    }
    // it leads a session of its own, so it finds no terminal that it could be stopped by. And it is stopped, whatever it thinks of that
    let path = folder.join("runs");
    let begun = Instant::now();
    let (stopped, leads) = thread::scope(|scope| {
        let looks = scope.spawn(|| {
            is_there(&path);
            let pid = fs::read_to_string(&path).unwrap().trim().parse().ok().and_then(Pid::from_raw);
            let leads = (pid, getsid(pid).ok(), getpgid(pid).ok());
            go.store(true, Relaxed);
            leads
        });
        let stopped = look(&launch(&format!("trap '' TERM; echo $$ > new; mv new '{}'; {FOR_A_WHILE}", path.display()), &folder), &go);
        (stopped, looks.join().unwrap())
    });
    assert!(leads.0.is_some() && leads.0 == leads.1 && leads.0 == leads.2, "{leads:?}");
    assert!(stopped.is_err_and(|why| why.code() == ErrorCode::Cancelled) && begun.elapsed() < Duration::from_secs(20));
    go.store(false, Relaxed);
    let mut none = launch("", &folder);
    none.argv = vec!["/nowhere/claude".into()];
    let why = look(&none, &go).err().unwrap();
    assert_eq!((why.code(), why.message()), (ErrorCode::ProgramFailed, "claude can't be run: No such file or directory (os error 2)."));
    assert!(fs::read_dir(&folder).unwrap().count() == 1);
}
