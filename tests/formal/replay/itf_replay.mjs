/**
 * Strict ITF (Informal Trace Format) Contract Oracle for Deckhand Quint Specifications.
 *
 * Replays every generated trace state-by-state, verifying:
 *   1. Exact initial state & every observable transition contract (preconditions + postconditions).
 *   2. Independent safety invariants at every step (never trusting the spec's own invariant alone).
 *   3. Mandatory `sometimes` reachability witnesses (Rule 5: every hard branch, refusal,
 *      crash-recovery, and handover path MUST fire at least once across the replayed traces).
 */

import fs from 'node:fs';

// Decode Quint ITF JSON value into plain JS primitives/arrays/Maps.
export function decodeItfValue(v) {
  if (v === null || typeof v !== 'object') return v;
  if (Array.isArray(v)) return v.map(decodeItfValue);
  if ('#bigint' in v) return Number(v['#bigint']);
  if ('#set' in v) return v['#set'].map(decodeItfValue);
  if ('#map' in v) {
    const m = new Map();
    for (const [k, val] of v['#map']) {
      m.set(decodeItfValue(k), decodeItfValue(val));
    }
    return m;
  }
  if ('#tup' in v) return v['#tup'].map(decodeItfValue);
  const out = {};
  for (const [k, val] of Object.entries(v)) {
    out[k] = decodeItfValue(val);
  }
  return out;
}

export function loadItfTrace(filePath) {
  const raw = JSON.parse(fs.readFileSync(filePath, 'utf8'));
  if (!raw || !Array.isArray(raw.states) || raw.states.length === 0) {
    throw new Error(`Invalid or empty ITF trace: ${filePath}`);
  }
  return raw.states.map((s) => decodeItfValue(s.st));
}

function assert(cond, msg) {
  if (!cond) throw new Error(`ITF replay contract violation: ${msg}`);
}

function setKey(items) {
  return [...items].map((x) => JSON.stringify(x)).sort().join('|');
}

function sameSet(a, b) {
  return a.length === b.length && setKey(a) === setKey(b);
}

function sameMap(a, b) {
  if (a.size !== b.size) return false;
  for (const [k, v] of a.entries()) {
    if (!b.has(k) || JSON.stringify(b.get(k)) !== JSON.stringify(v)) return false;
  }
  return true;
}

// ============================================================================
// 1. Holder Handover Contract Oracle
// ============================================================================
export function replayHolderHandoverTraces(tracePaths) {
  const hits = {
    successorHandover: 0,
    rogueRefusedPeer: 0,
    legitRefusedWrongSecret: 0,
    attachedRefused: 0,
    crashPreservedAndClaimed: 0,
    secretExpired: 0,
    terminalReleased: 0,
  };
  let totalSteps = 0;

  for (const tp of tracePaths) {
    const states = loadItfTrace(tp);
    const s0 = states[0];
    assert(s0.lastEvent === 'init' && s0.attachedCore === '' && s0.reservedSecret === 0, `${tp}: bad init`);
    assert(s0.termKnown.length === 0, `${tp}: init termKnown must be empty`);

    let crashedWithLiveTerms = false;

    for (let i = 0; i < states.length; i += 1) {
      const cur = states[i];

      // Independent state invariants at every step
      for (const [tid, owner] of cur.termClaimedBy.entries()) {
        if (owner !== '') {
          assert(cur.attachedCore !== '' && owner === cur.attachedCore,
            `${tp}[${i}]: terminal ${tid} claimed by ${owner} while attachedCore=${cur.attachedCore}`);
          assert(cur.termKnown.includes(tid),
            `${tp}[${i}]: claimed terminal ${tid} not in termKnown`);
        }
      }
      assert(cur.attachedCore !== 'rogue', `${tp}[${i}]: rogue attached to holder`);
      assert(cur.secretHolder !== 'rogue', `${tp}[${i}]: rogue holds successor secret`);
      assert((cur.reservedSecret === 0) === (cur.secretHolder === ''),
        `${tp}[${i}]: reservedSecret/secretHolder mismatch`);
      assert(cur.reservedSecret < cur.nextSecret, `${tp}[${i}]: reservedSecret >= nextSecret`);
      if (cur.reservedSecret !== 0) {
        assert(cur.attachedCore === '', `${tp}[${i}]: core attached while successor secret reserved`);
      }
      if (cur.lastEvent === 'hello_welcome_successor') {
        assert(cur.lastTakeoverExpected !== '' && cur.attachedCore === cur.lastTakeoverExpected && cur.lastActor === cur.lastTakeoverExpected,
          `${tp}[${i}]: non-secret-holder ${cur.attachedCore} took over slot reserved for ${cur.lastTakeoverExpected}`);
      }

      if (i === 0) continue;
      totalSteps += 1;
      const prev = states[i - 1];

      switch (cur.lastEvent) {
        case 'hello_refused_peer':
          assert(cur.lastActor === 'rogue', `${tp}[${i}]: refused_peer for legit actor ${cur.lastActor}`);
          assert(cur.attachedCore === prev.attachedCore && cur.reservedSecret === prev.reservedSecret &&
            sameSet(cur.termKnown, prev.termKnown) && sameMap(cur.termClaimedBy, prev.termClaimedBy),
            `${tp}[${i}]: refused_peer mutated state`);
          hits.rogueRefusedPeer += 1;
          break;

        case 'hello_refused_attached':
          assert(prev.attachedCore !== '' && cur.lastActor !== 'rogue', `${tp}[${i}]: bad refused_attached`);
          assert(cur.attachedCore === prev.attachedCore && sameSet(cur.termKnown, prev.termKnown) &&
            sameMap(cur.termClaimedBy, prev.termClaimedBy),
            `${tp}[${i}]: refused_attached mutated state`);
          hits.attachedRefused += 1;
          break;

        case 'hello_refused_secret':
          assert(prev.attachedCore === '' && prev.reservedSecret !== 0 && cur.lastActor !== 'rogue',
            `${tp}[${i}]: bad refused_secret (actor=${cur.lastActor})`);
          assert(cur.lastActor !== prev.secretHolder,
            `${tp}[${i}]: actual secretHolder ${cur.lastActor} refused_secret`);
          assert(cur.attachedCore === '' && cur.reservedSecret === prev.reservedSecret &&
            sameSet(cur.termKnown, prev.termKnown),
            `${tp}[${i}]: refused_secret mutated state`);
          hits.legitRefusedWrongSecret += 1;
          break;

        case 'hello_welcome_successor':
          assert(prev.attachedCore === '' && prev.reservedSecret !== 0, `${tp}[${i}]: welcome_successor without reservation`);
          assert(cur.lastActor === prev.secretHolder && cur.lastActor !== 'rogue',
            `${tp}[${i}]: wrong actor ${cur.lastActor} won successor handover (expected ${prev.secretHolder})`);
          assert(cur.attachedCore === cur.lastActor && cur.reservedSecret === 0 && cur.secretHolder === '',
            `${tp}[${i}]: single-use secret not consumed on welcome_successor`);
          assert(sameSet(cur.termKnown, prev.termKnown), `${tp}[${i}]: welcome_successor lost terminal identity`);
          hits.successorHandover += 1;
          break;

        case 'hello_welcome':
          assert(prev.attachedCore === '' && prev.reservedSecret === 0 && cur.lastActor !== 'rogue',
            `${tp}[${i}]: welcome when attached, reserved, or rogue`);
          assert(cur.attachedCore === cur.lastActor, `${tp}[${i}]: attachedCore mismatch on welcome`);
          assert(sameSet(cur.termKnown, prev.termKnown), `${tp}[${i}]: welcome lost terminal identity`);
          break;

        case 'spawn':
          assert(prev.attachedCore !== '' && cur.attachedCore === prev.attachedCore, `${tp}[${i}]: spawn while detached`);
          assert(cur.termKnown.length === prev.termKnown.length + 1, `${tp}[${i}]: spawn did not add exactly 1 terminal`);
          break;

        case 'claim': {
          assert(prev.attachedCore !== '' && cur.attachedCore === prev.attachedCore, `${tp}[${i}]: claim while detached`);
          let newlyClaimed = 0;
          for (const [tid, owner] of cur.termClaimedBy.entries()) {
            const pOwner = prev.termClaimedBy.get(tid);
            if (pOwner !== owner) {
              assert(pOwner === '' && owner === cur.attachedCore,
                `${tp}[${i}]: double-claim or wrong owner on ${tid}: ${pOwner} -> ${owner}`);
              newlyClaimed += 1;
            }
          }
          assert(newlyClaimed === 1, `${tp}[${i}]: claim changed ${newlyClaimed} terminals`);
          if (crashedWithLiveTerms && cur.previousMode === 'crash') {
            hits.crashPreservedAndClaimed += 1;
            crashedWithLiveTerms = false;
          }
          break;
        }

        case 'release':
          assert(prev.attachedCore !== '' && cur.attachedCore === prev.attachedCore, `${tp}[${i}]: release while detached`);
          assert(cur.termKnown.length === prev.termKnown.length - 1, `${tp}[${i}]: release did not remove 1 terminal`);
          hits.terminalReleased += 1;
          break;

        case 'goodbye_handover':
        case 'goodbye_handover_successor':
          assert(prev.attachedCore !== '' && cur.attachedCore === '', `${tp}[${i}]: bad handover detach`);
          assert(sameSet(cur.termKnown, prev.termKnown), `${tp}[${i}]: handover lost terminal identity`);
          if (cur.lastEvent === 'goodbye_handover_successor') {
            assert(cur.reservedSecret === prev.nextSecret && cur.nextSecret === prev.nextSecret + 1,
              `${tp}[${i}]: fresh monotonic secret not minted`);
          } else {
            assert(cur.reservedSecret === 0 && cur.secretHolder === '', `${tp}[${i}]: plain handover reserved secret`);
          }
          break;

        case 'core_crash':
          assert(prev.attachedCore !== '' && cur.attachedCore === '', `${tp}[${i}]: bad core_crash`);
          assert(sameSet(cur.termKnown, prev.termKnown), `${tp}[${i}]: crash lost terminal identity`);
          if (cur.termKnown.length > 0) crashedWithLiveTerms = true;
          break;

        case 'secret_expired':
          assert(prev.reservedSecret !== 0 && cur.reservedSecret === 0 && cur.attachedCore === '',
            `${tp}[${i}]: bad secret_expired`);
          hits.secretExpired += 1;
          break;

        default:
          throw new Error(`${tp}[${i}]: unexpected holder event ${cur.lastEvent}`);
      }
    }
  }

  for (const [k, count] of Object.entries(hits)) {
    assert(count > 0, `holder_handover sometimes witness "${k}" was never reached (0 hits)`);
  }
  return { traces: tracePaths.length, steps: totalSteps, hits };
}

// ============================================================================
// 2. Window <-> Core Reconnect Contract Oracle
// ============================================================================
export function replayWindowCoreReconnectTraces(tracePaths) {
  const hits = {
    reconnectedEpoch2Plus: 0,
    staleFinishedDropped: 0,
    validFinishedDelivered: 0,
    fixOffersRevokedOnDetach: 0,
    admitFixOk: 0,
    staleOrSpentAdmitRefused: 0,
    uiPreviewDisarmedOnDisconnectOrBump: 0,
  };
  let totalSteps = 0;

  for (const tp of tracePaths) {
    const states = loadItfTrace(tp);
    const s0 = states[0];
    assert(s0.lastEvent === 'init' && !s0.connected && s0.serial === 0 && s0.mount === 1 && !s0.uiArmedPreview.active,
      `${tp}: bad init`);

    for (let i = 0; i < states.length; i += 1) {
      const cur = states[i];

      // Independent invariants at every step
      assert(cur.serial >= 0 && cur.mount >= 1 && (!cur.connected || cur.serial >= 1), `${tp}[${i}]: bad serial/mount`);
      for (const s of cur.satisfiedReqs) {
        assert(s.reqEpoch === s.finEpoch, `${tp}[${i}]: stale Finished_Event satisfied request!`);
      }
      if (!cur.connected) {
        assert(cur.winPending.length === 0 && cur.coreFollowing.length === 0,
          `${tp}[${i}]: disconnected with non-empty pending/following`);
        assert(cur.fixOffers.length === 0, `${tp}[${i}]: connection-bound link.fix_offers survived core_detach_window`);
        assert(!cur.uiArmedPreview.active, `${tp}[${i}]: UI armed preview survived disconnect`);
      } else {
        for (const r of cur.winPending) assert(r.epoch === cur.serial, `${tp}[${i}]: stale winPending epoch`);
        for (const r of cur.coreFollowing) assert(r.epoch === cur.serial, `${tp}[${i}]: stale coreFollowing epoch`);
        for (const o of cur.fixOffers) {
          assert(o.mount === cur.mount && o.serial === cur.serial && o.watch === cur.watch && o.capture === cur.capture,
            `${tp}[${i}]: stale fix_offer ${o.tokenId} in link.fix_offers`);
          assert(!cur.spentAdmitTokens.includes(o.tokenId), `${tp}[${i}]: spent admit_token still in link.fix_offers`);
        }
        if (cur.uiArmedPreview.active) {
          assert(cur.uiArmedPreview.epoch === cur.serial, `${tp}[${i}]: UI preview epoch mismatch`);
          assert(cur.uiArmedPreview.version === cur.stateVersion, `${tp}[${i}]: UI preview version mismatch`);
        }
      }
      for (const a of cur.admittedOffers) {
        assert(a.offerMount === a.curMount && a.offerSerial === a.curSerial &&
          a.offerWatch === a.curWatch && a.offerCapture === a.curCapture &&
          cur.spentAdmitTokens.includes(a.tokenId),
          `${tp}[${i}]: invalid admitted offer ${a.tokenId}`);
      }

      if (i === 0) continue;
      totalSteps += 1;
      const prev = states[i - 1];

      // Monotonicity across every step
      assert(cur.serial >= prev.serial, `${tp}[${i}]: serial moved backwards`);
      assert(cur.mount >= prev.mount, `${tp}[${i}]: atlas_fix_mount moved backwards`);
      assert(cur.stateVersion >= prev.stateVersion, `${tp}[${i}]: stateVersion moved backwards`);
      for (const tid of prev.spentAdmitTokens) {
        assert(cur.spentAdmitTokens.includes(tid), `${tp}[${i}]: spent admit_token ${tid} un-spent!`);
      }

      switch (cur.lastEvent) {
        case 'attach':
          assert(!prev.connected && cur.connected && cur.serial === prev.serial + 1 && !cur.uiArmedPreview.active,
            `${tp}[${i}]: bad attach`);
          if (cur.serial >= 2) hits.reconnectedEpoch2Plus += 1;
          break;
        case 'disconnect':
          assert(prev.connected && !cur.connected && cur.serial === prev.serial && cur.mount === prev.mount + 1 &&
            cur.fixOffers.length === 0 && !cur.uiArmedPreview.active,
            `${tp}[${i}]: bad disconnect`);
          if (prev.fixOffers.length > 0) hits.fixOffersRevokedOnDetach += 1;
          if (prev.uiArmedPreview.active) hits.uiPreviewDisarmedOnDisconnectOrBump += 1;
          break;
        case 'send_request':
          assert(prev.connected && cur.winPending.length === prev.winPending.length + 1, `${tp}[${i}]: bad send_request`);
          break;
        case 'emit_finished':
          assert(prev.connected && cur.coreFollowing.length === prev.coreFollowing.length - 1, `${tp}[${i}]: bad emit_finished`);
          break;
        case 'deliver_finished_ok':
          assert(prev.connected && cur.satisfiedReqs.length === prev.satisfiedReqs.length + 1,
            `${tp}[${i}]: bad deliver_finished_ok`);
          hits.validFinishedDelivered += 1;
          break;
        case 'drop_stale_finished':
          assert(prev.connected && sameSet(cur.winPending, prev.winPending) &&
            sameSet(cur.satisfiedReqs, prev.satisfiedReqs),
            `${tp}[${i}]: drop_stale_finished mutated pending/satisfied`);
          hits.staleFinishedDropped += 1;
          break;
        case 'register_fix_offer':
          assert(prev.connected && cur.fixOffers.length === prev.fixOffers.length + 1,
            `${tp}[${i}]: bad register_fix_offer`);
          break;
        case 'admit_fix_ok':
          assert(prev.connected && cur.fixOffers.length === prev.fixOffers.length - 1 &&
            cur.admittedOffers.length === prev.admittedOffers.length + 1 &&
            cur.spentAdmitTokens.includes(cur.lastTokenId),
            `${tp}[${i}]: bad admit_fix_ok`);
          hits.admitFixOk += 1;
          break;
        case 'refuse_stale_admit':
          assert(prev.connected && sameSet(cur.fixOffers, prev.fixOffers) &&
            sameSet(cur.admittedOffers, prev.admittedOffers),
            `${tp}[${i}]: refuse_stale_admit mutated offers/admitted`);
          hits.staleOrSpentAdmitRefused += 1;
          break;
        case 'arm_ui_preview':
          assert(prev.connected && !prev.uiArmedPreview.active && cur.uiArmedPreview.active,
            `${tp}[${i}]: bad arm_ui_preview`);
          break;
        case 'state_bump':
          assert(cur.stateVersion === prev.stateVersion + 1 && !cur.uiArmedPreview.active, `${tp}[${i}]: bad state_bump`);
          if (prev.uiArmedPreview.active) hits.uiPreviewDisarmedOnDisconnectOrBump += 1;
          break;
        default:
          throw new Error(`${tp}[${i}]: unexpected reconnect event ${cur.lastEvent}`);
      }
    }
  }

  for (const [k, count] of Object.entries(hits)) {
    assert(count > 0, `window_core_reconnect sometimes witness "${k}" was never reached (0 hits)`);
  }
  return { traces: tracePaths.length, steps: totalSteps, hits };
}

// ============================================================================
// 3. Recoverable Undo Contract Oracle
// ============================================================================
export function replayRecoverableUndoTraces(tracePaths) {
  const hits = {
    lateFailureHaltedWithUntouchedLaterGroup: 0,
    crashAfterDiskRestoreBeforeHeld: 0,
    crashMidUndoAndResumed: 0,
    heldCrashFinalizedWithoutReinstall: 0,
    spentPinRefusedAfterRestore: 0,
    allGroupsReleased: 0,
  };
  let totalSteps = 0;

  for (const tp of tracePaths) {
    const states = loadItfTrace(tp);
    const s0 = states[0];
    assert(s0.lastEvent === 'init' && !s0.crashed && !s0.batchActive, `${tp}: bad init`);
    for (const g of [1, 2, 3]) {
      const gs = s0.groups.get(g);
      assert(gs.phase === 'Available' && gs.diskBytes === 'after' && gs.pinStatus === 'Applied' && gs.applyCount === 1,
        `${tp}: bad init group ${g}`);
    }

    let crashedWhileHeldGroup = 0;
    let resumedHeldGroup = 0;

    for (let i = 0; i < states.length; i += 1) {
      const cur = states[i];

      // Independent invariants at every step
      for (const g of [1, 2, 3]) {
        const gs = cur.groups.get(g);
        assert(gs.undoCount >= 0 && gs.undoCount <= 1, `${tp}[${i}]: group ${g} double-undone (${gs.undoCount})`);
        assert((gs.phase === 'Released') === (gs.undoCount === 1), `${tp}[${i}]: group ${g} phase/undoCount mismatch`);
        assert(gs.applyCount === 1, `${tp}[${i}]: group ${g} approval pin re-applied (${gs.applyCount})`);
        if (gs.phase === 'Available') {
          assert(gs.diskBytes === 'after' && gs.pinStatus === 'Applied',
            `${tp}[${i}]: Available group ${g} bad bytes/pin (${gs.diskBytes}/${gs.pinStatus})`);
        } else {
          assert(gs.pinStatus === 'Spent', `${tp}[${i}]: group ${g} in ${gs.phase} revived pinStatus=${gs.pinStatus}`);
        }
        if (gs.phase === 'Held' || gs.phase === 'Released') {
          assert(gs.diskBytes === 'before', `${tp}[${i}]: ${gs.phase} group ${g} did not restore bytes`);
        }
      }
      if (cur.batchHalted && cur.haltedAt > 0) {
        for (const k of [1, 2, 3]) {
          if (k > cur.haltedAt) {
            const ks = cur.groups.get(k);
            assert(ks.phase === 'Available' && ks.diskBytes === 'after' && ks.pinStatus === 'Applied' && ks.undoCount === 0,
              `${tp}[${i}]: later group ${k} touched after late failure on group ${cur.haltedAt}`);
          }
        }
      }
      if ([1, 2, 3].every((g) => cur.groups.get(g).phase === 'Released')) {
        hits.allGroupsReleased += 1;
      }

      if (i === 0) continue;
      totalSteps += 1;
      const prev = states[i - 1];

      // Phase & pin monotonicity: Released is absorbing; Spent is absorbing; Held never regresses
      for (const g of [1, 2, 3]) {
        const p = prev.groups.get(g);
        const c = cur.groups.get(g);
        const rank = { Available: 0, Restoring: 1, Held: 2, Released: 3 };
        assert(rank[c.phase] >= rank[p.phase], `${tp}[${i}]: group ${g} phase regressed ${p.phase} -> ${c.phase}`);
        assert(c.undoCount >= p.undoCount, `${tp}[${i}]: group ${g} undoCount decreased`);
        if (p.pinStatus === 'Spent') {
          assert(c.pinStatus === 'Spent', `${tp}[${i}]: group ${g} pinStatus revived Spent -> ${c.pinStatus}`);
        }
      }

      switch (cur.lastEvent) {
        case 'start_batch':
          assert(!prev.crashed && !prev.batchActive && cur.batchActive, `${tp}[${i}]: bad start_batch`);
          break;
        case 'begin_restore':
          assert(prev.groups.get(cur.lastGroup).phase === 'Available' &&
            prev.groups.get(cur.lastGroup).pinStatus === 'Applied' &&
            cur.groups.get(cur.lastGroup).phase === 'Restoring' &&
            cur.groups.get(cur.lastGroup).pinStatus === 'Spent',
            `${tp}[${i}]: bad begin_restore`);
          break;
        case 'restore_disk_bytes':
          assert(prev.groups.get(cur.lastGroup).phase === 'Restoring' &&
            prev.groups.get(cur.lastGroup).diskBytes === 'after' &&
            cur.groups.get(cur.lastGroup).phase === 'Restoring' &&
            cur.groups.get(cur.lastGroup).diskBytes === 'before' &&
            cur.groups.get(cur.lastGroup).pinStatus === 'Spent',
            `${tp}[${i}]: bad restore_disk_bytes`);
          assert(cur.lastGroup !== resumedHeldGroup, `${tp}[${i}]: Held group re-installed after crash resume!`);
          break;
        case 'commit_held_receipt':
          assert(prev.groups.get(cur.lastGroup).phase === 'Restoring' &&
            prev.groups.get(cur.lastGroup).diskBytes === 'before' &&
            cur.groups.get(cur.lastGroup).phase === 'Held' &&
            cur.groups.get(cur.lastGroup).diskBytes === 'before',
            `${tp}[${i}]: bad commit_held_receipt`);
          assert(cur.lastGroup !== resumedHeldGroup, `${tp}[${i}]: Held group re-committed after crash resume!`);
          break;
        case 'late_failure_stop':
          assert(!cur.batchActive && cur.batchHalted && cur.haltedAt === cur.lastGroup, `${tp}[${i}]: bad late_failure_stop`);
          if (cur.haltedAt < 3) hits.lateFailureHaltedWithUntouchedLaterGroup += 1;
          break;
        case 'finalize_release':
          assert(prev.groups.get(cur.lastGroup).phase === 'Held' &&
            cur.groups.get(cur.lastGroup).phase === 'Released' &&
            cur.groups.get(cur.lastGroup).undoCount === 1, `${tp}[${i}]: bad finalize_release`);
          if (cur.lastGroup === resumedHeldGroup) {
            hits.heldCrashFinalizedWithoutReinstall += 1;
            resumedHeldGroup = 0;
          }
          break;
        case 'crash':
          assert(!prev.crashed && cur.crashed && sameMap(cur.groups, prev.groups), `${tp}[${i}]: crash altered durable groups`);
          crashedWhileHeldGroup = [1, 2, 3].find((g) => cur.groups.get(g).phase === 'Held') ?? 0;
          if ([1, 2, 3].some((g) => cur.groups.get(g).phase === 'Restoring' && cur.groups.get(g).diskBytes === 'before')) {
            hits.crashAfterDiskRestoreBeforeHeld += 1;
          }
          break;
        case 'restart_resume':
          assert(prev.crashed && !cur.crashed && sameMap(cur.groups, prev.groups), `${tp}[${i}]: restart altered durable groups`);
          hits.crashMidUndoAndResumed += 1;
          if (crashedWhileHeldGroup > 0) {
            resumedHeldGroup = crashedWhileHeldGroup;
            crashedWhileHeldGroup = 0;
          }
          break;
        case 'refuse_spent_pin':
          assert(prev.groups.get(cur.lastGroup).diskBytes === 'before' &&
            prev.groups.get(cur.lastGroup).pinStatus === 'Spent' &&
            sameMap(cur.groups, prev.groups),
            `${tp}[${i}]: refuse_spent_pin mutated state`);
          hits.spentPinRefusedAfterRestore += 1;
          break;
        default:
          throw new Error(`${tp}[${i}]: unexpected undo event ${cur.lastEvent}`);
      }
    }
  }

  for (const [k, count] of Object.entries(hits)) {
    assert(count > 0, `recoverable_undo sometimes witness "${k}" was never reached (0 hits)`);
  }
  return { traces: tracePaths.length, steps: totalSteps, hits };
}
