/**
 * Who may do what, over the authority table itself (`schema/smt/authority.json`).
 *
 * The model below is `decide` of `crates/deckhand-protocol/src/authority/mod.rs`, for agents and for the user. It is
 * held to the program by examples of its answers, and by the most that each caller gets for each command. What is
 * proved holds for every command, every setting and every target.
 */

import { load, prover } from './prover.mjs';

/** docs/plans/rust-core-rewrite.md §3.13, 1, with §3.11 and D10: written out here, and not taken from the table. */
const TRUST_ROOT = [
  'policy.set', 'token.copy_control', 'update.install', 'update.set_check', 'web.set_access', 'web.set_listen', 'web.pair', 'web.revoke',
  'machine.set_enabled', 'machine.set_reachable', 'machine.pair', 'machine.update', 'machine.repair',
  'agent.account.add', 'agent.account.set_default', 'agent.install', 'agent.extension', 'agent.rule_approve',
  'service.save', 'plugin.approve',
];
/** Of these, the ones that the window of a paired machine may do too. */
const FROM_A_PAIRED_WINDOW = ['service.save', 'plugin.approve'];

const FACTS = {
  itself: [], deckhand: [], shared: [], job: [],
  thing: ['started', 'taken_over'],
  library_item: ['granted'],
  agent: ['started', 'taken_over', 'muted', 'other_account', 'atlas'],
  new_agent: ['beside'],
  job_text: ['beyond_author'],
  app: ['listed'],
  setting: ['guarded', 'window'],
  extent: ['wide'],
};
const REFUSE = 0;
const ASK = 1;
const ALLOW = 2;
const ANSWERS = { refuse: REFUSE, ask: ASK, allow: ALLOW };

export async function authority(table = load('authority')) {
  const p = await prover('authority');
  const { And, Or, Not, If, Int, Bool, Implies } = p;
  const on = p.on(table.scales);
  const some = p.some(table.scales);
  const yes = Bool.val(true);
  const no = Bool.val(false);
  const commands = Object.entries(table.commands);

  // -------------------------------------------------------------------------------------------------- the trust root
  const the = Int.const('command');
  const is = (names) => Or(no, ...names.map((name) => the.eq(commands.findIndex(([command]) => command === name))));
  const where = (test) => is(commands.filter(([, row]) => test(row)).map(([name]) => name));
  const named = is(TRUST_ROOT);
  if (TRUST_ROOT.some((name) => !(name in table.commands))) throw new Error('authority: a command of the trust root is gone');
  await p.never('the trust root is what the plan says, no more and no less', And(the.ge(0), the.lt(commands.length)), Not(named.eq(where((row) => row.trust_root))));
  const gets = (who) => where((row) => row.most[who]?.some((most) => most !== 'refuse'));
  const others = ['browser', 'atlas', 'tab_agent', 'job', 'script', 'plugin', 'sandboxed', 'content', 'nobody'];
  await p.never('nobody but the user at a window gets anything of the trust root', named, Or(...others.map(gets)));
  await p.never('another machine gets two things of it', named, gets('elsewhere'), Not(is(FROM_A_PAIRED_WINDOW)));
  await p.never('no row of it opens it to a browser, an agent, a script or a plugin', named,
    where((row) => row.users.includes('browser') || row.agents !== 'never' || row.scripts || row.plugins !== 'never'));
  await p.sometimes('the user at the window gets all of it', named, gets('here'));
  await p.never('what is in a sandbox, what a page or program shows, and strangers get nothing at all', Or(gets('sandboxed'), gets('content'), gets('nobody')));
  await p.never('a browser and another machine get nothing that the window here does not', Or(gets('browser'), gets('elsewhere')), Not(gets('here')));

  // ------------------------------------------------------------------------------------------------------ the model
  /** `off`: a rule that is left out, to see that a proof notices. */
  function agent(row, r, t, off = '') {
    if (row.agents === 'never') return Int.val(REFUSE);
    const far = t.at.eq(on('reach', 'paired_machines'));
    if (row.agents === 'itself') return If(far, Int.val(REFUSE), Int.val(ALLOW));
    const fact = (name) => (FACTS[row.about].includes(name) ? t[name] : no);
    const when = (rule, holds) => (off === rule ? no : holds);
    const act = (...names) => (names.includes(row.act) ? yes : no);
    const job = r.role.eq(on('role', 'job'));
    const free = r.level.eq(on('level', 'free'));
    const strict = r.level.eq(on('level', 'strict'));

    const fits = { none: yes,
      programs: And(r.shell, Or(r.confinement.eq(on('confinement', 'none')), And(fact('listed'), r.confinement.le(on('confinement', 'sandboxed'))))),
      files: Or(r.confinement.eq(on('confinement', 'none')), And(r.confinement.eq(on('confinement', 'sandboxed')), t.at.eq(on('reach', 'own_session')))),
    }[row.effect];
    const whatever = [
      And(row.local_only ? yes : no, far),
      when('settings', Or(fact('guarded'), fact('window'))),
      fact('other_account'),
      And(fact('muted'), act('message_agent')),
      when('taken_over', And(fact('taken_over'), act('close_tab'))),
      when('jobs', And(job, Or(row.about === 'job' || row.about === 'job_text' ? yes : no, And(act('delete'), Not(t.harmless)), row.asks === 'always' ? yes : no))),
      when('confined', Not(fits)),
      And(fact('beside'), Not(r.opens_tabs)),
      when('atlas', And(fact('atlas'), act('message_agent'), strict)),
    ];

    const canBeHarmless = act('close_tab', 'delete', 'write_files', 'write_library', 'open_link');
    const ownAgent = And(row.about === 'agent' ? yes : no, fact('started'), act('close_tab', 'message_agent'));
    const acts = And(row.act === null ? no : yes, Not(ownAgent), Not(And(t.harmless, canBeHarmless)));
    const denied = Or(r.capability.eq(on('decision', 'deny')), And(acts, r.act.eq(on('decision', 'deny'))));
    const lasting = when('lasting', And(Or(row.asks === 'unless_free' ? yes : no, fact('beyond_author')), Not(free)));
    const asks = Or(lasting, r.capability.eq(on('decision', 'ask')), And(acts, r.act.eq(on('decision', 'ask'))));
    const granted = And(fact('granted'), Not(strict));
    const unattended = when('unattended', And(job, asks, Not(granted)));

    const base = If(fact('started'), Int.val(on('control', row.agents.started)), Int.val(on('control', row.agents.control)));
    const others = And(row.about === 'thing' || row.about === 'app' ? yes : no, t.at.gt(on('reach', 'own_session')));
    const takes = If(others, p.max(base, Int.val(on('control', 'workspace'))), base);
    const reach = { itself: 'near', library_item: 'near', deckhand: 'all', setting: 'all', extent: 'all' }[row.about];
    const at = { near: If(far, t.at, Int.val(0)), all: p.max(t.at, Int.val(on('reach', 'all_local'))) }[reach] ?? t.at;

    const refused = Or(...whatever, off === 'grant' ? And(denied, Not(granted)) : denied, unattended, takes.gt(r.control), at.gt(r.reach));
    const answered = off === 'grant' ? granted : And(asks, granted);
    return If(refused, Int.val(REFUSE), If(row.asks === 'always' ? yes : no, Int.val(ASK), If(And(asks, Not(answered)), Int.val(ASK), Int.val(ALLOW))));
  }

  function user(row, place, t, off = '') {
    const far = t.at.eq(on('reach', 'paired_machines'));
    const fact = (name) => (FACTS[row.about].includes(name) ? t[name] : no);
    const from = row.users.includes(place) ? yes : no;
    const there = Or(Not(far), row.users.includes('elsewhere') ? yes : no);
    const windows = off === 'window' || place === 'here' ? no : Or(fact('wide'), fact('window'));
    const answer = place === 'browser' && row.yes_here ? If(from, Int.val(ASK), Int.val(REFUSE)) : If(And(from, there), Int.val(ALLOW), Int.val(REFUSE));
    return If(windows, Int.val(REFUSE), answer);
  }

  // ----------------------------------------------------------------------------------------- the model is the program
  const allFacts = [...new Set(Object.values(FACTS).flat())];
  const flag = (names) => (name) => (names.includes(name) ? yes : no);
  const target = (at, flags) => ({ at: Int.val(on('reach', at)), harmless: flag(flags)('harmless'), ...Object.fromEntries(allFacts.map((name) => [name, flag(flags)(name)])) });
  await p.agrees('agents: the model answers as the program does', table.examples.map(([command, words, flags, answer]) => {
    const [role, level, control, reach, capability, act, confinement, at] = words;
    const given = { role, level, control, reach, confinement };
    const r = Object.fromEntries(Object.entries(given).map(([scale, word]) => [scale, Int.val(on(scale, word))]));
    Object.assign(r, { capability: Int.val(on('decision', capability)), act: Int.val(on('decision', act)), shell: flag(flags)('shell'), opens_tabs: flag(flags)('opens_tabs') });
    return [agent(table.commands[command], r, target(at, flags)), ANSWERS[answer]];
  }));
  await p.agrees('the user: the model answers as the program does', table.users.map(([command, place, at, flags, answer]) => [user(table.commands[command], place, target(at, flags)), ANSWERS[answer]]));

  // ------------------------------------------------------------------------------- for every setting and every target
  function rights(name) {
    const scales = ['role', 'level', 'control', 'reach', 'confinement'].map((scale) => [scale, some(scale, `${name}_${scale}`)]);
    const decisions = ['capability', 'act'].map((which) => [which, some('decision', `${name}_${which}`)]);
    const all = [...scales, ...decisions];
    const r = Object.fromEntries(all.map(([key, [it]]) => [key, it]));
    r.shell = Bool.const(`${name}_shell`);
    r.opens_tabs = Bool.const(`${name}_opens_tabs`);
    r.there = And(...all.map(([, [, bounds]]) => bounds));
    return r;
  }
  const [at, atBounds] = some('reach', 'at');
  const t = { at, harmless: Bool.const('harmless'), ...Object.fromEntries(allFacts.map((name) => [name, Bool.const(name)])) };
  const r = rights('r');
  const world = And(atBounds, r.there);
  // Rows that are the same for an agent get the same answers, so each kind is asked about once.
  const kinds = new Map();
  for (const [, row] of commands) {
    const { users, plugins, scripts, trust_root, yes_here, ...rest } = row;
    kinds.set(JSON.stringify(rest), row);
  }
  const rows = [...kinds.values()];
  const any = (test) => Or(no, ...rows.map(test));
  const job = r.role.eq(on('role', 'job'));

  const near = at.lt(on('reach', 'paired_machines'));
  const role = { atlas: 0, tab_agent: 0, job: 0 };
  const above = (row, off) => Or(...Object.keys(role).flatMap((who) => {
    const [here, there] = (row.most[who] ?? ['refuse', 'refuse']).map((answer) => ANSWERS[answer]);
    return [And(r.role.eq(on('role', who)), If(near, Int.val(here), Int.val(there)).lt(agent(row, r, t, off)))];
  }));
  await p.never('no setting gives an agent more than the most the program ever gives', world, any((row) => above(row)));
  await p.caught('no setting gives an agent more, without the rules for jobs', world, any((row) => above(row, 'jobs')));
  await p.never('an agent never gets anything of the trust root', world, Or(...TRUST_ROOT.map((name) => agent(table.commands[name], r, t).gt(REFUSE))));
  await p.caught('an agent never gets anything of the trust root, if a row let settings decide', world,
    agent({ ...table.commands['policy.set'], agents: { capability: 'workspace', control: 'deckhand', started: 'deckhand' } }, r, t).gt(REFUSE));

  const confined = Or(Not(r.shell), r.confinement.ge(on('confinement', 'read_only')));
  const effects = (off) => any((row) => (row.effect === 'programs' ? And(confined, agent(row, r, t, off).gt(REFUSE)) : row.effect === 'files' ? And(r.confinement.ge(on('confinement', 'read_only')), agent(row, r, t, off).gt(REFUSE)) : no));
  await p.never('who can only read neither writes a file nor starts a program through the core', world, effects());
  await p.caught('who can only read, without the rule for the confined', world, effects('confined'));
  await p.sometimes('who can write does', world, Not(confined), any((row) => (row.effect === 'files' ? agent(row, r, t).eq(ALLOW) : no)));

  const waits = (off) => And(job, any((row) => agent(row, r, t, off).eq(ASK)));
  await p.never('a job is never left waiting for a yes', world, waits());
  await p.caught('a job is never left waiting, if a question were one for it', world, waits('unattended'));
  const ofJobs = (off) => And(job, any((row) => (row.about === 'job' || row.about === 'job_text' ? agent(row, r, t, off).gt(REFUSE) : row.act === 'delete' ? And(Not(t.harmless), agent(row, r, t, off).gt(REFUSE)) : no)));
  await p.never('a job neither touches jobs nor deletes', world, ofJobs());
  await p.caught('a job neither touches jobs nor deletes, without the rules for jobs', world, ofJobs('jobs'));

  const lasting = (off) => And(Not(r.level.eq(on('level', 'free'))), any((row) => (row.about === 'job_text' ? And(t.beyond_author, agent(row, r, t, off).eq(ALLOW)) : row.asks === 'unless_free' ? agent(row, r, t, off).eq(ALLOW) : no)));
  await p.never('a job that can do more than its author asks, except on Free', world, lasting());
  await p.caught('a job that can do more than its author, without that rule', world, lasting('lasting'));
  await p.sometimes('on Free it does not ask', world, any((row) => (row.about === 'job_text' ? And(t.beyond_author, agent(row, r, t).eq(ALLOW)) : no)));

  const writes = (off) => any((row) => (row.act === 'message_agent' ? And(t.atlas, r.level.eq(on('level', 'strict')), agent(row, r, t, off).gt(REFUSE)) : no));
  await p.never('on Strict no agent writes to Atlas', world, writes());
  await p.caught('on Strict no agent writes to Atlas, without that rule', world, writes('atlas'));
  const closes = (off) => any((row) => (row.act === 'close_tab' && FACTS[row.about].includes('taken_over') ? And(t.taken_over, agent(row, r, t, off).gt(REFUSE)) : no));
  await p.never('a tab the user has typed in is only theirs to close', world, closes());
  await p.caught('a tab the user has typed in, without that rule', world, closes('taken_over'));
  const sets = (off) => any((row) => (row.about === 'setting' ? And(Or(t.guarded, t.window), agent(row, r, t, off).gt(REFUSE)) : no));
  await p.never('only the user changes a guarded setting', world, sets());
  await p.caught('only the user changes a guarded setting, without that rule', world, sets('settings'));

  const without = { ...t, granted: no };
  const withGrant = { ...t, granted: yes };
  const items = rows.filter((row) => row.about === 'library_item');
  const answers = (off) => Or(no, ...items.map((row) => And(Not(agent(row, r, without, off).eq(agent(row, r, withGrant, off))), Not(agent(row, r, without, off).eq(ASK)), Not(job))));
  await p.never('a saved grant only ever answers a question', world, answers());
  await p.caught('a saved grant only answers, if it came before the matrix', world, answers('grant'));
  await p.never('on Strict a grant answers nothing', world, r.level.eq(on('level', 'strict')), Or(no, ...items.map((row) => Not(agent(row, r, without).eq(agent(row, r, withGrant))))));
  await p.sometimes('a grant answers one', world, Or(no, ...items.map((row) => And(agent(row, r, without).eq(ASK), agent(row, r, withGrant).eq(ALLOW)))));

  // Whoever has less gets less: so narrowing the rights is all it takes to narrow what an agent can do.
  const less = rights('less');
  const within = (but = '') => And(...['level', 'control', 'reach', 'capability', 'act'].filter((axis) => axis !== but).map((axis) => less[axis].le(r[axis])),
    less.confinement.ge(r.confinement), Implies(less.shell, r.shell), Implies(less.opens_tabs, r.opens_tabs), less.role.eq(on('role', 'job')).eq(job));
  const more = any((row) => agent(row, r, t).lt(agent(row, less, t)));
  await p.never('who has at most the rights of another gets at most its answers', world, less.there, within(), more);
  for (const axis of ['level', 'control', 'reach', 'capability', 'act']) {
    await p.caught(`who has at most the rights of another, but for its ${axis}`, world, less.there, within(axis), more);
  }

  // --------------------------------------------------------------------------------------------- the user's own places
  const places = commands.filter(([, row]) => row.yes_here || row.about === 'extent' || row.about === 'setting').map(([, row]) => row);
  const away = (off) => Or(no, ...places.map((row) => And(Or(...FACTS[row.about].filter((name) => name === 'wide' || name === 'window').map((name) => t[name]), no), Or(user(row, 'browser', t, off).gt(REFUSE), user(row, 'elsewhere', t, off).gt(REFUSE)))));
  await p.never('what is for the window here is refused to a browser and another machine', world, away());
  await p.caught('what is for the window here, without that rule', world, away('window'));
  await p.never('a browser never does by itself what the window has to agree to', world, Or(no, ...places.filter((row) => row.yes_here).map((row) => user(row, 'browser', t).eq(ALLOW))));

  return p.done;
}

/** Each of these is a mistake somebody could make in the table. The proofs must not pass with it. */
export async function flippedRows() {
  const table = load('authority');
  const flip = (command, change) => ({ ...table, commands: { ...table.commands, [command]: { ...table.commands[command], ...change } } });
  const rows = [
    ...TRUST_ROOT.map((name) => [`${name} is not of the trust root`, flip(name, { trust_root: false })]),
    ['tab.close is of the trust root', flip('tab.close', { trust_root: true })],
    ['a browser may change what agents may', flip('policy.set', { users: ['here', 'browser'] })],
    ['an agent may change what agents may', flip('policy.set', { agents: 'itself' })],
    ['a script installs an update', flip('update.install', { scripts: true })],
    ['a plugin approves plugins', flip('plugin.approve', { plugins: 'display' })],
    ['the program lets an agent change what agents may', flip('policy.set', { most: { here: ['allow', 'refuse'], atlas: ['ask', 'refuse'] } })],
    ['the program lets a browser pair browsers', flip('web.pair', { most: { here: ['allow', 'refuse'], browser: ['allow', 'refuse'] } })],
    ['the program lets a sandbox read', flip('state.get', { most: { ...table.commands['state.get'].most, sandboxed: ['allow', 'refuse'] } })],
    ['a job may delete a job', flip('job.delete', { about: 'thing' })],
  ];
  const missed = [];
  for (const [what, flipped] of rows) {
    try {
      await authority(flipped);
      missed.push(what);
    } catch (why) {
      if (!/^authority: /.test(why.message)) throw why;
    }
  }
  if (missed.length > 0) throw new Error(`authority: nothing noticed that ${missed.join('; ')}`);
  return rows.map(([name]) => ({ kind: 'caught', name }));
}
