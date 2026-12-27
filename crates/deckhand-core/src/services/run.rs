//! Managed services supervisor: pure state machine, one durable `Life` record per service life,
//! command handlers (`service.start`, `service.stop`, `service.restart`, `service.delete`),
//! holder/launch reconciliation, timers, health probes, and `StopAll`.

use std::{collections::BTreeMap, time::Duration};

use deckhand_holder_wire::{
    ChildKey, Instance, Moment,
    launch::{Kind, Role, Service as HolderService},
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
        io::{ProcessId, ServiceProcess, ServiceSignal},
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

/// Supervision status of a single service (maps to `ServiceStatus` in views).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

/// Boot reconciliation claim for a previously recorded live instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Claim {
    None,
    Claimed,
    Away,
    Dead,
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
    /// Hard 12-second `StopAll` budget expired: stop looping `KILL` for inaccessible survivors while keeping durable tracking.
    StopAllTimeout,
    /// User/plugin approved a spec with compact digest `hash`.
    Saved {
        hash: u64,
    },
    /// Disk check observed whether `service.toml` matches the approved hash.
    FileChanged {
        matches: bool,
    },
    /// Core boot reconciliation against the holder and `run.lock`.
    Boot {
        claim: Claim,
    },
    /// Pre-spawn + `launch::start` succeeded for `generation` with approved `hash`.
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
    /// Previous instance's group and `run.lock` are proven gone for `generation`.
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
    /// Holder link broke or stopped answering (in doubt: `Away`).
    HolderAway,
    /// Holder died or every process of the away instance is proven gone.
    HolderGone,
    /// Same holder reattached and confirmed the child still lives.
    HolderBack,
}

/// Side effects requested by `Machine::step` for the runtime to perform.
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

/// Pure, copyable supervisor state machine for one managed service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Machine {
    pub status: Status,
    pub intent: StopIntent,
    pub why: Why,
    pub stopped_by_user: bool,
    pub changed: bool,
    pub deleted: bool,
    /// Persists delete intent across `Away` or crash until the instance is proven gone.
    pub pending_delete: bool,
    /// Persists an in-progress restart/recover intent across crash or `Away` until reclaimed or superseded.
    pub pending_restart: bool,
    pub restart: RestartPolicy,
    pub start: StartPolicy,
    pub health: bool,
    pub approved: u64,
    /// An instance was spawned and its leader is not yet known to have exited.
    pub live: bool,
    /// Pre-spawn verification / `launch::start` is in flight for `generation` (never concurrent with `live` or `prev`).
    pub spawning: bool,
    /// Approved hash running in the current live instance.
    pub inst_hash: u64,
    /// An earlier instance's group or `run.lock` is not yet proven empty: blocks any new spawn.
    pub prev: bool,
    /// Monotonic generation incremented on every spawn attempt (rejects stale exits/probes/cleanups).
    pub generation: u64,
    /// Generation of the previous group awaiting `GroupGone`.
    pub prev_gen: u64,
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
            status: Status::Stopped,
            intent: StopIntent::None,
            why: Why::None,
            stopped_by_user: false,
            changed: false,
            deleted: false,
            pending_delete: false,
            pending_restart: false,
            restart,
            start,
            health,
            approved,
            live: false,
            spawning: false,
            inst_hash: 0,
            prev: false,
            generation: 0,
            prev_gen: 0,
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

    /// Pure transition function (plan §3.11). Returns side effects to perform or a typed refusal.
    pub fn step(&mut self, ev: Event, f: Facts) -> Result<Effects, StepRefusal> {
        let now = f.now;
        let mut fx = Effects::NONE;
        match ev {
            Event::Start | Event::Restart => {
                if self.deleted || self.pending_delete || (self.status == Status::Stopping && self.intent == StopIntent::Delete) {
                    return Err(StepRefusal::Deleting);
                }
                if self.status == Status::Away {
                    return Err(StepRefusal::Away);
                }
                if self.changed {
                    return Err(StepRefusal::Changed);
                }
                self.stopped_by_user = false;
                match self.status {
                    Status::Starting | Status::Running | Status::Unhealthy => {
                        if matches!(ev, Event::Restart) {
                            if self.spawning {
                                // Restart while pre-spawn is still in flight: bump generation and start fresh.
                                self.spawning = false;
                                self.again = true;
                                self.status = Status::Stopped;
                                fx = fx.union(self.try_start(f));
                            } else {
                                self.again = true;
                                fx = fx.union(self.stop_begin(StopIntent::Restart, now, Why::None));
                            }
                        }
                    }
                    Status::Stopping => {
                        if matches!(self.intent, StopIntent::Stop | StopIntent::Recover) {
                            self.intent = if self.live && self.inst_hash != self.approved { StopIntent::Replace } else { StopIntent::Restart };
                        }
                    }
                    Status::Failed | Status::Stopped | Status::Backoff | Status::Waiting => {
                        if self.status == Status::Failed {
                            self.fails = [0; LOOP_FAILS];
                            self.fail_count = 0;
                            self.backoff_n = 0;
                        }
                        self.why = Why::None;
                        fx = fx.union(self.try_start(f));
                    }
                    Status::Away => unreachable!("checked above"),
                }
            }
            Event::Stop | Event::StopAll => {
                self.pending_restart = false;
                if matches!(ev, Event::Stop) {
                    self.stopped_by_user = true;
                }
                if self.spawning {
                    // Cancel pre-spawn before anything starts by advancing generation.
                    self.generation = self.generation.wrapping_add(1);
                    self.spawning = false;
                }
                if self.status == Status::Stopping {
                    if self.intent != StopIntent::Delete {
                        self.intent = StopIntent::Stop;
                    }
                } else if self.live {
                    fx = fx.union(self.stop_begin(StopIntent::Stop, now, Why::None));
                } else {
                    self.settle(Status::Stopped);
                    if self.prev {
                        fx = fx.union(Effects::CLEANUP);
                    }
                }
            }
            Event::StopAllTimeout => {
                self.pending_restart = false;
                if self.status == Status::Stopping {
                    if self.live {
                        // Survivor still lives after the 12 s budget: stop looping KILL but keep `live` tracked.
                        self.settle(Status::Away);
                    } else {
                        // Leader gone but lock still held by an inaccessible external holder: keep `prev` tracked.
                        self.settle(Status::Stopped);
                    }
                }
            }
            Event::Delete => {
                self.pending_delete = true;
                self.pending_restart = false;
                if self.spawning {
                    self.generation = self.generation.wrapping_add(1);
                    self.spawning = false;
                }
                if self.live || self.status == Status::Stopping {
                    if self.status == Status::Stopping {
                        self.intent = StopIntent::Delete;
                    } else {
                        fx = fx.union(self.stop_begin(StopIntent::Delete, now, Why::None));
                    }
                } else if self.prev {
                    fx = fx.union(self.stop_begin(StopIntent::Delete, now, Why::None)).union(Effects::CLEANUP);
                } else {
                    self.settle(Status::Stopped);
                    self.deleted = true;
                    fx = fx.union(Effects::REMOVE);
                }
            }
            Event::Saved { hash } => {
                self.approved = hash;
                self.changed = false;
                self.fails = [0; LOOP_FAILS];
                self.fail_count = 0;
                self.backoff_n = 0;
                if self.status == Status::Failed {
                    self.settle(Status::Stopped);
                }
                if self.spawning {
                    // Re-run pre-spawn with the newly approved hash.
                    self.spawning = false;
                    self.status = Status::Stopped;
                    fx = fx.union(self.try_start(f));
                } else if self.live && self.inst_hash != self.approved {
                    match self.status {
                        Status::Stopping => {
                            if !matches!(self.intent, StopIntent::Stop | StopIntent::Delete) {
                                self.intent = StopIntent::Replace;
                            }
                        }
                        Status::Away => {}
                        Status::Stopped | Status::Waiting | Status::Starting | Status::Running | Status::Unhealthy | Status::Backoff | Status::Failed => {
                            fx = fx.union(self.stop_begin(StopIntent::Replace, now, Why::None));
                        }
                    }
                }
            }
            Event::FileChanged { matches } => {
                self.changed = !matches;
            }
            Event::Boot { claim } => {
                let want_start = self.status == Status::Waiting;
                self.backoff_at = None;
                self.start_deadline = None;
                self.kill_at = None;
                self.health_at = None;
                self.spawning = false;
                self.intent = StopIntent::None;
                self.why = Why::None;
                self.health_fails = 0;
                self.fails = [0; LOOP_FAILS];
                self.fail_count = 0;
                self.backoff_n = 0;
                match claim {
                    Claim::Claimed => {
                        self.live = true;
                        fx = fx.union(self.back(now));
                    }
                    Claim::Away => {
                        self.live = true;
                        self.status = Status::Away;
                    }
                    Claim::Dead => {
                        self.live = false;
                        self.prev = true;
                        self.prev_gen = self.generation;
                        let resume_start = (want_start || self.pending_restart) && !self.stopped_by_user;
                        self.pending_restart = false;
                        if self.pending_delete {
                            fx = fx.union(self.stop_begin(StopIntent::Delete, now, Why::None)).union(Effects::CLEANUP);
                        } else if resume_start {
                            fx = fx.union(self.try_start(f));
                        } else {
                            fx = fx.union(self.policy(f));
                        }
                    }
                    Claim::None => {
                        self.live = false;
                        let resume_start = (want_start || self.pending_restart) && !self.stopped_by_user;
                        self.pending_restart = false;
                        if self.pending_delete {
                            if self.prev {
                                fx = fx.union(self.stop_begin(StopIntent::Delete, now, Why::None)).union(Effects::CLEANUP);
                            } else {
                                self.settle(Status::Stopped);
                                self.deleted = true;
                                fx = fx.union(Effects::REMOVE);
                            }
                        } else if resume_start {
                            fx = fx.union(self.try_start(f));
                        } else {
                            fx = fx.union(self.policy(f));
                        }
                    }
                }
            }
            Event::Spawned { hash, generation } => {
                if !self.spawning || generation != self.generation {
                    return Ok(Effects::NONE);
                }
                self.pending_restart = false;
                self.spawning = false;
                self.live = true;
                self.inst_hash = hash;
                if self.again {
                    self.restarts = self.restarts.saturating_add(1);
                }
                self.again = false;
                self.status = Status::Starting;
                self.why = Why::None;
                self.spawned_at = now;
                self.start_deadline = Some(now.saturating_add(START_TIMEOUT_MS));
                self.health_at = Some(now.saturating_add(if self.health { PROBE_STARTING_MS } else { ALIVE_MS }));
                self.backoff_at = None;
                self.kill_at = None;
                self.health_fails = 0;
            }
            Event::SpawnFailed { matches, generation } => {
                if (!self.spawning && !self.live) || generation != self.generation {
                    return Ok(Effects::NONE);
                }
                self.spawning = false;
                self.live = false;
                if !matches {
                    self.changed = true;
                    self.settle(Status::Stopped);
                    self.why = Why::Changed;
                } else {
                    fx = fx.union(self.fail(Why::StartError, now));
                }
            }
            Event::PortBusy { generation } => {
                if !self.spawning || generation != self.generation {
                    return Ok(Effects::NONE);
                }
                self.spawning = false;
                fx = fx.union(self.fail(Why::PortBusy, now));
            }
            Event::Exited { exit, port_held, generation } => {
                // Late-seen exit for a stale generation or non-live instance is safely ignored.
                if !self.live || generation != self.generation {
                    return Ok(Effects::NONE);
                }
                self.last_exit = exit;
                self.exited_at = now;
                self.live = false;
                self.prev = true;
                self.prev_gen = self.generation;
                if self.status == Status::Stopping {
                    return Ok(Effects::NONE);
                }
                fx = fx.union(Effects::CLEANUP);
                let clean = exit == Some(Exit::Code(0));
                if clean && port_held && self.status == Status::Starting && now.saturating_sub(self.spawned_at) < DAEMON_MS {
                    self.settle(Status::Failed);
                    self.why = Why::Daemonized;
                    fx = fx.union(Effects::BELL);
                } else if self.restart == RestartPolicy::Never || (clean && self.restart == RestartPolicy::OnFailure) {
                    self.settle(Status::Stopped);
                    self.why = Why::Exited;
                } else {
                    fx = fx.union(self.fail(Why::Exited, now));
                }
            }
            Event::GroupGone { generation } => {
                if !self.prev || generation != self.prev_gen {
                    return Ok(Effects::NONE);
                }
                self.prev = false;
                if self.status != Status::Stopping || self.live {
                    return Ok(Effects::NONE);
                }
                let intent = self.intent;
                self.intent = StopIntent::None;
                self.kill_at = None;
                match intent {
                    StopIntent::Stop | StopIntent::None => {
                        self.settle(Status::Stopped);
                    }
                    StopIntent::Delete => {
                        self.settle(Status::Stopped);
                        self.deleted = true;
                        fx = fx.union(Effects::REMOVE);
                    }
                    StopIntent::Restart | StopIntent::Replace => {
                        self.status = Status::Stopped;
                        fx = fx.union(self.try_start(f));
                    }
                    StopIntent::Recover => {
                        self.status = Status::Stopped;
                        let why = if self.why != Why::None { self.why } else { Why::Unhealthy };
                        fx = fx.union(self.fail(why, now));
                    }
                }
            }
            Event::HealthOk { generation } => {
                if !self.live || generation != self.generation {
                    return Ok(Effects::NONE);
                }
                match self.status {
                    Status::Starting => self.up(now),
                    Status::Running | Status::Unhealthy => {
                        self.status = Status::Running;
                        self.why = Why::None;
                        self.health_fails = 0;
                        if now.saturating_sub(self.up_since) >= BACKOFF_RESET_MS {
                            self.backoff_n = 0;
                        }
                    }
                    _ => {}
                }
            }
            Event::HealthFail { generation } => {
                if !self.live || generation != self.generation {
                    return Ok(Effects::NONE);
                }
                if matches!(self.status, Status::Running | Status::Unhealthy) {
                    self.health_fails = self.health_fails.saturating_add(1);
                    if self.health_fails >= UNHEALTHY_AFTER && self.status == Status::Running {
                        self.status = Status::Unhealthy;
                        self.why = Why::Unhealthy;
                        if self.restart != RestartPolicy::Never {
                            fx = fx.union(self.stop_begin(StopIntent::Recover, now, Why::Unhealthy));
                        }
                    }
                }
            }
            Event::Tick => match self.status {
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
                        if self.spawning {
                            self.generation = self.generation.wrapping_add(1);
                            self.spawning = false;
                            fx = fx.union(self.fail(Why::StartTimeout, now));
                        } else {
                            fx = fx.union(self.stop_begin(StopIntent::Recover, now, Why::StartTimeout));
                        }
                    } else if self.live && self.health_at.is_some_and(|at| now >= at) {
                        if self.health {
                            fx = fx.union(Effects::PROBE);
                            self.health_at = Some(now.saturating_add(PROBE_STARTING_MS));
                        } else {
                            self.up(now);
                        }
                    }
                }
                Status::Running | Status::Unhealthy => {
                    if self.health_at.is_some_and(|at| now >= at) {
                        if self.health {
                            fx = fx.union(Effects::PROBE);
                        }
                        self.health_at = Some(now.saturating_add(PROBE_EVERY_MS));
                        if self.status == Status::Running && now.saturating_sub(self.up_since) >= BACKOFF_RESET_MS {
                            self.backoff_n = 0;
                        }
                    }
                }
                Status::Stopping => {
                    if self.kill_at.is_some_and(|at| now >= at) {
                        fx = fx.union(Effects::KILL);
                        self.kill_at = Some(now.saturating_add(KILL_AGAIN_MS));
                    }
                }
                Status::Stopped | Status::Away | Status::Failed => {}
            },
            Event::HolderAway => {
                if self.spawning {
                    self.generation = self.generation.wrapping_add(1);
                    self.spawning = false;
                    self.settle(Status::Waiting);
                } else if matches!(self.status, Status::Starting | Status::Running | Status::Unhealthy) {
                    self.status = Status::Away;
                    self.start_deadline = None;
                    self.health_at = None;
                }
            }
            Event::HolderGone => {
                if self.spawning {
                    self.generation = self.generation.wrapping_add(1);
                    self.spawning = false;
                    self.settle(Status::Waiting);
                    return Ok(Effects::NONE);
                }
                if !self.live {
                    return Ok(Effects::NONE);
                }
                self.live = false;
                self.prev = true;
                self.prev_gen = self.generation;
                if self.status == Status::Stopping {
                    return Ok(Effects::NONE);
                }
                if self.pending_delete {
                    fx = fx.union(self.stop_begin(StopIntent::Delete, now, Why::HolderGone)).union(Effects::CLEANUP);
                    return Ok(fx);
                }
                self.why = Why::HolderGone;
                self.status = Status::Stopped;
                fx = fx.union(Effects::CLEANUP).union(self.policy_again(f));
            }
            Event::HolderBack => {
                if self.status == Status::Away {
                    fx = fx.union(self.back(now));
                }
            }
        }
        Ok(fx)
    }

    fn settle(&mut self, status: Status) {
        self.status = status;
        self.intent = StopIntent::None;
        self.backoff_at = None;
        self.start_deadline = None;
        self.kill_at = None;
        self.health_at = None;
    }

    fn up(&mut self, now: u64) {
        self.status = Status::Running;
        self.why = Why::None;
        self.up_since = now;
        self.start_deadline = None;
        self.health_fails = 0;
        self.health_at = Some(now.saturating_add(PROBE_EVERY_MS));
    }

    fn back(&mut self, now: u64) -> Effects {
        self.up(now);
        self.health_at = Some(now);
        if self.pending_delete {
            self.pending_restart = false;
            return self.stop_begin(StopIntent::Delete, now, Why::None);
        }
        if self.stopped_by_user {
            self.pending_restart = false;
            return self.stop_begin(StopIntent::Stop, now, Why::None);
        }
        if self.inst_hash != self.approved {
            self.pending_restart = false;
            return self.stop_begin(StopIntent::Replace, now, Why::None);
        }
        if self.pending_restart {
            self.pending_restart = false;
            self.again = true;
            return self.stop_begin(StopIntent::Restart, now, Why::None);
        }
        Effects::NONE
    }

    fn stop_begin(&mut self, intent: StopIntent, now: u64, why: Why) -> Effects {
        self.status = Status::Stopping;
        self.intent = intent;
        if why != Why::None {
            self.why = why;
        }
        self.backoff_at = None;
        self.start_deadline = None;
        self.health_at = None;
        self.kill_at = Some(now.saturating_add(STOP_GRACE_MS));
        Effects::TERM
    }

    fn policy(&mut self, f: Facts) -> Effects {
        self.settle(Status::Stopped);
        if matches!(self.start, StartPolicy::Deckhand | StartPolicy::Login) && !self.stopped_by_user {
            return self.try_start(f);
        }
        if self.prev { Effects::CLEANUP } else { Effects::NONE }
    }

    fn policy_again(&mut self, f: Facts) -> Effects {
        if self.stopped_by_user {
            self.settle(Status::Stopped);
            return Effects::NONE;
        }
        self.try_start(f)
    }

    fn try_start(&mut self, f: Facts) -> Effects {
        if self.stopped_by_user || self.deleted || self.pending_delete {
            self.settle(Status::Stopped);
            return if self.prev { Effects::CLEANUP } else { Effects::NONE };
        }
        if self.changed {
            self.settle(Status::Stopped);
            self.why = Why::Changed;
            return if self.prev { Effects::CLEANUP } else { Effects::NONE };
        }
        if self.live || self.spawning {
            return Effects::NONE;
        }
        if self.prev {
            self.settle(Status::Backoff);
            self.backoff_at = Some(f.now.saturating_add(CLEANUP_RETRY_MS));
            return Effects::CLEANUP;
        }
        if f.holder != HolderState::Attached || !f.env_ready {
            self.settle(Status::Waiting);
            return Effects::NONE;
        }
        self.settle(Status::Starting);
        self.generation = self.generation.wrapping_add(1);
        self.spawning = true;
        self.start_deadline = Some(f.now.saturating_add(START_TIMEOUT_MS));
        self.health_at = Some(f.now.saturating_add(if self.health { PROBE_STARTING_MS } else { ALIVE_MS }));
        Effects::SPAWN
    }

    fn fail(&mut self, why: Why, now: u64) -> Effects {
        self.live = false;
        self.spawning = false;
        self.why = why;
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
            self.settle(Status::Failed);
            self.why = Why::CrashLoop;
            return Effects::BELL;
        }
        self.settle(Status::Backoff);
        self.backoff_at = Some(now.saturating_add(backoff_ms(self.backoff_n)));
        if self.backoff_n < 32 {
            self.backoff_n += 1;
        }
        self.again = true;
        Effects::NONE
    }

    /// Earliest active timer deadline in milliseconds, if any.
    pub fn next_timer(&self) -> Option<u64> {
        // `health_at` is only acted on once the child is live (not while `PreSpawnWork` is still spawning).
        let health = self.live.then_some(self.health_at).flatten();
        [self.backoff_at, self.start_deadline, self.kill_at, health].into_iter().flatten().min()
    }

    /// O(1) invariant checker run automatically after every state transition and in all tests/sweeps.
    pub fn check(&self) -> Result<(), &'static str> {
        if self.backoff_at.is_some() != (self.status == Status::Backoff) {
            return Err("backoff timer must exist iff status is Backoff");
        }
        if self.start_deadline.is_some() != (self.status == Status::Starting) {
            return Err("start_deadline must exist iff status is Starting");
        }
        if self.kill_at.is_some() != (self.status == Status::Stopping) {
            return Err("kill_at must exist iff status is Stopping");
        }
        let has_health_state = matches!(self.status, Status::Starting | Status::Running | Status::Unhealthy);
        if self.health_at.is_some() != has_health_state {
            return Err("health_at must exist iff status is Starting, Running, or Unhealthy");
        }
        if (self.intent != StopIntent::None) != (self.status == Status::Stopping) {
            return Err("stop intent must be set iff status is Stopping");
        }
        if self.live && self.spawning {
            return Err("cannot be simultaneously live and spawning");
        }
        if self.stopped_by_user {
            if matches!(self.status, Status::Waiting | Status::Backoff | Status::Starting | Status::Running | Status::Unhealthy) {
                return Err("stopped_by_user service cannot run or schedule a start");
            }
            if self.status == Status::Stopping && matches!(self.intent, StopIntent::Restart | StopIntent::Replace | StopIntent::Recover) {
                return Err("stopped_by_user service cannot stop with restart/replace/recover intent");
            }
            if self.spawning {
                return Err("stopped_by_user service cannot be spawning");
            }
            if self.pending_restart {
                return Err("stopped_by_user service cannot have pending_restart");
            }
        }
        match self.status {
            Status::Starting => {
                if !self.live && !self.spawning {
                    return Err("Starting requires either live or spawning");
                }
            }
            Status::Running | Status::Unhealthy | Status::Away => {
                if !self.live {
                    return Err("Running, Unhealthy, or Away requires live");
                }
            }
            Status::Stopped | Status::Waiting | Status::Backoff | Status::Failed => {
                if self.live || self.spawning {
                    return Err("Stopped, Waiting, Backoff, or Failed cannot have a live or spawning instance");
                }
            }
            Status::Stopping => {}
        }
        if (self.live || self.spawning) && self.prev {
            return Err("an instance cannot start or live while the previous group is not proven gone");
        }
        if self.status == Status::Waiting && self.prev {
            return Err("Waiting cannot have an uncleaned previous group");
        }
        if self.live && self.inst_hash != self.approved {
            let ok = self.status == Status::Away || (self.status == Status::Stopping && matches!(self.intent, StopIntent::Replace | StopIntent::Delete | StopIntent::Stop));
            if !ok {
                return Err("a live instance is running an unapproved hash outside Away/Stopping");
            }
        }
        if self.deleted && (self.status != Status::Stopped || self.live || self.spawning || self.prev) {
            return Err("deleted while an instance or previous group may still run");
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

/// Durable phase persisted across core restarts.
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

/// One durable record per life of a service, written before any child is started and retained until
/// the instance and any previous group are proven gone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Life {
    /// Monotonic generation for this service (rejects stale exits, probes, and cleanup answers).
    pub generation: u64,
    /// Approved spec hash that authorized this life.
    pub approved_hash: Sha256,
    /// Exact spec bytes hash running (or being started) in this life.
    pub spec_hash: Sha256,
    /// Why this life started.
    #[serde(default)]
    pub reason: StartReason,
    /// Durable supervision phase.
    #[serde(default)]
    pub phase: LifePhase,
    /// Durable stop/delete/replace intent (survives crash during stop/delete).
    #[serde(default)]
    pub intent: StopIntent,
    /// Holder child key, persisted in the same commit unit as `launch::start`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child: Option<ChildKey>,
    /// Session holder instance owning `child`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holder: Option<Instance>,
    /// Active leader process identity once `launch::News::Runs` arrives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leader: Option<ProcessId>,
    /// Previous instance's leader identity kept until `prev_pending` is proven cleared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_leader: Option<ProcessId>,
    /// True while a previous instance's group or `run.lock` is not yet proven empty.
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
    /// Machine boot identifier when this life started (after reboot, pids belong to others and locks are free).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boot: Option<String>,
    /// Unknown JSON fields preserved across versions.
    #[serde(default, flatten)]
    pub(crate) extra: BTreeMap<String, Json>,
}

/// Live per-service runtime state (derived from `Record` + `Life` on boot).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Runtime {
    pub machine: Machine,
    pub reason: StartReason,
    pub health: ServiceHealth,
    pub note: Option<Words>,
    pub lock_note: Option<Words>,
    pub every_interface: bool,
    pub probe_in_flight: bool,
    pub cleanup_in_flight: bool,
    pub signal_in_flight: bool,
    /// When `Some`, this service's `service_lives` row was written by a newer core and fails closed.
    pub unread_life: bool,
    /// If `StartPolicy::Manual` or waiting for holder after boot, remembers whether `boot` reconciled it.
    pub waiting_retry: bool,
}

impl Runtime {
    fn from_record(rec: &Record, life: Option<&Life>, changed: bool, current_boot: &str) -> Self {
        let parsed = rec.spec();
        let approved = hash_short(&rec.approved.hash());
        let mut machine = Machine::new(approved, parsed.restart, parsed.start, parsed.health_port.is_some());
        machine.stopped_by_user = rec.stopped_by_user;
        machine.restarts = rec.restarts;
        machine.changed = changed;
        let mut reason = StartReason::Policy;
        let mut health = if parsed.health_port.is_some() { ServiceHealth::Unknown } else { ServiceHealth::None };
        if let Some(life) = life {
            let same_boot = life.boot.as_deref() == Some(current_boot);
            machine.generation = life.generation;
            machine.prev_gen = life.generation;
            machine.inst_hash = hash_short(&life.spec_hash);
            machine.last_exit = life.last_exit;
            machine.pending_delete = life.intent == StopIntent::Delete;
            machine.backoff_n = life.backoff_n;
            reason = life.reason;
            if same_boot {
                machine.live = life.child.is_some() || life.leader.is_some();
                machine.prev = life.prev_pending;
                machine.pending_restart = !rec.stopped_by_user && matches!(life.intent, StopIntent::Restart | StopIntent::Recover);
                if machine.live {
                    // Fail closed until the holder attaches and confirms or proves dead ("in doubt it is away").
                    machine.status = Status::Away;
                }
            }
            if parsed.health_port.is_some() {
                health = life.health;
            }
        }
        Self {
            machine,
            reason,
            health,
            note: None,
            lock_note: None,
            every_interface: false,
            probe_in_flight: false,
            cleanup_in_flight: false,
            signal_in_flight: false,
            unread_life: false,
            waiting_retry: false,
        }
    }

    fn unread(rec: &Record) -> Self {
        let parsed = rec.spec();
        let mut machine = Machine::new(hash_short(&rec.approved.hash()), parsed.restart, parsed.start, parsed.health_port.is_some());
        machine.live = true;
        machine.inst_hash = machine.approved;
        machine.status = Status::Away;
        Self {
            machine,
            reason: StartReason::Policy,
            health: if parsed.health_port.is_some() { ServiceHealth::Unknown } else { ServiceHealth::None },
            note: Some(Words::new("A newer Deckhand wrote this service's runtime state.")),
            lock_note: None,
            every_interface: false,
            probe_in_flight: false,
            cleanup_in_flight: false,
            signal_in_flight: false,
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
    let status = m.status.as_wire(changed);
    let health = if parsed.health_port.is_some() { rt.health } else { ServiceHealth::None };
    let since = if matches!(m.status, Status::Running | Status::Unhealthy | Status::Away) { life.and_then(|l| l.up_since) } else { None };
    let pid = if m.live && !matches!(m.status, Status::Stopped | Status::Waiting | Status::Backoff | Status::Failed) { life.and_then(|l| l.leader.map(|p| p.pid)) } else { None };
    let note = rt.lock_note.as_ref().or(rt.note.as_ref());
    let every_interface = (rt.every_interface && matches!(m.status, Status::Running | Status::Unhealthy)).then_some(true);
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
    let holder_up = model[Terminals].holder().is_some();
    let env_ready = env_is_ready(model);
    for (_, rt) in model[Services].runtime.iter() {
        if rt.unread_life {
            continue;
        }
        if let Some(at) = rt.machine.next_timer() {
            let m = ms_to_moment(at);
            earliest = Some(earliest.map_or(m, |cur| cur.min(m)));
        }
        if rt.machine.status == Status::Waiting && holder_up && env_ready && !rt.waiting_retry {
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
            if cx.model[Services].runtime.get(&id).is_some_and(|rt| !rt.unread_life && rt.machine.status == Status::Stopping) {
                let _ = dispatch_event(cx, &id, Event::StopAllTimeout);
            }
        }
        cx.tell(News::AllStopped);
    }
    let ids: Vec<ServiceId> = cx.model[Services].runtime.iter().map(|(id, _)| id.clone()).collect();
    let holder_up = cx.model[Terminals].holder().is_some();
    let env_ready = env_is_ready(cx.model);
    for id in ids {
        let Some(rt) = cx.model[Services].runtime.get(&id) else {
            continue;
        };
        if rt.unread_life {
            continue;
        }
        let timer_due = rt.machine.next_timer().is_some_and(|at| now >= at);
        let wait_ready = rt.machine.status == Status::Waiting && holder_up && env_ready && !rt.waiting_retry;
        if timer_due || wait_ready {
            let _ = dispatch_event(cx, &id, Event::Tick);
        }
    }
}

pub(crate) fn keeps_awake(model: &Model) -> bool {
    if model[Services].draining.iter().next().is_some() || model[Services].deleting_drain.iter().next().is_some() || model[Services].lives.has_unread() {
        return true;
    }
    model[Services].runtime.iter().any(|(_, rt)| {
        rt.unread_life
            || rt.machine.prev
            || rt.machine.spawning
            || matches!(rt.machine.status, Status::Waiting | Status::Starting | Status::Running | Status::Unhealthy | Status::Stopping | Status::Backoff | Status::Away)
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
                    if let Some(rt) = cx.model[Services].runtime.get(&id).cloned()
                        && rt.waiting_retry
                    {
                        let mut rt = rt;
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
            assert_eq!(rt.machine.status, Status::Away, "unread service_lives row {id} must stay Away");
            continue;
        }
        if let Err(why) = rt.machine.check() {
            panic!("service {id} invariant violated: {why} ({:?})", rt.machine);
        }
        if let Some(life) = model[Services].lives.get(id) {
            if rt.machine.live {
                assert!(life.child.is_some() || life.leader.is_some(), "live service {id} must record child or leader in service_lives");
            }
            if rt.machine.prev {
                assert!(life.prev_pending, "service {id} with prev must persist prev_pending in service_lives");
            }
        }
    }
}

// ---- public seams for `updates` (`StopAll`) and `plugins`

/// Stops every managed service with the shared 12-second budget without setting `stopped_by_user`,
/// so `start = "deckhand"` and `start = "login"` services start again with the next core.
pub fn stop_all(cx: &mut Cx<'_>) {
    let deadline = cx.now().mono.after(std::time::Duration::from_millis(STOP_ALL_BUDGET_MS));
    let deadline_ms = now_ms(deadline);
    cx.model[Services].stop_all_deadline.insert((), deadline);
    let ids: Vec<ServiceId> = cx.model[Services].services.iter().map(|(id, _)| id.clone()).collect();
    for id in ids {
        ensure_runtime(cx, &id);
        let _ = dispatch_event(cx, &id, Event::StopAll);
        // Clamp kill_at inside the shared 12-second budget.
        if let Some(mut rt) = cx.model[Services].runtime.get(&id).cloned()
            && !rt.unread_life
            && rt.machine.status == Status::Stopping
            && rt.machine.kill_at.is_some_and(|at| at > deadline_ms)
        {
            rt.machine.kill_at = Some(deadline_ms);
            cx.model[Services].runtime.insert(id, rt);
        }
    }
    if !is_stopping(cx.model) {
        cx.model[Services].stop_all_deadline.remove(&());
    }
}

/// True while any service is still stopping (used by `updates` during `StopAll`).
pub fn is_stopping(model: &Model) -> bool {
    model[Services].runtime.iter().any(|(_, rt)| !rt.unread_life && rt.machine.status == Status::Stopping)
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
        if rt.machine.status == Status::Away {
            return Err(Refusal::new(ErrorCode::Busy, format!("Service {}'s session holder isn't answering, so it can't be deleted right now.", self.service)));
        }
        let need_stop = rt.machine.live || rt.machine.prev || rt.machine.status == Status::Stopping;
        // Reserve immediately against concurrent `ServiceStart`, `ServiceRestart`, `ServiceSave`, and duplicate deletes,
        // and always dispatch `Event::Delete` so idle and pre-spawning (`spawning = true`) services are cancelled/fenced.
        cx.model[Services].deleting.insert(self.service.clone(), ());
        dispatch_event(cx, &self.service, Event::Delete)?;
        if need_stop {
            return cx.wait(on::word(DELETE_STOP_WAIT), AfterDeleteStop { service: self.service });
        }
        start_delete_files(cx, self.service, rec.slug)
    }
}

fn start_delete_files(cx: &mut Cx<'_>, service: ServiceId, slug: String) -> Outcome<Done> {
    let data = cx.model.engine.data().clone();
    let lock = spec::lock_path(&data, &slug).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Invalid service slug."))?;
    let leader = cx.model[Services].lives.get(&service).and_then(|l| l.leader.or(l.prev_leader));
    cx.wait(on::work(DeleteFilesWork { data, slug, lock, leader }), AfterDeleteFiles { service })
}

fn release_delete_reservation(cx: &mut Cx<'_>, service: &ServiceId) {
    cx.model[Services].deleting.remove(service);
    cx.model[Services].deleting_drain.remove(service);
    if let Some(mut rt) = cx.model[Services].runtime.get(service).cloned()
        && !rt.machine.live
        && !rt.machine.prev
        && rt.machine.status != Status::Stopping
    {
        rt.machine.deleted = false;
        rt.machine.pending_delete = false;
        cx.model[Services].runtime.insert(service.clone(), rt);
    }
    if let Some(mut life) = cx.model[Services].lives.get(service).cloned()
        && life.intent == StopIntent::Delete
        && cx.model[Services].runtime.get(service).is_none_or(|rt| !rt.machine.pending_delete)
    {
        life.intent = StopIntent::None;
        cx.model[Services].lives.insert(service.clone(), life);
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
                if let Some(child) = cx.model[Services].lives.get(&self.service).and_then(|l| l.child) {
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
                // Keep the record, folder, and lock intact; show who holds the lock on the card.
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
        // Keep the reservation held while an abandoned `DeleteFilesWork` worker is still running; `due` drains it.
        if cx.is_at_work(|step: &AfterDeleteFiles| step.service == self.service) {
            let at = cx.now().mono.after(DELETE_DRAIN_AGAIN);
            cx.model[Services].deleting_drain.insert(self.service.clone(), at);
        } else {
            release_delete_reservation(cx, &self.service);
        }
    }
}

// ---- event handlers from holder / launch / approve

fn on_holder_attached(cx: &mut Cx<'_>, holder: Instance, children: &[(ChildKey, Kind, ChildRecord)]) {
    let was_booted = cx.model[Services].booted.get(&()).copied().unwrap_or(false);
    cx.model[Services].booted.insert((), true);
    let ids: Vec<ServiceId> = cx.model[Services].services.iter().map(|(id, _)| id.clone()).collect();
    let boot = cx.model.engine.boot().to_owned();
    for id in ids {
        ensure_runtime(cx, &id);
        let Some(rt) = cx.model[Services].runtime.get(&id).cloned() else {
            continue;
        };
        if rt.unread_life {
            continue;
        }
        let life = cx.model[Services].lives.get(&id).cloned();
        if !was_booted {
            let same_boot = life.as_ref().is_some_and(|l| l.boot.as_deref() == Some(boot.as_str()));
            let claim = match life.as_ref().filter(|_| same_boot) {
                Some(l) if l.child.is_some() || l.leader.is_some() => {
                    let matched = l.child.and_then(|ck| children.iter().find(|(k, kind, _)| *k == ck && *kind == Kind::Service));
                    match matched {
                        Some((_, _, rec)) if l.holder == Some(holder) && matches!(terminal::fate(rec), Fate::Starting | Fate::Ran(_)) => {
                            if let Fate::Ran(pid) = terminal::fate(rec)
                                && let Some(mut updated) = cx.model[Services].lives.get(&id).cloned()
                            {
                                updated.leader = Some(pid);
                                cx.model[Services].lives.insert(id.clone(), updated);
                            }
                            Claim::Claimed
                        }
                        _ => {
                            if let Some(old_child) = l.child
                                && cx.model[Launches].get(old_child).is_some()
                            {
                                launch::let_go(cx, old_child);
                            }
                            if let Some(mut updated) = cx.model[Services].lives.get(&id).cloned() {
                                if updated.prev_leader.is_none() {
                                    updated.prev_leader = updated.leader;
                                }
                                updated.child = None;
                                updated.leader = None;
                                updated.prev_pending = true;
                                cx.model[Services].lives.insert(id.clone(), updated);
                            }
                            Claim::Dead
                        }
                    }
                }
                _ => Claim::None,
            };
            let _ = dispatch_event(cx, &id, Event::Boot { claim });
        } else if rt.machine.status == Status::Away {
            let matched = life.as_ref().and_then(|l| {
                let ck = l.child?;
                if l.holder != Some(holder) {
                    return None;
                }
                children.iter().find(|(k, kind, rec)| *k == ck && *kind == Kind::Service && matches!(terminal::fate(rec), Fate::Starting | Fate::Ran(_)))
            });
            if let Some((_, _, rec)) = matched {
                if let Fate::Ran(pid) = terminal::fate(rec)
                    && let Some(mut updated) = cx.model[Services].lives.get(&id).cloned()
                {
                    updated.leader = Some(pid);
                    cx.model[Services].lives.insert(id.clone(), updated);
                }
                let _ = dispatch_event(cx, &id, Event::HolderBack);
            } else {
                if let Some(old_child) = life.and_then(|l| l.child)
                    && cx.model[Launches].get(old_child).is_some()
                {
                    launch::let_go(cx, old_child);
                }
                if let Some(mut updated) = cx.model[Services].lives.get(&id).cloned() {
                    if updated.prev_leader.is_none() {
                        updated.prev_leader = updated.leader;
                    }
                    updated.child = None;
                    updated.leader = None;
                    updated.prev_pending = true;
                    cx.model[Services].lives.insert(id.clone(), updated);
                }
                let _ = dispatch_event(cx, &id, Event::HolderGone);
            }
        } else if rt.machine.status == Status::Waiting {
            let mut rt = rt;
            rt.waiting_retry = false;
            cx.model[Services].runtime.insert(id.clone(), rt);
            let _ = dispatch_event(cx, &id, Event::Tick);
        }
    }
}

fn on_holder_gone(cx: &mut Cx<'_>) {
    let ids: Vec<ServiceId> = cx.model[Services].runtime.iter().map(|(id, _)| id.clone()).collect();
    for id in ids {
        if cx.model[Services].runtime.get(&id).is_some_and(|rt| !rt.unread_life) {
            let _ = dispatch_event(cx, &id, Event::HolderAway);
            if cx.model[Services].runtime.get(&id).is_some_and(|rt| !rt.unread_life && rt.machine.status == Status::Away) {
                queue_inspect(cx, &id);
            }
        }
    }
}

fn on_launch_runs(cx: &mut Cx<'_>, id: &ServiceId, child: ChildKey, program: ProcessId) {
    let Some(mut life) = cx.model[Services].lives.get(id).cloned() else {
        return;
    };
    if life.child != Some(child) {
        return;
    }
    life.leader = Some(program);
    cx.model[Services].lives.insert(id.clone(), life);
    // If the user asked to stop before `Runs` arrived, send SIGTERM now that we know the leader pid.
    if let Some(rt) = cx.model[Services].runtime.get(id)
        && !rt.unread_life
        && rt.machine.status == Status::Stopping
        && !rt.signal_in_flight
    {
        let generation = rt.machine.generation;
        queue_signal(cx, id, generation, ServiceSignal::Term, false);
    }
}

fn on_launch_failed(cx: &mut Cx<'_>, id: &ServiceId, child: ChildKey, why: &Refusal) {
    let Some(mut life) = cx.model[Services].lives.get(id).cloned() else {
        return;
    };
    if life.child != Some(child) {
        return;
    }
    let generation = life.generation;
    life.child = None;
    life.leader = None;
    life.last_outcome = Some(ActivityOutcome::Failed(ActivityFailed { code: why.code(), message: Some(Line::cleaned(why.message())) }));
    cx.model[Services].lives.insert(id.clone(), life);
    if let Some(mut rt) = cx.model[Services].runtime.get(id).cloned() {
        rt.note = Some(Words::new(why.message()));
        let stopping = rt.machine.status == Status::Stopping;
        cx.model[Services].runtime.insert(id.clone(), rt);
        if stopping {
            let _ = dispatch_event(cx, id, Event::Exited { exit: None, port_held: false, generation });
            let _ = dispatch_event(cx, id, Event::GroupGone { generation });
        } else {
            let _ = dispatch_event(cx, id, Event::SpawnFailed { matches: true, generation });
        }
    }
}

fn on_launch_over(cx: &mut Cx<'_>, id: &ServiceId, child: ChildKey, exit: Option<Exit>) {
    let Some(life) = cx.model[Services].lives.get(id).cloned() else {
        return;
    };
    if life.child != Some(child) {
        return;
    }
    launch::let_go(cx, child);
    let generation = life.generation;

    // Check whether a quick clean exit 0 while Starting may have daemonized with a declared port held.
    let now = now_ms(cx.now().mono);
    let check_daemon = cx.model[Services].runtime.get(id).is_some_and(|rt| {
        !rt.unread_life
            && rt.machine.live
            && rt.machine.generation == generation
            && rt.machine.status == Status::Starting
            && exit == Some(Exit::Code(0))
            && now.saturating_sub(rt.machine.spawned_at) < DAEMON_MS
    });
    if check_daemon
        && let Some(rec) = cx.model[Services].services.get(id)
        && !rec.spec().ports.is_empty()
        && let Some(lock) = spec::lock_path(cx.model.engine.data(), &rec.slug)
    {
        let ports = rec.spec().ports;
        let leader = life.leader;
        if cx.begin(on::work(ExitPortCheckWork { lock, leader, ports }), AfterExitPortCheck { service: id.clone(), generation, exit }).is_ok() {
            return;
        }
    }
    finish_launch_over(cx, id, generation, exit, false);
}

fn finish_launch_over(cx: &mut Cx<'_>, id: &ServiceId, generation: u64, exit: Option<Exit>, port_held: bool) {
    if let Some(mut life) = cx.model[Services].lives.get(id).cloned()
        && life.generation == generation
    {
        life.prev_leader = life.leader.or(life.prev_leader);
        life.child = None;
        life.leader = None;
        life.prev_pending = true;
        life.last_exit = exit;
        life.last_outcome = Some(outcome_of_exit(exit, cx.model[Services].runtime.get(id).is_some_and(|rt| rt.machine.status == Status::Stopping)));
        cx.model[Services].lives.insert(id.clone(), life);
    }
    let _ = dispatch_event(cx, id, Event::Exited { exit, port_held, generation });
    if cx.model[Services].runtime.get(id).is_some_and(|rt| !rt.unread_life && rt.machine.status == Status::Stopping && !rt.machine.live && rt.machine.prev) {
        queue_inspect(cx, id);
    }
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

// ---- stepping, syncing durable records, and executing effects

fn dispatch_event(cx: &mut Cx<'_>, id: &ServiceId, ev: Event) -> Result<(), Refusal> {
    let Some(mut rt) = cx.model[Services].runtime.get(id).cloned() else {
        return Ok(());
    };
    if rt.unread_life {
        return Err(Refusal::new(ErrorCode::CoreOutdated, format!("A newer Deckhand wrote service {id}'s runtime state.")));
    }
    let facts = current_facts(cx);
    let prev_status = rt.machine.status;
    let fx = rt.machine.step(ev, facts).map_err(|no| no.into_refusal(id))?;
    assert_eq!(rt.machine.check(), Ok(()), "service {id} invariant violated after {ev:?}");

    // Update health indicator and default note from machine transition.
    if rt.machine.health {
        match ev {
            Event::HealthOk { .. } => rt.health = ServiceHealth::Ok,
            Event::HealthFail { .. } => rt.health = ServiceHealth::Failing,
            Event::Spawned { .. } | Event::Boot { .. } | Event::HolderBack => rt.health = ServiceHealth::Unknown,
            _ if matches!(rt.machine.status, Status::Stopped | Status::Waiting | Status::Backoff | Status::Failed) => {
                rt.health = ServiceHealth::Unknown;
            }
            _ => {}
        }
    } else {
        rt.health = ServiceHealth::None;
    }
    if rt.machine.status == Status::Running && prev_status != Status::Running {
        rt.note = None;
        rt.lock_note = None;
    } else if rt.note.is_none()
        && let Some(msg) = rt.machine.why.note()
    {
        rt.note = Some(Words::new(msg));
    }
    if !rt.machine.prev {
        rt.lock_note = None;
    }

    let generation = rt.machine.generation;
    let prev_gen = rt.machine.prev_gen;
    let machine_snapshot = rt.machine;
    let health_snapshot = rt.health;
    let reason_snapshot = rt.reason;
    cx.model[Services].runtime.insert(id.clone(), rt);

    // Sync durable flags into `Record` and `Life`.
    sync_durable(cx, id, &machine_snapshot, health_snapshot, reason_snapshot, prev_status);

    // Execute requested side effects.
    if fx.contains(Effects::TERM) {
        queue_signal(cx, id, generation, ServiceSignal::Term, false);
    }
    if fx.contains(Effects::KILL) {
        queue_signal(cx, id, generation, ServiceSignal::Kill, false);
    }
    if fx.contains(Effects::CLEANUP) {
        queue_cleanup(cx, id, prev_gen);
    }
    if fx.contains(Effects::SPAWN) {
        queue_pre_spawn(cx, id, generation);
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
    if cx.model[Services].stop_all_deadline.get(&()).is_some() && !is_stopping(cx.model) {
        cx.model[Services].stop_all_deadline.remove(&());
        cx.tell(News::AllStopped);
    }
    Ok(())
}

fn sync_durable(cx: &mut Cx<'_>, id: &ServiceId, m: &Machine, health: ServiceHealth, reason: StartReason, prev_status: Status) {
    let Some(mut rec) = cx.model[Services].services.get(id).cloned() else {
        return;
    };
    if rec.stopped_by_user != m.stopped_by_user || rec.restarts != m.restarts {
        rec.stopped_by_user = m.stopped_by_user;
        rec.restarts = m.restarts;
        cx.model[Services].services.insert(id.clone(), rec.clone());
    }
    let now_wall = cx.now().wall;
    let mut life = cx.model[Services].lives.get(id).cloned().unwrap_or_else(|| Life {
        generation: m.generation,
        approved_hash: rec.approved.hash(),
        spec_hash: rec.approved.hash(),
        reason,
        phase: LifePhase::from(m.status),
        intent: m.intent,
        child: None,
        holder: None,
        leader: None,
        prev_leader: None,
        prev_pending: m.prev,
        started_at: None,
        up_since: None,
        health,
        backoff_n: m.backoff_n,
        last_outcome: None,
        last_exit: m.last_exit,
        boot: Some(cx.model.engine.boot().into()),
        extra: BTreeMap::new(),
    });
    life.generation = m.generation;
    life.approved_hash = rec.approved.hash();
    life.reason = reason;
    life.phase = LifePhase::from(m.status);
    life.intent = if m.pending_delete {
        StopIntent::Delete
    } else if m.pending_restart && m.intent == StopIntent::None {
        StopIntent::Restart
    } else {
        m.intent
    };
    life.prev_pending = m.prev;
    if !m.prev {
        life.prev_leader = None;
    }
    if m.status == Status::Running && prev_status != Status::Running {
        life.up_since = Some(now_wall);
    } else if matches!(m.status, Status::Stopped | Status::Waiting | Status::Backoff | Status::Failed) {
        life.up_since = None;
    }
    life.health = health;
    life.backoff_n = m.backoff_n;
    if let Some(exit) = m.last_exit {
        life.last_exit = Some(exit);
    }
    if m.why == Why::CrashLoop || m.why == Why::Daemonized {
        let msg = m.why.note().map(Line::cleaned);
        life.last_outcome = Some(ActivityOutcome::Failed(ActivityFailed { code: ErrorCode::ProgramFailed, message: msg }));
    } else if m.why == Why::HolderGone {
        life.last_outcome = Some(ActivityOutcome::Lost(Lost {}));
    }
    cx.model[Services].lives.insert(id.clone(), life);
}

// ---- worker steps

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
    let work = PreSpawnWork { data, slug: rec.slug, owner: rec.owner, approved_program: rec.approved.program().clone(), approved_hash: rec.approved.hash(), cwd, ports: parsed.ports, lock };
    if cx.begin(on::work(work), AfterPreSpawn { service: id.clone(), generation, expected_hash: rec.approved.hash() }).is_err() {
        // Worker queue refused (`QueueFull`): back off cleanly for 1 s without burning crash-loop budget.
        if let Some(mut rt) = cx.model[Services].runtime.get(id).cloned()
            && rt.machine.spawning
            && rt.machine.generation == generation
        {
            rt.machine.spawning = false;
            rt.machine.settle(Status::Backoff);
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
        if rt.unread_life || !rt.machine.spawning || rt.machine.generation != self.generation {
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
            PreSpawn::Ready => {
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
                    role: Role::Service(HolderService { log: log.told().as_str().to_owned(), run_lock: run_lock.told().as_str().to_owned(), spec: spec_short }),
                    placement: rec.placement,
                    speaks: None,
                };
                match launch::start(cx, LaunchOwner::Service(self.service.clone()), plan) {
                    Ok(child) => {
                        // Persist child + holder + spec_hash into `service_lives` in this exact commit unit BEFORE the holder sees Spawn!
                        let holder = cx.model[Terminals].holder();
                        let now_wall = cx.now().wall;
                        let mut life = cx.model[Services].lives.get(&self.service).cloned().unwrap_or_else(|| Life {
                            generation: self.generation,
                            approved_hash: rec.approved.hash(),
                            spec_hash: rec.approved.hash(),
                            reason: rt.reason,
                            phase: LifePhase::Starting,
                            intent: StopIntent::None,
                            child: None,
                            holder: None,
                            leader: None,
                            prev_leader: None,
                            prev_pending: false,
                            started_at: None,
                            up_since: None,
                            health: rt.health,
                            backoff_n: rt.machine.backoff_n,
                            last_outcome: None,
                            last_exit: None,
                            boot: Some(cx.model.engine.boot().into()),
                            extra: BTreeMap::new(),
                        });
                        life.generation = self.generation;
                        life.approved_hash = rec.approved.hash();
                        life.spec_hash = rec.approved.hash();
                        life.child = Some(child);
                        life.holder = holder;
                        life.leader = None;
                        life.started_at = Some(now_wall);
                        life.boot = Some(cx.model.engine.boot().into());
                        cx.model[Services].lives.insert(self.service.clone(), life);
                        set_note(cx, &self.service, None);
                        set_lock_note(cx, &self.service, None);
                        let _ = dispatch_event(cx, &self.service, Event::Spawned { hash: hash_short(&rec.approved.hash()), generation: self.generation });
                    }
                    Err(why) if why.code() == ErrorCode::NotNow => {
                        // Holder detached or backpressured between PreSpawn and launch::start: wait cleanly without burning crash-loop budget.
                        if let Some(mut cur) = cx.model[Services].runtime.get(&self.service).cloned() {
                            cur.machine.spawning = false;
                            cur.machine.settle(Status::Waiting);
                            cur.waiting_retry = true;
                            cx.model[Services].runtime.insert(self.service.clone(), cur);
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
        let Some(rt) = cx.model[Services].runtime.get(&self.service) else {
            return false;
        };
        let Some(rec) = cx.model[Services].services.get(&self.service) else {
            return false;
        };
        !rt.unread_life && rt.machine.spawning && rt.machine.generation == self.generation && rec.approved.hash() == self.expected_hash
    }
}

fn queue_signal(cx: &mut Cx<'_>, id: &ServiceId, generation: u64, signal: ServiceSignal, is_cleanup: bool) {
    let Some(rec) = cx.model[Services].services.get(id) else {
        return;
    };
    let Some(lock) = spec::lock_path(cx.model.engine.data(), &rec.slug) else {
        return;
    };
    if is_cleanup && cx.model[Services].runtime.get(id).is_some_and(|rt| rt.cleanup_in_flight) {
        return;
    }
    let life = cx.model[Services].lives.get(id);
    let leader = if is_cleanup { life.and_then(|l| l.prev_leader) } else { life.and_then(|l| l.leader.or(l.prev_leader)) };
    let step = AfterSignal { service: id.clone(), generation, leader, signal, is_cleanup };
    if cx.begin(on::work(SignalWork { lock, leader, signal }), step).is_ok()
        && let Some(mut rt) = cx.model[Services].runtime.get(id).cloned()
    {
        if is_cleanup {
            rt.cleanup_in_flight = true;
        } else {
            rt.signal_in_flight = true;
        }
        cx.model[Services].runtime.insert(id.clone(), rt);
    }
}

fn queue_cleanup(cx: &mut Cx<'_>, id: &ServiceId, prev_gen: u64) {
    queue_signal(cx, id, prev_gen, ServiceSignal::Kill, true);
}

#[derive(Debug, Clone, PartialEq)]
struct AfterSignal {
    service: ServiceId,
    generation: u64,
    leader: Option<ProcessId>,
    signal: ServiceSignal,
    is_cleanup: bool,
}

impl Step for AfterSignal {
    type Came = ServiceProcess;
    type Reply = Done;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<ServiceProcess, Refusal>) -> Outcome<Done> {
        let Some(mut rt) = cx.model[Services].runtime.get(&self.service).cloned() else {
            return Ok(Done {}.into());
        };
        let still_running = cx.is_at_work(|s: &AfterSignal| s.service == self.service && s.is_cleanup == self.is_cleanup)
            || cx.is_queued(|s: &AfterSignal| s.service == self.service && s.is_cleanup == self.is_cleanup);
        if self.is_cleanup {
            rt.cleanup_in_flight = still_running;
        } else {
            rt.signal_in_flight = still_running;
        }
        if rt.unread_life {
            cx.model[Services].runtime.insert(self.service, rt);
            return Ok(Done {}.into());
        }
        let Ok(proc_state) = came else {
            cx.model[Services].runtime.insert(self.service, rt);
            return Ok(Done {}.into());
        };
        if proc_state.may_run() {
            if let Some(held) = proc_state.held_by {
                rt.lock_note = Some(Words::new(&held));
            }
            let recheck = rt.machine.status == Status::Stopping && !rt.machine.live && rt.machine.prev && self.signal == ServiceSignal::Term;
            cx.model[Services].runtime.insert(self.service.clone(), rt);
            if recheck {
                queue_inspect(cx, &self.service);
            }
            return Ok(Done {}.into());
        }
        rt.lock_note = None;
        let is_live = rt.machine.live;
        let is_prev = rt.machine.prev;
        let cur_gen = rt.machine.generation;
        let prev_gen = rt.machine.prev_gen;
        cx.model[Services].runtime.insert(self.service.clone(), rt);

        // If signal proved nothing runs and the holder did not report exit (e.g. holder hung/dead), settle live -> exited.
        // Never settle an unknown-leader live instance (`self.leader.is_none()`): a free lock alone does not prove it dead.
        if !self.is_cleanup && is_live && self.generation == cur_gen && self.leader.is_some() {
            let exit = Some(Exit::Signal(if self.signal == ServiceSignal::Kill { 9 } else { 15 }));
            if let Some(mut life) = cx.model[Services].lives.get(&self.service).cloned() {
                if let Some(child) = life.child.take() {
                    launch::let_go(cx, child);
                }
                life.leader = None;
                cx.model[Services].lives.insert(self.service.clone(), life);
            }
            let _ = dispatch_event(cx, &self.service, Event::Exited { exit, port_held: false, generation: cur_gen });
        }
        let now_prev = cx.model[Services].runtime.get(&self.service).is_some_and(|r| r.machine.prev);
        let target_prev_gen = cx.model[Services].runtime.get(&self.service).map_or(prev_gen, |r| r.machine.prev_gen);
        // Bind `GroupGone` strictly to `self.generation == target_prev_gen` so a late signal never clears a newer fence.
        if (is_prev || now_prev) && self.generation == target_prev_gen {
            let _ = dispatch_event(cx, &self.service, Event::GroupGone { generation: self.generation });
        }
        Ok(Done {}.into())
    }
}
impl Unasked for AfterSignal {
    fn still(&self, cx: &Cx<'_>) -> bool {
        let Some(rt) = cx.model[Services].runtime.get(&self.service) else {
            return false;
        };
        if rt.unread_life {
            return false;
        }
        let life = cx.model[Services].lives.get(&self.service);
        if self.is_cleanup {
            return rt.machine.prev && rt.machine.prev_gen == self.generation && life.and_then(|l| l.prev_leader) == self.leader;
        }
        if rt.machine.status != Status::Stopping {
            return false;
        }
        (rt.machine.live && rt.machine.generation == self.generation && life.and_then(|l| l.leader) == self.leader)
            || (!rt.machine.live && rt.machine.prev && rt.machine.prev_gen == self.generation && life.and_then(|l| l.prev_leader) == self.leader)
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
    let timeout = if rt.machine.status == Status::Starting { PROBE_STARTING_TIMEOUT } else { PROBE_RUNNING_TIMEOUT };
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
        if rt.unread_life || !rt.machine.live || rt.machine.generation != self.generation {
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

/// Inspects a service's lock/leader to discover whether an `Away` or post-exit `Stopping` group is already gone.
pub(crate) fn queue_inspect(cx: &mut Cx<'_>, id: &ServiceId) {
    let Some(rec) = cx.model[Services].services.get(id) else {
        return;
    };
    let Some(lock) = spec::lock_path(cx.model.engine.data(), &rec.slug) else {
        return;
    };
    let Some(rt) = cx.model[Services].runtime.get(id) else {
        return;
    };
    let leader = cx.model[Services].lives.get(id).and_then(|l| l.leader.or(l.prev_leader));
    // An `Away` service whose leader PID was never delivered by `Runs` CANNOT be proved dead from a free lock alone
    // (the child may have closed fd 100 or not started yet): stay safely `Away` until the holder accounts for it.
    if rt.machine.status == Status::Away && leader.is_none() {
        return;
    }
    let generation = rt.machine.generation;
    let _ = cx.begin(on::work(InspectWork { lock, leader }), AfterInspect { service: id.clone(), generation, checked_leader: leader });
}

#[derive(Debug, Clone, PartialEq)]
struct AfterInspect {
    service: ServiceId,
    generation: u64,
    checked_leader: Option<ProcessId>,
}

impl Step for AfterInspect {
    type Came = ServiceProcess;
    type Reply = Done;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<ServiceProcess, Refusal>) -> Outcome<Done> {
        let Ok(proc_state) = came else {
            return Ok(Done {}.into());
        };
        let Some(rt) = cx.model[Services].runtime.get(&self.service) else {
            return Ok(Done {}.into());
        };
        if rt.unread_life || rt.machine.generation != self.generation {
            return Ok(Done {}.into());
        }
        // Only act when proven completely gone (`!may_run`); in doubt it stays Away / Stopping!
        if !proc_state.may_run() {
            if rt.machine.status == Status::Away {
                // Only convert `Away -> HolderGone/GroupGone` when a concrete leader PID was verified dead too.
                if self.checked_leader.is_none() {
                    return Ok(Done {}.into());
                }
                if let Some(mut life) = cx.model[Services].lives.get(&self.service).cloned() {
                    if let Some(child) = life.child.take() {
                        launch::let_go(cx, child);
                    }
                    life.leader = None;
                    life.prev_leader = None;
                    cx.model[Services].lives.insert(self.service.clone(), life);
                }
                let _ = dispatch_event(cx, &self.service, Event::HolderGone);
                let _ = dispatch_event(cx, &self.service, Event::GroupGone { generation: self.generation });
            } else if rt.machine.status == Status::Stopping && !rt.machine.live && rt.machine.prev {
                let prev_gen = rt.machine.prev_gen;
                // Do not open the gate to a replacement generation while a signal worker for `prev_gen` is already executing!
                if cx.is_at_work(|s: &AfterSignal| s.service == self.service && s.generation == prev_gen) {
                    return Ok(Done {}.into());
                }
                let _ = dispatch_event(cx, &self.service, Event::GroupGone { generation: prev_gen });
            }
        }
        Ok(Done {}.into())
    }
}
impl Unasked for AfterInspect {
    fn still(&self, cx: &Cx<'_>) -> bool {
        let Some(rt) = cx.model[Services].runtime.get(&self.service) else {
            return false;
        };
        if rt.unread_life || rt.machine.generation != self.generation {
            return false;
        }
        (rt.machine.status == Status::Away && self.checked_leader.is_some()) || (rt.machine.status == Status::Stopping && !rt.machine.live && rt.machine.prev)
    }
}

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

fn current_facts(cx: &Cx<'_>) -> Facts {
    let holder = if cx.model[Terminals].holder().is_some() { HolderState::Attached } else { HolderState::None };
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
    let status = model[Services].runtime.get(id).map_or(Status::Stopped, |rt| rt.machine.status).as_wire(changed);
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
