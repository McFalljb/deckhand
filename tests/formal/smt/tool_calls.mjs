/**
 * What agents are given to call (`schema/v2/agent/`), as a harness takes it: it checks each call against the tool's schema
 * before Deckhand sees it. So whatever Deckhand takes, another name of an argument included, has to pass
 * (`schema/smt/tool_calls.json`). And each command's example has to fit the schema of the protocol, which the core's own help
 * is cut out of.
 */

import fs from 'node:fs';

import Ajv from 'ajv';
import Ajv2020 from 'ajv/dist/2020.js';

import { load } from './prover.mjs';

const v2 = new URL('../../../schema/v2/', import.meta.url);
const read = (path) => JSON.parse(fs.readFileSync(new URL(path, v2), 'utf8'));
const passes = (schema, call) => new Ajv({ allErrors: true }).compile(schema)(call);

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
  const caught = (name, schema, call) => {
    if (passes(schema, call)) throw new Error(`tool-calls: nothing noticed ${name}: ${JSON.stringify(call)}`);
    done.push({ kind: 'caught', name });
  };
  const { all, pi } = await lists();
  const schemas = {};
  for (const [list, tools] of all) {
    for (const { name, schema } of tools) {
      if (!calls[name]?.length) throw new Error(`tool-calls: ${name} has no call`);
      for (const call of calls[name]) {
        if (!passes(schema, call)) throw new Error(`tool-calls: ${list}: ${name} would be refused by its harness: ${JSON.stringify(call)}`);
      }
      done.push({ kind: 'agrees', name: `${list} ${name}`, examples: calls[name].length });
      schemas[name] ??= schema;
    }
  }
  for (const tool of Object.keys(calls)) if (!schemas[tool]) throw new Error(`tool-calls: nobody has ${tool}`);
  for (const [tool, schema] of Object.entries(schemas)) {
    const names = Object.keys(schema.properties);
    const unused = names.filter((name) => !calls[tool].some((call) => name in call));
    if (unused.length) throw new Error(`tool-calls: no call of ${tool} has ${unused}`);
    // (JSON can be anything, so one that has a type)
    const typed = names.find((name) => schema.properties[name].type);
    caught(`${tool} with a value of another kind`, schema, { ...calls[tool].find((call) => typed in call), [typed]: { no: [] } });
    if (schema.required) caught(`${tool} without what it needs`, schema, {});
    // An alias is no property, so that such a call passes is held only by what the schema lets through besides.
    const other = calls[tool].find((call) => Object.keys(call).some((key) => !names.includes(key)));
    if (other) caught(`${tool} that lets no other names through`, { ...schema, additionalProperties: false }, other);
  }
  const object = calls.ask_user.find((call) => call.options?.some((option) => typeof option === 'object'));
  if (!object) throw new Error('tool-calls: ask_user has no call with an object as an option');
  const texts = { ...schemas.ask_user, properties: { ...schemas.ask_user.properties, options: { type: 'array', items: { type: 'string' } } } };
  caught('ask_user whose options are only texts', texts, object);
  return [...done, ...nextSteps(pi), ...inProtocol(examples)];
}

/** No next step names a tool that the agent wasn't given, whatever it was given, and a code of a later Deckhand has one, too. */
function nextSteps({ OFFERED, nextStep }) {
  const done = [];
  const codes = [...Object.keys(read('protocol.schema.json').errors), 'a_code_of_a_later_build'];
  const names = [...new Set(Object.values(OFFERED).flat())];
  const named = (text) => names.filter((name) => text.includes(`\`${name}\``));
  let some = 0;
  for (const code of codes) {
    for (const [shell, offered] of [[true, OFFERED.shell], [false, OFFERED.noShell]]) {
      for (const given of [offered, [], ...offered.map((without) => offered.filter((name) => name !== without))]) {
        const text = nextStep(code, shell, (name) => given.includes(name));
        const lacks = named(text).filter((name) => !given.includes(name));
        if (lacks.length || text.length < 15 || /[{}]|undefined/.test(text)) throw new Error(`tool-calls: ${code} for one with ${given}: ${text}`);
        some += named(text).length;
      }
    }
    done.push({ kind: 'agrees', name: `the next step of ${code}`, examples: 1 });
  }
  if (some < 100) throw new Error(`tool-calls: next steps name only ${some} tools`);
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
