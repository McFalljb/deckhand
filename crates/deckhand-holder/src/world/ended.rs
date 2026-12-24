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

    /// What has that number is somebody else, so the child has ended. It isn't watched, and gets no signal meant for the child.
    pub fn is_another(&mut self, key: ChildKey, process: Pid) {
        self.forget(key, Some(process));
        self.told.insert(key, None);
    }

    /// Nothing more is to be heard of it, also not that it has ended: that would wait for ever for somebody to ask.
    pub fn forget(&mut self, key: ChildKey, process: Option<Pid>) {
        if let Some(process) = process.filter(|p| self.watched.get(&p.as_raw_nonzero().get()) == Some(&key)) {
            self.watched.remove(&process.as_raw_nonzero().get());
            self.ends.unwatch(process);
        }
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
            if let Some(key) = self.watched.get(&process.as_raw_nonzero().get()) {
                self.told.insert(*key, exit);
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

    /// Reaches a watched one, or its group until it is forgotten, and nobody who got its number since. `None`: it isn't watched,
    /// or this system can't do that.
    #[cfg(target_os = "linux")]
    pub fn signal(&self, key: ChildKey, process: Pid, signal: i32, group: bool) -> Option<io::Result<()>> {
        self.watched.get(&process.as_raw_nonzero().get()).filter(|its| **its == key)?;
        self.ends.signal(process, signal, group)
    }
    #[cfg(not(target_os = "linux"))]
    pub fn signal(&self, _key: ChildKey, _process: Pid, _signal: i32, _group: bool) -> Option<io::Result<()>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A failed start can be reaped before its end is told. Kept, that would wake the holder every 2 ms for ever.
    #[test]
    fn the_end_of_a_forgotten_one_is_not_kept() {
        let (mut ends, key) = (Ended::new().unwrap(), ChildKey::new(1).unwrap());
        let mut child = std::process::Command::new("/bin/cat").stdin(std::process::Stdio::piped()).spawn().unwrap();
        let pid = Pid::from_child(&child);
        ends.watch(key, pid).unwrap();
        child.wait().unwrap();
        ends.forget(key, Some(pid));
        assert!(!ends.look().unwrap());
        assert_eq!(ends.look_after(), None);
    }

    /// The number of one that has ended can be a new child's before the old one is forgotten.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_signal_for_one_never_reaches_another_with_its_number() {
        let (mut ends, [old, new]) = (Ended::new().unwrap(), [1, 2].map(|n| ChildKey::new(n).unwrap()));
        let this = rustix::process::getpid();
        [old, new].iter().for_each(|key| ends.watch(*key, this).unwrap());
        assert_eq!([old, new].map(|key| ends.signal(key, this, 0, false).is_some()), [false, true]);
    }
}
