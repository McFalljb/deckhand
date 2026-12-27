// Aspect-scoped protocol spec for Deckhand's Window<->Core reconnect,
// monotonic Window_Link.serial epoch, link.following request_id correlation,
// and client UI armed-preview disarm across disconnect / serial / state-version changes.
//
// Modeled for Deckhand's Rust engine link & request lifecycle:
//   - crates/deckhand-engine/src/engine/links.rs        (client reconnect, link epoch & outbox)
//   - crates/deckhand-engine/src/engine/requests.rs     (request_id correlation, outcomes)
//   - crates/deckhand-engine/src/engine/proofs/order.rs (every_order: exhaustive 12-event orders)
//   - crates/deckhand-engine/src/engine/proofs/ends.rs  (reconnect & lost-link answer delivery)

module window_core_reconnect {
  type Req = { reqId: int, epoch: int }
  type Satisfied = { reqId: int, reqEpoch: int, finEpoch: int }
  type UiArmedPreview = { active: bool, epoch: int, version: int }

  type LinkState = {
    connected: bool,
    serial: int,
    stateVersion: int,
    nextReqId: int,
    coreFollowing: Set[Req],
    winPending: Set[Req],
    inFlightFinished: Set[Req],
    satisfiedReqs: Set[Satisfied],
    uiArmedPreview: UiArmedPreview,
    lastEvent: str,
  }

  var st: LinkState

  pure def disarmedUi: UiArmedPreview = { active: false, epoch: 0, version: 0 }

  action init = all {
    st' = {
      connected: false,
      serial: 0,
      stateVersion: 1,
      nextReqId: 1,
      coreFollowing: Set(),
      winPending: Set(),
      inFlightFinished: Set(),
      satisfiedReqs: Set(),
      uiArmedPreview: disarmedUi,
      lastEvent: "init",
    },
  }

  // Attach / reattach (core_attach_window): monotonic serial bump,
  // empty following/pending, disarmed client UI preview.
  action attachWindow: bool = all {
    not(st.connected),
    st' = {
      ...st,
      connected: true,
      serial: st.serial + 1,
      coreFollowing: Set(),
      winPending: Set(),
      uiArmedPreview: disarmedUi,
      lastEvent: "attach",
    },
  }

  // Disconnect (core_detach_window):
  // clears coreFollowing & winPending, disarms client UI preview; delayed completions
  // stay in inFlightFinished to stress stale Finished_Event rejection.
  action disconnectWindow: bool = all {
    st.connected,
    st' = {
      ...st,
      connected: false,
      coreFollowing: Set(),
      winPending: Set(),
      inFlightFinished: st.inFlightFinished.union(st.coreFollowing),
      uiArmedPreview: disarmedUi,
      lastEvent: "disconnect",
    },
  }

  // Window submits an async command tracked in link.following under current serial epoch.
  action sendPendingRequest: bool = all {
    st.connected,
    st.nextReqId <= 12,
    val req = { reqId: st.nextReqId, epoch: st.serial }
    st' = {
      ...st,
      nextReqId: st.nextReqId + 1,
      coreFollowing: st.coreFollowing.union(Set(req)),
      winPending: st.winPending.union(Set(req)),
      lastEvent: "send_request",
    },
  }

  // Core finishes a followed request and emits Finished_Event tagged with its epoch.
  action emitFinished(req: Req): bool = all {
    st.connected,
    req.in(st.coreFollowing),
    st' = {
      ...st,
      coreFollowing: st.coreFollowing.exclude(Set(req)),
      inFlightFinished: st.inFlightFinished.union(Set(req)),
      lastEvent: "emit_finished",
    },
  }

  // Window receives Finished_Event: accepts ONLY when epoch == serial and req is pending.
  action receiveFinished(fin: Req): bool = all {
    st.connected,
    fin.in(st.inFlightFinished),
    val matchesCurrent = fin.epoch == st.serial and fin.in(st.winPending)
    st' = {
      ...st,
      winPending: if (matchesCurrent) st.winPending.exclude(Set(fin)) else st.winPending,
      inFlightFinished: st.inFlightFinished.exclude(Set(fin)),
      satisfiedReqs: if (matchesCurrent)
        st.satisfiedReqs.union(Set({ reqId: fin.reqId, reqEpoch: st.serial, finEpoch: fin.epoch }))
      else st.satisfiedReqs,
      lastEvent: if (matchesCurrent) "deliver_finished_ok" else "drop_stale_finished",
    },
  }

  // Client UI arms a local confirmation preview bound to (serial, stateVersion).
  action armUiPreview: bool = all {
    st.connected,
    not(st.uiArmedPreview.active),
    st' = {
      ...st,
      uiArmedPreview: { active: true, epoch: st.serial, version: st.stateVersion },
      lastEvent: "arm_ui_preview",
    },
  }

  // Core state mutation bumps stateVersion and disarms client UI preview.
  action bumpStateVersion: bool = all {
    st' = {
      ...st,
      stateVersion: st.stateVersion + 1,
      uiArmedPreview: disarmedUi,
      lastEvent: "state_bump",
    },
  }

  action step = any {
    attachWindow,
    disconnectWindow,
    sendPendingRequest,
    nondet r = oneOf(st.coreFollowing)
    emitFinished(r),
    nondet f = oneOf(st.inFlightFinished)
    receiveFinished(f),
    armUiPreview,
    bumpStateVersion,
  }

  // Safety 1: Monotonic serial epoch; connected implies serial >= 1.
  val inv_serial_epoch = st.serial >= 0 and (st.connected implies st.serial >= 1)

  // Safety 2: No stale Finished_Event from a prior epoch ever satisfies a new request.
  val inv_no_stale_finished = st.satisfiedReqs.forall(s => s.reqEpoch == s.finEpoch)

  // Safety 3: Pending/following sets are epoch-bound and cleared on disconnect.
  val inv_pending_epoch_bound =
    if (st.connected)
      st.winPending.forall(r => r.epoch == st.serial) and st.coreFollowing.forall(r => r.epoch == st.serial)
    else
      st.winPending == Set() and st.coreFollowing == Set()

  // Safety 4: Client UI armed preview never survives disconnect, serial bump, or state version bump.
  val inv_ui_armed_preview_safe = st.uiArmedPreview.active implies and {
    st.connected,
    st.uiArmedPreview.epoch == st.serial,
    st.uiArmedPreview.version == st.stateVersion,
  }

  val inv_all = and {
    inv_serial_epoch,
    inv_no_stale_finished,
    inv_pending_epoch_bound,
    inv_ui_armed_preview_safe,
  }

  // Reachability witnesses
  val obs_stale_finished_dropped = st.lastEvent == "drop_stale_finished"
}
