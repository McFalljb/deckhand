//! Which descriptors a started program gets: only those it is meant to.

use std::io;
use std::os::fd::{AsFd, OwnedFd, RawFd};

use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::io::{FdFlags, fcntl_setfd};
use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};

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

/// Reads and writes wait again, as a program expects of the end of a pipe that it is started with.
pub fn may_wait(fd: impl AsFd) -> io::Result<()> {
    let flags = fcntl_getfl(&fd)?;
    Ok(fcntl_setfl(fd, flags - OFlags::NONBLOCK)?)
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

/// Closes everything above 2 but these. For a forked process that has copies of all that its parent has: until it lets go
/// of them, nobody at another end sees that the parent has closed something. System calls only.
///
/// # Safety
/// Nothing that owns one of the closed descriptors is used or dropped after this in this process.
pub unsafe fn close_all_but(kept: &[RawFd]) {
    let mut first = 3;
    loop {
        // the next one that is kept, and all before it
        let next = kept.iter().copied().filter(|n| *n >= first).min();
        // SAFETY: the caller says that nobody uses them.
        unsafe { close_range(first, next.unwrap_or(RawFd::MAX)) };
        let Some(next) = next else { return };
        first = next + 1;
    }
}

/// `end` is the first that isn't closed.
///
/// # Safety
/// Nobody uses them any more.
unsafe fn close_range(first: RawFd, end: RawFd) {
    #[cfg(target_os = "linux")]
    if first < end {
        // SAFETY: it takes numbers only, and the caller says that nobody uses these.
        if unsafe { libc::syscall(libc::SYS_close_range, first, end - 1, 0) } == 0 {
            return;
        }
    }
    // Not even a lowered limit closes what is above it, so this goes by the most that a process can have
    let most = getrlimit(Resource::Nofile).maximum.unwrap_or(u64::MAX).min(OPEN_MOST);
    for n in first..end.min(most as RawFd) {
        // SAFETY: the same.
        unsafe { libc::close(n) };
    }
}

/// From now on this process may have so many files open, or as many as the system lets it. What it could have before, if that
/// was less: a program that it starts begins with what this process has now, so whoever starts one that is to have what
/// everybody has gives it that back.
pub fn may_open(most: u64) -> io::Result<Option<u64>> {
    let was = getrlimit(Resource::Nofile);
    let most = most.min(was.maximum.unwrap_or(u64::MAX));
    let Some(before) = was.current.filter(|now| *now < most) else { return Ok(None) };
    setrlimit(Resource::Nofile, Rlimit { current: Some(most), ..was })?;
    Ok(Some(before))
}

/// Takes that back for the program that this process becomes, however many are open now.
pub fn may_open_only(before: u64) -> io::Result<()> {
    Ok(setrlimit(Resource::Nofile, Rlimit { current: Some(before), ..getrlimit(Resource::Nofile) })?)
}

/// No process here has more: macOS lets nobody (`OPEN_MAX`), and on Linux the holder doesn't ask for more.
pub const OPEN_MOST: u64 = if cfg!(target_os = "macos") { 10_240 } else { 1 << 16 };
