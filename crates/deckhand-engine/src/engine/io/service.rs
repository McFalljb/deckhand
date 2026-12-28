//! OS hooks and single shared ownership/eligibility policy for managed services:
//! run-lock occupancy fence, verified leader/group signaling,
//! TCP health probes, and declared-port occupancy checks.
//!
//! Ownership verification separates occupancy (which blocks starting a second copy or deleting
//! a service) from positive signal authority:
//! - While the recorded leader (`ProcessId { pid, started }`) still lives, its own process and
//!   verified members of its process group are eligible for signaling.
//! - Without a generation-bound witness, the reusable `run.lock` proves
//!   occupancy ONLY (fence), NEVER signal authorization — an unrelated exclusive reacquirer,
//!   shared `flock(LOCK_SH)` holder, low-fd reader, unlocked fd-100 opener, or stranger reusing
//!   a dead leader's group is NEVER eligible for signaling.
//! - In doubt (`uncertain == true`), nothing is signalled and no second copy is started.

use deckhand_holder_wire::{ChildKey, launch::Attempt};

use super::ProcessId;

/// Stays with a generation even after the holder has released the child.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ServiceReceipt {
    pub attempt: Attempt,
    pub child: ChildKey,
    pub holder: deckhand_holder_wire::Instance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceControl {
    Inspect,
    Signal(ServiceSignal),
    /// The original holder or this exact pending start is confirmed gone. Race a late child before cleanup.
    Recover,
    /// The absence proof has committed and all control workers have drained.
    Retire,
}

/// Inherited file descriptor where the session holder places `run.lock` for service children.
pub const RUN_LOCK_FD: i32 = 100;

/// Observed occupancy of a service's `run.lock` file: separates occupancy (blocker) from positive ownership.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockOccupancy {
    /// Lock file does not exist or `LOCK_EX | LOCK_NB` succeeded (free).
    Free,
    /// A shared (`LOCK_SH`) flock is held: occupies the lock (`may_run` blocker), NEVER eligible for signaling.
    Shared,
    /// An exclusive (`LOCK_EX`) flock is proven held on `(dev, ino)` (`LOCK_SH | LOCK_NB` returned `EWOULDBLOCK`).
    Exclusive { dev: u64, ino: u64 },
    /// Lock state could not be determined: fail closed (`may_run` blocker), NEVER eligible for signaling.
    Uncertain,
}

impl LockOccupancy {
    /// True when the lock blocks spawning a replacement instance (either exclusive or shared).
    pub const fn is_held(self) -> bool {
        matches!(self, Self::Shared | Self::Exclusive { .. })
    }

    /// True when the lock state itself could not be verified.
    pub const fn is_uncertain(self) -> bool {
        matches!(self, Self::Uncertain)
    }

    /// Returns `(dev, ino)` ONLY when an exclusive (`LOCK_EX`) flock is proven held.
    pub const fn exclusive_id(self) -> Option<(u64, u64)> {
        match self {
            Self::Exclusive { dev, ino } => Some((dev, ino)),
            Self::Free | Self::Shared | Self::Uncertain => None,
        }
    }
}

/// Snapshot of one observed process passed into the single shared eligibility predicate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObservedProc {
    pub pid: u32,
    pub born: u64,
    pub group: u32,
    /// True iff this process holds the proven EXCLUSIVE `flock(LOCK_EX)` on `run.lock` at `RUN_LOCK_FD` (100).
    /// Must be `false` for low-fd readers/lockers, unlocked fd-100 openers, and shared (`LOCK_SH`) holders.
    pub holds_exclusive_lock_100: bool,
}

/// Single shared eligibility decision for service signaling used by production (`deckhand-serve`),
/// simulation (`deckhand-engine::testing`), and proofs (`deckhand-core::services`).
///
/// Without a generation-bound witness, the reusable `run.lock` is an occupancy fence ONLY
/// and NEVER authorizes signaling. Only an independently verified live leader and verified members
/// of its process group may be signalled.
pub const fn eligible_for_signal(proc: ObservedProc, my_pid: u32, leader: Option<ProcessId>, leader_alive: bool, _lock: LockOccupancy) -> bool {
    if proc.pid <= 1 || proc.pid == my_pid || proc.born == 0 {
        return false;
    }
    leader_alive
        && match leader {
            Some(l) if l.pid > 1 && l.started != 0 => (proc.pid == l.pid && proc.born == l.started) || (proc.group == l.pid && proc.pid != l.pid),
            _ => false,
        }
}

/// Single shared eligibility decision for daemonization port ownership (`service_port_held`):
/// returns `true` iff `proc` belongs to this service (non-reused leader group or proven inheritor of both locks).
pub const fn owns_service_port(proc: ObservedProc, my_pid: u32, leader: Option<ProcessId>, leader_reused: bool, inherited: bool) -> bool {
    if proc.pid <= 1 || proc.pid == my_pid || proc.born == 0 {
        return false;
    }
    let in_own_group = !leader_reused
        && match leader {
            Some(l) if l.pid > 1 && l.started != 0 => (proc.pid == l.pid && proc.born == l.started) || (proc.group == l.pid && proc.born >= l.started),
            _ => false,
        };
    in_own_group || (inherited && proc.holds_exclusive_lock_100)
}

/// What an inspection or verified signal pass observed for a service instance.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ServiceProcess {
    /// The recorded leader still lives with its exact recorded start time.
    pub leader_alive: bool,
    /// Some process currently holds `flock` (exclusive or shared) on `run.lock`.
    pub lock_held: bool,
    /// A survivor still holds both inherited locks, including this generation's witness.
    pub inherited: bool,
    /// True when the system could not prove the leader and lock are both gone (fail closed).
    pub uncertain: bool,
    /// Number of verified owned targets signalled (`0` for inspect-only).
    pub signaled: usize,
    /// Human-readable description of who still holds the service or its run lock, if still present.
    pub held_by: Option<String>,
}

impl ServiceProcess {
    /// True iff a process of this service may still be running (fail closed on uncertainty).
    pub fn may_run(&self) -> bool {
        self.leader_alive || self.lock_held || self.inherited || self.uncertain
    }
}

/// Whether a local TCP port is currently occupied by another program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortBusy {
    Free,
    Held { pid: Option<u32>, name: Option<String>, every_interface: bool },
}

/// Signal to deliver to verified owned processes of a service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceSignal {
    /// Graceful stop (`SIGTERM`).
    Term,
    /// Force stop or post-exit cleanup (`SIGKILL`).
    Kill,
}
