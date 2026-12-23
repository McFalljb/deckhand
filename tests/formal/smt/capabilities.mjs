/**
 * Whatever an agent starts gets at most what the agent has: on every axis, wherever the child works and whatever was
 * asked for it (docs/plans/rust-core-rewrite.md §3.13). The model is `AgentRights::child` of
 * `crates/deckhand-protocol/src/policy.rs`, held to it by examples.
 */

import { load, prover } from './prover.mjs';
import { carried } from './scope.mjs';

/** Two capabilities and two acts stand for all: each is narrowed by itself, and in the same way. */
const DECISIONS = ['one_capability', 'one_act', 'other_capability', 'other_act'];
const LEAST = ['level', 'control', 'reach', ...DECISIONS];

export async function capabilities(table = load('caps')) {
  const p = await prover('capabilities');
  const { And, Or, Not, If, Int, Bool, Implies } = p;
  const on = p.on(table.scales);
  const some = p.some(table.scales);
  const job = Int.val(on('role', 'job'));

  /** What `starting` makes of a parent. `off`: an axis on which the parent is forgotten. */
  function child(parent, there, asked, starting, off = '') {
    const both = (axis, narrow, a, b) => (off === axis ? b : narrow(a, b));
    const reach = carried(p, on, parent.reach, starting.place);
    const made = { role: off === 'role' ? Int.val(on('role', 'tab_agent')) : If(parent.role.eq(job), job, Int.val(on('role', 'tab_agent'))) };
    for (const axis of LEAST) made[axis] = both(axis, p.min, axis === 'reach' ? reach.to : parent[axis], there[axis]);
    made.confinement = both('confinement', p.max, parent.confinement, there.confinement);
    made.shell = off === 'shell' ? there.shell : And(parent.shell, there.shell);
    made.opens_tabs = And(off === 'opens_tabs' ? Bool.val(true) : parent.opens_tabs, Not(starting.beside));
    if (asked) {
      const narrowed = { ...made };
      for (const axis of LEAST) narrowed[axis] = If(asked.given, p.min(made[axis], asked[axis]), made[axis]);
      narrowed.confinement = If(asked.given, p.max(made.confinement, asked.confinement), made.confinement);
      for (const flag of ['shell', 'opens_tabs']) narrowed[flag] = And(made[flag], Implies(asked.given, asked[flag]));
      Object.assign(made, narrowed);
    }
    return { ...made, may: off === 'place' ? Bool.val(true) : reach.may };
  }
  const within = (a, b) => And(...LEAST.map((axis) => a[axis].le(b[axis])), a.confinement.ge(b.confinement), Implies(a.shell, b.shell), Implies(a.opens_tabs, b.opens_tabs), Implies(b.role.eq(job), a.role.eq(job)));

  // ----------------------------------------------------------------------------------------- the model is the program
  const read = (json) => {
    if (json === null) return null;
    const words = Object.fromEntries(['role', 'level', 'control', 'reach', 'confinement'].map((scale) => [scale, Int.val(on(scale, json[scale]))]));
    const decisions = [...json.one, ...json.other].map((word, i) => [DECISIONS[i], Int.val(on('decision', word))]);
    return { ...words, ...Object.fromEntries(decisions), shell: Bool.val(json.shell), opens_tabs: Bool.val(json.opens_tabs), given: Bool.val(true) };
  };
  await p.agrees('the model makes the child that the program makes', table.examples.map((example) => {
    const made = child(read(example.parent), read(example.there), read(example.asked), { place: Int.val(on('reach', example.place)), beside: Bool.val(example.beside) });
    if (example.child === null) return [made.may, false];
    const found = read(example.child);
    const same = ['role', 'confinement', ...LEAST].map((axis) => made[axis].eq(found[axis]));
    return [And(made.may, ...same, made.shell.eq(found.shell), made.opens_tabs.eq(found.opens_tabs)), true];
  }));

  // -------------------------------------------------------------------------- for all rights, settings and requests
  function rights(name) {
    const all = [...['role', 'level', 'control', 'reach', 'confinement'].map((scale) => [scale, scale]), ...DECISIONS.map((which) => [which, 'decision'])].map(([key, scale]) => [key, some(scale, `${name}_${key}`)]);
    const flags = Object.fromEntries(['shell', 'opens_tabs', 'given'].map((flag) => [flag, Bool.const(`${name}_${flag}`)]));
    return { ...Object.fromEntries(all.map(([key, [it]]) => [key, it])), ...flags, there: And(...all.map(([, [, bounds]]) => bounds)) };
  }
  const starting = (name) => {
    const [place, bounds] = some('reach', `${name}_place`);
    return { place, beside: Bool.const(`${name}_beside`), there: bounds };
  };
  const [parent, there, asked] = ['parent', 'there', 'asked'].map(rights);
  const start = starting('start');
  const world = And(parent.there, there.there, asked.there, start.there);
  const made = (off) => child(parent, there, asked, start, off);
  const one = made();

  await p.never('a child has at most what its parent has', world, one.may, Not(within(one, parent)));
  for (const axis of [...LEAST, 'confinement', 'shell', 'opens_tabs', 'role']) {
    const wrong = made(axis);
    await p.caught(`a child has at most what its parent has, if its ${axis} came from the settings alone`, world, wrong.may, Not(within(wrong, parent)));
  }
  await p.never('a confined agent starts only confined ones', world, one.may, parent.confinement.gt(on('confinement', 'none')), one.confinement.eq(on('confinement', 'none')));
  await p.never('a child has at most what the settings give where it works', world, one.may, Or(...LEAST.map((axis) => one[axis].gt(there[axis])), one.confinement.lt(there.confinement)));
  await p.never('a child has at most what was asked for it', world, one.may, asked.given, Or(...LEAST.map((axis) => one[axis].gt(asked[axis])), one.confinement.lt(asked.confinement)));
  await p.never('nobody starts an agent farther than they reach', world, one.may, start.place.gt(parent.reach));
  await p.caught('nobody starts an agent farther than they reach, if nobody looked', world, made('place').may, start.place.gt(parent.reach));

  const [thereToo, askedToo] = ['there_too', 'asked_too'].map(rights);
  const again = starting('again');
  const two = child(one, thereToo, askedToo, again);
  await p.never('nor does a child of a child, and so on', world, thereToo.there, askedToo.there, again.there, one.may, two.may, Not(within(two, parent)));
  await p.sometimes('a child can have all that its parent has, in its own tab but for opening more', world, one.may, within(one, parent), ...LEAST.map((axis) => one[axis].eq(parent[axis])), parent.shell, one.shell, parent.level.eq(on('level', 'free')));

  return p.done;
}
