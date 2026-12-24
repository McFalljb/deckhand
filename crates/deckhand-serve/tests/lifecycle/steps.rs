//! Linux: a program that is killed before each of its steps, one after the other. A step is a system call that changes
//! something that others see. So what a crash leaves is tried at every point where it can be another thing.

use std::io;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

use deckhand_os::places;
use deckhand_serve::versions::check;
use rustix::process::Pid;

use crate::installs::{copy, small};
use crate::rig::{Rig, picture};

pub const TESTS: &[(&str, fn())] = &[
    ("an_install_that_is_killed_at_any_step_leaves_the_old_state_or_the_new_one", an_install_that_is_killed_at_any_step_leaves_the_old_state_or_the_new_one),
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

/// Runs a program and kills it before its step number `last`. If it came to its end before that: all of its steps.
#[expect(clippy::disallowed_methods, reason = "this test program has one thread, and only asks to be traced")]
#[expect(clippy::zombie_processes, reason = "it is waited for as whoever traces it has to")]
fn kill_before(command: &mut Command, last: usize) -> Option<Vec<libc::c_long>> {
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
            steps.push(entry.nr as libc::c_long);
        }
    }
}

fn an_install_that_is_killed_at_any_step_leaves_the_old_state_or_the_new_one() {
    let names = ["one", "two", "three"];
    let first = Rig::new();
    let versions = names.map(|name| crate::installs::said(copy(&first, &small(&first, name)).output().unwrap()).unwrap());
    let [_, two, three] = versions.clone().map(Some);
    let wanted = picture(&first.cores().folder().join(&versions[2])).len();
    let mut outcomes = std::collections::BTreeMap::<_, usize>::new();
    for step in 0.. {
        assert!(step < 500, "it never comes to its end");
        let rig = Rig::new();
        let packages = names.map(|name| small(&rig, name));
        packages[..2].iter().for_each(|package| assert!(copy(&rig, package).output().unwrap().status.success()));
        let old = rig.links();
        rig.cores().use_previous().unwrap();
        let whole = kill_before(&mut copy(&rig, &packages[2]), step);

        let links = rig.links();
        let new = [three.clone(), two.clone()];
        // between the two links both lead to the old one: it still runs, and the next install goes on from there
        let between = [two.clone(), two.clone()];
        assert!(links == old || links == new || links == between, "{step}: {links:?}");
        for version in links.iter().flatten() {
            check(&rig.cores(), version).unwrap_or_else(|why| panic!("{step}: {why}"));
        }
        let chosen = rig.cores().chosen().unwrap();
        assert!(rig.cores().program(chosen.name(), places::CORE).is_file());
        *outcomes.entry(links.clone()).or_default() += 1;
        if let Some(steps) = whole {
            assert_eq!(links, new);
            check_the_order(&steps);
            println!("{step} steps: {:?}", outcomes.values());
            assert!(step > 40 && outcomes.len() == 3, "{step} {outcomes:?}");
            return;
        }

        let again = kill_before(&mut copy(&rig, &packages[2]), usize::MAX).unwrap();
        // the one before may have been killed before it asked the disk for the folder's name
        let first_link = again.iter().position(is_rename);
        assert!(first_link.is_none_or(|at| again[..at].contains(&libc::SYS_fsync)), "{step}: {again:?}");
        assert_eq!((rig.links(), rig.versions().len()), (new, 3), "{step}: {:?}", rig.versions());
        assert_eq!(picture(&rig.cores().folder().join(&versions[2])).len(), wanted, "{step}");
        check(&rig.cores(), &versions[2]).unwrap();
        assert_eq!(rig.cores().turned_away_from(), None, "{step}: the user turned away from another one");
    }
}

fn is_rename(step: &libc::c_long) -> bool {
    [libc::SYS_renameat2, libc::SYS_renameat, 82].contains(step)
}

/// For a power cut, which no test can make: what the disk is asked for, and between which steps. Here each is an `fsync`, and
/// on macOS all but the last are cheaper (`deckhand-files`, `syncs.rs`).
fn check_the_order(steps: &[libc::c_long]) {
    let named = steps.iter().position(is_rename).unwrap();
    // every file, once it is written, and at last the folder that gets the name
    let (last_write, files) = (steps[..named].iter().rposition(|step| *step == libc::SYS_write).unwrap(), steps[..named].iter().filter(|step| **step == libc::SYS_openat).count());
    assert_eq!(steps[last_write + 1], libc::SYS_fsync, "{steps:?}");
    assert!(steps[..named].iter().filter(|step| **step == libc::SYS_fsync).count() >= files, "{steps:?}");
    assert_eq!(steps[named - 1], libc::SYS_fsync, "{steps:?}");
    // then its name, then the links, and all of it at the end
    let links = named + 1 + steps[named + 1..].iter().position(is_rename).unwrap();
    assert!(steps[named..links].contains(&libc::SYS_fsync), "{steps:?}");
    assert_eq!(steps[links..].iter().filter(|step| is_rename(step)).count(), 2, "{steps:?}");
    let last_change = steps.iter().rposition(|step| is_rename(step) || *step == libc::SYS_unlinkat || *step == 87).unwrap();
    assert!(steps[last_change..].contains(&libc::SYS_fsync), "{steps:?}");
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
