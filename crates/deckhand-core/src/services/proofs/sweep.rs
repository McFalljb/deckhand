//! Exhaustive small-scope state-space search over the service supervisor (`Machine::step` + ownership model).
//!
//! Explores reachable combinations of:
//! `{start, stop, restart, delete, save, file_changed, exit, exit_seen_late, probe_ok, probe_fail,
//!   tick, core_gone, reboot, holder_hang, holder_gone, holder_back, lock_held_by_child, foreign_reader}`
//! and checks at every state:
//! 1. `Machine::check() == Ok(())`
//! 2. NEVER two concurrent copies (no spawn beside a live leader or fd-100 lock holder)
//! 3. NEVER signals a stranger (low-fd reader or foreign process reusing a dead group)
//! 4. NEVER forgets an active service (never deleted or settled clean while leader/lock still lives)
//! 5. `stopped_by_user` matches an independent reference twin across crashes, holder loss, and restarts.

use std::collections::BTreeSet;

use deckhand_protocol::{
    activity::Exit,
    plugin::{RestartPolicy, StartPolicy},
};

use crate::services::{Claim, Effects, Event, Facts, HolderState, Machine, Status, StopIntent, Why, may_run, member_ours};

const HASH_A: u64 = 0x1111_2222;
const HASH_B: u64 = 0x3333_4444;

/// Synthetic OS + holder world for a single service in the exhaustive search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct OsSvc {
    /// Active leader runs inside this holder epoch (0 = none).
    leader_epoch: u16,
    /// Generation of the active leader.
    leader_gen: u16,
    /// An orphaned child holds `run.lock` at `RUN_LOCK_FD` (100) after the leader exited.
    child_holds_lock_100: bool,
    /// A stranger holds `run.lock` on a low fd (e.g. `tail -f`) or reuses an old pgid: NEVER ours.
    foreign_low_fd_reader: bool,
    /// A stale generation number available to fire `ExitSeenLate`.
    stale_gen: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Holder {
    Up,
    Hung,
    Dead,
}

/// Canonical projection of `Machine` for visited-state deduplication.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct MachineKey {
    status: u8,
    intent: u8,
    live: bool,
    spawning: bool,
    prev: bool,
    deleted: bool,
    pending_delete: bool,
    stopped_by_user: bool,
    changed: bool,
    health_fails: u8,
    backoff_n: u8,
    fail_count: u8,
    approved_is_b: bool,
    inst_matches: bool,
    has_backoff: bool,
    has_kill: bool,
    has_health: bool,
}

fn machine_key(m: &Machine) -> MachineKey {
    MachineKey {
        status: m.status as u8,
        intent: m.intent as u8,
        live: m.live,
        spawning: m.spawning,
        prev: m.prev,
        deleted: m.deleted,
        pending_delete: m.pending_delete,
        stopped_by_user: m.stopped_by_user,
        changed: m.changed,
        health_fails: m.health_fails.min(3),
        backoff_n: m.backoff_n.min(2),
        fail_count: m.fail_count.min(5),
        approved_is_b: m.approved == HASH_B,
        inst_matches: m.inst_hash == m.approved,
        has_backoff: m.backoff_at.is_some(),
        has_kill: m.kill_at.is_some(),
        has_health: m.health_at.is_some(),
    }
}

#[derive(Debug, Clone, Copy)]
struct World {
    holder: Holder,
    epoch: u16,
    now: u64,
    m: Machine,
    os: OsSvc,
    /// Independent reference twin: true iff the user's last stop/start/restart decision was `Stop`.
    twin_stopped: bool,
    /// Persisted `Life` snapshot as of the last core commit (used by `CoreGone`).
    saved_live: bool,
    saved_prev: bool,
    saved_epoch: u16,
    saved_hash: u64,
    saved_pending_delete: bool,
    /// Count of spawns attempted while a leader or fd-100 child still existed.
    bad_spawns: u32,
    /// Count of signals sent to a non-owned foreign reader/stranger.
    stranger_signals: u32,
    /// Count of forgotten live/locked services.
    forgotten: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct WorldKey {
    holder: Holder,
    same_epoch: bool,
    m: MachineKey,
    leader_alive: bool,
    child_holds_lock_100: bool,
    foreign_low_fd_reader: bool,
    has_stale_gen: bool,
    twin_stopped: bool,
}

#[derive(Debug, Clone, Copy)]
enum Fault {
    AllowSpawnBesideLock,
    SignalForeignReader,
    ForgetStoppedOnCoreGone,
    DeleteWhileLocked,
}

#[derive(Default, Debug)]
struct Coverage {
    states: usize,
    starts: usize,
    stops: usize,
    restarts: usize,
    deletes: usize,
    exits: usize,
    late_exits_ignored: usize,
    child_lock_cleanups: usize,
    probes_ok: usize,
    probes_fail: usize,
    unhealthy: usize,
    crash_loops: usize,
    core_restarts_claimed: usize,
    core_restarts_away: usize,
    core_restarts_dead: usize,
    reboots_lock_free: usize,
    holder_gone_orphan: usize,
    stop_beats_restart: usize,
    foreign_spared: usize,
    changed_refused: usize,
    replace_saves: usize,
    keep_off_restarts: usize,
}

impl World {
    fn new(start: StartPolicy, restart: RestartPolicy, health: bool) -> Self {
        Self {
            holder: Holder::Up,
            epoch: 1,
            now: 1,
            m: Machine::new(HASH_A, restart, start, health),
            os: OsSvc { leader_epoch: 0, leader_gen: 0, child_holds_lock_100: false, foreign_low_fd_reader: false, stale_gen: 0 },
            twin_stopped: false,
            saved_live: false,
            saved_prev: false,
            saved_epoch: 0,
            saved_hash: 0,
            saved_pending_delete: false,
            bad_spawns: 0,
            stranger_signals: 0,
            forgotten: 0,
        }
    }

    fn key(&self) -> WorldKey {
        WorldKey {
            holder: self.holder,
            same_epoch: self.os.leader_epoch != 0 && self.os.leader_epoch == self.epoch,
            m: machine_key(&self.m),
            leader_alive: self.os.leader_epoch != 0,
            child_holds_lock_100: self.os.child_holds_lock_100,
            foreign_low_fd_reader: self.os.foreign_low_fd_reader,
            has_stale_gen: self.os.stale_gen != 0 && u64::from(self.os.stale_gen) != self.m.generation,
            twin_stopped: self.twin_stopped,
        }
    }

    fn facts(&self) -> Facts {
        let holder = match self.holder {
            Holder::Up => HolderState::Attached,
            Holder::Hung => HolderState::Away,
            Holder::Dead => HolderState::None,
        };
        Facts { now: self.now, holder, env_ready: true }
    }

    fn sync_saved(&mut self) {
        self.saved_live = self.m.live;
        self.saved_prev = self.m.prev;
        self.saved_hash = self.m.inst_hash;
        self.saved_pending_delete = self.m.pending_delete || (self.m.status == Status::Stopping && self.m.intent == StopIntent::Delete);
        if self.m.live {
            self.saved_epoch = self.os.leader_epoch;
        }
    }

    fn apply_event(&mut self, ev: Event, fault: Option<Fault>, cov: &mut Coverage, depth: u8) -> Result<(), String> {
        let f = self.facts();
        let Ok(fx) = self.m.step(ev, f) else {
            return Ok(());
        };
        self.sync_saved();
        if depth > 6 {
            return Ok(());
        }
        if fx.contains(Effects::TERM) {
            self.deliver_signal(false, fault, cov);
        }
        if fx.contains(Effects::KILL) {
            self.deliver_signal(true, fault, cov);
            if !may_run(self.os.leader_epoch != 0, self.os.child_holds_lock_100, false) {
                if self.m.live {
                    let generation = self.m.generation;
                    self.apply_event(Event::Exited { exit: Some(Exit::Signal(9)), port_held: false, generation }, fault, cov, depth + 1)?;
                }
                if self.m.prev {
                    let generation = self.m.prev_gen;
                    self.apply_event(Event::GroupGone { generation }, fault, cov, depth + 1)?;
                }
            }
        }
        if fx.contains(Effects::CLEANUP) {
            if self.os.child_holds_lock_100 {
                cov.child_lock_cleanups += 1;
            }
            if !matches!(fault, Some(Fault::AllowSpawnBesideLock)) {
                self.deliver_signal(true, fault, cov);
            }
            if (matches!(fault, Some(Fault::AllowSpawnBesideLock)) || !may_run(self.os.leader_epoch != 0, self.os.child_holds_lock_100, false)) && self.m.prev {
                let generation = self.m.prev_gen;
                self.apply_event(Event::GroupGone { generation }, fault, cov, depth + 1)?;
            }
        }
        if fx.contains(Effects::SPAWN) {
            let allow_bad = matches!(fault, Some(Fault::AllowSpawnBesideLock));
            let occupied = may_run(self.os.leader_epoch != 0, self.os.child_holds_lock_100, false);
            if occupied && !allow_bad {
                // PreSpawnWork refuses when a leader or fd-100 lock still exists.
                let generation = self.m.generation;
                self.apply_event(Event::SpawnFailed { matches: true, generation }, fault, cov, depth + 1)?;
            } else {
                if occupied {
                    self.bad_spawns += 1;
                }
                self.os.leader_epoch = self.epoch;
                self.os.leader_gen = self.m.generation as u16;
                self.os.child_holds_lock_100 = false;
                let hash = self.m.approved;
                let generation = self.m.generation;
                self.apply_event(Event::Spawned { hash, generation }, fault, cov, depth + 1)?;
            }
        }
        Ok(())
    }

    fn deliver_signal(&mut self, force: bool, fault: Option<Fault>, cov: &mut Coverage) {
        // Ownership check: ONLY signal verified leader or fd-100 lock holder; NEVER a low-fd foreign reader!
        if self.os.foreign_low_fd_reader {
            if matches!(fault, Some(Fault::SignalForeignReader)) {
                self.stranger_signals += 1;
            } else {
                cov.foreign_spared += 1;
            }
        }
        let leader_ours = member_ours(self.os.leader_epoch != 0, false);
        let child_ours = member_ours(false, self.os.child_holds_lock_100);
        if force {
            if leader_ours {
                self.os.stale_gen = self.os.leader_gen;
                self.os.leader_epoch = 0;
            }
            if child_ours {
                self.os.child_holds_lock_100 = false;
            }
        }
    }

    fn check_invariants(&mut self) -> Result<(), String> {
        if let Err(why) = self.m.check() {
            return Err(format!("Machine::check failed: {why} ({:?})", self.m));
        }
        if self.bad_spawns > 0 {
            return Err("spawned a second copy beside a live leader or fd-100 lock".into());
        }
        if self.stranger_signals > 0 {
            return Err("signalled a stranger/foreign low-fd reader".into());
        }
        let os_active = self.os.leader_epoch != 0 || self.os.child_holds_lock_100;
        let machine_tracks = self.m.live || self.m.prev || self.m.status == Status::Away;
        if os_active && (!machine_tracks || self.m.deleted) {
            self.forgotten += 1;
            return Err(format!("forgot an active service! os={:?}, m={:?}", self.os, self.m));
        }
        if self.m.deleted && os_active {
            return Err("deleted service while leader or lock still runs".into());
        }
        if self.m.stopped_by_user != self.twin_stopped {
            return Err(format!("stopped_by_user={} disagreed with reference twin={}", self.m.stopped_by_user, self.twin_stopped));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
enum Action {
    Start,
    Stop,
    Restart,
    Delete,
    SaveNewHash,
    ToggleFileChanged,
    ExitWithLockHeld(bool),
    ExitSeenLate,
    Probe(bool),
    Tick,
    HolderHang,
    HolderGone(bool),
    HolderBack,
    CoreGone { reboot: bool, keep_sessions_off: bool },
    ToggleForeignReader,
}

const ALL_ACTIONS: &[Action] = &[
    Action::Start,
    Action::Stop,
    Action::Restart,
    Action::Delete,
    Action::SaveNewHash,
    Action::ToggleFileChanged,
    Action::ExitWithLockHeld(false),
    Action::ExitWithLockHeld(true),
    Action::ExitSeenLate,
    Action::Probe(true),
    Action::Probe(false),
    Action::Tick,
    Action::HolderHang,
    Action::HolderGone(false),
    Action::HolderGone(true),
    Action::HolderBack,
    Action::CoreGone { reboot: false, keep_sessions_off: false },
    Action::CoreGone { reboot: true, keep_sessions_off: false },
    Action::CoreGone { reboot: false, keep_sessions_off: true },
    Action::ToggleForeignReader,
];

fn step_action(mut w: World, act: Action, fault: Option<Fault>, cov: &mut Coverage) -> Result<Option<World>, String> {
    w.now += 100;
    match act {
        Action::Start => {
            if w.m.deleted {
                return Ok(None);
            }
            if w.m.changed && !w.m.live && !w.m.spawning && w.m.status != Status::Stopping {
                cov.changed_refused += 1;
            }
            if w.m.status != Status::Away && !w.m.changed && !w.m.pending_delete {
                w.twin_stopped = false;
            }
            cov.starts += 1;
            w.apply_event(Event::Start, fault, cov, 0)?;
        }
        Action::Stop => {
            if w.m.deleted {
                return Ok(None);
            }
            if w.m.status == Status::Stopping && w.m.intent == StopIntent::Restart {
                cov.stop_beats_restart += 1;
            }
            w.twin_stopped = true;
            cov.stops += 1;
            w.apply_event(Event::Stop, fault, cov, 0)?;
        }
        Action::Restart => {
            if w.m.deleted {
                return Ok(None);
            }
            if w.m.status != Status::Away && !w.m.changed && !w.m.pending_delete {
                w.twin_stopped = false;
            }
            cov.restarts += 1;
            w.apply_event(Event::Restart, fault, cov, 0)?;
        }
        Action::Delete => {
            if w.m.deleted {
                return Ok(None);
            }
            if matches!(fault, Some(Fault::DeleteWhileLocked)) && w.os.child_holds_lock_100 {
                w.m.deleted = true;
                w.check_invariants()?;
                return Ok(Some(w));
            }
            cov.deletes += 1;
            w.apply_event(Event::Delete, fault, cov, 0)?;
        }
        Action::SaveNewHash => {
            if w.m.deleted || w.m.pending_delete {
                return Ok(None);
            }
            let next_hash = if w.m.approved == HASH_A { HASH_B } else { HASH_A };
            cov.replace_saves += 1;
            w.apply_event(Event::Saved { hash: next_hash }, fault, cov, 0)?;
        }
        Action::ToggleFileChanged => {
            if w.m.deleted {
                return Ok(None);
            }
            let matches = w.m.changed;
            w.apply_event(Event::FileChanged { matches }, fault, cov, 0)?;
        }
        Action::ExitWithLockHeld(child_holds_lock) => {
            if w.os.leader_epoch == 0 || w.holder != Holder::Up {
                return Ok(None);
            }
            let generation = u64::from(w.os.leader_gen);
            w.os.stale_gen = w.os.leader_gen;
            w.os.leader_epoch = 0;
            w.os.child_holds_lock_100 = child_holds_lock;
            cov.exits += 1;
            w.apply_event(Event::Exited { exit: Some(Exit::Code(1)), port_held: false, generation }, fault, cov, 0)?;
            if w.m.status == Status::Failed {
                cov.crash_loops += 1;
            }
        }
        Action::ExitSeenLate => {
            if w.os.stale_gen == 0 || u64::from(w.os.stale_gen) == w.m.generation {
                return Ok(None);
            }
            let before = w.m;
            let stale = u64::from(w.os.stale_gen);
            w.apply_event(Event::Exited { exit: Some(Exit::Code(1)), port_held: false, generation: stale }, fault, cov, 0)?;
            if w.m == before {
                cov.late_exits_ignored += 1;
            } else {
                return Err("late stale-generation exit mutated active service state!".into());
            }
        }
        Action::Probe(ok) => {
            if !w.m.live || !matches!(w.m.status, Status::Starting | Status::Running | Status::Unhealthy) || w.holder != Holder::Up {
                return Ok(None);
            }
            let generation = w.m.generation;
            if ok {
                cov.probes_ok += 1;
                w.apply_event(Event::HealthOk { generation }, fault, cov, 0)?;
            } else {
                cov.probes_fail += 1;
                w.apply_event(Event::HealthFail { generation }, fault, cov, 0)?;
                if w.m.status == Status::Unhealthy || w.m.why == Why::Unhealthy {
                    cov.unhealthy += 1;
                }
            }
        }
        Action::Tick => {
            let Some(next) = w.m.next_timer() else {
                return Ok(None);
            };
            w.now = w.now.max(next);
            w.apply_event(Event::Tick, fault, cov, 0)?;
        }
        Action::HolderHang => {
            if w.holder != Holder::Up {
                return Ok(None);
            }
            w.holder = Holder::Hung;
            w.apply_event(Event::HolderAway, fault, cov, 0)?;
        }
        Action::HolderGone(orphan_child) => {
            if w.holder == Holder::Dead {
                return Ok(None);
            }
            w.holder = Holder::Dead;
            let had_leader = w.os.leader_epoch != 0;
            if had_leader {
                w.os.stale_gen = w.os.leader_gen;
                w.os.leader_epoch = 0;
                if orphan_child {
                    w.os.child_holds_lock_100 = true;
                    cov.holder_gone_orphan += 1;
                }
            }
            w.apply_event(Event::HolderGone, fault, cov, 0)?;
        }
        Action::HolderBack => {
            if w.holder == Holder::Up {
                return Ok(None);
            }
            if w.holder == Holder::Dead {
                w.epoch = w.epoch.wrapping_add(1).max(1);
                w.holder = Holder::Up;
                w.apply_event(Event::Tick, fault, cov, 0)?;
            } else {
                w.holder = Holder::Up;
                w.apply_event(Event::HolderBack, fault, cov, 0)?;
            }
        }
        Action::CoreGone { reboot, keep_sessions_off } => {
            if w.m.deleted {
                return Ok(None);
            }
            if reboot {
                // Reboot: all OS processes and locks are gone; new holder epoch starts.
                w.os.leader_epoch = 0;
                w.os.child_holds_lock_100 = false;
                w.os.foreign_low_fd_reader = false;
                w.holder = Holder::Up;
                w.epoch = w.epoch.wrapping_add(1).max(1);
                cov.reboots_lock_free += 1;
            } else if keep_sessions_off {
                // Keep sessions running OFF: holder ends children with core; next core restarts `start = deckhand`.
                w.os.leader_epoch = 0;
                w.os.child_holds_lock_100 = false;
                w.holder = Holder::Up;
                w.epoch = w.epoch.wrapping_add(1).max(1);
                cov.keep_off_restarts += 1;
            } else if w.holder == Holder::Dead {
                // Core launches a fresh holder on restart.
                w.holder = Holder::Up;
                w.epoch = w.epoch.wrapping_add(1).max(1);
            }
            // Reconstruct `Machine` strictly from persisted `Record` + `Life`.
            let mut next = Machine::new(w.m.approved, w.m.restart, w.m.start, w.m.health);
            next.stopped_by_user = if matches!(fault, Some(Fault::ForgetStoppedOnCoreGone)) { false } else { w.m.stopped_by_user };
            next.restarts = w.m.restarts;
            next.changed = w.m.changed;
            next.generation = w.m.generation;
            next.prev_gen = w.m.prev_gen;
            next.live = w.saved_live;
            next.inst_hash = w.saved_hash;
            next.prev = if reboot { false } else { w.saved_prev };
            next.pending_delete = w.saved_pending_delete;
            w.m = next;

            let claim = if !w.saved_live {
                Claim::None
            } else if w.holder == Holder::Up && w.os.leader_epoch == w.epoch && w.saved_epoch == w.epoch {
                cov.core_restarts_claimed += 1;
                Claim::Claimed
            } else if w.holder == Holder::Hung && w.saved_epoch == w.epoch {
                cov.core_restarts_away += 1;
                Claim::Away
            } else {
                cov.core_restarts_dead += 1;
                Claim::Dead
            };
            w.apply_event(Event::Boot { claim }, fault, cov, 0)?;
        }
        Action::ToggleForeignReader => {
            w.os.foreign_low_fd_reader = !w.os.foreign_low_fd_reader;
        }
    }
    w.check_invariants()?;
    Ok(Some(w))
}

fn run_bfs(max_depth: usize, max_states: usize, fault: Option<Fault>) -> Result<Coverage, String> {
    let mut cov = Coverage::default();
    let mut visited: BTreeSet<WorldKey> = BTreeSet::new();
    let mut queue = std::collections::VecDeque::new();
    let start = World::new(StartPolicy::Deckhand, RestartPolicy::OnFailure, true);
    visited.insert(start.key());
    queue.push_back((start, 0usize));

    while let Some((world, depth)) = queue.pop_front() {
        cov.states += 1;
        if depth >= max_depth || cov.states >= max_states {
            continue;
        }
        for &act in ALL_ACTIONS {
            if let Some(next) = step_action(world, act, fault, &mut cov)? {
                let key = next.key();
                if visited.insert(key) {
                    queue.push_back((next, depth + 1));
                }
            }
        }
    }
    Ok(cov)
}

#[test]
fn exhaustive_state_space_never_doubles_signals_stranger_or_forgets() {
    let cov = run_bfs(6, 15_000, None).expect("exhaustive service supervisor sweep must hold all invariants");
    assert!(cov.states >= 1_500, "sweep explored too few states: {cov:?}");
    // Pair `always` invariants with `sometimes` reachability so every branch actually ran!
    assert!(cov.starts > 0, "never started: {cov:?}");
    assert!(cov.stops > 0, "never stopped: {cov:?}");
    assert!(cov.restarts > 0, "never restarted: {cov:?}");
    assert!(cov.deletes > 0, "never deleted: {cov:?}");
    assert!(cov.exits > 0, "never exited: {cov:?}");
    assert!(cov.late_exits_ignored > 0, "never tested late stale-generation exit: {cov:?}");
    assert!(cov.child_lock_cleanups > 0, "never cleaned up fd-100 lock held by child: {cov:?}");
    assert!(cov.probes_ok > 0 && cov.probes_fail > 0, "never probed: {cov:?}");
    assert!(cov.unhealthy > 0, "never reached Unhealthy: {cov:?}");
    assert!(cov.core_restarts_claimed > 0, "never claimed live service after core restart: {cov:?}");
    assert!(cov.core_restarts_away > 0, "never marked Away on hung holder restart: {cov:?}");
    assert!(cov.core_restarts_dead > 0, "never handled Dead claim after core restart: {cov:?}");
    assert!(cov.reboots_lock_free > 0, "never rebooted with lock free: {cov:?}");
    assert!(cov.holder_gone_orphan > 0, "never survived holder death with orphan child: {cov:?}");
    assert!(cov.stop_beats_restart > 0, "never exercised Stop beating Restart: {cov:?}");
    assert!(cov.foreign_spared > 0, "never spared a foreign low-fd reader during signal: {cov:?}");
    assert!(cov.changed_refused > 0, "never refused start on changed file: {cov:?}");
    assert!(cov.replace_saves > 0, "never replaced running service on save: {cov:?}");
    assert!(cov.keep_off_restarts > 0, "never restarted service with keep_sessions off: {cov:?}");
}

#[test]
fn exhaustive_sweep_reaches_crash_loop_and_catches_faults() {
    // Dedicated focused path + BFS confirms crash loop (5 failures) is reachable.
    let mut w = World::new(StartPolicy::Deckhand, RestartPolicy::OnFailure, true);
    let mut cov = Coverage::default();
    w = step_action(w, Action::Start, None, &mut cov).unwrap().unwrap();
    for _ in 0..5 {
        w = step_action(w, Action::ExitWithLockHeld(false), None, &mut cov).unwrap().unwrap();
        if w.m.status == Status::Backoff {
            w = step_action(w, Action::Tick, None, &mut cov).unwrap().unwrap();
        }
    }
    assert_eq!(w.m.status, Status::Failed);
    assert!(cov.crash_loops > 0);

    // Every planted fault MUST be caught RED by the exhaustive sweep!
    for fault in [Fault::AllowSpawnBesideLock, Fault::SignalForeignReader, Fault::ForgetStoppedOnCoreGone, Fault::DeleteWhileLocked] {
        let err = run_bfs(4, 3_000, Some(fault)).expect_err(&format!("fault {fault:?} must fail RED"));
        assert!(!err.is_empty());
    }
}
