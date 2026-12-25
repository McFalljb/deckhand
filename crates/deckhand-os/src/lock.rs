//! A folder whose lock says that there is one of something. The lock is on the folder itself, so there is no file for it that
//! somebody could take away, exchange or write into. It is the open folder's: it is gone when the last copy of its descriptor is
//! closed, also with a process that is killed. So nothing here unlocks, and who has a copy has the lock too.
//!
//! **Whoever runs for long sees to it that there is one of it.** Whoever starts it can't, since nobody knows whether a start that
//! was asked for earlier still comes. The session holder has the lock of [`places::run_v2`], the core that of
//! [`places::data_v2`], each for its whole life. They get it by [`be_the_one`], first of all and before anything slow. If they
//! don't, they end with [`THERE_IS_ONE`]. So each may be started twice, and two never live. An install has the lock of
//! [`places::Cores::folder`] while it is at work. Cores of several data folders can have one runtime folder: whoever puts
//! something there, or takes it away, has the lock of that folder itself meanwhile.
//!
//! Nobody is told which process has a lock: a file with its number would go on saying so when it is wrong.

use std::fs::File;
use std::io;
use std::os::fd::AsFd;
use std::path::Path;
use std::time::{Duration, Instant};

use rustix::fs::{FlockOperation, flock};

use crate::places;

/// How a holder or a core ends that finds another one: that is no failure, and whoever started it waits for the other one.
pub const THERE_IS_ONE: u8 = 3;

/// The other one may just be ending, which takes a holder two seconds.
pub const OTHER_ENDS: Duration = Duration::from_secs(3);

/// Waits until then for the lock of a folder of this user's. `None`: somebody else has it. An error: nobody could get it, and
/// why.
pub fn take(folder: &Path, until: Instant) -> Result<Option<File>, String> {
    let open = places::own_folder(folder)?.ok_or_else(|| format!("{} isn't there any more. Try again", folder.display()))?;
    if !wait_for(&open, until).map_err(|e| format!("{} can't be locked: {e}. It has to be on a disk that can do that", folder.display()))? {
        return Ok(None);
    }
    // whatever was looked at on the way there may have been put elsewhere while this one waited
    if !is_at(&open, folder) {
        return Err(format!("{} was exchanged for another folder just now. Try again", folder.display()));
    }
    Ok(Some(open))
}

/// For a program that runs for long: its lock, for as long as it lives. `None`: there is one already, and this one ends with
/// [`THERE_IS_ONE`].
pub fn be_the_one(folder: &Path) -> Result<Option<File>, String> {
    take(folder, Instant::now() + OTHER_ENDS)
}

/// Waits until then for the lock of what is open. `false`: somebody else has it.
pub fn wait_for(open: &File, until: Instant) -> io::Result<bool> {
    loop {
        match flock(open, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => return Ok(true),
            Err(rustix::io::Errno::WOULDBLOCK) if Instant::now() < until => std::thread::sleep(Duration::from_millis(10)),
            Err(rustix::io::Errno::WOULDBLOCK) => return Ok(false),
            Err(rustix::io::Errno::INTR) => {}
            Err(e) => return Err(e.into()),
        }
    }
}

/// Whether nobody else has the lock of what came from another process. It is this one's then.
pub fn is_ours(open: impl AsFd) -> bool {
    flock(open, FlockOperation::NonBlockingLockExclusive).is_ok()
}

/// Whether that is what is at this path now.
pub fn is_at(open: impl AsFd, path: &Path) -> bool {
    let [open, there] = [rustix::fs::fstat(open), rustix::fs::lstat(path)].map(|about| about.ok().map(|about| (about.st_dev, about.st_ino)));
    open.is_some() && open == there
}
