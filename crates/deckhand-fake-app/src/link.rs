//! The connection to the core: whole lines both ways, and the hello. After the welcome the lines are those of
//! `docs/TAB-PROTOCOL.md`.

use std::{
    io::{self, ErrorKind, Read, Write},
    os::unix::net::UnixStream,
    sync::{Mutex, PoisonError},
    time::Duration,
};

use deckhand_protocol::{
    frame::split_line,
    hello::{AppHello, Client, Hello, Welcome, write_hello},
    limits::{FRAME_BYTES_MAX, JSON_BYTES_MAX},
    message::{CoreMessage, FromCore, read_core},
    text::Secret,
    version::PROTOCOL,
};

use crate::end;

/// The longest line it reads: the largest event of `app.input`, with room for what Deckhand puts around it. The params of
/// `app.call` are smaller. A longer one ends it, since it can't find the next.
pub const LINE_BYTES_MAX: u32 = JSON_BYTES_MAX as u32 + 4096;
/// How long the core may read nothing while a line waits for it. (Up to twice this: a line of which a part went out has the
/// time once more.)
const WRITE_AT_MOST: Duration = Duration::from_secs(5);

/// Whoever writes holds it for a whole line, so none ends up within another.
pub struct Writer(Mutex<UnixStream>);

impl Writer {
    /// A line that is cut off can't be taken back, and no other can follow it: then it ends.
    pub fn line(&self, line: &str) {
        assert!(line.len() <= FRAME_BYTES_MAX as usize && !line.contains('\n'), "one line, as long as the core takes");
        let mut socket = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match socket.write_all(format!("{line}\n").as_bytes()) {
            Ok(()) => {}
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => end(1, "fake-app: the core reads nothing: exiting"),
            Err(_) => closed(),
        }
    }
}

/// The lines that come, each once it is there whole.
pub struct Lines {
    socket: UnixStream,
    /// What came and wasn't given out yet. More than one line can come at once, the first ones right behind the welcome.
    unread: Vec<u8>,
}

/// Why there is no next line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoLine {
    /// Whatever came of a last line without its end is no line.
    Closed,
    TooLong,
}

impl Lines {
    pub fn next(&mut self) -> Result<Vec<u8>, NoLine> {
        let mut chunk = [0; 64 << 10];
        loop {
            if let Some((line, took)) = split_line(&self.unread, LINE_BYTES_MAX).map_err(|_| NoLine::TooLong)? {
                let line = line.to_vec();
                self.unread.drain(..took);
                return Ok(line);
            }
            match self.socket.read(&mut chunk) {
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Ok(0) | Err(_) => return Err(NoLine::Closed),
                Ok(n) => self.unread.extend_from_slice(&chunk[..n]),
            }
        }
    }
}

pub fn closed() -> ! {
    end(0, "socket closed: exiting")
}

pub fn connect(path: &str) -> io::Result<(Writer, Lines)> {
    let socket = UnixStream::connect(path)?;
    socket.set_write_timeout(Some(WRITE_AT_MOST))?;
    Ok((Writer(Mutex::new(socket.try_clone()?)), Lines { socket, unread: vec![] }))
}

/// Says who it is. The first line has to be the welcome, and nothing is read before it. An error says why it isn't let in.
pub fn hello(writer: &Writer, lines: &mut Lines, token: String) -> Result<Welcome, String> {
    let hello = Hello { protocol: PROTOCOL, client: Client::App(AppHello { token: Secret::new(token) }), version: None, resume: None };
    writer.line(std::str::from_utf8(&write_hello(&hello)).expect("JSON is text"));
    let line = lines.next().map_err(|why| match why {
        NoLine::Closed => "no hello reply",
        NoLine::TooLong => "the hello reply is too long",
    })?;
    // (what the line says is left out: a welcome has the tab's key in it)
    match read_core(&line) {
        Ok(FromCore::Message(CoreMessage::Welcome(welcome))) => Ok(welcome),
        Ok(FromCore::Message(CoreMessage::Refused(refused))) => Err(format!("hello refused: {} ({})", refused.refusal.message(), refused.refusal.code())),
        Ok(_) => Err("a line before the hello reply".into()),
        Err(why) => Err(format!("a line before the hello reply, or a reply that can't be read: {why}")),
    }
}
