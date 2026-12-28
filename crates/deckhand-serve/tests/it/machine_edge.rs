//! Production machine edge integration tests: lazy R2 listener exposure, refresh/revocation,
//! cancellation/deadline-aware pinned probes, core-lock ordering, and two-core loopback pairing.

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream, UdpSocket},
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use deckhand_core::{
    engine::{
        Core, HOLDER_NEEDS, Handle, Setup,
        io::{BeganWith, Holder, LinkId, Mark, MessageBus, Sent},
    },
    machines::{self as records, PairCommit, PairHandle, PairOffer, PairedHow, PublicKey},
    model::place::Place,
};
use deckhand_files::{credentials::Places, system::Trash};
use deckhand_os::{places, wake};
use deckhand_protocol::{
    command::desk::{MachineRemove, MachineSetEnabled, MachineSetReachable},
    frame::Channel,
    id::MachineId,
    limits::FRAME_BYTES_MAX,
    text::{Line, Sha256},
    version::PROTOCOL,
};
use deckhand_serve::{
    edge::{
        machine::{MachineEdge, Runner},
        quic::{Dialer, Identity as QuicIdentity, Incoming, Server, Transport},
    },
    io::{HolderLink, World, logs::Logs, store::Store, watch::Eyes, workers::Workers},
    launch::system::{Manager, System, Waits},
    link::{End, the_lock},
    machines::{Edge, Failure, Hub, Identity, pair, ssh::Ssh},
    serve::serve_with_listen,
};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;

struct Nobody;
impl MessageBus for Nobody {
    fn send(&mut self, _: LinkId, _: Vec<u8>) -> Sent {
        Sent::Yes
    }
    fn call(&mut self, _: LinkId, _: Vec<u8>) -> Sent {
        Sent::Yes
    }
    fn view(&mut self, _: LinkId, _: Vec<u8>, _: Option<(Channel, Arc<[u8]>)>) -> Sent {
        Sent::Yes
    }
    fn stream(&mut self, _: LinkId, _: Channel, _: Arc<[u8]>) -> Sent {
        Sent::Yes
    }
    fn frame(&mut self, _: LinkId, _: Vec<u8>) -> Sent {
        Sent::Yes
    }
    fn flows(&self, _: LinkId, _: usize) -> bool {
        true
    }
    fn no_views(&mut self, _: LinkId) {}
    fn end_link(&mut self, _: LinkId, _: Vec<u8>) {}
}

#[derive(Clone, Default)]
struct NoHolder;
impl Holder for NoHolder {
    fn tell_holder(&mut self, _: Vec<u8>) {}
    fn has_room(&self) -> bool {
        true
    }
}
impl HolderLink for NoHolder {
    fn stored(&mut self, _: Mark) {}
}

fn make_core(data: &Path) -> Core {
    places::Cores::of(data).make().unwrap();
    places::close_to_others(data).unwrap();
    let (waker, _) = wake::pair().unwrap();
    let eyes = Eyes::new(waker.clone(), |_| {});
    let world = World {
        store: Store::of(data),
        found: None,
        workers: Workers::new(Places { data: data.into(), ..Places::default() }, Trash::Folder(data.join("Trash")), waker),
        logs: Logs::new(data, &data.join("run")),
        eyes,
        bus: Nobody,
        holder: NoHolder,
    };
    let text = |s: &str| Line::new(s).unwrap();
    let setup = Setup {
        home: Place::new(data.to_str().unwrap()).unwrap(),
        data: Place::new(data.to_str().unwrap()).unwrap(),
        home_said: None,
        name: text("desk"),
        os: text("linux"),
        arch: text("x86_64"),
        version: None,
        managed: true,
        runs_without_login: true,
        window: Sha256([7; 32]),
        large_view: FRAME_BYTES_MAX as usize,
        holder_needs: HOLDER_NEEDS,
        began_with: BeganWith::default(),
        installed: None,
        integrations: None,
        failed_version: None,
        is_tried: false,
        gives_way: false,
        temporary: vec![],
        socket: Place::new("/tmp/test-core.sock").unwrap(),
        boot: "boot-1".into(),
    };
    Core::start(Box::new(world), setup, &deckhand_core::ALL).unwrap()
}

fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + timeout;
    while Instant::now() < end {
        if pred() {
            return true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    pred()
}

fn commit_remote_peer(core: &mut Core, own_key: PublicKey, peer_id: MachineId, peer_key: PublicKey, name: &str, attempt: u64) {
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

fn quic_id() -> QuicIdentity {
    QuicIdentity::load_or_create(tempfile::tempdir().unwrap().path()).unwrap()
}

fn loopback_zero() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 0))
}

#[test]
fn lazy_listener_exposure_refresh_revocation_and_clean_shutdown() {
    let tmp = tempfile::tempdir().unwrap();
    let mut core = make_core(tmp.path());
    let edge = MachineEdge::open(&places::data_v2(tmp.path()), loopback_zero(), false).unwrap();
    let own_key = PublicKey(edge.public());
    core.try_unit(|cx| {
        records::set_local_public_key(cx, own_key);
        Ok(())
    })
    .unwrap()
    .unwrap();
    let mut runner = Runner::new(edge.clone());

    // Default: reachable=false -> no port, no worker thread.
    assert!(records::allowed_peers(core.model()).is_empty());
    runner.sync(core.model());
    assert!(!edge.is_listening() && !edge.has_worker());

    // Reachable=true with zero committed peers -> still no port, no worker thread.
    core.try_unit(|cx| MachineSetReachable { on: true }.run(cx).map(drop)).unwrap().unwrap();
    assert!(records::allowed_peers(core.model()).is_empty());
    runner.sync(core.model());
    assert!(!edge.is_listening() && !edge.has_worker());

    // Pending (uncommitted) pairing must never expose a port or grant premature trust.
    let peer_a = quic_id();
    let peer_b = quic_id();
    let peer_c = quic_id();
    let id_a = MachineId([1; 8]);
    let id_b = MachineId([2; 8]);
    core.try_unit(|cx| records::begin_pair_with_identity(cx, id_a, PublicKey(peer_a.public()), "peer-a", PairedHow::Direct, &[]).map(drop)).unwrap().unwrap();
    assert!(records::allowed_peers(core.model()).is_empty());
    runner.sync(core.model());
    assert!(!edge.is_listening() && !edge.has_worker());

    // Cancel pending and commit Peer A -> listener binds on loopback and admits Peer A over QUIC and TCP.
    let pending_a = records::pending_handle_of(core.model(), id_a).unwrap();
    core.try_unit(|cx| {
        records::cancel_pair(cx, &pending_a);
        Ok(())
    })
    .unwrap()
    .unwrap();
    commit_remote_peer(&mut core, own_key, id_a, PublicKey(peer_a.public()), "peer-a", 1);
    assert_eq!(records::allowed_peers(core.model()), vec![PublicKey(peer_a.public())]);
    runner.sync(core.model());
    assert!(wait_until(Duration::from_secs(2), || edge.is_listening()));
    let addr = edge.bound_addr().unwrap();
    assert!(addr.ip().is_loopback() && addr.port() != 0);
    assert_eq!(edge.addresses(), vec![addr]);

    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let mut live_a = rt.block_on(async {
        let dial_a = Dialer::new(loopback_zero(), &peer_a, edge.public(), addr, addr).unwrap();
        let q = dial_a.connect(Transport::Quic).await.unwrap();
        drop(q);
        let t = dial_a.connect(Transport::Tcp).await.unwrap();
        // Unknown peer C is refused over both transports.
        let dial_c = Dialer::new(loopback_zero(), &peer_c, edge.public(), addr, addr).unwrap();
        assert!(dial_c.connect(Transport::Quic).await.is_err());
        assert!(dial_c.connect(Transport::Tcp).await.is_err());
        t
    });
    let mut control_a = live_a.take_control().unwrap();

    // Adding Peer B refreshes in place on the same bound port.
    commit_remote_peer(&mut core, own_key, id_b, PublicKey(peer_b.public()), "peer-b", 2);
    runner.sync(core.model());
    assert_eq!(edge.bound_addr(), Some(addr));
    rt.block_on(async {
        let dial_b = Dialer::new(loopback_zero(), &peer_b, edge.public(), addr, addr).unwrap();
        let link_b = dial_b.connect(Transport::Quic).await.unwrap();
        drop(link_b);
    });

    // Disabling Peer A revokes its live connection and rejects new dials, while Peer B still connects.
    core.try_unit(|cx| records::set_machine_enabled(cx, id_a, false)).unwrap().unwrap();
    assert_eq!(records::allowed_peers(core.model()), vec![PublicKey(peer_b.public())]);
    runner.sync(core.model());
    rt.block_on(async {
        let mut byte = [0u8; 1];
        let closed = tokio::time::timeout(Duration::from_secs(2), control_a.read(&mut byte)).await.unwrap();
        assert!(matches!(closed, Ok(0) | Err(_)), "revoked peer link must drop promptly: {closed:?}");
        let dial_a = Dialer::new(loopback_zero(), &peer_a, edge.public(), addr, addr).unwrap();
        assert!(dial_a.connect(Transport::Tcp).await.is_err());
        let dial_b = Dialer::new(loopback_zero(), &peer_b, edge.public(), addr, addr).unwrap();
        assert!(dial_b.connect(Transport::Tcp).await.is_ok());
    });
    drop(control_a);
    drop(live_a);

    // Removing Peer B leaves authorized set empty -> listener closes port and worker exits.
    core.try_unit(|cx| MachineRemove { machine: id_b }.run(cx).map(drop)).unwrap().unwrap();
    runner.sync(core.model());
    assert!(wait_until(Duration::from_secs(2), || !edge.is_listening() && !edge.has_worker()));
    assert!(TcpStream::connect(addr).is_err(), "port must be closed when no peer is authorized");

    // Re-enabling Peer A cleanly re-binds after empty->non-empty transition.
    core.try_unit(|cx| records::set_machine_enabled(cx, id_a, true)).unwrap().unwrap();
    runner.sync(core.model());
    assert!(wait_until(Duration::from_secs(2), || edge.is_listening()));
    let addr2 = edge.bound_addr().unwrap();
    rt.block_on(async {
        let dial_a = Dialer::new(loopback_zero(), &peer_a, edge.public(), addr2, addr2).unwrap();
        assert!(dial_a.connect(Transport::Quic).await.is_ok());
    });

    // Global machines_on=false closes listener immediately.
    core.try_unit(|cx| MachineSetEnabled { on: false }.run(cx).map(drop)).unwrap().unwrap();
    assert!(records::allowed_peers(core.model()).is_empty());
    runner.sync(core.model());
    assert!(wait_until(Duration::from_secs(2), || !edge.is_listening() && !edge.has_worker()));

    // Re-enable machines_on, then drop Runner -> clean shutdown with zero leaked threads or ports.
    core.try_unit(|cx| MachineSetEnabled { on: true }.run(cx).map(drop)).unwrap().unwrap();
    runner.sync(core.model());
    assert!(wait_until(Duration::from_secs(2), || edge.is_listening()));
    let addr3 = edge.bound_addr().unwrap();
    drop(runner);
    assert!(!edge.is_listening() && !edge.has_worker());
    assert!(TcpStream::connect(addr3).is_err());
}

#[test]
fn direct_probe_rejects_raw_sockets_wrong_keys_cancellation_and_never_selects_cancelled() {
    let hub_dir = tempfile::tempdir().unwrap();
    let hub_v2 = hub_dir.path().join("v2");
    fs::create_dir_all(&hub_v2).unwrap();
    fs::set_permissions(&hub_v2, fs::Permissions::from_mode(0o700)).unwrap();
    let hub = MachineEdge::open(&hub_v2, loopback_zero(), false).unwrap();

    let remote_id = quic_id();
    let fake_id = quic_id();
    let peer = Identity { machine: MachineId([9; 8]), key: PublicKey(remote_id.public()) };

    // 1. Plain open TCP/UDP sockets must never be reported as a successful direct connection.
    let raw_tcp = TcpListener::bind(loopback_zero()).unwrap();
    let raw_addr = raw_tcp.local_addr().unwrap();
    let _raw_udp = UdpSocket::bind(raw_addr).ok();
    let raw_stop = Arc::new(AtomicBool::new(false));
    let raw_flag = raw_stop.clone();
    let raw_accept = thread::spawn(move || {
        raw_tcp.set_nonblocking(true).unwrap();
        while !raw_flag.load(Ordering::Acquire) {
            if let Ok((mut s, _)) = raw_tcp.accept() {
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\n\r\n");
            }
            thread::sleep(Duration::from_millis(5));
        }
    });
    assert!(!hub.direct(peer, &[raw_addr], Instant::now() + Duration::from_millis(300), &|| false));
    raw_stop.store(true, Ordering::Release);
    raw_accept.join().unwrap();

    // 2. Real R2 Server with a wrong key (fake peer / MitM) must be rejected.
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let (fake_addr, fake_done) = {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let hub_pub = hub.public();
        let fake = fake_id.clone();
        let handle = thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            rt.block_on(async move {
                let server = Server::bind(loopback_zero(), &fake, &[hub_pub]).await.unwrap();
                tx.send(server.addr()).unwrap();
                while !flag.load(Ordering::Acquire) {
                    if let Ok(Ok(pending)) = tokio::time::timeout(Duration::from_millis(50), server.accept()).await {
                        let _ = pending.finish().await;
                    }
                }
            });
        });
        (rx.recv().unwrap(), (stop, handle))
    };
    assert!(!hub.direct(peer, &[fake_addr], Instant::now() + Duration::from_millis(350), &|| false));
    fake_done.0.store(true, Ordering::Release);
    fake_done.1.join().unwrap();

    // 3. Hung TCP listener cancelled mid-dial stops promptly without waiting for deadline.
    let hung = TcpListener::bind(loopback_zero()).unwrap();
    let hung_addr = hung.local_addr().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let flip = cancel.clone();
    let flipper = thread::spawn(move || {
        thread::sleep(Duration::from_millis(60));
        flip.store(true, Ordering::Release);
    });
    let started = Instant::now();
    assert!(!hub.direct(peer, &[hung_addr], Instant::now() + Duration::from_secs(5), &|| cancel.load(Ordering::Acquire)));
    assert!(started.elapsed() < Duration::from_millis(800), "cancellation took {:?}", started.elapsed());
    flipper.join().unwrap();
    drop(hung);

    // 4. Pre-cancelled or expired deadline returns false immediately without selecting a connection.
    let (real_addr, accepted_real, real_stop, real_handle) = {
        let (tx, rx) = mpsc::channel();
        let accepted = Arc::new(AtomicBool::new(false));
        let seen = accepted.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let hub_pub = hub.public();
        let remote = remote_id.clone();
        let handle = thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            rt.block_on(async move {
                let server = Server::bind(loopback_zero(), &remote, &[hub_pub]).await.unwrap();
                tx.send(server.addr()).unwrap();
                let mut tasks = tokio::task::JoinSet::new();
                while !flag.load(Ordering::Acquire) {
                    if let Ok(Ok(pending)) = tokio::time::timeout(Duration::from_millis(50), server.accept()).await {
                        let seen = seen.clone();
                        tasks.spawn(async move {
                            if let Ok(Incoming::Machine(_)) = pending.finish().await {
                                seen.store(true, Ordering::Release);
                            }
                        });
                    }
                    while tasks.try_join_next().is_some() {}
                }
                tasks.abort_all();
            });
        });
        (rx.recv().unwrap(), accepted, stop, handle)
    };
    assert!(!hub.direct(peer, &[real_addr], Instant::now() + Duration::from_secs(2), &|| true));
    assert!(!hub.direct(peer, &[real_addr], Instant::now(), &|| false));
    assert!(!accepted_real.load(Ordering::Acquire), "cancelled or expired attempt must never be selected");

    // 5. Real authenticated R2 peer succeeds.
    assert!(hub.direct(peer, &[real_addr], Instant::now() + Duration::from_secs(3), &|| false));
    assert!(wait_until(Duration::from_secs(1), || accepted_real.load(Ordering::Acquire)));
    real_stop.store(true, Ordering::Release);
    real_handle.join().unwrap();
    drop(rt);
}

#[test]
fn in_flight_handshake_revoked_before_completion_is_never_admitted() {
    let tmp = tempfile::tempdir().unwrap();
    let mut core = make_core(tmp.path());
    let edge = MachineEdge::open(&places::data_v2(tmp.path()), loopback_zero(), false).unwrap();
    let own_key = PublicKey(edge.public());
    core.try_unit(|cx| {
        records::set_local_public_key(cx, own_key);
        MachineSetReachable { on: true }.run(cx).map(drop)
    })
    .unwrap()
    .unwrap();
    let peer_a = quic_id();
    let peer_b = quic_id();
    let id_a = MachineId([3; 8]);
    let id_b = MachineId([4; 8]);
    commit_remote_peer(&mut core, own_key, id_a, PublicKey(peer_a.public()), "peer-a", 1);
    commit_remote_peer(&mut core, own_key, id_b, PublicKey(peer_b.public()), "peer-b", 2);
    let mut runner = Runner::new(edge.clone());
    runner.sync(core.model());
    assert!(wait_until(Duration::from_secs(2), || edge.is_listening()));
    let addr = edge.bound_addr().unwrap();

    // Open a raw TCP connection so `Server::accept` spawns `Pending::finish` while Peer A is still authorized.
    let mut stalled = TcpStream::connect(addr).unwrap();
    stalled.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    thread::sleep(Duration::from_millis(30));

    // Revoke Peer A while the handshake is in flight (keeping Peer B so the listener stays up).
    core.try_unit(|cx| records::set_machine_enabled(cx, id_a, false)).unwrap().unwrap();
    runner.sync(core.model());

    // The aborted in-flight socket closes without admitting any link, and new dials from Peer A fail.
    let mut buf = [0u8; 1];
    let _ = stalled.write_all(&[0x16, 0x03, 0x01, 0x00, 0x01, 0x00]);
    assert!(matches!(stalled.read(&mut buf), Ok(0) | Err(_)));
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let dial_a = Dialer::new(loopback_zero(), &peer_a, edge.public(), addr, addr).unwrap();
        assert!(dial_a.connect(Transport::Tcp).await.is_err());
        assert!(dial_a.connect(Transport::Quic).await.is_err());
    });
    assert_eq!(edge.accepted_count(), 0);
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireOffer {
    peer: Identity,
    protocol: deckhand_protocol::version::Protocol,
    offer: PairOffer,
    repair: bool,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireAccepted {
    protocol: deckhand_protocol::version::Protocol,
    commit: PairCommit,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireConfirm {
    peer: Identity,
    hub: Identity,
    attempt: u64,
    revision: u64,
}

#[test]
fn serve_loads_identity_after_core_lock_and_pairs_over_real_loopback_transport() {
    // Part A: when the core lock is already held, serve_with_listen returns ThereIsOne without creating machine.pk8.
    let locked_dir = tempfile::tempdir().unwrap();
    let held = the_lock(locked_dir.path(), Duration::from_secs(1)).unwrap().unwrap();
    let system = System { manager: Manager::Launchd { launchctl: locked_dir.path().join("none") }, waits: Waits { other: Duration::from_millis(50), ..System::here().waits }, ..System::here() };
    let end = serve_with_listen(&system, locked_dir.path(), locked_dir.path(), false, loopback_zero()).unwrap();
    assert_eq!(end, End::ThereIsOne);
    assert!(!places::data_v2(locked_dir.path()).join("machine.pk8").exists(), "identity must never be created before core lock");
    drop(held);

    // Part B: two real cores (hub + receiver) complete R7 pairing + pinned R2 direct probe over loopback.
    let hub_tmp = tempfile::tempdir().unwrap();
    let recv_tmp = tempfile::tempdir().unwrap();
    let mut hub_core = make_core(hub_tmp.path());

    // Reserve a free loopback port for the receiver's lazy listener (closed before Confirm, bound right after Confirm).
    let probe_port = TcpListener::bind(loopback_zero()).unwrap().local_addr().unwrap().port();
    let recv_listen = SocketAddr::from(([127, 0, 0, 1], probe_port));

    let hub_edge = MachineEdge::open(&places::data_v2(hub_tmp.path()), loopback_zero(), false).unwrap();
    let hub_id = Identity { machine: hub_core.model().engine.machine(), key: PublicKey(hub_edge.public()) };
    hub_core
        .try_unit(|cx| {
            records::set_local_public_key(cx, hub_id.key);
            Ok(())
        })
        .unwrap()
        .unwrap();

    // Local TCP bridge acts as the stand-in SSH transport to the receiver core loop.
    let ssh_bridge = TcpListener::bind(loopback_zero()).unwrap();
    let bridge_addr = ssh_bridge.local_addr().unwrap();
    let recv_path = recv_tmp.path().to_path_buf();
    let (ready_tx, ready_rx) = mpsc::sync_channel(1);
    let recv_thread = thread::spawn(move || {
        let mut recv_core = make_core(&recv_path);
        let recv_edge = MachineEdge::open(&places::data_v2(&recv_path), recv_listen, false).unwrap();
        let recv_id = Identity { machine: recv_core.model().engine.machine(), key: PublicKey(recv_edge.public()) };
        recv_core
            .try_unit(|cx| {
                records::set_local_public_key(cx, recv_id.key);
                Ok(())
            })
            .unwrap()
            .unwrap();
        // Receiver starts not reachable and not listening; first_install=true enables reachability only on Confirm.
        let mut recv_runner = Runner::new(recv_edge.clone());
        recv_runner.sync(recv_core.model());
        assert!(!recv_edge.is_listening());
        ready_tx.send((recv_id, recv_edge.clone())).unwrap();

        let (mut stream, _) = ssh_bridge.accept().unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        writeln!(stream, "{}", serde_json::to_string(&recv_id).unwrap()).unwrap();
        stream.flush().unwrap();
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let WireOffer { peer, protocol, offer, repair } = serde_json::from_str(&line).unwrap();
        assert_eq!(peer, recv_id);
        assert!(PROTOCOL.agree(protocol).is_ok() && !repair);
        let addrs: Vec<Line> = recv_edge.addresses().into_iter().map(|a| Line::cleaned(&a.to_string())).collect();
        // Listener is still NOT bound before Confirm commits!
        assert!(!recv_edge.is_listening());
        let (handle, commit) = recv_core
            .try_unit(|cx| {
                assert!(records::may_pair_here(cx.model, true));
                records::accept_pair_offer(cx, offer, recv_id.key, &addrs)
            })
            .unwrap()
            .unwrap();
        let revision = commit.responder_removal_rev;
        writeln!(stream, "{}", serde_json::to_string(&Some(WireAccepted { protocol: PROTOCOL, commit })).unwrap()).unwrap();
        stream.flush().unwrap();
        line.clear();
        reader.read_line(&mut line).unwrap();
        let confirm: WireConfirm = serde_json::from_str(&line).unwrap();
        assert_eq!((confirm.peer, confirm.hub, confirm.attempt, confirm.revision), (recv_id, hub_id, handle.attempt, revision));
        recv_core.try_unit(|cx| records::confirm_ssh(cx, &handle, revision, true)).unwrap().unwrap();
        // Receiver loop syncs edge immediately after Confirm commits (enabling listener for hub's pinned probe).
        recv_runner.sync(recv_core.model());
        writeln!(stream, "true").unwrap();
        stream.flush().unwrap();
        // Wait until hub's direct probe completes before dropping receiver runner.
        assert!(wait_until(Duration::from_secs(5), || recv_edge.accepted_count() >= 1));
        assert!(recv_edge.is_listening());
        drop(recv_runner);
    });
    let (recv_id, recv_edge) = ready_rx.recv().unwrap();

    // Stand-in ssh script replays the R7 probe/install header and bridges pair-hub JSON lines over loopback TCP.
    let helper = hub_tmp.path().join("fake-ssh");
    let script = format!(
        r#"#!/bin/sh
set -eu
echo 'deckhand Linux x86_64'
echo '{}'
echo installed
read -r launch
python3 -c '
import socket, sys, select
s = socket.create_connection(("127.0.0.1", {}))
sf = s.makefile("rwb", buffering=0)
for _ in range(3):
    line = sf.readline()
    if not line: break
    sys.stdout.buffer.write(line); sys.stdout.buffer.flush()
    if _ == 2: break
    req = sys.stdin.buffer.readline()
    if not req: break
    sf.write(req); sf.flush()
'
"#,
        serde_json::to_string(&recv_id).unwrap(),
        bridge_addr.port(),
    );
    fs::write(&helper, script).unwrap();
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();

    struct CoreHub<'a> {
        core: &'a mut Core,
        handle: PairHandle,
        committed: Option<u64>,
    }
    impl Hub for CoreHub<'_> {
        fn current(&self) -> Result<(), Failure> {
            Ok(())
        }
        fn reserve(&mut self, peer: Identity) -> Result<PairOffer, Failure> {
            let h = self.handle.clone();
            let (bound, offer) = self.core.try_unit(|cx| records::bind_ssh(cx, &h, peer.machine, peer.key)).unwrap().map_err(|_| Failure::Identity)?;
            self.handle = bound;
            Ok(offer)
        }
        fn commit(&mut self, commit: PairCommit) -> Result<(), Failure> {
            let h = self.handle.clone();
            let rev = self
                .core
                .try_unit(|cx| {
                    let machine = records::commit_pair_local(cx, &h, commit)?;
                    Ok(records::removal_rev_of(cx.model, machine))
                })
                .unwrap()
                .map_err(|_| Failure::Identity)?;
            self.committed = Some(rev);
            Ok(())
        }
    }

    hub_core.try_unit(|cx| deckhand_protocol::command::desk::MachinePair { target: Line::cleaned("example.invalid"), name: None }.run(cx).map(drop)).unwrap().unwrap();
    let job = hub_core.try_unit(|cx| Ok(records::take_ssh(cx).unwrap())).unwrap().unwrap();
    let mut hub_bridge = CoreHub { core: &mut hub_core, handle: PairHandle { key: job.key, attempt: job.attempt }, committed: None };
    let mut ssh = Ssh::open(&helper, "example.invalid").unwrap();
    let outcome = pair(&mut ssh, &mut hub_bridge, hub_id, None, hub_edge.as_ref(), |_| Err(Failure::Package));
    assert_eq!(outcome, Ok(()), "pairing with production MachineEdge must complete over real R2 transport");
    let rev = hub_bridge.committed.unwrap();
    let handle = hub_bridge.handle;
    hub_core.try_unit(|cx| records::ssh_finished(cx, &handle, rev, None)).unwrap().unwrap();
    assert!(records::record_of(hub_core.model(), recv_id.machine).is_some());
    recv_thread.join().unwrap();
    assert!(!recv_edge.is_listening() && !recv_edge.has_worker());
}
