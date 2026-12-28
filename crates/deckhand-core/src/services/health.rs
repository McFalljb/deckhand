//! Health checks and timing constants for managed services.
//!
//! Fixed intervals (matching plan §3.11):
//! - No probe declared: `Running` after 3 s alive (`ALIVE_MS`).
//! - `tcp:<port>` probe: every 1 s while `Starting` (up to 60 s `START_TIMEOUT_MS`), then every 30 s.
//! - 3 consecutive failures (`UNHEALTHY_AFTER`) mark `Unhealthy` and trigger recovery unless `restart = "never"`.
//! - Backoff resets after 10 min continuously `Running` (`BACKOFF_RESET_MS`).

use std::time::Duration;

use deckhand_protocol::error::Refusal;

use crate::{
    engine::io::{Effect, Outside, Pool, PortBusy, ProcessId, ServiceReceipt, Work},
    model::place::Place,
};

/// Longest a service stays in `Starting` before recovery (`StartTimeout`).
pub const START_TIMEOUT_MS: u64 = 60_000;
/// Without a declared health check, a service becomes `Running` once alive this long.
pub const ALIVE_MS: u64 = 3_000;
/// Graceful stop (`SIGTERM`) grace before force stop (`SIGKILL`).
pub const STOP_GRACE_MS: u64 = 10_000;
/// Shared budget for `StopAll` (SIGTERM, then SIGKILL at 10 s, finishing within 12 s).
pub const STOP_ALL_BUDGET_MS: u64 = 12_000;
/// Safety wait bound for `updates::quit` waiting on `services::stop_all` (above the 12 s service budget).
pub const STOP_ALL_WAIT: Duration = Duration::from_secs(15);
/// After `SIGKILL`, re-check and signal owned remnants every 2 s until proven gone.
pub const KILL_AGAIN_MS: u64 = 2_000;
/// Health check cadence while `Starting`.
pub const PROBE_STARTING_MS: u64 = 1_000;
/// Health check cadence once `Running` or `Unhealthy`.
pub const PROBE_EVERY_MS: u64 = 30_000;
/// TCP probe timeout while `Starting`.
pub const PROBE_STARTING_TIMEOUT: Duration = Duration::from_millis(800);
/// TCP probe timeout once `Running` or `Unhealthy`.
pub const PROBE_RUNNING_TIMEOUT: Duration = Duration::from_secs(5);
/// Consecutive probe failures before transitioning `Running -> Unhealthy`.
pub const UNHEALTHY_AFTER: u8 = 3;
/// Maximum exponential backoff delay (5 minutes).
pub const BACKOFF_MAX_MS: u64 = 300_000;
/// Continuous `Running` duration after which exponential backoff resets (10 minutes).
pub const BACKOFF_RESET_MS: u64 = 600_000;
/// Window for crash-loop detection (10 minutes).
pub const LOOP_WINDOW_MS: u64 = 600_000;
/// Failed starts within `LOOP_WINDOW_MS` that trip crash-loop `Failed` + bell.
pub const LOOP_FAILS: usize = 5;
/// Clean exit 0 within 3 s while a declared port stays held indicates daemonization.
pub const DAEMON_MS: u64 = 3_000;
/// Uncounted retry delay while waiting for a previous group's cleanup to finish.
pub const CLEANUP_RETRY_MS: u64 = 1_000;

/// Exponential backoff delay in milliseconds: 1 s, 2 s, 4 s, ..., capped at 5 min.
pub const fn backoff_ms(n: u8) -> u64 {
    if n >= 9 {
        return BACKOFF_MAX_MS;
    }
    let delay = 1_000_u64 << n;
    if delay > BACKOFF_MAX_MS { BACKOFF_MAX_MS } else { delay }
}

/// Result of one TCP health probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProbeResult {
    pub ok: bool,
    pub every_interface: bool,
}

/// Probes `tcp:<port>` on loopback (`127.0.0.1` / `[::1]`) and notes wildcard binding if observable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HealthProbeWork {
    pub port: u16,
    pub timeout: Duration,
}

impl Work for HealthProbeWork {
    type Made = ProbeResult;
    const POOL: Pool = Pool::Network;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(10);

    fn work(self, outside: &mut dyn Outside) -> Result<ProbeResult, Refusal> {
        let ok = outside.tcp_probe(self.port, self.timeout);
        let every_interface = if ok { matches!(outside.port_owner(self.port), PortBusy::Held { every_interface: true, .. }) } else { false };
        Ok(ProbeResult { ok, every_interface })
    }
}

/// Checks whether any declared port of a service is still listened on by a process belonging to this service
/// (its own process group or inherited `run.lock` flock holder) right after an early exit 0 (daemonization check).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExitPortCheckWork {
    pub receipt: ServiceReceipt,
    pub lock: Place,
    pub leader: Option<ProcessId>,
    pub ports: Vec<u16>,
}

impl Work for ExitPortCheckWork {
    type Made = bool;
    const POOL: Pool = Pool::Network;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(5);

    fn work(self, outside: &mut dyn Outside) -> Result<bool, Refusal> {
        Ok(outside.service_port_held(&self.lock, self.leader, &self.receipt, &self.ports))
    }
}
