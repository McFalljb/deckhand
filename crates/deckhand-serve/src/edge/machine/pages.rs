//! A page belongs to one outgoing pump. Its listener, not its tab, acknowledges release.
use super::{
    Link, Waker,
    quic::Stream,
    records::{self, PageForward},
};
use deckhand_core::engine::{Broken, Core};
use std::{net::SocketAddr, num::NonZeroU16, sync::Arc, time::Duration};
use tokio::{
    io::copy_bidirectional,
    net::{TcpListener, TcpStream},
    sync::{mpsc, oneshot},
    task::JoinSet,
};

// The core counts even closing leases against its sixteen slots: at most 128 copies across all peers.
const PER_PAGE: usize = 8;
pub(super) const PER_LINK: usize = 32;

pub(super) struct Lease {
    job: PageForward,
    bound: mpsc::Receiver<NonZeroU16>,
    stop: Option<oneshot::Sender<()>>,
}

pub(super) struct Request {
    port: NonZeroU16,
    stop: oneshot::Receiver<()>,
    bound: Option<mpsc::Sender<NonZeroU16>>,
    wake: Waker,
}

impl Drop for Request {
    fn drop(&mut self) {
        // Also covers pump abort, link replacement and an unconsumed request.
        self.bound.take();
        self.wake.wake();
    }
}

pub(super) fn ended(core: &mut Core, job: PageForward) -> Result<(), Broken> {
    core.try_unit(|cx| {
        records::page_ended(cx, job);
        Ok(())
    })?
    .map_err(|_| Broken)
}

impl Lease {
    pub(super) fn start(job: PageForward, send: &mpsc::Sender<Request>, wake: Waker) -> Option<Self> {
        let (tx, bound) = mpsc::channel(1);
        let (stop, rx) = oneshot::channel();
        send.try_send(Request { port: job.port, stop: rx, bound: Some(tx), wake }).ok()?;
        Some(Self { job, bound, stop: Some(stop) })
    }

    pub(super) fn poll(&mut self, core: &mut Core) -> Result<bool, Broken> {
        if self.bound.is_closed() {
            ended(core, self.job)?;
            return Ok(false);
        }
        let current = records::page_current(core.model(), self.job);
        let failed = if current && let Ok(port) = self.bound.try_recv() { core.try_unit(|cx| records::page_bound(cx, self.job, port))?.is_err() } else { false };
        if !current || failed {
            self.stop.take();
        }
        Ok(true)
    }
}

pub(super) async fn listen(link: Arc<Link>, mut jobs: mpsc::Receiver<Request>) {
    let mut leases = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = leases.join_next(), if !leases.is_empty() => (),
            next = jobs.recv() => {
                let Some(request) = next else { return };
                leases.spawn(request.run(link.clone()));
            }
        }
    }
}

impl Request {
    async fn run(mut self, link: Arc<Link>) {
        let Ok(listener) = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await else { return };
        let Some(local) = listener.local_addr().ok().and_then(|addr| NonZeroU16::new(addr.port())) else { return };
        if self.bound.as_ref().unwrap().try_send(local).is_err() {
            return;
        }
        self.wake.wake();
        let mut copies = JoinSet::new();
        let port = self.port;
        loop {
            tokio::select! {
                biased;
                _ = &mut self.stop => break,
                _ = copies.join_next(), if !copies.is_empty() => (),
                accepted = listener.accept(), if copies.len() < PER_PAGE => {
                    let Ok((mut socket, _)) = accepted else { break };
                    let link = link.clone();
                    copies.spawn(async move {
                        if let Ok(mut pipe) = link.open(Stream::Forward(port)).await {
                            let _ = copy_bidirectional(&mut socket, &mut pipe).await;
                        }
                    });
                }
            }
        }
        drop(listener);
        copies.shutdown().await;
    }
}

pub(super) async fn forward(port: NonZeroU16, mut pipe: super::quic::Pipe) {
    let local = SocketAddr::from(([127, 0, 0, 1], port.get()));
    if let Ok(Ok(mut socket)) = tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(local)).await {
        let _ = copy_bidirectional(&mut socket, &mut pipe).await;
    }
}
