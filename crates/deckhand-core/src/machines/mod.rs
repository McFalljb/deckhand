//! Other machines: paired identities, two-sided pairing commit, connection generation, resume, and `view_rev` barrier.
//!
//! **Front door for sibling pieces:**
//! - R2 (edge QUIC/TCP): `lets_in`, `record_of`, `adopt_connection`, `on_core_message`, `on_view_large`, `on_disconnect`
//! - R4 (mirror & alerts): `views_of`, `set_running_work`, `News::{Paired, Removed, Connected, Disconnected, MirrorUpdated}`
//! - R5 (pass_on / envelopes / visitors): `dispatch_on_link`, `is_current_gen`, `link_state`, `about`, `pass_on`, `agent_command`
//! - R6 (terminals): `InputStream`, `OutputStream`, `OutputTake`, `InputChunk`, `TERMINAL_CREDIT_MAX`
//! - R7 (SSH pairing & repair): `begin_pair`, `accept_pair_offer`, `commit_pair_local`, `commit_pair_remote`,
//!   `cancel_pair`, `reconcile_pending`, `complete_login`, `clean_target`, `validate_target`
//! - R8 (updates): `Record::update`, `UpdateProgress`, `set_update_progress`
//! - R9 (pages) & R10 (copy): `is_current_gen`, `link_state`, `record_of`

mod gate;
mod link;
mod pairing;
#[cfg(test)]
mod proofs;
mod record;
mod resume;
mod shown;

use std::collections::BTreeSet;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    authority::Target,
    caller::Caller,
    command::{
        Command,
        desk::{CountReply, Done, MachineConnect, MachinePair, MachineRemove, MachineRename, MachineReply, MachineSetEnabled, MachineSetReachable, SessionMarkAllRead},
    },
    error::{ErrorCode, Refusal},
    hello::Hello,
    id::{ClientId, MachineId, RequestId},
    json::Typed,
    message::{AgentRequest, ClientMessage, CoreMessage},
    policy::Reach,
    text::{Line, Text},
    view::{MachineState, ViewRev, Views},
};

pub use self::{
    gate::{FULL_RETRY_WAIT, GateAction, HELD_RESULTS_MAX, MIRROR_DELTA_BUDGET_MAX, ReleasedResult, ViewGate, sanitize_untrusted},
    link::{ConnGen, IDLE_STALE_AFTER, LinkEffects, LiveLink, RECONNECT_AFTER, STALE_AFTER, mirror_subscribe, state_for_refusal},
    pairing::{PENDING_PAIRS_MAX, PairCommit, PairKey, PairOffer, PairSide, PairStage, PendingPair, check_not_self},
    record::{
        ADDRESSES_MAX, BACKOFF_MAX, BACKOFF_MIN, Backoff, MACHINES_MAX, MachineSettings, NAME_BYTES_MAX, PairedHow, PrivateKey, PublicKey, Record, TARGET_BYTES_MAX, UP_RESET, UpdateProgress,
        clean_name, clean_os_arch, clean_target, default_name, is_known_arch, is_known_os, name_key, validate_name, validate_target, waits_for_user,
    },
    resume::{FlightState, IN_FLIGHT_MAX, INPUT_BUFFER_MAX, InFlight, InputChunk, InputStream, OutputStream, OutputTake, PeerViolation, RequestResume, ResumeEvent, TERMINAL_CREDIT_MAX},
    shown::{in_settings, in_start, workspaces},
};
use crate::{
    engine::{self, Cx, Handle, Now, Outcome, Warning, above, command::stubs},
    model::{Domain, Model, rows::state},
    sessions,
};

state! {
    pub struct Machines {
        /// Global `enabled` (default true) and `reachable` (default false) switches.
        settings: Kept<(), MachineSettings> = "machines_settings",
        /// One stored record per paired machine identity (keyed by `MachineId`, never name or address).
        records: Kept<MachineId, Record> = "machines",
        /// Two-sided pairing exchanges written down by both identities before either side trusts the other.
        pending: Kept<PairKey, PendingPair> = "machines_pending",
        /// Durable removal revision per machine id so a cancel or late login never undoes a later removal.
        removed: Kept<MachineId, u64> = "machines_removed",
        /// Live link state per paired machine, anchored to its current `ConnGen`.
        links: Live<MachineId, LiveLink>,
        /// This machine's own public key (when loaded by the edge/serve; private key stays out of views/store).
        local_key: Live<(), PublicKey>,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum News {
    Paired(MachineId),
    Removed(MachineId),
    Renamed(MachineId),
    Connected(MachineId, ConnGen),
    Disconnected(MachineId, ConnGen, MachineState),
    MirrorUpdated(MachineId, ConnGen),
    SettingsChanged { enabled: bool, reachable: bool },
}

impl Machines {
    pub(super) fn is_enabled(&self) -> bool {
        self.settings.get(&()).is_none_or(|s| s.enabled)
    }
    pub(super) fn is_reachable(&self) -> bool {
        self.settings.get(&()).is_some_and(|s| s.reachable)
    }
    fn settings_mut(&mut self) -> MachineSettings {
        self.settings.get(&()).copied().unwrap_or_default()
    }
    fn ensure_link(&mut self, machine: MachineId, client_run: ClientId) -> &mut LiveLink {
        if self.links.get(&machine).is_none() {
            self.links.insert(machine, LiveLink::new(machine, client_run));
        }
        self.links.change(&machine).expect("just inserted")
    }
}

impl Domain for Machines {
    fn start(cx: &mut Cx<'_>) {
        // Re-create offline LiveLink entries for every stored paired machine so views & timers are ready.
        let ids: Vec<MachineId> = cx.model[Machines].records.iter().map(|(id, _)| *id).collect();
        for id in ids {
            let run = alloc_client_run(cx);
            cx.model[Machines].ensure_link(id, run);
        }
    }

    fn next(model: &Model, _: Now) -> Option<Moment> {
        let state = &model[Machines];
        let enabled = state.is_enabled();
        state
            .links
            .iter()
            .filter_map(|(id, link)| {
                let rec = state.records.get(id)?;
                link.next_deadline(enabled && rec.enabled)
            })
            .min()
    }

    fn due(cx: &mut Cx<'_>) {
        let now = cx.now();
        let enabled = cx.model[Machines].is_enabled();
        let ids: Vec<MachineId> = cx.model[Machines].links.iter().map(|(id, _)| *id).collect();
        for id in ids {
            let rec_enabled = cx.model[Machines].records.get(&id).is_some_and(|r| r.enabled);
            if let Some(link) = cx.model[Machines].links.change(&id) {
                let _ = link.on_due(now.mono, now.wall, enabled && rec_enabled);
            }
        }
    }

    fn keeps_awake(model: &Model, _: Now) -> bool {
        let state = &model[Machines];
        if !state.is_enabled() {
            return false;
        }
        state.links.iter().any(|(id, link)| state.records.get(id).is_some_and(|r| r.enabled) && link.keeps_awake())
    }

    fn check(model: &Model) {
        let state = &model[Machines];
        let self_id = model.engine.machine();
        assert!(state.records.len() <= MACHINES_MAX, "too many paired machines stored");

        let mut seen_names = BTreeSet::new();
        let mut seen_keys = BTreeSet::new();
        for (id, rec) in state.records.iter() {
            rec.check(*id, self_id);
            assert!(seen_names.insert(name_key(rec.name.as_str())), "duplicate machine name (case-insensitive): {}", rec.name);
            assert!(seen_keys.insert(rec.public_key), "duplicate public key across machine records");
            if let Some(local_key) = state.local_key.get(&()) {
                assert_ne!(rec.public_key, *local_key, "local public key must never be paired with itself");
            }
        }
        pairing::check(model, &state.pending, &state.records);
        for (id, link) in state.links.iter() {
            assert_eq!(link.machine, *id, "live link machine id mismatch");
            assert!(state.records.get(id).is_some(), "live link exists for removed/unpaired machine {id}");
            link.check();
        }
    }
}

/// What it does for the engine.
pub const FOR_ENGINE: above::Machines = above::Machines { lets_in, about, pass_on, agent_command };

fn not_paired() -> Refusal {
    Refusal::new(ErrorCode::NotAccepting, "This machine isn't paired with that one.")
}

/// Whether this machine accepts an incoming connection from `machine` (the edge has pinned its key).
pub fn lets_in(model: &Model, machine: MachineId) -> Result<(), Refusal> {
    let state = &model[Machines];
    if let Some(record) = state.records.get(&machine) {
        if !state.is_reachable() {
            return Err(Refusal::new(ErrorCode::NotAccepting, "This machine doesn't allow other machines to connect."));
        }
        if !record.enabled {
            return Err(Refusal::new(ErrorCode::SwitchedOff, "Connections from this machine are turned off."));
        }
        return Ok(());
    }
    #[cfg(any(test, feature = "sim"))]
    if model[crate::probe::Probe].key_of(&machine).is_some() {
        return Ok(());
    }
    Err(not_paired())
}

/// What a command for another machine is about, as far as it is known here.
/// This side's gate decides by it before anything is passed on; R5 refines per-command metadata.
pub fn about(_: &Model, _: MachineId, command: &Command) -> Target {
    Target::new(Reach::PairedMachines, engine::command::unknown(command.name()))
}

/// Passes a command on to another machine (R5 wires full command/envelope routing on top of R3's link).
pub fn pass_on(_cx: &mut Cx<'_>, _: MachineId, _: &Command) -> Outcome<Typed> {
    #[cfg(any(test, feature = "sim"))]
    if crate::probe::stands_in(_cx.model) {
        return engine::stand_in::does(_cx, None);
    }
    Err(not_paired())
}

/// Another machine passes on what one of its agents asks (R5 wires `policy::visits` + envelopes here).
pub fn agent_command(_: &mut Cx<'_>, _: &Caller, _: &AgentRequest) -> Result<Caller, Refusal> {
    Err(not_paired())
}

// ---- Front door for R2, R4–R10, and two-core proofs/simulator

/// Sets this core's own Ed25519 public key (loaded from the 0600 key file by `deckhand-serve` or tests).
pub fn set_local_public_key(cx: &mut Cx<'_>, key: PublicKey) {
    cx.model[Machines].local_key.insert((), key);
}

/// Returns this machine's own public key if set.
pub fn local_public_key(model: &Model) -> Option<PublicKey> {
    model[Machines].local_key.get(&()).copied()
}

/// Returns the stored record for a paired machine.
pub fn record_of(model: &Model, machine: MachineId) -> Option<&Record> {
    model[Machines].records.get(&machine)
}

/// Returns whether `machines_on` is enabled.
pub fn is_enabled(model: &Model) -> bool {
    model[Machines].is_enabled()
}

/// Returns whether `reachable` (accept incoming machine links) is enabled.
pub fn is_reachable(model: &Model) -> bool {
    model[Machines].is_reachable()
}

/// Returns the current connection generation for `machine`, if paired and live.
pub fn current_gen(model: &Model, machine: MachineId) -> Option<ConnGen> {
    model[Machines].links.get(&machine).map(LiveLink::current_gen)
}

/// Checks whether `gen` is still the active connection generation for `machine`.
pub fn is_current_gen(model: &Model, machine: MachineId, conn_gen: ConnGen) -> bool {
    model[Machines].links.get(&machine).is_some_and(|l| l.is_current(conn_gen))
}

/// Returns the current `MachineState` of a paired machine.
pub fn link_state(model: &Model, machine: MachineId) -> Option<MachineState> {
    model[Machines].links.get(&machine).map(|l| l.state)
}

/// Returns the last frozen valid mirrored views for `machine`.
pub fn views_of(model: &Model, machine: MachineId) -> Option<&Views> {
    model[Machines].links.get(&machine).and_then(LiveLink::views)
}

/// Returns the durable removal revision for `machine`.
pub fn removal_rev_of(model: &Model, machine: MachineId) -> u64 {
    pairing::removal_rev(&model[Machines].removed, machine)
}

/// Records whether something of ours is currently running on `machine` (drives `Domain::keeps_awake`).
pub fn set_running_work(cx: &mut Cx<'_>, machine: MachineId, running: bool) {
    if let Some(link) = cx.model[Machines].links.change(&machine) {
        link.has_running_work = running;
    }
}

/// Updates durable update progress on `machine` (front-door hook for R8).
pub fn set_update_progress(cx: &mut Cx<'_>, machine: MachineId, progress: Option<UpdateProgress>) -> Result<(), Refusal> {
    let Some(rec) = cx.model[Machines].records.change(&machine) else {
        return Err(no_such_machine(machine));
    };
    rec.update = progress;
    Ok(())
}

/// Enables or disables one paired machine record without removing it.
pub fn set_machine_enabled(cx: &mut Cx<'_>, machine: MachineId, enabled: bool) -> Result<(), Refusal> {
    let Some(rec) = cx.model[Machines].records.change(&machine) else {
        return Err(no_such_machine(machine));
    };
    rec.enabled = enabled;
    if !enabled {
        let wall = cx.now().wall;
        if let Some(link) = cx.model[Machines].links.change(&machine) {
            link.stop_for_disabled(wall);
        }
    }
    Ok(())
}

/// Step 1 (initiator): records a pending two-sided pairing exchange keyed by `(local, peer)` before anything becomes trusted.
pub fn begin_pair_with_identity(cx: &mut Cx<'_>, peer: MachineId, peer_key: PublicKey, name: &str, how: PairedHow, addresses: &[Line]) -> Result<(PairKey, PairOffer), Refusal> {
    let self_id = cx.model.engine.machine();
    let local_key = cx.model[Machines].local_key.get(&()).copied();
    pairing::check_not_self(self_id, local_key, peer, peer_key)?;
    if !cx.model[Machines].is_enabled() {
        return Err(Refusal::new(ErrorCode::SwitchedOff, "Turn on Machines in Settings first."));
    }
    let clean = validate_name(name)?;
    let state = &cx.model[Machines];
    pairing::check_capacity(&state.records, peer)?;
    pairing::check_unique_key(&state.records, peer, peer_key)?;
    if pairing::name_taken(&state.records, &state.pending, clean.as_str(), Some(peer)) {
        return Err(Refusal::new(ErrorCode::AlreadyExists, format!("A machine is already called {clean}.")));
    }
    let key = PairKey { local: self_id, peer };
    pairing::check_pending_capacity(&state.pending, &key)?;
    let rev = pairing::removal_rev(&state.removed, peer);
    let pending = PendingPair {
        key: key.clone(),
        side: PairSide::Initiator,
        stage: PairStage::Started,
        name: clean,
        how,
        peer_key: Some(peer_key),
        addresses: pairing::clean_pair_addresses(addresses),
        os: None,
        arch: None,
        version: None,
        managed: false,
        runs_without_login: None,
        removal_rev: rev,
        created: cx.now().wall,
    };
    cx.model[Machines].pending.insert(key.clone(), pending);

    let setup = cx.model.engine.setup();
    let offer = PairOffer {
        initiator_machine: self_id,
        initiator_key: local_key.unwrap_or(PublicKey([0u8; 32])),
        initiator_name: setup.name.clone(),
        initiator_addresses: vec![],
        initiator_os: setup.os.clone(),
        initiator_arch: setup.arch.clone(),
        initiator_version: setup.version.clone(),
        initiator_managed: setup.managed,
        initiator_runs_without_login: Some(setup.runs_without_login),
    };
    Ok((key, offer))
}

/// Step 2 (responder): refuses self-pairing, writes down the pending exchange by BOTH identities BEFORE trusting,
/// and returns its [`PairCommit`]. The initiator is NOT yet trusted by `lets_in` until `commit_pair_remote` runs!
pub fn accept_pair_offer(cx: &mut Cx<'_>, offer: PairOffer, responder_key: PublicKey, responder_addresses: &[Line]) -> Result<(PairKey, PairCommit), Refusal> {
    let self_id = cx.model.engine.machine();
    let local_key = cx.model[Machines].local_key.get(&()).copied().or(Some(responder_key));
    pairing::check_not_self(self_id, local_key, offer.initiator_machine, offer.initiator_key)?;

    let state = &cx.model[Machines];
    pairing::check_capacity(&state.records, offer.initiator_machine)?;
    pairing::check_unique_key(&state.records, offer.initiator_machine, offer.initiator_key)?;
    let key = PairKey { local: self_id, peer: offer.initiator_machine };
    pairing::check_pending_capacity(&state.pending, &key)?;
    let rev = pairing::removal_rev(&state.removed, offer.initiator_machine);
    let name = pairing::pick_responder_name(&state.records, &state.pending, &offer.initiator_name, offer.initiator_machine);
    let empty = Line::new("").expect("empty");
    let (os, arch) = clean_os_arch(offer.initiator_os.as_str(), offer.initiator_arch.as_str(), &empty, &empty);

    let pending = PendingPair {
        key: key.clone(),
        side: PairSide::Responder,
        stage: PairStage::PeerCommitted,
        name,
        how: PairedHow::Direct,
        peer_key: Some(offer.initiator_key),
        addresses: pairing::clean_pair_addresses(&offer.initiator_addresses),
        os: (!os.as_str().is_empty()).then_some(os),
        arch: (!arch.as_str().is_empty()).then_some(arch),
        version: offer.initiator_version,
        managed: offer.initiator_managed,
        runs_without_login: offer.initiator_runs_without_login,
        removal_rev: rev,
        created: cx.now().wall,
    };
    cx.model[Machines].pending.insert(key.clone(), pending);

    let setup = cx.model.engine.setup();
    let commit = PairCommit {
        responder_machine: self_id,
        responder_key,
        responder_name: setup.name.clone(),
        responder_addresses: pairing::clean_pair_addresses(responder_addresses),
        responder_os: setup.os.clone(),
        responder_arch: setup.arch.clone(),
        responder_version: setup.version.clone(),
        responder_managed: setup.managed,
        responder_runs_without_login: Some(setup.runs_without_login),
        responder_removal_rev: rev,
    };
    Ok((key, commit))
}

/// Step 3 (initiator): commits the paired [`Record`] locally from a pending exchange after verifying
/// no self-pairing and no intervening removal (`removal_rev`).
pub fn commit_pair_local(cx: &mut Cx<'_>, pair_key: &PairKey, commit: PairCommit) -> Result<MachineId, Refusal> {
    let self_id = cx.model.engine.machine();
    let local_key = cx.model[Machines].local_key.get(&()).copied();
    pairing::check_not_self(self_id, local_key, commit.responder_machine, commit.responder_key)?;

    let Some(pending) = cx.model[Machines].pending.get(pair_key).cloned() else {
        return Err(Refusal::new(ErrorCode::Gone, "That pairing exchange is no longer pending."));
    };
    // Verify neither the placeholder nor the real peer identity was removed while pairing was in flight.
    pairing::check_not_removed_since(&cx.model[Machines].removed, pair_key.peer, pending.removal_rev)?;
    if commit.responder_machine != pair_key.peer && pairing::removal_rev(&cx.model[Machines].removed, commit.responder_machine) != pending.removal_rev {
        return Err(Refusal::new(ErrorCode::Gone, "This machine was removed while pairing was under way."));
    }

    let state = &cx.model[Machines];
    pairing::check_capacity(&state.records, commit.responder_machine)?;
    pairing::check_unique_key(&state.records, commit.responder_machine, commit.responder_key)?;
    if pairing::name_taken(&state.records, &state.pending, pending.name.as_str(), Some(pair_key.peer)) {
        return Err(Refusal::new(ErrorCode::AlreadyExists, format!("A machine is already called {}.", pending.name)));
    }

    let empty = Line::new("").expect("empty");
    let (os, arch) = clean_os_arch(commit.responder_os.as_str(), commit.responder_arch.as_str(), &empty, &empty);
    let addresses = if commit.responder_addresses.is_empty() { pending.addresses } else { pairing::clean_pair_addresses(&commit.responder_addresses) };

    let record = Record {
        machine: commit.responder_machine,
        public_key: commit.responder_key,
        name: pending.name,
        how: pending.how,
        addresses,
        os,
        arch,
        version: commit.responder_version,
        managed: commit.responder_managed,
        runs_without_login: commit.responder_runs_without_login,
        enabled: true,
        update: None,
    };
    let client_run = alloc_client_run(cx);
    cx.model[Machines].pending.remove(pair_key);
    cx.model[Machines].records.insert(commit.responder_machine, record);
    cx.model[Machines].ensure_link(commit.responder_machine, client_run);
    cx.tell(News::Paired(commit.responder_machine));
    Ok(commit.responder_machine)
}

/// Step 4 (responder): finalizes trust once the initiator confirms its local commit, refusing if a removal happened meanwhile.
pub fn commit_pair_remote(cx: &mut Cx<'_>, pair_key: &PairKey) -> Result<MachineId, Refusal> {
    let self_id = cx.model.engine.machine();
    let local_key = cx.model[Machines].local_key.get(&()).copied();
    let Some(pending) = cx.model[Machines].pending.get(pair_key).cloned() else {
        return Err(Refusal::new(ErrorCode::Gone, "That pairing exchange is no longer pending."));
    };
    let peer = pending.key.peer;
    let Some(peer_key) = pending.peer_key else {
        return Err(Refusal::new(ErrorCode::BadArguments, "Pending pairing lacks the peer's public key."));
    };
    pairing::check_not_self(self_id, local_key, peer, peer_key)?;
    pairing::check_not_removed_since(&cx.model[Machines].removed, peer, pending.removal_rev)?;

    let state = &cx.model[Machines];
    pairing::check_capacity(&state.records, peer)?;
    pairing::check_unique_key(&state.records, peer, peer_key)?;

    let empty = Line::new("").expect("empty");
    let record = Record {
        machine: peer,
        public_key: peer_key,
        name: pending.name,
        how: pending.how,
        addresses: pending.addresses,
        os: pending.os.unwrap_or_else(|| empty.clone()),
        arch: pending.arch.unwrap_or(empty),
        version: pending.version,
        managed: pending.managed,
        runs_without_login: pending.runs_without_login,
        enabled: true,
        update: None,
    };
    let client_run = alloc_client_run(cx);
    cx.model[Machines].pending.remove(pair_key);
    cx.model[Machines].records.insert(peer, record);
    cx.model[Machines].ensure_link(peer, client_run);
    cx.tell(News::Paired(peer));
    Ok(peer)
}

/// Cancels or takes back a pending pairing exchange without leaving an unaccounted-for trusted peer.
pub fn cancel_pair(cx: &mut Cx<'_>, pair_key: &PairKey) -> bool {
    cx.model[Machines].pending.remove(pair_key).is_some()
}

/// Reconciles a lingering pending exchange (e.g. after a local save failure or cancel on the next try).
pub fn pending_pair_of<'a>(model: &'a Model, pair_key: &PairKey) -> Option<&'a PendingPair> {
    model[Machines].pending.get(pair_key)
}

/// Completes a late interactive SSH login attempt for `machine` captured at `attempt_removal_rev`.
///
/// Refuses with `Gone` and changes NOTHING if the machine was removed after the login began!
pub fn complete_login(cx: &mut Cx<'_>, machine: MachineId, attempt_removal_rev: u64) -> Result<(), Refusal> {
    pairing::check_not_removed_since(&cx.model[Machines].removed, machine, attempt_removal_rev)?;
    if cx.model[Machines].records.get(&machine).is_none() {
        return Err(Refusal::new(ErrorCode::Gone, "That machine is no longer paired."));
    }
    let now = cx.now().mono;
    let enabled = cx.model[Machines].is_enabled() && cx.model[Machines].records.get(&machine).is_some_and(|r| r.enabled);
    if let Some(link) = cx.model[Machines].links.change(&machine) {
        link.request_connect(now, enabled);
    }
    Ok(())
}

/// Atomically adopts a new outbound connection to `machine`, bumping `ConnGen` in one unit.
pub fn adopt_connection(cx: &mut Cx<'_>, machine: MachineId) -> Result<(ConnGen, Hello), Refusal> {
    if !cx.model[Machines].is_enabled() {
        return Err(Refusal::new(ErrorCode::SwitchedOff, "Machines are turned off in Settings."));
    }
    let Some(rec) = cx.model[Machines].records.get(&machine) else {
        return Err(no_such_machine(machine));
    };
    if !rec.enabled {
        return Err(Refusal::new(ErrorCode::SwitchedOff, "This machine is disabled."));
    }
    let self_id = cx.model.engine.machine();
    let setup = cx.model.engine.setup();
    let (local_name, local_version) = (setup.name.clone(), setup.version.clone());
    let now = cx.now().mono;
    let client_run = alloc_client_run(cx);
    let link = cx.model[Machines].ensure_link(machine, client_run);
    let (conn_gen, hello) = link.adopt_connection(self_id, local_name, local_version, now);
    cx.tell(News::Connected(machine, conn_gen));
    Ok((conn_gen, hello))
}

/// Dispatches an outbound command on `machine`'s current connection `conn_gen`.
pub fn dispatch_on_link(cx: &mut Cx<'_>, machine: MachineId, conn_gen: ConnGen, command: Command) -> Result<(RequestId, ClientMessage), Refusal> {
    let Some(link) = cx.model[Machines].links.change(&machine) else {
        return Err(no_such_machine(machine));
    };
    link.dispatch(conn_gen, command)
}

/// Queues `request.outcome` probes on `conn_gen` for any requests left `Unknown` after a link cut.
pub fn probe_unknown(cx: &mut Cx<'_>, machine: MachineId, conn_gen: ConnGen) -> Vec<ClientMessage> {
    let Some(link) = cx.model[Machines].links.change(&machine) else {
        return Vec::new();
    };
    if !link.is_current(conn_gen) {
        return Vec::new();
    }
    link.resume.probe_unknown(conn_gen)
}

/// Processes an inbound `CoreMessage` from `machine` on connection `conn_gen`.
pub fn on_core_message(cx: &mut Cx<'_>, machine: MachineId, conn_gen: ConnGen, msg: CoreMessage, encoded_bytes: usize) -> Result<LinkEffects, PeerViolation> {
    let now = cx.now();
    let enabled = cx.model[Machines].is_enabled() && cx.model[Machines].records.get(&machine).is_some_and(|r| r.enabled);
    let Some(link) = cx.model[Machines].links.change(&machine) else {
        return Ok(LinkEffects { ignored: true, ..LinkEffects::default() });
    };
    let effects = link.on_core_message(conn_gen, msg, encoded_bytes, now.mono, now.wall, enabled)?;
    if let Some(info) = &effects.core_info
        && let Some(rec) = cx.model[Machines].records.change(&machine)
    {
        if !info.os.as_str().is_empty() {
            rec.os = info.os.clone();
        }
        if !info.arch.as_str().is_empty() {
            rec.arch = info.arch.clone();
        }
        rec.version = info.version.clone();
        rec.managed = info.managed;
        rec.runs_without_login = info.runs_without_login;
    }
    if !effects.released.is_empty() || effects.core_info.is_some() {
        cx.tell(News::MirrorUpdated(machine, conn_gen));
    }
    Ok(effects)
}

/// Processes a completed `ViewLarge` payload from `machine` on `conn_gen`.
pub fn on_view_large(cx: &mut Cx<'_>, machine: MachineId, conn_gen: ConnGen, at: ViewRev, bytes: &[u8]) -> LinkEffects {
    let now = cx.now().mono;
    let Some(link) = cx.model[Machines].links.change(&machine) else {
        return LinkEffects { ignored: true, ..LinkEffects::default() };
    };
    let effects = link.on_view_large(conn_gen, at, bytes, now);
    if !effects.ignored {
        cx.tell(News::MirrorUpdated(machine, conn_gen));
    }
    effects
}

/// Handles a disconnect/failure of connection `conn_gen` to `machine`. Ignored if `conn_gen` is stale!
pub fn on_disconnect(cx: &mut Cx<'_>, machine: MachineId, conn_gen: ConnGen, next_state: MachineState, problem: Option<Line>, said: Option<Text>) -> bool {
    let now = cx.now();
    let enabled = cx.model[Machines].is_enabled() && cx.model[Machines].records.get(&machine).is_some_and(|r| r.enabled);
    let Some(link) = cx.model[Machines].links.change(&machine) else {
        return false;
    };
    let applied = link.on_disconnect(conn_gen, next_state, problem, said, now.mono, now.wall, enabled);
    if applied {
        cx.tell(News::Disconnected(machine, conn_gen, next_state));
    }
    applied
}

// ---- Command handlers

impl Handle<Machines> for MachineSetEnabled {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let mut settings = cx.model[Machines].settings_mut();
        if settings.enabled == self.on {
            return Ok(Done {}.into());
        }
        settings.enabled = self.on;
        cx.model[Machines].settings.insert((), settings);
        let wall = cx.now().wall;
        let now = cx.now().mono;
        let ids: Vec<MachineId> = cx.model[Machines].links.iter().map(|(id, _)| *id).collect();
        for id in ids {
            let rec_enabled = cx.model[Machines].records.get(&id).is_some_and(|r| r.enabled);
            if let Some(link) = cx.model[Machines].links.change(&id) {
                if self.on {
                    if rec_enabled && !waits_for_user(link.state) {
                        link.request_connect(now, true);
                    }
                } else {
                    link.stop_for_disabled(wall);
                }
            }
        }
        cx.tell(News::SettingsChanged { enabled: settings.enabled, reachable: settings.reachable });
        Ok(Done {}.into())
    }
}

impl Handle<Machines> for MachineSetReachable {
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        if self.on && !cx.model[Machines].is_reachable() {
            Some(Warning::new(&("machine.set_reachable", true), "Allow other machines to connect to this one? A paired machine can view and drive sessions here."))
        } else {
            None
        }
    }
    fn asks(&self, _: &Cx<'_>) -> String {
        "Allow other machines to connect to this one.".into()
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let mut settings = cx.model[Machines].settings_mut();
        if settings.reachable == self.on {
            return Ok(Done {}.into());
        }
        settings.reachable = self.on;
        cx.model[Machines].settings.insert((), settings);
        if !self.on {
            // Close any active incoming machine links right away.
            let incoming: Vec<_> = cx.model.engine.links().filter_map(|(id, link)| matches!(link.caller, Some(Caller::UserElsewhere { .. })).then_some(*id)).collect();
            for link in incoming {
                cx.end_link(link, Refusal::new(ErrorCode::NotAccepting, "This machine no longer allows other machines to connect."));
            }
        }
        cx.tell(News::SettingsChanged { enabled: settings.enabled, reachable: settings.reachable });
        Ok(Done {}.into())
    }
}

impl Handle<Machines> for MachinePair {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<MachineReply> {
        if !cx.model[Machines].is_enabled() {
            return Err(Refusal::new(ErrorCode::SwitchedOff, "Turn on Machines in Settings first."));
        }
        let cleaned_target = clean_target(self.target.as_str());
        let target = validate_target(&cleaned_target)?;
        {
            let state = &cx.model[Machines];
            if let Some(existing) = pairing::target_taken(&state.records, &state.pending, target.as_str()) {
                return Err(Refusal::new(ErrorCode::AlreadyExists, format!("{target} is already in your machines, as {existing}.")));
            }
            if state.records.len() + state.pending.len() >= MACHINES_MAX {
                return Err(Refusal::new(ErrorCode::TooLarge, format!("There are {MACHINES_MAX} machines already, and no more.")));
            }
        }

        let explicit_name = self.name.as_ref().map(|n| clean_name(n.as_str())).unwrap_or_default();
        let chosen_name = if explicit_name.is_empty() || explicit_name == self.target.as_str().trim() {
            let def = default_name(target.as_str());
            let state = &cx.model[Machines];
            if pairing::name_taken(&state.records, &state.pending, &def, None) { clean_name(target.as_str()) } else { def }
        } else {
            explicit_name
        };
        let name = validate_name(&chosen_name)?;
        {
            let state = &cx.model[Machines];
            if pairing::name_taken(&state.records, &state.pending, name.as_str(), None) {
                return Err(Refusal::new(ErrorCode::AlreadyExists, format!("A machine is already called {name}.")));
            }
        }

        let self_id = cx.model.engine.machine();
        let peer = {
            // Allocate placeholder peer id until R7's SSH exchange provides the peer's real identity & key.
            let mut candidate = MachineId([0; 8]);
            let mut found = false;
            for _ in 0..64 {
                let raw = random_u64(cx);
                let id = MachineId(raw.to_be_bytes());
                let state = &cx.model[Machines];
                if id != self_id && state.records.get(&id).is_none() && !state.pending.iter().any(|(k, _)| k.peer == id) {
                    candidate = id;
                    found = true;
                    break;
                }
            }
            assert!(found, "failed to allocate unique placeholder machine id");
            candidate
        };
        let key = PairKey { local: self_id, peer };
        pairing::check_pending_capacity(&cx.model[Machines].pending, &key)?;
        let rev = pairing::removal_rev(&cx.model[Machines].removed, peer);
        let pending = PendingPair {
            key: key.clone(),
            side: PairSide::Initiator,
            stage: PairStage::Started,
            name,
            how: PairedHow::Ssh { target },
            peer_key: None,
            addresses: vec![],
            os: None,
            arch: None,
            version: None,
            managed: false,
            runs_without_login: None,
            removal_rev: rev,
            created: cx.now().wall,
        };
        cx.model[Machines].pending.insert(key, pending);
        Ok(MachineReply { machine: peer, tab: None }.into())
    }
}

impl Handle<Machines> for MachineRemove {
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        let state = &cx.model[Machines];
        let name = state.records.get(&self.machine).map(|r| r.name.clone()).or_else(|| state.pending.iter().find(|(k, _)| k.peer == self.machine).map(|(_, p)| p.name.clone()))?;
        Some(Warning::new(
            &("machine.remove", self.machine),
            format!(
                "Remove {name} from Deckhand? Nothing on it is deleted, and its sessions keep running there. Its web pages open here close, and an update running now stops. You can pair it again any time."
            ),
        ))
    }
    fn asks(&self, _: &Cx<'_>) -> String {
        format!("Remove machine {} from Deckhand.", self.machine)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let self_id = cx.model.engine.machine();
        let pair_key = PairKey { local: self_id, peer: self.machine };
        let had_record = cx.model[Machines].records.remove(&self.machine).is_some();
        let had_pending = cx.model[Machines].pending.remove(&pair_key).is_some();
        if !had_record && !had_pending {
            return Err(no_such_machine(self.machine));
        }
        // Durable removal tombstone: a cancel, late login, or late commit can NEVER undo this removal.
        pairing::bump_removal(&mut cx.model[Machines].removed, self.machine);
        // Only remove takes the frozen mirror picture, held results, and live link away.
        cx.model[Machines].links.remove(&self.machine);

        // Close any active incoming links from the removed machine.
        let incoming: Vec<_> = cx.model.engine.links().filter_map(|(id, link)| matches!(link.caller, Some(Caller::UserElsewhere { machine }) if machine == self.machine).then_some(*id)).collect();
        for link in incoming {
            cx.end_link(link, Refusal::new(ErrorCode::NotAccepting, "This machine was removed."));
        }

        cx.tell(News::Removed(self.machine));
        Ok(Done {}.into())
    }
}

impl Handle<Machines> for MachineRename {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let name = validate_name(self.name.as_str())?;
        let state = &cx.model[Machines];
        if state.records.get(&self.machine).is_none() {
            return Err(no_such_machine(self.machine));
        }
        if pairing::name_taken(&state.records, &state.pending, name.as_str(), Some(self.machine)) {
            return Err(Refusal::new(ErrorCode::AlreadyExists, format!("A machine is already called {name}.")));
        }
        // Renaming changes ONLY the display name, NEVER any address or pairing target.
        if let Some(rec) = cx.model[Machines].records.change(&self.machine) {
            rec.name = name;
        }
        // An edit is the user's: if this machine was waiting for the user, allow it to try again.
        let now = cx.now().mono;
        let enabled = cx.model[Machines].is_enabled() && cx.model[Machines].records.get(&self.machine).is_some_and(|r| r.enabled);
        if let Some(link) = cx.model[Machines].links.change(&self.machine)
            && waits_for_user(link.state)
        {
            link.request_connect(now, enabled);
        }
        cx.tell(News::Renamed(self.machine));
        Ok(Done {}.into())
    }
}

impl Handle<Machines> for MachineConnect {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        if !cx.model[Machines].is_enabled() {
            return Err(Refusal::new(ErrorCode::SwitchedOff, "Turn on Machines in Settings first."));
        }
        let Some(rec) = cx.model[Machines].records.get(&self.machine) else {
            return Err(no_such_machine(self.machine));
        };
        if !rec.enabled {
            return Err(Refusal::new(ErrorCode::SwitchedOff, "This machine is disabled."));
        }
        let now = cx.now().mono;
        let client_run = alloc_client_run(cx);
        let link = cx.model[Machines].ensure_link(self.machine, client_run);
        link.request_connect(now, true);
        Ok(Done {}.into())
    }
}

impl Handle<Machines> for SessionMarkAllRead {
    /// (Of the sessions here. Those of the other machines R4/R5 adds on top of this front door.)
    fn run(self, cx: &mut Cx<'_>) -> Outcome<CountReply> {
        Ok(CountReply { count: sessions::sees_all(cx).into() }.into())
    }
}

fn no_such_machine(machine: MachineId) -> Refusal {
    Refusal::new(ErrorCode::NotFound, format!("There is no machine {machine}."))
}

fn random_u64(cx: &mut Cx<'_>) -> u64 {
    u64::from_str_radix(&cx.nonce(), 16).expect("cx.nonce() is 16 hex chars")
}

fn alloc_client_run(cx: &mut Cx<'_>) -> ClientId {
    ClientId(random_u64(cx).max(1))
}

stubs! {
    Machines;
    desk: MachineUpdate MachineRepair MachineOpenPage ConversationResumeCopy;
}
