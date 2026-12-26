/**
 * What v1's level and dials become, and what the presets set (docs/plans/rust-core-rewrite.md §3.13). The model is
 * `Settings` of `crates/deckhand-protocol/src/authority/v1.rs`, and every combination of the four is an example, each
 * with some table of confirmations.
 */

import { load, prover } from './prover.mjs';

/** The acts that a level or dial decides. */
const DIALLED = ['write_note', 'curate_notes', 'write_skill', 'customise', 'message_agent'];
/** The others follow v1's table of confirmations, each its own class. */
const CONFIRMED = {
  close_tab: 'tab_close', restart_agent: 'session_restart', change_settings: 'settings_write', quit: 'app_quit', delete: 'delete', write_files: 'fs_write', open_link: 'open_link',
  write_library: 'library_write',
};
const ACTS = [...DIALLED, ...Object.keys(CONFIRMED)];
/**
 * v1's callers, by what they are now. Only Atlas could change notes, as a change of the library. What v1 had set for scripts
 * about files decided nothing, and only the mail of a tab's agent waited on Strict.
 */
const CALLERS = { atlas: 'control', tab_agent: 'panel', script: 'script' };
const DIALS = ['level', 'mods', 'memory', 'skills'];

export async function safetyDial(table = load('safety_dial')) {
  const p = await prover('safety-dial');
  const { And, Or, Not, If, Int } = p;
  const on = p.on(table.scales);
  const some = p.some(table.scales);
  const [deny, ask, allow] = ['deny', 'ask', 'allow'].map((word) => Int.val(on('decision', word)));
  const [strict, free] = [on('level', 'strict'), on('level', 'free')];

  const now = (set, off = '') => (off === 'strictest' ? set.level : DIALS.map((dial) => set[dial]).reduce(p.min));
  const confirms = (mode) => If(mode.eq(on('mode', 'ask')), ask, allow);
  const decided = (set, caller, off) => ({
    ...Object.fromEntries(Object.entries(CONFIRMED).map(([act, kind]) => [act, caller === 'script' && act === 'write_files' ? allow : confirms(set.confirm[caller][kind])])),
    write_note: If(set.memory.eq(strict), deny, allow),
    curate_notes: caller === 'atlas' ? confirms(set.confirm.atlas.library_write) : If(set.memory.eq(strict), deny, allow),
    write_skill: If(set.skills.eq(strict), deny, allow),
    customise: If(set.skills.eq(free), allow, ask),
    message_agent: caller === 'tab_agent' ? If(now(set, off).eq(strict), ask, allow) : allow,
  });

  if (new Set(table.examples.map((example) => DIALS.map((dial) => example[dial]).join())).size !== table.scales.level.length ** DIALS.length) throw new Error('safety-dial: not every combination is an example');
  await p.agrees('the model decides as the program does', table.examples.flatMap((example) => {
    const set = Object.fromEntries(DIALS.map((dial) => [dial, Int.val(on('level', example[dial]))]));
    set.confirm = Object.fromEntries(Object.entries(CALLERS).map(([who, before]) => [who, Object.fromEntries(Object.entries(example.confirm[before]).map(([kind, mode]) => [kind, Int.val(on('mode', mode))]))]));
    return [[now(set), on('level', example.now)], ...Object.keys(CALLERS).flatMap((who) => {
      if (Object.keys(example[who]).length !== ACTS.length) throw new Error('safety-dial: there is an act that no proof knows');
      return ACTS.map((act) => [decided(set, who)[act], on('decision', example[who][act])]);
    })];
  }));

  const settings = (name) => {
    const all = DIALS.map((dial) => [dial, some('level', `${name}_${dial}`)]);
    const modes = Object.keys(CALLERS).flatMap((who) => Object.values(CONFIRMED).map((kind) => [who, kind, some('mode', `${name}_${who}_${kind}`)]));
    const confirm = Object.fromEntries(Object.keys(CALLERS).map((who) => [who, Object.fromEntries(modes.filter(([of]) => of === who).map(([, kind, [mode]]) => [kind, mode]))]));
    return { ...Object.fromEntries(all.map(([dial, [it]]) => [dial, it])), confirm, there: And(...all.map(([, [, bounds]]) => bounds), ...modes.map(([, , [, bounds]]) => bounds)) };
  };
  const [stricter, looser] = [settings('stricter'), settings('looser')];
  const world = And(stricter.there, looser.there);
  const kinds = Object.keys(CALLERS).flatMap((who) => Object.values(CONFIRMED).map((kind) => [who, kind]));
  const asksAsOften = (but) => And(...kinds.filter(([, kind]) => kind !== but).map(([who, kind]) => stricter.confirm[who][kind].le(looser.confirm[who][kind])));
  const below = (...dials) => And(asksAsOften(), ...dials.map((dial) => stricter[dial].le(looser[dial])));
  const more = (off) => Or(now(stricter, off).gt(now(looser, off)), ...Object.keys(CALLERS).flatMap((who) => ACTS.map((act) => decided(stricter, who, off)[act].gt(decided(looser, who, off)[act]))));
  await p.never('a stricter dial or confirmation never allows more', world, below(...DIALS), more());
  for (const kind of Object.values(CONFIRMED)) {
    await p.caught(`a stricter confirmation never allows more, if that of ${kind} were looser`, world, asksAsOften(kind), ...DIALS.map((dial) => stricter[dial].le(looser[dial])), more());
  }
  const same = (act) => Or(...Object.keys(CALLERS).map((who) => Not(decided(stricter, who)[act].eq(decided(looser, who)[act]))));
  for (const [act, kind] of Object.entries(CONFIRMED)) {
    await p.never(`only the confirmation of ${kind} decides about ${act}`, world, ...Object.keys(CALLERS).map((who) => stricter.confirm[who][kind].eq(looser.confirm[who][kind])), same(act));
  }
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
