//! Exhaustive small-scope state-space search over the service supervisor (`Machine::step` + production
//! ownership target selection `signal_target_ours`).
//!
//! Models real ownership and survival failure paths without assuming them away:
//! - Leader surviving holder death (detached from dead holder epoch, optionally with closed fd 100)
//! - Leader closing fd 100 (`run.lock`) while still running
//! - Production signal-target selection (`signal_target_ours`) across leader, fd-100 flock orphan,
//!   stranger reusing a dead leader's PID/PGID with a different birth time, low-fd reader, and unlocked fd-100 opener
//! - Async/delayed signal completion with the production `still` + generation fence guard
//! - Core crash, reboot, keep-sessions-off quit, late stale-generation exits, and spec replacement
//!
//! Default test stays within small-scope depth (`depth <= 4`, `< 1 s`); the deep sweep runs under
//! `#[ignore = "the same for long: deep service supervisor state-space sweep"]`.

use std::collections::{BTreeSet, VecDeque};

use deckhand_protocol::{
    activity::Exit,
    plugin::{RestartPolicy, StartPolicy},
};

use crate::services::{Claim, Effects, Event, Facts, HolderState, Machine, Status, StopIntent, Why, may_run, signal_target_ours};

const HASH_A: u64 = 0x1111_2222;
const HASH_B: u64 = 0x3333_4444;

/// A live service leader process in the synthetic OS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct OsLeader {
    pid: u32,
    born: u64,
    /// Holder epoch that spawned this leader (may differ from current holder epoch if leader survived holder death).
    epoch: u16,
    generation: u16,
    /// True while this leader still holds the inherited exclusive `flock` at fd 100.
    holds_lock_100: bool,
}

/// An asynchronous signal worker queued by `TERM`, `KILL`, or `CLEANUP`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct PendingSig {
    generation: u16,
    target_leader: Option<(u32, u64)>,
    force: bool,
    is_cleanup: bool,
}

/// Synthetic OS + holder world for a single service in the exhaustive search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct OsSvc {
    leader: Option<OsLeader>,
    /// An orphaned child holds the exclusive `flock` at `RUN_LOCK_FD` (100) after the leader exited or holder died.
    child_holds_lock_100: bool,
    /// A stranger reusing a dead leader's PID/PGID with a DIFFERENT birth time: NEVER ours.
    reused_group_stranger: Option<(u32, u64)>,
    /// A stranger holding `run.lock` on a low fd (e.g. `tail -f`) without flock: NEVER ours.
    foreign_low_fd_reader: bool,
    /// A stranger that opened `run.lock` at fd 100 WITHOUT holding its flock: NEVER ours.
    foreign_unlocked_fd100: bool,
    /// A stale generation number available to fire `ExitSeenLate`.
    stale_gen: u16,
    /// Next synthetic PID/birth counter (bounded in canonical key).
    next_id: u32,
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
    pending_restart: bool,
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
        pending_restart: m.pending_restart,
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
    /// Leader recorded in durable `Life` for the current live instance.
    rec_leader: Option<(u32, u64)>,
    /// Previous leader recorded in durable `Life` while `prev` is pending.
    prev_leader: Option<(u32, u64)>,
    /// Asynchronous in-flight signal worker waiting to execute.
    pending_sig: Option<PendingSig>,
    /// Independent reference twin: true iff the user's last stop/start/restart decision was `Stop`.
    twin_stopped: bool,
    /// Persisted `Life` snapshot as of the last core commit (used by `CoreGone`).
    saved_live: bool,
    saved_prev: bool,
    saved_epoch: u16,
    saved_hash: u64,
    saved_leader: Option<(u32, u64)>,
    saved_prev_leader: Option<(u32, u64)>,
    saved_pending_delete: bool,
    saved_pending_restart: bool,
    /// Count of spawns attempted while a leader or fd-100 child still existed.
    bad_spawns: u32,
    /// Count of signals sent to a non-owned stranger (low-fd reader, unlocked fd-100 opener, or reused-group stranger).
    stranger_signals: u32,
    /// Count of delayed signals that hit a newer replacement generation.
    wrong_gen_signals: u32,
    /// Count of forgotten live/locked services.
    forgotten: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct WorldKey {
    holder: Holder,
    leader_same_epoch: bool,
    leader_alive: bool,
    leader_holds_lock: bool,
    child_holds_lock_100: bool,
    has_reused_stranger: bool,
    foreign_low_fd_reader: bool,
    foreign_unlocked_fd100: bool,
    has_pending_sig: u8, // 0=none, 1=stale, 2=current-term, 3=current-kill, 4=current-cleanup
    has_stale_gen: bool,
    m: MachineKey,
    twin_stopped: bool,
}

#[derive(Debug, Clone, Copy)]
enum Fault {
    AllowSpawnBesideLock,
    SignalForeignReader,
    SignalUnlockedFd100,
    SkipStillGuardOnDelayedSignal,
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
    leader_survived_holder_death: usize,
    closed_lock_fd: usize,
    reused_group_spared: usize,
    foreign_spared: usize,
    unlocked_fd100_spared: usize,
    async_signals_completed: usize,
    async_stale_signals_dropped: usize,
    stop_beats_restart: usize,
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
            os: OsSvc { leader: None, child_holds_lock_100: false, reused_group_stranger: None, foreign_low_fd_reader: false, foreign_unlocked_fd100: false, stale_gen: 0, next_id: 100 },
            rec_leader: None,
            prev_leader: None,
            pending_sig: None,
            twin_stopped: false,
            saved_live: false,
            saved_prev: false,
            saved_epoch: 0,
            saved_hash: 0,
            saved_leader: None,
            saved_prev_leader: None,
            saved_pending_delete: false,
            saved_pending_restart: false,
            bad_spawns: 0,
            stranger_signals: 0,
            wrong_gen_signals: 0,
            forgotten: 0,
        }
    }

    fn key(&self) -> WorldKey {
        let sig_kind = match self.pending_sig {
            None => 0,
            Some(sig) if !self.sig_is_still_wanted(sig) => 1,
            Some(sig) if sig.is_cleanup => 4,
            Some(sig) if sig.force => 3,
            Some(_) => 2,
        };
        WorldKey {
            holder: self.holder,
            leader_same_epoch: self.os.leader.is_some_and(|l| l.epoch == self.epoch),
            leader_alive: self.os.leader.is_some(),
            leader_holds_lock: self.os.leader.is_some_and(|l| l.holds_lock_100),
            child_holds_lock_100: self.os.child_holds_lock_100,
            has_reused_stranger: self.os.reused_group_stranger.is_some(),
            foreign_low_fd_reader: self.os.foreign_low_fd_reader,
            foreign_unlocked_fd100: self.os.foreign_unlocked_fd100,
            has_pending_sig: sig_kind,
            has_stale_gen: self.os.stale_gen != 0 && u64::from(self.os.stale_gen) != self.m.generation,
            m: machine_key(&self.m),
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
        self.saved_leader = self.rec_leader;
        self.saved_prev_leader = self.prev_leader;
        self.saved_pending_delete = self.m.pending_delete || (self.m.status == Status::Stopping && self.m.intent == StopIntent::Delete);
        self.saved_pending_restart = self.m.pending_restart || (self.m.status == Status::Stopping && matches!(self.m.intent, StopIntent::Restart | StopIntent::Recover));
        if self.m.live
            && let Some(l) = self.os.leader
        {
            self.saved_epoch = l.epoch;
        }
    }

    /// Production `AfterSignal::still` predicate mirrored directly in the model.
    fn sig_is_still_wanted(&self, sig: PendingSig) -> bool {
        let g = u64::from(sig.generation);
        if sig.is_cleanup {
            return self.m.prev && self.m.prev_gen == g && self.prev_leader == sig.target_leader;
        }
        if self.m.status != Status::Stopping {
            return false;
        }
        (self.m.live && self.m.generation == g && self.rec_leader == sig.target_leader) || (!self.m.live && self.m.prev && self.m.prev_gen == g && self.prev_leader == sig.target_leader)
    }

    fn lock_is_held(&self) -> bool {
        self.os.leader.is_some_and(|l| l.holds_lock_100) || self.os.child_holds_lock_100
    }

    fn leader_matches(&self, target: Option<(u32, u64)>) -> bool {
        matches!((self.os.leader, target), (Some(l), Some((pid, born))) if l.pid == pid && l.born == born)
    }

    fn queue_sig(&mut self, generation: u64, force: bool, is_cleanup: bool) {
        let target_leader = if is_cleanup { self.prev_leader } else { self.rec_leader.or(self.prev_leader) };
        self.pending_sig = Some(PendingSig { generation: generation as u16, target_leader, force, is_cleanup });
    }

    fn apply_event(&mut self, ev: Event, fault: Option<Fault>, cov: &mut Coverage, depth: u8) -> Result<(), String> {
        let f = self.facts();
        let Ok(fx) = self.m.step(ev, f) else {
            return Ok(());
        };
        if !self.m.prev {
            self.prev_leader = None;
        }
        self.sync_saved();
        if depth > 6 {
            return Ok(());
        }
        if fx.contains(Effects::TERM) {
            self.queue_sig(self.m.generation, false, false);
        }
        if fx.contains(Effects::KILL) {
            self.queue_sig(self.m.generation, true, false);
        }
        if fx.contains(Effects::CLEANUP) {
            if self.os.child_holds_lock_100 {
                cov.child_lock_cleanups += 1;
            }
            if matches!(fault, Some(Fault::AllowSpawnBesideLock)) {
                if self.m.prev {
                    let generation = self.m.prev_gen;
                    self.apply_event(Event::GroupGone { generation }, fault, cov, depth + 1)?;
                }
            } else {
                self.queue_sig(self.m.prev_gen, true, true);
            }
        }
        if fx.contains(Effects::SPAWN) {
            let allow_bad = matches!(fault, Some(Fault::AllowSpawnBesideLock));
            // PreSpawnWork checks `run.lock` and fails closed if any process holds the lock.
            let occupied_real = self.os.leader.is_some() || self.os.child_holds_lock_100;
            let lock_held = self.lock_is_held();
            if lock_held && !allow_bad {
                let generation = self.m.generation;
                self.apply_event(Event::SpawnFailed { matches: true, generation }, fault, cov, depth + 1)?;
            } else {
                if occupied_real {
                    self.bad_spawns += 1;
                }
                self.os.next_id = self.os.next_id.wrapping_add(1).max(100);
                let pid = self.os.next_id;
                let born = u64::from(pid) * 10 + 1;
                self.os.leader = Some(OsLeader { pid, born, epoch: self.epoch, generation: self.m.generation as u16, holds_lock_100: true });
                self.os.child_holds_lock_100 = false;
                self.os.reused_group_stranger = None;
                self.rec_leader = Some((pid, born));
                let hash = self.m.approved;
                let generation = self.m.generation;
                self.apply_event(Event::Spawned { hash, generation }, fault, cov, depth + 1)?;
            }
        }
        Ok(())
    }

    fn execute_pending_signal(&mut self, fault: Option<Fault>, cov: &mut Coverage) -> Result<(), String> {
        let Some(sig) = self.pending_sig.take() else {
            return Ok(());
        };
        let skip_still = matches!(fault, Some(Fault::SkipStillGuardOnDelayedSignal));
        if !self.sig_is_still_wanted(sig) {
            if !skip_still {
                cov.async_stale_signals_dropped += 1;
                return Ok(());
            }
            // Planted fault: delayed signal runs without `still` guard against replacement generation!
            if self.os.leader.is_some_and(|l| l.generation != sig.generation && l.holds_lock_100) {
                self.wrong_gen_signals += 1;
            }
        }
        cov.async_signals_completed += 1;

        let leader_alive = self.leader_matches(sig.target_leader);

        // 1. Check foreign low-fd reader via production `signal_target_ours`.
        if self.os.foreign_low_fd_reader {
            let ours = signal_target_ours(9001, 50, 9001, sig.target_leader, leader_alive, false);
            if ours || matches!(fault, Some(Fault::SignalForeignReader)) {
                self.stranger_signals += 1;
            } else {
                cov.foreign_spared += 1;
            }
        }

        // 2. Check unrelated unlocked fd-100 opener via production `signal_target_ours`.
        if self.os.foreign_unlocked_fd100 {
            let ours = signal_target_ours(9002, 51, 9002, sig.target_leader, leader_alive, false);
            if ours || matches!(fault, Some(Fault::SignalUnlockedFd100)) {
                self.stranger_signals += 1;
            } else {
                cov.unlocked_fd100_spared += 1;
            }
        }

        // 3. Check stranger reusing a dead leader's PID/PGID with a DIFFERENT birth time.
        if let Some((spid, sborn)) = self.os.reused_group_stranger {
            let ours = signal_target_ours(spid, sborn, spid, sig.target_leader, leader_alive, false);
            if ours {
                self.stranger_signals += 1;
            } else {
                cov.reused_group_spared += 1;
            }
        }

        // 4. Evaluate real leader (including one that closed fd 100!) via production `signal_target_ours`.
        if let Some(l) = self.os.leader {
            let ours = signal_target_ours(l.pid, l.born, l.pid, sig.target_leader, leader_alive, l.holds_lock_100 && self.lock_is_held());
            if ours {
                if u64::from(l.generation) != u64::from(sig.generation) {
                    self.wrong_gen_signals += 1;
                }
                if sig.force {
                    self.os.stale_gen = l.generation;
                    self.os.leader = None;
                }
            }
        }

        // 5. Evaluate orphaned fd-100 flock holder via production `signal_target_ours`.
        if self.os.child_holds_lock_100 {
            let ours = signal_target_ours(8001, 77, 8001, sig.target_leader, leader_alive, true);
            if ours && sig.force {
                self.os.child_holds_lock_100 = false;
            }
        }

        // Post-signal inspection (`AfterSignal::go_on`): settle only if `!may_run` AND generation matches!
        let still_leader_alive = self.leader_matches(sig.target_leader);
        let still_lock_held = self.lock_is_held();
        if !may_run(still_leader_alive, still_lock_held, false) {
            if !sig.is_cleanup && self.m.live && u64::from(sig.generation) == self.m.generation && sig.target_leader.is_some() {
                self.prev_leader = self.rec_leader.take().or(self.prev_leader);
                let generation = self.m.generation;
                self.apply_event(Event::Exited { exit: Some(Exit::Signal(if sig.force { 9 } else { 15 })), port_held: false, generation }, fault, cov, 0)?;
            }
            if self.m.prev && u64::from(sig.generation) == self.m.prev_gen {
                let generation = self.m.prev_gen;
                self.apply_event(Event::GroupGone { generation }, fault, cov, 0)?;
            }
        }
        Ok(())
    }

    fn check_invariants(&mut self) -> Result<(), String> {
        if let Err(why) = self.m.check() {
            return Err(format!("Machine::check failed: {why} ({:?})", self.m));
        }
        if self.bad_spawns > 0 {
            return Err("spawned a second copy beside a live leader or fd-100 lock".into());
        }
        if self.stranger_signals > 0 {
            return Err("signalled a stranger (low-fd reader, unlocked fd-100 opener, or reused-group stranger)".into());
        }
        if self.wrong_gen_signals > 0 {
            return Err("delayed signal hit a newer replacement generation".into());
        }
        let os_active = self.os.leader.is_some() || self.os.child_holds_lock_100;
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
    CloseLockFd,
    ExitWithLockHeld { child_holds_lock: bool, spawn_reused_stranger: bool },
    ExitSeenLate,
    FinishSignal,
    Probe(bool),
    Tick,
    HolderHang,
    HolderGone { leader_survives: bool, orphan_child: bool },
    HolderBack,
    CoreGone { reboot: bool, keep_sessions_off: bool },
    ToggleForeignReader,
    ToggleUnlockedFd100,
}

const ALL_ACTIONS: &[Action] = &[
    Action::Start,
    Action::Stop,
    Action::Restart,
    Action::Delete,
    Action::SaveNewHash,
    Action::ToggleFileChanged,
    Action::CloseLockFd,
    Action::ExitWithLockHeld { child_holds_lock: false, spawn_reused_stranger: false },
    Action::ExitWithLockHeld { child_holds_lock: true, spawn_reused_stranger: true },
    Action::ExitSeenLate,
    Action::FinishSignal,
    Action::Probe(true),
    Action::Probe(false),
    Action::Tick,
    Action::HolderHang,
    Action::HolderGone { leader_survives: true, orphan_child: false },
    Action::HolderGone { leader_survives: false, orphan_child: true },
    Action::HolderBack,
    Action::CoreGone { reboot: false, keep_sessions_off: false },
    Action::CoreGone { reboot: true, keep_sessions_off: false },
    Action::CoreGone { reboot: false, keep_sessions_off: true },
    Action::ToggleForeignReader,
    Action::ToggleUnlockedFd100,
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
            if matches!(fault, Some(Fault::DeleteWhileLocked)) && w.lock_is_held() {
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
        Action::CloseLockFd => {
            let Some(ref mut l) = w.os.leader else {
                return Ok(None);
            };
            if !l.holds_lock_100 {
                return Ok(None);
            }
            l.holds_lock_100 = false;
            cov.closed_lock_fd += 1;
        }
        Action::ExitWithLockHeld { child_holds_lock, spawn_reused_stranger } => {
            let Some(l) = w.os.leader else {
                return Ok(None);
            };
            if w.holder != Holder::Up || l.epoch != w.epoch {
                return Ok(None);
            }
            let generation = u64::from(l.generation);
            w.os.stale_gen = l.generation;
            w.os.leader = None;
            w.os.child_holds_lock_100 = child_holds_lock;
            if spawn_reused_stranger {
                // Stranger reuses dead leader's PID/PGID with a different birth timestamp!
                w.os.reused_group_stranger = Some((l.pid, l.born.wrapping_add(1_000)));
            }
            w.prev_leader = w.rec_leader.take().or(w.prev_leader);
            cov.exits += 1;
            w.apply_event(Event::Exited { exit: Some(Exit::Code(1)), port_held: false, generation }, fault, cov, 0)?;
            if w.m.status == Status::Failed {
                cov.crash_loops += 1;
            }
            // If Stopping and nothing remains, allow immediate inspection to complete stop when no signal is executing.
            if w.m.status == Status::Stopping && !w.m.live && w.m.prev && !may_run(false, w.lock_is_held(), false) && w.pending_sig.is_none_or(|s| !s.force) {
                let prev_gen = w.m.prev_gen;
                // Keep any queued TERM signal in `pending_sig` so `FinishSignal` can test stale delayed delivery!
                w.apply_event(Event::GroupGone { generation: prev_gen }, fault, cov, 0)?;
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
        Action::FinishSignal => {
            if w.pending_sig.is_none() {
                return Ok(None);
            }
            w.execute_pending_signal(fault, cov)?;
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
        Action::HolderGone { leader_survives, orphan_child } => {
            if w.holder == Holder::Dead {
                return Ok(None);
            }
            w.holder = Holder::Dead;
            if let Some(l) = w.os.leader {
                w.prev_leader = w.rec_leader.take().or(w.prev_leader);
                if leader_survives {
                    // Realistic survival: a service without a controlling terminal gets no SIGHUP and survives holder death!
                    cov.leader_survived_holder_death += 1;
                } else {
                    w.os.stale_gen = l.generation;
                    w.os.leader = None;
                }
                if orphan_child {
                    w.os.child_holds_lock_100 = true;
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
            // Any in-memory async signal worker died with the old core.
            w.pending_sig = None;
            if reboot {
                // Reboot: all OS processes and locks are gone; new holder epoch starts.
                w.os.leader = None;
                w.os.child_holds_lock_100 = false;
                w.os.reused_group_stranger = None;
                w.os.foreign_low_fd_reader = false;
                w.os.foreign_unlocked_fd100 = false;
                w.holder = Holder::Up;
                w.epoch = w.epoch.wrapping_add(1).max(1);
                cov.reboots_lock_free += 1;
            } else if keep_sessions_off {
                // Keep sessions off: core ran StopAll before quitting; any surviving leader/orphan stays in OS
                // until killed by cleanup on the next core (never assumed magically gone!).
                w.holder = Holder::Up;
                w.epoch = w.epoch.wrapping_add(1).max(1);
                cov.keep_off_restarts += 1;
            } else if w.holder == Holder::Dead {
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
            next.live = if reboot { false } else { w.saved_live };
            next.inst_hash = w.saved_hash;
            next.prev = if reboot { false } else { w.saved_prev };
            next.pending_delete = w.saved_pending_delete;
            next.pending_restart = if reboot || next.stopped_by_user { false } else { w.saved_pending_restart };
            w.m = next;
            w.rec_leader = if reboot { None } else { w.saved_leader };
            w.prev_leader = if reboot { None } else { w.saved_prev_leader };

            let claim = if !w.m.live {
                Claim::None
            } else if w.holder == Holder::Up && w.os.leader.is_some_and(|l| l.epoch == w.epoch) && w.saved_epoch == w.epoch {
                cov.core_restarts_claimed += 1;
                Claim::Claimed
            } else if w.holder == Holder::Hung && w.saved_epoch == w.epoch {
                cov.core_restarts_away += 1;
                Claim::Away
            } else {
                w.prev_leader = w.rec_leader.take().or(w.prev_leader);
                cov.core_restarts_dead += 1;
                Claim::Dead
            };
            w.apply_event(Event::Boot { claim }, fault, cov, 0)?;
        }
        Action::ToggleForeignReader => {
            w.os.foreign_low_fd_reader = !w.os.foreign_low_fd_reader;
        }
        Action::ToggleUnlockedFd100 => {
            w.os.foreign_unlocked_fd100 = !w.os.foreign_unlocked_fd100;
        }
    }
    w.check_invariants()?;
    Ok(Some(w))
}

fn run_bfs(max_depth: usize, max_states: usize, fault: Option<Fault>) -> Result<Coverage, String> {
    let mut cov = Coverage::default();
    let mut visited: BTreeSet<WorldKey> = BTreeSet::new();
    let mut queue = VecDeque::new();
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
    // Small-scope default sweep (depth 4, < 1 s); deep depth-6 sweep lives in `exhaustive_state_space_deep`.
    let cov = run_bfs(4, 4_000, None).expect("exhaustive service supervisor sweep must hold all invariants");
    assert!(cov.states >= 500, "sweep explored too few states: {cov:?}");
    // Pair `always` invariants with `sometimes` reachability so every ownership/survival branch actually ran!
    assert!(cov.starts > 0, "never started: {cov:?}");
    assert!(cov.stops > 0, "never stopped: {cov:?}");
    assert!(cov.restarts > 0, "never restarted: {cov:?}");
    assert!(cov.deletes > 0, "never deleted: {cov:?}");
    assert!(cov.exits > 0, "never exited: {cov:?}");
    assert!(cov.closed_lock_fd > 0, "never modelled closed fd 100: {cov:?}");
    assert!(cov.leader_survived_holder_death > 0, "never modelled leader surviving holder death: {cov:?}");
    assert!(cov.child_lock_cleanups > 0, "never cleaned up fd-100 lock held by child: {cov:?}");
    assert!(cov.async_signals_completed > 0, "never completed async signal: {cov:?}");
    assert!(cov.async_stale_signals_dropped > 0, "never dropped stale delayed signal: {cov:?}");
    assert!(cov.reused_group_spared > 0, "never spared reused-group stranger with mismatched born: {cov:?}");
    assert!(cov.foreign_spared > 0, "never spared low-fd foreign reader: {cov:?}");
    assert!(cov.unlocked_fd100_spared > 0, "never spared unlocked fd-100 opener: {cov:?}");
    assert!(cov.probes_ok > 0 && cov.probes_fail > 0, "never probed: {cov:?}");
    assert!(cov.core_restarts_claimed > 0, "never claimed live service after core restart: {cov:?}");
    assert!(cov.core_restarts_away > 0, "never marked Away on hung holder restart: {cov:?}");
    assert!(cov.core_restarts_dead > 0, "never handled Dead claim after core restart: {cov:?}");
    assert!(cov.reboots_lock_free > 0, "never rebooted with lock free: {cov:?}");
    assert!(cov.stop_beats_restart > 0, "never exercised Stop beating Restart: {cov:?}");
    assert!(cov.changed_refused > 0, "never refused start on changed file: {cov:?}");
    assert!(cov.replace_saves > 0, "never replaced running service on save: {cov:?}");
    assert!(cov.keep_off_restarts > 0, "never restarted service with keep_sessions off: {cov:?}");
}

#[test]
#[ignore = "the same for long: deep service supervisor state-space sweep"]
fn exhaustive_state_space_deep() {
    let cov = run_bfs(6, 20_000, None).expect("deep service supervisor sweep must hold all invariants");
    assert!(cov.states >= 5_000, "deep sweep explored too few states: {cov:?}");
    assert!(cov.late_exits_ignored > 0, "never tested late stale-generation exit: {cov:?}");
    assert!(cov.unhealthy > 0, "never reached Unhealthy: {cov:?}");
    assert!(cov.async_stale_signals_dropped > 0, "never dropped stale delayed signal: {cov:?}");
}

#[test]
fn exhaustive_sweep_reaches_crash_loop_and_catches_faults() {
    // Dedicated focused path confirms crash loop (5 failures) and late-exit rejection.
    let mut w = World::new(StartPolicy::Deckhand, RestartPolicy::OnFailure, true);
    let mut cov = Coverage::default();
    w = step_action(w, Action::Start, None, &mut cov).unwrap().unwrap();
    for _ in 0..5 {
        w = step_action(w, Action::ExitWithLockHeld { child_holds_lock: false, spawn_reused_stranger: false }, None, &mut cov).unwrap().unwrap();
        w = step_action(w, Action::FinishSignal, None, &mut cov).unwrap().unwrap();
        if w.m.status == Status::Backoff {
            w = step_action(w, Action::Tick, None, &mut cov).unwrap().unwrap();
        }
    }
    assert_eq!(w.m.status, Status::Failed);
    assert!(cov.crash_loops > 0);
    // Restart from Failed -> spawns a fresh generation so `stale_gen != m.generation`, then verify late exit is ignored.
    w = step_action(w, Action::Start, None, &mut cov).unwrap().unwrap();
    let _ = step_action(w, Action::ExitSeenLate, None, &mut cov).unwrap().unwrap();
    assert!(cov.late_exits_ignored > 0);

    // Every planted fault MUST be caught RED by the exhaustive sweep!
    for fault in [Fault::AllowSpawnBesideLock, Fault::SignalForeignReader, Fault::SignalUnlockedFd100, Fault::SkipStillGuardOnDelayedSignal, Fault::ForgetStoppedOnCoreGone, Fault::DeleteWhileLocked] {
        let err = run_bfs(4, 3_500, Some(fault)).expect_err(&format!("fault {fault:?} must fail RED"));
        assert!(!err.is_empty());
    }
}
