//! Processes: forking safely, noticing ends, and telling one from another that got its number.

use std::io;
#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

use rustix::process::{Pid, WaitOptions, WaitStatus};

// ---- starting

/// Forks. The child runs `child` with `state`, still as this program, until it becomes another or exits.
///
/// Refused (`ResourceBusy`) while this process has a second thread: the child would have only the one that forked, and
/// whatever lock the other held would be held for ever. With one thread the child may do what any process may, except
/// to use what a library shares with other processes, such as macOS's frameworks. That is why `state` has to be
/// `Send`, and `child` can't capture anything: a proof that this process may use them doesn't go along
/// (`deckhand_trust::secframework::NotForked`).
pub fn fork<T: Send>(state: T, child: fn(T) -> !) -> io::Result<Pid> {
    let threads = threads()?;
    if threads != 1 {
        return Err(io::Error::new(io::ErrorKind::ResourceBusy, format!("{threads} threads run, and only one may")));
    }
    // SAFETY: this is the only thread, so no lock is held and nothing is half done in the child's copy.
    match unsafe { libc::fork() } {
        -1 => Err(io::Error::last_os_error()),
        0 => {
            // A panic must not run on into what the parent was doing
            let _ = catch_unwind(AssertUnwindSafe(|| child(state)));
            // SAFETY: it ends the child. Nothing that the parent wanted done at its own end is done here.
            unsafe { libc::_exit(101) }
        }
        pid => Ok(Pid::from_raw(pid).expect("a child has a number")),
    }
}

/// Every signal does what it does by default, and none is held back. For a child on its way to become a program: what
/// is ignored stays so through an exec, and a shell that ignores `SIGPIPE` isn't one.
pub fn reset_signals() {
    reset_signals_but(&[]);
}

/// The same, but these are held back, if they were already or not: what comes of them waits for [`let_through`].
pub fn reset_signals_but(held: &[i32]) {
    // `NSIG` isn't in libc for both; numbers that are no signal are refused, and so are the two that can't be caught
    for signal in 1..=64 {
        // SAFETY: the default needs no code of ours.
        unsafe { libc::signal(signal, libc::SIG_DFL) };
    }
    // SAFETY: a sigset_t of zeros is a valid value, and `sigemptyset` then sets it.
    unsafe {
        let mut back: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut back);
        held.iter().for_each(|signal| _ = libc::sigaddset(&mut back, *signal));
        libc::sigprocmask(libc::SIG_SETMASK, &back, std::ptr::null_mut());
    }
}

/// From now on a write to something whose other end is gone is an error, and doesn't end this process. Every Rust program
/// begins so; whoever has called [`reset_signals`] and goes on working needs it again.
pub fn ignore_broken_pipes() {
    // SAFETY: it needs no code of ours.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
}

/// What comes of a signal from now on waits for [`let_through`], also if this process becomes another program meanwhile.
pub fn hold_back(signal: i32) {
    change_mask(libc::SIG_BLOCK, signal);
}
pub fn let_through(signal: i32) {
    change_mask(libc::SIG_UNBLOCK, signal);
}

fn change_mask(how: i32, signal: i32) {
    // SAFETY: a sigset_t of zeros is a valid value, `sigemptyset` then sets it, and a number that is no signal isn't added.
    unsafe {
        let mut one: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut one);
        libc::sigaddset(&mut one, signal);
        libc::sigprocmask(how, &one, std::ptr::null_mut());
    }
}

// ---- ending

/// How a process ended. Neither: it can't be known.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Exit {
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

impl Exit {
    fn of(status: WaitStatus) -> Self {
        Self { code: status.exit_status(), signal: status.terminating_signal() }
    }
    pub fn is_known(self) -> bool {
        self != Self::default()
    }
}

/// Whether a child of ours has ended, and how. After that its number is free, and may become another process's.
/// `None`: it runs. An error (`ECHILD`): it isn't our child, or was asked for already.
pub fn reap(child: Pid) -> io::Result<Option<Exit>> {
    loop {
        match rustix::process::waitpid(Some(child), WaitOptions::NOHANG) {
            Err(rustix::io::Errno::INTR) => {}
            ended => return Ok(ended?.map(|(_, status)| Exit::of(status))),
        }
    }
}

/// The same of one that then still waits to be reaped. Its number stays its own until that is done, and its group's.
pub fn ended(child: Pid) -> io::Result<Option<Exit>> {
    use rustix::process::{WaitId, WaitIdOptions, waitid};
    loop {
        match waitid(WaitId::Pid(child), WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT) {
            Err(rustix::io::Errno::INTR) => {}
            // (macOS tells of one that is only stopped, too, though it isn't asked)
            ended => return Ok(ended?.map(|it| Exit { code: it.exit_status(), signal: it.terminating_signal() }).filter(|exit| exit.is_known())),
        }
    }
}

/// Some child of this process that has ended and wasn't reaped yet; it is left so. For what the system made our child: in a
/// container, everybody whose parent has ended.
pub fn unreaped() -> Option<Pid> {
    // SAFETY: a siginfo_t of zeros is valid, `it` is writable, and `si_pid` is what waitid fills in; it stays 0 if there is
    // nobody.
    unsafe {
        let mut it: libc::siginfo_t = std::mem::zeroed();
        let done = libc::waitid(libc::P_ALL, 0, &mut it, libc::WEXITED | libc::WNOHANG | libc::WNOWAIT);
        // (macOS as above)
        let has_ended = done == 0 && [libc::CLD_EXITED, libc::CLD_KILLED, libc::CLD_DUMPED].contains(&it.si_code);
        if has_ended { Pid::from_raw(it.si_pid()) } else { None }
    }
}

/// Is ready to read ([`AsFd`]) when a watched process has ended. It needn't be our child. This is a hint: a child still
/// has to be reaped, and one that couldn't be watched has to be asked for now and then ([`life`], [`reap`]).
#[derive(Debug)]
pub struct Ends {
    set: OwnedFd,
    /// Linux: each process's own descriptor, until it is let go of. It is taken out of the set when its end was read, or
    /// before it is closed: a forked copy of it would keep it there, and ready for ever.
    #[cfg(target_os = "linux")]
    watched: std::collections::BTreeMap<i32, OwnedFd>,
}

impl AsFd for Ends {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.set.as_fd()
    }
}

#[cfg(target_os = "linux")]
impl Ends {
    pub fn new() -> io::Result<Self> {
        Ok(Self { set: rustix::event::epoll::create(rustix::event::epoll::CreateFlags::CLOEXEC)?, watched: Default::default() })
    }

    /// An error is never proof that it ended, except `ESRCH`: the system may be old, forbid this, or have no descriptor
    /// left.
    pub fn watch(&mut self, process: Pid) -> io::Result<()> {
        use rustix::event::epoll;
        let fd = rustix::process::pidfd_open(process, rustix::process::PidfdFlags::empty())?;
        let pid = process.as_raw_nonzero().get();
        self.unwatch(process);
        epoll::add(&self.set, &fd, epoll::EventData::new_u64(pid as u64), epoll::EventFlags::IN)?;
        self.watched.insert(pid, fd);
        Ok(())
    }

    /// Its end isn't told any more, and no signal reaches it here.
    pub fn unwatch(&mut self, process: Pid) {
        if let Some(fd) = self.watched.remove(&process.as_raw_nonzero().get()) {
            let _ = rustix::event::epoll::delete(&self.set, fd); // an error: its end was read
        }
    }

    /// Sends a signal to a watched process, or to the whole group that it leads, and never to one that got its number since.
    /// Its descriptor names the group also when it has ended itself and was reaped. `None`: it isn't watched.
    pub fn signal(&self, process: Pid, signal: i32, group: bool) -> Option<io::Result<()>> {
        let fd = self.watched.get(&process.as_raw_nonzero().get())?;
        let send = |signal: i32, flags: u32| -> io::Result<()> {
            // SAFETY: the descriptor is open, no other information goes along, and it answers with an error or 0.
            let sent = unsafe { libc::syscall(libc::SYS_pidfd_send_signal, fd.as_raw_fd(), signal, std::ptr::null::<libc::siginfo_t>(), flags) };
            if sent == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
        };
        if !group {
            return Some(send(signal, 0));
        }
        const TO_THE_GROUP: u32 = 1 << 2; // PIDFD_SIGNAL_PROCESS_GROUP
        Some(match send(signal, TO_THE_GROUP) {
            // before Linux 6.9: only as long as it is there itself, which is asked just before
            Err(e) if e.raw_os_error() == Some(libc::EINVAL) => send(0, 0).and_then(|()| signal_group(process, signal)),
            sent => sent,
        })
    }

    /// Those that ended since, each once. Linux doesn't say how to anybody but the parent.
    pub fn read(&mut self) -> io::Result<Vec<(Pid, Option<Exit>)>> {
        use rustix::event::{Timespec, epoll};
        let mut ended = vec![];
        loop {
            let mut events = [epoll::Event { flags: epoll::EventFlags::empty(), data: epoll::EventData::new_u64(0) }; 32];
            let n = match epoll::wait(&self.set, &mut events, Some(&Timespec { tv_sec: 0, tv_nsec: 0 })) {
                Err(rustix::io::Errno::INTR) => continue,
                n => n?,
            };
            for event in &events[..n] {
                let pid = event.data.u64() as i32;
                self.watched.get(&pid).map_or(Ok(()), |fd| epoll::delete(&self.set, fd))?;
                ended.push((Pid::from_raw(pid).expect("it was one"), None));
            }
            if n < events.len() {
                return Ok(ended);
            }
        }
    }
}

#[cfg(target_os = "macos")]
impl Ends {
    pub fn new() -> io::Result<Self> {
        let set = rustix::event::kqueue::kqueue()?;
        crate::fd::keep(&set)?;
        Ok(Self { set })
    }

    /// `ESRCH`: it has ended (a child of ours has to be reaped still). No other error is proof of that.
    pub fn watch(&mut self, process: Pid) -> io::Result<()> {
        use rustix::event::kqueue::{Event, EventFilter, EventFlags, ProcessEvents};
        let flags = ProcessEvents::EXIT | ProcessEvents::from_bits_retain(libc::NOTE_EXITSTATUS);
        let event = Event::new(EventFilter::Proc { pid: process, flags }, EventFlags::ADD | EventFlags::ONESHOT, std::ptr::null_mut());
        let nothing: &mut [Event] = &mut [];
        // SAFETY: a process is named by its number, so there is no descriptor that could be closed too early.
        unsafe { rustix::event::kqueue::kevent(&self.set, &[event], nothing, Some(Duration::ZERO)) }?;
        Ok(())
    }

    /// Its end isn't told any more, also if it has happened already.
    pub fn unwatch(&mut self, process: Pid) {
        use rustix::event::kqueue::{Event, EventFilter, EventFlags, ProcessEvents};
        let event = Event::new(EventFilter::Proc { pid: process, flags: ProcessEvents::EXIT }, EventFlags::DELETE, std::ptr::null_mut());
        let nothing: &mut [Event] = &mut [];
        // SAFETY: as above.
        let _ = unsafe { rustix::event::kqueue::kevent(&self.set, &[event], nothing, Some(Duration::ZERO)) }; // an error: it isn't watched
    }

    /// Those that ended since, each once, and how.
    pub fn read(&mut self) -> io::Result<Vec<(Pid, Option<Exit>)>> {
        use rustix::event::kqueue::{Event, EventFilter, ProcessEvents, kevent};
        let mut ended = vec![];
        loop {
            let mut events: Vec<Event> = Vec::with_capacity(32);
            // SAFETY: nothing is registered here.
            match unsafe { kevent(&self.set, &[], rustix::buffer::spare_capacity(&mut events), Some(Duration::ZERO)) } {
                Err(rustix::io::Errno::INTR) => continue,
                n => n?,
            };
            for event in &events {
                let EventFilter::Proc { pid, flags } = event.filter() else { continue };
                if flags.contains(ProcessEvents::EXIT) {
                    let status = event.data() as i32;
                    let known = flags.bits() & libc::NOTE_EXITSTATUS != 0;
                    let exit = Exit { code: libc::WIFEXITED(status).then(|| libc::WEXITSTATUS(status)), signal: libc::WIFSIGNALED(status).then(|| libc::WTERMSIG(status)) };
                    ended.push((pid, known.then_some(exit)));
                }
            }
            if events.len() < 32 {
                return Ok(ended);
            }
        }
    }
}

/// To a process by its number: whoever has it now. Sure to be the right one only for a child of ours that wasn't reaped.
pub fn signal(process: Pid, signal: i32) -> io::Result<()> {
    // SAFETY: it takes numbers only.
    if unsafe { libc::kill(process.as_raw_nonzero().get(), signal) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// To all of a group, by its number.
pub fn signal_group(group: Pid, signal: i32) -> io::Result<()> {
    if group == Pid::INIT {
        return Err(io::ErrorKind::InvalidInput.into()); // the system takes -1 for everybody
    }
    // SAFETY: it takes numbers only.
    if unsafe { libc::kill(-group.as_raw_nonzero().get(), signal) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

// ---- telling one from another

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Life {
    Runs,
    /// It is gone, or waits to be reaped, or the number is another process's.
    Ended,
    /// It can't be told. That is no proof of an end, so it counts as running.
    Unknown,
}

/// Whether the process that had this number at `born` still runs. `born`: from [`born`]; 0 isn't compared.
pub fn life(process: Pid, born: u64) -> Life {
    match about(process) {
        Ok(it) if it.ended || (born != 0 && it.born != born) => Life::Ended,
        Ok(_) => Life::Runs,
        Err(_) if rustix::process::test_kill_process(process) == Err(rustix::io::Errno::SRCH) => Life::Ended,
        Err(_) => Life::Unknown,
    }
}

/// When it began, as a number that no later process with the same pid has. Only good for comparing.
pub fn born(process: Pid) -> Option<u64> {
    about(process).ok().map(|it| it.born)
}

/// It, the one that started it, and so on, up to the system's first one: each with when it [began](born). Whoever outlives its
/// parent has another one from then on, so this is no proof that somebody was *not* started by somebody else. Empty: it is gone.
pub fn line(process: Pid) -> Vec<(Pid, u64)> {
    const MOST: usize = 64;
    let mut line = vec![];
    let mut next = Some(process);
    while let Some(process) = next.filter(|_| line.len() < MOST)
        && let Ok(it) = about(process)
    {
        line.push((process, it.born));
        next = Pid::from_raw(it.parent).filter(|parent| *parent != process);
    }
    line
}

/// The same of a group: whether anybody lives in it. `Unknown`: somebody may be in it whom this process can't look at.
///
/// `Ended` only if two looks in a row say it. One goes from process to process, and misses whoever has a child and ends
/// meanwhile, and the child too, which wasn't there when it began.
pub fn group_life(group: Pid) -> Life {
    match look_at_group(group) {
        Life::Ended => look_at_group(group),
        its => its,
    }
}
fn look_at_group(group: Pid) -> Life {
    let all = lives(group);
    let is_empty = || rustix::process::test_kill_process_group(group) == Err(rustix::io::Errno::SRCH);
    if all.contains(&Life::Runs) {
        Life::Runs
    } else if !all.is_empty() && !all.contains(&Life::Unknown) || is_empty() {
        Life::Ended
    } else {
        Life::Unknown
    }
}

/// Whether a process has this number, also one that waits to be reaped. **As long as somebody is in the group that a process led,
/// no other process gets its number.** So if one has it that isn't that process, nobody is left in its group.
pub fn is_taken(number: Pid) -> bool {
    rustix::process::test_kill_process(number) != Err(rustix::io::Errno::SRCH)
}

/// The file a process runs: its device and its number there. An exec of another program changes it.
pub fn program(process: Pid) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let file = std::fs::metadata(program_path(process)?).ok()?;
    Some((file.dev(), file.ino()))
}

/// Whether `process` currently holds the exact file `(dev, ino)` open at descriptor number `fd`.
pub fn has_fd_file(process: Pid, fd: i32, dev: u64, ino: u64) -> bool {
    fd_file(process, fd) == Some((dev, ino))
}

/// Whether `process` currently holds a writable exclusive `flock(LOCK_EX)` on the exact file `(dev, ino)` at `fd`.
/// This proves occupancy, not service identity. An unlocked fd opener or a shared (`LOCK_SH`) flock holder on an
/// `O_RDWR` descriptor returns `false`.
pub fn has_fd_flock(process: Pid, fd: i32, lock_path: &std::path::Path, dev: u64, ino: u64) -> bool {
    fd_has_flock(process, fd, lock_path, dev, ino)
}

/// Sends `signal` to `process` (or its process group when `group` is true) ONLY if the kernel still binds
/// that exact process identity (`born`), closing the PID-reuse window (`pidfd_send_signal` on Linux,
/// `proc_signal_with_audittoken` on macOS). Never falls back to numeric `kill(-pgid, sig)`.
pub fn signal_verified(process: Pid, born: u64, signal: i32, group: bool) -> io::Result<()> {
    if process == Pid::INIT || born == 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    send_signal_verified(process, born, signal, group)
}

/// Sends `signal` to `process` ONLY if its identity (`born`) matches AND it holds an inherited exclusive `flock`
/// on `lock_path` `(dev, ino)` at `fd`, bound atomically to the process identity (`pidfd` on Linux, `audit_token_t` on macOS).
pub fn signal_fd_flock_holder(process: Pid, born: u64, fd: i32, lock_path: &std::path::Path, dev: u64, ino: u64, signal: i32) -> io::Result<()> {
    if process == Pid::INIT || born == 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    send_signal_fd_flock_holder(process, born, fd, lock_path, dev, ino, signal)
}

/// Local TCP listening `(port, every_interface)` pairs currently held by `process`.
pub fn tcp_listen_ports(process: Pid) -> Vec<(u16, bool)> {
    process_tcp_listen_ports(process)
}

/// Short display name of a running process (executable basename or comm), if accessible.
pub fn process_name(process: Pid) -> Option<String> {
    short_name(process)
}

struct About {
    born: u64,
    /// 0: it has none.
    parent: i32,
    ended: bool,
}

/// One that lives, as [`all`] finds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    /// See [`born`]. 0: it can't be told.
    pub born: u64,
    pub parent: u32,
    pub group: u32,
    /// With that of its children that have ended, once it has waited for them. `None`: it can't be told, like that of another user's.
    pub cpu: Option<Duration>,
}

/// The processor time that the living processes of a group have used so far. A look at who is in it, not a snapshot:
/// what a process used is gone from the sum when it ends, until whoever started it has reaped it, so it can also fall. `None`: nobody
/// lives in it.
pub fn group_cpu(group: Pid) -> Option<Duration> {
    let its = all().ok()?.into_iter().filter(|it| it.group == group.as_raw_nonzero().get().unsigned_abs());
    let used: Vec<_> = its.filter_map(|it| it.cpu).collect();
    (!used.is_empty()).then(|| used.iter().sum())
}

#[cfg(target_os = "linux")]
use linux::*;
#[cfg(target_os = "linux")]
pub use linux::{all, threads};
#[cfg(target_os = "linux")]
mod linux {
    use super::*;

    /// How many this process has.
    pub fn threads() -> io::Result<usize> {
        Ok(std::fs::read_dir("/proc/self/task")?.count())
    }

    pub fn program_path(process: Pid) -> Option<String> {
        // what it runs even if the file was replaced: following this link needs no path
        Some(format!("/proc/{process}/exe"))
    }

    pub fn fd_file(process: Pid, fd: i32) -> Option<(u64, u64)> {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::metadata(format!("/proc/{}/fd/{fd}", process.as_raw_nonzero().get())).ok()?;
        Some((meta.dev(), meta.ino()))
    }

    fn fdinfo_has_flock(fdinfo: &str, ino: u64) -> bool {
        // FLOCK WRITE says exclusive, even for a read-only opener. Check the descriptor's own flags too.
        let flags = fdinfo.lines().find_map(|line| u32::from_str_radix(line.strip_prefix("flags:")?.trim(), 8).ok());
        if !flags.is_some_and(|flags| matches!(flags as i32 & libc::O_ACCMODE, libc::O_WRONLY | libc::O_RDWR)) {
            return false;
        }
        // The lock names the superblock's device, which need not be st_dev (Btrfs subvolumes, OverlayFS).
        // Check the descriptor's full (st_dev, st_ino) on both sides of this read instead.
        fdinfo.lines().any(|line| {
            // lock: 1: FLOCK ADVISORY WRITE <pid> <maj>:<min>:<ino> 0 EOF
            let mut cols = line.split_ascii_whitespace();
            if cols.next() != Some("lock:") || cols.nth(1) != Some("FLOCK") || cols.nth(1) != Some("WRITE") {
                return false;
            }
            let Some(file) = cols.nth(1) else { return false };
            let mut parts = file.split(':');
            let mut device_part = || parts.next().and_then(|n| u32::from_str_radix(n, 16).ok());
            device_part().is_some() && device_part().is_some() && parts.next().and_then(|n| n.parse().ok()) == Some(ino) && parts.next().is_none()
        })
    }

    pub fn fd_has_flock(process: Pid, fd: i32, _lock_path: &std::path::Path, dev: u64, ino: u64) -> bool {
        use std::io::Read;
        let same = || fd_file(process, fd) == Some((dev, ino));
        if !same() {
            return false;
        }
        let Ok(file) = std::fs::File::open(format!("/proc/{}/fdinfo/{fd}", process.as_raw_nonzero().get())) else {
            return false;
        };
        let mut info = String::new();
        const LIMIT: u64 = 4096;
        file.take(LIMIT).read_to_string(&mut info).is_ok_and(|n| n < LIMIT as usize) && fdinfo_has_flock(&info, ino) && same()
    }

    #[test]
    fn fdinfo_reports_the_superblock_not_the_subvolume_device() {
        let info = "flags:\t0100002\nlock:\t1: FLOCK ADVISORY WRITE 17 00:22:781 0 EOF\n";
        assert!(fdinfo_has_flock(info, 781));
        assert!(fdinfo_has_flock(&info.replace("00:22", "ff:123"), 781));
        assert!(!fdinfo_has_flock(&info.replace("00:22", "bad-device"), 781));
        assert!(!fdinfo_has_flock(info, 81));
        assert!(!fdinfo_has_flock(&info.replace("WRITE", "READ"), 781));
    }

    fn pidfd_send(pidfd: &OwnedFd, sig: i32, flags: u32) -> io::Result<()> {
        // SAFETY: `pidfd` is an open pidfd, no siginfo is passed, and the syscall returns 0 or -1 with errno.
        let sent = unsafe { libc::syscall(libc::SYS_pidfd_send_signal, pidfd.as_raw_fd(), sig, std::ptr::null::<libc::siginfo_t>(), flags) };
        if sent == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
    }

    /// Fallback for Linux < 6.9 (where `PIDFD_SIGNAL_PROCESS_GROUP` returns `EINVAL`): signals every
    /// individually identity-verified group member through its own `pidfd`, then signals the leader via `pidfd`.
    /// Never uses numeric `kill(-pgid, sig)`.
    pub(super) fn pidfd_signal_group_individually(leader_pidfd: &OwnedFd, leader: Pid, born: u64, sig: i32) -> io::Result<()> {
        let leader_raw = leader.as_raw_nonzero().get() as u32;
        if let Ok(procs) = all() {
            for p in procs {
                if p.pid <= 1 || p.pid == leader_raw || p.group != leader_raw || p.born == 0 || p.born < born {
                    continue;
                }
                let Some(mpid) = i32::try_from(p.pid).ok().and_then(Pid::from_raw) else {
                    continue;
                };
                let Ok(mpidfd) = rustix::process::pidfd_open(mpid, rustix::process::PidfdFlags::empty()) else {
                    continue;
                };
                // Re-verify member identity, group membership, and leader identity AFTER opening `mpidfd`.
                if rustix::process::getpgid(Some(mpid)).ok() == Some(leader) && life(mpid, p.born) == Life::Runs && life(leader, born) == Life::Runs && pidfd_send(leader_pidfd, 0, 0).is_ok() {
                    let _ = pidfd_send(&mpidfd, sig, 0);
                }
            }
        }
        pidfd_send(leader_pidfd, sig, 0)
    }

    pub fn send_signal_verified(process: Pid, born: u64, sig: i32, group: bool) -> io::Result<()> {
        let pidfd = rustix::process::pidfd_open(process, rustix::process::PidfdFlags::empty())?;
        // Verify birth time AFTER opening `pidfd` so the kernel handle is guaranteed bound to `(process, born)`.
        if life(process, born) != Life::Runs {
            return Err(io::Error::from_raw_os_error(libc::ESRCH));
        }
        if !group || rustix::process::getpgid(Some(process)).ok() != Some(process) {
            return pidfd_send(&pidfd, sig, 0);
        }
        const TO_THE_GROUP: u32 = 1 << 2; // PIDFD_SIGNAL_PROCESS_GROUP (Linux 6.9+)
        match pidfd_send(&pidfd, sig, TO_THE_GROUP) {
            Err(e) if e.raw_os_error() == Some(libc::EINVAL) => pidfd_signal_group_individually(&pidfd, process, born, sig),
            res => res,
        }
    }

    pub fn send_signal_fd_flock_holder(process: Pid, born: u64, fd: i32, lock_path: &std::path::Path, dev: u64, ino: u64, sig: i32) -> io::Result<()> {
        let pidfd = rustix::process::pidfd_open(process, rustix::process::PidfdFlags::empty())?;
        if life(process, born) != Life::Runs || !fd_has_flock(process, fd, lock_path, dev, ino) || life(process, born) != Life::Runs {
            return Err(io::Error::from_raw_os_error(libc::ESRCH));
        }
        pidfd_send(&pidfd, sig, 0)
    }

    pub fn process_tcp_listen_ports(process: Pid) -> Vec<(u16, bool)> {
        let mut by_inode: std::collections::BTreeMap<u64, (u16, bool)> = std::collections::BTreeMap::new();
        for (path, is_v6) in [("/proc/net/tcp", false), ("/proc/net/tcp6", true)] {
            let Ok(text) = std::fs::read_to_string(path) else {
                continue;
            };
            for line in text.lines().skip(1) {
                let cols: Vec<&str> = line.split_ascii_whitespace().collect();
                if cols.len() < 10 || cols[3] != "0A" {
                    continue;
                }
                let Some((addr_hex, port_hex)) = cols[1].split_once(':') else {
                    continue;
                };
                let Ok(port) = u16::from_str_radix(port_hex, 16) else {
                    continue;
                };
                let Ok(inode) = cols[9].parse::<u64>() else {
                    continue;
                };
                if port == 0 || inode == 0 {
                    continue;
                }
                let every_interface = if is_v6 { addr_hex == "00000000000000000000000000000000" } else { addr_hex == "00000000" };
                by_inode.insert(inode, (port, every_interface));
            }
        }
        if by_inode.is_empty() {
            return Vec::new();
        }
        let Ok(fds) = std::fs::read_dir(format!("/proc/{}/fd", process.as_raw_nonzero().get())) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for entry in fds.flatten() {
            let Ok(target) = std::fs::read_link(entry.path()) else {
                continue;
            };
            let Some(s) = target.to_str() else {
                continue;
            };
            if let Some(inode) = s.strip_prefix("socket:[").and_then(|r| r.strip_suffix(']')).and_then(|n| n.parse::<u64>().ok())
                && let Some(&found) = by_inode.get(&inode)
                && !out.contains(&found)
            {
                out.push(found);
            }
        }
        out
    }

    pub fn short_name(process: Pid) -> Option<String> {
        let pid = process.as_raw_nonzero().get();
        if let Ok(comm) = std::fs::read_to_string(format!("/proc/{pid}/comm")) {
            let trimmed = comm.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
        let exe = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
        exe.file_name()?.to_str().map(str::to_owned)
    }

    pub fn about(process: Pid) -> io::Result<About> {
        Ok(stat(&process.to_string())?.about)
    }

    pub(super) struct Stat {
        pub pid: u32,
        pub about: About,
        pub group: i32,
        pub cpu: Duration,
    }

    pub(super) fn ticks_per_second() -> u64 {
        // SAFETY: it only reads a constant of the system.
        u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).ok().filter(|n| *n > 0).unwrap_or(100)
    }

    /// `pid (name) state parent group … user system … start …`, where the name may have anything in it.
    pub(super) fn parse(stat: &[u8]) -> Option<Stat> {
        let after_name = stat.iter().rposition(|b| *b == b')')? + 1;
        let fields: Vec<_> = str::from_utf8(&stat[after_name..]).ok()?.split_ascii_whitespace().collect();
        // proc(5) counts from 1, and the state is its field 3
        let field = |n: usize| fields.get(n - 3).copied();
        let number = |n: usize| field(n)?.parse::<u64>().ok();
        let ticks = ticks_per_second();
        // (its own as a program and in the system, and both of its children)
        let used = (14..=17).try_fold(0_u64, |used, n| used.checked_add(number(n)?))?;
        let cpu = Duration::from_millis(used.checked_mul(1000)? / ticks);
        let about = About { born: number(22)?, parent: field(4)?.parse().ok()?, ended: matches!(field(3)?, "Z" | "X") };
        let pid = str::from_utf8(&stat[..stat.iter().position(|b| *b == b' ')?]).ok()?.parse().ok()?;
        Some(Stat { pid, about, group: field(5)?.parse().ok()?, cpu })
    }

    fn stat(process: &str) -> io::Result<Stat> {
        parse(&std::fs::read(format!("/proc/{process}/stat"))?).ok_or_else(|| io::ErrorKind::InvalidData.into())
    }
    /// Of every process that there is. An error: of one that can't be looked at, or is gone by now.
    fn stats() -> Vec<io::Result<Stat>> {
        let all = match std::fs::read_dir("/proc") {
            Ok(all) => all,
            Err(why) => return vec![Err(why)],
        };
        let stats = all.filter_map(|entry| match entry {
            Ok(entry) => entry.file_name().to_str().filter(|name| name.parse::<u32>().is_ok()).map(stat),
            Err(why) => Some(Err(why)),
        });
        stats.collect()
    }
    /// Every process that lives, in one look. An error: one of them can't be looked at, so nobody knows whose it is.
    pub fn all() -> io::Result<Vec<Process>> {
        // (as in `lives`)
        std::fs::read("/proc/1/stat")?;
        let is_there = |it: &io::Result<Stat>| !it.as_ref().is_err_and(is_gone) && !it.as_ref().is_ok_and(|it| it.about.ended);
        let process = |it: Stat| Process { pid: it.pid, born: it.about.born, parent: it.about.parent.unsigned_abs(), group: it.group.unsigned_abs(), cpu: Some(it.cpu) };
        stats().into_iter().filter(is_there).map(|it| it.map(process)).collect()
    }
    fn is_gone(why: &io::Error) -> bool {
        why.kind() == io::ErrorKind::NotFound || why.raw_os_error() == Some(libc::ESRCH)
    }
    pub fn lives(group: Pid) -> Vec<Life> {
        // (a system can hide the processes of other users, and then the first one of all, too)
        let hides = std::fs::read("/proc/1/stat").is_err().then_some(Life::Unknown);
        stats().into_iter().filter_map(|it| life_in(group, it)).chain(hides).collect()
    }
    /// `None`: it is in another group, or gone. Whoever is there and can't be looked at may be in this one.
    pub(super) fn life_in(group: Pid, stat: io::Result<Stat>) -> Option<Life> {
        match stat {
            Ok(it) if it.group != group.as_raw_nonzero().get() => None,
            Ok(it) => Some(if it.about.ended { Life::Ended } else { Life::Runs }),
            Err(why) if is_gone(&why) => None,
            Err(_) => Some(Life::Unknown),
        }
    }
}

#[cfg(target_os = "macos")]
use macos::*;
#[cfg(target_os = "macos")]
pub use macos::{all, threads};
#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::{c_int, c_void};

    use super::*;

    unsafe extern "C" {
        fn mach_timebase_info(tick: *mut [u32; 2]) -> c_int;
        fn proc_signal_with_audittoken(audittoken: *mut [u32; 8], sig: c_int) -> c_int;
    }

    /// One of `proc_pidinfo`'s answers about a process.
    ///
    /// # Safety
    /// `T` is the struct that `kind` fills in, and one of zeros is valid.
    unsafe fn ask<T>(process: c_int, kind: c_int, argument: u64) -> io::Result<T> {
        // SAFETY: the caller says so.
        let mut answer: T = unsafe { std::mem::zeroed() };
        let size = size_of::<T>() as c_int;
        // SAFETY: `answer` is writable, and of the size that is said.
        let n = unsafe { libc::proc_pidinfo(process, kind, argument, (&raw mut answer).cast(), size) };
        if n == size { Ok(answer) } else { Err(io::Error::last_os_error()) }
    }

    /// How many this process has.
    pub fn threads() -> io::Result<usize> {
        // SAFETY: that is this kind's struct, of numbers only.
        let task: libc::proc_taskinfo = unsafe { ask(std::process::id() as c_int, libc::PROC_PIDTASKINFO, 0) }?;
        Ok(task.pti_threadnum as usize)
    }

    pub fn program_path(process: Pid) -> Option<std::path::PathBuf> {
        use std::os::unix::ffi::OsStringExt;
        let mut path = vec![0_u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: `path` is writable for its length.
        let n = unsafe { libc::proc_pidpath(process.as_raw_nonzero().get(), path.as_mut_ptr().cast(), path.len() as u32) };
        path.truncate(usize::try_from(n).ok().filter(|n| *n > 0)?);
        Some(std::ffi::OsString::from_vec(path).into())
    }

    fn fd_vnode(process: Pid, fd: i32) -> Option<(u64, u64, u32)> {
        const PROC_PIDFDVNODEINFO: c_int = 1;
        #[repr(C)]
        struct ProcFileInfo {
            fi_openflags: u32,
            fi_status: u32,
            fi_offset: libc::off_t,
            fi_type: i32,
            fi_guardflags: u32,
        }
        #[repr(C)]
        struct VnodeFdInfo {
            pfi: ProcFileInfo,
            pvi: libc::vnode_info,
        }
        const _: () = assert!(size_of::<VnodeFdInfo>() == 176);
        // SAFETY: `VnodeFdInfo` matches Darwin's `struct vnode_fdinfo` (176 bytes, plain data) and `proc_pidfdinfo` writes at most `size` bytes.
        let mut info: VnodeFdInfo = unsafe { std::mem::zeroed() };
        let size = size_of::<VnodeFdInfo>() as c_int;
        let n = unsafe { libc::proc_pidfdinfo(process.as_raw_nonzero().get(), fd, PROC_PIDFDVNODEINFO, (&raw mut info).cast(), size) };
        if n != size {
            return None;
        }
        let stat = info.pvi.vi_stat;
        Some((u64::from(stat.vst_dev), stat.vst_ino, info.pfi.fi_openflags))
    }

    pub fn fd_file(process: Pid, fd: i32) -> Option<(u64, u64)> {
        let (dev, ino, _) = fd_vnode(process, fd)?;
        Some((dev, ino))
    }

    /// Proves that an EXCLUSIVE `flock(LOCK_EX)` is currently held on `lock_path` matching `(dev, ino)`.
    /// A shared (`LOCK_SH`) flock allows `NonBlockingLockShared` to succeed and therefore returns `false`.
    /// Because `LOCK_EX` is mutually exclusive with every other `flock` (`LOCK_SH` or `LOCK_EX`) on `(dev, ino)`,
    /// when this returns `true`, NO open file description on `(dev, ino)` can simultaneously hold a `LOCK_SH`.
    fn lock_path_has_exclusive_flock(lock_path: &std::path::Path, dev: u64, ino: u64) -> bool {
        use rustix::{
            fs::{FlockOperation, Mode, OFlags, flock, fstat, open},
            io::Errno,
        };
        let Ok(probe) = open(lock_path, OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK, Mode::empty()) else {
            return false;
        };
        let Ok(st) = fstat(&probe) else {
            return false;
        };
        if u64::from(st.st_dev.cast_unsigned()) != dev || st.st_ino != ino {
            return false;
        }
        match flock(&probe, FlockOperation::NonBlockingLockShared) {
            Err(Errno::WOULDBLOCK) => true,
            Ok(()) => {
                let _ = flock(&probe, FlockOperation::Unlock);
                false
            }
            Err(_) => false,
        }
    }

    pub fn fd_has_flock(process: Pid, fd: i32, lock_path: &std::path::Path, dev: u64, ino: u64) -> bool {
        // XNU `bsd/sys/fcntl.h`: `FHASLOCK` (0x4000) is set on any flocked open file description (shared OR exclusive).
        // Bracket the check with `lock_path_has_exclusive_flock` (`LOCK_SH | LOCK_NB -> EWOULDBLOCK`) so a shared
        // (`LOCK_SH`) flock holder on an `O_RDWR` descriptor NEVER passes as an exclusive lock holder.
        const FHASLOCK: u32 = 0x4000;
        const FWRITE: u32 = 0x2;
        if !lock_path_has_exclusive_flock(lock_path, dev, ino) {
            return false;
        }
        let Some((d, i, openflags)) = fd_vnode(process, fd) else {
            return false;
        };
        d == dev && i == ino && (openflags & FHASLOCK) != 0 && (openflags & FWRITE) != 0 && lock_path_has_exclusive_flock(lock_path, dev, ino)
    }

    fn idversion(process: Pid) -> io::Result<i32> {
        const PROC_PIDUNIQIDENTIFIERINFO: c_int = 17;
        #[repr(C)]
        struct ProcUniqId {
            p_uuid: [u8; 16],
            p_uniqueid: u64,
            p_puniqueid: u64,
            p_idversion: i32,
            p_reserve2: u32,
            p_reserve3: u64,
            p_reserve4: u64,
        }
        const _: () = assert!(size_of::<ProcUniqId>() == 56);
        // SAFETY: `ProcUniqId` matches XNU's `struct proc_uniqidentifierinfo` (56 bytes, plain data).
        let info: ProcUniqId = unsafe { ask(process.as_raw_nonzero().get(), PROC_PIDUNIQIDENTIFIERINFO, 0) }?;
        Ok(info.p_idversion)
    }

    fn signal_audittoken(process: Pid, pidversion: i32, sig: i32) -> io::Result<()> {
        // SAFETY: `getuid`/`getgid` take no pointers and always succeed.
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        let mut token: [u32; 8] = [uid, uid, gid, uid, gid, process.as_raw_nonzero().get() as u32, 0, pidversion as u32];
        // SAFETY: `token` is a valid 8x u32 `audit_token_t` (pid + pidversion checked atomically in XNU).
        let err = unsafe { proc_signal_with_audittoken(&mut token, sig) };
        if err == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(err)) }
    }

    pub fn send_signal_verified(process: Pid, born: u64, sig: i32, group: bool) -> io::Result<()> {
        let ver1 = idversion(process)?;
        if life(process, born) != Life::Runs || idversion(process).ok() != Some(ver1) {
            return Err(io::Error::from_raw_os_error(libc::ESRCH));
        }
        if !group || rustix::process::getpgid(Some(process)).ok() != Some(process) {
            return signal_audittoken(process, ver1, sig);
        }
        if let Ok(group_members) = members(process) {
            for mpid in group_members {
                if mpid == process || mpid == Pid::INIT {
                    continue;
                }
                if let Ok(mver) = idversion(mpid)
                    && rustix::process::getpgid(Some(mpid)).ok() == Some(process)
                    && life(process, born) == Life::Runs
                    && idversion(mpid).ok() == Some(mver)
                {
                    let _ = signal_audittoken(mpid, mver, sig);
                }
            }
        }
        signal_audittoken(process, ver1, sig)
    }

    pub fn send_signal_fd_flock_holder(process: Pid, born: u64, fd: i32, lock_path: &std::path::Path, dev: u64, ino: u64, sig: i32) -> io::Result<()> {
        let ver1 = idversion(process)?;
        if life(process, born) != Life::Runs || !fd_has_flock(process, fd, lock_path, dev, ino) || idversion(process).ok() != Some(ver1) {
            return Err(io::Error::from_raw_os_error(libc::ESRCH));
        }
        signal_audittoken(process, ver1, sig)
    }

    pub fn process_tcp_listen_ports(process: Pid) -> Vec<(u16, bool)> {
        const PROC_PIDLISTFDS: c_int = 1;
        const PROC_PIDFDSOCKETINFO: c_int = 3;
        const PROX_FDTYPE_SOCKET: u32 = 2;
        const SOCKINFO_TCP: c_int = 2;
        const TSI_S_LISTEN: c_int = 1;
        const INI_IPV4: u8 = 0x1;
        const INI_IPV6: u8 = 0x2;
        // Exact macOS `<sys/proc_info.h>` `struct socket_fdinfo` layout (xnu ABI):
        // sizeof = 792, psi.soi_kind = 256, insi_lport = 268, insi_vflag = 288,
        // insi_laddr = 312 (16 bytes; IPv4 s_addr at 324), tcpsi_state = 344.
        const SOCKET_FDINFO_SIZE: usize = 792;
        const OFF_SOI_KIND: usize = 256;
        const OFF_INSI_LPORT: usize = 268;
        const OFF_INSI_VFLAG: usize = 288;
        const OFF_INSI_LADDR_V6: usize = 312;
        const OFF_INSI_LADDR_V4: usize = 324;
        const OFF_TCPSI_STATE: usize = 344;

        let read_i32 = |buf: &[u8; SOCKET_FDINFO_SIZE], off: usize| -> i32 { i32::from_ne_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]) };

        let raw_pid = process.as_raw_nonzero().get();
        // SAFETY: querying buffer size with null pointer is documented libproc usage.
        let need = unsafe { libc::proc_pidinfo(raw_pid, PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
        if need <= 0 {
            return Vec::new();
        }
        let count = (need as usize) / size_of::<libc::proc_fdinfo>() + 8;
        let mut fds: Vec<libc::proc_fdinfo> = vec![unsafe { std::mem::zeroed() }; count];
        let bytes = (fds.len() * size_of::<libc::proc_fdinfo>()) as c_int;
        // SAFETY: `fds` is writable for `bytes`.
        let got = unsafe { libc::proc_pidinfo(raw_pid, PROC_PIDLISTFDS, 0, fds.as_mut_ptr().cast(), bytes) };
        if got <= 0 {
            return Vec::new();
        }
        let got_count = (got as usize) / size_of::<libc::proc_fdinfo>();
        let mut out = Vec::new();
        for entry in &fds[..got_count] {
            if entry.proc_fdtype != PROX_FDTYPE_SOCKET {
                continue;
            }
            let mut sinfo = [0_u8; SOCKET_FDINFO_SIZE];
            let size = SOCKET_FDINFO_SIZE as c_int;
            // SAFETY: `sinfo` is a 792-byte buffer matching `struct socket_fdinfo`; `proc_pidfdinfo` writes at most `size`.
            let n = unsafe { libc::proc_pidfdinfo(raw_pid, entry.proc_fd, PROC_PIDFDSOCKETINFO, sinfo.as_mut_ptr().cast(), size) };
            if n != size || read_i32(&sinfo, OFF_SOI_KIND) != SOCKINFO_TCP {
                continue;
            }
            if read_i32(&sinfo, OFF_TCPSI_STATE) != TSI_S_LISTEN {
                continue;
            }
            let port = u16::from_be(read_i32(&sinfo, OFF_INSI_LPORT) as u16);
            if port == 0 {
                continue;
            }
            let vflag = sinfo[OFF_INSI_VFLAG];
            let every_interface = if (vflag & INI_IPV6) != 0 {
                sinfo[OFF_INSI_LADDR_V6..OFF_INSI_LADDR_V6 + 16] == [0_u8; 16]
            } else if (vflag & INI_IPV4) != 0 {
                sinfo[OFF_INSI_LADDR_V4..OFF_INSI_LADDR_V4 + 4] == [0_u8; 4]
            } else {
                false
            };
            let item = (port, every_interface);
            if !out.contains(&item) {
                out.push(item);
            }
        }
        out
    }

    pub fn short_name(process: Pid) -> Option<String> {
        let path = program_path(process)?;
        path.file_name()?.to_str().map(str::to_owned)
    }

    pub fn about(process: Pid) -> io::Result<About> {
        // SAFETY: that is this kind's struct, of numbers only. The 1 asks for one that waits to be reaped, too.
        let it: libc::proc_bsdinfo = unsafe { ask(process.as_raw_nonzero().get(), libc::PROC_PIDTBSDINFO, 1) }?;
        let born = it.pbi_start_tvsec * 1_000_000 + it.pbi_start_tvusec;
        Ok(About { born, parent: it.pbi_ppid as i32, ended: it.pbi_status == libc::SZOMB })
    }

    pub fn lives(group: Pid) -> Vec<Life> {
        members(group).map_or(vec![Life::Unknown], |all| all.into_iter().map(|process| life(process, 0)).collect())
    }

    /// Every process that lives, in one look. An error: one of them can't be looked at, so nobody knows whose it is.
    pub fn all() -> io::Result<Vec<Process>> {
        // SAFETY: it writes no more than it is told.
        let pids = pids(|to, size| unsafe { libc::proc_listallpids(to, size) })?;
        if pids.is_empty() {
            return Err(io::Error::last_os_error()); // whoever asks lives
        }
        pids.into_iter().filter_map(|process| one(process.as_raw_nonzero().get()).transpose()).collect()
    }
    /// `None`: it has ended.
    fn one(process: c_int) -> io::Result<Option<Process>> {
        // SAFETY: that is this kind's struct, of numbers only.
        if let Ok(it) = unsafe { ask::<libc::proc_taskallinfo>(process, libc::PROC_PIDTASKALLINFO, 0) }
            && let Some(of_children) = of_children(process)
        {
            let born = it.pbsd.pbi_start_tvsec * 1_000_000 + it.pbsd.pbi_start_tvusec;
            return Ok(Some(Process { pid: it.pbsd.pbi_pid, born, parent: it.pbsd.pbi_ppid, group: it.pbsd.pbi_pgid, cpu: Some(time(&it.ptinfo, of_children)) }));
        }
        // (of another user's it says no more than this)
        // SAFETY: that is this kind's struct, of numbers only.
        match unsafe { ask::<libc::proc_bsdshortinfo>(process, libc::PROC_PIDT_SHORTBSDINFO, 0) } {
            Ok(it) if it.pbsi_status == libc::SZOMB => Ok(None),
            Ok(it) => Ok(Some(Process { pid: it.pbsi_pid, born: 0, parent: it.pbsi_ppid, group: it.pbsi_pgid, cpu: None })),
            Err(why) if why.raw_os_error() == Some(libc::ESRCH) => Ok(None),
            Err(why) => Err(why),
        }
    }

    /// What its children used that have ended, in the clock's ticks.
    fn of_children(process: c_int) -> Option<u64> {
        // SAFETY: it has numbers only, so one of zeros is valid.
        let mut it: libc::rusage_info_v1 = unsafe { std::mem::zeroed() };
        // SAFETY: `it` is writable, and the struct that this kind fills in.
        let done = unsafe { libc::proc_pid_rusage(process, libc::RUSAGE_INFO_V1, (&raw mut it).cast()) };
        (done == 0).then_some(it.ri_child_user_time + it.ri_child_system_time)
    }

    fn members(group: Pid) -> io::Result<Vec<Pid>> {
        // SAFETY: it writes no more than it is told.
        pids(|to, size| unsafe { libc::proc_listpgrppids(group.as_raw_nonzero().get(), to, size) })
    }
    pub(super) fn pids(list: impl Fn(*mut c_void, c_int) -> c_int) -> io::Result<Vec<Pid>> {
        let mut pids = vec![0 as c_int; 64];
        loop {
            let n = list(pids.as_mut_ptr().cast(), size_of_val(&pids[..]) as c_int);
            let n = usize::try_from(n).map_err(|_| io::Error::last_os_error())?;
            if n < pids.len() {
                return Ok(pids[..n].iter().filter_map(|p| Pid::from_raw(*p)).collect());
            }
            pids.resize(2 * n, 0);
        }
    }

    fn time(task: &libc::proc_taskinfo, of_children: u64) -> Duration {
        // It counts in the clock's own ticks, each of `tick[0] / tick[1]` nanoseconds
        let mut tick = [0_u32; 2];
        // SAFETY: `tick` is writable, and like the C struct: two u32, first the numerator.
        unsafe { mach_timebase_info(&mut tick) };
        let ticks = u128::from(task.pti_total_user) + u128::from(task.pti_total_system) + u128::from(of_children);
        Duration::from_nanos((ticks * u128::from(tick[0]) / u128::from(tick[1].max(1))) as u64)
    }
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn a_list_that_cant_be_had_isnt_an_empty_one() {
    assert!(macos::pids(|_, _| -1).is_err() && macos::pids(|_, _| 0).unwrap().is_empty());
}

#[cfg(test)]
#[test]
fn has_fd_file_and_flock_distinguish_locked_vs_unlocked_and_verified_signal_guards_identity() {
    use std::net::{Ipv4Addr, TcpListener};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::MetadataExt;
    use std::process::Command;

    let file = tempfile::NamedTempFile::new().unwrap();
    let meta = file.as_file().metadata().unwrap();
    let me = Pid::from_raw(std::process::id() as i32).unwrap();
    let locked_fd = file.as_file().as_raw_fd();
    let unlocked = std::fs::File::open(file.path()).unwrap();
    let unlocked_fd = unlocked.as_raw_fd();

    assert!(has_fd_file(me, locked_fd, meta.dev(), meta.ino()));
    assert!(has_fd_file(me, unlocked_fd, meta.dev(), meta.ino()));
    assert!(!has_fd_file(me, locked_fd, meta.dev(), meta.ino().wrapping_add(1)));
    assert!(!has_fd_file(me, locked_fd + 200, meta.dev(), meta.ino()));
    assert!(!has_fd_flock(me, locked_fd, file.path(), meta.dev(), meta.ino()));
    assert!(!has_fd_flock(me, unlocked_fd, file.path(), meta.dev(), meta.ino()));

    // Shared flock (`LOCK_SH`) on an `O_RDWR` descriptor MUST return `false` (not exclusive!).
    rustix::fs::flock(file.as_file(), rustix::fs::FlockOperation::NonBlockingLockShared).unwrap();
    assert!(!has_fd_flock(me, locked_fd, file.path(), meta.dev(), meta.ino()), "LOCK_SH on O_RDWR fd must report has_fd_flock=false");
    rustix::fs::flock(file.as_file(), rustix::fs::FlockOperation::Unlock).unwrap();

    // Exclusive flock (`LOCK_EX`) returns `true` for the locked fd and `false` for the unlocked fd on the same inode.
    rustix::fs::flock(file.as_file(), rustix::fs::FlockOperation::NonBlockingLockExclusive).unwrap();
    assert!(has_fd_flock(me, locked_fd, file.path(), meta.dev(), meta.ino()), "locked fd must report has_fd_flock=true");
    assert!(!has_fd_flock(me, unlocked_fd, file.path(), meta.dev(), meta.ino()), "unlocked fd on same inode must report has_fd_flock=false");
    assert!(process_name(me).is_some());

    // tcp_listen_ports finds our own listener on loopback.
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    assert!(tcp_listen_ports(me).contains(&(port, false)), "tcp_listen_ports must detect own loopback listener");
    drop(listener);

    // signal_verified rejects mismatched `born` (simulated PID reuse) and signals matching child cleanly.
    struct Guard(std::process::Child);
    impl Drop for Guard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut child = Guard(Command::new("/bin/sleep").arg("15").spawn().unwrap());
    let cpid = Pid::from_raw(child.0.id() as i32).unwrap();
    let cborn = born(cpid).expect("child has born timestamp");
    let wrong = signal_verified(cpid, cborn.wrapping_add(1), libc::SIGKILL, false);
    assert!(wrong.is_err(), "signal_verified must refuse mismatched born");
    assert!(child.0.try_wait().unwrap().is_none(), "child must survive mismatched-born signal");
    signal_verified(cpid, cborn, libc::SIGKILL, false).expect("signal_verified succeeds on matching born");
    let _ = child.0.wait();
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// Nobody can bring this about for one process and not for the first of all, so it is made up here.
    #[test]
    fn whoever_cant_be_looked_at_may_be_in_the_group() {
        let stat = |state: &str, group: u32| linux::parse(format!("42 (sh) {state} 1 {group} 5 0 -1 4194304 1 2 3 4 150 50 0 0 20 0 1 0 98765 1 2 3").as_bytes());
        let its = |stat| linux::life_in(Pid::from_raw(77).unwrap(), stat);
        assert_eq!([("S", 77), ("Z", 77), ("S", 78)].map(|(state, group)| its(Ok(stat(state, group).unwrap()))), [Some(Life::Runs), Some(Life::Ended), None]);
        for (error, wanted) in [(libc::ENOENT, None), (libc::ESRCH, None), (libc::EACCES, Some(Life::Unknown)), (libc::EMFILE, Some(Life::Unknown)), (libc::EIO, Some(Life::Unknown))] {
            assert_eq!(its(Err(io::Error::from_raw_os_error(error))), wanted, "{error}");
        }
        assert_eq!(its(Err(io::ErrorKind::InvalidData.into())), Some(Life::Unknown), "it says something else than ever");
    }

    #[test]
    fn a_name_can_hold_anything() {
        // (its own time in two parts, and that of its children that have ended)
        let rest = "S 1 77 5 0 -1 4194304 1 2 3 4 150 50 30 20 20 0 1 0 98765 1 2 3";
        for name in ["sh", "a b", ") Z 9 9 (", "\u{1}"] {
            let it = linux::parse(format!("42 ({name}) {rest}").as_bytes()).unwrap();
            assert_eq!((it.about.born, it.about.ended, it.about.parent, it.group), (98765, false, 1, 77), "{name:?}");
            assert_eq!(it.cpu.as_millis() as u64 * linux::ticks_per_second(), 250_000);
        }
        for bad in ["", "42", "42 (sh)", "42 (sh) S 1 77", "42 (sh) S x"] {
            assert!(linux::parse(bad.as_bytes()).is_none(), "{bad:?}");
        }
    }
}

#[test]
fn read_only_reacquisition_is_not_an_inherited_writable_lock() {
    use std::os::{fd::AsRawFd, unix::fs::MetadataExt};
    let file = tempfile::NamedTempFile::new().unwrap();
    let reopened = std::fs::File::open(file.path()).unwrap();
    let meta = reopened.metadata().unwrap();
    rustix::fs::flock(&reopened, rustix::fs::FlockOperation::NonBlockingLockExclusive).unwrap();
    let me = rustix::process::getpid();
    assert!(!has_fd_flock(me, reopened.as_raw_fd(), file.path(), meta.dev(), meta.ino()));
    drop(reopened);
    rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive).unwrap();
    let fd = file.as_raw_fd();
    assert!(has_fd_flock(me, fd, file.path(), meta.dev(), meta.ino()));
    assert!(!has_fd_flock(me, fd, file.path(), meta.dev() ^ 1, meta.ino()));
    assert!(!has_fd_flock(me, fd, file.path(), meta.dev(), meta.ino() ^ 1));
}
