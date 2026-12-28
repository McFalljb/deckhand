//! The one ordered view stream. Its queue, compression and flow control are independent of control.

use super::{
    Link, Waker,
    quic::{Stream, bad},
};
use deckhand_core::engine::outbox::Sending;
use deckhand_protocol::{
    frame::{Frame, HEADER_BYTES},
    limits::{CHUNK_BYTES_MAX, FRAME_BYTES_MAX, VIEWS_BYTES_MAX},
    message::{CoreMessage, FromCore, read_core},
    stream::{Incoming, pieces},
    view::ViewRev,
};
use std::io;
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    sync::mpsc,
};
use zstd::stream::raw::{DParameter, Decoder, Operation};

pub(super) enum View {
    Message(Box<CoreMessage>, usize),
    Large(ViewRev, Vec<u8>),
    Broken,
}

// Each protocol frame is one zstd frame. No length word from the peer is used to allocate.
// The wire budget allows for incompressible data and framing, separately from the decoded bound.
async fn write(pipe: &mut (impl AsyncWrite + Unpin), frame: Frame<'_>) -> io::Result<()> {
    let mut wire = vec![];
    frame.write(&mut wire);
    pipe.write_all(&zstd::bulk::compress(&wire, 1)?).await
}

// An open may fail before the peer sees a stream, so it cannot know to resubscribe.
// Keep this same unsent header and its place in the bounded queue. Cancellation by
// control or revocation drops this future, including an outstanding open or backoff.
async fn open(link: &Link) -> io::Result<super::quic::Pipe> {
    let mut delay = super::PROBE_BACKOFF_MIN;
    let mut monitor = link.monitor();
    loop {
        match link.open(Stream::Views).await {
            Ok(pipe) => return Ok(pipe),
            Err(error) => {
                let ended = async { while monitor.changed().await.is_some() {} };
                if !link.is_alive() || tokio::time::timeout(delay, ended).await.is_ok() {
                    return Err(error);
                }
                delay = (2 * delay).min(super::records::FULL_RETRY_WAIT);
            }
        }
    }
}

pub(super) async fn send(link: &Link, mut queue: mpsc::Receiver<Sending>, wake: &Option<Waker>) -> io::Result<()> {
    let mut pipe = None;
    loop {
        // The other end drops its read half on damage. Discard the tail of that transfer,
        // and start the next message on a fresh pipe, never with an orphaned piece.
        let next = if let Some(ref mut active) = pipe {
            tokio::select! {
                biased;
                _ = AsyncReadExt::read_u8(active) => {pipe = None; continue;}
                item = queue.recv() => item,
            }
        } else {
            queue.recv().await
        };
        let Some(next) = next else { return Ok(()) };
        if let Some(waker) = wake {
            waker.wake();
        }
        if pipe.is_none() {
            if !matches!(next, Sending::Message(_)) {
                continue;
            }
            pipe = Some(open(link).await?);
        }
        if send_one(pipe.as_mut().expect("open"), &next).await.is_err() {
            pipe = None;
            if matches!(next, Sending::Message(_)) {
                let mut fresh = open(link).await?;
                if send_one(&mut fresh, &next).await.is_ok() {
                    pipe = Some(fresh);
                }
            }
        }
    }
}

async fn send_one(pipe: &mut (impl AsyncWrite + Unpin), next: &Sending) -> io::Result<()> {
    match next {
        Sending::Message(bytes) => write(pipe, Frame::Message(bytes)).await?,
        Sending::Stream(channel, bytes) => {
            if bytes.len() as u64 > VIEWS_BYTES_MAX {
                return Err(bad());
            }
            for (offset, bytes) in pieces(bytes) {
                write(pipe, Frame::Data { channel: *channel, offset, bytes }).await?;
                tokio::task::yield_now().await;
            }
            write(pipe, Frame::Close { channel: *channel }).await?;
        }
        Sending::Frame(_) => unreachable!("only views"),
    }
    pipe.flush().await
}

async fn unpack(pipe: &mut BufReader<impl AsyncRead + Unpin>, max: u32, budget: &mut usize) -> io::Result<Vec<u8>> {
    let mut decoder = Decoder::new()?;
    decoder.set_parameter(DParameter::WindowLogMax(23))?;
    let mut wire = Vec::new();
    let mut part = vec![0; 32 << 10];
    loop {
        let bytes = pipe.fill_buf().await?;
        if bytes.is_empty() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let step = decoder.run_on_buffers(bytes, &mut part)?;
        *budget = budget.checked_sub(step.bytes_read).ok_or_else(bad)?;
        if wire.len() + step.bytes_written > max as usize + HEADER_BYTES || step.bytes_written + step.bytes_read == 0 {
            return Err(bad());
        }
        wire.extend_from_slice(&part[..step.bytes_written]);
        pipe.consume(step.bytes_read);
        if step.remaining == 0 {
            if !matches!(Frame::split(&wire, max), Ok(Some((_, used))) if used == wire.len()) {
                return Err(bad());
            }
            return Ok(wire);
        }
        tokio::task::yield_now().await;
    }
}

async fn read(pipe: &mut BufReader<impl AsyncRead + Unpin>) -> io::Result<View> {
    let mut budget = FRAME_BYTES_MAX as usize + (1 << 20);
    let wire = unpack(pipe, FRAME_BYTES_MAX, &mut budget).await?;
    let Some((Frame::Message(bytes), _)) = Frame::split(&wire, FRAME_BYTES_MAX).map_err(|_| bad())? else { return Err(bad()) };
    let large = match read_core(bytes).map_err(|_| bad())? {
        FromCore::Message(message @ (CoreMessage::ViewFull(_) | CoreMessage::ViewDelta(_))) => return Ok(View::Message(Box::new(message), bytes.len())),
        FromCore::Message(CoreMessage::ViewLarge(large)) => large,
        _ => return Err(bad()),
    };
    let channel = large.views.channel;
    let mut budget = large.views.bytes.get().min(VIEWS_BYTES_MAX) as usize + (4 << 20);
    let mut incoming = Incoming::new(large.views, VIEWS_BYTES_MAX).map_err(|_| bad())?;
    loop {
        let wire = unpack(pipe, CHUNK_BYTES_MAX + 8, &mut budget).await?;
        match Frame::split(&wire, CHUNK_BYTES_MAX + 8).map_err(|_| bad())? {
            Some((Frame::Data { channel: c, offset, bytes }, _)) if c == channel && !bytes.is_empty() => incoming.piece(offset, bytes).map_err(|_| bad())?,
            Some((Frame::Close { channel: c }, _)) if c == channel => return Ok(View::Large(large.at, incoming.done().map_err(|_| bad())?)),
            _ => return Err(bad()),
        }
    }
}

pub(super) struct Reader {
    start: mpsc::Receiver<()>,
    queue: mpsc::Sender<View>,
}
pub(super) struct Inbox {
    start: mpsc::Sender<()>,
    pub queue: mpsc::Receiver<View>,
    broken: bool,
}
impl Inbox {
    pub(super) fn new() -> (Reader, Self) {
        let (send, start) = mpsc::channel(1);
        let (queue, receive) = mpsc::channel(1);
        (Reader { start, queue }, Self { start: send, queue: receive, broken: true })
    }
    pub(super) fn subscribed(&mut self) {
        if self.broken {
            self.broken = false;
            let _ = self.start.try_send(());
        }
    }
    pub(super) fn broken(&mut self) {
        self.broken = true;
    }
}

pub(super) async fn receive(link: &Link, mut reader: Reader, wake: &Waker) {
    // The sole reader puts a failure after all complete views of that pipe. It cannot
    // race a later successful replacement: only the writer's retry opens the next one.
    while reader.start.recv().await.is_some() {
        if let Ok((Stream::Views, pipe)) = link.accept_stream().await {
            let mut pipe = BufReader::new(pipe);
            while let Ok(room) = reader.queue.reserve().await {
                let Ok(view) = read(&mut pipe).await else { break };
                room.send(view);
                wake.wake();
            }
        }
        if reader.queue.send(View::Broken).await.is_err() {
            break;
        }
        wake.wake();
    }
    // Only control EOF ends the receive side. A last refusal can still be in flight.
    std::future::pending::<()>().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use deckhand_protocol::{frame::Channel, message, number::Serial, stream::Streamed, view::ViewLarge};

    #[tokio::test]
    async fn a_large_view_requires_the_named_whole_stream() {
        let at = ViewRev { epoch: Serial::new(1).unwrap(), rev: Default::default() };
        let channel = Channel::MIN;
        let large = CoreMessage::ViewLarge(ViewLarge { at, views: Streamed::new(channel, b"{}") });
        let mut bytes = vec![];
        write(&mut bytes, Frame::Message(&message::write(&large))).await.unwrap();
        for data in [b"[]", b"{}"] {
            let mut body = bytes.clone();
            write(&mut body, Frame::Data { channel, offset: 0, bytes: data }).await.unwrap();
            assert!(read(&mut BufReader::new(body.as_slice())).await.is_err());
            write(&mut body, Frame::Close { channel }).await.unwrap();
            assert_eq!(matches!(read(&mut BufReader::new(body.as_slice())).await, Ok(View::Large(rev,bytes)) if rev==at && bytes==b"{}"), data == b"{}");
        }
        let message = vec![0; CHUNK_BYTES_MAX as usize];
        let mut compressed = vec![];
        write(&mut compressed, Frame::Message(&message)).await.unwrap();
        for (size, mut budget, ok) in [(CHUNK_BYTES_MAX - 1, compressed.len(), false), (CHUNK_BYTES_MAX, compressed.len() - 1, false), (CHUNK_BYTES_MAX, compressed.len(), true)] {
            assert_eq!(unpack(&mut BufReader::new(compressed.as_slice()), size, &mut budget).await.is_ok(), ok);
        }
    }
}
