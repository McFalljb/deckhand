#!/usr/bin/env node
/**
 * CI-bound Quint Formal Verification Runner for Deckhand (`tests/formal/`).
 *
 * Executes (using an isolated per-run temporary directory):
 *   1. Quint typecheck + deterministic offline simulation (`--backend typescript`) +
 *      checked-in ITF trace parity check (`tests/formal/traces/*.itf.json` MUST match
 *      exact seeded Quint output so Quint specs and Rust ITF replay tests can never drift).
 *   2. Strict ITF contract replay oracle (`replay/itf_replay.mjs`) checking every
 *      transition, safety invariant, and mandatory `sometimes` reachability witness.
 *   3. Automated Quint negative-control mutant suite: injects a real guard bug into
 *      temp copies of each spec and asserts `quint run` catches an invariant violation RED.
 *
 * Rust implementation replay / exhaustive proofs live in:
 *   - holder_handover:       crates/deckhand-holder/tests/logic/trace.rs
 *   - recoverable_undo:      crates/deckhand-ledger/src/ledger/proofs/trace.rs
 *   - window_core_reconnect: crates/deckhand-engine/src/engine/proofs/{order,ends}.rs
 *   - service_supervisor:    pending W4-F S2 (crates/deckhand-core/src/services/)
 *
 * Options:
 *   --update-traces  Refresh `tests/formal/traces/*.itf.json` when intentionally updating a spec.
 *   --junit FILE     Write JUnit XML results under testsuite `formal-quint`.
 */

import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { stripVTControlCharacters } from 'node:util';

import {
  replayHolderHandoverTraces,
  replayWindowCoreReconnectTraces,
  replayRecoverableUndoTraces,
  replayServiceSupervisorTraces,
} from './itf_replay.mjs';

const THIS_DIR = path.dirname(fileURLToPath(import.meta.url));
const FORMAL_ROOT = path.resolve(THIS_DIR, '..');
const QUINT_BIN = path.join(FORMAL_ROOT, 'node_modules', '.bin', 'quint');
const TRACES_DIR = path.join(FORMAL_ROOT, 'traces');
const MAX_QUINT_BUFFER = 8 * 1024 * 1024;
const QUINT_TIMEOUT_MS = 30_000;
const activeChildren = new Set();
let shuttingDown = false;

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
    traceSeed: '0x63', // its pinned trace has every event the ITF replay requires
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

function killChild(child, signal = 'SIGTERM') {
  if (!child.pid) return;
  if (process.platform !== 'win32') {
    try {
      process.kill(-child.pid, signal);
      return;
    } catch (err) {
      if (err.code === 'ESRCH') return;
    }
  }
  try {
    child.kill(signal);
  } catch (err) {
    if (err.code !== 'ESRCH') throw err;
  }
}

async function terminateActiveChildren(graceMs = 1500) {
  const children = [...activeChildren];
  if (children.length === 0) return;
  const exited = children.map(
    (child) =>
      new Promise((resolve) => {
        if (child.exitCode !== null || child.signalCode !== null) {
          activeChildren.delete(child);
          resolve();
          return;
        }
        const done = () => {
          activeChildren.delete(child);
          resolve();
        };
        child.once('exit', done);
        child.once('close', done);
        child.once('error', done);
      }),
  );
  for (const child of children) {
    killChild(child, 'SIGTERM');
  }
  let timer;
  const timedOut = await Promise.race([
    Promise.all(exited).then(() => false),
    new Promise((resolve) => {
      timer = setTimeout(() => resolve(true), graceMs);
    }),
  ]);
  clearTimeout(timer);
  if (timedOut) {
    for (const child of [...activeChildren]) {
      killChild(child, 'SIGKILL');
    }
    let killTimer;
    await Promise.race([
      Promise.all(exited),
      new Promise((resolve) => {
        killTimer = setTimeout(resolve, 500);
      }),
    ]);
    clearTimeout(killTimer);
  }
}

function runQuint(args) {
  if (shuttingDown) {
    return Promise.resolve({
      ok: false,
      code: null,
      stdout: '',
      stderr: '',
      message: 'Aborted: shutting down',
    });
  }
  return new Promise((resolve) => {
    const child = spawn(QUINT_BIN, args, {
      cwd: FORMAL_ROOT,
      stdio: ['ignore', 'pipe', 'pipe'],
      detached: process.platform !== 'win32',
    });
    activeChildren.add(child);

    let stdout = '';
    let stderr = '';
    let stdoutBytes = 0;
    let stderrBytes = 0;
    let settled = false;
    let abortedReason = null;

    const untrack = () => {
      activeChildren.delete(child);
    };

    const finish = (result) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      untrack();
      resolve(result);
    };

    const timer = setTimeout(() => {
      abortedReason = `quint timed out after ${QUINT_TIMEOUT_MS}ms`;
      killChild(child, 'SIGTERM');
      const forceTimer = setTimeout(() => killChild(child, 'SIGKILL'), 500);
      forceTimer.unref?.();
    }, QUINT_TIMEOUT_MS);

    child.stdout.on('data', (chunk) => {
      stdoutBytes += chunk.length;
      if (stdoutBytes <= MAX_QUINT_BUFFER) {
        stdout += chunk.toString('utf8');
      } else if (!abortedReason) {
        abortedReason = `quint stdout exceeded maxBuffer (${MAX_QUINT_BUFFER} bytes)`;
        killChild(child, 'SIGTERM');
      }
    });

    child.stderr.on('data', (chunk) => {
      stderrBytes += chunk.length;
      if (stderrBytes <= MAX_QUINT_BUFFER) {
        stderr += chunk.toString('utf8');
      } else if (!abortedReason) {
        abortedReason = `quint stderr exceeded maxBuffer (${MAX_QUINT_BUFFER} bytes)`;
        killChild(child, 'SIGTERM');
      }
    });

    child.once('exit', untrack);
    child.once('error', (err) => {
      finish({
        ok: false,
        code: err.code ?? null,
        stdout,
        stderr,
        message: err.message,
      });
    });

    child.once('close', (code, signal) => {
      if (code === 0 && !signal && !abortedReason) {
        finish({ ok: true, stdout, stderr });
      } else {
        finish({
          ok: false,
          code: code ?? signal,
          stdout,
          stderr,
          message: abortedReason ?? (signal ? `quint killed by signal ${signal}` : `quint exited with code ${code}`),
        });
      }
    });
  });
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

async function runQuintSpec(spec, { updateTraces, tmpDir }) {
  const t0 = performance.now();
  const tc = await runQuint(['typecheck', spec.file]);
  if (!tc.ok) {
    throw new Error(`quint typecheck failed for ${spec.name}:\n${tc.stdout}\n${tc.stderr}`);
  }

  // 1. Generate the exact single-trace deterministic ITF checked into tests/formal/traces/<name>.itf.json
  const pinnedTmpPath = path.join(tmpDir, `${spec.name}_pinned.itf.json`);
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
  const outPattern = path.join(tmpDir, `${spec.name}_{seq}.itf.json`);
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
    const p = path.join(tmpDir, `${spec.name}_${i}.itf.json`);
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

async function runQuintMutant(mut, tmpDir) {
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

  const mutPath = path.join(tmpDir, 'mutants', `${mut.name}.qnt`);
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
  const plainCombined = stripVTControlCharacters(combined);
  if (res.ok || !plainCombined.includes('[violation]')) {
    throw new Error(
      `NEGATIVE-CONTROL MUTANT ESCAPED [${mut.name}]: expected Quint invariant violation, got ok=${res.ok}\n${combined}`,
    );
  }
  if (mut.assertCounterexample) {
    mut.assertCounterexample(plainCombined);
  }
  return mut.name;
}

export const xmlEscape = (value) =>
  stripVTControlCharacters(String(value))
    .replace(/[\x00-\x08\x0B\x0C\x0E-\x1F\x7F\uFFFE\uFFFF]/g, '')
    .replace(/[<>&"]/g, (c) => ({ '<': '&lt;', '>': '&gt;', '&': '&amp;', '"': '&quot;' })[c]);

function writeJunit(filePath, cases) {
  fs.mkdirSync(path.dirname(path.resolve(filePath)), { recursive: true });
  fs.writeFileSync(
    filePath,
    `<testsuites><testsuite name="formal-quint">\n${cases.join('\n')}\n</testsuite></testsuites>\n`,
    'utf8',
  );
}

async function main() {
  const updateTraces = process.argv.includes('--update-traces');
  const junitIdx = process.argv.indexOf('--junit');
  const junitPath = junitIdx > 0 ? process.argv[junitIdx + 1] : null;
  if (junitIdx > 0 && (!junitPath || junitPath.startsWith('-'))) {
    throw new Error('Missing file path after --junit');
  }
  const wallStart = performance.now();

  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'deckhand-formal-'));
  fs.mkdirSync(path.join(tmpDir, 'mutants'), { recursive: true });

  const cleanup = () => fs.rmSync(tmpDir, { recursive: true, force: true });
  const onSignal = (sig) => {
    if (shuttingDown) return;
    shuttingDown = true;
    terminateActiveChildren()
      .finally(() => {
        cleanup();
        process.exit(sig === 'SIGINT' ? 130 : 143);
      });
  };
  process.once('SIGINT', onSignal);
  process.once('SIGTERM', onSignal);

  const junitCases = [];
  const failures = [];

  try {
    const specSettled = await Promise.allSettled(
      QUINT_SPECS.map((s) => runQuintSpec(s, { updateTraces, tmpDir })),
    );
    if (shuttingDown) return;
    const quintResults = [];
    for (let i = 0; i < QUINT_SPECS.length; i += 1) {
      const spec = QUINT_SPECS[i];
      const settled = specSettled[i];
      if (settled.status === 'fulfilled') {
        const r = settled.value;
        quintResults.push(r);
        const witnessSummary = Object.entries(r.hits)
          .map(([k, v]) => `${k}=${v}`)
          .join(', ');
        console.log(
          `[quint] ${r.name}: typecheck ok, pinned trace parity ok, ${r.samples} samples ok, ${r.traces} ITF traces (${r.steps} steps) replayed [${witnessSummary}] (${r.elapsedMs}ms)`,
        );
        junitCases.push(
          `<testcase classname="formal-quint" name="${xmlEscape(r.name)}"><system-out>${xmlEscape(`${r.samples} samples, ${r.traces} traces (${r.steps} steps) [${witnessSummary}]`)}</system-out></testcase>`,
        );
      } else {
        const msg = settled.reason?.message ?? String(settled.reason);
        failures.push(msg);
        junitCases.push(
          `<testcase classname="formal-quint" name="${xmlEscape(spec.name)}"><failure>${xmlEscape(msg)}</failure></testcase>`,
        );
      }
    }

    const mutantStart = performance.now();
    const mutantSettled = await Promise.allSettled(QUINT_MUTANTS.map((m) => runQuintMutant(m, tmpDir)));
    if (shuttingDown) return;
    const mutantMs = Math.round(performance.now() - mutantStart);
    const caughtMutants = [];
    for (let i = 0; i < QUINT_MUTANTS.length; i += 1) {
      const mut = QUINT_MUTANTS[i];
      const settled = mutantSettled[i];
      if (settled.status === 'fulfilled') {
        caughtMutants.push(settled.value);
        junitCases.push(`<testcase classname="formal-quint" name="mutant::${xmlEscape(mut.name)}"/>`);
      } else {
        const msg = settled.reason?.message ?? String(settled.reason);
        failures.push(msg);
        junitCases.push(
          `<testcase classname="formal-quint" name="mutant::${xmlEscape(mut.name)}"><failure>${xmlEscape(msg)}</failure></testcase>`,
        );
      }
    }
    console.log(
      `[quint-mutants] ${caughtMutants.length}/${QUINT_MUTANTS.length} negative-control mutants caught RED (${mutantMs}ms)`,
    );

    if (junitPath) {
      writeJunit(junitPath, junitCases);
    }

    if (failures.length > 0) {
      throw new Error(failures.join('\n'));
    }

    const totalSamples = quintResults.reduce((a, r) => a + r.samples, 0);
    const totalTraces = quintResults.reduce((a, r) => a + r.traces, 0);
    const totalSteps = quintResults.reduce((a, r) => a + r.steps, 0);
    const totalMs = Math.round(performance.now() - wallStart);

    console.log(
      `[formal] PASS in ${(totalMs / 1000).toFixed(2)}s — ` +
        `Quint: ${quintResults.length} specs / ${totalSamples} samples / ${totalTraces} ITF traces (${totalSteps} steps) / ${caughtMutants.length} mutants caught`,
    );
  } finally {
    process.off('SIGINT', onSignal);
    process.off('SIGTERM', onSignal);
    if (!shuttingDown) {
      await terminateActiveChildren();
      cleanup();
    }
  }
}

const isDirectRun =
  Boolean(process.argv[1]) &&
  fs.realpathSync(process.argv[1]) === fs.realpathSync(fileURLToPath(import.meta.url));

if (isDirectRun) {
  main()
    .then(() => {
      if (!shuttingDown) process.exit(0);
    })
    .catch((err) => {
      if (!shuttingDown) {
        console.error(`[formal] FAIL: ${err.message}`);
        process.exit(1);
      }
    });
}
