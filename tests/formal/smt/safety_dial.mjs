/** What the presets set, what choosing one over another does, and when a saved grant answers for the user (docs/plans/rust-core-rewrite.md §3.13). */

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

  await grants(p, table);
  await pluginSwitches(p, table);
  return p.done;
}

/** A grant answers a question of the matrix's, and nothing else. `off`: the rule that a mistake would leave out. */
async function grants(p, table) {
  const { And, Or, Not, If, Int, Bool } = p;
  const [on, is] = [p.on(table.scales), p.on(table.grant)];
  const [some, any] = [p.some(table.scales), p.some(table.grant)];
  const { state, taken, place } = table.grant;
  if (new Set(table.grants.map(({ answers, ...it }) => JSON.stringify(it))).size !== state.length * taken.length * place.length * 8) throw new Error('safety-dial: not every grant is an example');
  const answers = (it, off = '') => {
    const its = (scale, word) => it[scale].eq(is(scale, word));
    return And(
      off === 'state' ? Not(its('taken', 'by_another')) : Or(And(its('state', 'active'), off === 'taken' ? true : Not(its('taken', 'by_another'))), And(its('state', 'used'), its('taken', 'by_this_request'))),
      off === 'account' ? true : it.same_account,
      Or(its('place', 'here'), off === 'place' && its('place', 'elsewhere'), And(its('place', 'anywhere'), off === 'default' ? true : Not(it.default_account))),
      off === 'item' ? true : it.names_it,
    );
  };
  const value = (it) => ({
    ...Object.fromEntries(['state', 'taken', 'place'].map((scale) => [scale, Int.val(is(scale, it[scale]))])),
    ...Object.fromEntries(['same_account', 'default_account', 'names_it'].map((fact) => [fact, Bool.val(it[fact])])),
  });
  await p.agrees('a grant answers as the program does it', table.grants.map((it) => [answers(value(it)), it.answers]));

  // What an agent hears, by the least that is set for the area and for the act. The words, from no to yes.
  const HEARS = ['refuse', 'ask', 'granted', 'allow'];
  const hears = (word) => HEARS.indexOf(word);
  const says = ({ role, level, area, act }, granted, off = '') => {
    const set = off === 'act' ? area : p.min(area, act);
    const asks = If(role.eq(on('role', 'job')), hears('refuse'), hears('ask'));
    const by_grant = And(granted, off === 'strict' ? true : Not(level.eq(on('level', 'strict'))));
    const question = If(by_grant, hears('granted'), asks);
    return If(set.eq(on('decision', 'deny')), off === 'deny' ? question : hears('refuse'), If(set.eq(on('decision', 'ask')), question, hears('allow')));
  };
  const { role, level, decision } = table.scales;
  if (new Set(table.granted.map((it) => [it.role, it.level, it.area, it.act].join())).size !== role.length * level.length * decision.length ** 2) throw new Error('safety-dial: not every setting is an example');
  await p.agrees('what an agent hears with a grant, and without', table.granted.flatMap((it) => {
    const set = { role: Int.val(on('role', it.role)), level: Int.val(on('level', it.level)), area: Int.val(on('decision', it.area)), act: Int.val(on('decision', it.act)) };
    return [[says(set, Bool.val(false)), hears(it.without)], [says(set, Bool.val(true)), hears(it.with)]];
  }));

  // For any grant, any setting and any agent: both together.
  const [facts, held] = [{}, []];
  for (const scale of ['state', 'taken', 'place']) { const [it, there] = any(scale, `grant_${scale}`); facts[scale] = it; held.push(there); }
  for (const fact of ['same_account', 'default_account', 'names_it']) facts[fact] = Bool.const(fact);
  const set = {};
  for (const [name, scale] of [['role', 'role'], ['level', 'level'], ['area', 'decision'], ['act', 'decision']]) { const [it, there] = some(scale, `set_${name}`); set[name] = it; held.push(there); }
  const world = And(...held);
  const with_it = (off) => says(set, answers(facts, off), off);
  const without = says(set, Bool.val(false));
  const denied = Or(set.area.eq(on('decision', 'deny')), set.act.eq(on('decision', 'deny')));
  const asked = And(Not(denied), Or(set.area.eq(on('decision', 'ask')), set.act.eq(on('decision', 'ask'))));
  const by_grant = (off) => with_it(off).eq(hears('granted'));
  const isnt = (scale, word) => Not(facts[scale].eq(is(scale, word)));
  /** What must never be, and the rule without which it would. */
  const RULES = [
    ['a grant never says yes where the user said no', denied, (off) => with_it(off).gt(hears('refuse')), ['deny', 'act']],
    ['a grant changes nothing but the answer to a question', Not(asked), (off) => Not(with_it(off).eq(without)), ['deny', 'act']],
    ['no grant answers on Strict', set.level.eq(on('level', 'strict')), by_grant, ['strict']],
    ['one that is paused, suspended, over or taken back answers nobody anew', isnt('state', 'active'), (off) => And(isnt('taken', 'by_this_request'), by_grant(off)), ['state']],
    ['one that was taken back or paused answers not even who had taken it', And(isnt('state', 'active'), isnt('state', 'used')), by_grant, ['state']],
    ['one for one time answers one request', facts.taken.eq(is('taken', 'by_another')), by_grant, ['taken']],
    ['a grant answers nobody of another account', Not(facts.same_account), by_grant, ['account']],
    ['a grant that names projects answers in no other', facts.place.eq(is('place', 'elsewhere')), by_grant, ['place']],
    ['the default account has a grant only within a project', And(facts.default_account, isnt('place', 'here')), by_grant, ['default', 'place']],
    ['a grant answers for nothing that it does not name', Not(facts.names_it), by_grant, ['item']],
  ];
  for (const [name, where, wrong, rules] of RULES) {
    await p.never(name, world, where, wrong(''));
    for (const off of rules) await p.caught(`${name}, without the rule for ${off}`, world, where, wrong(off));
  }
  await p.sometimes('a grant answers a question, on Balanced', world, set.level.eq(on('level', 'balanced')), asked, by_grant(''));
  await p.sometimes('and for a job, that nobody could be asked for', world, set.role.eq(on('role', 'job')), without.eq(hears('refuse')), by_grant(''));
  await p.sometimes('and until the end for the request that used it up', world, facts.state.eq(is('state', 'used')), by_grant(''));
}

/** Master-off and emergency pause dominate every safety-dial preset for plugin execution and auto-approval (crates/deckhand-core/src/plugins/{mod,versions,brakes}.rs). */
async function pluginSwitches(p, table) {
  const { And, Or, Not, Bool, Implies } = p;
  const on = p.on(table.scales);
  const some = p.some(table.scales);

  const [deskLevel, deskLevelBounds] = some('level', 'plugin_desk_level');
  const [agentLevel, agentLevelBounds] = some('level', 'plugin_agent_level');
  const [dial1, dial1Bounds] = some('level', 'plugin_dial_1');
  const [dial2, dial2Bounds] = some('level', 'plugin_dial_2');
  const masterOn = Bool.const('plugin_master_on');
  const paused = Bool.const('plugin_paused');
  const eligible = Bool.const('plugin_eligible');
  const verified = Bool.const('plugin_verified');
  const byAgent = Bool.const('plugin_by_agent');
  const noHold = Bool.const('plugin_no_hold');
  const hasRoom = Bool.const('plugin_has_room');
  const roEligible = Bool.const('plugin_ro_eligible');
  const hasExecOrService = Bool.const('plugin_has_exec_or_service');

  // Read-only auto-eligible capabilities ({Display, ReadState, Focus}) are disjoint from {Exec, Service}.
  const domain = And(
    deskLevelBounds,
    agentLevelBounds,
    dial1Bounds,
    dial2Bounds,
    Implies(roEligible, Not(hasExecOrService)),
  );

  // `plugins::current` (crates/deckhand-core/src/plugins/mod.rs): runs only when master is on and not paused.
  const runs = (off = '') => And(
    off === 'master_off' ? Bool.val(true) : masterOn,
    off === 'paused' ? Bool.val(true) : Not(paused),
    eligible,
    verified,
  );

  // `brakes::admits` (crates/deckhand-core/src/plugins/brakes.rs):
  // Strict => false; Balanced => read-only capabilities with no additions; Free => no Exec or Service capability.
  const admits = (level, off = '') => Or(
    And(level.eq(on('level', 'balanced')), roEligible),
    And(level.eq(on('level', 'free')), off === 'exec' ? Bool.val(true) : Not(hasExecOrService)),
  );

  // `versions::accepts` (crates/deckhand-core/src/plugins/versions.rs):
  // requires masterOn && !paused && agent && noHold && admits(agentLevel) && admits(deskLevel) && room.
  const autoApproves = (off = '') => And(
    off === 'master_off' ? Bool.val(true) : masterOn,
    off === 'paused' ? Bool.val(true) : Not(paused),
    byAgent,
    noHold,
    hasRoom,
    admits(deskLevel, off),
    admits(agentLevel, off),
  );

  // Master-off and emergency pause dominate every safety-dial preset (Strict, Balanced, Free).
  await p.never('master off or paused stops plugin execution on every preset', domain, Or(Not(masterOn), paused), runs());
  await p.caught('master off stops plugin execution, without checking master_on', domain, Not(masterOn), runs('master_off'));
  await p.caught('paused stops plugin execution, without checking paused', domain, paused, runs('paused'));

  await p.never('master off or paused blocks plugin auto-approval on every preset', domain, Or(Not(masterOn), paused), autoApproves());
  await p.caught('master off blocks plugin auto-approval, without checking master_on', domain, Not(masterOn), autoApproves('master_off'));
  await p.caught('paused blocks plugin auto-approval, without checking paused', domain, paused, autoApproves('paused'));

  // Exec/Service plugins never auto-approve on any preset (even Free), and Strict never auto-approves.
  await p.never('exec or service plugin never auto-approves on any preset', domain, hasExecOrService, autoApproves());
  await p.caught('exec or service plugin never auto-approves, without the exec guard', domain, hasExecOrService, autoApproves('exec'));
  await p.never('strict never auto-approves a plugin', domain, Or(deskLevel.eq(on('level', 'strict')), agentLevel.eq(on('level', 'strict'))), autoApproves());

  // Safety-dial monotonicity for plugin auto-approval admission: dial1 <= dial2 => (admits(dial1) => admits(dial2)).
  await p.never('a looser preset never auto-approves fewer plugins than a stricter one', domain, dial1.le(dial2), admits(dial1), Not(admits(dial2)));

  // Positive reachability witnesses so none of the safety theorems pass vacuously.
  await p.sometimes('an eligible verified plugin runs when plugins are on and not paused', domain, runs());
  await p.sometimes('a read-only agent plugin auto-approves on Balanced when plugins are on and not paused', domain, deskLevel.eq(on('level', 'balanced')), agentLevel.eq(on('level', 'balanced')), autoApproves());
  await p.sometimes('a non-exec agent plugin auto-approves on Free when plugins are on and not paused', domain, deskLevel.eq(on('level', 'free')), agentLevel.eq(on('level', 'free')), Not(roEligible), autoApproves());
}
