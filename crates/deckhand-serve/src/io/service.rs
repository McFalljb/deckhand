//! Real OS hooks for managed services (`Outside`): TCP health probes, declared port checks,
//! `run.lock` ownership inspection, and verified group/lock-holder signaling.

use std::{
    ffi::CString,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream},
    os::unix::fs::MetadataExt,
    path::Path,
    thread::sleep,
    time::Duration,
};

use deckhand_core::engine::io::{LockOccupancy, ObservedProc, PortBusy, ProcessId, RUN_LOCK_FD, ServiceControl, ServiceProcess, ServiceReceipt, ServiceSignal, eligible_for_signal, owns_service_port};
use deckhand_core::{
    engine::io::files::{Files, Item, Kind, Last, Listed, Reach},
    model::place::Place,
};
use deckhand_holder_wire::launch::Attempt;
use deckhand_os::process::{self, Life, has_fd_flock, life, process_name, signal_verified, tcp_listen_ports};
use deckhand_os::receipt::{self, Decision, Prepared, WITNESS, WITNESS_FD};
use deckhand_protocol::error::{ErrorCode, Refusal};
use rustix::{
    fs::{AtFlags, FlockOperation, Mode, OFlags, flock, fstat, open, unlinkat},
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
/// (a surviving member of `leader`'s process group or a proven inheritor of both locks).
/// An unrelated program listening on the same port returns `false`.
pub fn service_port_held(lock: &Path, leader: Option<ProcessId>, receipt: &ServiceReceipt, ports: &[u16]) -> bool {
    if ports.is_empty() {
        return false;
    }
    let my_pid = std::process::id();
    let Some((dir, attempt)) = gate_at(lock, receipt) else { return false };
    let Ok(Some(Decision::Prepared(ready))) = attempt.read(receipt.child.get()) else { return false };
    let Ok(all) = process::all() else {
        return false;
    };
    // If a different process has already reused `leader.pid` (different `born`), no group member of `leader` can exist.
    let leader_reused = leader.is_some_and(|l| all.iter().any(|p| p.pid == l.pid && (l.started == 0 || p.born != l.started)));
    for p in all {
        let Some(pid) = i32::try_from(p.pid).ok().and_then(Pid::from_raw) else {
            continue;
        };
        let holds_exclusive_lock_100 = ready.inherited_by(pid, p.born, lock, dir);
        let obs = ObservedProc { pid: p.pid, born: p.born, group: p.group, holds_exclusive_lock_100 };
        if !owns_service_port(obs, my_pid, leader, leader_reused, holds_exclusive_lock_100) {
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
    Ok(ServiceProcess { leader_alive, lock_held, uncertain, inherited: false, signaled: 0, held_by })
}

pub fn create_attempt(directory: &Path, attempt: u64) -> Result<Attempt, Refusal> {
    let created = receipt::Attempt::create(directory, attempt).map_err(receipt_error)?;
    Ok(Attempt { directory: created.directory.into_string().expect("Place is text"), device: created.device, inode: created.inode, attempt })
}

fn receipt_error(error: Errno) -> Refusal {
    Refusal::new(ErrorCode::NoAccess, format!("Service launch record unavailable: {error}."))
}

fn unknown() -> ServiceProcess {
    ServiceProcess { uncertain: true, held_by: Some("The service launch record could not be verified.".into()), ..ServiceProcess::default() }
}

fn gate_at<'a>(lock: &Path, gate: &'a ServiceReceipt) -> Option<(&'a Path, receipt::Attempt)> {
    let (dir, attempt) = open_attempt(&gate.attempt)?;
    (dir.parent() == lock.parent()).then_some((dir, attempt))
}

fn open_attempt(value: &Attempt) -> Option<(&Path, receipt::Attempt)> {
    let Attempt { directory, device, inode, attempt } = value;
    let dir = Path::new(directory);
    if !dir.file_name().is_some_and(|s| s.as_encoded_bytes().starts_with(b".start-")) {
        return None;
    }
    let directory = CString::new(directory.as_str()).ok()?;
    let attempt = receipt::Attempt { directory, device: *device, inode: *inode, attempt: *attempt };
    Some((dir, attempt))
}

pub fn control(files: &mut dyn Files, lock: &Path, leader: Option<ProcessId>, gate: &ServiceReceipt, action: ServiceControl) -> Result<ServiceProcess, Refusal> {
    let Some((dir, attempt)) = gate_at(lock, gate) else { return Ok(unknown()) };
    let key = gate.child.get();
    // Only a committed absence proof allows resuming a partially unlinked directory.
    if action == ServiceControl::Retire && matches!(std::fs::symlink_metadata(dir.join("cancel")), Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
        return retire(files, lock, dir, &attempt);
    }
    let decision = if action == ServiceControl::Recover { attempt.cancel(key).map(Some) } else { attempt.read(key) };
    let state = match decision {
        Ok(Some(Decision::Prepared(ready))) => {
            let owner = ProcessId { pid: ready.pid.as_raw_nonzero().get().unsigned_abs(), started: ready.born };
            if leader.is_some_and(|p| p != owner) || !std::fs::symlink_metadata(lock).is_ok_and(|s| s.is_file() && (s.dev(), s.ino()) == ready.run) {
                return Ok(unknown());
            }
            let signal = match action {
                ServiceControl::Signal(sig) => Some(sig),
                ServiceControl::Recover => Some(ServiceSignal::Kill),
                ServiceControl::Inspect | ServiceControl::Retire => None,
            };
            control_prepared(lock, dir, owner, ready, signal)?
        }
        Ok(Some(Decision::Cancelled)) if leader.is_none() => inspect_both(lock, dir, None)?,
        // None is still undecided. Missing, changed or inaccessible evidence proves nothing.
        _ => return Ok(unknown()),
    };
    if action == ServiceControl::Retire && !state.may_run() {
        return retire(files, lock, dir, &attempt);
    }
    Ok(state)
}

fn inspect_both(lock: &Path, dir: &Path, leader: Option<ProcessId>) -> Result<ServiceProcess, Refusal> {
    let mut state = inspect(lock, leader)?;
    let witness = check_lock(&dir.join(WITNESS));
    state.uncertain |= witness.is_uncertain();
    state.lock_held |= witness.is_held();
    Ok(state)
}

fn control_prepared(lock: &Path, dir: &Path, owner: ProcessId, ready: Prepared, signal: Option<ServiceSignal>) -> Result<ServiceProcess, Refusal> {
    let leader = Some(owner);
    let mut state = inspect_both(lock, dir, leader)?;
    if state.uncertain {
        return Ok(state);
    }
    let raw = signal.map(|sig| match sig {
        ServiceSignal::Term => libc::SIGTERM,
        ServiceSignal::Kill => libc::SIGKILL,
    });
    let my_pid = std::process::id();
    let mut sent = 0;
    let lead = ObservedProc { pid: owner.pid, born: owner.started, group: owner.pid, holds_exclusive_lock_100: false };
    if let Some(sig) = raw
        && eligible_for_signal(lead, my_pid, leader, state.leader_alive, check_lock(lock))
        && signal_verified(ready.pid, owner.started, sig, true).is_ok()
    {
        sent += 1;
    }
    let inheritors = || {
        process::all().into_iter().flatten().filter_map(|p| {
            if p.pid <= 1 || p.pid == my_pid || p.pid == owner.pid {
                return None;
            }
            let pid = i32::try_from(p.pid).ok().and_then(Pid::from_raw)?;
            ready.inherited_by(pid, p.born, lock, dir).then_some((pid, p.born))
        })
    };
    if state.lock_held {
        let witness = dir.join(WITNESS);
        for (pid, born) in inheritors() {
            state.inherited = true;
            // At delivery recheck the unique generation witness under pidfd/audit-token protection.
            if let Some(sig) = raw
                && process::signal_fd_flock_holder(pid, born, WITNESS_FD, &witness, ready.witness.0, ready.witness.1, sig).is_ok()
            {
                sent += 1;
            }
        }
    }
    if sent == 0 {
        return Ok(state);
    }
    let rounds = if signal == Some(ServiceSignal::Kill) { KILL_POLL_ROUNDS } else { 1 };
    for round in 0..rounds {
        if round != 0 {
            sleep(KILL_POLL_STEP);
        }
        let mut after = inspect_both(lock, dir, leader)?;
        after.signaled = sent;
        if !after.may_run() || round + 1 == rounds {
            after.inherited = remaining_inheritor(&after, || inheritors().next().is_some());
            return Ok(after);
        }
    }
    unreachable!()
}

// A TERM handler can fork after the first scan. Conversely a new occupant
// can acquire the reusable lock after the last genuine inheritor is gone.
fn remaining_inheritor(after: &ServiceProcess, rescan: impl FnOnce() -> bool) -> bool {
    after.lock_held && !after.leader_alive && !after.uncertain && rescan()
}

/// Only for a preflight never submitted to a holder. The whole directory must
/// still be exactly the original gate, with no decision, witness or staged child.
pub fn discard_attempt(files: &mut dyn Files, value: &Attempt) -> Result<(), Refusal> {
    let Some((_, attempt)) = open_attempt(value) else { return Ok(()) };
    let Ok(path) = Place::new(&value.directory) else { return Ok(()) };
    let found = files.at(&path, Last::Itself)?;
    let listed = files.list(&found.real, &Reach { entries: 2, depth: 1, enters: &|_| false })?;
    if (listed.item.is.id.dev, listed.item.is.id.ino) == (value.device, value.inode)
        && let [cancel] = listed.entries.as_slice()
        && cancel.way.text() == Some("cancel")
        && cancel.is.kind == Kind::File
        && cancel.is.names == 1
        && attempt.read(0) == Ok(None)
    {
        files.remove(&listed).map_err(|_| Refusal::new(ErrorCode::NoAccess, "Could not discard an unused service gate."))?;
    }
    Ok(())
}

fn retire(files: &mut dyn Files, lock: &Path, dir: &Path, attempt: &receipt::Attempt) -> Result<ServiceProcess, Refusal> {
    let folder = match open(dir, OFlags::DIRECTORY | OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty()) {
        Ok(file) => std::fs::File::from(file),
        Err(Errno::NOENT) => return Ok(ServiceProcess::default()),
        Err(_) => return Ok(unknown()),
    };
    if !folder.metadata().is_ok_and(|s| s.is_dir() && (s.dev(), s.ino()) == (attempt.device, attempt.inode)) {
        return Ok(unknown());
    }
    let state = inspect_both(lock, dir, None)?;
    if state.may_run() {
        return Ok(state);
    }
    // A late child needs cancel to reopen the gate, and prepared to publish. Remove both
    // before removing the decision, even on a retry after a crash between two unlinks.
    for name in ["cancel", "prepared", "decision", WITNESS] {
        match unlinkat(&folder, name, AtFlags::empty()) {
            Ok(()) | Err(Errno::NOENT) => (),
            Err(error) => return Err(receipt_error(error)),
        }
    }
    let path = Place::new(dir.to_str().expect("wire path is text")).expect("validated service directory");
    let found = files.at(&path, Last::Itself)?;
    if let Some(is) = found.is {
        if is.kind != Kind::Folder || (is.id.dev, is.id.ino) != (attempt.device, attempt.inode) {
            return Ok(unknown());
        }
        files.remove(&Listed::only(Item { at: found.real, is })).map_err(|_| Refusal::new(ErrorCode::NoAccess, "Could not retire the service launch directory."))?;
    }
    Ok(state)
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

    fn test_files(lock: &Path) -> impl Files + use<> {
        use deckhand_files::{
            acts::{Acts, Gate},
            credentials::Places,
            system::{System, Trash},
        };
        #[derive(Clone)]
        struct Go;
        impl Gate for Go {
            fn through(&self, act: &mut dyn FnMut()) -> bool {
                act();
                true
            }
            fn goes_on(&self) -> bool {
                true
            }
            fn is_stopped(&self) -> bool {
                false
            }
        }
        let root = lock.parent().unwrap().to_owned();
        let places = Places { data: root.clone(), home: Some(root.clone()), ..Places::default() };
        Acts { drive: System::new(&places, Trash::Folder(root)), gate: Go }
    }

    fn control(lock: &Path, leader: Option<ProcessId>, receipt: &ServiceReceipt, action: ServiceControl) -> Result<ServiceProcess, Refusal> {
        super::control(&mut test_files(lock), lock, leader, receipt, action)
    }

    #[test]
    fn after_signal_uses_a_fresh_witness_only_while_a_lock_remains() {
        for inherited in [true, false] {
            let state = ServiceProcess { lock_held: true, inherited: !inherited, ..ServiceProcess::default() };
            assert_eq!(remaining_inheritor(&state, || inherited), inherited);
        }
        assert!(!remaining_inheritor(&ServiceProcess::default(), || panic!("no scan after both locks went away")));
    }

    #[test]
    fn unused_attempt_cleanup_requires_the_original_pristine_gate() {
        let dir = tempfile::tempdir().unwrap();
        let mut files = test_files(&dir.path().join("run.lock"));
        for cut in 0..4 {
            let path = dir.path().join(format!(".start-{cut}"));
            let mut a = create_attempt(&path, 1).unwrap();
            match cut {
                1 => a.inode += 1,
                2 => std::fs::hard_link(path.join("cancel"), path.join("decision")).unwrap(),
                3 => std::fs::write(path.join("prepared"), []).unwrap(),
                _ => (),
            }
            let _ = discard_attempt(&mut files, &a);
            assert_eq!(path.exists(), cut != 0);
            assert_eq!(path.join("cancel").exists(), cut != 0);
        }
    }

    fn command(dir: &tempfile::TempDir, program: &str) -> Command {
        let mut cmd = Command::new(program);
        cmd.env_clear().env("HOME", dir.path()).env("PATH", "/usr/bin:/bin").current_dir(dir.path());
        cmd
    }

    fn gate(dir: &tempfile::TempDir) -> ServiceReceipt {
        ServiceReceipt { attempt: create_attempt(&dir.path().join(".start-test"), 1).unwrap(), child: deckhand_holder_wire::ChildKey::new(7).unwrap(), holder: deckhand_holder_wire::Instance([1; 16]) }
    }

    fn prepared(dir: &tempfile::TempDir) -> (ServiceReceipt, std::fs::File, std::fs::File) {
        use std::os::fd::AsFd;
        let receipt = gate(dir);
        let run = std::fs::File::options().read(true).write(true).create(true).truncate(false).open(dir.path().join("run.lock")).unwrap();
        let a = &receipt.attempt;
        let attempt = receipt::Attempt { directory: CString::new(a.directory.as_str()).unwrap(), device: a.device, inode: a.inode, attempt: a.attempt };
        // The recorded leader's number is reused: this test process has a different birth.
        let witness = attempt.prepare(receipt.child.get(), u64::MAX, run.as_fd()).unwrap();
        let lock = dir.path().join("run.lock");
        // Publication precedes Step::Lock. Neither the currently free run lock nor a
        // dead leader alone permits retirement while the generation witness is held.
        assert_eq!(check_lock(&lock), LockOccupancy::Free);
        assert!(control(&lock, None, &receipt, ServiceControl::Inspect).unwrap().may_run());
        assert!(control(&lock, None, &receipt, ServiceControl::Retire).unwrap().may_run());
        flock(&run, FlockOperation::NonBlockingLockExclusive).unwrap();
        (receipt, run, witness.into())
    }

    fn inheritor(dir: &tempfile::TempDir) -> (ServiceReceipt, Guard) {
        use std::io::{BufRead, BufReader};
        let (receipt, run, witness) = prepared(dir);
        // Pass both open file descriptions without pre_exec or any other inheritable descriptors.
        let script = "import os, time; os.dup2(0,100); os.dup2(2,101); os.close(0); os.close(2); os.setsid(); print('ready',flush=True); time.sleep(15)";
        let mut daemon = Guard(command(dir, "python3").args(["-I", "-c", script]).stdin(run).stderr(witness).stdout(std::process::Stdio::piped()).spawn().unwrap());
        let mut line = String::new();
        BufReader::new(daemon.0.stdout.take().unwrap()).read_line(&mut line).unwrap();
        assert_eq!(line.trim(), "ready");
        (receipt, daemon)
    }

    fn kill(lock: &Path, receipt: &ServiceReceipt) -> ServiceProcess {
        control(lock, None, receipt, ServiceControl::Signal(ServiceSignal::Kill)).unwrap()
    }

    #[test]
    fn undecided_is_not_absence_and_cancellation_fences_a_late_exec() {
        use std::os::fd::AsFd;
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join("run.lock");
        let receipt = gate(&dir);
        let a = &receipt.attempt;
        let attempt = receipt::Attempt { directory: CString::new(a.directory.as_str()).unwrap(), device: a.device, inode: a.inode, attempt: a.attempt };
        assert!(kill(&lock, &receipt).uncertain);
        assert_eq!(attempt.read(7), Ok(None));
        assert!(!control(&lock, None, &receipt, ServiceControl::Recover).unwrap().may_run());
        assert_eq!(attempt.read(7), Ok(Some(Decision::Cancelled)));
        let run = std::fs::File::create(&lock).unwrap();
        flock(&run, FlockOperation::NonBlockingLockExclusive).unwrap();
        assert!(attempt.prepare(7, 10, run.as_fd()).is_err());
        assert!(control(&lock, None, &receipt, ServiceControl::Retire).unwrap().may_run());
        assert!(Path::new(&a.directory).join("cancel").exists());
        drop(run);
        for _ in 0..2 {
            assert!(!control(&lock, None, &receipt, ServiceControl::Retire).unwrap().may_run());
        }
        assert!(!Path::new(&a.directory).exists());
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
        // Spawn a stranger that does not hold run.lock (self-terminates in 15s max).
        let mut stranger = Guard(command(&dir, "/bin/sleep").arg("15").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap());
        let stranger_pid = stranger.0.id();

        // Spawn a low-fd reader holding run.lock open on fd 3 (NOT fd 100) without flock: must NEVER be signalled.
        // Print `ready\n` AFTER opening fd 3 so synchronization is deterministic (no wall-clock sleep!).
        // `exec` replaces `sh` directly with `sleep` so killing the child leaves zero grandchild processes.
        let reader_cmd = "exec 3<run.lock; printf 'ready\\n'; exec /bin/sleep 15";
        let _touch = std::fs::File::create(&lock_path).unwrap();
        let mut reader =
            Guard(command(&dir, "/bin/sh").args(["-c", reader_cmd]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap());
        let reader_pid = reader.0.id();
        {
            use std::io::{BufRead, BufReader};
            let mut line = String::new();
            BufReader::new(reader.0.stdout.take().unwrap()).read_line(&mut line).unwrap();
            assert_eq!(line.trim(), "ready");
        }

        let (receipt, mut daemon) = inheritor(&dir);

        // Inspect with no leader (leader exited): lock must be reported held!
        let before = inspect(&lock_path, None).unwrap();
        assert!(!before.leader_alive);
        assert!(before.lock_held);
        assert!(before.may_run());

        // A stale worker carrying the wrong child must not reach the daemon, even with the same two paths.
        let stale = ServiceReceipt { child: deckhand_holder_wire::ChildKey::new(8).unwrap(), ..receipt.clone() };
        let refused = kill(&lock_path, &stale);
        assert!(refused.uncertain && refused.signaled == 0);
        assert!(daemon.0.try_wait().unwrap().is_none());
        // Signal Kill with no leader: must kill the fd-100 daemon and spare both the low-fd reader and the stranger!
        let after = kill(&lock_path, &receipt);
        assert!(after.signaled >= 1, "fd-100 holder must be signalled: {after:?}");
        let _ = daemon.0.wait();
        let check_free = inspect(&lock_path, None).unwrap();
        assert!(!check_free.may_run(), "lock must be free after fd-100 holder is killed: {check_free:?}");

        // Stranger and low-fd reader must BOTH still be alive!
        assert!(stranger.0.try_wait().unwrap().is_none(), "stranger pid {stranger_pid} must never be signalled");
        assert!(reader.0.try_wait().unwrap().is_none(), "low-fd reader pid {reader_pid} must never be signalled");

        // External low-fd flock holder (NOT at fd 100): inspect reports lock_held, signal spares it!
        let ext_file = open(&lock_path, OFlags::RDWR | OFlags::CREATE | OFlags::CLOEXEC, Mode::RUSR | Mode::WUSR).unwrap();
        flock(&ext_file, FlockOperation::NonBlockingLockExclusive).unwrap();
        assert_ne!(ext_file.as_raw_fd(), RUN_LOCK_FD);
        let ext_inspect = inspect(&lock_path, None).unwrap();
        assert!(ext_inspect.lock_held && ext_inspect.may_run());
        let ext_sig = kill(&lock_path, &receipt);
        assert_eq!(ext_sig.signaled, 0, "low-fd flock holder must never be signalled");
        assert!(ext_sig.lock_held);
    }

    #[test]
    fn p0_3_signal_spares_unlocked_fd100_opener_on_same_lock_inode() {
        use std::io::{BufRead, BufReader};

        let dir = tempfile::tempdir().unwrap();
        let lock_path = dir.path().join("run.lock");
        let lock_str = lock_path.to_str().unwrap().to_owned();

        let (receipt, mut daemon) = inheritor(&dir);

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
            Guard(command(&dir, "python3").args(["-c", &impostor_script]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap());
        {
            let mut line = String::new();
            BufReader::new(impostor.0.stdout.take().unwrap()).read_line(&mut line).unwrap();
            assert_eq!(line.trim(), "ready");
        }

        // Signal Kill: MUST kill ONLY the real flock holder and SPARE the unlocked fd-100 opener!
        let after = kill(&lock_path, &receipt);
        assert_eq!(after.signaled, 1, "only the real flock holder may be signalled: {after:?}");
        let _ = daemon.0.wait();
        assert!(impostor.0.try_wait().unwrap().is_none(), "unlocked fd-100 opener must NEVER be signalled");
    }

    #[test]
    fn service_port_held_distinguishes_owned_daemon_from_unrelated_listener() {
        use std::io::{BufRead, BufReader};

        let dir = tempfile::tempdir().unwrap();
        let lock_path = dir.path().join("run.lock");
        let (receipt, run, witness) = prepared(&dir);
        // 1. An unrelated process (our own test process!) listens on a TCP port -> service_port_held MUST be false!
        let unrelated = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let unrelated_port = unrelated.local_addr().unwrap().port();
        assert!(!service_port_held(&lock_path, None, &receipt, &[unrelated_port]), "unrelated TCP listener must not count as owned daemon");

        // A detached child listens on an ephemeral port while holding both descriptors.
        let script =
            "import os,socket,time; os.dup2(0,100); os.dup2(2,101); os.setsid(); s=socket.socket(); s.bind(('127.0.0.1',0)); s.listen(1); print(s.getsockname()[1],flush=True); time.sleep(15)";
        let mut daemon = Guard(command(&dir, "python3").args(["-I", "-c", script]).stdin(run).stderr(witness).stdout(std::process::Stdio::piped()).spawn().unwrap());
        let daemon_port: u16 = {
            let mut line = String::new();
            BufReader::new(daemon.0.stdout.take().unwrap()).read_line(&mut line).unwrap();
            line.trim().parse().unwrap()
        };
        assert!(service_port_held(&lock_path, None, &receipt, &[daemon_port]), "fd-100 flock holder listening on port must report owned");
        assert!(!service_port_held(&lock_path, None, &receipt, &[unrelated_port]), "unrelated listener must remain false even while daemon runs");
        drop(unrelated);
    }

    #[test]
    fn r2_3_signal_spares_shared_lock_fd100_holder_on_rw_descriptor() {
        use std::io::{BufRead, BufReader};

        let dir = tempfile::tempdir().unwrap();
        let lock_path = dir.path().join("run.lock");
        let lock_str = lock_path.to_str().unwrap().to_owned();

        let (receipt, _, _) = prepared(&dir);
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
            Guard(command(&dir, "python3").args(["-c", &shared_script]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap());
        {
            let mut line = String::new();
            BufReader::new(shared_holder.0.stdout.take().unwrap()).read_line(&mut line).unwrap();
            assert_eq!(line.trim(), "ready");
        }

        let before = inspect(&lock_path, None).unwrap();
        assert!(before.lock_held && before.may_run(), "shared lock still occupies run.lock as a blocker: {before:?}");

        let after = kill(&lock_path, &receipt);
        assert_eq!(after.signaled, 0, "shared-lock fd-100 holder MUST NEVER be signalled: {after:?}");
        assert!(shared_holder.0.try_wait().unwrap().is_none(), "shared-lock fd-100 holder must survive signal");
    }

    #[test]
    fn s2_3_signal_spares_unrelated_exclusive_fd100_reacquirer() {
        use std::io::{BufRead, BufReader};

        let dir = tempfile::tempdir().unwrap();
        let lock_path = dir.path().join("run.lock");
        let lock_str = lock_path.to_str().unwrap().to_owned();

        let (receipt, _, _) = prepared(&dir);
        // An unrelated process acquires `LOCK_EX` on the reusable `run.lock` at fd 100 after the leader exits.
        // Even with a valid receipt for that inode, this unrelated occupant lacks the witness.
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
            command(&dir, "python3").args(["-c", &reacquirer_script]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap(),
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
        let after = kill(&lock_path, &receipt);
        assert_eq!(after.signaled, 0, "reusable fd-100 lock alone MUST NEVER authorize signaling: {after:?}");
        assert!(after.lock_held && after.may_run(), "lock remains fenced");
        assert!(reacquirer.0.try_wait().unwrap().is_none(), "unrelated exclusive fd-100 reacquirer MUST survive signal");
    }
}
