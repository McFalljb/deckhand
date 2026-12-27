//! Untrusted view ingestion (`told_by`), delta/full view budgets, frozen picture, and `view_rev` result barrier.

use std::time::Duration;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    id::{HasIds, MachineId, RequestId, told_by},
    json,
    limits::{CORE_JSON, VIEWS_BYTES_MAX},
    message::Final,
    view::{Replica, ViewDelta, ViewFull, ViewRev, Views},
};

use super::link::ConnGen;

/// Cumulative decoded delta bytes allowed between full views before asking for a fresh whole view (v1: 4 MiB).
/// A full view has its own bound (`VIEWS_BYTES_MAX`) and never counts toward this budget.
pub const MIRROR_DELTA_BUDGET_MAX: usize = 4 << 20;
/// Wait before requesting another full view after a full view failed to decode or validate (v1: 30 s).
pub const FULL_RETRY_WAIT: Duration = Duration::from_secs(30);
/// Maximum number of results held waiting for their `view_rev` on one machine link.
pub const HELD_RESULTS_MAX: usize = 256;

/// What the caller should send or do after feeding a view message into [`ViewGate`].
#[derive(Debug, Clone, PartialEq)]
pub enum GateAction {
    /// View was applied; these held results are now covered and ready to deliver (in arrival order).
    Applied(Vec<ReleasedResult>),
    /// Delta ignored (waiting for a full view) or bad full view waiting for its 30 s retry timer.
    Skip,
    /// Ask the peer once for a fresh whole view (`view.subscribe` with `Selector::Mirror`).
    RequestFull,
}

/// A result released from the `view_rev` barrier once its required view has been applied.
#[derive(Debug, Clone, PartialEq)]
pub struct ReleasedResult {
    pub id: RequestId,
    pub answer: Final,
    pub needs: ViewRev,
    pub from_gen: ConnGen,
}

/// Result held back until the mirror view covers `needs` (or the new link's first whole view arrives).
#[derive(Debug, Clone, PartialEq)]
struct HeldResult {
    id: RequestId,
    answer: Final,
    needs: ViewRev,
    from_gen: ConnGen,
}

/// Per-machine view replica, stream budget, and `view_rev` barrier.
#[derive(Debug, Clone, PartialEq)]
pub struct ViewGate {
    machine: MachineId,
    /// Generation of the currently adopted connection.
    current_gen: ConnGen,
    /// Whether a complete valid whole view (`ViewFull`/`ViewLarge`) has been applied on `current_gen`.
    has_full_on_current: bool,
    /// Active protocol replica used for delta continuity and `covers(needs)` on `current_gen`.
    active: Replica,
    /// Last complete valid views shown to the user; stays frozen across disconnects and bad deltas until replaced.
    frozen: Option<Views>,
    /// Cumulative delta bytes applied since the last valid whole view.
    delta_bytes: usize,
    /// Waiting for a whole view; further deltas are ignored until one arrives.
    want_full: bool,
    /// When a refused full view may be requested again (`now + 30 s`).
    full_retry_at: Option<Moment>,
    /// Results held back waiting for their `view_rev` (or for the new link's first whole view).
    held: Vec<HeldResult>,
}

impl ViewGate {
    pub fn new(machine: MachineId, conn_gen: ConnGen) -> Self {
        Self { machine, current_gen: conn_gen, has_full_on_current: false, active: Replica::default(), frozen: None, delta_bytes: 0, want_full: false, full_retry_at: None, held: Vec::new() }
    }

    pub fn current_gen(&self) -> ConnGen {
        self.current_gen
    }

    /// Last complete valid mirrored views (frozen across disconnects; cleared only on machine removal).
    pub fn views(&self) -> Option<&Views> {
        self.frozen.as_ref()
    }

    pub fn has_full_on_current(&self) -> bool {
        self.has_full_on_current
    }

    pub fn wants_full(&self) -> bool {
        self.want_full
    }

    pub fn held_count(&self) -> usize {
        self.held.len()
    }

    pub fn full_retry_at(&self) -> Option<Moment> {
        self.full_retry_at
    }

    /// Switches ownership to a newly adopted connection generation.
    ///
    /// Keeps the frozen picture and any previously held results (whose `from_gen < new_gen` will wait
    /// for the new link's first whole view regardless of revision number).
    pub fn adopt_connection(&mut self, new_gen: ConnGen) {
        debug_assert!(new_gen > self.current_gen, "connection generation must strictly increase");
        self.current_gen = new_gen;
        self.has_full_on_current = false;
        self.active = Replica::default();
        self.delta_bytes = 0;
        self.want_full = false;
        self.full_retry_at = None;
    }

    /// Link dropped: freezes the last valid views and stops accepting deltas until a new connection sends a whole view.
    pub fn on_disconnect(&mut self) {
        self.has_full_on_current = false;
        self.active = Replica::default();
        self.delta_bytes = 0;
        self.want_full = true;
        self.full_retry_at = None;
    }

    /// Applies an untrusted `ViewFull` received on `gen`.
    ///
    /// Tags every id with `self.machine` via `told_by` (refusing any third-machine or pre-tagged id).
    /// A full view is bounded by `VIEWS_BYTES_MAX` (never counted against the delta budget).
    pub fn take_full(&mut self, conn_gen: ConnGen, mut full: ViewFull, encoded_bytes: usize, now: Moment) -> GateAction {
        if conn_gen != self.current_gen {
            return GateAction::Skip;
        }
        if encoded_bytes as u64 > VIEWS_BYTES_MAX || sanitize_untrusted(self.machine, &mut full.views).is_err() {
            self.fail_full(now);
            return GateAction::Skip;
        }
        self.commit_full(full)
    }

    /// Applies raw JSON bytes of a `ViewLarge` stream received on `gen`.
    ///
    /// Bounded independently by `VIEWS_BYTES_MAX` and `CORE_JSON`; a bad whole view waits 30 s before retrying.
    pub fn take_large(&mut self, conn_gen: ConnGen, at: ViewRev, bytes: &[u8], now: Moment) -> GateAction {
        if conn_gen != self.current_gen {
            return GateAction::Skip;
        }
        if bytes.len() as u64 > VIEWS_BYTES_MAX {
            self.fail_full(now);
            return GateAction::Skip;
        }
        let Ok(mut views) = json::read::<Views>(bytes, CORE_JSON) else {
            self.fail_full(now);
            return GateAction::Skip;
        };
        if sanitize_untrusted(self.machine, &mut views).is_err() {
            self.fail_full(now);
            return GateAction::Skip;
        }
        self.commit_full(ViewFull { at, views })
    }

    /// Applies an untrusted `ViewDelta` received on `gen`.
    ///
    /// A bad or over-budget delta asks ONCE for a whole view and ignores all further deltas until it arrives,
    /// leaving the frozen picture intact (never publishing half a replacement).
    pub fn take_delta(&mut self, conn_gen: ConnGen, mut delta: ViewDelta, encoded_bytes: usize) -> GateAction {
        if conn_gen != self.current_gen || self.want_full {
            return GateAction::Skip;
        }
        if !self.has_full_on_current {
            self.want_full = true;
            return GateAction::RequestFull;
        }
        if self.delta_bytes.saturating_add(encoded_bytes) > MIRROR_DELTA_BUDGET_MAX {
            self.want_full = true;
            return GateAction::RequestFull;
        }
        if sanitize_untrusted(self.machine, &mut delta.moved).is_err() {
            self.want_full = true;
            return GateAction::RequestFull;
        }
        let mut next = self.active.clone();
        if next.delta(delta).is_err() {
            self.want_full = true;
            return GateAction::RequestFull;
        }
        self.active = next;
        self.frozen = Some(self.active.views().clone());
        self.delta_bytes = self.delta_bytes.saturating_add(encoded_bytes);
        GateAction::Applied(self.drain_ready())
    }

    /// Checks whether a 30 s retry timer after a bad full view has expired.
    pub fn due(&mut self, now: Moment) -> Option<GateAction> {
        let retry_at = self.full_retry_at?;
        if now >= retry_at {
            self.full_retry_at = None;
            return Some(GateAction::RequestFull);
        }
        None
    }

    /// Submits a finished command result to the `view_rev` barrier.
    ///
    /// Returns `Ok(Some(released))` immediately if the barrier is already satisfied, `Ok(None)` if held,
    /// or `Err(QueueFull)` if `HELD_RESULTS_MAX` would be exceeded.
    pub fn gate_result(&mut self, conn_gen: ConnGen, id: RequestId, answer: Final, needs: ViewRev) -> Result<Option<ReleasedResult>, Refusal> {
        if conn_gen != self.current_gen {
            return Ok(None);
        }
        let item = HeldResult { id, answer, needs, from_gen: conn_gen };
        if self.is_satisfied(&item) {
            return Ok(Some(ReleasedResult { id: item.id, answer: item.answer, needs: item.needs, from_gen: item.from_gen }));
        }
        if self.held.len() >= HELD_RESULTS_MAX {
            return Err(Refusal::new(ErrorCode::QueueFull, "Too many results are waiting for that machine's views."));
        }
        self.held.push(item);
        Ok(None)
    }

    /// Checks invariants on the gate and its held results / frozen replica.
    pub fn check(&self) {
        assert!(self.held.len() <= HELD_RESULTS_MAX, "held results exceed limit");
        if let Some(views) = &self.frozen {
            let mut copy = views.clone();
            let mut all_owned = true;
            copy.each_id(&mut |machine| all_owned &= *machine == Some(self.machine));
            assert!(all_owned, "mirrored view contains untagged or foreign-machine id");
        }
        if self.has_full_on_current {
            assert!(!self.want_full || self.full_retry_at.is_some() || self.delta_bytes <= MIRROR_DELTA_BUDGET_MAX);
        }
    }

    fn commit_full(&mut self, full: ViewFull) -> GateAction {
        self.active.full(full);
        self.frozen = Some(self.active.views().clone());
        self.has_full_on_current = true;
        self.delta_bytes = 0;
        self.want_full = false;
        self.full_retry_at = None;
        GateAction::Applied(self.drain_ready())
    }

    fn fail_full(&mut self, now: Moment) {
        self.want_full = true;
        self.full_retry_at = Some(now.after(FULL_RETRY_WAIT));
    }

    fn is_satisfied(&self, item: &HeldResult) -> bool {
        if !self.has_full_on_current {
            return false;
        }
        if item.from_gen < self.current_gen {
            // Promise 9: the first whole view of a new link satisfies every held result from an older link,
            // whatever its ViewRev number is (even after store rollback + clock set back).
            return true;
        }
        self.active.covers(item.needs)
    }

    fn drain_ready(&mut self) -> Vec<ReleasedResult> {
        let mut ready = Vec::new();
        let mut remaining = Vec::with_capacity(self.held.len());
        for item in std::mem::take(&mut self.held) {
            if self.is_satisfied(&item) {
                ready.push(ReleasedResult { id: item.id, answer: item.answer, needs: item.needs, from_gen: item.from_gen });
            } else {
                remaining.push(item);
            }
        }
        self.held = remaining;
        ready
    }
}

/// Validates that an untrusted value from `machine` contains ONLY local ids of `machine` (never a third
/// machine or pre-tagged id), tagging every id with `Some(machine)`.
pub fn sanitize_untrusted<T: HasIds>(machine: MachineId, value: &mut T) -> Result<(), Refusal> {
    told_by(machine, value).map_err(|_| Refusal::new(ErrorCode::MixedMachines, "That machine sent an id belonging to another machine."))
}
