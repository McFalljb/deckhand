//! Other machines: paired identities, two-sided pairing commit, connection generation, resume, and `view_rev` barrier.
//!
//! **Front door for sibling pieces:**
//! - R2 (edge QUIC/TCP): `machine_for_key`, `outbound_peer`, `seed_reconnects`, `begin_dial`, `adopt_dial`, `on_dial_failed`,
//!   `on_link_health`, `on_core_message`, `on_view_large`, `on_disconnect`, `has_pending_effects`, `take_all_pending_effects`
//! - R4 (mirror & alerts): `views_of`, `set_running_work`, `News::{Paired, Removed, Renamed, Connected, Disconnected, MirrorUpdated, ReconnectDue, SubscribeWholeDue}`
//! - R5 (pass_on / envelopes / visitors): `dispatch_on_link`, `is_current_gen`, `link_state`, `about`, `pass_on`, `agent_command`
//! - R6 (terminals): `InputStream`, `OutputStream`, `OutputTake`, `InputChunk`, `TERMINAL_CREDIT_MAX`
//! - R7 (SSH pairing & repair): `begin_pair_with_identity`, `accept_pair_offer`, `commit_pair_local`, `commit_pair_remote`,
//!   `cancel_pair`, `pending_pair_of`, `pending_handle_of`, `complete_login`, `clean_target`, `validate_target`
//! - R8 (updates): `update_hello`, `take_update`, `update_current`, `switch_update`, `update_stopped`.
//! - R9 (pages): `take_page`, `page_bound`, `page_current`, `page_ended`. R10 uses ordinary link messages.

mod alerts;
mod consent;
mod copy;
mod envelope;
mod gate;
mod link;
mod mirror;
mod pages;
mod pairing;
mod pass_on;
#[cfg(test)]
mod proofs;
mod questions;
mod record;
mod resume;
mod shown;
mod terminals;
mod update;

use std::{collections::BTreeSet, net::SocketAddr, time::Duration};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    caller::Caller,
    command::{
        Command, CommandName,
        desk::{CountReply, Done, MachineConnect, MachinePair, MachineRemove, MachineRename, MachineRepair, MachineReply, MachineSetEnabled, MachineSetReachable, SessionMarkAllRead},
    },
    error::{ErrorCode, Liftable, Refusal},
    hello::Hello,
    id::{AgentId, AskId, ClientId, ConversationId, MachineId, RequestId},
    message::{ClientMessage, CoreMessage},
    policy::{Lift, SettingRef, SwitchSetting},
    text::{Line, Text},
    view::{MachineState, ViewRev, Views},
};

pub use self::{
    consent::{accept_consented, confirm_consented, consent_approved, end_consent, request_consent},
    envelope::agent_command,
    gate::{FULL_RETRY_WAIT, GateAction, MIRROR_DELTA_BUDGET_MAX, ViewGate, is_safe_remote_file_arg, sanitize_untrusted, sanitize_untrusted_delta, sanitize_untrusted_views, validate_reply_boundary},
    link::{ConnGen, DueOutcome, IDLE_STALE_AFTER, LinkEffects, LiveLink, MachineJournal, RECONNECT_AFTER, STALE_AFTER, mirror_subscribe, state_for_refusal},
    mirror::fill,
    pages::{PageForward, page_bound, page_current, page_ended, take_page},
    pairing::{PENDING_PAIRS_MAX, PairCommit, PairHandle, PairKey, PairOffer, PairSide, PairStage, PendingPair, check_not_self},
    pass_on::{about, pass_on},
    questions::in_confirmations,
    record::{
        ADDRESSES_MAX, BACKOFF_MAX, BACKOFF_MIN, Backoff, MACHINES_MAX, MachineCounters, MachineSettings, NAME_BYTES_MAX, PairedHow, PrivateKey, PublicKey, Record, TARGET_BYTES_MAX, UP_RESET,
        UpdateProgress, clean_name, clean_os_arch, clean_target, default_name, is_known_arch, is_known_os, name_key, validate_name, validate_target, waits_for_user,
    },
    resume::{
        Answer, COMPLETED_MAX, Coverage, IN_FLIGHT_MAX, INPUT_BUFFER_MAX, InputChunk, InputStream, OUTCOME_POLL_WAIT, OpenPhase, OutputStream, OutputTake, PeerViolation, PendingProgress,
        ProgressOutcome, ReleasedResult, RequestResume, ResumeBatch, SavedSlot, Slot, SlotState, TERMINAL_CREDIT_MAX, TerminalOutcome, sanitize_final,
    },
    shown::{in_settings, in_start, workspaces},
    terminals::{TerminalChange, TerminalCredit, TerminalInput, TerminalOutput, TerminalReceipt, TerminalStream, close_terminal, on_terminal_frame, open_terminal},
    update::{ArchiveUpdate, UpdatePeer, switch_update, take_update, update_current, update_hello, update_stopped},
};
use crate::{
    engine::{self, Cx, Handle, Now, Outcome, Warning, above, command::stubs},
    model::{Domain, Model, rows::state},
    plugins, policy, sessions,
};

/// Concrete link effect queued by domain timers or commands for R2/transport to execute.
#[derive(Clone, PartialEq)]
pub enum LinkEffect {
    /// Dial / reconnect `MachineId` now.
    Reconnect(MachineId),
    /// Send `mirror_subscribe()` on the active `ConnGen` (30 s bad-full-view retry expired).
    SubscribeWhole { machine: MachineId, conn_gen: ConnGen },
    /// Send follow-up outbound protocol messages on the active `ConnGen` (e.g. `request.outcome` poll for restored `Running`).
    Send { machine: MachineId, conn_gen: ConnGen, messages: Vec<ClientMessage> },
    /// Already framed and checked against the current attachment at drain time.
    Terminal { machine: MachineId, conn_gen: ConnGen, stream: TerminalStream, frame: Vec<u8> },
}

// Frames can contain keystrokes and messages can contain a command's arguments.
impl std::fmt::Debug for LinkEffect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Reconnect(machine) => f.debug_tuple("Reconnect").field(machine).finish(),
            Self::SubscribeWhole { machine, conn_gen } => f.debug_tuple("SubscribeWhole").field(machine).field(conn_gen).finish(),
            Self::Send { machine, conn_gen, .. } => f.debug_tuple("Send").field(machine).field(conn_gen).finish(),
            Self::Terminal { stream, .. } => f.debug_tuple("Terminal").field(stream).finish(),
        }
    }
}

#[derive(Clone, Default, PartialEq)]
struct PendingLinkEffects {
    reconnect_due: bool,
    subscribe_whole: Option<ConnGen>,
    send: Option<(ConnGen, Vec<ClientMessage>)>,
    frames: Vec<(TerminalStream, Vec<u8>)>,
}

impl PendingLinkEffects {
    fn is_empty(&self) -> bool {
        !self.reconnect_due && self.subscribe_whole.is_none() && self.send.is_none() && self.frames.is_empty()
    }
    fn to_vec(&self, machine: MachineId) -> Vec<LinkEffect> {
        let mut out = Vec::new();
        if self.reconnect_due {
            out.push(LinkEffect::Reconnect(machine));
        }
        if let Some(conn_gen) = self.subscribe_whole {
            out.push(LinkEffect::SubscribeWhole { machine, conn_gen });
        }
        if let Some((conn_gen, messages)) = &self.send
            && !messages.is_empty()
        {
            out.push(LinkEffect::Send { machine, conn_gen: *conn_gen, messages: messages.clone() });
        }
        out
    }
}

state! {
    pub struct Machines {
        /// Global `enabled` (default true) and `reachable` (default false) switches.
        settings: Kept<(), MachineSettings> = "machines_settings",
        /// Durable monotonic counters for pairing attempts and removal ordering.
        counters: Kept<(), MachineCounters> = "machines_counters",
        /// One stored record per paired machine identity (keyed by `MachineId`, never name or address).
        records: Kept<MachineId, Record> = "machines",
        /// Two-sided pairing exchanges written down by both identities before either side trusts the other.
        pending: Kept<PairKey, PendingPair> = "machines_pending",
        /// Durable removal revision per machine id so a cancel or late login never undoes a later removal.
        removed: Kept<MachineId, u64> = "machines_removed",
        /// Durable per-machine monotonic `ConnGen`, removal clock, request-resume state, and held barrier items.
        journal: Kept<MachineId, MachineJournal> = "machines_journal",
        /// Live link state per paired machine, anchored to its active `ConnGen`.
        links: Live<MachineId, LiveLink>,
        screens: Live<deckhand_protocol::id::TabId, terminals::Screens>,
        /// Never reuse an in-process dial number, even after a peer is removed and paired again.
        last_dial: Live<(), u64>,
        /// Pending domain-emitted link effects (reconnect due / 30 s whole-view retry due) for transport/R2.
        pending_effects: Live<MachineId, PendingLinkEffects>,
        /// This machine's own public key (when loaded by the edge/serve; private key stays out of views/store).
        local_key: Live<(), PublicKey>,
        /// Monotonic per-run revocation epoch for global switches (`enabled`/`reachable` turned off).
        global_revoke_epoch: Live<(), u64>,
        /// Monotonic per-run revocation epoch per peer public key (disabled or removed).
        peer_revoke_epoch: Live<PublicKey, u64>,
        restore: Kept<(), ConversationId> = "machines_selection",
        selected: Live<sessions::Viewer, mirror::Selection>,
        alerts: Live<MachineId,alerts::Alerts>,
        visited: Kept<(MachineId,AgentId),()> = "machines_visited",
        visitors: Kept<AgentId,()> = "machines_visitors",
        forwards: Live<(MachineId,RequestId),pass_on::Forward>,
        questions: Live<AskId,questions::Question>,
        consent: Live<(), consent::Consent>,
        fans: Live<RequestId,pass_on::Fan>,
        pages: Live<deckhand_protocol::id::TabId,pages::Lease>,
        page_tabs: Kept<deckhand_protocol::id::TabId,()> = "machine_page_tabs",
        updates: Live<MachineId,(ArchiveUpdate,update::Stage)>,
        ssh: Live<MachineId, SshStatus>,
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
    ReconnectDue(MachineId),
    SubscribeWholeDue(MachineId, ConnGen),
}

impl Machines {
    pub(super) fn is_enabled(&self) -> bool {
        match self.settings.find(&()) {
            Some(Ok(s)) => s.enabled,
            Some(Err(_)) => false,
            None => true,
        }
    }
    pub(super) fn is_reachable(&self) -> bool {
        self.settings.get(&()).is_some_and(|s| s.reachable)
    }
    fn settings_mut(&mut self) -> MachineSettings {
        self.settings.get(&()).copied().unwrap_or_default()
    }
}

/// Returns the live link for `machine`, allocating a fresh `ClientId` ONCE only when creating a new `LiveLink`.
fn ensure_link<'a>(cx: &'a mut Cx<'_>, machine: MachineId) -> &'a mut LiveLink {
    if cx.model[Machines].links.get(&machine).is_none() {
        let client_run = alloc_client_run(cx);
        let journal = cx.model[Machines].journal.get(&machine).cloned();
        cx.model[Machines].links.insert(machine, LiveLink::from_journal(machine, client_run, journal.as_ref()));
    }
    cx.model[Machines].links.change(&machine).expect("just inserted")
}

impl Domain for Machines {
    fn start(cx: &mut Cx<'_>) {
        pages::start(cx);
        // Restore offline LiveLink entries for every stored paired machine with a fresh live ClientId
        // and durable ConnGen + request obligation slots.
        let ids: Vec<MachineId> = cx.model[Machines].records.iter().map(|(id, _)| *id).collect();
        for id in ids {
            let _ = ensure_link(cx, id);
        }
    }

    fn hear(cx: &mut Cx<'_>, news: &crate::model::News) {
        pages::hear(cx, news);
        if let Some(crate::workspace::News::ChoseProject(client)) = news.of() {
            mirror::clear(cx, client.map_or(sessions::Viewer::Window, sessions::Viewer::Client));
        }
        if let Some(engine::links::News::Came(link)) = news.of() {
            let from = cx.model.engine.links().find(|(id, _)| *id == link).and_then(|(_, it)| it.caller.clone());
            if let Some(Caller::UserElsewhere { machine }) = from {
                envelope::withdraw(cx, machine);
                let old: Vec<_> = cx.model.engine.links().filter_map(|(id, it)| (*id != *link && it.caller == Some(Caller::UserElsewhere { machine })).then_some(*id)).collect();
                for id in old {
                    cx.end_link(id, Refusal::new(ErrorCode::AlreadyExists, "A newer machine link took over."));
                }
            }
        }
        if let Some(sessions::News::Chose(viewer)) = news.of() {
            mirror::clear(cx, *viewer);
        }
        if let Some(engine::links::News::Went(link)) = news.of() {
            cx.model[Machines].consent.remove_each(|_, q| q.window == *link);
            terminals::went(cx, *link);
        }
        if let Some(engine::links::News::Left(client)) = news.of() {
            mirror::clear(cx, sessions::Viewer::Client(*client));
        }
        if news.of::<policy::News>().is_some() || matches!(news.of(), Some(crate::activity::News::Gone(_))) {
            let online: Vec<_> = cx.model[Machines]
                .links
                .iter()
                .filter(|(_, link)| matches!(link.state, MachineState::Online | MachineState::Stale))
                .filter_map(|(peer, link)| Some((*peer, link.current_gen()?)))
                .collect();
            for (peer, generation) in online {
                if let Some((_, messages)) = cx.model[Machines].pending_effects.change(&peer).and_then(|batch| batch.send.as_mut()) {
                    messages.retain(|msg| !matches!(msg, ClientMessage::Visitor(_)));
                }
                let updates = envelope::updates(cx.model, peer);
                queue_send(cx, peer, generation, updates);
            }
        }
    }
    fn keeps_for(&self, client: ClientId) -> bool {
        self.selected.get(&sessions::Viewer::Client(client)).is_some()
    }

    fn next(model: &Model, _: Now) -> Option<Moment> {
        let state = &model[Machines];
        state.links.iter().filter_map(|(id, link)| link.next_deadline(link.retry_at.is_some() && outbound_peer(model, *id).is_some())).chain(state.consent.get(&()).map(|q| q.until)).min()
    }

    fn due(cx: &mut Cx<'_>) {
        let now = cx.now();
        cx.model[Machines].consent.remove_each(|_, q| now.mono >= q.until);
        // Only touch links whose deadline is actually due so unrelated timer passes never clone mirrors.
        let due_ids: Vec<_> = cx.model[Machines].links.iter().filter_map(|(id, link)| link.next_deadline(true).filter(|&at| now.mono >= at).map(|_| *id)).collect();
        for id in due_ids {
            let can_dial = outbound_peer(cx.model, id).is_some();
            let outcome = match cx.model[Machines].links.change(&id) {
                Some(link) => link.on_due(now.mono, now.wall, can_dial),
                None => continue,
            };
            mirror::offers(cx, id);
            if let Some((old_gen, next_state)) = outcome.disconnected {
                publish_disconnect(cx, id, old_gen, next_state);
            }
            if let Some(conn_gen) = outcome.subscribe_whole {
                queue_subscribe_whole(cx, id, conn_gen);
            }
            if let Some((conn_gen, messages)) = outcome.send {
                queue_send(cx, id, conn_gen, messages);
            }
            if outcome.should_reconnect {
                queue_reconnect(cx, id);
            }
        }
    }

    fn keeps_awake(model: &Model, _: Now) -> bool {
        let state = &model[Machines];
        state.is_reachable()
            || !state.updates.is_empty()
            || !state.pages.is_empty()
            || state.is_enabled() && state.links.iter().any(|(id, link)| state.records.get(id).is_some_and(|r| r.enabled) && link.keeps_awake())
    }

    fn check(model: &Model) {
        pages::check(model);
        update::check(model);
        let state = &model[Machines];
        let self_id = model.engine.machine();
        assert!(state.records.len() <= MACHINES_MAX, "too many paired machines stored");

        let mut seen_names = BTreeSet::new();
        let mut seen_keys = BTreeSet::new();
        for (id, rec) in state.records.iter() {
            rec.check(*id, self_id);
            assert!(seen_names.insert(name_key(rec.name.as_str())), "duplicate machine name (case-folded): {}", rec.name);
            assert!(seen_keys.insert(rec.public_key), "duplicate public key across machine records");
            if let Some(local_key) = state.local_key.get(&()) {
                assert_ne!(rec.public_key, *local_key, "local public key must never be paired with itself");
            }
        }
        pairing::check(model, &state.pending, &state.records);
        for (key, pair) in state.pending.iter() {
            if pair.stage == PairStage::NeedsPairing {
                assert!(state.links.get(&key.peer).is_none(), "awaiting-pairing machine must never have a live link");
                assert!(state.pending_effects.get(&key.peer).is_none(), "awaiting-pairing machine must never queue link effects");
                assert!(state.ssh.get(&key.peer).is_none(), "awaiting-pairing machine must not queue ssh before explicit pairing");
            }
        }
        for (tab, screens) in state.screens.iter() {
            screens.check(model, *tab);
        }
        if let Some(q) = state.consent.get(&()) {
            assert!(q.ask.machine.is_none() && state.questions.get(&q.ask).is_none());
            assert_eq!(model.engine.window(), Some(q.window));
        }
        for (ask, question) in state.questions.iter() {
            assert!(ask.machine.is_none());
            assert!(state.forwards.get(&(question.machine, question.request)).is_some_and(|f| f.sent && f.caller.is_user()));
        }
        for (id, link) in state.links.iter() {
            assert_eq!(link.machine, *id, "live link machine id mismatch");
            assert!(state.records.get(id).is_some(), "live link exists for removed/unpaired machine {id}");
            if link.dial.is_some() || link.retry_at.is_some() || state.pending_effects.get(id).is_some_and(|batch| batch.reconnect_due) {
                assert!(outbound_peer(model, *id).is_some(), "cannot dial an ineligible peer");
            }
            link.check();
        }
    }
}

pub(crate) const TERMINALS: above::Terminals = terminals::FOR_ENGINE;

/// What it does for the engine.
pub const FOR_ENGINE: above::Machines =
    above::Machines { lets_in, warning: pass_on::warning, about, pass_on, agent_command, plugin_command: envelope::plugin_command, visitor: envelope::visitor, answer: questions::answer };

fn window(cx: &Cx<'_>) -> Result<engine::LinkId, Refusal> {
    cx.link().filter(|id| matches!(cx.caller, Caller::UserHere {}) && Some(*id) == cx.model.engine.window()).ok_or_else(|| Refusal::new(ErrorCode::UserOnly, "Only the local window can do this."))
}
fn online(model: &Model, machine: MachineId) -> Result<ConnGen, Refusal> {
    let record = record_of(model, machine).ok_or_else(not_paired)?;
    if !is_enabled(model) || !record.enabled {
        return Err(Refusal::new(ErrorCode::NotAccepting, "Connections to this machine are disabled."));
    }
    current_gen(model, machine).filter(|_| link_state(model, machine) == Some(MachineState::Online)).ok_or_else(|| Refusal::new(ErrorCode::MachineOffline, "That machine is offline."))
}
fn not_paired() -> Refusal {
    Refusal::new(ErrorCode::NotAccepting, "This machine isn't paired with that one.")
}

/// Only the native user can turn the global switch back on.
fn machines_off(cx: &Cx<'_>) -> Refusal {
    if !matches!(cx.caller, Caller::UserHere {}) {
        return Refusal::new(ErrorCode::NotAccepting, "Machines are turned off.");
    }
    let lift = Lift { setting: SettingRef::Switch(SwitchSetting { command: CommandName::MachineSetEnabled }), also: vec![], capability: None };
    Refusal::liftable(Liftable::SwitchedOff, "Turn on Machines in Settings first.", lift)
}

/// Whether this machine accepts an incoming connection from `machine` (the edge has pinned its key).
pub fn lets_in(model: &Model, machine: MachineId) -> Result<(), Refusal> {
    let state = &model[Machines];
    if !state.is_enabled() {
        return Err(Refusal::new(ErrorCode::NotAccepting, "Machines are turned off."));
    }
    if let Some(record) = state.records.get(&machine) {
        if !state.is_reachable() {
            return Err(Refusal::new(ErrorCode::NotAccepting, "This machine doesn't allow other machines to connect."));
        }
        if !record.enabled {
            return Err(Refusal::new(ErrorCode::NotAccepting, "Connections from this machine are turned off."));
        }
        return Ok(());
    }
    #[cfg(any(test, feature = "sim"))]
    if model[crate::probe::Probe].key_of(&machine).is_some() {
        return Ok(());
    }
    Err(not_paired())
}

// ---- Front door for R2, R4–R10, and two-core proofs/simulator

/// Sets this core's own Ed25519 public key (loaded from the 0600 key file by `deckhand-serve` or tests).
pub fn set_local_public_key(cx: &mut Cx<'_>, key: PublicKey) {
    if local_public_key(cx.model) != Some(key) {
        cx.model[Machines].consent.remove(&());
    }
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

/// Number of genuinely paired machine records currently stored.
pub fn paired_count(model: &Model) -> usize {
    model[Machines].records.len()
}

/// Native description of a machine waiting to be paired over SSH (holds no key or trust).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AwaitingPairing {
    pub name: String,
    pub target: String,
    pub os: Option<Line>,
    pub arch: Option<Line>,
}

/// Snapshot of one machine currently awaiting pairing in `machines_pending`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AwaitingPairingRow {
    pub machine: MachineId,
    pub name: Line,
    pub target: Line,
    pub os: Option<Line>,
    pub arch: Option<Line>,
}

/// Stages a machine in [`PairStage::NeedsPairing`] without a public key, link, or queued SSH work.
/// Refuses invalid targets, unknown OS/arch values, duplicates, and capacity overflow.
pub fn add_awaiting_pairing(cx: &mut Cx<'_>, spec: AwaitingPairing) -> Result<AwaitingPairingRow, Refusal> {
    let cleaned_target = clean_target(&spec.target);
    let target = validate_target(&cleaned_target)?;
    if let Some(os) = &spec.os
        && !is_known_os(os.as_str())
    {
        return Err(Refusal::new(ErrorCode::BadArguments, "Unknown machine OS."));
    }
    if let Some(arch) = &spec.arch
        && !is_known_arch(arch.as_str())
    {
        return Err(Refusal::new(ErrorCode::BadArguments, "Unknown machine architecture."));
    }
    let name = {
        let state = &cx.model[Machines];
        if let Some(existing) = pairing::target_taken(&state.records, &state.pending, target.as_str()) {
            return Err(Refusal::new(ErrorCode::AlreadyExists, format!("{target} is already in your machines, as {existing}.")));
        }
        let awaiting = state.pending.iter().filter(|(_, p)| p.stage == PairStage::NeedsPairing).count();
        if state.records.len() + awaiting >= MACHINES_MAX {
            return Err(Refusal::new(ErrorCode::TooLarge, format!("There are {MACHINES_MAX} machines already, and no more.")));
        }
        let explicit = clean_name(&spec.name);
        let base = if explicit.is_empty() || explicit == spec.target.trim() || explicit == target.as_str() { default_name(target.as_str()) } else { explicit };
        pairing::disambiguate_name(&state.records, &state.pending, &base, None)
    };

    let self_id = cx.model.engine.machine();
    let peer = {
        let mut candidate = MachineId([0; 8]);
        let mut found = false;
        for _ in 0..64 {
            let id = MachineId(random_u64(cx).to_be_bytes());
            let state = &cx.model[Machines];
            if id != self_id && state.records.find(&id).is_none() && !state.pending.iter().any(|(k, _)| k.peer == id) {
                candidate = id;
                found = true;
                break;
            }
        }
        assert!(found, "failed to allocate unique placeholder machine id");
        candidate
    };
    let key = PairKey { local: self_id, peer };
    let rev = pairing::removal_rev(&cx.model[Machines].removed, peer);
    let started_removal_clock = current_removal_clock(cx);
    let pending = PendingPair {
        key: key.clone(),
        attempt: 0,
        initiator_attempt: 0,
        side: PairSide::Initiator,
        stage: PairStage::NeedsPairing,
        name: name.clone(),
        how: PairedHow::Ssh { target: target.clone() },
        peer_key: None,
        addresses: vec![],
        os: spec.os.clone(),
        arch: spec.arch.clone(),
        version: None,
        managed: false,
        runs_without_login: None,
        removal_rev: rev,
        started_removal_clock,
        created: cx.now().wall,
    };
    cx.model[Machines].pending.insert(key, pending);
    Ok(AwaitingPairingRow { machine: peer, name, target, os: spec.os, arch: spec.arch })
}

/// Deterministic snapshot of all machines currently in [`PairStage::NeedsPairing`].
pub fn awaiting_pairings(model: &Model) -> Vec<AwaitingPairingRow> {
    let mut rows: Vec<AwaitingPairingRow> = model[Machines]
        .pending
        .iter()
        .filter(|(_, pair)| pair.stage == PairStage::NeedsPairing)
        .filter_map(|(key, pair)| {
            let target = pair.how.target()?.clone();
            Some(AwaitingPairingRow { machine: key.peer, name: pair.name.clone(), target, os: pair.os.clone(), arch: pair.arch.clone() })
        })
        .collect();
    rows.sort_by(|a, b| name_key(a.name.as_str()).cmp(&name_key(b.name.as_str())).then_with(|| a.machine.cmp(&b.machine)));
    rows
}

/// Resolve an incoming authenticated key only against enabled, committed peers. The edge
/// must also match both revocation epochs captured when the connection was authenticated.
pub fn machine_for_key(model: &Model, key: PublicKey) -> Option<MachineId> {
    let state = &model[Machines];
    if !state.is_enabled() || !state.is_reachable() || local_public_key(model) == Some(key) {
        return None;
    }
    state.records.iter().find_map(|(id, rec)| (rec.enabled && rec.public_key == key).then_some(*id))
}

/// Outgoing links don't require a listener here. Only use configured numeric endpoints.
pub fn outbound_peer(model: &Model, machine: MachineId) -> Option<&Record> {
    let rec = record_of(model, machine)?;
    if !is_enabled(model) || !rec.enabled || local_public_key(model) == Some(rec.public_key) || rec.addresses.is_empty() || rec.addresses.len() > ADDRESSES_MAX {
        return None;
    }
    rec.addresses.iter().all(|address| address.as_str().parse::<SocketAddr>().is_ok_and(|a| a.port() != 0 && !a.ip().is_unspecified() && !a.ip().is_multicast())).then_some(rec)
}

/// Returns whether `machines_on` is enabled.
pub fn is_enabled(model: &Model) -> bool {
    model[Machines].is_enabled()
}

/// Returns whether `reachable` (accept incoming machine links) is enabled.
pub fn is_reachable(model: &Model) -> bool {
    model[Machines].is_reachable()
}

/// Current incoming authorization snapshot with monotonic revocation epochs so rapid disable/re-enable
/// or remove/re-pair transitions are never lost between edge synchronizations.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuthorizedPeers {
    pub global_epoch: u64,
    pub peers: Vec<(PublicKey, u64)>,
}

/// Authorized peer public keys together with monotonic global and per-peer revocation epochs.
pub fn authorized_peers(model: &Model) -> AuthorizedPeers {
    let state = &model[Machines];
    let global_epoch = state.global_revoke_epoch.get(&()).copied().unwrap_or(0);
    if !state.is_enabled() || !state.is_reachable() {
        return AuthorizedPeers { global_epoch, peers: Vec::new() };
    }
    let own = state.local_key.get(&()).copied();
    let mut peers: Vec<(PublicKey, u64)> = state
        .records
        .iter()
        .filter(|(_, record)| record.enabled && Some(record.public_key) != own)
        .map(|(_, record)| (record.public_key, state.peer_revoke_epoch.get(&record.public_key).copied().unwrap_or(0)))
        .collect();
    peers.sort_unstable();
    peers.dedup_by_key(|(key, _)| *key);
    AuthorizedPeers { global_epoch, peers }
}

/// Public keys of committed, enabled paired machines allowed to connect while machines are enabled and reachable.
pub fn allowed_peers(model: &Model) -> Vec<PublicKey> {
    authorized_peers(model).peers.into_iter().map(|(key, _)| key).collect()
}

/// Returns the currently active connection generation for `machine`, if paired and connected/connecting.
pub fn current_gen(model: &Model, machine: MachineId) -> Option<ConnGen> {
    model[Machines].links.get(&machine).and_then(LiveLink::current_gen)
}

/// Checks whether `conn_gen` is currently the active connection generation for `machine`.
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

/// The writer need not clone messages or run a drain unit just to decide whether to sleep.
pub fn has_pending_effects(model: &Model) -> bool {
    !model[Machines].pending_effects.is_empty()
}

/// Timer diagnostics only. A command may leave only through `take_pending_effects`, which checks its caller.
pub fn pending_effects_of(model: &Model, machine: MachineId) -> Vec<LinkEffect> {
    model[Machines].pending_effects.get(&machine).map_or_else(Vec::new, |p| p.to_vec(machine).into_iter().filter(|it| !matches!(it, LinkEffect::Send { .. })).collect())
}

/// Drain just before sending; never send a preview or keep a batch across connection generations.
pub fn take_pending_effects(cx: &mut Cx<'_>, machine: MachineId) -> Vec<LinkEffect> {
    let Some(mut batch) = cx.model[Machines].pending_effects.remove(&machine) else { return vec![] };
    if let Some((generation, messages)) = &mut batch.send {
        if !is_current_gen(cx.model, machine, *generation) {
            messages.clear();
        }
        messages.retain(|msg| pass_on::leaving(cx, machine, msg));
        envelope::prune(cx, machine, messages);
    }
    let mut out = batch.to_vec(machine);
    for (stream, frame) in batch.frames {
        if stream.is_current(cx.model) {
            out.push(LinkEffect::Terminal { machine, conn_gen: stream.generation(), stream, frame });
        }
    }
    out
}

/// Drains and returns all pending link effects across every paired machine.
pub fn take_all_pending_effects(cx: &mut Cx<'_>) -> Vec<LinkEffect> {
    let ids: Vec<MachineId> = cx.model[Machines].pending_effects.iter().map(|(id, _)| *id).collect();
    let mut out = Vec::new();
    for id in ids {
        out.extend(take_pending_effects(cx, id));
    }
    out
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
    let key = rec.public_key;
    rec.enabled = enabled;
    if !enabled {
        plugins::forget_remote(cx, machine);
        consent::invalidate(cx, machine);
        bump_peer_revoke(cx, key);
        end_incoming(cx, Some(machine), "Connections from this machine are turned off.");
        let wall = cx.now().wall;
        cx.model[Machines].pending_effects.remove(&machine);
        terminals::removed(cx, machine);
        let old = cx.model[Machines].links.change(&machine).and_then(|link| link.stop_for_disabled(wall));
        if let Some(old_gen) = old {
            publish_disconnect(cx, machine, old_gen, MachineState::Offline);
        } else {
            sync_journal(cx, machine);
        }
    }
    Ok(())
}

/// Step 1 (initiator): records a pending two-sided pairing exchange bound to `(local, peer, peer_key, attempt)`
/// before anything becomes trusted.
pub fn begin_pair_with_identity(cx: &mut Cx<'_>, peer: MachineId, peer_key: PublicKey, name: &str, how: PairedHow, addresses: &[Line]) -> Result<(PairHandle, PairOffer), Refusal> {
    let self_id = cx.model.engine.machine();
    let local_key = cx.model[Machines].local_key.get(&()).copied();
    pairing::check_not_self(self_id, local_key, peer, peer_key)?;
    if !cx.model[Machines].is_enabled() {
        return Err(machines_off(cx));
    }
    let clean = validate_name(name)?;
    let key = PairKey { local: self_id, peer };
    {
        let state = &cx.model[Machines];
        pairing::check_capacity(&state.records, &state.pending, peer)?;
        pairing::check_peer_reservation(&state.records, &state.pending, peer, peer_key, Some(&key))?;
        if pairing::name_taken(&state.records, &state.pending, clean.as_str(), Some(peer)) {
            return Err(Refusal::new(ErrorCode::AlreadyExists, format!("A machine is already called {clean}.")));
        }
        pairing::check_pending_capacity(&state.pending, &key)?;
    }

    let attempt = next_pair_attempt(cx);
    let started_removal_clock = current_removal_clock(cx);
    let rev = pairing::removal_rev(&cx.model[Machines].removed, peer);
    let pending = PendingPair {
        key: key.clone(),
        attempt,
        initiator_attempt: attempt,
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
        started_removal_clock,
        created: cx.now().wall,
    };
    consent::invalidate(cx, key.peer);
    cx.model[Machines].pending.insert(key.clone(), pending);

    let setup = cx.model.engine.setup();
    let offer = PairOffer {
        initiator_attempt: attempt,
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
    Ok((PairHandle { key, attempt }, offer))
}

// The window must not ask about an offer we already know we cannot accept. Run the same
// checks again at acceptance: other pairings and removals can happen while the user decides.
fn preflight_offer(model: &Model, offer: &PairOffer, responder_key: PublicKey) -> Result<(PairKey, u64), Refusal> {
    let state = &model[Machines];
    let key = PairKey { local: model.engine.machine(), peer: offer.initiator_machine };
    pairing::check_not_self(key.local, Some(local_public_key(model).unwrap_or(responder_key)), key.peer, offer.initiator_key)?;
    if offer.initiator_attempt == 0 || offer.initiator_key.0 == [0; 32] {
        return Err(Refusal::new(ErrorCode::BadArguments, "The pairing attempt or public key is missing."));
    }
    if state.pending.has_unread() || state.records.has_unread() || state.pending.get(&key).is_some_and(|p| p.side != PairSide::Responder || p.peer_key != Some(offer.initiator_key)) {
        return Err(Refusal::new(ErrorCode::AlreadyExists, "Another pairing owns this identity, or its record cannot be read."));
    }
    pairing::check_capacity(&state.records, &state.pending, key.peer)?;
    pairing::check_peer_reservation(&state.records, &state.pending, key.peer, offer.initiator_key, Some(&key))?;
    pairing::check_pending_capacity(&state.pending, &key)?;
    if matches!(state.removed.find(&key.peer), Some(Err(_))) {
        return Err(Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand recorded a removal for this machine that this version can't read."));
    }
    Ok((key, removal_rev_of(model, offer.initiator_machine)))
}

/// Step 2 (responder): refuses self-pairing, writes down the pending exchange by BOTH identities BEFORE trusting,
/// and returns its [`PairHandle`] and [`PairCommit`]. The initiator is NOT yet trusted by `lets_in` until `commit_pair_remote` runs!
pub fn accept_pair_offer(cx: &mut Cx<'_>, offer: PairOffer, responder_key: PublicKey, responder_addresses: &[Line]) -> Result<(PairHandle, PairCommit), Refusal> {
    let (key, rev) = preflight_offer(cx.model, &offer, responder_key)?;
    let self_id = key.local;
    let state = &cx.model[Machines];
    let name = pairing::pick_responder_name(&state.records, &state.pending, &offer.initiator_name, key.peer);
    let attempt = next_pair_attempt(cx);
    let started_removal_clock = current_removal_clock(cx);
    let empty = Line::new("").expect("empty");
    let (os, arch) = clean_os_arch(offer.initiator_os.as_str(), offer.initiator_arch.as_str(), &empty, &empty);

    let pending = PendingPair {
        key: key.clone(),
        attempt,
        initiator_attempt: offer.initiator_attempt,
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
        started_removal_clock,
        created: cx.now().wall,
    };
    consent::invalidate(cx, key.peer);
    cx.model[Machines].pending.insert(key.clone(), pending);

    let setup = cx.model.engine.setup();
    let commit = PairCommit {
        initiator_attempt: offer.initiator_attempt,
        responder_attempt: attempt,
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
    Ok((PairHandle { key, attempt }, commit))
}

/// Step 3 (initiator): commits the paired [`Record`] locally from a pending exchange after verifying
/// side/stage, unique attempt token, peer identity & key binding (when known), no self-pairing, and no intervening removal.
pub fn commit_pair_local(cx: &mut Cx<'_>, handle: &PairHandle, commit: PairCommit) -> Result<MachineId, Refusal> {
    let self_id = cx.model.engine.machine();
    let local_key = cx.model[Machines].local_key.get(&()).copied();
    pairing::check_not_self(self_id, local_key, commit.responder_machine, commit.responder_key)?;

    let Some(pending) = cx.model[Machines].pending.get(&handle.key).cloned() else {
        return Err(Refusal::new(ErrorCode::Gone, "That pairing exchange is no longer pending."));
    };
    if pending.side != PairSide::Initiator || pending.stage != PairStage::Started {
        return Err(Refusal::new(ErrorCode::BadArguments, "That pending pairing exchange cannot be committed locally."));
    }
    if pending.attempt != handle.attempt || commit.initiator_attempt != pending.attempt {
        return Err(Refusal::new(ErrorCode::Gone, "That pairing commit belongs to an older or superseded attempt."));
    }
    if let Some((bound_peer, bound_key)) = pending.bound_peer() {
        if commit.responder_machine != bound_peer {
            return Err(Refusal::new(ErrorCode::NotDeckhand, "Pairing commit machine identity does not match the pending exchange."));
        }
        if commit.responder_key != bound_key {
            return Err(Refusal::new(ErrorCode::NotDeckhand, "Pairing commit public key does not match the pending exchange."));
        }
    }

    // Verify neither the placeholder nor the real peer identity was removed *after* this pairing started.
    pairing::check_not_removed_since(&cx.model[Machines].removed, handle.key.peer, pending.removal_rev)?;
    if pending.bound_peer().is_none() {
        if matches!(cx.model[Machines].removed.find(&commit.responder_machine), Some(Err(_))) {
            return Err(Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand recorded a removal for this machine that this version can't read."));
        }
        let peer_removed_clock = cx.model[Machines].journal.get(&commit.responder_machine).map_or(0, |j| j.last_removed_clock);
        if peer_removed_clock > pending.started_removal_clock {
            return Err(Refusal::new(ErrorCode::Gone, "This machine was removed while pairing was under way."));
        }
        if cx.model[Machines].records.get(&commit.responder_machine).is_some() {
            return Err(Refusal::new(ErrorCode::AlreadyExists, "This machine is already paired."));
        }
    }

    {
        let state = &cx.model[Machines];
        pairing::check_capacity(&state.records, &state.pending, commit.responder_machine)?;
        pairing::check_peer_reservation(&state.records, &state.pending, commit.responder_machine, commit.responder_key, Some(&handle.key))?;
        if pairing::name_taken(&state.records, &state.pending, pending.name.as_str(), Some(handle.key.peer)) {
            return Err(Refusal::new(ErrorCode::AlreadyExists, format!("A machine is already called {}.", pending.name)));
        }
    }

    let empty = Line::new("").expect("empty");
    let (os, arch) = clean_os_arch(commit.responder_os.as_str(), commit.responder_arch.as_str(), &empty, &empty);
    let addresses = if commit.responder_addresses.is_empty() { pending.addresses } else { pairing::clean_pair_addresses(&commit.responder_addresses) };

    let existing = record_of(cx.model, commit.responder_machine);
    let record = Record {
        machine: commit.responder_machine,
        public_key: commit.responder_key,
        name: existing.map(|r| r.name.clone()).unwrap_or(pending.name),
        how: pending.how,
        addresses,
        os,
        arch,
        version: commit.responder_version,
        managed: commit.responder_managed,
        runs_without_login: commit.responder_runs_without_login,
        enabled: existing.is_none_or(|r| r.enabled),
        update: existing.and_then(|r| r.update.clone()),
    };
    // A worker can still be waiting for confirmation. Removal must cancel that wait, too.
    if cx.model[Machines].ssh.get(&handle.key.peer) != Some(&SshStatus::Running(handle.attempt)) {
        cx.model[Machines].ssh.remove(&handle.key.peer);
    }
    cx.model[Machines].pending.remove(&handle.key);
    consent::invalidate(cx, commit.responder_machine);
    publish_pair(cx, record);
    Ok(commit.responder_machine)
}

/// Step 4 (responder): finalizes trust once the initiator confirms its local commit, verifying
/// responder side/stage, unique attempt token, `expected_removal_rev` (from `PairCommit.responder_removal_rev`),
/// and guaranteed name uniqueness.
pub fn commit_pair_remote(cx: &mut Cx<'_>, handle: &PairHandle, expected_removal_rev: u64) -> Result<MachineId, Refusal> {
    let self_id = cx.model.engine.machine();
    let local_key = cx.model[Machines].local_key.get(&()).copied();
    let Some(pending) = cx.model[Machines].pending.get(&handle.key).cloned() else {
        return Err(Refusal::new(ErrorCode::Gone, "That pairing exchange is no longer pending."));
    };
    if pending.side != PairSide::Responder || pending.stage != PairStage::PeerCommitted {
        return Err(Refusal::new(ErrorCode::BadArguments, "Only a responder pending exchange can be finalized on the remote side."));
    }
    if pending.attempt != handle.attempt {
        return Err(Refusal::new(ErrorCode::Gone, "That pairing confirmation belongs to an older or superseded attempt."));
    }
    if pending.removal_rev != expected_removal_rev {
        return Err(Refusal::new(ErrorCode::Gone, "That pairing confirmation carries a stale removal revision."));
    }
    let Some((peer, peer_key)) = pending.bound_peer() else {
        return Err(Refusal::new(ErrorCode::BadArguments, "Pending pairing lacks the peer's public key."));
    };
    pairing::check_not_self(self_id, local_key, peer, peer_key)?;
    pairing::check_not_removed_since(&cx.model[Machines].removed, peer, expected_removal_rev)?;

    let final_name = {
        let state = &cx.model[Machines];
        pairing::check_capacity(&state.records, &state.pending, peer)?;
        pairing::check_peer_reservation(&state.records, &state.pending, peer, peer_key, Some(&handle.key))?;
        if pairing::name_taken(&state.records, &state.pending, pending.name.as_str(), Some(peer)) {
            pairing::pick_responder_name(&state.records, &state.pending, &pending.name, peer)
        } else {
            pending.name
        }
    };

    let empty = Line::new("").expect("empty");
    let existing = record_of(cx.model, peer);
    let record = Record {
        machine: peer,
        public_key: peer_key,
        name: existing.map(|r| r.name.clone()).unwrap_or(final_name),
        how: existing.map(|r| r.how.clone()).unwrap_or(pending.how),
        addresses: pending.addresses,
        os: pending.os.unwrap_or_else(|| empty.clone()),
        arch: pending.arch.unwrap_or(empty),
        version: pending.version,
        managed: pending.managed,
        runs_without_login: pending.runs_without_login,
        enabled: existing.is_none_or(|r| r.enabled),
        update: existing.and_then(|r| r.update.clone()),
    };
    cx.model[Machines].pending.remove(&handle.key);
    publish_pair(cx, record);
    Ok(peer)
}

/// Both commits pin the same identity on repair. Addresses belong to the race, not the
/// authenticated connection. A pending retry reads the new candidates when its timer fires.
fn publish_pair(cx: &mut Cx<'_>, record: Record) {
    let peer = record.machine;
    let changed = record_of(cx.model, peer).is_some_and(|old| old.addresses != record.addresses);
    cx.model[Machines].records.insert(peer, record);
    let can_dial = outbound_peer(cx.model, peer).is_some();
    let wall = cx.now().wall;
    let link = ensure_link(cx, peer);
    if changed && link.current_gen().is_none() {
        if !can_dial && (link.retry_at.is_some() || link.state == MachineState::Reconnecting) {
            link.stop_for_disabled(wall);
            cx.model[Machines].pending_effects.remove(&peer);
        } else if link.dial.take().is_some() {
            queue_reconnect(cx, peer);
        }
    }
    sync_journal(cx, peer);
    tell_news(cx, News::Paired(peer));
}

/// Cancels a pending pairing exchange ONLY if its attempt token still matches `handle.attempt`,
/// so a delayed cancel from an earlier attempt can never delete a newer attempt for the same machine.
pub fn cancel_pair(cx: &mut Cx<'_>, handle: &PairHandle) -> bool {
    if !cx.model[Machines].pending.get(&handle.key).is_some_and(|p| p.attempt == handle.attempt) {
        return false;
    }
    consent::invalidate(cx, handle.key.peer);
    cx.model[Machines].ssh.remove(&handle.key.peer);
    cx.model[Machines].pending.remove(&handle.key).is_some()
}

/// Inspects a lingering pending exchange by its `(local, peer)` key.
pub fn pending_pair_of<'a>(model: &'a Model, pair_key: &PairKey) -> Option<&'a PendingPair> {
    model[Machines].pending.get(pair_key)
}

/// Returns the [`PairHandle`] (including unique attempt token) for an active pending pairing with `peer`.
pub fn pending_handle_of(model: &Model, peer: MachineId) -> Option<PairHandle> {
    let key = PairKey { local: model.engine.machine(), peer };
    let pending = model[Machines].pending.get(&key)?;
    Some(PairHandle { key, attempt: pending.attempt })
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
    let enabled = outbound_peer(cx.model, machine).is_some();
    let triggered = cx.model[Machines].links.change(&machine).is_some_and(|link| link.request_connect(now, enabled));
    if triggered {
        queue_reconnect(cx, machine);
    }
    Ok(())
}

/// Call once when the outgoing driver starts, after restore. Responders need an explicit Connect.
pub fn seed_reconnects(cx: &mut Cx<'_>) {
    let state = &cx.model[Machines];
    let ids: Vec<_> = state
        .links
        .iter()
        .filter(|(id, link)| link.state == MachineState::Offline && link.retry_at.is_none() && outbound_peer(cx.model, **id).is_some_and(|rec| rec.how.target().is_some()))
        .map(|(id, _)| *id)
        .collect();
    for machine in ids {
        let now = cx.now().mono;
        if ensure_link(cx, machine).request_connect(now, true) {
            queue_reconnect(cx, machine);
        }
    }
}

/// A single race across all candidates, not an adopted connection or a durable generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dial {
    machine: MachineId,
    number: u64,
    until: Moment,
}

/// Claim a drained Reconnect. The initial race gets 15 seconds in total, not per candidate.
pub fn begin_dial(cx: &mut Cx<'_>, machine: MachineId) -> Option<Dial> {
    outbound_peer(cx.model, machine)?;
    let until = cx.now().mono.after(Duration::from_secs(15));
    let state = &mut cx.model[Machines];
    let link = state.links.get(&machine)?;
    if link.state != MachineState::Reconnecting || link.dial.is_some() || link.retry_at.is_some() || state.pending_effects.get(&machine).is_some_and(|batch| batch.reconnect_due) {
        return None;
    }
    let number = state.last_dial.get(&()).copied().unwrap_or(0).checked_add(1).expect("dial number overflow");
    state.last_dial.insert((), number);
    let dial = Dial { machine, number, until };
    state.links.change(&machine).expect("paired").dial = Some(dial);
    Some(dial)
}

/// Check ownership before offering a candidate or committing the winner.
pub fn dial_current(model: &Model, dial: Dial) -> bool {
    model[Machines].links.get(&dial.machine).is_some_and(|link| link.dial == Some(dial)) && outbound_peer(model, dial.machine).is_some()
}

/// A lost race has no ConnGen to close and no requests to mark uncertain.
pub fn on_dial_failed(cx: &mut Cx<'_>, dial: Dial) -> bool {
    if !dial_current(cx.model, dial) {
        return false;
    }
    let now = cx.now();
    cx.model[Machines].links.change(&dial.machine).expect("current").dial_failed(now.mono, now.wall);
    true
}

/// Adopt only after the entire race succeeds. Send the hello only after this unit commits.
pub fn adopt_dial(cx: &mut Cx<'_>, dial: Dial) -> Result<(ConnGen, Hello), Refusal> {
    if cx.now().mono >= dial.until || !dial_current(cx.model, dial) {
        return Err(Refusal::new(ErrorCode::Stale, "This connection attempt is no longer current."));
    }
    adopt_connection(cx, dial.machine)
}

/// Register the transport's replacement monitor on adoption. Pass the last observed heartbeat
/// in the writer's monotonic clock, or None on a cadence change. Monitor failure calls on_disconnect.
pub fn on_link_health(cx: &mut Cx<'_>, machine: MachineId, conn_gen: ConnGen, viewer_attached: bool, heard_at: Option<Moment>) {
    if !is_current_gen(cx.model, machine, conn_gen) {
        return;
    }
    let now = cx.now();
    let link = cx.model[Machines].links.change(&machine).expect("current");
    let was = link.state;
    link.monitor_health(viewer_attached, heard_at, now.mono, now.wall);
    if link.state != was {
        mirror::offers(cx, machine);
    }
}

/// Atomically adopts a new outbound connection to `machine`, bumping durable `ConnGen` in one unit.
pub fn adopt_connection(cx: &mut Cx<'_>, machine: MachineId) -> Result<(ConnGen, Hello), Refusal> {
    if !cx.model[Machines].is_enabled() {
        return Err(machines_off(cx));
    }
    let Some(rec) = cx.model[Machines].records.get(&machine) else {
        return Err(no_such_machine(machine));
    };
    if !rec.enabled {
        return Err(Refusal::new(ErrorCode::NotAccepting, "This machine is disabled."));
    }
    if matches!(cx.model[Machines].ssh.get(&machine), Some(SshStatus::Stopped(MachineState::Offline, _))) {
        cx.model[Machines].ssh.remove(&machine);
    }
    let self_id = cx.model.engine.machine();
    let setup = cx.model.engine.setup();
    let (local_name, local_version) = (setup.name.clone(), setup.version.clone());
    let now = cx.now().mono;
    pages::cut(cx, machine);
    update::cut(cx, machine);
    plugins::remote_offers(cx, machine, Default::default());
    pass_on::cut(cx, machine, false);
    let (conn_gen, hello) = {
        let link = ensure_link(cx, machine);
        link.adopt_connection(self_id, local_name, local_version, now)
    };
    cx.model[Machines].pending_effects.remove(&machine);
    sync_journal(cx, machine);
    tell_news(cx, News::Connected(machine, conn_gen));
    Ok((conn_gen, hello))
}

/// Dispatches an outbound command on `machine`'s current connection `conn_gen`.
pub fn dispatch_on_link(cx: &mut Cx<'_>, machine: MachineId, conn_gen: ConnGen, command: Command) -> Result<(RequestId, ClientMessage), Refusal> {
    if cx.model[Machines].links.get(&machine).is_none() {
        return Err(no_such_machine(machine));
    }
    if !cx.model[Machines].links.get(&machine).is_some_and(|l| l.is_current(conn_gen)) {
        return Err(Refusal::new(ErrorCode::Stale, "This machine connection has already been replaced."));
    }
    let out = cx.model[Machines].links.change(&machine).expect("checked").dispatch(conn_gen, command)?;
    sync_journal(cx, machine);
    Ok(out)
}

/// Queues `request.outcome` probes on `conn_gen` for any requests left `Uncertain` after a link cut.
pub fn probe_unknown(cx: &mut Cx<'_>, machine: MachineId, conn_gen: ConnGen) -> Vec<ClientMessage> {
    if !cx.model[Machines].links.get(&machine).is_some_and(|l| l.is_current(conn_gen)) {
        return Vec::new();
    }
    let probes = cx.model[Machines].links.change(&machine).expect("checked").resume.probe_uncertain(conn_gen);
    if !probes.is_empty() {
        sync_journal(cx, machine);
    }
    probes
}

/// Processes an inbound `CoreMessage` from `machine` on connection `conn_gen`.
pub fn on_core_message(cx: &mut Cx<'_>, machine: MachineId, conn_gen: ConnGen, msg: CoreMessage, encoded_bytes: usize) -> Result<LinkEffects, PeerViolation> {
    // Check ownership BEFORE `links.change` so stale/disconnected messages never clone LiveLink or dirty Live tables.
    if !cx.model[Machines].links.get(&machine).is_some_and(|l| l.is_current(conn_gen)) {
        return Ok(LinkEffects { ignored: true, ..LinkEffects::default() });
    }
    let refresh = matches!(&msg, CoreMessage::ViewFull(_) | CoreMessage::ViewDelta(_)) || link_state(cx.model, machine) == Some(MachineState::Stale);
    let answer = match &msg {
        CoreMessage::Result(it) => Some(it.id),
        CoreMessage::Finished(it) => Some(it.id),
        _ => None,
    };
    if answer.is_some_and(|id| cx.model[Machines].forwards.get(&(machine, id)).is_some_and(|f| !f.sent)) {
        return Err(PeerViolation(Refusal::new(ErrorCode::BadMessage, "That request has not left this machine.")));
    }
    let now = cx.now();
    let enabled = outbound_peer(cx.model, machine).is_some();
    let mut effects = cx.model[Machines].links.change(&machine).expect("checked").on_core_message(conn_gen, msg, encoded_bytes, now.mono, now.wall, enabled)?;
    if effects.core_info.is_some() {
        let updates = envelope::updates(cx.model, machine);
        envelope::prune(cx, machine, &updates);
        effects.send.splice(0..0, updates);
    }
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
        update::confirmed(cx, machine);
    }
    if let Some((old_gen, next_state)) = effects.disconnected {
        publish_disconnect(cx, machine, old_gen, next_state);
    } else {
        sync_journal(cx, machine);
    }
    if refresh {
        mirror::offers(cx, machine);
    }
    if effects.mirror_updated {
        mirror::refreshed(cx, machine);
        alerts::refreshed(cx, machine);
        tell_news(cx, News::MirrorUpdated(machine, conn_gen));
    }
    if let Some(change) = &effects.terminal {
        terminals::changed(cx, change);
    }
    pass_on::delivered(cx, machine, conn_gen, &effects);
    Ok(effects)
}

/// A damaged view pipe has no revision to acknowledge. Keep the frozen picture, and use
/// the existing whole-view retry timer. Neither a heartbeat nor a disconnect happened.
pub fn on_view_broken(cx: &mut Cx<'_>, machine: MachineId, conn_gen: ConnGen) {
    let Some(link) = cx.model[Machines].links.get(&machine) else { return };
    if !link.is_current(conn_gen) || !link.subscribed_views || link.gate.full_retry_at().is_some() {
        return;
    }
    let now = cx.now().mono;
    cx.model[Machines].links.change(&machine).expect("checked").gate.fail_full(now);
    mirror::offers(cx, machine);
}

/// Processes a completed `ViewLarge` payload from `machine` on `conn_gen`.
pub fn on_view_large(cx: &mut Cx<'_>, machine: MachineId, conn_gen: ConnGen, at: ViewRev, bytes: &[u8]) -> LinkEffects {
    if !cx.model[Machines].links.get(&machine).is_some_and(|l| l.is_current(conn_gen)) {
        return LinkEffects { ignored: true, ..LinkEffects::default() };
    }
    let now = cx.now().mono;
    let effects = cx.model[Machines].links.change(&machine).expect("checked").on_view_large(conn_gen, at, bytes, now);
    sync_journal(cx, machine);
    mirror::offers(cx, machine);
    if effects.mirror_updated {
        mirror::refreshed(cx, machine);
        alerts::refreshed(cx, machine);
        tell_news(cx, News::MirrorUpdated(machine, conn_gen));
    }
    pass_on::delivered(cx, machine, conn_gen, &effects);
    effects
}

/// Handles a disconnect/failure of connection `conn_gen` to `machine`. Ignored if `conn_gen` is stale or already disconnected!
pub fn on_disconnect(cx: &mut Cx<'_>, machine: MachineId, conn_gen: ConnGen, next_state: MachineState, problem: Option<Line>, said: Option<Text>) -> bool {
    if !cx.model[Machines].links.get(&machine).is_some_and(|l| l.is_current(conn_gen)) {
        return false;
    }
    let now = cx.now();
    let enabled = outbound_peer(cx.model, machine).is_some();
    let applied = cx.model[Machines].links.change(&machine).expect("checked").on_disconnect(conn_gen, next_state, problem, said, now.mono, now.wall, enabled);
    if applied {
        publish_disconnect(cx, machine, conn_gen, next_state);
    }
    applied
}

/// The receiver alone decides whether a fresh Linux installation can accept this authenticated attempt.
/// Nothing changes until the same exchange is confirmed, including the user's choice of reachability.
pub fn may_pair_here(model: &Model, first_install: bool) -> bool {
    let state = &model[Machines];
    if !state.is_enabled() {
        return false;
    }
    state.is_reachable()
        || (first_install
            && model.engine.setup().os.as_str() == "linux"
            && state.settings.find(&()).is_none()
            && state.records.is_empty()
            && !state.records.has_unread()
            && state.removed.is_empty()
            && !state.removed.has_unread())
}

/// A removed peer must start a new Pair, not continue an old Repair. A verified first install
/// is the only case where the receiver need not already allow connections.
pub fn may_accept_ssh(model: &Model, hub: MachineId, repair: bool, first_install: bool) -> bool {
    may_pair_here(model, first_install && !repair) && (!repair || removal_rev_of(model, hub) == 0 || record_of(model, hub).is_some() || pending_handle_of(model, hub).is_some())
}

/// A failed store commit takes back both changes together. No SSH message can turn a previous refusal into consent.
pub fn confirm_ssh(cx: &mut Cx<'_>, handle: &PairHandle, rev: u64, first_install: bool) -> Result<MachineId, Refusal> {
    if !may_pair_here(cx.model, first_install) {
        return Err(Refusal::new(ErrorCode::NotAccepting, "Turn on Allow other machines to connect there."));
    }
    let machine = commit_pair_remote(cx, handle, rev)?;
    if !is_reachable(cx.model) {
        MachineSetReachable { on: true }.run(cx).map(drop)?;
    }
    Ok(machine)
}

/// A retry is always explicit. Only a newly committed Pair or Repair may start SSH.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SshStatus {
    Queued,
    Running(u64),
    Stopped(MachineState, &'static str),
}

/// Take one request for a worker, after its command has committed. Its handle travels with every reply.
pub fn take_ssh(cx: &mut Cx<'_>) -> Option<PendingPair> {
    let machine = cx.model[Machines].ssh.iter().find_map(|(id, status)| (*status == SshStatus::Queued).then_some(*id))?;
    let key = PairKey { local: cx.model.engine.machine(), peer: machine };
    let pending = pending_pair_of(cx.model, &key)?.clone();
    cx.model[Machines].ssh.insert(machine, SshStatus::Running(pending.attempt));
    Some(pending)
}

/// The attempt number stays the same when the placeholder gives way to the actual identity.
pub fn ssh_running(model: &Model, attempt: u64) -> bool {
    model[Machines].ssh.iter().any(|(_, state)| *state == SshStatus::Running(attempt))
}

/// Check again after each trip outside the core, including a login or a repair.
pub fn ssh_current(model: &Model, handle: &PairHandle) -> Result<(), Refusal> {
    let state = &model[Machines];
    if state.is_enabled()
        && state.ssh.get(&handle.key.peer) == Some(&SshStatus::Running(handle.attempt))
        && state.pending.get(&handle.key).is_some_and(|p| p.side == PairSide::Initiator && p.stage == PairStage::Started && p.attempt == handle.attempt)
    {
        return Ok(());
    }
    Err(Refusal::new(ErrorCode::Gone, "This pairing or repair is no longer wanted."))
}

/// Reserve the real identity *before* the installer can change anything. A placeholder may never turn into a repair.
pub fn bind_ssh(cx: &mut Cx<'_>, handle: &PairHandle, peer: MachineId, public: PublicKey) -> Result<(PairHandle, PairOffer), Refusal> {
    ssh_current(cx.model, handle)?;
    let state = &cx.model[Machines];
    let mut pair = state.pending.get(&handle.key).expect("current").clone();
    let local = cx.model.engine.machine();
    let own = local_public_key(cx.model).ok_or_else(not_paired)?;
    check_not_self(local, Some(own), peer, public)?;
    let key = PairKey { local, peer };
    if let Some(bound) = pair.bound_peer() {
        if bound != (peer, public) {
            return Err(Refusal::new(ErrorCode::NotDeckhand, "The identity of this machine changed."));
        }
    } else if state.records.find(&peer).is_some() || (key != handle.key && state.pending.find(&key).is_some()) {
        return Err(Refusal::new(ErrorCode::AlreadyExists, "This machine is already paired or pairing."));
    }
    pairing::check_peer_reservation(&state.records, &state.pending, peer, public, Some(&handle.key))?;
    pairing::check_not_removed_since(&state.removed, handle.key.peer, pair.removal_rev)?;
    if state.records.has_unread()
        || state.pending.has_unread()
        || matches!(state.removed.find(&peer), Some(Err(_)))
        || matches!(state.journal.find(&peer), Some(Err(_)))
        || state.journal.get(&peer).is_some_and(|j| j.last_removed_clock > pair.started_removal_clock)
    {
        return Err(Refusal::new(ErrorCode::Gone, "A machine was removed or its record cannot be read."));
    }
    pair.peer_key = Some(public);
    pair.key = key.clone();
    pair.removal_rev = removal_rev_of(cx.model, peer);
    consent::invalidate(cx, peer);
    cx.model[Machines].pending.remove(&handle.key);
    cx.model[Machines].ssh.remove(&handle.key.peer);
    cx.model[Machines].pending.insert(key.clone(), pair);
    cx.model[Machines].ssh.insert(peer, SshStatus::Running(handle.attempt));
    let setup = cx.model.engine.setup();
    let offer = PairOffer {
        initiator_attempt: handle.attempt,
        initiator_machine: local,
        initiator_key: own,
        initiator_name: setup.name.clone(),
        initiator_addresses: vec![],
        initiator_os: setup.os.clone(),
        initiator_arch: setup.arch.clone(),
        initiator_version: setup.version.clone(),
        initiator_managed: setup.managed,
        initiator_runs_without_login: Some(setup.runs_without_login),
    };
    Ok((PairHandle { key, attempt: handle.attempt }, offer))
}

/// The last confirmation or direct dial can fail after the local save. Never give that result to a new pairing.
pub fn ssh_finished(cx: &mut Cx<'_>, handle: &PairHandle, rev: u64, failure: Option<(MachineState, &'static str)>) -> Result<(), Refusal> {
    let machine = handle.key.peer;
    if pending_handle_of(cx.model, machine).is_some() || cx.model[Machines].ssh.get(&machine) != Some(&SshStatus::Running(handle.attempt)) {
        return Err(no_such_machine(machine));
    }
    complete_login(cx, machine, rev)?;
    cx.model[Machines].ssh.remove(&machine);
    if let Some((state, problem)) = failure {
        cx.model[Machines].ssh.insert(machine, SshStatus::Stopped(state, problem));
    }
    Ok(())
}

/// Only a fixed explanation reaches views, never an SSH transcript. A login opens a shell, it grants nothing.
pub fn ssh_stopped(cx: &mut Cx<'_>, handle: &PairHandle, state: MachineState, message: &'static str) -> Result<(), Refusal> {
    ssh_current(cx.model, handle)?;
    if state == MachineState::NeedsLogin {
        sessions::login_shell(cx)?;
    }
    cx.model[Machines].ssh.insert(handle.key.peer, SshStatus::Stopped(state, message));
    Ok(())
}

impl Handle<Machines> for MachineRepair {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let peer = self.machine;
        let key = PairKey { local: cx.model.engine.machine(), peer };
        let pending = pending_pair_of(cx.model, &key).filter(|p| p.side == PairSide::Initiator).cloned();
        if self.cancel == Some(true) {
            if pending.is_none() && matches!(cx.model[Machines].ssh.get(&peer), Some(SshStatus::Running(_))) {
                cx.model[Machines].ssh.remove(&peer);
                return Ok(Done {}.into());
            }
            let pair = pending.ok_or_else(|| no_such_machine(peer))?;
            cancel_pair(cx, &PairHandle { key, attempt: pair.attempt });
            return Ok(Done {}.into());
        }
        if !is_enabled(cx.model) {
            return Err(machines_off(cx));
        }
        if record_of(cx.model, peer).is_some_and(|rec| !rec.enabled) {
            return Err(Refusal::new(ErrorCode::NotAccepting, "This machine is disabled."));
        }
        if cx.model[Machines].updates.get(&peer).is_some() {
            return Err(Refusal::new(ErrorCode::Busy, "An update is already in progress."));
        }
        if matches!(cx.model[Machines].ssh.get(&peer), Some(SshStatus::Queued | SshStatus::Running(_))) {
            return Err(Refusal::new(ErrorCode::AlreadyExists, "Pairing or repair is already under way."));
        }
        if let Some(mut pair) = pending {
            if pair.stage == PairStage::NeedsPairing {
                pairing::check_pending_capacity(&cx.model[Machines].pending, &key)?;
                pair.stage = PairStage::Started;
            }
            pair.initiator_attempt = next_pair_attempt(cx);
            pair.attempt = pair.initiator_attempt;
            cx.model[Machines].pending.insert(key, pair);
        } else {
            let record = record_of(cx.model, peer).cloned().ok_or_else(|| no_such_machine(peer))?;
            if record.how.target().is_none() || cx.model[Machines].pending.find(&key).is_some() {
                return Err(Refusal::new(ErrorCode::BadArguments, "This machine cannot be repaired over SSH."));
            }
            begin_pair_with_identity(cx, peer, record.public_key, record.name.as_str(), record.how, &record.addresses)?;
        }
        cx.model[Machines].ssh.insert(peer, SshStatus::Queued);
        Ok(Done {}.into())
    }
}

// ---- Command handlers

impl Handle<Machines> for MachineSetEnabled {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let mut settings = cx.model[Machines].settings_mut();
        if settings.enabled == self.on && cx.model[Machines].settings.find(&()).is_some_and(|r| r.is_ok()) {
            return Ok(Done {}.into());
        }
        if !self.on {
            bump_global_revoke(cx);
            end_incoming(cx, None, "Machines are turned off in Settings.");
            cx.model[Machines].ssh.remove_each(|_, _| true);
            cx.model[Machines].consent.remove(&());
            cx.model[Machines].pending.remove_each(|_, pending| pending.side == PairSide::Responder);
        }
        settings.enabled = self.on;
        cx.model[Machines].settings.insert((), settings);
        if self.on {
            seed_reconnects(cx);
        } else {
            let wall = cx.now().wall;
            let ids: Vec<MachineId> = cx.model[Machines].links.iter().map(|(id, _)| *id).collect();
            for id in ids {
                cx.model[Machines].pending_effects.remove(&id);
                terminals::removed(cx, id);
                let old = cx.model[Machines].links.change(&id).and_then(|link| link.stop_for_disabled(wall));
                if let Some(old_gen) = old {
                    publish_disconnect(cx, id, old_gen, MachineState::Offline);
                } else {
                    sync_journal(cx, id);
                }
            }
        }
        tell_news(cx, News::SettingsChanged { enabled: settings.enabled, reachable: settings.reachable });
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
        if settings.reachable == self.on && cx.model[Machines].settings.find(&()).is_some_and(|r| r.is_ok()) {
            return Ok(Done {}.into());
        }
        settings.reachable = self.on;
        cx.model[Machines].settings.insert((), settings);
        if !self.on {
            bump_global_revoke(cx);
            // A re-enable must not revive an unconfirmed incoming offer.
            cx.model[Machines].consent.remove(&());
            cx.model[Machines].pending.remove_each(|_, pending| pending.side == PairSide::Responder);
            end_incoming(cx, None, "This machine no longer allows other machines to connect.");
        }
        tell_news(cx, News::SettingsChanged { enabled: settings.enabled, reachable: settings.reachable });
        Ok(Done {}.into())
    }
}

impl Handle<Machines> for MachinePair {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<MachineReply> {
        if !cx.model[Machines].is_enabled() {
            return Err(machines_off(cx));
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
        let name = if explicit_name.is_empty() || explicit_name == self.target.as_str().trim() || explicit_name == target.as_str() {
            // Never fall back to the raw SSH target (which contains username/address and would leak in browser/remote views).
            let def = default_name(target.as_str());
            let state = &cx.model[Machines];
            pairing::disambiguate_name(&state.records, &state.pending, &def, None)
        } else {
            let valid = validate_name(&explicit_name)?;
            let state = &cx.model[Machines];
            if pairing::name_taken(&state.records, &state.pending, valid.as_str(), None) {
                return Err(Refusal::new(ErrorCode::AlreadyExists, format!("A machine is already called {valid}.")));
            }
            valid
        };

        let self_id = cx.model.engine.machine();
        let peer = {
            // Allocate placeholder peer id until R7's SSH exchange provides the peer's real identity & key.
            let mut candidate = MachineId([0; 8]);
            let mut found = false;
            for _ in 0..64 {
                let raw = random_u64(cx);
                let id = MachineId(raw.to_be_bytes());
                let state = &cx.model[Machines];
                if id != self_id && state.records.find(&id).is_none() && !state.pending.iter().any(|(k, _)| k.peer == id) {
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
        let attempt = next_pair_attempt(cx);
        let started_removal_clock = current_removal_clock(cx);
        let rev = pairing::removal_rev(&cx.model[Machines].removed, peer);
        let pending = PendingPair {
            key: key.clone(),
            attempt,
            initiator_attempt: attempt,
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
            started_removal_clock,
            created: cx.now().wall,
        };
        cx.model[Machines].pending.insert(key, pending);
        cx.model[Machines].ssh.insert(peer, SshStatus::Queued);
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
        let removed_key = cx.model[Machines].records.remove(&self.machine).map(|r| r.public_key);
        let had_record = removed_key.is_some();
        let had_pending = cx.model[Machines].pending.remove(&pair_key).is_some();
        if !had_record && !had_pending {
            return Err(no_such_machine(self.machine));
        }
        pages::cut(cx, self.machine);
        update::cut(cx, self.machine);
        plugins::forget_remote(cx, self.machine);
        consent::invalidate(cx, self.machine);
        if let Some(key) = removed_key {
            bump_peer_revoke(cx, key);
        }
        // Durable removal tombstone: a cancel, late login, or late commit can NEVER undo this removal.
        pairing::bump_removal(&mut cx.model[Machines].removed, self.machine);
        let clock = next_removal_clock(cx);

        // Preserve monotonic `last_gen` in durable journal across remove + re-pair while clearing request obligations!
        let prev_gen = cx.model[Machines].links.get(&self.machine).map(LiveLink::last_gen).unwrap_or(0).max(cx.model[Machines].journal.get(&self.machine).map_or(0, |j| j.last_gen));
        cx.model[Machines].journal.insert(self.machine, MachineJournal { last_gen: prev_gen, last_removed_clock: clock, slots: Vec::new() });

        pass_on::cut(cx, self.machine, true);
        mirror::remove(cx, self.machine);
        terminals::removed(cx, self.machine);
        cx.model[Machines].alerts.remove(&self.machine);
        cx.model[Machines].visited.remove_each(|(machine, _), _| *machine == self.machine);
        envelope::withdraw(cx, self.machine);
        // Only remove takes the frozen mirror picture, held results, pending effects, and live link away.
        cx.model[Machines].ssh.remove(&self.machine);
        cx.model[Machines].links.remove(&self.machine);
        cx.model[Machines].pending_effects.remove(&self.machine);

        end_incoming(cx, Some(self.machine), "This machine was removed.");

        tell_news(cx, News::Removed(self.machine));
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
        let enabled = outbound_peer(cx.model, self.machine).is_some();
        let triggered = cx.model[Machines].links.change(&self.machine).is_some_and(|link| waits_for_user(link.state) && link.request_connect(now, enabled));
        if triggered {
            queue_reconnect(cx, self.machine);
        }
        tell_news(cx, News::Renamed(self.machine));
        Ok(Done {}.into())
    }
}

impl Handle<Machines> for MachineConnect {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        if !cx.model[Machines].is_enabled() {
            return Err(machines_off(cx));
        }
        let Some(rec) = cx.model[Machines].records.get(&self.machine) else {
            let key = PairKey { local: cx.model.engine.machine(), peer: self.machine };
            if cx.model[Machines].pending.get(&key).is_some_and(|p| p.stage == PairStage::NeedsPairing) {
                return Err(Refusal::new(ErrorCode::NotAccepting, "Pair this machine again before connecting."));
            }
            return Err(no_such_machine(self.machine));
        };
        if !rec.enabled {
            return Err(Refusal::new(ErrorCode::NotAccepting, "This machine is disabled."));
        }
        if outbound_peer(cx.model, self.machine).is_none() {
            return Err(Refusal::new(ErrorCode::MachineOffline, "This machine has no usable address."));
        }
        let now = cx.now().mono;
        let triggered = ensure_link(cx, self.machine).request_connect(now, true);
        if triggered {
            queue_reconnect(cx, self.machine);
        }
        Ok(Done {}.into())
    }
}

impl Handle<Machines> for SessionMarkAllRead {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<CountReply> {
        pass_on::mark_all(cx)
    }
}

fn end_incoming(cx: &mut Cx<'_>, peer: Option<MachineId>, reason: &'static str) {
    let incoming: Vec<_> =
        cx.model.engine.links().filter_map(|(id, link)| matches!(link.caller, Some(Caller::UserElsewhere { machine }) if peer.is_none_or(|p| p == machine)).then_some(*id)).collect();
    for link in incoming {
        cx.end_link(link, Refusal::new(ErrorCode::NotAccepting, reason));
    }
}

fn bump_global_revoke(cx: &mut Cx<'_>) {
    let next = cx.model[Machines].global_revoke_epoch.get(&()).copied().unwrap_or(0).saturating_add(1);
    cx.model[Machines].global_revoke_epoch.insert((), next);
}

fn bump_peer_revoke(cx: &mut Cx<'_>, key: PublicKey) {
    let next = cx.model[Machines].peer_revoke_epoch.get(&key).copied().unwrap_or(0).saturating_add(1);
    cx.model[Machines].peer_revoke_epoch.insert(key, next);
}

fn next_pair_attempt(cx: &mut Cx<'_>) -> u64 {
    let mut c = cx.model[Machines].counters.get(&()).copied().unwrap_or_default();
    c.pair_attempt = c.pair_attempt.checked_add(1).expect("pair attempt counter overflow");
    cx.model[Machines].counters.insert((), c);
    c.pair_attempt
}

fn current_removal_clock(cx: &Cx<'_>) -> u64 {
    cx.model[Machines].counters.get(&()).map_or(0, |c| c.removal_clock)
}

fn next_removal_clock(cx: &mut Cx<'_>) -> u64 {
    let mut c = cx.model[Machines].counters.get(&()).copied().unwrap_or_default();
    c.removal_clock = c.removal_clock.checked_add(1).expect("removal clock counter overflow");
    cx.model[Machines].counters.insert((), c);
    c.removal_clock
}

fn sync_journal(cx: &mut Cx<'_>, machine: MachineId) {
    let Some(link) = cx.model[Machines].links.get(&machine) else {
        return;
    };
    let last_removed_clock = cx.model[Machines].journal.get(&machine).map_or(0, |j| j.last_removed_clock);
    let next = link.to_journal(last_removed_clock);
    if cx.model[Machines].journal.get(&machine) != Some(&next) {
        cx.model[Machines].journal.insert(machine, next);
    }
}

fn publish_disconnect(cx: &mut Cx<'_>, machine: MachineId, conn_gen: ConnGen, next_state: MachineState) {
    if matches!(next_state, MachineState::Refused | MachineState::NeedsLogin) {
        terminals::removed(cx, machine);
    }
    pages::cut(cx, machine);
    update::cut(cx, machine);
    plugins::remote_offers(cx, machine, Default::default());
    pass_on::cut(cx, machine, false);
    clear_conn_effects(cx, machine, conn_gen);
    sync_journal(cx, machine);
    tell_news(cx, News::Disconnected(machine, conn_gen, next_state));
}

fn queue_reconnect(cx: &mut Cx<'_>, machine: MachineId) {
    let mut eff = cx.model[Machines].pending_effects.get(&machine).cloned().unwrap_or_default();
    eff.reconnect_due = true;
    cx.model[Machines].pending_effects.insert(machine, eff);
    tell_news(cx, News::ReconnectDue(machine));
}

fn queue_subscribe_whole(cx: &mut Cx<'_>, machine: MachineId, conn_gen: ConnGen) {
    let mut eff = cx.model[Machines].pending_effects.get(&machine).cloned().unwrap_or_default();
    eff.subscribe_whole = Some(conn_gen);
    cx.model[Machines].pending_effects.insert(machine, eff);
    tell_news(cx, News::SubscribeWholeDue(machine, conn_gen));
}

fn queue_send(cx: &mut Cx<'_>, machine: MachineId, conn_gen: ConnGen, messages: Vec<ClientMessage>) {
    if messages.is_empty() {
        return;
    }
    let mut eff = cx.model[Machines].pending_effects.get(&machine).cloned().unwrap_or_default();
    match &mut eff.send {
        Some((existing_gen, existing)) if *existing_gen == conn_gen => {
            if matches!(messages.first(), Some(ClientMessage::Visitor(_))) {
                existing.splice(0..0, messages);
            } else {
                existing.extend(messages);
            }
        }
        slot => *slot = Some((conn_gen, messages)),
    }
    cx.model[Machines].pending_effects.insert(machine, eff);
}

fn clear_conn_effects(cx: &mut Cx<'_>, machine: MachineId, conn_gen: ConnGen) {
    if let Some(mut eff) = cx.model[Machines].pending_effects.get(&machine).cloned() {
        let mut changed = eff.frames.iter().any(|(stream, _)| stream.generation() == conn_gen);
        eff.frames.retain(|(stream, _)| stream.generation() != conn_gen);
        if eff.subscribe_whole == Some(conn_gen) {
            eff.subscribe_whole = None;
            changed = true;
        }
        if eff.send.as_ref().is_some_and(|(g, _)| *g == conn_gen) {
            eff.send = None;
            changed = true;
        }
        if changed {
            if eff.is_empty() {
                cx.model[Machines].pending_effects.remove(&machine);
            } else {
                cx.model[Machines].pending_effects.insert(machine, eff);
            }
        }
    }
}

#[cfg(test)]
std::thread_local! {
    static TEST_NEWS: std::cell::RefCell<Vec<News>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
pub(super) fn take_test_news() -> Vec<News> {
    TEST_NEWS.with(|log| std::mem::take(&mut *log.borrow_mut()))
}

fn tell_news(cx: &mut Cx<'_>, news: News) {
    #[cfg(test)]
    TEST_NEWS.with(|log| log.borrow_mut().push(news.clone()));
    cx.tell(news);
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

stubs! {}

#[cfg(test)]
mod ssh_tests {
    use super::{
        proofs::{TwoCores, confirm_ok, line},
        *,
    };
    use crate::engine::testing::{Ends, Heard};

    #[test]
    fn initial_linux_pairing_cannot_override_a_later_refusal_or_enable_a_mac() {
        let mut t = TwoCores::new();
        assert!(!may_pair_here(t.a.model(), true));
        assert!(!may_pair_here(t.b.model(), false));
        let (_, offer) = t.a.commits(|cx| begin_pair_with_identity(cx, t.id_b, t.key_b, "peer", PairedHow::Direct, &[])).unwrap();
        let (handle, commit) = t.b.commits(|cx| accept_pair_offer(cx, offer, t.key_b, &[])).unwrap();
        assert!(may_pair_here(t.b.model(), true));
        assert!(!is_reachable(t.b.model()));
        let confirm = |cx: &mut Cx<'_>| confirm_ssh(cx, &handle, commit.responder_removal_rev, true);
        t.b.there.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "No space."));
        assert_eq!(t.b.commits(confirm).unwrap_err().code(), ErrorCode::DiskFull);
        t.b.there.0.borrow_mut().trouble = None;
        assert!(!is_reachable(t.b.model()) && record_of(t.b.model(), t.id_a).is_none());
        t.b.asks(&mut t.win_b, MachineSetReachable { on: false });
        assert_eq!(t.b.answer(&mut t.win_b), Heard::Done);
        assert!(t.b.commits(confirm).is_err());
        super::proofs::enable_reachable(&mut t.b, &mut t.win_b);
        assert!(t.b.commits(confirm).is_err(), "re-enabling must not revive the old offer");
        t.b.asks(&mut t.win_b, MachineSetEnabled { on: false });
        assert_eq!(t.b.answer(&mut t.win_b), Heard::Done);
        assert!(!may_pair_here(t.b.model(), true));
        t.b.asks(&mut t.win_b, MachineSetReachable { on: false });
        assert_eq!(t.b.answer(&mut t.win_b), Heard::Done);
        t.b.restart(Ends::Killed);
        assert!(t.b.commits(confirm).is_err());
        assert!(!is_reachable(t.b.model()));
    }

    #[test]
    fn login_opens_only_an_empty_local_shell() {
        let mut t = TwoCores::new();
        t.a.attaches();
        t.a.does(|cx| crate::launch::users_environment(cx, [("SHELL".into(), "/bin/sh".into())].into()));
        t.a.asks(&mut t.win_a, MachinePair { target: line("example.invalid"), name: None });
        let machine = t.a.reply::<MachinePair>(&mut t.win_a).machine;
        t.a.commits(|cx| Ok(take_ssh(cx).unwrap())).unwrap();
        let handle = pending_handle_of(t.a.model(), machine).unwrap();
        t.a.commits(|cx| ssh_stopped(cx, &handle, MachineState::NeedsLogin, "Log in")).unwrap();
        t.a.holder(|holder| holder.reads_all());
        let w = t.a.there.0.borrow();
        let starts = w.holder.starting();
        assert_eq!(starts.len(), 1);
        assert_eq!(w.holder.launch(starts[0]).argv, ["/bin/sh"]);
        assert!(w.holder.got(starts[0]).0.is_empty());
    }

    #[test]
    fn a_late_login_or_repair_cannot_reverse_a_removal() {
        let mut t = TwoCores::new();
        t.pair_both();
        let machine = t.id_b;
        t.a.asks(&mut t.win_a, MachineRepair { machine, cancel: None });
        assert_eq!(t.a.answer(&mut t.win_a), Heard::Done);
        let job = t.a.commits(|cx| Ok(take_ssh(cx).unwrap())).unwrap();
        let handle = PairHandle { key: job.key, attempt: job.attempt };
        assert!(ssh_current(t.a.model(), &handle).is_ok());
        t.a.commits(|cx| ssh_stopped(cx, &handle, MachineState::Offline, "Interrupted")).unwrap();
        t.a.asks(&mut t.win_a, MachineRepair { machine, cancel: None });
        assert_eq!(t.a.answer(&mut t.win_a), Heard::Done);
        let job = t.a.commits(|cx| Ok(take_ssh(cx).unwrap())).unwrap();
        assert!(!ssh_running(t.a.model(), handle.attempt));
        assert!(t.a.commits(|cx| bind_ssh(cx, &handle, machine, t.key_b)).is_err());
        let handle = PairHandle { key: job.key, attempt: job.attempt };
        assert!(ssh_running(t.a.model(), handle.attempt));
        t.a.asks(&mut t.win_a, MachineRemove { machine });
        confirm_ok(&mut t.a, &mut t.win_a);
        assert!(!ssh_running(t.a.model(), handle.attempt));
        for _ in 0..2 {
            assert!(t.a.commits(|cx| ssh_stopped(cx, &handle, MachineState::NeedsLogin, "Log in")).is_err());
            assert!(t.a.commits(|cx| bind_ssh(cx, &handle, machine, t.key_b)).is_err());
            assert!(record_of(t.a.model(), machine).is_none());
            t.a.restart(Ends::Killed);
        }
    }

    #[test]
    fn reserve_before_install_and_settle_both_commits_after_a_cut() {
        let mut t = TwoCores::new();
        t.a.asks(&mut t.win_a, MachinePair { target: line("ssh example.invalid"), name: None });
        let machine = t.a.reply::<MachinePair>(&mut t.win_a).machine;
        let start = pending_handle_of(t.a.model(), machine).unwrap();
        t.a.commits(|cx| Ok(take_ssh(cx).unwrap())).unwrap();
        for (id, public) in [(t.id_a, t.key_b), (t.id_b, t.key_a)] {
            assert!(t.a.commits(|cx| bind_ssh(cx, &start, id, public)).is_err());
        }
        let (handle, offer) = t.a.commits(|cx| bind_ssh(cx, &start, t.id_b, t.key_b)).unwrap();
        assert!(pending_pair_of(t.a.model(), &start.key).is_none());
        let (remote, commit) = t.b.commits(|cx| accept_pair_offer(cx, offer, t.key_b, &[])).unwrap();
        assert!(record_of(t.a.model(), t.id_b).is_none() && record_of(t.b.model(), t.id_a).is_none());
        let wrong = PairCommit { responder_key: PublicKey([3; 32]), ..commit.clone() };
        assert!(t.a.commits(|cx| commit_pair_local(cx, &handle, wrong)).is_err());
        t.a.there.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "No space."));
        assert_eq!(t.a.commits(|cx| commit_pair_local(cx, &handle, commit.clone())).unwrap_err().code(), ErrorCode::DiskFull);
        t.a.there.0.borrow_mut().trouble = None;
        assert!(record_of(t.a.model(), t.id_b).is_none() && record_of(t.b.model(), t.id_a).is_none());
        assert!(ssh_current(t.a.model(), &handle).is_ok());
        t.b.restart(Ends::Killed);
        let rev = commit.responder_removal_rev;
        t.a.commits(|cx| commit_pair_local(cx, &handle, commit)).unwrap();
        t.b.commits(|cx| commit_pair_remote(cx, &remote, rev)).unwrap();
        assert_eq!(record_of(t.a.model(), t.id_b).unwrap().public_key, t.key_b);
        assert_eq!(record_of(t.b.model(), t.id_a).unwrap().public_key, t.key_a);
        t.a.asks(&mut t.win_a, MachinePair { target: line("alias.invalid"), name: None });
        let alias = t.a.reply::<MachinePair>(&mut t.win_a).machine;
        t.a.commits(|cx| Ok(take_ssh(cx).unwrap())).unwrap();
        let duplicate = pending_handle_of(t.a.model(), alias).unwrap();
        assert!(t.a.commits(|cx| bind_ssh(cx, &duplicate, t.id_b, t.key_b)).is_err());
        t.a.asks(&mut t.win_a, MachineRepair { machine: alias, cancel: Some(true) });
        assert_eq!(t.a.answer(&mut t.win_a), Heard::Done);
        assert!(ssh_current(t.a.model(), &duplicate).is_err());
    }
}
