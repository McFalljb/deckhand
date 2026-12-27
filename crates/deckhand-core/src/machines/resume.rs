//! Ordering, deduplication, and resume for requests, terminal input sequences, and output offsets across link cuts.
//!
//! Plain synchronous state machines tested in two-core `World` proofs:
//! - Outbound requests keep their original `RequestId`; a dropped link after dispatch leaves them `Unknown`
//!   (reconciled via `Welcome.again` or `request.outcome`), NEVER falsely reporting `machine_offline` ("nothing done")
//!   and NEVER resending under a new id.
//! - Contiguous `received` serial tracking (`message.rs` promise 4).
//! - Input stream tracking by sequence offset (preserving `Data` vs `Report`, never replaying into a replacement child).
//! - Output stream tracking by byte offset and attachment credit.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use deckhand_protocol::{
    command::{
        Command,
        desk::{RequestOutcome, RequestOutcomeReply},
    },
    error::{ErrorCode, Refusal},
    hello::{Again, Welcome},
    id::{ClientId, RequestId, StoreEpoch},
    message::{ClientMessage, Final, Finished, NeedsConfirmation, Received, Request, ResultMessage, Said},
    number::Count,
    view::ViewRev,
};

use super::link::ConnGen;

/// Maximum concurrent in-flight outbound requests tracked per machine link.
pub const IN_FLIGHT_MAX: usize = 256;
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
    pub sent_gen: ConnGen,
    pub state: FlightState,
}

/// An outcome returned by [`RequestResume`] when processing a `Welcome`, `Result`, or `Finished`.
#[derive(Debug, Clone, PartialEq)]
pub enum ResumeEvent {
    /// A final answer arrived and must pass through the `view_rev` barrier (`ViewGate`).
    ResultForBarrier { id: RequestId, answer: Final, needs: ViewRev },
    /// A request became `Pending` on the peer.
    BecamePending { id: RequestId },
    /// A request needs confirmation on the peer.
    AskedConfirmation { id: RequestId, ask: NeedsConfirmation },
    /// Duplicate / already-applied serial or request was safely ignored.
    Duplicate,
    /// A `request.outcome` probe returned an answer for `target`:
    /// - `Done` / `Refused` -> deliver via barrier (or immediate on new link's first whole view)
    /// - `Running` -> stays open awaiting completion
    /// - `NotRun` -> peer guarantees it never ran (safe for caller to know)
    /// - `Unknown` -> peer itself cannot tell (e.g. peer crashed or store rolled back)
    Reconciled { target: RequestId, outcome: RequestOutcomeReply },
}

/// Protocol violation by the peer that must close the link (`message.rs` promise 4).
#[derive(Debug, Clone, PartialEq)]
pub struct PeerViolation(pub Refusal);

/// Tracks outbound `RequestId`s, contiguous `received` serials, and `request.outcome` reconciliation for one machine.
#[derive(Debug, Clone, PartialEq)]
pub struct RequestResume {
    /// This machine's client run id toward the peer (preserved across reconnects).
    client_run: ClientId,
    /// Peer's current `StoreEpoch` as announced by its `Welcome`.
    peer_epoch: Option<StoreEpoch>,
    /// Next sequence number for outbound `RequestId`s on `client_run`.
    next_seq: u64,
    /// Highest **contiguous** answer serial received on the peer's current run (sent in `hello.run.received` and `Received`).
    received: Count,
    /// Serials received out-of-order above `received` (kept only until gaps close, never advertised in `Received`).
    seen_ahead: BTreeSet<u64>,
    /// Whether `Welcome` has already been accepted on the current connection generation (a second welcome ends the link).
    welcomed_gen: Option<ConnGen>,
    /// Active outbound requests keyed by their original `RequestId`.
    in_flight: BTreeMap<RequestId, InFlight>,
    /// Completed `RequestId`s remembered to drop duplicate deliveries cleanly.
    completed: BTreeSet<RequestId>,
    /// Maps an active `request.outcome` probe's `RequestId` -> the original `target: RequestId` being reconciled.
    probes: BTreeMap<RequestId, RequestId>,
}

impl RequestResume {
    pub fn new(client_run: ClientId) -> Self {
        Self {
            client_run,
            peer_epoch: None,
            next_seq: 1,
            received: Count::default(),
            seen_ahead: BTreeSet::new(),
            welcomed_gen: None,
            in_flight: BTreeMap::new(),
            completed: BTreeSet::new(),
            probes: BTreeMap::new(),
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

    /// Allocates a fresh `RequestId` and records it as `Dispatched` on `gen`.
    ///
    /// Never reuses an id; fails if `Welcome` hasn't given `peer_epoch` yet or `IN_FLIGHT_MAX` is reached.
    pub fn dispatch(&mut self, conn_gen: ConnGen, command: Command) -> Result<(RequestId, ClientMessage), Refusal> {
        let Some(epoch) = self.peer_epoch else {
            return Err(Refusal::new(ErrorCode::MachineOffline, "That machine hasn't finished saying hello yet."));
        };
        if self.welcomed_gen != Some(conn_gen) {
            return Err(Refusal::new(ErrorCode::MachineOffline, "That machine isn't connected on this link."));
        }
        if self.in_flight.len() >= IN_FLIGHT_MAX {
            return Err(Refusal::new(ErrorCode::QueueFull, "Too many commands are already waiting on that machine."));
        }
        let id = self.alloc_id(epoch);
        self.in_flight.insert(id, InFlight { id, sent_gen: conn_gen, state: FlightState::Dispatched });
        Ok((id, ClientMessage::Command(Request { id, command })))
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
        self.probes.clear();

        let our_received = self.received.get();
        let needs_reconcile = match welcome.again {
            None => {
                // Core has no memory of this run (restarted or forgot): counts anew from 1.
                self.received = Count::default();
                true
            }
            Some(Again { after, up_to }) => {
                if after.get() < our_received || our_received > up_to.get() {
                    // Core counts anew: take `after` as our new watermark, reconcile open requests.
                    self.received = after;
                    true
                } else if after.get() > our_received {
                    // Core dropped answers between `our_received` and `after`: advance to `after`, reconcile open requests.
                    self.received = after;
                    true
                } else {
                    // `after == our_received`: core will replay everything from `after + 1..=up_to`.
                    // Only requests whose peer never saw them (not yet answered) may still need reconciliation if none arrives.
                    false
                }
            }
        };

        // Any previous Reconciling probe died with the old link -> back to Unknown.
        for flight in self.in_flight.values_mut() {
            if matches!(flight.state, FlightState::Reconciling { .. }) {
                flight.state = FlightState::Unknown;
            }
        }

        let mut probes = Vec::new();
        if needs_reconcile {
            let epoch = welcome.store_epoch;
            let targets: Vec<RequestId> = self
                .in_flight
                .iter()
                .filter(|(_, f)| matches!(f.state, FlightState::Unknown | FlightState::Dispatched | FlightState::Pending | FlightState::NeedsConfirmation(_)))
                .map(|(id, _)| *id)
                .collect();
            for target in targets {
                let probe_id = self.alloc_id(epoch);
                if let Some(flight) = self.in_flight.get_mut(&target) {
                    flight.state = FlightState::Reconciling { probe: probe_id };
                }
                self.probes.insert(probe_id, target);
                probes.push(ClientMessage::Command(Request { id: probe_id, command: RequestOutcome { request: target }.into() }));
            }
        }
        Ok(probes)
    }

    /// Manually queues `request.outcome` probes on `gen` for any still-`Unknown` requests (e.g. after replay ends).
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
    pub fn on_disconnect(&mut self, conn_gen: ConnGen) {
        if self.welcomed_gen == Some(conn_gen) {
            self.welcomed_gen = None;
        }
        self.probes.clear();
        for flight in self.in_flight.values_mut() {
            match flight.state {
                FlightState::Dispatched | FlightState::Pending | FlightState::NeedsConfirmation(_) | FlightState::Reconciling { .. } => {
                    flight.state = FlightState::Unknown;
                }
                FlightState::Unknown | FlightState::Completed => {}
            }
        }
    }

    /// Processes a `ResultMessage` from the peer on `gen`.
    pub fn on_result(&mut self, conn_gen: ConnGen, msg: ResultMessage) -> Result<(ResumeEvent, Option<ClientMessage>), PeerViolation> {
        self.check_welcomed(conn_gen)?;
        let ack = self.advance_serial(msg.serial);

        // Is this the answer to a `request.outcome` reconciliation probe?
        if let Some(target) = self.probes.remove(&msg.id) {
            return Ok((self.handle_probe_result(target, msg.result, msg.needs), ack));
        }

        if self.completed.contains(&msg.id) {
            return Ok((ResumeEvent::Duplicate, ack));
        }
        let Some(flight) = self.in_flight.get_mut(&msg.id) else {
            return Err(PeerViolation(Refusal::new(ErrorCode::BadMessage, "Peer answered a request id that this machine never sent.")));
        };
        let event = match msg.result {
            Said::Final(finally) => {
                flight.state = FlightState::Completed;
                self.in_flight.remove(&msg.id);
                self.completed.insert(msg.id);
                ResumeEvent::ResultForBarrier { id: msg.id, answer: finally.answer, needs: msg.needs }
            }
            Said::Pending(_) => {
                flight.state = FlightState::Pending;
                ResumeEvent::BecamePending { id: msg.id }
            }
            Said::NeedsConfirmation(ask) => {
                flight.state = FlightState::NeedsConfirmation(ask.clone());
                ResumeEvent::AskedConfirmation { id: msg.id, ask }
            }
        };
        Ok((event, ack))
    }

    /// Processes a `Finished` message from the peer on `gen`.
    ///
    /// Accepts `Finished` even without having seen an earlier `Pending` (promise 4 & `before/W4-G.md` §2.2).
    pub fn on_finished(&mut self, conn_gen: ConnGen, msg: Finished) -> Result<(ResumeEvent, Option<ClientMessage>), PeerViolation> {
        self.check_welcomed(conn_gen)?;
        let ack = self.advance_serial(msg.serial);

        if let Some(target) = self.probes.remove(&msg.id) {
            return Ok((self.handle_probe_final(target, msg.answer, msg.needs), ack));
        }

        if self.completed.contains(&msg.id) {
            return Ok((ResumeEvent::Duplicate, ack));
        }
        if self.in_flight.remove(&msg.id).is_none() {
            return Err(PeerViolation(Refusal::new(ErrorCode::BadMessage, "Peer finished a request id that this machine never sent.")));
        }
        self.completed.insert(msg.id);
        Ok((ResumeEvent::ResultForBarrier { id: msg.id, answer: msg.answer, needs: msg.needs }, ack))
    }

    /// Checks invariants on request tracking and contiguous serials.
    pub fn check(&self) {
        assert!(self.in_flight.len() <= IN_FLIGHT_MAX, "in_flight exceeded limit");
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

    fn check_welcomed(&self, conn_gen: ConnGen) -> Result<(), PeerViolation> {
        if self.welcomed_gen != Some(conn_gen) {
            return Err(PeerViolation(Refusal::new(ErrorCode::BadMessage, "Peer sent an answer before welcome on this link.")));
        }
        Ok(())
    }

    /// Advances contiguous `received` watermark (never skipping over a gap!) and emits `Received` when it moves.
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

    fn handle_probe_result(&mut self, target: RequestId, said: Said, needs: ViewRev) -> ResumeEvent {
        match said {
            Said::Final(finally) => self.handle_probe_final(target, finally.answer, needs),
            Said::Pending(_) | Said::NeedsConfirmation(_) => ResumeEvent::Duplicate,
        }
    }

    fn handle_probe_final(&mut self, target: RequestId, answer: Final, needs: ViewRev) -> ResumeEvent {
        let outcome = match answer.read::<RequestOutcome>() {
            Ok(reply) => reply,
            Err(_) => RequestOutcomeReply::Unknown(deckhand_protocol::command::desk::NoAnswer {}),
        };
        match &outcome {
            RequestOutcomeReply::Done(done) => {
                if self.in_flight.remove(&target).is_some() {
                    self.completed.insert(target);
                    if let Some(reply) = replied_to_typed(done.answer.as_ref()) {
                        let answer = Final::Ok(deckhand_protocol::message::WithReply { reply });
                        return ResumeEvent::ResultForBarrier { id: target, answer, needs };
                    }
                    return ResumeEvent::Reconciled { target, outcome };
                }
                ResumeEvent::Duplicate
            }
            RequestOutcomeReply::Refused(refused) => {
                if self.in_flight.remove(&target).is_some() {
                    self.completed.insert(target);
                    return ResumeEvent::ResultForBarrier { id: target, answer: refused.refusal.clone().into(), needs };
                }
                ResumeEvent::Duplicate
            }
            RequestOutcomeReply::Running(_) => {
                if let Some(flight) = self.in_flight.get_mut(&target) {
                    flight.state = FlightState::Pending;
                }
                ResumeEvent::Reconciled { target, outcome }
            }
            RequestOutcomeReply::NotRun(_) | RequestOutcomeReply::Unknown(_) => {
                self.in_flight.remove(&target);
                self.completed.insert(target);
                ResumeEvent::Reconciled { target, outcome }
            }
        }
    }
}

fn replied_to_typed(replied: &deckhand_protocol::command::Replied) -> Option<deckhand_protocol::json::Typed> {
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

/// Tracks terminal input by monotonic offset across link cuts (`message.rs` promise 10).
///
/// Preserves `Data` vs `Report` kind, replays only unacknowledged bytes after a reconnect for the SAME `run`,
/// and drops unacknowledged input if the program was replaced (different `run`) or `refused` advanced / `takes == false`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputStream {
    run: Option<String>,
    next_offset: u64,
    acked_offset: u64,
    refused_seen: u64,
    takes: bool,
    unacked: VecDeque<InputChunk>,
}

impl InputStream {
    pub fn new() -> Self {
        Self { run: None, next_offset: 0, acked_offset: 0, refused_seen: 0, takes: false, unacked: VecDeque::new() }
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
    /// Returns the `InputChunk` to send now, or `None` if not attached / program no longer takes input / buffer full.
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

    /// Peer acknowledged `added` bytes of input via `Frame::Credit`.
    pub fn on_ack(&mut self, added: u64) {
        self.acked_offset = self.acked_offset.saturating_add(added).min(self.next_offset);
        self.trim_acked();
    }

    /// Handles `TerminalAttached`:
    /// - If `run` changed (replacement child!): resets offsets and drops all unacked input (NEVER replays into a new child!).
    /// - If `refused > self.refused_seen` or `!takes`: unacked input after `input` was refused and is dropped (never resent!).
    /// - Otherwise: trims up to `input` and returns the remaining unacked chunks to replay in order with their original kind!
    pub fn on_attached(&mut self, run: &str, input: u64, refused: u64, takes: bool) -> (bool, Vec<InputChunk>) {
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
    /// New contiguous bytes to append, plus credit bytes to return (if any).
    Bytes(Vec<u8>),
    /// Duplicate bytes already seen (offset + len <= have); ignored safely.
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

    /// Applies an output `Data` frame at `offset`, deduplicating overlapping prefixes and detecting gaps.
    pub fn on_data(&mut self, conn_gen: ConnGen, attach_id: u64, offset: u64, bytes: &[u8]) -> OutputTake {
        if conn_gen != self.conn_gen || attach_id != self.attach_id {
            return OutputTake::StaleAttachment;
        }
        let end = offset.saturating_add(bytes.len() as u64);
        if end <= self.have_offset {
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
