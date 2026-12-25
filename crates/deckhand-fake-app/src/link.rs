//! The connection to the core: whole lines both ways, and the hello.

use std::{
    io::{self, ErrorKind, Read, Write},
    os::{fd::AsRawFd, unix::net::UnixStream},
    process,
    sync::Mutex,
    time::Duration,
};

use deckhand_protocol::{
    bridge::{Message, VERSION},
    frame::split_line,
    limits::APP_LINE_BYTES_MAX,
};
use serde_json::{Value, json};

use crate::{end, engine::lock};

/// How long the core may read nothing while a line waits for it. (Up to twice this: a line of which a part went out has the
/// time once more.)
const WRITE_AT_MOST: Duration = Duration::from_secs(5);
const HELLO: &str = "1";

/// Whoever writes holds it for a whole line, so none ends up within another.
pub struct Writer(Mutex<UnixStream>);

impl Writer {
    /// A line that is cut off can't be taken back, and no other can follow it: then it ends.
    pub fn line(&self, line: &str) {
        assert!(line.len() <= APP_LINE_BYTES_MAX as usize && !line.contains('\n'), "one line, as long as the core takes");
        match lock(&self.0).write_all(format!("{line}\n").as_bytes()) {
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
    /// It can't find the next one behind it.
    TooLong,
}

impl Lines {
    /// While somebody else holds `awake` it reads nothing, not a byte.
    pub fn next(&mut self, awake: &Mutex<()>) -> Result<Vec<u8>, NoLine> {
        let mut chunk = [0; 64 << 10];
        loop {
            if let Some((line, took)) = split_line(&self.unread, APP_LINE_BYTES_MAX).map_err(|_| NoLine::TooLong)? {
                let line = line.to_vec();
                self.unread.drain(..took);
                return Ok(line);
            }
            self.wait();
            let _awake = lock(awake);
            match self.socket.read(&mut chunk) {
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Ok(0) | Err(_) => return Err(NoLine::Closed),
                Ok(n) => self.unread.extend_from_slice(&chunk[..n]),
            }
        }
    }
    /// Until there is something to read, or the end. It leaves it there.
    fn wait(&self) {
        let mut socket = libc::pollfd { fd: self.socket.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: it is given the one place that it is told of, which lives until it returns.
        while unsafe { libc::poll(&mut socket, 1, -1) } < 1 {}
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

/// What the answer to its hello tells it.
pub struct Welcome {
    pub tab: u64,
    /// Where it gets its surfaces, by which key, and on which graphics device. The name is empty where the window has none.
    pub service: String,
    pub key: String,
    pub device: u64,
    /// The screen that the tab is on.
    pub fps: u32,
    pub scale: f64,
}

/// Says who it is. The first line has to be the answer. An error says why it isn't let in.
pub fn hello(writer: &Writer, lines: &mut Lines, token: &str) -> Result<Welcome, String> {
    writer.line(&json!({ "id": HELLO, "v": VERSION, "type": "hello", "token": token, "app": "fake", "pid": process::id() }).to_string());
    let line = lines.next(&Mutex::new(())).map_err(|why| match why {
        NoLine::Closed => "no hello reply",
        NoLine::TooLong => "the hello reply is too long",
    })?;
    // (what the line says is left out: the answer has the tab's key in it)
    let reply = Message::read(&line).map_err(|why| format!("a line before the hello reply, or a reply that can't be read: {why}"))?;
    if (&*reply.kind, reply.id.as_deref()) != ("result", Some(HELLO)) {
        return Err("a line before the hello reply".into());
    }
    let result: Value = reply.field("result").unwrap_or_default();
    if result["ok"] != true {
        return Err(format!("hello refused: {} ({})", result["error"].as_str().unwrap_or("no reason"), result["code"].as_str().unwrap_or("no code")));
    }
    let Value::Object(_) = result["data"] else { return Err("the hello reply says nothing".into()) };
    let (data, frames, display) = (&result["data"], &result["data"]["frames"], &result["data"]["display"]);
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    Ok(Welcome {
        tab: data["tab_id"].as_u64().ok_or("the hello reply names no tab")?,
        service: text(&frames["service"]),
        key: text(&frames["key"]),
        device: frames["device"].as_u64().unwrap_or_default(),
        fps: display["fps"].as_u64().map(|fps| fps as u32).filter(|fps| *fps > 0).unwrap_or(60),
        scale: display["scale"].as_f64().filter(|scale| *scale > 0.0).unwrap_or(1.0),
    })
}
