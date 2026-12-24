/**
 * What the proofs of the Rust core share: the tables that `deckhand-gen` writes, and four ways to ask Z3.
 *
 * A proof says that its opposite is impossible (`never`). Beside each stands a case that is possible (`sometimes`),
 * so that a proof can't pass by asking for nothing, and the same proof with one rule left out (`caught`), which must
 * find a counterexample. `agrees` holds the model of a proof to answers of the program itself.
 */

import fs from 'node:fs';
import { fileURLToPath } from 'node:url';

import { init } from 'z3-solver';

const TIMEOUT_MS = 10_000;
let started; // Z3 itself, once for all proofs

export function load(name) {
  return JSON.parse(fs.readFileSync(fileURLToPath(new URL(`../../../schema/smt/${name}.json`, import.meta.url)), 'utf8'));
}

export async function prover(suite) {
  started ??= init();
  const { Context } = await started;
  const z3 = new Context(suite.replaceAll('-', '_'));
  const done = [];

  async function ask(kind, name, wanted, assertions) {
    const solver = new z3.Solver();
    solver.set('timeout', TIMEOUT_MS);
    solver.add(...assertions);
    const found = await solver.check();
    if (found !== wanted) {
      const why = found === 'sat' ? `, for example\n${solver.model().toString()}` : '';
      throw new Error(`${suite}: ${kind} "${name}": it is ${found}${why}`);
    }
    done.push({ kind, name });
  }

  return {
    ...z3,
    done,
    never: (name, ...assertions) => ask('never', name, 'unsat', assertions),
    sometimes: (name, ...assertions) => ask('sometimes', name, 'sat', assertions),
    caught: (name, ...assertions) => ask('caught', name, 'sat', assertions),
    /** `pairs`: what the model says, and what the program said. */
    async agrees(name, pairs) {
      if (pairs.length === 0) throw new Error(`${suite}: no examples for "${name}"`);
      const differ = pairs.map(([model, program]) => z3.Not(z3.isBool(model) ? model.eq(z3.Bool.val(program)) : model.eq(program)));
      const solver = new z3.Solver();
      solver.set('timeout', TIMEOUT_MS);
      solver.add(z3.Or(...differ));
      const found = await solver.check();
      if (found !== 'unsat') {
        // One model tells of them all, since nothing in an example is open. (A solver for each, some thousands,
        // and Z3's threads end up waiting for each other for good.)
        const model = found === 'sat' ? solver.model() : null;
        const wrong = model ? [...differ.keys()].filter((i) => z3.isTrue(model.eval(differ[i]))) : [];
        throw new Error(`${suite}: agrees "${name}": it is ${found}, and the program says otherwise in ${wrong.length} of ${pairs.length}, first number ${wrong[0]}`);
      }
      done.push({ kind: 'agrees', name, examples: pairs.length });
    },
    /** The number of a word on its scale, least first. */
    on: (scales) => (scale, word) => {
      const at = scales[scale].indexOf(word);
      if (at < 0) throw new Error(`${suite}: no ${scale} is called ${word}`);
      return at;
    },
    /** A symbolic place on a scale, with what holds it there. */
    some: (scales) => (scale, name) => {
      const it = z3.Int.const(name);
      return [it, z3.And(it.ge(0), it.lt(scales[scale].length))];
    },
    min: (a, b) => z3.If(a.le(b), a, b),
    max: (a, b) => z3.If(a.ge(b), a, b),
  };
}
