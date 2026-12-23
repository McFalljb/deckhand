//! One wait for many descriptors. The caller says each turn anew what it wants, so nothing is left registered that it
//! no longer knows of.

use std::io;
use std::os::fd::BorrowedFd;
use std::time::Duration;

use rustix::event::{PollFd, PollFlags, Timespec};
use rustix::io::Errno;

/// What is wanted of a descriptor. `name` is the caller's own word for it.
#[derive(Clone, Copy, Debug)]
pub struct Want<'a, T> {
    pub name: T,
    pub fd: BorrowedFd<'a>,
    pub read: bool,
    pub write: bool,
}

/// What a descriptor is ready for: at most what was wanted. If its other end is gone, it is ready for that, and the
/// next read or write says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ready<T> {
    pub name: T,
    pub read: bool,
    pub write: bool,
}

/// Waits until one of them is ready, or `most` has passed (`None`: for ever). Empty: the time is up, or a signal came.
/// It never comes back early by a rounding, so a caller that waits for a deadline doesn't spin before it.
pub fn wait<T: Copy>(wants: &[Want<'_, T>], most: Option<Duration>) -> io::Result<Vec<Ready<T>>> {
    // One that nothing is wanted of is left out: if its other end were gone, each wait would end at once
    let asked: Vec<_> = wants.iter().filter(|w| w.read || w.write).collect();
    let flags = |w: &Want<'_, T>| if w.read { PollFlags::IN } else { PollFlags::empty() } | if w.write { PollFlags::OUT } else { PollFlags::empty() };
    let mut fds: Vec<_> = asked.iter().map(|w| PollFd::from_borrowed_fd(w.fd, flags(w))).collect();
    // whole milliseconds, rounded up; a wait longer than a day may as well end after one
    let most = most.map(|d| Duration::from_millis(d.min(Duration::from_secs(86_400)).as_micros().div_ceil(1000) as u64));
    let most = most.map(|d| Timespec { tv_sec: d.as_secs() as _, tv_nsec: d.subsec_nanos() as _ });
    match rustix::event::poll(&mut fds, most.as_ref()) {
        Err(Errno::INTR) => return Ok(vec![]),
        done => done?,
    };
    let broken = PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL;
    let ready = asked.iter().zip(&fds).map(|(w, fd)| Ready {
        name: w.name,
        read: w.read && fd.revents().intersects(PollFlags::IN | broken),
        write: w.write && fd.revents().intersects(PollFlags::OUT | broken),
    });
    Ok(ready.filter(|r| r.read || r.write).collect())
}
