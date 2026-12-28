//! One service start. The child and recovery race to link a complete record to `decision`. Only the child that
//! won may exec. This covers process loss, not power loss: compare the stored boot before using any process id.
//!
//! Create a fresh directory under a private parent and store its identity, attempt and child before submission.
//! Never recreate it. Keep all files until the decision is settled, the leader is gone, both locks are free and
//! workers have drained. To retire, unlink `cancel` first, `prepared` next, then `decision` and `witness`. A late
//! child must still see `cancel` *after* creating `prepared`, and needs `prepared` to win. Never reuse the name.

use std::ffi::{CStr, CString};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use rustix::fs::{self, AtFlags, FileType, FlockOperation, Mode, OFlags, Stat};
use rustix::io::{Errno, Result};
use rustix::process::Pid;

use crate::process::{self, Life};

pub const RUN_FD: i32 = 100;
pub const WITNESS_FD: i32 = 101;
pub const WITNESS: &str = "witness";
const CANCEL: &CStr = c"cancel";
const PREPARED: &CStr = c"prepared";
const DECISION: &CStr = c"decision";
const CANCELLED: u64 = u64::from_le_bytes(*b"cancel01");
const READY: u64 = u64::from_le_bytes(*b"launch01");
const OPEN: OFlags = OFlags::NOFOLLOW.union(OFlags::CLOEXEC).union(OFlags::NONBLOCK);
type Record = [u64; 11];

/// The same facts must reach the holder and survive its loss.
#[derive(Debug, Clone)]
pub struct Attempt {
    pub directory: CString,
    pub device: u64,
    pub inode: u64,
    pub attempt: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// No program can start from this attempt.
    Cancelled,
    /// It may have run. Never proof that exec succeeded.
    Prepared(Prepared),
}

/// The first process, and the two files (device, inode) it held before exec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prepared {
    pub pid: Pid,
    pub born: u64,
    pub run: (u64, u64),
    pub witness: (u64, u64),
}

impl Attempt {
    /// Preflight, before the holder is asked. A directory left by a failed attempt must not be used again.
    pub fn create(path: &Path, attempt: u64) -> Result<Self> {
        if !path.is_absolute() || attempt == 0 {
            return Err(Errno::INVAL);
        }
        let directory = CString::new(path.as_os_str().as_bytes()).map_err(|_| Errno::INVAL)?;
        fs::mkdir(path, Mode::RWXU)?;
        let (dir, (device, inode)) = open_dir(&directory, true)?;
        let this = Self { directory, device, inode, attempt };
        write(&dir, CANCEL, this.cancel_record())?;
        Ok(this)
    }

    fn cancel_record(&self) -> Record {
        [CANCELLED, self.attempt, self.device, self.inode, 0, 0, 0, 0, 0, 0, 0]
    }

    fn open(&self) -> Result<OwnedFd> {
        let (dir, identity) = open_dir(&self.directory, false)?;
        if identity != (self.device, self.inode) || self.attempt == 0 || read(&dir, CANCEL)? != self.cancel_record() {
            return Err(Errno::INVAL);
        }
        Ok(dir)
    }

    /// In the child after fork, before taking the run lock. No allocation. Only success permits proceeding:
    /// inherit the witness at `WITNESS_FD` and exclusively lock this same `run` file before exec.
    pub fn prepare(&self, child: u64, born: u64, run: BorrowedFd<'_>) -> Result<OwnedFd> {
        if child == 0 || born == 0 {
            return Err(Errno::INVAL);
        }
        let dir = self.open()?;
        let (rd, ri) = regular(&fs::fstat(run)?)?;
        let witness = create(&dir, c"witness")?;
        fs::flock(&witness, FlockOperation::NonBlockingLockExclusive)?;
        let (wd, wi) = regular(&fs::fstat(&witness)?)?;
        let pid = u64::from(std::process::id());
        write(&dir, PREPARED, [READY, self.attempt, self.device, self.inode, child, pid, born, rd, ri, wd, wi])?;
        // Reopen after staging: a retired or replaced directory may no longer grant permission.
        let current = self.open()?;
        fs::linkat(&dir, PREPARED, &current, DECISION, AtFlags::empty())?;
        Ok(witness)
    }

    /// Only after confirmed holder loss. Idempotent, including when the child won or a prior recovery crashed.
    pub fn cancel(&self, child: u64) -> Result<Decision> {
        let dir = self.open()?;
        match fs::linkat(&dir, CANCEL, &dir, DECISION, AtFlags::empty()) {
            Ok(()) | Err(Errno::EXIST) => self.read(child)?.ok_or(Errno::INVAL),
            Err(e) => Err(e),
        }
    }

    /// `None` is undecided, never proof of absence. An error means the evidence cannot be trusted.
    pub fn read(&self, child: u64) -> Result<Option<Decision>> {
        let dir = self.open()?;
        let record = match read(&dir, DECISION) {
            Err(Errno::NOENT) => return Ok(None),
            result => result?,
        };
        if record == self.cancel_record() {
            return Ok(Some(Decision::Cancelled));
        }
        let [tag, attempt, device, inode, key, pid, born, rd, ri, wd, wi] = record;
        if [tag, attempt, device, inode, key] != [READY, self.attempt, self.device, self.inode, child] || child == 0 || born == 0 || ri == 0 || wi == 0 || (rd, ri) == (wd, wi) {
            return Err(Errno::INVAL);
        }
        let pid = i32::try_from(pid).ok().filter(|p| *p > 1).and_then(Pid::from_raw).ok_or(Errno::INVAL)?;
        let witness = fs::statat(&dir, c"witness", AtFlags::SYMLINK_NOFOLLOW)?;
        if regular(&witness)? != (wd, wi) || Mode::from_raw_mode(witness.st_mode) != Mode::RUSR {
            return Err(Errno::INVAL);
        }
        Ok(Some(Decision::Prepared(Prepared { pid, born, run: (rd, ri), witness: (wd, wi) })))
    }
}

impl Prepared {
    /// Positive evidence for a detached inheritor, not a replacement for identity revalidation at delivery.
    /// A missing descriptor is ambiguous. Check the leader separately even when neither lock remains.
    pub fn inherited_by(&self, pid: Pid, born: u64, run: &Path, directory: &Path) -> bool {
        let witness = directory.join(WITNESS);
        let same = || process::life(pid, born) == Life::Runs;
        born != 0
            && same()
            && fs::lstat(run).is_ok_and(|s| regular(&s) == Ok(self.run))
            && fs::lstat(&witness).is_ok_and(|s| regular(&s) == Ok(self.witness) && Mode::from_raw_mode(s.st_mode) == Mode::RUSR)
            && process::has_fd_flock(pid, RUN_FD, run, self.run.0, self.run.1)
            && process::has_fd_flock(pid, WITNESS_FD, &witness, self.witness.0, self.witness.1)
            && same()
    }
}

fn open_dir(path: &CStr, fresh: bool) -> Result<(OwnedFd, (u64, u64))> {
    let dir = fs::open(path, OPEN | OFlags::RDONLY | OFlags::DIRECTORY, Mode::empty())?;
    let s = fs::fstat(&dir)?;
    if s.st_uid != rustix::process::geteuid().as_raw() {
        return Err(Errno::ACCESS);
    }
    let mode = Mode::from_raw_mode(s.st_mode);
    if fresh && mode == Mode::RWXU | Mode::SGID {
        // Linux propagates a parent's setgid bit to a new subdirectory. Strip only that bit, only at creation.
        fs::fchmod(&dir, Mode::RWXU)?;
    } else if mode != Mode::RWXU {
        return Err(Errno::ACCESS);
    }
    Ok((dir, identity(&s)))
}

fn identity(s: &Stat) -> (u64, u64) {
    #[cfg(target_os = "macos")]
    let device = u64::from(s.st_dev.cast_unsigned());
    #[cfg(not(target_os = "macos"))]
    let device = s.st_dev;
    (device, s.st_ino)
}

fn regular(s: &Stat) -> Result<(u64, u64)> {
    if FileType::from_raw_mode(s.st_mode) != FileType::RegularFile || s.st_uid != rustix::process::geteuid().as_raw() {
        return Err(Errno::INVAL);
    }
    Ok(identity(s))
}

// Only the creating open gets write access, even for the witness. Its bytes never contain the decision.
fn create(dir: &OwnedFd, name: &CStr) -> Result<OwnedFd> {
    fs::openat(dir, name, OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::RDWR | OFlags::CREATE | OFlags::EXCL, Mode::RUSR)
}

fn write(dir: &OwnedFd, name: &CStr, record: Record) -> Result<()> {
    let file = create(dir, name)?;
    let bytes = record.map(u64::to_le_bytes);
    if rustix::io::write(file.as_fd(), bytes.as_flattened())? != size_of::<Record>() {
        return Err(Errno::IO);
    }
    Ok(())
}

fn read(dir: &OwnedFd, name: &CStr) -> Result<Record> {
    let file = fs::openat(dir, name, OPEN | OFlags::RDONLY, Mode::empty())?;
    let s = fs::fstat(&file)?;
    regular(&s)?;
    let mut bytes = [[0; 8]; 11];
    if Mode::from_raw_mode(s.st_mode) != Mode::RUSR || s.st_size != size_of::<Record>() as i64 || rustix::io::read(&file, bytes.as_flattened_mut())? != size_of::<Record>() {
        return Err(Errno::INVAL);
    }
    Ok(bytes.map(u64::from_le_bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs as disk;

    #[cfg(target_os = "linux")]
    #[test]
    fn only_a_new_attempt_loses_inherited_setgid() {
        let root = tempfile::tempdir().unwrap();
        let inherited = Mode::RWXU | Mode::SGID;
        fs::chmod(root.path(), inherited).unwrap();
        let path = root.path().join("try");
        let attempt = Attempt::create(&path, 1).unwrap();
        let mode = |path: &Path| Mode::from_raw_mode(fs::stat(path).unwrap().st_mode);
        assert_eq!(mode(&path), Mode::RWXU);
        assert_eq!(mode(root.path()), inherited);
        assert_eq!(attempt.read(1), Ok(None));
        for changed in [inherited, Mode::RWXU | Mode::RGRP] {
            fs::chmod(&path, changed).unwrap();
            assert_eq!(attempt.cancel(1), Err(Errno::ACCESS));
            assert_eq!(mode(&path), changed);
        }
    }

    #[test]
    fn either_publisher_can_be_lost_at_every_record_boundary() {
        let root = tempfile::tempdir().unwrap();
        let run = tempfile::tempfile_in(root.path()).unwrap();
        fs::flock(&run, FlockOperation::NonBlockingLockExclusive).unwrap();
        for cut in 0..=size_of::<Record>() {
            let path = root.path().join(cut.to_string());
            let attempt = Attempt::create(&path, 17).unwrap();
            // Even a whole unpublished record left at a crash is not permission to exec.
            disk::write(path.join("prepared"), vec![0; cut]).unwrap();
            assert_eq!(attempt.read(7), Ok(None));
            assert_eq!(attempt.cancel(7), Ok(Decision::Cancelled));
            assert_eq!(attempt.cancel(7), Ok(Decision::Cancelled));
            assert_eq!(attempt.prepare(7, 8, run.as_fd()).unwrap_err(), Errno::EXIST);
        }
        let path = root.path().join("ready");
        let attempt = Attempt::create(&path, 18).unwrap();
        assert_eq!(attempt.prepare(7, 0, run.as_fd()).unwrap_err(), Errno::INVAL);
        let witness = attempt.prepare(7, 8, run.as_fd()).unwrap();
        let ready = attempt.read(7).unwrap().unwrap();
        assert!(matches!(ready, Decision::Prepared(Prepared { born: 8, .. })));
        assert!(attempt.read(6).is_err());
        assert!(Attempt { attempt: 19, ..attempt.clone() }.read(7).is_err());
        drop(witness); // loss after publication, before ABOUT or exec
        assert_eq!(attempt.cancel(7), Ok(ready));
        disk::rename(path.join(WITNESS), path.join("old")).unwrap();
        disk::write(path.join(WITNESS), []).unwrap();
        assert!(attempt.read(7).is_err());
    }

    #[test]
    fn a_replaced_directory_or_invalid_decision_stays_ambiguous() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("try");
        let first = Attempt::create(&path, 1).unwrap();
        assert!(Attempt::create(&path, 1).is_err());
        let old = root.path().join("old");
        disk::rename(&path, &old).unwrap();
        let next = Attempt::create(&path, 2).unwrap();
        disk::rename(path.join("cancel"), path.join("save")).unwrap();
        disk::hard_link(old.join("cancel"), path.join("cancel")).unwrap();
        assert!(first.cancel(7).is_err());
        assert!(!path.join("decision").exists());
        disk::rename(path.join("save"), path.join("cancel")).unwrap();
        for bytes in [0, size_of::<Record>() - 1, size_of::<Record>(), size_of::<Record>() + 1] {
            let decision = path.join("decision");
            disk::write(&decision, vec![0; bytes]).unwrap();
            fs::chmod(&decision, Mode::RUSR).unwrap();
            assert!(next.cancel(7).is_err());
            disk::remove_file(decision).unwrap();
        }
    }
}
