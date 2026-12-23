//! Which descriptors a started program gets: only those it is meant to.

use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::io::{Errno, FdFlags, fcntl_getfd, fcntl_setfd};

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
        // SAFETY: it is used for two calls that change nothing but its own flag, and say so if it isn't open.
        let fd = unsafe { BorrowedFd::borrow_raw(n) };
        match fcntl_getfd(fd) {
            Err(Errno::BADF) => {}
            flags => fcntl_setfd(fd, flags? | FdFlags::CLOEXEC)?,
        }
    }
    Ok(())
}
