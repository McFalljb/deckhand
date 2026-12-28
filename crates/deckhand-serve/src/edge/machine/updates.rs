//! An update has its own pinned connection. Only a checked, newer archive reaches the installer.
use super::{
    AuthSnapshot, Dialer, Identity, MachineEdge, Model, PublicKey, client_bind,
    quic::{
        Transport,
        update::{BODY_MAX, Door, Info, Reason, Receipt, Reply},
    },
    records::{self, ArchiveUpdate, UpdatePeer},
};
use deckhand_core::engine::{Broken, Core};
use deckhand_protocol::text::Line;
use deckhand_release::{CoreArchive, Digest, Offer, PublicKey as ReleaseKey, SIG_FILE_MAX, Target, core_name};
use std::{
    fs::OpenOptions,
    io::{self, Read},
    net::SocketAddr,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};
use tokio::{
    sync::{Semaphore, mpsc, watch},
    task::spawn_blocking,
};

type Handoff = dyn Fn(CoreArchive<'_>) -> io::Result<()> + Send + Sync;

pub(super) struct Releases {
    directory: PathBuf,
    trusted: ReleaseKey,
    install: Option<Box<Handoff>>,
    here: OnceLock<Option<Info>>,
    incoming: Arc<Semaphore>,
    outgoing: Arc<Semaphore>,
}

impl MachineEdge {
    /// Outgoing offers read the release archive and its `.sig` by canonical name in `data_v2`.
    /// Before sharing the edge, select the release signing authority. Without an installer
    /// the door advertises unmanaged and cannot receive an archive. The callback runs off
    /// the network thread and must recheck the running version under the installation lock.
    pub fn configure_updates(&mut self, trusted: ReleaseKey, install: Option<Box<Handoff>>) {
        let releases = Arc::get_mut(&mut self.releases).expect("configure before starting the edge");
        releases.trusted = trusted;
        releases.install = install;
    }
}

impl Releases {
    pub(super) fn new(directory: &Path) -> Self {
        Self { directory: directory.to_owned(), trusted: ReleaseKey::of_releases(), install: None, here: OnceLock::new(), incoming: Arc::new(Semaphore::new(1)), outgoing: Arc::new(Semaphore::new(1)) }
    }

    pub(super) fn init(&self, model: &Model, key: PublicKey) {
        self.here.get_or_init(|| {
            let setup = model.engine.setup();
            let target = Target::ALL.into_iter().find(|t| t.to_string() == format!("{}-{}", setup.os.as_str(), setup.arch.as_str()))?;
            Some(Info { key, version: setup.version.as_ref().and_then(|v| v.as_str().parse().ok()), target, managed: setup.managed && self.install.is_some() })
        });
    }

    pub(super) async fn receive(self: Arc<Self>, door: Door, accepted: AuthSnapshot, mut auth: watch::Receiver<AuthSnapshot>) {
        let Some(&Some(here)) = self.here.get() else { return };
        let peer = door.peer();
        let latest = auth.clone();
        let epoch = accepted.clone();
        let serve = async move {
            let Ok(exchange) = door.hello(here).await else { return };
            // CoreArchive checks and unpacks from the same immutable slice. Stage one bounded
            // body in private memory, never under an offer-supplied path or in the install tree.
            let mut bytes = Vec::new();
            let mut slot = None;
            let reserve = || {
                slot = self.incoming.clone().try_acquire_owned().ok();
                slot.is_some()
            };
            let Ok(Receipt::Archive(received)) = exchange.receive_when(&mut bytes, reserve).await else { return };
            let (name, sig) = (received.header.name.clone(), received.header.sig.clone());
            let reply = spawn_blocking(move || {
                let _slot = slot;
                let offer = Offer { name: &name, bytes: &bytes, sig: &sig };
                let Ok(archive) = CoreArchive::check(offer, &self.trusted, here.target, here.version, 1 << 30) else { return Reply::Refused { reason: Reason::BadOffer } };
                let authorized = latest.borrow().still_valid(&epoch, &peer);
                if authorized && self.install.as_ref().is_some_and(|install| install(archive).is_ok()) { Reply::Accepted {} } else { Reply::Refused { reason: Reason::StorageError } }
            })
            .await
            .unwrap_or(Reply::Refused { reason: Reason::StorageError });
            let _ = received.answer(reply).await;
        };
        tokio::select! {
            biased;
            _ = auth.wait_for(|now| !now.still_valid(&accepted, &peer)) => (),
            () = serve => (),
        }
    }

    // Only canonical filenames in the private v2 directory, never a symlink, pipe or unbounded read.
    fn read(&self, name: &str, max: u64) -> Option<Vec<u8>> {
        let file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(self.directory.join(name)).ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() || meta.len() == 0 || meta.len() > max {
            return None;
        }
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        file.take(max + 1).read_to_end(&mut bytes).ok()?;
        (bytes.len() as u64 == meta.len()).then_some(bytes)
    }

    async fn send(self: Arc<Self>, transfer: &Transfer, identity: Identity) -> Option<UpdatePeer> {
        let job = &transfer.job;
        let here = (*self.here.get()?)?;
        let target = Target::ALL.into_iter().find(|t| t.to_string() == format!("{}-{}", job.os.as_str(), job.arch.as_str()))?;
        let version = job.version;
        // Keep a single archive in flight even when several machines need updating.
        let slot = self.outgoing.clone().acquire_owned().await.ok()?;
        let (name, bytes, sig, _slot) = spawn_blocking(move || {
            let name = core_name(version, target);
            let sig = String::from_utf8(self.read(&format!("{name}.sig"), SIG_FILE_MAX)?).ok()?;
            let bytes = self.read(&name, BODY_MAX.into())?;
            self.trusted.check_core(version, target, &Digest::of(bytes.as_slice()).ok()?, &sig).ok()?;
            Some((name, bytes, sig, slot))
        })
        .await
        .ok()??;
        for &addr in &transfer.targets {
            let Ok(dial) = Dialer::new(client_bind(addr), &identity, transfer.peer, addr, addr) else { continue };
            for via in [Transport::Quic, Transport::Tcp] {
                let Ok(door) = dial.update(via).await else { continue };
                let exchange = door.hello(here).await.ok()?;
                let remote = exchange.remote;
                if transfer.answer.is_closed() || !remote.managed || remote.target != target || remote.version != Some(job.running) {
                    return None;
                }
                let platform = remote.target.to_string();
                let (os, arch) = platform.split_once('-')?;
                let peer = UpdatePeer { key: records::PublicKey(remote.key), version: remote.version, managed: remote.managed, os: Line::cleaned(os), arch: Line::cleaned(arch) };
                let reply = exchange.offer(Offer { name: &name, bytes: &bytes, sig: &sig }).await.ok()?;
                return matches!(reply, Reply::Accepted {}).then_some(peer);
            }
        }
        None
    }
}

pub(super) struct Pending {
    pub job: ArchiveUpdate,
    pub answer: mpsc::Receiver<UpdatePeer>,
}
impl Pending {
    pub(super) fn poll(&mut self, core: &mut Core) -> Result<bool, Broken> {
        if records::update_current(core.model(), &self.job) {
            match self.answer.try_recv() {
                Ok(peer) if core.try_unit(|cx| records::switch_update(cx, &self.job, &peer))?.is_ok() => return Ok(false),
                Err(mpsc::error::TryRecvError::Empty) => return Ok(true),
                _ => (),
            }
        }
        self.answer.close();
        core.try_unit(|cx| Ok(records::update_stopped(cx, &self.job)))?.map_err(|_| Broken)?;
        Ok(false)
    }
}

pub(super) struct Transfer {
    pub job: ArchiveUpdate,
    pub answer: mpsc::Sender<UpdatePeer>,
    pub peer: PublicKey,
    pub targets: Vec<SocketAddr>,
}
impl Transfer {
    pub(super) async fn run(self, releases: Arc<Releases>, identity: Identity) {
        // The writer closes this attempt’s mailbox on cancellation or generation loss,
        // interrupting even a dial or an offer stalled on backpressure.
        tokio::select! {
            biased;
            _ = self.answer.closed() => (),
            peer = releases.send(&self, identity) => {
                if let Some(peer) = peer { let _ = self.answer.try_send(peer); }
            }
        }
    }
}
