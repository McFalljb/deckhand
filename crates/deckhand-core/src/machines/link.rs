//! One present connection generation (`ConnGen`) per paired machine, link lifecycle, and heartbeat/backoff timers.
//!
//! Everything live hangs off `active_gen: Option<ConnGen>`. Disconnecting immediately clears `active_gen`
//! so delayed messages on the dead link are ignored; a new connection atomically allocates a strictly larger
//! `ConnGen` from the durable monotonic counter (never reset across removal + re-pairing).

use std::time::Duration;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::{Command, desk::RequestOutcomeReply},
    error::{ErrorCode, Refusal},
    hello::{Client as HelloClient, ClientRun, CoreInfo, Hello, MachineHello},
    id::{ClientId, MachineId, RequestId},
    message::{ClientMessage, CoreMessage, NeedsConfirmation, ViewSubscribe},
    text::{Line, Text, Wall},
    version::PROTOCOL,
    view::{MachineState, Selector, TheMirror, ViewRev, Views},
};
use serde::{Deserialize, Serialize};

use super::{
    gate::{BarrierPayload, GateAction, ReleasedEvent, ReleasedResult, SavedHeld, ViewGate},
    record::{Backoff, clean_os_arch, waits_for_user},
    resume::{PeerViolation, RequestResume, ResumeEvent, SavedResume},
};

/// Heartbeat staleness thresholds (plan §3.6): stale at 3 s, reconnecting at 5 s with viewer, 15 s idle.
pub const STALE_AFTER: Duration = Duration::from_secs(3);
pub const RECONNECT_AFTER: Duration = Duration::from_secs(5);
pub const IDLE_STALE_AFTER: Duration = Duration::from_secs(15);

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
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MachineJournal {
    /// Highest connection generation ever adopted for this machine (monotonic across remove + re-pair & restarts).
    #[serde(default)]
    pub last_gen: u64,
    /// Global removal clock recorded when this machine was last removed (0 if never removed).
    #[serde(default)]
    pub last_removed_clock: u64,
    /// Persisted request-resume state (`client_run`, `received`, in-flight `RequestId`s & `CommandName`s, probes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<SavedResume>,
    /// Persisted barrier-held events waiting for the peer's next whole view across hub restarts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<SavedHeld>,
}

/// Concrete effects produced when advancing due timers on a [`LiveLink`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DueOutcome {
    /// A 30 s bad-full-view retry timer fired on this active connection generation: send `mirror_subscribe()`.
    pub subscribe_whole: Option<ConnGen>,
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
}

/// All live (non-persisted) state for one paired machine, anchored to its active [`ConnGen`].
#[derive(Debug, Clone, PartialEq)]
pub struct LiveLink {
    pub machine: MachineId,
    /// Currently active connection generation (`None` while offline/disconnected).
    active_gen: Option<ConnGen>,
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
}

impl LiveLink {
    /// Creates an offline `LiveLink` initialized from durable `journal` state (if any).
    pub fn from_journal(machine: MachineId, fallback_client_run: ClientId, journal: Option<&MachineJournal>) -> Self {
        let last_gen = journal.map_or(0, |j| j.last_gen);
        let resume = journal.and_then(|j| j.resume.clone()).map_or_else(|| RequestResume::new(machine, fallback_client_run), |saved| RequestResume::from_saved(machine, saved));
        let mut gate = ViewGate::new_offline(machine, last_gen);
        if let Some(j) = journal
            && !j.held.is_empty()
        {
            gate.restore_held(j.held.clone());
        }
        Self {
            machine,
            active_gen: None,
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

    /// Snapshots durable journal fields (`last_gen`, `resume`, `held`) while preserving `last_removed_clock`.
    pub fn to_journal(&self, last_removed_clock: u64) -> MachineJournal {
        MachineJournal { last_gen: self.last_gen, last_removed_clock, resume: Some(self.resume.to_saved()), held: self.gate.to_saved_held() }
    }

    /// Atomically adopts a new connection in one unit, bumping `ConnGen` strictly above `last_gen`
    /// and shutting out every older connection (including any previously open one!).
    /// Returns the new `ConnGen` and the `Hello` to send to the peer.
    pub fn adopt_connection(&mut self, local_machine: MachineId, local_name: Line, local_version: Option<Line>, now: Moment) -> (ConnGen, Hello) {
        if let Some(old_gen) = self.active_gen {
            // Replacing an open connection without an explicit disconnect still transitions its dispatched requests to Unknown.
            self.resume.on_disconnect(old_gen);
        }
        let new_gen = ConnGen(self.last_gen.checked_add(1).expect("connection generation overflow"));
        self.last_gen = new_gen.0;
        self.active_gen = Some(new_gen);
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

    /// Dispatches a command on `conn_gen`, re-checking that `conn_gen` is still current and
    /// counting held barrier results against `IN_FLIGHT_MAX`.
    pub fn dispatch(&mut self, conn_gen: ConnGen, command: Command) -> Result<(RequestId, ClientMessage), Refusal> {
        if !self.is_current(conn_gen) {
            return Err(Refusal::new(ErrorCode::Stale, "This machine connection has already been replaced."));
        }
        if !matches!(self.state, MachineState::Online | MachineState::Stale) {
            return Err(Refusal::new(ErrorCode::MachineOffline, "That machine can't be reached right now."));
        }
        self.resume.dispatch_with_held(conn_gen, command, self.gate.held_count())
    }

    /// Processes an inbound `CoreMessage` arriving on `conn_gen`.
    ///
    /// If `conn_gen` is not the active generation (including after disconnect!), returns
    /// `Ok(LinkEffects { ignored: true, .. })` without mutating any state!
    pub fn on_core_message(&mut self, conn_gen: ConnGen, msg: CoreMessage, encoded_bytes: usize, now: Moment, wall: Wall, enabled: bool) -> Result<LinkEffects, PeerViolation> {
        if !self.is_current(conn_gen) {
            return Ok(LinkEffects { ignored: true, ..LinkEffects::default() });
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
                self.state = MachineState::Online;
                self.since = Some(wall);
                self.problem = None;
                self.said = None;
                self.doing = None;
                self.retry_at = None;
                self.backoff.up(now);
                self.subscribed_views = true;
                effects.core_info = Some(cleaned_core);
                // Subscribe to the mirror view first so the first whole view unlocks any held results.
                effects.send.push(mirror_subscribe());
                effects.send.extend(probes);
            }
            CoreMessage::ViewFull(full) => match self.gate.take_full(conn_gen, full, encoded_bytes, now) {
                GateAction::Applied(events) => {
                    effects.mirror_updated = true;
                    push_released_events(events, &mut effects);
                }
                GateAction::RequestFull => effects.send.push(mirror_subscribe()),
                GateAction::Skip => {}
            },
            CoreMessage::ViewDelta(delta) => match self.gate.take_delta(conn_gen, delta, encoded_bytes) {
                GateAction::Applied(events) => {
                    effects.mirror_updated = true;
                    push_released_events(events, &mut effects);
                }
                GateAction::RequestFull => effects.send.push(mirror_subscribe()),
                GateAction::Skip => {}
            },
            CoreMessage::Result(result) => {
                let gate = &self.gate;
                let (ev, outbound) = self.resume.on_result_checked(conn_gen, result, |needs| gate.can_accept(conn_gen, needs))?;
                effects.send.extend(outbound);
                self.apply_resume_event(conn_gen, ev, &mut effects)?;
            }
            CoreMessage::Finished(finished) => {
                let gate = &self.gate;
                let (ev, outbound) = self.resume.on_finished_checked(conn_gen, finished, |needs| gate.can_accept(conn_gen, needs))?;
                effects.send.extend(outbound);
                self.apply_resume_event(conn_gen, ev, &mut effects)?;
            }
            CoreMessage::Refused(refused) => {
                let next_state = state_for_refusal(refused.refusal.code());
                let problem = Some(Line::cleaned(refused.refusal.message()));
                self.on_disconnect(conn_gen, next_state, problem, None, now, wall, enabled);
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
        if !self.is_current(conn_gen) {
            return LinkEffects { ignored: true, ..LinkEffects::default() };
        }
        self.last_heard = Some(now);
        let mut effects = LinkEffects::default();
        match self.gate.take_large(conn_gen, at, bytes, now) {
            GateAction::Applied(events) => {
                effects.mirror_updated = true;
                push_released_events(events, &mut effects);
            }
            GateAction::RequestFull => effects.send.push(mirror_subscribe()),
            GateAction::Skip => {}
        }
        effects
    }

    /// Handles a link close or failure on `conn_gen`.
    ///
    /// Returns `false` and changes NOTHING if `conn_gen` is not the active connection!
    /// Immediately invalidates `active_gen`, keeps the frozen mirror picture, marks in-flight requests `Unknown`,
    /// and schedules backoff retry if `enabled && !waits_for_user(state)`.
    #[allow(clippy::too_many_arguments, reason = "explicit link disconnect transition facts")]
    pub fn on_disconnect(&mut self, conn_gen: ConnGen, next_state: MachineState, problem: Option<Line>, said: Option<Text>, now: Moment, wall: Wall, enabled: bool) -> bool {
        if !self.is_current(conn_gen) {
            return false;
        }
        self.active_gen = None;
        self.resume.on_disconnect(conn_gen);
        self.gate.on_disconnect();
        self.subscribed_views = false;
        self.state = next_state;
        self.since = Some(wall);
        self.problem = problem;
        self.said = said;
        self.doing = None;
        self.has_running_work = false;
        if enabled && !waits_for_user(next_state) && matches!(next_state, MachineState::Offline | MachineState::Reconnecting) {
            let wait = self.backoff.down(now);
            self.retry_at = Some(now.after(wait));
        } else {
            self.retry_at = None;
        }
        true
    }

    /// Resets backoff and requests an immediate reconnect (user clicked Connect or edited a waiting machine).
    /// Returns `true` if a reconnect should be initiated now.
    pub fn request_connect(&mut self, _now: Moment, enabled: bool) -> bool {
        if !enabled {
            return false;
        }
        if matches!(self.state, MachineState::Online | MachineState::Connecting) {
            return false;
        }
        self.backoff.reset();
        self.retry_at = None;
        if waits_for_user(self.state) || self.state == MachineState::Offline {
            self.state = MachineState::Reconnecting;
            self.problem = None;
            self.said = None;
        }
        true
    }

    /// Disables all live connection activity when `machines_on` is turned off, keeping the frozen list.
    pub fn stop_for_disabled(&mut self, wall: Wall) -> Option<ConnGen> {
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

    /// Earliest timer deadline for this machine (backoff retry, heartbeat staleness, or 30 s bad-full view retry).
    pub fn next_deadline(&self, enabled: bool) -> Option<Moment> {
        let retry = if enabled && !waits_for_user(self.state) { self.retry_at } else { None };
        let full_retry = if matches!(self.state, MachineState::Online | MachineState::Stale) && self.active_gen.is_some() { self.gate.full_retry_at() } else { None };
        let heartbeat = self.heartbeat_deadline();
        [retry, full_retry, heartbeat].into_iter().flatten().min()
    }

    /// Advances any due timers at `now` / `wall` and returns concrete effects for the domain to emit.
    pub fn on_due(&mut self, now: Moment, wall: Wall, enabled: bool) -> DueOutcome {
        let mut out = DueOutcome::default();

        if matches!(self.state, MachineState::Online | MachineState::Stale)
            && let Some(active) = self.active_gen
        {
            if let Some(GateAction::RequestFull) = self.gate.due(now) {
                out.subscribe_whole = Some(active);
            }
            if let Some(last) = self.last_heard {
                let elapsed = now.since(last);
                if self.viewer_attached {
                    if elapsed >= RECONNECT_AFTER {
                        // Timed-out link must be disconnected cleanly so delayed frames on it are ignored.
                        self.active_gen = None;
                        self.resume.on_disconnect(active);
                        self.gate.on_disconnect();
                        self.subscribed_views = false;
                        self.has_running_work = false;
                        self.state = MachineState::Reconnecting;
                        self.since = Some(wall);
                        out.subscribe_whole = None;
                        out.disconnected = Some((active, MachineState::Reconnecting));
                        out.should_reconnect = enabled;
                    } else if elapsed >= STALE_AFTER && self.state == MachineState::Online {
                        self.state = MachineState::Stale;
                        self.since = Some(wall);
                    }
                } else if elapsed >= IDLE_STALE_AFTER && self.state == MachineState::Online {
                    self.state = MachineState::Stale;
                    self.since = Some(wall);
                }
            }
        }

        if enabled && !waits_for_user(self.state) && self.retry_at.is_some_and(|at| now >= at) {
            self.retry_at = None;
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
    }

    fn heartbeat_deadline(&self) -> Option<Moment> {
        self.active_gen?;
        let last = self.last_heard?;
        match self.state {
            MachineState::Online => Some(last.after(if self.viewer_attached { STALE_AFTER } else { IDLE_STALE_AFTER })),
            MachineState::Stale if self.viewer_attached => Some(last.after(RECONNECT_AFTER)),
            _ => None,
        }
    }

    fn apply_resume_event(&mut self, conn_gen: ConnGen, ev: ResumeEvent, effects: &mut LinkEffects) -> Result<(), PeerViolation> {
        let (payload, needs) = match ev {
            ResumeEvent::ResultForBarrier { id, answer, needs } => (BarrierPayload::Final { id, answer }, needs),
            ResumeEvent::BecamePending { id, needs } => (BarrierPayload::Pending { id }, needs),
            ResumeEvent::AskedConfirmation { id, ask, needs } => (BarrierPayload::NeedsConfirmation { id, ask }, needs),
            ResumeEvent::Reconciled { target, outcome, needs } => (BarrierPayload::Reconciled { target, outcome }, needs),
            ResumeEvent::Duplicate => {
                effects.ignored = true;
                return Ok(());
            }
        };
        match self.gate.gate_event(conn_gen, payload, needs) {
            Ok(Some(released)) => push_released_events(vec![released], effects),
            Ok(None) => {}
            Err(refusal) => return Err(PeerViolation(refusal)),
        }
        Ok(())
    }
}

fn push_released_events(events: Vec<ReleasedEvent>, effects: &mut LinkEffects) {
    for ev in events {
        match ev.payload {
            BarrierPayload::Final { id, answer } => effects.released.push(ReleasedResult { id, answer, needs: ev.needs, from_gen: ev.from_gen }),
            BarrierPayload::Pending { id } => effects.pending.push(id),
            BarrierPayload::NeedsConfirmation { id, ask } => effects.confirmations.push((id, ask)),
            BarrierPayload::Reconciled { target, outcome } => effects.reconciled.push((target, outcome)),
        }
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
