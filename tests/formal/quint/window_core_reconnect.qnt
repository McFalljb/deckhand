// Aspect-scoped protocol spec for Deckhand's Window<->Core reconnect,
// monotonic serial epoch, request_id correlation (link.following), and
// single-use merge_token disarm across disconnect, serial bump, or version mismatch.
//
// Modeled from:
//   - src/core/window_link.odin      (Window_Link.serial, link.following, window_link_finished)
//   - src/client_core.odin           (client_core_reconnect clearing client.pending/results)
//   - src/ui_atlas_ops.odin          (atlas_inbox_disarm on transport error / reconnect)
//   - src/core/loop_phone_merge.odin (single-use merge_token bound to finding_v & preview)

module window_core_reconnect {
  type Req = { reqId: int, epoch: int }
  type Satisfied = { reqId: int, reqEpoch: int, finEpoch: int }
  type ArmedToken = { active: bool, tokenId: int, epoch: int, version: int }
  type AcceptedMerge = { tokenId: int, armedEpoch: int, curEpoch: int, armedVersion: int, curVersion: int }

  type LinkState = {
    connected: bool,
    serial: int,
    stateVersion: int,
    nextReqId: int,
    coreFollowing: Set[Req],
    winPending: Set[Req],
    inFlightFinished: Set[Req],
    satisfiedReqs: Set[Satisfied],
    armedToken: ArmedToken,
    spentTokens: Set[int],
    nextTokenId: int,
    acceptedMerges: Set[AcceptedMerge],
    lastEvent: str,
  }

  var st: LinkState

  pure def disarmedToken: ArmedToken = { active: false, tokenId: 0, epoch: 0, version: 0 }

  action init = all {
    st' = {
      connected: false, serial: 0, stateVersion: 1, nextReqId: 1,
      coreFollowing: Set(), winPending: Set(), inFlightFinished: Set(),
      satisfiedReqs: Set(), armedToken: disarmedToken, spentTokens: Set(),
      nextTokenId: 1, acceptedMerges: Set(), lastEvent: "init",
    },
  }

  // Attach / reattach: monotonic serial bump, empty following/pending, disarmed token.
  action attachWindow: bool = all {
    not(st.connected),
    st' = {
      ...st, connected: true, serial: st.serial + 1,
      coreFollowing: Set(), winPending: Set(), armedToken: disarmedToken,
      lastEvent: "attach",
    },
  }

  // Disconnect: clears coreFollowing & winPending, disarms armed merge_token;
  // delayed worker completions remain in inFlightFinished to stress stale delivery.
  action disconnectWindow: bool = all {
    st.connected,
    st' = {
      ...st, connected: false,
      coreFollowing: Set(), winPending: Set(),
      inFlightFinished: st.inFlightFinished.union(st.coreFollowing),
      armedToken: disarmedToken,
      lastEvent: "disconnect",
    },
  }

  // Window submits an async command bound to the current serial epoch.
  action sendPendingRequest: bool = all {
    st.connected,
    st.nextReqId <= 12,
    val req = { reqId: st.nextReqId, epoch: st.serial }
    st' = {
      ...st, nextReqId: st.nextReqId + 1,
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

  // Window arms a fresh single-use merge_token bound to (serial, stateVersion).
  action armMergeToken: bool = all {
    st.connected,
    not(st.armedToken.active),
    st.nextTokenId <= 12,
    st' = {
      ...st,
      armedToken: { active: true, tokenId: st.nextTokenId, epoch: st.serial, version: st.stateVersion },
      nextTokenId: st.nextTokenId + 1,
      lastEvent: "arm_token",
    },
  }

  // Core state mutation bumps stateVersion and disarms any armed merge_token.
  action bumpStateVersion: bool = all {
    st' = {
      ...st, stateVersion: st.stateVersion + 1, armedToken: disarmedToken,
      lastEvent: "state_bump",
    },
  }

  // Confirm armed merge_token: requires matching serial, matching version, and unspent id.
  action confirmMergeToken: bool = all {
    st.connected,
    st.armedToken.active,
    st.armedToken.epoch == st.serial,
    st.armedToken.version == st.stateVersion,
    not(st.armedToken.tokenId.in(st.spentTokens)),
    st' = {
      ...st,
      stateVersion: st.stateVersion + 1,
      armedToken: disarmedToken,
      spentTokens: st.spentTokens.union(Set(st.armedToken.tokenId)),
      acceptedMerges: st.acceptedMerges.union(Set({
        tokenId: st.armedToken.tokenId,
        armedEpoch: st.armedToken.epoch, curEpoch: st.serial,
        armedVersion: st.armedToken.version, curVersion: st.stateVersion,
      })),
      lastEvent: "confirm_merge",
    },
  }

  // Replaying an already-spent merge_token is refused with state unchanged.
  action attemptReplaySpentToken(tid: int): bool = all {
    st.connected,
    tid.in(st.spentTokens),
    st' = { ...st, lastEvent: "refuse_spent_token" },
  }

  action step = any {
    attachWindow,
    disconnectWindow,
    sendPendingRequest,
    nondet r = oneOf(st.coreFollowing)
    emitFinished(r),
    nondet f = oneOf(st.inFlightFinished)
    receiveFinished(f),
    armMergeToken,
    bumpStateVersion,
    confirmMergeToken,
    nondet tid = oneOf(st.spentTokens)
    attemptReplaySpentToken(tid),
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

  // Safety 4: No armed merge_token survives disconnect, serial bump, version mismatch, or spend.
  val inv_armed_token_safe = st.armedToken.active implies and {
    st.connected,
    st.armedToken.epoch == st.serial,
    st.armedToken.version == st.stateVersion,
    not(st.armedToken.tokenId.in(st.spentTokens)),
  }

  // Safety 5: Every accepted merge bound exact epoch + version and spent its token.
  val inv_accepted_merges_exact = st.acceptedMerges.forall(m => and {
    m.armedEpoch == m.curEpoch,
    m.armedVersion == m.curVersion,
    m.tokenId.in(st.spentTokens),
  })

  val inv_all = and {
    inv_serial_epoch,
    inv_no_stale_finished,
    inv_pending_epoch_bound,
    inv_armed_token_safe,
    inv_accepted_merges_exact,
  }

  // Reachability witnesses
  val obs_stale_finished_dropped = st.lastEvent == "drop_stale_finished"
  val obs_merge_confirmed = st.lastEvent == "confirm_merge"
  val obs_spent_token_refused = st.lastEvent == "refuse_spent_token"
}
