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
    ///
    /// A signal's handler may say it, too. Whoever it has interrupted may be about to read `errno`, so that is put back.
    pub fn wake(&self) {
        // SAFETY: it is this thread's own, for as long as the thread lives.
        let errno = unsafe { errno().as_mut() }.expect("each thread has one");
        let before = *errno;
        while rustix::io::write(&self.0, &[0]) == Err(Errno::INTR) {}
        *errno = before;
    }
}
/// Where this thread has it.
fn errno() -> *mut libc::c_int {
    #[cfg(target_os = "macos")]
    // SAFETY: it only says where that is.
    return unsafe { libc::__error() };
    #[cfg(not(target_os = "macos"))]
    // SAFETY: as above.
    return unsafe { libc::__errno_location() };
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

#[cfg(test)]
mod tests {
    use super::*;

    /// As a signal's handler does it. (On Linux nothing here writes there at all. On macOS a full pipe does.)
    #[test]
    fn errno_stays_as_it_was_when_the_pipe_is_full() {
        let (waker, _wakes) = pair().unwrap();
        while rustix::io::write(&waker.0, &[0; 512]).is_ok() {}
        // SAFETY: it is this thread's own.
        unsafe { *errno() = libc::EXDEV };
        waker.wake();
        // SAFETY: as above.
        assert_eq!(unsafe { *errno() }, libc::EXDEV);
    }
}
