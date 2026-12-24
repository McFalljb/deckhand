//! What waits to be written to a link: whole frames in their order, as one run of bytes, so that many small ones leave in
//! one write.

use deckhand_holder_wire::io::{HolderIo, LinkId, Write};
use deckhand_holder_wire::message::ToCore;
use deckhand_holder_wire::secret::wipe;

use crate::habits::KEPT_EMPTY;

#[derive(Default)]
pub(crate) struct Queue {
    bytes: Vec<u8>,
    /// So many of them are written.
    start: usize,
    /// Where the frame begins that the lock goes with.
    lock_at: Option<usize>,
    /// A successor's secret is in it, so it is wiped before its memory is given back.
    secret: bool,
    /// The last write took less than it was given: nothing is tried until the link says that it can.
    full: bool,
}

impl Queue {
    pub fn put(&mut self, said: &ToCore<'_>) {
        // What is written is thrown away only when it is most of it, so a byte is moved once on average
        if self.start > self.bytes.len() / 2 {
            self.bytes.drain(..self.start);
            self.lock_at = self.lock_at.map(|at| at - self.start);
            self.start = 0;
        }
        match said {
            ToCore::LockHeld => self.lock_at = Some(self.bytes.len()),
            ToCore::Bye { secret } => self.secret = secret.is_some(),
            _ => {}
        }
        said.put(&mut self.bytes).expect("the holder says only what the wire can carry");
    }

    /// How much waits.
    pub fn len(&self) -> usize {
        self.bytes.len() - self.start
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The link says that it can take more.
    pub fn has_room(&mut self) {
        self.full = false;
    }

    /// Writes what goes now. `false`: nobody reads there any more.
    pub fn flush<Io: HolderIo>(&mut self, link: LinkId, io: &mut Io) -> bool {
        while !self.full && !self.is_empty() {
            let with_lock = self.lock_at == Some(self.start);
            // up to the frame that the lock goes with, or from it on
            let end = self.lock_at.filter(|_| !with_lock).unwrap_or(self.bytes.len());
            let waiting = &self.bytes[self.start..end];
            let written = if with_lock { io.write_link_with_lock(link, waiting) } else { io.write_link(link, waiting) };
            let Write::Took(bytes) = written else { return false };
            assert!(bytes <= waiting.len(), "more than there was");
            self.full = bytes < waiting.len();
            self.start += bytes;
            if with_lock && bytes > 0 {
                self.lock_at = None;
            }
        }
        if self.is_empty() {
            self.clear();
        }
        true
    }

    /// Throws away what waits.
    pub fn clear(&mut self) {
        if std::mem::take(&mut self.secret) {
            wipe(&mut self.bytes);
        }
        if self.bytes.capacity() > KEPT_EMPTY {
            self.bytes = vec![];
        }
        self.bytes.clear();
        (self.start, self.lock_at) = (0, None);
    }
}

/// A secret isn't shown.
impl std::fmt::Debug for Queue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let bytes = if self.secret { &[] } else { &self.bytes[self.start..] };
        let lock_in = self.lock_at.map(|at| at - self.start);
        write!(f, "Queue({} {bytes:?} {lock_in:?} {} {})", self.len(), self.secret, self.full)
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        self.clear();
    }
}
