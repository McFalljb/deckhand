//! What this process was started with and changed for itself: how many files it may have open, and who may read the files
//! that it makes. Its children, and the program that takes its place, get both back as they were.

use std::io;

use deckhand_os::fd::OPEN_MOST;
use rustix::fs::Mode;
use rustix::process::{Resource, Rlimit, getrlimit, setrlimit, umask};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Given {
    files: Rlimit,
    mask: Mode,
}

impl Given {
    /// Takes note of both. Then this process may have as many files open as it can get, and its own files are for this user
    /// only.
    pub fn take() -> Self {
        let given = Self { files: getrlimit(Resource::Nofile), mask: umask(Mode::RWXG | Mode::RWXO) };
        let _ = given.raise(); // with fewer it can still do its work, for fewer children
        given
    }
    /// As many as the system lets this process have, or ever needs.
    pub fn raise(&self) -> io::Result<()> {
        let most = self.files.maximum.unwrap_or(u64::MAX).min(OPEN_MOST);
        Ok(setrlimit(Resource::Nofile, Rlimit { current: Some(most.max(self.files.current.unwrap_or(u64::MAX).min(most))), ..self.files })?)
    }
    /// For a process that is about to become another program. System calls only.
    pub fn give_back(&self) {
        let _ = setrlimit(Resource::Nofile, self.files);
        self.give_mask_back();
    }
    pub fn give_mask_back(&self) {
        umask(self.mask);
    }
    /// After [`Self::give_back`], if it didn't become one.
    pub fn take_again(&self) {
        umask(Mode::RWXG | Mode::RWXO);
        let _ = self.raise();
    }
}
