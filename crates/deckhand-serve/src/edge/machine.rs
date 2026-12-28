//! Production machine edge: owns the local Ed25519 identity, derives candidate endpoints,
//! runs the lazy R2 QUIC/TCP listener only while enabled and reachable with authorized peers,
//! and pumps authenticated control frames to the writer alongside R7 pairing probes.

mod outbound;
mod pages;
mod terminals;
mod updates;
mod views;

use std::{
    fs::File,
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    path::Path,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[cfg(test)]
use std::sync::atomic::AtomicU32;

use deckhand_core::{
    engine::{
        inbox::Said,
        outbox::{Next, Outbox, Sending},
    },
    limits::HELLO_WAIT,
    machines as records,
    model::Model,
};
use deckhand_os::wake::Waker;
use deckhand_protocol::id::MachineId;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::{mpsc, watch},
    task::JoinSet,
};

use super::quic::{self, Dialer, Identity, Incoming, Link, Origin, PublicKey, Server};
use crate::link::Reading;

/// Default UDP and TCP port for direct machine links (beside web access on 7433).
pub const DEFAULT_PORT: u16 = 7434;
/// Default production listen address; only bound while enabled, reachable, and paired peers are authorized.
pub const DEFAULT_LISTEN: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), DEFAULT_PORT);

/// Maximum bounded retries for transient listener thread or Tokio runtime creation failures per unchanged auth state.
pub const MAX_START_RETRIES: u32 = 8;

const MAX_HANDSHAKES: usize = 64;
const CONTROL_CHUNK: usize = 64 << 10;
const CANCEL_POLL: Duration = Duration::from_millis(20);
const CONTROL_DRAIN: Duration = Duration::from_millis(250);
const PROBE_BACKOFF_MIN: Duration = Duration::from_millis(50);
const PROBE_BACKOFF_MAX: Duration = Duration::from_millis(250);
const BIND_RETRY_MIN: Duration = Duration::from_millis(100);
const BIND_RETRY_MAX: Duration = Duration::from_secs(2);
const START_RETRY_MIN: Duration = Duration::from_millis(100);
const START_RETRY_MAX: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct AuthSnapshot {
    global_epoch: u64,
    peers: Arc<[(PublicKey, u64)]>,
}

impl AuthSnapshot {
    fn from_core(auth: records::AuthorizedPeers) -> Self {
        let peers: Vec<(PublicKey, u64)> = auth.peers.into_iter().map(|(key, epoch)| (key.0, epoch)).collect();
        Self { global_epoch: auth.global_epoch, peers: peers.into() }
    }

    fn is_empty(&self) -> bool {
        self.peers.is_empty()
    }

    fn keys(&self) -> Vec<PublicKey> {
        self.peers.iter().map(|(key, _)| *key).collect()
    }

    fn peer_epoch(&self, key: &PublicKey) -> Option<u64> {
        self.peers.binary_search_by_key(key, |(k, _)| *k).ok().map(|idx| self.peers[idx].1)
    }

    fn has_revocation_since(&self, prev: &Self) -> bool {
        self.global_epoch != prev.global_epoch || prev.peers.iter().any(|(key, epoch)| self.peer_epoch(key) != Some(*epoch))
    }

    fn still_valid(&self, accepted: &Self, peer: &PublicKey) -> bool {
        self.global_epoch == accepted.global_epoch && accepted.peer_epoch(peer).is_some() && self.peer_epoch(peer) == accepted.peer_epoch(peer)
    }
}

/// One pair of queues per authenticated R2 generation. Neither end can be rebound to a successor.
/// Backpressure stops only this pump: one complete input and one bounded output chunk can wait.
pub(crate) struct Mailbox {
    key: PublicKey,
    accepted: AuthSnapshot,
    welcomed: Arc<AtomicBool>,
    pub(crate) input: mpsc::Receiver<Said>,
    output: Option<mpsc::Sender<Vec<u8>>>,
    pub(crate) views: Outbox,
    view_tx: mpsc::Sender<Sending>,
    pub(crate) terminals: terminals::Outputs,
}

struct Deliveries {
    welcomed: Arc<AtomicBool>,
    control: mpsc::Receiver<Vec<u8>>,
    views: mpsc::Receiver<Sending>,
    terminals: mpsc::Sender<terminals::Port>,
}

impl Mailbox {
    fn pair(key: PublicKey, accepted: AuthSnapshot) -> (Self, mpsc::Sender<Said>, Deliveries) {
        let (from, input) = mpsc::channel(1);
        let (output, control) = mpsc::channel(1);
        let (view_tx, views) = mpsc::channel(1);
        let (terminals, offers) = terminals::Outputs::new();
        let welcomed = Arc::new(AtomicBool::new(false));
        let deliveries = Deliveries { welcomed: welcomed.clone(), control, views, terminals: offers };
        (Self { key, accepted, welcomed, input, output: Some(output), views: Outbox::default(), view_tx, terminals }, from, deliveries)
    }

    pub(crate) fn welcome(&self) {
        self.welcomed.store(true, Ordering::Release);
    }

    pub(crate) fn flush_views(&mut self) -> bool {
        let Ok(room) = self.view_tx.try_reserve() else { return false };
        match self.views.take() {
            Next::Send(next) => room.send(next),
            Next::AskForView => return true,
            Next::Nothing => (),
        }
        false
    }

    pub(crate) fn write(&self, bytes: &[u8]) -> io::Result<usize> {
        let room = self.output.as_ref().expect("output still open").try_reserve().map_err(|e| match e {
            mpsc::error::TrySendError::Full(_) => io::ErrorKind::WouldBlock,
            mpsc::error::TrySendError::Closed(_) => io::ErrorKind::BrokenPipe,
        })?;
        let bytes = &bytes[..bytes.len().min(CONTROL_CHUNK)];
        room.send(bytes.to_vec());
        Ok(bytes.len())
    }

    pub(crate) fn finish(&mut self) {
        self.output = None; // The pump receives EOF after the final queued chunk.
    }

    pub(crate) fn current(&self, model: &Model, runner: &Runner, machine: MachineId) -> bool {
        runner.last.still_valid(&self.accepted, &self.key) && records::machine_for_key(model, records::PublicKey(self.key)) == Some(machine)
    }

    /// The writer checks the committed model, not the last watch update: another command
    /// in this same round may have removed and re-paired even the very same key.
    pub(crate) fn machine(&self, model: &Model) -> Option<MachineId> {
        let machine = records::machine_for_key(model, records::PublicKey(self.key))?;
        let now = AuthSnapshot::from_core(records::authorized_peers(model));
        (now.still_valid(&self.accepted, &self.key) && !self.input.is_closed()).then_some(machine)
    }
}

struct Pump {
    link: Link,
    input: mpsc::Sender<Said>,
    output: Deliveries,
    waker: Option<Waker>,
}

impl Pump {
    async fn run(mut self, accepted: AuthSnapshot, auth: watch::Receiver<AuthSnapshot>) {
        let key = self.link.peer();
        let (read_half, write_half) = tokio::io::split(self.link.take_control().expect("new R2 link"));
        let wake = || {
            if let Some(waker) = &self.waker {
                waker.wake();
            }
        };
        // Drop both pipe halves with these futures before waiting for the driver.
        // Late input must not fill a buffer the writer no longer consumes.
        let incoming = async {
            let mut read = read_half;
            let mut frames = Reading::default();
            frames.begins(0); // No line mode on a machine link.
            let mut buf = vec![0; CONTROL_CHUNK];
            let mut first = true;
            // Reserve before decoding: a stalled writer never costs another full frame.
            while let Ok(room) = self.input.reserve().await {
                loop {
                    match frames.next() {
                        Ok(Some(said)) => {
                            first = false;
                            room.send(said);
                            wake();
                            break;
                        }
                        Ok(None) => {}
                        Err(_) => return false,
                    }
                    let Ok(n @ 1..) = read.read(&mut buf).await else { return first };
                    frames.came(&buf[..n]);
                }
            }
            false
        };
        let outgoing = async {
            let mut write = write_half;
            // Nothing is sent until the engine answers the first bounded message.
            let Ok(Some(mut bytes)) = tokio::time::timeout(HELLO_WAIT, self.output.control.recv()).await else { return false };
            loop {
                wake(); // room for the writer again, even if this write stalls
                if self.input.is_closed() || !auth.borrow().still_valid(&accepted, &key) || write.write_all(&bytes).await.is_err() {
                    return false;
                }
                let Some(next) = self.output.control.recv().await else { return write.shutdown().await.is_ok() };
                bytes = next;
            }
        };
        // The initiating viewer chooses the heartbeat cadence in both directions.
        let mut cadence = self.link.monitor();
        let follow = async {
            while let Some(fast) = cadence.changed().await {
                cadence.viewer(fast);
            }
            std::future::pending::<()>().await;
        };
        let mut changes = auth.clone();
        let until_closed = async {
            let probe = tokio::select! {
                biased;
                probe = incoming => if probe { true } else { return },
                _ = self.input.closed() => return,
                finished = outgoing => if finished { false } else { return },
                // Auxiliary EOF is never control EOF. In particular it must not cancel
                // a last refusal or the FIN drain if both data queues closed first.
                _ = async {
                    let _ = tokio::join!(views::send(&self.link, self.output.views, &self.waker), terminals::send(&self.link, self.output.terminals, &self.output.welcomed, &self.waker));
                    std::future::pending::<()>().await;
                } => unreachable!(),
            };
            // A probe already half-closed. Replacement may retire its provisional mailbox,
            // but must not abort its FIN. Revocation cancels either drain immediately.
            if probe {
                let _ = tokio::time::timeout(CONTROL_DRAIN, self.link.wait_peer_closed()).await;
            } else {
                tokio::select! {
                    _ = self.input.closed() => {}
                    _ = tokio::time::timeout(CONTROL_DRAIN, self.link.finish_control()) => {}
                }
            }
        };
        tokio::select! {
            biased;
            _ = changes.wait_for(|now| !now.still_valid(&accepted, &key)) => {}
            _ = until_closed => {}
            _ = follow => {}
        }
    }
}

struct EdgeState {
    bound: Option<SocketAddr>,
    worker: Option<thread::JoinHandle<()>>,
    worker_gen: u64,
    running: bool,
    shutting_down: bool,
    accepted: u64,
    incoming: Vec<Mailbox>,
    starts: Option<mpsc::Sender<outbound::Work>>,
    start_failures: u32,
    next_start_retry: Option<Instant>,
    retry_min: Duration,
    retry_max: Duration,
    waker: Option<Waker>,
}

/// Shared production edge backing both [`crate::machines::Edge`] (R7 pairing) and [`Runner`] (core loop).
pub struct MachineEdge {
    releases: Arc<updates::Releases>,
    identity: Identity,
    origin: Origin,
    goes_on: bool,
    listen: SocketAddr,
    state: Mutex<EdgeState>,
    notify: Condvar,
    authorized: watch::Sender<AuthSnapshot>,
    accepted_tx: watch::Sender<u64>,
    stopped: AtomicBool,
    #[cfg(test)]
    fail_spawns: AtomicU32,
    #[cfg(test)]
    fail_runtimes: AtomicU32,
    #[cfg(test)]
    spawn_attempts: AtomicU32,
}

impl MachineEdge {
    /// Load or create the machine identity while the caller already holds the core lock on `data_v2`.
    pub fn open_with_lock(data_v2: &Path, lock: &File, listen: SocketAddr, goes_on: bool) -> io::Result<Arc<Self>> {
        let (identity, origin) = Identity::open_with_lock(data_v2, lock)?;
        Ok(Self::from_identity(identity, origin, listen, goes_on, data_v2))
    }

    /// Load or create the machine identity taking the directory lock itself (for isolated tests/callers).
    pub fn open(data_v2: &Path, listen: SocketAddr, goes_on: bool) -> io::Result<Arc<Self>> {
        let (identity, origin) = Identity::open(data_v2)?;
        Ok(Self::from_identity(identity, origin, listen, goes_on, data_v2))
    }

    fn from_identity(identity: Identity, origin: Origin, listen: SocketAddr, goes_on: bool, data_v2: &Path) -> Arc<Self> {
        let (authorized, _) = watch::channel(AuthSnapshot::default());
        let (accepted_tx, _) = watch::channel(0u64);
        Arc::new(Self {
            releases: Arc::new(updates::Releases::new(data_v2)),
            identity,
            origin,
            goes_on,
            listen,
            state: Mutex::new(EdgeState {
                bound: None,
                worker: None,
                worker_gen: 0,
                running: false,
                shutting_down: false,
                accepted: 0,
                incoming: vec![],
                starts: None,
                start_failures: 0,
                next_start_retry: None,
                retry_min: START_RETRY_MIN,
                retry_max: START_RETRY_MAX,
                waker: None,
            }),
            notify: Condvar::new(),
            authorized,
            accepted_tx,
            stopped: AtomicBool::new(false),
            #[cfg(test)]
            fail_spawns: AtomicU32::new(0),
            #[cfg(test)]
            fail_runtimes: AtomicU32::new(0),
            #[cfg(test)]
            spawn_attempts: AtomicU32::new(0),
        })
    }

    /// Register the core loop waker so transient runtime build failures wake the loop for bounded retry.
    pub fn set_waker(&self, waker: Waker) {
        self.state.lock().unwrap().waker = Some(waker);
    }

    /// How the private identity was obtained on startup.
    pub fn origin(&self) -> Origin {
        self.origin
    }

    /// The bound UDP/TCP address while the R2 listener is active, or `None` when stopped.
    pub fn bound_addr(&self) -> Option<SocketAddr> {
        self.state.lock().unwrap().bound
    }

    /// True while the R2 listener is bound and accepting authorized peers.
    pub fn is_listening(&self) -> bool {
        self.bound_addr().is_some()
    }

    /// True while incoming or outgoing machine links need the edge thread.
    pub fn has_worker(&self) -> bool {
        self.state.lock().unwrap().running
    }

    /// Number of mutually authenticated, currently authorized incoming machine links admitted.
    pub fn accepted_count(&self) -> u64 {
        self.state.lock().unwrap().accepted
    }

    /// Number of consecutive transient start failures recorded for the current unchanged auth state.
    pub fn start_failures(&self) -> u32 {
        self.state.lock().unwrap().start_failures
    }

    /// Block until the listener binds and returns its address, or `None` if `timeout` elapses first.
    pub fn wait_listening(&self, timeout: Duration) -> Option<SocketAddr> {
        let state = self.state.lock().unwrap();
        let (state, _) = self.notify.wait_timeout_while(state, timeout, |s| s.bound.is_none() && !s.shutting_down).unwrap();
        state.bound
    }

    /// Block until the listener has closed its port and the worker has exited, or `false` on timeout.
    pub fn wait_stopped(&self, timeout: Duration) -> bool {
        let state = self.state.lock().unwrap();
        let (state, _) = self.notify.wait_timeout_while(state, timeout, |s| s.bound.is_some() || s.running).unwrap();
        state.bound.is_none() && !state.running
    }

    /// Block until at least `count` authorized incoming links have been admitted, or `false` on timeout.
    pub fn wait_accepted(&self, count: u64, timeout: Duration) -> bool {
        let state = self.state.lock().unwrap();
        let (state, _) = self.notify.wait_timeout_while(state, timeout, |s| s.accepted < count && !s.shutting_down).unwrap();
        state.accepted >= count
    }

    /// Wait asynchronously until at least `count` authorized incoming links have been admitted, or `false` on shutdown.
    pub async fn wait_accepted_async(&self, count: u64) -> bool {
        let mut rx = self.accepted_tx.subscribe();
        loop {
            if *rx.borrow_and_update() >= count {
                return true;
            }
            if self.stopped.load(Ordering::Acquire) {
                return false;
            }
            if rx.changed().await.is_err() {
                return *rx.borrow() >= count;
            }
        }
    }

    /// Remaining delay until the next bounded start retry, if a transient thread/runtime start failure is pending.
    pub fn retry_after(&self) -> Option<Duration> {
        let state = self.state.lock().unwrap();
        if state.shutting_down || state.running || self.authorized.borrow().is_empty() || state.start_failures == 0 || state.start_failures >= MAX_START_RETRIES {
            return None;
        }
        Some(state.next_start_retry.map_or(Duration::ZERO, |at| at.saturating_duration_since(Instant::now())))
    }

    /// Apply a new authorized snapshot (with monotonic revocation epochs) without blocking the core writer.
    fn apply_auth(self: &Arc<Self>, snapshot: AuthSnapshot) {
        let mut state = self.state.lock().unwrap();
        if state.shutting_down {
            return;
        }
        let non_empty = !snapshot.is_empty();
        self.authorized.send_replace(snapshot);
        state.start_failures = 0;
        state.next_start_retry = None;
        if non_empty && !state.running {
            self.try_spawn_locked(&mut state);
        }
        self.notify.notify_all();
    }

    /// Retry starting the listener thread after a transient failure once its backoff expires (bounded by [`MAX_START_RETRIES`]).
    fn maybe_retry_start(self: &Arc<Self>) {
        let mut state = self.state.lock().unwrap();
        if state.shutting_down || state.running || self.authorized.borrow().is_empty() {
            return;
        }
        if state.start_failures >= MAX_START_RETRIES {
            return;
        }
        if state.next_start_retry.is_some_and(|at| Instant::now() < at) {
            return;
        }
        self.try_spawn_locked(&mut state);
        self.notify.notify_all();
    }

    fn try_spawn_locked(self: &Arc<Self>, state: &mut EdgeState) {
        #[cfg(test)]
        {
            self.spawn_attempts.fetch_add(1, Ordering::Relaxed);
            let remaining = self.fail_spawns.load(Ordering::Acquire);
            if remaining > 0 && self.fail_spawns.compare_exchange(remaining, remaining - 1, Ordering::AcqRel, Ordering::Acquire).is_ok() {
                self.record_start_failure_locked(state);
                return;
            }
        }
        let prev = Arc::new(Mutex::new(state.worker.take()));
        let prev_for_thread = prev.clone();
        let epoch = state.worker_gen.wrapping_add(1);
        state.worker_gen = epoch;
        state.running = true;
        let edge = self.clone();
        let (send, starts) = mpsc::channel(2 * records::MACHINES_MAX);
        match thread::Builder::new().name("machine-edge".into()).spawn(move || {
            let old = prev_for_thread.lock().unwrap().take();
            edge.run_edge(epoch, old, starts);
        }) {
            Ok(handle) => {
                state.starts = Some(send);
                state.worker = Some(handle);
            }
            Err(_) => {
                state.running = false;
                state.worker = prev.lock().unwrap().take();
                self.record_start_failure_locked(state);
            }
        }
    }

    fn record_start_failure_locked(&self, state: &mut EdgeState) {
        state.start_failures = state.start_failures.saturating_add(1);
        if state.start_failures < MAX_START_RETRIES {
            let shift = (state.start_failures - 1).min(16);
            let delay = state.retry_min.checked_mul(1u32 << shift).unwrap_or(state.retry_max).min(state.retry_max);
            state.next_start_retry = Some(Instant::now() + delay);
        } else {
            state.next_start_retry = None;
        }
        if let Some(waker) = &state.waker {
            waker.wake();
        }
        self.notify.notify_all();
    }

    /// Stop the runtime, revoke all active links and in-flight handshakes, and join the edge thread.
    pub fn shutdown(&self) {
        self.stopped.store(true, Ordering::Release);
        let worker = {
            let mut state = self.state.lock().unwrap();
            state.shutting_down = true;
            state.incoming.clear();
            state.next_start_retry = None;
            let global_epoch = self.authorized.borrow().global_epoch.saturating_add(1);
            self.authorized.send_replace(AuthSnapshot { global_epoch, peers: Arc::from([]) });
            self.accepted_tx.send_replace(state.accepted);
            self.notify.notify_all();
            state.worker.take()
        };
        if let Some(handle) = worker {
            let _ = handle.join();
        }
        self.notify.notify_all();
    }

    fn build_runtime(&self) -> io::Result<tokio::runtime::Runtime> {
        #[cfg(test)]
        {
            let remaining = self.fail_runtimes.load(Ordering::Acquire);
            if remaining > 0 && self.fail_runtimes.compare_exchange(remaining, remaining - 1, Ordering::AcqRel, Ordering::Acquire).is_ok() {
                return Err(io::Error::other("injected runtime creation failure"));
            }
        }
        tokio::runtime::Builder::new_current_thread().enable_all().build()
    }

    fn run_edge(self: Arc<Self>, epoch: u64, prev: Option<thread::JoinHandle<()>>, starts: mpsc::Receiver<outbound::Work>) {
        struct Cleanup<'a>(&'a MachineEdge, u64);
        impl Drop for Cleanup<'_> {
            fn drop(&mut self) {
                let mut state = self.0.state.lock().unwrap();
                if state.worker_gen == self.1 {
                    state.bound = None;
                    state.running = false;
                    self.0.notify.notify_all();
                }
            }
        }
        let _cleanup = Cleanup(&self, epoch);
        if let Some(prev) = prev {
            let _ = prev.join();
        }
        let rt = match self.build_runtime() {
            Ok(rt) => {
                let mut state = self.state.lock().unwrap();
                if state.worker_gen == epoch {
                    state.start_failures = 0;
                    state.next_start_retry = None;
                }
                rt
            }
            Err(_) => {
                drop(starts);
                let mut state = self.state.lock().unwrap();
                if state.worker_gen == epoch {
                    if let Some(waker) = &state.waker {
                        waker.wake();
                    }
                    state.bound = None;
                    state.running = false;
                    if !state.shutting_down && !self.authorized.borrow().is_empty() {
                        self.record_start_failure_locked(&mut state);
                    } else {
                        self.notify.notify_all();
                    }
                }
                return;
            }
        };
        rt.block_on(self.runtime(starts));
    }

    async fn listener_loop(&self) {
        let mut rx = self.authorized.subscribe();
        let mut retry = BIND_RETRY_MIN;
        loop {
            let mut current = rx.borrow_and_update().clone();
            if current.is_empty() || self.stopped.load(Ordering::Acquire) {
                let mut state = self.state.lock().unwrap();
                state.bound = None;
                if !state.shutting_down && !self.authorized.borrow().is_empty() {
                    continue;
                }
                self.notify.notify_all();
                return;
            }
            let keys = current.keys();
            let mut server = match Server::bind(self.listen, &self.identity, &keys).await {
                Ok(server) => {
                    retry = BIND_RETRY_MIN;
                    self.state.lock().unwrap().bound = Some(server.addr());
                    self.notify.notify_all();
                    server
                }
                Err(_) => {
                    self.state.lock().unwrap().bound = None;
                    self.notify.notify_all();
                    tokio::select! {
                        biased;
                        _ = rx.changed() => {}
                        _ = tokio::time::sleep(retry) => {
                            retry = (retry * 2).min(BIND_RETRY_MAX);
                        }
                    }
                    continue;
                }
            };
            let mut pumps = JoinSet::new();
            let mut handshakes: JoinSet<(AuthSnapshot, io::Result<Incoming>)> = JoinSet::new();
            loop {
                tokio::select! {
                    biased;
                    changed = rx.changed() => {
                        let next = rx.borrow_and_update().clone();
                        if changed.is_err() || next.is_empty() || self.stopped.load(Ordering::Acquire) {
                            self.state.lock().unwrap().bound = None;
                            self.notify.notify_all();
                            handshakes.abort_all();
                            drop(server);
                            tokio::task::yield_now().await;
                            break;
                        }
                        let any_revoked = next.has_revocation_since(&current);
                        let keys = next.keys();
                        if server.refresh(&self.identity, &keys).is_err() {
                            self.state.lock().unwrap().bound = None;
                            self.notify.notify_all();
                            handshakes.abort_all();
                            drop(server);
                            tokio::task::yield_now().await;
                            break;
                        }
                        if any_revoked {
                            handshakes.abort_all();
                        }
                        current = next;
                    }
                    _ = pumps.join_next(), if !pumps.is_empty() => {
                        let mut state = self.state.lock().unwrap();
                        state.incoming.retain(|mailbox| !mailbox.input.is_closed());
                        if let Some(waker) = &state.waker {
                            waker.wake();
                        }
                    }
                    done = handshakes.join_next(), if !handshakes.is_empty() => {
                        if let Some(Ok((accepted_auth, Ok(incoming)))) = done {
                            let latest = rx.borrow().clone();
                            match incoming {
                                Incoming::Machine(link) => {
                                    // Fence against any revocation that occurred after this handshake was accepted,
                                    // even if authorization was quickly restored to the same key set.
                                    let peer = link.peer();
                                    if !self.stopped.load(Ordering::Acquire) && latest.still_valid(&accepted_auth, &peer) {
                                        let (mailbox, input, output) = Mailbox::pair(peer, accepted_auth.clone());
                                        let (count, waker) = {
                                            let mut state = self.state.lock().unwrap();
                                            if state.shutting_down || state.incoming.len() >= MAX_HANDSHAKES {
                                                continue;
                                            }
                                            state.incoming.push(mailbox);
                                            state.accepted += 1;
                                            (state.accepted, state.waker.clone())
                                        };
                                        let pump = Pump { link, input, output, waker };
                                        pumps.spawn(pump.run(accepted_auth, rx.clone()));
                                        self.accepted_tx.send_replace(count);
                                        self.notify.notify_all();
                                    } else {
                                        drop(link);
                                    }
                                }
                                Incoming::Update(door) => {
                                    if !self.stopped.load(Ordering::Acquire) && latest.still_valid(&accepted_auth, &door.peer()) {
                                        pumps.spawn(self.releases.clone().receive(door, accepted_auth, rx.clone()));
                                    }
                                }
                            }
                        }
                    }
                    got = server.accept() => {
                        match got {
                            Ok(pending) => {
                                if handshakes.len() < MAX_HANDSHAKES {
                                    let snap = current.clone();
                                    handshakes.spawn(async move { (snap, pending.finish().await) });
                                } else {
                                    drop(pending);
                                }
                            }
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                            Err(_) => {
                                self.state.lock().unwrap().bound = None;
                                self.notify.notify_all();
                                handshakes.abort_all();
                                drop(server);
                                tokio::task::yield_now().await;
                                break;
                            }
                        }
                    }
                }
            }
            {
                let mut state = self.state.lock().unwrap();
                state.bound = None;
            }
            self.notify.notify_all();
            pumps.shutdown().await;
            let mut state = self.state.lock().unwrap();
            state.incoming.clear();
            if let Some(waker) = &state.waker {
                waker.wake();
            }
            self.notify.notify_all();
        }
    }
}

impl Drop for MachineEdge {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl crate::machines::Edge for MachineEdge {
    fn public(&self) -> [u8; 32] {
        self.identity.public()
    }

    fn created_identity(&self) -> bool {
        self.origin == Origin::CreatedFirst && !self.goes_on
    }

    fn addresses(&self) -> Vec<SocketAddr> {
        let bound = self.state.lock().unwrap().bound;
        if !self.listen.ip().is_unspecified() {
            if let Some(addr) = bound {
                return vec![addr];
            }
            if self.listen.port() != 0 && !self.listen.ip().is_multicast() {
                return vec![self.listen];
            }
            return Vec::new();
        }
        let port = bound.map_or(self.listen.port(), |addr| addr.port());
        rank_candidates(local_interface_ips(), port, self.listen.is_ipv4())
    }

    fn direct(&self, peer: crate::machines::Identity, addresses: &[SocketAddr], until: Instant, stop: &dyn Fn() -> bool) -> bool {
        let cancelled = || self.stopped.load(Ordering::Acquire) || stop();
        if cancelled() || Instant::now() >= until || peer.key.0 == self.identity.public() || peer.key.0 == [0; 32] {
            return false;
        }
        let targets = sanitize_targets(addresses);
        if targets.is_empty() {
            return false;
        }
        let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
            return false;
        };
        rt.block_on(async {
            let mut backoff = PROBE_BACKOFF_MIN;
            while !cancelled() && Instant::now() < until {
                let mut probes: JoinSet<io::Result<quic::Candidate>> = JoinSet::new();
                for &addr in &targets {
                    let Ok(dialer) = Dialer::new(client_bind(addr), &self.identity, peer.key.0, addr, addr) else {
                        continue;
                    };
                    probes.spawn(async move { dialer.probe_candidate().await });
                }
                if probes.is_empty() {
                    return false;
                }
                let mut winner = None;
                while !probes.is_empty() {
                    tokio::select! {
                        biased;
                        () = wait_cancel(until, &cancelled) => {
                            probes.abort_all();
                            return false;
                        }
                        res = probes.join_next() => {
                            if let Some(Ok(Ok(candidate))) = res {
                                winner = Some(candidate);
                                break;
                            }
                        }
                    }
                }
                probes.abort_all();
                if let Some(candidate) = winner {
                    // Never select (`1u8`) an attempt once cancelled or past deadline.
                    if cancelled() || Instant::now() >= until {
                        drop(candidate);
                        return false;
                    }
                    // Wait until selection (`1u8`) actually reaches the receiver and its Link processes
                    // the half-closed probe control stream over QUIC or TCP/yamux.
                    let elected = tokio::select! {
                        biased;
                        () = wait_cancel(until, &cancelled) => return false,
                        res = candidate.elect_probe() => res,
                    };
                    if cancelled() || Instant::now() >= until {
                        return false;
                    }
                    if elected.is_ok() {
                        return true;
                    }
                }
                let pause_until = (Instant::now() + backoff).min(until);
                while !cancelled() && Instant::now() < pause_until {
                    let step = pause_until.saturating_duration_since(Instant::now()).min(CANCEL_POLL);
                    tokio::time::sleep(step).await;
                }
                backoff = (backoff * 2).min(PROBE_BACKOFF_MAX);
            }
            false
        })
    }
}

/// Core-loop owner of [`MachineEdge`]: syncs authorized peers cheaply on each turn and shuts down on drop.
pub struct Runner {
    edge: Arc<MachineEdge>,
    last: AuthSnapshot,
    outgoing: outbound::Outgoing,
}

impl Runner {
    pub fn new(edge: Arc<MachineEdge>) -> Self {
        Self { edge, last: AuthSnapshot::default(), outgoing: outbound::Outgoing::default() }
    }

    pub fn set_waker(&self, waker: Waker) {
        self.edge.set_waker(waker);
    }

    /// Reconcile the listener against committed, enabled paired records (preserving revocation epochs)
    /// and perform bounded start retries without blocking the core writer.
    pub fn sync(&mut self, model: &Model) {
        self.edge.releases.init(model, self.edge.identity.public());
        let auth = AuthSnapshot::from_core(records::authorized_peers(model));
        if auth != self.last {
            self.last = auth.clone();
            self.edge.apply_auth(auth);
        } else if !self.last.is_empty() {
            self.edge.maybe_retry_start();
        }
    }

    /// Keep transport acceptance order, even when a later hello finishes first.
    pub(crate) fn incoming(&self) -> Vec<Mailbox> {
        std::mem::take(&mut self.edge.state.lock().unwrap().incoming)
    }

    /// Next bounded start retry deadline if a transient thread/runtime startup failure is pending.
    pub fn retry_after(&self) -> Option<Duration> {
        self.edge.retry_after()
    }

    pub fn edge(&self) -> &Arc<MachineEdge> {
        &self.edge
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.edge.shutdown();
    }
}

async fn wait_cancel(until: Instant, cancelled: &dyn Fn() -> bool) {
    loop {
        if cancelled() {
            return;
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        tokio::time::sleep(left.min(CANCEL_POLL)).await;
    }
}

fn client_bind(target: SocketAddr) -> SocketAddr {
    match target.ip() {
        IpAddr::V4(ip) if ip.is_loopback() => SocketAddr::from(([127, 0, 0, 1], 0)),
        IpAddr::V4(_) => SocketAddr::from(([0, 0, 0, 0], 0)),
        IpAddr::V6(ip) if ip.is_loopback() => SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], 0)),
        IpAddr::V6(_) => SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 0], 0)),
    }
}

fn sanitize_targets(addresses: &[SocketAddr]) -> Vec<SocketAddr> {
    let mut out = Vec::new();
    for &addr in addresses {
        if addr.port() == 0 || addr.ip().is_unspecified() || addr.ip().is_multicast() {
            continue;
        }
        if !out.contains(&addr) {
            out.push(addr);
            if out.len() >= records::ADDRESSES_MAX {
                break;
            }
        }
    }
    out
}

fn rank_candidates(ips: impl IntoIterator<Item = IpAddr>, port: u16, ipv4_only: bool) -> Vec<SocketAddr> {
    if port == 0 {
        return Vec::new();
    }
    let mut ranked: Vec<(u8, IpAddr)> = ips
        .into_iter()
        .filter_map(|ip| match ip {
            IpAddr::V4(v4) => {
                if v4.is_unspecified() || v4.is_loopback() || v4.is_link_local() || v4.is_multicast() || v4.is_broadcast() {
                    return None;
                }
                let octets = v4.octets();
                let tier = if octets[0] == 100 && (octets[1] & 0xc0) == 64 {
                    0
                } else if v4.is_private() {
                    1
                } else {
                    2
                };
                Some((tier, IpAddr::V4(v4)))
            }
            IpAddr::V6(v6) => {
                if ipv4_only || v6.is_unspecified() || v6.is_loopback() || v6.is_multicast() || (v6.segments()[0] & 0xffc0) == 0xfe80 {
                    return None;
                }
                let tier = if (v6.segments()[0] & 0xfe00) == 0xfc00 { 1 } else { 2 };
                Some((tier, IpAddr::V6(v6)))
            }
        })
        .collect();
    ranked.sort_unstable();
    ranked.dedup_by_key(|(_, ip)| *ip);
    ranked.truncate(records::ADDRESSES_MAX);
    ranked.into_iter().map(|(_, ip)| SocketAddr::new(ip, port)).collect()
}

struct IfAddrs(*mut libc::ifaddrs);
impl Drop for IfAddrs {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` came from a successful `getifaddrs` call and is freed once.
            unsafe { libc::freeifaddrs(self.0) };
        }
    }
}

fn local_interface_ips() -> Vec<IpAddr> {
    let mut head = std::ptr::null_mut();
    // SAFETY: `head` is a valid out-pointer for `getifaddrs`.
    if unsafe { libc::getifaddrs(&mut head) } != 0 || head.is_null() {
        return Vec::new();
    }
    let _guard = IfAddrs(head);
    let mut out = Vec::new();
    let mut ptr = head;
    while !ptr.is_null() {
        // SAFETY: `ptr` walks the non-null linked list owned by `_guard`.
        let ifa = unsafe { &*ptr };
        ptr = ifa.ifa_next;
        if ifa.ifa_addr.is_null() {
            continue;
        }
        let up = (ifa.ifa_flags & (libc::IFF_UP as u32)) != 0;
        let loopback = (ifa.ifa_flags & (libc::IFF_LOOPBACK as u32)) != 0;
        if !up || loopback {
            continue;
        }
        // SAFETY: `ifa_addr` is non-null and points to a valid `sockaddr` header.
        let family = i32::from(unsafe { (*ifa.ifa_addr).sa_family });
        match family {
            libc::AF_INET => {
                // SAFETY: `sa_family == AF_INET` guarantees a `sockaddr_in` payload.
                let sin = unsafe { &*(ifa.ifa_addr.cast::<libc::sockaddr_in>()) };
                out.push(IpAddr::V4(Ipv4Addr::from(sin.sin_addr.s_addr.to_ne_bytes())));
            }
            libc::AF_INET6 => {
                // SAFETY: `sa_family == AF_INET6` guarantees a `sockaddr_in6` payload.
                let sin6 = unsafe { &*(ifa.ifa_addr.cast::<libc::sockaddr_in6>()) };
                out.push(IpAddr::V6(Ipv6Addr::from(sin6.sin6_addr.s6_addr)));
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{edge::quic::Transport, io::tests::core as make_test_core, machines::Edge};
    use deckhand_core::{
        engine::{Core, Handle},
        machines::{PairOffer, PublicKey as CoreKey},
    };
    use deckhand_os::{lock, places, poll, wake};
    use deckhand_protocol::{
        command::desk::{MachineRemove, MachineSetEnabled, MachineSetReachable},
        id::MachineId,
        text::Line,
    };
    use std::{
        fs,
        os::{fd::AsFd, unix::fs::PermissionsExt},
    };

    fn loopback_zero() -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], 0))
    }

    fn quic_id() -> Identity {
        Identity::load_or_create(tempfile::tempdir().unwrap().path()).unwrap()
    }

    fn commit_peer(core: &mut Core, own_key: CoreKey, peer_id: MachineId, peer_key: CoreKey, name: &str, attempt: u64) {
        let offer = PairOffer {
            initiator_machine: peer_id,
            initiator_key: peer_key,
            initiator_attempt: attempt,
            initiator_name: Line::cleaned(name),
            initiator_addresses: vec![],
            initiator_os: Line::cleaned("linux"),
            initiator_arch: Line::cleaned("x86_64"),
            initiator_version: None,
            initiator_managed: true,
            initiator_runs_without_login: Some(true),
        };
        core.try_unit(|cx| {
            let (handle, commit) = records::accept_pair_offer(cx, offer, own_key, &[])?;
            records::commit_pair_remote(cx, &handle, commit.responder_removal_rev)?;
            Ok(())
        })
        .unwrap()
        .unwrap();
    }

    fn setup_edge_with_peers() -> (tempfile::TempDir, Core, Arc<MachineEdge>, Runner, Identity, Identity, MachineId, MachineId) {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path();
        places::Cores::of(data).make().unwrap();
        places::close_to_others(data).unwrap();
        let mut core = make_test_core(data);
        let edge = MachineEdge::open(&places::data_v2(data), loopback_zero(), false).unwrap();
        let own = CoreKey(edge.public());
        core.try_unit(|cx| {
            records::set_local_public_key(cx, own);
            MachineSetReachable { on: true }.run(cx).map(drop)
        })
        .unwrap()
        .unwrap();
        let peer_a = quic_id();
        let peer_b = quic_id();
        let id_a = MachineId([11; 8]);
        let id_b = MachineId([12; 8]);
        commit_peer(&mut core, own, id_a, CoreKey(peer_a.public()), "peer-a", 1);
        commit_peer(&mut core, own, id_b, CoreKey(peer_b.public()), "peer-b", 2);
        let mut runner = Runner::new(edge.clone());
        runner.sync(core.model());
        assert!(edge.wait_listening(Duration::from_secs(2)).is_some());
        (tmp, core, edge, runner, peer_a, peer_b, id_a, id_b)
    }

    use crate::link::Links;
    use deckhand_core::engine::io::{Event, MessageBus, Sent};
    use deckhand_protocol::{
        frame::Frame,
        hello::{Client, Hello, MachineHello, write_hello},
        message::{ClientMessage, Ping, ViewSubscribe, write},
        version::PROTOCOL,
        view::{Selector, TheMirror},
    };

    fn hello(machine: MachineId) -> Vec<u8> {
        write_hello(&Hello { protocol: PROTOCOL, client: Client::Machine(MachineHello { machine, name: Line::cleaned("peer") }), run: None, version: None })
    }

    #[test]
    fn writer_fences_idle_and_queued_links_without_waiting_for_the_pump() {
        use crate::link::{Around, live};
        use deckhand_holder_wire::Moment;
        use std::cell::Cell;

        let (_tmp, mut core, _edge, runner, a, b, id_a, id_b) = setup_edge_with_peers();
        let mut links = Links::new().unwrap();
        let peer = |key, machine| {
            let (mailbox, tx, rx) = Mailbox::pair(key, runner.last.clone());
            links.incoming(core.model(), vec![mailbox]);
            tx.try_send(Said::Message(hello(machine))).unwrap();
            (tx, rx)
        };
        let (first, _rx) = peer(a.public(), id_a);
        let (second, mut output) = peer(b.public(), id_b);
        links.hear(false);
        while let Some(event) = links.next() {
            links.dispatch(&mut core, event).unwrap();
        }
        let ids: Vec<_> = core.model().engine.links().map(|(id, _)| *id).collect();
        assert_eq!(ids.len(), 2);
        let ping = || Said::Message(write(&ClientMessage::Ping(Ping { n: Default::default() })));
        first.try_send(ping()).unwrap();
        for _ in 0..8 {
            second.try_send(ping()).unwrap();
            links.hear(false);
            first.try_send(ping()).unwrap(); // flood: another message already waits
            for id in &ids {
                let event = links.next().unwrap();
                assert!(matches!(event, Event::Said { link, .. } if link == *id));
                links.dispatch(&mut core, event).unwrap();
            }
            assert!(links.next().is_none(), "one turn each");
        }
        let stop = Cell::new(false);
        let mut around = Around {
            now: || Moment(deckhand_os::machine::awake()),
            ended: Box::new(|| None),
            is_told_to_end: Box::new(move || stop.replace(!stop.get())), // one round per live() call
            gives_way: None,
            holder: None,
            machines: None,
            edge: Some(runner),
        };
        // Clear the last input: neither a new event nor a pump disconnect can do the fencing.
        links.hear(false);
        links.dispatch(&mut core, links.next().unwrap()).unwrap();
        for enabled in [false, true] {
            core.try_unit(|cx| records::set_machine_enabled(cx, id_a, enabled)).unwrap().unwrap();
        }
        links.waker().wake();
        live(&mut core, &links, &mut around).unwrap();
        assert!(first.is_closed() && !second.is_closed(), "the idle revoked link alone must go");
        assert_eq!(core.model().engine.links().count(), 1);
        assert_eq!(links.send(ids[1], b"queued".to_vec()), Sent::Yes);
        for on in [false, true] {
            core.try_unit(|cx| MachineSetEnabled { on }.run(cx).map(drop)).unwrap().unwrap();
        }
        links.waker().wake();
        live(&mut core, &links, &mut around).unwrap();
        assert!(second.is_closed() && output.control.try_recv().is_err());
        assert_eq!(core.model().engine.links().count(), 0);
    }

    #[test]
    fn pump_wakes_for_every_chunk_and_delivers_the_last_frame_before_eof() {
        let (_tmp, mut core, edge, runner, a, _b, id_a, _id_b) = setup_edge_with_peers();
        let mut links = Links::new().unwrap();
        runner.set_waker(links.waker());
        let addr = edge.bound_addr().unwrap();
        let payload = vec![b'x'; 6 * CONTROL_CHUNK + 1];
        let mut expected = vec![];
        Frame::Message(&payload).write(&mut expected);
        Frame::Message(b"last").write(&mut expected);
        for via in [Transport::Tcp, Transport::Quic] {
            thread::scope(|scope| {
                let peer = scope.spawn(|| {
                    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
                        let dial = Dialer::new(loopback_zero(), &a, edge.public(), addr, addr).unwrap();
                        let mut link = dial.connect(via).await.unwrap();
                        let mut pipe = link.take_control().unwrap();
                        let mut bytes = vec![];
                        Frame::Message(&hello(id_a)).write(&mut bytes);
                        let ping = write(&ClientMessage::Ping(Ping { n: Default::default() }));
                        Frame::Message(&ping).write(&mut bytes);
                        pipe.write_all(&bytes).await.unwrap();
                        let mut got = vec![0; expected.len()];
                        tokio::time::timeout(Duration::from_secs(1), async {
                            let (first, rest) = got.split_at_mut(CONTROL_CHUNK);
                            pipe.read_exact(first).await.unwrap();
                            // The writer has ended this link; race another frame against its drain.
                            bytes.clear();
                            Frame::Message(&ping).write(&mut bytes);
                            pipe.write_all(&bytes).await.unwrap();
                            pipe.read_exact(rest).await.unwrap();
                            assert_eq!(got, expected);
                            assert_eq!(pipe.read(&mut [0]).await.unwrap(), 0);
                        })
                        .await
                        .expect("the final bytes and EOF must not wait for LAST_WORDS");
                    });
                });
                let until = Instant::now() + Duration::from_secs(2);
                let mut sent = false;
                while !sent || links.count() != 0 {
                    let left = until.saturating_duration_since(Instant::now());
                    assert!(!left.is_zero(), "the pump must wake the writer");
                    links.wait(Some(left), None).unwrap();
                    links.incoming(core.model(), runner.incoming());
                    links.hear(false);
                    while let Some(event) = links.next() {
                        assert!(!sent || matches!(event, Event::Closed { .. }), "no dispatch after end_link");
                        links.dispatch(&mut core, event).unwrap();
                        if let Some((&id, _)) = core.model().engine.links().next() {
                            assert!(!sent);
                            assert_eq!(links.send(id, payload.clone()), Sent::Yes);
                            links.end_link(id, b"last".to_vec());
                            sent = true;
                        }
                    }
                }
                peer.join().unwrap();
            });
        }
    }

    #[tokio::test]
    async fn a_half_closed_probe_drains_despite_replacement_but_not_revocation() {
        let (a, b) = (quic_id(), quic_id());
        let server = Server::bind(loopback_zero(), &b, &[a.public()]).await.unwrap();
        let dial = Dialer::new(loopback_zero(), &a, b.public(), server.addr(), server.addr()).unwrap();
        for via in [Transport::Tcp, Transport::Quic] {
            let (mut client, incoming) = tokio::try_join!(dial.connect(via), async { server.accept().await?.finish().await }).unwrap();
            let Incoming::Machine(link) = incoming else { panic!() };
            let snapshot = AuthSnapshot { global_epoch: 1, peers: Arc::from([(a.public(), 1)]) };
            let (mut mailbox, input, output) = Mailbox::pair(a.public(), snapshot.clone());
            let (revoke, changes) = watch::channel(snapshot.clone());
            let mut pump = Box::pin(Pump { link, input, output, waker: None }.run(snapshot, changes));
            // Half-close without a hello, but hold the transport open after receiving FIN.
            let mut control = client.take_control().unwrap();
            control.shutdown().await.unwrap();
            assert_eq!(tokio::time::timeout(Duration::from_secs(1), control.read(&mut [0])).await.unwrap().unwrap(), 0);
            for replaced in [false, true] {
                if replaced {
                    mailbox.input.close();
                }
                tokio::select! {
                    biased;
                    () = &mut pump => panic!("probe drain was cut short (replaced={replaced})"),
                    () = std::future::ready(()) => {}
                }
            }
            revoke.send_replace(AuthSnapshot { global_epoch: 2, ..Default::default() });
            tokio::select! {
                biased;
                () = &mut pump => {}
                () = std::future::ready(()) => panic!("revocation must not wait for a drain"),
            }
        }
    }

    #[test]
    fn buffered_machine_inputs_are_fenced_at_the_writer_even_before_edge_sync() {
        let (_tmp, mut core, edge, _runner, a, b, id_a, id_b) = setup_edge_with_peers();
        let mut links = Links::new().unwrap();
        let peer = |key, machine| {
            let accepted = AuthSnapshot::from_core(records::authorized_peers(core.model()));
            let (mailbox, tx, mut rx) = Mailbox::pair(key, accepted);
            let large = vec![0; 1 << 20];
            let n = mailbox.write(&large).unwrap();
            assert!(n > 0 && n <= 64 << 10, "one chunk, not a whole large message");
            assert_eq!(mailbox.write(&large).unwrap_err().kind(), io::ErrorKind::WouldBlock);
            assert_eq!(rx.control.try_recv().unwrap().len(), n);
            links.incoming(core.model(), vec![mailbox]);
            tx.try_send(Said::Message(hello(machine))).unwrap();
            assert!(matches!(tx.try_send(Said::Message(vec![])), Err(mpsc::error::TrySendError::Full(_))));
            (tx, rx)
        };
        let (first, _rx) = peer(a.public(), id_a);
        let (second, mut replies) = peer(b.public(), id_b);
        links.hear(false); // Both hellos are already in the Inbox. No edge synchronization follows.
        core.try_unit(|cx| MachineRemove { machine: id_a }.run(cx).map(drop)).unwrap().unwrap();
        commit_peer(&mut core, CoreKey(edge.public()), id_a, CoreKey(a.public()), "peer-a", 9);
        let stale = links.next().unwrap();
        assert!(matches!(stale, Event::Said { .. }));
        links.dispatch(&mut core, stale).unwrap();
        assert!(first.is_closed() && core.model().engine.links().next().is_none());
        while let Some(event) = links.next() {
            links.dispatch(&mut core, event).unwrap();
        }
        let (&id, accepted) = core.model().engine.links().next().expect("unrelated peer was admitted");
        assert_eq!(accepted.peer, deckhand_core::engine::io::Peer::Machine { machine: id_b });
        let subscribe = ClientMessage::ViewSubscribe(ViewSubscribe { views: vec![Selector::Mirror(TheMirror {})] });
        second.try_send(Said::Message(write(&subscribe))).unwrap();
        links.hear(false);
        assert_eq!(links.send(id, b"queued".to_vec()), Sent::Yes);
        for on in [false, true] {
            core.try_unit(|cx| MachineSetEnabled { on }.run(cx).map(drop)).unwrap().unwrap();
        }
        let buffered = links.next().unwrap();
        assert!(matches!(buffered, Event::Said { link, .. } if link == id));
        links.dispatch(&mut core, buffered).unwrap();
        assert!(core.model().engine.links().all(|(_, link)| link.views.is_empty()));
        assert!(second.is_closed());
        let closed = links.next().unwrap();
        assert!(matches!(closed, Event::Closed { link, .. } if link == id));
        links.dispatch(&mut core, closed).unwrap();
        links.wait(Some(Duration::ZERO), None).unwrap();
        assert!(replies.control.try_recv().is_err() && core.model().engine.links().next().is_none());
        links.check();
    }

    #[test]
    fn candidate_ranking_excludes_wildcards_loopback_link_local_and_prefers_tailscale() {
        let ips: Vec<IpAddr> = [
            "0.0.0.0",
            "127.0.0.1",
            "169.254.1.2",
            "224.0.0.1",
            "255.255.255.255",
            "198.51.100.9",
            "192.168.1.20",
            "100.64.0.12",
            "10.0.0.5",
            "100.64.0.12",
            "::",
            "::1",
            "fe80::1",
            "ff02::1",
            "fd12:3456::1",
            "2001:db8::9",
        ]
        .into_iter()
        .map(|s| s.parse().unwrap())
        .collect();
        let v4 = rank_candidates(ips.clone(), DEFAULT_PORT, true);
        assert_eq!(v4, ["100.64.0.12:7434", "10.0.0.5:7434", "192.168.1.20:7434", "198.51.100.9:7434"].map(|s| s.parse::<SocketAddr>().unwrap()));
        let both = rank_candidates(ips, DEFAULT_PORT, false);
        assert!(both.contains(&"[fd12:3456::1]:7434".parse().unwrap()));
        assert!(both.contains(&"[2001:db8::9]:7434".parse().unwrap()));
        assert!(!both.iter().any(|a| a.ip().is_unspecified() || a.ip().is_loopback() || a.ip().is_multicast()));
        assert!(rank_candidates([IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1))], 0, true).is_empty());
        let many = (1u8..=40).map(|n| IpAddr::V4(Ipv4Addr::new(10, 0, 0, n)));
        assert_eq!(rank_candidates(many, DEFAULT_PORT, true).len(), records::ADDRESSES_MAX);
    }

    #[test]
    fn identity_origin_distinguishes_first_creation_reuse_recovery_and_handover_under_core_lock() {
        let tmp = tempfile::tempdir().unwrap();
        let v2 = tmp.path().join("v2");
        fs::create_dir_all(&v2).unwrap();
        fs::set_permissions(&v2, fs::Permissions::from_mode(0o700)).unwrap();
        let held = lock::take(&v2, Instant::now() + Duration::from_secs(1)).unwrap().unwrap();

        let first = MachineEdge::open_with_lock(&v2, &held, loopback_zero(), false).unwrap();
        assert_eq!(first.origin(), Origin::CreatedFirst);
        assert!(first.created_identity());
        assert!(!first.is_listening() && !first.has_worker());
        assert!(first.addresses().is_empty(), "never advertise port 0 before binding");

        let reused = MachineEdge::open_with_lock(&v2, &held, loopback_zero(), false).unwrap();
        assert_eq!(reused.origin(), Origin::Reused);
        assert!(!reused.created_identity());
        assert_eq!(reused.public(), first.public());

        let handover = MachineEdge::open_with_lock(&v2, &held, loopback_zero(), true).unwrap();
        assert!(!handover.created_identity());

        // Missing key alongside existing core state is recovery, never first creation.
        for marker in ["core.db", "core.db-wal", "machine.public"] {
            let dir = tempfile::tempdir().unwrap();
            let sub = dir.path().join("v2");
            fs::create_dir_all(&sub).unwrap();
            fs::set_permissions(&sub, fs::Permissions::from_mode(0o700)).unwrap();
            fs::write(sub.join(marker), b"prior").unwrap();
            let sub_lock = lock::take(&sub, Instant::now() + Duration::from_secs(1)).unwrap().unwrap();
            let recovered = MachineEdge::open_with_lock(&sub, &sub_lock, loopback_zero(), false).unwrap();
            assert_eq!(recovered.origin(), Origin::RecoveredMissing, "{marker}");
            assert!(!recovered.created_identity(), "{marker}");
        }

        // Damaged key is refused, never silently replaced.
        let pk8 = v2.join("machine.pk8");
        fs::write(&pk8, b"corrupt").unwrap();
        assert!(MachineEdge::open_with_lock(&v2, &held, loopback_zero(), false).is_err());
        assert_eq!(fs::read(&pk8).unwrap(), b"corrupt");
    }

    #[tokio::test]
    async fn dropping_probe_candidate_before_elect_never_admits_on_server() {
        let a = quic_id();
        let b = quic_id();
        let server = Server::bind(loopback_zero(), &b, &[a.public()]).await.unwrap();
        let dialer = Dialer::new(loopback_zero(), &a, b.public(), server.addr(), server.addr()).unwrap();
        let accept = tokio::spawn(async move {
            let pending = server.accept().await.unwrap();
            pending.finish().await
        });
        let candidate = dialer.probe_candidate().await.unwrap();
        // Cancel before selection (`1u8`): dropping Candidate must prevent Incoming::Machine.
        drop(candidate);
        assert!(accept.await.unwrap().is_err());
    }

    #[test]
    fn in_flight_handshakes_are_fenced_on_single_revocation_and_rapid_restore() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        for via in [Transport::Tcp, Transport::Quic] {
            // 1. Single per-peer revocation aborts an already-TLS-authenticated in-flight handshake.
            {
                let (_tmp, mut core, edge, mut runner, peer_a, _peer_b, id_a, _id_b) = setup_edge_with_peers();
                let addr = edge.bound_addr().unwrap();
                let mut cand = rt.block_on(async {
                    let dial = Dialer::new(loopback_zero(), &peer_a, edge.public(), addr, addr).unwrap();
                    dial.probe_candidate_via(via).await.unwrap()
                });
                core.try_unit(|cx| records::set_machine_enabled(cx, id_a, false)).unwrap().unwrap();
                runner.sync(core.model());
                rt.block_on(async {
                    tokio::time::timeout(Duration::from_secs(2), cand.wait_peer_closed()).await.expect("in-flight handshake must close deterministically, not time out").unwrap();
                    assert!(cand.elect_probe().await.is_err());
                });
                assert_eq!(edge.accepted_count(), 0);
            }

            // 2. Rapid global disable -> re-enable in consecutive committed turns before sync fences in-flight handshakes.
            {
                let (_tmp, mut core, edge, mut runner, peer_a, _peer_b, _id_a, _id_b) = setup_edge_with_peers();
                let addr = edge.bound_addr().unwrap();
                let mut cand = rt.block_on(async {
                    let dial = Dialer::new(loopback_zero(), &peer_a, edge.public(), addr, addr).unwrap();
                    dial.probe_candidate_via(via).await.unwrap()
                });
                core.try_unit(|cx| MachineSetEnabled { on: false }.run(cx).map(drop)).unwrap().unwrap();
                core.try_unit(|cx| MachineSetEnabled { on: true }.run(cx).map(drop)).unwrap().unwrap();
                runner.sync(core.model());
                rt.block_on(async {
                    tokio::time::timeout(Duration::from_secs(2), cand.wait_peer_closed()).await.expect("rapid global disable/enable must close in-flight handshake").unwrap();
                    assert!(cand.elect_probe().await.is_err());
                });
                assert_eq!(edge.accepted_count(), 0);
            }

            // 3. Rapid reachable off -> on and coalesced watch updates fence in-flight handshakes.
            {
                let (_tmp, mut core, edge, mut runner, peer_a, _peer_b, id_a, _id_b) = setup_edge_with_peers();
                let addr = edge.bound_addr().unwrap();
                let mut cand = rt.block_on(async {
                    let dial = Dialer::new(loopback_zero(), &peer_a, edge.public(), addr, addr).unwrap();
                    dial.probe_candidate_via(via).await.unwrap()
                });
                // Two back-to-back syncs (coalescing inside the watch channel): revoke then restore immediately.
                core.try_unit(|cx| MachineSetReachable { on: false }.run(cx).map(drop)).unwrap().unwrap();
                runner.sync(core.model());
                core.try_unit(|cx| MachineSetReachable { on: true }.run(cx).map(drop)).unwrap().unwrap();
                runner.sync(core.model());
                rt.block_on(async {
                    tokio::time::timeout(Duration::from_secs(2), cand.wait_peer_closed()).await.expect("coalesced reachable toggle must close in-flight handshake").unwrap();
                    assert!(cand.elect_probe().await.is_err());
                });
                assert_eq!(edge.accepted_count(), 0);

                // Also verify remove -> re-pair before sync fences a fresh in-flight handshake.
                let addr2 = edge.wait_listening(Duration::from_secs(2)).unwrap();
                let mut cand2 = rt.block_on(async {
                    let dial = Dialer::new(loopback_zero(), &peer_a, edge.public(), addr2, addr2).unwrap();
                    dial.probe_candidate_via(via).await.unwrap()
                });
                let own = CoreKey(edge.public());
                core.try_unit(|cx| MachineRemove { machine: id_a }.run(cx).map(drop)).unwrap().unwrap();
                commit_peer(&mut core, own, id_a, CoreKey(peer_a.public()), "peer-a", 9);
                runner.sync(core.model());
                rt.block_on(async {
                    tokio::time::timeout(Duration::from_secs(2), cand2.wait_peer_closed()).await.expect("remove+re-pair before sync must close in-flight handshake").unwrap();
                    assert!(cand2.elect_probe().await.is_err());
                });
                assert_eq!(edge.accepted_count(), 0);
            }
        }
    }

    #[test]
    fn transient_thread_and_runtime_start_failures_retry_boundedly_and_recover() {
        for fail_runtime in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let data = tmp.path();
            places::Cores::of(data).make().unwrap();
            places::close_to_others(data).unwrap();
            let mut core = make_test_core(data);
            let edge = MachineEdge::open(&places::data_v2(data), loopback_zero(), false).unwrap();
            {
                let mut state = edge.state.lock().unwrap();
                state.retry_min = Duration::from_millis(5);
                state.retry_max = Duration::from_millis(15);
            }
            let (waker, wakes) = wake::pair().unwrap();
            edge.set_waker(waker);

            let own = CoreKey(edge.public());
            let peer_a = quic_id();
            let id_a = MachineId([21; 8]);
            core.try_unit(|cx| {
                records::set_local_public_key(cx, own);
                MachineSetReachable { on: true }.run(cx).map(drop)
            })
            .unwrap()
            .unwrap();
            commit_peer(&mut core, own, id_a, CoreKey(peer_a.public()), "peer-a", 1);

            if fail_runtime {
                edge.fail_runtimes.store(2, Ordering::Release);
            } else {
                edge.fail_spawns.store(2, Ordering::Release);
            }

            let mut runner = Runner::new(edge.clone());
            // Initial sync hits failure #1 (unchanged peers thereafter).
            runner.sync(core.model());
            let mut tries = 0;
            while !edge.is_listening() && tries < 20 {
                tries += 1;
                let want = [poll::Want { name: (), fd: wakes.as_fd(), read: true, write: false }];
                let wait = runner.retry_after().unwrap_or(Duration::from_millis(20));
                let _ = poll::wait(&want, Some(wait));
                wakes.clear();
                runner.sync(core.model());
            }
            assert!(edge.wait_listening(Duration::from_secs(2)).is_some(), "listener must recover after transient failure (runtime={fail_runtime})");
            assert_eq!(edge.start_failures(), 0);
            assert!(runner.retry_after().is_none());
            assert_eq!(edge.spawn_attempts.load(Ordering::Relaxed), 3);

            // Now prove retries are strictly bounded under persistent failure and reset on auth change.
            core.try_unit(|cx| MachineSetReachable { on: false }.run(cx).map(drop)).unwrap().unwrap();
            runner.sync(core.model());
            assert!(edge.wait_stopped(Duration::from_secs(2)));

            edge.spawn_attempts.store(0, Ordering::Relaxed);
            if fail_runtime {
                edge.fail_runtimes.store(MAX_START_RETRIES + 5, Ordering::Release);
            } else {
                edge.fail_spawns.store(MAX_START_RETRIES + 5, Ordering::Release);
            }
            core.try_unit(|cx| MachineSetReachable { on: true }.run(cx).map(drop)).unwrap().unwrap();
            runner.sync(core.model());
            for _ in 0..(MAX_START_RETRIES * 3) {
                if edge.start_failures() >= MAX_START_RETRIES && !edge.has_worker() {
                    break;
                }
                let want = [poll::Want { name: (), fd: wakes.as_fd(), read: true, write: false }];
                let wait = runner.retry_after().unwrap_or(Duration::from_millis(10));
                let _ = poll::wait(&want, Some(wait));
                wakes.clear();
                runner.sync(core.model());
            }
            assert_eq!(edge.start_failures(), MAX_START_RETRIES);
            assert!(runner.retry_after().is_none(), "retries must stop once MAX_START_RETRIES is reached");
            let attempts_at_cap = edge.spawn_attempts.load(Ordering::Relaxed);
            assert_eq!(attempts_at_cap, MAX_START_RETRIES);
            // Extra unchanged syncs must NOT keep spawning past the bound.
            runner.sync(core.model());
            assert_eq!(edge.spawn_attempts.load(Ordering::Relaxed), attempts_at_cap);

            // Clearing the fault and applying an authorization change resets the retry budget and brings listener up.
            edge.fail_spawns.store(0, Ordering::Release);
            edge.fail_runtimes.store(0, Ordering::Release);
            let peer_b = quic_id();
            commit_peer(&mut core, own, MachineId([22; 8]), CoreKey(peer_b.public()), "peer-b", 2);
            runner.sync(core.model());
            assert!(edge.wait_listening(Duration::from_secs(2)).is_some());
            assert_eq!(edge.start_failures(), 0);
        }
    }
}
