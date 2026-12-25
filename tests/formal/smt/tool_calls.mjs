/**
 * What agents are given to call (`schema/v2/agent/`), as a harness takes it: it checks each call against the tool's schema
 * before Deckhand sees it. So the schema and Deckhand have to mean the same. The calls (`schema/smt/tool_calls.json`, with
 * what Deckhand says to each) were made without asking either: each argument with every value that could be meant for it,
 * and in every way to get it wrong. Where the two differ, it is for one of the reasons here.
 * And each command's example has to fit the schema of the protocol, which the core's own help is cut out of.
 */

import fs from 'node:fs';

import Ajv from 'ajv';
import Ajv2020 from 'ajv/dist/2020.js';

import { load } from './prover.mjs';

const v2 = new URL('../../../schema/v2/', import.meta.url);
const read = (path) => JSON.parse(fs.readFileSync(new URL(path, v2), 'utf8'));

/** What no schema can say, by what Deckhand says then. */
const ONLY_DECKHAND_KNOWS = {
  'a text that is no id or name': /isn't an? \w+: that starts with \w+_\.$|: a harness is a short lower-case word|: a machine is 16 digits/,
  // (a kind can have several words: a question to the user)
  'the id of something else': / is an? [a-z ]+, and an? [a-z ]+ is wanted\.$/,
  'a text that says nothing': /isn't right: empty, or only spaces\.$/,
  'an empty path': /is a path, and an empty one names nothing\.$/,
  // (its limit is in bytes, and a schema counts characters)
  'a path that is too long or has a zero byte': /not a path: empty, too long, or with a zero byte/,
  'a path that begins like the handle of a checkout': /not a handle: /,
  // (some harnesses flatten conditions between arguments, or drop them)
  'goes only with something else': /goes only with /,
  'numbers in a text': /is 4 numbers, `x,y,w,h`, and not/,
  'one of several has to be there': /^Say one of these: /,
  // (an argument with another name isn't among the needed ones, and others than those with a name are let through)
  'an argument that has another name is missing': /^`(tab|command|text)` is missing: /,
  'a name that nobody has': /^There is no argument /,
  'two names of one argument, which differ': /are the same argument, and say different things/,
  'a line that is no command': /^There is no command “/,
  'a line that this tool doesn\'t take': /changes something, and this tool only reads|starts a program, and your shell is off/,
};

/** What Deckhand takes besides, for a harness that doesn't check. The schema promises none of it (`catalogue::given`). */
const KINDNESSES = ['nothing', 'an object with nothing in it', 'a number', 'a yes', 'a long object as a text', 'a number as a text', 'a yes or no as a text', 'one that isn\'t in a list', 'several in one text', 'numbers in a list', 'numbers by their names'];

/** Where a schema and Deckhand don't mean the same. `used`: the reasons that were needed. */
function differ(schema, calls, used = new Set()) {
  const passes = new Ajv({ allErrors: true, strict: false }).compile(schema);
  return calls.filter(({ how, call, refused }) => {
    if (passes(call) === (refused === null)) return false;
    const why = refused === null ? KINDNESSES.find((kindness) => kindness === how) : Object.keys(ONLY_DECKHAND_KNOWS).find((reason) => ONLY_DECKHAND_KNOWS[reason].test(refused));
    if (why) used.add(why);
    return !why;
  });
}

/** Each list of tools as its harness has it: `{ name, schema }`. */
async function lists() {
  const mcp = fs.readdirSync(new URL('agent/mcp/', v2)).map((file) => [file, read(`agent/mcp/${file}`).tools.map(({ name, inputSchema }) => ({ name, schema: inputSchema }))]);
  const pi = await import(new URL('agent/pi.gen.ts', v2));
  const offered = Object.entries(pi.OFFERED).map(([list, names]) => [`pi ${list}`, names.map((name) => ({ name, schema: pi.TOOLS[name].parameters }))]);
  if (mcp.length !== 10 || offered.length !== 2) throw new Error('tool-calls: a harness has no list');
  return { all: [...mcp, ...offered], pi };
}

export async function toolCalls({ calls, examples } = load('tool_calls')) {
  const done = [];
  const { all, pi } = await lists();
  const [schemas, used] = [{}, new Set()];
  for (const [list, tools] of all) {
    for (const { name, schema } of tools) {
      if (!calls[name]?.some(({ refused }) => refused) || !calls[name].some(({ refused }) => refused === null)) throw new Error(`tool-calls: ${name} has no call that is refused, or none that is taken`);
      const [first] = differ(schema, calls[name], used);
      if (first) throw new Error(`tool-calls: ${list}: ${name}: the schema ${first.refused ? 'lets through' : 'refuses'} ${JSON.stringify(first)}`);
      done.push({ kind: 'agrees', name: `${list} ${name}`, examples: calls[name].length });
      schemas[name] ??= schema;
    }
  }
  const unused = [...Object.keys(ONLY_DECKHAND_KNOWS), ...KINDNESSES].filter((reason) => !used.has(reason));
  if (unused.length) throw new Error(`tool-calls: nothing differs any more because of: ${unused.join('; ')}`);
  for (const tool of Object.keys(calls)) if (!schemas[tool]) throw new Error(`tool-calls: nobody has ${tool}`);
  return [...done, ...caught(schemas, calls), ...promptTexts(pi), ...inProtocol(examples)];
}

/** Each way in which a schema can say something else than Deckhand, planted in every tool that has a place for it. */
function caught(schemas, calls) {
  const each = (schema, change) => ({ ...schema, properties: Object.fromEntries(Object.entries(schema.properties).map(([name, property]) => [name, change(property, name)])) });
  const without = (key) => (property) => (key in property ? Object.fromEntries(Object.entries(property).filter(([name]) => name !== key)) : property);
  const faults = {
    'an argument that isn\'t in it': (schema) => ({ ...schema, properties: Object.fromEntries(Object.entries(schema.properties).slice(1)), additionalProperties: false }),
    'no other names': (schema) => ({ ...schema, additionalProperties: false }),
    'nothing that is needed': ({ required, ...schema }) => schema,
    'no least number': (schema) => each(schema, without('minimum')),
    'no largest number': (schema) => each(schema, without('maximum')),
    'any number': (schema) => each(schema, (property) => (property.type === 'integer' ? { ...property, type: 'number' } : property)),
    'any word': (schema) => each(schema, without('enum')),
    'no longest line': (schema) => JSON.parse(JSON.stringify(schema, (key, value) => (key === 'maxLength' ? undefined : value))),
    'any kind of value': (schema) => each(schema, without('type')),
    'only texts in a list': (schema) => each(schema, (property) => (property.items?.anyOf ? { ...property, items: { type: 'string' } } : property)),
  };
  return Object.entries(faults).flatMap(([name, plant]) => {
    const planted = Object.entries(schemas).map(([tool, schema]) => [tool, schema, plant(schema)]).filter(([, schema, fault]) => JSON.stringify(schema) !== JSON.stringify(fault));
    const missed = planted.filter(([tool, , fault]) => !differ(fault, calls[tool]).length).map(([tool]) => tool);
    if (!planted.length || missed.length) throw new Error(`tool-calls: nothing noticed a schema with ${name}: ${missed}`);
    return planted.map(([tool]) => ({ kind: 'caught', name: `${tool} with ${name}` }));
  });
}

/** Pi's guidelines, next steps and roles name nothing that the agent hasn't got, whatever it has. With everything all is said. */
function promptTexts({ TOOLS, OFFERED, PAGES, nextStep, offered: isOffered, promptGuidelines, roleAlways }) {
  const { commands, errors } = read('protocol.schema.json');
  const words = Object.fromEntries(Object.keys(commands).map((command) => [command === 'state.get' ? 'state' : command.replaceAll('.', ' ').replaceAll('_', '-'), command]));
  // (a code of a later build can have a name that every object has)
  const later = ['a_code_of_a_later_build', 'constructor', '__proto__', 'toString'];
  const codes = [...Object.keys(errors), ...later];
  const every = Object.keys(commands);
  const [done, counted] = [[], { everything: 0, nothing: 0 }];
  for (const [shell, offered] of [[true, OFFERED.shell], [false, OFFERED.noShell]]) {
    const agents = [['everything', offered, every], ['no command', offered, []], ['no tool', [], every], ['nothing', [], []]];
    for (const tool of offered) agents.push([`all but ${tool}`, offered.filter((name) => name !== tool), every], [`only ${tool}`, [tool], every]);
    for (const command of new Set(Object.values(errors).flatMap((error) => error.commands))) agents.push([`all but ${command}`, offered, every.filter((name) => name !== command)]);
    for (const [who, given, may] of agents) {
      const agent = { shell, has: (tool) => given.includes(tool), may: (command) => may.includes(command) };
      const texts = [...codes.map((code) => nextStep(code, agent)), ...given.flatMap((name) => promptGuidelines(TOOLS[name], agent))];
      if (later.some((code) => nextStep(code, agent) !== nextStep('unrecognised', agent))) throw new Error(`tool-calls: Pi with ${who} is told something else for a code that it doesn't know`);
      if (texts.some((text) => text.length < 15 || /[{}]|undefined/.test(text))) throw new Error(`tool-calls: Pi with ${who}: ${texts.find((text) => text.length < 15 || /[{}]|undefined/.test(text))}`);
      const roles = Object.keys(PAGES.roles).map((role) => roleAlways(role, agent));
      if (roles.some((text) => !text.includes('ask your parent and wait') || !text.includes('Finish with this report')) || later.some((role) => roleAlways(role, agent) !== '')) throw new Error(`tool-calls: Pi with ${who}: ${roles}`);
      for (const [page, needs] of Object.values(PAGES).flatMap(Object.entries)) {
        const ways = needs.filter((way) => (shell || !way.shell) && [...(way.tools ?? [])].every((tool) => given.includes(tool)) && [...(way.commands ?? [])].every((command) => may.includes(command)));
        if (!needs.length || isOffered(needs, agent) !== ways.length > 0 || (who === 'everything' && shell && !ways.length)) throw new Error(`tool-calls: ${page} for Pi with ${who}, shell: ${shell}: ${ways.length}`);
      }
      // (a call of a tool is shown with its arguments)
      for (const text of [...texts, ...roles]) {
        for (const [, shown] of text.matchAll(/`([^`]+)`/g)) {
          const named = shown.split('({')[0];
          const command = named.startsWith('deckhand ') && words[Object.keys(words).filter((line) => `${named} `.startsWith(`deckhand ${line} `)).sort((a, b) => b.length - a.length)[0]];
          const theirs = command ? may.includes(command) && (shell || given.includes('deckhand_read') || given.includes('deckhand_run')) : !(named in TOOLS) || given.includes(named);
          if (!theirs) throw new Error(`tool-calls: Pi with ${who}, shell: ${shell}, has no ${named}: ${text}`);
          if (who in counted && (command || named in TOOLS)) counted[who] += 1;
        }
      }
      done.push({ kind: 'agrees', name: `what Pi is told with ${who}, shell: ${shell}`, examples: texts.length + roles.length });
    }
  }
  if (counted.everything < 90 || counted.nothing > 0) throw new Error(`tool-calls: Pi's texts name ${JSON.stringify(counted)}`);
  return done;
}

/** A command's part of the protocol's schema, with the types it leads to and no others, is enough to check its example. */
function inProtocol(examples) {
  const { commands, $defs } = read('protocol.schema.json');
  const cutOut = (schema) => {
    const defs = {};
    const follow = (value) => {
      for (const [key, inside] of Object.entries(value ?? {})) {
        const name = key === '$ref' && inside.slice('#/$defs/'.length);
        if (name && !(name in defs)) follow((defs[name] = $defs[name]));
        else if (typeof inside === 'object') follow(inside);
      }
    };
    follow(schema);
    return { ...schema, $defs: defs };
  };
  return Object.entries(examples).map(([command, example]) => {
    const ajv = new Ajv2020({ strict: false, validateFormats: false });
    const [takes, answers] = [commands[command].arguments, commands[command].reply].map((schema) => ajv.compile(cutOut(schema)));
    if (!takes(example)) throw new Error(`tool-calls: ${command}: ${JSON.stringify(example)}: ${ajv.errorsText(takes.errors)}`);
    if (takes({ ...example, nobody_has_this: 1 }) || answers('no reply')) throw new Error(`tool-calls: the schema of ${command} lets everything through`);
    return { kind: 'agrees', name: `the example of ${command}`, examples: 1 };
  });
}
