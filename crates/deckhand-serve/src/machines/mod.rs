//! SSH pairs two identities. The writer is the only owner of trust; a worker only sees public data and committed replies.

pub mod install;
pub mod reach;
pub mod ssh;

use crate::launch::system::System;
use deckhand_core::{
    engine::{Broken, Core, Cx},
    machines::{self as records, PairCommit, PairHandle, PairOffer, PendingPair, PublicKey},
};
use deckhand_files::write::{Lasts, write_atomic};
use deckhand_os::{fd, places, process, sock, wake::Waker};
use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    id::MachineId,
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
        fd::{AsRawFd, OwnedFd},
        unix::fs::MetadataExt,
    },
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::Duration,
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
    fn addresses(&self) -> Vec<SocketAddr>;
    fn direct(&self, peer: Identity, addresses: &[SocketAddr]) -> bool;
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
    first_install: bool,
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
    let accepted: Option<Accepted> = ssh.exchange(&Offer { peer, protocol: PROTOCOL, offer, first_install: probe.identity.is_none(), repair: pin.is_some() })?;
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
    if !edge.direct(peer, &addresses) {
        return Err(Failure::Direct);
    }
    Ok(())
}

// A bounded mailbox to the one writer. Results leave only after try_unit has committed, including on the responder.
type Unit = Box<dyn FnOnce(&mut Core) -> Result<(), Broken> + Send>;
#[derive(Clone)]
struct Writer {
    send: SyncSender<Unit>,
    wake: Waker,
}
impl Writer {
    fn unit<T: Send + 'static>(&self, run: impl FnOnce(&mut Cx<'_>) -> Result<T, Refusal> + Send + 'static) -> Result<T, Failure> {
        let (reply, recv) = mpsc::sync_channel(1);
        self.send
            .try_send(Box::new(move |core| {
                let value = core.try_unit(run)?;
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
            if records::is_enabled(cx.model)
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
fn respond(writer: &Writer, edge: &dyn Edge, own: Identity, socket: OwnedFd) -> Result<(), Failure> {
    let mut input = BufReader::new(ssh::Session::new(socket, 45));
    send(input.get_mut(), &own)?;
    let Offer { peer, protocol, offer, first_install, repair } = receive(&mut input)?;
    let hub = Identity { machine: offer.initiator_machine, key: offer.initiator_key };
    if peer != own || hub.key == own.key || hub.machine == own.machine || hub.key.0 == [0; 32] || offer.initiator_attempt == 0 || PROTOCOL.agree(protocol).is_err() {
        return Err(Failure::Identity);
    }
    endpoints(&offer.initiator_addresses)?;
    let addresses = lines(edge);
    let reply = writer.unit(move |cx| {
        if first_install && !records::is_reachable(cx.model) {
            records::accept_first_install(cx)?;
        }
        if !records::is_reachable(cx.model)
            || (repair && records::removal_rev_of(cx.model, hub.machine) > 0 && records::record_of(cx.model, hub.machine).is_none() && records::pending_handle_of(cx.model, hub.machine).is_none())
        {
            return Err(Refusal::new(ErrorCode::NotAccepting, "This machine does not accept this pairing."));
        }
        records::accept_pair_offer(cx, offer, own.key, &addresses)
    });
    let Ok((handle, commit)) = reply else { return send(input.get_mut(), &None::<Accepted>) };
    let revision = commit.responder_removal_rev;
    send(input.get_mut(), &Some(Accepted { protocol: PROTOCOL, commit }))?;
    let confirm: Confirm = receive(&mut input)?;
    if confirm.peer != own || confirm.hub != hub || confirm.attempt != handle.attempt || confirm.revision != revision {
        return Err(Failure::Identity);
    }
    let done = writer
        .unit(move |cx| {
            if !records::is_reachable(cx.model) {
                return Err(Refusal::new(ErrorCode::NotAccepting, "This machine no longer accepts connections."));
            }
            records::commit_pair_remote(cx, &handle, revision)
        })
        .is_ok();
    send(input.get_mut(), &done)
}

const SOCKET: &str = "pair.sock";
/// A local program cannot promote itself to hub. Verify the SSH daemon in the kernel's process chain, not a variable or argv.
fn from_ssh(socket: &OwnedFd) -> bool {
    let (peer, token) = peer_read_token(socket.as_raw_fd());
    if peer_allowed(own_uid(), peer) != Decision::Allow || !NotForked::proof().is_some_and(|proof| check_peer(&proof, &token, CORE_IDS).0 == Decision::Allow) {
        return false;
    }
    let Some(pid) = rustix::process::Pid::from_raw(peer.pid) else { return false };
    let daemons = ["/usr/sbin/sshd", "/usr/libexec/sshd-session", "/usr/lib/openssh/sshd-session", "/usr/lib/ssh/sshd-session"];
    let trusted: Vec<_> = daemons.iter().filter_map(|path| std::fs::metadata(path).ok()).filter(|m| m.uid() == 0 && m.mode() & 0o022 == 0).map(|m| (m.dev(), m.ino())).collect();
    process::line(pid).into_iter().skip(1).any(|(parent, born)| process::program(parent).is_some_and(|id| trusted.contains(&id)) && process::born(parent) == Some(born))
}

/// `pair-hub`: only these two messages, not a general client, and no token on the command line.
pub fn pair_hub(run: &Path, data: &Path) -> Result<(), Failure> {
    if crate::versions::that_is_this(data).is_none() {
        return Err(Failure::Package);
    }
    let socket = sock::connect(&places::run_v2(run).join(SOCKET))?;
    let mut remote = BufReader::new(ssh::Session::new(socket, 45));
    let (mut input, mut out) = (io::stdin().lock(), io::stdout().lock());
    send(&mut out, &receive::<Identity>(&mut remote)?)?;
    send(remote.get_mut(), &receive::<Offer>(&mut input)?)?;
    let answer = receive::<Option<Accepted>>(&mut remote)?;
    send(&mut out, &answer)?;
    if answer.is_none() {
        return Ok(());
    }
    send(remote.get_mut(), &receive::<Confirm>(&mut input)?)?;
    send(&mut out, &receive::<bool>(&mut remote)?)
}

/// Owned by a serving core. A test or another service manager supplies its own account, folders and programs.
pub struct Service {
    system: System,
    data: PathBuf,
    run: PathBuf,
    edge: Option<Arc<dyn Edge>>,
    writer: Writer,
    units: Receiver<Unit>,
    requested: Option<bool>,
    configuring: Option<Receiver<reach::Reach>>,
    worker: Option<Receiver<()>>,
    listener: Option<crate::link::SocketName>,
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
            units,
            requested: None,
            configuring: None,
            worker: None,
            listener: None,
            stop: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Listen only in the private runtime folder. On restart an old socket isn't evidence of a live listener.
    fn listen(&mut self, own: Identity, edge: Arc<dyn Edge>) -> Result<(), Failure> {
        let path = places::run_v2(&self.run).join(SOCKET);
        let mut public = serde_json::to_vec(&own).map_err(|_| Failure::Invalid)?;
        public.push(b'\n');
        write_atomic(&places::data_v2(&self.data).join("machine.public"), &public, 0o600, Lasts::Crash).map_err(|_| Failure::Identity)?;
        let (listener, name) = crate::link::pairing_socket(&path).map_err(|_| Failure::Offline)?;
        fd::may_wait(&listener)?;
        let (writer, stop) = (self.writer.clone(), self.stop.clone());
        thread::Builder::new().name("pair-hub".into()).spawn(move || {
            while let Ok(socket) = sock::accept(&listener) {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                if from_ssh(&socket) {
                    let _ = respond(&writer, edge.as_ref(), own, socket);
                }
            }
        })?;
        self.listener = Some(name);
        Ok(())
    }

    fn startup(&mut self, core: &mut Core, on: bool) {
        if let Some(rx) = &self.configuring {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return,
                Ok(status) if on => {
                    if let Some(why) = status.warning() {
                        core.note(why);
                    }
                }
                _ => {}
            }
            self.configuring = None;
        }
        if self.requested == Some(on) {
            return;
        }
        self.requested = Some(on);
        let (system, data, wake) = (self.system.clone(), self.data.clone(), self.writer.wake.clone());
        let (tx, rx) = mpsc::sync_channel(1);
        self.configuring = Some(rx);
        let _ = thread::Builder::new().name("machine startup".into()).spawn(move || {
            let _ = tx.send(reach::configure(&system, &data, on));
            wake.wake();
        });
    }

    /// Takes at most one pairing at a time. No SSH or service manager is ever waited for by the writer.
    pub fn poll(&mut self, core: &mut Core) -> Result<(), Broken> {
        for work in self.units.try_iter().take(8) {
            work(core)?;
        }
        if self.worker.as_ref().is_some_and(|rx| !matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty))) {
            self.worker = None;
        }
        let Ok((here, on, job)) = core.try_unit(|cx| {
            if self.listener.is_none()
                && let Some(edge) = &self.edge
            {
                records::set_local_public_key(cx, PublicKey(edge.public()));
            }
            let job = if self.worker.is_none() { records::take_ssh(cx) } else { None };
            Ok((cx.model.engine.machine(), records::is_reachable(cx.model), job))
        })?
        else {
            return Ok(());
        };
        self.startup(core, on);
        let Some(edge) = self.edge.clone() else {
            if let Some(job) = job {
                let handle = PairHandle { key: job.key, attempt: job.attempt };
                let _ = core.try_unit(|cx| records::ssh_stopped(cx, &handle, MachineState::Offline, "The machine identity is not available. Choose Repair to try again."))?;
            }
            return Ok(());
        };
        let local = Identity { machine: here, key: PublicKey(edge.public()) };
        if self.listener.is_none() && self.listen(local, edge.clone()).is_err() {
            core.note("Deckhand could not open the private pairing socket.");
        }
        if let Some(job) = job {
            let (tx, rx) = mpsc::sync_channel(1);
            self.worker = Some(rx);
            let (writer, stop) = (self.writer.clone(), self.stop.clone());
            let _ = thread::Builder::new().name("machine SSH".into()).spawn(move || {
                run_job(&writer, edge.as_ref(), local, job, &stop);
                let _ = tx.send(());
                writer.wake.wake();
            });
        }
        Ok(())
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if self.listener.is_some() {
            let path = places::run_v2(&self.run).join(SOCKET);
            let _ = deckhand_os::sock::connect(&path);
        }
    }
}

fn run_job(writer: &Writer, edge: &dyn Edge, local: Identity, job: PendingPair, stop: &AtomicBool) {
    let pin = job.bound_peer().map(|(machine, key)| Identity { machine, key });
    let mut hub = Attempt { writer: writer.clone(), handle: PairHandle { key: job.key, attempt: job.attempt }, committed: None };
    let result = (|| {
        hub.current()?;
        let target = job.how.target().ok_or(Failure::Target)?;
        let mut ssh = Ssh::open(Path::new("ssh"), target.as_str())?;
        pair(&mut ssh, &mut hub, local, pin, edge, |target| Package::release(target, &|| stop.load(Ordering::Acquire)))
    })();
    let handle = hub.handle;
    if let Some(rev) = hub.committed {
        let _ = writer.unit(move |cx| records::ssh_finished(cx, handle.key.peer, rev, result.err().map(Failure::problem)));
    } else if let Err(why) = result {
        let (state, problem) = why.problem();
        let original = handle.clone();
        if writer.unit(move |cx| records::ssh_stopped(cx, &handle, state, problem)).is_err() && state == MachineState::NeedsLogin {
            let _ = writer.unit(move |cx| records::ssh_stopped(cx, &original, MachineState::Refused, "Open a local shell to log in, then choose Repair."));
        }
    }
}
