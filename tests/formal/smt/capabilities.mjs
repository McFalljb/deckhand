/**
 * Whatever an agent starts gets at most what the agent has: on every axis, wherever the child works and whatever was
 * asked for it (docs/plans/rust-core-rewrite.md §3.13). So does an agent that acts on another machine, and whoever it starts there. The model is
 * `AgentRights::child` and `AgentRights::visiting` of `crates/deckhand-protocol/src/policy.rs`. It is held to every value that
 * each limit can have, as `decide` shows it, and to examples that mix the limits.
 */

import { load, prover } from './prover.mjs';
import { carried } from './scope.mjs';

/** Two capabilities and two acts stand for all: each is narrowed by itself, and in the same way. */
const DECISIONS = ['one_capability', 'one_act', 'other_capability', 'other_act'];
const LEAST = ['level', 'control', 'reach', ...DECISIONS];
/** The limits that are looked at value by value, each with its scale, and what they are called here. */
const WHOLE = { level: ['level', 'level'], control: ['control', 'control'], reach: ['reach', 'reach'], capability: ['decision', 'one_capability'], act: ['decision', 'one_act'], confinement: ['confinement', 'confinement'], shell: [null, 'shell'] };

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
    const made = { role: If(Or(starting.for_job, off === 'role' ? Bool.val(false) : parent.role.eq(job)), job, Int.val(on('role', 'tab_agent'))) };
    for (const axis of LEAST) made[axis] = both(axis, p.min, axis === 'reach' ? reach.to : parent[axis], there[axis]);
    made.confinement = both('confinement', p.max, parent.confinement, there.confinement);
    made.shell = off === 'shell' ? there.shell : And(parent.shell, there.shell);
    made.opens_tabs = And(off === 'opens_tabs' ? Bool.val(true) : parent.opens_tabs, Not(starting.beside));
    if (asked) {
      const narrowed = { ...made };
      for (const axis of LEAST) narrowed[axis] = If(asked.given, p.min(made[axis], asked[axis]), made[axis]);
      narrowed.confinement = If(asked.given, p.max(made.confinement, asked.confinement), made.confinement);
      narrowed.shell = And(made.shell, Implies(asked.given, asked.shell));
      Object.assign(made, narrowed);
    }
    return { ...made, may: off === 'place' ? Bool.val(true) : reach.may };
  }
  /** What an agent may do on another machine with these settings. It is in no project there, so it has to reach all of them. */
  function visitor(home, there, off = '') {
    const { may, to } = carried(p, on, home.reach, Int.val(on('reach', 'paired_machines')), off);
    const made = { ...home };
    for (const axis of LEAST) made[axis] = off === axis ? there[axis] : p.min(axis === 'reach' ? to : home[axis], there[axis]);
    return { ...made, may: And(may, off === 'nowhere' ? Bool.val(true) : there.reach.ge(on('reach', 'all_local'))) };
  }
  /** Whoever a visitor starts is here already, and from a visitor everything here is as far. `home`: what it has at home is what counts, as if nobody had looked at what it may here. */
  function visitors(home, there, within, asked, starting, off = '') {
    const [from, place] = off === 'home' ? [home, 'paired_machines'] : [visitor(home, there), 'all_local'];
    const made = child(from, within, off === 'asked' ? null : asked, { ...starting, place: Int.val(on('reach', place)) });
    return { ...made, may: And(visitor(home, there).may, made.may) };
  }
  const within = (a, b) => And(...LEAST.map((axis) => a[axis].le(b[axis])), a.confinement.ge(b.confinement), Implies(a.shell, b.shell), Implies(a.opens_tabs, b.opens_tabs), Implies(b.role.eq(job), a.role.eq(job)));

  // ----------------------------------------------------------------------------------------- the model is the program
  const read = (json) => {
    if (json === null) return null;
    const words = Object.fromEntries(['role', 'level', 'control', 'reach', 'confinement'].filter((scale) => scale in json).map((scale) => [scale, Int.val(on(scale, json[scale]))]));
    const decisions = [...json.one, ...json.other].map((word, i) => [DECISIONS[i], Int.val(on('decision', word))]);
    return { ...words, ...Object.fromEntries(decisions), shell: Bool.val(json.shell), opens_tabs: Bool.val(json.opens_tabs ?? true), given: Bool.val(true) };
  };
  const alike = (made, json) => {
    if (json === null) return [made.may, false];
    const found = read(json);
    const same = ['role', 'confinement', ...LEAST].map((axis) => made[axis].eq(found[axis]));
    return [And(made.may, ...same, made.shell.eq(found.shell), made.opens_tabs.eq(found.opens_tabs)), true];
  };
  await p.agrees('the model makes the child that the program makes', table.examples.map((example) => alike(
    child(read(example.parent), read(example.there), read(example.asked), { place: Int.val(on('reach', example.place)), beside: Bool.val(example.beside), for_job: Bool.val(example.for_job) }), example.child)));
  await p.agrees('the model makes the visitor that the program makes', table.examples.map((example) => alike(visitor(read(example.parent), read(example.there)), example.visitor)));
  await p.agrees('the model makes the child of a visitor that the program makes', table.examples.map((example) => alike(
    visitors(read(example.parent), read(example.there), read(example.within), read(example.asked), { beside: Bool.val(example.beside), for_job: Bool.val(example.for_job) }), example.visitors)));

  // Each limit by itself, where all else is open: every value that the parent, the settings and the request can have.
  const open = read({ role: 'tab_agent', level: 'free', control: 'deckhand', reach: 'paired_machines', confinement: 'none', one: ['allow', 'allow'], other: ['allow', 'allow'], shell: true, opens_tabs: true });
  const here = Int.val(on('reach', 'own_session'));
  const whole = async (limit, size, pairs) => {
    if (new Set(table[limit].map(({ child: _, ...given }) => JSON.stringify(given))).size !== size) throw new Error(`capabilities: not every value of ${limit} is there`);
    await p.agrees(`the model limits ${limit} as the program does, whatever is given`, table[limit].map(pairs));
  };
  for (const [limit, [scale, key]] of Object.entries(WHOLE)) {
    const value = (word) => (scale === null ? Bool.val(word) : Int.val(on(scale, word)));
    // (nobody can tell one whose confinement isn't known from one that only reads)
    const shown = (it) => (limit === 'confinement' ? p.min(it, Int.val(on('confinement', 'read_only'))) : it);
    const values = scale === null ? 2 : table.scales[scale].length;
    await whole(limit, values * values * (values + 1) * (limit === 'reach' ? values : 1), (it) => {
      const [parent, there] = [it.parent, it.there].map((word) => ({ ...open, [key]: value(word) }));
      const asked = it.asked === null ? null : { ...open, [key]: value(it.asked) };
      const made = child(parent, there, asked, { place: Int.val(on('reach', it.place)), beside: Bool.val(false), for_job: Bool.val(false) });
      return it.child === null ? [made.may, false] : [And(made.may, shown(made[key]).eq(value(it.child))), true];
    });
  }
  await whole('opens_tabs', 4, (it) => [child({ ...open, opens_tabs: Bool.val(it.parent) }, open, null, { place: here, beside: Bool.val(it.beside), for_job: Bool.val(false) }).opens_tabs, it.child]);
  await whole('role', 2 * table.scales.role.length, (it) => [child({ ...open, role: Int.val(on('role', it.parent)) }, open, null, { place: here, beside: Bool.val(false), for_job: Bool.val(it.for_job) }).role, on('role', it.child)]);

  // -------------------------------------------------------------------------- for all rights, settings and requests
  function rights(name) {
    const all = [...['role', 'level', 'control', 'reach', 'confinement'].map((scale) => [scale, scale]), ...DECISIONS.map((which) => [which, 'decision'])].map(([key, scale]) => [key, some(scale, `${name}_${key}`)]);
    const flags = Object.fromEntries(['shell', 'opens_tabs', 'given'].map((flag) => [flag, Bool.const(`${name}_${flag}`)]));
    return { ...Object.fromEntries(all.map(([key, [it]]) => [key, it])), ...flags, there: And(...all.map(([, [, bounds]]) => bounds)) };
  }
  const starting = (name) => {
    const [place, bounds] = some('reach', `${name}_place`);
    return { place, beside: Bool.const(`${name}_beside`), for_job: Bool.const(`${name}_for_job`), there: bounds };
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
  const next = (off) => child(one, thereToo, askedToo, again, off);
  const two = next();
  await p.never('nor does a child of a child, and so on', world, thereToo.there, askedToo.there, again.there, one.may, two.may, Not(within(two, parent)));

  const alone = (it) => And(start.for_job, Not(it.role.eq(job)));
  await p.never('an agent for a job has nobody to ask, whoever starts it, and neither do those it starts', world, thereToo.there, askedToo.there, again.there, Or(And(one.may, alone(one)), And(one.may, two.may, alone(two))));
  await p.caught('those it starts have nobody to ask, if only the first were looked at', world, thereToo.there, askedToo.there, again.there, one.may, next('role').may, alone(next('role')));

  const visits = (off) => visitor(parent, there, off);
  await p.never('on another machine an agent has at most what it has at home', world, visits().may, Not(within(visits(), parent)));
  await p.never('and at most what that machine gives', world, visits().may, Or(...LEAST.map((axis) => visits()[axis].gt(there[axis]))));
  // (Not its reach: only who has the widest gets there at all. That one is about going on from there, below.)
  for (const axis of LEAST.filter((it) => it !== 'reach')) {
    await p.caught(`on another machine an agent has at most what it has at home, if its ${axis} came from there alone`, world, visits(axis).may, Not(within(visits(axis), parent)));
  }
  await p.never('and may nothing where it gets to no project', world, visits().may, visits().reach.lt(on('reach', 'all_local')));
  await p.caught('and may nothing where it gets to no project, if nobody looked', world, visits('nowhere').may, visits('nowhere').reach.lt(on('reach', 'all_local')));
  const onward = (off) => And(visits(off).may, visits(off).reach.eq(on('reach', 'paired_machines')));
  await p.never('it goes no farther from there', world, onward());
  await p.caught('it goes no farther from there, if pairings were handed on', world, onward('pairings'));
  await p.caught('it goes no farther from there, if its reach came from there alone', world, onward('reach'));

  // Whoever a visitor starts, and whoever that one starts. (What any of them has is made anew from what is set at that moment, and from what the
  // visitor's own machine says then: so each of these can be anything, whatever it was before. That it is made anew, the core's tests see.)
  // Each of the two works where something of its own is set, and something of its own was asked for it.
  const thereLast = rights('there_last');
  const guests = (off) => {
    const first = visitors(parent, there, thereToo, asked, start, off);
    return [first, { ...child(first, thereLast, askedToo, again, off), first: first.may }];
  };
  const all = And(world, thereToo.there, askedToo.there, thereLast.there, again.there);
  const more = (it) => Or(Not(within(it, parent)), ...LEAST.map((axis) => it[axis].gt(there[axis])), it.reach.eq(on('reach', 'paired_machines')));
  // What holds an agent back: the settings where it works, or what whoever started it asked for.
  const exceeds = (it, less) => Or(...LEAST.map((axis) => it[axis].gt(less[axis])), it.confinement.lt(less.confinement), And(it.shell, Not(less.shell)));
  const beyond = (it, less) => And(less.given, exceeds(it, less));
  const [first, second] = guests();
  await p.never('whoever a visitor starts has at most what the visitor has at home and may here, and gets to no third machine', all, first.may, more(first));
  await p.never('and so has whoever that one starts', all, first.may, second.may, more(second));
  await p.never('whoever a visitor starts has at most what is set where it works, and what the visitor asked for', all, first.may, Or(exceeds(first, thereToo), beyond(first, asked)));
  await p.never('and so has whoever that one starts, by its own settings and by what was asked for either', all, first.may, second.may, Or(exceeds(second, thereLast), exceeds(second, thereToo), beyond(second, asked), beyond(second, askedToo)));
  for (const [nth, it] of guests('asked').entries()) await p.caught(`the ${['child', 'grandchild'][nth]} of a visitor has at most what was asked for the first, if nobody kept that`, all, it.first ?? it.may, it.may, beyond(it, asked));
  for (const [nth, it] of guests('home').entries()) await p.caught(`the ${['child', 'grandchild'][nth]} of a visitor has at most what the visitor may here, if it came from what that one has at home`, all, it.first ?? it.may, it.may, more(it));
  await p.sometimes('whoever a visitor starts can have all that the visitor may here', all, first.may, ...LEAST.map((axis) => And(first[axis].eq(there[axis]), Or(axis === 'reach', first[axis].eq(parent[axis])))));

  await p.sometimes('a child can have all that its parent has, in its own tab but for opening more', world, one.may, within(one, parent), ...LEAST.map((axis) => one[axis].eq(parent[axis])), parent.shell, one.shell, parent.level.eq(on('level', 'free')));

  return p.done;
}
