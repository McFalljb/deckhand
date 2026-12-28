//! SSH pairs two identities. The writer is the only owner of trust; a worker only sees public data and committed replies.

pub mod install;
pub mod reach;
pub mod ssh;

use crate::launch::system::System;
use deckhand_core::{
    engine::{
        Broken, Core, Cx,
        io::{Found, Marked},
    },
    machines::{self as records, PairCommit, PairHandle, PairOffer, PendingPair, PublicKey},
};
use deckhand_files::{
    read::read_own,
    write::{Lasts, write_atomic},
};
use deckhand_os::{
    places, poll, process, sock,
    wake::{self, Waker},
};
use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    id::{AskId, MachineId},
    text::Line,
    version::{PROTOCOL, Protocol},
    view::MachineState,
};
use deckhand_release::Target;
use deckhand_trust::{
    CORE_IDS, Decision, own_uid, peer_allowed, peer_read_token,
    secframework::{NotForked, check_peer},
};
use install::Package;
use serde::{Deserialize, Serialize};
use ssh::{Ssh, receive, send};
use std::{
    io::{self, BufReader},
    net::SocketAddr,
    os::{
        fd::{AsFd, AsRawFd, OwnedFd},
        unix::fs::MetadataExt,
    },
    path::{Path, PathBuf},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    pub machine: MachineId,
    pub key: PublicKey,
}

/// The edge owns the Ed25519 key and both transports. The probe must authenticate *this* key, not just test an open port.
pub trait Edge: Send + Sync {
    fn public(&self) -> [u8; 32];
    /// True only when this run created its first key, not on reload, replacement or recovery.
    fn created_identity(&self) -> bool {
        false
    }
    fn addresses(&self) -> Vec<SocketAddr>;
    /// The pinned probe must stop at the deadline or cancellation, whichever comes first. Never select a cancelled connection.
    fn direct(&self, peer: Identity, addresses: &[SocketAddr], until: Instant, stop: &dyn Fn() -> bool) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Target,
    Offline,
    Login,
    Unsupported,
    Package,
    Invalid,
    Identity,
    Refused,
    Cancelled,
    Direct,
}
impl Failure {
    pub fn problem(self) -> (MachineState, &'static str) {
        match self {
            Self::Target => (MachineState::Refused, "Use an SSH host name or user@host. Put options and ports in the SSH configuration."),
            Self::Offline => (MachineState::Offline, "SSH could not reach the machine."),
            Self::Login => (MachineState::NeedsLogin, "Log in with ssh in a local shell, then choose Repair."),
            Self::Unsupported => (MachineState::Unsupported, "There is no Deckhand package for that system."),
            Self::Package => (MachineState::NotInstalled, "Deckhand could not verify or install the package for that system."),
            Self::Invalid => (MachineState::Refused, "Deckhand did not receive a valid pairing reply."),
            Self::Identity => (MachineState::Refused, "Cannot pair with this machine, a duplicate, or a machine whose identity changed."),
            Self::Refused => (MachineState::Refused, "Check Allow other machines to connect on that machine."),
            Self::Cancelled => (MachineState::Offline, "Pairing was cancelled or interrupted."),
            Self::Direct => (MachineState::Offline, "No direct connection. Use Tailscale or open the Deckhand port on that machine."),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Offer {
    peer: Identity,
    protocol: Protocol,
    offer: PairOffer,
    repair: bool,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Accepted {
    protocol: Protocol,
    commit: PairCommit,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Confirm {
    peer: Identity,
    hub: Identity,
    attempt: u64,
    revision: u64,
}

fn endpoints(addresses: &[Line]) -> Result<Vec<SocketAddr>, Failure> {
    if addresses.len() > records::ADDRESSES_MAX {
        return Err(Failure::Invalid);
    }
    addresses.iter().map(|a| a.as_str().parse::<SocketAddr>().ok().filter(|a| a.port() != 0 && !a.ip().is_unspecified() && !a.ip().is_multicast()).ok_or(Failure::Invalid)).collect()
}
fn lines(edge: &dyn Edge) -> Vec<Line> {
    edge.addresses().iter().take(records::ADDRESSES_MAX).map(|a| Line::cleaned(&a.to_string())).collect()
}

/// The hub's end of the exchange. Each call is a separate writer unit. Do not send a confirmation on a failed save.
pub trait Hub {
    fn current(&self) -> Result<(), Failure>;
    fn reserve(&mut self, peer: Identity) -> Result<PairOffer, Failure>;
    fn commit(&mut self, commit: PairCommit) -> Result<(), Failure>;
}

/// Run only on a worker. The script blocks *before* touching the installation until the hub has reserved the identity.
pub fn pair(ssh: &mut Ssh, hub: &mut dyn Hub, local: Identity, pin: Option<Identity>, edge: &dyn Edge, package: impl FnOnce(Target) -> Result<Package, Failure>) -> Result<(), Failure> {
    let probe = ssh.look()?;
    if pin.is_some() && pin != probe.identity {
        return Err(Failure::Identity);
    }
    let reserve = |hub: &mut dyn Hub, peer: Identity| {
        if peer.machine == local.machine || peer.key == local.key || peer.key.0 == [0; 32] {
            return Err(Failure::Identity);
        }
        hub.reserve(peer)
    };
    let before = probe.identity.map(|id| reserve(hub, id)).transpose()?;
    if !probe.installed {
        let archive = package(probe.target)?;
        if archive.target != probe.target {
            return Err(Failure::Package);
        }
        hub.current()?;
        ssh.copy(&archive)?;
    }
    hub.current()?;
    let peer = ssh.start(!probe.installed)?;
    if probe.identity.is_some_and(|id| id != peer) {
        return Err(Failure::Identity);
    }
    let mut offer = match before {
        Some(offer) => offer,
        None => reserve(hub, peer)?,
    };
    if (offer.initiator_machine, offer.initiator_key) != (local.machine, local.key) {
        return Err(Failure::Identity);
    }
    offer.initiator_addresses = lines(edge);
    let attempt = offer.initiator_attempt;
    hub.current()?;
    let accepted: Option<Accepted> = ssh.exchange(&Offer { peer, protocol: PROTOCOL, offer, repair: pin.is_some() })?;
    let Accepted { protocol, commit } = accepted.ok_or(Failure::Refused)?;
    PROTOCOL.agree(protocol).map_err(|_| Failure::Unsupported)?;
    if (commit.responder_machine, commit.responder_key) != (peer.machine, peer.key) || commit.initiator_attempt != attempt || commit.responder_attempt == 0 {
        return Err(Failure::Identity);
    }
    let addresses = endpoints(&commit.responder_addresses)?;
    let confirm = Confirm { peer, hub: local, attempt: commit.responder_attempt, revision: commit.responder_removal_rev };
    hub.commit(commit)?;
    hub.current()?;
    if !ssh.exchange::<_, bool>(&confirm)? {
        return Err(Failure::Refused);
    }
    hub.current()?;
    let until = Instant::now() + Duration::from_secs(15);
    let stop = || ssh.stopped() || Instant::now() >= until;
    let connected = !stop() && edge.direct(peer, &addresses, until, &stop);
    if ssh.stopped() {
        return Err(Failure::Cancelled);
    }
    if !connected || Instant::now() >= until {
        return Err(Failure::Direct);
    }
    Ok(())
}

// A bounded mailbox to the one writer. Results leave only after try_unit has committed, including on the responder.
type Unit = Box<dyn FnOnce(&mut Core, &mut Option<Waiting>) -> Result<(), Broken> + Send>;

// The listener handles one exchange at a time. Only it owns the socket, never a queued writer turn.
struct Waiting {
    ask: AskId,
    socket: Weak<OwnedFd>,
    answer: Option<SyncSender<AskId>>,
}

/// Between messages the helper owes us no bytes: readability means EOF, an error or a pipelined message.
fn still_here(socket: &Weak<OwnedFd>) -> Result<(), Refusal> {
    if let Some(fd) = socket.upgrade() {
        let read = poll::Want { fd: fd.as_fd(), name: (), read: true, write: false };
        if poll::wait(&[read], Some(Duration::ZERO)).is_ok_and(|ready| ready.is_empty()) {
            return Ok(());
        }
    }
    Err(Refusal::new(ErrorCode::Gone, "The pairing exchange ended."))
}

#[derive(Clone)]
struct Writer {
    send: SyncSender<Unit>,
    wake: Waker,
}
impl Writer {
    fn ask(&self, socket: &Arc<OwnedFd>, offer: PairOffer, key: PublicKey, repair: bool, stop: &AtomicBool) -> Result<AskId, Failure> {
        let (answer, receive) = mpsc::sync_channel(1);
        let watch = Arc::downgrade(socket);
        self.send
            .try_send(Box::new(move |core, waiting| {
                let result = core.try_unit(|cx| {
                    still_here(&watch)?;
                    records::request_consent(cx, offer, key, repair)
                })?;
                if let Ok(ask) = result {
                    *waiting = Some(Waiting { ask, socket: watch, answer: Some(answer) });
                }
                Ok(())
            }))
            .map_err(|_| Failure::Cancelled)?;
        self.wake.wake();
        let until = Instant::now() + Duration::from_secs(30);
        let read = poll::Want { fd: socket.as_fd(), name: (), read: true, write: false };
        while !stop.load(Ordering::Acquire) && Instant::now() < until {
            match receive.try_recv() {
                Ok(ask) => return Ok(ask),
                Err(mpsc::TryRecvError::Disconnected) => return Err(Failure::Refused),
                Err(mpsc::TryRecvError::Empty) => {}
            }
            if !poll::wait(&[read], Some(Duration::from_millis(50)))?.is_empty() {
                break;
            }
        }
        Err(Failure::Cancelled)
    }

    fn unit<T: Send + 'static>(&self, run: impl FnOnce(&mut Cx<'_>) -> Result<T, Refusal> + Send + 'static) -> Result<T, Failure> {
        self.write(move |core| core.try_unit(run))
    }

    fn write<T: Send + 'static>(&self, run: impl FnOnce(&mut Core) -> Result<Result<T, Refusal>, Broken> + Send + 'static) -> Result<T, Failure> {
        let (reply, recv) = mpsc::sync_channel(1);
        self.send
            .try_send(Box::new(move |core, _| {
                let value = run(core)?;
                let _ = reply.send(value);
                Ok(())
            }))
            .map_err(|_| Failure::Cancelled)?;
        self.wake.wake();
        recv.recv_timeout(Duration::from_secs(15)).map_err(|_| Failure::Cancelled)?.map_err(|why| match why.code() {
            ErrorCode::Gone => Failure::Cancelled,
            ErrorCode::NotAccepting => Failure::Refused,
            _ => Failure::Identity,
        })
    }
}
struct Attempt {
    writer: Writer,
    handle: PairHandle,
    committed: Option<u64>,
}
impl Hub for Attempt {
    fn current(&self) -> Result<(), Failure> {
        let handle = self.handle.clone();
        let committed = self.committed;
        self.writer.unit(move |cx| {
            let Some(rev) = committed else {
                return records::ssh_current(cx.model, &handle);
            };
            let peer = handle.key.peer;
            if records::ssh_running(cx.model, handle.attempt)
                && records::is_enabled(cx.model)
                && records::record_of(cx.model, peer).is_some_and(|r| r.enabled)
                && records::removal_rev_of(cx.model, peer) == rev
                && records::pending_handle_of(cx.model, peer).is_none()
            {
                Ok(())
            } else {
                Err(Refusal::new(ErrorCode::Gone, "This machine is no longer paired."))
            }
        })
    }
    fn reserve(&mut self, peer: Identity) -> Result<PairOffer, Failure> {
        let handle = self.handle.clone();
        let (key, offer) = self.writer.unit(move |cx| records::bind_ssh(cx, &handle, peer.machine, peer.key))?;
        self.handle = key;
        Ok(offer)
    }
    fn commit(&mut self, commit: PairCommit) -> Result<(), Failure> {
        let handle = self.handle.clone();
        self.committed = Some(self.writer.unit(move |cx| {
            records::ssh_current(cx.model, &handle)?;
            let machine = records::commit_pair_local(cx, &handle, commit)?;
            Ok(records::removal_rev_of(cx.model, machine))
        })?);
        Ok(())
    }
}

/// One SSH helper at the receiver. A cut before the final message leaves only an untrusted pending row.
fn respond(writer: &Writer, edge: &dyn Edge, own: Identity, socket: OwnedFd, origin: Origin, initial: &mut bool, stop: Arc<AtomicBool>) -> Result<(), Failure> {
    let watch = if origin == Origin::Window { Some(Arc::new(socket.try_clone()?)) } else { None };
    let result = (|| {
        let mut stream = ssh::Session::new(socket, 45);
        stream.stop = Some(stop.clone());
        let mut input = BufReader::new(stream);
        send(input.get_mut(), &own)?;
        let Offer { peer, protocol, offer, repair } = receive(&mut input)?;
        let hub = Identity { machine: offer.initiator_machine, key: offer.initiator_key };
        if peer != own || hub.key == own.key || hub.machine == own.machine || hub.key.0 == [0; 32] || offer.initiator_attempt == 0 || PROTOCOL.agree(protocol).is_err() {
            return Err(Failure::Identity);
        }
        endpoints(&offer.initiator_addresses)?;
        let addresses = lines(edge);
        // This capability belongs to the authenticated connection, never to the peer's JSON or a later attempt.
        let first_install = origin == Origin::Verified && std::mem::take(initial) && !repair;
        let approval = if let Some(socket) = &watch {
            if !input.buffer().is_empty() {
                return Err(Failure::Invalid);
            }
            let Ok(ask) = writer.ask(socket, offer.clone(), own.key, repair, &stop) else { return send(input.get_mut(), &None::<Accepted>) };
            if own.key != PublicKey(edge.public()) {
                return Err(Failure::Identity);
            }
            Some((ask, Arc::downgrade(socket)))
        } else {
            None
        };
        let accept = approval.clone();
        let reply = writer.unit(move |cx| {
            if let Some((ask, socket)) = accept {
                still_here(&socket)?;
                return records::accept_consented(cx, ask, offer, own.key, repair, &addresses);
            }
            if !records::may_accept_ssh(cx.model, hub.machine, repair, first_install) {
                return Err(Refusal::new(ErrorCode::NotAccepting, "This machine does not accept this pairing."));
            }
            records::accept_pair_offer(cx, offer, own.key, &addresses)
        });
        let Ok((handle, commit)) = reply else { return send(input.get_mut(), &None::<Accepted>) };
        let revision = commit.responder_removal_rev;
        send(input.get_mut(), &Some(Accepted { protocol: PROTOCOL, commit }))?;
        let confirm: Confirm = receive(&mut input)?;
        if confirm.peer != own || confirm.hub != hub || confirm.attempt != handle.attempt || confirm.revision != revision || (approval.is_some() && own.key != PublicKey(edge.public())) {
            return Err(Failure::Identity);
        }
        let done = if let Some((ask, socket)) = approval {
            writer.write(move |core| {
                if let Err(why) = still_here(&socket) {
                    return Ok(Err(why));
                }
                records::confirm_consented(core, ask, &handle, revision)
            })
        } else {
            writer.unit(move |cx| records::confirm_ssh(cx, &handle, revision, first_install))
        }
        .is_ok();
        send(input.get_mut(), &done)
    })();
    if watch.is_some() {
        drop(watch);
        writer.wake.wake();
    }
    result
}

const SOCKET: &str = "pair.sock";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Origin {
    Verified,
    Window,
}

// Linux has no signature check. A local process there never gets the window fallback.
fn origin(peer: Decision, signature: impl FnOnce() -> Decision, mac: bool, verified: impl FnOnce() -> bool) -> Option<Origin> {
    if peer != Decision::Allow || signature() != Decision::Allow {
        return None;
    }
    if verified() { Some(Origin::Verified) } else { mac.then_some(Origin::Window) }
}

fn from_ssh(socket: &OwnedFd) -> Option<Origin> {
    let (peer, token) = peer_read_token(socket.as_raw_fd());
    let pid = rustix::process::Pid::from_raw(peer.pid)?;
    let signature = || NotForked::proof().map_or(Decision::NoCode, |proof| check_peer(&proof, &token, CORE_IDS).0);
    origin(peer_allowed(own_uid(), peer), signature, cfg!(target_os = "macos"), || {
        let daemons = ["/usr/sbin/sshd", "/usr/libexec/sshd-session", "/usr/lib/openssh/sshd-session", "/usr/lib/ssh/sshd-session"];
        let trusted: Vec<_> = daemons.iter().filter_map(|path| std::fs::metadata(path).ok()).filter(|m| m.uid() == 0 && m.mode() & 0o022 == 0).map(|m| (m.dev(), m.ino())).collect();
        process::line(pid).into_iter().skip(1).any(|(parent, born)| process::program(parent).is_some_and(|id| trusted.contains(&id)) && process::born(parent) == Some(born))
    })
}

/// `pair-hub`: only these two messages, not a general client, and no token on the command line.
pub fn pair_hub(run: &Path, data: &Path) -> Result<(), Failure> {
    if crate::versions::that_is_this(data).is_none() {
        return Err(Failure::Package);
    }
    let path = places::run_v2(run).join(SOCKET);
    let socket = connect_pair(|| sock::connect(&path), Instant::now() + Duration::from_secs(2))?;
    relay(socket, io::stdin().lock(), io::stdout().lock())
}

/// Only opening the socket can be repeated. Never retry a message whose result might have been lost.
fn connect_pair(mut open: impl FnMut() -> io::Result<OwnedFd>, until: Instant) -> Result<OwnedFd, Failure> {
    loop {
        match open() {
            Ok(socket) => return Ok(socket),
            Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused | io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => {}
            Err(_) => return Err(Failure::Offline),
        }
        let left = until.checked_duration_since(Instant::now()).ok_or(Failure::Offline)?;
        thread::park_timeout(left.min(Duration::from_millis(20)));
    }
}
// Each side owes exactly one reply at a time. In particular, a hub that goes away while the Mac
// asks (or before the final commit) must close pair.sock, not leave the relay waiting for an answer.
fn relay_read<T: serde::de::DeserializeOwned>(from: &mut BufReader<impl io::Read + AsFd>, other: &BufReader<impl io::Read + AsFd>) -> Result<T, Failure> {
    let read = [(true, from.get_ref().as_fd()), (false, other.get_ref().as_fd())].map(|(name, fd)| poll::Want { name, fd, read: true, write: false });
    if !other.buffer().is_empty() || !matches!(poll::wait(&read, Some(Duration::from_secs(30)))?.as_slice(), [ready] if ready.name) {
        return Err(Failure::Cancelled);
    }
    receive(from)
}

fn relay(socket: OwnedFd, input: impl io::Read + AsFd, mut out: impl io::Write) -> Result<(), Failure> {
    let mut input = BufReader::new(input);
    let mut remote = BufReader::new(ssh::Session::new(socket, 45));
    send(&mut out, &receive::<Identity>(&mut remote)?)?;
    send(remote.get_mut(), &receive::<Offer>(&mut input)?)?;
    let answer: Option<Accepted> = relay_read(&mut remote, &input)?;
    send(&mut out, &answer)?;
    if answer.is_none() {
        return Ok(());
    }
    let confirm: Confirm = relay_read(&mut input, &remote)?;
    send(remote.get_mut(), &confirm)?;
    let done: bool = relay_read(&mut remote, &input)?;
    send(&mut out, &done)
}

/// Before loading SQLite: a missing settings row isn't proof that this is the first installation.
pub(crate) fn new_install(system: &System, data: &Path, run: &Path, this: Option<&str>) -> bool {
    if !matches!(system.manager, crate::launch::system::Manager::Systemd { .. }) || !system.own(data).is_ok_and(|(_, own)| own == run) {
        return false;
    }
    let Ok(Some(choice)) = places::Cores::of(data).choice() else {
        return false;
    };
    this == Some(&choice.current)
        && choice.previous.is_none()
        && choice.trial.is_none()
        && choice.turned_away.is_none()
        && ["core.db", "core.db-shm", "core.db-wal", "core.db-journal", "machine.public"]
            .iter()
            .all(|name| places::data_v2(data).join(name).symlink_metadata().is_err_and(|why| why.kind() == io::ErrorKind::NotFound))
}

/// A completed job wakes the writer; its owner joins it before handing the core's lock to another process.
struct Job<T> {
    done: Receiver<T>,
    thread: thread::JoinHandle<()>,
    stop: Arc<AtomicBool>,
}
impl<T: Send + 'static> Job<T> {
    fn start(name: &str, wake: Waker, run: impl FnOnce(Arc<AtomicBool>) -> T + Send + 'static) -> io::Result<Self> {
        let (tx, done) = mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let thread = thread::Builder::new().name(name.into()).spawn(move || {
            let _ = tx.send(run(cancel));
            wake.wake();
        })?;
        Ok(Self { done, thread, stop })
    }
    fn cancel(&self) {
        self.stop.store(true, Ordering::Release);
    }
    fn end(self) {
        self.cancel();
        let _ = self.thread.join();
    }
}

struct Listener {
    _name: crate::link::SocketName,
    wake: Waker,
    thread: thread::JoinHandle<()>,
}

/// Interrupted accepts and peers that leave before accept completes aren't the end of the listener.
fn accept_next(stop: &AtomicBool, mut next: impl FnMut() -> io::Result<OwnedFd>) -> io::Result<Option<OwnedFd>> {
    while !stop.load(Ordering::Acquire) {
        match next() {
            Ok(socket) => return Ok(Some(socket)),
            Err(e) if matches!(e.kind(), io::ErrorKind::Interrupted | io::ErrorKind::ConnectionAborted) => continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
            Err(e) => return Err(e),
        }
    }
    Ok(None)
}

/// Owned by a serving core. A test or another service manager supplies its own account, folders and programs.
pub struct Service {
    system: System,
    data: PathBuf,
    run: PathBuf,
    edge: Option<Arc<dyn Edge>>,
    writer: Writer,
    units: Option<Receiver<Unit>>,
    waiting: Option<Waiting>,
    requested: Option<bool>,
    configuring: Option<Job<reach::Reach>>,
    worker: Option<(u64, Job<()>)>,
    prepared: bool,
    initial: bool,
    listener: Option<Listener>,
    stop: Arc<AtomicBool>,
}
impl Service {
    pub fn new(system: System, data: &Path, run: &Path, wake: Waker, edge: Option<Arc<dyn Edge>>) -> Self {
        let (send, units) = mpsc::sync_channel(8);
        Self {
            system,
            data: data.into(),
            run: run.into(),
            edge,
            writer: Writer { send, wake },
            units: Some(units),
            waiting: None,
            requested: None,
            configuring: None,
            worker: None,
            prepared: false,
            initial: false,
            listener: None,
            stop: Arc::new(AtomicBool::new(false)),
        }
    }
    /// Called only after the receiver attests a new installation and a newly created key.
    pub(crate) fn first_store(&mut self, found: &Found) {
        self.initial = found.revision == 0 && found.rows.is_empty() && !found.may_lack && found.marked == Marked::Nothing;
    }
    /// Once per core, before the launcher can see core.sock. A failure is reported once, not retried on every turn.
    pub(crate) fn prepare(&mut self, core: &mut Core) -> Result<(), Broken> {
        if std::mem::replace(&mut self.prepared, true) {
            return Ok(());
        }
        let Some(edge) = self.edge.clone() else { return Ok(()) };
        let key = PublicKey(edge.public());
        let own = core.try_unit(|cx| {
            records::set_local_public_key(cx, key);
            Ok(Identity { machine: cx.model.engine.machine(), key })
        })?;
        if !own.is_ok_and(|own| self.listen(own, edge).is_ok()) {
            core.note("Deckhand could not open the private pairing socket.");
        }
        Ok(())
    }
    fn listen(&mut self, own: Identity, edge: Arc<dyn Edge>) -> Result<(), Failure> {
        let path = places::run_v2(&self.run).join(SOCKET);
        let file = places::data_v2(&self.data).join("machine.public");
        let mut public = serde_json::to_vec(&own).map_err(|_| Failure::Invalid)?;
        public.push(b'\n');
        if read_own(&file, 512).map_err(|_| Failure::Identity)?.as_deref() != Some(&public) || file.symlink_metadata()?.mode() & 0o7777 != 0o600 {
            write_atomic(&file, &public, 0o600, Lasts::Crash).map_err(|_| Failure::Identity)?;
        }
        let (listener, name) = crate::link::pairing_socket(&path).map_err(|_| Failure::Offline)?;
        let (writer, stop) = (self.writer.clone(), self.stop.clone());
        let (wake, wakes) = wake::pair()?;
        let mut initial = std::mem::take(&mut self.initial);
        let thread = thread::Builder::new().name("pair-hub".into()).spawn(move || {
            let wants = [listener.as_fd(), wakes.as_fd()].map(|fd| poll::Want { name: (), fd, read: true, write: false });
            while !stop.load(Ordering::Acquire) && poll::wait(&wants, None).is_ok() {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                match accept_next(&stop, || sock::accept(&listener)) {
                    Ok(Some(socket)) => {
                        if let Some(origin) = from_ssh(&socket) {
                            let _ = respond(&writer, edge.as_ref(), own, socket, origin, &mut initial, stop.clone());
                        }
                    }
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
        })?;
        self.listener = Some(Listener { _name: name, wake, thread });
        Ok(())
    }

    fn startup(&mut self, core: &mut Core, on: bool) {
        if let Some(job) = &self.configuring {
            if self.requested != Some(on) {
                job.cancel();
                self.requested = None;
            }
            let status = match job.done.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return,
                Ok(status) => status,
                Err(_) => reach::Reach::NoUnit,
            };
            self.configuring.take().unwrap().end();
            if self.requested == Some(on) {
                if on || matches!(self.system.manager, crate::launch::system::Manager::Systemd { .. }) {
                    core.learns(|setup| setup.runs_without_login = on && status == reach::Reach::Ready);
                }
                if on && let Some(why) = status.warning() {
                    core.note(why);
                }
            }
        }
        if self.requested == Some(on) {
            return;
        }
        self.requested = Some(on);
        let (system, data) = (self.system.clone(), self.data.clone());
        self.configuring = Job::start("machine startup", self.writer.wake.clone(), move |stop| reach::configure_until(&system, &data, on, &|| stop.load(Ordering::Acquire))).ok();
        if self.configuring.is_none() {
            core.note("Deckhand could not check startup after reboot.");
        }
    }

    pub fn poll(&mut self, core: &mut Core) -> Result<(), Broken> {
        self.prepare(core)?;
        for work in self.units.as_ref().unwrap().try_iter().take(8) {
            work(core, &mut self.waiting)?;
        }
        if let Some(mut wait) = self.waiting.take() {
            let ask = wait.ask;
            if wait.socket.upgrade().is_none() {
                let _ = core.try_unit(|cx| {
                    records::end_consent(cx, ask);
                    Ok(())
                })?;
            } else if let Some(approved) = records::consent_approved(core.model(), ask) {
                if approved && let Some(answer) = wait.answer.take() {
                    let _ = answer.try_send(ask);
                }
                self.waiting = Some(wait);
            } else if let Some(socket) = wait.socket.upgrade() {
                // The window or its permission is gone. Wake a read waiting for Confirm; the last reply can still leave.
                let _ = rustix::net::shutdown(socket.as_fd(), rustix::net::Shutdown::Read);
            }
        }
        if self.worker.as_ref().is_some_and(|(_, job)| !matches!(job.done.try_recv(), Err(mpsc::TryRecvError::Empty))) {
            self.worker.take().unwrap().1.end();
        }
        let Ok((here, on, job)) = core.try_unit(|cx| {
            let job = if let Some((attempt, running)) = &self.worker {
                if !records::ssh_running(cx.model, *attempt) {
                    running.cancel();
                }
                None
            } else {
                records::take_ssh(cx)
            };
            Ok((cx.model.engine.machine(), records::is_reachable(cx.model), job))
        })?
        else {
            return Ok(());
        };
        self.startup(core, on);
        if let Some(job) = job {
            let handle = PairHandle { key: job.key.clone(), attempt: job.attempt };
            if let Some(edge) = self.edge.clone() {
                let local = Identity { machine: here, key: PublicKey(edge.public()) };
                self.launch_job(edge, local, job, PathBuf::from("ssh"));
            }
            if self.worker.is_none() {
                let _ = core.try_unit(|cx| records::ssh_stopped(cx, &handle, MachineState::Offline, "Cannot start SSH pairing. Choose Repair to try again."))?;
                self.writer.wake.wake();
            }
        }
        Ok(())
    }
    fn launch_job(&mut self, edge: Arc<dyn Edge>, local: Identity, job: PendingPair, program: PathBuf) {
        let writer = self.writer.clone();
        let attempt = job.attempt;
        if let Ok(task) = Job::start("machine SSH", writer.wake.clone(), move |stop| run_job(&writer, edge.as_ref(), local, job, stop, &program)) {
            self.worker = Some((attempt, task));
        }
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Wake jobs waiting on a writer reply as well as those blocked in a socket or child process.
        drop(self.units.take());
        if let Some(job) = &self.configuring {
            job.cancel();
        }
        if let Some((_, job)) = &self.worker {
            job.cancel();
        }
        if let Some(listener) = self.listener.take() {
            listener.wake.wake();
            let _ = listener.thread.join();
        }
        if let Some((_, job)) = self.worker.take() {
            job.end();
        }
        if let Some(job) = self.configuring.take() {
            job.end();
        }
    }
}

fn run_job(writer: &Writer, edge: &dyn Edge, local: Identity, job: PendingPair, stop: Arc<AtomicBool>, program: &Path) {
    let pin = job.bound_peer().map(|(machine, key)| Identity { machine, key });
    let mut hub = Attempt { writer: writer.clone(), handle: PairHandle { key: job.key, attempt: job.attempt }, committed: None };
    let result = (|| {
        hub.current()?;
        let target = job.how.target().ok_or(Failure::Target)?;
        let mut ssh = Ssh::open(program, target.as_str())?;
        ssh.stop_with(stop.clone());
        pair(&mut ssh, &mut hub, local, pin, edge, |target| Package::release(target, &|| stop.load(Ordering::Acquire)))
    })();
    let handle = hub.handle;
    if let Some(rev) = hub.committed {
        let _ = writer.unit(move |cx| records::ssh_finished(cx, &handle, rev, result.err().map(Failure::problem)));
    } else if let Err(why) = result {
        let (state, problem) = why.problem();
        let original = handle.clone();
        if writer.unit(move |cx| records::ssh_stopped(cx, &handle, state, problem)).is_err() && state == MachineState::NeedsLogin {
            let _ = writer.unit(move |cx| records::ssh_stopped(cx, &original, MachineState::Refused, "Open a local shell to log in, then choose Repair."));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{io::tests::core, launch::system::Manager};
    use deckhand_os::wake;
    use std::{fs, os::unix::fs::PermissionsExt};

    struct Local;
    impl Edge for Local {
        fn public(&self) -> [u8; 32] {
            [2; 32]
        }
        fn addresses(&self) -> Vec<SocketAddr> {
            Vec::new()
        }
        fn direct(&self, _: Identity, _: &[SocketAddr], _: Instant, _: &dyn Fn() -> bool) -> bool {
            true
        }
    }
    fn desk() -> (tempfile::TempDir, Core, Service, wake::Wakes) {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path();
        fs::set_permissions(data, fs::Permissions::from_mode(0o700)).unwrap();
        places::Cores::of(data).make().unwrap();
        places::prepare_run(data).unwrap();
        let system = System { manager: Manager::Launchd { launchctl: data.join("no-manager") }, account: None, ..System::here() };
        let (wake, wakes) = wake::pair().unwrap();
        let mut core = core(data);
        core.learns(|setup| {
            setup.managed = true;
            setup.runs_without_login = false;
        });
        let service = Service::new(system, data, data, wake, Some(Arc::new(Local)));
        (tmp, core, service, wakes)
    }
    fn run_one(service: &Service, core: &mut Core) {
        let unit = service.units.as_ref().unwrap().recv_timeout(Duration::from_secs(1)).unwrap();
        unit(core, &mut None).unwrap();
    }
    fn offer(peer: Identity) -> Offer {
        let offer = PairOffer {
            initiator_machine: MachineId([1; 8]),
            initiator_key: PublicKey([1; 32]),
            initiator_attempt: 1,
            initiator_name: Line::cleaned("local"),
            initiator_addresses: vec![],
            initiator_os: Line::cleaned("linux"),
            initiator_arch: Line::cleaned("x86_64"),
            initiator_version: None,
            initiator_managed: true,
            initiator_runs_without_login: Some(true),
        };
        Offer { peer, protocol: PROTOCOL, offer, repair: false }
    }
    // A signed window over a synthetic link. The host running the test need not be a Mac.
    fn window(core: &mut Core) -> impl FnMut(&mut Core, deckhand_protocol::command::Command) + use<> {
        use deckhand_core::engine::{
            Event,
            io::{LinkId, Peer, ProcessId, Signed},
            tokens,
        };
        use deckhand_protocol::{
            hello::{Client, ClientRun, Hello, WindowHello, write_hello},
            id::{ClientId, RequestId},
            message::{ClientMessage, Request, write},
            text::Secret,
        };
        let token = Secret::new(["test", "window"].concat());
        core.learns(|s| {
            s.os = Line::cleaned("macos");
            s.window = tokens::hash(&token);
        });
        let link = LinkId(1);
        core.turn(Event::Opened { link, peer: Peer::Program { line: vec![ProcessId { pid: 10, started: 1 }], ours: Some(Signed { version: None }) } }).unwrap();
        let hello = Hello { protocol: PROTOCOL, version: None, client: Client::Window(WindowHello { token }), run: Some(ClientRun { id: ClientId(7), received: 0.into() }) };
        core.turn(Event::Said { link, bytes: write_hello(&hello) }).unwrap();
        assert_eq!(core.model().engine.window(), Some(link));
        let mut seq = 0u64;
        move |core, command| {
            seq += 1;
            let id = RequestId { epoch: core.model().engine.epoch(), client: 7, seq: seq.into() };
            core.turn(Event::Said { link, bytes: write(&ClientMessage::Command(Request { id, command })) }).unwrap();
        }
    }

    fn questions(core: &Core) -> Vec<deckhand_protocol::command::desk::ConfirmAccept> {
        use deckhand_core::views::{See, build};
        use deckhand_protocol::{
            caller::Caller,
            command::desk::ConfirmAccept,
            view::{Asked, ViewName},
        };
        let see = See { model: core.model(), who: &Caller::UserHere {}, client: None };
        build(&see, &[ViewName::Confirmations])
            .confirmations
            .unwrap()
            .0
            .into_values()
            .map(|q| {
                let Asked::Confirm(it) = q.asked else { panic!() };
                ConfirmAccept { ask: q.ask, token: it.token.unwrap() }
            })
            .collect()
    }

    #[test]
    fn only_missing_ssh_provenance_can_fall_back_and_only_on_a_mac() {
        use Decision::*;
        for bad in [NoPeer, OtherUser, Changed, NotExec, NoCode, BadSignature, WrongIdentity, WrongSigner, NoRuntime, Debuggable] {
            for (peer, signature) in [(bad, Allow), (Allow, bad)] {
                assert_eq!(origin(peer, || signature, true, || panic!("invalid peer")), None);
            }
        }
        for mac in [false, true] {
            assert_eq!(origin(Allow, || Allow, mac, || true), Some(Origin::Verified));
            assert_eq!(origin(Allow, || Allow, mac, || false), mac.then_some(Origin::Window));
        }
    }

    #[test]
    fn unverified_login_cannot_use_first_install_a_disabled_receiver_or_a_missing_window() {
        use deckhand_protocol::command::desk::{MachineSetEnabled, MachineSetReachable};
        let (_tmp, mut core, mut service, wakes) = desk();
        service.prepare(&mut core).unwrap();
        let own = Identity { machine: core.model().engine.machine(), key: PublicKey(Local.public()) };
        let mut refuse = |core: &mut Core| {
            let reachable = records::is_reachable(core.model());
            service.requested = Some(reachable);
            let (server, client) = sock::pair().unwrap();
            let writer = service.writer.clone();
            let responder = thread::spawn(move || {
                let mut initial = true;
                respond(&writer, &Local, own, server, Origin::Window, &mut initial, Arc::new(AtomicBool::new(false))).unwrap();
                assert!(initial, "only a verified login may spend first-install eligibility");
            });
            let mut app = BufReader::new(ssh::Session::new(client, 2));
            assert_eq!(receive::<Identity>(&mut app).unwrap(), own);
            let request = offer(own);
            let hub = request.offer.initiator_machine;
            send(app.get_mut(), &request).unwrap();
            wait(&wakes);
            service.poll(core).unwrap();
            assert!(questions(core).is_empty());
            assert!(receive::<Option<Accepted>>(&mut app).unwrap().is_none());
            responder.join().unwrap();
            wakes.clear();
            assert_eq!(records::is_reachable(core.model()), reachable);
            assert!(records::pending_handle_of(core.model(), hub).is_none() && records::record_of(core.model(), hub).is_none());
        };
        assert!(records::may_pair_here(core.model(), true));
        refuse(&mut core); // A fresh Linux account, eligible only over verified SSH.
        let mut say = window(&mut core);
        refuse(&mut core); // A Mac with the window but reachability off.
        say(&mut core, MachineSetReachable { on: true }.into());
        let yes = questions(&core).pop().unwrap();
        say(&mut core, yes.into());
        say(&mut core, MachineSetEnabled { on: false }.into());
        assert!(records::is_reachable(core.model()) && !records::is_enabled(core.model()));
        refuse(&mut core);
        say(&mut core, MachineSetEnabled { on: true }.into());
        core.turn(deckhand_core::engine::Event::Closed { link: core.model().engine.window().unwrap(), by_them: true }).unwrap();
        assert!(records::may_pair_here(core.model(), false) && core.model().engine.window().is_none());
        refuse(&mut core);
    }

    #[test]
    fn unverified_login_waits_for_the_receiving_window_and_the_live_exchange() {
        use deckhand_protocol::command::desk::{ConfirmCancel, MachineSetReachable};
        for cut in ["cancel", "disconnect", "window_lost", "complete"] {
            let (_tmp, mut core, mut service, wakes) = desk();
            let mut say = window(&mut core);
            say(&mut core, MachineSetReachable { on: true }.into());
            let yes = questions(&core).pop().unwrap();
            say(&mut core, yes.into());
            assert!(records::is_reachable(core.model()));
            service.prepare(&mut core).unwrap();
            service.requested = Some(true);
            let own = Identity { machine: core.model().engine.machine(), key: PublicKey(Local.public()) };
            let hub = Identity { machine: MachineId([1; 8]), key: PublicKey([1; 32]) };
            let (server, client) = sock::pair().unwrap();
            let writer = service.writer.clone();
            let responder = thread::spawn(move || respond(&writer, &Local, own, server, Origin::Window, &mut false, Arc::new(AtomicBool::new(false))));
            let (a, b) = sock::pair().unwrap();
            let helper = thread::spawn(move || relay(client, ssh::Session::new(a.try_clone().unwrap(), 2), ssh::Session::new(a, 2)));
            let mut app = BufReader::new(ssh::Session::new(b, 2));
            assert_eq!(receive::<Identity>(&mut app).unwrap(), own);
            send(app.get_mut(), &offer(own)).unwrap();
            wait(&wakes);
            service.poll(&mut core).unwrap();
            let yes = questions(&core).pop().expect("an unverified login must ask here before accepting the offer");
            assert!(records::pending_handle_of(core.model(), hub.machine).is_none());
            if cut == "cancel" {
                say(&mut core, ConfirmCancel { ask: yes.ask }.into());
                service.poll(&mut core).unwrap();
                assert!(receive::<Option<Accepted>>(&mut app).unwrap().is_none());
            } else if cut == "disconnect" {
                drop(app);
            } else {
                say(&mut core, yes.into());
                service.poll(&mut core).unwrap();
                wait(&wakes);
                service.poll(&mut core).unwrap();
                let commit = receive::<Option<Accepted>>(&mut app).unwrap().unwrap().commit;
                assert!(records::lets_in(core.model(), hub.machine).is_err());
                send(app.get_mut(), &Confirm { peer: own, hub, attempt: commit.responder_attempt, revision: commit.responder_removal_rev }).unwrap();
                wait(&wakes);
                if cut == "window_lost" {
                    core.turn(deckhand_core::engine::Event::Closed { link: core.model().engine.window().unwrap(), by_them: true }).unwrap();
                }
                service.poll(&mut core).unwrap();
                assert_eq!(receive::<bool>(&mut app).unwrap(), cut == "complete");
            }
            let _ = helper.join().unwrap();
            let _ = responder.join().unwrap();
            service.poll(&mut core).unwrap();
            assert!(questions(&core).is_empty());
            assert_eq!(records::lets_in(core.model(), hub.machine).is_ok(), cut == "complete", "{cut}");
        }
    }
    #[test]
    fn a_cut_before_confirmation_leaves_the_receiver_off() {
        let (_tmp, mut core, service, _wakes) = desk();
        let own = core.try_unit(|cx| Ok(Identity { machine: cx.model.engine.machine(), key: PublicKey(Local.public()) })).unwrap().unwrap();
        let (a, b) = sock::pair().unwrap();
        let writer = service.writer.clone();
        let result = thread::spawn(move || respond(&writer, &Local, own, a, Origin::Verified, &mut true, Arc::new(AtomicBool::new(false))));
        let mut app = BufReader::new(ssh::Session::new(b, 1));
        let id = receive::<Identity>(&mut app).unwrap();
        send(app.get_mut(), &offer(id)).unwrap();
        run_one(&service, &mut core);
        assert!(receive::<Option<Accepted>>(&mut app).unwrap().is_some());
        drop(app);
        assert!(result.join().unwrap().is_err());
        assert!(!core.try_unit(|cx| Ok(records::is_reachable(cx.model))).unwrap().unwrap());
    }
    #[test]
    fn a_blocked_listener_does_not_rewrite_its_identity_on_every_event() {
        let (tmp, mut core, mut service, _wakes) = desk();
        let path = places::run_v2(tmp.path()).join(SOCKET);
        write_atomic(&path, b"foreign", 0o600, Lasts::Crash).unwrap();
        service.poll(&mut core).unwrap();
        let public = places::data_v2(tmp.path()).join("machine.public");
        let was = fs::File::open(&public).unwrap();
        service.poll(&mut core).unwrap();
        assert_eq!(was.metadata().unwrap().ino(), public.metadata().unwrap().ino());
        assert_eq!(fs::read(&path).unwrap(), b"foreign");
    }
    #[test]
    fn a_cold_socket_can_appear_late_and_transient_accept_errors_are_not_fatal() {
        let (tmp, mut core, mut service, _wakes) = desk();
        let path = places::run_v2(tmp.path()).join(SOCKET);
        assert_eq!(connect_pair(|| sock::connect(&path), Instant::now()).unwrap_err(), Failure::Offline);
        let socket = connect_pair(
            || {
                let result = sock::connect(&path);
                if result.is_err() {
                    service.prepare(&mut core).unwrap();
                }
                result
            },
            Instant::now() + Duration::from_secs(1),
        )
        .unwrap();
        let mut errors = [io::ErrorKind::Interrupted, io::ErrorKind::ConnectionAborted, io::ErrorKind::WouldBlock].into_iter();
        assert!(accept_next(&service.stop, || Err(errors.next().unwrap().into())).unwrap().is_none());
        assert!(errors.next().is_none());
        // This test process isn't an installed pair-hub. It gets no pairing response.
        assert_eq!(receive::<Identity>(&mut BufReader::new(ssh::Session::new(socket, 1))).unwrap_err(), Failure::Invalid);
        assert_eq!(pair_hub(tmp.path(), tmp.path()), Err(Failure::Package));
        drop(service);
        assert!(!path.exists());
    }

    #[test]
    fn only_a_matching_confirmation_through_the_relay_can_grant_access() {
        let (_tmp, mut core, service, _wakes) = desk();
        let own = core.try_unit(|cx| Ok(Identity { machine: cx.model.engine.machine(), key: PublicKey(Local.public()) })).unwrap().unwrap();
        let hub = Identity { machine: MachineId([1; 8]), key: PublicKey([1; 32]) };
        for (initial, correct) in [(true, false), (false, true), (true, true)] {
            let (server, client) = sock::pair().unwrap();
            let writer = service.writer.clone();
            let responder = thread::spawn(move || {
                let mut once = initial;
                let result = respond(&writer, &Local, own, server, Origin::Verified, &mut once, Arc::new(AtomicBool::new(false)));
                assert!(!once);
                result
            });
            let (a, b) = sock::pair().unwrap();
            let helper = thread::spawn(move || relay(client, ssh::Session::new(a.try_clone().unwrap(), 2), ssh::Session::new(a, 2)));
            let mut app = BufReader::new(ssh::Session::new(b, 2));
            assert_eq!(receive::<Identity>(&mut app).unwrap(), own);
            let message = offer(own);
            let mut claim = serde_json::to_value(&message).unwrap();
            claim["first_install"] = true.into();
            assert!(serde_json::from_value::<Offer>(claim).is_err());
            send(app.get_mut(), &message).unwrap();
            run_one(&service, &mut core);
            let answer = receive::<Option<Accepted>>(&mut app).unwrap();
            assert_eq!(answer.is_some(), initial);
            assert!(!core.try_unit(|cx| Ok(records::is_reachable(cx.model))).unwrap().unwrap());
            if let Some(Accepted { commit, .. }) = answer {
                send(app.get_mut(), &Confirm { peer: own, hub, attempt: commit.responder_attempt + u64::from(!correct), revision: commit.responder_removal_rev }).unwrap();
                if correct {
                    run_one(&service, &mut core);
                    assert!(receive::<bool>(&mut app).unwrap());
                }
            }
            assert_eq!(responder.join().unwrap().is_ok(), correct);
            assert_eq!(helper.join().unwrap().is_ok(), correct);
            assert_eq!(core.try_unit(|cx| Ok(records::lets_in(cx.model, hub.machine).is_ok())).unwrap().unwrap(), initial && correct);
        }
    }

    fn wait(wakes: &wake::Wakes) {
        let want = poll::Want { name: (), fd: wakes.as_fd(), read: true, write: false };
        assert!(!poll::wait(&[want], Some(Duration::from_secs(2))).unwrap().is_empty());
        wakes.clear();
    }
    #[test]
    fn cancellation_and_shutdown_reap_a_blocked_ssh_child() {
        use deckhand_core::engine::Handle;
        use deckhand_protocol::command::desk::{MachinePair, MachineRepair};
        for cancel in [true, false] {
            let (tmp, mut core, mut service, wakes) = desk();
            service.prepare(&mut core).unwrap();
            let peer = Identity { machine: MachineId([1; 8]), key: PublicKey([1; 32]) };
            let program = tmp.path().join("ssh");
            let script = format!(
                r#"#!/bin/sh
echo $$ > "${{0%/*}}/child"
echo 'deckhand Linux x86_64'
echo '{}'
echo installed
read -r launch
read -r waiting
"#,
                serde_json::to_string(&peer).unwrap()
            );
            write_atomic(&program, script.as_bytes(), 0o700, Lasts::Crash).unwrap();
            core.try_unit(|cx| MachinePair { target: Line::cleaned("example.invalid"), name: None }.run(cx).map(drop)).unwrap().unwrap();
            let job = core.try_unit(|cx| Ok(records::take_ssh(cx).unwrap())).unwrap().unwrap();
            let local = Identity { machine: job.key.local, key: PublicKey(Local.public()) };
            service.launch_job(Arc::new(Local), local, job, program);
            run_one(&service, &mut core); // worker checks that the request hasn't been cancelled
            run_one(&service, &mut core); // binds the actual peer
            run_one(&service, &mut core); // checks again before launch
            let pid = rustix::process::Pid::from_raw(fs::read_to_string(tmp.path().join("child")).unwrap().trim().parse().unwrap()).unwrap();
            assert!(process::born(pid).is_some());
            if cancel {
                core.try_unit(|cx| MachineRepair { machine: peer.machine, cancel: Some(true) }.run(cx).map(drop)).unwrap().unwrap();
                for _ in 0..6 {
                    service.poll(&mut core).unwrap();
                    if service.worker.is_none() {
                        break;
                    }
                    wait(&wakes);
                }
                assert!(service.worker.is_none() && process::born(pid).is_none());
            }
            drop(service);
            assert!(process::born(pid).is_none());
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn first_store_and_startup_are_decided_on_the_receiving_account() {
        use crate::io::store::Store;
        use crate::launch::systemd;
        use deckhand_core::engine::io::Storage;
        use deckhand_files::programs;
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let places::Folders { data, run } = places::folders(home).unwrap();
        let manager = home.join("manager");
        write_atomic(&manager, b"#!/bin/sh\necho Linger=yes\n", 0o700, Lasts::Crash).unwrap();
        let system = System {
            account: Some(places::Account { home: home.into(), name: "test".into(), shell: "/bin/sh".into() }),
            manager: Manager::Systemd { systemctl: manager.clone(), loginctl: manager, systemd_run: home.join("none") },
            ..System::here()
        };
        let cores = places::Cores::of(&data);
        cores.make().unwrap();
        let current = "1-000000000000";
        let choice = programs::links(cores.folder(), places::CHOICE, &[("current", format!("../{current}"))]).unwrap();
        programs::switch(&cores.folder().join(places::CHOSEN), choice.as_ref()).unwrap();
        let fresh = || new_install(&system, &data, &run, Some(current));
        assert!(fresh());
        assert!(!new_install(&system, &data, home, Some(current)) && !new_install(&system, &data, &run, None));
        assert!(!Local.created_identity());
        let (wake, wakes) = wake::pair().unwrap();
        let mut service = Service::new(system.clone(), &data, &run, wake, None);
        let mut found = Store::of(&data).load().unwrap();
        assert!(!fresh());
        service.first_store(&found);
        assert!(service.initial);
        found.marked = Marked::Unknown;
        service.first_store(&found);
        assert!(!service.initial);
        found.marked = Marked::Nothing;
        found.revision = 1;
        service.first_store(&found);
        assert!(!service.initial);
        let mut core = core(&data);
        core.learns(|setup| setup.runs_without_login = false);
        let unit = systemd::unit_path(&system, home);
        fs::create_dir_all(unit.parent().unwrap()).unwrap();
        write_atomic(&unit, systemd::text_for(&run, &data).unwrap().as_bytes(), 0o644, Lasts::Crash).unwrap();
        for on in [true, false] {
            service.startup(&mut core, on);
            wait(&wakes);
            service.startup(&mut core, on);
            assert_eq!(core.try_unit(|cx| Ok(cx.model.engine.setup().runs_without_login)).unwrap().unwrap(), on);
            assert_eq!(fs::read_to_string(&unit).unwrap().contains("[Install]"), on);
        }
    }
    #[test]
    fn cancelling_after_commit_stops_the_pinned_dial() {
        use deckhand_core::engine::Handle;
        use deckhand_protocol::command::desk::{MachinePair, MachineRepair};
        struct Dial {
            peer: Identity,
            began: AtomicBool,
            cancelled: AtomicBool,
            wake: Waker,
        }
        impl Edge for Dial {
            fn public(&self) -> [u8; 32] {
                Local.public()
            }
            fn addresses(&self) -> Vec<SocketAddr> {
                vec![]
            }
            fn direct(&self, peer: Identity, _: &[SocketAddr], until: Instant, stop: &dyn Fn() -> bool) -> bool {
                assert_eq!(peer, self.peer);
                assert!(until > Instant::now() && until <= Instant::now() + Duration::from_secs(15));
                self.began.store(true, Ordering::Release);
                self.wake.wake();
                let end = Instant::now() + Duration::from_secs(2);
                while !stop() && Instant::now() < end {
                    thread::park_timeout(Duration::from_millis(5));
                }
                self.cancelled.store(stop(), Ordering::Release);
                false
            }
        }
        let (tmp, mut core, mut service, wakes) = desk();
        service.prepare(&mut core).unwrap();
        core.try_unit(|cx| MachinePair { target: Line::cleaned("example.invalid"), name: None }.run(cx).map(drop)).unwrap().unwrap();
        let job = core.try_unit(|cx| Ok(records::take_ssh(cx).unwrap())).unwrap().unwrap();
        let (_other, mut there, _, _) = desk();
        let peer = there.try_unit(|cx| Ok(Identity { machine: cx.model.engine.machine(), key: PublicKey([1; 32]) })).unwrap().unwrap();
        let local = Identity { machine: job.key.local, key: PublicKey(Local.public()) };
        let mut remote = offer(peer).offer;
        remote.initiator_attempt = job.attempt;
        remote.initiator_machine = local.machine;
        remote.initiator_key = local.key;
        let (_, commit) = there.try_unit(|cx| records::accept_pair_offer(cx, remote, peer.key, &[])).unwrap().unwrap();
        let dial = Arc::new(Dial { peer, began: AtomicBool::new(false), cancelled: AtomicBool::new(false), wake: service.writer.wake.clone() });
        let program = tmp.path().join("ssh");
        let script = format!(
            r#"#!/bin/sh
echo 'deckhand Linux x86_64'
echo '{id}'
echo installed
read -r launch
echo '{id}'
read -r offer
echo '{}'
read -r confirm
echo true
"#,
            serde_json::to_string(&Accepted { protocol: PROTOCOL, commit }).unwrap(),
            id = serde_json::to_string(&peer).unwrap()
        );
        write_atomic(&program, script.as_bytes(), 0o700, Lasts::Crash).unwrap();
        service.launch_job(dial.clone(), local, job, program);
        for _ in 0..16 {
            wait(&wakes);
            service.poll(&mut core).unwrap();
            if dial.began.load(Ordering::Acquire) {
                break;
            }
        }
        assert!(dial.began.load(Ordering::Acquire));
        core.try_unit(|cx| MachineRepair { machine: peer.machine, cancel: Some(true) }.run(cx).map(drop)).unwrap().unwrap();
        service.poll(&mut core).unwrap();
        for _ in 0..6 {
            if service.worker.is_none() {
                break;
            }
            wait(&wakes);
            service.poll(&mut core).unwrap();
        }
        assert!(service.worker.is_none() && dial.cancelled.load(Ordering::Acquire));
        assert!(core.try_unit(|cx| Ok(records::record_of(cx.model, peer.machine).is_some())).unwrap().unwrap());
    }
}
