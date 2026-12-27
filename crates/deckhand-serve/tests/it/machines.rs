//! Two cores over QUIC and TCP: keys, resuming, forwarded ports, archives.

use deckhand_serve::edge::quic::{Dialer, Identity, Incoming, Link, Server, Stream, Transport};
use std::{io, net::SocketAddr, num::NonZeroU32, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UdpSocket,
    sync::watch,
    time::{Instant, timeout},
};

fn local() -> SocketAddr {
    ([127, 0, 0, 1], 0).into()
}

fn identity() -> Identity {
    Identity::load_or_create(tempfile::tempdir().unwrap().path()).unwrap()
}

async fn incoming(server: &Server) -> io::Result<Link> {
    let Incoming::Machine(link) = server.accept().await?.finish().await? else { panic!("not the live ALPN") };
    Ok(link)
}

#[derive(Clone, Copy)]
enum Mode {
    Pass,
    Move,
    Loss,
    Block,
}

// Keep the downstream address constant. Only the upstream socket changes, like a hub behind a NAT.
async fn relay(front: UdpSocket, server: SocketAddr, mut change: watch::Receiver<Mode>) -> io::Result<()> {
    let mut back = UdpSocket::bind(local()).await?;
    let mut client = None;
    let mut packets = 0;
    let (mut up, mut down) = ([0; 2048], [0; 2048]);
    loop {
        let (socket, data, to) = tokio::select! {
            biased;
            r = change.changed() => {
                if r.is_err() { return Ok(()) }
                if matches!(*change.borrow_and_update(), Mode::Move) { back = UdpSocket::bind(local()).await?; }
                continue;
            }
            got = front.recv_from(&mut up) => {
                let (len, addr) = got?; client = Some(addr);
                (&back, &up[..len], server)
            }
            got = back.recv_from(&mut down) => {
                let (len, addr) = got?;
                if addr != server { continue }
                (&front, &down[..len], client.unwrap())
            }
        };
        match *change.borrow() {
            Mode::Block => continue,
            Mode::Loss => {
                packets += 1;
                if packets % 20 == 0 {
                    continue;
                }
            }
            _ => (),
        }
        socket.send_to(data, to).await?;
    }
}

#[tokio::test]
async fn quic_migrates_and_recovers_under_five_percent_loss() {
    timeout(Duration::from_secs(3), async {
        let (hub, remote) = (identity(), identity());
        let server = Server::bind(local(), &remote, &[hub.public()]).await.unwrap();
        let front = UdpSocket::bind(local()).await.unwrap();
        let dial = Dialer::new(local(), &hub, remote.public(), front.local_addr().unwrap(), server.addr()).unwrap();
        let (tx, rx) = watch::channel(Mode::Pass);
        let task = tokio::spawn(relay(front, server.addr(), rx));
        let (a, b) = tokio::try_join!(dial.connect(Transport::Quic), incoming(&server)).unwrap();
        let old = b.address();
        tx.send(Mode::Move).unwrap();
        let kind = Stream::Terminal(NonZeroU32::MIN);
        let (mut out, (got, mut input)) = tokio::try_join!(a.open(kind), b.accept_stream()).unwrap();
        assert_eq!(got, kind);
        assert_ne!(b.address(), old);
        tx.send(Mode::Loss).unwrap();
        let bytes = vec![42; 192 * 1024];
        let mut read = vec![0; bytes.len()];
        let start = Instant::now();
        tokio::try_join!(out.write_all(&bytes), input.read_exact(&mut read)).unwrap();
        assert_eq!(read, bytes);
        eprintln!("192 KiB after migration with 5% loss: {:?}", start.elapsed());
        drop(tx);
        task.await.unwrap().unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn tcp_fallback_shuts_out_the_old_generation() {
    timeout(Duration::from_secs(3), async {
        let (hub, remote) = (identity(), identity());
        let server = Server::bind(local(), &remote, &[hub.public()]).await.unwrap();
        let front = UdpSocket::bind(local()).await.unwrap();
        let dial = Dialer::new(local(), &hub, remote.public(), front.local_addr().unwrap(), server.addr()).unwrap();
        let (tx, rx) = watch::channel(Mode::Pass);
        let task = tokio::spawn(relay(front, server.addr(), rx));
        let (mut live, first) = tokio::try_join!(dial.connect(Transport::Quic), incoming(&server)).unwrap();
        let (mut stale, (_, mut terminal)) = tokio::try_join!(live.open(Stream::Terminal(NonZeroU32::MIN)), first.accept_stream()).unwrap();
        terminal.write_all(b"old").await.unwrap();
        tx.send(Mode::Block).unwrap();
        let (tcp, mut second) = tokio::try_join!(dial.race(), incoming(&server)).unwrap();
        assert_eq!(tcp.transport(), Transport::Tcp);
        let old = live.generation();
        live.replace(old, tcp).unwrap();
        assert_ne!(live.generation(), old);
        assert!(stale.read_u8().await.is_err());
        assert!(stale.write_all(b"late credit").await.is_err());
        let mut output = second.take_control().unwrap();
        output.write_all(b"ok").await.unwrap();
        let mut got = [0; 2];
        live.take_control().unwrap().read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"ok");
        tx.send(Mode::Pass).unwrap();
        let (quic, _) = tokio::try_join!(dial.connect(Transport::Quic), incoming(&server)).unwrap();
        assert!(live.replace(old, quic).is_err());
        assert_eq!(live.transport(), Transport::Tcp);
        drop(tx);
        task.await.unwrap().unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "the same for long: 60 seconds of blackholed UDP and the next real QUIC retry"]
async fn quic_blackout_for_one_minute() {
    use deckhand_serve::edge::quic::Health;
    timeout(Duration::from_secs(90), async {
        let (hub, remote) = (identity(), identity());
        let server = Server::bind(local(), &remote, &[hub.public()]).await.unwrap();
        let front = UdpSocket::bind(local()).await.unwrap();
        let dial = Dialer::new(local(), &hub, remote.public(), front.local_addr().unwrap(), server.addr()).unwrap();
        let (tx, rx) = watch::channel(Mode::Pass);
        let task = tokio::spawn(relay(front, server.addr(), rx));
        let (mut link, old) = tokio::try_join!(dial.connect(Transport::Quic), incoming(&server)).unwrap();
        tx.send(Mode::Block).unwrap();
        let start = Instant::now();
        let mut monitor = link.monitor();
        tokio::time::sleep(Duration::from_millis(3200)).await;
        assert_eq!(monitor.health(), Health::Stale);
        let (tcp, mut other) = tokio::try_join!(monitor.replacement(&dial), incoming(&server)).unwrap();
        assert_eq!(tcp.transport(), Transport::Tcp);
        eprintln!("TCP fallback at {:?}", start.elapsed());
        link.replace(monitor.generation(), tcp).unwrap();
        drop(old);
        let mut monitor = link.monitor();
        let replace = async { tokio::try_join!(monitor.replacement(&dial), incoming(&server)).unwrap() };
        // Keep TCP alive until the periodic probe wins. Closing it here would force a redial instead.
        let mut input = link.take_control().unwrap();
        let mut output = other.take_control().unwrap();
        let restore = async {
            tokio::time::sleep_until(start + Duration::from_secs(60)).await;
            output.write_u8(9).await.unwrap();
            assert_eq!(input.read_u8().await.unwrap(), 9);
            tx.send(Mode::Pass).unwrap();
        };
        let ((quic, mut remote), ()) = tokio::join!(replace, restore);
        link.replace(monitor.generation(), quic).unwrap();
        assert_eq!(link.transport(), Transport::Quic);
        let mut output = remote.take_control().unwrap();
        output.write_u8(10).await.unwrap();
        assert_eq!(link.take_control().unwrap().read_u8().await.unwrap(), 10);
        eprintln!("QUIC recovered at {:?}", start.elapsed());
        drop(tx);
        task.await.unwrap().unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn update_door_both_transports_reject_downgrades_and_unmanaged_installs() {
    use deckhand_release::{Offer, Target, core_name};
    use deckhand_serve::edge::quic::update::{Info, Reason, Receipt, Reply};
    let (hub, remote) = (identity(), identity());
    let server = Server::bind(local(), &remote, &[hub.public()]).await.unwrap();
    let dial = Dialer::new(local(), &hub, remote.public(), server.addr(), server.addr()).unwrap();
    let version = "2.1.0".parse().unwrap();
    let local = Info { key: hub.public(), version: Some(version), target: Target::MacosArm64, managed: true };
    for via in [Transport::Tcp, Transport::Quic] {
        let exchange = async |there| {
            let client = async { dial.update(via).await?.hello(local).await };
            let receiver = async {
                let Incoming::Update(door) = server.accept().await?.finish().await? else { panic!() };
                door.hello(there).await
            };
            let (send, take) = tokio::try_join!(client, receiver).unwrap();
            assert_eq!(send.remote, there);
            assert_eq!(take.remote, local);
            (send, take)
        };
        let there = Info { key: remote.public(), target: Target::LinuxX86_64, ..local };
        let (client, receiver) = exchange(there).await;
        let mut bytes = Vec::new();
        let ((), receipt) = tokio::try_join!(client.inspect(), receiver.receive(&mut bytes)).unwrap();
        assert!(matches!(receipt, Receipt::Inspected));
        assert!(bytes.is_empty());
        for (managed, release, reject) in [(true, "2.2.0", None), (true, "2.1.0", Some(Reason::NotNewer)), (true, "1.12.3", Some(Reason::NotNewer)), (false, "2.2.0", Some(Reason::Unmanaged))] {
            let (client, receiver) = exchange(Info { managed, ..there }).await;
            let name = core_name(release.parse().unwrap(), there.target);
            let offer = Offer { name: &name, sig: "test", bytes: b"unverified archive" };
            let take = async {
                let mut bytes = Vec::new();
                match receiver.receive(&mut bytes).await? {
                    Receipt::Archive(got) => {
                        assert_eq!(reject, None);
                        assert_eq!(got.header.name, name);
                        assert_eq!(bytes, offer.bytes);
                        got.answer(Reply::Refused { reason: Reason::BadOffer }).await?;
                    }
                    Receipt::Refused(reason) => {
                        assert_eq!(Some(reason), reject);
                        assert!(bytes.is_empty());
                    }
                    _ => panic!(),
                }
                Ok::<_, io::Error>(())
            };
            let (reply, ()) = tokio::try_join!(client.offer(offer), take).unwrap();
            assert_eq!(reply, Reply::Refused { reason: reject.unwrap_or(Reason::BadOffer) });
        }
    }
}

#[tokio::test]
async fn quic_and_tcp_real_hello_then_stalled_views_and_broken_data_leave_control_live() {
    use deckhand_protocol::{
        frame::Frame,
        hello::{Client, FirstMessage, Hello, MachineHello, read_hello, write_hello},
        id::MachineId,
        limits::HELLO_BYTES_MAX,
        text::Line,
        version::PROTOCOL,
    };
    let (a, b) = (identity(), identity());
    let server = Server::bind(local(), &b, &[a.public()]).await.unwrap();
    let dial = Dialer::new(local(), &a, b.public(), server.addr(), server.addr()).unwrap();
    for via in [Transport::Quic, Transport::Tcp] {
        let (mut hub, mut peer) = tokio::try_join!(dial.connect(via), incoming(&server)).unwrap();
        assert_eq!(peer.peer(), a.public());
        assert_eq!(hub.peer(), b.public());
        let hello = Hello { protocol: PROTOCOL, client: Client::Machine(MachineHello { machine: MachineId([5; 8]), name: Line::new("peer").unwrap() }), run: None, version: None };
        let mut bytes = vec![];
        Frame::Message(&write_hello(&hello)).write(&mut bytes);
        let mut send = hub.take_control().unwrap();
        let mut receive = peer.take_control().unwrap();
        send.write_all(&bytes).await.unwrap();
        let mut got = vec![0; bytes.len()];
        receive.read_exact(&mut got).await.unwrap();
        let Some((Frame::Message(msg), _)) = Frame::split(&got, HELLO_BYTES_MAX).unwrap() else { panic!() };
        assert!(matches!(read_hello(msg), FirstMessage::Hello{hello:h,..} if *h==hello));
        let (mut flood, (_, stalled)) = tokio::try_join!(hub.open(Stream::Views), peer.accept_stream()).unwrap();
        let (mut out, (_, mut input)) = tokio::try_join!(hub.open(Stream::Copy), peer.accept_stream()).unwrap();
        let (_, (_, broken)) = tokio::try_join!(hub.open(Stream::Forward(80.try_into().unwrap())), peer.accept_stream()).unwrap();
        drop(broken);
        let flood = tokio::spawn(async move { flood.write_all(&vec![0; 2 << 20]).await });
        out.write_u8(9).await.unwrap();
        assert_eq!(input.read_u8().await.unwrap(), 9);
        send.write_u8(7).await.unwrap();
        assert_eq!(receive.read_u8().await.unwrap(), 7);
        assert!(!flood.is_finished());
        drop(stalled);
        flood.abort();
        let _ = flood.await;
    }
}
