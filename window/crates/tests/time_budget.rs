//! Time budgets for the window's tests, as the core's `perf_expect` has them (docs/TESTING.md, "Timing
//! tests"). A test takes this file in with `#[path]`.
#![allow(dead_code)] // (not everyone uses all of it)

use std::time::Duration;

/// How many times its budget a test may take: what a user waits on, and the rest. A busy machine makes
/// a test up to 3 times slower, in processor time too.
pub const USER: u32 = 3;
pub const REST: u32 = 10;

/// The processor time of this thread: what the work costs, whatever else the machine is doing.
pub fn ran() -> Duration {
    #[cfg(unix)]
    return rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime).try_into().unwrap();
    #[cfg(not(unix))]
    std::time::UNIX_EPOCH.elapsed().unwrap()
}

/// How many times its budget a test may take here.
pub fn gated(gate: u32) -> u32 {
    if std::env::var("DECKHAND_PERF_STRICT").is_ok_and(|on| on == "1") { 1 } else { gate }
}

/// Reports `took`, and fails past `gate` times the budget, or past the budget itself with
/// DECKHAND_PERF_STRICT=1 (for a quiet machine).
#[track_caller]
pub fn expect(label: &str, took: Duration, budget: Duration, gate: u32) {
    if took <= budget {
        return println!("PERF {label}: took {took:?} (budget {budget:?})");
    }
    let gate = gated(gate);
    println!("PERF OVER BUDGET {label}: took {took:?} (budget {budget:?}; fails past {gate}x)");
    assert!(took <= budget * gate, "{label} took {took:?}: over {gate}x the budget of {budget:?}");
}
