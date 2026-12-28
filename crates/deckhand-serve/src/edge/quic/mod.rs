//! Paired-machine listeners and dials. Only the selected, mutually authenticated connection can become a link.
mod link;
mod tls;
pub mod update;

use super::tcp::Mux;
pub use link::{Generation, Health, Link, Monitor, Pipe, Stream};
use quinn::{
    Connection, Endpoint, TransportConfig,
    crypto::rustls::{HandshakeData, QuicClientConfig, QuicServerConfig},
};
use rustls::pki_types::CertificateDer;
use std::{
    collections::VecDeque,
    io,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};
pub use tls::{Identity, Origin};
use tls::{LIVE, UPDATE};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::{Instant, timeout, timeout_at},
};
use tokio_rustls::{TlsAcceptor, TlsConnector};
use update::Door;

pub type PublicKey = [u8; 32];
pub(super) trait Duplex: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Duplex for T {}
pub(super) type Raw = Box<dyn Duplex>;
pub(super) const STREAMS: usize = 64;
const HANDSHAKE: Duration = Duration::from_secs(5);
const MAX_ACTIVE: usize = 64;
const MAX_ATTEMPTS: usize = 128;
pub(super) fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid machine connection")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    Quic,
    Tcp,
}

// The queue in quinn, attempts in the last second and open sockets are three different budgets.
#[derive(Default)]
struct Limits {
    attempts: VecDeque<(Instant, IpAddr)>,
    active: Vec<IpAddr>,
}
struct Permit(Arc<Mutex<Limits>>, IpAddr);
impl Permit {
    fn take(limits: &Arc<Mutex<Limits>>, ip: IpAddr, now: Instant) -> io::Result<Self> {
        let ip = ip.to_canonical();
        let mut l = limits.lock().unwrap();
        while l.attempts.front().is_some_and(|(at, _)| now.duration_since(*at) >= Duration::from_secs(1)) {
            l.attempts.pop_front();
        }
        if l.attempts.len() >= MAX_ATTEMPTS || l.attempts.iter().filter(|(_, a)| *a == ip).count() >= 16 || l.active.len() >= MAX_ACTIVE || l.active.iter().filter(|a| **a == ip).count() >= 8 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        l.attempts.push_back((now, ip));
        l.active.push(ip);
        Ok(Self(limits.clone(), ip))
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        let mut l = self.0.lock().unwrap();
        let index = l.active.iter().position(|ip| *ip == self.1).unwrap();
        l.active.swap_remove(index);
    }
}
fn transport() -> Arc<TransportConfig> {
    let mut t = TransportConfig::default();
    // Only control, or the one update stream, until ALPN and election are settled.
    t.max_concurrent_bidi_streams(1u32.into())
        .max_concurrent_uni_streams(0u32.into())
        .datagram_receive_buffer_size(None)
        .max_idle_timeout(Some(quinn::VarInt::from_u32(30_000).into()))
        .stream_receive_window((256u32 << 10).into())
        .receive_window((17u32 << 20).into())
        .send_window(8 << 20);
    Arc::new(t)
}

/// Owned by the edge only while this machine accepts links. Rebuild when the paired set changes.
pub struct Server {
    tcp: TcpListener,
    udp: Endpoint,
    addr: SocketAddr,
    tls: TlsAcceptor,
    limits: Arc<Mutex<Limits>>,
}
enum Socket {
    Quic(Box<quinn::Incoming>),
    Tcp(TcpStream, TlsAcceptor),
}
/// Already charged against the shared budgets; run `finish` independently of further accepts.
pub struct Pending {
    socket: Socket,
    permit: Permit,
    deadline: Instant,
}
/// Separate types: an update can never be routed to the ordinary dispatcher.
pub enum Incoming {
    Machine(Link),
    Update(Door),
}
impl Drop for Server {
    fn drop(&mut self) {
        self.udp.close(0u32.into(), b"");
    }
}
impl Server {
    fn quic_config(tls: Arc<rustls::ServerConfig>) -> io::Result<quinn::ServerConfig> {
        // On trusted LAN/Tailscale links we skip Retry for a 1-RTT handshake instead of 2 RTTs.
        // A spoofed Initial can therefore spend the claimed source IP's admission budget.
        let mut server = quinn::ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(tls).map_err(|_| bad())?));
        server.transport_config(transport()).migration(true).max_incoming(MAX_ACTIVE).incoming_buffer_size(16384).incoming_buffer_size_total(1 << 20);
        Ok(server)
    }
    pub async fn bind(addr: SocketAddr, identity: &Identity, peers: &[PublicKey]) -> io::Result<Self> {
        let tls = Arc::new(identity.server(peers)?);
        let server = Self::quic_config(tls.clone())?;
        let tcp = TcpListener::bind(addr).await?;
        let addr = tcp.local_addr()?;
        Ok(Self { tcp, udp: Endpoint::server(server, addr)?, addr, tls: tls.into(), limits: Default::default() })
    }
    /// Refresh the authorized peer pins in place without rebinding the listening sockets.
    pub fn refresh(&mut self, identity: &Identity, peers: &[PublicKey]) -> io::Result<()> {
        let tls = Arc::new(identity.server(peers)?);
        let server = Self::quic_config(tls.clone())?;
        self.udp.set_server_config(Some(server));
        self.tls = tls.into();
        Ok(())
    }
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }
    pub async fn accept(&self) -> io::Result<Pending> {
        let (permit, socket) = tokio::select! {
            incoming=self.udp.accept()=>{
                let incoming=incoming.ok_or_else(bad)?;
                let permit = Permit::take(&self.limits, incoming.remote_address().ip(), Instant::now())?;
                (permit, Socket::Quic(Box::new(incoming)))
            }
            got=self.tcp.accept()=>{
                let (stream,addr)=got?;
                let permit = Permit::take(&self.limits, addr.ip(), Instant::now())?;
                (permit, Socket::Tcp(stream, self.tls.clone()))
            }
        };
        Ok(Pending { socket, permit, deadline: Instant::now() + HANDSHAKE })
    }
}
impl Pending {
    /// No cleartext greeting, even to report errors. Late or unselected attempts never reach the core.
    pub async fn finish(self) -> io::Result<Incoming> {
        timeout_at(self.deadline, async {
            let (path, peer, update) = match self.socket {
                Socket::Quic(incoming) => {
                    let conn = (*incoming).await.map_err(|_| bad())?;
                    let certs = conn.peer_identity().and_then(|a| a.downcast::<Vec<CertificateDer<'static>>>().ok()).ok_or_else(bad)?;
                    let data = conn.handshake_data().and_then(|a| a.downcast::<HandshakeData>().ok()).ok_or_else(bad)?;
                    (Path::Quic(conn), tls::peer(&certs)?, is_update(data.protocol.as_deref())?)
                }
                Socket::Tcp(socket, accept) => {
                    socket.set_nodelay(true)?;
                    let addr = socket.peer_addr()?;
                    let stream = accept.accept(socket).await.map_err(|_| bad())?;
                    let (_, tls) = stream.get_ref();
                    let peer = tls::peer(tls.peer_certificates().ok_or_else(bad)?)?;
                    let update = is_update(tls.alpn_protocol())?;
                    if update {
                        return Ok(Incoming::Update(Door::new(Box::new(stream), peer, Some(self.permit), None)));
                    }
                    (Path::Tcp(Mux::new(Box::new(stream), yamux::Mode::Server), addr), peer, false)
                }
            };
            let mut control = path.stream(false, true).await?;
            if update {
                return Ok(Incoming::Update(Door::new(
                    control,
                    peer,
                    Some(self.permit),
                    match path {
                        Path::Quic(c) => Some(c),
                        _ => None,
                    },
                )));
            }
            expect(&mut control, 0).await?;
            control.write_u8(0).await?;
            control.flush().await?;
            expect(&mut control, 1).await?;
            Ok(Incoming::Machine(Link::new(path, control, peer, Some(self.permit))))
        })
        .await?
    }
}
fn is_update(alpn: Option<&[u8]>) -> io::Result<bool> {
    match alpn {
        Some(LIVE) => Ok(false),
        Some(UPDATE) => Ok(true),
        _ => Err(bad()),
    }
}
async fn expect(io: &mut Raw, byte: u8) -> io::Result<()> {
    if io.read_u8().await? != byte {
        return Err(bad());
    }
    Ok(())
}

enum Path {
    Quic(Connection),
    Tcp(Mux, SocketAddr),
}
impl Path {
    fn transport(&self) -> Transport {
        match self {
            Self::Quic(_) => Transport::Quic,
            Self::Tcp(..) => Transport::Tcp,
        }
    }
    fn is_closed(&self) -> bool {
        match self {
            Self::Quic(conn) => conn.close_reason().is_some(),
            Self::Tcp(mux, _) => mux.is_closed(),
        }
    }
    async fn stream(&self, open: bool, control: bool) -> io::Result<Raw> {
        match self {
            Self::Tcp(mux, _) => {
                if open {
                    mux.open().await
                } else {
                    mux.accept().await
                }
            }
            Self::Quic(conn) => {
                let (tx, rx) = if open { conn.open_bi().await } else { conn.accept_bi().await }.map_err(|_| bad())?;
                if control {
                    tx.set_priority(1).map_err(|_| bad())?;
                }
                Ok(Box::new(tokio::io::join(rx, tx)))
            }
        }
    }
}

/// One peer, with independently reachable UDP and TCP addresses.
pub struct Dialer {
    udp: Endpoint,
    identity: Identity,
    peer: PublicKey,
    quic: SocketAddr,
    tcp: SocketAddr,
    #[cfg(test)]
    resume_commit: Option<tokio::sync::Notify>,
}
impl Dialer {
    pub fn new(bind: SocketAddr, identity: &Identity, peer: PublicKey, quic: SocketAddr, tcp: SocketAddr) -> io::Result<Self> {
        Ok(Self {
            udp: Endpoint::client(bind)?,
            identity: identity.clone(),
            peer,
            quic,
            tcp,
            #[cfg(test)]
            resume_commit: None,
        })
    }
    async fn quic(&self, alpn: &[u8]) -> io::Result<Path> {
        let tls = QuicClientConfig::try_from(self.identity.client(self.peer, alpn)?).map_err(|_| bad())?;
        let mut config = quinn::ClientConfig::new(Arc::new(tls));
        config.transport_config(transport());
        let conn = self.udp.connect_with(config, self.quic, "machine.invalid").map_err(|_| bad())?.await.map_err(|_| bad())?;
        let data = conn.handshake_data().and_then(|a| a.downcast::<HandshakeData>().ok()).ok_or_else(bad)?;
        if data.protocol.as_deref() != Some(alpn) {
            return Err(bad());
        }
        Ok(Path::Quic(conn))
    }
    async fn tcp(&self, alpn: &[u8]) -> io::Result<Raw> {
        let connector = TlsConnector::from(Arc::new(self.identity.client(self.peer, alpn)?));
        let stream = TcpStream::connect(self.tcp).await?;
        stream.set_nodelay(true)?;
        let tls = connector.connect("machine.invalid".try_into().unwrap(), stream).await.map_err(|_| bad())?;
        if tls.get_ref().1.alpn_protocol() != Some(alpn) {
            return Err(bad());
        }
        Ok(Box::new(tls))
    }
    /// No yamux or live stream header on the update ALPN.
    pub async fn update(&self, via: Transport) -> io::Result<Door> {
        timeout(HANDSHAKE, async {
            let stream = match via {
                Transport::Quic => self.quic(UPDATE).await?.stream(true, true).await?,
                Transport::Tcp => self.tcp(UPDATE).await?,
            };
            Ok(Door::new(stream, self.peer, None, None))
        })
        .await?
    }
    async fn probe(&self, via: Transport) -> io::Result<(Path, Raw)> {
        timeout(HANDSHAKE, async {
            let path = match via {
                Transport::Quic => self.quic(LIVE).await?,
                Transport::Tcp => Path::Tcp(Mux::new(self.tcp(LIVE).await?, yamux::Mode::Client), self.tcp),
            };
            let mut control = path.stream(true, true).await?;
            control.write_u8(0).await?;
            control.flush().await?;
            expect(&mut control, 0).await?;
            Ok((path, control))
        })
        .await?
    }
    async fn elect(&self, (path, mut control): (Path, Raw)) -> io::Result<Link> {
        timeout(HANDSHAKE, async {
            control.write_u8(1).await?;
            control.flush().await?;
            #[cfg(test)]
            if let Some(resume) = &self.resume_commit {
                resume.notified().await;
            }
            Ok(Link::new(path, control, self.peer, None))
        })
        .await?
    }
    pub async fn connect(&self, via: Transport) -> io::Result<Link> {
        self.elect(self.probe(via).await?).await
    }
    async fn probe_race(&self) -> io::Result<(Path, Raw)> {
        let q = self.probe(Transport::Quic);
        let t = self.probe(Transport::Tcp);
        tokio::pin!(q, t);
        tokio::select! {
            Ok(winner) = &mut q => Ok(winner),
            Ok(winner) = &mut t => Ok(winner),
            else => Err(bad()),
        }
    }
    /// First authenticated answer wins. Dropping the other probe can't publish a second link at the receiver.
    pub async fn race(&self) -> io::Result<Link> {
        self.elect(self.probe_race().await?).await
    }
    /// Complete mutual authentication and the `0u8`/`0u8` probe without writing selection byte `1u8` yet.
    pub(crate) async fn probe_candidate(self) -> io::Result<Candidate> {
        let (path, control) = self.probe_race().await?;
        Ok(Candidate { _dialer: self, path, control })
    }
    #[cfg(test)]
    pub(crate) async fn probe_candidate_via(self, via: Transport) -> io::Result<Candidate> {
        let (path, control) = self.probe(via).await?;
        Ok(Candidate { _dialer: self, path, control })
    }
}

/// A mutually authenticated candidate before selection (`1u8`) is written. Dropping it cancels without publishing a link.
pub(crate) struct Candidate {
    _dialer: Dialer,
    path: Path,
    control: Raw,
}
impl Candidate {
    /// Select exactly one authenticated path. Its dialer stays with the live monitor.
    pub(super) async fn elect_live(self) -> io::Result<(Link, Dialer)> {
        let link = self._dialer.elect((self.path, self.control)).await?;
        Ok((link, self._dialer))
    }

    /// Transmit selection (`1u8`), half-close the probe control stream, and wait until the peer
    /// admits the link and closes or answers the control stream while the transport stays open.
    pub(crate) async fn elect_probe(mut self) -> io::Result<Transport> {
        timeout(HANDSHAKE, async {
            self.control.write_u8(1).await?;
            self.control.flush().await?;
            self.control.shutdown().await?;
            let mut buf = [0u8; 1];
            match self.control.read(&mut buf).await {
                Ok(_) if !self.path.is_closed() => Ok(self.path.transport()),
                _ => Err(bad()),
            }
        })
        .await?
    }
    /// Wait until the peer aborts/closes this unselected candidate (rejecting timeouts and unexpected data).
    #[cfg(test)]
    pub(crate) async fn wait_peer_closed(&mut self) -> io::Result<()> {
        let mut buf = [0u8; 1];
        match self.control.read(&mut buf).await {
            Ok(0) => Ok(()),
            Err(e) if !matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => Ok(()),
            Ok(_) => Err(bad()),
            Err(e) => Err(e),
        }
    }
}
