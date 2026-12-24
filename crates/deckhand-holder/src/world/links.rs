//! The connections: who may connect, whose words count, and what comes along with them.

use std::collections::BTreeMap;
use std::io::{self, ErrorKind};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

use deckhand_holder_wire::io::{Accept, LinkId, Read, Write};
use deckhand_os::sock;
use deckhand_trust::kernel::{Peer, peer_allowed, peer_read_token};
use deckhand_trust::{AuditToken, Decision, own_uid};
use rustix::fs::FileType;

/// A descriptor that came over a link. Dropping it closes it.
#[derive(Debug)]
pub(crate) struct Sent(OwnedFd);

#[derive(Debug)]
struct Link {
    socket: OwnedFd,
    /// Who it was when it was let in, before a byte was read.
    peer: Peer,
    #[cfg_attr(target_os = "linux", expect(dead_code, reason = "Linux has no window to check"))]
    token: AuditToken,
}

#[derive(Debug)]
pub(super) struct Links {
    /// `None`: nobody can come any more.
    listener: Option<OwnedFd>,
    path: PathBuf,
    all: BTreeMap<LinkId, Link>,
    last: u64,
    /// The holder's own. Only with the holder is it closed.
    own_lock: OwnedFd,
    /// The one that a core gave it.
    lock: Option<OwnedFd>,
}

impl Links {
    pub fn new(listener: OwnedFd, path: &Path, own_lock: OwnedFd) -> io::Result<Self> {
        #[cfg(target_os = "linux")]
        sock::name_writers(&listener)?;
        Ok(Self { listener: Some(listener), path: path.to_owned(), all: BTreeMap::new(), last: 0, own_lock, lock: None })
    }

    pub fn listener(&self) -> Option<BorrowedFd<'_>> {
        self.listener.as_ref().map(AsFd::as_fd)
    }
    pub fn socket(&self, link: LinkId) -> Option<BorrowedFd<'_>> {
        self.all.get(&link).map(|l| l.socket.as_fd())
    }

    pub fn accept(&mut self) -> Accept {
        let Some(listener) = &self.listener else { return Accept::Nobody };
        let socket = loop {
            match sock::accept(listener) {
                Ok(socket) => break socket,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Accept::Nobody,
                Err(e) if matches!(e.raw_os_error(), Some(libc::EMFILE | libc::ENFILE | libc::ENOBUFS | libc::ENOMEM)) => return Accept::NoRoom,
                Err(_) => return Accept::TurnedAway("it left again at once"),
            }
        };
        let (peer, token) = peer_read_token(socket.as_raw_fd());
        match peer_allowed(own_uid(), peer) {
            Decision::Allow => {}
            Decision::OtherUser => return Accept::TurnedAway("another user"),
            _ => return Accept::TurnedAway("the system doesn't say who it is"),
        }
        self.last += 1;
        self.all.insert(LinkId(self.last), Link { socket, peer, token });
        Accept::Link(LinkId(self.last))
    }

    pub fn read(&self, link: LinkId, into: &mut [u8], along: &mut Vec<Sent>) -> Read {
        let Some(link) = self.all.get(&link) else { return Read::End };
        let got = loop {
            match sock::receive(&link.socket, into) {
                Ok(got) => break got,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Read::Nothing,
                Err(_) => return Read::End,
            }
        };
        if got.bytes == 0 {
            return Read::End;
        }
        if !link.wrote(&got) {
            return Read::Stranger;
        }
        along.extend(got.fds.into_iter().map(Sent));
        Read::Bytes(got.bytes)
    }

    pub fn write(&self, link: LinkId, bytes: &[u8], with_lock: bool) -> Write {
        let Some(link) = self.all.get(&link) else { return Write::Gone };
        let along: Vec<_> = self.lock.as_ref().filter(|_| with_lock).map(AsFd::as_fd).into_iter().collect();
        loop {
            return match sock::send(&link.socket, bytes, &along) {
                Ok(count) => Write::Took(count),
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == ErrorKind::WouldBlock => Write::Took(0),
                Err(_) => Write::Gone,
            };
        }
    }

    pub fn close(&mut self, link: LinkId) {
        self.all.remove(&link);
    }

    pub fn own_lock(&self) -> BorrowedFd<'_> {
        self.own_lock.as_fd()
    }
    /// `false`: that can't be one, and nothing has changed.
    pub fn keep_lock(&mut self, lock: Sent) -> bool {
        let is_file = rustix::fs::fstat(&lock.0).is_ok_and(|about| FileType::from_raw_mode(about.st_mode) == FileType::RegularFile);
        if is_file {
            self.lock = Some(lock.0);
        }
        is_file
    }
    pub fn take_over_lock(&mut self, lock: OwnedFd) {
        self.lock = Some(lock);
    }
    pub fn lock(&self) -> Option<BorrowedFd<'_>> {
        self.lock.as_ref().map(AsFd::as_fd)
    }

    pub fn stop_listening(&mut self) {
        if self.listener.take().is_some() {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    /// Who is at the other end, if it is still who was let in. macOS only: there a program's code can be checked.
    #[cfg(target_os = "macos")]
    pub fn still_there(&self, link: LinkId) -> Option<AuditToken> {
        let link = self.all.get(&link)?;
        link.is_still_it().then_some(link.token)
    }
}

impl Link {
    /// The system named the writer together with the bytes.
    #[cfg(target_os = "linux")]
    fn wrote(&self, got: &sock::Received) -> bool {
        got.writer == Some(sock::Writer { pid: self.peer.pid, user: self.peer.euid })
    }
    /// The system only knows who used the other end last. If that is who was let in, it was that one, or one that it shares
    /// its end with and that wrote just before; who has a core's end can do all that the core can anyway. If nobody can be
    /// named, the last one is gone, and nobody knows who it was.
    #[cfg(target_os = "macos")]
    fn wrote(&self, _got: &sock::Received) -> bool {
        self.is_still_it()
    }
    #[cfg(target_os = "macos")]
    fn is_still_it(&self) -> bool {
        deckhand_trust::peer_still(self.peer, deckhand_trust::peer_read(self.socket.as_raw_fd())) == Decision::Allow
    }
}
