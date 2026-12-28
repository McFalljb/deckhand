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
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    sync::mpsc,
};
use zstd::stream::raw::{DParameter, Decoder, Operation};

pub(super) enum View {
    Message(Box<CoreMessage>, usize),
    Large(ViewRev, Vec<u8>),
}

// Each protocol frame is one zstd frame. No length word from the peer is used to allocate.
// The wire budget allows for incompressible data and framing, separately from the decoded bound.
async fn write(pipe: &mut (impl AsyncWrite + Unpin), frame: Frame<'_>) -> io::Result<()> {
    let mut wire = vec![];
    frame.write(&mut wire);
    pipe.write_all(&zstd::bulk::compress(&wire, 1)?).await
}

pub(super) async fn send(link: &Link, mut queue: mpsc::Receiver<Sending>, wake: &Option<Waker>) -> io::Result<()> {
    let mut pipe = None;
    while let Some(next) = queue.recv().await {
        if let Some(waker) = wake {
            waker.wake();
        }
        let pipe = match &mut pipe {
            Some(pipe) => pipe,
            None => pipe.insert(link.open(Stream::Views).await?),
        };
        match next {
            Sending::Message(bytes) => write(pipe, Frame::Message(&bytes)).await?,
            Sending::Stream(channel, bytes) => {
                if bytes.len() as u64 > VIEWS_BYTES_MAX {
                    return Err(bad());
                }
                for (offset, bytes) in pieces(&bytes) {
                    write(pipe, Frame::Data { channel, offset, bytes }).await?;
                    tokio::task::yield_now().await;
                }
                write(pipe, Frame::Close { channel }).await?;
            }
            Sending::Frame(_) => unreachable!("only views"),
        }
        pipe.flush().await?;
    }
    Ok(())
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

pub(super) async fn receive(link: &Link, queue: mpsc::Sender<View>, wake: &Waker) -> io::Result<()> {
    let (Stream::Views, pipe) = link.accept_stream().await? else { return Err(bad()) };
    let mut pipe = BufReader::new(pipe);
    while let Ok(room) = queue.reserve().await {
        room.send(read(&mut pipe).await?);
        wake.wake();
    }
    Ok(())
}
