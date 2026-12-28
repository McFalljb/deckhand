//! One binary WebSocket message is one frame of the normal core link, including channel frames.
//! A non-blocking socket pair gives the writer exactly the same bounds and scheduling as core.sock.

use super::{Bridge, api::Action, http::WAIT};
use crate::link::ByteStream;
use deckhand_os::sock;
use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    frame::{Frame, HEADER_BYTES},
    hello::{Client, FirstMessage, Refused, read_hello},
    limits::{FRAME_BYTES_MAX, HELLO_BYTES_MAX},
    message::{CoreMessage, write},
    text::Secret,
    version::PROTOCOL,
};
use std::{
    io::{self, Read, Write},
    os::fd::OwnedFd,
    time::Duration,
};
use tokio::{
    io::{Interest, unix::AsyncFd},
    net::TcpStream,
    time::{Instant, interval, timeout},
};
use tokio_tungstenite::tungstenite::{
    Error, Message, WebSocket,
    protocol::{CloseFrame, Role, WebSocketConfig},
};

// Use tungstenite directly: the async wrapper doesn't expose set_config. Grow both bounds only
// after authentication, without losing read-ahead (even another frame beside the hello).
struct Socket(TcpStream);
impl Read for Socket {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        self.0.try_read(bytes)
    }
}
impl Write for Socket {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.try_write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

type Ws = WebSocket<Socket>;
const MESSAGE_MAX: usize = FRAME_BYTES_MAX as usize + HEADER_BYTES;

async fn send(ws: &mut Ws, what: Message) -> Result<(), Error> {
    let mut result = ws.send(what);
    while matches!(&result, Err(Error::Io(e)) if e.kind() == io::ErrorKind::WouldBlock) {
        ws.get_ref().0.writable().await?;
        result = ws.flush();
    }
    result
}
async fn receive(ws: &mut Ws) -> Option<Message> {
    loop {
        match ws.read() {
            Ok(Message::Close(_)) => {
                let _ = ws.flush();
                return None;
            }
            Ok(message) => return Some(message),
            Err(Error::Io(e)) if e.kind() == io::ErrorKind::WouldBlock => ws.get_ref().0.readable().await.ok()?,
            Err(_) => return None,
        }
    }
}
fn refusal(why: Refused) -> Message {
    let mut frame = vec![];
    Frame::Message(&write(&CoreMessage::Refused(why))).write(&mut frame);
    Message::binary(frame)
}
type CoreLink = AsyncFd<OwnedFd>;

async fn write_all(core: &CoreLink, mut bytes: &[u8]) -> io::Result<()> {
    while !bytes.is_empty() {
        let n = core.async_io(Interest::WRITABLE, |fd| sock::send(fd, bytes, &[])).await?;
        if n == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        bytes = &bytes[n..];
    }
    Ok(())
}
async fn read_exact(core: &CoreLink, mut bytes: &mut [u8]) -> Option<()> {
    while !bytes.is_empty() {
        let n = core.async_io(Interest::READABLE, |fd| sock::receive(fd, bytes)).await.ok()?.bytes;
        if n == 0 {
            return None;
        }
        bytes = &mut bytes[n..];
    }
    Some(())
}

async fn hello(ws: &mut Ws, bridge: &Bridge, cookie: Secret) -> Option<CoreLink> {
    let bytes = loop {
        match receive(ws).await? {
            Message::Binary(bytes) => break bytes,
            Message::Ping(_) | Message::Pong(_) => tokio::task::yield_now().await,
            _ => return None,
        }
    };
    let (Frame::Message(first), used) = Frame::split(&bytes, HELLO_BYTES_MAX).ok()?? else { return None };
    if used != bytes.len() {
        return None;
    }
    let key = match read_hello(first) {
        FirstMessage::Hello { hello, .. } => match hello.client {
            Client::Browser(browser) => browser.key,
            _ => Secret::new(""),
        },
        FirstMessage::Refuse(why) => {
            let _ = send(ws, refusal(why)).await;
            return None;
        }
        _ => return None,
    };
    let (here, there) = sock::pair().ok()?;
    // SAFETY: register takes ownership of this fresh OwnedFd. It is never replaced or closed separately.
    let here = unsafe { AsyncFd::register(here) }.ok()?;
    let stream = ByteStream::Socket(there);
    let status = bridge.ask(cookie, Action::Connect { key, stream }).await.status;
    if status != 200 {
        // The v2 page reads the refusal; older pages use close code 4401 to forget the key.
        let (why, close) = match status {
            403 => (Refusal::new(ErrorCode::NotAccepting, "This browser isn't paired with this Deckhand."), Some(CloseFrame { code: 4401.into(), reason: "Not this browser's key".into() })),
            // The listener can retire before the writer sees Connect. Preserve its stop reason.
            503 => (bridge.stop.borrow().clone().unwrap_or_else(super::switched_off), None),
            _ => return None,
        };
        send(ws, refusal(Refused { protocol: PROTOCOL, refusal: why })).await.ok()?;
        let _ = send(ws, Message::Close(close)).await;
        return None;
    }
    write_all(&here, &bytes).await.ok()?;
    ws.set_config(|config| {
        config.max_frame_size = Some(MESSAGE_MAX);
        config.max_message_size = Some(MESSAGE_MAX);
    });
    Some(here)
}

async fn outgoing(core: &CoreLink) -> Option<Message> {
    let mut header = [0; HEADER_BYTES];
    read_exact(core, &mut header).await?;
    let size = u32::from_le_bytes(header[5..].try_into().unwrap());
    if size > FRAME_BYTES_MAX {
        return None;
    }
    let mut frame = vec![0; HEADER_BYTES + size as usize];
    frame[..HEADER_BYTES].copy_from_slice(&header);
    read_exact(core, &mut frame[HEADER_BYTES..]).await?;
    Some(Message::binary(frame))
}

pub(super) async fn run(socket: TcpStream, early: Vec<u8>, mut bridge: Bridge, cookie: Secret) {
    let first = Some(HELLO_BYTES_MAX as usize + HEADER_BYTES);
    let config = WebSocketConfig::default().max_message_size(first).max_frame_size(first).max_write_buffer_size(MESSAGE_MAX + 1024).write_buffer_size(0);
    let _ = socket.set_nodelay(true);
    let mut ws = WebSocket::from_partially_read(Socket(socket), early, Role::Server, Some(config));
    let Ok(Some(core)) = timeout(WAIT, hello(&mut ws, &bridge, cookie)).await else { return };
    let mut last = Instant::now();
    let mut ping = interval(Duration::from_secs(30));
    ping.tick().await;
    loop {
        // Keep this future across incoming frames: read_exact can have consumed part of a header.
        let next = outgoing(&core);
        tokio::pin!(next);
        loop {
            tokio::select! {
                _ = bridge.stop.changed() => {
                    let why = bridge.stop.borrow().clone();
                    if let Some(why) = why { let _ = send(&mut ws, refusal(Refused { protocol: PROTOCOL, refusal: why })).await; }
                    return;
                },
                msg = receive(&mut ws) => {
                    last = Instant::now();
                    match msg {
                        Some(Message::Binary(bytes)) if matches!(Frame::split(&bytes, FRAME_BYTES_MAX), Ok(Some((_, n))) if n == bytes.len()) => {
                            if !matches!(timeout(WAIT, write_all(&core, &bytes)).await, Ok(Ok(()))) { return; }
                        }
                        Some(Message::Ping(_) | Message::Pong(_)) => tokio::task::yield_now().await,
                        _ => return,
                    }
                },
                _ = ping.tick() => {
                    if last.elapsed() >= Duration::from_secs(90) || !matches!(timeout(WAIT, send(&mut ws, Message::Ping(Default::default()))).await, Ok(Ok(()))) { return; }
                },
                frame = &mut next => {
                    let Some(frame) = frame else { return };
                    if !matches!(timeout(WAIT, send(&mut ws, frame)).await, Ok(Ok(()))) { return; }
                    break;
                },
            }
        }
    }
}
