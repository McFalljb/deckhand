//! Which processes may have ended. The system says so for most (kqueue, pidfd). Those that it can't watch (an old kernel, a
//! sandbox that forbids it, no descriptor left) are asked about now and then: **that something can't be watched is never
//! taken for an end.**

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::time::{Duration, Instant};

use deckhand_holder_wire::ChildKey;
use deckhand_os::process::{Ends, Exit};
use rustix::process::Pid;

/// How often the ones that can't be watched are asked about.
const LOOK_EVERY: Duration = Duration::from_millis(200);
/// How soon one is asked about again that has ended, by what the system said, and can't be reaped yet.
const AGAIN: Duration = Duration::from_millis(2);

#[derive(Debug)]
pub(super) struct Ended {
    ends: Ends,
    watched: BTreeMap<i32, ChildKey>,
    unwatched: BTreeSet<ChildKey>,
    looked: Instant,
    /// These have ended, and how, if the system tells that to somebody who isn't the parent.
    told: BTreeMap<ChildKey, Option<Exit>>,
    /// Who is to be asked about now.
    ask: VecDeque<ChildKey>,
}

impl AsFd for Ended {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.ends.as_fd()
    }
}

impl Ended {
    pub fn new() -> io::Result<Self> {
        Ok(Self { ends: Ends::new()?, watched: BTreeMap::new(), unwatched: BTreeSet::new(), looked: Instant::now(), told: BTreeMap::new(), ask: VecDeque::new() })
    }

    /// An error is why it is only asked about now and then.
    pub fn watch(&mut self, key: ChildKey, process: Pid) -> io::Result<()> {
        match self.ends.watch(process) {
            Ok(()) => {
                self.watched.insert(process.as_raw_nonzero().get(), key);
                Ok(())
            }
            Err(e) if e.raw_os_error() == Some(libc::ESRCH) => {
                self.told.insert(key, None);
                Ok(())
            }
            Err(e) => {
                self.unwatched.insert(key);
                Err(e)
            }
        }
    }

    /// Nothing more is to be heard of it.
    pub fn forget(&mut self, key: ChildKey) {
        self.unwatched.remove(&key);
        self.told.remove(&key);
        self.ask.retain(|k| *k != key);
    }

    /// When the next wait has to be over, whatever is ready.
    pub fn look_after(&self) -> Option<Duration> {
        if !self.told.is_empty() { Some(AGAIN) } else { (!self.unwatched.is_empty()).then(|| LOOK_EVERY.saturating_sub(self.looked.elapsed())) }
    }

    /// After each wait. Whether there is anybody to be asked about.
    pub fn look(&mut self) -> io::Result<bool> {
        for (process, exit) in self.ends.read()? {
            if let Some(key) = self.watched.remove(&process.as_raw_nonzero().get()) {
                self.told.insert(key, exit);
            }
        }
        self.ask.clear();
        self.ask.extend(self.told.keys());
        if !self.unwatched.is_empty() && self.looked.elapsed() >= LOOK_EVERY {
            self.looked = Instant::now();
            self.ask.extend(self.unwatched.iter().filter(|key| !self.told.contains_key(key)));
        }
        Ok(!self.ask.is_empty())
    }

    pub fn is_asked_about(&self, key: ChildKey) -> bool {
        self.ask.contains(&key)
    }
    /// The next one, and whether the system said that it has ended.
    pub fn next(&mut self) -> Option<(ChildKey, bool)> {
        self.ask.pop_front().map(|key| (key, self.told.contains_key(&key)))
    }
    /// How it ended, as far as the system told.
    pub fn told(&self, key: ChildKey) -> Exit {
        self.told.get(&key).copied().flatten().unwrap_or_default()
    }

    /// Reaches a watched one, and nobody who got its number since. `None`: it isn't watched, or this system can't do that.
    #[cfg(target_os = "linux")]
    pub fn signal(&self, process: Pid, signal: i32, group: bool) -> Option<io::Result<()>> {
        self.ends.signal(process, signal, group)
    }
    #[cfg(not(target_os = "linux"))]
    pub fn signal(&self, _process: Pid, _signal: i32, _group: bool) -> Option<io::Result<()>> {
        None
    }
}
