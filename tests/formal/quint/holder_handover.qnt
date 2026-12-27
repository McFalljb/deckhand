// Aspect-scoped protocol spec for Deckhand's session holder handover, detach,
// single-use successor secret, and crash/rejoin ownership guarantees.
//
// Modeled for Deckhand's Rust session holder & wire:
//   - crates/deckhand-holder/src/attach.rs        (greet, hello, goodbye, core_crashed, core_in_time)
//   - crates/deckhand-holder/src/child.rs         (spawn, confirm/claim, release)
//   - crates/deckhand-holder/src/end.rs           (idle / end-all lifecycle)
//   - crates/deckhand-holder-wire/src/attach.rs   (answer_hello, successor secret check)
//   - crates/deckhand-holder/tests/logic/trace.rs (the_models_trace_of_handovers: replays
//                                                  tests/formal/traces/holder_handover.itf.json;
//                                                  in v2 §3.4 a newer core replaces an older one)

module holder_handover {
  val CORES: Set[str] = Set("coreA", "coreB", "rogue")
  val LEGIT_CORES: Set[str] = Set("coreA", "coreB")
  val TERMS: Set[str] = Set("t1", "t2")

  type HolderState = {
    attachedCore: str,
    reservedSecret: int,
    nextSecret: int,
    secretHolder: str,
    lastTakeoverExpected: str,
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
      lastTakeoverExpected: "", previousMode: "none",
      termKnown: Set(), termClaimedBy: emptyClaims,
      lastEvent: "init", lastActor: "none",
    },
  }

  // Accept + HELLO decision order:
  //   1. Untrusted peers are rejected at accept BEFORE reading any HELLO bytes (peer credentials check).
  //   2. crates/deckhand-holder-wire/src/attach.rs (answer_hello: checks successor reservation secret).
  //   3. Replayed by crates/deckhand-holder/tests/logic/trace.rs (the_models_trace_of_handovers).
  action helloAttach(c: str, presentedSecret: int): bool = all {
    c.in(CORES),
    st' = if (not(c.in(LEGIT_CORES))) {
      // Untrusted peer closed immediately at accept by trust.peer_allowed before any HELLO frame is read.
      { ...st, lastEvent: "hello_refused_peer", lastActor: c }
    } else if (st.attachedCore != "") {
      { ...st, lastEvent: "hello_refused_attached", lastActor: c }
    } else if (st.reservedSecret != 0 and presentedSecret != st.reservedSecret) {
      { ...st, lastEvent: "hello_refused_secret", lastActor: c }
    } else if (st.reservedSecret != 0 and presentedSecret == st.reservedSecret) {
      {
        ...st,
        attachedCore: c,
        reservedSecret: 0,
        secretHolder: "",
        lastTakeoverExpected: st.secretHolder,
        termClaimedBy: emptyClaims,
        lastEvent: "hello_welcome_successor",
        lastActor: c,
      }
    } else {
      {
        ...st,
        attachedCore: c,
        lastTakeoverExpected: "",
        termClaimedBy: emptyClaims,
        lastEvent: "hello_welcome",
        lastActor: c,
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
      lastTakeoverExpected: "",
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
      lastTakeoverExpected: "", previousMode: "crash", termClaimedBy: emptyClaims,
      lastEvent: "core_crash", lastActor: st.attachedCore,
    },
  }

  // Successor TTL expires before successor connects: clears reservation for recovery
  // (crates/deckhand-holder/src/attach.rs core_in_time clears self.successor while keeping self.after unchanged).
  action expireSuccessorSecret: bool = all {
    st.reservedSecret != 0,
    st.attachedCore == "",
    st' = {
      ...st, reservedSecret: 0, secretHolder: "", lastTakeoverExpected: "",
      lastEvent: "secret_expired", lastActor: "holder",
    },
  }

  action step = any {
    nondet c = oneOf(LEGIT_CORES)
    val secret = if (c == st.secretHolder) st.reservedSecret else 0
    helloAttach(c, secret),
    // Untrusted peer attempts connection (refused at accept by trust.peer_allowed before HELLO)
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

  // Safety 4: Untrusted peer never attaches or takes over the holder.
  val inv_rogue_never_takes_over =
    st.attachedCore != "rogue" and
    not(st.lastEvent == "hello_welcome_successor" and st.lastActor == "rogue")

  // Safety 5: Whenever a handover takeover completes, the attaching core MUST equal the reserved secretHolder.
  val inv_only_secret_holder_takes_over =
    (st.lastEvent == "hello_welcome_successor") implies and {
      st.lastTakeoverExpected != "",
      st.attachedCore == st.lastTakeoverExpected,
      st.lastActor == st.lastTakeoverExpected,
    }

  val inv_all = and {
    inv_at_most_one_owner,
    inv_successor_secret_exclusive,
    inv_claimed_subset_of_known,
    inv_rogue_never_takes_over,
    inv_only_secret_holder_takes_over,
  }

  // Reachability witnesses (sometimes goals verified during simulation + ITF replay)
  val obs_successor_handover = st.lastEvent == "hello_welcome_successor"
  val obs_rogue_refused_peer = st.lastEvent == "hello_refused_peer" and st.lastActor == "rogue"
  val obs_wrong_secret_refused = st.lastEvent == "hello_refused_secret"
  val obs_crash_rejoin = st.lastEvent == "claim" and st.previousMode == "crash"
}
