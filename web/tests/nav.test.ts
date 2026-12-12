// The page's routes (src/app/nav.ts): every way to one (a click's go, a link or push tap's
// hashchange, a push tap for the route already showing: the service worker's message) shows it
// and closes this page's Atlas over it, on a desktop as on a phone.

import fc from "fast-check";
import { Store } from "../src/state.ts";
import { windowSlice } from "../src/app/windowing.ts";
import { test } from "node:test";
import assert from "node:assert/strict";
import { go, hashFor, listenRoutes, parseHash, routed, SW_NAVIGATE } from "../src/app/nav.ts";
import { NO_OVERLAY } from "./fakedom.ts";

// Root's state as navigate sees it, and a window and service worker whose events the test sends.
function page(hash = "") {
  const st = { route: parseHash(hash), overlay: { ...NO_OVERLAY, atlas: true, panels: 4 }, done: 0 };
  const setters = {
    setRoute: (r: any) => void (st.route = r),
    setOverlay: (f: (o: any) => any) => void (st.overlay = f(st.overlay)),
    done: () => void st.done++,
  };
  const target = () => {
    const ls = new Map<string, Set<(e: any) => void>>();
    return {
      addEventListener: (t: string, f: (e: any) => void) => void (ls.get(t) ?? ls.set(t, new Set()).get(t)!).add(f),
      removeEventListener: (t: string, f: (e: any) => void) => void ls.get(t)?.delete(f),
      send: (t: string, e: any = {}) => ls.get(t)?.forEach((f) => f(e)),
    };
  };
  const win = { ...target(), location: { hash } };
  const sw = target();
  return { st, setters, win, sw };
}

test("routes: the hash read and written back", () => {
  for (const [hash, route, back] of [
    ["#s/5", { screen: "session", session: 5, project: 0 }, "s/5"],
    ["#deck", { screen: "deck", session: 0, project: 0 }, "deck"],
    ["", { screen: "home", session: 0, project: 0 }, ""],
    ["#jobs", { screen: "home", session: 0, project: 0 }, ""],
    ["#s/abc", { screen: "home", session: 0, project: 0 }, ""],
  ] as const) {
    assert.deepEqual(parseHash(hash), route, hash);
    assert.equal(hashFor(parseHash(hash)), back, hash);
  }
});

test("routed: only Atlas closes; no Atlas, the same overlay (no redraw)", () => {
  assert.deepEqual(routed({ ...NO_OVERLAY, atlas: true, panels: 4 }), { ...NO_OVERLAY, panels: 4 });
  const kept = { ...NO_OVERLAY, panels: 4 };
  assert.equal(routed(kept), kept);
});

test("every way to a route closes Atlas over it: go, a hashchange, the service worker's message", () => {
  const ways: [string, (p: ReturnType<typeof page>) => void, object][] = [
    ["go (a sidebar row, New session, the Bell, Answer)", (p) => go(p.setters, p.win.location, p.st.route, { screen: "session", session: 5 }), { screen: "session", session: 5, project: 0 }],
    ["hashchange (a link, a push tap to another route)", (p) => ((p.win.location.hash = "#s/7"), p.win.send("hashchange")), { screen: "session", session: 7, project: 0 }],
    ["the service worker's message (a push tap to the route showing)", (p) => p.sw.send("message", { data: { type: SW_NAVIGATE } }), { screen: "session", session: 9, project: 0 }],
  ];
  for (const [what, act, route] of ways) {
    const p = page("#s/9");
    const unlisten = listenRoutes(p.win, p.sw, p.setters);
    act(p);
    assert.deepEqual(p.st.route, route, what);
    assert.equal(p.st.overlay.atlas, false, `${what}: Atlas closes`);
    assert.equal(p.st.overlay.panels, 4, `${what}: the Panels sheet stays`);
    assert.equal(p.st.done, 1, `${what}: the first-open landing is over`);
    unlisten();
    p.st.overlay.atlas = true;
    p.win.send("hashchange");
    p.sw.send("message", { data: { type: SW_NAVIGATE } });
    assert.equal(p.st.overlay.atlas, true, `${what}: unlistened`);
  }
  // go writes the hash; another message type does nothing
  const p = page("");
  listenRoutes(p.win, p.sw, p.setters);
  go(p.setters, p.win.location, p.st.route, { screen: "deck" });
  assert.equal(p.win.location.hash, "deck");
  p.st.overlay.atlas = true;
  p.sw.send("message", { data: { type: "other" } });
  assert.equal(p.st.overlay.atlas, true);
});

test("replica: tab edits, focus, routes and visible rows survive deltas and reconnects", () => {
  // The first tab of each session is permanent; opening the second focuses it.
  const initial = () => ({ current: 1, focus: [0, 10, 20], extra: new Set<number>(), version: 1, stale: false });
  type Model = ReturnType<typeof initial>;
  type Replica = ReturnType<typeof page> & { store: Store };
  const sessions = (m: Model) => ({
    current_session: m.current,
    open_sessions: [1, 2].map((id) => ({ id, project_id: id, active_tab: m.focus[id] })),
  });
  function reset(m: Model, p: Replica) {
    Object.assign(m, initial());
    const state = { sessions: sessions(m), projects: { selected_project: 1 }, "tabs:1": [{ id: 10 }], "tabs:2": [{ id: 20 }] };
    assert.ok(p.store.applyFull({ version: 1, state }));
    go(p.setters, p.win.location, p.st.route, { screen: "session", session: 1 });
  }
  function validateState(m: Model, p: Replica, lo: number, hi: number) {
    const s = p.store;
    assert.deepEqual([s.version, s.stale, s.ready], [m.version, m.stale, true]);
    assert.equal(s.currentSession, m.current);
    assert.equal(s.selectedProject, m.current);
    const route = { screen: "session", session: m.current, project: 0 } as const;
    assert.deepEqual(p.st.route, route);
    assert.equal(p.win.location.hash, `s/${m.current}`);
    assert.deepEqual(parseHash(p.win.location.hash), route);
    assert.deepEqual(s.openSessions.map((x) => x.id), [1, 2]);
    for (const id of [1, 2]) {
      const ids = s.tabs(id).map((t) => t.id);
      assert.deepEqual(ids, m.extra.has(id) ? [10 * id, 10 * id + 1] : [10 * id]);
      assert.equal(s.session(id)?.active_tab, m.focus[id]);
      assert.equal(s.tab(m.focus[id])?.session.id, id);
      assert.equal(s.tab(id * 10 + 1)?.session.id, m.extra.has(id) ? id : undefined);
      assert.deepEqual(s.panels(id * 10 + 1).map((x) => x.id), m.extra.has(id) ? ["tasks"] : []);
    }
    // The viewport touches both rows on an edge. Spacers conserve the full height.
    const rows = s.openSessions.flatMap((x) => s.tabs(x.id)).map((t) => ({ h: t.id }));
    const slice = windowSlice(rows, lo, hi);
    const heights = rows.flatMap(({ h }, i) => Array(h).fill(i));
    assert.deepEqual(slice.map((p) => p.i), [...new Set(heights.slice(Math.max(0, lo - 1), hi + 1))]);
    if (slice.length) assert.equal(slice.reduce((n, p) => n + p.before + rows[p.i].h + p.after, 0), heights.length);
  }
  const sometimes = { add: 0, remove: 0, switch: 0, delta: 0, reconnect: 0, reset: 0, refused: 0, noop: 0 };
  const ops = fc.constantFrom("add", "remove", "switch", "disconnect", "full", "refuse");
  const command = fc.tuple(ops, fc.constantFrom(1, 2), fc.nat(65), fc.nat(40)).map(([op, id, lo, width]): fc.Command<Model, Replica> => ({
    toString: () => `${op}(${id},${lo},${width})`,
    check: (m) => op === "full" || op === "disconnect" || op === "refuse" || (!m.stale &&
      (op === "switch" ? m.current !== id : m.extra.has(id) === (op === "remove"))),
    run(m, p) {
      const s = p.store;
      let calls = 0;
      const stop = s.subscribe(() => calls++);
      const noop = op === "disconnect" && m.stale;
      if (op === "refuse") {
        assert.equal(s.applyDelta({ version: 999, sections: null }), false);
        sometimes.refused++;
      } else if (op === "disconnect") {
        s.markStale(true);
        m.stale = true;
        if (noop) sometimes.noop++;
      } else if (op === "full") {
        if (m.stale) sometimes.reconnect++;
        if (m.extra.size) sometimes.reset++;
        reset(m, p);
      } else {
        const sections: Record<string, unknown> = {};
        if (op === "switch") {
          go(p.setters, p.win.location, p.st.route, { session: id });
          m.current = id;
          sections.projects = { selected_project: id };
        } else {
          const first = id * 10;
          if (op === "add") m.extra.add(id);
          else m.extra.delete(id);
          m.focus[id] = op === "add" ? first + 1 : first;
          sections[`tabs:${id}`] = op === "add" ? [{ id: first }, { id: first + 1 }] : [{ id: first }];
          sections[`panels:${first + 1}`] = op === "add" ? [{ id: "tasks", title: "Tasks", rows: [] }] : null;
        }
        sections.sessions = sessions(m);
        assert.ok(s.applyDelta({ version: ++m.version, sections }));
        sometimes[op]++;
        sometimes.delta++;
      }
      stop();
      assert.equal(calls, noop || op === "refuse" ? 0 : 1);
      validateState(m, p, lo, lo + width);
    },
  }));
  fc.assert(fc.property(fc.commands([command], { maxCommands: 30, size: "max" }), (commands) => {
    fc.modelRun(() => {
      const model = initial(), real = { ...page(), store: new Store() };
      reset(model, real);
      return { model, real };
    }, commands);
  }), { seed: 2026, numRuns: 40 });
  for (const [branch, n] of Object.entries(sometimes)) assert.ok(n, branch);
});
