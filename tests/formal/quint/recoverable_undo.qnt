// Aspect-scoped protocol spec for Deckhand's serial recoverable Undo change-groups,
// non-atomic disk-restore vs Held-receipt crash window, stop-on-first-late-failure,
// crash-restart resume, and one-shot Proposal_Approve consumption (a consumed
// proposal id is permanently removed from pending-proposals.json and is never
// re-approvable even after ledger Undo restores original bytes on disk).
//
// Modeled for Deckhand's Rust ledger undo & one-shot proposal consumption:
//   - crates/deckhand-ledger/src/ledger/undo.rs         (serial undo, stop-on-first-error)
//   - crates/deckhand-ledger/src/ledger/work.rs         (prepare / act / back crash-safe file writes)
//   - crates/deckhand-ledger/src/ledger/proofs/trace.rs (the_undo_trace_replays: replays
//                                                        tests/formal/traces/recoverable_undo.itf.json)
//   - crates/deckhand-core/src/library/                 (one-shot proposal approval consumption)

module recoverable_undo {
  val GROUPS: Set[int] = Set(1, 2, 3)

  type GroupState = {
    phase: str,          // "Available" | "Restoring" | "Held" | "Released"
    diskBytes: str,      // "after" (applied change) | "before" (restored original bytes)
    proposalStatus: str, // "Consumed" once Proposal_Approve runs (NEVER revived on restore)
    applyCount: int,     // total times proposal applied (starts 1, must never become > 1)
    undoCount: int,      // total times finalized/released (must never exceed 1)
  }

  type UndoState = {
    groups: int -> GroupState,
    batchActive: bool,
    batchCursor: int,
    batchHalted: bool,
    haltedAt: int,
    crashed: bool,
    lastEvent: str,
    lastGroup: int,
  }

  var st: UndoState

  pure def earliestPending(gs: int -> GroupState): int =
    if (gs.get(1).phase != "Released") 1
    else if (gs.get(2).phase != "Released") 2
    else if (gs.get(3).phase != "Released") 3
    else 4

  action init = all {
    st' = {
      groups: GROUPS.mapBy(_ => {
        phase: "Available",
        diskBytes: "after",
        proposalStatus: "Consumed",
        applyCount: 1,
        undoCount: 0,
      }),
      batchActive: false,
      batchCursor: 1,
      batchHalted: false,
      haltedAt: 0,
      crashed: false,
      lastEvent: "init",
      lastGroup: 0,
    },
  }

  // Start a serial bulk Undo from the earliest non-Released group.
  action startUndoBatch: bool = all {
    not(st.crashed),
    not(st.batchActive),
    earliestPending(st.groups) <= 3,
    st' = {
      ...st,
      batchActive: true,
      batchCursor: earliestPending(st.groups),
      batchHalted: false,
      haltedAt: 0,
      lastEvent: "start_batch",
      lastGroup: earliestPending(st.groups),
    },
  }

  // Phase 1 (crates/deckhand-ledger/src/ledger/work.rs): Persist durable Restoring phase BEFORE touching target files.
  action beginRestore(g: int): bool = all {
    not(st.crashed), st.batchActive, not(st.batchHalted),
    g == st.batchCursor, g.in(GROUPS),
    st.groups.get(g).phase == "Available",
    val cur = st.groups.get(g)
    st' = {
      ...st,
      groups: st.groups.set(g, { ...cur, phase: "Restoring" }),
      lastEvent: "begin_restore",
      lastGroup: g,
    },
  }

  // Phase 2a (crates/deckhand-ledger/src/ledger/work.rs): Restore original bytes on disk while phase is STILL
  // "Restoring" (non-atomic window before durable Held receipt: crashProcess can strike here!).
  // Restoring "before" bytes NEVER revives the consumed proposal id.
  action restoreDiskBytes(g: int): bool = all {
    not(st.crashed), st.batchActive, not(st.batchHalted),
    g == st.batchCursor, g.in(GROUPS),
    st.groups.get(g).phase == "Restoring",
    st.groups.get(g).diskBytes == "after",
    val cur = st.groups.get(g)
    st' = {
      ...st,
      groups: st.groups.set(g, { ...cur, diskBytes: "before", proposalStatus: "Consumed" }),
      lastEvent: "restore_disk_bytes",
      lastGroup: g,
    },
  }

  // Phase 2b (crates/deckhand-ledger/src/ledger/work.rs): Confirm restored target bytes and durably persist Held receipt.
  action commitHeldReceipt(g: int): bool = all {
    not(st.crashed), st.batchActive, not(st.batchHalted),
    g == st.batchCursor, g.in(GROUPS),
    st.groups.get(g).phase == "Restoring",
    st.groups.get(g).diskBytes == "before",
    val cur = st.groups.get(g)
    st' = {
      ...st,
      groups: st.groups.set(g, { ...cur, phase: "Held" }),
      lastEvent: "commit_held_receipt",
      lastGroup: g,
    },
  }

  // Late failure during Restoring or Held: stops serial batch immediately so later groups stay untouched.
  action lateFailureStop(g: int): bool = all {
    not(st.crashed), st.batchActive, not(st.batchHalted),
    g == st.batchCursor, g.in(GROUPS),
    st.groups.get(g).phase.in(Set("Restoring", "Held")),
    st' = {
      ...st,
      batchActive: false,
      batchCursor: g,
      batchHalted: true,
      haltedAt: g,
      lastEvent: "late_failure_stop",
      lastGroup: g,
    },
  }

  // Phase 3 (crates/deckhand-ledger/src/ledger/undo.rs): Finalize Held -> Released (single-finalization, advances serial cursor).
  action finalizeRelease(g: int): bool = all {
    not(st.crashed), st.batchActive, not(st.batchHalted),
    g == st.batchCursor, g.in(GROUPS),
    st.groups.get(g).phase == "Held",
    val cur = st.groups.get(g)
    st' = {
      ...st,
      groups: st.groups.set(g, { ...cur, phase: "Released", undoCount: cur.undoCount + 1 }),
      batchActive: g < 3,
      batchCursor: g + 1,
      lastEvent: "finalize_release",
      lastGroup: g,
    },
  }

  // Process crash mid-Restoring (before OR after restoreDiskBytes!) or mid-Held:
  // durable ledger state & on-disk bytes survive on disk.
  action crashProcess: bool = all {
    not(st.crashed),
    GROUPS.exists(g => st.groups.get(g).phase.in(Set("Restoring", "Held"))),
    st' = {
      ...st,
      batchActive: false,
      batchHalted: false,
      haltedAt: 0,
      crashed: true,
      lastEvent: "crash",
      lastGroup: earliestPending(st.groups),
    },
  }

  // Cold restart resumes from durable phase: Restoring finishes from disk state, Held only finalizes.
  action restartAndResume: bool = all {
    st.crashed,
    st' = {
      ...st,
      crashed: false,
      batchActive: earliestPending(st.groups) <= 3,
      batchCursor: earliestPending(st.groups),
      lastEvent: "restart_resume",
      lastGroup: earliestPending(st.groups),
    },
  }

  // Attempting to re-approve the original proposal id once disk bytes are restored to "before":
  // refused because proposalStatus == "Consumed" (removed from pending-proposals.json on approve);
  // would dangerously re-apply if the proposal had been revived!
  action attemptReapproveProposal(g: int): bool = all {
    not(st.crashed), g.in(GROUPS),
    st.groups.get(g).diskBytes == "before",
    val cur = st.groups.get(g)
    st' = if (cur.proposalStatus == "Consumed") {
      { ...st, lastEvent: "refuse_consumed_proposal", lastGroup: g }
    } else {
      {
        ...st,
        groups: st.groups.set(g, { ...cur, diskBytes: "after", applyCount: cur.applyCount + 1 }),
        lastEvent: "revived_proposal_reapplied",
        lastGroup: g,
      }
    },
  }

  action step = any {
    startUndoBatch,
    nondet g = oneOf(GROUPS)
    beginRestore(g),
    nondet g = oneOf(GROUPS)
    restoreDiskBytes(g),
    nondet g = oneOf(GROUPS)
    commitHeldReceipt(g),
    nondet g = oneOf(GROUPS)
    lateFailureStop(g),
    nondet g = oneOf(GROUPS)
    finalizeRelease(g),
    crashProcess,
    restartAndResume,
    nondet g = oneOf(GROUPS)
    attemptReapproveProposal(g),
  }

  // Safety 1: Completed independent groups are NEVER double-undone.
  val inv_never_double_undone = GROUPS.forall(g =>
    val gs = st.groups.get(g)
    gs.undoCount <= 1 and ((gs.phase == "Released") == (gs.undoCount == 1))
  )

  // Safety 2: Phase and on-disk bytes remain consistent across non-atomic disk restore, crashes, and restarts.
  val inv_phase_disk_consistent = GROUPS.forall(g =>
    val gs = st.groups.get(g)
    and {
      gs.phase.in(Set("Available", "Restoring", "Held", "Released")),
      gs.phase == "Available" implies gs.diskBytes == "after",
      gs.phase.in(Set("Held", "Released")) implies gs.diskBytes == "before",
    }
  )

  // Safety 3: Later groups stay strictly untouched after a late failure stops the batch.
  val inv_stop_on_first_late_failure =
    (st.batchHalted and st.haltedAt > 0) implies GROUPS.forall(k =>
      k > st.haltedAt implies (
        st.groups.get(k).phase == "Available" and
        st.groups.get(k).diskBytes == "after" and
        st.groups.get(k).proposalStatus == "Consumed" and
        st.groups.get(k).undoCount == 0
      )
    )

  // Safety 4: One-shot Proposal_Approve consumption is permanent (NEVER revived even when
  // original bytes return to disk), so applyCount never exceeds 1.
  val inv_consumed_proposal_never_revived = GROUPS.forall(g =>
    val gs = st.groups.get(g)
    and {
      gs.applyCount == 1,
      gs.proposalStatus == "Consumed",
    }
  )

  // Safety 5: Strict serial order across independent groups.
  val inv_serial_order = GROUPS.forall(g =>
    GROUPS.forall(k =>
      (k > g and st.groups.get(g).phase != "Released") implies st.groups.get(k).phase == "Available"
    )
  )

  val inv_all = and {
    inv_never_double_undone,
    inv_phase_disk_consistent,
    inv_stop_on_first_late_failure,
    inv_consumed_proposal_never_revived,
    inv_serial_order,
  }

  // Reachability witnesses
  val obs_late_failure_stop = st.lastEvent == "late_failure_stop" and st.haltedAt < 3
  val obs_crash_after_disk_before_held = st.lastEvent == "crash" and GROUPS.exists(g =>
    st.groups.get(g).phase == "Restoring" and st.groups.get(g).diskBytes == "before"
  )
  val obs_crash_resume_completed = st.lastEvent == "restart_resume"
  val obs_consumed_proposal_refused = st.lastEvent == "refuse_consumed_proposal"
}
