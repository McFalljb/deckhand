// What keeps one test file's stand-ins out of the next: the files run in another order on each machine.

import { expect, test } from "bun:test";
import { readFileSync, readdirSync } from "node:fs";
import { load } from "./load";

const HERE = new URL(".", import.meta.url).pathname;

test("each load is its own: what is given to one, and the state of its scripts, is not another's", async () => {
  const modules = (told: string[]) => ({ "gpui-kit": { View: class {} }, "deckhand-ui": {}, deckhand: { store: { getState: () => ({ views: { actions: { can: ["session.mark_all_read"] } }, ui: {} }) }, setUi: () => void told.push("setUi"), run: () => void told.push("run"), command: async () => (told.push("command"), { end: "done" }) } });
  const told: string[][] = [[], []];
  const [[one, lib], [other, theirs]] = [await load(modules(told[0]), "panels/sidebar/act.js", "lib/store.js"), await load(modules(told[1]), "panels/sidebar/act.js", "lib/store.js")];
  await one.send({ type: "session.mark_all_read" });
  expect(told).toEqual([["command"], []]);
  await other.send({ type: "session.mark_all_read" });
  expect(told).toEqual([["command"], ["command"]]);
  lib.store.setState({ ui: { ide_open: true } });
  expect([lib.store.getState().ui, theirs.store.getState().ui]).toEqual([{ ide_open: true }, {}]);
});

/** What reaches the other test files of a run: bun's one registry of modules. */
const SHARED = [/\bmock\s*\.\s*module\b/, /\bplugin\s*\(/, /\brequire\s*\.\s*cache\b/, /^import (?!type\b)[^;]*from "\.\.\/(?:panels|lib)\//m, /(?<!typeof )\bimport\((?=["'`]\.\.\/(?:panels|lib)\/)/];

test("no test file shares a module with the others: the window's scripts come from load.ts", () => {
  const files = readdirSync(HERE).filter((name) => name.endsWith(".ts") && !["load.ts", "load.test.ts", "core.ts"].includes(name));
  const shares = (text: string) => SHARED.filter((one) => one.test(text)).map(String);
  expect(files.flatMap((name) => shares(readFileSync(HERE + name, "utf8")).map((what) => `${name}: ${what}`))).toEqual([]);
  // each of them is found
  const planted = ['mock.module("deckhand", () => ({}));', "plugin({ name: \"x\" });", 'delete require.cache["deckhand"];', 'import { store } from "../lib/store.js";', 'const Work = await import("../panels/work/main.js");'];
  expect(planted.map((text) => shares(text).length)).toEqual([1, 1, 1, 1, 1]);
  expect(shares('import type { Step } from "../panels/jobs/steps.js";\nconst [lib] = (await load({}, "lib/store.js")) as [typeof import("../lib/store.js")];')).toEqual([]);
});
