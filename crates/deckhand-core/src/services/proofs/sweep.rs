//! Bounded exhaustive BFS state-space sweep driving the REAL `Machine` reducer,
//! REAL `Life` durable round-trip (`from_machine` + JSON + `restore_slot_and_desired`),
//! REAL unified `reconcile_attach` + `try_retire`, and REAL production `eligible_for_signal`
//! against an independent synthetic OS + async worker-pool oracle.
//!
//! Splits submission, OS spawn, PID delivery, worker admission (`still`), execution (`is_at_work`),
//! completion, timeout, `QueueFull`, holder death/replacement, core crash, and OS reboot.
//!
//! BFS deduplication keys by full worker state `(generation, target, kind, phase, result)`,
//! pending retry, and escalation state; coverage counters increment strictly post-deduplication
//! on actually explored successors.

use std::collections::{HashSet, VecDeque};

use deckhand_holder_wire::{ChildKey, Instance, launch::Attempt};
use deckhand_protocol::{
    activity::Exit,
    plugin::{RestartPolicy, StartPolicy},
    text::{Sha256, Wall},
};

use crate::{
    engine::io::{LockOccupancy, ObservedProc, ProcessId, ServiceReceipt, eligible_for_signal},
    services::{
        DesiredAction, Event, Facts, GenerationSlot, HolderState, Life, Machine, StartReason, Status,
        approve::{Record, hash_short, spec_hash},
        health::CLEANUP_RETRY_MS,
        run::{AttachFate, ControlKind, ControlOutcome},
    },
};

/// Independent synthetic OS process managed by our oracle (NOT shared with `Machine`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct OsLeader {
    generation: u64,
    child: ChildKey,
    holder: Instance,
    boot: u8,
    id: ProcessId,
    holds_lock_100: bool,
    ignores_term: bool,
    alive: bool,
    pid_delivered: bool,
}

/// The kernel's decision, independent of the supervisor's slot and holder reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Gate {
    Absent,
    Undecided,
    Prepared,
    Cancelled,
    Retired,
}

/// Independent synthetic OS state.
#[derive(Debug, Clone, PartialEq, Eq)]
struct OsOracle {
    gate: Gate,
    boot: u8,
    holder_id: u8,
    holder_attached: bool,
    /// All service leaders spawned in this OS (live or recently ended).
    leaders: Vec<OsLeader>,
    /// Detached daemonized descendant holding exclusive `flock` at fd 100 after leader exit.
    detached_lock_holder: Option<(u64, ProcessId)>,
    /// Stranger reusing a dead leader's pgid (different pid/born): MUST NEVER be signalled.
    reused_group_stranger: Option<(u32, u64, u32)>,
    /// Unrelated process with `run.lock` open on a low fd: MUST NEVER be signalled.
    foreign_low_fd_reader: bool,
    /// Unrelated process with `run.lock` open on fd 100 WITHOUT flock: MUST NEVER be signalled.
    foreign_unlocked_fd100: bool,
    /// Unrelated process holding SHARED (`LOCK_SH`) flock on `run.lock` at fd 100: MUST NEVER be signalled.
    foreign_shared_lock_100: bool,
    /// Unrelated process that reacquired EXCLUSIVE (`LOCK_EX`) flock on reusable `run.lock` at fd 100: MUST NEVER be signalled!
    foreign_exclusive_reacquirer_100: bool,
    /// Next unique PID / ChildKey allocator.
    next_id: u32,
}

impl OsOracle {
    fn new() -> Self {
        Self {
            gate: Gate::Absent,
            boot: 1,
            holder_id: 1,
            holder_attached: true,
            leaders: Vec::new(),
            detached_lock_holder: None,
            reused_group_stranger: None,
            foreign_low_fd_reader: true,
            foreign_unlocked_fd100: true,
            foreign_shared_lock_100: false,
            foreign_exclusive_reacquirer_100: false,
            next_id: 100,
        }
    }

    fn holder(&self) -> Instance {
        Instance([self.holder_id; 16])
    }

    fn boot_str(&self) -> String {
        format!("boot-{}", self.boot)
    }

    fn live_leaders(&self) -> Vec<&OsLeader> {
        self.leaders.iter().filter(|l| l.alive).collect()
    }

    fn lock_occupancy(&self) -> LockOccupancy {
        let exclusive = self.leaders.iter().any(|l| l.alive && l.holds_lock_100) || self.detached_lock_holder.is_some() || self.foreign_exclusive_reacquirer_100;
        if exclusive {
            LockOccupancy::Exclusive { dev: 1, ino: 1 }
        } else if self.foreign_shared_lock_100 {
            LockOccupancy::Shared
        } else {
            LockOccupancy::Free
        }
    }

    fn leader_alive(&self, leader: Option<ProcessId>) -> bool {
        let Some(l) = leader else { return false };
        self.leaders.iter().any(|p| p.alive && p.id == l)
    }

    fn inspect(&self, leader: Option<ProcessId>) -> ControlOutcome {
        if self.leader_alive(leader) || self.detached_lock_holder.is_some() {
            ControlOutcome::LeaderLiveOrUncertain
        } else if self.lock_occupancy().is_held() {
            ControlOutcome::UnverifiedLockHeld
        } else {
            ControlOutcome::Gone
        }
    }

    /// Executes an OS signal pass using the **REAL production `eligible_for_signal`** predicate!
    /// Returns `Err` if ANY stranger (reused-group, low-fd reader, unlocked fd-100, shared-lock fd-100,
    /// or unrelated exclusive reacquirer on reusable `run.lock`) is selected!
    fn execute(&mut self, worker: &ControlWorker, fault: Option<Fault>) -> Result<ControlOutcome, String> {
        let kind = worker.kind;
        if kind == ControlKind::Recover && self.gate == Gate::Undecided {
            self.gate = Gate::Cancelled;
        }
        let leader = match self.gate {
            Gate::Prepared => {
                let owner = self.leaders.iter().find(|l| l.child == worker.child && l.generation == worker.generation && l.boot == self.boot).ok_or("wrong generation inspected")?;
                if worker.leader.is_some_and(|pid| pid != owner.id) {
                    return Err("stale leader check".into());
                }
                Some(owner.id)
            }
            Gate::Cancelled if worker.leader.is_none() => None,
            Gate::Retired if kind == ControlKind::Retire => return Ok(ControlOutcome::Gone),
            _ => return Ok(ControlOutcome::UnverifiedLockHeld),
        };
        if kind == ControlKind::Retire {
            let state = self.inspect(leader);
            if state == ControlOutcome::Gone {
                self.gate = Gate::Retired;
            }
            return Ok(state);
        }
        if leader.is_none() {
            return Ok(self.inspect(None));
        }

        let leader_alive = self.leader_alive(leader);
        let lock = self.lock_occupancy();

        if kind == ControlKind::Inspect {
            return Ok(self.inspect(leader));
        }

        // Verify ALL strangers are rejected by the REAL production `eligible_for_signal`!
        if self.foreign_low_fd_reader {
            let obs = ObservedProc { pid: 9001, born: 1, group: 9001, holds_exclusive_lock_100: false };
            let hit = eligible_for_signal(obs, 1, leader, leader_alive, lock) || matches!(fault, Some(Fault::SignalForeignReader));
            if hit {
                return Err("signalled unrelated low-fd reader on run.lock".into());
            }
        }
        if self.foreign_unlocked_fd100 {
            let obs = ObservedProc { pid: 9002, born: 1, group: 9002, holds_exclusive_lock_100: false };
            let hit = eligible_for_signal(obs, 1, leader, leader_alive, lock) || matches!(fault, Some(Fault::SignalUnlockedFd100));
            if hit {
                return Err("signalled unrelated unlocked fd-100 opener on run.lock".into());
            }
        }
        if self.foreign_shared_lock_100 {
            let obs = ObservedProc { pid: 9003, born: 1, group: 9003, holds_exclusive_lock_100: true };
            let hit = eligible_for_signal(obs, 1, leader, leader_alive, lock) || matches!(fault, Some(Fault::SignalSharedLock100));
            if hit {
                return Err("signalled shared-lock (LOCK_SH) fd-100 holder".into());
            }
        }
        if self.foreign_exclusive_reacquirer_100 {
            // Unrelated process that acquired `LOCK_EX` on reusable `run.lock` at fd 100 after leader exited:
            // reusable lock alone MUST NEVER authorize signaling!
            let obs = ObservedProc { pid: 9004, born: 1, group: 9004, holds_exclusive_lock_100: true };
            let hit = eligible_for_signal(obs, 1, leader, leader_alive, lock) || matches!(fault, Some(Fault::SignalForeignExclusiveReacquirer));
            if hit {
                return Err("signalled unrelated exclusive fd-100 reacquirer on reusable run.lock".into());
            }
        }
        if let Some((spid, sborn, sgroup)) = self.reused_group_stranger {
            let obs = ObservedProc { pid: spid, born: sborn, group: sgroup, holds_exclusive_lock_100: false };
            if eligible_for_signal(obs, 1, leader, leader_alive, lock) {
                return Err(format!("signalled stranger pid={spid} born={sborn} reusing dead group={sgroup}"));
            }
        }

        // Apply signal to every live service leader selected by REAL `eligible_for_signal`.
        for proc in &mut self.leaders {
            if !proc.alive {
                continue;
            }
            let obs = ObservedProc { pid: proc.id.pid, born: proc.id.started, group: proc.id.pid, holds_exclusive_lock_100: proc.holds_lock_100 };
            if eligible_for_signal(obs, 1, leader, leader_alive, lock) && (matches!(kind, ControlKind::Kill | ControlKind::Recover) || !proc.ignores_term) {
                proc.alive = false;
            }
        }

        // Only the genuine inheritor carries this gate's witness, never a foreign reacquirer.
        if let Some((generation, _)) = self.detached_lock_holder
            && generation == worker.generation
        {
            self.detached_lock_holder = None;
        }

        Ok(self.inspect(leader))
    }
}

/// Separate queued vs executing async worker state (models `still()` admission vs `Cx::is_at_work`!).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum WorkerPhase {
    Queued,
    /// Executing on a worker thread (already passed `still()`).
    Executing,
    /// Step timed out (`AT_MOST`) while worker thread is STILL executing (`Cx::is_at_work == true`!).
    TimedOutStillRunning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ControlWorker {
    child: ChildKey,
    generation: u64,
    kind: ControlKind,
    leader: Option<ProcessId>,
    phase: WorkerPhase,
    /// Captured OS result once worker finished executing (awaiting step delivery).
    result: Option<ControlOutcome>,
}

/// Deduplication key for one in-flight control worker (generation, target, kind, phase, result).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct WorkerKey {
    generation: u64,
    has_target: bool,
    target_matches_slot: bool,
    kind: ControlKind,
    phase: WorkerPhase,
    result: Option<ControlOutcome>,
}

/// Tracks the post-dedup timeout-drain witness for a generation's worker lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum TimeoutWitness {
    None,
    /// Worker admitted (`Queued -> Executing`) for `generation`.
    Admitted(u64),
    /// Admitted worker timed out (`Executing -> TimedOutStillRunning`) for `generation`;
    /// must NOT observe retirement or replacement while active.
    TimedOut(u64),
    /// Timed-out worker finished late OS execution and exited for `generation` (no intervening retirement/replacement).
    LateExecuted(u64),
    /// Generation drained cleanly to `Vacant` after late execution without intervening retirement/replacement.
    Drained,
}

/// Tracks the post-dedup admission -> execution -> completion witness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum NormalWorkerWitness {
    None,
    Admitted(u64),
    Executed(u64),
    Completed,
}

/// Deliberate faults to prove the real-reducer sweep catches every critical regression RED!
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    /// Bypass replacement-holder `Away` protection for unknown-PID child.
    DiscardUnknownPidOnReplacementHolder,
    /// Retire `Draining` to `Vacant` while a control worker is still executing (`is_at_work`).
    RetireWhileWorkerExecuting,
    /// Drop cleanup obligation on `QueueFull` for `restart = "never"`.
    DropCleanupOnQueueFull,
    /// Signal an unrelated low-fd reader.
    SignalForeignReader,
    /// Signal an unlocked fd-100 opener.
    SignalUnlockedFd100,
    /// Signal a shared-lock (`LOCK_SH`) fd-100 holder.
    SignalSharedLock100,
    /// Signal an unrelated exclusive (`LOCK_EX`) reacquirer on reusable `run.lock`.
    SignalForeignExclusiveReacquirer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Harness {
    m: Machine,
    approved_sha: Sha256,
    now: u64,
    os: OsOracle,
    /// Queued or executing control workers (real code guarantees at most 1!).
    workers: Vec<ControlWorker>,
    control_retry_at: Option<u64>,
    programs_queue_full: bool,
    pending_submit_spawn: Option<u64>,
    stop_all_timed_out: bool,
    after_timeout_finish: bool,
    normal_witness: NormalWorkerWitness,
    timeout_witness: TimeoutWitness,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct StateKey {
    start: StartPolicy,
    restart: RestartPolicy,
    gate: Gate,
    has_receipt: bool,
    original_holder: bool,
    pending_fork: bool,
    timeout_witness: TimeoutWitness,
    status: Status,
    desired: DesiredAction,
    stopped_by_user: bool,
    has_leader: bool,
    has_detached: bool,
    foreign_shared_lock_100: bool,
    foreign_exclusive_reacquirer_100: bool,
    programs_queue_full: bool,
    stop_all_timed_out: bool,
    after_timeout_finish: bool,
    has_control_retry: bool,
    has_kill_at: bool,
    has_stop_all_kill_at: bool,
    shutting_down: bool,
    draining_flags: u8,
    slot_tag: u8,
    live_os: u8,
    rebooted: bool,
    workers: Vec<WorkerKey>,
    holder_attached: bool,
}

impl Harness {
    fn new(restart: RestartPolicy, start: StartPolicy) -> Self {
        let rec = dummy_record(restart, start, false, 0);
        let sha = rec.approved.hash();
        let short = hash_short(&sha);
        Self {
            m: Machine::new(short, restart, start, false),
            approved_sha: sha,
            now: 1,
            os: OsOracle::new(),
            workers: Vec::new(),
            control_retry_at: None,
            programs_queue_full: false,
            pending_submit_spawn: None,
            stop_all_timed_out: false,
            after_timeout_finish: false,
            normal_witness: NormalWorkerWitness::None,
            timeout_witness: TimeoutWitness::None,
        }
    }

    fn facts(&self) -> Facts {
        let holder = if self.os.holder_attached { HolderState::Attached } else { HolderState::None };
        Facts { now: self.now, holder, env_ready: true }
    }

    fn control_busy(&self) -> bool {
        !self.workers.is_empty()
    }

    fn executing_count(&self) -> usize {
        self.workers.iter().filter(|w| matches!(w.phase, WorkerPhase::Executing | WorkerPhase::TimedOutStillRunning)).count()
    }

    fn still_admits(&self, w: &ControlWorker) -> bool {
        self.m.accepts_control(w.generation, w.child, w.kind, w.leader)
    }

    fn drive_control_and_retire(&mut self, fault: Option<Fault>) {
        let attached = self.os.holder_attached.then(|| self.os.holder());
        let Some((generation, kind, leader)) = self.m.next_control(attached) else { return };
        let child = self.m.receipt.as_ref().unwrap().child;
        if self.control_busy() {
            self.control_retry_at = Some(self.now.saturating_add(CLEANUP_RETRY_MS));
            return;
        }
        if self.programs_queue_full {
            if matches!(fault, Some(Fault::DropCleanupOnQueueFull)) {
                // Planted fault: silently drops cleanup obligation on QueueFull!
                if let GenerationSlot::Draining { control_owed, .. } = &mut self.m.slot {
                    *control_owed = false;
                }
                self.control_retry_at = None;
                return;
            }
            self.control_retry_at = Some(self.now.saturating_add(CLEANUP_RETRY_MS));
            return;
        }
        if let GenerationSlot::Draining { needs_inspect, .. } = &mut self.m.slot
            && kind == ControlKind::Inspect
        {
            *needs_inspect = false;
        }
        self.control_retry_at = None;
        self.workers.push(ControlWorker { child, generation, kind, leader, phase: WorkerPhase::Queued, result: None });
    }

    fn key(&self) -> StateKey {
        let live_os = self.os.live_leaders().len() as u8;
        let slot_leader = self.m.slot.leader();
        let has_leader = slot_leader.is_some();
        let has_detached = self.os.detached_lock_holder.is_some();
        let (slot_tag, draining_flags) = match &self.m.slot {
            GenerationSlot::Vacant => (0, 0),
            GenerationSlot::Preparing { .. } => (1, 0),
            GenerationSlot::Submitted { .. } => (2, 0),
            GenerationSlot::Running { .. } => (3, 0),
            GenerationSlot::Draining { leader_live, stopping, proven_never_ran, proven_gone, control_owed, needs_inspect, want_kill, .. } => {
                let flags = u8::from(*leader_live)
                    | (u8::from(*stopping) << 1)
                    | (u8::from(*proven_never_ran) << 2)
                    | (u8::from(*proven_gone) << 3)
                    | (u8::from(*control_owed) << 4)
                    | (u8::from(*needs_inspect) << 5)
                    | (u8::from(*want_kill) << 6);
                (if *leader_live { 4 } else { 5 }, flags)
            }
            GenerationSlot::Unresolved { .. } => (6, 0),
        };
        let workers = self
            .workers
            .iter()
            .map(|w| WorkerKey { generation: w.generation, has_target: w.leader.is_some(), target_matches_slot: w.leader == slot_leader, kind: w.kind, phase: w.phase, result: w.result })
            .collect();
        StateKey {
            start: self.m.start,
            restart: self.m.restart,
            gate: self.os.gate,
            has_receipt: self.m.receipt.is_some(),
            original_holder: self.m.receipt.as_ref().is_some_and(|r| r.holder == self.os.holder()),
            pending_fork: self.pending_submit_spawn.is_some(),
            timeout_witness: self.timeout_witness,
            status: self.m.status(),
            desired: self.m.desired,
            stopped_by_user: self.m.stopped_by_user,
            has_leader,
            has_detached,
            foreign_shared_lock_100: self.os.foreign_shared_lock_100,
            foreign_exclusive_reacquirer_100: self.os.foreign_exclusive_reacquirer_100,
            programs_queue_full: self.programs_queue_full,
            stop_all_timed_out: self.stop_all_timed_out,
            after_timeout_finish: self.after_timeout_finish,
            has_control_retry: self.control_retry_at.is_some(),
            has_kill_at: self.m.kill_at.is_some(),
            has_stop_all_kill_at: self.m.stop_all_kill_at.is_some(),
            shutting_down: self.m.shutting_down,
            draining_flags,
            slot_tag,
            live_os,
            rebooted: self.os.boot > 1,
            workers,
            holder_attached: self.os.holder_attached,
        }
    }

    /// Asserts ALL hard invariants against the real `Machine` + independent OS oracle!
    fn check_invariants(&self) -> Result<(), String> {
        self.m.check().map_err(|e| format!("Machine::check failed: {e}"))?;

        // 1. NEVER more than one live service leader in the OS!
        let live = self.os.live_leaders();
        if live.len() > 1 {
            return Err(format!("DUPLICATE SPAWN: {} live service leaders in OS: {live:?}", live.len()));
        }

        // 2. NEVER more than one executing control worker at a time!
        if self.executing_count() > 1 {
            return Err(format!("OVERLAPPING DESTRUCTION: {} executing control workers", self.executing_count()));
        }

        // 3. NEVER spawn or run a replacement while a previous generation's control worker is executing!
        if let Some(cur_gen) = self.m.slot.generation()
            && matches!(self.m.slot, GenerationSlot::Preparing { .. } | GenerationSlot::Submitted { .. } | GenerationSlot::Running { .. })
            && self.workers.iter().any(|w| w.generation != cur_gen && matches!(w.phase, WorkerPhase::Executing | WorkerPhase::TimedOutStillRunning))
        {
            return Err(format!("UNSAFE REPLACEMENT: gen {cur_gen} active while older control worker is still executing: {:?}", self.workers));
        }

        // 3b. NEVER retire to `Vacant` while ANY executing or timed-out control worker is still running!
        if matches!(self.m.slot, GenerationSlot::Vacant) && self.executing_count() > 0 {
            return Err(format!("UNSAFE RETIREMENT: slot became Vacant while control worker still executing: {:?}", self.workers));
        }

        // A missing PID authorizes no signal. Recover must first settle the gate;
        // Retire must have durable proof, with no surviving process or unsettled fork.
        for w in &self.workers {
            if w.leader.is_none() && !matches!(w.kind, ControlKind::Recover | ControlKind::Retire) {
                return Err(format!("SIGNALLED UNIDENTIFIED CHILD: {w:?} while slot={:?}", self.m.slot));
            }
            if !self.m.receipt.as_ref().is_some_and(|r| r.child == w.child && r.attempt.attempt == w.generation) {
                return Err("worker not bound to this receipt".into());
            }
            if w.kind == ControlKind::Retire
                && (!matches!(self.m.slot, GenerationSlot::Draining { proven_gone: true, .. }) || !live.is_empty() || self.os.detached_lock_holder.is_some() || self.os.gate == Gate::Undecided)
            {
                return Err("retired without settled decision and absence proof".into());
            }
        }
        if matches!(self.m.slot, GenerationSlot::Vacant | GenerationSlot::Preparing { .. }) && !matches!(self.os.gate, Gate::Absent | Gate::Retired) {
            return Err("dropped a generation before retiring its gate".into());
        }

        // 5. NO UNACCOUNTED SURVIVOR: if a live leader exists in the OS, Machine.slot MUST NOT be Vacant!
        if !live.is_empty() && matches!(self.m.slot, GenerationSlot::Vacant) {
            return Err(format!("UNACCOUNTED SURVIVOR: OS has live leader {live:?} while slot is Vacant"));
        }

        // 6. NO REPLACEMENT WHILE OLD LOCK/DETACHED CHILD OR UNRELATED EXCLUSIVE REACQUIRER LIVES:
        if let Some((dgen, _)) = self.os.detached_lock_holder
            && let Some(cur_gen) = self.m.slot.generation()
            && matches!(self.m.slot, GenerationSlot::Submitted { .. } | GenerationSlot::Running { .. })
            && cur_gen != dgen
        {
            return Err(format!("SPAWNED BESIDE LOCK: gen {cur_gen} running while gen {dgen} detached lock holder still lives"));
        }
        if self.os.foreign_exclusive_reacquirer_100 && matches!(self.m.slot, GenerationSlot::Submitted { .. } | GenerationSlot::Running { .. }) {
            return Err("SPAWNED BESIDE UNRELATED EXCLUSIVE LOCK: lock fence violated".into());
        }

        // 7. CLEANUP OBLIGATION NOT DROPPED: if detached lock holder lives while Draining (not after StopAllTimeout),
        // there must be either an active worker, a retry timer, or `control_owed`!
        if self.os.detached_lock_holder.is_some()
            && !self.stop_all_timed_out
            && let GenerationSlot::Draining { control_owed, stopping: false, .. } = &self.m.slot
            && !control_owed
            && self.workers.is_empty()
            && self.control_retry_at.is_none()
            && self.m.status() == Status::Stopped
            && !self.m.shutting_down
        {
            return Err("DROPPED CLEANUP OBLIGATION: detached fd-100 child left stranded with no worker and no retry".into());
        }

        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    UserStart,
    UserStop,
    UserRestart,
    UserDelete,
    StopAll,
    StopAllTimeout,
    PreSpawnSubmit,
    OsSpawnChild { close_fd100: bool, ignores_term: bool },
    DeliverPid,
    HolderLaunchFail,
    ChildExits { with_detached_lock: bool },
    AdmitWorker,
    ExecuteWorker,
    CompleteWorker,
    TimeoutWorkerStillRunning,
    TimedOutWorkerFinishes,
    ToggleQueueFull,
    RetryDue,
    TickKillOrBackoff,
    HolderDisconnect,
    HolderReconnectSame,
    HolderDiesAndReplaced,
    CoreCrashAndReattach,
    Reboot,
}

const ALL_ACTIONS: [Action; 25] = [
    Action::UserStart,
    Action::UserStop,
    Action::UserRestart,
    Action::UserDelete,
    Action::StopAll,
    Action::StopAllTimeout,
    Action::PreSpawnSubmit,
    Action::OsSpawnChild { close_fd100: false, ignores_term: false },
    Action::OsSpawnChild { close_fd100: true, ignores_term: false },
    Action::OsSpawnChild { close_fd100: false, ignores_term: true },
    Action::DeliverPid,
    Action::HolderLaunchFail,
    Action::ChildExits { with_detached_lock: false },
    Action::ChildExits { with_detached_lock: true },
    Action::AdmitWorker,
    Action::ExecuteWorker,
    Action::CompleteWorker,
    Action::TimeoutWorkerStillRunning,
    Action::TimedOutWorkerFinishes,
    Action::ToggleQueueFull,
    Action::RetryDue,
    Action::TickKillOrBackoff,
    Action::HolderDisconnect,
    Action::HolderReconnectSame,
    Action::HolderDiesAndReplaced,
];

/// Transition facts recorded during `apply_action`, merged into `Coverage` ONLY AFTER
/// BFS deduplication accepts the successor (`if visited.insert(next.key())`).
#[derive(Default, Debug, Clone, Copy)]
struct StepHits {
    recovered_prepared: bool,
    recovered_cancelled: bool,
    late_prepared: bool,
    late_exec_fenced: bool,
    retired: bool,
    restored_gate: bool,

    submitted_without_pid_survived_holder_death: bool,
    reused_group_stranger_spared: bool,
    unrelated_exclusive_reacquirer_spared: bool,
    queue_full_cleanup_recovered: bool,
    timed_out_worker_fenced_retire: bool,
    crash_roundtrip_reconciled: bool,
    reboot_retired_unresolved: bool,
    worker_admit_exec_complete_witness: bool,
    worker_timeout_late_exec_drain_witness: bool,
}

#[derive(Default, Debug)]
struct Coverage {
    recovered_prepared: usize,
    recovered_cancelled: usize,
    late_prepared: usize,
    late_exec_fenced: usize,
    retired: usize,
    restored_gate: usize,

    states: usize,
    receipts: usize,
    submitted_without_pid_survived_holder_death: usize,
    reused_group_stranger_spared: usize,
    unrelated_exclusive_reacquirer_spared: usize,
    queue_full_cleanup_recovered: usize,
    timed_out_worker_fenced_retire: usize,
    crash_roundtrip_reconciled: usize,
    reboot_retired_unresolved: usize,
    worker_admit_exec_complete_witness: usize,
    worker_timeout_late_exec_drain_witness: usize,
}

impl Coverage {
    fn record(&mut self, hits: StepHits) {
        self.recovered_prepared += usize::from(hits.recovered_prepared);
        self.recovered_cancelled += usize::from(hits.recovered_cancelled);
        self.late_prepared += usize::from(hits.late_prepared);
        self.late_exec_fenced += usize::from(hits.late_exec_fenced);
        self.retired += usize::from(hits.retired);
        self.restored_gate += usize::from(hits.restored_gate);

        self.submitted_without_pid_survived_holder_death += usize::from(hits.submitted_without_pid_survived_holder_death);
        self.reused_group_stranger_spared += usize::from(hits.reused_group_stranger_spared);
        self.unrelated_exclusive_reacquirer_spared += usize::from(hits.unrelated_exclusive_reacquirer_spared);
        self.queue_full_cleanup_recovered += usize::from(hits.queue_full_cleanup_recovered);
        self.timed_out_worker_fenced_retire += usize::from(hits.timed_out_worker_fenced_retire);
        self.crash_roundtrip_reconciled += usize::from(hits.crash_roundtrip_reconciled);
        self.reboot_retired_unresolved += usize::from(hits.reboot_retired_unresolved);
        self.worker_admit_exec_complete_witness += usize::from(hits.worker_admit_exec_complete_witness);
        self.worker_timeout_late_exec_drain_witness += usize::from(hits.worker_timeout_late_exec_drain_witness);
    }
}

fn apply_action(h: &mut Harness, act: Action, fault: Option<Fault>) -> Result<Option<StepHits>, String> {
    h.now += 100;
    let f = h.facts();
    let mut hits = StepHits::default();
    let applied = match act {
        Action::UserStart => {
            h.stop_all_timed_out = false;
            if let Ok(fx) = h.m.step(Event::Start, f)
                && !fx.is_empty()
            {
                h.drive_control_and_retire(fault);
            }
            true
        }
        Action::UserStop => {
            let _ = h.m.step(Event::Stop, f);
            h.drive_control_and_retire(fault);
            true
        }
        Action::UserRestart => {
            h.stop_all_timed_out = false;
            let _ = h.m.step(Event::Restart, f);
            h.drive_control_and_retire(fault);
            true
        }
        Action::UserDelete => {
            h.stop_all_timed_out = false;
            let _ = h.m.step(Event::Delete, f);
            h.drive_control_and_retire(fault);
            true
        }
        Action::StopAll => {
            let _ = h.m.step(Event::StopAll, f);
            h.drive_control_and_retire(fault);
            true
        }
        Action::StopAllTimeout => {
            if !h.m.shutting_down {
                return Ok(None);
            }
            h.stop_all_timed_out = true;
            let _ = h.m.step(Event::StopAllTimeout, f);
            true
        }
        Action::PreSpawnSubmit => {
            let GenerationSlot::Preparing { generation, .. } = h.m.slot else {
                return Ok(None);
            };
            if !h.os.holder_attached || h.m.shutting_down {
                return Ok(None);
            }
            // PreSpawn checks lock occupancy before submitting to holder!
            if h.os.lock_occupancy().is_held() {
                let _ = h.m.step(Event::SpawnFailed { matches: true, generation }, f);
                return Ok(Some(hits));
            }
            h.os.next_id += 1;
            let ck = ChildKey::new(u64::from(h.os.next_id)).expect("non-zero");
            let ok = h.m.record_submitted(generation, h.os.boot_str(), Some(h.os.holder()), ck, h.approved_sha, h.now);
            if ok {
                h.m.receipt = Some(ServiceReceipt {
                    attempt: Attempt { directory: format!("/synthetic/.start-{generation}"), device: 1, inode: ck.get(), attempt: generation },
                    holder: h.os.holder(),
                    child: ck,
                });
                h.os.gate = Gate::Undecided;
                h.pending_submit_spawn = Some(generation);
            }
            ok
        }
        Action::OsSpawnChild { close_fd100, ignores_term } => {
            let Some(generation) = h.pending_submit_spawn.take() else { return Ok(None) };
            let Some(receipt) = &h.m.receipt else { return Ok(None) };
            let (child, holder) = (receipt.child, receipt.holder);
            if h.os.gate == Gate::Cancelled {
                hits.late_exec_fenced = true;
                return Ok(Some(hits));
            }
            if h.os.gate != Gate::Undecided || (!matches!(h.m.slot, GenerationSlot::Submitted { .. }) && holder == h.os.holder()) {
                return Ok(None);
            }
            hits.late_prepared = holder != h.os.holder();
            h.os.gate = Gate::Prepared;
            h.os.next_id += 1;
            let pid = ProcessId { pid: h.os.next_id, started: h.now };
            h.os.leaders.push(OsLeader { generation, child, holder, boot: h.os.boot, id: pid, holds_lock_100: !close_fd100, ignores_term, alive: true, pid_delivered: false });
            true
        }
        Action::DeliverPid => {
            let Some(pos) = h.os.leaders.iter().position(|l| l.alive && !l.pid_delivered && l.holder == h.os.holder()) else {
                return Ok(None);
            };
            if !h.os.holder_attached {
                return Ok(None);
            }
            h.os.leaders[pos].pid_delivered = true;
            let child = h.os.leaders[pos].child;
            let pid = h.os.leaders[pos].id;
            let fx = h.m.record_leader_known(child, pid, h.now);
            if !fx.is_empty() {
                h.drive_control_and_retire(fault);
            }
            true
        }
        Action::HolderLaunchFail => {
            let GenerationSlot::Submitted { child, .. } = h.m.slot else {
                return Ok(None);
            };
            if h.os.leaders.iter().any(|l| l.child == child && l.alive) || !h.os.holder_attached {
                return Ok(None);
            }
            let busy = if matches!(fault, Some(Fault::RetireWhileWorkerExecuting)) { false } else { h.control_busy() };
            h.pending_submit_spawn = None;
            let _ = h.m.record_launch_failed(child, busy, f);
            h.drive_control_and_retire(fault);
            true
        }
        Action::ChildExits { with_detached_lock } => {
            let Some(pos) = h.os.leaders.iter().position(|l| l.alive) else {
                return Ok(None);
            };
            let leader = h.os.leaders[pos].clone();
            h.os.leaders[pos].alive = false;
            // Spawn a stranger reusing the dead leader's process group with a new PID & birth time!
            h.os.next_id += 1;
            h.os.reused_group_stranger = Some((h.os.next_id, h.now + 1, leader.id.pid));
            if with_detached_lock && leader.holds_lock_100 {
                h.os.next_id += 1;
                h.os.detached_lock_holder = Some((leader.generation, ProcessId { pid: h.os.next_id, started: h.now }));
            }
            if h.os.holder_attached && leader.holder == h.os.holder() && leader.pid_delivered {
                let _ = h.m.step(Event::Exited { exit: Some(Exit::Code(0)), port_held: false, generation: leader.generation }, f);
                if matches!(fault, Some(Fault::RetireWhileWorkerExecuting)) && h.executing_count() > 0 && h.os.inspect(Some(leader.id)) == ControlOutcome::Gone {
                    // Planted R2 #5 fault: retire Draining while an older SignalWork is STILL executing!
                    h.m.receipt = None;
                    let _ = h.m.step(Event::GroupGone { generation: leader.generation }, f);
                }
                h.drive_control_and_retire(fault);
            }
            true
        }
        Action::AdmitWorker => {
            let Some(pos) = h.workers.iter().position(|w| w.phase == WorkerPhase::Queued) else {
                return Ok(None);
            };
            let w = h.workers[pos].clone();
            if !h.still_admits(&w) {
                h.workers.remove(pos);
                return Ok(Some(hits));
            }
            h.workers[pos].phase = WorkerPhase::Executing;
            if h.normal_witness == NormalWorkerWitness::None {
                h.normal_witness = NormalWorkerWitness::Admitted(w.generation);
            }
            if h.timeout_witness == TimeoutWitness::None {
                h.timeout_witness = TimeoutWitness::Admitted(w.generation);
            }
            true
        }
        Action::ExecuteWorker => {
            let Some(pos) = h.workers.iter().position(|w| w.phase == WorkerPhase::Executing && w.result.is_none()) else {
                return Ok(None);
            };
            let w = h.workers[pos].clone();
            let had_stranger = h.os.reused_group_stranger.is_some();
            let had_reacquirer = h.os.foreign_exclusive_reacquirer_100;
            let outcome = h.os.execute(&w, fault)?;
            hits.recovered_prepared = w.kind == ControlKind::Recover && h.os.gate == Gate::Prepared;
            hits.recovered_cancelled = w.kind == ControlKind::Recover && h.os.gate == Gate::Cancelled;
            if h.os.gate == Gate::Prepared && matches!(w.kind, ControlKind::Recover | ControlKind::Term | ControlKind::Kill) {
                hits.reused_group_stranger_spared = had_stranger;
                hits.unrelated_exclusive_reacquirer_spared = had_reacquirer;
            }
            h.workers[pos].result = Some(outcome);
            if h.normal_witness == NormalWorkerWitness::Admitted(w.generation) {
                h.normal_witness = NormalWorkerWitness::Executed(w.generation);
            }
            true
        }
        Action::CompleteWorker => {
            let Some(pos) = h.workers.iter().position(|w| w.phase == WorkerPhase::Executing && w.result.is_some()) else {
                return Ok(None);
            };
            let w = h.workers.remove(pos);
            if !h.still_admits(&w) {
                return Ok(Some(hits));
            }
            let outcome = w.result.unwrap();
            let busy = h.control_busy();
            let (fx, _) = h.m.record_control_result(w.generation, w.kind, w.leader, outcome, busy, f);
            hits.retired = w.kind == ControlKind::Retire && h.os.gate == Gate::Retired && h.m.receipt.is_none();
            if !fx.is_empty() || matches!(h.m.slot, GenerationSlot::Draining { .. }) {
                h.drive_control_and_retire(fault);
            }
            if h.normal_witness == NormalWorkerWitness::Executed(w.generation) {
                h.normal_witness = NormalWorkerWitness::Completed;
                hits.worker_admit_exec_complete_witness = true;
            }
            if let TimeoutWitness::LateExecuted(tgen) = h.timeout_witness
                && (matches!(h.m.slot, GenerationSlot::Vacant | GenerationSlot::Preparing { .. }) || h.m.slot.generation() != Some(tgen))
            {
                h.timeout_witness = TimeoutWitness::Drained;
                hits.worker_timeout_late_exec_drain_witness = true;
            }
            true
        }
        Action::TimeoutWorkerStillRunning => {
            let Some(pos) = h.workers.iter().position(|w| w.phase == WorkerPhase::Executing) else {
                return Ok(None);
            };
            let wgen = h.workers[pos].generation;
            // Step receives Timeout while worker thread is STILL running (`is_at_work == true`)!
            h.workers[pos].phase = WorkerPhase::TimedOutStillRunning;
            h.control_retry_at = Some(h.now.saturating_add(CLEANUP_RETRY_MS));
            hits.timed_out_worker_fenced_retire = true;
            if h.timeout_witness == TimeoutWitness::Admitted(wgen) {
                h.timeout_witness = TimeoutWitness::TimedOut(wgen);
            }
            true
        }
        Action::TimedOutWorkerFinishes => {
            let Some(pos) = h.workers.iter().position(|w| w.phase == WorkerPhase::TimedOutStillRunning) else {
                return Ok(None);
            };
            let w = h.workers.remove(pos);
            // Before late execution finishes, `check_invariants` already proved zero intervening retirement or replacement.
            if w.result.is_none() {
                let _ = h.os.execute(&w, fault)?;
            }
            h.after_timeout_finish = true;
            if h.timeout_witness == TimeoutWitness::TimedOut(w.generation) {
                // Verify no intervening retirement or replacement happened for `w.generation`!
                if h.m.slot.generation() == Some(w.generation) && matches!(h.m.slot, GenerationSlot::Draining { .. }) {
                    h.timeout_witness = TimeoutWitness::LateExecuted(w.generation);
                }
            }
            h.drive_control_and_retire(fault);
            if let TimeoutWitness::LateExecuted(tgen) = h.timeout_witness
                && (matches!(h.m.slot, GenerationSlot::Vacant | GenerationSlot::Preparing { .. }) || h.m.slot.generation() != Some(tgen))
            {
                h.timeout_witness = TimeoutWitness::Drained;
                hits.worker_timeout_late_exec_drain_witness = true;
            }
            true
        }
        Action::ToggleQueueFull => {
            h.programs_queue_full = !h.programs_queue_full;
            true
        }
        Action::RetryDue => {
            let Some(at) = h.control_retry_at else {
                return Ok(None);
            };
            h.now = h.now.max(at);
            let had_draining = matches!(h.m.slot, GenerationSlot::Draining { .. });
            h.control_retry_at = None;
            h.drive_control_and_retire(fault);
            if had_draining && (!h.workers.is_empty() || matches!(h.m.slot, GenerationSlot::Vacant)) {
                hits.queue_full_cleanup_recovered = true;
            }
            true
        }
        Action::TickKillOrBackoff => {
            let Some(at) = h.m.next_timer() else {
                return Ok(None);
            };
            h.now = h.now.max(at);
            let _ = h.m.step(Event::Tick, h.facts());
            h.drive_control_and_retire(fault);
            true
        }
        Action::HolderDisconnect => {
            if !h.os.holder_attached {
                return Ok(None);
            }
            h.os.holder_attached = false;
            let _ = h.m.step(Event::HolderAway, h.facts());
            h.drive_control_and_retire(fault);
            true
        }
        Action::HolderReconnectSame => {
            if h.os.holder_attached {
                return Ok(None);
            }
            h.os.holder_attached = true;
            reconcile_harness(h, false, fault);
            true
        }
        Action::HolderDiesAndReplaced => {
            // Holder dies: new Instance on SAME boot, service processes keep running!
            h.os.holder_id = h.os.holder_id.wrapping_add(1).max(1);
            h.os.holder_attached = true;
            let had_unknown_pid = matches!(h.m.slot, GenerationSlot::Submitted { .. } | GenerationSlot::Unresolved { leader: None, .. });
            if matches!(fault, Some(Fault::DiscardUnknownPidOnReplacementHolder)) && had_unknown_pid {
                // Planted fault: discard unknown-PID slot on replacement holder!
                h.m.slot = GenerationSlot::Vacant;
                let _ = h.m.step(Event::Start, h.facts());
                return Ok(Some(hits));
            }
            reconcile_harness(h, false, fault);
            if had_unknown_pid && h.m.status() == Status::Away {
                hits.submitted_without_pid_survived_holder_death = true;
            }
            true
        }
        Action::CoreCrashAndReattach => {
            // Round-trip through REAL `Life::from_machine` + JSON + `Life::restore_slot_and_desired`!
            let rec = dummy_record(h.m.restart, h.m.start, h.m.stopped_by_user, h.m.restarts);
            let life = Life::from_machine(None, &rec, &h.m, (deckhand_protocol::command::automation::ServiceHealth::None, StartReason::Policy, h.m.status()), &h.os.boot_str(), Wall::at(1));
            let json = serde_json::to_string(&life).expect("Life serializes");
            let restored_life: Life = serde_json::from_str(&json).expect("Life deserializes");
            let mut next = Machine::new(h.m.approved, h.m.restart, h.m.start, false);
            next.stopped_by_user = rec.stopped_by_user;
            next.restarts = rec.restarts;
            next.generation = restored_life.generation;
            next.last_exit = restored_life.last_exit;
            next.backoff_n = restored_life.backoff_n;
            let (slot, desired) = restored_life.restore_slot_and_desired(rec.stopped_by_user, &h.os.boot_str());
            if slot.boot() == Some(h.os.boot_str().as_str()) {
                next.receipt = restored_life.receipt;
                hits.restored_gate = next.receipt.is_some();
            }
            next.slot = slot;
            next.desired = desired;
            h.m = next;
            h.workers.clear();
            h.control_retry_at = None;
            h.stop_all_timed_out = false;
            if h.os.holder_attached {
                reconcile_harness(h, true, fault);
            }
            hits.crash_roundtrip_reconciled = true;
            true
        }
        Action::Reboot => {
            if matches!(h.m.slot, GenerationSlot::Vacant) && h.m.desired == DesiredAction::None && h.os.leaders.is_empty() && h.os.detached_lock_holder.is_none() {
                return Ok(None);
            }
            h.os.boot = h.os.boot.wrapping_add(1).max(1);
            h.os.holder_id = h.os.holder_id.wrapping_add(1).max(1);
            h.os.gate = Gate::Absent;
            h.pending_submit_spawn = None;
            h.os.leaders.clear();
            h.os.detached_lock_holder = None;
            h.os.reused_group_stranger = None;
            h.os.foreign_exclusive_reacquirer_100 = false;
            h.os.holder_attached = true;
            let was_away = h.m.status() == Status::Away;
            // Core reboots cleanly from durable `Life` on new boot!
            let _ = apply_action(h, Action::CoreCrashAndReattach, fault)?;
            if was_away && h.m.status() != Status::Away {
                hits.reboot_retired_unresolved = true;
            }
            true
        }
    };
    Ok(applied.then_some(hits))
}

fn reconcile_harness(h: &mut Harness, first_boot: bool, fault: Option<Fault>) {
    let holder = h.os.holder();
    let fate = match h.m.slot.child() {
        Some(ck) => match h.os.leaders.iter().find(|l| l.child == ck && l.holder == holder) {
            Some(l) if l.alive => AttachFate::Ran(l.id),
            Some(l) => AttachFate::Ended(l.id),
            None => AttachFate::Missing,
        },
        None => AttachFate::Missing,
    };
    if fate == AttachFate::Missing && h.m.slot.holder() == Some(holder) {
        h.pending_submit_spawn = None;
    }
    let busy = h.control_busy();
    let f = h.facts();
    let _ = h.m.reconcile_attach(&h.os.boot_str(), holder, fate, first_boot, busy, f);
    h.drive_control_and_retire(fault);
}

fn dummy_record(restart: RestartPolicy, start: StartPolicy, stopped_by_user: bool, restarts: u32) -> Record {
    use crate::model::place::Place;
    use deckhand_protocol::caller::Placement;
    let r_str = match restart {
        RestartPolicy::Always => "always",
        RestartPolicy::OnFailure => "on-failure",
        RestartPolicy::Never => "never",
    };
    let s_str = match start {
        StartPolicy::Deckhand => "deckhand",
        StartPolicy::Manual => "manual",
        StartPolicy::Login => "login",
    };
    let toml = format!("name = \"S\"\nargv = [\"/bin/cat\"]\nrestart = \"{r_str}\"\nstart = \"{s_str}\"\n");
    let prog = Place::new("/bin/cat").unwrap();
    let hash = spec_hash(&toml, &prog);
    let json = serde_json::json!({
        "owner": { "kind": "user" },
        "slug": "s",
        "approved": { "toml": toml, "program": prog, "hash": hash, "approved_at": Wall::at(1) },
        "placement": Placement::Host,
        "stopped_by_user": stopped_by_user,
        "restarts": restarts,
    });
    serde_json::from_value(json).expect("valid test Record")
}

/// Seeded root: `Draining` service with a `Queued` `Term` worker ready to exercise
/// `AdmitWorker -> ExecuteWorker -> CompleteWorker` AND `AdmitWorker -> TimeoutWorkerStillRunning -> TimedOutWorkerFinishes -> drain`!
fn root_draining_with_queued_worker() -> Harness {
    let mut h = Harness::new(RestartPolicy::OnFailure, StartPolicy::Manual);
    let _ = apply_action(&mut h, Action::UserStart, None);
    let _ = apply_action(&mut h, Action::PreSpawnSubmit, None);
    let _ = apply_action(&mut h, Action::OsSpawnChild { close_fd100: false, ignores_term: false }, None);
    let _ = apply_action(&mut h, Action::DeliverPid, None);
    let _ = apply_action(&mut h, Action::UserStop, None);
    h
}

fn seeded_roots() -> Vec<Harness> {
    let mut roots = Vec::new();
    // 1. Fresh idle Deckhand + OnFailure service
    roots.push(Harness::new(RestartPolicy::OnFailure, StartPolicy::Deckhand));
    // 2. Unknown PID after holder replacement with `stopped_by_user: true`:
    //    tests reboot retiring `Unresolved` cleanly while preserving `stopped_by_user`!
    {
        let mut h = Harness::new(RestartPolicy::OnFailure, StartPolicy::Deckhand);
        let _ = apply_action(&mut h, Action::UserStart, None);
        let _ = apply_action(&mut h, Action::PreSpawnSubmit, None);
        let _ = apply_action(&mut h, Action::OsSpawnChild { close_fd100: true, ignores_term: false }, None);
        let _ = apply_action(&mut h, Action::HolderDiesAndReplaced, None);
        let _ = apply_action(&mut h, Action::UserStop, None);
        roots.push(h);
    }
    // Unknown PID without a usable receipt still has to stay Away after holder loss.
    {
        let mut h = Harness::new(RestartPolicy::Never, StartPolicy::Manual);
        apply_action(&mut h, Action::UserStart, None).unwrap();
        apply_action(&mut h, Action::PreSpawnSubmit, None).unwrap();
        roots.push(h.clone()); // both publication and cancellation are still possible
        h.m.receipt = None;
        h.os.gate = Gate::Absent;
        h.pending_submit_spawn = None;
        roots.push(h.clone());
        apply_action(&mut h, Action::HolderDiesAndReplaced, None).unwrap();
        apply_action(&mut h, Action::UserStop, None).unwrap();
        roots.push(h); // Away across a boot with a durable Stop
    }
    // 3. Submitted-before-Runs with OS child alive and closed fd 100!
    {
        let mut h = Harness::new(RestartPolicy::OnFailure, StartPolicy::Deckhand);
        let _ = apply_action(&mut h, Action::UserStart, None);
        let _ = apply_action(&mut h, Action::PreSpawnSubmit, None);
        let _ = apply_action(&mut h, Action::OsSpawnChild { close_fd100: true, ignores_term: false }, None);
        roots.push(h);
    }
    // 3. Draining with a Queued Term worker (BFS explores admission -> execution -> completion AND admission -> timeout -> late execution -> drain!)
    roots.push(root_draining_with_queued_worker());
    // 4. Waiting manual start before holder attaches!
    {
        let mut h = Harness::new(RestartPolicy::Never, StartPolicy::Manual);
        h.os.holder_attached = false;
        let _ = apply_action(&mut h, Action::UserStart, None);
        roots.push(h);
    }
    // 5. Running `restart = "never"` service with `Pool::Programs` full (`QueueFull` cleanup obligation)!
    {
        let mut h = Harness::new(RestartPolicy::Never, StartPolicy::Manual);
        let _ = apply_action(&mut h, Action::UserStart, None);
        let _ = apply_action(&mut h, Action::PreSpawnSubmit, None);
        let _ = apply_action(&mut h, Action::OsSpawnChild { close_fd100: false, ignores_term: false }, None);
        let _ = apply_action(&mut h, Action::DeliverPid, None);
        h.programs_queue_full = true;
        roots.push(h);
    }
    // 6. Post-exit Draining service with an unrelated shared-lock (`LOCK_SH`) holder on `run.lock` at fd 100!
    {
        let mut h = Harness::new(RestartPolicy::OnFailure, StartPolicy::Manual);
        let _ = apply_action(&mut h, Action::UserStart, None);
        let _ = apply_action(&mut h, Action::PreSpawnSubmit, None);
        let _ = apply_action(&mut h, Action::OsSpawnChild { close_fd100: false, ignores_term: false }, None);
        let _ = apply_action(&mut h, Action::DeliverPid, None);
        let _ = apply_action(&mut h, Action::ChildExits { with_detached_lock: false }, None);
        h.os.foreign_shared_lock_100 = true;
        roots.push(h);
    }
    // 7. Post-exit Draining service with an unrelated EXCLUSIVE (`LOCK_EX`) reacquirer on reusable `run.lock` at fd 100!
    {
        let mut h = Harness::new(RestartPolicy::OnFailure, StartPolicy::Manual);
        let _ = apply_action(&mut h, Action::UserStart, None);
        let _ = apply_action(&mut h, Action::PreSpawnSubmit, None);
        let _ = apply_action(&mut h, Action::OsSpawnChild { close_fd100: false, ignores_term: false }, None);
        let _ = apply_action(&mut h, Action::DeliverPid, None);
        let _ = apply_action(&mut h, Action::ChildExits { with_detached_lock: false }, None);
        h.os.foreign_exclusive_reacquirer_100 = true;
        roots.push(h);
    }
    roots
}

fn run_bfs_with_actions(roots: Vec<Harness>, actions: &[Action], max_depth: usize, max_states: usize, fault: Option<Fault>) -> Result<Coverage, (Vec<Action>, String)> {
    let mut visited = HashSet::new();
    let mut queue: VecDeque<(Harness, usize, Vec<Action>)> = VecDeque::new();
    let mut cov = Coverage::default();

    for root in roots {
        if let Err(why) = root.check_invariants() {
            return Err((vec![], why));
        }
        visited.insert(root.key());
        queue.push_back((root, 0, Vec::new()));
    }

    while let Some((cur, depth, trace)) = queue.pop_front() {
        cov.states += 1;
        if cov.states >= max_states {
            break;
        }
        if depth >= max_depth {
            continue;
        }
        for &act in actions {
            let mut next = cur.clone();
            let mut next_trace = trace.clone();
            next_trace.push(act);
            let hits = match apply_action(&mut next, act, fault) {
                Ok(None) => continue,
                Ok(Some(hits)) => hits,
                Err(why) => return Err((next_trace, why)),
            };
            if let Err(why) = next.check_invariants() {
                return Err((next_trace, why));
            }
            // Count coverage STRICTLY POST-DEDUPLICATION on explored successors!
            if visited.insert(next.key()) {
                cov.record(hits);
                cov.receipts += usize::from(next.m.receipt.is_some());
                queue.push_back((next, depth + 1, next_trace));
            }
        }
    }
    Ok(cov)
}

fn run_bfs(max_depth: usize, max_states: usize, fault: Option<Fault>) -> Result<Coverage, (Vec<Action>, String)> {
    let mut actions = ALL_ACTIONS.to_vec();
    actions.push(Action::CoreCrashAndReattach);
    actions.push(Action::Reboot);
    run_bfs_with_actions(seeded_roots(), &actions, max_depth, max_states, fault)
}

#[test]
fn exhaustive_state_space_never_doubles_signals_stranger_or_forgets() {
    let cov = run_bfs(4, 4_000, None).expect("real-reducer small-scope BFS sweep must satisfy every invariant");
    assert!(cov.receipts > 0, "no receipt expanded: {cov:?}");
    assert!(cov.states >= 150, "sweep visited too few states: {cov:?}");
    assert!(cov.submitted_without_pid_survived_holder_death > 0, "must explore replacement holder with unknown-PID child: {cov:?}");
    assert!(cov.reused_group_stranger_spared > 0, "must exercise real eligible_for_signal sparing reused-group stranger: {cov:?}");
    assert!(cov.unrelated_exclusive_reacquirer_spared > 0, "must exercise real eligible_for_signal sparing unrelated exclusive fd-100 reacquirer: {cov:?}");
    assert!(cov.queue_full_cleanup_recovered > 0, "must exercise QueueFull cleanup recovery: {cov:?}");
    assert!(cov.timed_out_worker_fenced_retire > 0, "must exercise timed-out worker fencing post-dedup: {cov:?}");
    assert!(cov.crash_roundtrip_reconciled > 0, "must exercise real Life crash round-trip: {cov:?}");
    assert!(cov.reboot_retired_unresolved > 0, "must exercise reboot retiring Unresolved: {cov:?}");
    assert!(cov.worker_admit_exec_complete_witness > 0, "BFS MUST witness admission -> execution -> completion post-dedup: {cov:?}");

    let mut pending = Harness::new(RestartPolicy::Always, StartPolicy::Manual);
    apply_action(&mut pending, Action::UserStart, None).unwrap();
    apply_action(&mut pending, Action::PreSpawnSubmit, None).unwrap();
    let gates = run_bfs_with_actions(
        vec![pending],
        &[
            Action::HolderDiesAndReplaced,
            Action::CoreCrashAndReattach,
            Action::OsSpawnChild { close_fd100: true, ignores_term: false },
            Action::AdmitWorker,
            Action::ExecuteWorker,
            Action::CompleteWorker,
        ],
        9,
        4000,
        None,
    )
    .expect("receipt race");
    assert!(gates.recovered_cancelled > 0 && gates.recovered_prepared > 0 && gates.restored_gate > 0, "both decisions after loss and crash: {gates:?}");
    assert!(gates.late_prepared > 0 && gates.late_exec_fenced > 0 && gates.retired > 0, "each election winner and retirement: {gates:?}");

    // Focused BFS from a queued control worker to depth 9 proves full post-dedup
    // admission -> timeout -> late execution -> drain witness with zero intervening retirement or replacement!
    let worker_actions = [
        Action::UserStart,
        Action::UserStop,
        Action::UserRestart,
        Action::PreSpawnSubmit,
        Action::ChildExits { with_detached_lock: false },
        Action::AdmitWorker,
        Action::ExecuteWorker,
        Action::CompleteWorker,
        Action::TimeoutWorkerStillRunning,
        Action::TimedOutWorkerFinishes,
        Action::ToggleQueueFull,
        Action::RetryDue,
        Action::TickKillOrBackoff,
    ];
    let wcov = run_bfs_with_actions(vec![root_draining_with_queued_worker()], &worker_actions, 9, 8_000, None).expect("worker timeout-drain BFS must satisfy every invariant");
    assert!(wcov.worker_admit_exec_complete_witness > 0, "worker BFS must witness admission -> execution -> completion: {wcov:?}");
    assert!(wcov.worker_timeout_late_exec_drain_witness > 0, "worker BFS must witness admission -> timeout -> late execution -> drain with no intervening retirement/replacement: {wcov:?}");
}

#[test]
fn exhaustive_sweep_reaches_crash_loop_and_catches_faults() {
    // 1. Verify crash loop is reachable through the real Machine reducer (5 failures inside 10 min -> Failed / CrashLoop).
    let mut loop_h = Harness::new(RestartPolicy::OnFailure, StartPolicy::Manual);
    let _ = apply_action(&mut loop_h, Action::UserStart, None);
    for _ in 0..5 {
        let _ = apply_action(&mut loop_h, Action::PreSpawnSubmit, None);
        let _ = apply_action(&mut loop_h, Action::HolderLaunchFail, None);
        for action in [Action::AdmitWorker, Action::ExecuteWorker, Action::CompleteWorker].into_iter().cycle().take(6) {
            assert!(apply_action(&mut loop_h, action, None).unwrap().is_some());
        }
        if loop_h.m.status() == Status::Backoff {
            let _ = apply_action(&mut loop_h, Action::TickKillOrBackoff, None);
        }
    }
    assert_eq!(loop_h.m.status(), Status::Failed, "5 rapid launch failures must reach CrashLoop Failed");

    // 2. Every planted fault MUST fail RED with a concrete shortest counterexample trace!
    for fault in [
        Fault::DiscardUnknownPidOnReplacementHolder,
        Fault::RetireWhileWorkerExecuting,
        Fault::DropCleanupOnQueueFull,
        Fault::SignalForeignReader,
        Fault::SignalUnlockedFd100,
        Fault::SignalSharedLock100,
        Fault::SignalForeignExclusiveReacquirer,
    ] {
        let (trace, err) = run_bfs(4, 3_000, Some(fault)).expect_err(&format!("fault {fault:?} MUST fail RED in real-reducer sweep"));
        assert!(!err.is_empty(), "fault {fault:?} produced empty error");
        assert!(!trace.is_empty(), "fault {fault:?} produced shortest counterexample trace");
    }
}

#[test]
#[ignore = "the same for long: deep real-reducer service supervisor state-space sweep"]
fn exhaustive_state_space_deep() {
    let cov = run_bfs(6, 16_000, None).expect("deep real-reducer BFS sweep must satisfy every invariant");
    assert!(cov.states >= 1_000, "deep sweep visited too few states: {cov:?}");
    assert!(cov.submitted_without_pid_survived_holder_death > 0);
    assert!(cov.reused_group_stranger_spared > 0);
    assert!(cov.unrelated_exclusive_reacquirer_spared > 0);
    assert!(cov.queue_full_cleanup_recovered > 0);
    assert!(cov.timed_out_worker_fenced_retire > 0);
    assert!(cov.crash_roundtrip_reconciled > 0);
    assert!(cov.reboot_retired_unresolved > 0);
    assert!(cov.worker_admit_exec_complete_witness > 0);
}
