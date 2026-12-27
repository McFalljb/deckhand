//! Linux: a program that is killed before each of its steps, one after the other. A step is a system call that changes
//! something that others see. So what a crash leaves is tried at every point where it can be another thing.

use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::{fs, io};

use deckhand_core::engine::io::{Lasts, Storage};
use deckhand_core::model::rows::Change;
use deckhand_os::places::{self, Cores};
use deckhand_serve::io::store::Store;
use deckhand_serve::versions::trial;
use deckhand_serve::versions::{Users, check, install, remove_unused, use_previous};
use rustix::process::Pid;

use crate::installs::{copy, damage, put, small};
use crate::rig::{Rig, names};
use crate::stand_in::system;

pub const TESTS: &[(&str, fn())] = &[
    ("whatever_is_killed_the_next_one_does_the_right_thing", || whatever_is_killed_the_next_one_does_the_right_thing(1)),
    ("whatever_is_killed_in_a_trial_or_on_the_way_back_the_next_one_does_the_right_thing", whatever_is_killed_in_a_trial_or_on_the_way_back_the_next_one_does_the_right_thing),
    ("a_launcher_that_is_killed_at_some_steps_leaves_nothing_in_the_way", || a_launcher_that_is_killed_leaves_nothing_in_the_way(false)),
    ("a_core_that_is_killed_at_some_steps_has_stored_what_it_said", || a_core_that_is_killed_has_stored_what_it_said(5)),
];
pub const LONG_ONES: &[(&str, fn())] = &[
    ("whatever_is_killed_the_next_one_does_the_right_thing_for_long", || whatever_is_killed_the_next_one_does_the_right_thing(3)),
    ("a_launcher_that_is_killed_at_any_step_leaves_nothing_in_the_way", || a_launcher_that_is_killed_leaves_nothing_in_the_way(true)),
    ("a_core_that_is_killed_at_any_step_has_stored_what_it_said", || a_core_that_is_killed_has_stored_what_it_said(1)),
];

/// Whether a call changes something that others see. (What a program it starts does isn't its own step.)
fn is_a_step(call: libc::c_long, flags: u64) -> bool {
    match call {
        libc::SYS_openat => flags & (libc::O_CREAT as u64) != 0,
        libc::SYS_write | libc::SYS_mkdirat | libc::SYS_unlinkat | libc::SYS_symlinkat | libc::SYS_renameat | libc::SYS_renameat2 | libc::SYS_fchmod | libc::SYS_fsync => true,
        libc::SYS_pwrite64 | libc::SYS_ftruncate | libc::SYS_fdatasync => true,
        libc::SYS_clone | libc::SYS_clone3 | libc::SYS_vfork | libc::SYS_kill | libc::SYS_flock | libc::SYS_sendmsg => true,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_open | libc::SYS_mkdir | libc::SYS_unlink | libc::SYS_rmdir | libc::SYS_symlink | libc::SYS_rename | libc::SYS_chmod => true,
        _ => false,
    }
}

/// What a program did: the call, and its first argument, which for many is a descriptor.
type Step = (libc::c_long, u64);

/// One step of each kind that leaves another thing behind: a lock, a program that is started, the store, a word to somebody, a name. Of
/// each the one in the middle.
pub fn one_of_each(steps: &[Step]) -> Vec<usize> {
    const KINDS: [&[libc::c_long]; 5] =
        [&[libc::SYS_flock], &[libc::SYS_clone, libc::SYS_clone3, libc::SYS_vfork], &[libc::SYS_pwrite64], &[libc::SYS_sendmsg], &[libc::SYS_renameat, libc::SYS_renameat2, 82]];
    let of = |kind: &[libc::c_long]| (0..steps.len()).filter(|step| kind.contains(&steps[*step].0)).collect::<Vec<_>>();
    KINDS.into_iter().map(of).filter(|all| !all.is_empty()).map(|all| all[all.len() / 2]).collect()
}

/// Runs a program and kills it before its step number `last`, whichever of its threads does that. If it came to its end before
/// that: all of its steps. `until_it_changes`: that end is where it becomes another program, which is killed before its first step.
#[expect(clippy::disallowed_methods, reason = "it only asks to be traced")]
#[expect(clippy::zombie_processes, reason = "it is waited for as whoever traces it has to")]
pub fn kill_before(command: &mut Command, mut last: usize, until_it_changes: bool) -> Option<Vec<Step>> {
    // SAFETY: one system call, which has no conditions.
    unsafe { command.pre_exec(|| if libc::ptrace(libc::PTRACE_TRACEME, 0, 0, 0) == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }) };
    let child = command.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let pid = child.id() as libc::pid_t;
    let go_on = |thread: libc::pid_t, signal: libc::c_int| {
        // SAFETY: the thread is the child's, is traced, and stands still. (Or another one has just ended them all: that is said next.)
        let _ = unsafe { libc::ptrace(libc::PTRACE_SYSCALL, thread, 0, signal) };
    };
    // which thread, and how it is. Nobody else is this test's to wait for
    let wait = || {
        let mut status = 0;
        // SAFETY: `status` is writable.
        let thread = unsafe { libc::waitpid(-1, &mut status, libc::__WALL) };
        assert!(thread > 0, "{}", io::Error::last_os_error());
        (thread, status)
    };
    assert!(matches!(wait(), (its, status) if its == pid && libc::WIFSTOPPED(status)), "it stands still when the program begins");
    // EXITKILL: it ends with this test. CLONE: its threads are traced too, and not what it starts. EXEC: becoming another program
    // has a word of its own
    let options = libc::PTRACE_O_TRACESYSGOOD | libc::PTRACE_O_EXITKILL | libc::PTRACE_O_TRACECLONE | libc::PTRACE_O_TRACEEXEC;
    // SAFETY: as above.
    assert_eq!(unsafe { libc::ptrace(libc::PTRACE_SETOPTIONS, pid, 0, options) }, 0);
    let (mut steps, mut has_changed) = (vec![], false);
    let mut threads = BTreeSet::from([pid]);
    go_on(pid, 0);
    loop {
        let (thread, status) = wait();
        if !libc::WIFSTOPPED(status) {
            if thread == pid {
                return Some(steps); // (it is the last one of them that is told)
            }
            continue;
        }
        let signal = libc::WSTOPSIG(status);
        if until_it_changes && status >> 16 == libc::PTRACE_EVENT_EXEC {
            (last, has_changed) = (steps.len(), true);
        }
        if signal != libc::SIGTRAP | 0x80 {
            // a new thread stands still at first, one that begins another has a word of its own, and everything else is a signal
            // for it, which it gets
            let is_its = threads.insert(thread) || status >> 16 != 0;
            go_on(thread, if is_its { 0 } else { signal });
            continue;
        }
        // SAFETY: a struct of numbers, that the kernel fills in.
        let mut about: libc::ptrace_syscall_info = unsafe { std::mem::zeroed() };
        // SAFETY: it is writable for the size that is said.
        let size = unsafe { libc::ptrace(libc::PTRACE_GET_SYSCALL_INFO, thread, size_of_val(&about), &raw mut about) };
        if size <= 0 || about.op != libc::PTRACE_SYSCALL_INFO_ENTRY {
            go_on(thread, 0);
            continue;
        }
        // SAFETY: the kernel says that this is the one that it has filled in.
        let entry = unsafe { about.u.entry };
        if is_a_step(entry.nr as libc::c_long, entry.args[2]) {
            if steps.len() == last {
                // SAFETY: as above. Nobody has waited for its end yet.
                assert_eq!(unsafe { libc::kill(pid, libc::SIGKILL) }, 0);
                while !matches!(wait(), (its, status) if its == pid && !libc::WIFSTOPPED(status)) {}
                return has_changed.then_some(steps);
            }
            steps.push((entry.nr as libc::c_long, entry.args[0]));
        }
        go_on(thread, 0);
    }
}

/// In memory, where there is such a place: what the disk is asked for is seen in the calls.
fn in_memory() -> Rig {
    let memory = Some(PathBuf::from("/dev/shm")).filter(|memory| memory.is_dir());
    Rig::within(memory.unwrap_or_else(std::env::temp_dir), |root| (root.join("data"), root.join("data/run")))
}

// ---- every order of installs, choices, damage and removals, and a kill at any step of the last one

/// What became of a version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Now {
    Gone,
    Whole,
    Damaged,
}

/// What can be seen of the installed cores. The versions are numbered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct State {
    /// `current`, `previous` and `turned-away`.
    links: [Option<usize>; 3],
    /// The version that is on trial, or has failed, and how often it was tried.
    trial: Option<(usize, u8)>,
    versions: [Now; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Act {
    Install(usize),
    UsePrevious,
    /// Of the current version, by somebody else.
    Damage,
    Remove,
    /// The one on trial is about to be started, and only that.
    Starts,
    /// It has worked.
    Works,
}

impl State {
    /// What changes in one step.
    fn choice(&self) -> impl PartialEq + use<> {
        (self.links, self.trial)
    }
}

/// What a core does with the trial, once it has its lock.
pub fn trial(data: &Path, step: trial::Step) {
    let its = Cores::of(data).choice().unwrap().unwrap().trial.unwrap();
    trial::does(data, &its.version, step).unwrap();
}

/// As if the one on trial had been tried so often.
pub fn was_tried(rig: &Rig, tries: u8) {
    while let Some((_, now)) = rig.trial().filter(|(_, now)| *now != tries) {
        trial(&rig.data, if now > tries { trial::Step::StartedForNothing } else { trial::Step::Starts });
    }
}

/// The folder that is tried on, and three packages.
struct Orders {
    rig: Rig,
    packages: [PathBuf; 3],
    names: [String; 3],
}

impl Orders {
    fn new() -> Self {
        let rig = in_memory();
        let packages = ["one", "two", "three"].map(|name| small(&rig, name));
        let names = packages.each_ref().map(|package| put(&rig, package).unwrap());
        Self { rig, packages, names }
    }
    fn kept(&self, name: &str) -> PathBuf {
        self.rig.root.path().join("kept").join(name)
    }
    /// Has a copy of that folder in the place of ours. The files are the same ones: nobody writes in one that is installed.
    fn set(&self, name: &str) {
        let v2 = self.rig.data.join("v2");
        let _ = fs::remove_dir_all(&v2);
        copy_of(&self.kept(name), &v2);
    }
    fn keep(&self, name: &str) {
        let _ = fs::remove_dir_all(self.kept(name));
        copy_of(&self.rig.data.join("v2"), &self.kept(name));
    }

    /// What is there. Whatever is chosen can be read, always.
    fn state(&self) -> State {
        let cores = self.rig.cores();
        let versions = self.names.each_ref().map(|name| match check(&cores, name) {
            _ if !cores.folder().join(name).exists() => Now::Gone,
            Ok(()) => Now::Whole,
            Err(_) => Now::Damaged,
        });
        let number = |version: String| self.names.iter().position(|name| *name == version).unwrap();
        State { links: self.rig.links().map(|link| link.map(number)), trial: self.rig.trial().map(|(version, tries)| (number(version), tries)), versions }
    }
    /// How many choices are there, and how many things that are half done.
    fn leftovers(&self) -> [usize; 2] {
        let all = names(self.rig.cores().folder());
        let count = |is: &dyn Fn(&str) -> bool| all.iter().filter(|name| is(name)).count();
        [count(&|name| places::is_choice(name.as_ref())), count(&|name| name.starts_with(".tmp-"))]
    }

    fn command(&self, act: Act) -> Command {
        match act {
            Act::Install(n) => copy(&self.rig, &self.packages[n]),
            Act::UsePrevious => self.rig.command(&std::env::current_exe().unwrap(), &["use-previous"]),
            Act::Remove => self.rig.command(&std::env::current_exe().unwrap(), &["remove"]),
            Act::Starts => self.rig.command(&std::env::current_exe().unwrap(), &["trial", "starts"]),
            Act::Works => self.rig.command(&std::env::current_exe().unwrap(), &["trial", "works"]),
            Act::Damage => unreachable!("nobody of ours does that"),
        }
    }
    /// In this process, for what is done thousands of times. Whether it was done.
    fn act(&self, act: Act) -> bool {
        match act {
            Act::Install(n) => install(&system(&self.rig.data), &self.rig.data, &self.packages[n]).is_ok(),
            Act::UsePrevious => use_previous(&self.rig.data, None).is_ok(),
            Act::Damage => self.rig.links()[0].as_ref().map(|current| damage(&self.rig, current)).is_some(),
            Act::Remove => remove_unused(&self.rig.data, &Users { processes: &[], children: &[] }).is_ok(),
            Act::Starts | Act::Works => {
                trial(&self.rig.data, if act == Act::Works { trial::Step::Works } else { trial::Step::Starts });
                true
            }
        }
    }
    /// Takes away what is half done, and the choices that nobody follows. Then all that is there is what [`State`] says of it.
    fn tidy(&self) {
        let cores = self.rig.cores();
        let followed = cores.followed().unwrap();
        for name in names(cores.folder()) {
            if name.starts_with(".tmp-") || places::is_choice(name.as_ref()) && followed.as_ref() != Some(&name) {
                fs::remove_dir_all(cores.folder().join(name)).unwrap();
            }
        }
    }
    /// What can follow there. A version that was never there is as good as any other such one.
    fn acts(&self, state: State) -> Vec<Act> {
        let installs = (0..3).filter(|n| *n == 0 || state.versions[..*n].iter().all(|before| *before != Now::Gone) || state.versions[*n] != Now::Gone);
        let of_its_core = [Act::Starts, Act::Works].into_iter().filter(|_| state.trial.is_some());
        installs.map(Act::Install).chain([Act::UsePrevious, Act::Damage, Act::Remove]).chain(of_its_core).collect()
    }

    /// Kills it before each of its steps. Everybody sees what was there or what it makes of it, nothing else, and whatever is
    /// done next does with that what it does where nobody was killed. (Whether that is right, `versions/trial.rs` and `installs.rs` say)
    fn is_killed_at_any_step(&self, before: State, act: Act, seen: &mut Seen) {
        self.set("before");
        let steps = kill_before(&mut self.command(act), usize::MAX, false).unwrap();
        let after = self.state();
        let copies = matches!(act, Act::Install(_)) && before.versions != after.versions;
        if act != Act::Remove && before != after {
            check_the_order(&steps, copies, before.choice() != after.choice());
        }
        // the disk may still have the last choice but one, which is removed first of all
        let removed = steps.iter().position(|step| [libc::SYS_unlinkat, 87, 84].contains(&step.0));
        assert!(removed.is_none_or(|at| steps[..at].iter().any(is_sync)), "{before:?}, {act:?}: {steps:?}");
        seen.removed += usize::from(removed.is_some());
        // while it copies nothing depends on what is there, so that is tried once
        let first = if copies && std::mem::replace(&mut seen.copied, true) { steps.iter().position(is_rename).unwrap() } else { 0 };
        let mut followed = BTreeSet::new();
        for step in first..steps.len() {
            self.set("before");
            kill_before(&mut self.command(act), step, false);
            let state = self.state();
            seen.kills += 1;
            let at = format!("{before:?}, {act:?}, killed before step {step} of {}", steps.len());
            assert!([before.choice(), after.choice()].contains(&state.choice()), "{at}: {state:?}");
            for (n, now) in state.versions.iter().enumerate() {
                assert!([before.versions[n], after.versions[n]].contains(now), "{at}: {state:?}");
            }
            if !followed.insert((state, self.leftovers())) {
                continue;
            }
            self.keep("killed");
            for next in self.acts(state) {
                let wanted = *seen.wanted.entry((state, next)).or_insert_with(|| {
                    self.set("killed");
                    self.tidy();
                    (self.act(next), self.state())
                });
                self.set("killed");
                assert_eq!((self.act(next), self.state()), wanted, "{at}, then {next:?}");
                if next != Act::Damage && wanted.0 {
                    let [choices, half_done] = self.leftovers();
                    assert!(choices <= 2 && half_done == 0, "{at}, then {next:?}: {:?}", names(self.rig.cores().folder()));
                }
                seen.next += 1;
            }
        }
        seen.both += usize::from(before != after && followed.len() > 1);
    }
}

#[derive(Default)]
struct Seen {
    /// What each makes of a folder in which nobody was killed, and whether it does it.
    wanted: BTreeMap<(State, Act), (bool, State)>,
    copied: bool,
    removed: usize,
    kills: usize,
    next: usize,
    /// Acts that were seen not done and done.
    both: usize,
}

/// As `cp -al`.
fn copy_of(from: &Path, to: &Path) {
    let Ok(entries) = fs::read_dir(from) else { return };
    fs::create_dir_all(to).unwrap();
    fs::set_permissions(to, from.metadata().unwrap().permissions()).unwrap();
    for entry in entries.map(Result::unwrap) {
        let (path, to) = (entry.path(), to.join(entry.file_name()));
        match entry.file_type().unwrap() {
            kind if kind.is_symlink() => symlink(fs::read_link(path).unwrap(), to).unwrap(),
            kind if kind.is_dir() => copy_of(&path, &to),
            _ => fs::hard_link(path, to).unwrap(),
        }
    }
}

/// So deep, and then the one that is killed, and the one after it.
fn whatever_is_killed_the_next_one_does_the_right_thing(deepest: usize) {
    let all = Orders::new();
    let nothing = State { links: [None; 3], trial: None, versions: [Now::Gone; 3] };
    all.set("nothing");
    all.keep(&format!("{nothing:?}"));
    let (mut known, mut last, mut seen) = (BTreeSet::from([nothing]), vec![nothing], Seen::default());
    for depth in 0..=deepest {
        for before in std::mem::take(&mut last) {
            let name = format!("{before:?}");
            all.set(&name);
            all.keep("before");
            for act in all.acts(before) {
                if act != Act::Damage {
                    all.is_killed_at_any_step(before, act, &mut seen);
                }
                all.set(&name);
                all.act(act);
                let after = all.state();
                if depth < deepest && known.insert(after) {
                    all.keep(&format!("{after:?}"));
                    last.push(after);
                }
            }
        }
    }
    println!("{} states, {} kills, {} times something followed, {} acts seen not done and done", known.len(), seen.kills, seen.next, seen.both);
    assert!(if deepest < 3 { seen.both > 1 } else { known.len() >= 9 && seen.both > 10 && seen.removed > 10 });
}

/// By day: what so few acts don't lead to (above). A version is on trial, and starts, stays or is left; and one that has worked is left for
/// the one before it.
fn whatever_is_killed_in_a_trial_or_on_the_way_back_the_next_one_does_the_right_thing() {
    let (all, mut seen) = (Orders::new(), Seen { copied: true, ..Seen::default() });
    all.set("nothing");
    let mut leads_to = |act: &[Act], what: State, killed: &[Act]| {
        act.iter().for_each(|act| assert!(all.act(*act), "{act:?}"));
        assert_eq!(all.state(), what);
        all.keep("before");
        for act in killed {
            let both = seen.both;
            all.is_killed_at_any_step(what, *act, &mut seen);
            assert_eq!(seen.both, both + 1, "{what:?}, {act:?}: it was seen not done and done");
        }
        all.set("before");
    };
    let versions = [Now::Whole, Now::Whole, Now::Gone];
    let on_trial = State { links: [Some(0), None, None], trial: Some((1, 0)), versions };
    leads_to(&[Act::Install(0), Act::Install(1)], on_trial, &[Act::Starts, Act::Works, Act::UsePrevious]);
    leads_to(&[Act::Starts, Act::Works], State { links: [Some(1), Some(0), None], trial: None, versions }, &[Act::UsePrevious]);
    println!("{} kills, {} times something followed", seen.kills, seen.next);
}

pub fn is_rename(step: &Step) -> bool {
    [libc::SYS_renameat2, libc::SYS_renameat, 82].contains(&step.0)
}
fn is_sync(step: &Step) -> bool {
    step.0 == libc::SYS_fsync
}

/// For a power cut, which no test can make: what the disk is asked for, and between which steps. Here each is an `fsync`, and
/// on macOS all but the last are cheaper (`deckhand-files`, `syncs.rs`).
fn check_the_order(steps: &[Step], copies: bool, chooses: bool) {
    let mut rest = steps;
    if copies {
        let named = steps.iter().position(is_rename).unwrap();
        // every file, after its last piece and before the next file gets its descriptor
        let mut unsynced = BTreeMap::new();
        let mut files = 0;
        for (n, (call, descriptor)) in steps[..named].iter().enumerate() {
            match *call {
                libc::SYS_write => drop(unsynced.insert(descriptor, n)),
                libc::SYS_fsync => files += usize::from(unsynced.remove(descriptor).is_some()),
                libc::SYS_openat => assert!(unsynced.is_empty(), "{unsynced:?} {steps:?}"),
                _ => {}
            }
        }
        assert!(unsynced.is_empty() && files == 7, "{files} files, {unsynced:?} {steps:?}");
        // then the folders: the four for the agents, and the new one itself as the last
        let last_file = steps[..named].iter().rposition(|step| step.0 == libc::SYS_write).unwrap();
        assert_eq!(steps[last_file..named].iter().filter(|step| is_sync(step)).count(), 1 + 5, "{steps:?}");
        assert!(is_sync(&steps[named - 1]), "{steps:?}");
        rest = &steps[named + 1..];
    }
    if chooses {
        // then the links in their folder, that folder, all the names beside it, and only then the one link. Then all is kept
        let links = rest.iter().rposition(|step| [libc::SYS_mkdirat, 83].contains(&step.0)).unwrap();
        let order: String = rest[links + 1..]
            .iter()
            .filter_map(|step| match step.0 {
                libc::SYS_symlinkat | 88 => Some('l'),
                _ if is_sync(step) => Some('s'),
                _ if is_rename(step) => Some('r'),
                _ => None,
            })
            .collect();
        assert_eq!(order.trim_start_matches('l'), "sslrs", "{steps:?}");
        assert_eq!(rest.iter().filter(|step| is_rename(step)).count(), 1, "{steps:?}");
    } else {
        assert!(rest.iter().any(is_sync), "the name is kept: {steps:?}");
    }
}

/// With the real holder. What was started before the launcher was killed goes on, and the next launch finds it.
fn a_launcher_that_is_killed_leaves_nothing_in_the_way(at_each: bool) {
    let rig = Rig::new();
    rig.has(&["one"]);
    let program = rig.cores().program(places::CURRENT, places::CORE);
    let mut cores = 0;
    let mut killed_before = |step| {
        let whole = kill_before(&mut rig.command(&program, &["launch"]), step, false);
        rig.launch().unwrap_or_else(|why| panic!("{step}: {why}"));
        rig.check_one_of_each();
        cores += 1;
        assert_eq!(rig.starts().len(), cores, "{step}: a second core was started");
        end(&rig, rig.holder());
        whole
    };
    if at_each {
        let steps = (0..200).find(|step| killed_before(*step).is_some()).expect("it comes to its end");
        println!("{steps} steps");
        assert!(steps > 8, "{steps}");
    } else {
        let some = one_of_each(&killed_before(usize::MAX).unwrap());
        assert!(some.len() >= 2, "{some:?}");
        some.into_iter().for_each(|step| drop(killed_before(step)));
    }
}

fn end(rig: &Rig, holder: Pid) {
    rig.kill(holder);
    rig.wait_until("the core ends without its holder", || rig.processes().is_empty());
}

// ---- the core's store

const COMMITS: usize = 6;
/// Two rows that always say the same, and one that is only there after every other commit.
fn changes(n: usize) -> [Change; 3] {
    let row = |key: &str, row| Change { table: "tabs", key: key.into(), row };
    let text = Some(format!("{n} {}", "x".repeat(6000)));
    [row("a", text.clone()), row("b", text), row("c", n.is_multiple_of(2).then(String::new))]
}
/// This is the program that is killed.
pub fn store(data: &Path) {
    let mut store = Store::of(data);
    let found = store.load().unwrap();
    let last = found.rows.first().map_or(0, |row| row.row.split(' ').next().unwrap().parse().unwrap());
    for n in last + 1..=last + COMMITS {
        store.commit(&changes(n), if n.is_multiple_of(3) { Lasts::PowerCut } else { Lasts::Crash }).unwrap();
        fs::write(data.join("said"), n.to_string()).unwrap();
    }
}

/// `every`: at each step, or at one of so many.
fn a_core_that_is_killed_has_stored_what_it_said(every: usize) {
    let rig = in_memory();
    let v2 = places::data_v2(&rig.data);
    fs::create_dir(&v2).unwrap();
    let mut kills = 0;
    // a new one, and one that is there
    for before in [0, COMMITS] {
        for step in (0..).step_by(every) {
            let _ = fs::remove_dir_all(&v2);
            fs::create_dir(&v2).unwrap();
            fs::write(rig.data.join("said"), before.to_string()).unwrap();
            let mut command = rig.command(&std::env::current_exe().unwrap(), &["store"]);
            if before > 0 {
                assert!(command.status().unwrap().success());
            }
            let is_through = kill_before(&mut command, step, false).is_some();
            let said: usize = fs::read_to_string(rig.data.join("said")).unwrap().parse().unwrap_or(0);
            let mut store = Store::of(&rig.data);
            let found = store.load().unwrap();
            let stored = found.rows.first().map_or(0, |row| row.row.split(' ').next().unwrap().parse().unwrap());
            let wanted: Vec<_> = changes(stored).into_iter().filter_map(|it| it.row).collect();
            assert!(stored == 0 && found.rows.is_empty() || found.rows.iter().map(|it| &it.row).eq(&wanted), "killed before step {step}: there is a part of {stored}");
            // (`said` is empty for a moment while it is written)
            assert!(stored >= said && stored <= before + COMMITS && !found.may_lack, "killed before step {step}: {said} was said, and {stored} is there");
            store.commit(&changes(stored + 1), Lasts::Crash).unwrap();
            if is_through {
                assert!(step > 3 * COMMITS && said == before + COMMITS, "{step} steps, and {said} was said");
                break;
            }
            kills += 1;
        }
    }
    println!("{kills} kills");
}
