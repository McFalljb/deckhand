/** What the presets set, and what choosing one over another does (docs/plans/rust-core-rewrite.md §3.13). */

import { load, prover } from './prover.mjs';

export async function safetyDial(table = load('safety_dial')) {
  const p = await prover('safety-dial');
  const { And, Or, Not, If, Int } = p;
  const on = p.on(table.scales);
  const some = p.some(table.scales);

  // The presets, as they are: for any two, any role and anything a preset sets.
  const level = Int.const('preset');
  const next = Int.const('next');
  const set = (preset) => Object.entries(preset.roles).flatMap(([role, own]) => [
    ...Object.entries(own.acts).map(([act, decision]) => [`${role} ${act}`, on('decision', decision)]),
    ...Object.entries(own.capabilities).map(([capability, decision]) => [`${role} ${capability}`, on('decision', decision)]),
    [`${role} control`, on('control', own.control)], [`${role} reach`, on('reach', own.reach)],
  ]).concat(Object.entries(preset.scripts.acts).map(([act, decision]) => [`scripts ${act}`, on('decision', decision)]));
  const presets = table.scales.level.map((name) => new Map(set(table.presets[name])));
  const keys = [...presets[0].keys()];
  if (presets.some((preset) => preset.size !== keys.length)) throw new Error('safety-dial: a preset leaves something open');
  const value = (which, key) => If(which.eq(0), Int.val(presets[0].get(key)), If(which.eq(1), Int.val(presets[1].get(key)), Int.val(presets[2].get(key))));
  const two = And(level.ge(0), next.lt(presets.length), level.lt(next));
  await p.never('a stricter preset never sets anything looser', two, Or(...keys.map((key) => value(level, key).gt(value(next, key)))));
  await p.sometimes('and sets something stricter, each time', level.eq(0), next.eq(1), Or(...keys.map((key) => value(level, key).lt(value(next, key)))));
  await p.sometimes('from Balanced to Free as well', level.eq(1), next.eq(2), Or(...keys.map((key) => value(level, key).lt(value(next, key)))));

  // One after another, each for one role or for all of them. `off`: the role that was named is forgotten.
  const ROLES = Object.keys(table.presets.free.roles);
  const WHOSE = [...ROLES, 'scripts', 'level'];
  const everybody = Int.val(-1);
  const chosen = (before, preset, role, off = '') => Object.fromEntries(WHOSE.map((whose, n) => [
    whose, If(Or(role.eq(everybody), n < ROLES.length && off !== 'role' ? role.eq(n) : off === 'role'), preset, before[whose]),
  ]));
  const levelOf = (name) => Int.val(on('level', name));
  const same_for_all = (it) => Object.fromEntries(WHOSE.map((whose) => [whose, it]));
  const levels = table.scales.level.length;
  if (new Set(table.chosen.map(({ before, chosen }) => [before, chosen.preset, chosen.role].join())).size !== levels * levels * (ROLES.length + 1)) throw new Error('safety-dial: not every choice of a preset is an example');
  await p.agrees('a preset is chosen as the program does it', table.chosen.flatMap((example) => {
    const role = 'role' in example.chosen ? Int.val(ROLES.indexOf(example.chosen.role)) : everybody;
    const made = chosen(same_for_all(levelOf(example.before)), levelOf(example.chosen.preset), role);
    return WHOSE.map((whose) => [made[whose], on('level', example.roles[whose] ?? example[whose])]);
  }));
  const each = Object.fromEntries(WHOSE.map((whose) => [whose, some('level', `before_${whose}`)]));
  const before = Object.fromEntries(WHOSE.map((whose) => [whose, each[whose][0]]));
  const [preset, there] = some('level', 'chosen');
  const role = Int.const('chosen_role');
  const any = And(there, ...WHOSE.map((whose) => each[whose][1]), role.ge(-1), role.lt(ROLES.length));
  const others = (off) => Or(...WHOSE.map((whose, n) => And(Not(role.eq(n)), Not(chosen(before, preset, role, off)[whose].eq(before[whose])))));
  await p.never('a preset for one role sets nothing of another, of scripts or of the level', any, role.ge(0), others());
  await p.caught('a preset for one role sets nothing of another, if the role were forgotten', any, role.ge(0), others('role'));
  await p.never('a preset for all of them leaves nothing as it was', any, role.eq(everybody), Or(...WHOSE.map((whose) => Not(chosen(before, preset, role)[whose].eq(preset)))));

  return p.done;
}
