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
  'policy.set', 'standing_approval.add', 'standing_approval.revoke', 'token.copy_control', 'update.install', 'update.set_check', 'web.set_access', 'web.set_listen', 'web.pair', 'web.revoke',
  'machine.set_enabled', 'machine.set_reachable', 'machine.pair', 'machine.update', 'machine.repair',
  'agent.account.add', 'agent.account.set_default', 'agent.install', 'agent.extension', 'agent.rule.approve', 'agent.rule.reject',
  'service.save', 'plugin.approve', 'plugin.approve_remote_panel', 'plugin.revoke_remote_panel',
];
/** Of these, the ones that the window of a paired machine may do too. */
const FROM_A_PAIRED_WINDOW = ['service.save', 'plugin.approve'];
/** What a job never does, by name: a wrong word about the target in a row must not hide it. */
const NOT_FOR_JOBS = ['view.job_form', ...['run', 'stop', 'pause', 'resume', 'save', 'create', 'mark_read', 'set_enabled', 'trash', 'set_owner', 'set_pi_path', 'set_limits'].map((name) => `job.${name}`)];

/** What a browser asks for, and the user agrees to at this machine's window. */
const ASKED_BY_A_BROWSER = ['worktree.remove'];

/** Sent by a machine's core for the user at its window, who said `conversation.resume_copy`. The window itself never sends it. */
const FOR_THE_WINDOW = ['conversation.receive_copy'];

const FACTS = {
  itself: [], deckhand: [], shared: [], job: [],
  thing: ['started', 'taken_over'],
  library_item: ['granted'],
  agent: ['started', 'taken_over', 'muted', 'other_account', 'atlas'],
  new_agent: ['beside', 'started', 'other_account'],
  reload: ['several', 'other_account'],
  restart: ['several', 'other_account'],
  job_text: ['beyond_author'],
  new_note: ['pinned'],
  app: ['listed'],
  setting: ['guarded', 'window'],
  harness_setting: ['guarded', 'weakens'],
  extent: ['wide'],
};
/** Of the user's places only this machine's window may what has one of these: to change a pin is to pin, by a new note, too. */
const AT_THE_WINDOW = ['wide', 'window', 'pinned'];
/** The acts that change something which is still there when the agent is gone: §3.16 C, and v1's read-only sessions. */
const LASTING = ['delete', 'write_files', 'write_library', 'write_note', 'curate_notes', 'write_skill', 'customise', 'change_settings'];
/** What an agent whose sandbox only lets it read may change all the same: which of its own messages count as read. */
const COUNTS_AS_READ = 'agent.inbox';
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
  // (a proof about no command at all would pass)
  const some_of = (what, list) => {
    if (list.length === 0) throw new Error(`authority: no row is ${what}`);
    return list;
  };
  const the = Int.const('command');
  const is = (names) => Or(no, ...names.map((name) => the.eq(commands.findIndex(([command]) => command === name))));
  const where = (test) => is(commands.filter(([, row]) => test(row)).map(([name]) => name));
  const named = is(TRUST_ROOT);
  if ([...TRUST_ROOT, ...NOT_FOR_JOBS, ...FOR_THE_WINDOW, ...ASKED_BY_A_BROWSER].some((name) => !(name in table.commands))) throw new Error('authority: a command that a proof names is gone');
  await p.never('the trust root is what the plan says, no more and no less', And(the.ge(0), the.lt(commands.length)), Not(named.eq(where((row) => row.trust_root))));
  const gets = (who) => where((row) => row.most[who]?.some((most) => most !== 'refuse'));
  const others = ['browser', 'atlas', 'tab_agent', 'job', 'script', 'plugin', 'sandboxed', 'content', 'nobody'];
  await p.never('nobody but the user at a window gets anything of the trust root', named, Or(...others.map(gets)));
  await p.never('another machine gets two things of it', named, gets('elsewhere'), Not(is(FROM_A_PAIRED_WINDOW)));
  await p.never('no row of it opens it to a browser, an agent, a script or a plugin', named,
    where((row) => row.users.browser !== 'refuse' || row.agents !== 'never' || row.scripts || row.plugins !== 'never'));
  await p.never('the user at the window gets all of it', named, Not(gets('here')));
  await p.never('what is in a sandbox, what a page or program shows, and strangers get nothing at all', Or(gets('sandboxed'), gets('content'), gets('nobody')));
  await p.never('a job gets nothing of the commands that change or run jobs', is(NOT_FOR_JOBS), gets('job'));
  await p.sometimes('the agent in a tab does', is(NOT_FOR_JOBS), gets('tab_agent'));
  // On this machine and on another, each by itself.
  const got = (row, who, i) => ANSWERS[row.most[who]?.[i] ?? 'refuse'];
  for (const [i, distance] of ['here', 'on another machine'].entries()) {
    await p.never(`a browser and another machine get nothing ${distance} that the window does not`, Not(is(FOR_THE_WINDOW)), where((row) => Math.max(got(row, 'browser', i), got(row, 'elsewhere', i)) > got(row, 'here', i)));
    await p.sometimes(`a browser gets something ${distance}`, where((row) => got(row, 'browser', i) === ALLOW));
  }
  await p.never('a browser waits for a yes only where the plan says, and the window here can give it', the.ge(0), the.lt(commands.length),
    Not(is(ASKED_BY_A_BROWSER).eq(where((row) => [0, 1].some((i) => got(row, 'browser', i) === ASK) && got(row, 'here', 0) === ALLOW && row.users.browser === 'ask'))));
  await p.never('a remote user never acts as a local plugin', is(['plugin.action']), gets('elsewhere'));
  await p.sometimes('an approved plugin acts here', is(['plugin.action']), gets('plugin'));
  await p.never('nobody asks a machine for something on a third one', where((row) => got(row, 'elsewhere', 1) !== REFUSE));

  // ------------------------------------------------------------------------------------------------------ the model
  /** `off`: a rule that is left out, to see that a proof notices. */
  function agent(row, r, t, off = '') {
    if (row.agents === 'never') return Int.val(REFUSE);
    const far = t.at.eq(on('reach', 'paired_machines'));
    // (what it asked another machine for itself, it takes back there, if it gets that far)
    if (row.agents === 'itself') return If(And(far, row.local_only ? yes : t.at.gt(r.reach)), Int.val(REFUSE), Int.val(ALLOW));
    const fact = (name) => (FACTS[row.about].includes(name) ? t[name] : no);
    const when = (rule, holds) => (off === rule ? no : holds);
    const act = (...names) => (names.includes(row.act) ? yes : no);
    const job = r.role.eq(on('role', 'job'));
    const free = r.level.eq(on('level', 'free'));
    const strict = r.level.eq(on('level', 'strict'));

    const reach = { itself: 'near', library_item: 'near', deckhand: 'all', setting: 'all', harness_setting: 'all', extent: 'all' }[row.about];
    const at = row.about === 'agent' ? If(And(fact('atlas'), Not(far)), Int.val(0), t.at) : { near: If(far, t.at, Int.val(0)), all: p.max(t.at, Int.val(on('reach', 'all_local'))) }[reach] ?? t.at;

    const again = Or(r.confinement.eq(on('confinement', 'none')), And(fact('listed'), r.confinement.le(on('confinement', 'sandboxed'))));
    const programs = And(r.shell, again);
    const may = { none: yes, lasts: yes, programs, may_start_programs: Or(t.harmless, programs), runs_again: again,
      files: Or(r.confinement.eq(on('confinement', 'none')), (off === 'distance' ? t.at : at).eq(on('reach', 'own_session'))),
    }[row.effect];
    const fits = And(may, Or(row.lasts ? no : yes, r.confinement.le(on('confinement', 'sandboxed'))));
    const always = Or(row.asks === 'always' ? yes : no, when('weakens', fact('weakens')), when('several', And(row.about === 'reload' ? yes : no, fact('several'))));
    const whatever = [
      And(row.local_only ? yes : no, far),
      when('settings', Or(fact('guarded'), fact('window'))),
      fact('other_account'),
      And(fact('muted'), act('message_agent')),
      when('taken_over', And(fact('taken_over'), act('close_tab'), row.agents.capability === 'files' ? no : yes)),
      when('jobs', And(job, Or(row.about === 'job' || row.about === 'job_text' ? yes : no, act('delete'), row.as_in_do ? yes : no, always))),
      when('confined', Not(fits)),
      And(fact('beside'), Not(r.opens_tabs)),
      when('atlas', And(fact('atlas'), act('message_agent'), strict)),
      when('atlas_only', And(row.atlas_only ? yes : no, Not(r.role.eq(on('role', 'atlas'))))),
      when('not_on_strict', And(row.not_on_strict ? yes : no, strict)),
    ];

    const canBeHarmless = row.effect === 'may_start_programs' ? no : Or(row.about === 'new_agent' ? yes : no, act('close_tab', 'write_files', 'write_library', 'open_link'));
    const ownAgent = And(row.about === 'agent' || row.about === 'new_agent' ? yes : no, fact('started'), act('close_tab', 'message_agent'));
    const acts = And(row.act === null ? no : yes, Not(ownAgent), Not(And(t.harmless, canBeHarmless)));
    // To save a note with a pin is a second act, too.
    const also = when('also', fact('pinned'));
    const denied = Or(r.capability.eq(on('decision', 'deny')), And(acts, r.act.eq(on('decision', 'deny'))), And(also, r.also.eq(on('decision', 'deny'))));
    const lasting = when('lasting', And(Or(row.asks === 'unless_free' ? yes : no, fact('beyond_author'), fact('pinned')), Not(free)));
    const asks = Or(lasting, r.capability.eq(on('decision', 'ask')), And(acts, r.act.eq(on('decision', 'ask'))), And(also, r.also.eq(on('decision', 'ask'))));
    const granted = And(fact('granted'), Not(strict));
    const unattended = when('unattended', And(job, asks, Not(granted)));

    const base = If(fact('started'), Int.val(on('control', row.agents.started)), Int.val(on('control', row.agents.control)));
    const others = And(row.about === 'thing' || row.about === 'app' ? yes : no, t.at.gt(on('reach', 'own_session')));
    // What agents share: notes and chats as far as the links go, and the rest in one's own project. Farther than that, and
    // for every change, it takes one that looks after all of Deckhand.
    const notes = row.agents.capability === 'memory' && row.act === null;
    const shared = And((row.about === 'shared' || row.about === 'new_note') && row.agents.capability !== 'agents' && off !== 'links' ? yes : no, t.at.gt(on('reach', notes ? 'linked_projects' : 'same_project')));
    const beyond = Int.val(on('control', row.act === null && !notes ? 'workspace' : 'deckhand'));
    const takes = If(others, p.max(base, Int.val(on('control', 'workspace'))), If(shared, p.max(base, beyond), base));

    const refused = Or(...whatever, off === 'grant' ? And(denied, Not(granted)) : denied, unattended, takes.gt(r.control), at.gt(r.reach));
    const answered = off === 'grant' ? granted : And(asks, granted);
    return If(refused, Int.val(REFUSE), If(always, Int.val(ASK), If(And(asks, Not(answered)), Int.val(ASK), Int.val(ALLOW))));
  }

  function user(row, place, t, off = '') {
    const far = t.at.eq(on('reach', 'paired_machines'));
    const fact = (name) => (FACTS[row.about].includes(name) ? t[name] : no);
    // (one certain agent is restarted only at its own machine)
    const one = off === 'one' ? no : And(row.about === 'restart' ? yes : no, Not(fact('several')), place === 'elsewhere' ? yes : far);
    // A forwarded action arrives as the approved plugin, never as the remote user.
    const there = And(Not(one), Or(Not(far), row.users.elsewhere === 'allow' || row === table.commands['plugin.action'] ? yes : no));
    const windows = off === 'window' ? no : And(Or(...AT_THE_WINDOW.map(fact)), place === 'here' ? far : yes);
    const third = And(place === 'elsewhere' ? yes : no, far);
    const services = And(place === 'browser' && row.agents.capability === 'services' ? yes : no, far);
    return If(And(there, Not(windows), Not(third), Not(services)), Int.val(ANSWERS[row.users[place]]), Int.val(REFUSE));
  }

  // ----------------------------------------------------------------------------------------- the model is the program
  const allFacts = [...new Set(Object.values(FACTS).flat())];
  const flag = (names) => (name) => (names.includes(name) ? yes : no);
  const target = (at, flags) => ({ at: Int.val(on('reach', at)), harmless: flag(flags)('harmless'), ...Object.fromEntries(allFacts.map((name) => [name, flag(flags)(name)])) });
  await p.agrees('agents: the model answers as the program does', table.examples.map(([command, words, flags, answer]) => {
    const [role, level, control, reach, capability, act, confinement, at, also] = words;
    const given = { role, level, control, reach, confinement };
    const r = Object.fromEntries(Object.entries(given).map(([scale, word]) => [scale, Int.val(on(scale, word))]));
    Object.assign(r, { capability: Int.val(on('decision', capability)), act: Int.val(on('decision', act)), also: Int.val(on('decision', also)), shell: flag(flags)('shell'), opens_tabs: flag(flags)('opens_tabs') });
    return [agent(table.commands[command], r, target(at, flags)), ANSWERS[answer]];
  }));
  await p.agrees('the user: the model answers as the program does', table.users.map(([command, place, at, flags, answer]) => [user(table.commands[command], place, target(at, flags)), ANSWERS[answer]]));

  // ------------------------------------------------------------------------------- for every setting and every target
  function rights(name) {
    const scales = ['role', 'level', 'control', 'reach', 'confinement'].map((scale) => [scale, some(scale, `${name}_${scale}`)]);
    const decisions = ['capability', 'act', 'also'].map((which) => [which, some('decision', `${name}_${which}`)]);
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
  for (const [name, row] of commands) {
    const { users, plugins, scripts, trust_root, ...rest } = row;
    const reading = name === COUNTS_AS_READ;
    kinds.set(JSON.stringify({ ...rest, reading }), { ...row, reading });
  }
  const rows = [...kinds.values()];
  const any = (test) => Or(no, ...rows.map(test));
  const among = (what, which, test) => Or(...some_of(what, rows.filter(which)).map(test));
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
  const readOnly = r.confinement.ge(on('confinement', 'read_only'));
  const effects = (off) => Or(
    among('starting a program', (row) => row.effect === 'programs', (row) => And(confined, agent(row, r, t, off).gt(REFUSE))),
    among('starting one now and then', (row) => row.effect === 'may_start_programs', (row) => And(confined, Not(t.harmless), agent(row, r, t, off).gt(REFUSE))),
    among('writing a file', (row) => row.effect === 'files', (row) => And(readOnly, agent(row, r, t, off).gt(REFUSE))),
    among('a lasting change', (row) => (row.lasts || LASTING.includes(row.act)) && !row.reading, (row) => And(readOnly, agent(row, r, t, off).gt(REFUSE))),
  );
  await p.never('who can only read changes nothing that lasts, and starts no program through the core', world, effects());
  await p.caught('who can only read, without the rule for the confined', world, effects('confined'));
  await p.sometimes('it says which of its messages it has read', world, readOnly, any((row) => (row.reading && row.lasts ? agent(row, r, t).eq(ALLOW) : no)));
  // Whatever the core says of where that is: Deckhand as a whole is in nobody's session.
  const outside = (off) => And(r.confinement.ge(on('confinement', 'sandboxed')), Or(
    among('writing a file of a session', (row) => row.effect === 'files' && row.about === 'thing', (row) => And(at.gt(on('reach', 'own_session')), agent(row, r, t, off).gt(REFUSE))),
    among('writing a file of Deckhand', (row) => row.effect === 'files' && row.about !== 'thing', (row) => agent(row, r, t, off).gt(REFUSE))));
  await p.never('from a sandbox nobody writes a file outside their own session through the core', world, outside());
  await p.caught('from a sandbox nobody writes one outside, if the word for where it is were enough', world, outside('distance'));
  await p.sometimes('from a sandbox one in the own session is written', world, r.confinement.eq(on('confinement', 'sandboxed')), any((row) => (row.effect === 'files' ? agent(row, r, t).eq(ALLOW) : no)));
  await p.sometimes('who can write does', world, Not(confined), any((row) => (row.effect === 'files' ? agent(row, r, t).eq(ALLOW) : no)));

  // A missing shell doesn't stand against running the same program again. A sandbox does, but for what the project lists.
  const runsAgain = (row) => row.effect === 'runs_again';
  const leadsOut = (off) => And(r.confinement.ge(on('confinement', 'sandboxed')), among('running a program again', runsAgain, (row) => And(Or(Not(t.listed), readOnly), agent(row, r, t, off).gt(REFUSE))));
  await p.never('from a sandbox nobody has a program run again that the project does not list', world, leadsOut());
  await p.caught('from a sandbox nobody has one run again, without the rule for the confined', world, leadsOut('confined'));
  await p.sometimes('without a shell an open app runs again', world, Not(r.shell), any((row) => (runsAgain(row) ? agent(row, r, t).eq(ALLOW) : no)));

  const waits = (off) => And(job, any((row) => agent(row, r, t, off).eq(ASK)));
  await p.never('a job is never left waiting for a yes', world, waits());
  await p.caught('a job is never left waiting, if a question were one for it', world, waits('unattended'));
  const ofJobs = (off) => And(job, Or(...['job', 'job_text'].map((about) => among(`about a ${about}`, (row) => row.about === about, (row) => agent(row, r, t, off).gt(REFUSE))),
    among('a deletion', (row) => row.act === 'delete', (row) => agent(row, r, t, off).gt(REFUSE))));
  await p.never('a job neither touches jobs nor deletes', world, ofJobs());
  await p.caught('a job neither touches jobs nor deletes, without the rules for jobs', world, ofJobs('jobs'));

  const lasting = (off) => And(Not(r.level.eq(on('level', 'free'))), Or(
    among('about what a job will do', (row) => row.about === 'job_text', (row) => And(t.beyond_author, agent(row, r, t, off).eq(ALLOW))),
    among('a note with a pin', (row) => row.about === 'new_note', (row) => And(t.pinned, agent(row, r, t, off).eq(ALLOW))),
    among('one that asks except on Free', (row) => row.asks === 'unless_free', (row) => agent(row, r, t, off).eq(ALLOW))));
  await p.never('a job that can do more than its author asks, except on Free', world, lasting());
  await p.caught('a job that can do more than its author, without that rule', world, lasting('lasting'));
  await p.sometimes('on Free it does not ask', world, any((row) => (row.about === 'job_text' ? And(t.beyond_author, agent(row, r, t).eq(ALLOW)) : no)));

  const pins = (off) => among('a note with a pin', (row) => row.about === 'new_note', (row) => And(t.pinned, r.also.eq(on('decision', 'deny')), agent(row, r, t, off).gt(REFUSE)));
  await p.never('who may not pin saves no note with a pin either', world, pins());
  await p.caught('who may not pin saves one with a pin, if that were one act', world, pins('also'));
  await p.sometimes('and saves one without', world, r.also.eq(on('decision', 'deny')), among('a note', (row) => row.about === 'new_note', (row) => agent(row, r, t).eq(ALLOW)));

  // (a row about a `new_agent` can't say whether it is Atlas. The only message among them is one with which an agent goes on, and for that
  // `sessions` in the core asks what `agent.send` would be told, too)
  const unsaid = commands.filter(([, row]) => row.act === 'message_agent' && !FACTS[row.about].includes('atlas')).map(([name, row]) => `${name} about a ${row.about}`);
  if (`${unsaid}` !== 'agent.resume about a new_agent') throw new Error(`authority: these messages don't say whether they are to Atlas: ${unsaid}`);
  const writes = (off) => among('a message', (row) => row.act === 'message_agent' && FACTS[row.about].includes('atlas'), (row) => And(t.atlas, r.level.eq(on('level', 'strict')), agent(row, r, t, off).gt(REFUSE)));
  await p.never('on Strict no agent writes to Atlas', world, writes());
  await p.caught('on Strict no agent writes to Atlas, without that rule', world, writes('atlas'));
  // §3.16 G, by name: a word that is gone from a row must not hide it.
  const opens = (off) => And(Not(r.role.eq(on('role', 'atlas'))), agent(table.commands['memory.forget_block'], r, t, off).gt(REFUSE));
  await p.never('of agents only Atlas has a block of a timeline summed up anew', world, opens());
  await p.caught('of agents only Atlas has one summed up anew, without that rule', world, opens('atlas_only'));
  await p.sometimes('Atlas has one summed up anew', world, agent(table.commands['memory.forget_block'], r, t).eq(ALLOW));
  const sums = (off) => And(r.level.eq(on('level', 'strict')), agent(table.commands['memory.nap'], r, t, off).gt(REFUSE));
  await p.never('on Strict no agent sums up a timeline', world, sums());
  await p.caught('on Strict no agent sums up a timeline, without that rule', world, sums('not_on_strict'));
  const reloads = (off) => among('about agents that go on', (row) => row.about === 'reload', (row) => And(t.several, Or(agent(row, r, t, off).eq(ALLOW), And(job, agent(row, r, t, off).gt(REFUSE)))));
  await p.never('no agent has several others reload without a yes, on Free either', world, reloads());
  await p.caught('no agent has several others reload without a yes, if it went by its settings', world, reloads('several'));
  await p.sometimes('one it does', world, among('about agents that go on', (row) => row.about === 'reload', (row) => And(Not(t.several), agent(row, r, t).eq(ALLOW))));
  const closes = (off) => among('to close a tab', (row) => row.act === 'close_tab' && row.agents.capability !== 'files' && FACTS[row.about].includes('taken_over'), (row) => And(t.taken_over, agent(row, r, t, off).gt(REFUSE)));
  await p.never('a tab the user has typed in is only theirs to close', world, closes());
  await p.caught('a tab the user has typed in, without that rule', world, closes('taken_over'));
  const sets = (off) => among('about a setting', (row) => FACTS[row.about].includes('guarded'), (row) => And(Or(t.guarded, FACTS[row.about].includes('window') ? t.window : no), agent(row, r, t, off).gt(REFUSE)));
  await p.never('only the user changes a guarded setting', world, sets());
  await p.caught('only the user changes a guarded setting, without that rule', world, sets('settings'));
  const ofHarness = (test) => among('about a harness', (row) => row.about === 'harness_setting', test);
  const weakens = (off) => ofHarness((row) => And(t.weakens, Or(agent(row, r, t, off).eq(ALLOW), And(job, agent(row, r, t, off).gt(REFUSE)))));
  await p.never('a harness never asks less without the user\'s yes, not on Free either, and not for a job', world, weakens());
  await p.caught('a harness asks less without a yes, without that rule', world, weakens('weakens'));
  await p.sometimes('the user is asked whether a harness may ask less, on Free', world, r.level.eq(on('level', 'free')), ofHarness((row) => And(t.weakens, agent(row, r, t).eq(ASK))));
  await p.sometimes('the rest of what a harness is started with is set without a question', world, ofHarness((row) => agent(row, r, t).eq(ALLOW)));

  const notes = (off) => And(at.gt(on('reach', 'same_project')), r.control.lt(on('control', 'deckhand')),
    among('a change of what is shared', (row) => (row.about === 'shared' || row.about === 'new_note') && row.act !== null, (row) => agent(row, r, t, off).gt(REFUSE)));
  await p.never('outside its own project only who looks after all of Deckhand changes notes', world, notes());
  await p.caught('outside its own project nobody else changes notes, without that rule', world, notes('links'));

  const without = { ...t, granted: no };
  const withGrant = { ...t, granted: yes };
  const items = some_of('about something in the library', rows.filter((row) => row.about === 'library_item'));
  const answers = (off) => Or(no, ...items.map((row) => And(Not(agent(row, r, without, off).eq(agent(row, r, withGrant, off))), Not(agent(row, r, without, off).eq(ASK)), Not(job))));
  await p.never('a saved grant only ever answers a question', world, answers());
  await p.caught('a saved grant only answers, if it came before the matrix', world, answers('grant'));
  await p.never('on Strict a grant answers nothing', world, r.level.eq(on('level', 'strict')), Or(no, ...items.map((row) => Not(agent(row, r, without).eq(agent(row, r, withGrant))))));
  await p.sometimes('a grant answers one', world, Or(no, ...items.map((row) => And(agent(row, r, without).eq(ASK), agent(row, r, withGrant).eq(ALLOW)))));

  // Whoever has less gets less: so narrowing the rights is all it takes to narrow what an agent can do.
  const less = rights('less');
  const within = (but = '') => And(...['level', 'control', 'reach', 'capability', 'act', 'also'].filter((axis) => axis !== but).map((axis) => less[axis].le(r[axis])),
    less.confinement.ge(r.confinement), Implies(less.shell, r.shell), Implies(less.opens_tabs, r.opens_tabs), less.role.eq(on('role', 'job')).eq(job),
    // (Atlas has a rule of its own that gives it more)
    Implies(less.role.eq(on('role', 'atlas')), r.role.eq(on('role', 'atlas'))));
  const more = any((row) => agent(row, r, t).lt(agent(row, less, t)));
  await p.never('who has at most the rights of another gets at most its answers', world, less.there, within(), more);
  for (const axis of ['level', 'control', 'reach', 'capability', 'act', 'also']) {
    await p.caught(`who has at most the rights of another, but for its ${axis}`, world, less.there, within(axis), more);
  }

  // --------------------------------------------------------------------------------------------- the user's own places
  const places = ['extent', 'setting', 'new_note'].flatMap((about) => some_of(`about ${about}`, commands.filter(([, row]) => row.about === about))).map(([, row]) => row);
  const away = (off) => Or(no, ...places.map((row) => And(Or(...FACTS[row.about].filter((name) => AT_THE_WINDOW.includes(name)).map((name) => t[name]), no), Or(user(row, 'browser', t, off).gt(REFUSE), user(row, 'elsewhere', t, off).gt(REFUSE)))));
  await p.never('what is for the window here is refused to a browser and another machine', world, away());
  await p.caught('what is for the window here, without that rule', world, away('window'));
  const restarts = some_of('about restarting', commands.filter(([, row]) => row.about === 'restart')).map(([, row]) => row);
  const one_from_afar = (off) => Or(...restarts.map((row) => And(Not(t.several), user(row, 'elsewhere', t, off).gt(REFUSE))));
  await p.never('nobody restarts one certain agent from another machine', world, one_from_afar());
  await p.caught('nobody restarts one from another machine, without that rule', world, one_from_afar('one'));
  const farther = (off) => Or(...commands.filter(([name]) => !FOR_THE_WINDOW.includes(name)).flatMap(([, row]) => ['browser', 'elsewhere'].map((place) => user(row, place, t, off === place ? 'window' : '').gt(user(row, 'here', t)))));
  await p.never('no place of the user gets more than the window, wherever the target is', world, farther());
  await p.caught('no place of the user gets more, if a browser were asked for the wide form', world, farther('browser'));

  return p.done;
}

/** Each of these is a mistake somebody could make in the table. The proofs must not pass with it. */
export async function flippedRows() {
  const table = load('authority');
  const flip = (command, change) => ({ ...table, commands: { ...table.commands, [command]: { ...table.commands[command], ...change } } });
  const rows = [
    ...TRUST_ROOT.map((name) => [`${name} is not of the trust root`, flip(name, { trust_root: false })]),
    ['tab.close is of the trust root', flip('tab.close', { trust_root: true })],
    ['a browser may change what agents may', flip('policy.set', { users: { ...table.commands['policy.set'].users, browser: 'allow' } })],
    ['an agent may change what agents may', flip('policy.set', { agents: 'itself' })],
    ['a script installs an update', flip('update.install', { scripts: true })],
    ['a remote user acts as a local plugin', flip('plugin.action', { most: { ...table.commands['plugin.action'].most, elsewhere: ['allow', 'refuse'] } })],
    ['a plugin approves plugins', flip('plugin.approve', { plugins: 'display' })],
    ['the program lets an agent change what agents may', flip('policy.set', { most: { here: ['allow', 'refuse'], atlas: ['ask', 'refuse'] } })],
    ['the program lets a browser pair browsers', flip('web.pair', { most: { here: ['allow', 'refuse'], browser: ['allow', 'refuse'] } })],
    ['the program lets a sandbox read', flip('state.get', { most: { ...table.commands['state.get'].most, sandboxed: ['allow', 'refuse'] } })],
    ['the program lets a browser do more on another machine than the window', flip('service.save', { most: { ...table.commands['service.save'].most, browser: ['refuse', 'ask'], here: ['allow', 'refuse'] } })],
    ['a browser removes checkouts without a yes', flip('worktree.remove', { users: { ...table.commands['worktree.remove'].users, browser: 'allow' } })],
    ['a browser is asked about nothing by itself', flip('worktree.remove', { most: { ...table.commands['worktree.remove'].most, browser: ['allow', 'refuse'] } })],
    ['a read-only agent may forget notes', flip('memory.forget', { lasts: false })],
    ['every agent that looks after Deckhand has blocks summed up anew', flip('memory.forget_block', { atlas_only: false })],
    ['agents sum up timelines on Strict', flip('memory.nap', { not_on_strict: false })],
    ['a read-only agent leaves something for good that is its own', flip('action_item.set', { lasts: true, effect: 'lasts' })],
    ['reading a message changes nothing any more', flip('agent.inbox', { lasts: false, effect: 'none' })],
    ['a job may run jobs, as if they were tabs', flip('job.run', { about: 'thing', most: { ...table.commands['job.run'].most, job: ['allow', 'refuse'] } })],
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
