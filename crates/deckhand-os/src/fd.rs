//! Which descriptors a started program gets: only those it is meant to.

use std::io;
use std::os::fd::{AsFd, OwnedFd};

use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::io::{FdFlags, fcntl_setfd};

/// Closes it when another program is started.
pub fn keep(fd: impl AsFd) -> io::Result<()> {
    Ok(fcntl_setfd(fd, FdFlags::CLOEXEC)?)
}

/// Lets the next program that is started have it. Only for the one end of a pair that program is meant to have, after
/// the fork that leads to it.
pub fn pass_on(fd: impl AsFd) -> io::Result<()> {
    Ok(fcntl_setfd(fd, FdFlags::empty())?)
}

/// Reads and writes that can't go on say so.
pub fn dont_block(fd: impl AsFd) -> io::Result<()> {
    let flags = fcntl_getfl(&fd)?;
    Ok(fcntl_setfl(fd, flags | OFlags::NONBLOCK)?)
}

/// A pipe, reading end first. Neither end blocks, and no started program gets one.
#[cfg(target_os = "linux")]
pub fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    use rustix::pipe::{PipeFlags, pipe_with};
    Ok(pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK)?)
}

/// A pipe, reading end first. Neither end blocks, and no started program gets one.
#[cfg(not(target_os = "linux"))]
pub fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let (read, write) = rustix::pipe::pipe()?;
    for end in [&read, &write] {
        keep(end)?;
        dont_block(end)?;
    }
    Ok((read, write))
}

/// Whatever this process was started with, above 2, no program that it starts gets. For the start of `main`: a
/// launcher that leaked a descriptor to us would hand it to every child of ours.
pub fn keep_inherited() -> io::Result<()> {
    // Collected first: the listing has a descriptor of its own, which is gone after it
    let open: Vec<i32> = std::fs::read_dir("/dev/fd")?.map(|e| Ok(e?.file_name().to_string_lossy().parse().unwrap_or(-1))).collect::<io::Result<_>>()?;
    for n in open.into_iter().filter(|n| *n > 2) {
        // A number and not a `BorrowedFd`, which would promise that it is open. Close-on-exec is the only such flag.
        // SAFETY: it changes only that flag, and says so if nothing is open there.
        if unsafe { libc::fcntl(n, libc::F_SETFD, libc::FD_CLOEXEC) } == -1 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::EBADF) {
                return Err(error);
            }
        }
    }
    Ok(())
}
