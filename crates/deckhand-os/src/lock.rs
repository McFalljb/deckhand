//! A file whose lock says that there is one of something. The lock is the open file's: it is gone when the last copy of its
//! descriptor is closed, also with a process that is killed. So nothing here unlocks, and who has a copy has the lock too.
//!
//! **Whoever runs for long sees to it that there is one of it.** Whoever starts it can't, since nobody knows whether a start that
//! was asked for earlier still comes. The session holder and the core each have a lock of their own ([`crate::places`]) and
//! get it by [`be_the_one`], first of all and before anything slow. If they don't, they end with [`THERE_IS_ONE`]. So each
//! may be started twice, and two never live.

use std::fs::{File, Permissions};
use std::io;
use std::os::fd::AsFd;
use std::os::unix::fs::{FileExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::time::{Duration, Instant};

use rustix::fs::{FileType, FlockOperation, flock};

/// How a holder or a core ends that finds another one: that is no failure, and whoever started it waits for the other one.
pub const THERE_IS_ONE: u8 = 3;

/// The other one may just be ending, which takes a holder two seconds.
const OTHER_ENDS: Duration = Duration::from_secs(3);

/// Waits until then for the lock of this file, which is made if there is none. `None`: somebody else has it. An error: there is
/// something else than a file, a link for one.
pub fn take(path: &Path, until: Instant) -> io::Result<Option<File>> {
    let file = File::options().read(true).write(true).create(true).truncate(false).mode(0o600).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("it isn't a file"));
    }
    let _ = file.set_permissions(Permissions::from_mode(0o600)); // whatever this process was told to take away from new files
    loop {
        match flock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => return Ok(Some(file)),
            Err(rustix::io::Errno::WOULDBLOCK) if Instant::now() < until => std::thread::sleep(Duration::from_millis(10)),
            Err(rustix::io::Errno::WOULDBLOCK) => return Ok(None),
            Err(rustix::io::Errno::INTR) => {}
            Err(e) => return Err(e.into()),
        }
    }
}

/// For a program that runs for long: its lock, for as long as it lives. `None`: there is one already, and this one ends with
/// [`THERE_IS_ONE`].
pub fn be_the_one(path: &Path) -> io::Result<Option<File>> {
    let lock = take(path, Instant::now() + OTHER_ENDS)?;
    lock.iter().for_each(sign);
    Ok(lock)
}

/// Writes down that this process has it now. That is for a person ([`signed_by`]): only the lock itself says that there is one.
pub fn sign(lock: impl AsFd) {
    let Ok(file) = lock.as_fd().try_clone_to_owned().map(File::from) else { return };
    let _ = file.write_all_at(format!("{:<10}\n", std::process::id()).as_bytes(), 0); // always as long, so it never has to be cut
}

/// The process that had the lock last, by its own words.
pub fn signed_by(path: &Path) -> Option<i32> {
    let file = File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path).ok()?;
    let mut text = [0; 11];
    file.metadata().ok()?.is_file().then(|| file.read_exact_at(&mut text, 0))?.ok()?;
    str::from_utf8(&text).ok()?.trim_end().parse().ok()
}

/// Whether nobody else has the lock of a file that came from another process. It is this one's then.
pub fn is_ours(lock: impl AsFd) -> bool {
    let is_file = rustix::fs::fstat(&lock).is_ok_and(|about| FileType::from_raw_mode(about.st_mode) == FileType::RegularFile);
    is_file && flock(lock, FlockOperation::NonBlockingLockExclusive).is_ok()
}
