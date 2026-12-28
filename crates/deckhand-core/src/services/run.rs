//! Managed services supervisor: one durable generation slot (`GenerationSlot`), one durable
//! desired action (`DesiredAction`), one reconciliation function (`reconcile_attach`), one
//! retirement gate (`try_retire`), one serialized generation-bound control worker (`AfterControl`),
//! and one `StopAll` shutdown coordinator.

use std::{collections::BTreeMap, time::Duration};

use deckhand_holder_wire::{
    ChildKey, Instance, Moment,
    launch::{Kind, Role, SERVICE_RECEIPT_REVISION, Service as HolderService},
    record::ChildRecord,
};
use deckhand_protocol::{
    activity::{Exit, Failed as ActivityFailed, Lost, Outcome as ActivityOutcome, Stopped as ActivityStopped, Succeeded},
    authority::{Is, Target},
    caller::Placement,
    command::{
        automation::{ServiceDelete, ServiceHealth, ServiceRestart, ServiceStart, ServiceStateReply, ServiceStatus, ServiceStop},
        desk::{Done, NoticeKind},
        library::LedgerKind,
    },
    error::{ErrorCode, Refusal},
    id::{PluginId, ServiceId},
    plugin::{RestartPolicy, StartPolicy},
    policy::Reach,
    text::{Line, Sha256, Wall},
};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::{
    activity::{self, Notice},
    engine::{
        Cx, GivenUp, Handle, Now, Outcome, Step, Unasked,
        io::{ProcessId, ServiceControl, ServiceProcess, ServiceReceipt, ServiceSignal},
        on,
    },
    launch::{self, LaunchPlan, Launches, Owner as LaunchOwner, Spec as LaunchSpec},
    ledger,
    model::{Model, News as ModelNews, place::Words, rows::Unread},
    terminal::{self, Fate, Terminals},
};

use super::{
    News, Services,
    approve::{self, Owner, Record, hash_short, lookup},
    health::{
        ALIVE_MS, BACKOFF_RESET_MS, CLEANUP_RETRY_MS, DAEMON_MS, ExitPortCheckWork, HealthProbeWork, KILL_AGAIN_MS, LOOP_FAILS, LOOP_WINDOW_MS, PROBE_EVERY_MS, PROBE_RUNNING_TIMEOUT,
        PROBE_STARTING_MS, PROBE_STARTING_TIMEOUT, ProbeResult, START_TIMEOUT_MS, STOP_ALL_BUDGET_MS, STOP_GRACE_MS, UNHEALTHY_AFTER, backoff_ms,
    },
    owns::{DeleteFilesWork, DeleteOutcome, InspectWork, PreSpawn, PreSpawnWork, SignalWork},
    spec::{self, Secrets},
};

/// Maximum wait for `service.delete` while stopping a running service before deleting files.
const DELETE_STOP_WAIT: Duration = Duration::from_secs(20);
/// Recheck interval while draining an abandoned `DeleteFilesWork` worker.
const DELETE_DRAIN_AGAIN: Duration = Duration::from_secs(1);

// ---- pure supervisor state machine

/// Supervision status of a single service (derived from `GenerationSlot` + `DesiredAction`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Stopped,
    Waiting,
    Starting,
    Running,
    Unhealthy,
    Stopping,
    Backoff,
    Away,
    Failed,
}

impl Status {
    pub fn as_wire(self, changed: bool) -> ServiceStatus {
        match self {
            Self::Stopped if changed => ServiceStatus::WaitingForReview,
            Self::Stopped => ServiceStatus::Stopped,
            Self::Waiting => ServiceStatus::Waiting,
            Self::Starting => ServiceStatus::Starting,
            Self::Running => ServiceStatus::Running,
            Self::Unhealthy => ServiceStatus::Unhealthy,
            Self::Stopping => ServiceStatus::Stopping,
            Self::Backoff => ServiceStatus::Backoff,
            Self::Away => ServiceStatus::Away,
            Self::Failed => ServiceStatus::Failed,
        }
    }

    pub const fn as_model_str(self) -> &'static str {
        match self {
            Self::Stopped => "Stopped",
            Self::Waiting => "Waiting",
            Self::Starting => "Starting",
            Self::Running => "Running",
            Self::Unhealthy => "Unhealthy",
            Self::Stopping => "Stopping",
            Self::Backoff => "Backoff",
            Self::Away => "Away",
            Self::Failed => "Failed",
        }
    }
}

/// What follows `Status::Stopping` once the process group and `run.lock` are proven gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopIntent {
    #[default]
    None,
    Stop,
    Restart,
    Recover,
    Replace,
    Delete,
}

impl StopIntent {
    pub const fn as_model_str(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Stop => "Stop",
            Self::Restart => "Restart",
            Self::Recover => "Recover",
            Self::Replace => "Replace",
            Self::Delete => "Delete",
        }
    }
}

/// Durable desired lifecycle action stored independently of display status and slot state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesiredAction {
    #[default]
    None,
    Start,
    Stop,
    Restart,
    Recover,
    Replace,
    Delete,
}

impl DesiredAction {
    pub const fn is_stop_like(self) -> bool {
        matches!(self, Self::Stop | Self::Restart | Self::Recover | Self::Replace | Self::Delete)
    }

    pub const fn as_stop_intent(self) -> StopIntent {
        match self {
            Self::None | Self::Start => StopIntent::None,
            Self::Stop => StopIntent::Stop,
            Self::Restart => StopIntent::Restart,
            Self::Recover => StopIntent::Recover,
            Self::Replace => StopIntent::Replace,
            Self::Delete => StopIntent::Delete,
        }
    }

    pub const fn from_stop_intent(intent: StopIntent) -> Self {
        match intent {
            StopIntent::None => Self::None,
            StopIntent::Stop => Self::Stop,
            StopIntent::Restart => Self::Restart,
            StopIntent::Recover => Self::Recover,
            StopIntent::Replace => Self::Replace,
            StopIntent::Delete => Self::Delete,
        }
    }
}

/// Mutually exclusive lifecycle state of the single active or unresolved service generation.
/// No new generation may begin until the slot is `Vacant`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GenerationSlot {
    /// No active or unresolved generation exists.
    #[default]
    Vacant,
    /// Pre-spawn verification (`PreSpawnWork`) is running for `generation`; nothing has been submitted to a holder.
    Preparing {
        generation: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approved_hash: Option<Sha256>,
        #[serde(default)]
        approved_short: u64,
    },
    /// Submitted to `holder` via `launch::start` in `boot`, awaiting `Fate::Ran(pid)` / `Failed` / `Ended`.
    /// Leader process identity is NOT yet known: destructive OS signals MUST NOT target this slot.
    Submitted {
        generation: u64,
        #[serde(default)]
        boot: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        holder: Option<Instance>,
        child: ChildKey,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approved_hash: Option<Sha256>,
        #[serde(default)]
        approved_short: u64,
    },
    /// Active running generation with known OS process identity `leader`.
    Running {
        generation: u64,
        #[serde(default)]
        boot: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        holder: Option<Instance>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        child: Option<ChildKey>,
        leader: ProcessId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approved_hash: Option<Sha256>,
        #[serde(default)]
        approved_short: u64,
        /// True once startup health/alive window succeeded (`Running` vs `Starting`).
        #[serde(default)]
        up: bool,
        /// True after `UNHEALTHY_AFTER` consecutive health failures (`Unhealthy`).
        #[serde(default)]
        unhealthy: bool,
    },
    /// Stopping or cleaning up `generation`. Retires to `Vacant` ONLY through the sole retirement gate
    /// `try_retire` once `(proven_never_ran || proven_gone)` AND no control worker is active.
    Draining {
        generation: u64,
        #[serde(default)]
        boot: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        holder: Option<Instance>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        child: Option<ChildKey>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        leader: Option<ProcessId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approved_hash: Option<Sha256>,
        #[serde(default)]
        approved_short: u64,
        /// True while the leader itself has not yet exited (`live` in Quint).
        #[serde(default)]
        leader_live: bool,
        /// True while an explicit stop/restart/replace/recover/delete/stop_all is waiting on this drain (`Status::Stopping`).
        #[serde(default)]
        stopping: bool,
        /// Holder/launch proved this generation never executed (`Fate::Failed` / `launch::News::Failed`).
        #[serde(default)]
        proven_never_ran: bool,
        /// OS inspection or signal proved `!may_run()`.
        #[serde(default)]
        proven_gone: bool,
        /// True while a control step is owed (retains cleanup obligation across `QueueFull`, timeout, or `may_run()`).
        #[serde(default)]
        control_owed: bool,
        /// True when leader just exited during `Stopping` and one immediate inspection should run once control is idle.
        #[serde(default)]
        needs_inspect: bool,
        /// True when the next owed destructive signal is `Kill` (after `kill_at`, post-exit cleanup, or dead holder) instead of `Term`.
        #[serde(default)]
        want_kill: bool,
    },
    /// Ownership cannot be safely resolved: displays `Away` and blocks any replacement spawn until reconciled
    /// by the original holder, retired by a different OS boot, or (only when `leader.is_some()`) proven dead by OS inspection.
    Unresolved {
        generation: u64,
        #[serde(default)]
        boot: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        holder: Option<Instance>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        child: Option<ChildKey>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        leader: Option<ProcessId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approved_hash: Option<Sha256>,
        #[serde(default)]
        approved_short: u64,
    },
}

impl GenerationSlot {
    pub fn generation(&self) -> Option<u64> {
        match self {
            Self::Vacant => None,
            Self::Preparing { generation, .. } | Self::Submitted { generation, .. } | Self::Running { generation, .. } | Self::Draining { generation, .. } | Self::Unresolved { generation, .. } => {
                Some(*generation)
            }
        }
    }

    pub fn boot(&self) -> Option<&str> {
        match self {
            Self::Vacant | Self::Preparing { .. } => None,
            Self::Submitted { boot, .. } | Self::Running { boot, .. } | Self::Draining { boot, .. } | Self::Unresolved { boot, .. } => Some(boot.as_str()),
        }
    }

    pub fn holder(&self) -> Option<Instance> {
        match self {
            Self::Vacant | Self::Preparing { .. } => None,
            Self::Submitted { holder, .. } | Self::Running { holder, .. } | Self::Draining { holder, .. } | Self::Unresolved { holder, .. } => *holder,
        }
    }

    pub fn child(&self) -> Option<ChildKey> {
        match self {
            Self::Vacant | Self::Preparing { .. } => None,
            Self::Submitted { child, .. } => Some(*child),
            Self::Running { child, .. } | Self::Draining { child, .. } | Self::Unresolved { child, .. } => *child,
        }
    }

    pub fn leader(&self) -> Option<ProcessId> {
        match self {
            Self::Vacant | Self::Preparing { .. } | Self::Submitted { .. } => None,
            Self::Running { leader, .. } => Some(*leader),
            Self::Draining { leader, .. } | Self::Unresolved { leader, .. } => *leader,
        }
    }

    pub fn approved_hash(&self) -> Option<&Sha256> {
        match self {
            Self::Vacant => None,
            Self::Preparing { approved_hash, .. }
            | Self::Submitted { approved_hash, .. }
            | Self::Running { approved_hash, .. }
            | Self::Draining { approved_hash, .. }
            | Self::Unresolved { approved_hash, .. } => approved_hash.as_ref(),
        }
    }

    pub fn approved_short(&self) -> u64 {
        match self {
            Self::Vacant => 0,
            Self::Preparing { approved_short, .. }
            | Self::Submitted { approved_short, .. }
            | Self::Running { approved_short, .. }
            | Self::Draining { approved_short, .. }
            | Self::Unresolved { approved_short, .. } => *approved_short,
        }
    }

    /// True while a live generation exists whose leader has not yet exited (`live` in Quint).
    pub const fn is_live(&self) -> bool {
        matches!(self, Self::Submitted { .. } | Self::Running { .. } | Self::Unresolved { .. } | Self::Draining { leader_live: true, .. })
    }

    /// True while a previous generation's leader exited and group/lock cleanup is pending (`prev` in Quint).
    pub const fn is_prev(&self) -> bool {
        matches!(self, Self::Draining { leader_live: false, .. })
    }

    /// True while `PreSpawnWork` is preparing a new generation.
    pub const fn is_preparing(&self) -> bool {
        matches!(self, Self::Preparing { .. })
    }
}

/// Reason a service entered its current status (for diagnostics and bell/card notes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    #[default]
    None,
    Changed,
    PortBusy,
    StartError,
    CrashLoop,
    Daemonized,
    Exited,
    Unhealthy,
    StartTimeout,
    HolderGone,
}

impl Why {
    pub const fn note(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Changed => Some("changed: review"),
            Self::PortBusy => Some("a declared port is in use by another program"),
            Self::StartError => Some("could not be started"),
            Self::CrashLoop => Some("stopped after 5 failed starts in 10 minutes"),
            Self::Daemonized => Some("exited right after starting while keeping its port open; run it in the foreground"),
            Self::Exited => Some("exited"),
            Self::Unhealthy => Some("failed 3 health checks in a row"),
            Self::StartTimeout => Some("did not answer its health check within 60 seconds"),
            Self::HolderGone => Some("its session holder ended"),
        }
    }
}

/// Refusal returned by `Machine::step` when a command is disallowed in the current state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepRefusal {
    Away,
    Changed,
    Deleting,
}

impl StepRefusal {
    pub fn into_refusal(self, id: &ServiceId) -> Refusal {
        match self {
            Self::Away => Refusal::new(ErrorCode::Busy, format!("Service {id}'s session holder isn't answering, so it can't be started right now.")),
            Self::Changed => Refusal::new(ErrorCode::Stale, format!("Service {id}'s service.toml changed on disk. Review and save it before starting.")),
            Self::Deleting => Refusal::new(ErrorCode::Busy, format!("Service {id} is being deleted.")),
        }
    }
}

/// What the runtime knows about the session holder when stepping the supervisor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HolderState {
    Attached,
    None,
    Away,
}

/// External facts passed into `Machine::step` (pure input; no ambient I/O or clocks).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
    pub now: u64,
    pub holder: HolderState,
    pub env_ready: bool,
}

/// Boot reconciliation claim for a previously recorded live instance (used by Quint ITF replay).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Claim {
    None,
    Claimed,
    Away,
    Dead,
}

/// Holder attachment fate for one service during unified reconciliation (`reconcile_attach`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachFate {
    Starting,
    Ran(ProcessId),
    Ended(ProcessId),
    Failed,
    Missing,
}

/// Input event to the pure supervisor state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Start,
    Stop,
    Restart,
    Delete,
    /// `Quit Deckhand and Stop All Sessions`: stops every service without setting `stopped_by_user`.
    StopAll,
    /// Hard 12-second `StopAll` budget expired: stop looping `KILL` while retaining unresolved ownership.
    StopAllTimeout,
    /// User/plugin approved a spec with compact digest `hash`.
    Saved {
        hash: u64,
    },
    /// Disk check observed whether `service.toml` matches the approved hash.
    FileChanged {
        matches: bool,
    },
    /// Core boot reconciliation against the holder and `run.lock` (Quint ITF seam).
    Boot {
        claim: Claim,
    },
    /// Pre-spawn + `launch::start` succeeded with a known leader (Quint ITF / unit seam).
    Spawned {
        hash: u64,
        generation: u64,
    },
    /// Pre-spawn or holder start failed for `generation`. `matches == false` means `service.toml` changed at spawn (uncounted).
    SpawnFailed {
        matches: bool,
        generation: u64,
    },
    /// Declared port was held by another program during pre-spawn for `generation`.
    PortBusy {
        generation: u64,
    },
    /// Leader process exited for `generation` (late exits from stale generations are ignored).
    Exited {
        exit: Option<Exit>,
        port_held: bool,
        generation: u64,
    },
    /// Previous instance's group and `run.lock` are proven gone for `generation` (sole retirement gate).
    GroupGone {
        generation: u64,
    },
    /// Health probe succeeded for `generation`.
    HealthOk {
        generation: u64,
    },
    /// Health probe failed for `generation`.
    HealthFail {
        generation: u64,
    },
    /// Monotonic timer tick.
    Tick,
    /// Holder link broke or stopped answering (in doubt: `Unresolved` / `Away`).
    HolderAway,
    /// Holder died or every process of the away instance is proven gone.
    HolderGone,
    /// Same holder reattached and confirmed the child still lives.
    HolderBack,
}

/// Side effects requested by `Machine` for the runtime to perform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Effects(u8);

impl Effects {
    pub const NONE: Self = Self(0);
    pub const SPAWN: Self = Self(1 << 0);
    pub const TERM: Self = Self(1 << 1);
    pub const KILL: Self = Self(1 << 2);
    pub const CLEANUP: Self = Self(1 << 3);
    pub const PROBE: Self = Self(1 << 4);
    pub const BELL: Self = Self(1 << 5);
    pub const REMOVE: Self = Self(1 << 6);

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// Placeholder `ProcessId` used ONLY by the abstract Quint ITF `Event::Spawned` / `Boot` path
/// where no real OS PID exists. Real runtime launches always go through `submit` -> `leader_known`.
const ABSTRACT_LEADER: ProcessId = ProcessId { pid: 2, started: 1 };

/// Pure supervisor state machine for one managed service built around ONE mutually exclusive
/// `GenerationSlot` and ONE durable `DesiredAction`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    /// The single mutually exclusive generation slot (`Vacant | Preparing | Submitted | Running | Draining | Unresolved`).
    pub slot: GenerationSlot,
    /// The launch gate and child key survive holder release until the last worker finishes.
    pub receipt: Option<ServiceReceipt>,
    /// The single durable desired action (`None | Start | Stop | Restart | Recover | Replace | Delete`).
    pub desired: DesiredAction,
    pub why: Why,
    pub stopped_by_user: bool,
    pub changed: bool,
    pub deleted: bool,
    pub restart: RestartPolicy,
    pub start: StartPolicy,
    pub health: bool,
    pub approved: u64,
    /// Monotonic generation counter incremented on every spawn attempt.
    pub generation: u64,
    /// When true, replacement starts are suppressed (`StopAll` batch active).
    pub shutting_down: bool,
    /// Original `StopAll` batch escalation instant (`batch_start + STOP_GRACE_MS`):
    /// late PID delivery cannot extend escalation past `+10 s` or batch completion past `+12 s`.
    pub stop_all_kill_at: Option<u64>,
    pub backoff_at: Option<u64>,
    pub start_deadline: Option<u64>,
    pub kill_at: Option<u64>,
    pub health_at: Option<u64>,
    pub spawned_at: u64,
    pub up_since: u64,
    pub exited_at: u64,
    pub fails: [u64; LOOP_FAILS],
    pub fail_count: u8,
    pub backoff_n: u8,
    pub health_fails: u8,
    pub again: bool,
    pub restarts: u32,
    pub last_exit: Option<Exit>,
}

impl Machine {
    pub fn new(approved: u64, restart: RestartPolicy, start: StartPolicy, health: bool) -> Self {
        Self {
            slot: GenerationSlot::Vacant,
            receipt: None,
            desired: DesiredAction::None,
            why: Why::None,
            stopped_by_user: false,
            changed: false,
            deleted: false,
            restart,
            start,
            health,
            approved,
            generation: 0,
            shutting_down: false,
            stop_all_kill_at: None,
            backoff_at: None,
            start_deadline: None,
            kill_at: None,
            health_at: None,
            spawned_at: 0,
            up_since: 0,
            exited_at: 0,
            fails: [0; LOOP_FAILS],
            fail_count: 0,
            backoff_n: 0,
            health_fails: 0,
            again: false,
            restarts: 0,
            last_exit: None,
        }
    }

    /// Derived display status from `(slot, desired, backoff_at, why, deleted)`.
    pub fn status(&self) -> Status {
        match &self.slot {
            GenerationSlot::Unresolved { .. } => {
                if self.why == Why::Daemonized {
                    Status::Failed
                } else {
                    Status::Away
                }
            }
            GenerationSlot::Preparing { .. } => Status::Starting,
            GenerationSlot::Submitted { .. } => {
                if self.desired.is_stop_like() {
                    Status::Stopping
                } else {
                    Status::Starting
                }
            }
            GenerationSlot::Running { up, unhealthy, .. } => {
                if *unhealthy {
                    Status::Unhealthy
                } else if *up {
                    Status::Running
                } else {
                    Status::Starting
                }
            }
            GenerationSlot::Draining { stopping, .. } => {
                if *stopping {
                    Status::Stopping
                } else if matches!(self.why, Why::CrashLoop | Why::Daemonized) {
                    Status::Failed
                } else if self.backoff_at.is_some() {
                    Status::Backoff
                } else {
                    Status::Stopped
                }
            }
            GenerationSlot::Vacant => {
                if self.deleted {
                    Status::Stopped
                } else if matches!(self.why, Why::CrashLoop | Why::Daemonized) {
                    Status::Failed
                } else if self.backoff_at.is_some() {
                    Status::Backoff
                } else if matches!(self.desired, DesiredAction::Start | DesiredAction::Restart | DesiredAction::Replace) && !self.stopped_by_user && !self.changed {
                    Status::Waiting
                } else {
                    Status::Stopped
                }
            }
        }
    }

    /// Derived stop intent when displaying `Status::Stopping`.
    pub fn stop_intent(&self) -> StopIntent {
        if self.status() == Status::Stopping { self.desired.as_stop_intent() } else { StopIntent::None }
    }

    pub fn is_live(&self) -> bool {
        self.slot.is_live()
    }

    pub fn is_prev(&self) -> bool {
        self.slot.is_prev()
    }

    pub fn is_spawning(&self) -> bool {
        self.slot.is_preparing()
    }

    pub fn active_gen(&self) -> u64 {
        self.slot.generation().unwrap_or(self.generation)
    }

    /// True while this service has an unresolved shutdown obligation for `StopAll`.
    pub fn has_shutdown_obligation(&self) -> bool {
        match &self.slot {
            GenerationSlot::Submitted { .. } | GenerationSlot::Running { .. } => true,
            GenerationSlot::Draining { stopping, control_owed, .. } => *stopping || *control_owed,
            GenerationSlot::Unresolved { .. } => self.receipt.is_some() && self.shutting_down,
            GenerationSlot::Vacant | GenerationSlot::Preparing { .. } => false,
        }
    }

    /// Pure transition function (plan §3.11). Returns side effects to perform or a typed refusal.
    pub fn step(&mut self, ev: Event, f: Facts) -> Result<Effects, StepRefusal> {
        let now = f.now;
        let mut fx = Effects::NONE;
        match ev {
            Event::Start | Event::Restart => {
                if self.deleted || self.desired == DesiredAction::Delete {
                    return Err(StepRefusal::Deleting);
                }
                if matches!(self.slot, GenerationSlot::Unresolved { .. }) {
                    return Err(StepRefusal::Away);
                }
                if self.changed {
                    return Err(StepRefusal::Changed);
                }
                self.stopped_by_user = false;
                match &self.slot {
                    GenerationSlot::Preparing { .. } => {
                        if matches!(ev, Event::Restart) {
                            self.slot = GenerationSlot::Vacant;
                            self.again = true;
                            self.desired = DesiredAction::Restart;
                            fx = fx.union(self.try_start(f));
                        }
                    }
                    GenerationSlot::Submitted { .. } => {
                        if matches!(ev, Event::Restart) {
                            // Never launch destructive signals against an unidentified Submitted child!
                            // Record desired Restart; when `Runs` or `Failed` arrives, handle it cleanly.
                            self.again = true;
                            self.desired = DesiredAction::Restart;
                            self.start_deadline = None;
                            self.health_at = None;
                            self.kill_at = Some(now.saturating_add(STOP_GRACE_MS));
                        }
                    }
                    GenerationSlot::Running { .. } => {
                        if matches!(ev, Event::Restart) {
                            self.again = true;
                            fx = fx.union(self.begin_drain(DesiredAction::Restart, now, Why::None));
                        }
                    }
                    GenerationSlot::Draining { stopping, .. } => {
                        if *stopping {
                            if matches!(self.desired, DesiredAction::Stop | DesiredAction::Recover | DesiredAction::None) {
                                self.desired = if self.slot.approved_short() != 0 && self.slot.approved_short() != self.approved { DesiredAction::Replace } else { DesiredAction::Restart };
                            }
                        } else {
                            // Background post-exit cleanup in flight: remember desire to start once Vacant.
                            if matches!(self.why, Why::CrashLoop | Why::Daemonized) {
                                self.fails = [0; LOOP_FAILS];
                                self.fail_count = 0;
                                self.backoff_n = 0;
                            }
                            self.why = Why::None;
                            self.desired = DesiredAction::Start;
                            fx = fx.union(self.try_start(f));
                        }
                    }
                    GenerationSlot::Vacant => {
                        if matches!(self.why, Why::CrashLoop | Why::Daemonized) {
                            self.fails = [0; LOOP_FAILS];
                            self.fail_count = 0;
                            self.backoff_n = 0;
                        }
                        self.why = Why::None;
                        self.desired = DesiredAction::Start;
                        fx = fx.union(self.try_start(f));
                    }
                    GenerationSlot::Unresolved { .. } => unreachable!("checked above"),
                }
            }
            Event::Stop | Event::StopAll => {
                if matches!(ev, Event::Stop) {
                    self.stopped_by_user = true;
                }
                if matches!(ev, Event::StopAll) {
                    self.shutting_down = true;
                    if self.stop_all_kill_at.is_none() {
                        self.stop_all_kill_at = Some(now.saturating_add(STOP_GRACE_MS));
                    }
                }
                if matches!(self.slot, GenerationSlot::Preparing { .. }) {
                    self.generation = self.generation.wrapping_add(1);
                    self.slot = GenerationSlot::Vacant;
                }
                let batch_kill = self.stop_all_kill_at.unwrap_or_else(|| now.saturating_add(STOP_GRACE_MS));
                match &mut self.slot {
                    GenerationSlot::Vacant => {
                        self.clear_timers();
                        if self.desired != DesiredAction::Delete {
                            self.desired = DesiredAction::None;
                        }
                        if matches!(self.why, Why::CrashLoop | Why::Daemonized) {
                            self.why = Why::None;
                        }
                    }
                    GenerationSlot::Submitted { .. } => {
                        // Never signal an unidentified Submitted child; wait for Runs or Failed (or StopAllTimeout).
                        if self.desired != DesiredAction::Delete {
                            self.desired = DesiredAction::Stop;
                        }
                        self.start_deadline = None;
                        self.health_at = None;
                        self.backoff_at = None;
                        self.kill_at =
                            Some(if self.shutting_down { self.kill_at.map_or(batch_kill, |k| k.min(batch_kill)) } else { self.kill_at.unwrap_or_else(|| now.saturating_add(STOP_GRACE_MS)) });
                    }
                    GenerationSlot::Running { .. } => {
                        let next_desired = if self.desired == DesiredAction::Delete { DesiredAction::Delete } else { DesiredAction::Stop };
                        fx = fx.union(self.begin_drain(next_desired, now, Why::None));
                    }
                    GenerationSlot::Draining { stopping, control_owed, want_kill, .. } => {
                        if self.desired != DesiredAction::Delete {
                            self.desired = DesiredAction::Stop;
                        }
                        self.backoff_at = None;
                        self.start_deadline = None;
                        self.health_at = None;
                        if matches!(self.why, Why::CrashLoop | Why::Daemonized) {
                            self.why = Why::None;
                        }
                        if matches!(ev, Event::StopAll) {
                            // Enroll into StopAll batch so shutdown waits for cleanup too.
                            *stopping = true;
                            *control_owed = true;
                            if now >= batch_kill {
                                *want_kill = true;
                                self.kill_at = Some(now.saturating_add(KILL_AGAIN_MS));
                                fx = fx.union(Effects::KILL);
                            } else {
                                self.kill_at = Some(self.kill_at.map_or(batch_kill, |k| k.min(batch_kill)));
                            }
                        } else if !*stopping {
                            *control_owed = true;
                            *want_kill = true;
                            fx = fx.union(Effects::CLEANUP);
                        }
                    }
                    GenerationSlot::Unresolved { leader, .. } => {
                        // Never forget an Unresolved survivor; record Stop desire.
                        if self.desired != DesiredAction::Delete {
                            self.desired = DesiredAction::Stop;
                        }
                        if leader.is_some() && matches!(ev, Event::Stop | Event::StopAll) {
                            let next_desired = if self.desired == DesiredAction::Delete { DesiredAction::Delete } else { DesiredAction::Stop };
                            fx = fx.union(self.begin_drain(next_desired, now, Why::None));
                        }
                    }
                    GenerationSlot::Preparing { .. } => unreachable!("cleared above"),
                }
            }
            Event::StopAllTimeout => {
                self.shutting_down = false;
                self.stop_all_kill_at = None;
                self.clear_timers();
                match self.slot.clone() {
                    GenerationSlot::Submitted { generation, boot, holder, child, approved_hash, approved_short } => {
                        // Keep unidentified Submitted child durably tracked as Unresolved (`Away`).
                        self.desired = DesiredAction::None;
                        self.slot = GenerationSlot::Unresolved { generation, boot, holder, child: Some(child), leader: None, approved_hash, approved_short };
                    }
                    GenerationSlot::Draining { proven_gone: true, .. } if self.receipt.is_some() => {
                        // A retirement worker may already have removed the decision. Keep its proof.
                        self.desired = DesiredAction::None;
                        if let GenerationSlot::Draining { stopping, .. } = &mut self.slot {
                            *stopping = false;
                        }
                    }
                    GenerationSlot::Draining { generation, boot, holder, child, leader, approved_hash, approved_short, leader_live, .. } => {
                        self.desired = DesiredAction::None;
                        if leader_live {
                            // Live survivor past 12 s budget: stop looping KILL, keep tracked as `Unresolved` (`Away`).
                            self.slot = GenerationSlot::Unresolved { generation, boot, holder, child, leader, approved_hash, approved_short };
                        } else {
                            // Leader gone, inaccessible lock holder remains: settle display to Stopped while retaining `Draining` lock tracking.
                            self.slot = GenerationSlot::Draining {
                                generation,
                                boot,
                                holder,
                                child,
                                leader,
                                approved_hash,
                                approved_short,
                                leader_live: false,
                                stopping: false,
                                proven_never_ran: false,
                                proven_gone: false,
                                control_owed: false,
                                needs_inspect: false,
                                want_kill: true,
                            };
                        }
                    }
                    _ => {}
                }
            }
            Event::Delete => {
                self.desired = DesiredAction::Delete;
                if matches!(self.slot, GenerationSlot::Preparing { .. }) {
                    self.generation = self.generation.wrapping_add(1);
                    self.slot = GenerationSlot::Vacant;
                }
                match &mut self.slot {
                    GenerationSlot::Vacant => {
                        self.clear_timers();
                        self.why = Why::None;
                        self.deleted = true;
                        fx = fx.union(Effects::REMOVE);
                    }
                    GenerationSlot::Submitted { .. } => {
                        self.start_deadline = None;
                        self.health_at = None;
                        self.backoff_at = None;
                        self.kill_at = Some(self.kill_at.unwrap_or_else(|| now.saturating_add(STOP_GRACE_MS)));
                    }
                    GenerationSlot::Running { .. } => {
                        fx = fx.union(self.begin_drain(DesiredAction::Delete, now, Why::None));
                    }
                    GenerationSlot::Draining { stopping, control_owed, want_kill, .. } => {
                        let was_stopping = *stopping;
                        *stopping = true;
                        *control_owed = true;
                        self.backoff_at = None;
                        self.start_deadline = None;
                        self.health_at = None;
                        if self.kill_at.is_none() {
                            self.kill_at = Some(now.saturating_add(STOP_GRACE_MS));
                        }
                        if !was_stopping {
                            *want_kill = true;
                            fx = fx.union(Effects::TERM).union(Effects::CLEANUP);
                        }
                    }
                    GenerationSlot::Unresolved { .. } => {}
                    GenerationSlot::Preparing { .. } => unreachable!("cleared above"),
                }
            }
            Event::Saved { hash } => {
                self.approved = hash;
                self.changed = false;
                self.fails = [0; LOOP_FAILS];
                self.fail_count = 0;
                self.backoff_n = 0;
                if matches!(self.why, Why::CrashLoop | Why::Daemonized | Why::Changed) {
                    self.why = Why::None;
                }
                match &self.slot {
                    GenerationSlot::Preparing { .. } => {
                        self.slot = GenerationSlot::Vacant;
                        self.desired = DesiredAction::Replace;
                        fx = fx.union(self.try_start(f));
                    }
                    GenerationSlot::Submitted { approved_short, .. } if *approved_short != hash => {
                        if !self.stopped_by_user && !matches!(self.desired, DesiredAction::Stop | DesiredAction::Delete) {
                            self.desired = DesiredAction::Replace;
                            self.start_deadline = None;
                            self.health_at = None;
                            self.kill_at = Some(self.kill_at.unwrap_or_else(|| now.saturating_add(STOP_GRACE_MS)));
                        }
                    }
                    GenerationSlot::Running { approved_short, .. } if *approved_short != hash => {
                        fx = fx.union(self.begin_drain(DesiredAction::Replace, now, Why::None));
                    }
                    GenerationSlot::Draining { stopping: true, approved_short, .. }
                        if *approved_short != hash && !self.stopped_by_user && !matches!(self.desired, DesiredAction::Stop | DesiredAction::Delete) =>
                    {
                        self.desired = DesiredAction::Replace;
                    }
                    _ => {}
                }
            }
            Event::FileChanged { matches } => {
                self.changed = !matches;
            }
            Event::Boot { claim } => {
                // Used by Quint ITF replay and unit tests; real runtime uses `reconcile_attach`.
                let want_start = self.desired == DesiredAction::Start || matches!(self.desired, DesiredAction::Restart | DesiredAction::Replace);
                self.clear_timers();
                self.why = Why::None;
                self.health_fails = 0;
                self.fails = [0; LOOP_FAILS];
                self.fail_count = 0;
                self.backoff_n = 0;
                if matches!(self.slot, GenerationSlot::Preparing { .. }) {
                    self.slot = GenerationSlot::Vacant;
                }
                match claim {
                    Claim::Claimed => {
                        let generation = self.slot.generation().unwrap_or(self.generation);
                        let hash = self.slot.approved_short();
                        let full = self.slot.approved_hash().cloned();
                        let leader = self.slot.leader().unwrap_or(ABSTRACT_LEADER);
                        let child = self.slot.child();
                        let holder = self.slot.holder();
                        let boot = self.slot.boot().unwrap_or_default().to_owned();
                        self.slot = GenerationSlot::Running { generation, boot, holder, child, leader, approved_hash: full, approved_short: hash, up: true, unhealthy: false };
                        fx = fx.union(self.apply_reclaimed_running(now));
                    }
                    Claim::Away => {
                        let generation = self.slot.generation().unwrap_or(self.generation);
                        let hash = self.slot.approved_short();
                        let full = self.slot.approved_hash().cloned();
                        let leader = self.slot.leader();
                        let child = self.slot.child();
                        let holder = self.slot.holder();
                        let boot = self.slot.boot().unwrap_or_default().to_owned();
                        self.slot = GenerationSlot::Unresolved { generation, boot, holder, child, leader, approved_hash: full, approved_short: hash };
                    }
                    Claim::Dead => {
                        let generation = self.slot.generation().unwrap_or(self.generation);
                        let hash = self.slot.approved_short();
                        let full = self.slot.approved_hash().cloned();
                        let leader = self.slot.leader();
                        let boot = self.slot.boot().unwrap_or_default().to_owned();
                        self.slot = GenerationSlot::Draining {
                            generation,
                            boot,
                            holder: None,
                            child: None,
                            leader,
                            approved_hash: full,
                            approved_short: hash,
                            leader_live: false,
                            stopping: false,
                            proven_never_ran: false,
                            proven_gone: false,
                            control_owed: true,
                            needs_inspect: false,
                            want_kill: true,
                        };
                        if self.desired == DesiredAction::Delete {
                            fx = fx.union(self.begin_drain(DesiredAction::Delete, now, Why::None)).union(Effects::CLEANUP);
                        } else if want_start && !self.stopped_by_user {
                            fx = fx.union(self.try_start(f));
                        } else {
                            fx = fx.union(self.policy(f));
                        }
                    }
                    Claim::None => {
                        if !matches!(self.slot, GenerationSlot::Draining { .. }) {
                            self.slot = GenerationSlot::Vacant;
                        }
                        if self.desired == DesiredAction::Delete {
                            if matches!(self.slot, GenerationSlot::Draining { .. }) {
                                fx = fx.union(self.begin_drain(DesiredAction::Delete, now, Why::None)).union(Effects::CLEANUP);
                            } else {
                                self.deleted = true;
                                fx = fx.union(Effects::REMOVE);
                            }
                        } else if want_start && !self.stopped_by_user {
                            fx = fx.union(self.try_start(f));
                        } else {
                            fx = fx.union(self.policy(f));
                        }
                    }
                }
            }
            Event::Spawned { hash, generation } => {
                // Abstract Quint / unit seam: transitions `Preparing` -> `Running` directly.
                if !matches!(self.slot, GenerationSlot::Preparing { generation: g, .. } if g == generation) {
                    return Ok(Effects::NONE);
                }
                let full = self.slot.approved_hash().cloned();
                self.desired = DesiredAction::None;
                self.slot = GenerationSlot::Running {
                    generation,
                    boot: String::new(),
                    holder: None,
                    child: None,
                    leader: ABSTRACT_LEADER,
                    approved_hash: full,
                    approved_short: hash,
                    up: false,
                    unhealthy: false,
                };
                self.after_spawn_started(now);
            }
            Event::SpawnFailed { matches, generation } => {
                if self.slot.generation() != Some(generation) || !matches!(self.slot, GenerationSlot::Preparing { .. } | GenerationSlot::Submitted { .. }) {
                    return Ok(Effects::NONE);
                }
                self.slot = GenerationSlot::Vacant;
                self.clear_timers();
                if !matches {
                    self.changed = true;
                    self.desired = DesiredAction::None;
                    self.why = Why::Changed;
                } else {
                    fx = fx.union(self.fail(Why::StartError, now));
                }
            }
            Event::PortBusy { generation } => {
                if !matches!(self.slot, GenerationSlot::Preparing { generation: g, .. } if g == generation) {
                    return Ok(Effects::NONE);
                }
                self.slot = GenerationSlot::Vacant;
                self.clear_timers();
                fx = fx.union(self.fail(Why::PortBusy, now));
            }
            Event::Exited { exit, port_held, generation } => {
                if self.slot.generation() != Some(generation) || !self.slot.is_live() {
                    return Ok(Effects::NONE);
                }
                let was_starting = self.status() == Status::Starting;
                let was_stopping = self.status() == Status::Stopping;
                self.last_exit = exit;
                self.exited_at = now;
                let boot = self.slot.boot().unwrap_or_default().to_owned();
                let leader = self.slot.leader();
                let approved_hash = self.slot.approved_hash().cloned();
                let approved_short = self.slot.approved_short();
                self.slot = GenerationSlot::Draining {
                    generation,
                    boot,
                    holder: None,
                    child: None,
                    leader,
                    approved_hash,
                    approved_short,
                    leader_live: false,
                    stopping: was_stopping,
                    proven_never_ran: false,
                    proven_gone: false,
                    control_owed: true,
                    needs_inspect: was_stopping,
                    want_kill: !was_stopping,
                };
                if was_stopping {
                    return Ok(Effects::NONE);
                }
                self.start_deadline = None;
                self.health_at = None;
                self.kill_at = None;
                fx = fx.union(Effects::CLEANUP);
                let clean = exit == Some(Exit::Code(0));
                if clean && port_held && was_starting && now.saturating_sub(self.spawned_at) < DAEMON_MS {
                    self.desired = DesiredAction::None;
                    self.backoff_at = None;
                    self.why = Why::Daemonized;
                    fx = fx.union(Effects::BELL);
                } else if self.restart == RestartPolicy::Never || (clean && self.restart == RestartPolicy::OnFailure) {
                    self.desired = DesiredAction::None;
                    self.backoff_at = None;
                    self.why = Why::Exited;
                } else {
                    fx = fx.union(self.fail(Why::Exited, now));
                }
            }
            Event::GroupGone { generation } => {
                // Sole retirement gate (abstract seam when control worker is idle).
                if let GenerationSlot::Draining { generation: g, proven_gone, control_owed, .. } = &mut self.slot
                    && *g == generation
                {
                    *proven_gone = true;
                    *control_owed = false;
                } else {
                    return Ok(Effects::NONE);
                }
                fx = fx.union(self.try_retire(false, f));
            }
            Event::HealthOk { generation } => {
                let GenerationSlot::Running { generation: g, up, unhealthy, .. } = &mut self.slot else {
                    return Ok(Effects::NONE);
                };
                if *g != generation {
                    return Ok(Effects::NONE);
                }
                if !*up {
                    *up = true;
                    *unhealthy = false;
                    self.why = Why::None;
                    self.up_since = now;
                    self.start_deadline = None;
                    self.health_fails = 0;
                    self.health_at = Some(now.saturating_add(PROBE_EVERY_MS));
                } else {
                    *unhealthy = false;
                    self.why = Why::None;
                    self.health_fails = 0;
                    if now.saturating_sub(self.up_since) >= BACKOFF_RESET_MS {
                        self.backoff_n = 0;
                    }
                }
            }
            Event::HealthFail { generation } => {
                let GenerationSlot::Running { generation: g, up, unhealthy, .. } = &mut self.slot else {
                    return Ok(Effects::NONE);
                };
                if *g != generation || !*up {
                    return Ok(Effects::NONE);
                }
                self.health_fails = self.health_fails.saturating_add(1);
                if self.health_fails >= UNHEALTHY_AFTER && !*unhealthy {
                    *unhealthy = true;
                    self.why = Why::Unhealthy;
                    if self.restart != RestartPolicy::Never {
                        fx = fx.union(self.begin_drain(DesiredAction::Recover, now, Why::Unhealthy));
                    }
                }
            }
            Event::Tick => match self.status() {
                Status::Backoff => {
                    if self.backoff_at.is_some_and(|at| now >= at) {
                        self.backoff_at = None;
                        fx = fx.union(self.try_start(f));
                    }
                }
                Status::Waiting => {
                    fx = fx.union(self.try_start(f));
                }
                Status::Starting => {
                    if self.start_deadline.is_some_and(|at| now >= at) {
                        match &self.slot {
                            GenerationSlot::Preparing { .. } => {
                                self.generation = self.generation.wrapping_add(1);
                                self.slot = GenerationSlot::Vacant;
                                self.clear_timers();
                                fx = fx.union(self.fail(Why::StartTimeout, now));
                            }
                            GenerationSlot::Submitted { .. } => {
                                // Start deadline elapsed before holder even delivered PID: record Recover desire, wait for Runs/Failed.
                                self.desired = DesiredAction::Recover;
                                self.why = Why::StartTimeout;
                                self.start_deadline = None;
                                self.health_at = None;
                                self.kill_at = Some(now.saturating_add(STOP_GRACE_MS));
                            }
                            GenerationSlot::Running { .. } => {
                                fx = fx.union(self.begin_drain(DesiredAction::Recover, now, Why::StartTimeout));
                            }
                            _ => {}
                        }
                    } else if matches!(self.slot, GenerationSlot::Running { .. } | GenerationSlot::Submitted { .. }) && self.health_at.is_some_and(|at| now >= at) {
                        if self.health {
                            fx = fx.union(Effects::PROBE);
                            self.health_at = Some(now.saturating_add(PROBE_STARTING_MS));
                        } else if let GenerationSlot::Running { up, unhealthy, .. } = &mut self.slot {
                            *up = true;
                            *unhealthy = false;
                            self.why = Why::None;
                            self.up_since = now;
                            self.start_deadline = None;
                            self.health_fails = 0;
                            self.health_at = Some(now.saturating_add(PROBE_EVERY_MS));
                        }
                    }
                }
                Status::Running | Status::Unhealthy => {
                    if self.health_at.is_some_and(|at| now >= at) {
                        if self.health {
                            fx = fx.union(Effects::PROBE);
                        }
                        self.health_at = Some(now.saturating_add(PROBE_EVERY_MS));
                        if self.status() == Status::Running && now.saturating_sub(self.up_since) >= BACKOFF_RESET_MS {
                            self.backoff_n = 0;
                        }
                    }
                }
                Status::Stopping => {
                    if self.kill_at.is_some_and(|at| now >= at) {
                        self.kill_at = Some(now.saturating_add(KILL_AGAIN_MS));
                        if let GenerationSlot::Draining { control_owed, want_kill, .. } = &mut self.slot {
                            *control_owed = true;
                            *want_kill = true;
                            fx = fx.union(Effects::KILL);
                        }
                    }
                }
                Status::Stopped | Status::Away | Status::Failed => {}
            },
            Event::HolderAway => match self.slot.clone() {
                GenerationSlot::Preparing { .. } => {
                    self.generation = self.generation.wrapping_add(1);
                    self.slot = GenerationSlot::Vacant;
                    self.clear_timers();
                    if !self.stopped_by_user && self.desired != DesiredAction::Delete {
                        self.desired = DesiredAction::Start;
                    }
                }
                GenerationSlot::Submitted { generation, boot, holder, child, approved_hash, approved_short } => {
                    self.clear_timers();
                    self.slot = GenerationSlot::Unresolved { generation, boot, holder, child: Some(child), leader: None, approved_hash, approved_short };
                }
                GenerationSlot::Running { generation, boot, holder, child, leader, approved_hash, approved_short, .. } => {
                    self.clear_timers();
                    self.slot = GenerationSlot::Unresolved { generation, boot, holder, child, leader: Some(leader), approved_hash, approved_short };
                }
                _ => {}
            },
            Event::HolderGone => match self.slot.clone() {
                GenerationSlot::Preparing { .. } => {
                    self.generation = self.generation.wrapping_add(1);
                    self.slot = GenerationSlot::Vacant;
                    self.clear_timers();
                    if !self.stopped_by_user && self.desired != DesiredAction::Delete {
                        self.desired = DesiredAction::Start;
                    }
                }
                GenerationSlot::Running { generation, boot, leader, approved_hash, approved_short, .. } => {
                    self.slot = GenerationSlot::Draining {
                        generation,
                        boot,
                        holder: None,
                        child: None,
                        leader: Some(leader),
                        approved_hash,
                        approved_short,
                        leader_live: false,
                        stopping: false,
                        proven_never_ran: false,
                        proven_gone: false,
                        control_owed: true,
                        needs_inspect: false,
                        want_kill: true,
                    };
                    self.clear_timers();
                    if self.desired == DesiredAction::Delete {
                        fx = fx.union(self.begin_drain(DesiredAction::Delete, now, Why::HolderGone)).union(Effects::CLEANUP);
                    } else {
                        self.why = Why::HolderGone;
                        fx = fx.union(Effects::CLEANUP).union(self.policy_again(f));
                    }
                }
                GenerationSlot::Unresolved { generation, boot, leader, approved_hash, approved_short, .. } => {
                    // Only transition when leader is known (or in Quint abstract seam).
                    let was_stopping = self.desired.is_stop_like() && self.kill_at.is_some();
                    self.slot = GenerationSlot::Draining {
                        generation,
                        boot,
                        holder: None,
                        child: None,
                        leader,
                        approved_hash,
                        approved_short,
                        leader_live: false,
                        stopping: was_stopping,
                        proven_never_ran: false,
                        proven_gone: false,
                        control_owed: true,
                        needs_inspect: false,
                        want_kill: true,
                    };
                    if was_stopping {
                        return Ok(Effects::NONE);
                    }
                    self.clear_timers();
                    if self.desired == DesiredAction::Delete {
                        fx = fx.union(self.begin_drain(DesiredAction::Delete, now, Why::HolderGone)).union(Effects::CLEANUP);
                    } else {
                        self.why = Why::HolderGone;
                        fx = fx.union(Effects::CLEANUP).union(self.policy_again(f));
                    }
                }
                GenerationSlot::Draining { leader_live: true, .. } => {
                    if let GenerationSlot::Draining { leader_live, child, holder, control_owed, want_kill, .. } = &mut self.slot {
                        *leader_live = false;
                        *child = None;
                        *holder = None;
                        *control_owed = true;
                        *want_kill = true;
                    }
                }
                _ => {}
            },
            Event::HolderBack => {
                if let GenerationSlot::Unresolved { generation, boot, holder, child, leader, approved_hash, approved_short } = self.slot.clone() {
                    let leader = leader.unwrap_or(ABSTRACT_LEADER);
                    self.slot = GenerationSlot::Running { generation, boot, holder, child, leader, approved_hash, approved_short, up: true, unhealthy: false };
                    fx = fx.union(self.apply_reclaimed_running(now));
                }
            }
        }
        Ok(fx)
    }

    /// Records `launch::start` submission: `Preparing` -> `Submitted` (no PID yet!).
    pub fn record_submitted(&mut self, generation: u64, boot: String, holder: Option<Instance>, child: ChildKey, approved_hash: Sha256, now: u64) -> bool {
        if !matches!(self.slot, GenerationSlot::Preparing { generation: g, .. } if g == generation) {
            return false;
        }
        let approved_short = hash_short(&approved_hash);
        self.desired = DesiredAction::None;
        self.slot = GenerationSlot::Submitted { generation, boot, holder, child, approved_hash: Some(approved_hash), approved_short };
        self.after_spawn_started(now);
        true
    }

    /// Records `launch::News::Runs` PID delivery for a `Submitted` (or `Unresolved`) child.
    /// If a stop/restart/replace/delete/recover was requested while `Submitted`, immediately transitions
    /// to `Draining` with `leader = Some(program)` so `TERM` can now target a verified process!
    pub fn record_leader_known(&mut self, child: ChildKey, program: ProcessId, now: u64) -> Effects {
        match self.slot.clone() {
            GenerationSlot::Submitted { generation, boot, holder, child: c, approved_hash, approved_short } if c == child => {
                self.slot = GenerationSlot::Running { generation, boot, holder, child: Some(c), leader: program, approved_hash, approved_short, up: false, unhealthy: false };
                if self.desired.is_stop_like() || self.stopped_by_user || self.shutting_down {
                    let want = if self.desired.is_stop_like() { self.desired } else { DesiredAction::Stop };
                    return self.begin_drain(want, now, Why::None);
                }
                if approved_short != 0 && approved_short != self.approved {
                    return self.begin_drain(DesiredAction::Replace, now, Why::None);
                }
                Effects::NONE
            }
            GenerationSlot::Unresolved { child: Some(c), .. } if c == child => {
                if let GenerationSlot::Unresolved { leader, .. } = &mut self.slot {
                    *leader = Some(program);
                }
                Effects::NONE
            }
            _ => Effects::NONE,
        }
    }

    /// Records `launch::News::Failed` (proven never ran!) for a `Submitted` or `Unresolved` child.
    /// Transitions through `Draining { proven_never_ran: true }` and retires ONLY via `try_retire`!
    pub fn record_launch_failed(&mut self, child: ChildKey, control_active: bool, f: Facts) -> Effects {
        let now = f.now;
        let matches_child = self.slot.child() == Some(child) && matches!(self.slot, GenerationSlot::Submitted { .. } | GenerationSlot::Unresolved { .. });
        if !matches_child {
            return Effects::NONE;
        }
        let generation = self.slot.generation().unwrap_or(self.generation);
        let boot = self.slot.boot().unwrap_or_default().to_owned();
        let approved_hash = self.slot.approved_hash().cloned();
        let approved_short = self.slot.approved_short();
        let was_stopping = self.desired.is_stop_like() || self.shutting_down;
        self.slot = GenerationSlot::Draining {
            generation,
            boot,
            holder: None,
            child: None,
            leader: None,
            approved_hash,
            approved_short,
            leader_live: false,
            stopping: was_stopping,
            proven_never_ran: true,
            proven_gone: false,
            control_owed: false,
            needs_inspect: false,
            want_kill: false,
        };
        if !was_stopping {
            self.clear_timers();
            // Record start failure only if this wasn't an intentional stop/restart/delete.
            let fx = self.try_retire(control_active, f);
            if matches!(self.slot, GenerationSlot::Vacant) || self.receipt.is_some() {
                return fx.union(self.fail(Why::StartError, now));
            }
            return fx;
        }
        self.try_retire(control_active, f)
    }

    /// ONE reconciliation function for first boot attachment, reconnection, and recovery.
    /// Returns `(effects, release_child_to_let_go)`.
    pub fn reconcile_attach(&mut self, current_boot: &str, attached_holder: Instance, fate: AttachFate, first_boot: bool, control_active: bool, f: Facts) -> (Effects, Option<ChildKey>) {
        let now = f.now;
        let mut release = None;

        // 1. Different OS boot retires any old slot identity immediately while preserving durable desired action!
        if let Some(slot_boot) = self.slot.boot()
            && !slot_boot.is_empty()
            && slot_boot != current_boot
        {
            release = self.slot.child();
            self.receipt = None;
            self.slot = GenerationSlot::Vacant;
            self.clear_timers();
        }

        // A different holder has no authority to speak for the old key. Settle the
        // pre-exec race before inferring anything from an empty process list.
        if self.receipt.is_some() && self.slot.holder() != Some(attached_holder) && matches!(self.slot, GenerationSlot::Submitted { .. } | GenerationSlot::Unresolved { .. }) {
            release = self.slot.child();
            self.slot = GenerationSlot::Draining {
                generation: self.generation,
                boot: current_boot.to_owned(),
                holder: None,
                child: None,
                leader: self.slot.leader(),
                approved_hash: self.slot.approved_hash().copied(),
                approved_short: self.slot.approved_short(),
                leader_live: false,
                stopping: false,
                proven_never_ran: false,
                proven_gone: false,
                control_owed: true,
                needs_inspect: false,
                want_kill: true,
            };
            return (self.after_reconciled_dead_on_holder(first_boot, f), release);
        }

        match self.slot.clone() {
            GenerationSlot::Vacant => {
                if first_boot {
                    self.clear_timers();
                    if !matches!(self.why, Why::CrashLoop | Why::Daemonized | Why::Changed) {
                        self.why = Why::None;
                    }
                    self.health_fails = 0;
                    self.fails = [0; LOOP_FAILS];
                    self.fail_count = 0;
                    self.backoff_n = 0;
                }
                let fx = self.reconcile_vacant(first_boot, f);
                (fx, release)
            }
            GenerationSlot::Preparing { .. } => {
                // Pre-spawn in flight on this core; nothing to reconcile against holder.
                (Effects::NONE, release)
            }
            GenerationSlot::Submitted { generation, boot, holder, child, approved_hash, approved_short } => {
                let same_holder = holder == Some(attached_holder);
                if same_holder {
                    match fate {
                        AttachFate::Starting => (Effects::NONE, release),
                        AttachFate::Ran(pid) => {
                            self.slot =
                                GenerationSlot::Running { generation, boot, holder: Some(attached_holder), child: Some(child), leader: pid, approved_hash, approved_short, up: true, unhealthy: false };
                            (self.apply_reclaimed_running(now), release)
                        }
                        AttachFate::Ended(pid) => {
                            release = Some(child);
                            let stopping = self.desired.is_stop_like() || self.shutting_down;
                            self.slot = GenerationSlot::Draining {
                                generation,
                                boot,
                                holder: None,
                                child: None,
                                leader: Some(pid),
                                approved_hash,
                                approved_short,
                                leader_live: false,
                                stopping,
                                proven_never_ran: false,
                                proven_gone: false,
                                control_owed: true,
                                needs_inspect: stopping,
                                want_kill: !stopping,
                            };
                            (if stopping { Effects::NONE } else { Effects::CLEANUP }, release)
                        }
                        AttachFate::Failed | AttachFate::Missing => {
                            // Exact same holder reports Failed or never received `child`: proven never ran!
                            release = Some(child);
                            let stopping = self.desired.is_stop_like() || self.shutting_down;
                            self.slot = GenerationSlot::Draining {
                                generation,
                                boot,
                                holder: None,
                                child: None,
                                leader: None,
                                approved_hash,
                                approved_short,
                                leader_live: false,
                                stopping,
                                proven_never_ran: true,
                                proven_gone: false,
                                control_owed: false,
                                needs_inspect: false,
                                want_kill: false,
                            };
                            let mut fx = self.try_retire(control_active, f);
                            if matches!(self.slot, GenerationSlot::Vacant) && first_boot && !stopping {
                                fx = fx.union(self.reconcile_vacant(first_boot, f));
                            }
                            (fx, release)
                        }
                    }
                } else {
                    // REPLACEMENT HOLDER (`attached_holder != slot.holder`) on SAME boot with UNKNOWN PID!
                    // NEVER discard `child`, NEVER inspect/signal with leader=None, NEVER spawn a second copy!
                    self.clear_timers();
                    self.slot = GenerationSlot::Unresolved { generation, boot, holder, child: Some(child), leader: None, approved_hash, approved_short };
                    (Effects::NONE, None)
                }
            }
            GenerationSlot::Unresolved { generation, boot, holder, child, leader, approved_hash, approved_short } => {
                let same_holder = holder == Some(attached_holder);
                if same_holder && let Some(ck) = child {
                    match fate {
                        AttachFate::Starting => {
                            self.slot = GenerationSlot::Submitted { generation, boot, holder: Some(attached_holder), child: ck, approved_hash, approved_short };
                            if self.desired.is_stop_like() {
                                self.kill_at = Some(now.saturating_add(STOP_GRACE_MS));
                            } else {
                                self.start_deadline = Some(now.saturating_add(START_TIMEOUT_MS));
                                self.health_at = Some(now.saturating_add(if self.health { PROBE_STARTING_MS } else { ALIVE_MS }));
                            }
                            (Effects::NONE, release)
                        }
                        AttachFate::Ran(pid) => {
                            self.slot =
                                GenerationSlot::Running { generation, boot, holder: Some(attached_holder), child: Some(ck), leader: pid, approved_hash, approved_short, up: true, unhealthy: false };
                            (self.apply_reclaimed_running(now), release)
                        }
                        AttachFate::Ended(pid) => {
                            release = Some(ck);
                            let stopping = self.desired.is_stop_like() || self.shutting_down;
                            self.slot = GenerationSlot::Draining {
                                generation,
                                boot,
                                holder: None,
                                child: None,
                                leader: Some(pid),
                                approved_hash,
                                approved_short,
                                leader_live: false,
                                stopping,
                                proven_never_ran: false,
                                proven_gone: false,
                                control_owed: true,
                                needs_inspect: stopping,
                                want_kill: !stopping,
                            };
                            (self.after_reconciled_dead_on_holder(first_boot, f), release)
                        }
                        AttachFate::Failed => {
                            release = Some(ck);
                            let stopping = self.desired.is_stop_like() || self.shutting_down;
                            self.slot = GenerationSlot::Draining {
                                generation,
                                boot,
                                holder: None,
                                child: None,
                                leader: None,
                                approved_hash,
                                approved_short,
                                leader_live: false,
                                stopping,
                                proven_never_ran: true,
                                proven_gone: false,
                                control_owed: false,
                                needs_inspect: false,
                                want_kill: false,
                            };
                            let mut fx = self.try_retire(control_active, f);
                            if matches!(self.slot, GenerationSlot::Vacant) && first_boot && !stopping {
                                fx = fx.union(self.reconcile_vacant(first_boot, f));
                            }
                            (fx, release)
                        }
                        AttachFate::Missing => {
                            release = Some(ck);
                            if let Some(pid) = leader {
                                let stopping = self.desired.is_stop_like() || self.shutting_down;
                                self.slot = GenerationSlot::Draining {
                                    generation,
                                    boot,
                                    holder: None,
                                    child: None,
                                    leader: Some(pid),
                                    approved_hash,
                                    approved_short,
                                    leader_live: false,
                                    stopping,
                                    proven_never_ran: false,
                                    proven_gone: false,
                                    control_owed: true,
                                    needs_inspect: false,
                                    want_kill: true,
                                };
                                (self.after_reconciled_dead_on_holder(first_boot, f), release)
                            } else {
                                // Same holder never spawned `ck`: proven never ran.
                                let stopping = self.desired.is_stop_like() || self.shutting_down;
                                self.slot = GenerationSlot::Draining {
                                    generation,
                                    boot,
                                    holder: None,
                                    child: None,
                                    leader: None,
                                    approved_hash,
                                    approved_short,
                                    leader_live: false,
                                    stopping,
                                    proven_never_ran: true,
                                    proven_gone: false,
                                    control_owed: false,
                                    needs_inspect: false,
                                    want_kill: false,
                                };
                                let mut fx = self.try_retire(control_active, f);
                                if matches!(self.slot, GenerationSlot::Vacant) && first_boot && !stopping {
                                    fx = fx.union(self.reconcile_vacant(first_boot, f));
                                }
                                (fx, release)
                            }
                        }
                    }
                } else if let Some(pid) = leader {
                    // Replacement holder on SAME boot, but we HAVE a verified OS leader PID:
                    // move to `Draining` to prove `pid` + `run.lock` are gone (and kill survivor) before retiring!
                    release = child;
                    let stopping = self.desired.is_stop_like() || self.shutting_down;
                    self.slot = GenerationSlot::Draining {
                        generation,
                        boot,
                        holder: None,
                        child: None,
                        leader: Some(pid),
                        approved_hash,
                        approved_short,
                        leader_live: false,
                        stopping,
                        proven_never_ran: false,
                        proven_gone: false,
                        control_owed: true,
                        needs_inspect: false,
                        want_kill: true,
                    };
                    (self.after_reconciled_dead_on_holder(first_boot, f), release)
                } else {
                    // Replacement holder on SAME boot and `leader == None`:
                    // CANNOT prove unknown-PID child dead even if lock is free! Stay durably `Unresolved` (`Away`)!
                    (Effects::NONE, None)
                }
            }
            GenerationSlot::Running { generation, boot, holder, child, leader, approved_hash, approved_short, .. } => {
                let same_holder = holder == Some(attached_holder);
                if same_holder && matches!(fate, AttachFate::Ran(_)) {
                    (Effects::NONE, release)
                } else {
                    release = child;
                    let stopping = self.desired.is_stop_like() || self.shutting_down;
                    self.slot = GenerationSlot::Draining {
                        generation,
                        boot,
                        holder: None,
                        child: None,
                        leader: Some(leader),
                        approved_hash,
                        approved_short,
                        leader_live: false,
                        stopping,
                        proven_never_ran: false,
                        proven_gone: false,
                        control_owed: true,
                        needs_inspect: false,
                        want_kill: true,
                    };
                    (self.after_reconciled_dead_on_holder(first_boot, f), release)
                }
            }
            GenerationSlot::Draining { .. } => {
                let mut fx = self.try_retire(control_active, f);
                if let GenerationSlot::Draining { stopping, control_owed, .. } = &mut self.slot {
                    *control_owed = true;
                    if self.desired.is_stop_like() || self.shutting_down {
                        *stopping = true;
                        self.backoff_at = None;
                        if self.kill_at.is_none() {
                            self.kill_at = Some(now.saturating_add(STOP_GRACE_MS));
                        }
                    } else if first_boot && self.receipt.is_some() {
                        // The prior core may have committed absence but not yet removed the gate.
                        // Run normal boot policy behind that barrier, not only on a vacant slot.
                        fx = fx.union(self.policy(f));
                    }
                    fx = fx.union(Effects::CLEANUP);
                } else if first_boot {
                    fx = fx.union(self.reconcile_vacant(first_boot, f));
                }
                (fx, release)
            }
        }
    }

    /// Records the result of one serialized control worker (`Inspect`, `Term`, `Kill`) for `generation`.
    /// Updates evidence ONLY; retirement happens exclusively inside `try_retire`.
    /// When the verified leader is gone but `run.lock` is still held by an unverified holder
    /// (`ControlOutcome::UnverifiedLockHeld`), transitions durably to `Unresolved` (`Away`) without
    /// signalling or spawning a replacement.
    pub fn record_control_result(
        &mut self,
        generation: u64,
        kind: ControlKind,
        leader_checked: Option<ProcessId>,
        outcome: ControlOutcome,
        control_active: bool,
        f: Facts,
    ) -> (Effects, Option<ChildKey>) {
        if self.slot.generation() != Some(generation) || self.slot.leader() != leader_checked {
            return (Effects::NONE, None);
        }
        let mut release = None;
        match outcome {
            ControlOutcome::LeaderLiveOrUncertain => {
                if let GenerationSlot::Draining { control_owed, needs_inspect, .. } = &mut self.slot {
                    *control_owed = true;
                    if kind == ControlKind::Inspect {
                        *needs_inspect = false;
                    }
                }
                return (Effects::NONE, None);
            }
            ControlOutcome::UnverifiedLockHeld => {
                // Do not release a possibly live child on an ambiguous inspection: release
                // itself is destructive. Preserve the exact identity for reattachment.
                if let GenerationSlot::Draining { boot, holder, child, leader, approved_hash, approved_short, .. } = self.slot.clone() {
                    self.clear_timers();
                    self.slot = GenerationSlot::Unresolved { generation, boot, holder, child, leader, approved_hash, approved_short };
                }
                return (Effects::NONE, None);
            }
            ControlOutcome::Gone => {}
        }
        match self.slot.clone() {
            GenerationSlot::Unresolved { boot, child, leader, approved_hash, approved_short, .. } => {
                // Only prove an `Unresolved` (`Away`) generation dead when a concrete `leader` PID was checked too!
                if leader_checked.is_none() || leader.is_none() {
                    return (Effects::NONE, None);
                }
                release = child;
                self.slot = GenerationSlot::Draining {
                    generation,
                    boot,
                    holder: None,
                    child: None,
                    leader: None,
                    approved_hash,
                    approved_short,
                    leader_live: false,
                    stopping: self.desired.is_stop_like() || self.shutting_down,
                    proven_never_ran: false,
                    proven_gone: true,
                    control_owed: false,
                    needs_inspect: false,
                    want_kill: false,
                };
                if !self.desired.is_stop_like() && !self.shutting_down {
                    self.why = Why::HolderGone;
                }
                let mut fx = self.try_retire(control_active, f);
                if matches!(self.slot, GenerationSlot::Vacant) && !self.stopped_by_user && !self.shutting_down && self.desired == DesiredAction::None {
                    fx = fx.union(self.policy_again(f));
                }
                (fx, release)
            }
            GenerationSlot::Draining { leader_live, leader, child, .. } => {
                // If `leader_live` was still true, require a concrete `leader` check before declaring the live leader gone!
                if leader_live && (leader_checked.is_none() || leader.is_none()) {
                    return (Effects::NONE, None);
                }
                if leader_live {
                    release = child;
                    self.last_exit = Some(Exit::Signal(if kind == ControlKind::Kill { 9 } else { 15 }));
                    self.exited_at = f.now;
                }
                if let GenerationSlot::Draining { leader_live: ll, child: c, holder: h, proven_gone, control_owed, needs_inspect, .. } = &mut self.slot {
                    *ll = false;
                    *c = None;
                    *h = None;
                    *proven_gone = true;
                    *control_owed = false;
                    *needs_inspect = false;
                }
                let fx = self.try_retire(control_active, f);
                (fx, release)
            }
            _ => (Effects::NONE, None),
        }
    }

    /// **SOLE RETIREMENT GATE**: transitions `Draining` -> `Vacant` iff
    /// `(proven_never_ran || proven_gone)` AND `!control_active` (no queued or executing control worker!).
    pub fn try_retire(&mut self, control_active: bool, f: Facts) -> Effects {
        // Failed/Missing is authoritative for the holder, not a substitute for
        // winning cancellation. Prepared can win even when exec failed.
        if self.receipt.is_some()
            && let GenerationSlot::Draining { stopping, proven_never_ran, proven_gone, control_owed, want_kill, .. } = &mut self.slot
        {
            if *proven_never_ran {
                if *stopping && self.kill_at.is_none() {
                    self.kill_at = Some(self.stop_all_kill_at.unwrap_or_else(|| f.now.saturating_add(STOP_GRACE_MS)));
                }
                *proven_never_ran = false;
                *control_owed = true;
                *want_kill = true;
                return Effects::CLEANUP;
            }
            if *proven_gone {
                return Effects::CLEANUP;
            }
        }
        if control_active {
            return Effects::NONE;
        }
        let (stopping, proven) = match &self.slot {
            GenerationSlot::Draining { stopping, proven_never_ran, proven_gone, .. } => (*stopping, *proven_never_ran || *proven_gone),
            _ => return Effects::NONE,
        };
        if !proven {
            return Effects::NONE;
        }
        self.slot = GenerationSlot::Vacant;
        self.kill_at = None;
        if !stopping {
            // Background post-exit cleanup completed. If `desired == Start` (e.g. user clicked Start while cleaning up), honor it!
            if matches!(self.desired, DesiredAction::Start | DesiredAction::Restart | DesiredAction::Replace) && !self.shutting_down {
                return self.try_start(f);
            }
            return Effects::NONE;
        }
        let desired = self.desired;
        self.desired = DesiredAction::None;
        match desired {
            DesiredAction::Stop | DesiredAction::None => {
                self.clear_timers();
                Effects::NONE
            }
            DesiredAction::Delete => {
                self.clear_timers();
                self.deleted = true;
                Effects::REMOVE
            }
            DesiredAction::Start | DesiredAction::Restart | DesiredAction::Replace => {
                if self.shutting_down {
                    self.clear_timers();
                    return Effects::NONE;
                }
                self.desired = desired;
                self.try_start(f)
            }
            DesiredAction::Recover => {
                if self.shutting_down {
                    self.clear_timers();
                    return Effects::NONE;
                }
                let why = if self.why != Why::None { self.why } else { Why::Unhealthy };
                self.fail(why, f.now)
            }
        }
    }

    fn reconcile_vacant(&mut self, first_boot: bool, f: Facts) -> Effects {
        if self.shutting_down {
            return Effects::NONE;
        }
        if self.desired == DesiredAction::Delete {
            self.clear_timers();
            self.deleted = true;
            return Effects::REMOVE;
        }
        if matches!(self.desired, DesiredAction::Start | DesiredAction::Restart | DesiredAction::Replace) && !self.stopped_by_user {
            return self.try_start(f);
        }
        if first_boot {
            return self.policy(f);
        }
        Effects::NONE
    }

    fn after_reconciled_dead_on_holder(&mut self, first_boot: bool, f: Facts) -> Effects {
        let now = f.now;
        self.clear_timers();
        if self.desired == DesiredAction::Delete {
            return self.begin_drain(DesiredAction::Delete, now, Why::HolderGone).union(Effects::CLEANUP);
        }
        if self.desired.is_stop_like() || self.stopped_by_user || self.shutting_down {
            if let GenerationSlot::Draining { stopping, .. } = &mut self.slot {
                if self.desired.is_stop_like() || self.shutting_down {
                    *stopping = true;
                    self.kill_at = Some(now.saturating_add(STOP_GRACE_MS));
                } else {
                    *stopping = false;
                }
            }
            return Effects::CLEANUP;
        }
        if let GenerationSlot::Draining { stopping, .. } = &mut self.slot {
            *stopping = false;
        }
        self.why = Why::HolderGone;
        if self.desired == DesiredAction::Start {
            return self.try_start(f).union(Effects::CLEANUP);
        }
        if first_boot {
            return self.policy(f).union(Effects::CLEANUP);
        }
        self.policy_again(f).union(Effects::CLEANUP)
    }

    fn apply_reclaimed_running(&mut self, now: u64) -> Effects {
        self.why = Why::None;
        self.up_since = now;
        self.start_deadline = None;
        self.backoff_at = None;
        self.kill_at = None;
        self.health_fails = 0;
        self.health_at = Some(now);
        if self.desired == DesiredAction::Delete {
            return self.begin_drain(DesiredAction::Delete, now, Why::None);
        }
        if self.stopped_by_user || self.shutting_down || self.desired == DesiredAction::Stop {
            return self.begin_drain(DesiredAction::Stop, now, Why::None);
        }
        let running_hash = self.slot.approved_short();
        if running_hash != 0 && running_hash != self.approved {
            return self.begin_drain(DesiredAction::Replace, now, Why::None);
        }
        if matches!(self.desired, DesiredAction::Restart | DesiredAction::Recover) {
            let want = self.desired;
            self.again = true;
            return self.begin_drain(want, now, Why::None);
        }
        self.desired = DesiredAction::None;
        Effects::NONE
    }

    fn after_spawn_started(&mut self, now: u64) {
        if self.again {
            self.restarts = self.restarts.saturating_add(1);
        }
        self.again = false;
        self.why = Why::None;
        self.spawned_at = now;
        self.start_deadline = Some(now.saturating_add(START_TIMEOUT_MS));
        self.health_at = Some(now.saturating_add(if self.health { PROBE_STARTING_MS } else { ALIVE_MS }));
        self.backoff_at = None;
        self.kill_at = None;
        self.health_fails = 0;
    }

    fn clear_timers(&mut self) {
        self.backoff_at = None;
        self.start_deadline = None;
        self.kill_at = None;
        self.health_at = None;
    }

    fn begin_drain(&mut self, desired: DesiredAction, now: u64, why: Why) -> Effects {
        self.desired = desired;
        if why != Why::None {
            self.why = why;
        }
        self.backoff_at = None;
        self.start_deadline = None;
        self.health_at = None;
        // During StopAll, derive escalation from the batch's original +10 s deadline:
        // late PID delivery cannot extend escalation past +10 s or completion past +12 s.
        let escalate_now = self.shutting_down && self.stop_all_kill_at.is_some_and(|at| now >= at);
        self.kill_at = Some(if escalate_now {
            now.saturating_add(KILL_AGAIN_MS)
        } else if self.shutting_down
            && let Some(batch_kill) = self.stop_all_kill_at
        {
            batch_kill
        } else {
            now.saturating_add(STOP_GRACE_MS)
        });
        let signal_fx = if escalate_now { Effects::KILL } else { Effects::TERM };
        match self.slot.clone() {
            GenerationSlot::Running { generation, boot, holder, child, leader, approved_hash, approved_short, .. } => {
                self.slot = GenerationSlot::Draining {
                    generation,
                    boot,
                    holder,
                    child,
                    leader: Some(leader),
                    approved_hash,
                    approved_short,
                    leader_live: true,
                    stopping: true,
                    proven_never_ran: false,
                    proven_gone: false,
                    control_owed: true,
                    needs_inspect: false,
                    want_kill: escalate_now,
                };
                signal_fx
            }
            GenerationSlot::Unresolved { generation, boot, holder, child, leader: Some(leader), approved_hash, approved_short } => {
                self.slot = GenerationSlot::Draining {
                    generation,
                    boot,
                    holder,
                    child,
                    leader: Some(leader),
                    approved_hash,
                    approved_short,
                    leader_live: true,
                    stopping: true,
                    proven_never_ran: false,
                    proven_gone: false,
                    control_owed: true,
                    needs_inspect: false,
                    want_kill: escalate_now,
                };
                signal_fx
            }
            GenerationSlot::Draining { generation, boot, holder, child, leader, approved_hash, approved_short, leader_live, proven_never_ran, proven_gone, .. } => {
                self.slot = GenerationSlot::Draining {
                    generation,
                    boot,
                    holder,
                    child,
                    leader,
                    approved_hash,
                    approved_short,
                    leader_live,
                    stopping: true,
                    proven_never_ran,
                    proven_gone,
                    control_owed: true,
                    needs_inspect: false,
                    want_kill: !leader_live || escalate_now,
                };
                signal_fx
            }
            _ => Effects::NONE,
        }
    }

    fn policy(&mut self, f: Facts) -> Effects {
        if matches!(self.start, StartPolicy::Deckhand | StartPolicy::Login) && !self.stopped_by_user && !self.shutting_down {
            return self.try_start(f);
        }
        if matches!(self.slot, GenerationSlot::Draining { .. }) { Effects::CLEANUP } else { Effects::NONE }
    }

    fn policy_again(&mut self, f: Facts) -> Effects {
        if self.stopped_by_user || self.shutting_down {
            return Effects::NONE;
        }
        self.try_start(f)
    }

    fn try_start(&mut self, f: Facts) -> Effects {
        if self.stopped_by_user || self.deleted || self.desired == DesiredAction::Delete || self.shutting_down {
            self.backoff_at = None;
            return if matches!(self.slot, GenerationSlot::Draining { .. }) { Effects::CLEANUP } else { Effects::NONE };
        }
        if self.changed {
            self.backoff_at = None;
            self.desired = DesiredAction::None;
            self.why = Why::Changed;
            return if matches!(self.slot, GenerationSlot::Draining { .. }) { Effects::CLEANUP } else { Effects::NONE };
        }
        match &mut self.slot {
            GenerationSlot::Preparing { .. } | GenerationSlot::Submitted { .. } | GenerationSlot::Running { .. } | GenerationSlot::Unresolved { .. } => {
                return Effects::NONE;
            }
            GenerationSlot::Draining { stopping, control_owed, want_kill, .. } => {
                *control_owed = true;
                *want_kill = true;
                if !*stopping {
                    self.backoff_at = Some(f.now.saturating_add(CLEANUP_RETRY_MS));
                }
                return Effects::CLEANUP;
            }
            GenerationSlot::Vacant => {}
        }
        if f.holder != HolderState::Attached || !f.env_ready {
            // Preserve durable desired Start so core crash while Waiting still starts on attach!
            if self.desired == DesiredAction::None {
                self.desired = DesiredAction::Start;
            }
            self.backoff_at = None;
            self.start_deadline = None;
            self.kill_at = None;
            self.health_at = None;
            return Effects::NONE;
        }
        self.clear_timers();
        // Preserve accepted `DesiredAction` (e.g. manual `Start`) through `Preparing`:
        // consumed ONLY inside atomic `record_submitted` / `Event::Spawned`, explicit cancellation, or definitive failure.
        self.generation = self.generation.wrapping_add(1);
        self.slot = GenerationSlot::Preparing { generation: self.generation, approved_hash: None, approved_short: self.approved };
        self.start_deadline = Some(f.now.saturating_add(START_TIMEOUT_MS));
        self.health_at = Some(f.now.saturating_add(if self.health { PROBE_STARTING_MS } else { ALIVE_MS }));
        Effects::SPAWN
    }

    fn fail(&mut self, why: Why, now: u64) -> Effects {
        self.why = why;
        self.start_deadline = None;
        self.kill_at = None;
        self.health_at = None;
        if (self.fail_count as usize) < LOOP_FAILS {
            self.fails[self.fail_count as usize] = now;
            self.fail_count += 1;
        } else {
            let mut oldest = 0;
            for i in 1..LOOP_FAILS {
                if self.fails[i] < self.fails[oldest] {
                    oldest = i;
                }
            }
            self.fails[oldest] = now;
        }
        let recent = (0..self.fail_count as usize).filter(|&i| now.saturating_sub(self.fails[i]) < LOOP_WINDOW_MS).count();
        if recent >= LOOP_FAILS {
            self.desired = DesiredAction::None;
            self.backoff_at = None;
            self.why = Why::CrashLoop;
            return Effects::BELL;
        }
        self.desired = DesiredAction::None;
        self.backoff_at = Some(now.saturating_add(backoff_ms(self.backoff_n)));
        if self.backoff_n < 32 {
            self.backoff_n += 1;
        }
        self.again = true;
        Effects::NONE
    }

    /// Earliest active timer deadline in milliseconds, if any.
    pub fn next_timer(&self) -> Option<u64> {
        let health = matches!(self.slot, GenerationSlot::Running { .. } | GenerationSlot::Submitted { .. }).then_some(self.health_at).flatten();
        [self.backoff_at, self.start_deadline, self.kill_at, health].into_iter().flatten().min()
    }

    /// O(1) invariant checker run automatically after every state transition and in all tests/sweeps.
    pub fn check(&self) -> Result<(), &'static str> {
        if let Some(gate) = &self.receipt
            && (self.slot.generation() != Some(gate.attempt.attempt) || self.slot.child().is_some_and(|key| key != gate.child))
        {
            return Err("receipt does not identify this service generation");
        }
        let st = self.status();
        if self.backoff_at.is_some() != (st == Status::Backoff) {
            return Err("backoff timer must exist iff status is Backoff");
        }
        if self.start_deadline.is_some() != (st == Status::Starting) {
            return Err("start_deadline must exist iff status is Starting");
        }
        if self.kill_at.is_some() != (st == Status::Stopping) {
            return Err("kill_at must exist iff status is Stopping");
        }
        let has_health_state = matches!(st, Status::Starting | Status::Running | Status::Unhealthy);
        if self.health_at.is_some() != has_health_state {
            return Err("health_at must exist iff status is Starting, Running, or Unhealthy");
        }
        if self.stopped_by_user {
            if matches!(st, Status::Waiting | Status::Backoff | Status::Starting | Status::Running | Status::Unhealthy) {
                return Err("stopped_by_user service cannot run or schedule a start");
            }
            if matches!(self.desired, DesiredAction::Start | DesiredAction::Restart | DesiredAction::Recover | DesiredAction::Replace) {
                return Err("stopped_by_user service cannot hold a start/restart/recover/replace desire");
            }
            if matches!(self.slot, GenerationSlot::Preparing { .. }) {
                return Err("stopped_by_user service cannot be preparing");
            }
        }
        if let GenerationSlot::Running { approved_short, .. } = &self.slot
            && *approved_short != 0
            && *approved_short != self.approved
        {
            return Err("a Running generation must match the approved hash");
        }
        if self.deleted && (!matches!(self.slot, GenerationSlot::Vacant) || st != Status::Stopped) {
            return Err("deleted while a generation slot is still occupied");
        }
        Ok(())
    }
}

// ---- durable life record (Kept<ServiceId, Life> = "service_lives")

/// Why a service's current or last life started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartReason {
    #[default]
    Policy,
    Manual,
    Restart,
    Replace,
    Recover,
}

/// Durable phase persisted across core restarts (kept for schema compatibility).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LifePhase {
    #[default]
    Stopped,
    Starting,
    Running,
    Unhealthy,
    Stopping,
    Backoff,
    Waiting,
    Away,
    Failed,
}

impl From<Status> for LifePhase {
    fn from(s: Status) -> Self {
        match s {
            Status::Stopped => Self::Stopped,
            Status::Waiting => Self::Waiting,
            Status::Starting => Self::Starting,
            Status::Running => Self::Running,
            Status::Unhealthy => Self::Unhealthy,
            Status::Stopping => Self::Stopping,
            Status::Backoff => Self::Backoff,
            Status::Away => Self::Away,
            Status::Failed => Self::Failed,
        }
    }
}

/// One durable record per service, storing the single `GenerationSlot` + `DesiredAction`
/// plus read-only projected compatibility fields (`child`, `holder`, `leader`, `phase`, `intent`, `boot`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Life {
    /// Monotonic generation counter for this service.
    pub generation: u64,
    /// Approved spec hash that authorized this life.
    pub approved_hash: Sha256,
    /// Exact spec bytes hash running (or being started) in this life.
    pub spec_hash: Sha256,
    /// Why this life started.
    #[serde(default)]
    pub reason: StartReason,
    /// Single durable generation slot (`Vacant | Submitted | Running | Draining | Unresolved`).
    #[serde(default)]
    pub slot: GenerationSlot,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<ServiceReceipt>,
    /// Single durable desired action (`None | Start | Stop | Restart | Recover | Replace | Delete`).
    #[serde(default)]
    pub desired: DesiredAction,
    /// Projected supervision phase (stored compatibility).
    #[serde(default)]
    pub phase: LifePhase,
    /// Projected stop/delete/replace intent (stored compatibility).
    #[serde(default)]
    pub intent: StopIntent,
    /// Projected holder child key (stored compatibility).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child: Option<ChildKey>,
    /// Projected session holder instance (stored compatibility).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holder: Option<Instance>,
    /// Projected active leader process identity (stored compatibility).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leader: Option<ProcessId>,
    /// Projected previous leader identity while draining (stored compatibility).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_leader: Option<ProcessId>,
    /// Projected draining flag (stored compatibility).
    #[serde(default)]
    pub prev_pending: bool,
    /// Wall clock when this life was spawned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<Wall>,
    /// Wall clock when this life entered `Running`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up_since: Option<Wall>,
    /// Durable health summary.
    #[serde(default = "default_health")]
    pub health: ServiceHealth,
    /// Durable exponential backoff exponent.
    #[serde(default)]
    pub backoff_n: u8,
    /// Last terminal outcome (`done`, `failed`, `stopped`, `lost`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_outcome: Option<ActivityOutcome>,
    /// Last process exit code or signal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_exit: Option<Exit>,
    /// Machine boot identifier when this life started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boot: Option<String>,
    /// Unknown JSON fields preserved across versions.
    #[serde(default, flatten)]
    pub(crate) extra: BTreeMap<String, Json>,
}

impl Life {
    /// Projects durable `Machine` state onto `Life` (one-way projection from the single source of truth).
    pub(crate) fn from_machine(prev: Option<&Self>, rec: &Record, m: &Machine, meta: (ServiceHealth, StartReason, Status), boot: &str, now_wall: Wall) -> Self {
        let (health, reason, prev_status) = meta;
        let durable_slot = match &m.slot {
            // `Preparing` has not submitted anything to a holder yet; never persist `Preparing` as active.
            GenerationSlot::Preparing { .. } => GenerationSlot::Vacant,
            other => other.clone(),
        };
        let status = m.status();
        let spec_hash = durable_slot.approved_hash().copied().or_else(|| prev.map(|p| p.spec_hash)).unwrap_or_else(|| rec.approved.hash());
        let started_at = match &durable_slot {
            GenerationSlot::Submitted { .. } if prev.and_then(|p| p.slot.generation()) != durable_slot.generation() => Some(now_wall),
            _ => prev.and_then(|p| p.started_at),
        };
        let up_since = if status == Status::Running && prev_status != Status::Running {
            Some(now_wall)
        } else if matches!(status, Status::Stopped | Status::Waiting | Status::Backoff | Status::Failed) {
            None
        } else {
            prev.and_then(|p| p.up_since)
        };
        let mut last_outcome = prev.and_then(|p| p.last_outcome.clone());
        if m.why == Why::CrashLoop || m.why == Why::Daemonized {
            let msg = m.why.note().map(Line::cleaned);
            last_outcome = Some(ActivityOutcome::Failed(ActivityFailed { code: ErrorCode::ProgramFailed, message: msg }));
        } else if m.why == Why::HolderGone {
            last_outcome = Some(ActivityOutcome::Lost(Lost {}));
        }
        let child = durable_slot.child();
        let holder = durable_slot.holder();
        let leader = if durable_slot.is_live() { durable_slot.leader() } else { None };
        let prev_leader = if durable_slot.is_prev() { durable_slot.leader() } else { None };
        let prev_pending = durable_slot.is_prev();
        let slot_boot = durable_slot.boot().filter(|b| !b.is_empty()).map(str::to_owned).or_else(|| prev.and_then(|p| p.boot.clone())).or_else(|| Some(boot.to_owned()));
        Self {
            generation: m.generation,
            approved_hash: rec.approved.hash(),
            spec_hash,
            reason,
            slot: durable_slot,
            receipt: m.receipt.clone(),
            desired: m.desired,
            phase: LifePhase::from(status),
            intent: m.desired.as_stop_intent(),
            child,
            holder,
            leader,
            prev_leader,
            prev_pending,
            started_at,
            up_since,
            health,
            backoff_n: m.backoff_n,
            last_outcome,
            last_exit: m.last_exit.or_else(|| prev.and_then(|p| p.last_exit)),
            boot: slot_boot,
            extra: prev.map(|p| p.extra.clone()).unwrap_or_default(),
        }
    }

    /// Restores the single durable `(GenerationSlot, DesiredAction)` from `Life` (with legacy field fallback).
    pub(crate) fn restore_slot_and_desired(&self, stopped_by_user: bool, current_boot: &str) -> (GenerationSlot, DesiredAction) {
        let mut desired = self.desired;
        if desired == DesiredAction::None {
            if self.intent != StopIntent::None {
                desired = DesiredAction::from_stop_intent(self.intent);
            } else if self.phase == LifePhase::Waiting && !stopped_by_user {
                desired = DesiredAction::Start;
            }
        }
        if stopped_by_user && matches!(desired, DesiredAction::Start | DesiredAction::Restart | DesiredAction::Recover | DesiredAction::Replace) {
            desired = DesiredAction::None;
        }

        // Prefer the canonical `slot` field; fall back to legacy fields for older persisted rows.
        let raw_slot = if !matches!(self.slot, GenerationSlot::Vacant) {
            self.slot.clone()
        } else {
            let legacy_boot = self.boot.clone().unwrap_or_default();
            let short = hash_short(&self.spec_hash);
            if self.child.is_some() || self.leader.is_some() {
                GenerationSlot::Unresolved {
                    generation: self.generation,
                    boot: legacy_boot,
                    holder: self.holder,
                    child: self.child,
                    leader: self.leader,
                    approved_hash: Some(self.spec_hash),
                    approved_short: short,
                }
            } else if self.prev_pending {
                GenerationSlot::Draining {
                    generation: self.generation,
                    boot: legacy_boot,
                    holder: None,
                    child: None,
                    leader: self.prev_leader,
                    approved_hash: Some(self.spec_hash),
                    approved_short: short,
                    leader_live: false,
                    stopping: false,
                    proven_never_ran: false,
                    proven_gone: false,
                    control_owed: true,
                    needs_inspect: false,
                    want_kill: true,
                }
            } else {
                GenerationSlot::Vacant
            }
        };

        // Different OS boot retires old process identity immediately while preserving durable `desired`!
        let same_boot = raw_slot.boot().is_some_and(|b| b == current_boot);
        if !same_boot {
            return (GenerationSlot::Vacant, desired);
        }

        // Same boot on core startup: fail closed (`Unresolved` / `Away`) for any active generation until holder attaches!
        let restored_slot = match raw_slot {
            GenerationSlot::Vacant | GenerationSlot::Preparing { .. } => GenerationSlot::Vacant,
            GenerationSlot::Submitted { generation, boot, holder, child, approved_hash, approved_short } => {
                GenerationSlot::Unresolved { generation, boot, holder, child: Some(child), leader: None, approved_hash, approved_short }
            }
            GenerationSlot::Running { generation, boot, holder, child, leader, approved_hash, approved_short, .. } => {
                GenerationSlot::Unresolved { generation, boot, holder, child, leader: Some(leader), approved_hash, approved_short }
            }
            GenerationSlot::Unresolved { generation, boot, holder, child, leader, approved_hash, approved_short } => {
                GenerationSlot::Unresolved { generation, boot, holder, child, leader, approved_hash, approved_short }
            }
            GenerationSlot::Draining { generation, boot, holder, child, leader, approved_hash, approved_short, leader_live, proven_never_ran, proven_gone, .. } => {
                if leader_live {
                    GenerationSlot::Unresolved { generation, boot, holder, child, leader, approved_hash, approved_short }
                } else {
                    GenerationSlot::Draining {
                        generation,
                        boot,
                        holder: None,
                        child: None,
                        leader,
                        approved_hash,
                        approved_short,
                        leader_live: false,
                        stopping: false,
                        proven_never_ran,
                        proven_gone,
                        control_owed: !(proven_never_ran || proven_gone),
                        needs_inspect: false,
                        want_kill: true,
                    }
                }
            }
        };
        (restored_slot, desired)
    }
}

/// Serialized control operation running inside the single generation-bound control worker slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ControlKind {
    Inspect,
    Term,
    Kill,
    Retire,
}

/// Classification of one control worker (`Inspect`/`Term`/`Kill`) result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ControlOutcome {
    /// Verified leader is gone AND `run.lock` is proven free.
    Gone,
    /// Verified leader is still alive OR OS process/lock verification was uncertain.
    LeaderLiveOrUncertain,
    /// Verified leader is gone, yet `run.lock` is still occupied by an unverified holder:
    /// neither descriptor alone authorizes a signal. Missing evidence also fences as `Away`.
    UnverifiedLockHeld,
}

/// Live per-service runtime state (restored directly from `Record` + `Life` on boot).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Runtime {
    pub machine: Machine,
    pub reason: StartReason,
    pub health: ServiceHealth,
    pub note: Option<Words>,
    pub lock_note: Option<Words>,
    pub every_interface: bool,
    pub probe_in_flight: bool,
    /// Retry deadline (ms) for a deferred/refused/timed-out control obligation (`QueueFull` or busy worker).
    pub control_retry_at: Option<u64>,
    /// True when this service's `service_lives` row was written by a newer core and fails closed.
    pub unread_life: bool,
    /// Suppresses immediate `Waiting` spin when holder backpressured `launch::start` until `HolderHasRoom`.
    pub waiting_retry: bool,
}

impl Runtime {
    pub(crate) fn from_record(rec: &Record, life: Option<&Life>, changed: bool, current_boot: &str) -> Self {
        let parsed = rec.spec();
        let approved = hash_short(&rec.approved.hash());
        let mut machine = Machine::new(approved, parsed.restart, parsed.start, parsed.health_port.is_some());
        machine.stopped_by_user = rec.stopped_by_user;
        machine.restarts = rec.restarts;
        machine.changed = changed;
        let mut reason = StartReason::Policy;
        let mut health = if parsed.health_port.is_some() { ServiceHealth::Unknown } else { ServiceHealth::None };
        if let Some(life) = life {
            machine.generation = life.generation;
            machine.last_exit = life.last_exit;
            machine.backoff_n = life.backoff_n;
            reason = life.reason;
            let (slot, desired) = life.restore_slot_and_desired(rec.stopped_by_user, current_boot);
            if slot.boot() == Some(current_boot) {
                let Some(receipt) = &life.receipt else { return Self::unread(rec) };
                if receipt.attempt.attempt != life.generation
                    || slot.generation() != Some(life.generation)
                    || slot.child().is_some_and(|key| key != receipt.child)
                    || slot.holder().is_some_and(|holder| holder != receipt.holder)
                {
                    return Self::unread(rec);
                }
                machine.receipt = Some(receipt.clone());
            }
            machine.slot = slot;
            machine.desired = desired;
            if parsed.health_port.is_some() {
                health = life.health;
            }
        }
        Self { machine, reason, health, note: None, lock_note: None, every_interface: false, probe_in_flight: false, control_retry_at: None, unread_life: false, waiting_retry: false }
    }

    fn unread(rec: &Record) -> Self {
        let parsed = rec.spec();
        let approved = hash_short(&rec.approved.hash());
        let mut machine = Machine::new(approved, parsed.restart, parsed.start, parsed.health_port.is_some());
        machine.slot = GenerationSlot::Unresolved { generation: 0, boot: String::new(), holder: None, child: None, leader: None, approved_hash: Some(rec.approved.hash()), approved_short: approved };
        Self {
            machine,
            reason: StartReason::Policy,
            health: if parsed.health_port.is_some() { ServiceHealth::Unknown } else { ServiceHealth::None },
            note: Some(Words::new("A newer Deckhand wrote this service's runtime state.")),
            lock_note: None,
            every_interface: false,
            probe_in_flight: false,
            control_retry_at: None,
            unread_life: true,
            waiting_retry: false,
        }
    }
}

/// Read-only overlay passed to `approve::row_for` to populate live runtime columns in `ServiceRow`.
pub(crate) struct RowOverlay<'a> {
    pub status: ServiceStatus,
    pub health: ServiceHealth,
    pub since: Option<Wall>,
    pub pid: Option<u32>,
    pub last_exit: Option<ActivityOutcome>,
    pub exit: Option<Exit>,
    pub note: Option<&'a Words>,
    pub every_interface: Option<bool>,
}

pub(crate) fn row_overlay<'a>(model: &'a Model, id: &ServiceId, rec: &Record, changed: bool) -> RowOverlay<'a> {
    let parsed = rec.spec();
    let default_health = if parsed.health_port.is_some() { ServiceHealth::Unknown } else { ServiceHealth::None };
    let life = model[Services].lives.get(id);
    let Some(rt) = model[Services].runtime.get(id) else {
        return RowOverlay {
            status: Status::Stopped.as_wire(changed),
            health: default_health,
            since: None,
            pid: None,
            last_exit: life.and_then(|l| l.last_outcome.clone()),
            exit: life.and_then(|l| l.last_exit),
            note: None,
            every_interface: None,
        };
    };
    let m = &rt.machine;
    let st = m.status();
    let status = st.as_wire(changed);
    let health = if parsed.health_port.is_some() { rt.health } else { ServiceHealth::None };
    let since = if matches!(st, Status::Running | Status::Unhealthy | Status::Away) { life.and_then(|l| l.up_since) } else { None };
    let pid = if m.is_live() && !matches!(st, Status::Stopped | Status::Waiting | Status::Backoff | Status::Failed) { m.slot.leader().map(|p| p.pid) } else { None };
    let note = if m.why == Why::Daemonized { rt.note.as_ref().or(rt.lock_note.as_ref()) } else { rt.lock_note.as_ref().or(rt.note.as_ref()) };
    let every_interface = (rt.every_interface && matches!(st, Status::Running | Status::Unhealthy)).then_some(true);
    RowOverlay { status, health, since, pid, last_exit: life.and_then(|l| l.last_outcome.clone()), exit: life.and_then(|l| l.last_exit).or(m.last_exit), note, every_interface }
}

// ---- domain lifecycle hooks

pub(crate) fn start(cx: &mut Cx<'_>) {
    let boot = cx.model.engine.boot().to_owned();
    let ids: Vec<ServiceId> = cx.model[Services].services.iter().map(|(id, _)| id.clone()).collect();
    for id in ids {
        let rec = cx.model[Services].services.get(&id).expect("just listed").clone();
        let changed = cx.model[Services].observed.get(&id).is_some_and(|o| o.changed);
        let rt = match cx.model[Services].lives.find(&id) {
            Some(Err(Unread)) => Runtime::unread(&rec),
            Some(Ok(life)) => Runtime::from_record(&rec, Some(life), changed, &boot),
            None => Runtime::from_record(&rec, None, changed, &boot),
        };
        assert_eq!(rt.machine.check(), Ok(()), "service {id} invariant violated at startup");
        cx.model[Services].runtime.insert(id, rt);
    }
}

pub(crate) fn next(model: &Model, now: Now) -> Option<Moment> {
    let mut earliest = model[Services].stop_all_deadline.get(&()).copied();
    for (_, &at) in model[Services].deleting_drain.iter() {
        earliest = Some(earliest.map_or(at, |cur| cur.min(at)));
    }
    let holder_up = supports_receipts(model);
    let env_ready = env_is_ready(model);
    let shutting_down = model[Services].stop_all_deadline.get(&()).is_some();
    for (_, rt) in model[Services].runtime.iter() {
        if rt.unread_life {
            continue;
        }
        if let Some(at) = rt.machine.next_timer() {
            let m = ms_to_moment(at);
            earliest = Some(earliest.map_or(m, |cur| cur.min(m)));
        }
        if let Some(at) = rt.control_retry_at {
            let m = ms_to_moment(at);
            earliest = Some(earliest.map_or(m, |cur| cur.min(m)));
        }
        if !shutting_down && rt.machine.status() == Status::Waiting && holder_up && env_ready && !rt.waiting_retry {
            earliest = Some(earliest.map_or(now.mono, |cur| cur.min(now.mono)));
        }
    }
    earliest
}

pub(crate) fn due(cx: &mut Cx<'_>) {
    let now_mono = cx.now().mono;
    let now = now_ms(now_mono);
    for id in cx.model[Services].deleting_drain.remove_each(|_, at| *at <= now_mono) {
        if cx.is_at_work(|step: &AfterDeleteFiles| step.service == id) {
            cx.model[Services].deleting_drain.insert(id, now_mono.after(DELETE_DRAIN_AGAIN));
        } else {
            release_delete_reservation(cx, &id);
        }
    }
    if let Some(&deadline) = cx.model[Services].stop_all_deadline.get(&())
        && now_mono.0 >= deadline.0
    {
        cx.model[Services].stop_all_deadline.remove(&());
        let ids: Vec<ServiceId> = cx.model[Services].runtime.iter().map(|(id, _)| id.clone()).collect();
        for id in ids {
            if cx.model[Services].runtime.get(&id).is_some_and(|rt| !rt.unread_life) {
                let _ = dispatch_event(cx, &id, Event::StopAllTimeout);
            }
        }
        cx.tell(News::AllStopped);
    }
    let ids: Vec<ServiceId> = cx.model[Services].runtime.iter().map(|(id, _)| id.clone()).collect();
    let holder_up = supports_receipts(cx.model);
    let env_ready = env_is_ready(cx.model);
    let shutting_down = cx.model[Services].stop_all_deadline.get(&()).is_some();
    for id in ids {
        let Some(rt) = cx.model[Services].runtime.get(&id).cloned() else {
            continue;
        };
        if rt.unread_life {
            continue;
        }
        // Retry any deferred/refused/timed-out control or retirement obligation (including `restart = "never"`!).
        if rt.control_retry_at.is_some_and(|at| now >= at) {
            let mut updated = rt.clone();
            updated.control_retry_at = None;
            cx.model[Services].runtime.insert(id.clone(), updated);
            drive_control_and_retire(cx, &id);
        }
        let Some(rt) = cx.model[Services].runtime.get(&id) else {
            continue;
        };
        let timer_due = rt.machine.next_timer().is_some_and(|at| now >= at);
        let wait_ready = !shutting_down && rt.machine.status() == Status::Waiting && holder_up && env_ready && !rt.waiting_retry;
        if timer_due || wait_ready {
            let _ = dispatch_event(cx, &id, Event::Tick);
        }
    }
    check_stop_all_complete(cx);
}

pub(crate) fn keeps_awake(model: &Model) -> bool {
    if model[Services].draining.iter().next().is_some()
        || model[Services].deleting_drain.iter().next().is_some()
        || model[Services].stop_all_deadline.get(&()).is_some()
        || model[Services].lives.has_unread()
    {
        return true;
    }
    model[Services].runtime.iter().any(|(_, rt)| {
        rt.unread_life
            || !matches!(rt.machine.slot, GenerationSlot::Vacant)
            || rt.control_retry_at.is_some()
            || matches!(rt.machine.status(), Status::Waiting | Status::Starting | Status::Running | Status::Unhealthy | Status::Stopping | Status::Backoff | Status::Away)
    })
}

pub(crate) fn hear(cx: &mut Cx<'_>, news: &ModelNews) {
    if let Some(tnews) = news.of::<terminal::News>() {
        match tnews {
            terminal::News::Attached { holder, children } => on_holder_attached(cx, *holder, children),
            terminal::News::HolderGone => on_holder_gone(cx),
            terminal::News::HolderHasRoom => {
                let ids: Vec<ServiceId> = cx.model[Services].runtime.iter().map(|(id, _)| id.clone()).collect();
                for id in ids {
                    if let Some(mut rt) = cx.model[Services].runtime.get(&id).cloned()
                        && rt.waiting_retry
                    {
                        rt.waiting_retry = false;
                        cx.model[Services].runtime.insert(id, rt);
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(lnews) = news.of::<launch::News>() {
        match lnews {
            launch::News::Runs { child, owner: LaunchOwner::Service(id), program } => on_launch_runs(cx, id, *child, *program),
            launch::News::Failed { child, owner: LaunchOwner::Service(id), why } => on_launch_failed(cx, id, *child, why),
            launch::News::Over { child, owner: LaunchOwner::Service(id), exit } => on_launch_over(cx, id, *child, *exit),
            _ => {}
        }
    }
    if let Some(snews) = news.of::<News>() {
        match snews {
            News::Saved { service, hash, fresh } => on_saved(cx, service, *hash, *fresh),
            News::Changed { service, changed } => on_file_changed(cx, service, *changed),
            News::AllStopped => {}
        }
    }
}

pub(crate) fn check(model: &Model) {
    for (id, rt) in model[Services].runtime.iter() {
        assert!(model[Services].services.get(id).is_some(), "runtime exists for unknown service {id}");
        if rt.unread_life {
            assert_eq!(rt.machine.status(), Status::Away, "unread service_lives row {id} must stay Away");
            continue;
        }
        if let Err(why) = rt.machine.check() {
            panic!("service {id} invariant violated: {why} ({:?})", rt.machine);
        }
        if let Some(life) = model[Services].lives.get(id) {
            if !matches!(rt.machine.slot, GenerationSlot::Preparing { .. }) {
                let before_boot = !model[Services].booted.get(&()).copied().unwrap_or(false);
                let startup_unresolved = before_boot
                    && matches!(rt.machine.slot, GenerationSlot::Unresolved { .. })
                    && rt.machine.slot.generation() == life.slot.generation()
                    && rt.machine.slot.child() == life.slot.child()
                    && rt.machine.slot.leader() == life.slot.leader();
                let startup_reboot_vacant = before_boot && matches!(rt.machine.slot, GenerationSlot::Vacant) && life.slot.boot() != Some(model.engine.boot());
                assert!(
                    startup_unresolved || startup_reboot_vacant || life.slot == rt.machine.slot,
                    "service {id} durable slot diverged from runtime slot: life={:?} runtime={:?}",
                    life.slot,
                    rt.machine.slot
                );
            }
            if life.slot.boot() == Some(model.engine.boot()) {
                assert_eq!(life.receipt, rt.machine.receipt, "service {id} launch gate diverged from runtime");
            }
            assert_eq!(life.desired, rt.machine.desired, "service {id} durable desired action diverged from runtime");
        }
    }
}

// ---- ONE shutdown coordinator (`StopAll`) and plugin seam

/// Enrolls EVERY managed service into a single shared 12-second shutdown batch BEFORE evaluating completion,
/// suppressing replacement starts while the batch is active and preserving `stopped_by_user = false`.
pub fn stop_all(cx: &mut Cx<'_>) {
    let deadline = cx.model[Services].stop_all_deadline.get(&()).copied().unwrap_or_else(|| cx.now().mono.after(Duration::from_millis(STOP_ALL_BUDGET_MS)));
    let deadline_ms = now_ms(deadline);
    let batch_kill_at = deadline_ms.saturating_sub(STOP_ALL_BUDGET_MS.saturating_sub(STOP_GRACE_MS));
    cx.model[Services].stop_all_enrolling.insert((), true);
    cx.model[Services].stop_all_deadline.insert((), deadline);

    let ids: Vec<ServiceId> = cx.model[Services].services.iter().map(|(id, _)| id.clone()).collect();
    for id in ids {
        ensure_runtime(cx, &id);
        if let Some(mut rt) = cx.model[Services].runtime.get(&id).cloned()
            && !rt.unread_life
        {
            rt.machine.stop_all_kill_at = Some(batch_kill_at);
            cx.model[Services].runtime.insert(id.clone(), rt);
        }
        let _ = dispatch_event(cx, &id, Event::StopAll);
        // Clamp `kill_at` inside the shared 12-second budget.
        if let Some(mut rt) = cx.model[Services].runtime.get(&id).cloned()
            && !rt.unread_life
            && rt.machine.kill_at.is_some_and(|at| at > deadline_ms)
        {
            rt.machine.kill_at = Some(deadline_ms);
            cx.model[Services].runtime.insert(id, rt);
        }
    }

    cx.model[Services].stop_all_enrolling.remove(&());
    check_stop_all_complete(cx);
}

/// True while the `StopAll` shutdown batch is still active (or any service is explicitly stopping).
pub fn is_stopping(model: &Model) -> bool {
    model[Services].stop_all_deadline.get(&()).is_some() || model[Services].runtime.iter().any(|(_, rt)| !rt.unread_life && rt.machine.status() == Status::Stopping)
}

fn has_shutdown_obligations(cx: &Cx<'_>) -> bool {
    cx.model[Services].runtime.iter().any(|(id, rt)| !rt.unread_life && (rt.machine.has_shutdown_obligation() || control_busy(cx, id)))
}

fn check_stop_all_complete(cx: &mut Cx<'_>) {
    if cx.model[Services].stop_all_enrolling.get(&()).copied().unwrap_or(false) {
        return;
    }
    if cx.model[Services].stop_all_deadline.get(&()).is_some() && !has_shutdown_obligations(cx) {
        cx.model[Services].stop_all_deadline.remove(&());
        let ids: Vec<ServiceId> = cx.model[Services].runtime.iter().map(|(id, _)| id.clone()).collect();
        for id in ids {
            if let Some(mut rt) = cx.model[Services].runtime.get(&id).cloned()
                && (rt.machine.shutting_down || rt.machine.stop_all_kill_at.is_some())
            {
                rt.machine.shutting_down = false;
                rt.machine.stop_all_kill_at = None;
                cx.model[Services].runtime.insert(id, rt);
            }
        }
        cx.tell(News::AllStopped);
    }
}

/// Stops all services owned by `plugin` (called when a plugin is disabled, quarantined, or reverted).
pub fn stop_plugin_services(cx: &mut Cx<'_>, plugin: &PluginId) {
    let ids: Vec<ServiceId> = cx.model[Services].services.iter().filter(|(_, rec)| matches!(&rec.owner, Owner::Plugin { plugin: p } if p == plugin)).map(|(id, _)| id.clone()).collect();
    for id in ids {
        ensure_runtime(cx, &id);
        let _ = dispatch_event(cx, &id, Event::Stop);
    }
}

// ---- command handlers: ServiceStart, ServiceStop, ServiceRestart, ServiceDelete

impl Handle<Services> for ServiceStart {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::AllLocal, Is::Deckhand))
    }

    fn run(self, cx: &mut Cx<'_>) -> Outcome<ServiceStateReply> {
        let rec = lookup_writable(cx.model, &self.service)?;
        if matches!(rec.placement, Placement::Sandbox(_)) {
            return Err(Refusal::new(ErrorCode::NoSandbox, "Deckhand can't start a service in a sandbox yet."));
        }
        ensure_runtime(cx, &self.service);
        set_reason(cx, &self.service, StartReason::Manual);
        dispatch_event(cx, &self.service, Event::Start)?;
        // Accepted lifecycle intent (including Waiting before holder attach) is durable before acknowledgement.
        cx.lasts();
        Ok(state_reply(cx.model, &self.service).into())
    }
}

impl Handle<Services> for ServiceStop {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::AllLocal, Is::Deckhand))
    }

    fn run(self, cx: &mut Cx<'_>) -> Outcome<ServiceStateReply> {
        let _ = lookup_writable(cx.model, &self.service)?;
        ensure_runtime(cx, &self.service);
        dispatch_event(cx, &self.service, Event::Stop)?;
        // Acknowledged user Stop must survive power cut so the next core never auto-starts it again.
        cx.lasts();
        Ok(state_reply(cx.model, &self.service).into())
    }
}

impl Handle<Services> for ServiceRestart {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::AllLocal, Is::Deckhand))
    }

    fn run(self, cx: &mut Cx<'_>) -> Outcome<ServiceStateReply> {
        let rec = lookup_writable(cx.model, &self.service)?;
        if matches!(rec.placement, Placement::Sandbox(_)) {
            return Err(Refusal::new(ErrorCode::NoSandbox, "Deckhand can't start a service in a sandbox yet."));
        }
        ensure_runtime(cx, &self.service);
        set_reason(cx, &self.service, StartReason::Restart);
        dispatch_event(cx, &self.service, Event::Restart)?;
        cx.lasts();
        Ok(state_reply(cx.model, &self.service).into())
    }
}

impl Handle<Services> for ServiceDelete {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::AllLocal, Is::Deckhand))
    }

    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let rec = lookup_writable(cx.model, &self.service)?.clone();
        if !matches!(rec.owner, Owner::User) {
            return Err(Refusal::new(ErrorCode::WrongKind, format!("Service {} belongs to a plugin and is removed with its plugin.", self.service)));
        }
        if cx.model[Services].deleting.get(&self.service).is_some() {
            return Err(Refusal::new(ErrorCode::Busy, format!("Service {} is already being deleted.", self.service)));
        }
        ensure_runtime(cx, &self.service);
        let rt = cx.model[Services].runtime.get(&self.service).expect("just ensured");
        if matches!(rt.machine.slot, GenerationSlot::Unresolved { .. }) {
            return Err(Refusal::new(ErrorCode::Busy, format!("Service {}'s session holder isn't answering, so it can't be deleted right now.", self.service)));
        }
        let need_stop = matches!(rt.machine.slot, GenerationSlot::Submitted { .. } | GenerationSlot::Running { .. } | GenerationSlot::Draining { .. });
        cx.model[Services].deleting.insert(self.service.clone(), ());
        dispatch_event(cx, &self.service, Event::Delete)?;
        cx.lasts();
        if need_stop {
            return cx.wait(on::word(DELETE_STOP_WAIT), AfterDeleteStop { service: self.service });
        }
        start_delete_files(cx, self.service, rec.slug)
    }
}

fn start_delete_files(cx: &mut Cx<'_>, service: ServiceId, slug: String) -> Outcome<Done> {
    let data = cx.model.engine.data().clone();
    let lock = spec::lock_path(&data, &slug).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Invalid service slug."))?;
    let leader = cx.model[Services].runtime.get(&service).and_then(|rt| rt.machine.slot.leader());
    cx.wait(on::work(DeleteFilesWork { data, slug, lock, leader }), AfterDeleteFiles { service })
}

fn release_delete_reservation(cx: &mut Cx<'_>, service: &ServiceId) {
    cx.model[Services].deleting.remove(service);
    cx.model[Services].deleting_drain.remove(service);
    if let Some(mut rt) = cx.model[Services].runtime.get(service).cloned()
        && matches!(rt.machine.slot, GenerationSlot::Vacant)
    {
        let prev_status = rt.machine.status();
        rt.machine.deleted = false;
        rt.machine.desired = DesiredAction::None;
        let snapshot = rt.machine.clone();
        let health = rt.health;
        let reason = rt.reason;
        cx.model[Services].runtime.insert(service.clone(), rt);
        persist_durable(cx, service, &snapshot, health, reason, prev_status);
    }
}

#[derive(Debug, Clone, PartialEq)]
struct AfterDeleteStop {
    service: ServiceId,
}

impl Step for AfterDeleteStop {
    type Came = ();
    type Reply = Done;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        came?;
        let Some(rec) = lookup(cx.model, &self.service)?.cloned() else {
            cx.model[Services].deleting.remove(&self.service);
            cx.model[Services].deleting_drain.remove(&self.service);
            return Ok(Done {}.into());
        };
        if cx.model[Services].runtime.get(&self.service).is_some_and(|rt| !matches!(rt.machine.slot, GenerationSlot::Vacant)) {
            release_delete_reservation(cx, &self.service);
            return Err(Refusal::new(ErrorCode::Busy, "The previous service generation is still unverified."));
        }
        start_delete_files(cx, self.service, rec.slug)
    }

    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        if !cx.is_at_work(|step: &AfterDeleteFiles| step.service == self.service) {
            release_delete_reservation(cx, &self.service);
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct AfterDeleteFiles {
    service: ServiceId,
}

impl Step for AfterDeleteFiles {
    type Came = DeleteOutcome;
    type Reply = Done;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<DeleteOutcome, Refusal>) -> Outcome<Done> {
        match came? {
            DeleteOutcome::Removed => {
                if let Some(child) = cx.model[Services].runtime.get(&self.service).and_then(|rt| rt.machine.slot.child()) {
                    launch::let_go(cx, child);
                }
                cx.model[Services].deleting.remove(&self.service);
                cx.model[Services].deleting_drain.remove(&self.service);
                cx.model[Services].services.remove(&self.service);
                cx.model[Services].lives.remove(&self.service);
                cx.model[Services].observed.remove(&self.service);
                cx.model[Services].runtime.remove(&self.service);
                cx.model[Services].looks.remove(&self.service);
                ledger::chosen_for_good(cx, LedgerKind::Settings, Line::cleaned("deleted"), Line::cleaned(&format!("service {}", self.service)));
                Ok(Done {}.into())
            }
            DeleteOutcome::Held(holder_note) => {
                release_delete_reservation(cx, &self.service);
                if let Some(mut rt) = cx.model[Services].runtime.get(&self.service).cloned() {
                    rt.lock_note = Some(Words::new(&holder_note));
                    cx.model[Services].runtime.insert(self.service.clone(), rt);
                }
                Err(Refusal::new(ErrorCode::Busy, holder_note))
            }
        }
    }

    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        if cx.is_at_work(|step: &AfterDeleteFiles| step.service == self.service) {
            let at = cx.now().mono.after(DELETE_DRAIN_AGAIN);
            cx.model[Services].deleting_drain.insert(self.service.clone(), at);
        } else {
            release_delete_reservation(cx, &self.service);
        }
    }
}

// ---- unified holder reconciliation + launch / approve handlers

fn on_holder_attached(cx: &mut Cx<'_>, holder: Instance, children: &[(ChildKey, Kind, ChildRecord)]) {
    let first_boot = !cx.model[Services].booted.get(&()).copied().unwrap_or(false);
    cx.model[Services].booted.insert((), true);
    let ids: Vec<ServiceId> = cx.model[Services].services.iter().map(|(id, _)| id.clone()).collect();
    let boot = cx.model.engine.boot().to_owned();
    let facts = current_facts(cx);

    for id in ids {
        ensure_runtime(cx, &id);
        let Some(mut rt) = cx.model[Services].runtime.get(&id).cloned() else {
            continue;
        };
        if rt.unread_life {
            continue;
        }
        rt.waiting_retry = false;
        let fate = match rt.machine.slot.child() {
            Some(ck) => match children.iter().find(|(k, kind, _)| *k == ck && *kind == Kind::Service) {
                Some((_, _, rec)) => match terminal::fate(rec) {
                    Fate::Starting => AttachFate::Starting,
                    Fate::Ran(pid) => AttachFate::Ran(pid),
                    Fate::Ended(pid) => AttachFate::Ended(pid),
                    Fate::Failed { .. } => AttachFate::Failed,
                },
                None => AttachFate::Missing,
            },
            None => AttachFate::Missing,
        };
        let prev_status = rt.machine.status();
        let busy = control_busy(cx, &id);
        let (fx, release_child) = rt.machine.reconcile_attach(&boot, holder, fate, first_boot, busy, facts);
        assert_eq!(rt.machine.check(), Ok(()), "service {id} invariant violated after reconcile_attach");
        if rt.machine.health {
            match rt.machine.status() {
                Status::Running | Status::Stopped | Status::Waiting | Status::Backoff | Status::Failed => rt.health = ServiceHealth::Unknown,
                _ => {}
            }
        }
        if let Some(child) = release_child
            && cx.model[Launches].get(child).is_some()
        {
            launch::let_go(cx, child);
        }
        commit_runtime_and_effects(cx, &id, rt, prev_status, fx);
    }
    check_stop_all_complete(cx);
}

fn on_holder_gone(cx: &mut Cx<'_>) {
    let ids: Vec<ServiceId> = cx.model[Services].runtime.iter().map(|(id, _)| id.clone()).collect();
    for id in ids {
        if cx.model[Services].runtime.get(&id).is_some_and(|rt| !rt.unread_life) {
            let _ = dispatch_event(cx, &id, Event::HolderAway);
            // Only inspect an `Unresolved` (`Away`) generation when a concrete leader PID is known!
            if cx.model[Services].runtime.get(&id).is_some_and(|rt| matches!(rt.machine.slot, GenerationSlot::Unresolved { leader: Some(_), .. })) {
                drive_control_and_retire(cx, &id);
            }
        }
    }
}

fn on_launch_runs(cx: &mut Cx<'_>, id: &ServiceId, child: ChildKey, program: ProcessId) {
    let Some(mut rt) = cx.model[Services].runtime.get(id).cloned() else {
        return;
    };
    if rt.unread_life || rt.machine.slot.child() != Some(child) {
        return;
    }
    if let Some(&deadline) = cx.model[Services].stop_all_deadline.get(&()) {
        rt.machine.shutting_down = true;
        if rt.machine.stop_all_kill_at.is_none() {
            rt.machine.stop_all_kill_at = Some(now_ms(deadline).saturating_sub(STOP_ALL_BUDGET_MS.saturating_sub(STOP_GRACE_MS)));
        }
    }
    let prev_status = rt.machine.status();
    let fx = rt.machine.record_leader_known(child, program, now_ms(cx.now().mono));
    assert_eq!(rt.machine.check(), Ok(()), "service {id} invariant violated after record_leader_known");
    commit_runtime_and_effects(cx, id, rt, prev_status, fx);
}

fn on_launch_failed(cx: &mut Cx<'_>, id: &ServiceId, child: ChildKey, why: &Refusal) {
    let Some(mut rt) = cx.model[Services].runtime.get(id).cloned() else {
        return;
    };
    if rt.unread_life || rt.machine.slot.child() != Some(child) {
        return;
    }
    rt.note = Some(Words::new(why.message()));
    let prev_status = rt.machine.status();
    let busy = control_busy(cx, id);
    let facts = current_facts(cx);
    let fx = rt.machine.record_launch_failed(child, busy, facts);
    assert_eq!(rt.machine.check(), Ok(()), "service {id} invariant violated after record_launch_failed");
    commit_runtime_and_effects(cx, id, rt, prev_status, fx);
    if let Some(mut life) = cx.model[Services].lives.get(id).cloned() {
        life.last_outcome = Some(ActivityOutcome::Failed(ActivityFailed { code: why.code(), message: Some(Line::cleaned(why.message())) }));
        cx.model[Services].lives.insert(id.clone(), life);
    }
}

fn on_launch_over(cx: &mut Cx<'_>, id: &ServiceId, child: ChildKey, exit: Option<Exit>) {
    let Some(rt) = cx.model[Services].runtime.get(id).cloned() else {
        return;
    };
    if rt.unread_life || rt.machine.slot.child() != Some(child) {
        return;
    }
    // `Over(None)` on an unidentified child (`Submitted` or `Unresolved { leader: None }`) does NOT prove death
    // (e.g. `launch::settle` emits `Over(None)` when a replacement holder attaches without the old holder's child).
    if exit.is_none() && rt.machine.slot.leader().is_none() {
        if let GenerationSlot::Submitted { generation, boot, holder, child, approved_hash, approved_short } = rt.machine.slot.clone() {
            let mut updated = rt;
            let prev_status = updated.machine.status();
            updated.machine.clear_timers();
            updated.machine.slot = GenerationSlot::Unresolved { generation, boot, holder, child: Some(child), leader: None, approved_hash, approved_short };
            assert_eq!(updated.machine.check(), Ok(()));
            commit_runtime_and_effects(cx, id, updated, prev_status, Effects::NONE);
        }
        return;
    }

    launch::let_go(cx, child);
    let generation = rt.machine.active_gen();
    let now = now_ms(cx.now().mono);
    let check_daemon = rt.machine.is_live() && rt.machine.status() == Status::Starting && exit == Some(Exit::Code(0)) && now.saturating_sub(rt.machine.spawned_at) < DAEMON_MS;
    if check_daemon
        && let Some(receipt) = rt.machine.receipt.clone()
        && let Some(rec) = cx.model[Services].services.get(id)
        && !rec.spec().ports.is_empty()
        && let Some(lock) = spec::lock_path(cx.model.engine.data(), &rec.slug)
    {
        let ports = rec.spec().ports;
        let leader = rt.machine.slot.leader();
        if cx.begin(on::work(ExitPortCheckWork { lock, leader, receipt, ports }), AfterExitPortCheck { service: id.clone(), generation, exit }).is_ok() {
            return;
        }
    }
    finish_launch_over(cx, id, generation, exit, false);
}

fn finish_launch_over(cx: &mut Cx<'_>, id: &ServiceId, generation: u64, exit: Option<Exit>, port_held: bool) {
    let was_stopping = cx.model[Services].runtime.get(id).is_some_and(|rt| rt.machine.status() == Status::Stopping);
    let _ = dispatch_event(cx, id, Event::Exited { exit, port_held, generation });
    if let Some(mut life) = cx.model[Services].lives.get(id).cloned()
        && life.generation == generation
    {
        life.last_exit = exit;
        life.last_outcome = Some(outcome_of_exit(exit, was_stopping));
        cx.model[Services].lives.insert(id.clone(), life);
    }
    drive_control_and_retire(cx, id);
}

fn on_saved(cx: &mut Cx<'_>, id: &ServiceId, hash: Sha256, fresh: bool) {
    let Some(rec) = cx.model[Services].services.get(id).cloned() else {
        return;
    };
    let parsed = rec.spec();
    if fresh || cx.model[Services].runtime.get(id).is_none() {
        let boot = cx.model.engine.boot().to_owned();
        let life = cx.model[Services].lives.get(id);
        let rt = Runtime::from_record(&rec, life, false, &boot);
        cx.model[Services].runtime.insert(id.clone(), rt);
        if matches!(parsed.start, StartPolicy::Deckhand | StartPolicy::Login) && !rec.stopped_by_user {
            set_reason(cx, id, StartReason::Policy);
            let _ = dispatch_event(cx, id, Event::Start);
        }
        return;
    }
    if let Some(mut rt) = cx.model[Services].runtime.get(id).cloned() {
        if rt.unread_life {
            return;
        }
        rt.machine.restart = parsed.restart;
        rt.machine.start = parsed.start;
        rt.machine.health = parsed.health_port.is_some();
        if parsed.health_port.is_none() {
            rt.health = ServiceHealth::None;
        } else if rt.health == ServiceHealth::None {
            rt.health = ServiceHealth::Unknown;
        }
        rt.note = None;
        cx.model[Services].runtime.insert(id.clone(), rt);
    }
    set_reason(cx, id, StartReason::Replace);
    let _ = dispatch_event(cx, id, Event::Saved { hash: hash_short(&hash) });
}

fn on_file_changed(cx: &mut Cx<'_>, id: &ServiceId, changed: bool) {
    ensure_runtime(cx, id);
    let _ = dispatch_event(cx, id, Event::FileChanged { matches: !changed });
}

// ---- stepping, persisting durable state, and driving serialized effects

fn dispatch_event(cx: &mut Cx<'_>, id: &ServiceId, ev: Event) -> Result<(), Refusal> {
    let Some(mut rt) = cx.model[Services].runtime.get(id).cloned() else {
        return Ok(());
    };
    if rt.unread_life {
        return Err(Refusal::new(ErrorCode::CoreOutdated, format!("A newer Deckhand wrote service {id}'s runtime state.")));
    }
    rt.machine.shutting_down = cx.model[Services].stop_all_deadline.get(&()).is_some();
    let facts = current_facts(cx);
    let prev_status = rt.machine.status();
    let fx = rt.machine.step(ev, facts).map_err(|no| no.into_refusal(id))?;
    assert_eq!(rt.machine.check(), Ok(()), "service {id} invariant violated after {ev:?}");

    if rt.machine.health {
        match ev {
            Event::HealthOk { .. } => rt.health = ServiceHealth::Ok,
            Event::HealthFail { .. } => rt.health = ServiceHealth::Failing,
            Event::Spawned { .. } | Event::Boot { .. } | Event::HolderBack => rt.health = ServiceHealth::Unknown,
            _ if matches!(rt.machine.status(), Status::Stopped | Status::Waiting | Status::Backoff | Status::Failed) => {
                rt.health = ServiceHealth::Unknown;
            }
            _ => {}
        }
    } else {
        rt.health = ServiceHealth::None;
    }

    commit_runtime_and_effects(cx, id, rt, prev_status, fx);
    Ok(())
}

fn commit_runtime_and_effects(cx: &mut Cx<'_>, id: &ServiceId, mut rt: Runtime, prev_status: Status, fx: Effects) {
    let status = rt.machine.status();
    if status == Status::Running && prev_status != Status::Running {
        rt.note = None;
        rt.lock_note = None;
    } else if rt.note.is_none()
        && let Some(msg) = rt.machine.why.note()
    {
        rt.note = Some(Words::new(msg));
    }
    if matches!(rt.machine.slot, GenerationSlot::Vacant) {
        rt.lock_note = None;
        rt.control_retry_at = None;
    }

    let generation = rt.machine.generation;
    let machine_snapshot = rt.machine.clone();
    let health_snapshot = rt.health;
    let reason_snapshot = rt.reason;
    cx.model[Services].runtime.insert(id.clone(), rt);

    persist_durable(cx, id, &machine_snapshot, health_snapshot, reason_snapshot, prev_status);

    if fx.contains(Effects::SPAWN) {
        queue_pre_spawn(cx, id, generation);
    }
    if fx.contains(Effects::TERM) || fx.contains(Effects::KILL) || fx.contains(Effects::CLEANUP) {
        drive_control_and_retire(cx, id);
    }
    if fx.contains(Effects::PROBE) {
        queue_probe(cx, id, generation);
    }
    if fx.contains(Effects::BELL) {
        ring_bell(cx, id, machine_snapshot.why);
    }
    if fx.contains(Effects::REMOVE) {
        cx.end(&(), |step: &AfterDeleteStop| step.service == *id);
    }
    check_stop_all_complete(cx);
}

fn persist_durable(cx: &mut Cx<'_>, id: &ServiceId, m: &Machine, health: ServiceHealth, reason: StartReason, prev_status: Status) {
    let Some(mut rec) = cx.model[Services].services.get(id).cloned() else {
        return;
    };
    if rec.stopped_by_user != m.stopped_by_user || rec.restarts != m.restarts {
        rec.stopped_by_user = m.stopped_by_user;
        rec.restarts = m.restarts;
        cx.model[Services].services.insert(id.clone(), rec.clone());
    }
    let boot = cx.model.engine.boot();
    let prev = cx.model[Services].lives.get(id);
    let life = Life::from_machine(prev, &rec, m, (health, reason, prev_status), boot, cx.now().wall);
    cx.model[Services].lives.insert(id.clone(), life);
}

// ---- ONE serialized generation-bound control worker + sole retirement gate driver

fn control_busy(cx: &Cx<'_>, id: &ServiceId) -> bool {
    cx.is_at_work(|s: &AfterControl| s.service == *id) || cx.is_queued(|s: &AfterControl| s.service == *id)
}

/// Drives the single serialized control slot and sole retirement gate (`try_retire`) for `id`.
/// - Never starts a second overlapping control worker while one is queued OR executing (`cx.is_at_work`!).
/// - Never signals an unidentified `Submitted` or `Unresolved { leader: None }` child!
/// - Retains cleanup obligations across `QueueFull` / timeout via `control_retry_at` (even for `restart = "never"`).
fn drive_control_and_retire(cx: &mut Cx<'_>, id: &ServiceId) {
    let Some(mut rt) = cx.model[Services].runtime.get(id).cloned() else {
        return;
    };
    if rt.unread_life {
        return;
    }
    let busy = control_busy(cx, id);
    let now = now_ms(cx.now().mono);

    let Some(receipt) = rt.machine.receipt.clone() else {
        // Never infer permission from an old, unreceipted life.
        return;
    };
    let next_op = match &rt.machine.slot {
        GenerationSlot::Draining { generation, leader, proven_gone: true, .. } => Some((*generation, ControlKind::Retire, *leader)),
        GenerationSlot::Unresolved { generation, leader: Some(leader), .. } => Some((*generation, ControlKind::Inspect, Some(*leader))),
        GenerationSlot::Draining { generation, leader, control_owed: true, needs_inspect, want_kill, leader_live, .. } => {
            if *leader_live && leader.is_none() {
                // Never signal a live generation whose leader PID is unknown!
                None
            } else if leader.is_none() {
                // Only a settled gate can supply an identity or prove that exec was fenced.
                Some((*generation, ControlKind::Kill, None))
            } else if *needs_inspect && !*want_kill {
                Some((*generation, ControlKind::Inspect, *leader))
            } else if *want_kill {
                Some((*generation, ControlKind::Kill, *leader))
            } else {
                Some((*generation, ControlKind::Term, *leader))
            }
        }
        _ => None,
    };

    let Some((generation, kind, leader)) = next_op else {
        check_stop_all_complete(cx);
        return;
    };

    if busy || (kind == ControlKind::Retire && (cx.is_at_work(|s: &AfterExitPortCheck| s.service == *id) || cx.is_queued(|s: &AfterExitPortCheck| s.service == *id))) {
        // Control worker already queued or executing (including timed-out): retain obligation and retry once free.
        rt.control_retry_at = Some(now.saturating_add(CLEANUP_RETRY_MS));
        cx.model[Services].runtime.insert(id.clone(), rt);
        return;
    }

    let Some(rec) = cx.model[Services].services.get(id) else {
        return;
    };
    let Some(lock) = spec::lock_path(cx.model.engine.data(), &rec.slug) else {
        return;
    };
    let step = AfterControl { service: id.clone(), generation, kind, leader, child: receipt.child };
    let began = match kind {
        ControlKind::Inspect => cx.begin(on::work(InspectWork { lock, leader, receipt }), step),
        _ => {
            let action = match kind {
                ControlKind::Retire => {
                    // Persist the absence proof before unlinking, so a crash mid-retirement can resume.
                    cx.lasts();
                    ServiceControl::Retire
                }
                ControlKind::Term => ServiceControl::Signal(ServiceSignal::Term),
                ControlKind::Kill if leader.is_none() || cx.model[Terminals].holder().is_some_and(|h| h != receipt.holder) => ServiceControl::Recover,
                ControlKind::Kill => ServiceControl::Signal(ServiceSignal::Kill),
                ControlKind::Inspect => unreachable!(),
            };
            cx.begin(on::work(SignalWork { lock, leader, receipt, action }), step)
        }
    };
    if began.is_ok() {
        // Clear `needs_inspect` once admitted; keep `control_owed` until proof arrives!
        let mut persist = false;
        if let GenerationSlot::Draining { needs_inspect, .. } = &mut rt.machine.slot
            && kind == ControlKind::Inspect
            && *needs_inspect
        {
            *needs_inspect = false;
            persist = true;
        }
        rt.control_retry_at = None;
        let snapshot = rt.machine.clone();
        let health = rt.health;
        let reason = rt.reason;
        let status = rt.machine.status();
        cx.model[Services].runtime.insert(id.clone(), rt);
        if persist {
            persist_durable(cx, id, &snapshot, health, reason, status);
        }
    } else {
        // `QueueFull`: retain cleanup/control obligation and retry in 1 s (even for `restart = "never"`!).
        rt.control_retry_at = Some(now.saturating_add(CLEANUP_RETRY_MS));
        cx.model[Services].runtime.insert(id.clone(), rt);
    }
}

#[derive(Debug, Clone, PartialEq)]
struct AfterControl {
    child: ChildKey,
    service: ServiceId,
    generation: u64,
    kind: ControlKind,
    leader: Option<ProcessId>,
}

impl Step for AfterControl {
    type Came = ServiceProcess;
    type Reply = Done;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<ServiceProcess, Refusal>) -> Outcome<Done> {
        let Some(mut rt) = cx.model[Services].runtime.get(&self.service).cloned() else {
            check_stop_all_complete(cx);
            return Ok(Done {}.into());
        };
        if !self.still(cx) {
            check_stop_all_complete(cx);
            return Ok(Done {}.into());
        }
        let now = now_ms(cx.now().mono);
        // Remember: if this step timed out at `AT_MOST`, the underlying worker thread may STILL be running
        // (`cx.is_at_work` is true). NEVER retire or overlap while `control_busy` is true!
        let busy = control_busy(cx, &self.service);
        let Ok(proc_state) = came else {
            rt.control_retry_at = Some(now.saturating_add(CLEANUP_RETRY_MS));
            cx.model[Services].runtime.insert(self.service, rt);
            check_stop_all_complete(cx);
            return Ok(Done {}.into());
        };
        if self.kind == ControlKind::Retire {
            if proc_state.may_run() || busy {
                rt.control_retry_at = Some(now.saturating_add(CLEANUP_RETRY_MS));
                cx.model[Services].runtime.insert(self.service, rt);
            } else {
                let prev_status = rt.machine.status();
                rt.machine.receipt = None;
                let fx = rt.machine.try_retire(false, current_facts(cx));
                commit_runtime_and_effects(cx, &self.service, rt, prev_status, fx);
            }
            return Ok(Done {}.into());
        }
        let outcome = if !proc_state.may_run() {
            ControlOutcome::Gone
        } else if proc_state.leader_alive || proc_state.inherited {
            ControlOutcome::LeaderLiveOrUncertain
        } else {
            ControlOutcome::UnverifiedLockHeld
        };
        if outcome != ControlOutcome::Gone {
            if let Some(held) = proc_state.held_by {
                rt.lock_note = Some(Words::new(&held));
            }
            let prev_status = rt.machine.status();
            rt.machine.shutting_down = cx.model[Services].stop_all_deadline.get(&()).is_some();
            let (fx, release_child) = rt.machine.record_control_result(self.generation, self.kind, self.leader, outcome, busy, current_facts(cx));
            assert_eq!(rt.machine.check(), Ok(()), "service {} invariant violated after AfterControl", self.service);
            let immediate_inspect = matches!(rt.machine.slot, GenerationSlot::Draining { needs_inspect: true, .. }) && self.kind == ControlKind::Term;
            let retry_cleanup = matches!(rt.machine.slot, GenerationSlot::Draining { stopping: false, control_owed: true, .. });
            let fenced_delete = rt.machine.desired == DesiredAction::Delete && matches!(rt.machine.slot, GenerationSlot::Unresolved { .. });
            if retry_cleanup || (busy && matches!(rt.machine.slot, GenerationSlot::Draining { .. })) {
                rt.control_retry_at = Some(now.saturating_add(CLEANUP_RETRY_MS));
            }
            if let Some(child) = release_child
                && cx.model[Launches].get(child).is_some()
            {
                launch::let_go(cx, child);
            }
            commit_runtime_and_effects(cx, &self.service, rt, prev_status, fx);
            if fenced_delete {
                cx.end(&(), |step: &AfterDeleteStop| step.service == self.service);
            }
            if immediate_inspect && !busy {
                drive_control_and_retire(cx, &self.service);
            }
            return Ok(Done {}.into());
        }
        rt.lock_note = None;
        let prev_status = rt.machine.status();
        rt.machine.shutting_down = cx.model[Services].stop_all_deadline.get(&()).is_some();
        let (fx, release_child) = rt.machine.record_control_result(self.generation, self.kind, self.leader, ControlOutcome::Gone, busy, current_facts(cx));
        assert_eq!(rt.machine.check(), Ok(()), "service {} invariant violated after AfterControl", self.service);
        if busy && matches!(rt.machine.slot, GenerationSlot::Draining { .. }) {
            rt.control_retry_at = Some(now.saturating_add(CLEANUP_RETRY_MS));
        }
        if let Some(child) = release_child
            && cx.model[Launches].get(child).is_some()
        {
            launch::let_go(cx, child);
        }
        commit_runtime_and_effects(cx, &self.service, rt, prev_status, fx);
        Ok(Done {}.into())
    }
}

impl Unasked for AfterControl {
    /// Admission gate only (`engine/mod.rs:619-630`): drops stale queued control jobs before they start.
    /// Already-executing workers are fenced by `Cx::is_at_work` in `try_retire` and `drive_control_and_retire`.
    fn still(&self, cx: &Cx<'_>) -> bool {
        let Some(rt) = cx.model[Services].runtime.get(&self.service) else {
            return false;
        };
        if rt.unread_life || rt.machine.slot.generation() != Some(self.generation) || rt.machine.receipt.as_ref().map(|r| r.child) != Some(self.child) {
            return false;
        }
        match (&rt.machine.slot, self.kind) {
            (GenerationSlot::Draining { proven_gone: true, .. }, ControlKind::Retire) => true,
            (_, ControlKind::Retire) => false,
            (GenerationSlot::Unresolved { leader: Some(l), .. }, ControlKind::Inspect) => Some(*l) == self.leader,
            (GenerationSlot::Draining { leader, proven_never_ran: false, proven_gone: false, .. }, _) => *leader == self.leader,
            _ => false,
        }
    }
}

// ---- pre-spawn, probe, and early-exit port check workers

fn queue_pre_spawn(cx: &mut Cx<'_>, id: &ServiceId, generation: u64) {
    let Some(rec) = cx.model[Services].services.get(id).cloned() else {
        return;
    };
    let parsed = rec.spec();
    let Some(home) = cx.model.engine.home().cloned() else {
        let _ = dispatch_event(cx, id, Event::SpawnFailed { matches: true, generation });
        return;
    };
    let cwd = match spec::resolve_cwd(&home, &home, parsed.cwd.as_deref()) {
        Ok(dir) => dir,
        Err(_) => {
            let _ = dispatch_event(cx, id, Event::SpawnFailed { matches: true, generation });
            return;
        }
    };
    let data = cx.model.engine.data().clone();
    let Some(lock) = spec::lock_path(&data, &rec.slug) else {
        let _ = dispatch_event(cx, id, Event::SpawnFailed { matches: true, generation });
        return;
    };
    if let Some(mut rt) = cx.model[Services].runtime.get(id).cloned()
        && let GenerationSlot::Preparing { approved_hash, .. } = &mut rt.machine.slot
    {
        *approved_hash = Some(rec.approved.hash());
        cx.model[Services].runtime.insert(id.clone(), rt);
    }
    let work = PreSpawnWork {
        generation,
        nonce: format!("{}{}", cx.nonce(), cx.nonce()),
        data,
        slug: rec.slug,
        owner: rec.owner,
        approved_program: rec.approved.program().clone(),
        approved_hash: rec.approved.hash(),
        cwd,
        ports: parsed.ports,
        lock,
    };
    if cx.begin(on::work(work), AfterPreSpawn { service: id.clone(), generation, expected_hash: rec.approved.hash() }).is_err() {
        // Worker queue refused (`QueueFull`): back off cleanly for 1 s without burning crash-loop budget.
        if let Some(mut rt) = cx.model[Services].runtime.get(id).cloned()
            && matches!(rt.machine.slot, GenerationSlot::Preparing { generation: g, .. } if g == generation)
        {
            rt.machine.slot = GenerationSlot::Vacant;
            rt.machine.clear_timers();
            rt.machine.backoff_at = Some(now_ms(cx.now().mono).saturating_add(CLEANUP_RETRY_MS));
            assert_eq!(rt.machine.check(), Ok(()));
            cx.model[Services].runtime.insert(id.clone(), rt);
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct AfterPreSpawn {
    service: ServiceId,
    generation: u64,
    expected_hash: Sha256,
}

impl Step for AfterPreSpawn {
    type Came = PreSpawn;
    type Reply = Done;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<PreSpawn, Refusal>) -> Outcome<Done> {
        let Some(rt) = cx.model[Services].runtime.get(&self.service).cloned() else {
            return Ok(Done {}.into());
        };
        if rt.unread_life || !matches!(rt.machine.slot, GenerationSlot::Preparing { generation: g, .. } if g == self.generation) {
            return Ok(Done {}.into());
        }
        if cx.model[Services].stop_all_deadline.get(&()).is_some() {
            return Ok(Done {}.into());
        }
        let Some(rec) = cx.model[Services].services.get(&self.service).cloned() else {
            return Ok(Done {}.into());
        };
        if rec.approved.hash() != self.expected_hash {
            return Ok(Done {}.into());
        }
        let outcome = match came {
            Ok(outcome) => outcome,
            Err(why) => PreSpawn::Error(Words::new(why.message())),
        };
        let parsed = rec.spec();
        let secrets = Secrets::from_pass_env(cx.model, &parsed.pass_env);
        match outcome {
            PreSpawn::Changed(read) => {
                approve::record_disk_look(cx, &self.service, read);
                let _ = dispatch_event(cx, &self.service, Event::SpawnFailed { matches: false, generation: self.generation });
            }
            PreSpawn::PortBusy { port, owner } => {
                let note = spec::port_busy_note(port, owner.as_ref(), &secrets);
                set_note(cx, &self.service, Some(note));
                let _ = dispatch_event(cx, &self.service, Event::PortBusy { generation: self.generation });
            }
            PreSpawn::LockHeld(held_by) => {
                let note = held_by.unwrap_or_else(|| "an earlier instance still runs (it holds its run lock)".into());
                set_lock_note(cx, &self.service, Some(Words::new(&secrets.hide(&note))));
                let _ = dispatch_event(cx, &self.service, Event::SpawnFailed { matches: true, generation: self.generation });
            }
            PreSpawn::Error(msg) => {
                set_note(cx, &self.service, Some(Words::new(&secrets.hide(msg.told()))));
                let _ = dispatch_event(cx, &self.service, Event::SpawnFailed { matches: true, generation: self.generation });
            }
            PreSpawn::Ready(attempt) => {
                if !supports_receipts(cx.model) {
                    let _ = dispatch_event(cx, &self.service, Event::HolderAway);
                    return Ok(Done {}.into());
                }
                let Some(home) = cx.model.engine.home().cloned() else {
                    let _ = dispatch_event(cx, &self.service, Event::SpawnFailed { matches: true, generation: self.generation });
                    return Ok(Done {}.into());
                };
                let folder = match spec::resolve_cwd(&home, &home, parsed.cwd.as_deref()) {
                    Ok(dir) => dir,
                    Err(why) => {
                        set_note(cx, &self.service, Some(Words::new(&secrets.hide(why.message()))));
                        let _ = dispatch_event(cx, &self.service, Event::SpawnFailed { matches: true, generation: self.generation });
                        return Ok(Done {}.into());
                    }
                };
                let data = cx.model.engine.data().clone();
                let (Some(log), Some(run_lock)) = (spec::log_path(&data, &rec.slug), spec::lock_path(&data, &rec.slug)) else {
                    let _ = dispatch_event(cx, &self.service, Event::SpawnFailed { matches: true, generation: self.generation });
                    return Ok(Done {}.into());
                };
                let (program, args) = spec::launch_argv(&parsed.command, rec.approved.program());
                let env = spec::launch_env(&parsed, launch::users_have(cx.model, "PATH"));
                let spec_short: String = rec.approved.hash().to_string().chars().take(12).collect();
                let plan = LaunchPlan {
                    spec: LaunchSpec { program, args, folder, env },
                    role: Role::ReceiptedService(HolderService { log: log.told().as_str().to_owned(), run_lock: run_lock.told().as_str().to_owned(), spec: spec_short }, attempt.clone()),
                    placement: rec.placement,
                    speaks: None,
                };
                match launch::start(cx, LaunchOwner::Service(self.service.clone()), plan) {
                    Ok(child) => {
                        // Persist `Submitted` slot (child + holder + boot + approved_hash) in this exact commit unit BEFORE the holder sees Spawn!
                        let holder = cx.model[Terminals].holder();
                        let boot = cx.model.engine.boot().to_owned();
                        let now = now_ms(cx.now().mono);
                        let mut updated = rt;
                        let prev_status = updated.machine.status();
                        updated.note = None;
                        updated.lock_note = None;
                        if updated.machine.health {
                            updated.health = ServiceHealth::Unknown;
                        }
                        let ok = updated.machine.record_submitted(self.generation, boot, holder, child, rec.approved.hash(), now);
                        assert!(ok, "Preparing slot must accept Submitted");
                        updated.machine.receipt = Some(ServiceReceipt { attempt, child, holder: holder.expect("launch requires an attachment") });
                        assert_eq!(updated.machine.check(), Ok(()));
                        commit_runtime_and_effects(cx, &self.service, updated, prev_status, Effects::NONE);
                        cx.lasts();
                    }
                    Err(why) if why.code() == ErrorCode::NotNow => {
                        // Holder detached or backpressured between PreSpawn and launch::start: wait cleanly without burning crash-loop budget.
                        if let Some(mut cur) = cx.model[Services].runtime.get(&self.service).cloned() {
                            let prev_status = cur.machine.status();
                            cur.machine.slot = GenerationSlot::Vacant;
                            cur.machine.clear_timers();
                            cur.machine.desired = DesiredAction::Start;
                            cur.waiting_retry = true;
                            assert_eq!(cur.machine.check(), Ok(()));
                            commit_runtime_and_effects(cx, &self.service, cur, prev_status, Effects::NONE);
                        }
                    }
                    Err(why) => {
                        set_note(cx, &self.service, Some(Words::new(&secrets.hide(why.message()))));
                        let _ = dispatch_event(cx, &self.service, Event::SpawnFailed { matches: true, generation: self.generation });
                    }
                }
            }
        }
        Ok(Done {}.into())
    }
}

impl Unasked for AfterPreSpawn {
    fn still(&self, cx: &Cx<'_>) -> bool {
        if cx.model[Services].stop_all_deadline.get(&()).is_some() {
            return false;
        }
        let Some(rt) = cx.model[Services].runtime.get(&self.service) else {
            return false;
        };
        let Some(rec) = cx.model[Services].services.get(&self.service) else {
            return false;
        };
        !rt.unread_life && matches!(rt.machine.slot, GenerationSlot::Preparing { generation: g, .. } if g == self.generation) && rec.approved.hash() == self.expected_hash
    }
}

fn queue_probe(cx: &mut Cx<'_>, id: &ServiceId, generation: u64) {
    let Some(rec) = cx.model[Services].services.get(id) else {
        return;
    };
    let Some(port) = rec.spec().health_port else {
        return;
    };
    let Some(mut rt) = cx.model[Services].runtime.get(id).cloned() else {
        return;
    };
    if rt.probe_in_flight {
        return;
    }
    let timeout = if rt.machine.status() == Status::Starting { PROBE_STARTING_TIMEOUT } else { PROBE_RUNNING_TIMEOUT };
    if cx.begin(on::work(HealthProbeWork { port, timeout }), AfterProbe { service: id.clone(), generation }).is_ok() {
        rt.probe_in_flight = true;
    } else {
        // Network pool refused (`QueueFull`): keep `probe_in_flight = false` and retry promptly instead of stranding probes.
        rt.machine.health_at = Some(now_ms(cx.now().mono).saturating_add(PROBE_STARTING_MS));
    }
    cx.model[Services].runtime.insert(id.clone(), rt);
}

#[derive(Debug, Clone, PartialEq)]
struct AfterProbe {
    service: ServiceId,
    generation: u64,
}

impl Step for AfterProbe {
    type Came = ProbeResult;
    type Reply = Done;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<ProbeResult, Refusal>) -> Outcome<Done> {
        let Some(mut rt) = cx.model[Services].runtime.get(&self.service).cloned() else {
            return Ok(Done {}.into());
        };
        rt.probe_in_flight = false;
        if rt.unread_life || !matches!(rt.machine.slot, GenerationSlot::Running { generation: g, .. } if g == self.generation) {
            cx.model[Services].runtime.insert(self.service, rt);
            return Ok(Done {}.into());
        }
        let res = came.unwrap_or(ProbeResult { ok: false, every_interface: false });
        rt.every_interface = res.every_interface;
        cx.model[Services].runtime.insert(self.service.clone(), rt);
        let ev = if res.ok { Event::HealthOk { generation: self.generation } } else { Event::HealthFail { generation: self.generation } };
        let _ = dispatch_event(cx, &self.service, ev);
        Ok(Done {}.into())
    }
}
impl Unasked for AfterProbe {}

#[derive(Debug, Clone, PartialEq)]
struct AfterExitPortCheck {
    service: ServiceId,
    generation: u64,
    exit: Option<Exit>,
}

impl Step for AfterExitPortCheck {
    type Came = bool;
    type Reply = Done;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<bool, Refusal>) -> Outcome<Done> {
        let port_held = came.unwrap_or(false);
        finish_launch_over(cx, &self.service, self.generation, self.exit, port_held);
        Ok(Done {}.into())
    }
}
impl Unasked for AfterExitPortCheck {}

// ---- helpers

fn lookup_writable<'a>(model: &'a Model, id: &ServiceId) -> Result<&'a Record, Refusal> {
    if matches!(model[Services].lives.find(id), Some(Err(Unread))) {
        return Err(Refusal::new(ErrorCode::CoreOutdated, format!("A newer Deckhand wrote service {id}'s runtime state.")));
    }
    if model[Services].saving.get(id).is_some() {
        return Err(Refusal::new(ErrorCode::Busy, format!("Service {id} is currently being saved. Try again.")));
    }
    lookup(model, id)?.ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("There is no service {id}.")))
}

fn ensure_runtime(cx: &mut Cx<'_>, id: &ServiceId) {
    if cx.model[Services].runtime.get(id).is_some() {
        return;
    }
    let Some(rec) = cx.model[Services].services.get(id).cloned() else {
        return;
    };
    let changed = cx.model[Services].observed.get(id).is_some_and(|o| o.changed);
    let boot = cx.model.engine.boot().to_owned();
    let rt = match cx.model[Services].lives.find(id) {
        Some(Err(Unread)) => Runtime::unread(&rec),
        Some(Ok(life)) => Runtime::from_record(&rec, Some(life), changed, &boot),
        None => Runtime::from_record(&rec, None, changed, &boot),
    };
    cx.model[Services].runtime.insert(id.clone(), rt);
}

fn now_ms(mono: Moment) -> u64 {
    mono.0 / 1_000_000
}

fn ms_to_moment(ms: u64) -> Moment {
    Moment(ms.saturating_mul(1_000_000))
}

fn supports_receipts(model: &Model) -> bool {
    model[Terminals].holder_revision().is_some_and(|revision| revision >= SERVICE_RECEIPT_REVISION)
}

fn current_facts(cx: &Cx<'_>) -> Facts {
    let holder = if supports_receipts(cx.model) { HolderState::Attached } else { HolderState::None };
    Facts { now: now_ms(cx.now().mono), holder, env_ready: env_is_ready(cx.model) }
}

fn env_is_ready(model: &Model) -> bool {
    launch::users_have(model, "PATH").is_some() || launch::users_have(model, "HOME").is_some()
}

fn set_reason(cx: &mut Cx<'_>, id: &ServiceId, reason: StartReason) {
    if let Some(mut rt) = cx.model[Services].runtime.get(id).cloned() {
        rt.reason = reason;
        cx.model[Services].runtime.insert(id.clone(), rt);
    }
}

fn set_note(cx: &mut Cx<'_>, id: &ServiceId, note: Option<Words>) {
    if let Some(mut rt) = cx.model[Services].runtime.get(id).cloned() {
        rt.note = note;
        cx.model[Services].runtime.insert(id.clone(), rt);
    }
}

fn set_lock_note(cx: &mut Cx<'_>, id: &ServiceId, note: Option<Words>) {
    if let Some(mut rt) = cx.model[Services].runtime.get(id).cloned() {
        rt.lock_note = note;
        cx.model[Services].runtime.insert(id.clone(), rt);
    }
}

fn state_reply(model: &Model, id: &ServiceId) -> ServiceStateReply {
    let changed = model[Services].observed.get(id).is_some_and(|o| o.changed);
    let status = model[Services].runtime.get(id).map_or(Status::Stopped, |rt| rt.machine.status()).as_wire(changed);
    ServiceStateReply { service: id.clone(), status }
}

fn default_health() -> ServiceHealth {
    ServiceHealth::None
}

fn outcome_of_exit(exit: Option<Exit>, was_stopping: bool) -> ActivityOutcome {
    if was_stopping {
        return ActivityOutcome::Stopped(ActivityStopped { by: None, why: None });
    }
    match exit {
        Some(Exit::Code(0)) => ActivityOutcome::Done(Succeeded { warnings: Vec::new() }),
        Some(other) => ActivityOutcome::Failed(ActivityFailed { code: ErrorCode::ProgramFailed, message: Some(Line::cleaned(&other.to_string())) }),
        None => ActivityOutcome::Lost(Lost {}),
    }
}

fn ring_bell(cx: &mut Cx<'_>, id: &ServiceId, why: Why) {
    let Some(rec) = cx.model[Services].services.get(id) else {
        return;
    };
    let parsed = rec.spec();
    let secrets = Secrets::from_pass_env(cx.model, &parsed.pass_env);
    let name = secrets.line(parsed.name.as_str());
    let detail = why.note().unwrap_or("failed");
    let title = secrets.hide(&format!("{}: {detail}", name.as_str()));
    let mut notice = Notice::new(NoticeKind::Service, &title);
    notice.service = Some(id.clone());
    activity::ring(cx, notice);
}
