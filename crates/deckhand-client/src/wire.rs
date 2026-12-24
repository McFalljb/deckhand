//! The bytes of one link: frames (`deckhand_protocol::frame`) over a Unix socket. Nobody else in here knows how bytes become
//! messages.

use std::{
    io::{self, ErrorKind},
    os::fd::{AsFd, OwnedFd},
    path::Path,
    time::{Duration, Instant},
};

use deckhand_os::{
    poll::{self, Want},
    sock,
};
use deckhand_protocol::{
    frame::{BadFrame, Frame},
    limits::FRAME_BYTES_MAX,
};

use crate::Why;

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
    came: Vec<u8>,
    /// What was read of it ends here.
    start: usize,
    piece: Vec<u8>,
}

impl Wire {
    pub fn connect(path: &Path, until: Instant) -> Result<Self, Why> {
        let mut refused = 0;
        loop {
            match sock::connect(path) {
                Ok(socket) => return Ok(Self { socket, came: vec![], start: 0, piece: vec![0; PIECE] }),
                Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                Err(e) if e.kind() == ErrorKind::ConnectionRefused && refused != REFUSED_TRIES => refused += 1,
                Err(e) => return Err(Why::NotThere(format!("{}: {e}", path.display()))),
            }
            if Instant::now() + LET_IN_PAUSE > until {
                return Err(Why::Late);
            }
            pause(LET_IN_PAUSE);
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
                    if self.waits(has_room, true, until)? {
                        self.read()?;
                    }
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => return Err(Why::Lost),
            }
        }
        Ok(())
    }

    /// The next frame. What has already come is given out whatever the time is.
    pub fn next(&mut self, until: Instant) -> Result<Frame<'_>, Why> {
        let bad = |bad: BadFrame| match bad {
            BadFrame::TooLarge => Why::Nonsense("a message that is larger than any may be".into()),
            BadFrame::WrongChannel | BadFrame::Malformed => Why::Nonsense("bytes that aren't a message".into()),
        };
        // (only the head of the frame is looked at until all of it is here, so a long one costs no more for its length)
        let length = loop {
            if let Some((_, length)) = Frame::split(&self.came[self.start..], FRAME_BYTES_MAX).map_err(bad)? {
                break length;
            }
            if !self.read()? {
                self.waits(true, false, until)?;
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
                self.came.extend_from_slice(&self.piece[..it.bytes]);
                Ok(true)
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => Ok(false),
            Err(_) => Err(Why::Lost),
        }
    }
    /// Until there is something to read, or room to write. Whether there is something to read.
    fn waits(&self, read: bool, write: bool, until: Instant) -> Result<bool, Why> {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Why::Late);
        }
        let ready = poll::wait(&[Want { name: (), fd: self.socket.as_fd(), read, write }], Some(left)).map_err(|_: io::Error| Why::Lost)?;
        Ok(ready.iter().any(|ready| ready.read))
    }
}

pub(crate) fn pause(time: Duration) {
    let _ = poll::wait::<()>(&[], Some(time)); // (a signal ends it early, which does no harm)
}
