//! Ends a [`crate::poll::wait`] from another thread.

use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::Arc;

use rustix::io::Errno;

/// For the threads that have news. Copies wake the same loop.
#[derive(Clone, Debug)]
pub struct Waker(Arc<OwnedFd>);

/// For the loop: ready to read while there is news.
#[derive(Debug)]
pub struct Wakes(OwnedFd);

pub fn pair() -> io::Result<(Waker, Wakes)> {
    let (read, write) = crate::fd::pipe()?;
    Ok((Waker(Arc::new(write)), Wakes(read)))
}

impl Waker {
    /// Say it after the news is where the loop looks for it. Never waits: if the pipe is full, the loop is woken anyway.
    pub fn wake(&self) {
        while rustix::io::write(&self.0, &[0]) == Err(Errno::INTR) {}
    }
}

impl Wakes {
    /// To be called before looking for the news, so that what comes while looking wakes the loop once more.
    pub fn clear(&self) {
        let mut bytes = [0; 512];
        while matches!(rustix::io::read(&self.0, &mut bytes), Ok(512) | Err(Errno::INTR)) {}
    }
}

impl AsFd for Wakes {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}
