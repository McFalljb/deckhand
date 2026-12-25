#!/usr/bin/env node
/**
 * The Z3 proofs of the Rust core, and the check of the agents' tools: `node smt/run.mjs [--junit FILE]`. They read `schema/smt/`, which
 * `cargo run -p deckhand-protocol --features export --bin deckhand-gen` writes, and need nothing built.
 */

import fs from 'node:fs';

import { authority, flippedRows } from './authority.mjs';
import { capabilities } from './capabilities.mjs';
import { safetyDial } from './safety_dial.mjs';
import { scope } from './scope.mjs';
import { toolCalls } from './tool_calls.mjs';

/** What each is held to. The core's own test `policy::matrix::formal` asks a running core the same as the files of the first five. */
const SUITES = [
  ['authority', authority, 'the real table'],
  ['authority-flipped', flippedRows, 'the real table, with one row wrong at a time'],
  ['capabilities', capabilities, 'what is decided for every value of each limit, and examples that mix them'],
  ['scope', scope, 'what is decided for every reach and place'],
  ['safety-dial', safetyDial, 'every combination of level and dials as it is imported, and the presets'],
  ['tool-calls', toolCalls, 'the schemas that harnesses get, by a validator like theirs'],
];

const text = (value) => value.replace(/[<>&"]/g, (c) => ({ '<': '&lt;', '>': '&gt;', '&': '&amp;', '"': '&quot;' })[c]);
const cases = [];
let failed = false;
for (const [suite, run, held] of SUITES) {
  const start = performance.now();
  try {
    const done = await run();
    cases.push(...done.map(({ kind, name }) => `<testcase classname="${suite}" name="${suite}::${kind}::${text(name)}"/>`), `<testcase classname="${suite}" name="${suite}"><system-out>held to ${text(held)}</system-out></testcase>`);
    const count = (kind) => done.filter((it) => it.kind === kind).length;
    const examples = done.reduce((sum, it) => sum + (it.examples ?? 0), 0);
    console.log(`[smt] ${suite}: ${count('never')} proofs, ${count('sometimes')} witnesses, ${count('caught')} mistakes caught, ${examples} examples (${Math.round(performance.now() - start)} ms); held to ${held}`);
  } catch (why) {
    failed = true;
    cases.push(`<testcase classname="${suite}" name="${suite}"><failure>${text(why.message)}</failure></testcase>`);
    console.error(`[smt] ${suite}: FAILED\n${why.stack}`);
  }
}
const junit = process.argv.indexOf('--junit');
if (junit > 0) fs.writeFileSync(process.argv[junit + 1], `<testsuites><testsuite name="formal-smt">\n${cases.join('\n')}\n</testsuite></testsuites>\n`);
// Z3's threads keep the process alive.
process.exit(failed ? 1 : 0);
