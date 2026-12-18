#!/usr/bin/env node
/**
 * CI-bound Formal Verification Runner for Deckhand (`tests/formal/`).
 *
 * Executes:
 *   1. Direct Odin source-binding + Z3 SMT proofs + positive reachability witnesses
 *      + negative-control mutants + red-first Odin source-mutation tests
 *      (smt/odin_bind.mjs, smt/authority_and_merge_gate.mjs, smt/bit_packing_and_facts.mjs).
 *   2. Quint typecheck + deterministic offline simulation (`--backend typescript`) +
 *      checked-in ITF trace parity check (`tests/formal/traces/*.itf.json` MUST match
 *      exact seeded Quint output so Quint specs and Odin ITF replay tests can never drift!).
 *   3. Strict ITF contract replay oracle (`replay/itf_replay.mjs`) checking every
 *      transition, safety invariant, and mandatory `sometimes` reachability witness.
 *   4. Automated Quint negative-control mutant suite: injects a real guard bug into
 *      temp copies of each spec and asserts `quint run` catches an invariant violation RED.
 *
 * Pass `--update-traces` only when intentionally updating a Quint spec to refresh
 * `tests/formal/traces/*.itf.json`.
 */

import { execFile } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

import { runAuthorityAndMergeProofs } from '../smt/authority_and_merge_gate.mjs';
import { runBitPackingAndFactsProofs } from '../smt/bit_packing_and_facts.mjs';
import {
  replayHolderHandoverTraces,
  replayWindowCoreReconnectTraces,
  replayRecoverableUndoTraces,
  replayServiceSupervisorTraces,
} from './itf_replay.mjs';

const execFileAsync = promisify(execFile);
const THIS_DIR = path.dirname(fileURLToPath(import.meta.url));
const FORMAL_ROOT = path.resolve(THIS_DIR, '..');
const QUINT_BIN = path.join(FORMAL_ROOT, 'node_modules', '.bin', 'quint');
const TRACES_DIR = path.join(FORMAL_ROOT, 'traces');
const TMP_DIR = path.join(FORMAL_ROOT, '.tmp');

const QUINT_SPECS = [
  {
    name: 'holder_handover',
    file: path.join(FORMAL_ROOT, 'quint', 'holder_handover.qnt'),
    traceFile: path.join(TRACES_DIR, 'holder_handover.itf.json'),
    traceSeed: '0xb',
    traceSteps: 60,
    seed: '0x2a',
    maxSamples: 200,
    maxSteps: 45,
    nTraces: 12,
    replay: replayHolderHandoverTraces,
  },
  {
    name: 'window_core_reconnect',
    file: path.join(FORMAL_ROOT, 'quint', 'window_core_reconnect.qnt'),
    traceFile: path.join(TRACES_DIR, 'window_core_reconnect.itf.json'),
    traceSeed: '0x2',
    traceSteps: 40,
    seed: '0x5f',
    maxSamples: 200,
    maxSteps: 45,
    nTraces: 12,
    replay: replayWindowCoreReconnectTraces,
  },
  {
    name: 'recoverable_undo',
    file: path.join(FORMAL_ROOT, 'quint', 'recoverable_undo.qnt'),
    traceFile: path.join(TRACES_DIR, 'recoverable_undo.itf.json'),
    traceSeed: '0x9c',
    traceSteps: 40,
    seed: '0x9c',
    maxSamples: 200,
    maxSteps: 50,
    nTraces: 12,
    replay: replayRecoverableUndoTraces,
  },
  {
    name: 'service_supervisor',
    file: path.join(FORMAL_ROOT, 'quint', 'service_supervisor.qnt'),
    traceFile: path.join(TRACES_DIR, 'service_supervisor.itf.json'),
    traceSeed: '0x63', // its pinned trace has every event the Odin replay requires
    traceSteps: 80,
    seed: '0x5e',
    maxSamples: 400,
    maxSteps: 80,
    nTraces: 40, // a start that waited for a holder takes a death, a backoff, a launch and a tick
    replay: replayServiceSupervisorTraces,
  },
];

// Negative-control mutants: each drops a REAL guard on a real transition action
// (never mutating a dead no-op) and verifies `quint run` catches an invariant violation RED.
const QUINT_MUTANTS = [
  {
    spec: 'holder_handover',
    name: 'holder_drop_successor_secret_check',
    find: 'else if (st.reservedSecret != 0 and presentedSecret != st.reservedSecret)',
    replace: 'else if (false)',
    find2: 'else if (st.reservedSecret != 0 and presentedSecret == st.reservedSecret)',
    replace2: 'else if (st.reservedSecret != 0)',
    seed: '0x11',
    // Verify specifically that a LEGITIMATE core (not rogue!) stole the other core's reserved slot!
    assertCounterexample(combined) {
      if (!combined.includes('hello_welcome_successor')) {
        throw new Error('Mutant 1 did not fail on hello_welcome_successor takeover');
      }
      if (combined.includes('attachedCore: "rogue"')) {
        throw new Error('Mutant 1 failed via rogue instead of legit core stealing reserved successor slot');
      }
      if (!combined.includes('lastTakeoverExpected: "core')) {
        throw new Error('Mutant 1 counterexample missing lastTakeoverExpected for legit core takeover');
      }
    },
  },
  {
    spec: 'holder_handover',
    name: 'holder_keep_stale_claims_after_handover',
    find: '      termClaimedBy: emptyClaims,\n      lastEvent: if (withSuccessor)',
    replace: '      termClaimedBy: st.termClaimedBy,\n      lastEvent: if (withSuccessor)',
    seed: '0x12',
  },
  {
    spec: 'window_core_reconnect',
    name: 'window_accept_stale_epoch_finished',
    find: '    val matchesCurrent = fin.epoch == st.serial and fin.in(st.winPending)',
    replace: '    val matchesCurrent = true',
    seed: '0x22',
  },
  {
    spec: 'recoverable_undo',
    name: 'undo_revive_consumed_proposal_on_restore_disk_bytes',
    find: '      groups: st.groups.set(g, { ...cur, diskBytes: "before", proposalStatus: "Consumed" }),\n      lastEvent: "restore_disk_bytes",',
    replace: '      groups: st.groups.set(g, { ...cur, diskBytes: "before", proposalStatus: "Pending" }),\n      lastEvent: "restore_disk_bytes",',
    seed: '0x31',
  },
  {
    spec: 'recoverable_undo',
    name: 'undo_drop_held_guard_on_finalize_release',
    find: '    st.groups.get(g).phase == "Held",\n    val cur = st.groups.get(g)\n    st\' = {\n      ...st,\n      groups: st.groups.set(g, { ...cur, phase: "Released", undoCount: cur.undoCount + 1 }),',
    replace: '    st.groups.get(g).phase != "Available",\n    val cur = st.groups.get(g)\n    st\' = {\n      ...st,\n      groups: st.groups.set(g, { ...cur, phase: "Released", undoCount: cur.undoCount + 1 }),',
    seed: '0x32',
  },
  {
    spec: 'recoverable_undo',
    name: 'undo_drop_cursor_guard_on_begin_restore',
    find: '    g == st.batchCursor, g.in(GROUPS),\n    st.groups.get(g).phase == "Available",',
    replace: '    g.in(GROUPS),\n    st.groups.get(g).phase == "Available",',
    seed: '0x33',
  },
  {
    spec: 'service_supervisor',
    name: 'service_claim_ignores_holder_instance',
    find: '    val claimed = x.m.live and h == "up" and x.m.recEpoch == e and e.in(x.leader)',
    replace: '    val claimed = x.m.live and h == "up"',
    seed: '0x41',
  },
  {
    spec: 'service_supervisor',
    name: 'service_start_skips_group_cleanup',
    find: '    else if (s.prev) { ...x, m: { ...s, status: "Backoff", intent: "None", prev: false }, member: Set(), lastEvent: ev }',
    replace: '    else if (false) { ...x, lastEvent: ev }',
    seed: '0x42',
  },
  {
    spec: 'service_supervisor',
    name: 'service_start_ignores_stopped_by_user',
    find: '    if (s.stoppedByUser)\n      { ...x, m: { ...s, status: "Stopped", intent: "None", prev: false }',
    replace: '    if (false)\n      { ...x, m: { ...s, status: "Stopped", intent: "None", prev: false }',
    seed: '0x43',
  },
];

async function runQuint(args) {
  try {
    const { stdout, stderr } = await execFileAsync(QUINT_BIN, args, {
      cwd: FORMAL_ROOT,
      maxBuffer: 8 * 1024 * 1024,
      timeout: 30_000,
    });
    return { ok: true, stdout, stderr };
  } catch (err) {
    return {
      ok: false,
      code: err.code,
      stdout: err.stdout ?? '',
      stderr: err.stderr ?? '',
      message: err.message,
    };
  }
}

// Canonicalize a Quint ITF JSON file for deterministic checked-in storage & parity comparison:
// keeps all vars/states 100% verbatim while keeping `#meta` stable across machines.
function canonicalizeItf(rawText, spec) {
  const parsed = JSON.parse(rawText);
  const meta = {
    format: parsed['#meta']?.format ?? 'ITF',
    'format-description': 'https://apalache.informal.systems/docs/adr/015adr-trace.html',
    source: `tests/formal/quint/${spec.name}.qnt`,
    seed: spec.traceSeed,
    maxSteps: spec.traceSteps,
  };
  const lines = [
    '{',
    `  "#meta": ${JSON.stringify(meta)},`,
    `  "vars": ${JSON.stringify(parsed.vars)},`,
    '  "states": [',
    ...parsed.states.map((s, idx) => `    ${JSON.stringify(s)}${idx + 1 < parsed.states.length ? ',' : ''}`),
    '  ]',
    '}',
  ];
  return `${lines.join('\n')}\n`;
}

async function runQuintSpec(spec, { updateTraces }) {
  const t0 = performance.now();
  const tc = await runQuint(['typecheck', spec.file]);
  if (!tc.ok) {
    throw new Error(`quint typecheck failed for ${spec.name}:\n${tc.stdout}\n${tc.stderr}`);
  }

  // 1. Generate the exact single-trace deterministic ITF checked into tests/formal/traces/<name>.itf.json
  const pinnedTmpPath = path.join(TMP_DIR, `${spec.name}_pinned.itf.json`);
  const pinnedRun = await runQuint([
    'run',
    '--backend', 'typescript',
    '--seed', spec.traceSeed,
    '--max-samples', '1',
    '--max-steps', String(spec.traceSteps),
    '--out-itf', pinnedTmpPath,
    '--invariant', 'inv_all',
    '--verbosity', '0',
    spec.file,
  ]);
  if (!pinnedRun.ok || !fs.existsSync(pinnedTmpPath)) {
    throw new Error(`quint pinned trace run failed for ${spec.name}:\n${pinnedRun.stdout}\n${pinnedRun.stderr}`);
  }
  const canonicalPinned = canonicalizeItf(fs.readFileSync(pinnedTmpPath, 'utf8'), spec);
  if (updateTraces) {
    fs.mkdirSync(TRACES_DIR, { recursive: true });
    fs.writeFileSync(spec.traceFile, canonicalPinned, 'utf8');
  } else {
    if (!fs.existsSync(spec.traceFile)) {
      throw new Error(
        `Missing checked-in ITF trace ${path.relative(FORMAL_ROOT, spec.traceFile)}. ` +
          `Run: (cd tests/formal && node replay/run_formal.mjs --update-traces)`,
      );
    }
    const checkedIn = fs.readFileSync(spec.traceFile, 'utf8');
    if (checkedIn !== canonicalPinned) {
      throw new Error(
        `Checked-in ITF trace DRIFT detected for ${spec.name} (${path.relative(FORMAL_ROOT, spec.traceFile)} differs from live Quint output for seed ${spec.traceSeed}). ` +
          `Regenerate with: (cd tests/formal && node replay/run_formal.mjs --update-traces)`,
      );
    }
  }

  // 2. Run multi-sample simulation and replay all traces (including the checked-in trace!)
  const outPattern = path.join(TMP_DIR, `${spec.name}_{seq}.itf.json`);
  const sim = await runQuint([
    'run',
    '--backend', 'typescript',
    '--seed', spec.seed,
    '--max-samples', String(spec.maxSamples),
    '--max-steps', String(spec.maxSteps),
    '--n-traces', String(spec.nTraces),
    '--out-itf', outPattern,
    '--invariant', 'inv_all',
    '--verbosity', '0',
    spec.file,
  ]);
  if (!sim.ok) {
    throw new Error(`quint run failed for ${spec.name}:\n${sim.stdout}\n${sim.stderr}`);
  }

  const tracePaths = [spec.traceFile];
  for (let i = 0; i < spec.nTraces; i += 1) {
    const p = path.join(TMP_DIR, `${spec.name}_${i}.itf.json`);
    if (fs.existsSync(p)) tracePaths.push(p);
  }
  if (tracePaths.length !== spec.nTraces + 1) {
    throw new Error(`Expected ${spec.nTraces} sim ITF traces for ${spec.name}, found ${tracePaths.length - 1}`);
  }

  const replayRes = spec.replay(tracePaths);
  const elapsedMs = Math.round(performance.now() - t0);
  return {
    name: spec.name,
    samples: spec.maxSamples,
    traces: replayRes.traces,
    steps: replayRes.steps,
    hits: replayRes.hits,
    elapsedMs,
  };
}

async function runQuintMutant(mut) {
  const spec = QUINT_SPECS.find((s) => s.name === mut.spec);
  if (!spec) throw new Error(`Unknown spec for mutant ${mut.name}: ${mut.spec}`);

  let src = fs.readFileSync(spec.file, 'utf8');
  if (!src.includes(mut.find)) {
    throw new Error(`Mutant ${mut.name}: target snippet not found in ${spec.name}.qnt`);
  }
  src = src.replace(mut.find, mut.replace);
  if (mut.find2) {
    if (!src.includes(mut.find2)) {
      throw new Error(`Mutant ${mut.name}: second target snippet not found in ${spec.name}.qnt`);
    }
    src = src.replace(mut.find2, mut.replace2);
  }

  const mutPath = path.join(TMP_DIR, 'mutants', `${mut.name}.qnt`);
  fs.writeFileSync(mutPath, src, 'utf8');

  const res = await runQuint([
    'run',
    '--backend', 'typescript',
    '--main', spec.name,
    '--seed', mut.seed,
    '--max-samples', '150',
    '--max-steps', '40',
    '--invariant', 'inv_all',
    '--verbosity', '2',
    mutPath,
  ]);

  const combined = `${res.stdout}\n${res.stderr}`;
  if (res.ok || !combined.includes('[violation]')) {
    throw new Error(
      `NEGATIVE-CONTROL MUTANT ESCAPED [${mut.name}]: expected Quint invariant violation, got ok=${res.ok}\n${combined}`,
    );
  }
  if (mut.assertCounterexample) {
    mut.assertCounterexample(combined);
  }
  return mut.name;
}

async function main() {
  const quintOnly = process.argv.includes('--quint-only');
  const updateTraces = process.argv.includes('--update-traces');
  const wallStart = performance.now();

  fs.rmSync(TMP_DIR, { recursive: true, force: true });
  fs.mkdirSync(path.join(TMP_DIR, 'mutants'), { recursive: true });

  try {
    let smtResults = [];
    if (!quintOnly) {
      smtResults = [
        await runAuthorityAndMergeProofs(),
        await runBitPackingAndFactsProofs(),
      ];
      for (const r of smtResults) {
        console.log(
          `[smt] ${r.name}: ${r.proofs} unsat proofs, ${r.witnesses} sat witnesses, ${r.mutants} mutant counterexamples (${r.elapsedMs}ms)`,
        );
      }
    }

    const quintResults = await Promise.all(QUINT_SPECS.map((s) => runQuintSpec(s, { updateTraces })));
    for (const r of quintResults) {
      const witnessSummary = Object.entries(r.hits)
        .map(([k, v]) => `${k}=${v}`)
        .join(', ');
      console.log(
        `[quint] ${r.name}: typecheck ok, pinned trace parity ok, ${r.samples} samples ok, ${r.traces} ITF traces (${r.steps} steps) replayed [${witnessSummary}] (${r.elapsedMs}ms)`,
      );
    }

    const mutantStart = performance.now();
    const caughtMutants = await Promise.all(QUINT_MUTANTS.map((m) => runQuintMutant(m)));
    const mutantMs = Math.round(performance.now() - mutantStart);
    console.log(
      `[quint-mutants] ${caughtMutants.length}/${QUINT_MUTANTS.length} negative-control mutants caught RED (${mutantMs}ms)`,
    );

    const totalSmtProofs = smtResults.reduce((a, r) => a + r.proofs, 0);
    const totalSmtWitnesses = smtResults.reduce((a, r) => a + r.witnesses, 0);
    const totalSmtMutants = smtResults.reduce((a, r) => a + r.mutants, 0);
    const totalSamples = quintResults.reduce((a, r) => a + r.samples, 0);
    const totalTraces = quintResults.reduce((a, r) => a + r.traces, 0);
    const totalSteps = quintResults.reduce((a, r) => a + r.steps, 0);
    const totalMs = Math.round(performance.now() - wallStart);

    console.log(
      `[formal] PASS in ${(totalMs / 1000).toFixed(2)}s — ` +
        `SMT: ${totalSmtProofs} unsat proofs / ${totalSmtWitnesses} witnesses / ${totalSmtMutants} mutants; ` +
        `Quint: ${quintResults.length} specs / ${totalSamples} samples / ${totalTraces} ITF traces (${totalSteps} steps) / ${caughtMutants.length} mutants caught`,
    );
  } finally {
    fs.rmSync(TMP_DIR, { recursive: true, force: true });
  }
}

main()
  .then(() => process.exit(0))
  .catch((err) => {
    console.error(`[formal] FAIL: ${err.message}`);
    process.exit(1);
  });
