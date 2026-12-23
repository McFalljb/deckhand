/**
 * What v1's level and dials become, and what the presets set (docs/plans/rust-core-rewrite.md §3.13). The model is
 * `Settings` of `crates/deckhand-protocol/src/authority/v1.rs`, and every combination of the four is an example.
 */

import { load, prover } from './prover.mjs';

/** The acts that a level or dial decides. The others follow v1's table of confirmations. */
const DIALLED = ['write_note', 'write_skill', 'customise', 'message_agent'];
const DIALS = ['level', 'mods', 'memory', 'skills'];

export async function safetyDial(table = load('safety_dial')) {
  const p = await prover('safety-dial');
  const { And, Or, Not, If, Int } = p;
  const on = p.on(table.scales);
  const some = p.some(table.scales);
  const [deny, ask, allow] = ['deny', 'ask', 'allow'].map((word) => Int.val(on('decision', word)));
  const [strict, free] = [on('level', 'strict'), on('level', 'free')];

  const now = (set, off = '') => (off === 'strictest' ? set.level : DIALS.map((dial) => set[dial]).reduce(p.min));
  const decided = (set, off) => ({
    write_note: If(set.memory.eq(strict), deny, allow),
    write_skill: If(set.skills.eq(strict), deny, allow),
    customise: If(set.skills.eq(free), allow, ask),
    message_agent: If(now(set, off).eq(strict), ask, allow),
  });

  if (table.examples.length !== table.scales.level.length ** DIALS.length) throw new Error('safety-dial: not every combination is an example');
  await p.agrees('the model decides as the program does', table.examples.flatMap((example) => {
    const set = Object.fromEntries(DIALS.map((dial) => [dial, Int.val(on('level', example[dial]))]));
    return [[now(set), on('level', example.now)], ...['atlas', 'tab_agent'].flatMap((who) => DIALLED.map((act) => [decided(set)[act], on('decision', example[who][act])]))];
  }));

  const settings = (name) => {
    const all = DIALS.map((dial) => [dial, some('level', `${name}_${dial}`)]);
    return { ...Object.fromEntries(all.map(([dial, [it]]) => [dial, it])), there: And(...all.map(([, [, bounds]]) => bounds)) };
  };
  const [stricter, looser] = [settings('stricter'), settings('looser')];
  const world = And(stricter.there, looser.there);
  const below = (...dials) => And(...dials.map((dial) => stricter[dial].le(looser[dial])));
  const more = (off) => Or(now(stricter, off).gt(now(looser, off)), ...DIALLED.map((act) => decided(stricter, off)[act].gt(decided(looser, off)[act])));
  await p.never('a stricter dial never allows more', world, below(...DIALS), more());
  for (const dial of DIALS) {
    await p.caught(`a stricter dial never allows more, if ${dial} were looser`, world, below(...DIALS.filter((other) => other !== dial)), more());
  }
  await p.never('one dial on Strict is Strict for every rule of the level', world, Or(...DIALS.map((dial) => looser[dial].eq(strict))), Not(now(looser).eq(strict)));
  await p.caught('one dial on Strict, if only the level counted', world, Or(...DIALS.map((dial) => looser[dial].eq(strict))), Not(now(looser, 'strictest').eq(strict)));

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

  return p.done;
}
