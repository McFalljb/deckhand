import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import { applyViews, createDeckhandStore, createStore, shallow, type DeckhandState, type DeckhandStore } from "./store.js";

/** Views, as far as a test of the store goes by them. */
const VIEWS = {
  sessions: { ses_1: { title: "One" }, ses_2: { title: "Two" } },
  settings: { theme: "deckhand" },
  notifications: { unread: 0, rows: [] },
  attention: { rows: [], proposals: 0, mail: 0 },
} as any;

const ready = () => {
  const store = createDeckhandStore();
  applyViews(VIEWS, true, store);
  return store;
};

/** Counts what a view selecting `selector` would be told. */
const watch = <T>(store: DeckhandStore, selector: (state: DeckhandState) => T, equality?: (a: T, b: T) => boolean) => {
  const seen: T[] = [];
  store.subscribeWithSelector(selector, (value) => seen.push(value), equality);
  return seen;
};

describe("createStore", () => {
  test("merges partials, replaces on request, and says nothing when nothing changed", () => {
    const store = createStore<{ a: number; b?: number }>(() => ({ a: 1, b: 2 }));
    const calls: unknown[] = [];
    const stop = store.subscribe((state, previous) => calls.push([state, previous]));
    store.setState({ a: 2 });
    store.setState((state) => ({ a: state.a + 1 }));
    expect(store.getState()).toEqual({ a: 3, b: 2 });
    expect(calls).toEqual([[{ a: 2, b: 2 }, { a: 1, b: 2 }], [{ a: 3, b: 2 }, { a: 2, b: 2 }]]);
    store.setState((state) => state);
    expect(calls.length).toBe(2);
    store.setState({ a: 9 }, true);
    expect(store.getState()).toEqual({ a: 9 });
    expect(store.getInitialState()).toEqual({ a: 1, b: 2 });
    stop();
    store.setState({ a: 0 });
    expect(calls.length).toBe(3);
  });

  test("the initializer gets the store to act on", () => {
    const store = createStore<{ n: number; add: () => void }>((set, get) => ({ n: 0, add: () => set({ n: get().n + 1 }) }));
    store.getState().add();
    expect(store.getState().n).toBe(1);
  });

  test("a listener that throws does not keep the news from the others", () => {
    const store = createStore(() => ({ n: 0 }));
    const seen: number[] = [];
    store.subscribe(() => { throw new Error("a broken panel"); });
    store.subscribe((state) => seen.push(state.n));
    expect(() => store.setState({ n: 1 })).toThrow("a broken panel");
    expect(seen).toEqual([1]);
  });

  test("a change made by a listener reaches each selector once, and last", () => {
    const store = createStore(() => ({ a: 0, b: 0 }));
    const seen: number[] = [];
    store.subscribeWithSelector((s) => s.a, (a) => store.setState({ b: a * 10 }));
    store.subscribeWithSelector((s) => s.b, (b) => seen.push(b));
    store.setState({ a: 1 });
    expect(seen).toEqual([10]);
  });
});

describe("a change made by a listener", () => {
  test("reaches everyone after the change it answers, each from the state before it", () => {
    const store = createStore(() => ({ a: 0, b: 0 }));
    const first: unknown[] = [];
    const second: unknown[] = [];
    store.subscribe((state, previous) => {
      first.push([previous, state]);
      if (state.a === 1 && state.b === 0) store.setState({ b: 10 });
    });
    store.subscribe((state, previous) => second.push([previous, state]));
    store.setState({ a: 1 });
    const causal = [[{ a: 0, b: 0 }, { a: 1, b: 0 }], [{ a: 1, b: 0 }, { a: 1, b: 10 }]];
    expect(second).toEqual(causal);
    expect(first).toEqual(causal);
    expect(store.getState()).toEqual({ a: 1, b: 10 });
  });

  test("chains of them stay in order, also when one listener throws", () => {
    const store = createStore(() => ({ n: 0 }));
    const seen: number[][] = [];
    store.subscribe((state) => {
      if (state.n < 5) store.setState({ n: state.n + 1 });
      if (state.n === 2) throw new Error("a broken panel");
    });
    store.subscribe((state, previous) => seen.push([previous.n, state.n]));
    expect(() => store.setState({ n: 1 })).toThrow("a broken panel");
    expect(seen).toEqual([[0, 1], [1, 2], [2, 3], [3, 4], [4, 5]]);
    store.setState({ n: 9 }); // the error did not leave it waiting
    expect(seen.at(-1)).toEqual([5, 9]);
  });

  test("is told to who listened when it was made, and is still listening", () => {
    const store = createStore(() => ({ n: 0 }));
    const late: number[][] = [];
    const left: number[] = [];
    let once = true;
    store.subscribe(() => {
      if (!once) return;
      once = false;
      store.setState({ n: 2 });
      stop();
      store.subscribe((state, previous) => late.push([previous.n, state.n]));
    });
    const stop = store.subscribe((state) => left.push(state.n));
    store.setState({ n: 1 });
    expect([late, left]).toEqual([[], []]);
    store.setState({ n: 3 });
    expect(late).toEqual([[2, 3]]);
  });
});

test("shallow tells apart what looks empty from outside", () => {
  class Point { constructor(readonly x: number) {} }
  const o = {};
  const equal: [unknown, unknown][] = [
    [[], []], [[1, NaN], [1, NaN]], [new Array(2), new Array(2)], [{ a: NaN, o }, { a: NaN, o }], [{}, {}],
    [new Set([1, NaN]), new Set([NaN, 1])], [new Map([["a", o]]), new Map([["a", o]])], [new Map(), new Map()], [null, null], [NaN, NaN],
  ];
  const different: [unknown, unknown][] = [
    [[], new Array(2)], [new Array(1), new Array(2)], [new Array(1), [undefined]], [[, 1], [undefined, 1]], [[1], [2]], [[0], [-0]],
    [new Set([1]), new Set([2])], [new Set(), new Set([1])], [new Set([{}]), new Set([{}])],
    [new Map([["a", 1]]), new Map([["a", 2]])], [new Map([["a", undefined]]), new Map([["b", undefined]])], [new Map([["a", 1]]), new Map()],
    [new Map(), new Set()], [new Map(), {}], [new Set(), []], [[], {}],
    [new Date(1), new Date(2)], [new Date(1), {}], [/a/, /b/], [/a/, /a/g], [new Point(1), new Point(2)], [new Point(1), { x: 1 }],
    [null, {}], [null, undefined], [{ a: undefined }, { b: undefined }], [{ a: undefined }, {}], [{ a: {} }, { a: {} }],
  ];
  for (const [a, b] of equal) expect([a, b, shallow(a, b), shallow(b, a)]).toEqual([a, b, true, true]);
  for (const [a, b] of different) expect([a, b, shallow(a, b), shallow(b, a)]).toEqual([a, b, false, false]);
  const day = new Date(1);
  expect(shallow(day, day)).toBe(true);
});

describe("selector isolation", () => {
  test("the listener gets the value and the one before; unsubscribing ends it", () => {
    const store = ready();
    const calls: unknown[] = [];
    const stop = store.subscribeWithSelector((s) => s.views.notifications!.unread, (now, before) => calls.push([now, before]));
    applyViews({ notifications: { unread: 5, rows: [] } }, false, store);
    stop();
    applyViews({ notifications: { unread: 6, rows: [] } }, false, store);
    expect(calls).toEqual([[5, 0]]);
  });

  test("shallow keeps a selector that builds an object quiet", () => {
    const store = ready();
    const pick = (s: DeckhandState) => ({ settings: s.views.settings, one: (s.views.sessions as any).ses_1 });
    const loud = watch(store, pick);
    const quiet = watch(store, pick, shallow);
    applyViews({ sessions: { ses_2: { title: "Renamed" } } } as any, false, store);
    expect([loud.length, quiet.length]).toEqual([1, 0]);
    applyViews({ settings: { theme: "warm" } } as any, false, store);
    expect(quiet).toEqual([{ settings: { theme: "warm" }, one: { title: "One" } }] as any);
  });

  /** Every subset of the views moved by one message: each subscriber hears exactly of its own. */
  test("a message tells the subscribers of the views in it, once each, and no others", () => {
    const names = Object.keys(VIEWS);
    for (let mask = 0; mask < 1 << names.length; mask++) {
      const store = ready();
      const heard = names.map((name) => watch(store, (s) => (s.views as any)[name]));
      const all = watch(store, (s) => s);
      const moved = names.filter((_, i) => mask & (1 << i));
      applyViews(Object.fromEntries(moved.map((name) => [name, { ...VIEWS[name], touched: {} }])) as any, false, store);
      expect(heard.map((h) => h.length)).toEqual(names.map((_, i) => (mask >> i) & 1));
      expect(all.length).toBe(1); // one pass for the whole message
    }
  });

  test("the core never writes the window's own slices, and all there are take the place of what was", () => {
    const store = ready();
    const mods = { items: [{ id: "clock", hash: "ab", caps: ["display"] }] };
    store.setState({ ui: { palette: true }, mods });
    applyViews({ ui: { palette: false }, mods: {}, settings: { theme: "warm" } } as any, true, store);
    expect([store.getState().ui, store.getState().mods]).toEqual([{ palette: true }, mods]);
    expect(store.getState().views.sessions).toBeUndefined();
  });
});

test("the views are what the core's own copy is, after every step that Rust made up, and a row that didn't move stays the same object", () => {
  // (crates/deckhand-protocol/src/replica_cases.rs. A panel never gets the questions, so the store knows no rows of them.)
  const cases: { of: string[]; steps: any[] }[] = JSON.parse(readFileSync(`${import.meta.dir}/../../../web/tests/replica.cases.json`, "utf8"));
  const played = { whole: 0, moved: 0, same: 0 };
  for (const { of, steps } of cases.filter(({ of }) => !of.includes("confirmations"))) {
    const store = createDeckhandStore();
    for (const { taken, full, bytes, delta, views } of steps) {
      if (!taken) continue; // the window's copy refuses it, and asks for everything
      const before = store.getState().views as any, kept = JSON.stringify(before), all = full?.views ?? (bytes && JSON.parse(bytes));
      applyViews(all ?? delta.moved, Boolean(all), store);
      const now = store.getState().views as any;
      played[all ? "whole" : "moved"]++;
      expect(now).toEqual(all ?? views);
      expect(JSON.stringify(before)).toBe(kept);
      const name = ["projects", "sessions", "tabs", "agents", "docs", "services", "chat", "plugins"].find((name) => !all && before[name] && delta.moved[name]);
      for (const id of name ? Object.keys(before[name]) : []) if (!Object.hasOwn(delta.moved[name!], id)) (expect(now[name!][id]).toBe(before[name!][id]), played.same++);
    }
  }
  for (const times of Object.values(played)) expect(times).toBeGreaterThan(10);
  const store = createDeckhandStore();
  applyViews(JSON.parse('{"docs":{"doc_1":{"rev":1},"doc_2":{"rev":1}},"start":{"last":1}}'), true, store);
  const [one, two] = ["doc_1", "doc_2"].map((id) => watch(store, (s) => (s.views.docs as any)[id]));
  applyViews(JSON.parse('{"docs":{"doc_2":{"rev":2},"__proto__":{"rev":3}}}'), false, store);
  expect([one, two]).toEqual([[], [{ rev: 2 }]]);
  expect([Object.keys(store.getState().views.docs!), Object.getPrototypeOf(store.getState().views.docs)]).toEqual([["doc_1", "doc_2", "__proto__"], Object.prototype]);
  applyViews({ plugins: { tidy: { data: { k: 1 } } } } as any, false, store);
  const { data } = store.getState().views.plugins!.tidy!;
  applyViews({ plugins: { tidy: { shown: {} } } } as any, false, store);
  expect(store.getState().views.plugins!.tidy!.data).toBe(data);
});

test("runs in a bare ECMAScript realm, as QuickJS is", async () => {
  const built = await Bun.build({ entrypoints: [`${import.meta.dir}/store.js`], format: "cjs", target: "browser" });
  const module = { exports: {} as typeof import("./store.js") };
  runInNewContext(await built.outputs[0]!.text(), { module, exports: module.exports });
  const { store, applyViews: apply } = module.exports;
  apply(VIEWS, true);
  expect(Object.keys(store.getState().views)).toEqual(Object.keys(VIEWS));
});
