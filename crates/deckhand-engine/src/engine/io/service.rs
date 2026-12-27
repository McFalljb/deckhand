//! OS hooks for managed services: run-lock ownership, verified group/lock signaling,
//! TCP health probes, and declared-port occupancy checks.
//!
//! Ownership verification rechecks every target right before signaling:
//! - While the recorded leader (`ProcessId { pid, started }`) still lives, its process group is ours.
//! - While `run.lock` is held (`flock`), any live non-zombie process holding fd `RUN_LOCK_FD` (100)
//!   on that exact `(dev, ino)` is ours.
//! - A process with `run.lock` open on any other fd (e.g. a low-fd reader) is never signalled.
//! - In doubt (`uncertain == true`), nothing is signalled and no second copy is started.

/// Inherited file descriptor where the session holder places `run.lock` for service children.
pub const RUN_LOCK_FD: i32 = 100;

/// What an inspection or verified signal pass observed for a service instance.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ServiceProcess {
    /// The recorded leader still lives with its exact recorded start time.
    pub leader_alive: bool,
    /// Some process currently holds `flock(LOCK_EX)` on `run.lock`.
    pub lock_held: bool,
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
        self.leader_alive || self.lock_held || self.uncertain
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
