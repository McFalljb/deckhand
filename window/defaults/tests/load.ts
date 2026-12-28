// What a test gets the window's scripts with: a build of its own, over the modules it gives them. And what
// it reads what they drew with.
//
// bun has one registry of modules for all the test files of a run. A stand-in that is put there
// (`mock.module`, a plugin), and a script that two files import, is therefore every later file's too, and
// which file is later differs from one machine to the next. load.test.ts holds the test files to this.

import { readFileSync } from "node:fs";
import { resolve } from "node:path";

export const ROOT = new URL("..", import.meta.url).pathname;
const UI = readFileSync(`${ROOT}types/deckhand-ui.d.ts`, "utf8");
export const COMPONENTS = [...UI.matchAll(/export const (\w+): \{ new\(/g)].map(([, name]) => name);
export const STATES = [...UI.matchAll(/export const (\w+State): \{ \(/g)].map(([, name]) => name);
/** `deckhand-ui`, or a part of it, out of a test's own elements or states. */
export const made = (names: string[], make: (name: string, args: any[]) => any) => Object.fromEntries(names.map((name) => [name, { new: (...args: any[]) => make(name, args) }]));

/** Native backgrounds are values, not elements in the panel tree. */
export const Background = {
  linear_gradient: (angle: number, from: string, to: string) => ({ opacity: (alpha: number) => ({ angle, from, to, alpha }) }),
};

/**
 * The exports of each of `files` (paths from window/defaults), which share what they import as they do in
 * the window. `modules` are given for the imports of that name, as it is written: "deckhand",
 * "../../lib/store.js".
 */
export async function load(modules: Record<string, any>, ...files: string[]): Promise<any[]> {
  const { outputs } = await Bun.build({
    entrypoints: ["all"],
    format: "cjs",
    plugins: [{
      name: "a test's own",
      setup(build) {
        build.onResolve({ filter: /^all$/ }, () => ({ path: "all", namespace: "test" }));
        build.onLoad({ filter: /.*/, namespace: "test" }, () => ({ loader: "js", contents: files.map((file, i) => `export * as _${i} from ${JSON.stringify(resolve(ROOT, file))};`).join("\n") }));
        build.onResolve({ filter: /.*/ }, ({ path }) => (Object.hasOwn(modules, path) ? { path, external: true } : undefined));
      },
    }],
  });
  const module = { exports: {} as any };
  new Function("module", "exports", "require", await outputs[0].text())(module, module.exports, (name: string) => modules[name]);
  return files.map((_, i) => module.exports[`_${i}`]);
}

/** An element of a stand-in's: what it was made with, and what was called on it. */
export type Drawn = { component: string; args: any[]; calls: Call[] };
export type Call = { name: string; args: any[] };
/** What a method of it was given last. */
export const last = (one: Drawn | undefined, method: string) => one?.calls.findLast((call) => call.name === method)?.args[0];

/** Every element under one, itself first, wherever it was given. (Most of what a test does is this walk.) */
export function all(root: { drawn: Drawn }): Drawn[] {
  const found: Drawn[] = [];
  const element = (drawn: Drawn) => {
    found.push(drawn);
    given(drawn.args);
    for (const call of drawn.calls) given(call.args);
  };
  const given = (values: any[]) => {
    for (const value of values) {
      if (typeof value !== "object" || value === null) continue;
      if (Array.isArray(value)) given(value);
      else {
        const { drawn } = value;
        if (drawn) element(drawn);
      }
    }
  };
  element(root.drawn);
  return found;
}
