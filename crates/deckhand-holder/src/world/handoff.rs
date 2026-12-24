//! One holder hands everything to the next, over a pair of sockets (`deckhand_holder_wire::handoff` has the bytes). Each
//! step has a limit. The giver may be a forked process, so it asks nobody but the kernel who it is that takes.

use std::io::{self, ErrorKind};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::time::Instant;

use deckhand_holder_wire::handoff::{DESCRIPTORS_PER_MESSAGE, GO, Give, TAKE, Took};
use deckhand_holder_wire::secret::wipe;
use deckhand_os::{poll, sock};
use deckhand_trust::kernel::{AuditToken, Peer, name_writers, peer_still, read_named};
use deckhand_trust::{Decision, RawFd};

/// Its end of the pair.
#[derive(Debug)]
pub(super) struct Talk(OwnedFd);

/// The two ends: the giver's and the taker's.
pub(super) fn pair() -> io::Result<(Talk, OwnedFd)> {
    let (giver, taker) = sock::pair()?;
    if !name_writers(giver.as_raw_fd()) {
        return Err(io::Error::last_os_error());
    }
    Ok((Talk(giver), taker))
}

impl Talk {
    /// The taker's end, which it was started with.
    pub fn inherited(socket: OwnedFd) -> io::Result<Self> {
        sock::prepare(&socket)?;
        Ok(Self(socket))
    }
    pub fn number(&self) -> RawFd {
        self.0.as_raw_fd()
    }

    fn ready(&self, write: bool, until: Instant) -> io::Result<()> {
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(ErrorKind::TimedOut.into());
            }
            if !poll::wait(&[poll::Want { name: (), fd: self.0.as_fd(), read: !write, write }], Some(left))?.is_empty() {
                return Ok(());
            }
        }
    }

    fn say(&self, mut bytes: &[u8], until: Instant) -> io::Result<()> {
        while !bytes.is_empty() {
            match sock::send(&self.0, bytes, &[]) {
                Ok(count) => bytes = &bytes[count..],
                Err(e) if e.kind() == ErrorKind::WouldBlock => self.ready(true, until)?,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Exactly so many bytes, and what came with them.
    fn hear(&self, mut into: &mut [u8], until: Instant) -> io::Result<Vec<OwnedFd>> {
        let mut along = vec![];
        while !into.is_empty() {
            match sock::receive(&self.0, into) {
                Ok(got) if got.bytes == 0 => return Err(ErrorKind::UnexpectedEof.into()),
                Ok(got) => {
                    along.extend(got.fds);
                    into = &mut into[got.bytes..];
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => self.ready(false, until)?,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(along)
    }

    // ---- the giver

    /// Who wrote the taker's first words.
    pub fn who_takes(&self, until: Instant) -> io::Result<(Peer, AuditToken)> {
        let (mut words, mut had) = ([0; TAKE.len()], 0);
        let mut who: Option<(Peer, AuditToken)> = None;
        while had < words.len() {
            self.ready(false, until)?;
            let Some((count, peer, token)) = read_named(self.0.as_raw_fd(), &mut words[had..]) else { return Err(io::Error::new(ErrorKind::UnexpectedEof, "it ended, or can't be named")) };
            if who.is_some_and(|(before, _)| peer_still(before, peer) != Decision::Allow) {
                return Err(io::Error::other("two processes wrote it"));
            }
            (who, had) = (Some((peer, token)), had + count);
        }
        if words != TAKE {
            return Err(io::Error::other("it isn't one that takes"));
        }
        who.ok_or(ErrorKind::UnexpectedEof.into())
    }

    pub fn give(&self, state: &[u8], descriptors: &[BorrowedFd<'_>], until: Instant) -> io::Result<()> {
        self.say(&Give { descriptors: descriptors.len(), state: state.len() }.to_bytes(), until)?;
        for some in descriptors.chunks(DESCRIPTORS_PER_MESSAGE) {
            loop {
                match sock::send(&self.0, b"F", some) {
                    Ok(_) => break,
                    Err(e) if e.kind() == ErrorKind::WouldBlock => self.ready(true, until)?,
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(e) => return Err(e),
                }
            }
        }
        self.say(state, until)
    }

    /// What it says when it has everything.
    pub fn took(&self, until: Instant) -> io::Result<Took> {
        let mut words = [0; 16];
        self.hear(&mut words, until)?;
        Took::read(&words).ok_or_else(|| io::Error::other("it says something else than that it took it"))
    }

    pub fn go(&self, until: Instant) -> io::Result<()> {
        self.say(&GO, until)
    }

    // ---- the taker

    pub fn take(&self, until: Instant) -> io::Result<(Taken, Vec<OwnedFd>)> {
        self.say(&TAKE, until)?;
        let mut words = [0; 16];
        self.hear(&mut words, until)?;
        let give = Give::read(&words).ok_or_else(|| io::Error::other("nobody who gives"))?;
        let mut descriptors = Vec::with_capacity(give.descriptors);
        while descriptors.len() < give.descriptors {
            // each byte brings its own, and is read by itself: then none is cut off
            descriptors.extend(self.hear(&mut [0], until)?);
        }
        if descriptors.len() != give.descriptors {
            return Err(io::Error::other("another number of descriptors than was said"));
        }
        // If there is no room for that length, it is an error and not the end of this program. It is used only as the bytes
        // come, and they are never moved: a secret would stay behind where they were
        let mut state = Taken(vec![]);
        state.0.try_reserve_exact(give.state)?;
        while state.0.len() < give.state {
            let had = state.0.len();
            state.0.resize(had + (give.state - had).min(1 << 20), 0);
            if !self.hear(&mut state.0[had..], until)?.is_empty() {
                return Err(io::Error::other("a descriptor that nobody spoke of"));
            }
        }
        Ok((state, descriptors))
    }

    pub fn say_took(&self, took: Took, until: Instant) -> io::Result<()> {
        self.say(&took.to_bytes(), until)
    }

    /// After `DONE`: whether this process may serve. A giver that lives never closes its end, so if that is closed, it is dead,
    /// and nobody else owns what was taken.
    pub fn may_go(&self, until: Instant) -> bool {
        let mut words = [0; GO.len()];
        match self.hear(&mut words, until) {
            Ok(_) => words == GO,
            Err(e) => matches!(e.kind(), ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset | ErrorKind::BrokenPipe),
        }
    }
}

/// A state's bytes. There can be a secret in them.
pub(super) struct Taken(pub Vec<u8>);

impl Drop for Taken {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}
