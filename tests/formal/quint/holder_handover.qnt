// Aspect-scoped protocol spec for Deckhand's session holder handover, detach,
// single-use successor secret, and crash/rejoin ownership guarantees.
//
// Modeled from:
//   - src/holder/detach.odin         (__detach, ready_handshake, READY_SECRET_KEY)
//   - src/holder/holder.odin         (HELLO, goodbye_handover, successor_expire)
//   - src/trust/trust.odin           (hello_answer, successor_secret_ok)
//   - src/core/holder_client.odin    (holder_client_start, holder_rejoin, adopt)
//   - src/core/holder_successor.odin (successor_secret_take)

module holder_handover {
  val CORES: Set[str] = Set("coreA", "coreB", "rogue")
  val LEGIT_CORES: Set[str] = Set("coreA", "coreB")
  val TERMS: Set[str] = Set("t1", "t2")

  type HolderState = {
    attachedCore: str,
    reservedSecret: int,
    nextSecret: int,
    secretHolder: str,
    previousMode: str,
    termKnown: Set[str],
    termClaimedBy: str -> str,
    lastEvent: str,
    lastActor: str,
  }

  var st: HolderState

  pure def emptyClaims: str -> str = TERMS.mapBy(_ => "")

  action init = all {
    st' = {
      attachedCore: "", reservedSecret: 0, nextSecret: 1, secretHolder: "",
      previousMode: "none", termKnown: Set(), termClaimedBy: emptyClaims,
      lastEvent: "init", lastActor: "none",
    },
  }

  // Exact decision table from src/trust/trust.odin (hello_answer + peer_allowed).
  action helloAttach(c: str, presentedSecret: int): bool = all {
    c.in(CORES),
    st' = if (st.attachedCore != "") {
      { ...st, lastEvent: "hello_refused_attached", lastActor: c }
    } else if (st.reservedSecret != 0 and presentedSecret != st.reservedSecret) {
      { ...st, lastEvent: "hello_refused_secret", lastActor: c }
    } else if (st.reservedSecret != 0 and presentedSecret == st.reservedSecret) {
      {
        ...st, attachedCore: c, reservedSecret: 0, secretHolder: "",
        termClaimedBy: emptyClaims, lastEvent: "hello_welcome_successor", lastActor: c,
      }
    } else if (not(c.in(LEGIT_CORES))) {
      // Untrusted peer refused by trust.peer_allowed / holder_peer_code_ok
      { ...st, lastEvent: "hello_refused_peer", lastActor: c }
    } else {
      {
        ...st, attachedCore: c, termClaimedBy: emptyClaims,
        lastEvent: "hello_welcome", lastActor: c,
      }
    },
  }

  // Attached core spawns a new PTY terminal owned by the holder.
  action spawnTerm(t: str): bool = all {
    st.attachedCore != "",
    t.in(TERMS),
    not(t.in(st.termKnown)),
    st' = {
      ...st,
      termKnown: st.termKnown.union(Set(t)),
      termClaimedBy: st.termClaimedBy.set(t, st.attachedCore),
      lastEvent: "spawn", lastActor: st.attachedCore,
    },
  }

  // Attached core adopts an unclaimed terminal listed in WELCOME (prevents double-claim).
  action claimTerm(t: str): bool = all {
    st.attachedCore != "",
    t.in(st.termKnown),
    st.termClaimedBy.get(t) == "",
    st' = {
      ...st,
      termClaimedBy: st.termClaimedBy.set(t, st.attachedCore),
      lastEvent: "claim", lastActor: st.attachedCore,
    },
  }

  // Explicit RELEASE hangs up a terminal owned by the attached core.
  action releaseTerm(t: str): bool = all {
    st.attachedCore != "",
    t.in(st.termKnown),
    st.termClaimedBy.get(t) == st.attachedCore,
    st' = {
      ...st,
      termKnown: st.termKnown.exclude(Set(t)),
      termClaimedBy: st.termClaimedBy.set(t, ""),
      lastEvent: "release", lastActor: st.attachedCore,
    },
  }

  // GOODBYE{handover, successor}: core detaches cleanly; holder preserves all terminals.
  action goodbyeHandover(withSuccessor: bool, successorCore: str): bool = all {
    st.attachedCore != "",
    successorCore.in(LEGIT_CORES),
    st' = {
      ...st,
      attachedCore: "",
      reservedSecret: if (withSuccessor) st.nextSecret else 0,
      nextSecret: if (withSuccessor) st.nextSecret + 1 else st.nextSecret,
      secretHolder: if (withSuccessor) successorCore else "",
      previousMode: "handover",
      termClaimedBy: emptyClaims,
      lastEvent: if (withSuccessor) "goodbye_handover_successor" else "goodbye_handover",
      lastActor: st.attachedCore,
    },
  }

  // Core crashes or disconnects abruptly: holder keeps every terminal identity intact.
  action coreCrash: bool = all {
    st.attachedCore != "",
    st' = {
      ...st, attachedCore: "", reservedSecret: 0, secretHolder: "",
      previousMode: "crash", termClaimedBy: emptyClaims,
      lastEvent: "core_crash", lastActor: st.attachedCore,
    },
  }

  // Successor TTL expires before successor connects: clears reservation for recovery.
  action expireSuccessorSecret: bool = all {
    st.reservedSecret != 0,
    st.attachedCore == "",
    st' = {
      ...st, reservedSecret: 0, secretHolder: "", previousMode: "crash",
      lastEvent: "secret_expired", lastActor: "holder",
    },
  }

  action step = any {
    nondet c = oneOf(LEGIT_CORES)
    val secret = if (c == st.secretHolder) st.reservedSecret else 0
    helloAttach(c, secret),
    // Rogue core never receives the secret from ready_handshake / successor.sock
    helloAttach("rogue", 0),
    nondet t = oneOf(TERMS)
    spawnTerm(t),
    nondet t = oneOf(TERMS)
    claimTerm(t),
    nondet t = oneOf(TERMS)
    releaseTerm(t),
    nondet s = oneOf(LEGIT_CORES)
    goodbyeHandover(true, s),
    goodbyeHandover(false, "coreA"),
    coreCrash,
    expireSuccessorSecret,
  }

  // Safety 1: At most one active core owns any terminal; detached holder has zero claims.
  val inv_at_most_one_owner = TERMS.forall(t =>
    val owner = st.termClaimedBy.get(t)
    owner == "" or (st.attachedCore != "" and owner == st.attachedCore)
  )

  // Safety 2: Successor secret is single-use, never held by rogue, exclusive with attach.
  val inv_successor_secret_exclusive = and {
    st.secretHolder != "rogue",
    (st.reservedSecret == 0) == (st.secretHolder == ""),
    st.reservedSecret < st.nextSecret,
    st.reservedSecret != 0 implies st.attachedCore == "",
  }

  // Safety 3: Only live holder-known terminals can be claimed.
  val inv_claimed_subset_of_known = TERMS.forall(t =>
    st.termClaimedBy.get(t) != "" implies t.in(st.termKnown)
  )

  // Safety 4: Rogue core never attaches or takes over the holder.
  val inv_rogue_never_takes_over =
    st.attachedCore != "rogue" and
    not(st.lastEvent == "hello_welcome_successor" and st.lastActor == "rogue")

  val inv_all = and {
    inv_at_most_one_owner,
    inv_successor_secret_exclusive,
    inv_claimed_subset_of_known,
    inv_rogue_never_takes_over,
  }

  // Reachability witnesses (sometimes goals verified during simulation + ITF replay)
  val obs_successor_handover = st.lastEvent == "hello_welcome_successor"
  val obs_rogue_refused = st.lastEvent == "hello_refused_secret" and st.lastActor == "rogue"
  val obs_crash_rejoin = st.lastEvent == "claim" and st.previousMode == "crash"
}
