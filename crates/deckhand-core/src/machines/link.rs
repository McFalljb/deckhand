//! One present connection generation (`ConnGen`) per paired machine, link lifecycle, and heartbeat/backoff timers.
//!
//! Everything live hangs off `ConnGen`. A new connection takes over atomically in one unit;
//! anything an older connection still says (including its close) is ignored.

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

use super::{
    gate::{GateAction, ReleasedResult, ViewGate},
    record::{Backoff, clean_os_arch, waits_for_user},
    resume::{PeerViolation, RequestResume, ResumeEvent},
};

/// Heartbeat staleness thresholds (plan §3.6): stale at 3 s, reconnecting at 5 s with viewer, 15 s idle.
pub const STALE_AFTER: Duration = Duration::from_secs(3);
pub const RECONNECT_AFTER: Duration = Duration::from_secs(5);
pub const IDLE_STALE_AFTER: Duration = Duration::from_secs(15);

/// Monotonically increasing generation number for a machine's active connection.
/// Starts at 1 and is never reused for the same machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConnGen(pub u64);

impl ConnGen {
    pub const FIRST: Self = Self(1);
    pub fn next(self) -> Self {
        Self(self.0.checked_add(1).expect("connection generation overflow"))
    }
}

/// Outbound messages and delivered outcomes produced by handling an inbound message on a [`LiveLink`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LinkEffects {
    /// Messages to send on `current_gen` (e.g. `view.subscribe`, `received`, `request.outcome` probes).
    pub send: Vec<ClientMessage>,
    /// Results that passed the `view_rev` barrier and can now be delivered to callers.
    pub released: Vec<ReleasedResult>,
    /// Requests whose status became `Pending` on the peer.
    pub pending: Vec<RequestId>,
    /// Requests awaiting user confirmation on the peer.
    pub confirmations: Vec<(RequestId, NeedsConfirmation)>,
    /// Non-final or missing outcomes reconciled via `request.outcome` (`Running`, `NotRun`, `Unknown`).
    pub reconciled: Vec<(RequestId, RequestOutcomeReply)>,
    /// Whether the inbound message was ignored (e.g. stale `ConnGen` or duplicate).
    pub ignored: bool,
    /// Updated validated `(os, arch, version, managed, runs_without_login)` learned from `Welcome`.
    pub core_info: Option<CoreInfo>,
}

/// All live (non-persisted) state for one paired machine, anchored to its current [`ConnGen`].
#[derive(Debug, Clone, PartialEq)]
pub struct LiveLink {
    pub machine: MachineId,
    conn_gen: ConnGen,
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
    pub fn new(machine: MachineId, client_run: ClientId) -> Self {
        let conn_gen = ConnGen::FIRST;
        Self {
            machine,
            conn_gen,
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
            resume: RequestResume::new(client_run),
            gate: ViewGate::new(machine, conn_gen),
        }
    }

    pub fn current_gen(&self) -> ConnGen {
        self.conn_gen
    }

    /// Re-checks connection ownership before any effect leaves or any inbound answer/close is applied.
    pub fn is_current(&self, conn_gen: ConnGen) -> bool {
        self.conn_gen == conn_gen
    }

    pub fn views(&self) -> Option<&Views> {
        self.gate.views()
    }

    /// Atomically adopts a new connection in one unit, bumping `ConnGen` and shutting out every older connection.
    /// Returns the new `ConnGen` and the `Hello` to send to the peer.
    pub fn adopt_connection(&mut self, local_machine: MachineId, local_name: Line, local_version: Option<Line>, now: Moment) -> (ConnGen, Hello) {
        let new_gen = self.conn_gen.next();
        self.conn_gen = new_gen;
        self.state = MachineState::Connecting;
        self.last_heard = Some(now);
        self.retry_at = None;
        self.subscribed_views = false;
        self.gate.adopt_connection(new_gen);
        // Any in-flight requests from an earlier link stay in `resume` (marked Unknown if the old link dropped
        // or still open until `Welcome.again` / `request.outcome` resolves them).
        let hello = Hello {
            protocol: PROTOCOL,
            client: HelloClient::Machine(MachineHello { machine: local_machine, name: local_name }),
            version: local_version,
            run: Some(ClientRun { id: self.resume.client_run(), received: self.resume.received() }),
        };
        (new_gen, hello)
    }

    /// Dispatches a command on `conn_gen`, re-checking that `conn_gen` is still current.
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
    /// If `conn_gen != self.conn_gen`, returns `Ok(LinkEffects { ignored: true, .. })` without mutating any state!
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
                GateAction::Applied(released) => effects.released = released,
                GateAction::RequestFull => effects.send.push(mirror_subscribe()),
                GateAction::Skip => {}
            },
            CoreMessage::ViewDelta(delta) => match self.gate.take_delta(conn_gen, delta, encoded_bytes) {
                GateAction::Applied(released) => effects.released = released,
                GateAction::RequestFull => effects.send.push(mirror_subscribe()),
                GateAction::Skip => {}
            },
            CoreMessage::Result(result) => {
                let (ev, ack) = self.resume.on_result(conn_gen, result)?;
                if let Some(ack) = ack {
                    effects.send.push(ack);
                }
                self.apply_resume_event(conn_gen, ev, &mut effects)?;
            }
            CoreMessage::Finished(finished) => {
                let (ev, ack) = self.resume.on_finished(conn_gen, finished)?;
                if let Some(ack) = ack {
                    effects.send.push(ack);
                }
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
            GateAction::Applied(released) => effects.released = released,
            GateAction::RequestFull => effects.send.push(mirror_subscribe()),
            GateAction::Skip => {}
        }
        effects
    }

    /// Handles a link close or failure on `conn_gen`.
    ///
    /// Returns `false` and changes NOTHING if `conn_gen` is an older connection!
    /// Never clears the frozen mirror picture; only marks `state` and `since`, turns in-flight requests to `Unknown`,
    /// and schedules backoff retry if `enabled && !waits_for_user(state)`.
    #[allow(clippy::too_many_arguments, reason = "explicit link disconnect transition facts")]
    pub fn on_disconnect(&mut self, conn_gen: ConnGen, next_state: MachineState, problem: Option<Line>, said: Option<Text>, now: Moment, wall: Wall, enabled: bool) -> bool {
        if !self.is_current(conn_gen) {
            return false;
        }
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

    /// Resets backoff and schedules an immediate retry (user clicked Connect or edited a waiting machine).
    pub fn request_connect(&mut self, now: Moment, enabled: bool) {
        if !enabled {
            return;
        }
        if matches!(self.state, MachineState::Online | MachineState::Connecting) {
            return;
        }
        self.backoff.reset();
        self.retry_at = Some(now);
        if waits_for_user(self.state) || self.state == MachineState::Offline {
            self.state = MachineState::Reconnecting;
            self.problem = None;
            self.said = None;
        }
    }

    /// Disables all live connection activity when `machines_on` is turned off, keeping the frozen list.
    pub fn stop_for_disabled(&mut self, wall: Wall) {
        let conn_gen = self.conn_gen;
        self.on_disconnect(conn_gen, MachineState::Offline, None, None, Moment(0), wall, false);
        self.backoff.reset();
        self.retry_at = None;
    }

    /// Earliest timer deadline for this machine (backoff retry, heartbeat staleness, or 30 s bad-full view retry).
    pub fn next_deadline(&self, enabled: bool) -> Option<Moment> {
        let retry = if enabled && !waits_for_user(self.state) { self.retry_at } else { None };
        let full_retry = if matches!(self.state, MachineState::Online | MachineState::Stale) { self.gate.full_retry_at() } else { None };
        let heartbeat = self.heartbeat_deadline();
        [retry, full_retry, heartbeat].into_iter().flatten().min()
    }

    /// Advances any due timers at `now` / `wall`. Returns outbound messages (e.g. a delayed full-view request) and whether a reconnect is due.
    pub fn on_due(&mut self, now: Moment, wall: Wall, enabled: bool) -> (Vec<ClientMessage>, bool) {
        let mut send = Vec::new();
        let mut should_reconnect = false;

        if matches!(self.state, MachineState::Online | MachineState::Stale) {
            if let Some(GateAction::RequestFull) = self.gate.due(now) {
                send.push(mirror_subscribe());
            }
            if let Some(last) = self.last_heard {
                let elapsed = now.since(last);
                if self.viewer_attached {
                    if elapsed >= RECONNECT_AFTER {
                        self.state = MachineState::Reconnecting;
                        self.since = Some(wall);
                        should_reconnect = enabled;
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
            should_reconnect = true;
        }
        (send, should_reconnect)
    }

    /// Whether this link keeps the core awake (`Online` with something of ours running there).
    pub fn keeps_awake(&self) -> bool {
        self.state == MachineState::Online && self.has_running_work
    }

    /// Checks all invariants on this live link.
    pub fn check(&self) {
        assert!(self.conn_gen.0 >= 1, "ConnGen must start at 1");
        assert_eq!(self.gate.current_gen(), self.conn_gen, "ViewGate ConnGen out of sync with LiveLink");
        if waits_for_user(self.state) {
            assert!(self.retry_at.is_none(), "status {:?} waits for user and must never have a retry timer", self.state);
        }
        self.resume.check();
        self.gate.check();
    }

    fn heartbeat_deadline(&self) -> Option<Moment> {
        let last = self.last_heard?;
        match self.state {
            MachineState::Online => Some(last.after(if self.viewer_attached { STALE_AFTER } else { IDLE_STALE_AFTER })),
            MachineState::Stale if self.viewer_attached => Some(last.after(RECONNECT_AFTER)),
            _ => None,
        }
    }

    fn apply_resume_event(&mut self, conn_gen: ConnGen, ev: ResumeEvent, effects: &mut LinkEffects) -> Result<(), PeerViolation> {
        match ev {
            ResumeEvent::ResultForBarrier { id, answer, needs } => match self.gate.gate_result(conn_gen, id, answer, needs) {
                Ok(Some(released)) => effects.released.push(released),
                Ok(None) => {}
                Err(refusal) => return Err(PeerViolation(refusal)),
            },
            ResumeEvent::BecamePending { id } => effects.pending.push(id),
            ResumeEvent::AskedConfirmation { id, ask } => effects.confirmations.push((id, ask)),
            ResumeEvent::Reconciled { target, outcome } => effects.reconciled.push((target, outcome)),
            ResumeEvent::Duplicate => effects.ignored = true,
        }
        Ok(())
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
