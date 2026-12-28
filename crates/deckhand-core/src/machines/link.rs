//! One present connection generation (`ConnGen`) per paired machine, link lifecycle, and heartbeat/backoff timers.
//!
//! Everything live hangs off `active_gen: Option<ConnGen>`. Disconnecting immediately clears `active_gen`
//! so delayed messages on the dead link are ignored; a new connection atomically allocates a strictly larger
//! `ConnGen` from the durable monotonic counter (never reset across removal + re-pairing).

use std::{collections::BTreeMap, time::Duration};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::{Command, CommandName, desk::RequestOutcomeReply},
    error::{ErrorCode, Refusal},
    hello::{Client as HelloClient, ClientRun, CoreInfo, Hello, MachineHello},
    id::{ClientId, MachineId, RequestId},
    message::{ClientMessage, CoreMessage, Final, NeedsConfirmation, ViewSubscribe},
    text::{Line, Text, Wall},
    version::PROTOCOL,
    view::{MachineState, Selector, TheMirror, ViewRev, Views},
};
use serde::{Deserialize, Serialize};

use super::{
    gate::{GateAction, ViewGate},
    record::{Backoff, clean_os_arch, waits_for_user},
    resume::{Answer, PeerViolation, ReleasedResult, RequestResume, ResumeBatch, SavedSlot, TerminalOutcome},
};

/// Match the transport's stale thresholds: allow three seconds beyond the 15 s idle cadence.
pub const STALE_AFTER: Duration = Duration::from_secs(3);
pub const RECONNECT_AFTER: Duration = Duration::from_secs(5);
pub const IDLE_STALE_AFTER: Duration = Duration::from_secs(18);
const WELCOME_LIMIT: Duration = Duration::from_secs(5);
/// Allow the transport's 30 s idle timeout and its election to finish before retiring a lost monitor.
const MONITOR_LIMIT: Duration = Duration::from_secs(40);

/// Monotonically increasing generation number for a machine's active connection.
/// Starts at 1 and is never reused for the same machine, even across removal and re-pairing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConnGen(pub u64);

impl ConnGen {
    pub const FIRST: Self = Self(1);
    pub fn next(self) -> Self {
        Self(self.0.checked_add(1).expect("connection generation overflow"))
    }
}

/// Durable per-machine journal persisted in `Kept` storage across restarts and removal/re-pairing.
///
/// Persists ONLY monotonic `last_gen`, `last_removed_clock`, and bounded durable request obligation `slots`.
/// Live client-run state (`client_run`, `next_seq`, `received`, `peer_epoch`, `completed`, `probes`) is NEVER stored.
/// Deserializing legacy `resume`/`held` journals migrates outstanding requests and held terminals into `slots`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "MachineJournalWire")]
pub struct MachineJournal {
    /// Highest connection generation ever adopted for this machine (monotonic across remove + re-pair & restarts).
    #[serde(default)]
    pub last_gen: u64,
    /// Global removal clock recorded when this machine was last removed (0 if never removed).
    #[serde(default)]
    pub last_removed_clock: u64,
    /// Durable request obligations (original `RequestId`, `CommandName`, and optional validated held terminal).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slots: Vec<SavedSlot>,
}

#[derive(Deserialize)]
struct MachineJournalWire {
    #[serde(default)]
    last_gen: u64,
    #[serde(default)]
    last_removed_clock: u64,
    #[serde(default)]
    slots: Vec<SavedSlot>,
    #[serde(default)]
    resume: Option<LegacyResume>,
    #[serde(default)]
    held: Vec<LegacyHeld>,
}

#[derive(Deserialize)]
struct LegacyResume {
    #[serde(default)]
    in_flight: Vec<LegacyInFlight>,
}

#[derive(Deserialize)]
struct LegacyInFlight {
    id: RequestId,
    command: CommandName,
}

#[derive(Deserialize)]
struct LegacyHeld {
    payload: LegacyHeldPayload,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum LegacyHeldPayload {
    Final { id: RequestId, answer: Final },
    Pending {},
    NeedsConfirmation {},
    Reconciled { target: RequestId, outcome: RequestOutcomeReply },
}

impl From<MachineJournalWire> for MachineJournal {
    fn from(wire: MachineJournalWire) -> Self {
        if !wire.slots.is_empty() || (wire.resume.is_none() && wire.held.is_empty()) {
            return Self { last_gen: wire.last_gen, last_removed_clock: wire.last_removed_clock, slots: wire.slots };
        }
        let in_flight: Vec<LegacyInFlight> = wire.resume.map_or_else(Vec::new, |r| r.in_flight);
        let commands: BTreeMap<RequestId, CommandName> = in_flight.iter().map(|item| (item.id, item.command)).collect();
        let mut slots: Vec<SavedSlot> = Vec::new();
        let mut seen: BTreeMap<RequestId, usize> = BTreeMap::new();
        // Preserve exact arrival order of legacy held terminals!
        for held in wire.held {
            let entry = match held.payload {
                LegacyHeldPayload::Final { id, answer } => Some((id, TerminalOutcome::Final(answer))),
                LegacyHeldPayload::Reconciled { target, outcome } if !matches!(outcome, RequestOutcomeReply::Running(_)) => Some((target, TerminalOutcome::Reconciled(outcome))),
                LegacyHeldPayload::Pending {} | LegacyHeldPayload::NeedsConfirmation {} | LegacyHeldPayload::Reconciled { .. } => None,
            };
            if let Some((id, terminal)) = entry {
                if let Some(&idx) = seen.get(&id) {
                    slots[idx].terminal = Some(terminal);
                } else {
                    let command = commands.get(&id).copied().unwrap_or(CommandName::RequestOutcome);
                    seen.insert(id, slots.len());
                    slots.push(SavedSlot { id, command, terminal: Some(terminal) });
                }
            }
        }
        for item in in_flight {
            if let std::collections::btree_map::Entry::Vacant(e) = seen.entry(item.id) {
                e.insert(slots.len());
                slots.push(SavedSlot { id: item.id, command: item.command, terminal: None });
            }
        }
        Self { last_gen: wire.last_gen, last_removed_clock: wire.last_removed_clock, slots }
    }
}

/// Concrete effects produced when advancing due timers on a [`LiveLink`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DueOutcome {
    /// A 30 s bad-full-view retry timer fired on this active connection generation: send `mirror_subscribe()`.
    pub subscribe_whole: Option<ConnGen>,
    /// Follow-up `request.outcome` probes due for restored requests still reporting `Running`.
    pub send: Option<(ConnGen, Vec<ClientMessage>)>,
    /// A backoff retry timer or heartbeat timeout requires dialing/reconnecting this machine now.
    pub should_reconnect: bool,
    /// If a heartbeat timeout disconnected an active generation, reports `(old_gen, next_state)`.
    pub disconnected: Option<(ConnGen, MachineState)>,
}

/// Outbound messages and delivered outcomes produced by handling an inbound message on a [`LiveLink`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LinkEffects {
    /// Messages to send on `current_gen` (e.g. `view.subscribe`, `received`, `request.outcome` probes).
    pub send: Vec<ClientMessage>,
    /// Results that passed the `view_rev` barrier and can now be delivered to callers.
    pub released: Vec<ReleasedResult>,
    /// Requests whose status became `Pending` on the peer (after passing the `view_rev` barrier).
    pub pending: Vec<RequestId>,
    /// Requests awaiting user confirmation on the peer (after passing the `view_rev` barrier).
    pub confirmations: Vec<(RequestId, NeedsConfirmation)>,
    /// Non-typed outcomes reconciled via `request.outcome` (`Done(Untold)`, `Running`, `NotRun`, `Unknown`),
    /// delivered after passing the `view_rev` barrier.
    pub reconciled: Vec<(RequestId, RequestOutcomeReply)>,
    /// Whether the inbound message was ignored (e.g. stale/disconnected `ConnGen` or duplicate).
    pub ignored: bool,
    /// True strictly when a valid `ViewFull`, `ViewLarge`, or `ViewDelta` updated the mirrored replica.
    pub mirror_updated: bool,
    /// Updated validated `(os, arch, version, managed, runs_without_login)` learned from `Welcome`.
    pub core_info: Option<CoreInfo>,
    pub terminal: Option<super::TerminalChange>,
    /// Set when an inbound `Refused` cleanly disconnected `active_gen` so the domain emits `News::Disconnected` once.
    pub disconnected: Option<(ConnGen, MachineState)>,
}

/// All live (non-persisted) state for one paired machine, anchored to its active [`ConnGen`].
#[derive(Debug, Clone, PartialEq)]
pub struct LiveLink {
    pub machine: MachineId,
    /// Currently active connection generation (`None` while offline/disconnected).
    active_gen: Option<ConnGen>,
    /// A pending initial dial owns no generation and cannot overlap an active link or its retry timer.
    pub(super) dial: Option<super::Dial>,
    /// Fixed at adoption. Transport heartbeats do not constitute a protocol welcome.
    welcome_by: Option<Moment>,
    /// Some when the transport monitors and races replacements. Only observed progress advances this clock.
    monitor: Option<Moment>,
    /// Highest generation ever issued for this machine (durable across removal + re-pair and restarts).
    last_gen: u64,
    pub state: MachineState,
    /// When the machine entered its current offline/stale/reconnecting state, or was last seen online.
    pub since: Option<Wall>,
    pub last_heard: Option<Moment>,
    pub problem: Option<Line>,
    /// Raw diagnostic text (e.g. ssh stderr); shown ONLY at this machine (`See::here`).
    pub said: Option<Text>,
    pub doing: Option<Line>,
    pub remote_core: Option<CoreInfo>,
    pub backoff: Backoff,
    pub retry_at: Option<Moment>,
    /// True when something of ours is running on this online peer (drives `Domain::keeps_awake`).
    pub has_running_work: bool,
    /// Whether this link currently has an attached local viewer (switches heartbeat from 15 s to 3 s / 5 s).
    pub viewer_attached: bool,
    pub subscribed_views: bool,
    pub resume: RequestResume,
    pub gate: ViewGate,
    pub(super) terminals: super::terminals::RemoteTerminals,
}

impl LiveLink {
    /// Creates an offline `LiveLink` under a **fresh** live `client_run`, restoring ONLY durable `last_gen` and `slots`.
    pub fn from_journal(machine: MachineId, client_run: ClientId, journal: Option<&MachineJournal>) -> Self {
        let last_gen = journal.map_or(0, |j| j.last_gen);
        let saved_slots = journal.map_or_else(Vec::new, |j| j.slots.clone());
        let resume = RequestResume::from_saved(machine, client_run, saved_slots);
        let gate = ViewGate::new_offline(machine, last_gen);
        Self {
            machine,
            active_gen: None,
            dial: None,
            welcome_by: None,
            monitor: None,
            last_gen,
            state: MachineState::Offline,
            since: None,
            last_heard: None,
            problem: None,
            said: None,
            doing: None,
            remote_core: None,
            backoff: Backoff::default(),
            retry_at: None,
            has_running_work: false,
            viewer_attached: true,
            subscribed_views: false,
            resume,
            gate,
            terminals: Default::default(),
        }
    }

    pub fn new(machine: MachineId, client_run: ClientId) -> Self {
        Self::from_journal(machine, client_run, None)
    }

    pub fn current_gen(&self) -> Option<ConnGen> {
        self.active_gen
    }

    pub fn last_gen(&self) -> u64 {
        self.last_gen
    }

    /// Re-checks connection ownership before any effect leaves or any inbound answer/close is applied.
    pub fn is_current(&self, conn_gen: ConnGen) -> bool {
        self.active_gen == Some(conn_gen)
    }

    pub fn views(&self) -> Option<&Views> {
        self.gate.views()
    }

    /// Snapshots durable journal fields (`last_gen`, `slots`) while preserving `last_removed_clock`.
    pub fn to_journal(&self, last_removed_clock: u64) -> MachineJournal {
        MachineJournal { last_gen: self.last_gen, last_removed_clock, slots: self.resume.to_saved() }
    }

    /// Atomically adopts a new connection in one unit, bumping `ConnGen` strictly above `last_gen`
    /// and shutting out every older connection (including any previously open one!).
    /// Keeps the live `client_run`, `next_seq`, and contiguous `received` watermark across same-process reconnects.
    pub fn adopt_connection(&mut self, local_machine: MachineId, local_name: Line, local_version: Option<Line>, now: Moment) -> (ConnGen, Hello) {
        if let Some(old_gen) = self.active_gen {
            self.resume.on_disconnect(old_gen);
            self.terminals.disconnect();
        }
        let new_gen = ConnGen(self.last_gen.checked_add(1).expect("connection generation overflow"));
        self.last_gen = new_gen.0;
        self.active_gen = Some(new_gen);
        self.dial = None;
        self.welcome_by = Some(now.after(WELCOME_LIMIT));
        self.monitor = None;
        self.viewer_attached = true;
        self.state = MachineState::Connecting;
        self.last_heard = Some(now);
        self.retry_at = None;
        self.subscribed_views = false;
        self.gate.adopt_connection(new_gen);
        let hello = Hello {
            protocol: PROTOCOL,
            client: HelloClient::Machine(MachineHello { machine: local_machine, name: local_name }),
            version: local_version,
            run: Some(ClientRun { id: self.resume.client_run(), received: self.resume.received() }),
        };
        (new_gen, hello)
    }

    /// The authenticated update-only exchange never becomes a command link.
    pub(super) fn update_only(&mut self, generation: ConnGen, now: Moment) -> Result<(), Refusal> {
        if !self.is_current(generation) || self.welcome_by.is_none_or(|until| now >= until) {
            return Err(Refusal::new(ErrorCode::Stale, "The update connection was replaced."));
        }
        self.welcome_by = None;
        self.state = MachineState::NeedsUpdate;
        self.remote_core = None;
        self.problem = None;
        Ok(())
    }

    /// Dispatches a command on `conn_gen`, allocating one slot inside `RequestResume` (`slots.len() < IN_FLIGHT_MAX`).
    pub fn dispatch(&mut self, conn_gen: ConnGen, command: Command) -> Result<(RequestId, ClientMessage), Refusal> {
        if !self.is_current(conn_gen) {
            return Err(Refusal::new(ErrorCode::Stale, "This machine connection has already been replaced."));
        }
        if !matches!(self.state, MachineState::Online | MachineState::Stale) {
            return Err(Refusal::new(ErrorCode::MachineOffline, "That machine can't be reached right now."));
        }
        self.resume.dispatch(conn_gen, command)
    }

    /// Processes an inbound `CoreMessage` arriving on `conn_gen`.
    ///
    /// If `conn_gen` is not the active generation (including after disconnect!), returns
    /// `Ok(LinkEffects { ignored: true, .. })` without mutating any state.
    pub fn on_core_message(&mut self, conn_gen: ConnGen, msg: CoreMessage, encoded_bytes: usize, now: Moment, wall: Wall, enabled: bool) -> Result<LinkEffects, PeerViolation> {
        if !self.is_current(conn_gen) || self.state == MachineState::NeedsUpdate {
            return Ok(LinkEffects { ignored: true, ..LinkEffects::default() });
        }
        if self.welcome_by.is_some_and(|at| now >= at) {
            self.on_disconnect(conn_gen, MachineState::Offline, None, None, now, wall, enabled);
            return Ok(LinkEffects { ignored: true, disconnected: Some((conn_gen, MachineState::Offline)), ..LinkEffects::default() });
        }
        self.last_heard = Some(now);
        let mut effects = LinkEffects::default();

        match msg {
            CoreMessage::Welcome(welcome) => {
                if welcome.core.machine != self.machine {
                    return Err(PeerViolation(Refusal::new(ErrorCode::NotDeckhand, "Peer answered with a different machine identity than its pinned key.")));
                }
                let probes = self.resume.on_welcome(conn_gen, &welcome)?;
                let (old_os, old_arch) = self.remote_core.as_ref().map_or_else(|| (Line::new("").expect("empty"), Line::new("").expect("empty")), |c| (c.os.clone(), c.arch.clone()));
                let (os, arch) = clean_os_arch(welcome.core.os.as_str(), welcome.core.arch.as_str(), &old_os, &old_arch);
                let mut cleaned_core = welcome.core.clone();
                cleaned_core.os = os;
                cleaned_core.arch = arch;
                self.remote_core = Some(cleaned_core.clone());
                self.welcome_by = None;
                self.state = MachineState::Online;
                self.since = Some(wall);
                self.problem = None;
                self.said = None;
                self.doing = None;
                self.retry_at = None;
                self.backoff.up(now);
                self.subscribed_views = true;
                effects.core_info = Some(cleaned_core);
                // Subscribe to the mirror view first so the first whole view unlocks any held terminals.
                effects.send.push(mirror_subscribe());
                effects.send.extend(probes);
                self.terminals.resume(&mut effects.send);
            }
            CoreMessage::TerminalAttached(msg) => {
                effects.terminal = self.terminals.attached(self.machine, conn_gen, msg, now);
                effects.ignored = effects.terminal.is_none();
            }
            CoreMessage::TerminalGone(msg) => {
                effects.terminal = self.terminals.gone(self.machine, msg);
                effects.ignored = effects.terminal.is_none();
            }
            CoreMessage::ViewFull(full) => {
                let action = self.gate.take_full(conn_gen, full, encoded_bytes, now);
                self.apply_gate_action(action, &mut effects);
            }
            CoreMessage::ViewDelta(delta) => {
                let action = self.gate.take_delta(conn_gen, delta, encoded_bytes);
                self.apply_gate_action(action, &mut effects);
            }
            CoreMessage::Result(result) => {
                self.apply_answer(conn_gen, Answer::from(result), now, &mut effects)?;
            }
            CoreMessage::Finished(finished) => {
                self.apply_answer(conn_gen, Answer::from(finished), now, &mut effects)?;
            }
            CoreMessage::Refused(refused) => {
                let next_state = state_for_refusal(refused.refusal.code());
                let problem = Some(Line::cleaned(refused.refusal.message()));
                if self.on_disconnect(conn_gen, next_state, problem, None, now, wall, enabled) {
                    effects.disconnected = Some((conn_gen, next_state));
                }
            }
            CoreMessage::Pong(_) if self.state == MachineState::Stale => {
                self.state = MachineState::Online;
            }
            _ => {}
        }
        Ok(effects)
    }

    /// Processes a completed `ViewLarge` byte stream on `conn_gen`.
    pub fn on_view_large(&mut self, conn_gen: ConnGen, at: ViewRev, bytes: &[u8], now: Moment) -> LinkEffects {
        if !self.is_current(conn_gen) || self.state == MachineState::NeedsUpdate {
            return LinkEffects { ignored: true, ..LinkEffects::default() };
        }
        self.last_heard = Some(now);
        let mut effects = LinkEffects::default();
        let action = self.gate.take_large(conn_gen, at, bytes, now);
        self.apply_gate_action(action, &mut effects);
        effects
    }

    /// Single disconnect transition for explicit close, inbound `Refused`, disable, and heartbeat timeout.
    ///
    /// Returns `false` and changes NOTHING if `conn_gen` is not the active connection.
    /// Immediately invalidates `active_gen`, freezes the mirror picture, marks open slots `Uncertain`
    /// and held terminals `Coverage::NextWhole`, and schedules backoff retry if `schedule_backoff && !waits_for_user(state)`.
    #[allow(clippy::too_many_arguments, reason = "explicit link disconnect transition facts")]
    pub fn on_disconnect(&mut self, conn_gen: ConnGen, next_state: MachineState, problem: Option<Line>, said: Option<Text>, now: Moment, wall: Wall, schedule_backoff: bool) -> bool {
        if !self.is_current(conn_gen) {
            return false;
        }
        self.active_gen = None;
        self.welcome_by = None;
        self.monitor = None;
        self.resume.on_disconnect(conn_gen);
        self.gate.on_disconnect();
        self.terminals.disconnect();
        self.subscribed_views = false;
        self.mark_down(next_state, problem, said, now, wall, schedule_backoff);
        true
    }

    pub(super) fn dial_failed(&mut self, now: Moment, wall: Wall) {
        assert!(self.active_gen.is_none() && self.dial.is_some() && self.retry_at.is_none());
        self.dial = None;
        self.mark_down(MachineState::Offline, None, None, now, wall, true);
    }

    fn mark_down(&mut self, next_state: MachineState, problem: Option<Line>, said: Option<Text>, now: Moment, wall: Wall, schedule_backoff: bool) {
        self.state = next_state;
        self.since = Some(wall);
        self.problem = problem;
        self.said = said;
        self.doing = None;
        self.has_running_work = false;
        if schedule_backoff && !waits_for_user(next_state) && matches!(next_state, MachineState::Offline | MachineState::Reconnecting) {
            let wait = self.backoff.down(now);
            self.retry_at = Some(now.after(wait));
        } else {
            self.retry_at = None;
        }
    }

    /// Resets backoff and requests an immediate reconnect (user clicked Connect or edited a waiting machine).
    pub fn request_connect(&mut self, _now: Moment, enabled: bool) -> bool {
        if !enabled || self.dial.is_some() || self.active_gen.is_some() {
            return false;
        }
        self.backoff.reset();
        self.retry_at = None;
        self.state = MachineState::Reconnecting;
        self.problem = None;
        self.said = None;
        true
    }

    /// Disables all live connection activity when `machines_on` is turned off, keeping the frozen list.
    pub fn stop_for_disabled(&mut self, wall: Wall) -> Option<ConnGen> {
        self.dial = None;
        let old = self.active_gen;
        if let Some(conn_gen) = old {
            self.on_disconnect(conn_gen, MachineState::Offline, None, None, Moment(0), wall, false);
        } else {
            self.state = MachineState::Offline;
            self.since = Some(wall);
            self.has_running_work = false;
            self.problem = None;
            self.said = None;
            self.doing = None;
        }
        self.backoff.reset();
        self.retry_at = None;
        old
    }

    pub(super) fn monitor_health(&mut self, viewer_attached: bool, heard_at: Option<Moment>, now: Moment, wall: Wall) {
        self.viewer_attached = viewer_attached;
        let last = self.monitor.get_or_insert(self.last_heard.expect("active generation"));
        if let Some(at) = heard_at.filter(|at| *at > *last && *at <= now) {
            *last = at;
            if self.state == MachineState::Stale && now.since(at) < self.stale_after() {
                self.state = MachineState::Online;
                self.since = Some(wall);
            }
        }
    }

    fn stale_after(&self) -> Duration {
        if self.viewer_attached { STALE_AFTER } else { IDLE_STALE_AFTER }
    }

    /// Earliest timer deadline for this machine (backoff retry, heartbeat staleness, 30 s full-view retry, or restored `Running` poll).
    pub fn next_deadline(&self, enabled: bool) -> Option<Moment> {
        let online = matches!(self.state, MachineState::Online | MachineState::Stale) && self.active_gen.is_some();
        let retry = if enabled && !waits_for_user(self.state) { self.retry_at } else { None };
        let full_retry = if online { self.gate.full_retry_at() } else { None };
        let outcome_poll = if online { self.resume.next_poll_deadline() } else { None };
        let heartbeat = self.heartbeat_deadline();
        [self.dial.map(|d| d.until), self.welcome_by, retry, full_retry, outcome_poll, heartbeat].into_iter().flatten().min()
    }

    /// Advances any due timers at `now` / `wall` and returns concrete effects for the domain to emit.
    pub fn on_due(&mut self, now: Moment, wall: Wall, enabled: bool) -> DueOutcome {
        let mut out = DueOutcome::default();
        if self.dial.is_some_and(|d| now >= d.until) {
            self.dial_failed(now, wall);
            return out;
        }
        if let Some(active) = self.active_gen
            && (self.welcome_by.is_some_and(|at| now >= at) || self.monitor.is_some_and(|last| now.since(last) >= MONITOR_LIMIT))
        {
            self.on_disconnect(active, MachineState::Offline, None, None, now, wall, enabled);
            out.disconnected = Some((active, MachineState::Offline));
            return out;
        }

        if matches!(self.state, MachineState::Online | MachineState::Stale)
            && let Some(active) = self.active_gen
        {
            if let Some(GateAction::RequestFull) = self.gate.due(now) {
                out.subscribe_whole = Some(active);
            }
            let probes = self.resume.due_probes(active, now);
            if !probes.is_empty() {
                out.send = Some((active, probes));
            }
            if let Some(last) = self.monitor.or(self.last_heard) {
                let elapsed = now.since(last);
                if self.monitor.is_none() && self.viewer_attached && elapsed >= RECONNECT_AFTER {
                    let state = if enabled { MachineState::Reconnecting } else { MachineState::Offline };
                    self.on_disconnect(active, state, None, None, now, wall, false);
                    out.subscribe_whole = None;
                    out.send = None;
                    out.disconnected = Some((active, state));
                    out.should_reconnect = enabled;
                } else if elapsed >= self.stale_after() && self.state == MachineState::Online {
                    self.state = MachineState::Stale;
                    self.since = Some(wall);
                }
            }
        }

        if enabled && !waits_for_user(self.state) && self.retry_at.is_some_and(|at| now >= at) {
            self.retry_at = None;
            self.state = MachineState::Reconnecting;
            out.should_reconnect = true;
        }
        out
    }

    /// Whether this link keeps the core awake (`Online` with something of ours running there).
    pub fn keeps_awake(&self) -> bool {
        self.state == MachineState::Online && self.active_gen.is_some() && self.has_running_work
    }

    /// Checks all invariants on this live link.
    pub fn check(&self) {
        assert!(self.dial.is_none() || (self.state == MachineState::Reconnecting && self.active_gen.is_none() && self.retry_at.is_none()));
        assert_eq!(self.welcome_by.is_some(), self.active_gen.is_some() && self.state == MachineState::Connecting);
        assert!(self.monitor.is_none() || self.active_gen.is_some());
        if let Some(active) = self.active_gen {
            assert!(active.0 >= 1, "active ConnGen must be >= 1");
            assert_eq!(active.0, self.last_gen, "active ConnGen must match last_gen");
        }
        assert_eq!(self.gate.current_gen(), self.active_gen, "ViewGate active ConnGen out of sync with LiveLink");
        assert_eq!(self.gate.last_gen(), self.last_gen, "ViewGate last_gen out of sync with LiveLink");
        if waits_for_user(self.state) {
            assert!(self.retry_at.is_none(), "status {:?} waits for user and must never have a retry timer", self.state);
        }
        self.resume.check();
        self.gate.check();
        self.terminals.check(self.active_gen);
    }

    fn heartbeat_deadline(&self) -> Option<Moment> {
        self.active_gen?;
        let last = self.monitor.or(self.last_heard)?;
        match self.state {
            MachineState::Online => Some(last.after(self.stale_after())),
            _ if self.monitor.is_some() => Some(last.after(MONITOR_LIMIT)),
            MachineState::Stale if self.viewer_attached => Some(last.after(RECONNECT_AFTER)),
            _ => None,
        }
    }

    fn apply_gate_action(&mut self, action: GateAction, effects: &mut LinkEffects) {
        match action {
            GateAction::Applied { .. } => {
                effects.mirror_updated = true;
                let gate = &self.gate;
                let batch = self.resume.drain_covered(|cov| gate.covers(cov));
                merge_batch(batch, effects);
            }
            GateAction::RequestFull => effects.send.push(mirror_subscribe()),
            GateAction::Skip => {}
        }
    }

    fn apply_answer(&mut self, conn_gen: ConnGen, answer: Answer, now: Moment, effects: &mut LinkEffects) -> Result<(), PeerViolation> {
        let gate = &self.gate;
        let batch = self.resume.on_answer(conn_gen, answer, now, |cov| gate.covers(cov))?;
        merge_batch(batch, effects);
        Ok(())
    }
}

fn merge_batch(batch: ResumeBatch, effects: &mut LinkEffects) {
    effects.send.extend(batch.send);
    effects.released.extend(batch.released);
    effects.pending.extend(batch.pending);
    effects.confirmations.extend(batch.confirmations);
    effects.reconciled.extend(batch.reconciled);
    if batch.duplicate {
        effects.ignored = true;
    }
}

pub fn mirror_subscribe() -> ClientMessage {
    ClientMessage::ViewSubscribe(ViewSubscribe { views: vec![Selector::Mirror(TheMirror {})] })
}

/// Maps a peer's `Refused` error code to the user-facing `MachineState`.
pub fn state_for_refusal(code: ErrorCode) -> MachineState {
    match code {
        ErrorCode::NotAccepting | ErrorCode::SwitchedOff | ErrorCode::UnknownToken | ErrorCode::NotDeckhand => MachineState::Refused,
        ErrorCode::ClientOutdated | ErrorCode::CoreOutdated => MachineState::NeedsUpdate,
        ErrorCode::Unsupported => MachineState::Unsupported,
        _ => MachineState::Offline,
    }
}
