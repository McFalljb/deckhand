//! Only an attached viewer opens a terminal pipe. Each pipe has its own bounded queue and lifetime.

use super::{
    Link, Model, Waker, pages,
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
use deckhand_protocol::{
    frame::{Channel, Frame},
    message::ClientMessage,
};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::atomic::{AtomicBool, Ordering},
};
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

pub(super) async fn send(link: &Link, offers: mpsc::Sender<Port>, welcomed: &AtomicBool, wake: &Option<Waker>) {
    let mut tasks = JoinSet::new();
    let mut forwards = JoinSet::new();
    loop {
        // Reap even while idle. Pin the accept across completions: its header may be half read.
        let accept = link.accept_stream();
        tokio::pin!(accept);
        let opened = loop {
            tokio::select! {
                biased;
                _ = tasks.join_next(), if !tasks.is_empty() => (),
                _ = forwards.join_next(), if !forwards.is_empty() => (),
                result = &mut accept, if tasks.len() + forwards.len() < MAX => break result,
            }
        };
        let (channel, mut pipe) = match opened {
            Ok((Stream::Terminal(channel), pipe)) => (channel, pipe),
            Ok((Stream::Forward(port), pipe)) => {
                // A paired transport can still be a probe or fail its machine hello.
                if welcomed.load(Ordering::Acquire) && forwards.len() < pages::PER_LINK {
                    forwards.spawn(pages::forward(port, pipe));
                }
                continue;
            }
            Err(_) if !link.is_alive() => return,
            _ => {
                tokio::task::yield_now().await;
                continue;
            }
        };
        let (tx, mut queue) = mpsc::channel(1);
        if offers.send((channel, tx)).await.is_err() {
            return;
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
                    if !matches!(tokio::time::timeout(super::HELLO_WAIT, write.write_all(&bytes)).await, Ok(Ok(()))) {
                        return;
                    }
                }
            };
            tokio::select! {
                _ = read.read_u8() => (),
                () = send => (),
            }
        });
    }
}

struct Input {
    stream: TerminalStream,
    opening: Option<mpsc::Sender<Vec<u8>>>,
    queue: mpsc::Receiver<Vec<u8>>,
}

pub(super) struct Inputs {
    open: mpsc::Sender<Port>,
    active: BTreeMap<Channel, Input>,
}

impl Inputs {
    pub(super) fn new() -> (Self, mpsc::Receiver<Port>) {
        let (open, rx) = mpsc::channel(MAX);
        (Self { open, active: BTreeMap::new() }, rx)
    }
    pub(super) fn attach(&mut self, core: &mut Core, stream: TerminalStream) -> Result<(), Broken> {
        self.active.retain(|_, input| input.stream.is_current(core.model()));
        if self.active.len() >= MAX {
            return deliver(core, stream, &[]);
        }
        let (tx, queue) = mpsc::channel(1);
        self.active.insert(stream.channel(), Input { stream, opening: Some(tx), queue });
        Ok(())
    }
    pub(super) fn poll(&mut self, core: &mut Core) -> Result<Vec<ClientMessage>, Broken> {
        self.active.retain(|_, input| input.stream.is_current(core.model()));
        let mut retry = Vec::new();
        let mut closed = Vec::new();
        for (&channel, input) in &mut self.active {
            if input.opening.is_some()
                && let Ok(room) = self.open.try_reserve()
            {
                room.send((channel, input.opening.take().expect("pending")));
            }
            match input.queue.try_recv() {
                Ok(bytes) => deliver(core, input.stream, &bytes)?,
                // A pipe can see transport EOF before control or the heartbeat notices FIN.
                // Only explicit malformed bytes are a protocol violation. Reattach a still
                // current viewer; if the link is gone its next welcome will do the same.
                Err(mpsc::error::TryRecvError::Disconnected) => {
                    closed.push(channel);
                    if !self.open.is_closed()
                        && input.stream.is_current(core.model())
                        && let Ok(ask) = core.try_unit(|cx| records::open_terminal(cx, input.stream.tab()))?
                    {
                        retry.push(ClientMessage::TerminalAttach(ask));
                    }
                }
                Err(_) => (),
            }
        }
        for channel in closed {
            self.active.remove(&channel);
        }
        Ok(retry)
    }
    pub(super) fn more(&self) -> bool {
        self.active.values().any(|input| !input.queue.is_empty() || input.queue.is_closed())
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
    loop {
        let (channel, queue) = tokio::select! {
            biased;
            _ = tasks.join_next(), if !tasks.is_empty() => continue,
            request = requests.recv(), if tasks.len() < MAX => match request { Some(port) => port, None => return },
        };
        wake.wake(); // A replacement waiting for room can offer its pipe now.
        let pipe = tokio::select! {
            biased;
            () = queue.closed() => continue,
            pipe = link.open(Stream::Terminal(channel)) => pipe,
        };
        let wake = wake.clone();
        tasks.spawn(async move {
            let read = async {
                let Ok(mut pipe) = pipe else { return };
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
                            Err(_) => {
                                room.send(Vec::new()); // The explicit R6 malformed-frame sentinel.
                                wake.wake();
                                return;
                            }
                        }
                    }
                }
            };
            tokio::select! {
                _ = queue.closed() => (),
                () = read => {
                    // Repeated immediate EOF must not turn into a tight reattach loop.
                    // Detach and replacement release the slot without waiting.
                    let _ = tokio::time::timeout(records::BACKOFF_MIN, queue.closed()).await;
                }
            }
            drop(queue);
            wake.wake();
        });
    }
}
