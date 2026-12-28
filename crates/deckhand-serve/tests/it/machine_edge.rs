//! Production machine edge integration tests: lazy R2 listener exposure, refresh/revocation,
//! rapid-restore and coalesced-sync fencing, forced-TCP selection delivery, real `serve_with_listen`
//! registration/loop sync, and two-core loopback pairing.

use std::{
    fs,
    io::{self, BufRead, BufReader, ErrorKind, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream, UdpSocket},
    os::unix::{fs::PermissionsExt, net::UnixStream},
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
        Core, Event, HOLDER_NEEDS, Handle, Setup,
        io::{BeganWith, FromHolder, Holder, LinkId, Mark, MessageBus, Peer, ProcessId, Sent, Signed},
    },
    machines::{self as records, PairCommit, PairHandle, PairOffer, PairedHow, PublicKey},
    model::place::Place,
    terminal,
};
use deckhand_files::{credentials::Places, system::Trash};
use deckhand_holder_wire::{
    ChildKey, Moment,
    message::{Piece, ToCore},
};
use deckhand_os::{machine, places, sock, wake};
use deckhand_protocol::{
    caller::Caller,
    command::{
        Command,
        desk::{ConfirmAccept, MachineRemove, MachineSetEnabled, MachineSetReachable, Quit},
    },
    frame::{Channel, Frame},
    hello::{Client as HelloClient, ClientRun, Hello, MachineHello, WindowHello, write_hello},
    id::{ClientId, MachineId, RequestId, StoreEpoch, TabId},
    limits::FRAME_BYTES_MAX,
    message::{ClientMessage, CoreMessage, Final, FromCore, Ping, Request, Said, read_core, write as write_client},
    number::Count,
    text::{Line, Secret, Sha256},
    version::PROTOCOL,
};
use deckhand_serve::{
    edge::{
        machine::{MachineEdge, Runner},
        quic::{Dialer, Identity as QuicIdentity, Incoming, Server, Transport},
    },
    handover,
    io::{HolderLink, World, logs::Logs, store::Store, watch::Eyes, workers::Workers},
    launch::system::{Manager, Names, System, WAITS, Waits},
    link::{Around, ByteStream, Door, End, Links, Parts, live, serve as link_serve, the_lock},
    machines::{Edge, Failure, Hub, Identity, Service, pair, ssh::Ssh},
};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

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

/// Deterministic close oracle: accepts only explicit EOF or transport disconnect errors,
/// and rejects timeouts (`WouldBlock` / `TimedOut`) or unexpected data.
fn assert_peer_closed(res: io::Result<usize>, context: &str) {
    match res {
        Ok(0) => {}
        Err(e) if matches!(e.kind(), ErrorKind::NotConnected | ErrorKind::ConnectionReset | ErrorKind::BrokenPipe | ErrorKind::UnexpectedEof | ErrorKind::ConnectionAborted) => {}
        Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
            panic!("{context}: timed out waiting for peer close ({e})");
        }
        other => panic!("{context}: expected peer-initiated close, got {other:?}"),
    }
}

fn synthetic_system(root: &Path, home: &Path) -> System {
    System {
        names: Names {
            holder_jobs: "dev.deckhand.test.hold.",
            core_jobs: "dev.deckhand.test.core.",
            holder_scopes: "deckhand-test-holder-",
            core_scopes: "deckhand-test-core-",
            unit: "deckhand-core-test.service",
        },
        account: Some(places::Account { home: home.to_path_buf(), name: "test".into(), shell: "/bin/sh".into() }),
        manager: Manager::Launchd { launchctl: root.join("no-launchctl") },
        is_left_over: |_, _| false,
        limit: Duration::from_secs(2),
        trial: handover::LIMITS,
        waits: Waits { other: Duration::from_millis(50), holder: Duration::from_millis(50), goodbye: Duration::from_millis(200), ..WAITS },
    }
}

async fn assert_link_closed(control: &mut deckhand_serve::edge::quic::Pipe, context: &str) {
    let mut byte = [0u8; 1];
    let res = tokio::time::timeout(Duration::from_secs(1), control.read(&mut byte)).await.unwrap_or_else(|_| panic!("{context}: timed out waiting for revoked link to close"));
    assert_peer_closed(res, context);
}

/// Connect and asynchronously await server transport admission via `MachineEdge`'s watch notification (zero polling sleeps).
async fn connect_admitted(edge: &MachineEdge, dial: &Dialer, via: Transport) -> deckhand_serve::edge::quic::Link {
    let target = edge.accepted_count() + 1;
    let link = dial.connect(via).await.unwrap();
    let admitted = tokio::time::timeout(Duration::from_secs(5), edge.wait_accepted_async(target)).await.unwrap_or_else(|_| panic!("server did not admit link over {via:?}"));
    assert!(admitted, "server stopped before admitting link over {via:?}");
    link
}

fn bind_loopback_pair() -> (TcpListener, UdpSocket, SocketAddr) {
    for _ in 0..16 {
        let tcp = TcpListener::bind(loopback_zero()).unwrap();
        let addr = tcp.local_addr().unwrap();
        if let Ok(udp) = UdpSocket::bind(addr) {
            return (tcp, udp, addr);
        }
    }
    panic!("failed to reserve a matching loopback TCP/UDP port pair");
}

/// Bind a loopback address where UDP is blackholed (silently dropped) and TCP is forwarded
/// transparently to `backend`. Forces `Edge::direct` to complete selection over TCP/yamux.
struct TcpOnlyProxy {
    addr: SocketAddr,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl TcpOnlyProxy {
    fn start(backend: SocketAddr) -> Self {
        // Bind UDP on the exact same loopback port without ever answering: blackholes all QUIC packets.
        let (tcp, blackhole_udp, addr) = bind_loopback_pair();
        let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let handle = thread::spawn(move || {
            let _hold_udp = blackhole_udp;
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            rt.block_on(async move {
                tcp.set_nonblocking(true).unwrap();
                let listener = tokio::net::TcpListener::from_std(tcp).unwrap();
                ready_tx.send(()).unwrap();
                let mut tasks = tokio::task::JoinSet::new();
                loop {
                    tokio::select! {
                        biased;
                        _ = &mut stop_rx => break,
                        got = listener.accept() => {
                            let Ok((mut inbound, _)) = got else { break };
                            let _ = inbound.set_nodelay(true);
                            tasks.spawn(async move {
                                if let Ok(mut outbound) = tokio::net::TcpStream::connect(backend).await {
                                    let _ = outbound.set_nodelay(true);
                                    let _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound).await;
                                }
                            });
                        }
                        _ = tasks.join_next(), if !tasks.is_empty() => {}
                    }
                }
                tasks.abort_all();
            });
        });
        ready_rx.recv().unwrap();
        Self { addr, stop: Some(stop_tx), handle: Some(handle) }
    }

    fn addr(&self) -> SocketAddr {
        self.addr
    }
}

impl Drop for TcpOnlyProxy {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Bind a loopback address where TCP is blackholed (accepted but never answered) and UDP is forwarded
/// transparently to `backend`. Forces `Edge::direct` to complete selection over QUIC.
struct QuicOnlyProxy {
    addr: SocketAddr,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl QuicOnlyProxy {
    fn start(backend: SocketAddr) -> Self {
        // Bind TCP on the exact same loopback port without answering TLS: blackholes TCP probes.
        let (blackhole_tcp, udp, addr) = bind_loopback_pair();
        let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let handle = thread::spawn(move || {
            let _hold_tcp = blackhole_tcp;
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            rt.block_on(async move {
                udp.set_nonblocking(true).unwrap();
                let front = tokio::net::UdpSocket::from_std(udp).unwrap();
                let back = tokio::net::UdpSocket::bind(loopback_zero()).await.unwrap();
                ready_tx.send(()).unwrap();
                let mut client: Option<SocketAddr> = None;
                let (mut up, mut down) = ([0u8; 4096], [0u8; 4096]);
                loop {
                    tokio::select! {
                        biased;
                        _ = &mut stop_rx => break,
                        got = front.recv_from(&mut up) => {
                            let Ok((len, from)) = got else { break };
                            client = Some(from);
                            let _ = back.send_to(&up[..len], backend).await;
                        }
                        got = back.recv_from(&mut down) => {
                            let Ok((len, from)) = got else { break };
                            if from == backend
                                && let Some(peer) = client
                            {
                                let _ = front.send_to(&down[..len], peer).await;
                            }
                        }
                    }
                }
            });
        });
        ready_rx.recv().unwrap();
        Self { addr, stop: Some(stop_tx), handle: Some(handle) }
    }

    fn addr(&self) -> SocketAddr {
        self.addr
    }
}

impl Drop for QuicOnlyProxy {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Minimal framed Window client attached via [`Door::open`] (matching `hello.rs`) to drive
/// the real `link::serve` + `live()` loop with user commands on both Linux and macOS.
struct WindowClient {
    stream: UnixStream,
    buf: Vec<u8>,
    epoch: StoreEpoch,
    client_run: u64,
    seq: u64,
}

impl WindowClient {
    fn open(door: &Door, run: &Path, ready_rx: &mpsc::Receiver<()>) -> Self {
        ready_rx.recv_timeout(Duration::from_secs(2)).expect("live() loop did not become ready after publishing window.token");
        let tok_path = places::run_v2(run).join(places::WINDOW_TOKEN);
        Self::with_token(door, Secret::new(fs::read_to_string(&tok_path).unwrap()))
    }
    fn with_token(door: &Door, token: Secret) -> Self {
        let (here, there) = sock::pair().unwrap();
        let self_proc = ProcessId { pid: std::process::id(), started: 1 };
        assert!(door.open(ByteStream::socket(here).unwrap(), Peer::Program { line: vec![self_proc], ours: Some(Signed { version: None }) }));
        let stream = UnixStream::from(there);
        stream.set_nonblocking(false).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        stream.set_write_timeout(Some(Duration::from_secs(1))).unwrap();
        let client_run = 1;
        let mut client = Self { stream, buf: Vec::new(), epoch: StoreEpoch(0), client_run, seq: 0 };
        let hello = write_hello(&Hello {
            protocol: PROTOCOL,
            client: HelloClient::Window(WindowHello { token }),
            version: Some(Line::new("2.0.0").unwrap()),
            run: Some(ClientRun { id: ClientId(client_run), received: Count::default() }),
        });
        client.write_frame(&hello);
        loop {
            match client.read_msg() {
                CoreMessage::Welcome(welcome) => {
                    client.epoch = welcome.store_epoch;
                    return client;
                }
                CoreMessage::Refused(r) => panic!("window hello refused: {:?}", r.refusal),
                _ => continue,
            }
        }
    }

    fn write_frame(&mut self, msg: &[u8]) {
        let mut out = Vec::new();
        Frame::Message(msg).write(&mut out);
        self.stream.write_all(&out).unwrap();
    }

    fn frame(&mut self, frame: Frame<'_>) {
        let mut bytes = vec![];
        frame.write(&mut bytes);
        self.stream.write_all(&bytes).unwrap();
    }
    fn read_frame(&mut self) -> Vec<u8> {
        let mut chunk = [0u8; 4096];
        loop {
            if let Some((_, consumed)) = Frame::split(&self.buf, FRAME_BYTES_MAX).unwrap() {
                return self.buf.drain(..consumed).collect();
            }
            let n = self.stream.read(&mut chunk).expect("core.sock read failed");
            assert!(n > 0, "core.sock closed unexpectedly");
            self.buf.extend_from_slice(&chunk[..n]);
        }
    }

    fn read_msg(&mut self) -> CoreMessage {
        loop {
            let wire = self.read_frame();
            if let Some((Frame::Message(bytes), _)) = Frame::split(&wire, FRAME_BYTES_MAX).unwrap()
                && let Ok(FromCore::Message(msg)) = read_core(bytes)
            {
                return msg;
            }
        }
    }

    fn next_request_id(&mut self) -> RequestId {
        self.seq += 1;
        RequestId { epoch: self.epoch, client: self.client_run, seq: self.seq.into() }
    }

    fn run_ok(&mut self, command: impl Into<Command>) {
        let id = self.next_request_id();
        let bytes = write_client(&ClientMessage::Command(Request { id, command: command.into() }));
        self.write_frame(&bytes);
        self.answer(id);
    }
    fn answer(&mut self, id: RequestId) {
        loop {
            match self.read_msg() {
                CoreMessage::Result(r) if r.id == id => match r.result {
                    Said::Final(f) => {
                        assert!(matches!(f.answer, Final::Ok(_)), "command {id:?} refused: {:?}", f.answer);
                        return;
                    }
                    Said::NeedsConfirmation(nc) => {
                        let accept_id = self.next_request_id();
                        let token = nc.token.expect("window must receive confirmation token");
                        let accept = write_client(&ClientMessage::Command(Request { id: accept_id, command: ConfirmAccept { ask: nc.ask, token }.into() }));
                        self.write_frame(&accept);
                    }
                    Said::Pending(_) => {}
                },
                CoreMessage::Finished(f) if f.id == id => {
                    assert!(matches!(f.answer, Final::Ok(_)), "command {id:?} finished with refusal: {:?}", f.answer);
                    return;
                }
                _ => {}
            }
        }
    }
}

#[test]
fn lazy_listener_exposure_refresh_revocation_rapid_restore_and_clean_shutdown() {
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
    let addr = edge.wait_listening(Duration::from_secs(2)).expect("listener must bind once enabled+reachable+paired");
    assert!(addr.ip().is_loopback() && addr.port() != 0);
    assert_eq!(edge.addresses(), vec![addr]);

    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let mut live_a = rt.block_on(async {
        let dial_a = Dialer::new(loopback_zero(), &peer_a, edge.public(), addr, addr).unwrap();
        let q = connect_admitted(&edge, &dial_a, Transport::Quic).await;
        drop(q);
        let t = connect_admitted(&edge, &dial_a, Transport::Tcp).await;
        // Unknown peer C is refused over both transports.
        let dial_c = Dialer::new(loopback_zero(), &peer_c, edge.public(), addr, addr).unwrap();
        assert!(dial_c.connect(Transport::Quic).await.is_err());
        assert!(dial_c.connect(Transport::Tcp).await.is_err());
        t
    });
    let mut control_a = live_a.take_control().unwrap();

    // Adding Peer B refreshes in place on the same bound port without breaking Peer A.
    commit_remote_peer(&mut core, own_key, id_b, PublicKey(peer_b.public()), "peer-b", 2);
    runner.sync(core.model());
    assert_eq!(edge.bound_addr(), Some(addr));
    let mut live_b = rt.block_on(async {
        let dial_b = Dialer::new(loopback_zero(), &peer_b, edge.public(), addr, addr).unwrap();
        connect_admitted(&edge, &dial_b, Transport::Tcp).await
    });
    let mut control_b = live_b.take_control().unwrap();

    // Rapid global disable -> re-enable in consecutive committed turns BEFORE sync must drop BOTH active links!
    core.try_unit(|cx| MachineSetEnabled { on: false }.run(cx).map(drop)).unwrap().unwrap();
    core.try_unit(|cx| MachineSetEnabled { on: true }.run(cx).map(drop)).unwrap().unwrap();
    runner.sync(core.model());
    rt.block_on(async {
        assert_link_closed(&mut control_a, "Peer A after rapid global disable/enable").await;
        assert_link_closed(&mut control_b, "Peer B after rapid global disable/enable").await;
    });
    drop((control_a, live_a, control_b, live_b));

    // Reconnect both peers, wait until both have been authenticated, then test rapid per-peer
    // disable -> enable BEFORE sync (Peer A fenced, admitted Peer B stays alive).
    let (mut live_a, mut live_b) = rt.block_on(async {
        let dial_a = Dialer::new(loopback_zero(), &peer_a, edge.public(), addr, addr).unwrap();
        let dial_b = Dialer::new(loopback_zero(), &peer_b, edge.public(), addr, addr).unwrap();
        (connect_admitted(&edge, &dial_a, Transport::Tcp).await, connect_admitted(&edge, &dial_b, Transport::Tcp).await)
    });
    let mut control_a = live_a.take_control().unwrap();
    core.try_unit(|cx| records::set_machine_enabled(cx, id_a, false)).unwrap().unwrap();
    core.try_unit(|cx| records::set_machine_enabled(cx, id_a, true)).unwrap().unwrap();
    runner.sync(core.model());
    rt.block_on(async {
        assert_link_closed(&mut control_a, "Peer A after rapid per-peer disable/enable").await;
    });
    assert!(live_b.is_alive(), "unrevoked Peer B must stay alive across Peer A per-peer toggle");
    drop((control_a, live_a));

    // Coalesced watch update: back-to-back syncs for reachable=false then reachable=true must still drop Peer B.
    let mut control_b = live_b.take_control().unwrap();
    core.try_unit(|cx| MachineSetReachable { on: false }.run(cx).map(drop)).unwrap().unwrap();
    runner.sync(core.model());
    core.try_unit(|cx| MachineSetReachable { on: true }.run(cx).map(drop)).unwrap().unwrap();
    runner.sync(core.model());
    rt.block_on(async {
        assert_link_closed(&mut control_b, "Peer B after coalesced reachable off/on").await;
    });
    drop((control_b, live_b));

    // Rapid remove -> re-pair of Peer A before sync drops Peer A's old link.
    let addr = edge.wait_listening(Duration::from_secs(2)).unwrap();
    let mut live_a = rt.block_on(async {
        let dial_a = Dialer::new(loopback_zero(), &peer_a, edge.public(), addr, addr).unwrap();
        connect_admitted(&edge, &dial_a, Transport::Tcp).await
    });
    let mut control_a = live_a.take_control().unwrap();
    core.try_unit(|cx| MachineRemove { machine: id_a }.run(cx).map(drop)).unwrap().unwrap();
    commit_remote_peer(&mut core, own_key, id_a, PublicKey(peer_a.public()), "peer-a", 9);
    runner.sync(core.model());
    rt.block_on(async {
        assert_link_closed(&mut control_a, "Peer A after rapid remove+re-pair").await;
    });
    drop((control_a, live_a));

    // Single disable of Peer A revokes its active connection and rejects new dials, while Peer B still connects.
    let mut live_a = rt.block_on(async {
        let dial_a = Dialer::new(loopback_zero(), &peer_a, edge.public(), addr, addr).unwrap();
        connect_admitted(&edge, &dial_a, Transport::Tcp).await
    });
    let mut control_a = live_a.take_control().unwrap();
    core.try_unit(|cx| records::set_machine_enabled(cx, id_a, false)).unwrap().unwrap();
    assert_eq!(records::allowed_peers(core.model()), vec![PublicKey(peer_b.public())]);
    runner.sync(core.model());
    rt.block_on(async {
        assert_link_closed(&mut control_a, "Peer A after single disable").await;
        let dial_a = Dialer::new(loopback_zero(), &peer_a, edge.public(), addr, addr).unwrap();
        assert!(dial_a.connect(Transport::Tcp).await.is_err());
        let dial_b = Dialer::new(loopback_zero(), &peer_b, edge.public(), addr, addr).unwrap();
        assert!(dial_b.connect(Transport::Tcp).await.is_ok());
    });
    drop((control_a, live_a));

    // Removing Peer B leaves authorized set empty -> listener closes port and worker exits.
    core.try_unit(|cx| MachineRemove { machine: id_b }.run(cx).map(drop)).unwrap().unwrap();
    runner.sync(core.model());
    assert!(edge.wait_stopped(Duration::from_secs(2)));
    assert!(TcpStream::connect(addr).is_err(), "port must be closed when no peer is authorized");

    // Re-enabling Peer A cleanly re-binds after empty->non-empty transition.
    core.try_unit(|cx| records::set_machine_enabled(cx, id_a, true)).unwrap().unwrap();
    runner.sync(core.model());
    let addr2 = edge.wait_listening(Duration::from_secs(2)).unwrap();
    rt.block_on(async {
        let dial_a = Dialer::new(loopback_zero(), &peer_a, edge.public(), addr2, addr2).unwrap();
        assert!(dial_a.connect(Transport::Quic).await.is_ok());
    });

    // Global machines_on=false closes listener immediately.
    core.try_unit(|cx| MachineSetEnabled { on: false }.run(cx).map(drop)).unwrap().unwrap();
    assert!(records::allowed_peers(core.model()).is_empty());
    runner.sync(core.model());
    assert!(edge.wait_stopped(Duration::from_secs(2)));

    // Re-enable machines_on, then drop Runner -> clean shutdown with zero leaked threads or ports.
    core.try_unit(|cx| MachineSetEnabled { on: true }.run(cx).map(drop)).unwrap().unwrap();
    runner.sync(core.model());
    let addr3 = edge.wait_listening(Duration::from_secs(2)).unwrap();
    drop(runner);
    assert!(!edge.is_listening() && !edge.has_worker());
    assert!(TcpStream::connect(addr3).is_err());
}

#[test]
fn direct_probe_rejects_raw_sockets_wrong_keys_cancellation_and_proves_forced_quic_and_tcp() {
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
        while !raw_flag.load(Ordering::Acquire) {
            if let Ok((mut s, _)) = raw_tcp.accept() {
                if raw_flag.load(Ordering::Acquire) {
                    break;
                }
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\n\r\n");
            }
        }
    });
    assert!(!hub.direct(peer, &[raw_addr], Instant::now() + Duration::from_millis(300), &|| false));
    raw_stop.store(true, Ordering::Release);
    let _ = TcpStream::connect(raw_addr);
    raw_accept.join().unwrap();

    // 2. Real R2 Server with a wrong key (fake peer / MitM) must be rejected.
    let (fake_addr, fake_stop, fake_handle) = {
        let (tx, rx) = mpsc::sync_channel(1);
        let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();
        let hub_pub = hub.public();
        let fake = fake_id.clone();
        let handle = thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            rt.block_on(async move {
                let server = Server::bind(loopback_zero(), &fake, &[hub_pub]).await.unwrap();
                tx.send(server.addr()).unwrap();
                let mut tasks = tokio::task::JoinSet::new();
                loop {
                    tokio::select! {
                        biased;
                        _ = &mut stop_rx => break,
                        got = server.accept() => {
                            if let Ok(pending) = got {
                                tasks.spawn(async move { pending.finish().await });
                            }
                        }
                        _ = tasks.join_next(), if !tasks.is_empty() => {}
                    }
                }
                tasks.abort_all();
            });
        });
        (rx.recv().unwrap(), stop_tx, handle)
    };
    assert!(!hub.direct(peer, &[fake_addr], Instant::now() + Duration::from_millis(300), &|| false));
    let _ = fake_stop.send(());
    fake_handle.join().unwrap();

    // 3. Hung TCP listener cancelled deterministically on accept (no raw sleep!) stops promptly.
    let hung = TcpListener::bind(loopback_zero()).unwrap();
    let hung_addr = hung.local_addr().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let flip = cancel.clone();
    let canceller = thread::spawn(move || {
        // Hold the accepted socket open so TLS stalls, and cancel immediately once dial connects.
        let _stalled_peer = hung.accept().unwrap();
        flip.store(true, Ordering::Release);
        _stalled_peer
    });
    let started = Instant::now();
    assert!(!hub.direct(peer, &[hung_addr], Instant::now() + Duration::from_secs(2), &|| cancel.load(Ordering::Acquire)));
    assert!(started.elapsed() < Duration::from_millis(800), "cancellation took {:?}", started.elapsed());
    drop(canceller.join().unwrap());

    // 4. Real authorized R2 Server recording every admitted Transport (keeping Link alive as production does).
    let (real_addr, seen_rx, real_stop, real_handle) = {
        let (addr_tx, addr_rx) = mpsc::sync_channel(1);
        let (seen_tx, seen_rx) = mpsc::channel::<Transport>();
        let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();
        let hub_pub = hub.public();
        let remote = remote_id.clone();
        let handle = thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            rt.block_on(async move {
                let server = Server::bind(loopback_zero(), &remote, &[hub_pub]).await.unwrap();
                addr_tx.send(server.addr()).unwrap();
                let mut tasks = tokio::task::JoinSet::new();
                let mut admitted = Vec::new();
                loop {
                    tokio::select! {
                        biased;
                        _ = &mut stop_rx => break,
                        done = tasks.join_next(), if !tasks.is_empty() => {
                            if let Some(Ok(Ok(Incoming::Machine(link)))) = done {
                                let _ = seen_tx.send(link.transport());
                                admitted.push(link);
                            }
                        }
                        got = server.accept() => {
                            if let Ok(pending) = got {
                                tasks.spawn(async move { pending.finish().await });
                            }
                        }
                    }
                }
                tasks.abort_all();
                drop(admitted);
            });
        });
        (addr_rx.recv().unwrap(), seen_rx, stop_tx, handle)
    };

    // Pre-cancelled or expired deadline returns false immediately without selecting a connection.
    assert!(!hub.direct(peer, &[real_addr], Instant::now() + Duration::from_secs(1), &|| true));
    assert!(!hub.direct(peer, &[real_addr], Instant::now(), &|| false));
    assert!(seen_rx.try_recv().is_err(), "cancelled or expired attempt must never be selected");

    // 5. FORCED-TCP PROOF: UDP blackholed on proxy port; TCP selection `1u8` MUST reach receiver BEFORE direct() returns true.
    let tcp_only = TcpOnlyProxy::start(real_addr);
    assert!(hub.direct(peer, &[tcp_only.addr()], Instant::now() + Duration::from_secs(2), &|| false), "forced-TCP direct probe must succeed");
    let tcp_transport = seen_rx.recv_timeout(Duration::from_secs(1)).expect("receiver MUST complete TCP selection (Incoming::Machine) when direct() returns true");
    assert_eq!(tcp_transport, Transport::Tcp, "forced-TCP probe must arrive on receiver over TCP");
    drop(tcp_only);

    // 6. FORCED-QUIC PROOF: TCP blackholed on proxy port; QUIC selection `1u8` MUST reach receiver BEFORE direct() returns true.
    let quic_only = QuicOnlyProxy::start(real_addr);
    assert!(hub.direct(peer, &[quic_only.addr()], Instant::now() + Duration::from_secs(2), &|| false), "forced-QUIC direct probe must succeed");
    let quic_transport = seen_rx.recv_timeout(Duration::from_secs(1)).expect("receiver MUST complete QUIC selection (Incoming::Machine) when direct() returns true");
    assert_eq!(quic_transport, Transport::Quic, "forced-QUIC probe must arrive on receiver over QUIC");
    drop(quic_only);

    let _ = real_stop.send(());
    real_handle.join().unwrap();
}

fn machine_hello(machine: MachineId) -> Vec<u8> {
    write_hello(&Hello { protocol: PROTOCOL, client: HelloClient::Machine(MachineHello { machine, name: Line::cleaned("peer") }), run: None, version: None })
}

async fn exchange(control: &mut deckhand_serve::edge::quic::Pipe, message: &[u8]) -> CoreMessage {
    tokio::time::timeout(Duration::from_secs(1), async {
        let mut frame = vec![];
        Frame::Message(message).write(&mut frame);
        control.write_all(&frame).await.unwrap();
        frame.clear();
        loop {
            if let Some((Frame::Message(reply), _)) = Frame::split(&frame, FRAME_BYTES_MAX).unwrap() {
                let FromCore::Message(message) = read_core(reply).unwrap() else { panic!("unexpected reply") };
                return message;
            }
            assert_ne!(control.read_buf(&mut frame).await.unwrap(), 0);
        }
    })
    .await
    .expect("the writer must wake up and answer")
}

fn make_setup(data: &Path, run: &Path, window: Sha256) -> Setup {
    let text = |s: &str| Line::new(s).unwrap();
    let socket = places::run_v2(run).join(places::CORE_SOCKET);
    Setup {
        home: Place::new(data.to_str().unwrap()).unwrap(),
        data: Place::new(data.to_str().unwrap()).unwrap(),
        home_said: None,
        name: text("desk"),
        os: text("linux"),
        arch: text("x86_64"),
        version: None,
        managed: true,
        runs_without_login: true,
        window,
        large_view: FRAME_BYTES_MAX as usize,
        holder_needs: HOLDER_NEEDS,
        began_with: BeganWith::default(),
        installed: None,
        integrations: None,
        failed_version: None,
        is_tried: false,
        gives_way: false,
        temporary: vec![],
        socket: Place::new(socket.to_str().unwrap()).unwrap(),
        boot: "boot-1".into(),
    }
}

struct Stop(mpsc::Sender<()>, wake::Waker, Option<thread::JoinHandle<Result<End, String>>>);
impl Drop for Stop {
    fn drop(&mut self) {
        if let Some(server) = self.2.take() {
            let _ = self.0.send(());
            self.1.wake();
            let _ = server.join();
        }
    }
}

fn serving(system: &System, run: &Path, data: &Path, listen: SocketAddr) -> (Stop, Arc<MachineEdge>, WindowClient) {
    serving_with(system, run, data, listen, None, |_| {})
}

fn serving_with(
    system: &System,
    run: &Path,
    data: &Path,
    listen: SocketAddr,
    version: Option<&'static str>,
    configure: impl FnOnce(&mut MachineEdge) + Send + 'static,
) -> (Stop, Arc<MachineEdge>, WindowClient) {
    let (door_tx, door_rx) = mpsc::sync_channel(1);
    let (edge_tx, edge_rx) = mpsc::sync_channel(1);
    let (live_tx, live_rx) = mpsc::sync_channel(1);
    let (sys1, run1, data1) = (system.clone(), run.to_owned(), data.to_owned());
    let (stop_tx, stop_rx) = mpsc::channel();
    let server_thread = thread::spawn(move || {
        let lock = the_lock(&data1, Duration::from_secs(1)).unwrap().unwrap();
        let mut edge = MachineEdge::open_with_lock(&places::data_v2(&data1), &lock, listen, false).unwrap();
        configure(Arc::get_mut(&mut edge).unwrap());
        edge_tx.send(edge.clone()).unwrap();
        link_serve(&run1, lock, |links| {
            door_tx.send((links.door(), links.waker())).unwrap();
            let runner = Runner::new(edge.clone());
            runner.set_waker(links.waker());
            let service = Service::new(sys1.clone(), &data1, &run1, links.waker(), Some(edge.clone()));
            let workers = Workers::new(Places { data: data1.clone(), run: Some(run1.clone()), ..Places::default() }, Trash::Folder(data1.join("Trash")), links.waker());
            let eyes = Eyes::new(links.waker(), |_| {});
            let world = World { store: Store::of(&data1), found: None, workers: workers.clone(), logs: Logs::new(&data1, &run1), eyes: eyes.clone(), bus: links.clone(), holder: NoHolder };
            let (ends, closes) = (workers.clone(), eyes.clone());
            let ended = move || workers.take().or_else(|| eyes.take());
            let (d_setup, r_setup) = (data1.clone(), run1.clone());
            let notify_live = std::sync::Mutex::new(Some(live_tx));
            Ok(Parts {
                io: Box::new(world),
                setup: Box::new(move |window| Setup { version: version.map(Line::cleaned), ..make_setup(&d_setup, &r_setup, window) }),
                around: Around {
                    now: || Moment(machine::awake()),
                    ended: Box::new(ended),
                    is_told_to_end: Box::new(move || {
                        if let Some(tx) = notify_live.lock().unwrap().take() {
                            let _ = tx.send(());
                        }
                        stop_rx.try_recv().is_ok()
                    }),
                    gives_way: None,
                    holder: None,
                    machines: Some(service),
                    edge: Some(runner),
                },
                last: Box::new(move |within| {
                    let (until, ok) = (Instant::now() + within, ends.end(within));
                    closes.end(until.saturating_duration_since(Instant::now())) && ok
                }),
            })
        })
    });

    let edge = edge_rx.recv().unwrap();
    let (door, waker) = door_rx.recv().unwrap();
    let stop = Stop(stop_tx, waker, Some(server_thread));
    let win = WindowClient::open(&door, run, &live_rx);
    (stop, edge, win)
}

fn watch(win: &mut WindowClient, view: deckhand_protocol::view::ViewName, until: impl Fn(&deckhand_protocol::view::Views) -> bool) {
    use deckhand_protocol::{
        message::ViewSubscribe,
        view::{OneView, Replica, Selector},
    };
    win.write_frame(&write_client(&ClientMessage::ViewSubscribe(ViewSubscribe { views: vec![Selector::View(OneView { view })] })));
    let mut replica = Replica::default();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !until(replica.views()) {
        assert!(Instant::now() < deadline, "waiting for {view:?}");
        match win.read_msg() {
            CoreMessage::ViewFull(full) => replica.full(full),
            CoreMessage::ViewLarge(large) => {
                use deckhand_protocol::{limits::VIEWS_BYTES_MAX, stream::Incoming};
                let channel = large.views.channel;
                let mut transfer = Incoming::new(large.views, VIEWS_BYTES_MAX).unwrap();
                loop {
                    let wire = win.read_frame();
                    match Frame::split(&wire, FRAME_BYTES_MAX).unwrap().unwrap().0 {
                        Frame::Data { channel: c, offset, bytes } if c == channel => transfer.piece(offset, bytes).unwrap(),
                        Frame::Close { channel: c } if c == channel => break,
                        _ => panic!("unexpected frame in the local view"),
                    }
                }
                replica.large(large.at, &transfer.done().unwrap()).unwrap();
            }
            CoreMessage::ViewDelta(delta) => replica.delta(delta).unwrap(),
            _ => (),
        }
    }
}

// A real serving core with a synthetic holder. Stall only its machine view at MessageBus's
// normal backpressure boundary; Event::Room releases a fresh whole view.
struct Paused {
    links: Links,
    peer: Option<LinkId>,
    blocked: mpsc::SyncSender<LinkId>,
    stop_once: bool,
}
impl MessageBus for Paused {
    fn send(&mut self, to: LinkId, message: Vec<u8>) -> Sent {
        if let Ok(FromCore::Message(CoreMessage::Welcome(w))) = read_core(&message)
            && matches!(w.caller, Caller::UserElsewhere { .. })
        {
            self.peer = Some(to);
        }
        self.links.send(to, message)
    }
    fn view(&mut self, to: LinkId, message: Vec<u8>, beside: Option<(Channel, Arc<[u8]>)>) -> Sent {
        if Some(to) != self.peer {
            return self.links.view(to, message, beside);
        }
        let Ok(FromCore::Message(CoreMessage::ViewLarge(mut large))) = read_core(&message) else { panic!("forced a streamed view") };
        let (channel, bytes) = beside.unwrap();
        if self.stop_once && bytes.windows(9).any(|s| s == b"sent-here") {
            self.stop_once = false;
            self.blocked.try_send(to).unwrap();
            return Sent::No;
        }
        if !self.stop_once && bytes.windows(9).any(|s| s == b"sent-here") {
            // Legal JSON bigger than the entire delta budget; several pieces, one verified hash.
            let mut all = bytes.to_vec();
            all.resize(records::MIRROR_DELTA_BUDGET_MAX + 1, b' ');
            large.views = deckhand_protocol::stream::Streamed::new(channel, &all);
            return self.links.view(to, write_client(&CoreMessage::ViewLarge(large)), Some((channel, all.into())));
        }
        self.links.view(to, message, Some((channel, bytes)))
    }
    fn call(&mut self, to: LinkId, message: Vec<u8>) -> Sent {
        self.links.call(to, message)
    }
    fn stream(&mut self, to: LinkId, channel: Channel, bytes: Arc<[u8]>) -> Sent {
        self.links.stream(to, channel, bytes)
    }
    fn frame(&mut self, to: LinkId, bytes: Vec<u8>) -> Sent {
        self.links.frame(to, bytes)
    }
    fn flows(&self, to: LinkId, beside: usize) -> bool {
        self.links.flows(to, beside)
    }
    fn no_views(&mut self, to: LinkId) {
        self.links.no_views(to)
    }
    fn end_link(&mut self, to: LinkId, bytes: Vec<u8>) {
        self.links.end_link(to, bytes)
    }
}

struct TestPeer {
    stop: Stop,
    edge: Arc<MachineEdge>,
    blocked: mpsc::Receiver<LinkId>,
    events: mpsc::SyncSender<Event>,
    refuse: mpsc::SyncSender<LinkId>,
}
impl TestPeer {
    fn send(&self, event: Event) {
        self.events.try_send(event).unwrap();
        self.stop.1.wake();
    }
    fn print(&self, tab: u64, offset: u64, bytes: &[u8]) {
        let mut offset = offset;
        for bytes in bytes.chunks(deckhand_holder_wire::limits::PIECE_MAX) {
            let mut wire = vec![];
            ToCore::Output { key: ChildKey::new(tab).unwrap(), piece: Piece { offset, bytes } }.put(&mut wire).unwrap();
            self.send(Event::Holder(FromHolder::Said(wire)));
            offset += bytes.len() as u64;
        }
    }
}
fn data_peer(data: &Path, run: &Path) -> (TestPeer, WindowClient) {
    use deckhand_holder_wire::{
        launch::{Kind, Size},
        record::{ChildRecord, Input, InputState, Process, Program},
    };
    let (data, run) = (data.to_owned(), run.to_owned());
    let (ready, listener) = mpsc::sync_channel(1);
    let (stop, stops) = mpsc::channel();
    let (blocked_tx, blocked) = mpsc::sync_channel(1);
    let (events, received) = mpsc::sync_channel(32);
    let (refuse, closing) = mpsc::sync_channel(1);
    let token = Secret::new(["synthetic-", "viewer"].concat());
    let hash = deckhand_core::engine::tokens::hash(&token);
    let join = thread::spawn(move || {
        let lock = the_lock(&data, Duration::from_secs(1)).unwrap().unwrap();
        let edge = MachineEdge::open_with_lock(&places::data_v2(&data), &lock, loopback_zero(), false).unwrap();
        let links = Links::new().unwrap();
        let runner = Runner::new(edge.clone());
        runner.set_waker(links.waker());
        let workers = Workers::new(Places { data: data.clone(), ..Places::default() }, Trash::Folder(data.join("Trash")), links.waker());
        let eyes = Eyes::new(links.waker(), |_| {});
        let bus = Paused { links: links.clone(), peer: None, blocked: blocked_tx, stop_once: true };
        let world = World { store: Store::of(&data), found: None, workers: workers.clone(), logs: Logs::new(&data, &run), eyes: eyes.clone(), bus, holder: NoHolder };
        let mut core = Core::start(Box::new(world), Setup { large_view: 0, ..make_setup(&data, &run, hash) }, &deckhand_core::ALL).unwrap();
        for n in 1..=2 {
            let key = ChildKey::new(n).unwrap();
            let record = ChildRecord {
                label: "shell".into(),
                process: Process::Running,
                program: Some(Program { pid: 101, born: n, file: None }),
                input: Input { state: InputState::Open, accepted: 0, written: 0 },
                output_base: 0,
                told: 0,
                errors_end: 0,
                age_ms: 0,
                size: Some(Size { columns: 80, rows: 24, width: 640, height: 384 }),
                adopted: false,
            };
            core.try_unit(|cx| {
                terminal::starts_with(cx, key, None);
                terminal::shows(cx, TabId::here(n), Some(key), false);
                Ok(())
            })
            .unwrap()
            .unwrap();
            let mut frame = vec![];
            ToCore::Child { key, kind: Kind::Terminal, record }.put(&mut frame).unwrap();
            core.turn(Event::Holder(FromHolder::Said(frame))).unwrap();
        }
        ready.send((links.waker(), links.door(), edge)).unwrap();
        let (jobs, watch) = (workers.clone(), eyes.clone());
        let mut bus = links.clone();
        let mut around = Around {
            now: || Moment(machine::awake()),
            ended: Box::new(move || {
                if let Ok(link) = closing.try_recv() {
                    use deckhand_protocol::{
                        error::{ErrorCode, Refusal},
                        hello::Refused,
                    };
                    let refusal = Refusal::new(ErrorCode::CoreOutdated, "Upgrade required.");
                    bus.end_link(link, write_client(&CoreMessage::Refused(Refused { protocol: PROTOCOL, refusal })));
                }
                received.try_recv().ok().or_else(|| jobs.take()).or_else(|| watch.take())
            }),
            is_told_to_end: Box::new(move || stops.try_recv().is_ok()),
            gives_way: None,
            holder: None,
            machines: None,
            edge: Some(runner),
        };
        let result = live(&mut core, &links, &mut around);
        assert!(workers.end(Duration::from_secs(1)) && eyes.end(Duration::from_secs(1)));
        result.map(|_| End::Over)
    });
    let (waker, door, edge) = listener.recv_timeout(Duration::from_secs(2)).unwrap();
    let peer = TestPeer { stop: Stop(stop, waker, Some(join)), edge, blocked, events, refuse };
    (peer, WindowClient::with_token(&door, token))
}

#[test]
fn restored_one_way_hub_tcp() {
    live_data(Transport::Tcp);
}
#[test]
fn restored_one_way_hub_quic() {
    live_data(Transport::Quic);
}

fn paired(here: &Path, there: &Path) -> (Core, MachineId, PairHandle, PairCommit) {
    let (mut hub, mut remote) = (make_core(here), make_core(there));
    let key = |core: &mut Core, path: &Path| {
        let edge = MachineEdge::open(&places::data_v2(path), loopback_zero(), false).unwrap();
        let key = PublicKey(edge.public());
        core.try_unit(|cx| {
            records::set_local_public_key(cx, key);
            Ok(())
        })
        .unwrap()
        .unwrap();
        key
    };
    key(&mut hub, here);
    let peer = key(&mut remote, there);
    let machine = remote.model().engine.machine();
    let (local, offer) = hub.try_unit(|cx| records::begin_pair_with_identity(cx, machine, peer, "remote", PairedHow::Ssh { target: Line::cleaned("remote.invalid") }, &[])).unwrap().unwrap();
    let (other, commit) = remote
        .try_unit(|cx| {
            MachineSetReachable { on: true }.run(cx).map(drop)?;
            records::accept_pair_offer(cx, offer, peer, &[])
        })
        .unwrap()
        .unwrap();
    remote.try_unit(|cx| records::commit_pair_remote(cx, &other, commit.responder_removal_rev)).unwrap().unwrap();
    drop(remote);
    (hub, machine, local, commit)
}

#[tokio::test]
async fn update_door_refuses_unmanaged_and_drops_revoked_peers() {
    use deckhand_release::{Offer, Target, core_name};
    use deckhand_serve::edge::quic::update::{Info, Reason, Reply};
    let root = tempfile::tempdir().unwrap();
    let mut core = make_core(root.path());
    let edge = MachineEdge::open(&places::data_v2(root.path()), loopback_zero(), false).unwrap();
    let own = PublicKey(edge.public());
    core.try_unit(|cx| {
        records::set_local_public_key(cx, own);
        MachineSetReachable { on: true }.run(cx).map(drop)
    })
    .unwrap()
    .unwrap();
    let hub = quic_id();
    let machine = MachineId([17; 8]);
    commit_remote_peer(&mut core, own, machine, PublicKey(hub.public()), "hub", 1);
    commit_remote_peer(&mut core, own, MachineId([18; 8]), PublicKey(quic_id().public()), "other", 2);
    let mut runner = Runner::new(edge.clone());
    runner.sync(core.model());
    let addr = edge.wait_listening(Duration::from_secs(2)).unwrap();
    let dialer = Dialer::new(loopback_zero(), &hub, edge.public(), addr, addr).unwrap();
    let target = Target::LinuxX86_64;
    let here = Info { key: hub.public(), version: Some("2.0.0".parse().unwrap()), target, managed: true };
    let name = core_name(here.version.unwrap(), target);
    let offer = Offer { name: &name, bytes: b"test", sig: "test" };
    let exchange = dialer.update(Transport::Quic).await.unwrap().hello(here).await.unwrap();
    assert!(!exchange.remote.managed);
    assert_eq!(exchange.offer(offer).await.unwrap(), Reply::Refused { reason: Reason::Unmanaged });
    let open = dialer.update(Transport::Tcp).await.unwrap().hello(here).await.unwrap();
    for enabled in [false, true] {
        core.try_unit(|cx| records::set_machine_enabled(cx, machine, enabled)).unwrap().unwrap();
    }
    runner.sync(core.model());
    assert!(tokio::time::timeout(Duration::from_secs(2), open.offer(offer)).await.unwrap().is_err());
    assert_eq!(edge.accepted_count(), 0, "no update entered the command dispatcher");
}

#[test]
fn update_door_switches_only_after_verified_handoff_and_honours_cancellation() {
    use deckhand_protocol::{command::desk::MachineUpdate, message::ViewUnsubscribe, view::ViewName};
    use deckhand_release::{Asset, Digest, Manifest, Offer, PrivateKey, Target, core_name};
    use deckhand_serve::edge::quic::update::{Info, Reason, Reply};
    use flate2::{Compression, write::GzEncoder};
    let root = tempfile::tempdir().unwrap();
    let system = synthetic_system(root.path(), root.path());
    let here = root.path().join("hub");
    let there = root.path().join("peer");
    let (mut hub, machine, local, mut commit) = paired(&here, &there);
    let data = places::data_v2(&here);
    let identity = QuicIdentity::load_or_create(&data).unwrap();
    let version = "2.3.4".parse().unwrap();
    let target = Target::LinuxX86_64;
    let name = core_name(version, target);
    let top = name.strip_suffix(".tar.gz").unwrap();
    let dir = root.path().join(top);
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(dir.join(target.program()), b"fixture only").unwrap();
    fs::set_permissions(dir.join(target.program()), fs::Permissions::from_mode(0o700)).unwrap();
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    tar.append_dir_all(top, &dir).unwrap();
    let archive = tar.into_inner().unwrap().finish().unwrap();
    let signer = PrivateKey::from_seed([29; 32]);
    let key = signer.public();
    let sig = signer.sign(&Manifest { version, asset: Asset::Core(target), digest: Digest::of(archive.as_slice()).unwrap() });
    // The installer acknowledges only when the test allows it. No process is launched.
    let (installed, received) = mpsc::channel();
    let (reply, wait) = mpsc::channel::<bool>();
    let wait = std::sync::Mutex::new(wait);
    let (_peer, edge, _peer_window) = serving_with(&system, &root.path().join("r"), &there, loopback_zero(), Some("2.0.0"), move |edge| {
        edge.configure_updates(
            key,
            Some(Box::new(move |checked| {
                installed.send(checked.version()).unwrap();
                if wait.lock().unwrap().recv_timeout(Duration::from_secs(5)).unwrap() { Ok(()) } else { Err(io::Error::other("storage failure")) }
            })),
        );
    });
    let addr = edge.wait_listening(Duration::from_secs(2)).unwrap();
    commit.responder_addresses = vec![Line::cleaned(&addr.to_string())];
    hub.try_unit(|cx| records::commit_pair_local(cx, &local, commit)).unwrap().unwrap();
    drop(hub);
    let (stop, _, mut win) = serving_with(&system, &root.path().join("h"), &here, loopback_zero(), Some("2.3.4"), move |edge| edge.configure_updates(key, None));
    let state = |win: &mut WindowClient, switching| {
        watch(win, ViewName::Workspaces, |v| {
            v.workspaces.as_ref().is_some_and(|w| {
                w.machines.iter().any(|m| {
                    m.machine == machine
                        && if switching {
                            m.doing.as_ref().is_some_and(|s| s.as_str() == "Waiting for the updated core…") && m.can_update == Some(false)
                        } else {
                            m.can_update == Some(true) && m.doing.is_none()
                        }
                })
            })
        });
        win.write_frame(&write_client(&ClientMessage::ViewUnsubscribe(ViewUnsubscribe {})));
    };
    state(&mut win, false);
    let update = MachineUpdate { machine, cancel: None };
    win.run_ok(update.clone()); // no signed release available
    state(&mut win, false);
    fs::write(data.join(&name), &archive).unwrap();
    let signature = data.join(format!("{name}.sig"));
    fs::write(&signature, "invalid").unwrap();
    win.run_ok(update.clone());
    state(&mut win, false);
    fs::remove_file(&signature).unwrap();
    let outside = root.path().join("outside.sig");
    fs::write(&outside, &sig).unwrap();
    std::os::unix::fs::symlink(&outside, &signature).unwrap();
    win.run_ok(update.clone()); // even valid bytes outside the store are not a source
    state(&mut win, false);
    fs::remove_file(&signature).unwrap();
    fs::write(&signature, &sig).unwrap();

    // Direct offers exercise the receiver independently of the sending hub's checks.
    let refused = |name: &str, reason| {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
            let dial = Dialer::new(loopback_zero(), &identity, edge.public(), addr, addr).unwrap();
            let hello = Info { key: identity.public(), version: Some(version), target, managed: true };
            let exchange = dial.update(Transport::Quic).await.unwrap().hello(hello).await.unwrap();
            assert_eq!(exchange.remote.version, Some("2.0.0".parse().unwrap()));
            let offer = Offer { name, bytes: &archive, sig: "invalid" };
            assert_eq!(exchange.offer(offer).await.unwrap(), Reply::Refused { reason });
        });
    };
    refused(&core_name("2.0.0".parse().unwrap(), target), Reason::NotNewer);
    refused(&name, Reason::BadOffer);
    assert!(received.try_recv().is_err());
    let start = |win: &mut WindowClient| {
        win.run_ok(update.clone());
        assert_eq!(received.recv_timeout(Duration::from_secs(2)).unwrap(), version);
    };
    start(&mut win);
    reply.send(false).unwrap(); // installer refused
    state(&mut win, false);
    start(&mut win);
    refused(&name, Reason::Busy);
    win.run_ok(MachineUpdate { machine, cancel: Some(true) });
    reply.send(true).unwrap(); // a late acceptance must not switch the cancelled attempt
    state(&mut win, false);
    start(&mut win);
    reply.send(true).unwrap();
    state(&mut win, true);
    drop(stop);
    let restored = make_core(&here);
    let progress = records::record_of(restored.model(), machine).unwrap().update.as_ref().expect("accepted switch persisted");
    assert_eq!(progress.version.as_str(), "2.3.4");
    assert_eq!(progress.stage.as_str(), "Waiting for the updated core…");
}

#[tokio::test]
async fn forward_requires_welcome_on_the_same_link() {
    use deckhand_serve::edge::quic::Stream;
    let root = tempfile::tempdir().unwrap();
    let system = synthetic_system(root.path(), root.path());
    let here = root.path().join("hub");
    let there = root.path().join("peer");
    let (hub, ..) = paired(&here, &there);
    let identity = QuicIdentity::load_or_create(&places::data_v2(&here)).unwrap();
    let (_remote, edge, _window) = serving(&system, &root.path().join("r"), &there, loopback_zero());
    let addr = edge.wait_listening(Duration::from_secs(2)).unwrap();
    let dial = Dialer::new(loopback_zero(), &identity, edge.public(), addr, addr).unwrap();
    let listener = tokio::net::TcpListener::bind(loopback_zero()).await.unwrap();
    let forward = Stream::Forward(listener.local_addr().unwrap().port().try_into().unwrap());
    for via in [Transport::Quic, Transport::Tcp] {
        let mut link = connect_admitted(&edge, &dial, via).await;
        let mut control = link.take_control().unwrap();
        let mut early = link.open(forward).await.unwrap();
        tokio::select! {
            _ = listener.accept() => panic!("{via:?} dialed loopback before Welcome"),
            () = assert_link_closed(&mut early, "provisional forward") => (),
        }
        assert!(matches!(exchange(&mut control, &machine_hello(hub.model().engine.machine())).await, CoreMessage::Welcome(_)));
        let mut pipe = link.open(forward).await.unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            pipe.write_u8(42).await.unwrap();
            let (mut socket, _) = listener.accept().await.unwrap();
            assert_eq!(socket.read_u8().await.unwrap(), 42);
        })
        .await
        .expect("welcomed link must forward");
    }
}

#[test]
fn page_forwards_only_loopback_and_releases_every_lease() {
    use deckhand_protocol::{
        command::{
            desk::{MachineOpenPage, TabClose, TabReply},
            pages::BrowserOpen,
        },
        id::SessionId,
        message::{Answer, CallWhat},
        view::{MachineState, ViewName},
    };
    let root = tempfile::tempdir().unwrap();
    let system = synthetic_system(root.path(), root.path());
    let here = root.path().join("hub");
    let there = root.path().join("peer");
    let (mut hub, machine, local, mut commit) = paired(&here, &there);
    let (_remote, edge, _window) = serving(&system, &root.path().join("r"), &there, loopback_zero());
    let quic = QuicOnlyProxy::start(edge.wait_listening(Duration::from_secs(2)).unwrap());
    commit.responder_addresses = vec![Line::cleaned(&quic.addr().to_string())];
    hub.try_unit(|cx| records::commit_pair_local(cx, &local, commit)).unwrap().unwrap();
    drop(hub);
    let (_hub, _, mut win) = serving(&system, &root.path().join("h"), &here, loopback_zero());
    watch(&mut win, ViewName::Workspaces, |v| v.workspaces.as_ref().is_some_and(|w| w.machines.iter().any(|m| m.machine == machine && m.state == MachineState::Online)));
    let server = TcpListener::bind(loopback_zero()).unwrap();
    let port = server.local_addr().unwrap().port().try_into().unwrap();
    // More than the domain's sixteen slots: dropping the socket without acknowledging
    // release to the core would strand the final request.
    for n in 0..17 {
        let id = win.next_request_id();
        let command = MachineOpenPage { machine, port, path: Some(Line::cleaned("/hello")) };
        win.write_frame(&write_client(&ClientMessage::Command(Request { id, command: command.into() })));
        let call = loop {
            if let CoreMessage::Call(call) = win.read_msg() {
                break call;
            }
        };
        let CallWhat::Tab(open) = call.what else { panic!("expected a tab") };
        let Command::BrowserOpen(page) = open.command else { panic!("expected browser.open") };
        let addr: SocketAddr = page.url.as_str().strip_prefix("http://").unwrap().strip_suffix("/hello").unwrap().parse().unwrap();
        assert_eq!(addr.ip(), loopback_zero().ip());
        assert_ne!(addr.port(), port.get());
        let answer = Final::ok::<BrowserOpen>(&TabReply { tab: open.tab, session: SessionId::here(1) });
        win.write_frame(&write_client(&ClientMessage::Answer(Answer { call: call.call, answer })));
        win.answer(id);
        let mut client = TcpStream::connect(addr).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        if n == 0 {
            let request = b"GET /hello HTTP/1.0\r\n\r\n";
            let response = b"HTTP/1.0 200 OK\r\nContent-Length: 5\r\n\r\nhello";
            client.write_all(request).unwrap();
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            server.set_nonblocking(true).unwrap();
            rt.block_on(async {
                let tcp = tokio::net::TcpListener::from_std(server.try_clone().unwrap()).unwrap();
                tokio::time::timeout(Duration::from_secs(2), async {
                    let (mut socket, peer) = tcp.accept().await.unwrap();
                    assert_eq!(peer.ip(), loopback_zero().ip());
                    let mut got = vec![0; request.len()];
                    socket.read_exact(&mut got).await.unwrap();
                    assert_eq!(&got, request);
                    socket.write_all(response).await.unwrap();
                })
                .await
                .unwrap();
            });
            let mut got = vec![];
            client.read_to_end(&mut got).unwrap();
            assert_eq!(&got, response);
            client = TcpStream::connect(addr).unwrap();
            client.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        }
        win.run_ok(TabClose { tab: open.tab, comments: None, unsaved: None });
        assert_peer_closed(client.read(&mut [0]), "page closed");
        assert!(TcpStream::connect(addr).is_err(), "listener survived tab close");
    }
}

fn live_data(via: Transport) {
    use deckhand_protocol::{
        command::desk::{FolderProject, NewProject, ProjectAdd},
        text::FileArg,
        view::{MachineState, ViewName},
    };
    let root = tempfile::tempdir().unwrap();
    let system = synthetic_system(root.path(), root.path());
    let here = root.path().join("hub");
    let there = root.path().join("peer");
    let (mut hub, machine, local, mut commit) = paired(&here, &there);
    let (remote, mut local_win) = data_peer(&there, &root.path().join("r"));
    let listener = &remote.edge;
    let backend = listener.wait_listening(Duration::from_secs(1)).unwrap();
    let (tcp, quic);
    let address = match via {
        Transport::Tcp => {
            tcp = TcpOnlyProxy::start(backend);
            tcp.addr()
        }
        Transport::Quic => {
            quic = QuicOnlyProxy::start(backend);
            quic.addr()
        }
    };
    commit.responder_addresses = vec![Line::cleaned(&address.to_string())];
    hub.try_unit(|cx| records::commit_pair_local(cx, &local, commit)).unwrap().unwrap();
    drop(hub);
    let (_stop_hub, edge, mut win) = serving(&system, &root.path().join("h"), &here, loopback_zero());
    assert!(listener.wait_accepted(1, Duration::from_secs(5)), "restored initiator must dial via {via:?}");
    watch(&mut win, ViewName::Workspaces, |v| v.workspaces.as_ref().is_some_and(|w| w.machines.iter().any(|m| m.machine == machine && m.state == MachineState::Online)));
    assert!(!edge.is_listening());
    let folder = root.path().join("sent-here");
    fs::create_dir(&folder).unwrap();
    let add = ProjectAdd { what: NewProject::Folder(FolderProject { folder: FileArg::new(folder.to_str().unwrap()).unwrap(), machine: Some(machine) }) };
    use deckhand_protocol::message::{PictureFormat, TerminalAttach, TerminalDetach, TerminalTo};
    let attach = |win: &mut WindowClient, n| {
        win.write_frame(&write_client(&ClientMessage::TerminalAttach(TerminalAttach { tab: TabId::on(machine, n), attach: Count::new(n).unwrap(), formats: vec![PictureFormat::Vt], have: None })))
    };
    let id = win.next_request_id();
    win.write_frame(&write_client(&ClientMessage::Command(Request { id, command: add.into() })));
    let link = remote.blocked.recv_timeout(Duration::from_secs(1)).expect("command committed and its view stalled");
    watch(&mut local_win, ViewName::Projects, |v| v.projects.as_ref().is_some_and(|p| p.0.values().any(|row| row.name.as_str() == "sent-here")));
    // A refusal sent after the command's result must pass the blocked view. The result cannot.
    attach(&mut win, 99);
    loop {
        match win.read_msg() {
            CoreMessage::TerminalGone(gone) if gone.tab == TabId::on(machine, 99) => break,
            CoreMessage::Finished(it) if it.id == id => panic!("result overtook the view"),
            CoreMessage::Result(it) if it.id == id => assert!(matches!(it.result, Said::Pending(_))),
            _ => (),
        }
    }
    remote.send(Event::Room { link });
    win.answer(id);
    watch(&mut win, ViewName::Projects, |v| v.projects.as_ref().is_some_and(|p| p.0.values().any(|row| row.name.as_str() == "sent-here" && row.project.machine == Some(machine))));
    win.write_frame(&write_client(&ClientMessage::ViewUnsubscribe(deckhand_protocol::message::ViewUnsubscribe {})));
    let mut open = |n| {
        attach(&mut win, n);
        let channel = loop {
            match win.read_msg() {
                CoreMessage::TerminalAttached(it) => {
                    assert_eq!(it.tab, TabId::on(machine, n));
                    break it.channel;
                }
                CoreMessage::TerminalGone(it) => panic!("{:?}", it.refusal),
                _ => (),
            }
        };
        assert!(matches!(Frame::split(&win.read_frame(),FRAME_BYTES_MAX).unwrap(),Some((Frame::Snapshot{channel:c,format:deckhand_protocol::frame::SnapshotFormat::Vt,..},_)) if c==channel));
        channel
    };
    let slow = open(1);
    let echo = open(2);
    remote.print(1, 0, b"unread");
    assert!(matches!(Frame::split(&win.read_frame(),FRAME_BYTES_MAX).unwrap(),Some((Frame::Data{channel,offset:0,bytes:b"unread"},_)) if channel==slow));
    win.frame(Frame::Data { channel: echo, offset: 0, bytes: b"key" });
    assert!(matches!(Frame::split(&win.read_frame(),FRAME_BYTES_MAX).unwrap(),Some((Frame::Credit{channel,bytes:3},_)) if channel==echo));
    win.write_frame(&write_client(&ClientMessage::TerminalDetach(TerminalDetach { tab: TabId::on(machine, 2) })));

    assert_eq!(listener.accepted_count(), 1);
    // The remote closes its data streams and sends its final control reply. A local
    // disable deliberately forgets viewers; a remote FIN must preserve them.
    remote.refuse.try_send(link).unwrap();
    remote.stop.1.wake();
    watch(&mut win, ViewName::Workspaces, |v| v.workspaces.as_ref().is_some_and(|w| w.machines.iter().any(|m| m.machine == machine && m.state == MachineState::NeedsUpdate)));
    win.write_frame(&write_client(&ClientMessage::ViewUnsubscribe(deckhand_protocol::message::ViewUnsubscribe {})));
    win.run_ok(deckhand_protocol::command::desk::MachineConnect { machine });
    assert!(listener.wait_accepted(2, Duration::from_secs(5)));
    let resumed = loop {
        match win.read_msg() {
            CoreMessage::TerminalAttached(it) => {
                assert_eq!(it.tab, TabId::on(machine, 1));
                assert_eq!(it.to, TerminalTo::Channel(slow));
                assert_eq!(it.output.get(), 6, "the client has already seen these bytes");
                break it.channel;
            }
            CoreMessage::TerminalGone(it) => panic!("{:?}", it.refusal),
            _ => (),
        }
    };
    assert_ne!(resumed, slow);
    // Fill the entire new window, leaving seven bytes queued. Ordered typing receipts
    // on this pipe prove stale credit releases none, and six new credits release only six.
    let limit = records::TERMINAL_CREDIT_MAX as usize;
    remote.print(1, 6, &vec![0; limit + 7]);
    let mut count = 0;
    while count < limit {
        let wire = win.read_frame();
        let Some((Frame::Data { channel, offset, bytes }, _)) = Frame::split(&wire, FRAME_BYTES_MAX).unwrap() else { panic!("missing data") };
        assert_eq!((channel, offset), (resumed, 6 + count as u64));
        count += bytes.len();
    }
    assert_eq!(count, limit);
    win.frame(Frame::Credit { channel: slow, bytes: 6 });
    win.frame(Frame::Data { channel: resumed, offset: 0, bytes: b"x" });
    assert!(matches!(Frame::split(&win.read_frame(), FRAME_BYTES_MAX).unwrap(), Some((Frame::Credit { channel, bytes: 1 }, _)) if channel == resumed));
    win.frame(Frame::Credit { channel: resumed, bytes: 6 });
    win.frame(Frame::Data { channel: resumed, offset: 1, bytes: b"y" });
    assert!(matches!(Frame::split(&win.read_frame(), FRAME_BYTES_MAX).unwrap(), Some((Frame::Data { channel, offset, bytes: [0,0,0,0,0,0] }, _)) if channel == resumed && offset == 6 + limit as u64));
    assert!(matches!(Frame::split(&win.read_frame(), FRAME_BYTES_MAX).unwrap(), Some((Frame::Credit { channel, bytes: 1 }, _)) if channel == resumed));
    win.frame(Frame::Credit { channel: resumed, bytes: 1 });
    assert!(matches!(Frame::split(&win.read_frame(), FRAME_BYTES_MAX).unwrap(), Some((Frame::Data { channel, offset, bytes: [0] }, _)) if channel == resumed && offset == 12 + limit as u64));
    win.run_ok(MachineSetEnabled { on: false });
    assert!(edge.wait_stopped(Duration::from_secs(1)), "idle runtime stayed up");
    win.run_ok(MachineSetEnabled { on: true });
    assert!(listener.wait_accepted(3, Duration::from_secs(5)));
    watch(&mut win, ViewName::Workspaces, |v| v.workspaces.as_ref().is_some_and(|w| w.machines.iter().any(|m| m.machine == machine && m.state == MachineState::Online)));
    assert!(!edge.is_listening());
}

#[test]
fn production_serve_loop_syncs_edge_on_startup_and_live_commands() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let data = tmp.path().join("data");
    let run = tmp.path().join("run");
    for dir in [&home, &data, &run] {
        fs::create_dir_all(dir).unwrap();
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let system = synthetic_system(tmp.path(), &home);

    // Reserve a fixture-injected loopback listen address (never 0.0.0.0:7434 in tests).
    let listen = SocketAddr::from(([127, 0, 0, 1], TcpListener::bind(loopback_zero()).unwrap().local_addr().unwrap().port()));
    let peer_home = tempfile::tempdir().unwrap();
    let peer_a = QuicIdentity::load_or_create(peer_home.path()).unwrap();
    let probe = MachineEdge::open(peer_home.path(), loopback_zero(), false).unwrap();
    let peer_c = quic_id();
    let id_a = MachineId([31; 8]);

    // Pre-seed committed Peer A (reachable=false) into Store on disk.
    let own_pub = {
        let mut setup_core = make_core(&data);
        let edge = MachineEdge::open(&places::data_v2(&data), listen, false).unwrap();
        let own_key = PublicKey(edge.public());
        setup_core
            .try_unit(|cx| {
                records::set_local_public_key(cx, own_key);
                Ok(())
            })
            .unwrap()
            .unwrap();
        commit_remote_peer(&mut setup_core, own_key, id_a, PublicKey(peer_a.public()), "peer-a", 1);
        own_key
    };

    // Part A: Real `link::serve` + `live()` loop with production `Service` + `MachineEdge` + `Runner`.
    let (mut stop, edge, mut win) = serving(&system, &run, &data, listen);
    assert!(places::run_v2(&run).join("pair.sock").exists(), "Service::prepare must open pair.sock");
    assert!(!edge.is_listening() && TcpStream::connect(listen).is_err(), "listener must stay closed while reachable=false");

    // 1. Toggle reachable=true via live Window command -> `live()` loop syncs Around::edge -> binds loopback!
    win.run_ok(MachineSetReachable { on: true });
    assert_eq!(edge.wait_listening(Duration::from_secs(2)), Some(listen));
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let (old, mut first, remote) = rt.block_on(async {
        let dial = Dialer::new(loopback_zero(), &peer_a, own_pub.0, listen, listen).unwrap();
        let mut link = connect_admitted(&edge, &dial, Transport::Quic).await;
        let mut control = link.take_control().unwrap();
        let CoreMessage::Welcome(welcome) = exchange(&mut control, &machine_hello(id_a)).await else { panic!("QUIC hello refused") };
        assert_eq!(welcome.caller, Caller::UserElsewhere { machine: id_a });
        (link, control, welcome.core.machine)
    });
    assert!(probe.direct(Identity { machine: remote, key: own_pub }, &[listen], Instant::now() + Duration::from_secs(2), &|| false));
    let (live_a, mut control_a) = rt.block_on(async {
        let dial = Dialer::new(loopback_zero(), &peer_a, own_pub.0, listen, listen).unwrap();
        let mut slow = connect_admitted(&edge, &dial, Transport::Tcp).await;
        let mut late = slow.take_control().unwrap();
        for via in [Transport::Tcp, Transport::Quic] {
            let mut bad = connect_admitted(&edge, &dial, via).await;
            let mut refused = bad.take_control().unwrap();
            assert!(matches!(exchange(&mut refused, &machine_hello(remote)).await, CoreMessage::Refused(_)));
            assert_link_closed(&mut refused, "the complete refusal must be followed promptly by EOF").await;
        }
        let ping = write_client(&ClientMessage::Ping(Ping { n: Count::default() }));
        assert!(matches!(exchange(&mut first, &ping).await, CoreMessage::Pong(_)), "probe, silent link and refused hello left QUIC live");
        let mut t = connect_admitted(&edge, &dial, Transport::Tcp).await;
        let mut control = t.take_control().unwrap();
        let CoreMessage::Welcome(welcome) = exchange(&mut control, &machine_hello(id_a)).await else { panic!("TCP hello refused") };
        assert_eq!(welcome.caller, Caller::UserElsewhere { machine: id_a });
        assert_link_closed(&mut first, "admitted TCP replaces QUIC").await;
        assert_link_closed(&mut late, "an older provisional connection cannot take over later").await;
        drop((old, slow));
        assert!(matches!(exchange(&mut control, &ping).await, CoreMessage::Pong(_)), "old close cannot end the new link");
        let dial_c = Dialer::new(loopback_zero(), &peer_c, own_pub.0, listen, listen).unwrap();
        assert!(dial_c.connect(Transport::Tcp).await.is_err(), "unknown peer must be refused");
        (t, control)
    });

    // 2. Toggle machines_on=false via live Window command -> `live()` loop syncs -> closes link & port!
    win.run_ok(MachineSetEnabled { on: false });
    rt.block_on(async {
        assert_link_closed(&mut control_a, "live() loop must close active link on MachineSetEnabled(false)").await;
    });
    drop((control_a, live_a));
    assert!(edge.wait_stopped(Duration::from_secs(2)));
    assert!(TcpStream::connect(listen).is_err());

    // 3. Re-enable machines_on=true -> `live()` loop re-binds port & Peer A reconnects!
    win.run_ok(MachineSetEnabled { on: true });
    let reconnect = || {
        assert_eq!(edge.wait_listening(Duration::from_secs(2)), Some(listen));
        rt.block_on(async {
            let dial = Dialer::new(loopback_zero(), &peer_a, own_pub.0, listen, listen).unwrap();
            let mut link = connect_admitted(&edge, &dial, Transport::Tcp).await;
            let mut control = link.take_control().unwrap();
            assert!(matches!(exchange(&mut control, &machine_hello(id_a)).await, CoreMessage::Welcome(_)));
            (link, control)
        })
    };
    let (live_a, mut control_a) = reconnect();

    // 4. Rapid disable -> enable through real live() loop still fences Peer A's active link!
    win.run_ok(MachineSetEnabled { on: false });
    win.run_ok(MachineSetEnabled { on: true });
    rt.block_on(async {
        assert_link_closed(&mut control_a, "live() loop rapid disable/enable must close old active link").await;
    });
    drop((control_a, live_a));
    let (_live, mut control) = reconnect();

    // 5. Quit with an admitted link and a persistent peer.
    win.run_ok(Quit { stop_sessions: None, unsaved: None });
    drop(win);
    assert_eq!(stop.2.take().unwrap().join().unwrap().unwrap(), End::Over);
    rt.block_on(assert_link_closed(&mut control, "Quit must reap an admitted transport"));
    assert!(!edge.is_listening() && !edge.has_worker());
    assert!(TcpStream::connect(listen).is_err());

    // Part B: Prove startup `edge.sync` before `ours.publish` runs BEFORE `live()`'s loop sync.
    // `is_told_to_end` is polled at the top of `live()` BEFORE `live()` calls `edge.sync`: if startup
    // sync before `ours.publish` is deleted, `edge.wait_listening` fails here!
    let (sys2, run2, data2) = (system.clone(), run.clone(), data.clone());
    let startup_observed = Arc::new(AtomicBool::new(false));
    let observed = startup_observed.clone();
    let end = thread::spawn(move || {
        let lock = the_lock(&data2, Duration::from_secs(1)).unwrap().unwrap();
        let edge = MachineEdge::open_with_lock(&places::data_v2(&data2), &lock, listen, false).unwrap();
        let edge_check = edge.clone();
        link_serve(&run2, lock, |links| {
            let runner = Runner::new(edge.clone());
            runner.set_waker(links.waker());
            let service = Service::new(sys2.clone(), &data2, &run2, links.waker(), Some(edge.clone()));
            let workers = Workers::new(Places { data: data2.clone(), run: Some(run2.clone()), ..Places::default() }, Trash::Folder(data2.join("Trash")), links.waker());
            let eyes = Eyes::new(links.waker(), |_| {});
            let world = World { store: Store::of(&data2), found: None, workers: workers.clone(), logs: Logs::new(&data2, &run2), eyes: eyes.clone(), bus: links.clone(), holder: NoHolder };
            let (ends, closes) = (workers.clone(), eyes.clone());
            let ended = move || workers.take().or_else(|| eyes.take());
            let (d_setup, r_setup) = (data2.clone(), run2.clone());
            Ok(Parts {
                io: Box::new(world),
                setup: Box::new(move |window| make_setup(&d_setup, &r_setup, window)),
                around: Around {
                    now: || Moment(machine::awake()),
                    ended: Box::new(ended),
                    is_told_to_end: Box::new(move || {
                        assert_eq!(edge_check.wait_listening(Duration::from_secs(2)), Some(listen), "startup edge.sync before ours.publish must bind before live() loop sync");
                        observed.store(true, Ordering::Release);
                        true
                    }),
                    gives_way: None,
                    holder: None,
                    machines: Some(service),
                    edge: Some(runner),
                },
                last: Box::new(move |within| {
                    let (until, ok) = (Instant::now() + within, ends.end(within));
                    closes.end(until.saturating_duration_since(Instant::now())) && ok
                }),
            })
        })
    })
    .join()
    .unwrap()
    .unwrap();
    assert_eq!(end, End::Over);
    assert!(startup_observed.load(Ordering::Acquire));
    assert!(TcpStream::connect(listen).is_err());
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
fn two_core_r7_pairing_succeeds_over_forced_quic_and_forced_tcp() {
    struct RecvGuard {
        done_tx: Option<mpsc::SyncSender<bool>>,
        handle: Option<thread::JoinHandle<()>>,
    }
    impl RecvGuard {
        fn finish(mut self) {
            if let Some(tx) = self.done_tx.take() {
                let _ = tx.send(true);
            }
            if let Some(handle) = self.handle.take() {
                handle.join().unwrap();
            }
        }
    }
    impl Drop for RecvGuard {
        fn drop(&mut self) {
            // Unblock and reap the receiver thread even if the hub panics or fails early.
            drop(self.done_tx.take());
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    for via in [Transport::Quic, Transport::Tcp] {
        let hub_tmp = tempfile::tempdir().unwrap();
        let recv_tmp = tempfile::tempdir().unwrap();
        let mut hub_core = make_core(hub_tmp.path());

        let probe_port = TcpListener::bind(loopback_zero()).unwrap().local_addr().unwrap().port();
        let recv_listen = SocketAddr::from(([127, 0, 0, 1], probe_port));
        let (quic_proxy, tcp_proxy, advertised_addr) = match via {
            Transport::Quic => {
                let proxy = QuicOnlyProxy::start(recv_listen);
                let addr = proxy.addr();
                (Some(proxy), None, addr)
            }
            Transport::Tcp => {
                let proxy = TcpOnlyProxy::start(recv_listen);
                let addr = proxy.addr();
                (None, Some(proxy), addr)
            }
        };

        let hub_edge = MachineEdge::open(&places::data_v2(hub_tmp.path()), loopback_zero(), false).unwrap();
        let hub_id = Identity { machine: hub_core.model().engine.machine(), key: PublicKey(hub_edge.public()) };
        hub_core
            .try_unit(|cx| {
                records::set_local_public_key(cx, hub_id.key);
                Ok(())
            })
            .unwrap()
            .unwrap();

        let ssh_bridge = TcpListener::bind(loopback_zero()).unwrap();
        let bridge_addr = ssh_bridge.local_addr().unwrap();
        let recv_path = recv_tmp.path().to_path_buf();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let (hub_done_tx, hub_done_rx) = mpsc::sync_channel::<bool>(1);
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
            let mut recv_runner = Runner::new(recv_edge.clone());
            recv_runner.sync(recv_core.model());
            assert!(!recv_edge.is_listening());
            ready_tx.send((recv_id, recv_edge.clone())).unwrap();

            let (mut stream, _) = ssh_bridge.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            writeln!(stream, "{}", serde_json::to_string(&recv_id).unwrap()).unwrap();
            stream.flush().unwrap();
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let WireOffer { peer, protocol, offer, repair } = serde_json::from_str(&line).unwrap();
            assert_eq!(peer, recv_id);
            assert!(PROTOCOL.agree(protocol).is_ok() && !repair);
            assert!(!recv_edge.is_listening(), "listener must not bind before Confirm commits");
            let addrs = vec![Line::cleaned(&advertised_addr.to_string())];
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
            recv_runner.sync(recv_core.model());
            assert!(recv_edge.wait_listening(Duration::from_secs(1)).is_some());
            writeln!(stream, "true").unwrap();
            stream.flush().unwrap();

            // Wait for explicit hub completion barrier BEFORE dropping recv_runner so receiver shutdown
            // can never race the hub's control-stream confirmation; if hub aborts/panics, hub_done_rx closes immediately.
            if matches!(hub_done_rx.recv(), Ok(true)) {
                assert!(recv_edge.wait_accepted(1, Duration::from_secs(5)), "receiver must observe hub's pinned selection ({via:?})");
            }
            drop(recv_runner);
        });
        let recv_guard = RecvGuard { done_tx: Some(hub_done_tx), handle: Some(recv_thread) };
        let (recv_id, recv_edge) = ready_rx.recv().unwrap();

        let helper = hub_tmp.path().join("fake-ssh");
        let script = format!(
            r#"#!/bin/sh
set -eu
echo 'deckhand Linux x86_64'
echo '{}'
echo installed
read -r launch
python3 -c '
import socket, sys
s = socket.create_connection(("127.0.0.1", {}))
sf = s.makefile("rwb", buffering=0)
for i in range(3):
    line = sf.readline()
    if not line: break
    sys.stdout.buffer.write(line); sys.stdout.buffer.flush()
    if i == 2: break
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
        assert_eq!(outcome, Ok(()), "pairing with production MachineEdge must complete ({via:?})");
        let rev = hub_bridge.committed.unwrap();
        let handle = hub_bridge.handle;
        hub_core.try_unit(|cx| records::ssh_finished(cx, &handle, rev, None)).unwrap().unwrap();
        assert!(records::record_of(hub_core.model(), recv_id.machine).is_some());
        recv_guard.finish();
        drop((quic_proxy, tcp_proxy));
        assert!(!recv_edge.is_listening() && !recv_edge.has_worker());
    }
}
