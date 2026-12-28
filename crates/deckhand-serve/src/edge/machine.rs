//! Production machine edge: owns the local Ed25519 identity, derives candidate endpoints,
//! runs the lazy R2 QUIC/TCP listener only while enabled and reachable with authorized peers,
//! and provides cancellation- and deadline-aware pinned direct probes for R7 pairing.

use std::{
    collections::BTreeMap,
    fs::File,
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use deckhand_core::{machines as records, model::Model};
use tokio::{sync::watch, task::JoinSet};

use super::quic::{self, Dialer, Identity, Incoming, Link, Origin, PublicKey, Server, Transport};

/// Default UDP and TCP port for direct machine links (beside web access on 7433).
pub const DEFAULT_PORT: u16 = 7434;
/// Default production listen address; only bound while enabled, reachable, and paired peers are authorized.
pub const DEFAULT_LISTEN: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), DEFAULT_PORT);

const MAX_HANDSHAKES: usize = 64;
const CANCEL_POLL: Duration = Duration::from_millis(20);
const REAP_POLL: Duration = Duration::from_millis(250);
const PROBE_BACKOFF_MIN: Duration = Duration::from_millis(50);
const PROBE_BACKOFF_MAX: Duration = Duration::from_millis(250);
const BIND_RETRY_MIN: Duration = Duration::from_millis(100);
const BIND_RETRY_MAX: Duration = Duration::from_secs(2);
const QUIC_ELECT_FLUSH: Duration = Duration::from_millis(10);

struct EdgeState {
    bound: Option<SocketAddr>,
    worker: Option<thread::JoinHandle<()>>,
    worker_gen: u64,
    running: bool,
    shutting_down: bool,
}

/// Shared production edge backing both [`crate::machines::Edge`] (R7 pairing) and [`Runner`] (core loop).
pub struct MachineEdge {
    identity: Identity,
    origin: Origin,
    goes_on: bool,
    listen: SocketAddr,
    state: Mutex<EdgeState>,
    authorized: watch::Sender<Arc<[PublicKey]>>,
    stopped: AtomicBool,
    accepted: AtomicU64,
}

impl MachineEdge {
    /// Load or create the machine identity while the caller already holds the core lock on `data_v2`.
    pub fn open_with_lock(data_v2: &Path, lock: &File, listen: SocketAddr, goes_on: bool) -> io::Result<Arc<Self>> {
        let (identity, origin) = Identity::open_with_lock(data_v2, lock)?;
        Ok(Self::from_identity(identity, origin, listen, goes_on))
    }

    /// Load or create the machine identity taking the directory lock itself (for isolated tests/callers).
    pub fn open(data_v2: &Path, listen: SocketAddr, goes_on: bool) -> io::Result<Arc<Self>> {
        let (identity, origin) = Identity::open(data_v2)?;
        Ok(Self::from_identity(identity, origin, listen, goes_on))
    }

    fn from_identity(identity: Identity, origin: Origin, listen: SocketAddr, goes_on: bool) -> Arc<Self> {
        let (authorized, _) = watch::channel(Arc::<[PublicKey]>::from([]));
        Arc::new(Self {
            identity,
            origin,
            goes_on,
            listen,
            state: Mutex::new(EdgeState { bound: None, worker: None, worker_gen: 0, running: false, shutting_down: false }),
            authorized,
            stopped: AtomicBool::new(false),
            accepted: AtomicU64::new(0),
        })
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

    /// True while the lazy edge listener thread is running.
    pub fn has_worker(&self) -> bool {
        self.state.lock().unwrap().running
    }

    /// Number of mutually authenticated, currently authorized incoming machine links admitted.
    pub fn accepted_count(&self) -> u64 {
        self.accepted.load(Ordering::Relaxed)
    }

    /// Apply a new sorted, deduplicated set of authorized peer keys without blocking the core writer.
    fn apply_peers(self: &Arc<Self>, peers: Vec<PublicKey>) {
        let mut state = self.state.lock().unwrap();
        if state.shutting_down {
            return;
        }
        let non_empty = !peers.is_empty();
        self.authorized.send_replace(peers.into());
        if non_empty && !state.running {
            let prev = Arc::new(Mutex::new(state.worker.take()));
            let prev_for_thread = prev.clone();
            let epoch = state.worker_gen.wrapping_add(1);
            state.worker_gen = epoch;
            state.running = true;
            let edge = self.clone();
            match thread::Builder::new().name("machine-edge".into()).spawn(move || {
                let old = prev_for_thread.lock().unwrap().take();
                edge.run_listener(epoch, old);
            }) {
                Ok(handle) => state.worker = Some(handle),
                Err(_) => {
                    state.running = false;
                    state.worker = prev.lock().unwrap().take();
                }
            }
        }
    }

    /// Stop the listener, revoke all active links and in-flight handshakes, and join the edge thread.
    pub fn shutdown(&self) {
        self.stopped.store(true, Ordering::Release);
        let worker = {
            let mut state = self.state.lock().unwrap();
            state.shutting_down = true;
            self.authorized.send_replace(Arc::from([]));
            state.worker.take()
        };
        if let Some(handle) = worker {
            let _ = handle.join();
        }
    }

    fn run_listener(self: Arc<Self>, epoch: u64, prev: Option<thread::JoinHandle<()>>) {
        struct Cleanup<'a>(&'a MachineEdge, u64);
        impl Drop for Cleanup<'_> {
            fn drop(&mut self) {
                let mut state = self.0.state.lock().unwrap();
                if state.worker_gen == self.1 {
                    state.bound = None;
                    state.running = false;
                }
            }
        }
        let _cleanup = Cleanup(&self, epoch);
        if let Some(prev) = prev {
            let _ = prev.join();
        }
        let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
            return;
        };
        rt.block_on(self.listener_loop());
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
                state.running = false;
                return;
            }
            let mut server = match Server::bind(self.listen, &self.identity, &current).await {
                Ok(server) => {
                    retry = BIND_RETRY_MIN;
                    self.state.lock().unwrap().bound = Some(server.addr());
                    server
                }
                Err(_) => {
                    self.state.lock().unwrap().bound = None;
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
            let mut active: BTreeMap<PublicKey, Link> = BTreeMap::new();
            let mut handshakes: JoinSet<io::Result<Incoming>> = JoinSet::new();
            loop {
                tokio::select! {
                    biased;
                    changed = rx.changed() => {
                        let next = rx.borrow_and_update().clone();
                        if changed.is_err() || next.is_empty() || self.stopped.load(Ordering::Acquire) {
                            handshakes.abort_all();
                            active.clear();
                            drop(server);
                            tokio::task::yield_now().await;
                            break;
                        }
                        let revoked = current.iter().any(|key| !next.contains(key));
                        if server.refresh(&self.identity, &next).is_err() {
                            handshakes.abort_all();
                            active.clear();
                            drop(server);
                            tokio::task::yield_now().await;
                            break;
                        }
                        if revoked {
                            active.retain(|key, _| next.contains(key));
                            handshakes.abort_all();
                        }
                        current = next;
                    }
                    done = handshakes.join_next(), if !handshakes.is_empty() => {
                        if let Some(Ok(Ok(incoming))) = done {
                            let latest = rx.borrow().clone();
                            match incoming {
                                Incoming::Machine(link) => {
                                    // Recheck current authorization at admission, even for handshakes that started before revocation.
                                    if !self.stopped.load(Ordering::Acquire) && latest.contains(&link.peer()) {
                                        // R3 seam: once live link delivery is wired, hand `link` to core instead of holding it idle here.
                                        active.insert(link.peer(), link);
                                        self.accepted.fetch_add(1, Ordering::Relaxed);
                                    } else {
                                        drop(link);
                                    }
                                }
                                Incoming::Update(door) => {
                                    // R8 update door delivery is outside this scope; drop cleanly after auth check.
                                    let _ = latest.contains(&door.peer());
                                    drop(door);
                                }
                            }
                        }
                    }
                    got = server.accept() => {
                        active.retain(|_, link| link.is_alive());
                        match got {
                            Ok(pending) => {
                                if handshakes.len() < MAX_HANDSHAKES {
                                    handshakes.spawn(async move { pending.finish().await });
                                } else {
                                    drop(pending);
                                }
                            }
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                            Err(_) => {
                                handshakes.abort_all();
                                active.clear();
                                drop(server);
                                tokio::task::yield_now().await;
                                break;
                            }
                        }
                    }
                    _ = tokio::time::sleep(REAP_POLL), if !active.is_empty() => {
                        active.retain(|_, link| link.is_alive());
                    }
                }
            }
            self.state.lock().unwrap().bound = None;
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
                    let elected = tokio::select! {
                        biased;
                        () = wait_cancel(until, &cancelled) => return false,
                        res = candidate.elect() => res,
                    };
                    if cancelled() || Instant::now() >= until {
                        return false;
                    }
                    if let Ok(link) = elected {
                        if link.transport() == Transport::Quic {
                            // Let quinn's driver transmit the `1u8` selection packet before Drop sends CONNECTION_CLOSE.
                            let flush_until = (Instant::now() + QUIC_ELECT_FLUSH).min(until);
                            tokio::select! {
                                biased;
                                () = wait_cancel(until, &cancelled) => return false,
                                () = tokio::time::sleep_until(tokio::time::Instant::from_std(flush_until)) => {}
                            }
                        }
                        return !cancelled() && Instant::now() < until;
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
    last: Vec<PublicKey>,
}

impl Runner {
    pub fn new(edge: Arc<MachineEdge>) -> Self {
        Self { edge, last: Vec::new() }
    }

    /// Reconcile the listener against committed, enabled paired records without blocking the writer.
    pub fn sync(&mut self, model: &Model) {
        let peers: Vec<PublicKey> = records::allowed_peers(model).into_iter().map(|key| key.0).collect();
        if peers == self.last {
            return;
        }
        self.last = peers.clone();
        self.edge.apply_peers(peers);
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
    use crate::machines::Edge;
    use deckhand_os::lock;
    use std::{fs, os::unix::fs::PermissionsExt};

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

        let first = MachineEdge::open_with_lock(&v2, &held, SocketAddr::from(([127, 0, 0, 1], 0)), false).unwrap();
        assert_eq!(first.origin(), Origin::CreatedFirst);
        assert!(first.created_identity());
        assert!(!first.is_listening() && !first.has_worker());
        assert!(first.addresses().is_empty(), "never advertise port 0 before binding");

        let reused = MachineEdge::open_with_lock(&v2, &held, SocketAddr::from(([127, 0, 0, 1], 0)), false).unwrap();
        assert_eq!(reused.origin(), Origin::Reused);
        assert!(!reused.created_identity());
        assert_eq!(reused.public(), first.public());

        let handover = MachineEdge::open_with_lock(&v2, &held, SocketAddr::from(([127, 0, 0, 1], 0)), true).unwrap();
        assert!(!handover.created_identity());

        // Missing key alongside existing core state is recovery, never first creation.
        for marker in ["core.db", "core.db-wal", "machine.public"] {
            let dir = tempfile::tempdir().unwrap();
            let sub = dir.path().join("v2");
            fs::create_dir_all(&sub).unwrap();
            fs::set_permissions(&sub, fs::Permissions::from_mode(0o700)).unwrap();
            fs::write(sub.join(marker), b"prior").unwrap();
            let sub_lock = lock::take(&sub, Instant::now() + Duration::from_secs(1)).unwrap().unwrap();
            let recovered = MachineEdge::open_with_lock(&sub, &sub_lock, SocketAddr::from(([127, 0, 0, 1], 0)), false).unwrap();
            assert_eq!(recovered.origin(), Origin::RecoveredMissing, "{marker}");
            assert!(!recovered.created_identity(), "{marker}");
        }

        // Damaged key is refused, never silently replaced.
        let pk8 = v2.join("machine.pk8");
        fs::write(&pk8, b"corrupt").unwrap();
        assert!(MachineEdge::open_with_lock(&v2, &held, SocketAddr::from(([127, 0, 0, 1], 0)), false).is_err());
        assert_eq!(fs::read(&pk8).unwrap(), b"corrupt");
    }

    #[tokio::test]
    async fn dropping_probe_candidate_before_elect_never_admits_on_server() {
        let a = Identity::load_or_create(tempfile::tempdir().unwrap().path()).unwrap();
        let b = Identity::load_or_create(tempfile::tempdir().unwrap().path()).unwrap();
        let local = SocketAddr::from(([127, 0, 0, 1], 0));
        let server = Server::bind(local, &b, &[a.public()]).await.unwrap();
        let dialer = Dialer::new(local, &a, b.public(), server.addr(), server.addr()).unwrap();
        let accept = tokio::spawn(async move {
            let pending = server.accept().await.unwrap();
            pending.finish().await
        });
        let candidate = dialer.probe_candidate().await.unwrap();
        // Cancel before selection (`1u8`): dropping Candidate must prevent Incoming::Machine.
        drop(candidate);
        assert!(accept.await.unwrap().is_err());
    }
}
