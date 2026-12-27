// The one core for the tests of all panels: the real engine, as the page's tests have it (web/tests/core.ts, whose head says
// all that `core` can do), and between it and the panel what the window does. A view, a reply or a command that the protocol
// doesn't have fails the test.
//
//   const { core, store, deckhand, settle } = await standIn({ views: { tabs: {} } });
//   const [{ default: Panel }] = await load({ ...WINDOW, deckhand: { ...WINDOW.deckhand, ...deckhand } }, "panels/x/main.js");
//   core.on("tab.close", ({ tab }) => { core.show({ tabs: … }); return {}; });     (or `return refuse("busy")`)
//   …press…; await settle();      time goes on only here
//
// Not a test file itself. What a panel gets and may send stands at the head of lib/store.d.ts.

import { plugin } from "bun";
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import type { DeckhandState, DeckhandStore } from "../lib/store.js";
import { load } from "./load";

// (the page's packages aren't installed for the panels: of them its link needs only the store, and ours has that shape)
plugin({ name: "the window's own store", setup: (build) => void build.module("zustand/vanilla", async () => ({ exports: { createStore: (await load({}, "lib/zustand.js"))[0].createStore }, loader: "object" })) });
// (it may have to be built, and no test waits for that)
const built = spawnSync("bun", [new URL("../../../web/tests/stand_in.ts", import.meta.url).pathname], { encoding: "utf8" });
if (built.status !== 0) throw new Error(built.stderr);
const { StandInCore, LATER, NOT_YET, refuse, large } = await import("../../../web/tests/core.ts");
const { Core } = await import("../../../web/src/net/core.ts");
export { LATER, NOT_YET, refuse, large };

const NEVER = readFileSync(new URL("../lib/store.d.ts", import.meta.url), "utf8").match(/export type NeverFromAPanel =([^;]*);/)![1];

export async function standIn(begins: ConstructorParameters<typeof StandInCore>[0] = {}) {
  const core = new StandInCore(begins), link = core.browser();
  link.isWindow = true;
  const window = new Core(link);
  core.asks = () => Object.keys(window.shown.getState().views.confirmations ?? {}) as ReturnType<typeof core.asks>;
  const [lib] = (await load({}, "lib/store.js")) as [typeof import("../lib/store.js")];
  const store: DeckhandStore = lib.createDeckhandStore();
  let seen: object | undefined;
  window.shown.subscribe(({ views }) => {
    if (views === seen) return;
    const { confirmations, ...rest } = (seen = views) as typeof views;
    store.setState({ views: rest }); // (a row that didn't move is the same object in there, too)
  });
  /** What the panel sent that can't be. */
  const wrong: string[] = [];
  // Test handlers (`core.on` / `core.finish`) only run AFTER schema validation succeeds, so a `bad_arguments`
  // refusal returned by a test handler represents a domain refusal (e.g. `job.save` note validation), not a wire bug.
  let domainBadArgs = 0;
  const origOn = core.on.bind(core);
  core.on = ((type: any, does: any) =>
    origOn(type, (args: any) => {
      const result = does(args);
      if (result?.refusal?.code === "bad_arguments") domainBadArgs++;
      return result;
    })) as typeof core.on;
  const origFinish = core.finish.bind(core);
  core.finish = ((id: any, result: any) => {
    if (result?.refusal?.code === "bad_arguments") domainBadArgs++;
    return origFinish(id, result);
  }) as typeof core.finish;
  const command = async ({ type, ...args }: any) => {
    if (NEVER.includes(`"${type}"`)) return wrong.push(`a panel may not send ${type}`), { end: "not_run", why: "not_allowed" };
    const ended = await window.run(type, args);
    const code = ended.end === "refused" ? ended.refusal.code : ended.end === "not_run" ? ended.why : "";
    if (code === "bad_arguments" && domainBadArgs > 0) domainBadArgs--;
    else if (["bad_message", "bad_arguments", "unknown_command", "not_allowed"].includes(code)) wrong.push(`${JSON.stringify({ type, ...args })}: ${code}`);
    return ended;
  };
  const watch = <T>(select: (state: DeckhandState) => T, equality: (a: T, b: T) => boolean = Object.is) => {
    const one = { value: select(store.getState()) };
    store.subscribeWithSelector(select, (value) => void (one.value = value), equality);
    return one;
  };
  /** All that is under way comes to its end, but for what a test holds back (`LATER`). */
  const settle = async (ms = 20) => {
    await core.clock.pass(ms);
    if (wrong.length) throw new Error(wrong.join("\n"));
    core.check();
  };
  window.start();
  await settle();
  return { core, link, store, settle, deckhand: { store, command, watch }, lib };
}
