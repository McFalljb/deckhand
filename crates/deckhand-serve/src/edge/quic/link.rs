//! The stream table and the live connection's lifetime. Data and credit never cross a change of generation.
use super::{Dialer, HANDSHAKE, Path, Permit, PublicKey, Raw, STREAMS, Transport, bad};
use std::{
    io,
    net::SocketAddr,
    num::{NonZeroU16, NonZeroU32},
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream, ReadBuf},
    sync::watch,
    task::JoinHandle,
    time::{Instant, sleep, sleep_until, timeout},
};

/// A stream kind, then only its number in network byte order. A forward can never name a host.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Stream {
    Views,
    Terminal(NonZeroU32),
    Forward(NonZeroU16),
    Copy,
}
impl Stream {
    async fn write(self, io: &mut Raw) -> io::Result<()> {
        match self {
            Self::Views => io.write_u8(1).await?,
            Self::Terminal(channel) => {
                io.write_u8(2).await?;
                io.write_u32(channel.get()).await?;
            }
            Self::Forward(port) => {
                io.write_u8(3).await?;
                io.write_u16(port.get()).await?;
            }
            Self::Copy => io.write_u8(4).await?,
        }
        io.flush().await
    }
    async fn read(io: &mut Raw) -> io::Result<Self> {
        match io.read_u8().await? {
            1 => Ok(Self::Views),
            2 => Ok(Self::Terminal(NonZeroU32::new(io.read_u32().await?).ok_or_else(bad)?)),
            3 => Ok(Self::Forward(NonZeroU16::new(io.read_u16().await?).ok_or_else(bad)?)),
            4 => Ok(Self::Copy),
            _ => Err(bad()),
        }
    }
}

/// Locally unique. Carry this with every queued event, including close, and compare again when applying it.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Generation(u64);
static NEXT: AtomicU64 = AtomicU64::new(1);

pub struct Link {
    path: Path,
    peer: PublicKey,
    generation: Generation,
    alive: Arc<AtomicBool>,
    // A graceful FIN can arrive before the consumer reads the final buffered reply.
    // Dropping or replacing the generation still invalidates those bytes immediately.
    control_valid: Arc<AtomicBool>,
    driver: JoinHandle<()>,
    monitor: Monitor,
    control: Option<DuplexStream>,
    _permit: Option<Permit>,
}
impl Drop for Link {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
        self.control_valid.store(false, Ordering::Release);
        self.driver.abort();
        if let Path::Quic(conn) = &self.path {
            conn.close(0u32.into(), b"");
        }
    }
}
impl Link {
    pub(super) fn new(path: Path, raw: Raw, peer: PublicKey, permit: Option<Permit>) -> Self {
        if let Path::Quic(conn) = &path {
            conn.set_max_concurrent_bi_streams((STREAMS as u32).into());
        }
        let generation = Generation(NEXT.fetch_add(1, Ordering::Relaxed));
        let (tx, last) = watch::channel((Instant::now(), true));
        let (viewer, changes) = watch::channel(true);
        let (control, pump) = tokio::io::duplex(64 << 10);
        let alive = Arc::new(AtomicBool::new(true));
        let running = alive.clone();
        let driver = tokio::spawn(async move {
            let _ = heartbeat(raw, pump, tx, changes).await;
            running.store(false, Ordering::Release);
        });
        let transport = match path {
            Path::Quic(_) => Transport::Quic,
            Path::Tcp(..) => Transport::Tcp,
        };
        let monitor = Monitor { last, viewer, transport, peer, generation };
        Self { path, peer, generation, alive, control_valid: Arc::new(AtomicBool::new(true)), monitor, driver, control: Some(control), _permit: permit }
    }
    pub fn peer(&self) -> PublicKey {
        self.peer
    }
    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }
    pub fn generation(&self) -> Generation {
        self.generation
    }
    pub fn transport(&self) -> Transport {
        self.monitor.transport
    }
    pub fn address(&self) -> SocketAddr {
        match &self.path {
            Path::Quic(conn) => conn.remote_address(),
            Path::Tcp(_, addr) => *addr,
        }
    }
    /// Machine hello, commands, replies and keystrokes, using deckhand-protocol frames.
    pub fn take_control(&mut self) -> Option<Pipe> {
        self.control.take().map(|io| Pipe { io: Box::new(io), alive: self.control_valid.clone() })
    }
    /// The pump owns the deadline. Cancellation drops this Link and aborts the driver.
    pub(in crate::edge) async fn finish_control(&mut self) {
        let _ = (&mut self.driver).await;
    }
    pub(in crate::edge) async fn wait_peer_closed(&mut self) {
        match &mut self.path {
            Path::Quic(conn) => {
                conn.closed().await;
            }
            Path::Tcp(mux, _) => mux.wait_closed().await,
        }
    }
    pub fn monitor(&self) -> Monitor {
        self.monitor.clone()
    }
    /// The caller owns one Link per peer. A late result, including a close, cannot replace its successor.
    pub fn replace(&mut self, expected: Generation, next: Self) -> io::Result<()> {
        if self.generation != expected || self.peer != next.peer || self.generation.0 >= next.generation.0 {
            return Err(bad());
        }
        *self = next;
        Ok(())
    }
    pub async fn open(&self, kind: Stream) -> io::Result<Pipe> {
        timeout(HANDSHAKE, async {
            let mut io = self.path.stream(true, false).await?;
            kind.write(&mut io).await?;
            Ok(Pipe { io, alive: self.alive.clone() })
        })
        .await?
    }
    /// Errors reading an individual header end that stream, not the control loop.
    pub async fn accept_stream(&self) -> io::Result<(Stream, Pipe)> {
        let mut io = self.path.stream(false, false).await?;
        let kind = timeout(HANDSHAKE, Stream::read(&mut io)).await??;
        Ok((kind, Pipe { io, alive: self.alive.clone() }))
    }
}

/// May be moved into a separate task. Recheck even for bytes buffered before the link was replaced.
pub struct Pipe {
    io: Raw,
    alive: Arc<AtomicBool>,
}
impl Pipe {
    fn current(&mut self) -> io::Result<Pin<&mut Raw>> {
        if !self.alive.load(Ordering::Acquire) {
            return Err(io::ErrorKind::NotConnected.into());
        }
        Ok(Pin::new(&mut self.io))
    }
}
impl AsyncRead for Pipe {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        self.current()?.poll_read(cx, buf)
    }
}
impl AsyncWrite for Pipe {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        self.current()?.poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.current()?.poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.current()?.poll_shutdown(cx)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    Live,
    Stale,
    Reconnecting,
}
#[derive(Clone)]
pub struct Monitor {
    last: watch::Receiver<(Instant, bool)>,
    viewer: watch::Sender<bool>,
    transport: Transport,
    peer: PublicKey,
    generation: Generation,
}
impl Monitor {
    pub fn viewer(&self, attached: bool) {
        self.viewer.send_if_modified(|v| {
            let changed = *v != attached;
            *v = attached;
            changed
        });
    }
    pub fn generation(&self) -> Generation {
        self.generation
    }
    /// Only a received slice advances this clock. Reading it, or changing viewer cadence, does not.
    pub(in crate::edge) fn progress(&mut self) -> Option<Duration> {
        self.last.has_changed().ok()?.then(|| self.last.borrow_and_update().0.elapsed())
    }
    pub(in crate::edge) async fn changed(&mut self) -> Option<bool> {
        self.last.changed().await.ok()?;
        Some(self.last.borrow_and_update().1)
    }
    /// FIN closes the driver before the application has necessarily drained its input.
    pub(in crate::edge) fn ended(&self) -> bool {
        self.last.has_changed().is_err()
    }
    pub fn health(&self) -> Health {
        let (at, fast) = *self.last.borrow();
        let age = at.elapsed().as_secs();
        if self.ended() || age >= if fast { 5 } else { 30 } {
            Health::Reconnecting
        } else if age >= if fast { 3 } else { 18 } {
            Health::Stale
        } else {
            Health::Live
        }
    }
    /// Keep the live link in service. On a gap, its first answer competes with the new paths.
    /// On healthy TCP, periodically probe QUIC without disturbing the old control stream.
    pub async fn replacement(&mut self, dial: &Dialer) -> io::Result<Link> {
        if self.peer != dial.peer {
            return Err(bad());
        }
        let mut retry = Instant::now() + Duration::from_secs(15);
        loop {
            let (at, fast) = *self.last.borrow_and_update();
            let redial = at + Duration::from_secs(if fast { 5 } else { 30 });
            if self.health() == Health::Reconnecting {
                let winner = tokio::select! {
                    biased;
                    Ok(()) = self.last.changed() => continue,
                    result = dial.probe_race() => result?,
                };
                // A late heartbeat must not cancel a commit the peer may already have seen.
                return dial.elect(winner).await;
            }
            tokio::select! {
                _=self.last.changed()=>(),
                _=sleep_until(redial)=>(),
                _=sleep_until(retry),if self.transport==Transport::Tcp=>{
                    if let Ok(link)=dial.connect(Transport::Quic).await {return Ok(link)}
                    retry=Instant::now()+Duration::from_secs(15);
                }
            }
        }
    }
}

// Length-prefixed slices so that an idle control stream can still signal life. Zero and 65535
// announce the sender's cadence. Never cancel a partial read to send a beat in the other direction.
async fn heartbeat(raw: Raw, pump: DuplexStream, last: watch::Sender<(Instant, bool)>, mut viewer: watch::Receiver<bool>) -> io::Result<()> {
    let (mut rx, mut tx) = tokio::io::split(raw);
    let (mut send, mut receive) = tokio::io::split(pump);
    let input = async {
        let mut buf = [0; 8192];
        let mut fast = true;
        let mut forwarding = true;
        loop {
            match timeout(Duration::from_secs(30), rx.read_u16()).await?? {
                0 => fast = true,
                u16::MAX => fast = false,
                n => {
                    let part = buf.get_mut(..n as usize).ok_or_else(bad)?;
                    timeout(Duration::from_secs(30), rx.read_exact(part)).await??;
                    // After local shutdown, discard pipelined input. A closed application
                    // reader must not cancel the final output slices or their FIN.
                    if forwarding && let Err(error) = receive.write_all(part).await {
                        if error.kind() != io::ErrorKind::BrokenPipe {
                            return Err(error);
                        }
                        forwarding = false;
                    }
                }
            }
            last.send_replace((Instant::now(), fast));
        }
    };
    let output = async {
        let mut buf = [0; 8192];
        loop {
            // Only changed() consumes a new cadence. It can arrive before the driver even
            // starts, or during a write; the peer still needs that marker before a long gap.
            let fast = *viewer.borrow();
            let n = tokio::select! {
                _=viewer.changed()=>0,
                _=sleep(Duration::from_secs(if fast{1}else{15}))=>0,
                got=send.read(&mut buf)=>match got? {0=>return tx.shutdown().await,n=>n},
            };
            tx.write_u16(if n == 0 && !*viewer.borrow() { u16::MAX } else { n as u16 }).await?;
            tx.write_all(&buf[..n]).await?;
            tx.flush().await?;
        }
    };
    tokio::pin!(input);
    tokio::select! {
        result = &mut input => result,
        result = output => {
            result?;
            // FIN follows all queued slices. Keep the transport alive until the peer
            // closes its half too; the owner bounds the drain and may revoke it.
            timeout(HANDSHAKE, input).await?
        }
    }
}

#[cfg(test)]
mod tests;
