//! Live client run, one bounded request slot per obligation (owning barrier & probe), and terminal stream resume.
//!
//! Ownership model:
//! - A **client run** (`ClientId`, `next_seq`, contiguous `received` watermark, live `completed` cache)
//!   is live-only: kept across same-process reconnects/open-link replacements, allocated fresh ONCE when
//!   creating a `LiveLink` after a hub restart, snapshot restore, or re-pair.
//! - A **request obligation** (`Slot` keyed by original `RequestId` in `slots`, bounded by `IN_FLIGHT_MAX`)
//!   is durable: survives hub restarts with its original `RequestId`, `CommandName`, and either unresolved
//!   obligation or validated held terminal payload.
//! - **Core invariant:** ONLY `dispatch` allocates a slot. Initial results, confirmations, `Finished`,
//!   replayed answers, and `request.outcome` probe replies mutate an existing slot in place -> zero
//!   barrier-full deadlock and at most 1 active probe per unresolved obligation.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    time::Duration,
};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::{
        Command, CommandName, Replied,
        desk::{AnsweredRequest, NoAnswer, RequestOutcome, RequestOutcomeReply},
    },
    error::{ErrorCode, Refusal},
    hello::{Again, Welcome},
    id::{ClientId, MachineId, RequestId, StoreEpoch},
    message::{ClientMessage, Final, Finally, Finished, NeedsConfirmation, Received, Request, ResultMessage, Said, WithReply},
    number::Count,
    version::OrNew,
    view::ViewRev,
};
use serde::{Deserialize, Serialize};

use super::{
    gate::{sanitize_untrusted, validate_reply_boundary},
    link::ConnGen,
};

/// Maximum concurrent request obligations (open + barrier-held terminals) per machine link.
pub const IN_FLIGHT_MAX: usize = 256;
/// Maximum recently retired request/probe ids remembered live for duplicate suppression.
pub const COMPLETED_MAX: usize = 1024;
/// Delay between follow-up `request.outcome` polls for a restored request that still reports `Running`
/// on a peer (whose `Finished` routes to the pre-restart `ClientRun`).
pub const OUTCOME_POLL_WAIT: Duration = Duration::from_secs(1);
/// Maximum buffered unacknowledged terminal input chunks per attachment.
pub const INPUT_BUFFER_MAX: usize = 1024;
/// Maximum outstanding output window per terminal attachment (256 KiB, `message.rs` promise 10).
pub const TERMINAL_CREDIT_MAX: u32 = 256 * 1024;

/// What mirrored view state must be applied before releasing a slot's pending progress or terminal outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coverage {
    /// Must reach `needs` on `conn_gen` (or any subsequent link's first whole view).
    OnLink(ConnGen, ViewRev),
    /// Must reach the first valid whole view of the next/current link regardless of `ViewRev`.
    NextWhole,
}

/// Validated terminal outcome held inside a [`Slot`] until covered by the mirrored view.
/// Externally tagged (NOT `#[serde(tag = ...)]`) because `Final` / `RequestOutcomeReply` carry `Typed` (`RawValue`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalOutcome {
    Final(Final),
    Reconciled(RequestOutcomeReply),
}

impl TerminalOutcome {
    // The live link still owes the window the answer once the view arrives. A restarted hub
    // may remember that the request ended, never the contents of a private reply.
    fn for_journal(&self, command: CommandName) -> Self {
        if !crate::engine::reply_is_secret(command) {
            return self.clone();
        }
        match self {
            Self::Final(Final::Ok(_)) | Self::Reconciled(RequestOutcomeReply::Done(_)) => {
                let answer = Box::new(Replied::Untold(command.as_str().into()));
                Self::Reconciled(RequestOutcomeReply::Done(AnsweredRequest { answer }))
            }
            Self::Final(Final::Refused(no)) => Self::Final(no.refusal.only_code().into()),
            Self::Reconciled(RequestOutcomeReply::Refused(no)) => Self::Final(no.refusal.only_code().into()),
            Self::Reconciled(RequestOutcomeReply::Unknown(_) | RequestOutcomeReply::NotRun(_) | RequestOutcomeReply::Running(_)) => self.clone(),
        }
    }
}

/// Non-terminal progress update held inside an open [`Slot`] until covered by the mirrored view.
#[derive(Debug, Clone, PartialEq)]
pub enum ProgressOutcome {
    Pending,
    NeedsConfirmation(NeedsConfirmation),
    Running(RequestOutcomeReply),
}

/// Unreleased non-terminal progress attached to an open [`Slot`].
#[derive(Debug, Clone, PartialEq)]
pub struct PendingProgress {
    pub outcome: ProgressOutcome,
    pub coverage: Coverage,
    pub order: u64,
}

/// Dispatch / reconciliation phase of an unresolved [`Slot`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenPhase {
    /// Sent on `ConnGen`; awaiting initial `Result` or `Finished`.
    Dispatched(ConnGen),
    /// Peer acknowledged `Pending` on this client run; awaiting `Finished`.
    Pending,
    /// Peer asked for user confirmation; awaiting `Finished`.
    NeedsConfirmation,
    /// Link dropped/replaced or hub restarted; outcome unknown until replayed or probed.
    Uncertain,
    /// One `request.outcome` probe is active on the current connection.
    Reconciling,
    /// Restored pre-restart request reported `Running`; awaiting `next_at` to issue follow-up `request.outcome`.
    Polling { next_at: Moment },
}

/// State of a single bounded request obligation slot.
#[derive(Debug, Clone, PartialEq)]
pub enum SlotState {
    /// Unresolved obligation; owns at most ONE active probe id and optional unreleased progress.
    Open { phase: OpenPhase, probe: Option<RequestId>, progress: Option<PendingProgress> },
    /// Validated terminal outcome waiting behind its `Coverage` barrier before release and slot retirement.
    HeldTerminal { terminal: TerminalOutcome, coverage: Coverage, order: u64 },
}

/// One bounded request obligation owned by [`RequestResume`].
#[derive(Debug, Clone, PartialEq)]
pub struct Slot {
    pub command: CommandName,
    pub state: SlotState,
}

/// Durable snapshot of one request obligation persisted in `Kept` storage across hub restarts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedSlot {
    pub id: RequestId,
    pub command: CommandName,
    /// Present when a validated terminal outcome was already received and held behind the `view_rev` barrier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<TerminalOutcome>,
}

/// A final result released from the `view_rev` barrier once its required view has been applied.
#[derive(Debug, Clone, PartialEq)]
pub struct ReleasedResult {
    pub id: RequestId,
    pub answer: Final,
}

/// Complete outbound messages and released deliveries produced by one inbound answer or view update.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ResumeBatch {
    /// Complete outbound batch to send (`Received` ack and any triggered `request.outcome` probes).
    pub send: Vec<ClientMessage>,
    /// Final results released from the barrier in arrival order.
    pub released: Vec<ReleasedResult>,
    /// Requests whose status became `Pending` (released from the barrier).
    pub pending: Vec<RequestId>,
    /// Requests awaiting user confirmation (released from the barrier).
    pub confirmations: Vec<(RequestId, NeedsConfirmation)>,
    /// Non-typed reconciled outcomes (`Done(Untold)`, `Running`, `NotRun`, `Unknown`) released from the barrier.
    pub reconciled: Vec<(RequestId, RequestOutcomeReply)>,
    /// True when an inbound message was a duplicate and produced no new slot state.
    pub duplicate: bool,
}

/// Normalized inbound answer unifying `CoreMessage::Result` and `CoreMessage::Finished` into one transition.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub id: RequestId,
    pub serial: Count,
    pub needs: ViewRev,
    pub said: Said,
}

impl From<ResultMessage> for Answer {
    fn from(msg: ResultMessage) -> Self {
        Self { id: msg.id, serial: msg.serial, needs: msg.needs, said: msg.result }
    }
}

impl From<Finished> for Answer {
    fn from(msg: Finished) -> Self {
        Self { id: msg.id, serial: msg.serial, needs: msg.needs, said: Said::Final(Finally { answer: msg.answer }) }
    }
}

/// Protocol violation by the peer that must close the link (`message.rs` promise 4).
#[derive(Debug, Clone, PartialEq)]
pub struct PeerViolation(pub Refusal);

/// Tracks one live client run and bounded durable request obligation slots for one paired machine.
#[derive(Debug, Clone, PartialEq)]
pub struct RequestResume {
    machine: MachineId,
    /// Live client run id (kept across same-process reconnects; allocated fresh on hub restart/re-pair).
    client_run: ClientId,
    /// Peer's current `StoreEpoch` as announced by its `Welcome`.
    peer_epoch: Option<StoreEpoch>,
    /// Next sequence number for outbound `RequestId`s on this live `client_run`.
    next_seq: u64,
    /// Highest **contiguous** answer serial received on this live run (`hello.run.received` & `Received`).
    received: Count,
    /// Out-of-order serials strictly above `received` (never advertised until gaps close).
    seen_ahead: BTreeSet<u64>,
    /// Advertised `Welcome.again.up_to` replay watermark; once `received >= up_to`, remaining `Uncertain` slots are probed.
    replay_until: Option<u64>,
    /// Connection generation that already received `Welcome` (a second welcome on the same generation is a violation).
    welcomed_gen: Option<ConnGen>,
    /// Monotonic arrival sequence for deterministic barrier release ordering.
    next_order: u64,
    /// Single bounded table of ALL open and barrier-held request obligations (`slots.len() <= IN_FLIGHT_MAX`).
    slots: BTreeMap<RequestId, Slot>,
    /// Live-only bounded cache of recently retired request/probe ids for duplicate suppression.
    completed: BTreeSet<RequestId>,
    completed_order: VecDeque<RequestId>,
}

impl RequestResume {
    pub fn new(machine: MachineId, client_run: ClientId) -> Self {
        Self {
            machine,
            client_run,
            peer_epoch: None,
            next_seq: 1,
            received: Count::default(),
            seen_ahead: BTreeSet::new(),
            replay_until: None,
            welcomed_gen: None,
            next_order: 1,
            slots: BTreeMap::new(),
            completed: BTreeSet::new(),
            completed_order: VecDeque::new(),
        }
    }

    /// Restores durable request obligations under a **fresh** live `client_run` (seq 1, watermark 0).
    ///
    /// Unresolved obligations start as `OpenPhase::Uncertain` (probed under their original `RequestId` on
    /// `Welcome`); validated held terminals wait for the new link's first valid whole view (`Coverage::NextWhole`).
    pub fn from_saved(machine: MachineId, client_run: ClientId, saved: Vec<SavedSlot>) -> Self {
        let mut resume = Self::new(machine, client_run);
        for item in saved.into_iter().take(IN_FLIGHT_MAX) {
            let state = match item.terminal {
                Some(terminal) => {
                    let order = resume.take_order();
                    SlotState::HeldTerminal { terminal: terminal.for_journal(item.command), coverage: Coverage::NextWhole, order }
                }
                None => SlotState::Open { phase: OpenPhase::Uncertain, probe: None, progress: None },
            };
            resume.slots.insert(item.id, Slot { command: item.command, state });
        }
        resume
    }

    /// Exports ONLY durable request obligations (never live `client_run`, `next_seq`, `received`, `completed`, or `probes`).
    pub fn to_saved(&self) -> Vec<SavedSlot> {
        let mut entries: Vec<(u64, RequestId, &Slot)> = self
            .slots
            .iter()
            .map(|(&id, slot)| {
                let order = match &slot.state {
                    SlotState::HeldTerminal { order, .. } => *order,
                    SlotState::Open { .. } => u64::MAX,
                };
                (order, id, slot)
            })
            .collect();
        entries.sort_by_key(|(order, id, _)| (*order, *id));
        entries
            .into_iter()
            .map(|(_, id, slot)| SavedSlot {
                id,
                command: slot.command,
                terminal: match &slot.state {
                    SlotState::HeldTerminal { terminal, .. } => Some(terminal.for_journal(slot.command)),
                    SlotState::Open { .. } => None,
                },
            })
            .collect()
    }

    pub fn client_run(&self) -> ClientId {
        self.client_run
    }

    pub fn received(&self) -> Count {
        self.received
    }

    pub fn peer_epoch(&self) -> Option<StoreEpoch> {
        self.peer_epoch
    }

    pub fn slots(&self) -> &BTreeMap<RequestId, Slot> {
        &self.slots
    }

    pub fn slot_count(&self) -> usize {
        self.slots.len()
    }

    pub fn held_terminal_count(&self) -> usize {
        self.slots.values().filter(|s| matches!(s.state, SlotState::HeldTerminal { .. })).count()
    }

    pub fn active_probe_count(&self) -> usize {
        self.slots.values().filter(|s| matches!(s.state, SlotState::Open { probe: Some(_), .. })).count()
    }

    pub fn is_completed(&self, id: RequestId) -> bool {
        self.completed.contains(&id)
    }

    pub fn completed_len(&self) -> usize {
        self.completed.len()
    }

    /// Earliest follow-up poll deadline for any restored request currently reporting `Running`.
    pub fn next_poll_deadline(&self) -> Option<Moment> {
        self.slots
            .values()
            .filter_map(|slot| match slot.state {
                SlotState::Open { phase: OpenPhase::Polling { next_at }, probe: None, .. } => Some(next_at),
                _ => None,
            })
            .min()
    }

    /// Allocates ONE slot and a fresh `RequestId` on `conn_gen`, enforcing `slots.len() < IN_FLIGHT_MAX`.
    /// This is the ONLY place a slot is ever allocated.
    pub fn dispatch(&mut self, conn_gen: ConnGen, command: Command) -> Result<(RequestId, ClientMessage), Refusal> {
        let Some(epoch) = self.peer_epoch else {
            return Err(Refusal::new(ErrorCode::MachineOffline, "That machine hasn't finished saying hello yet."));
        };
        if self.welcomed_gen != Some(conn_gen) {
            return Err(Refusal::new(ErrorCode::MachineOffline, "That machine isn't connected on this link."));
        }
        if self.slots.len() >= IN_FLIGHT_MAX {
            return Err(Refusal::new(ErrorCode::QueueFull, "Too many commands are already waiting on that machine."));
        }
        let id = self.alloc_id(epoch);
        let cmd_name = command.name();
        self.slots.insert(id, Slot { command: cmd_name, state: SlotState::Open { phase: OpenPhase::Dispatched(conn_gen), probe: None, progress: None } });
        Ok((id, ClientMessage::Command(Request { id, command })))
    }

    /// Handles `Welcome` on `conn_gen` (`message.rs` promise 4).
    ///
    /// - Moves any unresolved slots from prior connections to `OpenPhase::Uncertain` (keeping prior probe id
    ///   while advertised replay runs) and any prior-link `HeldTerminal` slots to `Coverage::NextWhole`.
    /// - Adopts `Again.after` watermark; processes advertised replay through `up_to`, then (or immediately if
    ///   there is no replay) retires unmatched predecessors and emits at most 1 probe per `Uncertain` slot.
    pub fn on_welcome(&mut self, conn_gen: ConnGen, welcome: &Welcome) -> Result<Vec<ClientMessage>, PeerViolation> {
        if self.welcomed_gen == Some(conn_gen) {
            return Err(PeerViolation(Refusal::new(ErrorCode::BadMessage, "Peer sent a second welcome on the same link.")));
        }
        self.welcomed_gen = Some(conn_gen);
        self.peer_epoch = Some(welcome.store_epoch);
        self.seen_ahead.clear();
        self.replay_until = None;

        for slot in self.slots.values_mut() {
            match &mut slot.state {
                SlotState::Open { phase, progress, .. } => {
                    let from_earlier = match *phase {
                        OpenPhase::Dispatched(sent_gen) => sent_gen < conn_gen,
                        OpenPhase::Pending | OpenPhase::NeedsConfirmation | OpenPhase::Reconciling | OpenPhase::Polling { .. } => true,
                        OpenPhase::Uncertain => false,
                    };
                    if from_earlier {
                        *phase = OpenPhase::Uncertain;
                        *progress = None;
                    }
                }
                SlotState::HeldTerminal { coverage, .. } => {
                    if matches!(*coverage, Coverage::OnLink(from_gen, _) if from_gen < conn_gen) {
                        *coverage = Coverage::NextWhole;
                    }
                }
            }
        }

        let our_received = self.received.get();
        let replay_up_to = match welcome.again {
            None => {
                self.received = Count::default();
                None
            }
            Some(Again { after, up_to }) => {
                if after.get() != our_received || our_received > up_to.get() {
                    self.received = after;
                }
                (self.received.get() < up_to.get()).then_some(up_to.get())
            }
        };

        if let Some(up_to) = replay_up_to {
            self.replay_until = Some(up_to);
            Ok(Vec::new())
        } else {
            Ok(self.probe_uncertain(conn_gen))
        }
    }

    /// Retires any unmatched predecessor probe on each `Uncertain` slot and issues at most ONE fresh
    /// `request.outcome` probe per `Uncertain` slot on `conn_gen`.
    pub fn probe_uncertain(&mut self, conn_gen: ConnGen) -> Vec<ClientMessage> {
        if self.welcomed_gen != Some(conn_gen) || self.replay_until.is_some() {
            return Vec::new();
        }
        let Some(epoch) = self.peer_epoch else {
            return Vec::new();
        };
        let targets: Vec<RequestId> = self.slots.iter().filter_map(|(&id, slot)| matches!(slot.state, SlotState::Open { phase: OpenPhase::Uncertain, .. }).then_some(id)).collect();
        let mut out = Vec::with_capacity(targets.len());
        for target in targets {
            let probe_id = self.alloc_id(epoch);
            let old = match self.slots.get_mut(&target) {
                Some(Slot { state: SlotState::Open { phase, probe, .. }, .. }) => {
                    *phase = OpenPhase::Reconciling;
                    probe.replace(probe_id)
                }
                _ => None,
            };
            if let Some(old_probe) = old {
                self.record_completed(old_probe);
            }
            out.push(ClientMessage::Command(Request { id: probe_id, command: RequestOutcome { request: target }.into() }));
        }
        out
    }

    /// Issues follow-up `request.outcome` probes on `conn_gen` for restored requests whose `Running` poll timer is due.
    pub fn due_probes(&mut self, conn_gen: ConnGen, now: Moment) -> Vec<ClientMessage> {
        if self.welcomed_gen != Some(conn_gen) {
            return Vec::new();
        }
        let Some(epoch) = self.peer_epoch else {
            return Vec::new();
        };
        let targets: Vec<RequestId> = self
            .slots
            .iter()
            .filter_map(|(&id, slot)| match slot.state {
                SlotState::Open { phase: OpenPhase::Polling { next_at }, probe: None, .. } if now >= next_at => Some(id),
                _ => None,
            })
            .collect();
        let mut out = Vec::with_capacity(targets.len());
        for target in targets {
            let probe_id = self.alloc_id(epoch);
            if let Some(Slot { state: SlotState::Open { phase, probe, .. }, .. }) = self.slots.get_mut(&target) {
                *phase = OpenPhase::Reconciling;
                *probe = Some(probe_id);
                out.push(ClientMessage::Command(Request { id: probe_id, command: RequestOutcome { request: target }.into() }));
            }
        }
        out
    }

    /// Link dropped: unresolved slots become `Uncertain` (keeping prior probe id for possible replay on reconnect);
    /// held terminals become `Coverage::NextWhole` (next link's first whole view releases them).
    pub fn on_disconnect(&mut self, conn_gen: ConnGen) {
        if self.welcomed_gen == Some(conn_gen) {
            self.welcomed_gen = None;
        }
        self.replay_until = None;
        for slot in self.slots.values_mut() {
            match &mut slot.state {
                SlotState::Open { phase, progress, .. } => {
                    *phase = OpenPhase::Uncertain;
                    if let Some(p) = progress {
                        if matches!(p.outcome, ProgressOutcome::NeedsConfirmation(_)) {
                            p.coverage = Coverage::NextWhole;
                        } else {
                            *progress = None;
                        }
                    }
                }
                SlotState::HeldTerminal { coverage, .. } => {
                    *coverage = Coverage::NextWhole;
                }
            }
        }
    }

    /// ONE unified inbound answer transition for `ResultMessage` and `Finished` (including probe replies).
    ///
    /// Validates identity, command, reply IDs, and remote path boundaries BEFORE mutating any slot or
    /// advancing the contiguous `received` watermark. Always returns the ENTIRE outbound batch (`Received` + probes)
    /// plus any immediately-covered deliveries.
    pub fn on_answer(&mut self, conn_gen: ConnGen, answer: impl Into<Answer>, now: Moment, covers: impl Fn(Coverage) -> bool) -> Result<ResumeBatch, PeerViolation> {
        self.check_welcomed(conn_gen)?;
        let msg = answer.into();

        if self.completed.contains(&msg.id) {
            return Ok(ResumeBatch { send: self.commit_serial(conn_gen, msg.serial), duplicate: true, ..ResumeBatch::default() });
        }

        // Answer to an active `request.outcome` probe owned by an Open slot?
        if let Some(target) = self.find_probe_target(msg.id) {
            let prepared = self.prepare_probe(target, msg.said)?;
            if matches!(prepared, PreparedProbe::IgnoreNonFinal) {
                return Ok(ResumeBatch { send: self.commit_serial(conn_gen, msg.serial), duplicate: true, ..ResumeBatch::default() });
            }
            self.record_completed(msg.id);
            let order = self.take_order();
            let coverage = Coverage::OnLink(conn_gen, msg.needs);
            match prepared {
                PreparedProbe::IgnoreNonFinal => unreachable!(),
                PreparedProbe::Terminal(terminal) => {
                    if let Some(slot) = self.slots.get_mut(&target) {
                        slot.state = SlotState::HeldTerminal { terminal, coverage, order };
                    }
                }
                PreparedProbe::Running(outcome) => {
                    let same_run = target.client == self.client_run.0;
                    if let Some(Slot { state: SlotState::Open { phase, probe, progress }, .. }) = self.slots.get_mut(&target) {
                        *probe = None;
                        *phase = if same_run { OpenPhase::Pending } else { OpenPhase::Polling { next_at: now.after(OUTCOME_POLL_WAIT) } };
                        if !matches!(progress.as_ref().map(|p| &p.outcome), Some(ProgressOutcome::NeedsConfirmation(_))) {
                            *progress = Some(PendingProgress { outcome: ProgressOutcome::Running(outcome), coverage, order });
                        }
                    }
                }
            }
            let mut batch = self.drain_covered(covers);
            batch.send = self.commit_serial(conn_gen, msg.serial);
            return Ok(batch);
        }

        // Answer to a directly tracked slot?
        let cmd_name = match self.slots.get(&msg.id) {
            None => return Err(PeerViolation(Refusal::new(ErrorCode::BadMessage, "Peer answered a request id that this machine never sent."))),
            Some(Slot { state: SlotState::HeldTerminal { .. }, .. }) => {
                // Already received validated terminal answer (still waiting behind barrier): cleanly deduplicate.
                return Ok(ResumeBatch { send: self.commit_serial(conn_gen, msg.serial), duplicate: true, ..ResumeBatch::default() });
            }
            Some(Slot { command, state: SlotState::Open { .. } }) => *command,
        };

        // Pre-validate & sanitize payload BEFORE mutating slot or watermark.
        let prepared = match msg.said {
            Said::Final(mut finally) => {
                sanitize_final(self.machine, cmd_name, &mut finally.answer)?;
                PreparedDirect::Final(finally.answer)
            }
            Said::Pending(_) => PreparedDirect::Pending,
            Said::NeedsConfirmation(mut ask) => {
                sanitize_untrusted(self.machine, &mut ask).map_err(PeerViolation)?;
                PreparedDirect::NeedsConfirmation(ask)
            }
        };

        let order = self.take_order();
        let coverage = Coverage::OnLink(conn_gen, msg.needs);
        let retired_probe = match prepared {
            PreparedDirect::Final(final_answer) => {
                let slot = self.slots.get_mut(&msg.id).expect("slot exists");
                let old_probe = match &mut slot.state {
                    SlotState::Open { probe, .. } => probe.take(),
                    SlotState::HeldTerminal { .. } => None,
                };
                slot.state = SlotState::HeldTerminal { terminal: TerminalOutcome::Final(final_answer), coverage, order };
                old_probe
            }
            PreparedDirect::Pending => {
                if let Some(Slot { state: SlotState::Open { phase, progress, .. }, .. }) = self.slots.get_mut(&msg.id) {
                    *phase = OpenPhase::Pending;
                    *progress = Some(PendingProgress { outcome: ProgressOutcome::Pending, coverage, order });
                }
                None
            }
            PreparedDirect::NeedsConfirmation(ask) => {
                if let Some(Slot { state: SlotState::Open { phase, progress, .. }, .. }) = self.slots.get_mut(&msg.id) {
                    *phase = OpenPhase::NeedsConfirmation;
                    *progress = Some(PendingProgress { outcome: ProgressOutcome::NeedsConfirmation(ask), coverage, order });
                }
                None
            }
        };
        if let Some(old_probe) = retired_probe {
            self.record_completed(old_probe);
        }

        let mut batch = self.drain_covered(covers);
        batch.send = self.commit_serial(conn_gen, msg.serial);
        Ok(batch)
    }

    /// Drains every slot whose progress or terminal outcome is covered by `covers`, in arrival order.
    /// Releasing non-terminal progress retains its `Open` slot; releasing a `HeldTerminal` retires its slot.
    pub fn drain_covered(&mut self, covers: impl Fn(Coverage) -> bool) -> ResumeBatch {
        let mut ready: Vec<(u64, RequestId)> = self
            .slots
            .iter()
            .filter_map(|(&id, slot)| match &slot.state {
                SlotState::HeldTerminal { coverage, order, .. } if covers(*coverage) => Some((*order, id)),
                SlotState::Open { progress: Some(p), .. } if covers(p.coverage) => Some((p.order, id)),
                _ => None,
            })
            .collect();
        ready.sort_by_key(|(order, id)| (*order, *id));

        let mut batch = ResumeBatch::default();
        for (_, id) in ready {
            let is_terminal = matches!(self.slots.get(&id), Some(Slot { state: SlotState::HeldTerminal { .. }, .. }));
            if is_terminal {
                if let Some(Slot { state: SlotState::HeldTerminal { terminal, .. }, .. }) = self.slots.remove(&id) {
                    self.record_completed(id);
                    match terminal {
                        TerminalOutcome::Final(answer) => batch.released.push(ReleasedResult { id, answer }),
                        TerminalOutcome::Reconciled(outcome) => batch.reconciled.push((id, outcome)),
                    }
                }
            } else if let Some(Slot { state: SlotState::Open { progress, .. }, .. }) = self.slots.get_mut(&id)
                && let Some(p) = progress.take()
            {
                match p.outcome {
                    ProgressOutcome::Pending => batch.pending.push(id),
                    ProgressOutcome::NeedsConfirmation(ask) => batch.confirmations.push((id, ask)),
                    ProgressOutcome::Running(outcome) => batch.reconciled.push((id, outcome)),
                }
            }
        }
        batch
    }

    /// Checks all slot, probe, completion cache, and contiguous serial invariants.
    pub fn check(&self) {
        assert!(self.slots.len() <= IN_FLIGHT_MAX, "slots exceeded IN_FLIGHT_MAX");
        assert!(self.completed.len() <= COMPLETED_MAX, "completed exceeded COMPLETED_MAX");
        assert_eq!(self.completed.len(), self.completed_order.len(), "completed set/queue out of sync");
        let mut seen_probes = BTreeSet::new();
        for (&id, slot) in &self.slots {
            assert!(!self.completed.contains(&id), "request {id} is simultaneously in slots and completed");
            if let SlotState::Open { probe: Some(probe_id), .. } = slot.state {
                assert!(seen_probes.insert(probe_id), "duplicate active probe id {probe_id} across slots");
                assert!(!self.slots.contains_key(&probe_id), "probe id {probe_id} collides with a tracked slot");
                assert!(!self.completed.contains(&probe_id), "active probe id {probe_id} is already in completed");
            }
        }
        for &ahead in &self.seen_ahead {
            assert!(ahead > self.received.get(), "seen_ahead must stay strictly above contiguous received");
        }
    }

    pub(super) fn unsent(&mut self, id: RequestId) {
        self.slots.remove(&id);
    }
    fn alloc_id(&mut self, epoch: StoreEpoch) -> RequestId {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.checked_add(1).expect("request sequence overflow");
        RequestId { epoch, client: self.client_run.0, seq: seq.into() }
    }

    fn take_order(&mut self) -> u64 {
        let order = self.next_order;
        self.next_order = self.next_order.checked_add(1).expect("barrier order overflow");
        order
    }

    fn find_probe_target(&self, probe_id: RequestId) -> Option<RequestId> {
        self.slots.iter().find_map(|(&target, slot)| match slot.state {
            SlotState::Open { probe: Some(p), .. } if p == probe_id => Some(target),
            _ => None,
        })
    }

    fn record_completed(&mut self, id: RequestId) {
        if self.completed.insert(id) {
            self.completed_order.push_back(id);
            while self.completed_order.len() > COMPLETED_MAX {
                if let Some(old) = self.completed_order.pop_front() {
                    self.completed.remove(&old);
                }
            }
        }
    }

    fn check_welcomed(&self, conn_gen: ConnGen) -> Result<(), PeerViolation> {
        if self.welcomed_gen != Some(conn_gen) {
            return Err(PeerViolation(Refusal::new(ErrorCode::BadMessage, "Peer sent an answer before welcome on this link.")));
        }
        Ok(())
    }

    fn commit_serial(&mut self, conn_gen: ConnGen, serial: Count) -> Vec<ClientMessage> {
        let mut outbound = Vec::new();
        if let Some(ack) = self.advance_serial(serial) {
            outbound.push(ack);
        }
        if let Some(up_to) = self.replay_until
            && self.received.get() >= up_to
        {
            self.replay_until = None;
            outbound.extend(self.probe_uncertain(conn_gen));
        }
        outbound
    }

    fn advance_serial(&mut self, serial: Count) -> Option<ClientMessage> {
        let n = serial.get();
        if n == 0 || n <= self.received.get() {
            return None;
        }
        if n == self.received.get() + 1 {
            let mut cur = n;
            while self.seen_ahead.remove(&(cur + 1)) {
                cur += 1;
            }
            self.received = Count::new(cur).expect("serial fits in Count");
            Some(ClientMessage::Received(Received { serial: self.received }))
        } else {
            self.seen_ahead.insert(n);
            None
        }
    }

    fn prepare_probe(&self, target: RequestId, said: Said) -> Result<PreparedProbe, PeerViolation> {
        let answer = match said {
            Said::Final(finally) => finally.answer,
            Said::Pending(_) | Said::NeedsConfirmation(_) => return Ok(PreparedProbe::IgnoreNonFinal),
        };
        let Some(slot) = self.slots.get(&target) else {
            return Ok(PreparedProbe::IgnoreNonFinal);
        };
        let outcome = match answer {
            Final::Ok(_) => answer.read::<RequestOutcome>().map_err(|_| PeerViolation(Refusal::new(ErrorCode::BadMessage, "Peer returned a malformed request.outcome reply.")))?,
            Final::Refused(_) => RequestOutcomeReply::Unknown(NoAnswer {}),
        };
        match outcome {
            RequestOutcomeReply::Done(done) => {
                if matches!(done.answer.as_ref(), Replied::Untold(_)) {
                    return Ok(PreparedProbe::Terminal(TerminalOutcome::Reconciled(RequestOutcomeReply::Done(done))));
                }
                let Some((replied_cmd, reply)) = replied_command_and_typed(done.answer.as_ref()) else {
                    return Ok(PreparedProbe::Terminal(TerminalOutcome::Reconciled(RequestOutcomeReply::Done(done))));
                };
                if replied_cmd != slot.command.as_str() {
                    return Err(PeerViolation(Refusal::new(ErrorCode::BadMessage, "Peer returned a request.outcome reply for a different command.")));
                }
                let mut final_ans = Final::Ok(WithReply { reply });
                sanitize_final(self.machine, slot.command, &mut final_ans)?;
                Ok(PreparedProbe::Terminal(TerminalOutcome::Final(final_ans)))
            }
            RequestOutcomeReply::Refused(refused) => {
                if let OrNew::Known(cmd) = refused.command
                    && cmd != slot.command
                {
                    return Err(PeerViolation(Refusal::new(ErrorCode::BadMessage, "Peer returned a request.outcome refusal for a different command.")));
                }
                Ok(PreparedProbe::Terminal(TerminalOutcome::Final(refused.refusal.into())))
            }
            RequestOutcomeReply::Running(running) => Ok(PreparedProbe::Running(RequestOutcomeReply::Running(running))),
            other @ (RequestOutcomeReply::NotRun(_) | RequestOutcomeReply::Unknown(_)) => Ok(PreparedProbe::Terminal(TerminalOutcome::Reconciled(other))),
        }
    }
}

enum PreparedDirect {
    Final(Final),
    Pending,
    NeedsConfirmation(NeedsConfirmation),
}

enum PreparedProbe {
    IgnoreNonFinal,
    Terminal(TerminalOutcome),
    Running(RequestOutcomeReply),
}

/// Validates and tags every structured id AND enforces remote `FileArg`/`HostPath` boundaries on a
/// `Final::Ok` reply from `machine` for `command` (used identically for live and recovered replies).
pub fn sanitize_final(machine: MachineId, command: CommandName, answer: &mut Final) -> Result<(), PeerViolation> {
    if let Final::Ok(WithReply { reply }) = answer {
        let mut third = false;
        command
            .ids_in_reply(reply, &mut |id_machine| {
                third |= id_machine.replace(machine).is_some();
            })
            .map_err(|_| PeerViolation(Refusal::new(ErrorCode::BadMessage, "Peer returned a malformed reply for this command.")))?;
        if third {
            return Err(PeerViolation(Refusal::new(ErrorCode::MixedMachines, "That machine sent an id belonging to another machine.")));
        }
        validate_reply_boundary(command, reply).map_err(PeerViolation)?;
    }
    Ok(())
}

fn replied_command_and_typed(replied: &Replied) -> Option<(String, deckhand_protocol::json::Typed)> {
    let val = serde_json::to_value(replied).ok()?;
    let cmd = val.get("command")?.as_str()?.to_owned();
    let reply = val.get("reply")?.clone();
    let typed = serde_json::from_value(reply).ok()?;
    Some((cmd, typed))
}

// ---- terminal input by sequence number & output by byte offset

/// One piece of terminal input sent from this machine to the peer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputChunk {
    /// Byte offset at the start of this chunk in the attachment's input stream.
    pub offset: u64,
    /// `true` for user keystrokes (`Frame::Data`), `false` for terminal reports (`Frame::Report`).
    pub by_user: bool,
    pub bytes: Vec<u8>,
}

/// Tracks terminal input by monotonic offset and attachment generation across link cuts (`message.rs` promise 10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputStream {
    conn_gen: Option<ConnGen>,
    attach_id: Option<u64>,
    run: Option<String>,
    next_offset: u64,
    acked_offset: u64,
    refused_seen: u64,
    takes: bool,
    unacked: VecDeque<InputChunk>,
}

impl InputStream {
    pub fn new() -> Self {
        Self { conn_gen: None, attach_id: None, run: None, next_offset: 0, acked_offset: 0, refused_seen: 0, takes: false, unacked: VecDeque::new() }
    }

    pub fn run(&self) -> Option<&str> {
        self.run.as_deref()
    }

    pub fn acked_offset(&self) -> u64 {
        self.acked_offset
    }

    pub fn next_offset(&self) -> u64 {
        self.next_offset
    }

    pub fn refused_seen(&self) -> u64 {
        self.refused_seen
    }

    pub fn unacked_len(&self) -> usize {
        self.unacked.len()
    }

    /// Enqueues bytes typed by the user (`by_user = true`) or terminal report (`by_user = false`).
    pub fn push(&mut self, by_user: bool, bytes: Vec<u8>) -> Result<InputChunk, Refusal> {
        if self.run.is_none() || !self.takes {
            return Err(Refusal::new(ErrorCode::NotNow, "The terminal isn't taking input right now."));
        }
        if bytes.is_empty() {
            return Err(Refusal::new(ErrorCode::BadArguments, "Empty input chunk."));
        }
        if self.unacked.len() >= INPUT_BUFFER_MAX {
            return Err(Refusal::new(ErrorCode::QueueFull, "Too much unacknowledged input is buffered."));
        }
        let chunk = InputChunk { offset: self.next_offset, by_user, bytes };
        self.next_offset = self.next_offset.saturating_add(chunk.bytes.len() as u64);
        self.unacked.push_back(chunk.clone());
        Ok(chunk)
    }

    /// Peer acknowledged `added` bytes of input via `Frame::Credit` on `(conn_gen, attach_id)`.
    pub fn on_ack(&mut self, conn_gen: ConnGen, attach_id: u64, added: u64) -> bool {
        if self.conn_gen != Some(conn_gen) || self.attach_id != Some(attach_id) {
            return false;
        }
        self.acked_offset = self.acked_offset.saturating_add(added).min(self.next_offset);
        self.trim_acked();
        true
    }

    /// Handles `TerminalAttached` on `(conn_gen, attach_id)`.
    pub fn on_attached(&mut self, conn_gen: ConnGen, attach_id: u64, run: &str, input: u64, refused: u64, takes: bool) -> (bool, Vec<InputChunk>) {
        if self.conn_gen.is_some_and(|cur| conn_gen < cur) {
            return (false, Vec::new());
        }
        self.conn_gen = Some(conn_gen);
        self.attach_id = Some(attach_id);
        let replaced = self.run.as_deref().is_some_and(|old| old != run);
        if replaced || self.run.is_none() {
            self.run = Some(run.to_owned());
            self.acked_offset = input;
            self.next_offset = input;
            self.refused_seen = refused;
            self.takes = takes;
            self.unacked.clear();
            return (replaced, Vec::new());
        }
        self.takes = takes;
        self.acked_offset = self.acked_offset.max(input).min(self.next_offset);
        self.trim_acked();
        if refused > self.refused_seen || !takes {
            self.refused_seen = refused;
            self.unacked.clear();
            self.next_offset = self.acked_offset;
            return (false, Vec::new());
        }
        (false, self.unacked.iter().cloned().collect())
    }

    fn trim_acked(&mut self) {
        while let Some(front) = self.unacked.front() {
            let end = front.offset.saturating_add(front.bytes.len() as u64);
            if end <= self.acked_offset {
                self.unacked.pop_front();
            } else if front.offset < self.acked_offset {
                let drop_n = (self.acked_offset - front.offset) as usize;
                let mut partial = self.unacked.pop_front().expect("just checked");
                partial.bytes.drain(..drop_n);
                partial.offset = self.acked_offset;
                self.unacked.push_front(partial);
                break;
            } else {
                break;
            }
        }
    }
}
impl Default for InputStream {
    fn default() -> Self {
        Self::new()
    }
}

/// Outcome of feeding output bytes into [`OutputStream`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputTake {
    /// New contiguous bytes to append, plus credit bytes accounted for return.
    Bytes(Vec<u8>),
    /// Duplicate bytes already seen (offset + len <= have); ignored safely (credit still accounted for return!).
    Duplicate,
    /// Gap detected (`offset > have`): caller must request a fresh snapshot / reattach.
    Gap { expected: u64, got: u64 },
    /// Frame belonged to a stale attachment generation; ignored safely.
    StaleAttachment,
}

/// Tracks terminal output by byte offset and credit per attachment generation (`message.rs` promise 10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputStream {
    conn_gen: ConnGen,
    attach_id: u64,
    run: Option<String>,
    have_offset: u64,
    has_picture: bool,
    outstanding_credit: u32,
}

impl OutputStream {
    pub fn new(conn_gen: ConnGen, attach_id: u64) -> Self {
        Self { conn_gen, attach_id, run: None, have_offset: 0, has_picture: false, outstanding_credit: 0 }
    }

    pub fn have_offset(&self) -> u64 {
        self.have_offset
    }

    pub fn has_picture(&self) -> bool {
        self.has_picture
    }

    pub fn outstanding_credit(&self) -> u32 {
        self.outstanding_credit
    }

    /// Rebinds to a new connection/attachment; old attachment credit NEVER transfers to the new stream!
    pub fn reattach(&mut self, conn_gen: ConnGen, attach_id: u64, run: &str) {
        let same_run = self.run.as_deref() == Some(run);
        self.conn_gen = conn_gen;
        self.attach_id = attach_id;
        self.outstanding_credit = 0;
        if !same_run {
            self.run = Some(run.to_owned());
            self.have_offset = 0;
            self.has_picture = false;
        }
    }

    /// Applies a snapshot at `offset`: resets `have_offset = offset` and marks picture available.
    pub fn on_snapshot(&mut self, conn_gen: ConnGen, attach_id: u64, offset: u64) -> bool {
        if conn_gen != self.conn_gen || attach_id != self.attach_id {
            return false;
        }
        self.have_offset = offset;
        self.has_picture = true;
        true
    }

    /// Applies an output `Data` frame at `offset`, deduplicating overlapping prefixes, conserving credit on duplicates, and detecting gaps.
    pub fn on_data(&mut self, conn_gen: ConnGen, attach_id: u64, offset: u64, bytes: &[u8]) -> OutputTake {
        if conn_gen != self.conn_gen || attach_id != self.attach_id {
            return OutputTake::StaleAttachment;
        }
        let end = offset.saturating_add(bytes.len() as u64);
        if end <= self.have_offset {
            self.outstanding_credit = self.outstanding_credit.saturating_add(bytes.len().min(u32::MAX as usize) as u32).min(TERMINAL_CREDIT_MAX);
            return OutputTake::Duplicate;
        }
        if offset > self.have_offset {
            return OutputTake::Gap { expected: self.have_offset, got: offset };
        }
        let skip = (self.have_offset - offset) as usize;
        let fresh = bytes[skip..].to_vec();
        self.have_offset = end;
        self.has_picture = true;
        self.outstanding_credit = self.outstanding_credit.saturating_add(bytes.len().min(u32::MAX as usize) as u32).min(TERMINAL_CREDIT_MAX);
        OutputTake::Bytes(fresh)
    }

    /// Consumes credit to return to the peer only if `conn_gen` and `attach_id` still match the active attachment.
    pub fn take_credit(&mut self, conn_gen: ConnGen, attach_id: u64) -> u32 {
        if conn_gen != self.conn_gen || attach_id != self.attach_id {
            return 0;
        }
        std::mem::take(&mut self.outstanding_credit)
    }
}
