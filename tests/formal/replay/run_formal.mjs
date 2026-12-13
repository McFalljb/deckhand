#!/usr/bin/env node
/**
 * CI-bound Formal Verification Runner for Deckhand (`tests/formal/`).
 *
 * Executes:
 *   1. Z3 SMT proofs + positive reachability witnesses + negative-control mutants
 *      (smt/authority_and_merge_gate.mjs, smt/bit_packing_and_facts.mjs).
 *   2. Quint typecheck + deterministic offline simulation (`--backend typescript`) +
 *      ITF trace generation across all 3 aspect-scoped protocol specs.
 *   3. Strict ITF contract replay oracle (`replay/itf_replay.mjs`) checking every
 *      transition, safety invariant, and mandatory `sometimes` reachability witness.
 *   4. Automated Quint negative-control mutant suite: injects a broken transition
 *      into temp copies of each spec and asserts `quint run` catches an invariant
 *      violation RED.
 *
 * Cleans up all temporary ITF traces and mutant specs in a finally block.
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
} from './itf_replay.mjs';

const execFileAsync = promisify(execFile);
const THIS_DIR = path.dirname(fileURLToPath(import.meta.url));
const FORMAL_ROOT = path.resolve(THIS_DIR, '..');
const QUINT_BIN = path.join(FORMAL_ROOT, 'node_modules', '.bin', 'quint');
const TMP_DIR = path.join(FORMAL_ROOT, '.tmp');

const QUINT_SPECS = [
  {
    name: 'holder_handover',
    file: path.join(FORMAL_ROOT, 'quint', 'holder_handover.qnt'),
    seed: '0x2a',
    maxSamples: 200,
    maxSteps: 40,
    nTraces: 12,
    replay: replayHolderHandoverTraces,
  },
  {
    name: 'window_core_reconnect',
    file: path.join(FORMAL_ROOT, 'quint', 'window_core_reconnect.qnt'),
    seed: '0x5f',
    maxSamples: 200,
    maxSteps: 45,
    nTraces: 12,
    replay: replayWindowCoreReconnectTraces,
  },
  {
    name: 'recoverable_undo',
    file: path.join(FORMAL_ROOT, 'quint', 'recoverable_undo.qnt'),
    seed: '0x9c',
    maxSamples: 200,
    maxSteps: 45,
    nTraces: 12,
    replay: replayRecoverableUndoTraces,
  },
];

// Negative-control mutants: each injects one realistic protocol bug into a temp copy
// of the spec and verifies `quint run` catches an invariant violation RED.
const QUINT_MUTANTS = [
  {
    spec: 'holder_handover',
    name: 'holder_drop_successor_secret_check',
    find: 'else if (st.reservedSecret != 0 and presentedSecret != st.reservedSecret)',
    replace: 'else if (false)',
    find2: 'else if (st.reservedSecret != 0 and presentedSecret == st.reservedSecret)',
    replace2: 'else if (st.reservedSecret != 0)',
    seed: '0x11',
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
    name: 'window_keep_armed_token_across_disconnect',
    find: '      armedToken: disarmedToken,\n      lastEvent: "disconnect",',
    replace: '      armedToken: st.armedToken,\n      lastEvent: "disconnect",',
    seed: '0x21',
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
    name: 'undo_revive_spent_approval_pin_on_restore',
    find: '      groups: st.groups.set(g, { ...st.groups.get(g), phase: "Held", diskBytes: "before" }),\n      lastEvent: "hold_receipt",',
    replace: '      groups: st.groups.set(g, { ...st.groups.get(g), phase: "Held", diskBytes: "before" }),\n      pins: st.pins.set(g, { spent: false, revived: true }),\n      lastEvent: "hold_receipt",',
    seed: '0x31',
  },
  {
    spec: 'recoverable_undo',
    name: 'undo_allow_double_undo_of_released_group',
    find: '    st\' = { ...st, lastEvent: "refuse_double_undo", lastGroup: g },',
    replace: '    st\' = { ...st, groups: st.groups.set(g, { ...st.groups.get(g), undoCount: st.groups.get(g).undoCount + 1 }), lastEvent: "refuse_double_undo", lastGroup: g },',
    seed: '0x32',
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

async function runQuintSpec(spec) {
  const t0 = performance.now();
  const tc = await runQuint(['typecheck', spec.file]);
  if (!tc.ok) {
    throw new Error(`quint typecheck failed for ${spec.name}:\n${tc.stdout}\n${tc.stderr}`);
  }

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

  const tracePaths = [];
  for (let i = 0; i < spec.nTraces; i += 1) {
    const p = path.join(TMP_DIR, `${spec.name}_${i}.itf.json`);
    if (fs.existsSync(p)) tracePaths.push(p);
  }
  if (tracePaths.length !== spec.nTraces) {
    throw new Error(`Expected ${spec.nTraces} ITF traces for ${spec.name}, found ${tracePaths.length}`);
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
    '--max-steps', '35',
    '--invariant', 'inv_all',
    '--verbosity', '1',
    mutPath,
  ]);

  const combined = `${res.stdout}\n${res.stderr}`;
  if (res.ok || !combined.includes('[violation]')) {
    throw new Error(
      `NEGATIVE-CONTROL MUTANT ESCAPED [${mut.name}]: expected Quint invariant violation, got ok=${res.ok}\n${combined}`,
    );
  }
  return mut.name;
}

async function main() {
  const quintOnly = process.argv.includes('--quint-only');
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

    const quintResults = await Promise.all(QUINT_SPECS.map((s) => runQuintSpec(s)));
    for (const r of quintResults) {
      const witnessSummary = Object.entries(r.hits)
        .map(([k, v]) => `${k}=${v}`)
        .join(', ');
      console.log(
        `[quint] ${r.name}: typecheck ok, ${r.samples} samples ok, ${r.traces} ITF traces (${r.steps} steps) replayed [${witnessSummary}] (${r.elapsedMs}ms)`,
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
