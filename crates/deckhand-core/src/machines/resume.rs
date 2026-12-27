//! Ordering, deduplication, and resume for requests, terminal input sequences, and output offsets across link cuts.
//!
//! Plain synchronous state machines tested in two-core `World` proofs:
//! - Outbound requests keep their original `RequestId` and `CommandName` (persisted across hub restarts);
//!   a dropped link after dispatch leaves them `Unknown` (reconciled via `Welcome.again` or `request.outcome`),
//!   NEVER falsely reporting `machine_offline` ("nothing done") and NEVER resending under a new id.
//! - Contiguous `received` serial tracking (`message.rs` promise 4).
//! - Reply id tagging via `CommandName::ids_in_reply` on both live and recovered answers.
//! - Input stream tracking by sequence offset and attachment generation (preserving `Data` vs `Report`,
//!   never replaying into a replacement child, ignoring stale credits).
//! - Output stream tracking by byte offset and credit conservation (including complete duplicates).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use deckhand_protocol::{
    command::{
        Command, CommandName, Replied,
        desk::{RequestOutcome, RequestOutcomeReply},
    },
    error::{ErrorCode, Refusal},
    hello::{Again, Welcome},
    id::{ClientId, MachineId, RequestId, StoreEpoch},
    message::{ClientMessage, Final, Finished, NeedsConfirmation, Received, Request, ResultMessage, Said, WithReply},
    number::Count,
    view::ViewRev,
};
use serde::{Deserialize, Serialize};

use super::{gate::sanitize_untrusted, link::ConnGen};

/// Maximum concurrent in-flight outbound requests (plus held barrier results) per machine link.
pub const IN_FLIGHT_MAX: usize = 256;
/// Maximum recently completed request/probe ids remembered for duplicate suppression.
pub const COMPLETED_MAX: usize = 1024;
/// Maximum buffered unacknowledged terminal input chunks per attachment.
pub const INPUT_BUFFER_MAX: usize = 1024;
/// Maximum outstanding output window per terminal attachment (256 KiB, `message.rs` promise 10).
pub const TERMINAL_CREDIT_MAX: u32 = 256 * 1024;

/// State of an outbound request sent to a paired machine.
#[derive(Debug, Clone, PartialEq)]
pub enum FlightState {
    /// Sent on `sent_gen`; awaiting its initial `Result` (`final`, `pending`, or `needs_confirmation`).
    Dispatched,
    /// Peer acknowledged `pending` (still running there); awaiting `Finished`.
    Pending,
    /// Peer asked for user confirmation; awaiting `Finished` after accept/cancel.
    NeedsConfirmation(NeedsConfirmation),
    /// Link broke after dispatch; outcome is unknown until the peer replays it or answers `request.outcome`.
    Unknown,
    /// `request.outcome` has been dispatched on `current_gen` to reconcile this `Unknown` request.
    Reconciling { probe: RequestId },
    /// Final answer received from peer (may still be held in `ViewGate` waiting for its `view_rev`).
    Completed,
}

/// Record of one outbound command sent to a paired machine.
#[derive(Debug, Clone, PartialEq)]
pub struct InFlight {
    pub id: RequestId,
    pub command: CommandName,
    pub sent_gen: ConnGen,
    pub state: FlightState,
}

/// Durable snapshot of one outstanding request for hub crash recovery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedFlight {
    pub id: RequestId,
    pub command: CommandName,
}

/// Durable snapshot of [`RequestResume`] persisted in `Kept` storage so a hub restart mid-request
/// still reconciles the original `RequestId`s and contiguous `received` watermark.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedResume {
    pub client_run: ClientId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_epoch: Option<StoreEpoch>,
    pub next_seq: u64,
    pub received: Count,
    #[serde(default)]
    pub in_flight: Vec<SavedFlight>,
    #[serde(default)]
    pub completed: Vec<RequestId>,
    #[serde(default)]
    pub probes: Vec<(RequestId, RequestId)>,
}

/// An outcome returned by [`RequestResume`] when processing a `Welcome`, `Result`, or `Finished`.
#[derive(Debug, Clone, PartialEq)]
pub enum ResumeEvent {
    /// A final answer arrived and must pass through the `view_rev` barrier (`ViewGate`).
    ResultForBarrier { id: RequestId, answer: Final, needs: ViewRev },
    /// A request became `Pending` on the peer (must pass through `view_rev` barrier).
    BecamePending { id: RequestId, needs: ViewRev },
    /// A request needs confirmation on the peer (must pass through `view_rev` barrier).
    AskedConfirmation { id: RequestId, ask: NeedsConfirmation, needs: ViewRev },
    /// Duplicate / already-applied serial or request was safely ignored.
    Duplicate,
    /// A `request.outcome` probe returned a non-typed outcome (`Done(Untold)`, `Running`, `NotRun`, `Unknown`),
    /// routed through the `view_rev` barrier.
    Reconciled { target: RequestId, outcome: RequestOutcomeReply, needs: ViewRev },
}

/// Protocol violation by the peer that must close the link (`message.rs` promise 4).
#[derive(Debug, Clone, PartialEq)]
pub struct PeerViolation(pub Refusal);

/// Tracks outbound `RequestId`s, contiguous `received` serials, and `request.outcome` reconciliation for one machine.
#[derive(Debug, Clone, PartialEq)]
pub struct RequestResume {
    /// Identity of the peer machine whose replies this resume engine sanitizes.
    machine: MachineId,
    /// This machine's client run id toward the peer (preserved across reconnects and hub restarts).
    client_run: ClientId,
    /// Peer's current `StoreEpoch` as announced by its `Welcome`.
    peer_epoch: Option<StoreEpoch>,
    /// Next sequence number for outbound `RequestId`s on `client_run`.
    next_seq: u64,
    /// Highest **contiguous** answer serial received on the peer's current run (sent in `hello.run.received` and `Received`).
    received: Count,
    /// Serials received out-of-order above `received` (kept only until gaps close, never advertised in `Received`).
    seen_ahead: BTreeSet<u64>,
    /// When `Welcome.again` promises replay up to `up_to`, we automatically probe any remaining `Unknown` requests once `received >= up_to`.
    replay_until: Option<u64>,
    /// Whether `Welcome` has already been accepted on the current connection generation (a second welcome ends the link).
    welcomed_gen: Option<ConnGen>,
    /// Active outbound requests keyed by their original `RequestId`.
    in_flight: BTreeMap<RequestId, InFlight>,
    /// Recently completed `RequestId`s (and answered probe ids), bounded by `COMPLETED_MAX` in FIFO order.
    completed: BTreeSet<RequestId>,
    completed_order: VecDeque<RequestId>,
    /// Maps sent `request.outcome` probe `RequestId` -> original `target: RequestId` being reconciled.
    /// Preserved across disconnects so a replayed probe answer on a resumed run never triggers `PeerViolation`!
    probes: BTreeMap<RequestId, RequestId>,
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
            in_flight: BTreeMap::new(),
            completed: BTreeSet::new(),
            completed_order: VecDeque::new(),
            probes: BTreeMap::new(),
        }
    }

    /// Exports durable state for `Kept` storage.
    pub fn to_saved(&self) -> SavedResume {
        SavedResume {
            client_run: self.client_run,
            peer_epoch: self.peer_epoch,
            next_seq: self.next_seq,
            received: self.received,
            in_flight: self.in_flight.values().map(|f| SavedFlight { id: f.id, command: f.command }).collect(),
            completed: self.completed_order.iter().copied().collect(),
            probes: self.probes.iter().map(|(&p, &t)| (p, t)).collect(),
        }
    }

    /// Restores durable state after a hub restart: every previously in-flight request is marked `Unknown`
    /// so the first `Welcome` after restart reconciles it under its original `RequestId`.
    pub fn from_saved(machine: MachineId, saved: SavedResume) -> Self {
        let mut in_flight = BTreeMap::new();
        for f in saved.in_flight.into_iter().take(IN_FLIGHT_MAX) {
            in_flight.insert(f.id, InFlight { id: f.id, command: f.command, sent_gen: ConnGen(0), state: FlightState::Unknown });
        }
        let mut completed = BTreeSet::new();
        let mut completed_order = VecDeque::new();
        for id in saved.completed {
            if !in_flight.contains_key(&id) && completed.insert(id) {
                completed_order.push_back(id);
                while completed_order.len() > COMPLETED_MAX {
                    if let Some(old) = completed_order.pop_front() {
                        completed.remove(&old);
                    }
                }
            }
        }
        let probes: BTreeMap<RequestId, RequestId> = saved.probes.into_iter().collect();
        Self {
            machine,
            client_run: saved.client_run,
            peer_epoch: saved.peer_epoch,
            next_seq: saved.next_seq.max(1),
            received: saved.received,
            seen_ahead: BTreeSet::new(),
            replay_until: None,
            welcomed_gen: None,
            in_flight,
            completed,
            completed_order,
            probes,
        }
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

    pub fn in_flight(&self) -> &BTreeMap<RequestId, InFlight> {
        &self.in_flight
    }

    pub fn is_completed(&self, id: RequestId) -> bool {
        self.completed.contains(&id)
    }

    pub fn completed_len(&self) -> usize {
        self.completed.len()
    }

    /// Allocates a fresh `RequestId` and records it as `Dispatched` on `conn_gen`, enforcing
    /// `in_flight.len() + held_count < IN_FLIGHT_MAX`.
    pub fn dispatch_with_held(&mut self, conn_gen: ConnGen, command: Command, held_count: usize) -> Result<(RequestId, ClientMessage), Refusal> {
        let Some(epoch) = self.peer_epoch else {
            return Err(Refusal::new(ErrorCode::MachineOffline, "That machine hasn't finished saying hello yet."));
        };
        if self.welcomed_gen != Some(conn_gen) {
            return Err(Refusal::new(ErrorCode::MachineOffline, "That machine isn't connected on this link."));
        }
        if self.in_flight.len().saturating_add(held_count) >= IN_FLIGHT_MAX {
            return Err(Refusal::new(ErrorCode::QueueFull, "Too many commands are already waiting on that machine."));
        }
        let id = self.alloc_id(epoch);
        let cmd_name = command.name();
        self.in_flight.insert(id, InFlight { id, command: cmd_name, sent_gen: conn_gen, state: FlightState::Dispatched });
        Ok((id, ClientMessage::Command(Request { id, command })))
    }

    /// Convenience wrapper for standalone callers without a `ViewGate` (`held_count = 0`).
    pub fn dispatch(&mut self, conn_gen: ConnGen, command: Command) -> Result<(RequestId, ClientMessage), Refusal> {
        self.dispatch_with_held(conn_gen, command, 0)
    }

    /// Handles a `Welcome` arriving on `conn_gen` (`message.rs` promise 4).
    ///
    /// Returns any `request.outcome` probe messages that must now be sent for still-open `Unknown` requests
    /// whose answers will NOT be replayed by `Welcome.again`.
    pub fn on_welcome(&mut self, conn_gen: ConnGen, welcome: &Welcome) -> Result<Vec<ClientMessage>, PeerViolation> {
        if self.welcomed_gen == Some(conn_gen) {
            return Err(PeerViolation(Refusal::new(ErrorCode::BadMessage, "Peer sent a second welcome on the same link.")));
        }
        self.welcomed_gen = Some(conn_gen);
        self.peer_epoch = Some(welcome.store_epoch);
        self.seen_ahead.clear();
        self.replay_until = None;

        // Any request from an earlier connection (even if replaced without an explicit disconnect)
        // or an earlier Reconciling probe becomes Unknown until replayed or probed.
        for flight in self.in_flight.values_mut() {
            if flight.sent_gen < conn_gen || matches!(flight.state, FlightState::Reconciling { .. }) {
                flight.state = FlightState::Unknown;
            }
        }

        let our_received = self.received.get();
        let needs_reconcile = match welcome.again {
            None => {
                // Core has no memory of this run (restarted or forgot): counts anew from 1 and will never replay prior probes.
                self.received = Count::default();
                self.probes.clear();
                true
            }
            Some(Again { after, up_to }) => {
                if after.get() < our_received || our_received > up_to.get() {
                    // Core counts anew: take `after` as our new watermark, reconcile open requests.
                    self.received = after;
                    self.probes.clear();
                    true
                } else if after.get() > our_received {
                    // Core dropped answers between `our_received` and `after`: advance to `after`, reconcile open requests.
                    // Keep `probes` because serials in `after + 1..=up_to` may still replay an earlier probe answer!
                    self.received = after;
                    true
                } else if our_received >= up_to.get() {
                    // `after == our_received == up_to`: nothing to replay at all! Any remaining `Unknown` request
                    // was never received/answered by the peer and must be probed immediately.
                    true
                } else {
                    // `after == our_received < up_to`: core will replay `after + 1..=up_to`.
                    // Once `received` reaches `up_to`, any request STILL `Unknown` is probed automatically.
                    self.replay_until = Some(up_to.get());
                    false
                }
            }
        };

        if needs_reconcile { Ok(self.probe_unknown(conn_gen)) } else { Ok(Vec::new()) }
    }

    /// Queues `request.outcome` probes on `conn_gen` for any still-`Unknown` requests (e.g. after replay ends).
    pub fn probe_unknown(&mut self, conn_gen: ConnGen) -> Vec<ClientMessage> {
        if self.welcomed_gen != Some(conn_gen) {
            return Vec::new();
        }
        let Some(epoch) = self.peer_epoch else { return Vec::new() };
        let targets: Vec<RequestId> = self.in_flight.iter().filter(|(_, f)| matches!(f.state, FlightState::Unknown)).map(|(id, _)| *id).collect();
        let mut out = Vec::with_capacity(targets.len());
        for target in targets {
            let probe_id = self.alloc_id(epoch);
            if let Some(flight) = self.in_flight.get_mut(&target) {
                flight.state = FlightState::Reconciling { probe: probe_id };
            }
            self.probes.insert(probe_id, target);
            out.push(ClientMessage::Command(Request { id: probe_id, command: RequestOutcome { request: target }.into() }));
        }
        out
    }

    /// Link dropped: every in-flight request that left the wire becomes `Unknown` (NEVER `machine_offline`, NEVER resent under a new id!).
    /// Active probe ids stay tracked so a replayed probe answer on reconnect never triggers `PeerViolation`.
    pub fn on_disconnect(&mut self, conn_gen: ConnGen) {
        if self.welcomed_gen == Some(conn_gen) {
            self.welcomed_gen = None;
        }
        self.replay_until = None;
        for flight in self.in_flight.values_mut() {
            match flight.state {
                FlightState::Dispatched | FlightState::Pending | FlightState::NeedsConfirmation(_) | FlightState::Reconciling { .. } => {
                    flight.state = FlightState::Unknown;
                }
                FlightState::Unknown | FlightState::Completed => {}
            }
        }
    }

    /// Processes a `ResultMessage` from the peer on `conn_gen`, verifying `can_hold(needs)` BEFORE
    /// advancing `received`, modifying `in_flight`, or inserting into `completed`.
    pub fn on_result_checked(&mut self, conn_gen: ConnGen, msg: ResultMessage, can_hold: impl FnOnce(ViewRev) -> bool) -> Result<(ResumeEvent, Vec<ClientMessage>), PeerViolation> {
        self.check_welcomed(conn_gen)?;

        if self.completed.contains(&msg.id) {
            let outbound = self.commit_serial(conn_gen, msg.serial);
            return Ok((ResumeEvent::Duplicate, outbound));
        }

        // Answer to a `request.outcome` reconciliation probe?
        if let Some(&target) = self.probes.get(&msg.id) {
            let prepared = self.prepare_probe_result(target, msg.result, msg.needs)?;
            if !matches!(prepared, PreparedProbe::Duplicate) && !can_hold(msg.needs) {
                return Err(PeerViolation(Refusal::new(ErrorCode::QueueFull, "Too many results are waiting for that machine's views.")));
            }
            self.probes.remove(&msg.id);
            self.record_completed(msg.id);
            let ev = self.commit_probe(target, prepared, msg.needs);
            let outbound = self.commit_serial(conn_gen, msg.serial);
            return Ok((ev, outbound));
        }

        let Some(cmd_name) = self.in_flight.get(&msg.id).map(|f| f.command) else {
            return Err(PeerViolation(Refusal::new(ErrorCode::BadMessage, "Peer answered a request id that this machine never sent.")));
        };

        // Pre-validate & sanitize payload BEFORE mutating `received`, `in_flight`, or `completed`.
        let prepared = match msg.result {
            Said::Final(mut finally) => {
                sanitize_final(self.machine, cmd_name, &mut finally.answer)?;
                PreparedResult::Final(finally.answer)
            }
            Said::Pending(_) => PreparedResult::Pending,
            Said::NeedsConfirmation(mut ask) => {
                sanitize_untrusted(self.machine, &mut ask).map_err(PeerViolation)?;
                PreparedResult::NeedsConfirmation(ask)
            }
        };

        if !can_hold(msg.needs) {
            return Err(PeerViolation(Refusal::new(ErrorCode::QueueFull, "Too many results are waiting for that machine's views.")));
        }

        // Commit state transition and advance contiguous serial watermark.
        let event = match prepared {
            PreparedResult::Final(answer) => {
                self.in_flight.remove(&msg.id);
                self.record_completed(msg.id);
                ResumeEvent::ResultForBarrier { id: msg.id, answer, needs: msg.needs }
            }
            PreparedResult::Pending => {
                if let Some(flight) = self.in_flight.get_mut(&msg.id) {
                    flight.state = FlightState::Pending;
                }
                ResumeEvent::BecamePending { id: msg.id, needs: msg.needs }
            }
            PreparedResult::NeedsConfirmation(ask) => {
                if let Some(flight) = self.in_flight.get_mut(&msg.id) {
                    flight.state = FlightState::NeedsConfirmation(ask.clone());
                }
                ResumeEvent::AskedConfirmation { id: msg.id, ask, needs: msg.needs }
            }
        };
        let outbound = self.commit_serial(conn_gen, msg.serial);
        Ok((event, outbound))
    }

    /// Convenience wrapper for standalone `RequestResume` callers without a `ViewGate`.
    pub fn on_result(&mut self, conn_gen: ConnGen, msg: ResultMessage) -> Result<(ResumeEvent, Option<ClientMessage>), PeerViolation> {
        let (ev, outbound) = self.on_result_checked(conn_gen, msg, |_| true)?;
        let ack = outbound.into_iter().find(|m| matches!(m, ClientMessage::Received(_)));
        Ok((ev, ack))
    }

    /// Processes a `Finished` message from the peer on `conn_gen`, checking `can_hold(needs)` BEFORE
    /// advancing `received`, modifying `in_flight`, or inserting into `completed`.
    ///
    /// Accepts `Finished` even without having seen an earlier `Pending` (promise 4 & `before/W4-G.md` §2.2).
    pub fn on_finished_checked(&mut self, conn_gen: ConnGen, msg: Finished, can_hold: impl FnOnce(ViewRev) -> bool) -> Result<(ResumeEvent, Vec<ClientMessage>), PeerViolation> {
        self.check_welcomed(conn_gen)?;

        if self.completed.contains(&msg.id) {
            let outbound = self.commit_serial(conn_gen, msg.serial);
            return Ok((ResumeEvent::Duplicate, outbound));
        }

        if let Some(&target) = self.probes.get(&msg.id) {
            let prepared = self.prepare_probe_final(target, msg.answer)?;
            if !matches!(prepared, PreparedProbe::Duplicate) && !can_hold(msg.needs) {
                return Err(PeerViolation(Refusal::new(ErrorCode::QueueFull, "Too many results are waiting for that machine's views.")));
            }
            self.probes.remove(&msg.id);
            self.record_completed(msg.id);
            let ev = self.commit_probe(target, prepared, msg.needs);
            let outbound = self.commit_serial(conn_gen, msg.serial);
            return Ok((ev, outbound));
        }

        let Some(cmd_name) = self.in_flight.get(&msg.id).map(|f| f.command) else {
            return Err(PeerViolation(Refusal::new(ErrorCode::BadMessage, "Peer finished a request id that this machine never sent.")));
        };

        let mut answer = msg.answer;
        sanitize_final(self.machine, cmd_name, &mut answer)?;
        if !can_hold(msg.needs) {
            return Err(PeerViolation(Refusal::new(ErrorCode::QueueFull, "Too many results are waiting for that machine's views.")));
        }

        self.in_flight.remove(&msg.id);
        self.record_completed(msg.id);
        let outbound = self.commit_serial(conn_gen, msg.serial);
        Ok((ResumeEvent::ResultForBarrier { id: msg.id, answer, needs: msg.needs }, outbound))
    }

    /// Convenience wrapper for standalone `RequestResume` callers without a `ViewGate`.
    pub fn on_finished(&mut self, conn_gen: ConnGen, msg: Finished) -> Result<(ResumeEvent, Option<ClientMessage>), PeerViolation> {
        let (ev, outbound) = self.on_finished_checked(conn_gen, msg, |_| true)?;
        let ack = outbound.into_iter().find(|m| matches!(m, ClientMessage::Received(_)));
        Ok((ev, ack))
    }

    /// Checks invariants on request tracking and contiguous serials.
    pub fn check(&self) {
        assert!(self.in_flight.len() <= IN_FLIGHT_MAX, "in_flight exceeded limit");
        assert!(self.completed.len() <= COMPLETED_MAX, "completed exceeded limit");
        assert_eq!(self.completed.len(), self.completed_order.len(), "completed set/queue out of sync");
        for id in self.in_flight.keys() {
            assert!(!self.completed.contains(id), "request is simultaneously in-flight and completed");
        }
        for &ahead in &self.seen_ahead {
            assert!(ahead > self.received.get(), "seen_ahead must stay strictly above contiguous received");
        }
    }

    fn alloc_id(&mut self, epoch: StoreEpoch) -> RequestId {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.checked_add(1).expect("request sequence overflow");
        RequestId { epoch, client: self.client_run.0, seq: seq.into() }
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

    /// Advances contiguous `received` watermark (never skipping over a gap!), emits `Received` when it moves,
    /// and if `replay_until` is now reached, automatically schedules `request.outcome` probes for remaining `Unknown` requests.
    fn commit_serial(&mut self, conn_gen: ConnGen, serial: Count) -> Vec<ClientMessage> {
        let mut outbound = Vec::new();
        if let Some(ack) = self.advance_serial(serial) {
            outbound.push(ack);
        }
        if let Some(up_to) = self.replay_until
            && self.received.get() >= up_to
        {
            self.replay_until = None;
            outbound.extend(self.probe_unknown(conn_gen));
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

    fn prepare_probe_result(&self, target: RequestId, said: Said, _needs: ViewRev) -> Result<PreparedProbe, PeerViolation> {
        match said {
            Said::Final(finally) => self.prepare_probe_final(target, finally.answer),
            Said::Pending(_) | Said::NeedsConfirmation(_) => Ok(PreparedProbe::Duplicate),
        }
    }

    fn prepare_probe_final(&self, target: RequestId, answer: Final) -> Result<PreparedProbe, PeerViolation> {
        let Some(flight) = self.in_flight.get(&target) else {
            return Ok(PreparedProbe::Duplicate);
        };
        let outcome = match answer.read::<RequestOutcome>() {
            Ok(reply) => reply,
            Err(_) => RequestOutcomeReply::Unknown(deckhand_protocol::command::desk::NoAnswer {}),
        };
        match outcome {
            RequestOutcomeReply::Done(done) => {
                if matches!(done.answer.as_ref(), Replied::Untold(_)) {
                    return Ok(PreparedProbe::DoneUntold(RequestOutcomeReply::Done(done)));
                }
                if let Some(reply) = replied_to_typed(done.answer.as_ref()) {
                    let mut final_ans = Final::Ok(WithReply { reply });
                    sanitize_final(self.machine, flight.command, &mut final_ans)?;
                    Ok(PreparedProbe::DoneTyped(final_ans))
                } else {
                    Ok(PreparedProbe::DoneUntold(RequestOutcomeReply::Done(done)))
                }
            }
            RequestOutcomeReply::Refused(refused) => Ok(PreparedProbe::Refused(refused.refusal.into())),
            RequestOutcomeReply::Running(running) => Ok(PreparedProbe::Running(RequestOutcomeReply::Running(running))),
            other @ (RequestOutcomeReply::NotRun(_) | RequestOutcomeReply::Unknown(_)) => Ok(PreparedProbe::Terminal(other)),
        }
    }

    fn commit_probe(&mut self, target: RequestId, prepared: PreparedProbe, needs: ViewRev) -> ResumeEvent {
        match prepared {
            PreparedProbe::Duplicate => ResumeEvent::Duplicate,
            PreparedProbe::DoneTyped(answer) | PreparedProbe::Refused(answer) => {
                self.in_flight.remove(&target);
                self.record_completed(target);
                ResumeEvent::ResultForBarrier { id: target, answer, needs }
            }
            PreparedProbe::DoneUntold(outcome) | PreparedProbe::Terminal(outcome) => {
                self.in_flight.remove(&target);
                self.record_completed(target);
                ResumeEvent::Reconciled { target, outcome, needs }
            }
            PreparedProbe::Running(outcome) => {
                if let Some(flight) = self.in_flight.get_mut(&target) {
                    flight.state = FlightState::Pending;
                }
                ResumeEvent::Reconciled { target, outcome, needs }
            }
        }
    }
}

enum PreparedResult {
    Final(Final),
    Pending,
    NeedsConfirmation(NeedsConfirmation),
}

enum PreparedProbe {
    Duplicate,
    DoneTyped(Final),
    DoneUntold(RequestOutcomeReply),
    Refused(Final),
    Running(RequestOutcomeReply),
    Terminal(RequestOutcomeReply),
}

/// Validates and tags every structured id in a `Final::Ok` reply from `machine` for `command` via `CommandName::ids_in_reply`.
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
    }
    Ok(())
}

fn replied_to_typed(replied: &Replied) -> Option<deckhand_protocol::json::Typed> {
    let val = serde_json::to_value(replied).ok()?;
    let reply = val.get("reply")?.clone();
    serde_json::from_value(reply).ok()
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
///
/// Preserves `Data` vs `Report` kind, replays only unacknowledged bytes after a reconnect for the SAME `run`,
/// ignores stale credits from previous attachments, and drops unacknowledged input if the program was replaced
/// (different `run`) or `refused` advanced / `takes == false`.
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
    /// Returns the `InputChunk` to send now, or `Err` if not attached / program no longer takes input / buffer full.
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
    /// Returns `false` and changes NOTHING if `(conn_gen, attach_id)` belongs to a stale attachment!
    pub fn on_ack(&mut self, conn_gen: ConnGen, attach_id: u64, added: u64) -> bool {
        if self.conn_gen != Some(conn_gen) || self.attach_id != Some(attach_id) {
            return false;
        }
        self.acked_offset = self.acked_offset.saturating_add(added).min(self.next_offset);
        self.trim_acked();
        true
    }

    /// Handles `TerminalAttached` on `(conn_gen, attach_id)`:
    /// - Ignores stale lower connection generations (`conn_gen < current`).
    /// - Binds credit ownership to `(conn_gen, attach_id)` so prior attachments' late credits are ignored.
    /// - If `run` changed (replacement child!): resets offsets and drops all unacked input (NEVER replays into a new child!).
    /// - If `refused > self.refused_seen` or `!takes`: unacked input after `input` was refused and is dropped (never resent!).
    /// - Otherwise: trims up to `input` and returns the remaining unacked chunks to replay in order with their original kind!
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
            // Peer spent send credit transmitting these duplicate bytes; return credit so duplicates cannot exhaust the window.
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
