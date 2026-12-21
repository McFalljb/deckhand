import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import { applyViewDelta, applyViewFull, createDeckhandStore, createStore, shallow, type DeckhandState, type DeckhandStore, type ViewSlice } from "./store.js";

const full = (views: object, rev = 1) => ({ v: 1, type: "view.full", rev, profile: "desktop", platform: "macos", bundled_only: ["library"], views }) as const;
const delta = (views: object, rev = 2) => ({ v: 1, type: "view.delta", rev, views }) as const;

const VIEWS = {
  workspaces: { selected: 1, items: [{ id: 1, name: "deckhand" }] },
  sessions: { current: 7, count: 2, open: [{ id: 7, title: "One" }, { id: 8, title: "Two" }] },
  settings: { theme: "deckhand", appearance: "system" },
  jobs: { unread: 0, items: [] },
};

const ready = () => {
  const store = createDeckhandStore();
  applyViewFull(full(VIEWS), store);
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

describe("selector isolation", () => {
  test("a sessions change tells no settings or workspaces subscriber, and its own exactly once", () => {
    const store = ready();
    const settings = watch(store, (s) => s.settings);
    const workspaces = watch(store, (s) => s.workspaces);
    const sessions = watch(store, (s) => s.sessions);
    store.setState((s) => ({ sessions: { ...s.sessions, count: 3 } }));
    expect([settings.length, workspaces.length, sessions.length]).toEqual([0, 0, 1]);
    store.setState((s) => ({ settings: { ...s.settings, theme: "warm" } }));
    expect([settings.length, workspaces.length, sessions.length]).toEqual([1, 0, 1]);
  });

  test("the listener gets the value and the one before; unsubscribing ends it", () => {
    const store = ready();
    const calls: unknown[] = [];
    const stop = store.subscribeWithSelector((s) => s.sessions.count, (now, before) => calls.push([now, before]));
    applyViewDelta(delta({ sessions: { ...VIEWS.sessions, count: 5 } }), store);
    stop();
    applyViewDelta(delta({ sessions: { ...VIEWS.sessions, count: 6 } }), store);
    expect(calls).toEqual([[5, 2]]);
  });

  test("shallow keeps a selector that builds an object quiet", () => {
    const store = ready();
    const pick = (s: DeckhandState) => ({ theme: s.settings.theme, ids: s.workspaces.items });
    const loud = watch(store, pick);
    const quiet = watch(store, pick, shallow);
    applyViewDelta(delta({ jobs: { unread: 1, items: [] } }), store);
    expect([loud.length, quiet.length]).toEqual([1, 0]);
    applyViewDelta(delta({ settings: { theme: "warm", appearance: "system" } }), store);
    expect(quiet).toEqual([{ theme: "warm", ids: VIEWS.workspaces.items as never }]);
  });

  /** Every subset of slices changed by one delta: each subscriber hears exactly of its own. */
  test("a delta tells the subscribers of the selectors in it, once each, and no others", () => {
    const names = Object.keys(VIEWS) as (keyof typeof VIEWS)[];
    for (let mask = 0; mask < 1 << names.length; mask++) {
      const store = ready();
      const heard = names.map((name) => watch(store, (s) => s[name]));
      const all = watch(store, (s) => s);
      const changed = names.filter((_, i) => mask & (1 << i));
      const views = Object.fromEntries(changed.map((name) => [name, { ...VIEWS[name], touched: true }]));
      expect(applyViewDelta(delta(views), store)).toEqual(changed);
      expect(heard.map((h) => h.length)).toEqual(names.map((_, i) => (mask >> i) & 1));
      expect(all.length).toBe(1); // one pass for the whole message (`rev` moved)
    }
  });
});

describe("the core's view stream", () => {
  test("a delta replaces a selector whole, and keeps what did not change inside it", () => {
    const store = ready();
    const [one, two] = store.getState().sessions.open!;
    const row = watch(store, (s) => s.sessions.open?.[0]);
    applyViewDelta(delta({ sessions: { current: 8, open: [{ id: 7, title: "One" }, { id: 8, title: "Renamed" }] } }), store);
    const { sessions } = store.getState();
    expect(sessions).toEqual({ current: 8, open: [{ id: 7, title: "One" }, { id: 8, title: "Renamed" }] }); // `count` is gone
    expect(sessions.open![0]).toBe(one!);
    expect(sessions.open![1]).not.toBe(two!);
    expect(row.length).toBe(0);
  });

  test("structural sharing never changes what is stored", () => {
    const values = [null, 0, "", [], {}, [1], [1, 2], [2, 1], { a: 1 }, { a: undefined }, { b: 1 }, { a: { b: [1] } }, { a: { b: [1, 2] } }, [{ a: 1 }], { 0: 1 }];
    for (const before of values) for (const after of values) {
      const store = createDeckhandStore();
      applyViewFull(full({ jobs: { x: before } }), store);
      const held = store.getState().jobs;
      const expected = JSON.stringify({ x: after });
      const changed = applyViewDelta(delta({ jobs: { x: after } }), store);
      expect(JSON.stringify(store.getState().jobs)).toBe(expected);
      expect(changed.length === 0).toBe(store.getState().jobs === held);
    }
  });

  test("a reconnect's full view that says the same is no news", () => {
    const store = ready();
    const heard = Object.keys(VIEWS).map((name) => watch(store, (s) => s[name as ViewSlice]));
    expect(applyViewFull(full(structuredClone(VIEWS), 40), store)).toEqual([]);
    expect(heard.flat()).toEqual([]);
    expect(store.getState().rev).toBe(40);
  });

  test("a full view empties a selector it no longer has", () => {
    const store = ready();
    expect(applyViewFull(full({ settings: VIEWS.settings }, 1), store).sort()).toEqual(["jobs", "sessions", "workspaces"]);
    expect(store.getState().sessions).toEqual({});
    expect(store.getState().settings).toEqual(VIEWS.settings);
  });

  test("deltas before the first full view, or older than what is shown, are dropped", () => {
    const store = createDeckhandStore();
    expect(applyViewDelta(delta({ jobs: { unread: 1 } }), store)).toEqual([]);
    applyViewFull(full(VIEWS, 10), store);
    expect(applyViewDelta(delta({ jobs: { unread: 9 } }, 9), store)).toEqual([]);
    expect(applyViewDelta(delta({ jobs: { unread: 1 } }, 10), store)).toEqual(["jobs"]);
    // A restarted core counts from the start again.
    applyViewFull(full(VIEWS, 3), store);
    expect(applyViewDelta(delta({ jobs: { unread: 2 } }, 4), store)).toEqual(["jobs"]);
  });

  test("the core never writes the window's own slices", () => {
    const store = ready();
    const mods = { items: [{ id: "clock", hash: "ab", caps: ["display"] }] };
    store.setState({ ui: { palette: true }, mods });
    applyViewFull(full({ ...VIEWS, ui: { palette: false }, mods: {}, rev: 99, setState: 1 }), store);
    applyViewDelta(delta({ ui: {}, mods: {} }), store);
    expect(store.getState().ui).toEqual({ palette: true });
    expect(store.getState().mods).toEqual(mods);
    expect(store.getState().rev).toBe(2);
  });

  test("selectors without a declared type are kept too", () => {
    const store = ready();
    applyViewDelta(delta({ usage: { items: [1] } }), store);
    expect(store.getState().usage).toEqual({ items: [1] });
  });
});

test("the declared fields are the core's", () => {
  const odin = readFileSync(`${import.meta.dir}/../../../src/core/ui_view.odin`, "utf8");
  const types = readFileSync(`${import.meta.dir}/store.d.ts`, "utf8");
  const slices = ["workspaces", "sessions", "desk", "navigation", "status", "settings", "jobs", "atlas", "notifications"];
  for (const name of slices) {
    const core = odin.match(new RegExp(`= \\{"${name}", (?:true|false), \\{([^}]*)\\}`))![1]!.match(/\w+/g)!;
    const slice = types.match(new RegExp(`interface ${name[0]!.toUpperCase()}${name.slice(1)}Slice \\{([^}]*)\\}`))![1]!;
    expect([name, ...[...slice.matchAll(/readonly (\w+)\?:/g)].map((m) => m[1]!).sort()]).toEqual([name, ...core.sort()]);
  }
});

test("runs in a bare ECMAScript realm, as QuickJS is", async () => {
  const built = await Bun.build({ entrypoints: [`${import.meta.dir}/store.js`], format: "cjs", target: "browser" });
  const module = { exports: {} as typeof import("./store.js") };
  runInNewContext(await built.outputs[0]!.text(), { module, exports: module.exports });
  const { store, applyViewFull: apply } = module.exports;
  expect(apply(full(VIEWS))).toEqual(Object.keys(VIEWS));
  expect(store.getState().sessions.count).toBe(2);
});
