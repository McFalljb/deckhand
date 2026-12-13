// Aspect-scoped protocol spec for Deckhand's serial recoverable Undo change-groups,
// stop-on-first-late-failure, crash-restart resume, and spent approval pin non-revival.
//
// Modeled from:
//   - src/core/ledger.odin                  (Available -> Restoring -> Held -> Released,
//                                            ledger_execute_group, apply_ledger_undo serial stop)
//   - src/core/atlas_case_sources_test.odin (restored original bytes never revive spent approval pin)

module recoverable_undo {
  val GROUPS: Set[int] = Set(1, 2, 3)

  type GroupState = {
    phase: str,       // "Available" | "Restoring" | "Held" | "Released"
    diskBytes: str,   // "after" (applied change) | "before" (restored original bytes)
    undoCount: int,   // total times finalized/released (must never exceed 1)
  }

  type PinState = { spent: bool, revived: bool }

  type UndoState = {
    groups: int -> GroupState,
    pins: int -> PinState,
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
      groups: GROUPS.mapBy(_ => { phase: "Available", diskBytes: "after", undoCount: 0 }),
      pins: GROUPS.mapBy(_ => { spent: true, revived: false }),
      batchActive: false, batchCursor: 1, batchHalted: false, haltedAt: 0,
      crashed: false, lastEvent: "init", lastGroup: 0,
    },
  }

  // Start a serial bulk Undo from the earliest non-Released group.
  action startUndoBatch: bool = all {
    not(st.crashed),
    not(st.batchActive),
    earliestPending(st.groups) <= 3,
    st' = {
      ...st, batchActive: true, batchCursor: earliestPending(st.groups),
      batchHalted: false, haltedAt: 0,
      lastEvent: "start_batch", lastGroup: earliestPending(st.groups),
    },
  }

  // Phase 1: Persist durable Restoring phase BEFORE modifying target files on disk.
  action beginRestore(g: int): bool = all {
    not(st.crashed), st.batchActive, not(st.batchHalted),
    g == st.batchCursor, g.in(GROUPS),
    st.groups.get(g).phase == "Available",
    st' = {
      ...st,
      groups: st.groups.set(g, { ...st.groups.get(g), phase: "Restoring" }),
      lastEvent: "begin_restore", lastGroup: g,
    },
  }

  // Phase 2: Restore original bytes on disk and persist terminal Held receipt.
  // Restoring original bytes NEVER revives the spent approval pin.
  action restoreBytesAndHold(g: int): bool = all {
    not(st.crashed), st.batchActive, not(st.batchHalted),
    g == st.batchCursor, g.in(GROUPS),
    st.groups.get(g).phase == "Restoring",
    st' = {
      ...st,
      groups: st.groups.set(g, { ...st.groups.get(g), phase: "Held", diskBytes: "before" }),
      lastEvent: "hold_receipt", lastGroup: g,
    },
  }

  // Late failure during Restoring or Held: stops serial batch immediately so later groups stay untouched.
  action lateFailureStop(g: int): bool = all {
    not(st.crashed), st.batchActive, not(st.batchHalted),
    g == st.batchCursor, g.in(GROUPS),
    st.groups.get(g).phase.in(Set("Restoring", "Held")),
    st' = {
      ...st, batchActive: false, batchCursor: g, batchHalted: true, haltedAt: g,
      lastEvent: "late_failure_stop", lastGroup: g,
    },
  }

  // Phase 3: Finalize Held -> Released (single-finalization, advances serial cursor).
  action finalizeRelease(g: int): bool = all {
    not(st.crashed), st.batchActive, not(st.batchHalted),
    g == st.batchCursor, g.in(GROUPS),
    st.groups.get(g).phase == "Held",
    val cur = st.groups.get(g)
    st' = {
      ...st,
      groups: st.groups.set(g, { ...cur, phase: "Released", undoCount: cur.undoCount + 1 }),
      batchActive: g < 3, batchCursor: g + 1,
      lastEvent: "finalize_release", lastGroup: g,
    },
  }

  // Process crash mid-Restoring or mid-Held: durable ledger state survives on disk.
  action crashProcess: bool = all {
    not(st.crashed),
    GROUPS.exists(g => st.groups.get(g).phase.in(Set("Restoring", "Held"))),
    st' = {
      ...st, batchActive: false, batchHalted: false, haltedAt: 0, crashed: true,
      lastEvent: "crash", lastGroup: earliestPending(st.groups),
    },
  }

  // Cold restart resumes from durable phase: Restoring retries safely, Held only finalizes.
  action restartAndResume: bool = all {
    st.crashed,
    st' = {
      ...st, crashed: false,
      batchActive: earliestPending(st.groups) <= 3,
      batchCursor: earliestPending(st.groups),
      lastEvent: "restart_resume", lastGroup: earliestPending(st.groups),
    },
  }

  // Replay attempt of a spent approval pin after restoring original bytes is always refused.
  action attemptReplaySpentPin(g: int): bool = all {
    not(st.crashed), g.in(GROUPS),
    st.groups.get(g).diskBytes == "before",
    st.pins.get(g).spent,
    st' = { ...st, lastEvent: "refuse_spent_pin", lastGroup: g },
  }

  // Second Undo attempt on an already-Released group is always refused (no double-undo).
  action attemptDoubleUndo(g: int): bool = all {
    not(st.crashed), g.in(GROUPS),
    st.groups.get(g).phase == "Released",
    st' = { ...st, lastEvent: "refuse_double_undo", lastGroup: g },
  }

  action step = any {
    startUndoBatch,
    nondet g = oneOf(GROUPS)
    beginRestore(g),
    nondet g = oneOf(GROUPS)
    restoreBytesAndHold(g),
    nondet g = oneOf(GROUPS)
    lateFailureStop(g),
    nondet g = oneOf(GROUPS)
    finalizeRelease(g),
    crashProcess,
    restartAndResume,
    nondet g = oneOf(GROUPS)
    attemptReplaySpentPin(g),
    nondet g = oneOf(GROUPS)
    attemptDoubleUndo(g),
  }

  // Safety 1: Completed independent groups are NEVER double-undone.
  val inv_never_double_undone = GROUPS.forall(g =>
    val gs = st.groups.get(g)
    gs.undoCount <= 1 and ((gs.phase == "Released") == (gs.undoCount == 1))
  )

  // Safety 2: Phase and on-disk bytes remain consistent across crashes and restarts.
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
        st.groups.get(k).undoCount == 0
      )
    )

  // Safety 4: Restoring original bytes NEVER revives a spent approval pin.
  val inv_spent_pin_never_revived = GROUPS.forall(g =>
    st.pins.get(g).spent and not(st.pins.get(g).revived)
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
    inv_spent_pin_never_revived,
    inv_serial_order,
  }

  // Reachability witnesses
  val obs_late_failure_stop = st.lastEvent == "late_failure_stop" and st.haltedAt < 3
  val obs_crash_resume_completed = st.lastEvent == "restart_resume"
  val obs_spent_pin_refused = st.lastEvent == "refuse_spent_pin"
}
