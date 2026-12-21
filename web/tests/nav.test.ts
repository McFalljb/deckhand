// A notification's destination (src/app/nav.ts): the hash a push tap opens (a link, a hashchange,
// the service worker's message for the URL already showing) becomes the core command that shows it
// run once and only while this page has the view (store/connection.ts): a reconnect or a wake alone
// never moves control. And the replica those commands change (state.ts).

import fc from "fast-check";
import { Store } from "../src/state.ts";
import { test } from "node:test";
import assert from "node:assert/strict";
import { listenRoutes, PendingRoute, routeCommand, SW_NAVIGATE, takeRoute } from "../src/app/nav.ts";
import { canAct, connectionNext } from "../src/store/connection.ts";
import { initialState } from "../src/store/store.ts";

// A window and service worker whose events the test sends.
function page(hash = "") {
  const target = () => {
    const ls = new Map<string, Set<(e: any) => void>>();
    return {
      addEventListener: (t: string, f: (e: any) => void) => void (ls.get(t) ?? ls.set(t, new Set()).get(t)!).add(f),
      removeEventListener: (t: string, f: (e: any) => void) => void ls.get(t)?.delete(f),
      send: (t: string, e: any = {}) => ls.get(t)?.forEach((f) => f(e)),
    };
  };
  return { win: { ...target(), location: { hash } }, sw: target() };
}

test("routes: a push's URL hash is the core command that shows it; anything else is none", () => {
  for (const [hash, cmd] of [
    ["#s/5", { type: "focus_session", session: 5 }],
    ["s/42", { type: "focus_session", session: 42 }],
    ["#deck", { type: "show_no_session" }],
    ["", null],
    ["#jobs", null],
    ["#s/abc", null],
    ["#s/0", null],
    ["#s/-3", null],
    ["#s/1.5", null],
    ["#s/99999999999999999", null],
  ] as const) {
    assert.deepEqual(routeCommand(hash), cmd, hash);
  }
});

test("every way a push tap reaches the page: a hashchange, the service worker's message; unlistened, none", () => {
  const p = page("#s/9");
  const got: string[] = [];
  const unlisten = listenRoutes(p.win, p.sw, (h) => got.push(h));
  p.win.location.hash = "#s/7";
  p.win.send("hashchange");
  p.sw.send("message", { data: { type: SW_NAVIGATE } }); // the URL already showing
  p.sw.send("message", { data: { type: "other" } });
  assert.deepEqual(got, ["#s/7", "#s/7"]);
  unlisten();
  p.win.send("hashchange");
  p.sw.send("message", { data: { type: SW_NAVIGATE } });
  assert.equal(got.length, 2, "unlistened");
});

// The page's rule (App.tsx usePage): a destination runs when the page has the view, which comes
// back only after the user's own take. Every sequence of offers, losses, reconnects and user
// takes: a command goes only while this page has the view, at most once per offer, the latest one.
test("a destination waits for the view: never sent by a reconnect alone, once after the user's take", () => {
  const sometimes = { sentNow: 0, heldWithoutView: 0, reconnectNoSend: 0, sentAfterTake: 0 };
  const op = fc.oneof(
    fc.record({ k: fc.constant("offer" as const), hash: fc.constantFrom("#s/5", "#s/8", "#deck", "#jobs") }),
    fc.constant({ k: "lose" as const }),
    fc.constant({ k: "reconnect" as const }),
    fc.constant({ k: "take" as const }),
  );
  fc.assert(
    fc.property(fc.array(op, { maxLength: 12 }), (ops) => {
      let conn = connectionNext(initialState().connection, { kind: "up" });
      const route = new PendingRoute();
      let want: object | null = null; // the reference: the latest offered destination not yet sent
      const sent: object[] = [];
      const step = () => {
        const has = canAct(conn);
        const cmd = route.take(has);
        if (cmd) sent.push(cmd);
        // always: a send only with the view, and it is the latest destination
        if (cmd) {
          assert.ok(has);
          assert.deepEqual(cmd, want);
          want = null;
        }
        if (!has && want) sometimes.heldWithoutView++;
        assert.equal(route.waiting, want !== null);
        return cmd;
      };
      for (const o of ops) {
        if (o.k === "offer") {
          route.offer(o.hash);
          want = routeCommand(o.hash);
          if (step()) sometimes.sentNow++;
        } else if (o.k === "lose") {
          conn = connectionNext(conn, { kind: "displaced", by: "" });
          step();
        } else if (o.k === "reconnect") {
          // the link came up again on its own: the view stays lost
          const wasOwner = conn.owner;
          conn = connectionNext(connectionNext(conn, { kind: "reconnecting", why: "" }), { kind: "up" });
          const cmd = step();
          if (!wasOwner) {
            assert.equal(cmd, null, "a reconnect alone sends nothing");
            assert.equal(conn.owner, false);
            if (want) sometimes.reconnectNoSend++;
          }
        } else {
          conn = connectionNext(connectionNext(conn, { kind: "take" }), { kind: "up" });
          if (step()) sometimes.sentAfterTake++;
        }
      }
    }),
    { seed: 14, numRuns: 400 },
  );
  for (const [k, n] of Object.entries(sometimes)) assert.ok(n > 0, k);
});

// Review W14 r1: a destination taken leaves the URL, so a reload (a core update, Reload page) never
// moves the shared view back to an old notification's session. Without the view nothing is taken
// and the hash stays for the user's take.
test("a taken destination clears the hash (pathname and search kept): a reload runs nothing again", () => {
  const replaced: any[] = [];
  const win = {
    location: { hash: "#s/5", pathname: "/app", search: "?x=1" },
    history: {
      replaceState(state: unknown, title: string, url: string) {
        replaced.push([state, title, url]);
        win.location.hash = url.includes("#") ? url.slice(url.indexOf("#")) : "";
      },
    },
  };
  const route = new PendingRoute();
  route.offer(win.location.hash);
  assert.equal(takeRoute(route, false, win), null, "no view: nothing taken");
  assert.equal(win.location.hash, "#s/5", "kept for the user's take");
  assert.deepEqual(replaced, []);
  assert.deepEqual(takeRoute(route, true, win), { type: "focus_session", session: 5 });
  assert.deepEqual(replaced, [[null, "", "/app?x=1"]]);
  assert.equal(win.location.hash, "");
  // the page reloads: the same URL offers nothing
  const again = new PendingRoute();
  again.offer(win.location.hash);
  assert.equal(again.waiting, false);
  assert.equal(takeRoute(again, true, win), null);
  assert.equal(replaced.length, 1, "nothing taken, the URL left alone");
});

test("replica: tab edits and focus survive deltas and reconnects", () => {
  // The first tab of each session is permanent; opening the second focuses it.
  const initial = () => ({ current: 1, focus: [0, 10, 20], extra: new Set<number>(), version: 1, stale: false });
  type Model = ReturnType<typeof initial>;
  type Replica = { store: Store };
  const sessions = (m: Model) => ({
    current_session: m.current,
    open_sessions: [1, 2].map((id) => ({ id, project_id: id, active_tab: m.focus[id] })),
  });
  function reset(m: Model, p: Replica) {
    Object.assign(m, initial());
    const state = { sessions: sessions(m), projects: { selected_project: 1 }, "tabs:1": [{ id: 10 }], "tabs:2": [{ id: 20 }] };
    assert.ok(p.store.applyFull({ version: 1, state }));
  }
  function validateState(m: Model, p: Replica) {
    const s = p.store;
    assert.deepEqual([s.version, s.stale, s.ready], [m.version, m.stale, true]);
    assert.equal(s.sections.get("sessions").current_session, m.current);
    assert.equal(s.sections.get("projects")?.selected_project, m.current);
    const open: { id: number; active_tab: number }[] = s.sections.get("sessions").open_sessions;
    assert.deepEqual(open.map((x) => x.id), [1, 2]);
    for (const id of [1, 2]) {
      const ids = s.sections.get(`tabs:${id}`).map((t: { id: number }) => t.id);
      assert.deepEqual(ids, m.extra.has(id) ? [10 * id, 10 * id + 1] : [10 * id]);
      assert.equal(open.find((x) => x.id === id)?.active_tab, m.focus[id]);
      assert.deepEqual((s.sections.get(`panels:${id * 10 + 1}`) ?? []).map((x: { id: string }) => x.id), m.extra.has(id) ? ["tasks"] : []);
    }
  }
  const sometimes = { add: 0, remove: 0, switch: 0, delta: 0, reconnect: 0, reset: 0, refused: 0, noop: 0 };
  const ops = fc.constantFrom("add", "remove", "switch", "disconnect", "full", "refuse");
  const command = fc.tuple(ops, fc.constantFrom(1, 2)).map(([op, id]): fc.Command<Model, Replica> => ({
    toString: () => `${op}(${id})`,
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
      validateState(m, p);
    },
  }));
  fc.assert(fc.property(fc.commands([command], { maxCommands: 30, size: "max" }), (commands) => {
    fc.modelRun(() => {
      const model = initial(), real = { store: new Store() };
      reset(model, real);
      return { model, real };
    }, commands);
  }), { seed: 2026, numRuns: 40 });
  for (const [branch, n] of Object.entries(sometimes)) assert.ok(n, branch);
});
