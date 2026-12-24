//! A system that doesn't give the holder what it asks for, or gives it processes that it never asked for; and many children.

use std::time::Instant;

use deckhand_holder_wire::launch::Role;
use deckhand_holder_wire::message::Whom;
use deckhand_holder_wire::record::Process;

use crate::core::Core;
use crate::rig::{Rig, SIZE, agent, copy_signed};

pub const TESTS: &[(&str, fn())] = &[
    ("two_hundred_children_are_no_trouble", two_hundred_children_are_no_trouble),
    #[cfg(target_os = "linux")]
    ("without_pidfds_an_end_is_still_noticed", linux::without_pidfds_an_end_is_still_noticed),
    #[cfg(target_os = "linux")]
    ("the_children_of_the_dead_are_let_go", linux::the_children_of_the_dead_are_let_go),
];

#[cfg(target_os = "linux")]
mod linux {
    use std::time::Duration;

    use super::*;
    use crate::rig::{before, shell};
    use crate::upgrades::{is_adopted, stand_in};

    /// From now on this process, and all that it ever starts, gets that error for both calls about pidfds. As an old kernel
    /// answers, a sandbox, or a full table.
    fn forbid_pidfds(errno: i32) -> std::io::Result<()> {
        const fn instruction(code: u32, jt: u8, jf: u8, k: u32) -> libc::sock_filter {
            libc::sock_filter { code: code as u16, jt, jf, k }
        }
        let is = |call: libc::c_long, skip: u8| instruction(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, skip, 0, call as u32);
        let mut program = [
            instruction(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0, 0), // the call's number comes first
            is(libc::SYS_pidfd_open, 2),
            is(libc::SYS_pidfd_send_signal, 1),
            instruction(libc::BPF_RET | libc::BPF_K, 0, 0, libc::SECCOMP_RET_ALLOW),
            instruction(libc::BPF_RET | libc::BPF_K, 0, 0, libc::SECCOMP_RET_ERRNO | errno as u32),
        ];
        let filter = libc::sock_fprog { len: program.len() as u16, filter: program.as_mut_ptr() };
        // SAFETY: the filter lives as long as the call, which copies it.
        let done = unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0 && libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &raw const filter) == 0 };
        if done { Ok(()) } else { Err(std::io::Error::last_os_error()) }
    }

    /// Its own children, and those of a holder whose place it took: they run as long as they run, signals reach them, and
    /// each end is told.
    pub fn without_pidfds_an_end_is_still_noticed() {
        for errno in [libc::ENOSYS, libc::EPERM, libc::EMFILE] {
            let mut rig = Rig::with(|command| {
                before(command, move || forbid_pidfds(errno));
            });
            let mut core = Core::new(&mut rig);
            let mut pids = vec![];
            for n in [1, 2, 3] {
                pids.push((n, core.start(&mut rig, n, agent(Role::Stdio, &["echo"]))));
            }
            let still_run = |core: &mut Core, some: &[u64]| {
                std::thread::sleep(Duration::from_millis(500)); // they are asked about twice in that time
                core.ping();
                some.iter().for_each(|n| assert_eq!(core.kids[n].process(), Process::Running, "child {n}"));
            };
            still_run(&mut core, &[1, 2, 3]);
            core.close_input(1);
            assert_eq!(core.until_exit(1), (Some(0), None), "its own child");
            core.release(1);

            let program = stand_in(&rig, "real ends");
            assert_eq!(core.upgrade(&program), None);
            is_adopted(&mut rig, &mut core, &pids[1..]);
            still_run(&mut core, &[2, 3]);
            core.close_input(2);
            assert_eq!(core.until_exit(2), (None, None), "it ended, and nobody tells how");
            core.signal(3, libc::SIGTERM, Whom::Process);
            assert_eq!(core.until_exit(3), (None, None));
            assert!(rig.log().contains("so it is asked about"));
        }
    }

    /// In a container the holder may be the first process, so whoever loses its parent becomes its child.
    pub fn the_children_of_the_dead_are_let_go() {
        let mut rig = Rig::with(|command| {
            before(command, || {
                // SAFETY: a system call with numbers only.
                unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1) };
                Ok(())
            });
        });
        let mut core = Core::new(&mut rig);
        let pid = core.start(&mut rig, 1, agent(Role::Stdio, &["echo"]));
        for n in 2..12 {
            core.start(&mut rig, n, shell(Role::Stdio, "(sleep 0.05; exit 7) & (sleep 0.1 & sleep 0.2) & exit 3"));
            assert_eq!(core.until_exit(n), (Some(3), None), "its own end, and nobody else's");
        }
        // nothing else happens at the holder then, and it finds them anyway when something does
        std::thread::sleep(Duration::from_millis(400));
        rig.wait_until("nobody waits to be let go", |rig| {
            core.ping();
            rig.children() == [pid]
        });
    }
}

/// How much memory and time it takes, in the test's output. What must hold is only that nothing of it takes long.
fn two_hundred_children_are_no_trouble() {
    const MANY: u64 = 200;
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    let memory = |rig: &Rig| {
        let listed = std::process::Command::new("/bin/ps").args(["-o", "rss=", "-p", &rig.pid().to_string()]).output().unwrap().stdout;
        String::from_utf8(listed).unwrap().trim().parse::<u64>().unwrap()
    };
    let before = memory(&rig);
    let start = Instant::now();
    for n in 1..=MANY {
        core.spawn(n, agent(if n % 4 == 0 { Role::Stdio } else { Role::Terminal(SIZE) }, &["echo"]));
    }
    core.until("all of them run and are ready", |core| core.kids.values().all(|kid| kid.text().contains("ready")));
    let started = start.elapsed();
    let pids: Vec<_> = core.kids.values().map(|kid| kid.pid()).collect();
    pids.iter().for_each(|pid| rig.guard(*pid));

    let line = format!("{}\n", "x".repeat(900));
    let round = |core: &mut Core, n: usize| {
        let start = Instant::now();
        (1..=MANY).for_each(|key| core.input(key, line.as_bytes()));
        core.until("each has answered", |core| core.kids.values().all(|kid| kid.text().contains(&format!("{n} x"))));
        start.elapsed()
    };
    let busy = round(&mut core, 0);
    let start = Instant::now();
    assert_eq!(core.upgrade(&rig.programs.holder), None);
    core.attach(&mut rig);
    let upgrade = start.elapsed();
    assert_eq!(core.kids.values().map(|kid| kid.pid()).collect::<Vec<_>>(), pids);
    assert!(core.kids.values().all(|kid| kid.process() == Process::Running));
    // a file that this machine has never run, as after every update. Nobody reads the terminals for so long, and macOS throws
    // the last output of one that ends away when that takes 0.6 s
    let new = copy_signed(&rig.programs.holder, &rig.path("new"), "dev.deckhand.core");
    let start = Instant::now();
    assert_eq!(core.upgrade(&new), None);
    core.attach(&mut rig);
    let first_time = start.elapsed();
    let again = round(&mut core, 1);
    println!("{MANY} children: ready after {started:?}, a line to each and back {busy:?} and {again:?}, an upgrade {upgrade:?}, to a new file {first_time:?}, {before} KiB, then {} KiB", memory(&rig));
    rig.log().lines().filter(|line| line.contains("the try")).for_each(|line| println!("{line}"));
    assert!([started, busy, again, upgrade, first_time].iter().all(|it| it.as_secs() < 5));

    let start = Instant::now();
    (1..=MANY).for_each(|key| core.signal(key, libc::SIGKILL, Whom::Group));
    core.until("all have ended", |core| core.kids.values().all(|kid| kid.exit().is_some()));
    println!("all ended after {:?}", start.elapsed());
}
