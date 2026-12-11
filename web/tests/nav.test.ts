// The page's routes (src/app/nav.ts): every way to one (a click's go, a link or push tap's
// hashchange, a push tap for the route already showing: the service worker's message) shows it
// and closes this page's Atlas over it, on a desktop as on a phone.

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
