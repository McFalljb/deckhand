//! Linux: a program that is killed before each of its steps, one after the other. A step is a system call that changes
//! something that others see. So what a crash leaves is tried at every point where it can be another thing.

use std::collections::BTreeMap;
use std::io;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

use deckhand_os::places;
use deckhand_serve::versions::check;
use rustix::process::Pid;

use crate::installs::{copy, damage, put, small};
use crate::rig::Rig;

pub const TESTS: &[(&str, fn())] = &[
    // killed at any step, each leaves the old core current or the new one
    ("the_first_install_is_killed_at_any_step", || Killed { before: (0, false, false), then: Some(0), ends_with: [Some(0), None, None] }.is_tried()),
    ("an_install_is_killed_at_any_step", || Killed { before: (2, false, false), then: Some(2), ends_with: [Some(2), Some(1), None] }.is_tried()),
    ("an_install_after_a_choice_is_killed_at_any_step", || Killed { before: (2, true, false), then: Some(2), ends_with: [Some(2), Some(0), None] }.is_tried()),
    ("a_choice_is_killed_at_any_step", || Killed { before: (2, false, false), then: None, ends_with: [Some(0), Some(1), Some(1)] }.is_tried()),
    ("an_install_instead_of_a_damaged_choice_is_killed_at_any_step", || Killed { before: (2, true, true), then: Some(1), ends_with: [Some(1), Some(1), None] }.is_tried()),
    ("a_launcher_that_is_killed_at_any_step_leaves_nothing_in_the_way", a_launcher_that_is_killed_at_any_step_leaves_nothing_in_the_way),
];

/// Whether a call changes something that others see. (What a program it starts does isn't its own step.)
fn is_a_step(call: libc::c_long, flags: u64) -> bool {
    match call {
        libc::SYS_openat => flags & (libc::O_CREAT as u64) != 0,
        libc::SYS_write | libc::SYS_mkdirat | libc::SYS_unlinkat | libc::SYS_symlinkat | libc::SYS_renameat | libc::SYS_renameat2 | libc::SYS_fchmod | libc::SYS_fsync => true,
        libc::SYS_clone | libc::SYS_clone3 | libc::SYS_vfork | libc::SYS_kill | libc::SYS_flock | libc::SYS_sendmsg => true,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_open | libc::SYS_mkdir | libc::SYS_unlink | libc::SYS_rmdir | libc::SYS_symlink | libc::SYS_rename | libc::SYS_chmod => true,
        _ => false,
    }
}

/// What a program did: the call, and its first argument, which for many is a descriptor.
type Step = (libc::c_long, u64);

/// Runs a program and kills it before its step number `last`. If it came to its end before that: all of its steps.
#[expect(clippy::disallowed_methods, reason = "this test program has one thread, and only asks to be traced")]
#[expect(clippy::zombie_processes, reason = "it is waited for as whoever traces it has to")]
fn kill_before(command: &mut Command, last: usize) -> Option<Vec<Step>> {
    // SAFETY: one system call, which has no conditions.
    unsafe { command.pre_exec(|| if libc::ptrace(libc::PTRACE_TRACEME, 0, 0, 0) == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }) };
    let child = command.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let pid = child.id() as libc::pid_t;
    let go_on = |signal: libc::c_int| {
        // SAFETY: the child is ours, is traced, and stands still.
        assert_eq!(unsafe { libc::ptrace(libc::PTRACE_SYSCALL, pid, 0, signal) }, 0, "{}", io::Error::last_os_error());
    };
    let mut status = 0;
    let mut wait = || {
        // SAFETY: `status` is writable.
        assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
        status
    };
    assert!(libc::WIFSTOPPED(wait()), "it stands still when the program begins");
    // EXITKILL: it ends with this test
    let options = libc::PTRACE_O_TRACESYSGOOD | libc::PTRACE_O_EXITKILL;
    // SAFETY: as above.
    assert_eq!(unsafe { libc::ptrace(libc::PTRACE_SETOPTIONS, pid, 0, options) }, 0);
    let mut steps = vec![];
    let mut signal = 0;
    loop {
        go_on(signal);
        let status = wait();
        if !libc::WIFSTOPPED(status) {
            return Some(steps);
        }
        signal = libc::WSTOPSIG(status);
        if signal != libc::SIGTRAP | 0x80 {
            continue; // a signal for it, which it gets
        }
        signal = 0;
        // SAFETY: a struct of numbers, that the kernel fills in.
        let mut about: libc::ptrace_syscall_info = unsafe { std::mem::zeroed() };
        // SAFETY: it is writable for the size that is said.
        let size = unsafe { libc::ptrace(libc::PTRACE_GET_SYSCALL_INFO, pid, size_of_val(&about), &raw mut about) };
        assert!(size > 0, "{}", io::Error::last_os_error());
        if about.op != libc::PTRACE_SYSCALL_INFO_ENTRY {
            continue;
        }
        // SAFETY: the kernel says that this is the one that it has filled in.
        let entry = unsafe { about.u.entry };
        if is_a_step(entry.nr as libc::c_long, entry.args[2]) {
            if steps.len() == last {
                // SAFETY: as above. It stands still, so nobody has waited for its end yet.
                assert_eq!(unsafe { libc::kill(pid, libc::SIGKILL) }, 0);
                while libc::WIFSTOPPED(wait()) {}
                return None;
            }
            steps.push((entry.nr as libc::c_long, entry.args[0]));
        }
    }
}

/// What is killed before each of its steps, after what, and which versions can be current then. The versions are numbered in the
/// order of their installation.
struct Killed {
    /// Installs these, turns away from the last one, and damages the one that is current then.
    before: (usize, bool, bool),
    /// Installs this one, or asks for the core before.
    then: Option<usize>,
    /// If it wasn't killed.
    ends_with: [Option<usize>; 3],
}

impl Killed {
    fn is_tried(&self) {
        let Self { before: (installed, turns_away, damages), then, ends_with } = *self;
        let rig = Rig::new();
        let packages = ["one", "two", "three"].map(|name| small(&rig, name));
        // every state is prepared once, and copied to where it is needed
        let v2 = rig.data.join("v2");
        let set = |from: &str| {
            let _ = std::fs::remove_dir_all(&v2);
            let from = rig.root.path().join(from);
            assert!(!from.exists() || Command::new("cp").arg("-a").args([&from, &v2]).status().unwrap().success());
        };
        let keep = |name: &str| {
            let _ = std::fs::remove_dir_all(rig.root.path().join(name));
            let _ = std::fs::rename(&v2, rig.root.path().join(name)); // (nothing is there before the first install)
        };
        let versions = [0, 1, 2].map(|n| put(&rig, &packages[n]).unwrap());
        let links = |links: [Option<usize>; 3]| links.map(|link| link.map(|n| versions[n].clone()));
        set("nothing");
        packages[..installed].iter().for_each(|package| drop(put(&rig, package).unwrap()));
        if turns_away {
            rig.use_previous().unwrap();
        }
        let old = rig.links()[0].clone();
        if damages {
            damage(&rig, old.as_ref().unwrap());
        }
        keep("before");
        // the damaged one is the only one that may be current and not whole
        let is_damaged = |version: &Option<String>| damages && *version == old;
        let is_whole = |when: &str| {
            for version in rig.links().iter().filter(|version| !is_damaged(version)).flatten() {
                check(&rig.cores(), version).unwrap_or_else(|why| panic!("{when}: {why}"));
            }
        };
        let ask = || match then {
            Some(n) => copy(&rig, &packages[n]),
            None => rig.command(&std::env::current_exe().unwrap(), &["use-previous"]),
        };

        let mut outcomes = BTreeMap::<_, usize>::new();
        for step in 0.. {
            assert!(step < 200, "it never comes to its end");
            set("before");
            let steps = kill_before(&mut ask(), step);
            let [current, previous, turned_away] = rig.links();
            assert!(current == old || current == links(ends_with)[0], "{step}: {old:?} {current:?}");
            is_whole(&format!("{step}"));
            *outcomes.entry(rig.links()).or_default() += 1;
            let is_done = rig.links() == links(ends_with);
            keep("killed");

            // the same again
            set("killed");
            if let Some(n) = then {
                let again = kill_before(&mut ask(), usize::MAX).unwrap();
                // the one before may have been killed before it asked the disk for the folder's name
                let first_link = again.iter().position(is_rename);
                assert!(first_link.is_none_or(|at| again[..at].iter().any(is_sync)), "{step}: {again:?}");
                assert_eq!((rig.links(), rig.versions().len()), (links(ends_with), installed.max(n + 1)), "{step}: {:?}", rig.versions());
            } else {
                // (what was done is changed back)
                let [now, before] = [usize::from(is_done), usize::from(!is_done)];
                assert_eq!(rig.use_previous().unwrap(), versions[now], "{step}");
                assert_eq!(rig.links(), links([Some(now), Some(before), Some(before)]), "{step}");
            }
            is_whole(&format!("{step}, again"));

            // or another version
            set("killed");
            put(&rig, &packages[2]).unwrap();
            let before = if current.as_ref() == Some(&versions[2]) || is_damaged(&current) { &previous } else { &current };
            assert_eq!(rig.links(), [Some(versions[2].clone()), before.clone(), None], "{step}");
            is_whole(&format!("{step}, another"));

            // or the core before, if there is one
            set("killed");
            let is_cut_off = previous == current && turned_away.is_some() && turned_away != current;
            let could = rig.cores().has_previous() || is_cut_off;
            let done = rig.use_previous();
            assert_eq!(done.is_ok(), could, "{step}: {done:?}");
            assert_eq!(rig.links()[0], if could && !is_cut_off { previous } else { current }, "{step}");
            is_whole(&format!("{step}, a choice"));

            if let Some(steps) = steps {
                assert!(is_done);
                if then == Some(2) {
                    check_the_order(&steps);
                }
                println!("{step} steps, {:?}", outcomes.values());
                assert!(outcomes.len() > 1);
                return;
            }
        }
    }
}

fn is_rename(step: &Step) -> bool {
    [libc::SYS_renameat2, libc::SYS_renameat, 82].contains(&step.0)
}
fn is_sync(step: &Step) -> bool {
    step.0 == libc::SYS_fsync
}

/// For a power cut, which no test can make: what the disk is asked for, and between which steps. Here each is an `fsync`, and
/// on macOS all but the last are cheaper (`deckhand-files`, `syncs.rs`).
fn check_the_order(steps: &[Step]) {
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
    // then its name, then the links, and all of it at the end
    let links = named + 1 + steps[named + 1..].iter().position(is_rename).unwrap();
    assert!(steps[named..links].iter().any(is_sync), "{steps:?}");
    assert_eq!(steps[links..].iter().filter(|step| is_rename(step)).count(), 2, "{steps:?}");
    let last_change = steps.iter().rposition(|step| is_rename(step) || [libc::SYS_unlinkat, 87].contains(&step.0)).unwrap();
    assert!(steps[last_change..].iter().any(is_sync), "{steps:?}");
}

/// With the real holder. What was started before the launcher was killed goes on, and the next launch finds it.
fn a_launcher_that_is_killed_at_any_step_leaves_nothing_in_the_way() {
    let rig = Rig::new();
    rig.install(&rig.package("one"));
    let program = rig.cores().program("current", places::CORE);
    let mut cores = 0;
    for step in 0.. {
        assert!(step < 200, "it never comes to its end");
        let whole = kill_before(&mut rig.command(&program, &["launch"]), step);
        rig.launch().unwrap_or_else(|why| panic!("{step}: {why}"));
        rig.check_one_of_each();
        cores += 1;
        assert_eq!(rig.starts().len(), cores, "{step}: a second core was started");
        if whole.is_some() {
            println!("{step} steps");
            assert!(step > 8, "{step}");
            return;
        }
        end(&rig, rig.holder());
    }
}

fn end(rig: &Rig, holder: Pid) {
    rig.kill(holder);
    rig.wait_until("the core ends without its holder", || rig.processes().is_empty());
}
