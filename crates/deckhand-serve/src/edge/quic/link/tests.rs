//! Admission and stream invariants, including hostile inputs before there is any application link.
use super::super::*;
use std::os::unix::fs::PermissionsExt;

fn local() -> SocketAddr {
    ([127, 0, 0, 1], 0).into()
}
fn identity() -> Identity {
    Identity::load_or_create(tempfile::tempdir().unwrap().path()).unwrap()
}

#[test]
fn private_identity_is_stable_owner_only_and_never_formatted() {
    let data = tempfile::tempdir().unwrap();
    let path = data.path().join("machine.pk8");
    let key = Identity::load_or_create(data.path()).unwrap();
    let mode = path.metadata().unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    assert_eq!(Identity::load_or_create(data.path()).unwrap().public(), key.public());
    assert_eq!(format!("{key:?}"), "machine identity (private)");
    assert_eq!(format!("{key}"), format!("{}", identity()));
    assert_eq!(format!("{key:#?}"), format!("{:?}", identity()));
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(Identity::load_or_create(data.path()).is_err());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(&path, [0; 129]).unwrap();
    assert_eq!(Identity::load_or_create(data.path()).unwrap_err().to_string(), bad().to_string());
    assert_eq!(path.metadata().unwrap().len(), 129);
}

#[test]
fn concurrent_first_loads_share_one_identity() {
    let data = tempfile::tempdir().unwrap();
    let start = std::sync::Barrier::new(2);
    let load = || {
        start.wait();
        Identity::load_or_create(data.path()).unwrap().public()
    };
    std::thread::scope(|scope| {
        let other = scope.spawn(load);
        assert_eq!(load(), other.join().unwrap());
    });
}

#[test]
fn limits_charge_before_tls_even_when_keys_are_rejected() {
    let limits = Arc::default();
    let start = Instant::now();
    let ip = |i| IpAddr::from([127, 0, 0, i]);
    let mut active = vec![];
    for i in 1..=8 {
        for _ in 0..8 {
            active.push(Permit::take(&limits, ip(i), start).unwrap());
        }
        assert!(Permit::take(&limits, ip(i), start).is_err());
    }
    assert!(Permit::take(&limits, ip(9), start).is_err());
    drop(active);
    for i in 1..=8 {
        for _ in 0..8 {
            drop(Permit::take(&limits, ip(i), start).unwrap());
        }
        assert!(Permit::take(&limits, ip(i), start).is_err());
    }
    assert!(Permit::take(&limits, ip(9), start).is_err());
    assert!(Permit::take(&limits, ip(1), start + Duration::from_secs(1)).is_ok());
}

#[tokio::test]
async fn neither_side_can_substitute_a_key_or_an_unknown_alpn() {
    let (a, b, c) = (identity(), identity(), identity());
    assert!(a.client(a.public(), LIVE).is_err());
    assert_eq!(a.server(&[b.public()]).unwrap().max_early_data_size, 0);
    assert!(!a.client(b.public(), LIVE).unwrap().enable_early_data);
    let server = Server::bind(local(), &b, &[a.public()]).await.unwrap();
    for via in [Transport::Quic, Transport::Tcp] {
        for (who, peer) in [(&c, b.public()), (&a, c.public())] {
            let dial = Dialer::new(local(), who, peer, server.addr(), server.addr()).unwrap();
            let (offer, accepted) = tokio::join!(dial.connect(via), async { server.accept().await.unwrap().finish().await });
            assert!(offer.is_err() && accepted.is_err());
        }
        let dial = Dialer::new(local(), &a, b.public(), server.addr(), server.addr()).unwrap();
        let rogue = async {
            match via {
                Transport::Quic => dial.quic(b"other").await.is_err(),
                Transport::Tcp => dial.tcp(b"other").await.is_err(),
            }
        };
        let (rejected, accepted) = tokio::join!(rogue, async { server.accept().await.unwrap().finish().await });
        assert!(rejected && accepted.is_err());
    }
}

#[tokio::test]
async fn key_alpn_and_stream_header_corpus_is_closed_and_bounded() {
    let mut der = b"\x30\x2a\x30\x05\x06\x03\x2b\x65\x70\x03\x21\x00".to_vec();
    let public = identity().public();
    der.extend(public);
    let parse = |b: &[u8]| tls::peer(&[CertificateDer::from(b)]);
    assert_eq!(parse(&der).unwrap(), public);
    for n in 0..der.len() {
        assert!(parse(&der[..n]).is_err());
    }
    for i in 0..12 {
        der[i] ^= 1;
        assert!(parse(&der).is_err());
        der[i] ^= 1;
    }
    der.push(0);
    assert!(parse(&der).is_err());
    assert!(is_update(None).is_err());
    for byte in 0..=u8::MAX {
        let bytes = [byte; 255];
        assert!(is_update(Some(&bytes)).is_err());
        let mut raw: Raw = Box::new(io::Cursor::new(bytes.to_vec()));
        let result = Stream::read(&mut raw).await;
        assert_eq!(result.is_ok(), (1..=4).contains(&byte));
    }
    for bytes in [vec![], vec![2], vec![2, 1, 1, 1], vec![2, 0, 0, 0, 0], vec![3, 1], vec![3, 0, 0]] {
        let mut raw: Raw = Box::new(io::Cursor::new(bytes));
        assert!(Stream::read(&mut raw).await.is_err());
    }
}

#[tokio::test]
async fn pipelined_input_cannot_cancel_the_final_control_slice() {
    // Leave a peer slice ready while the last reply cannot fit on the wire. The
    // local consumer has finished: nobody is allowed to handle that input now.
    let (mut peer, raw) = tokio::io::duplex(8);
    peer.write_all(&[0, 1, 7]).await.unwrap();
    let (mut control, pump) = tokio::io::duplex(32);
    let reply = b"final control reply";
    control.write_all(reply).await.unwrap();
    control.shutdown().await.unwrap();
    drop(control);
    let (last, _) = tokio::sync::watch::channel((Instant::now(), true));
    let (_viewer, changes) = tokio::sync::watch::channel(true);
    let receive = async move {
        let mut bytes = vec![];
        peer.read_to_end(&mut bytes).await.unwrap();
        bytes
    };
    let (_, bytes) = timeout(Duration::from_secs(1), async { tokio::join!(biased; super::heartbeat(Box::new(raw), pump, last, changes), receive) }).await.unwrap();
    assert_eq!(bytes, [&(reply.len() as u16).to_be_bytes()[..], reply].concat());
}

#[tokio::test]
async fn late_heartbeat_cannot_cancel_a_committed_replacement() {
    let (a, b) = (identity(), identity());
    let server = Server::bind(local(), &b, &[a.public()]).await.unwrap();
    let mut dial = Dialer::new(local(), &a, b.public(), server.addr(), server.addr()).unwrap();
    let accept = || async {
        let Incoming::Machine(link) = server.accept().await?.finish().await? else { panic!() };
        Ok::<_, io::Error>(link)
    };
    let (mut live, mut remote) = tokio::try_join!(dial.connect(Transport::Quic), accept()).unwrap();
    let mut monitor = live.monitor();
    let (heartbeat, last) = tokio::sync::watch::channel((Instant::now() - Duration::from_secs(5), true));
    monitor.last = last;
    let blocked = tokio::net::UdpSocket::bind(local()).await.unwrap();
    dial.quic = blocked.local_addr().unwrap();
    dial.resume_commit = Some(tokio::sync::Notify::new());
    timeout(Duration::from_secs(1), async {
        let promote = async {
            let next = accept().await?;
            assert_eq!(next.transport(), Transport::Tcp);
            remote.replace(remote.generation(), next)?;
            // The old generation's last beat arrives after the peer has seen the commit.
            heartbeat.send_replace((Instant::now(), true));
            dial.resume_commit.as_ref().unwrap().notify_one();
            Ok::<_, io::Error>(())
        };
        let (next, ()) = tokio::try_join!(monitor.replacement(&dial), promote).unwrap();
        live.replace(monitor.generation(), next).unwrap();
        let mut output = live.take_control().unwrap();
        output.write_u8(42).await.unwrap();
        assert_eq!(remote.take_control().unwrap().read_u8().await.unwrap(), 42);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn only_one_authenticated_candidate_can_commit_and_bad_streams_end_alone() {
    let (a, b) = (identity(), identity());
    let server = Server::bind(local(), &b, &[a.public()]).await.unwrap();
    let dial = Dialer::new(local(), &a, b.public(), server.addr(), server.addr()).unwrap();
    let accept = async { server.accept().await.unwrap().finish().await };
    let second = async { server.accept().await.unwrap().finish().await };
    let (link, first, other) = tokio::join!(dial.race(), accept, second);
    let mut link = link.unwrap();
    assert_ne!(first.is_ok(), other.is_ok());
    let Incoming::Machine(mut remote) = first.or(other).unwrap() else { panic!() };
    assert_eq!(link.transport(), remote.transport());
    let mut malformed = link.path.stream(true, false).await.unwrap();
    malformed.write_all(&[3, 0, 0]).await.unwrap();
    malformed.flush().await.unwrap();
    assert!(remote.accept_stream().await.is_err());
    let mut output = link.take_control().unwrap();
    output.write_u8(42).await.unwrap();
    assert_eq!(remote.take_control().unwrap().read_u8().await.unwrap(), 42);
}
