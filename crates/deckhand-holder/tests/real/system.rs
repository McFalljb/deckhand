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
    ("without_pidfds_an_end_is_still_noticed", || linux::without_pidfds_an_end_is_noticed(&[(libc::ENOSYS, true)])),
    #[cfg(target_os = "linux")]
    ("without_leave_or_room_for_pidfds_an_end_is_still_noticed", || linux::without_pidfds_an_end_is_noticed(&[(libc::EPERM, true), (libc::EMFILE, true)])),
    #[cfg(target_os = "linux")]
    ("without_pidfds_or_proc_an_end_is_still_noticed", || linux::without_pidfds_an_end_is_noticed(&[(libc::ENOSYS, false)])),
    #[cfg(target_os = "linux")]
    ("the_children_of_the_dead_are_let_go", linux::the_children_of_the_dead_are_let_go),
];

#[cfg(target_os = "linux")]
mod linux {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::fs::OpenOptionsExt;
    use std::time::Duration;

    use deckhand_os::process::{self, Life};
    use rustix::process::Pid;

    use super::*;
    use crate::rig::{before, service, shell};
    use crate::upgrades::{is_adopted, stand_in, three};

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

    /// Files may be read everywhere but below `/proc`, from [`obey`] on, by a process and all that it ever starts. As in a
    /// container that hides it. That a directory is listed there, or a file looked at, isn't forbidden.
    fn no_proc() -> OwnedFd {
        const READ_FILE: u64 = 1 << 2;
        #[repr(C, packed)]
        struct Beneath {
            allowed: u64,
            folder: i32,
        }
        let done = |answer: libc::c_long| if answer == -1 { panic!("Landlock: {}", std::io::Error::last_os_error()) } else { answer };
        // SAFETY: that is what the call reads: the one right that is ruled over. It answers with a descriptor that is ours.
        let rules = unsafe { OwnedFd::from_raw_fd(done(libc::syscall(libc::SYS_landlock_create_ruleset, &READ_FILE, size_of::<u64>(), 0)) as i32) };
        for folder in std::fs::read_dir("/").unwrap().map(|e| e.unwrap()).filter(|e| e.file_name() != "proc") {
            let Ok(folder) = std::fs::File::options().read(true).custom_flags(libc::O_PATH).open(folder.path()) else { continue };
            let rule = Beneath { allowed: READ_FILE, folder: folder.as_raw_fd() };
            // SAFETY: the rule is what this kind (1) reads, and its descriptor is open.
            done(unsafe { libc::syscall(libc::SYS_landlock_add_rule, rules.as_raw_fd(), 1, &raw const rule, 0) });
        }
        rules
    }
    /// System calls only.
    fn obey(rules: &OwnedFd) -> std::io::Result<()> {
        // SAFETY: numbers only.
        let done = unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0 && libc::syscall(libc::SYS_landlock_restrict_self, rules.as_raw_fd(), 0) == 0 };
        if done { Ok(()) } else { Err(std::io::Error::last_os_error()) }
    }

    /// Its own children of every kind, and those of a holder whose place it took: they run as long as they run, signals reach
    /// them, and each end is told. Also if nothing can be found out about a process but that its number is taken.
    /// `all`: what the system says instead of one, and whether `/proc` is there.
    pub fn without_pidfds_an_end_is_noticed(all: &[(i32, bool)]) {
        for &(errno, proc) in all {
            let rules = (!proc).then(no_proc);
            let mut rig = Rig::with(move |command| {
                before(command, move || rules.as_ref().map_or(Ok(()), obey).and_then(|()| forbid_pidfds(errno)));
            });
            let mut core = Core::new(&mut rig);
            let still_run = |core: &mut Core, some: [u64; 3]| {
                if errno == libc::ENOSYS {
                    std::thread::sleep(Duration::from_millis(450)); // they are asked about twice in that time
                }
                core.ping();
                some.iter().for_each(|n| assert_eq!(core.kids[n].process(), Process::Running, "child {n}, {errno}, {proc}"));
            };
            let own = [Role::Terminal(SIZE), Role::Stdio, service(&rig, "own")];
            let script = format!("while [ ! -e {} ]; do sleep 0.02; done; exit 5", rig.text("data/go"));
            for (n, role) in (11..).zip(own) {
                core.start(&mut rig, n, shell(role, &script));
            }
            still_run(&mut core, [11, 12, 13]);
            std::fs::write(rig.path("data/go"), "").unwrap();
            for n in [11, 12, 13] {
                assert_eq!(core.until_exit(n), (Some(5), None), "its own child");
                core.release(n);
            }

            let pids = three(&mut rig, &mut core);
            let program = stand_in(&rig, "real ends");
            assert_eq!(core.upgrade(&program), None);
            is_adopted(&mut rig, &mut core, &pids);
            still_run(&mut core, [1, 2, 3]);
            for (n, pid) in pids {
                if proc {
                    core.signal(n, libc::SIGTERM, Whom::Group);
                } else {
                    // the holder can't be sure any more whose number that is, so it signals nobody
                    let pid = Pid::from_raw(pid).unwrap();
                    core.signal(n, libc::SIGTERM, Whom::Group);
                    core.ping();
                    assert_eq!(process::life(pid, 0), Life::Runs);
                    process::signal(pid, libc::SIGTERM).unwrap();
                }
                assert_eq!(core.until_exit(n), (None, None), "it ended, and nobody tells how");
            }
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
            core.start(&mut rig, n, shell(Role::Stdio, "(sleep 0.05; exit 7) & /usr/bin/setsid sh -c 'sleep 0.1 & sleep 0.2' & exit 3"));
            assert_eq!(core.until_exit(n), (Some(3), None), "its own end, and nobody else's");
        }
        // one that outlives the program that started it, in a group of its own
        let (there, go) = (rig.text("data/there"), rig.text("data/go"));
        let waits = format!("echo >{there}; while [ ! -e {go} ]; do sleep 0.02; done");
        let script = format!("/usr/bin/setsid sh -c '{waits}' </dev/null >/dev/null 2>&1 & while [ ! -e {there} ]; do sleep 0.02; done; exit 0");
        core.start(&mut rig, 20, shell(Role::Stdio, &script));
        assert_eq!(core.until_exit(20), (Some(0), None));
        let only = |rig: &Rig, count: usize| rig.children().len() == count;
        rig.wait_until("the others are gone, and it is there", |rig| {
            core.ping();
            only(rig, 2)
        });
        assert_eq!(core.upgrade(&rig.programs.holder), None);
        core.attach(&mut rig);
        rig.wait_until("the keeper is gone, and it is there", |rig| {
            core.ping();
            only(rig, 2)
        });
        std::fs::write(rig.path("data/go"), "").unwrap();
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
