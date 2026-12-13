// Aspect-scoped protocol spec for Deckhand's Window<->Core reconnect,
// monotonic Window_Link.serial epoch, link.following request_id correlation,
// connection-bound admit_token / link.fix_offers revocation on core_detach_window,
// and client UI armed-preview disarm across disconnect / serial / state-version changes.
//
// Modeled from:
//   - src/core/window_link.odin      (Window_Link.serial, atlas_fix_mount, link.following,
//                                     link.fix_offers, investigate_fix_forget,
//                                     atlas_fix_native_current, core_detach_window,
//                                     window_link_finished)
//   - src/client_core.odin           (client_core_reconnect clearing client.pending/results)
//   - src/ui_atlas_ops.odin          (client UI preview disarm on transport error / reconnect)
//
// NOTE: Core's on-disk `<home_root>/loop/merge-intents.json` `merge_token` is intentionally
// persistent across Window<->Core disconnect and cold Core restart until spent, expired, or
// invalidated by live PR / finding drift (proved in Z3 `smt/authority_and_merge_gate.mjs`).
// This spec models connection-bound `Window_Link` state (`admit_token` / `link.fix_offers`,
// `link.following`, `Window_Link.serial`, `atlas_fix_mount`, and client UI armed preview).

module window_core_reconnect {
  val CASES: Set[str] = Set("case1", "case2")

  type Req = { reqId: int, epoch: int }
  type Satisfied = { reqId: int, reqEpoch: int, finEpoch: int }
  type FixOffer = {
    tokenId: int,
    mount: int,
    serial: int,
    watch: int,
    capture: int,
    caseId: str,
  }
  type AdmittedOffer = {
    tokenId: int,
    offerMount: int,
    curMount: int,
    offerSerial: int,
    curSerial: int,
    offerWatch: int,
    curWatch: int,
    offerCapture: int,
    curCapture: int,
  }
  type UiArmedPreview = { active: bool, epoch: int, version: int }

  type LinkState = {
    connected: bool,
    serial: int,
    mount: int,
    watch: int,
    capture: int,
    stateVersion: int,
    nextReqId: int,
    coreFollowing: Set[Req],
    winPending: Set[Req],
    inFlightFinished: Set[Req],
    satisfiedReqs: Set[Satisfied],
    nextAdmitTokenId: int,
    fixOffers: Set[FixOffer],
    knownOffers: Set[FixOffer],
    spentAdmitTokens: Set[int],
    admittedOffers: Set[AdmittedOffer],
    uiArmedPreview: UiArmedPreview,
    lastEvent: str,
    lastTokenId: int,
  }

  var st: LinkState

  pure def disarmedUi: UiArmedPreview = { active: false, epoch: 0, version: 0 }

  action init = all {
    st' = {
      connected: false,
      serial: 0,
      mount: 1,
      watch: 0,
      capture: 0,
      stateVersion: 1,
      nextReqId: 1,
      coreFollowing: Set(),
      winPending: Set(),
      inFlightFinished: Set(),
      satisfiedReqs: Set(),
      nextAdmitTokenId: 1,
      fixOffers: Set(),
      knownOffers: Set(),
      spentAdmitTokens: Set(),
      admittedOffers: Set(),
      uiArmedPreview: disarmedUi,
      lastEvent: "init",
      lastTokenId: 0,
    },
  }

  // Attach / reattach (core_attach_window): monotonic serial bump, fresh watch/capture,
  // empty following/pending/fix_offers, disarmed client UI preview.
  action attachWindow: bool = all {
    not(st.connected),
    st' = {
      ...st,
      connected: true,
      serial: st.serial + 1,
      watch: st.watch + 1,
      capture: st.capture + 1,
      coreFollowing: Set(),
      winPending: Set(),
      fixOffers: Set(),
      uiArmedPreview: disarmedUi,
      lastEvent: "attach",
      lastTokenId: 0,
    },
  }

  // Disconnect (core_detach_window): bumps atlas_fix_mount, forgets all link.fix_offers,
  // clears coreFollowing & winPending, disarms client UI preview; delayed completions
  // stay in inFlightFinished to stress stale Finished_Event rejection.
  action disconnectWindow: bool = all {
    st.connected,
    st' = {
      ...st,
      connected: false,
      mount: st.mount + 1,
      coreFollowing: Set(),
      winPending: Set(),
      inFlightFinished: st.inFlightFinished.union(st.coreFollowing),
      fixOffers: Set(),
      uiArmedPreview: disarmedUi,
      lastEvent: "disconnect",
      lastTokenId: 0,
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
      lastTokenId: 0,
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
      lastTokenId: 0,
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
      lastTokenId: 0,
    },
  }

  // Core attaches a connection-bound admit_token offer to link.fix_offers bound to
  // (mount, serial, watch, capture, case_id) (src/core/window_link.odin:234-242).
  action registerFixOffer(cid: str): bool = all {
    st.connected,
    cid.in(CASES),
    st.nextAdmitTokenId <= 12,
    not(st.fixOffers.exists(o => o.caseId == cid)),
    val offer = {
      tokenId: st.nextAdmitTokenId,
      mount: st.mount,
      serial: st.serial,
      watch: st.watch,
      capture: st.capture,
      caseId: cid,
    }
    st' = {
      ...st,
      nextAdmitTokenId: st.nextAdmitTokenId + 1,
      fixOffers: st.fixOffers.union(Set(offer)),
      knownOffers: st.knownOffers.union(Set(offer)),
      lastEvent: "register_fix_offer",
      lastTokenId: offer.tokenId,
    },
  }

  // Window attempts to redeem an admit_token offer: accepted ONLY if the offer is live in
  // link.fix_offers, matches current (mount, serial, watch, capture), and is unspent.
  // Stale (revoked by core_detach_window / mount bump) or spent tokens are refused.
  action redeemFixOffer(offer: FixOffer): bool = all {
    st.connected,
    offer.in(st.knownOffers),
    val validOffer = and {
      offer.in(st.fixOffers),
      offer.mount == st.mount,
      offer.serial == st.serial,
      offer.watch == st.watch,
      offer.capture == st.capture,
      not(offer.tokenId.in(st.spentAdmitTokens)),
    }
    st' = if (validOffer) {
      ...st,
      fixOffers: st.fixOffers.exclude(Set(offer)),
      spentAdmitTokens: st.spentAdmitTokens.union(Set(offer.tokenId)),
      admittedOffers: st.admittedOffers.union(Set({
        tokenId: offer.tokenId,
        offerMount: offer.mount,
        curMount: st.mount,
        offerSerial: offer.serial,
        curSerial: st.serial,
        offerWatch: offer.watch,
        curWatch: st.watch,
        offerCapture: offer.capture,
        curCapture: st.capture,
      })),
      lastEvent: "admit_fix_ok",
      lastTokenId: offer.tokenId,
    } else {
      ...st,
      lastEvent: "refuse_stale_admit",
      lastTokenId: offer.tokenId,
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
      lastTokenId: 0,
    },
  }

  // Core state mutation bumps stateVersion and disarms client UI preview.
  action bumpStateVersion: bool = all {
    st' = {
      ...st,
      stateVersion: st.stateVersion + 1,
      uiArmedPreview: disarmedUi,
      lastEvent: "state_bump",
      lastTokenId: 0,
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
    nondet cid = oneOf(CASES)
    registerFixOffer(cid),
    nondet o = oneOf(st.knownOffers)
    redeemFixOffer(o),
    armUiPreview,
    bumpStateVersion,
  }

  // Safety 1: Monotonic serial & mount epochs; connected implies serial >= 1.
  val inv_serial_epoch = st.serial >= 0 and st.mount >= 1 and (st.connected implies st.serial >= 1)

  // Safety 2: No stale Finished_Event from a prior epoch ever satisfies a new request.
  val inv_no_stale_finished = st.satisfiedReqs.forall(s => s.reqEpoch == s.finEpoch)

  // Safety 3: Pending/following sets are epoch-bound and cleared on disconnect.
  val inv_pending_epoch_bound =
    if (st.connected)
      st.winPending.forall(r => r.epoch == st.serial) and st.coreFollowing.forall(r => r.epoch == st.serial)
    else
      st.winPending == Set() and st.coreFollowing == Set()

  // Safety 4: Connection-bound link.fix_offers are revoked on core_detach_window and strictly
  // bound to the live (mount, serial, watch, capture) tuple while connected.
  val inv_fix_offers_connection_bound =
    if (st.connected)
      st.fixOffers.forall(o => and {
        o.mount == st.mount,
        o.serial == st.serial,
        o.watch == st.watch,
        o.capture == st.capture,
        not(o.tokenId.in(st.spentAdmitTokens)),
      })
    else
      st.fixOffers == Set()

  // Safety 5: Every admitted offer matched the exact live (mount, serial, watch, capture) tuple and is spent.
  val inv_admitted_offers_exact = st.admittedOffers.forall(a => and {
    a.offerMount == a.curMount,
    a.offerSerial == a.curSerial,
    a.offerWatch == a.curWatch,
    a.offerCapture == a.curCapture,
    a.tokenId.in(st.spentAdmitTokens),
  })

  // Safety 6: Client UI armed preview never survives disconnect, serial bump, or state version bump.
  val inv_ui_armed_preview_safe = st.uiArmedPreview.active implies and {
    st.connected,
    st.uiArmedPreview.epoch == st.serial,
    st.uiArmedPreview.version == st.stateVersion,
  }

  val inv_all = and {
    inv_serial_epoch,
    inv_no_stale_finished,
    inv_pending_epoch_bound,
    inv_fix_offers_connection_bound,
    inv_admitted_offers_exact,
    inv_ui_armed_preview_safe,
  }

  // Reachability witnesses
  val obs_stale_finished_dropped = st.lastEvent == "drop_stale_finished"
  val obs_admit_fix_ok = st.lastEvent == "admit_fix_ok"
  val obs_stale_admit_refused = st.lastEvent == "refuse_stale_admit"
}
