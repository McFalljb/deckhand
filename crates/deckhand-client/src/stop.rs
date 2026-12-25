//! When a wait ends: at its time, or when another thread says so.

use std::{
    io,
    os::fd::{AsFd, BorrowedFd},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use deckhand_os::{
    poll::{self, Want},
    wake::{self, Waker, Wakes},
};

use crate::Why;

/// Ends a client's waits from another thread. Copies end the same client's.
#[derive(Debug, Clone)]
pub struct Stopper {
    is_said: Arc<AtomicBool>,
    waker: Waker,
}
impl Stopper {
    /// Ends the wait that is running now as if its time were over, or the next one if there is none.
    pub fn stop(&self) {
        self.is_said.store(true, Ordering::Release);
        self.waker.wake();
    }
}

/// The client's end of it.
pub(crate) struct Stops {
    pub stopper: Stopper,
    wakes: Wakes,
}
impl Stops {
    pub fn new() -> io::Result<Self> {
        let (waker, wakes) = wake::pair()?;
        Ok(Self { stopper: Stopper { is_said: Arc::default(), waker }, wakes })
    }
    /// How much time a wait still has. An error, if it is over: whoever is told `Stopped` ends that wait, for it is told once.
    pub fn left(&self, until: Instant) -> Result<Duration, Why> {
        if self.stopper.is_said.swap(false, Ordering::Acquire) {
            return Err(Why::Stopped);
        }
        Some(until.saturating_duration_since(Instant::now())).filter(|left| !left.is_zero()).ok_or(Why::Late)
    }
    /// Until there is something to read, or room to write. Whether there is something to read. It can be early: `left` says
    /// whether it was stopped.
    pub fn wait(&self, socket: Option<(BorrowedFd<'_>, bool, bool)>, until: Instant) -> Result<bool, Why> {
        let left = self.left(until)?;
        let stop = Want { name: false, fd: self.wakes.as_fd(), read: true, write: false };
        let wants: Vec<_> = socket.map(|(fd, read, write)| Want { name: true, fd, read, write }).into_iter().chain([stop]).collect();
        let ready = poll::wait(&wants, Some(left)).map_err(|_| Why::Lost)?;
        if ready.iter().any(|ready| !ready.name) {
            self.wakes.clear();
        }
        Ok(ready.iter().any(|ready| ready.name && ready.read))
    }
    pub fn pause(&self, time: Duration, until: Instant) -> Result<(), Why> {
        match self.wait(None, until.min(Instant::now() + time)) {
            Err(Why::Stopped) => Err(Why::Stopped),
            _ => Ok(()),
        }
    }
}
