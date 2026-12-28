//! Real OS hooks for managed services (`Outside`): TCP health probes, declared port checks,
//! `run.lock` ownership inspection, and verified group/lock-holder signaling.

use std::{
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream},
    path::Path,
    thread::sleep,
    time::Duration,
};

use deckhand_core::engine::io::{LockOccupancy, ObservedProc, PortBusy, ProcessId, RUN_LOCK_FD, ServiceProcess, ServiceSignal, eligible_for_signal, owns_service_port};
use deckhand_os::process::{self, Life, has_fd_flock, life, process_name, signal_verified, tcp_listen_ports};
use deckhand_protocol::error::Refusal;
use rustix::{
    fs::{FlockOperation, Mode, OFlags, flock, fstat, open},
    io::Errno,
    process::Pid,
};

/// Briefly poll after `SIGKILL` so fast exits report `GroupGone` without waiting a full retry interval.
const KILL_POLL_ROUNDS: usize = 20;
const KILL_POLL_STEP: Duration = Duration::from_millis(5);

/// Probes `127.0.0.1:port` (falling back to `[::1]:port`) within `timeout`.
pub fn tcp_probe(port: u16, timeout: Duration) -> bool {
    if port == 0 {
        return false;
    }
    let half = timeout.checked_div(2).unwrap_or(Duration::from_millis(100)).max(Duration::from_millis(50));
    let v4 = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    if TcpStream::connect_timeout(&v4, half).is_ok() {
        return true;
    }
    let v6 = SocketAddr::from((Ipv6Addr::LOCALHOST, port));
    TcpStream::connect_timeout(&v6, half).is_ok()
}

/// Checks whether a local TCP port is currently occupied by another program (reported, never reclaimed).
pub fn port_owner(port: u16) -> PortBusy {
    if port == 0 {
        return PortBusy::Free;
    }
    #[cfg(target_os = "linux")]
    if let Some(found) = linux_port_owner(port) {
        return found;
    }
    #[cfg(target_os = "macos")]
    if let Some(found) = macos_port_owner(port) {
        return found;
    }
    if tcp_probe(port, Duration::from_millis(150)) {
        return PortBusy::Held { pid: None, name: None, every_interface: false };
    }
    PortBusy::Free
}

/// Checks whether any declared `port` is currently listened on by a process belonging to this service
/// (a surviving member of `leader`'s process group or a live `RUN_LOCK_FD` exclusive flock holder).
/// An unrelated program listening on the same port returns `false`.
pub fn service_port_held(lock: &Path, leader: Option<ProcessId>, ports: &[u16]) -> bool {
    if ports.is_empty() {
        return false;
    }
    let my_pid = std::process::id();
    let lock_state = check_lock(lock);
    let lock_id = lock_state.exclusive_id();
    let Ok(all) = process::all() else {
        return false;
    };
    // If a different process has already reused `leader.pid` (different `born`), no group member of `leader` can exist.
    let leader_reused = leader.is_some_and(|l| all.iter().any(|p| p.pid == l.pid && (l.started == 0 || p.born != l.started)));
    for p in all {
        let Some(pid) = i32::try_from(p.pid).ok().and_then(Pid::from_raw) else {
            continue;
        };
        let holds_exclusive_lock_100 = lock_id.is_some_and(|(dev, ino)| has_fd_flock(pid, RUN_LOCK_FD, lock, dev, ino));
        let obs = ObservedProc { pid: p.pid, born: p.born, group: p.group, holds_exclusive_lock_100 };
        if !owns_service_port(obs, my_pid, leader, leader_reused, lock_state) {
            continue;
        }
        if tcp_listen_ports(pid).iter().any(|(listen_port, _)| ports.contains(listen_port)) {
            return true;
        }
    }
    false
}

fn check_lock(path: &Path) -> LockOccupancy {
    let fd = match open(path, OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK, Mode::empty()) {
        Ok(fd) => fd,
        Err(Errno::NOENT) => return LockOccupancy::Free,
        Err(_) => return LockOccupancy::Uncertain,
    };
    // Probe `LOCK_SH | LOCK_NB` first: fails with `EWOULDBLOCK` iff an EXCLUSIVE (`LOCK_EX`) flock is held.
    match flock(&fd, FlockOperation::NonBlockingLockShared) {
        Err(Errno::WOULDBLOCK) => match fstat(&fd) {
            Ok(st) => {
                #[cfg(target_os = "macos")]
                let dev = u64::from(st.st_dev.cast_unsigned());
                #[cfg(not(target_os = "macos"))]
                let dev = st.st_dev;
                LockOccupancy::Exclusive { dev, ino: st.st_ino }
            }
            Err(_) => LockOccupancy::Uncertain,
        },
        Ok(()) => {
            // No exclusive flock is held. Release our shared probe and test `LOCK_EX | LOCK_NB`
            // to distinguish `Free` from a `Shared` (`LOCK_SH`) blocker.
            let _ = flock(&fd, FlockOperation::Unlock);
            match flock(&fd, FlockOperation::NonBlockingLockExclusive) {
                Ok(()) => {
                    let _ = flock(&fd, FlockOperation::Unlock);
                    LockOccupancy::Free
                }
                Err(Errno::WOULDBLOCK) => LockOccupancy::Shared,
                Err(_) => LockOccupancy::Uncertain,
            }
        }
        Err(_) => LockOccupancy::Uncertain,
    }
}

fn leader_life(leader: Option<ProcessId>) -> (Option<Pid>, Life) {
    let Some(ProcessId { pid, started }) = leader else {
        return (None, Life::Ended);
    };
    if pid <= 1 || started == 0 {
        return (None, Life::Ended);
    }
    let Some(raw) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
        return (None, Life::Ended);
    };
    (Some(raw), life(raw, started))
}

/// Inspects a service's `run.lock` and recorded leader without sending any signal.
pub fn inspect(lock: &Path, leader: Option<ProcessId>) -> Result<ServiceProcess, Refusal> {
    let (leader_pid, l_life) = leader_life(leader);
    let leader_alive = l_life == Life::Runs;
    let lock_state = check_lock(lock);
    let lock_held = lock_state.is_held();
    let uncertain = l_life == Life::Unknown || lock_state.is_uncertain();
    let held_by = describe_holder(lock, leader_pid, leader_alive, lock_state, uncertain);
    Ok(ServiceProcess { leader_alive, lock_held, uncertain, signaled: 0, held_by })
}

/// Rechecks ownership immediately before each identity-bound signal using the single shared
/// `eligible_for_signal` predicate:
/// - While `leader` still lives with its exact recorded start time, signals its verified group via `signal_verified`.
/// - The reusable `run.lock` is retained as an occupancy fence ONLY (`inspect` / `may_run`) and NEVER
///   authorizes signaling without a generation-bound witness (W2-B).
/// - Never signals an unrelated exclusive reacquirer, shared (`LOCK_SH`) holder, low-fd reader,
///   unlocked fd-100 opener, stranger reusing a pgid, PID 1, or this process.
pub fn signal(lock: &Path, leader: Option<ProcessId>, sig: ServiceSignal) -> Result<ServiceProcess, Refusal> {
    let raw_sig = match sig {
        ServiceSignal::Term => libc::SIGTERM,
        ServiceSignal::Kill => libc::SIGKILL,
    };
    let my_pid = std::process::id();
    let (leader_pid, l_life) = leader_life(leader);
    let leader_alive = l_life == Life::Runs;
    let lock_state = check_lock(lock);
    let mut signaled = 0_usize;

    if leader_alive
        && let (Some(lpid), Some(leader_id)) = (leader_pid, leader)
        && eligible_for_signal(ObservedProc { pid: leader_id.pid, born: leader_id.started, group: leader_id.pid, holds_exclusive_lock_100: false }, my_pid, leader, true, lock_state)
        && signal_verified(lpid, leader_id.started, raw_sig, true).is_ok()
    {
        signaled += 1;
    }

    if sig == ServiceSignal::Kill && signaled > 0 {
        for _ in 0..KILL_POLL_ROUNDS {
            let now = inspect(lock, leader)?;
            if !now.may_run() {
                return Ok(ServiceProcess { signaled, ..now });
            }
            sleep(KILL_POLL_STEP);
        }
    }
    let mut after = inspect(lock, leader)?;
    after.signaled = signaled;
    Ok(after)
}

fn describe_holder(lock: &Path, leader_pid: Option<Pid>, leader_alive: bool, lock_state: LockOccupancy, uncertain: bool) -> Option<String> {
    if leader_alive && let Some(pid) = leader_pid {
        let name = process_name(pid).unwrap_or_else(|| "an unknown program".into());
        return Some(format!("it can't be stopped: held by {name} (pid {})", pid.as_raw_nonzero().get()));
    }
    if let LockOccupancy::Exclusive { dev, ino } = lock_state {
        let my_pid = std::process::id();
        if let Ok(all) = process::all() {
            for p in &all {
                if p.pid <= 1 || p.pid == my_pid {
                    continue;
                }
                if let Some(pid) = i32::try_from(p.pid).ok().and_then(Pid::from_raw)
                    && has_fd_flock(pid, RUN_LOCK_FD, lock, dev, ino)
                {
                    let name = process_name(pid).unwrap_or_else(|| "an unknown program".into());
                    return Some(format!("its run lock can't be freed: held by {name} (pid {})", p.pid));
                }
            }
        }
        return Some("its run lock can't be freed: held by a process Deckhand can't see (another user's or external holder)".into());
    }
    if matches!(lock_state, LockOccupancy::Shared) {
        return Some("its run lock is held with a shared lock by another program".into());
    }
    if uncertain {
        return Some("process state could not be verified".into());
    }
    None
}

#[cfg(target_os = "linux")]
fn linux_port_owner(port: u16) -> Option<PortBusy> {
    let mut found_inode: Option<(u64, bool)> = None;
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
            if u16::from_str_radix(port_hex, 16).ok() != Some(port) {
                continue;
            }
            let every_interface = if is_v6 { addr_hex == "00000000000000000000000000000000" } else { addr_hex == "00000000" };
            let inode = cols[9].parse::<u64>().ok().unwrap_or(0);
            found_inode = Some((inode, every_interface));
            break;
        }
        if found_inode.is_some() {
            break;
        }
    }
    let (inode, every_interface) = found_inode?;
    let target = format!("socket:[{inode}]");
    if inode != 0
        && let Ok(entries) = std::fs::read_dir("/proc")
    {
        for entry in entries.flatten() {
            let Some(pid) = entry.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
                continue;
            };
            let Ok(fds) = std::fs::read_dir(format!("/proc/{pid}/fd")) else {
                continue;
            };
            for fd in fds.flatten() {
                if std::fs::read_link(fd.path()).ok().and_then(|p| p.to_str().map(str::to_owned)).as_deref() == Some(target.as_str()) {
                    let name = i32::try_from(pid).ok().and_then(Pid::from_raw).and_then(process_name);
                    return Some(PortBusy::Held { pid: Some(pid), name, every_interface });
                }
            }
        }
    }
    Some(PortBusy::Held { pid: None, name: None, every_interface })
}

#[cfg(target_os = "macos")]
fn macos_port_owner(port: u16) -> Option<PortBusy> {
    let all = process::all().ok()?;
    for p in all {
        let Some(pid) = i32::try_from(p.pid).ok().and_then(Pid::from_raw) else {
            continue;
        };
        if let Some(&(_, every_interface)) = tcp_listen_ports(pid).iter().find(|(lp, _)| *lp == port) {
            return Some(PortBusy::Held { pid: Some(p.pid), name: process_name(pid), every_interface });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::{
        net::TcpListener,
        os::fd::AsRawFd,
        process::{Child, Command},
    };

    use super::*;

    /// Guarantees every spawned child is killed and reaped even on panic.
    struct Guard(Child);
    impl Drop for Guard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test]
    fn tcp_probe_and_port_owner_detect_listener_and_free_port() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(tcp_probe(port, Duration::from_secs(1)));
        assert!(matches!(port_owner(port), PortBusy::Held { .. }));
        drop(listener);
        assert!(!tcp_probe(port, Duration::from_millis(200)));
        assert_eq!(port_owner(port), PortBusy::Free);
    }

    #[test]
    fn ownership_signals_fd100_holder_and_spares_low_fd_reader_and_stranger() {
        let dir = tempfile::tempdir().unwrap();
        let lock_path = dir.path().join("run.lock");
        let lock_str = lock_path.to_str().unwrap().to_owned();

        // Spawn a stranger that does not hold run.lock (self-terminates in 15s max).
        let mut stranger = Guard(Command::new("/bin/sleep").arg("15").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap());
        let stranger_pid = stranger.0.id();

        // Spawn a low-fd reader holding run.lock open on fd 3 (NOT fd 100) without flock: must NEVER be signalled.
        // Print `ready\n` AFTER opening fd 3 so synchronization is deterministic (no wall-clock sleep!).
        // `exec` replaces `sh` directly with `sleep` so killing the child leaves zero grandchild processes.
        let reader_cmd = format!("exec 3<'{lock_str}'; printf 'ready\\n'; exec /bin/sleep 15");
        let _touch = std::fs::File::create(&lock_path).unwrap();
        let mut reader =
            Guard(Command::new("/bin/sh").args(["-c", &reader_cmd]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap());
        let reader_pid = reader.0.id();
        {
            use std::io::{BufRead, BufReader};
            let mut line = String::new();
            BufReader::new(reader.0.stdout.take().unwrap()).read_line(&mut line).unwrap();
            assert_eq!(line.trim(), "ready");
        }

        // Spawn a process that holds flock on run.lock at fd 100 (inherited lock holder) in its own session!
        // Uses python3 to open, flock, dup2 to fd 100, and sleep up to 15s (self-terminating).
        let helper = format!(
            "import os, fcntl, time, sys\n\
             fd = os.open({lock_str:?}, os.O_RDWR | os.O_CREAT, 0o600)\n\
             fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)\n\
             os.dup2(fd, {RUN_LOCK_FD})\n\
             if fd != {RUN_LOCK_FD}: os.close(fd)\n\
             os.setsid()\n\
             sys.stdout.write('ready\\n'); sys.stdout.flush()\n\
             time.sleep(15)\n"
        );
        let mut daemon =
            Guard(Command::new("python3").args(["-c", &helper]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap());
        let daemon_pid = daemon.0.id();
        {
            use std::io::{BufRead, BufReader};
            let mut line = String::new();
            let mut rdr = BufReader::new(daemon.0.stdout.take().unwrap());
            rdr.read_line(&mut line).unwrap();
            assert_eq!(line.trim(), "ready");
        }

        // Inspect with no leader (leader exited): lock must be reported held!
        let before = inspect(&lock_path, None).unwrap();
        assert!(!before.leader_alive);
        assert!(before.lock_held);
        assert!(before.may_run());

        // Signal Kill with no leader: must kill the fd-100 daemon and spare both the low-fd reader and the stranger!
        let after = signal(&lock_path, None, ServiceSignal::Kill).unwrap();
        assert!(after.signaled >= 1, "fd-100 holder must be signalled: {after:?}");
        let _ = daemon.0.wait();
        let check_free = inspect(&lock_path, None).unwrap();
        assert!(!check_free.may_run(), "lock must be free after fd-100 holder is killed: {check_free:?}");

        // Stranger and low-fd reader must BOTH still be alive!
        assert!(stranger.0.try_wait().unwrap().is_none(), "stranger pid {stranger_pid} must never be signalled");
        assert!(reader.0.try_wait().unwrap().is_none(), "low-fd reader pid {reader_pid} must never be signalled");
        let _ = daemon_pid;

        // External low-fd flock holder (NOT at fd 100): inspect reports lock_held, signal spares it!
        let ext_file = open(&lock_path, OFlags::RDWR | OFlags::CREATE | OFlags::CLOEXEC, Mode::RUSR | Mode::WUSR).unwrap();
        flock(&ext_file, FlockOperation::NonBlockingLockExclusive).unwrap();
        assert_ne!(ext_file.as_raw_fd(), RUN_LOCK_FD);
        let ext_inspect = inspect(&lock_path, None).unwrap();
        assert!(ext_inspect.lock_held && ext_inspect.may_run());
        let ext_sig = signal(&lock_path, None, ServiceSignal::Kill).unwrap();
        assert_eq!(ext_sig.signaled, 0, "low-fd flock holder must never be signalled");
        assert!(ext_sig.lock_held);
    }

    #[test]
    fn p0_3_signal_spares_unlocked_fd100_opener_on_same_lock_inode() {
        use std::io::{BufRead, BufReader};

        let dir = tempfile::tempdir().unwrap();
        let lock_path = dir.path().join("run.lock");
        let lock_str = lock_path.to_str().unwrap().to_owned();

        // Real daemon holding flock(LOCK_EX) on run.lock at fd 100.
        let daemon_script = format!(
            "import os, fcntl, time, sys\n\
             fd = os.open({lock_str:?}, os.O_RDWR | os.O_CREAT, 0o600)\n\
             fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)\n\
             os.dup2(fd, {RUN_LOCK_FD})\n\
             if fd != {RUN_LOCK_FD}: os.close(fd)\n\
             os.setsid()\n\
             sys.stdout.write('ready\\n'); sys.stdout.flush()\n\
             time.sleep(15)\n"
        );
        let mut daemon =
            Guard(Command::new("python3").args(["-c", &daemon_script]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap());
        {
            let mut line = String::new();
            BufReader::new(daemon.0.stdout.take().unwrap()).read_line(&mut line).unwrap();
            assert_eq!(line.trim(), "ready");
        }

        // Unrelated process that opens the EXACT SAME lock inode at fd 100 WITHOUT holding the flock!
        let impostor_script = format!(
            "import os, time, sys\n\
             fd = os.open({lock_str:?}, os.O_RDONLY)\n\
             os.dup2(fd, {RUN_LOCK_FD})\n\
             if fd != {RUN_LOCK_FD}: os.close(fd)\n\
             sys.stdout.write('ready\\n'); sys.stdout.flush()\n\
             time.sleep(15)\n"
        );
        let mut impostor =
            Guard(Command::new("python3").args(["-c", &impostor_script]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap());
        {
            let mut line = String::new();
            BufReader::new(impostor.0.stdout.take().unwrap()).read_line(&mut line).unwrap();
            assert_eq!(line.trim(), "ready");
        }

        // Signal Kill: MUST kill ONLY the real flock holder and SPARE the unlocked fd-100 opener!
        let after = signal(&lock_path, None, ServiceSignal::Kill).unwrap();
        assert_eq!(after.signaled, 1, "only the real flock holder may be signalled: {after:?}");
        let _ = daemon.0.wait();
        assert!(impostor.0.try_wait().unwrap().is_none(), "unlocked fd-100 opener must NEVER be signalled");
    }

    #[test]
    fn service_port_held_distinguishes_owned_daemon_from_unrelated_listener() {
        use std::io::{BufRead, BufReader};

        let dir = tempfile::tempdir().unwrap();
        let lock_path = dir.path().join("run.lock");
        let lock_str = lock_path.to_str().unwrap().to_owned();

        // 1. An unrelated process (our own test process!) listens on a TCP port -> service_port_held MUST be false!
        let unrelated = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let unrelated_port = unrelated.local_addr().unwrap().port();
        assert!(!service_port_held(&lock_path, None, &[unrelated_port]), "unrelated TCP listener must not count as owned daemon");

        // 2. A daemon child holding flock at fd 100 listens on a TCP port -> service_port_held MUST be true!
        let script = format!(
            "import os, fcntl, socket, sys, time\n\
             fd = os.open({lock_str:?}, os.O_RDWR | os.O_CREAT, 0o600)\n\
             fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)\n\
             os.dup2(fd, {RUN_LOCK_FD})\n\
             if fd != {RUN_LOCK_FD}: os.close(fd)\n\
             os.setsid()\n\
             s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)\n\
             s.bind(('127.0.0.1', 0))\n\
             s.listen(1)\n\
             sys.stdout.write(f'{{s.getsockname()[1]}}\\n'); sys.stdout.flush()\n\
             time.sleep(15)\n"
        );
        let mut daemon =
            Guard(Command::new("python3").args(["-c", &script]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap());
        let daemon_port: u16 = {
            let mut line = String::new();
            BufReader::new(daemon.0.stdout.take().unwrap()).read_line(&mut line).unwrap();
            line.trim().parse().unwrap()
        };
        assert!(service_port_held(&lock_path, None, &[daemon_port]), "fd-100 flock holder listening on port must report owned");
        assert!(!service_port_held(&lock_path, None, &[unrelated_port]), "unrelated listener must remain false even while daemon runs");
        drop(unrelated);
    }

    #[test]
    fn r2_3_signal_spares_shared_lock_fd100_holder_on_rw_descriptor() {
        use std::io::{BufRead, BufReader};

        let dir = tempfile::tempdir().unwrap();
        let lock_path = dir.path().join("run.lock");
        let lock_str = lock_path.to_str().unwrap().to_owned();

        // Process opens `run.lock` with `O_RDWR`, dups to fd 100, and acquires a SHARED (`LOCK_SH`) flock.
        // `LOCK_SH` blocks `LOCK_EX` (so `inspect` reports `lock_held = true` / `may_run() = true`),
        // but it is NOT an exclusive service lock and MUST NEVER be signalled!
        let shared_script = format!(
            "import os, fcntl, time, sys\n\
             fd = os.open({lock_str:?}, os.O_RDWR | os.O_CREAT, 0o600)\n\
             fcntl.flock(fd, fcntl.LOCK_SH | fcntl.LOCK_NB)\n\
             os.dup2(fd, {RUN_LOCK_FD})\n\
             if fd != {RUN_LOCK_FD}: os.close(fd)\n\
             sys.stdout.write('ready\\n'); sys.stdout.flush()\n\
             time.sleep(15)\n"
        );
        let mut shared_holder =
            Guard(Command::new("python3").args(["-c", &shared_script]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap());
        {
            let mut line = String::new();
            BufReader::new(shared_holder.0.stdout.take().unwrap()).read_line(&mut line).unwrap();
            assert_eq!(line.trim(), "ready");
        }

        let before = inspect(&lock_path, None).unwrap();
        assert!(before.lock_held && before.may_run(), "shared lock still occupies run.lock as a blocker: {before:?}");

        let after = signal(&lock_path, None, ServiceSignal::Kill).unwrap();
        assert_eq!(after.signaled, 0, "shared-lock fd-100 holder MUST NEVER be signalled: {after:?}");
        assert!(shared_holder.0.try_wait().unwrap().is_none(), "shared-lock fd-100 holder must survive signal");
    }

    #[test]
    fn s2_3_signal_spares_unrelated_exclusive_fd100_reacquirer() {
        use std::io::{BufRead, BufReader};

        let dir = tempfile::tempdir().unwrap();
        let lock_path = dir.path().join("run.lock");
        let lock_str = lock_path.to_str().unwrap().to_owned();

        // An unrelated process acquires `LOCK_EX` on the reusable `run.lock` at fd 100 after the leader exits.
        // Without a generation-bound witness (W2-B), `run.lock` proves occupancy ONLY (fence), NEVER signal authority!
        let reacquirer_script = format!(
            "import os, fcntl, time, sys\n\
             fd = os.open({lock_str:?}, os.O_RDWR | os.O_CREAT, 0o600)\n\
             fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)\n\
             os.dup2(fd, {RUN_LOCK_FD})\n\
             if fd != {RUN_LOCK_FD}: os.close(fd)\n\
             os.setsid()\n\
             sys.stdout.write('ready\\n'); sys.stdout.flush()\n\
             time.sleep(15)\n"
        );
        let mut reacquirer = Guard(
            Command::new("python3").args(["-c", &reacquirer_script]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap(),
        );
        {
            let mut line = String::new();
            BufReader::new(reacquirer.0.stdout.take().unwrap()).read_line(&mut line).unwrap();
            assert_eq!(line.trim(), "ready");
        }

        // Lock inspection STILL acts as an occupancy fence (`lock_held == true`, `may_run() == true`)!
        let before = inspect(&lock_path, None).unwrap();
        assert!(!before.leader_alive);
        assert!(before.lock_held && before.may_run(), "reusable run.lock must remain an occupancy fence: {before:?}");

        // Signal with `leader = None` MUST NOT kill the unrelated exclusive reacquirer!
        let after = signal(&lock_path, None, ServiceSignal::Kill).unwrap();
        assert_eq!(after.signaled, 0, "reusable fd-100 lock alone MUST NEVER authorize signaling: {after:?}");
        assert!(after.lock_held && after.may_run(), "lock remains fenced");
        assert!(reacquirer.0.try_wait().unwrap().is_none(), "unrelated exclusive fd-100 reacquirer MUST survive signal");
    }
}
