//! Outgoing machine clients. The network owns the sockets; the writer alone owns Dial and ConnGen.

use super::{
    CONTROL_CHUNK, Dialer, Identity, Link, MachineEdge, MachineId, Model, PublicKey, Runner, Waker, client_bind, pages, quic, records, sanitize_targets,
    terminals::{self, Inputs},
    updates,
    views::{self, View},
};
use deckhand_core::{
    engine::{Broken, Core},
    limits::OUTBOX_BYTES_MAX,
};
use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    caller::Caller,
    frame::Frame,
    hello::write_hello,
    limits::FRAME_BYTES_MAX,
    message::{ClientMessage, CoreMessage, FromCore, read_core, write},
    version::PROTOCOL,
    view::MachineState,
};
use records::{ConnGen, Dial, LinkEffect, TerminalChange, TerminalStream};
use std::{
    collections::{BTreeMap, VecDeque},
    io,
    net::SocketAddr,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::{mpsc, oneshot},
    task::JoinSet,
};

pub(super) enum Work {
    Live(Start),
    Update(updates::Transfer),
}

pub(super) struct Start {
    peer: PublicKey,
    targets: Vec<SocketAddr>,
    offers: mpsc::Sender<Control>,
    waker: Waker,
}

impl MachineEdge {
    fn start(self: &Arc<Self>, record: &records::Record, make: impl FnOnce(PublicKey, Vec<SocketAddr>, Waker) -> Work) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.shutting_down || record.public_key.0 == self.identity.public() {
            return false;
        }
        let Some(waker) = state.waker.clone() else { return false };
        if !state.running {
            self.try_spawn_locked(&mut state);
        }
        let targets = record.addresses.iter().filter_map(|a| a.as_str().parse().ok()).collect::<Vec<_>>();
        let start = make(record.public_key.0, sanitize_targets(&targets), waker);
        state.running && state.starts.as_ref().is_some_and(|tx| tx.try_send(start).is_ok())
    }

    /// The last client and the listener can leave independently. Check for a queued start under
    /// the same lock as start(), so it cannot be stranded in the retiring worker.
    pub(super) async fn runtime(&self, mut starts: mpsc::Receiver<Work>) {
        let mut jobs = JoinSet::new();
        let mut auth = self.authorized.subscribe();
        while !self.stopped.load(Ordering::Acquire) {
            let listen = !auth.borrow_and_update().is_empty();
            if !listen && jobs.is_empty() {
                let mut state = self.state.lock().unwrap();
                if starts.is_empty() && self.authorized.borrow().is_empty() {
                    state.running = false;
                    state.starts = None;
                    self.notify.notify_all();
                    return;
                }
            }
            let listener = async {
                if listen {
                    self.listener_loop().await;
                } else {
                    let _ = auth.wait_for(|peers| !peers.is_empty() || self.stopped.load(Ordering::Acquire)).await;
                }
            };
            tokio::pin!(listener);
            loop {
                tokio::select! {
                    () = &mut listener => break,
                    // At most one control link and one independent update job per machine.
                    Some(start) = starts.recv(), if jobs.len() < 2 * records::MACHINES_MAX => {
                        match start {
                            Work::Live(start) => jobs.spawn(start.run(self.identity.clone())),
                            Work::Update(transfer) => jobs.spawn(transfer.run(self.releases.clone(), self.identity.clone())),
                        };
                    }
                    _ = jobs.join_next(), if !jobs.is_empty() => {
                        if let Some(waker) = &self.state.lock().unwrap().waker {
                            waker.wake();
                        }
                        if !listen && jobs.is_empty() { break; }
                    }
                }
            }
        }
    }
}

impl Start {
    async fn race(&self, identity: Identity) -> io::Result<(Link, Dialer)> {
        let mut probes = JoinSet::new();
        for &addr in &self.targets {
            if let Ok(dialer) = Dialer::new(client_bind(addr), &identity, self.peer, addr, addr) {
                probes.spawn(dialer.probe_candidate());
            }
        }
        while let Some(result) = probes.join_next().await {
            if let Ok(Ok(candidate)) = result {
                probes.abort_all();
                return candidate.elect_live().await;
            }
        }
        Err(io::ErrorKind::NotConnected.into())
    }

    async fn run(self, identity: Identity) {
        tokio::select! {
            biased;
            () = self.offers.closed() => {}
            () = self.serve(identity) => {}
        }
    }

    async fn serve(&self, identity: Identity) {
        let Ok(Ok((mut link, dialer))) = tokio::time::timeout(Duration::from_secs(15), self.race(identity)).await else { return };
        let mut pumps = JoinSet::new();
        let mut active = None;
        while let Some(next) = self.next(link, &dialer, &mut pumps, &mut active).await {
            link = next;
        }
    }

    async fn next(&self, link: Link, dialer: &Dialer, pumps: &mut JoinSet<()>, active: &mut Option<quic::Monitor>) -> Option<Link> {
        assert!(pumps.len() <= 1, "one predecessor at most");
        let (from, input) = mpsc::channel(1);
        let (output, to) = mpsc::channel(1);
        let (welcome, welcomed) = oneshot::channel();
        let monitor = link.monitor();
        let (view_tx, views) = views::Inbox::new();
        let (terminals, requests) = Inputs::new();
        let (pages, forwards) = mpsc::channel(16);
        let control = Control { input, output, views, terminals, pages, waiting: VecDeque::new(), queued: 0, monitor: monitor.clone(), viewer: false, welcome: Some(welcome) };
        if self.offers.try_send(control).is_err() {
            return None;
        }
        self.waker.wake();
        pumps.spawn(pump(link, from, to, view_tx, requests, forwards, self.waker.clone()));
        // Only the writer retires a predecessor, by dropping its queues. A rejected offer
        // drops its own welcome sender instead, leaving the previous monitor in charge.
        let replacement = async {
            if welcomed.await.is_ok() {
                *active = Some(monitor);
            }
            let live = active.as_mut()?;
            loop {
                if live.ended() {
                    // Let the pump drain the final frames before reporting disconnection.
                    std::future::pending::<()>().await;
                }
                if let Ok(next) = live.replacement(dialer).await {
                    return Some(next);
                }
                // A failed election doesn't own the old link. Don't spin on a lost path.
                if live.health() == quic::Health::Reconnecting {
                    let _ = live.changed().await;
                }
            }
        };
        tokio::pin!(replacement);
        loop {
            tokio::select! {
                biased;
                _ = pumps.join_next() => {
                    self.waker.wake();
                    if pumps.is_empty() { return None; }
                }
                next = &mut replacement, if pumps.len() == 1 => return next,
            }
        }
    }
}

async fn pump(
    mut link: Link,
    input: mpsc::Sender<Vec<u8>>,
    mut output: mpsc::Receiver<Vec<u8>>,
    views: views::Reader,
    requests: mpsc::Receiver<terminals::Port>,
    forwards: mpsc::Receiver<pages::Request>,
    waker: Waker,
) {
    let mut monitor = link.monitor();
    let (mut read, mut send) = tokio::io::split(link.take_control().expect("new outgoing control"));
    let link = Arc::new(link);
    let incoming = async {
        let mut bytes = Vec::new();
        let mut buf = vec![0; CONTROL_CHUNK];
        let mut start = 0;
        while let Ok(room) = input.reserve().await {
            loop {
                match Frame::split(&bytes[start..], FRAME_BYTES_MAX) {
                    Ok(Some((Frame::Unknown { .. }, used))) => start += used,
                    Ok(Some((Frame::Message(payload), used))) => {
                        room.send(payload.to_vec());
                        start += used;
                        waker.wake();
                        break;
                    }
                    Ok(None) => {
                        let Ok(n @ 1..) = read.read(&mut buf).await else { return };
                        bytes.drain(..start);
                        start = 0;
                        bytes.extend_from_slice(&buf[..n]);
                    }
                    _ => return,
                }
            }
        }
    };
    let outgoing = async {
        while let Some(bytes) = output.recv().await {
            waker.wake();
            if input.is_closed() || send.write_all(&bytes).await.is_err() {
                return;
            }
        }
    };
    let health = async {
        while monitor.changed().await.is_some() {
            waker.wake();
        }
    };
    tokio::pin!(incoming);
    tokio::select! {
        biased;
        () = input.closed() => return,
        () = &mut incoming => return,
        () = outgoing => {}
        () = health => {}
        () = views::receive(&link, views, &waker) => {}
        () = terminals::receive(&link, requests, &waker) => {}
        () = pages::listen(link.clone(), forwards) => {}
    }
    // FIN can break a concurrent write while a final reply waits behind a full input slot.
    // Stop accepting writes, but keep that same reader until EOF, revocation or the drain limit.
    output.close();
    tokio::select! {
        biased;
        () = input.closed() => {}
        _ = tokio::time::timeout(super::CONTROL_DRAIN, incoming) => {}
    }
}

#[derive(Default)]
pub(super) struct Outgoing {
    seeded: bool,
    clients: BTreeMap<MachineId, Client>,
    pages: Vec<pages::Lease>,
    updates: Vec<updates::Pending>,
}

struct Client {
    peer: PublicKey,
    offers: mpsc::Receiver<Control>,
    owner: Owner,
}

enum Owner {
    Initial(Dial),
    Live(ConnGen, Box<Control>),
}

struct Control {
    input: mpsc::Receiver<Vec<u8>>,
    output: mpsc::Sender<Vec<u8>>,
    views: views::Inbox,
    terminals: Inputs,
    pages: mpsc::Sender<pages::Request>,
    waiting: VecDeque<(Option<TerminalStream>, Vec<u8>)>,
    queued: usize,
    monitor: quic::Monitor,
    viewer: bool,
    welcome: Option<oneshot::Sender<()>>,
}

impl Control {
    fn ended(&self) -> bool {
        self.input.is_closed() || self.output.is_closed() || self.monitor.ended()
    }

    fn queue(&mut self, bytes: Vec<u8>) -> bool {
        if bytes.len() > FRAME_BYTES_MAX as usize {
            return false;
        }
        let mut frame = vec![];
        Frame::Message(&bytes).write(&mut frame);
        self.queue_frame(None, frame)
    }

    fn queue_frame(&mut self, stream: Option<TerminalStream>, bytes: Vec<u8>) -> bool {
        if self.queued >= OUTBOX_BYTES_MAX {
            return false;
        }
        self.queued += bytes.len();
        self.waiting.push_back((stream, bytes));
        true
    }

    fn flush(&mut self, model: &Model) {
        let Ok(room) = self.output.try_reserve() else { return };
        while let Some((stream, bytes)) = self.waiting.pop_front() {
            self.queued -= bytes.len();
            if stream.is_none_or(|stream| stream.is_current(model)) {
                room.send(bytes);
                break;
            }
        }
    }

    fn receive(&mut self, core: &mut Core, machine: MachineId, generation: ConnGen, bytes: &[u8]) -> Result<bool, Broken> {
        let Ok(from) = read_core(bytes) else { return Ok(false) };
        let first = self.welcome.is_some();
        if first && !matches!(from, FromCore::Message(CoreMessage::Welcome(_) | CoreMessage::Refused(_))) {
            return Ok(false);
        }
        let messages = match from {
            FromCore::Skip => return Ok(true),
            FromCore::Answer(answer) => vec![ClientMessage::Answer(answer)],
            FromCore::Message(CoreMessage::Welcome(ref welcome))
                if !first || !(PROTOCOL.accepts..=PROTOCOL.speaks).contains(&welcome.protocol) || welcome.caller != (Caller::UserElsewhere { machine: core.model().engine.machine() }) =>
            {
                return Ok(false);
            }
            // There is only one order of views. Control cannot bypass a stalled transfer.
            FromCore::Message(CoreMessage::ViewFull(_) | CoreMessage::ViewDelta(_) | CoreMessage::ViewLarge(_)) => return Ok(false),
            FromCore::Message(message) => {
                let Ok(effects) = core.try_unit(|cx| records::on_core_message(cx, machine, generation, message, bytes.len()).map_err(|e| e.0))? else { return Ok(false) };
                if !records::is_current_gen(core.model(), machine, generation) {
                    return Ok(false);
                }
                if let Some(welcome) = self.welcome.take() {
                    self.views.subscribed();
                    let _ = welcome.send(());
                }
                if let Some(TerminalChange::Attached { stream, .. }) = effects.terminal
                    && !self.ended()
                    && stream.is_current(core.model())
                {
                    self.terminals.attach(core, stream)?;
                }
                effects.send
            }
        };
        Ok(messages.iter().all(|message| self.queue(write(message))))
    }
}

impl Client {
    fn current(&self, model: &Model, machine: MachineId) -> bool {
        records::outbound_peer(model, machine).is_some_and(|rec| rec.public_key.0 == self.peer)
            && match self.owner {
                Owner::Initial(dial) => records::dial_current(model, dial),
                Owner::Live(generation, _) => records::is_current_gen(model, machine, generation),
            }
    }

    fn poll(&mut self, core: &mut Core, machine: MachineId, viewer: bool) -> Result<bool, Broken> {
        if !self.current(core.model(), machine) {
            return Ok(false);
        }
        if let Ok(mut control) = self.offers.try_recv() {
            // A buffered offer outlives its pump. Reject it before allocating a durable
            // generation, and never replace a predecessor still draining its last words.
            if self.offers.is_closed() || control.ended() || matches!(&self.owner, Owner::Live(_, old) if old.ended()) {
                return Ok(matches!(self.owner, Owner::Live(..)));
            }
            let Ok((generation, hello)) = core.try_unit(|cx| {
                let adopted = match &self.owner {
                    Owner::Initial(dial) => records::adopt_dial(cx, *dial),
                    Owner::Live(_, _) => records::adopt_connection(cx, machine),
                }?;
                records::on_link_health(cx, machine, adopted.0, viewer, None);
                Ok(adopted)
            })?
            else {
                return Ok(matches!(self.owner, Owner::Live(..)));
            };
            control.viewer = viewer;
            control.monitor.viewer(viewer);
            let queued = control.queue(write_hello(&hello));
            self.owner = Owner::Live(generation, Box::new(control));
            return Ok(queued && self.current(core.model(), machine));
        }
        let Owner::Live(generation, control) = &mut self.owner else { return Ok(!self.offers.is_closed()) };
        let age = control.monitor.progress();
        if age.is_some() || control.viewer != viewer {
            control.viewer = viewer;
            control.monitor.viewer(viewer);
            core.try_unit(|cx| {
                let heard = age.map(|age| Moment(cx.now().mono.0.saturating_sub(age.as_nanos() as u64)));
                records::on_link_health(cx, machine, *generation, viewer, heard);
                Ok(())
            })?
            .map_err(|_| Broken)?;
        }
        match control.input.try_recv() {
            Ok(bytes) => {
                if !control.receive(core, machine, *generation, &bytes)? {
                    return Ok(false);
                }
            }
            Err(mpsc::error::TryRecvError::Empty) if !self.offers.is_closed() => (),
            Err(_) => return Ok(false),
        }
        if !control.ended() && !control.terminals.poll(core)?.iter().all(|message| control.queue(write(message))) {
            return Ok(false);
        }
        if control.welcome.is_none()
            && let Ok(view) = control.views.queue.try_recv()
        {
            let Ok(effects) = core.try_unit(|cx| match view {
                View::Message(message, size) => records::on_core_message(cx, machine, *generation, *message, size).map_err(|e| e.0),
                View::Large(at, bytes) => Ok(records::on_view_large(cx, machine, *generation, at, &bytes)),
                View::Broken => {
                    control.views.broken();
                    records::on_view_broken(cx, machine, *generation);
                    Ok(records::LinkEffects::default())
                }
            })?
            else {
                return Ok(false);
            };
            return Ok(records::is_current_gen(core.model(), machine, *generation) && effects.send.iter().all(|message| control.queue(write(message))));
        }
        Ok(true)
    }

    fn end(self, core: &mut Core, machine: MachineId) -> Result<(), Broken> {
        core.try_unit(|cx| {
            Ok(match self.owner {
                Owner::Initial(dial) => records::on_dial_failed(cx, dial),
                Owner::Live(generation, _) => records::on_disconnect(cx, machine, generation, MachineState::Offline, None, None),
            })
        })?
        .map(drop)
        .map_err(|_| Broken)
    }
}

impl Runner {
    /// One frame per client and one committed, domain-bounded batch per round. Never sleep on
    /// effects created while settling that batch, nor carry a drained batch across writer turns.
    pub(crate) fn outbound(&mut self, core: &mut Core) -> Result<bool, Broken> {
        if !self.outgoing.seeded {
            core.try_unit(|cx| {
                records::seed_reconnects(cx);
                Ok(())
            })?
            .map_err(|_| Broken)?;
            self.outgoing.seeded = true;
        }
        let clients = &mut self.outgoing.clients;
        let viewer = core.model().engine.links().any(|(_, link)| matches!(link.caller, Some(Caller::UserHere {} | Caller::UserInBrowser { .. })));
        for machine in clients.keys().copied().collect::<Vec<_>>() {
            if !clients.get_mut(&machine).unwrap().poll(core, machine, viewer)? {
                clients.remove(&machine).unwrap().end(core, machine)?;
            }
        }
        if records::has_pending_effects(core.model()) {
            let effects = core.try_unit(|cx| Ok(records::take_all_pending_effects(cx)))?.map_err(|_| Broken)?;
            for effect in effects {
                let (machine, generation, messages) = match effect {
                    LinkEffect::Reconnect(machine) => {
                        let Some(dial) = core.try_unit(|cx| Ok(records::begin_dial(cx, machine)))?.map_err(|_| Broken)? else { continue };
                        let Some(record) = records::outbound_peer(core.model(), machine).filter(|_| records::dial_current(core.model(), dial)) else { continue };
                        let (tx, offers) = mpsc::channel(1);
                        let client = Client { peer: record.public_key.0, offers, owner: Owner::Initial(dial) };
                        if self.edge.start(record, |peer, targets, waker| Work::Live(Start { peer, targets, offers: tx, waker })) {
                            clients.insert(machine, client);
                        } else {
                            client.end(core, machine)?;
                        }
                        continue;
                    }
                    LinkEffect::Terminal { machine, conn_gen, stream, frame } => {
                        if let Some(client) = clients.get_mut(&machine)
                            && client.current(core.model(), machine)
                            && let Owner::Live(active, control) = &mut client.owner
                            && conn_gen == *active
                            && stream.is_current(core.model())
                            && !control.queue_frame(Some(stream), frame)
                        {
                            clients.remove(&machine).unwrap().end(core, machine)?;
                        }
                        continue;
                    }
                    LinkEffect::SubscribeWhole { machine, conn_gen } => (machine, conn_gen, vec![records::mirror_subscribe()]),
                    LinkEffect::Send { machine, conn_gen, messages } => (machine, conn_gen, messages),
                };
                if let Some(client) = clients.get_mut(&machine)
                    && client.current(core.model(), machine)
                    && let Owner::Live(active, control) = &mut client.owner
                    && generation == *active
                    && !messages.iter().all(|message| {
                        if matches!(message, ClientMessage::ViewSubscribe(_)) {
                            control.views.subscribed();
                        }
                        control.queue(write(message))
                    })
                {
                    clients.remove(&machine).unwrap().end(core, machine)?;
                }
            }
        }
        let mut more = records::has_pending_effects(core.model());
        let leases = &mut self.outgoing.pages;
        for i in (0..leases.len()).rev() {
            if !leases[i].poll(core)? {
                leases.swap_remove(i);
            }
        }
        let transfers = &mut self.outgoing.updates;
        for i in (0..transfers.len()).rev() {
            if !transfers[i].poll(core)? {
                transfers.swap_remove(i);
            }
        }
        let (page, update) = if records::paired_count(core.model()) != 0 { core.try_unit(|cx| Ok((records::take_page(cx), records::take_update(cx))))?.map_err(|_| Broken)? } else { (None, None) };
        if let Some(job) = update {
            more = true;
            let (tx, answer) = mpsc::channel(1);
            if records::update_current(core.model(), &job)
                && let Some(record) = records::outbound_peer(core.model(), job.machine)
                && self.edge.start(record, |peer, targets, _| Work::Update(updates::Transfer { job: job.clone(), answer: tx, peer, targets }))
            {
                transfers.push(updates::Pending { job, answer });
            } else {
                core.try_unit(|cx| Ok(records::update_stopped(cx, &job)))?.map_err(|_| Broken)?;
            }
        }
        if let Some(job) = page {
            more = true;
            if let Some(client) = clients.get(&job.machine)
                && client.current(core.model(), job.machine)
                && let Owner::Live(active, control) = &client.owner
                && *active == job.generation
                && !control.ended()
                && let Some(wake) = self.edge.state.lock().unwrap().waker.clone()
                && let Some(lease) = pages::Lease::start(job, &control.pages, wake)
            {
                leases.push(lease);
            } else {
                pages::ended(core, job)?;
            }
        }
        for (&machine, client) in clients {
            if !client.current(core.model(), machine) {
                more = true;
                continue;
            }
            more |= !client.offers.is_empty() || client.offers.is_closed();
            if let Owner::Live(_, control) = &mut client.owner {
                control.flush(core.model());
                more |= !control.ended() && control.terminals.more() || !control.input.is_empty() || control.input.is_closed() || control.welcome.is_none() && !control.views.queue.is_empty();
            }
        }
        Ok(more)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deckhand_core::model::Domain;
    use deckhand_protocol::{
        hello::{CoreInfo, Welcome},
        id::StoreEpoch,
        message::Pong,
        number::Serial,
        text::Line,
    };

    async fn pair(dial: &Dialer, server: &quic::Server) -> (Link, Link) {
        let (link, incoming) = tokio::try_join!(dial.connect(quic::Transport::Tcp), async { server.accept().await?.finish().await }).unwrap();
        let quic::Incoming::Machine(other) = incoming else { panic!() };
        (link, other)
    }

    async fn sockets() -> (Dialer, quic::Server) {
        let identity = || Identity::load_or_create(tempfile::tempdir().unwrap().path()).unwrap();
        let addr = SocketAddr::from(([127, 0, 0, 1], 0));
        let (here, there) = (identity(), identity());
        let server = quic::Server::bind(addr, &there, &[here.public()]).await.unwrap();
        (Dialer::new(addr, &here, there.public(), server.addr(), server.addr()).unwrap(), server)
    }

    #[tokio::test]
    async fn terminal_sender_reclaims_slots_while_waiting_for_the_next_open() {
        use deckhand_protocol::frame::Channel;
        use quic::Stream;
        tokio::time::timeout(Duration::from_secs(1), async {
            let (dial, server) = sockets().await;
            let (hub, remote) = pair(&dial, &server).await;
            let (offers, mut opened) = mpsc::channel::<terminals::Port>(1);
            let exercise = async {
                let mut held = vec![];
                for n in 1..quic::STREAMS - 1 {
                    let pipe = hub.open(Stream::Terminal(Channel::new(n as u32).unwrap())).await.unwrap();
                    let (_, tx) = opened.recv().await.unwrap();
                    held.push((pipe, tx));
                }
                for (pipe, tx) in held {
                    drop(pipe);
                    tx.closed().await;
                }
                let mut pipe = hub.open(Stream::Terminal(Channel::MAX)).await.unwrap();
                let (channel, tx) = opened.recv().await.unwrap();
                assert_eq!(channel, Channel::MAX);
                tx.send(vec![7]).await.unwrap();
                assert_eq!(pipe.read_u8().await.unwrap(), 7);
                drop(tx);
                assert!(pipe.read_u8().await.is_err(), "withdrawn output closes promptly");
            };
            let welcomed = std::sync::atomic::AtomicBool::new(true);
            tokio::select! {
                biased;
                _ = terminals::send(&remote, offers, &welcomed, &None) => panic!("lost sender"),
                () = exercise => (),
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn terminal_replacement_waits_for_the_retiring_reader() {
        use deckhand_protocol::frame::Channel;
        use quic::Stream;
        tokio::time::timeout(Duration::from_secs(1), async {
            let (dial, server) = sockets().await;
            let (hub, remote) = pair(&dial, &server).await;
            let (wake, _wakes) = deckhand_os::wake::pair().unwrap();
            let (offers, opened) = mpsc::channel(1);
            let receive = terminals::receive(&hub, opened, &wake);
            tokio::pin!(receive);
            let mut held = vec![];
            for n in 1..quic::STREAMS - 1 {
                let (tx, rx) = mpsc::channel(1);
                offers.try_send((Channel::new(n as u32).unwrap(), tx)).unwrap();
                let pipe = tokio::select! {
                    biased;
                    _ = &mut receive => panic!("lost receiver"),
                    got = remote.accept_stream() => got.unwrap(),
                };
                held.push((pipe, rx));
            }
            // Poll the pump in this same turn, before its released reader can retire.
            drop(held.pop());
            let (tx, mut rx) = mpsc::channel(1);
            offers.try_send((Channel::MAX, tx)).unwrap();
            let (Stream::Terminal(Channel::MAX), mut pipe) = tokio::select! (
                biased;
                _ = &mut receive => panic!("lost receiver"),
                got = remote.accept_stream() => got.unwrap(),
                _ = rx.recv() => panic!("dropped replacement"),
            ) else {
                panic!()
            };
            let mut bytes = vec![];
            Frame::Credit { channel: Channel::MAX, bytes: 1 }.write(&mut bytes);
            pipe.write_all(&bytes).await.unwrap();
            assert_eq!(rx.recv().await.unwrap(), bytes);
            bytes[..4].fill(0); // A known credit frame can't be on the message channel.
            pipe.write_all(&bytes).await.unwrap();
            assert_eq!(rx.recv().await, Some(vec![]), "malformed frames, not EOF, end the attachment");
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn saturated_tcp_does_not_close_control_or_lose_the_only_view() {
        use deckhand_core::engine::outbox::Sending;
        use deckhand_protocol::view::{ViewFull, ViewRev};
        use quic::Stream;
        tokio::time::timeout(Duration::from_secs(1), async {
            let (dial, server) = sockets().await;
            let (mut hub, mut remote) = pair(&dial, &server).await;
            let (mut send, mut read) = (remote.take_control().unwrap(), hub.take_control().unwrap());
            let mut held = vec![];
            for _ in 1..quic::STREAMS {
                held.push(tokio::try_join!(hub.open(Stream::Copy), remote.accept_stream()).unwrap());
            }
            let (tx, queue) = mpsc::channel(1);
            let (reader, mut inbox) = views::Inbox::new();
            inbox.subscribed();
            let (wake, _wakes) = deckhand_os::wake::pair().unwrap();
            let at = ViewRev { epoch: Serial::MAX, rev: Default::default() };
            let message = CoreMessage::ViewFull(ViewFull { at, views: Default::default() });
            tx.try_send(Sending::Message(write(&message))).unwrap();
            let exercise = async {
                // The view open was submitted first. A second one also has no room.
                assert!(remote.open(Stream::Copy).await.is_err());
                send.write_u8(9).await.unwrap();
                assert_eq!(read.read_u8().await.unwrap(), 9);
                assert!(inbox.queue.try_recv().is_err());
                drop(held.pop());
                let Some(View::Message(view, _)) = inbox.queue.recv().await else { panic!("missing whole view") };
                assert_eq!(*view, message);
            };
            tokio::select! {
                biased;
                _ = views::send(&remote,queue,&None) => panic!("one failed view open ended the sender"),
                _ = views::receive(&hub,reader,&wake) => panic!("lost receiver"),
                () = exercise => (),
            }
        })
        .await
        .unwrap();
    }

    async fn final_frames(additive: bool) {
        let (dial, server) = sockets().await;
        let (mut link, mut peer) = pair(&dial, &server).await;
        let mut pipe = peer.take_control().unwrap();
        let mut bytes = vec![];
        if additive {
            Frame::Message(b"future").write(&mut bytes);
            bytes[4] = 255;
        }
        Frame::Message(b"first").write(&mut bytes);
        Frame::Message(b"last").write(&mut bytes);
        pipe.write_all(&bytes).await.unwrap();
        pipe.shutdown().await.unwrap();
        // The transport has seen FIN. Its control pipe still holds two frames but writes fail.
        link.finish_control().await;
        let (waker, _wakes) = deckhand_os::wake::pair().unwrap();
        let (from, mut read) = mpsc::channel(1);
        let (write, to) = mpsc::channel(1);
        if !additive {
            write.try_send(vec![1]).unwrap();
        }
        // Poll the pump first, so its one input slot is full when the write fails.
        let (view_tx, _views) = views::Inbox::new();
        let (_terminals, requests) = Inputs::new();
        let (_pages, forwards) = mpsc::channel(1);
        tokio::join!(biased; pump(link, from, to, view_tx, requests, forwards, waker), async {
            assert_eq!(read.recv().await.as_deref(), Some(b"first".as_slice()));
            assert_eq!(read.recv().await.as_deref(), Some(b"last".as_slice()));
            assert!(read.recv().await.is_none());
        });
    }

    #[tokio::test]
    async fn write_failure_does_not_cancel_final_input() {
        tokio::time::timeout(Duration::from_secs(1), final_frames(false)).await.unwrap();
    }

    #[tokio::test]
    async fn an_additive_frame_does_not_end_control() {
        tokio::time::timeout(Duration::from_secs(1), final_frames(true)).await.unwrap();
    }

    #[tokio::test]
    async fn a_failed_offer_leaves_the_predecessor_in_service() {
        tokio::time::timeout(Duration::from_secs(1), async {
            let (dial, server) = sockets().await;
            let (old, mut peer) = pair(&dial, &server).await;
            let (mut next, mut failed) = pair(&dial, &server).await;
            let mut pipe = peer.take_control().unwrap();
            let mut closing = failed.take_control().unwrap();
            closing.shutdown().await.unwrap();
            next.finish_control().await;
            let (waker, _wakes) = deckhand_os::wake::pair().unwrap();
            let (offers, mut offered) = mpsc::channel(1);
            let start = Start { peer: old.peer(), targets: vec![server.addr()], offers, waker: waker.clone() };
            let (from, mut read) = mpsc::channel(1);
            let (_write, to) = mpsc::channel(1);
            let mut pumps = JoinSet::new();
            let mut active = Some(old.monitor());
            let (view_tx, _views) = views::Inbox::new();
            let (_terminals, requests) = Inputs::new();
            let (_pages, forwards) = mpsc::channel(1);
            pumps.spawn(pump(old, from, to, view_tx, requests, forwards, waker));
            let handoff = start.next(next, &dial, &mut pumps, &mut active);
            tokio::pin!(handoff);
            tokio::select! {
                biased;
                _ = &mut handoff => panic!("a dead speculative offer retired its predecessor"),
                () = async {
                    let candidate = offered.recv().await.unwrap();
                    candidate.output.closed().await;
                    drop(candidate);
                    let mut bytes = vec![];
                    Frame::Message(b"still live").write(&mut bytes);
                    pipe.write_all(&bytes).await.unwrap();
                    assert_eq!(read.recv().await.as_deref(), Some(b"still live".as_slice()));
                } => {}
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn welcome_then_quiet_heartbeat_and_a_queued_old_close() {
        let addr = SocketAddr::from(([127, 0, 0, 1], 0));
        let data = tempfile::tempdir().unwrap();
        let base = deckhand_os::places::data_v2(data.path());
        std::fs::create_dir(&base).unwrap();
        let mut core = crate::io::tests::core(data.path());
        let edge = MachineEdge::open(&base, addr, false).unwrap();
        let remote = Identity::load_or_create(tempfile::tempdir().unwrap().path()).unwrap();
        let server = quic::Server::bind(addr, &remote, &[edge.identity.public()]).await.unwrap();
        let peer = remote.public();
        let machine = MachineId([12; 8]);
        let info = CoreInfo {
            machine,
            name: Line::cleaned("peer"),
            epoch: Serial::new(1).unwrap(),
            os: Line::cleaned("linux"),
            arch: Line::cleaned("x86_64"),
            managed: true,
            version: None,
            runs_without_login: None,
        };
        let offer = records::PairOffer {
            initiator_machine: machine,
            initiator_key: records::PublicKey(peer),
            initiator_attempt: 1,
            initiator_name: info.name.clone(),
            initiator_addresses: vec![Line::cleaned(&server.addr().to_string())],
            initiator_os: info.os.clone(),
            initiator_arch: info.arch.clone(),
            initiator_version: None,
            initiator_managed: true,
            initiator_runs_without_login: None,
        };
        let initial = core
            .try_unit(|cx| {
                let own = records::PublicKey(edge.identity.public());
                records::set_local_public_key(cx, own);
                let (handle, commit) = records::accept_pair_offer(cx, offer, own, &[])?;
                records::commit_pair_remote(cx, &handle, commit.responder_removal_rev)?;
                records::complete_login(cx, machine, 0)?;
                records::take_pending_effects(cx, machine);
                Ok(records::begin_dial(cx, machine).unwrap())
            })
            .unwrap()
            .unwrap();
        let dial = Dialer::new(addr, &edge.identity, peer, server.addr(), server.addr()).unwrap();
        let (link, other) = pair(&dial, &server).await;
        let dead = || Control {
            input: mpsc::channel(1).1,
            output: mpsc::channel(1).0,
            views: views::Inbox::new().1,
            terminals: Inputs::new().0,
            pages: mpsc::channel(1).0,
            waiting: VecDeque::new(),
            queued: 0,
            monitor: link.monitor(),
            viewer: false,
            welcome: Some(oneshot::channel().0),
        };
        let (offer, offers) = mpsc::channel(1);
        let mut pending = Client { peer, offers, owner: Owner::Initial(initial) };
        offer.try_send(dead()).unwrap();
        assert!(!pending.poll(&mut core, machine, false).unwrap());
        pending.end(&mut core, machine).unwrap();
        assert_eq!(records::current_gen(core.model(), machine), None);
        let generation = core.try_unit(|cx| records::adopt_connection(cx, machine)).unwrap().unwrap().0;
        assert_eq!(generation, ConnGen::FIRST);
        let (send, input) = mpsc::channel(1);
        let (output, mut read) = mpsc::channel(1);
        let (welcome, mut accepted) = oneshot::channel();
        let (replace, offers) = mpsc::channel(1);
        let (_view_tx, views) = views::Inbox::new();
        let (terminals, mut requests) = Inputs::new();
        let control = Control { input, output, views, terminals, pages: mpsc::channel(1).0, waiting: VecDeque::new(), queued: 0, monitor: link.monitor(), viewer: true, welcome: Some(welcome) };
        let mut client = Client { peer, offers, owner: Owner::Live(generation, Box::new(control)) };
        let welcome =
            Welcome { protocol: PROTOCOL.speaks, core: info, store_epoch: StoreEpoch(1), caller: Caller::UserElsewhere { machine: core.model().engine.machine() }, commands: vec![], again: None };
        for malformed in [
            CoreMessage::Pong(Pong { n: Default::default() }),
            CoreMessage::Welcome(Welcome { protocol: PROTOCOL.speaks + 1, ..welcome.clone() }),
            CoreMessage::Welcome(Welcome { caller: Caller::UserHere {}, ..welcome.clone() }),
        ] {
            send.try_send(write(&malformed)).unwrap();
            assert!(!client.poll(&mut core, machine, false).unwrap());
            assert_eq!(records::link_state(core.model(), machine), Some(MachineState::Connecting));
            assert!(accepted.try_recv().is_err());
        }
        send.try_send(write(&CoreMessage::Welcome(welcome))).unwrap();
        assert!(client.poll(&mut core, machine, false).unwrap());
        accepted.try_recv().unwrap();
        let now = core.try_unit(|cx| Ok(cx.now())).unwrap().unwrap();
        let next = |core: &Core| records::Machines::next(core.model(), now).unwrap();
        let first = next(&core);
        assert!(first.since(now.mono) > records::STALE_AFTER);
        replace.try_send(dead()).unwrap();
        assert!(client.poll(&mut core, machine, false).unwrap());
        assert_eq!(records::current_gen(core.model(), machine), Some(generation));
        assert_eq!(next(&core), first, "a poll is not progress");
        let mut observed = link.monitor();
        other.monitor().viewer(false);
        assert_eq!(tokio::time::timeout(Duration::from_secs(1), observed.changed()).await.unwrap(), Some(false));
        assert!(client.poll(&mut core, machine, false).unwrap());
        assert!(next(&core) > first, "a real quiet heartbeat advances the writer's deadline");
        // During FIN, all data tasks stop before the final control frames drain. This is
        // not an individual terminal failure: keep its subscription for the next welcome.
        use deckhand_protocol::{
            frame::{Channel, Grid},
            id::TabId,
            message::{TerminalAttached, TerminalTo},
        };
        let attached = |n, to, channel| {
            CoreMessage::TerminalAttached(TerminalAttached {
                tab: TabId::here(n),
                to,
                channel: Channel::new(channel).unwrap(),
                run: "shell".into(),
                input: Default::default(),
                refused: Default::default(),
                output: Default::default(),
                grid: Grid { cols: 80, rows: 24, width: 0, height: 0 },
                takes: true,
            })
        };
        for n in 1..=4 {
            let ask = core.try_unit(|cx| records::open_terminal(cx, TabId::on(machine, n))).unwrap().unwrap();
            send.try_send(write(&attached(n, TerminalTo::Attach(ask.attach), n as u32))).unwrap();
            assert!(client.poll(&mut core, machine, false).unwrap());
        }
        // Three EOFs arrive together, before control FIN. One channel has been superseded,
        // one detached, only the third is still entitled to ask the peer to resume.
        let superseded = attached(1, TerminalTo::Channel(Channel::MIN), 5);
        let change = core.try_unit(|cx| records::on_core_message(cx, machine, generation, superseded, 128).map_err(|e| e.0)).unwrap().unwrap();
        let Some(TerminalChange::Attached { stream: current, .. }) = change.terminal else { panic!() };
        let detached = TabId::on(machine, 2);
        assert!(core.try_unit(|cx| Ok(records::close_terminal(cx, detached))).unwrap().unwrap().is_some());
        for n in 1..=3 {
            let (channel, reader) = requests.try_recv().unwrap();
            assert_eq!(channel.get(), n);
            drop(reader);
        }
        let Owner::Live(_, control) = &mut client.owner else { panic!() };
        let retry = control.terminals.poll(&mut core).unwrap();
        assert!(matches!(retry.as_slice(),[ClientMessage::TerminalAttach(ask)] if ask.tab==TabId::here(3)));
        assert!(control.terminals.poll(&mut core).unwrap().is_empty(), "no duplicate attach");
        assert!(current.is_current(core.model()));
        assert!(core.try_unit(|cx| Ok(records::close_terminal(cx, detached))).unwrap().unwrap().is_none());
        // The fourth reader closes with the entire pump as its last message drains.
        send.try_send(write(&CoreMessage::Pong(Pong { n: Default::default() }))).unwrap();
        drop(send);
        drop(requests);
        assert!(client.poll(&mut core, machine, false).unwrap());
        assert!(core.try_unit(|cx| Ok(records::close_terminal(cx, TabId::on(machine, 4)))).unwrap().unwrap().is_some());
        // The subscription and EOF belong to the old generation, even after the same key returns.
        let new = core.try_unit(|cx| records::adopt_connection(cx, machine)).unwrap().unwrap().0;
        let mut runner = Runner::new(edge);
        runner.outgoing.clients.insert(machine, client);
        assert!(!runner.outbound(&mut core).unwrap());
        assert_eq!(records::current_gen(core.model(), machine), Some(new));
        assert!(read.try_recv().is_err());
    }
}
