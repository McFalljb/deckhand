//! Whole messages out of a stream of bytes. How long a message is, the caller's `measure` says by its header; how much is
//! held for one link is bounded both ways.
//!
//! **Nothing is read past the end of the message that is being read:** first its header, then the rest. A sender attaches
//! a descriptor to the first byte of its message, and a read that ends before that byte doesn't bring it. So one that
//! comes belongs to the message being read, whatever the system joined together on the way.

use std::hash::{DefaultHasher, Hasher};
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

/// So much memory a link keeps for its next messages.
const KEPT: usize = 128 * 1024;

/// The message that is being read. `D`: a descriptor, closed by dropping it.
pub struct Incoming<D = OwnedFd> {
    /// `[..end]` has come.
    bytes: Vec<u8>,
    end: usize,
    /// How long the message is, as far as is known: its header, or all of it.
    awaited: usize,
    header: usize,
    most: usize,
    /// What came with its first byte.
    descriptor: Option<D>,
}

/// A whole message, with what came with it. Whoever doesn't take the descriptor closes it.
#[derive(Debug, PartialEq, Eq)]
pub struct Message<'a, D = OwnedFd> {
    pub bytes: &'a [u8],
    pub descriptor: Option<D>,
}

/// The link is of no use any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unreadable {
    /// A message is longer than was agreed, so nobody knows where the next one begins.
    TooLong,
    /// More than one descriptor came with a message, or one came in the middle of it.
    Descriptors,
}

impl<D> Incoming<D> {
    /// `header`: how many bytes say how long a message is, and every message has. `most`: the longest there is.
    pub fn new(header: usize, most: usize) -> Self {
        assert!(0 < header && header <= most);
        Self { bytes: vec![], end: 0, awaited: header, header, most, descriptor: None }
    }

    /// Room for the next read, never empty: what is missing of the header, or then of the message. Ask [`Self::next`]
    /// after each read. More memory than a little is used only for a message whose length is known.
    pub fn room(&mut self) -> &mut [u8] {
        assert!(self.end < self.awaited, "the last read was followed by `next`");
        if self.bytes.len() < self.awaited {
            self.bytes.resize(self.awaited, 0);
        } else if self.bytes.len() > KEPT.max(self.awaited) {
            self.bytes.truncate(KEPT.max(self.awaited));
            self.bytes.shrink_to_fit();
        }
        &mut self.bytes[self.end..self.awaited]
    }

    /// One read put so many bytes into the last [`Self::room`], and this came along.
    pub fn came(&mut self, bytes: usize, mut along: Vec<D>) -> Result<(), Unreadable> {
        assert!(bytes <= self.awaited - self.end, "more than there was room for");
        let first = self.end == 0 && bytes > 0;
        self.end += bytes;
        if along.len() > usize::from(first) {
            return Err(Unreadable::Descriptors);
        }
        if first {
            assert!(self.descriptor.is_none(), "at most one waits, and it is this message's");
            self.descriptor = along.pop();
        }
        Ok(())
    }

    /// The message, if all of it has come. `measure` gets its header and says how long all of it is; its error is the end
    /// of the link.
    pub fn next<E: From<Unreadable>>(&mut self, measure: impl FnOnce(&[u8]) -> Result<usize, E>) -> Result<Option<Message<'_, D>>, E> {
        if self.end == self.header && self.awaited == self.header {
            self.awaited = measure(&self.bytes[..self.header])?;
            assert!(self.awaited >= self.header, "a header is a part of its message");
            if self.awaited > self.most {
                return Err(Unreadable::TooLong.into());
            }
        }
        if self.end < self.awaited {
            return Ok(None);
        }
        let length = std::mem::replace(&mut self.awaited, self.header);
        self.end = 0;
        Ok(Some(Message { bytes: &self.bytes[..length], descriptor: self.descriptor.take() }))
    }

    /// Something came that isn't a whole message. At the end of a link, that was cut off.
    pub fn is_partial(&self) -> bool {
        self.end > 0
    }

    /// All its memory, messages that were taken already too: for whoever has to wipe a secret.
    pub fn memory(&mut self) -> &mut [u8] {
        &mut self.bytes
    }
}

/// Of the message that is being read. It may have a secret in it, so its bytes aren't shown, only whether they are the same.
impl<D: std::fmt::Debug> std::fmt::Debug for Incoming<D> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut came = DefaultHasher::new();
        came.write(&self.bytes[..self.end]);
        f.debug_struct("Incoming").field("end", &self.end).field("hash", &came.finish()).field("awaited", &self.awaited).field("descriptor", &self.descriptor).finish_non_exhaustive()
    }
}

/// The bytes that wait to be written.
#[derive(Debug)]
pub struct Outgoing {
    bytes: Vec<u8>,
    start: usize,
    most: usize,
}

impl Outgoing {
    /// `most`: how many may wait.
    pub fn new(most: usize) -> Self {
        Self { bytes: vec![], start: 0, most }
    }
    /// How many more may wait.
    pub fn room(&self) -> usize {
        self.most - self.waiting().len()
    }
    /// Adds all of it, or nothing (`false`) if that would be too much.
    #[must_use]
    pub fn add(&mut self, bytes: &[u8]) -> bool {
        let fits = bytes.len() <= self.room();
        if fits {
            // what was written is thrown away only when it is most of it, so a byte is moved once on average
            if self.start > self.bytes.len() / 2 {
                self.bytes.drain(..self.start);
                self.start = 0;
            }
            self.bytes.extend_from_slice(bytes);
        }
        fits
    }
    pub fn waiting(&self) -> &[u8] {
        &self.bytes[self.start..]
    }
    /// So many of [`Self::waiting`] were written.
    pub fn went(&mut self, bytes: usize) {
        assert!(bytes <= self.waiting().len(), "more than there was");
        self.start += bytes;
        if self.waiting().is_empty() {
            (self.bytes, self.start) = (vec![], 0);
        }
    }
}

/// A socket with both.
#[derive(Debug)]
pub struct Framed {
    socket: OwnedFd,
    incoming: Incoming,
    pub outgoing: Outgoing,
}

impl Framed {
    /// `header` and `longest`: see [`Incoming::new`]. `held`: how many bytes may wait to be written. The socket may come
    /// from elsewhere: it is made not to block ([`crate::sock::prepare`]).
    pub fn new(socket: OwnedFd, header: usize, longest: usize, held: usize) -> io::Result<Self> {
        crate::sock::prepare(&socket)?;
        Ok(Self { socket, incoming: Incoming::new(header, longest), outgoing: Outgoing::new(held) })
    }

    /// Reads once, and says how many bytes. 0: the end. `WouldBlock`: nothing is there. Any other error is the end of the
    /// link. Ask [`Self::next`] after each.
    pub fn fill(&mut self) -> io::Result<usize> {
        let got = crate::sock::receive(&self.socket, self.incoming.room())?;
        self.incoming.came(got.bytes, got.fds).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
        Ok(got.bytes)
    }
    /// See [`Incoming::next`].
    pub fn next<E: From<Unreadable>>(&mut self, measure: impl FnOnce(&[u8]) -> Result<usize, E>) -> Result<Option<Message<'_>>, E> {
        self.incoming.next(measure)
    }
    /// See [`Incoming::is_partial`].
    pub fn is_partial(&self) -> bool {
        self.incoming.is_partial()
    }
    /// Writes what goes now. `true`: that was all.
    pub fn flush(&mut self) -> io::Result<bool> {
        while !self.outgoing.waiting().is_empty() {
            match crate::sock::send(&self.socket, self.outgoing.waiting(), &[]) {
                Ok(n) => self.outgoing.went(n),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(true)
    }
}

impl AsFd for Framed {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.socket.as_fd()
    }
}
