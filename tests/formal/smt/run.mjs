#!/usr/bin/env node
/**
 * The Z3 proofs of the Rust core, and the check of the agents' tools: `node smt/run.mjs [--junit FILE]`. They read `schema/smt/`, which
 * `cargo run -p deckhand-protocol --features export --bin deckhand-gen` writes, and need nothing built.
 */

import fs from 'node:fs';

import { authority, flippedRows } from './authority.mjs';
import { capabilities } from './capabilities.mjs';
import { load } from './prover.mjs';
import { safetyDial } from './safety_dial.mjs';
import { handedOn, scope } from './scope.mjs';
import { toolCalls } from './tool_calls.mjs';

/** What each is held to. The core's own test `policy::matrix::formal` asks a running core the same as the files of the first five. */
const SUITES = [
  ['authority', authority, 'the real table'],
  ['authority-flipped', flippedRows, 'the real table, with one row wrong at a time'],
  ['capabilities', capabilities, 'what is decided for every value of each limit, and examples that mix them'],
  ['scope', scope, 'what is decided for every reach and place'],
  ['safety-dial', safetyDial, 'the presets, every choice of one over another, every grant, and what an agent hears with one'],
  ['files-changed', changedFiles, 'what the four above read, each emptied, one entry short, or with one answer changed'],
  ['tool-calls', toolCalls, 'the schemas that harnesses get, by a validator like theirs'],
];

/** No proof may pass with a file that says nothing, or something else than the program did. */
async function changedFiles() {
  const other = (scale, word) => scale.find((it) => it !== word);
  // What a file says the program answered: for one entry of each part, something else.
  const files = {
    caps: [capabilities, (part, it, { decision, reach, level }) => (part === 'examples' ? { ...it, child: { ...it.child, level: other(level, it.child?.level) } }
      : { ...it, child: { capability: other(decision, it.child), act: other(decision, it.child), reach: other(reach, it.child), level: other(level, it.child) }[part]
        ?? (typeof it.child === 'boolean' ? !it.child : other({ control: ['own_work', 'deckhand'], confinement: ['none', 'read_only'], role: ['job', 'tab_agent'] }[part], it.child)) })],
    'caps handed on': [scope, (_, it, { reach }) => ({ ...it, child: other(reach, it.child) }), handedOn(load('caps'))],
    safety_dial: [safetyDial, (part, it, { level }) => ({ chosen: { ...it, level: other(level, it.level) }, grants: { ...it, answers: !it.answers }, granted: { ...it, with: other(['ask', 'granted'], it.with) } })[part]],
    authority: [authority, (_, it) => [...it.slice(0, -1), other(['refuse', 'ask', 'allow'], it.at(-1))]],
  };
  // (of these the proof reads as many as there are, and `tests/it/generated.rs` holds the file to the program)
  const by_chance = { caps: ['examples'], authority: ['examples', 'users'] };
  const [done, missed] = [[], []];
  for (const [file, [prove, changed, table = load(file)]] of Object.entries(files)) {
    // (`limits` says how the answers were found, for the core's own test)
    for (const part of Object.keys(table).filter((it) => it !== 'limits')) {
      const all = table[part];
      const tries = { emptied: Array.isArray(all) ? [] : {} };
      if (Array.isArray(all)) {
        const at = all.findIndex((it, i) => i >= all.length >> 1 && it.child !== null);
        tries['with one answer changed'] = all.with(at, changed(part, all[at], table.scales));
        if (!by_chance[file]?.includes(part)) tries['one entry short'] = all.toSpliced(at, 1);
      }
      for (const [how, it] of Object.entries(tries)) {
        const name = `${file}: ${part} ${how}`;
        try {
          await prove({ ...table, [part]: it });
          missed.push(name);
        } catch (why) {
          // (without its words a proof doesn't get far enough to say what is wrong)
          if (how !== 'emptied' && !/^(authority|capabilities|scope|safety-dial): /.test(why.message)) throw why;
          done.push({ kind: 'caught', name });
        }
      }
    }
  }
  if (missed.length > 0) throw new Error(`files-changed: nothing noticed ${missed.join('; ')}`);
  return done;
}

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
