// The view stream into the store. The contract (docs/PROTOCOL.md, "View stream"): view.full gives
// every selector, view.delta the ones that moved, each whole; so after any sequence the slices are
// exactly the last value sent for each selector. And who has the view (§5b): one viewer, never taken
// back without the user.

import { test } from "node:test";
import assert from "node:assert/strict";
import fc from "fast-check";
import { applyViewDelta, applyViewFull, clearViews, createAppStore, initialState, patch, share, VIEW_NAMES } from "../src/store/store.ts";
import { canAct, connectionNext, stillMine, type ConnectionEvent } from "../src/store/connection.ts";
import { ViewStream } from "../src/net/view.ts";
import type { Connection } from "../src/store/types.ts";

const plain = (v: unknown) => JSON.parse(JSON.stringify(v));
const slices = (store: ReturnType<typeof createAppStore>) => Object.fromEntries(VIEW_NAMES.map((n) => [n, plain(store.getState()[n])]));

const value = fc.dictionary(fc.constantFrom("items", "open", "unread", "__proto__", "a"), fc.oneof(fc.jsonValue({ maxDepth: 3 }), fc.array(fc.record({ id: fc.nat(4), title: fc.constantFrom("x", "y") }), { maxLength: 4 })), { maxKeys: 4, noNullPrototype: true }).map(plain);
const views = fc.dictionary(fc.constantFrom(...VIEW_NAMES, "library", "tools"), value, { maxKeys: 6, noNullPrototype: true });
const message = fc.oneof(
  { weight: 1, arbitrary: fc.record({ type: fc.constant("full" as const), views }) },
  { weight: 5, arbitrary: fc.record({ type: fc.constant("delta" as const), views, stale: fc.boolean() }) },
  { weight: 1, arbitrary: fc.record({ type: fc.constant("bad" as const), views: fc.constantFrom<any>(null, [], 3, { jobs: null }, { jobs: [] }, { jobs: "x", sessions: {} }), rev: fc.constantFrom<any>(1, 99, -1, 1.5, "2", undefined) }) },
);

test("any sequence of view.full, view.delta and malformed messages: each slice is the last value the core sent for it", () => {
  const sometimes = { full: 0, delta: 0, stale: 0, refused: 0, early: 0, dropped: 0 };
  fc.assert(
    fc.property(fc.array(message, { maxLength: 14 }), (messages) => {
      const store = createAppStore();
      const empty = Object.fromEntries(VIEW_NAMES.map((n) => [n, {}]));
      let model: Record<string, unknown> = { ...empty };
      let rev = 0, started = false;
      for (const m of messages) {
        const before = store.getState();
        const known = Object.fromEntries(Object.entries(m.views ?? {}).filter(([k]) => (VIEW_NAMES as readonly string[]).includes(k)));
        if (m.type === "full") {
          assert.ok(applyViewFull(store, { rev: ++rev, views: m.views }));
          if (Object.keys(model).some((k) => Object.keys(model[k] as object).length && !(k in known))) sometimes.dropped++;
          model = { ...empty, ...known };
          started = true;
          sometimes.full++;
        } else if (m.type === "delta") {
          if (!started) {
            assert.equal(applyViewDelta(store, { rev: 1, views: m.views }), false, "only after a view.full");
            sometimes.early++;
          } else if (m.stale) {
            assert.ok(applyViewDelta(store, { rev: rev - 1, views: m.views }));
            assert.equal(store.getState(), before, "a leftover of an earlier stream changes nothing");
            sometimes.stale++;
          } else {
            assert.ok(applyViewDelta(store, { rev: ++rev, views: m.views }));
            model = { ...model, ...known };
            sometimes.delta++;
          }
        } else {
          assert.equal(applyViewFull(store, { rev: m.rev, views: m.views }), false);
          const leftover = m.rev < rev && m.rev === 1 && typeof m.views === "object" && m.views && !Array.isArray(m.views);
          assert.equal(applyViewDelta(store, { rev: m.rev, views: m.views }), !!leftover);
          assert.equal(store.getState(), before, "a malformed message changes nothing");
          sometimes.refused++;
        }
        assert.deepEqual(slices(store), plain(model));
      }
    }),
    { seed: 5, numRuns: 500 },
  );
  for (const [k, n] of Object.entries(sometimes)) assert.ok(n > 0, k);
});

test("a delta touches only the slices whose value moved, and in them only the rows that did", () => {
  const sometimes = { same: 0, moved: 0 };
  fc.assert(
    fc.property(views, views, (a, b) => {
      const store = createAppStore();
      applyViewFull(store, { rev: 1, views: a });
      const before = store.getState();
      applyViewDelta(store, { rev: 2, views: plain(b) });
      const after = store.getState();
      for (const n of VIEW_NAMES) {
        const equal = JSON.stringify(before[n]) === JSON.stringify(after[n]);
        if (!(n in b)) assert.equal(after[n], before[n], `${n} was not sent`);
        if (after[n] === before[n]) sometimes.same++;
        else {
          assert.ok(!equal, `${n}: an equal value keeps its object`);
          sometimes.moved++;
        }
      }
      for (const own of ["replica", "connection", "ui", "web_result"] as const) assert.equal(after[own], before[own]);
    }),
    { seed: 6, numRuns: 400 },
  );
  assert.ok(sometimes.same && sometimes.moved);
  // rows: one of three changes
  const store = createAppStore();
  const rows = (t: string) => ({ jobs: { unread: 0, items: [{ id: "a", name: "A" }, { id: "b", name: t }, { id: "c", name: "C" }] } });
  applyViewFull(store, { rev: 1, views: rows("B") });
  const was = store.getState().jobs.items!;
  applyViewDelta(store, { rev: 2, views: rows("B2") });
  const now = store.getState().jobs.items!;
  assert.deepEqual([now[0] === was[0], now[1] === was[1], now[2] === was[2]], [true, false, true]);
});

test("a subscriber to one slice hears nothing of another's change", () => {
  const store = createAppStore();
  applyViewFull(store, { rev: 1, views: { jobs: { unread: 1 }, atlas: { pending: 0 } } });
  let heard = 0;
  let jobs = store.getState().jobs;
  store.subscribe((s) => {
    if (s.jobs !== jobs) (jobs = s.jobs), heard++;
  });
  applyViewDelta(store, { rev: 2, views: { atlas: { pending: 1 }, jobs: { unread: 1 } } });
  patch(store, "ui", { drawer: "tabs" });
  assert.equal(heard, 0);
  applyViewDelta(store, { rev: 3, views: { jobs: { unread: 2 } } });
  assert.equal(heard, 1);
  const s = store.getState();
  patch(store, "ui", { drawer: "tabs" });
  assert.equal(store.getState(), s, "the same value again is no change");
});

test("share: equal to next, reusing previous; never writes either", () => {
  fc.assert(
    fc.property(fc.jsonValue(), fc.jsonValue(), (u, v) => {
      const a = plain(u), b = plain(v); // as JSON gives them
      const [x, y] = [JSON.stringify(a), JSON.stringify(b)];
      assert.deepEqual(share(a, b), b);
      assert.equal(share(a, JSON.parse(x)), a);
      assert.deepEqual([JSON.stringify(a), JSON.stringify(b)], [x, y]);
    }),
    { seed: 7, numRuns: 500 },
  );
});

// ---- the stream on its link ----

function wire(up = true) {
  const sent: any[] = [];
  const on = new Map<string, (m: any) => void>();
  return { sent, on, link: { up, sendJson: (m: any) => (sent.push(m), true), onJson: (t: string, f: any) => (on.set(t, f), () => on.delete(t)) } };
}

test("subscribe: the page's width as its profile, again when it crosses 768 px; the other width's late view.full is not shown", () => {
  const w = wire();
  const store = createAppStore();
  const s = new ViewStream(w.link as any, store);
  s.setProfile("compact");
  assert.deepEqual(w.sent, [], "nothing before the link is up");
  s.start();
  assert.deepEqual(w.sent, [{ type: "view.subscribe", profile: "compact", platform: "web" }]);
  w.on.get("view.full")!({ rev: 1, profile: "compact", views: { jobs: { unread: 1 } } });
  s.setProfile("compact");
  assert.equal(w.sent.length, 1, "no change, no message");
  s.setProfile("desktop");
  assert.deepEqual(w.sent[1], { type: "view.subscribe", profile: "desktop", platform: "web" });
  assert.equal(store.getState().jobs.unread, 1, "what is shown stays until the new one comes");
  w.on.get("view.full")!({ rev: 2, profile: "compact", views: { jobs: { unread: 5 } } });
  assert.equal(store.getState().jobs.unread, 1);
  w.on.get("view.full")!({ rev: 2, profile: "desktop", views: { jobs: { unread: 2 } } });
  assert.equal(store.getState().jobs.unread, 2);
});

test("a delta that cannot be read asks for a view.full once; after the link went nothing more is taken", () => {
  const w = wire();
  const store = createAppStore();
  const s = new ViewStream(w.link as any, store);
  s.start();
  const full = w.on.get("view.full")!, delta = w.on.get("view.delta")!;
  delta({ rev: 1, views: { jobs: { unread: 9 } } });
  assert.equal(w.sent.length, 1, "a delta before the full is nobody's");
  full({ rev: 1, profile: "desktop", views: {} });
  delta({ rev: 2, views: { jobs: null } });
  delta({ rev: 3, views: { jobs: null } });
  assert.equal(w.sent.length, 2);
  full({ rev: 3, profile: "desktop", views: { jobs: { unread: 3 } } });
  s.stop();
  delta({ rev: 4, views: { jobs: { unread: 4 } } });
  assert.equal(store.getState().jobs.unread, 3, "stale, and kept on screen");
  full({ rev: 5, profile: "desktop", views: "no" });
  assert.equal(store.getState().connection.viewError, "");
  s.start();
  full({ rev: 5, profile: "desktop", views: "no" });
  assert.notEqual(store.getState().connection.viewError, "", "the page says it could not read it");
  clearViews(store);
  assert.deepEqual([store.getState().rev, store.getState().jobs], [null, {}]);
});

// ---- who has the view ----

test("every order of link events and taps: the view is lost at once, and regained only by the user's take", () => {
  const sometimes = { lost: 0, stayedLost: 0, taken: 0, refused: 0, waited: 0, stale: 0 };
  const event = fc.constantFrom<ConnectionEvent>(
    { kind: "connecting" }, { kind: "reconnecting", why: "" }, { kind: "up" }, { kind: "displaced", by: "" }, { kind: "displaced", by: "Viewed in Phone" }, { kind: "stopped", why: "off" }, { kind: "unpaired" }, { kind: "take" }, { kind: "wait" },
  );
  fc.assert(
    fc.property(fc.array(event, { maxLength: 20 }), (events) => {
      let c: Connection = initialState().connection;
      let owner = true, asked = false; // the reference
      for (const e of events) {
        const before = c;
        c = connectionNext(c, e);
        if (e.kind === "take") asked = true;
        else if (e.kind === "up") {
          if (!owner && asked) sometimes.taken++;
          else if (!owner) sometimes.stayedLost++;
          owner ||= asked;
          asked = false;
        } else if (e.kind === "displaced" || e.kind === "stopped" || e.kind === "unpaired") {
          if (asked && !owner) sometimes.refused++;
          if (owner) sometimes.lost++;
          owner = asked = false;
        }
        assert.equal(c.owner, owner);
        assert.equal(canAct(c), owner && c.phase === "up", "acts only up and with the view");
        if (c.phase === "up") assert.ok(c.owner, "never up without the view");
        if (c.waiting) assert.ok(c.phase !== "up" && !c.owner), sometimes.waited++;
        assert.ok(c.epoch >= before.epoch);
        assert.equal(c.epoch !== before.epoch, c.owner !== before.owner, "an epoch per change of owner");
        // a decision begun before the view went is not good after it came back
        if (canAct(before) && !canAct(c)) assert.equal(stillMine(c, before.epoch), false);
        if (canAct(c) && c.epoch !== before.epoch) assert.equal(stillMine(c, before.epoch), false), sometimes.stale++;
      }
    }),
    { seed: 9, numRuns: 1500 },
  );
  for (const [k, n] of Object.entries(sometimes)) assert.ok(n > 0, k);
});
