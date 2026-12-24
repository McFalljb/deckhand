/**
 * A harness checks a tool call against the tool's schema before Deckhand sees it. So whatever the tool's texts show, and
 * whatever Deckhand takes as another name of an argument, has to pass (`schema/smt/tool_calls.json`).
 */

import Ajv from 'ajv';

import { load } from './prover.mjs';

const passes = (schema, call) => new Ajv({ allErrors: true }).compile(schema)(call);

export async function toolCalls(tools = load('tool_calls')) {
  const done = [];
  const caught = (name, schema, call) => {
    if (passes(schema, call)) throw new Error(`tool-calls: nothing noticed ${name}: ${JSON.stringify(call)}`);
    done.push({ kind: 'caught', name });
  };
  for (const [tool, { inputSchema, calls }] of Object.entries(tools)) {
    if (calls.length === 0) throw new Error(`tool-calls: ${tool} has no example`);
    for (const call of calls) {
      if (!passes(inputSchema, call)) throw new Error(`tool-calls: ${tool} would be refused by its harness: ${JSON.stringify(call)}`);
    }
    done.push({ kind: 'agrees', name: tool, examples: calls.length });
    const names = Object.keys(inputSchema.properties);
    const [name] = names;
    caught(`${tool} with a value of another kind`, inputSchema, { ...calls[0], [name]: { no: [] } });
    if (inputSchema.required) caught(`${tool} without what it needs`, inputSchema, {});
    // An alias is no property, so that such a call passes is held only by what the schema lets through besides.
    const other = calls.find((call) => Object.keys(call).some((key) => !names.includes(key)));
    if (other) caught(`${tool} that lets no other names through`, { ...inputSchema, additionalProperties: false }, other);
  }
  const { inputSchema: ask, calls } = tools.ask_user;
  const object = calls.find((call) => call.options?.some((option) => typeof option === 'object'));
  if (!object) throw new Error('tool-calls: ask_user has no example with an object as an option');
  const texts = { ...ask, properties: { ...ask.properties, options: { type: 'array', items: { type: 'string' } } } };
  caught('ask_user whose options are only texts', texts, object);
  return done;
}
