//! Whole messages out of a stream of bytes. What a message is, the caller's `measure` says; how much is held for one
//! link is bounded both ways.
//!
//! **A descriptor belongs to the message that began in the read it came with.** The system says no more about where in
//! the bytes it was: Linux ends a read after its message, macOS begins one there. It is kept while that message comes
//! in, and [`Incoming::claim`] gives it to whoever handles the message. If nobody claims it, it is closed.

use std::io;
use std::ops::Range;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

/// So much is read at once, if nothing larger is awaited.
const CHUNK: usize = 16 * 1024;

/// The bytes that came and aren't a whole message yet. `D`: what comes along with them, closed by dropping it.
#[derive(Debug)]
pub struct Incoming<D = OwnedFd> {
    /// `[start..end]` has come; behind it is room.
    bytes: Vec<u8>,
    start: usize,
    end: usize,
    /// How long the message at `start` is, as far as is known.
    awaited: usize,
    most: usize,
    /// How much of the stream was thrown away before `bytes[0]`.
    gone: u64,
    /// Where in the stream the last message began that was given out.
    began: u64,
    along: Vec<Along<D>>,
}

#[derive(Debug)]
struct Along<D> {
    /// The part of the stream that one read brought.
    read: Range<u64>,
    came: Vec<D>,
}

/// A message is longer than was agreed. The link is of no use any more: nobody knows where the next one begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooLong;

impl<D> Incoming<D> {
    /// `most`: the longest message there is.
    pub fn new(most: usize) -> Self {
        Self { bytes: vec![], start: 0, end: 0, awaited: 0, most, gone: 0, began: 0, along: vec![] }
    }

    /// Room for the next read, never empty. More than a chunk of memory is used only for a message whose length is
    /// known, and given back after it.
    pub fn room(&mut self) -> &mut [u8] {
        self.bytes.copy_within(self.start..self.end, 0);
        self.gone += self.start as u64;
        (self.start, self.end) = (0, self.end - self.start);
        let size = self.awaited.max(self.end + 1).max(CHUNK);
        self.bytes.resize(size, 0);
        if self.bytes.capacity() > 4 * size {
            self.bytes.shrink_to(size);
        }
        &mut self.bytes[self.end..]
    }

    /// One read put so many bytes into the last [`Self::room`], and this came along. Call [`Self::next`] until there is
    /// no more before the next read, or what nobody can claim any more piles up.
    pub fn came(&mut self, bytes: usize, along: Vec<D>) {
        assert!(bytes <= self.bytes.len() - self.end, "more than there was room for");
        let from = self.gone + self.end as u64;
        self.end += bytes;
        if !along.is_empty() {
            self.along.push(Along { read: from..from + bytes as u64, came: along });
        }
    }

    /// The next whole message. `measure` gets all that came of it and says how long it is, once it can. Its error is
    /// the end of the link.
    pub fn next<E: From<TooLong>>(&mut self, measure: impl FnOnce(&[u8]) -> Result<Option<usize>, E>) -> Result<Option<&[u8]>, E> {
        let there = &self.bytes[self.start..self.end];
        let length = if there.is_empty() { None } else { measure(there)? };
        self.awaited = 0;
        let began = self.gone + self.start as u64;
        let whole = length.is_some_and(|n| n <= there.len());
        // of no message that is still to come; and, if none is whole, all of the later reads is inside this one
        self.along.retain(|a| a.read.end > began && (whole || a.read.start <= began));
        match length {
            Some(n) if n > self.most => Err(TooLong.into()),
            None if there.len() >= self.most => Err(TooLong.into()),
            Some(n) if n <= there.len() => {
                assert!(n > 0, "a message of no bytes would never end");
                (self.start, self.began) = (self.start + n, began);
                Ok(Some(&self.bytes[self.start - n..self.start]))
            }
            Some(n) => {
                self.awaited = n;
                Ok(None)
            }
            None => Ok(None),
        }
    }

    /// What came along with the last message that [`Self::next`] gave out. (If two messages of one read want something,
    /// the first gets all of it: nobody can tell.)
    pub fn claim(&mut self) -> Vec<D> {
        self.along.iter_mut().find(|a| a.read.contains(&self.began)).map(|a| std::mem::take(&mut a.came)).unwrap_or_default()
    }

    /// Something came that isn't a whole message. At the end of a link, that was cut off.
    pub fn is_partial(&self) -> bool {
        self.start != self.end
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
    /// `longest`: the longest message. `held`: how many bytes may wait to be written. The socket may come from
    /// elsewhere: it is made not to block ([`crate::sock::prepare`]).
    pub fn new(socket: OwnedFd, longest: usize, held: usize) -> io::Result<Self> {
        crate::sock::prepare(&socket)?;
        Ok(Self { socket, incoming: Incoming::new(longest), outgoing: Outgoing::new(held) })
    }

    /// Reads once, and says how many bytes. 0: the end. `WouldBlock`: nothing is there.
    pub fn fill(&mut self) -> io::Result<usize> {
        let got = crate::sock::receive(&self.socket, self.incoming.room())?;
        self.incoming.came(got.bytes, got.fds);
        Ok(got.bytes)
    }
    /// See [`Incoming::next`].
    pub fn next<E: From<TooLong>>(&mut self, measure: impl FnOnce(&[u8]) -> Result<Option<usize>, E>) -> Result<Option<&[u8]>, E> {
        self.incoming.next(measure)
    }
    /// See [`Incoming::claim`].
    pub fn claim(&mut self) -> Vec<OwnedFd> {
        self.incoming.claim()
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
