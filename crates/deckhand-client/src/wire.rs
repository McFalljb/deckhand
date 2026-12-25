//! The bytes of one link: frames (`deckhand_protocol::frame`) over a Unix socket. Nobody else in here knows how bytes become
//! messages.

use std::{
    io::ErrorKind,
    os::fd::{AsFd, OwnedFd},
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use deckhand_os::sock;
use deckhand_protocol::{
    frame::{BadFrame, Frame},
    limits::FRAME_BYTES_MAX,
};

use crate::{Why, stop::Stops};

/// So much is read at once.
const PIECE: usize = 64 << 10;
/// So much memory is kept for what comes next.
const KEPT: usize = 128 << 10;
/// Between two tries to be let in, while many others wait there, too.
const LET_IN_PAUSE: Duration = Duration::from_millis(10);
/// macOS says of a core that so many wait for that nobody listens there. So it is asked again so many times.
const REFUSED_TRIES: u32 = if cfg!(target_os = "macos") { 5 } else { 0 };

pub(crate) struct Wire {
    socket: OwnedFd,
    stops: Arc<Stops>,
    /// How often something was read from it.
    pub reads: u64,
    came: Vec<u8>,
    /// What was read of it ends here.
    start: usize,
    piece: Vec<u8>,
}

impl Wire {
    pub fn connect(path: &Path, stops: &Arc<Stops>, until: Instant) -> Result<Self, Why> {
        let mut refused = 0;
        loop {
            stops.left(until)?;
            match sock::connect(path) {
                Ok(socket) => return Ok(Self { socket, stops: stops.clone(), reads: 0, came: vec![], start: 0, piece: vec![0; PIECE] }),
                Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                Err(e) if e.kind() == ErrorKind::ConnectionRefused && refused != REFUSED_TRIES => refused += 1,
                Err(e) => return Err(Why::NotThere(format!("{}: {e}", path.display()))),
            }
            stops.pause(LET_IN_PAUSE, until)?;
        }
    }

    /// Sends all of it. **After an error the core has no whole message of it,** and nothing more may be sent on this link: the
    /// core would take that for the rest.
    pub fn send(&mut self, messages: &[&[u8]], until: Instant) -> Result<(), Why> {
        let mut bytes = vec![];
        messages.iter().for_each(|message| Frame::Message(message).write(&mut bytes));
        let mut rest = &bytes[..];
        while !rest.is_empty() {
            match sock::send(&self.socket, rest, &[]) {
                Ok(sent) => rest = &rest[sent..],
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    // (the core may be waiting for us to read, before it reads itself)
                    let has_room = self.came.len() - self.start <= FRAME_BYTES_MAX as usize;
                    if self.stops.wait(Some((self.socket.as_fd(), has_room, true)), until)? {
                        self.read()?;
                    }
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => return Err(Why::Lost),
            }
        }
        Ok(())
    }

    /// The next frame. The time is looked at before each and before each part of one, so a core that never stops sending can't
    /// go beyond it. Without a time: only what has come, and nothing is waited for.
    pub fn next(&mut self, until: Option<Instant>) -> Result<Frame<'_>, Why> {
        let bad = |bad: BadFrame| match bad {
            BadFrame::TooLarge => Why::Nonsense("a message that is larger than any may be".into()),
            BadFrame::WrongChannel | BadFrame::Malformed => Why::Nonsense("bytes that aren't a message".into()),
        };
        // (only the head of the frame is looked at until all of it is here, so a long one costs no more for its length)
        let length = loop {
            until.map(|until| self.stops.left(until)).transpose()?;
            if let Some((_, length)) = Frame::split(&self.came[self.start..], FRAME_BYTES_MAX).map_err(bad)? {
                break length;
            }
            if !self.read()? {
                self.stops.wait(Some((self.socket.as_fd(), true, false)), until.ok_or(Why::Late)?)?;
            }
        };
        let start = self.start;
        self.start += length;
        let frame = Frame::split(&self.came[start..], FRAME_BYTES_MAX).map_err(bad)?;
        Ok(frame.expect("just seen").0)
    }

    /// Takes in what is there. `false`: nothing is.
    fn read(&mut self) -> Result<bool, Why> {
        if self.start > 0 {
            self.came.drain(..self.start);
            self.start = 0;
            if self.came.len() < KEPT {
                self.came.shrink_to(KEPT);
            }
        }
        match sock::receive(&self.socket, &mut self.piece) {
            Ok(it) if it.bytes == 0 => Err(Why::Lost),
            Ok(it) => {
                self.reads += 1;
                self.came.extend_from_slice(&self.piece[..it.bytes]);
                Ok(true)
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => Ok(false),
            Err(_) => Err(Why::Lost),
        }
    }
}
