//! A lock file that programs in different languages share: `integrations/pi/lib/agy-lock.ts` is its other half, and
//! neither can change alone.
//!
//! The lock says `{"pid":N}`. It is written beside its place and hard-linked into it, so it is there whole or not
//! at all, and only one program gets it. One whose program is gone is moved aside first. If what was moved isn't
//! the lock that was looked at, somebody else was faster, and it is put back.
//!
//! **Its limits:** for the moment until it is put back, a third program can take the lock while the second one still
//! has it. And whoever lets go of a lock looks whether it is still its own and then removes it, by its name: one that
//! was moved aside and taken again between the two is removed with it. No side can prevent either alone, so whoever has
//! a lock asks [`Lock::is_held`] before it writes.
//!
//! **What the other half has to do too:** judge the file that it has open, and keep that open until the lock is taken
//! over. Two looks at the name can be at two files, and the second one may get the number of the first.
//!
//! A lock may also be put back when its program has just finished with it, and a new process can have the number of
//! one that is gone. So one with this process's own number may be nobody's. Whoever has it holds the file itself with
//! `flock` too, which tells the two apart. Only one that is still in its place is old: whoever is done with a lock
//! removes it first.

use crate::{
    read::{Links, Of, Over, ReadError, open},
    write::{nonce, number},
};
use rustix::fs::{FlockOperation, flock};
use std::{
    ffi::OsString,
    fmt,
    fs::File,
    io::{self, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

/// After this time, a lock without a text isn't being written any more.
const OLD: Duration = Duration::from_secs(2);

/// Larger than any lock.
const MOST: usize = 4096;

#[derive(Debug)]
pub enum LockError {
    /// Another program has it, or another part of this one: its process, if the lock says it. Try again.
    Held(Option<u32>),
    Io(io::Error),
}

impl fmt::Display for LockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Held(Some(pid)) => write!(f, "process {pid} is changing it: try again"),
            Self::Held(None) => f.write_str("another program is changing it: try again"),
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for LockError {}

impl From<io::Error> for LockError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// A lock that this process has, until this is dropped. Keep it for one write only.
#[derive(Debug)]
pub struct Lock {
    path: PathBuf,
    ino: u64,
    /// Held with `flock` until this is closed.
    _file: File,
}

/// A step of taking a lock that is there.
#[derive(Clone, Copy, PartialEq, Eq)]
enum At {
    /// Its text was read.
    Looked,
    /// Its program is gone, and it is about to be moved aside.
    Judged,
}

/// What a lock file says.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Seen {
    pid: Option<u32>,
    ino: u64,
    written: SystemTime,
}

impl Lock {
    /// Takes the lock at `path`, whose folder has to exist. It never waits.
    pub fn take(path: &Path, now: SystemTime) -> Result<Self, LockError> {
        Self::take_with(path, now, &mut |_| {})
    }

    /// `at` runs at each step, for the tests.
    fn take_with(path: &Path, now: SystemTime, at: &mut dyn FnMut(At)) -> Result<Self, LockError> {
        let mine = Litter(beside(path, "new"));
        let mut file = File::options().write(true).create_new(true).mode(0o600).open(&mine.0)?;
        write!(file, "{{\"pid\":{}}}", std::process::id())?;
        let ino = file.metadata()?.ino();
        // (where that can't be done, one with this process's number is always somebody's)
        let _ = flock(&file, FlockOperation::NonBlockingLockExclusive);
        for _ in 0..4 {
            match std::fs::hard_link(&mine.0, path) {
                Ok(()) => return Ok(Self { path: path.into(), ino, _file: file }),
                Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error.into()),
                Err(_) => {}
            }
            let Some((seen, there)) = look(path)? else { continue }; // gone meanwhile
            at(At::Looked);
            let is_gone = match seen.pid {
                Some(pid) if pid == std::process::id() => flock(&there, FlockOperation::NonBlockingLockShared).is_ok(),
                Some(pid) => !is_alive(pid),
                None => now.duration_since(seen.written).is_ok_and(|age| age > OLD),
            };
            if !is_gone {
                return Err(LockError::Held(seen.pid));
            }
            // Its program may have let go of it since the look, and even ended. Then what is at the path now, if
            // anything, is somebody else's. (While it is open no other file can have its number)
            let judged = there.metadata()?;
            if !path.symlink_metadata().is_ok_and(|now| number(&now) == number(&judged)) {
                continue;
            }
            at(At::Judged);
            let aside = Litter(beside(path, "stale"));
            if std::fs::rename(path, &aside.0).is_err() {
                continue; // somebody else has moved it
            }
            let moved = look(&aside.0)?.map(|(moved, _)| moved);
            // (all of it: a new file may get the number of one that is gone)
            if moved != Some(seen) {
                let _ = std::fs::hard_link(&aside.0, path);
                return Err(LockError::Held(moved.and_then(|moved| moved.pid)));
            }
        }
        Err(LockError::Held(None))
    }

    /// Whether it is still this process's. Ask before the write that it is for.
    pub fn is_held(&self) -> bool {
        matches!(look(&self.path), Ok(Some((seen, _))) if seen.ino == self.ino && seen.pid == Some(std::process::id()))
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        if self.is_held() {
            // (one that stays is taken over when this process has ended)
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Whether a name that goes on like this after a lock's own is what a killed program left of taking it.
pub(crate) fn is_litter(end: &str) -> bool {
    end.strip_prefix(".new-").or_else(|| end.strip_prefix(".stale-")).is_some_and(is_of_a_process)
}

/// Whether `end` is a process's number and something random, as Pi's programs and [`beside`] put them in a name.
pub(crate) fn is_of_a_process(end: &str) -> bool {
    let is = |part: &str, allowed: fn(&u8) -> bool| !part.is_empty() && part.bytes().all(|byte| allowed(&byte));
    end.split_once('-').is_some_and(|(pid, random)| is(pid, u8::is_ascii_digit) && is(random, |byte| byte.is_ascii_digit() || byte.is_ascii_lowercase()))
}

struct Litter(PathBuf);

impl Drop for Litter {
    fn drop(&mut self) {
        // (a name of its own, which nothing reads)
        let _ = std::fs::remove_file(&self.0);
    }
}

fn beside(path: &Path, what: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(format!(".{what}-{}-{}", std::process::id(), nonce()));
    name.into()
}

fn look(path: &Path) -> Result<Option<(Seen, File)>, LockError> {
    let mut file = match open(path, Links::Refuse, Of::Deckhand) {
        Err(ReadError::Missing) => return Ok(None),
        file => file.map_err(io::Error::other)?,
    };
    let stamp = file.stamp();
    let text = file.read(MOST, Over::Head).map_err(io::Error::other)?.bytes;
    let pid = serde_json::from_slice::<serde_json::Value>(&text).ok().and_then(|lock| lock.get("pid")?.as_u64());
    let seen = Seen {
        pid: pid.and_then(|pid| u32::try_from(pid).ok()).filter(|pid| (1..=i32::MAX as u32).contains(pid)),
        ino: stamp.ino,
        written: SystemTime::UNIX_EPOCH + Duration::from_nanos(u64::try_from(stamp.written).unwrap_or(0)),
    };
    Ok(Some((seen, file.into_file())))
}

fn is_alive(pid: u32) -> bool {
    let pid = i32::try_from(pid).ok().and_then(rustix::process::Pid::from_raw);
    // (another user's can't be signalled, but it is there)
    pid.is_some_and(|pid| !matches!(rustix::process::test_kill_process(pid), Err(rustix::io::Errno::SRCH)))
}

#[cfg(test)]
mod tests;
