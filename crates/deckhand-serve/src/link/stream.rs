//! What carries a link's bytes. A new kind of it is a line in this file, and has to say how each of these is done.

use std::{
    io,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
};

use deckhand_os::{fd, sock};

/// Both ways. Neither end waits.
#[derive(Debug)]
pub enum ByteStream {
    /// `core.sock`'s, or one half of a pair that the network edge has the other one of.
    Socket(OwnedFd),
    Pipes {
        read: OwnedFd,
        /// `None`: nothing more is said.
        write: Option<OwnedFd>,
    },
}

impl ByteStream {
    pub fn socket(socket: OwnedFd) -> io::Result<Self> {
        sock::prepare(&socket)?;
        Ok(Self::Socket(socket))
    }
    pub fn pipes(read: OwnedFd, write: OwnedFd) -> io::Result<Self> {
        for end in [&read, &write] {
            fd::keep(end)?;
            fd::dont_block(end)?;
        }
        Ok(Self::Pipes { read, write: Some(write) })
    }

    /// 0: the other end is closed. (Nobody has a reason to send descriptors along. They are closed.)
    pub(super) fn read(&self, into: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Socket(socket) => sock::receive(socket, into).map(|got| got.bytes),
            Self::Pipes { read, .. } => Ok(rustix::io::read(read, into)?),
        }
    }
    pub(super) fn write(&self, bytes: &[u8]) -> io::Result<usize> {
        match self {
            Self::Socket(socket) => sock::send(socket, bytes, &[]),
            Self::Pipes { write: Some(write), .. } => Ok(rustix::io::write(write, bytes)?),
            Self::Pipes { write: None, .. } => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }
    /// The other end reads what was written, and then the end. It can still be read from, and on macOS they can still see who
    /// this was: nobody could once it is closed.
    pub(super) fn say_no_more(&mut self) {
        match self {
            // (an error: it is closed already)
            Self::Socket(socket) => drop(rustix::net::shutdown(socket, rustix::net::Shutdown::Write)),
            Self::Pipes { write, .. } => *write = None,
        }
    }
    pub(super) fn reads(&self) -> BorrowedFd<'_> {
        match self {
            Self::Socket(socket) => socket.as_fd(),
            Self::Pipes { read, .. } => read.as_fd(),
        }
    }
    pub(super) fn writes(&self) -> Option<BorrowedFd<'_>> {
        match self {
            Self::Socket(socket) => Some(socket.as_fd()),
            Self::Pipes { write, .. } => write.as_ref().map(|write| write.as_fd()),
        }
    }
}
