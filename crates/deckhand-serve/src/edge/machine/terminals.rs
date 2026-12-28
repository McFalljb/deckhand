//! Only an attached viewer opens a terminal pipe. Each pipe has its own bounded queue and lifetime.

use super::{
    Link, Model, Waker,
    quic::{self, Stream},
    records::{self, TerminalStream},
};
use deckhand_core::{
    engine::{
        Broken, Core, LinkId,
        outbox::{Next, Outbox, Sending},
    },
    terminal::{PICTURE_FOR_MACHINE_MAX, Terminals},
};
use deckhand_protocol::frame::{Channel, Frame};
use std::collections::{BTreeMap, VecDeque};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::mpsc,
    task::JoinSet,
};

// Control and the mirror have room even when every terminal is in use.
const MAX: usize = quic::STREAMS - 2;
const FRAME_MAX: u32 = PICTURE_FOR_MACHINE_MAX as u32 + 17;

pub(super) type Port = (Channel, mpsc::Sender<Vec<u8>>);

#[derive(Default)]
struct Output {
    pipe: Option<mpsc::Sender<Vec<u8>>>,
    bytes: usize,
    waiting: VecDeque<Vec<u8>>,
}

pub(crate) struct Outputs {
    pub(crate) frames: Outbox,
    offers: mpsc::Receiver<Port>,
    // A picture can precede its reader. None means the channel broke; never rebind it.
    active: BTreeMap<Channel, Option<Output>>,
}

impl Outputs {
    pub(super) fn new() -> (Self, mpsc::Sender<Port>) {
        let (tx, offers) = mpsc::channel(MAX);
        (Self { frames: Outbox::default(), offers, active: BTreeMap::new() }, tx)
    }

    pub(crate) fn flush(&mut self, model: &Model, link: LinkId) {
        let current = |c| model[Terminals].has_viewer(link, c);
        self.active.retain(|&channel, _| current(channel));
        for _ in 0..MAX {
            let Ok((channel, pipe)) = self.offers.try_recv() else { break };
            if current(channel)
                && let Some(output) = self.get(channel)
                && output.pipe.is_none()
            {
                output.pipe = Some(pipe);
            }
        }
        while let Next::Send(Sending::Frame(frame)) = self.frames.take() {
            let channel = Channel::new(u32::from_le_bytes(frame[..4].try_into().unwrap())).expect("engine terminal frame");
            if !current(channel) {
                continue;
            }
            let Some(out) = self.get(channel) else { continue };
            // One snapshot plus a credit window, including room for resize and input receipts.
            if out.bytes + frame.len() > PICTURE_FOR_MACHINE_MAX + 2 * records::TERMINAL_CREDIT_MAX as usize || out.waiting.len() >= 1024 {
                self.active.insert(channel, None);
            } else {
                out.bytes += frame.len();
                out.waiting.push_back(frame);
            }
        }
        for output in self.active.values_mut().flatten() {
            if let Some(pipe) = &output.pipe
                && let Ok(room) = pipe.try_reserve()
                && let Some(bytes) = output.waiting.pop_front()
            {
                output.bytes -= bytes.len();
                room.send(bytes);
            }
        }
    }

    fn get(&mut self, channel: Channel) -> Option<&mut Output> {
        if self.active.len() >= MAX && !self.active.contains_key(&channel) {
            return None;
        }
        self.active.entry(channel).or_insert_with(|| Some(Output::default())).as_mut()
    }
}

pub(super) async fn send(link: &Link, offers: mpsc::Sender<Port>, wake: &Option<Waker>) {
    let mut tasks = JoinSet::new();
    loop {
        // Don't cancel accept_stream midway through its header to reap another terminal.
        while tasks.try_join_next().is_some() {}
        let (channel, mut pipe) = match link.accept_stream().await {
            Ok((Stream::Terminal(channel), pipe)) if tasks.len() < MAX => (channel, pipe),
            Err(_) if !link.is_alive() => return,
            _ => {
                tokio::task::yield_now().await;
                continue;
            }
        };
        let (tx, mut queue) = mpsc::channel(1);
        if offers.try_send((channel, tx)).is_err() {
            continue;
        }
        let wake = wake.clone();
        if let Some(wake) = &wake {
            wake.wake();
        }
        tasks.spawn(async move {
            let (mut read, mut write) = tokio::io::split(&mut pipe);
            let send = async {
                while let Some(bytes) = queue.recv().await {
                    if let Some(wake) = &wake {
                        wake.wake();
                    }
                    if write.write_all(&bytes).await.is_err() {
                        return;
                    }
                }
            };
            tokio::select! {
                _ = read.read_u8() => (),
                () = send => {
                    // Let a replacement announced on control retire its previous pipe first.
                    let _ = tokio::time::timeout(super::HELLO_WAIT,read.read_u8()).await;
                }
            }
        });
    }
}

pub(super) struct Inputs {
    open: mpsc::Sender<Port>,
    active: BTreeMap<Channel, (TerminalStream, mpsc::Receiver<Vec<u8>>)>,
}

impl Inputs {
    pub(super) fn new() -> (Self, mpsc::Receiver<Port>) {
        let (open, rx) = mpsc::channel(MAX);
        (Self { open, active: BTreeMap::new() }, rx)
    }
    pub(super) fn attach(&mut self, core: &mut Core, stream: TerminalStream) -> Result<(), Broken> {
        self.active.retain(|_, (old, _)| old.is_current(core.model()));
        let (tx, rx) = mpsc::channel(1);
        if self.active.len() < MAX && self.open.try_send((stream.channel(), tx)).is_ok() {
            self.active.insert(stream.channel(), (stream, rx));
        } else {
            deliver(core, stream, &[])?;
        }
        Ok(())
    }
    pub(super) fn poll(&mut self, core: &mut Core) -> Result<(), Broken> {
        self.active.retain(|_, (stream, _)| stream.is_current(core.model()));
        for (stream, queue) in self.active.values_mut() {
            match queue.try_recv() {
                Ok(bytes) => deliver(core, *stream, &bytes)?,
                Err(mpsc::error::TryRecvError::Disconnected) => deliver(core, *stream, &[])?,
                Err(mpsc::error::TryRecvError::Empty) => (),
            }
        }
        Ok(())
    }
    pub(super) fn more(&self) -> bool {
        self.active.values().any(|(_, queue)| !queue.is_empty() || queue.is_closed())
    }
}

fn deliver(core: &mut Core, stream: TerminalStream, bytes: &[u8]) -> Result<(), Broken> {
    core.try_unit(|cx| {
        records::on_terminal_frame(cx, stream, bytes);
        Ok(())
    })?
    .map_err(|_| Broken)
}

pub(super) async fn receive(link: &Link, mut requests: mpsc::Receiver<Port>, wake: &Waker) {
    let mut tasks = JoinSet::new();
    while let Some((channel, queue)) = requests.recv().await {
        while tasks.try_join_next().is_some() {}
        if queue.is_closed() || tasks.len() >= MAX {
            drop(queue);
            wake.wake();
            continue;
        }
        let Ok(mut pipe) = link.open(Stream::Terminal(channel)).await else {
            drop(queue);
            wake.wake();
            continue;
        };
        let wake = wake.clone();
        tasks.spawn(async move {
            let read = async {
                let mut bytes = Vec::new();
                let mut buf = vec![0; 8192];
                while let Ok(room) = queue.reserve().await {
                    loop {
                        match Frame::split(&bytes, FRAME_MAX) {
                            Ok(Some((_, used))) => {
                                room.send(bytes.drain(..used).collect());
                                wake.wake();
                                break;
                            }
                            Ok(None) => {
                                let Ok(n @ 1..) = pipe.read(&mut buf).await else { return };
                                bytes.extend_from_slice(&buf[..n]);
                            }
                            Err(_) => return,
                        }
                    }
                }
            };
            tokio::select! {
                _ = queue.closed() => (),
                () = read => (),
            }
            drop(queue);
            wake.wake();
        });
    }
}
