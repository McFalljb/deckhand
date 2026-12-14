// W14 cutover (Release-Plan W14; Deckhand-Handoff/Web-and-Phone.md): the page is a thin shell
// around the core's UI tree, with no screens of its own to maintain beside it.
// 1. Structure: web/src/app holds the shell and its primitives only; no legacy screen file exists
//    and nothing imports one.
// 2. The shell (App.tsx Shell/Main): paired and up, it draws UiTreeHost and nothing else of its own,
//    at a desktop's and a phone's width; unpaired, the pair screen; a core whose tree it cannot draw
//    (no ui_tree_v1, api_mismatch, host_unavailable), the emergency recovery; the confirmation bar
//    outside the tree and above every layer the tree draws; This browser's sheet.
// 3. A split's first pane takes the core's share (its first child's grow weight over all of them)
//    until the user drags it.
// 4. A mirror terminal (a view another pane holds) is a read-only live preview: output shows, but
//    no key, paste, wheel or focus report goes, and never term.resize; an interactive terminal
//    surface still sends all of them.

import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import fc from "fast-check";
import { FakeEvent, flush, loadBundle, makeApp, wait, withDom, type FakeElement } from "./fakedom.ts";
import { Kind } from "../src/wire.ts";

// effects, a fetch's answer and the renders after them
const settle = async () => {
  for (let i = 0; i < 6; i++) await flush();
};

const here = dirname(fileURLToPath(import.meta.url));
const src = join(here, "..", "src");
const appDir = join(src, "app");
const desk = (profile: string) => readFileSync(join(here, "..", "..", "tests", "ui-wire", "w06", `desk_${profile}.jsonl`), "utf8").split("\n").filter(Boolean);

// ---- 1. structure ----

// What web/src/app may hold: the shell and the primitives it, Term.tsx and uitree/ need.
// atlas_wire.gen.ts is no UI: src/core/atlas_wire_test.odin checks it against the core's structs.
const KEPT = ["App.tsx", "Term.tsx", "atlas_wire.gen.ts", "ctx.ts", "icons.tsx", "nav.ts"];
const LEGACY = [
  "Sidebar.tsx", "Deck.tsx", "Phone.tsx", "Overlays.tsx", "Bell.tsx", "Bars.tsx", "TabBars.tsx", "SessionExtras.tsx", "AtlasPage.tsx",
  "Windowed.tsx", "atlas", "bars.ts", "fold.ts", "match.ts", "mods.ts", "phone.ts", "treefilter.ts", "windowing.ts", "atlas_customization.ts", "harness.ts",
];

test("structure: web/src/app is the shell and its primitives; no legacy screen exists or is imported", () => {
  assert.deepEqual(readdirSync(appDir).sort(), [...KEPT].sort());
  for (const f of LEGACY) assert.equal(existsSync(join(appDir, f)), false, `legacy ${f} is back`);
  const files: string[] = [];
  const walk = (d: string) => {
    for (const f of readdirSync(d)) {
      const p = join(d, f);
      if (statSync(p).isDirectory()) walk(p);
      else if (/\.tsx?$/.test(f)) files.push(p);
    }
  };
  walk(src);
  walk(here);
  const stems = LEGACY.map((f) => f.replace(/\.tsx?$/, ""));
  const bad: string[] = [];
  for (const p of files) {
    for (const m of readFileSync(p, "utf8").matchAll(/(?:from\s+|import\s*\(\s*|export\s+[^;]*?from\s+)["']([^"']+)["']/g)) {
      const spec = m[1];
      if (!spec.startsWith(".")) continue;
      const target = relative(appDir, join(dirname(p), spec)).replace(/\\/g, "/");
      if (stems.some((s) => target === s || target.startsWith(s + ".") || target.startsWith(s + "/"))) bad.push(`${relative(src, p)} → ${spec}`);
    }
  }
  assert.deepEqual(bad, [], "an import of a legacy module");
  // the page's entry mounts App.tsx's shell and nothing else
  assert.match(readFileSync(join(src, "main.ts"), "utf8"), /import \{ start \} from "\.\/app\/App\.tsx";/);
});

// ---- the bundle: the shell, the tree's renderer and surfaces, a stand-in terminal ----

// term.ts's stand-in: a TermView recording what the page asks of it; type() is the user typing,
// a wheel report and a phone field's chunk at once (every way bytes leave a terminal).
const TERM = `
const enc = new TextEncoder();
export const views = [];
export function createTerm() {
  const cb = { input: [], plain: [], scroll: [] };
  const v = {
    keyboard: [], mounted: 0, disposed: false, writes: 0,
    mount() { v.mounted++; }, reset() {}, resize() {}, write(_d, done) { v.writes++; done && done(); },
    fit() { return { cols: 100, rows: 30, cellW: 8, cellH: 16 }; },
    scrollToBottom() {}, focus() {}, blur() {},
    setKeyboard(on) { v.keyboard.push(on); }, setCovered() {}, showKeyboard() {}, setScrollReports() {}, stopScroll() {}, setPinch() {},
    screenText() { return ""; }, allText() { return ""; },
    paste(t) { for (const f of cb.input) f(enc.encode(t)); },
    appCursor() { return false; }, setLight() {}, setFontSize() {},
    onInput(f) { cb.input.push(f); }, onScrollInput(f) { cb.scroll.push(f); }, onPlainInput(f) { cb.plain.push(f); },
    onArmed() {}, onDisarm() {}, resetField() {}, onScrollState() {}, onOutput() {}, onPinch() {}, onLink() {},
    dispose() { v.disposed = true; },
    type(s) { const b = enc.encode(s); for (const f of [...cb.input, ...cb.plain, ...cb.scroll]) f(b); },
  };
  views.push(v);
  return v;
}`;
const B = () =>
  loadBundle(
    `export { Shell, Main, recoveryWhy } from "./App.tsx";
export { SurfaceView } from "../uitree/Surfaces.tsx";
export { UiTreeView, growRatio } from "../uitree/Renderer.tsx";
export { UiTreeClient, decodeFull } from "../uitree/store.ts";
export { HandoffGuard } from "../uitree/inspector.ts";
export { views as termViews } from "../term.ts";`,
    TERM,
  );

// One link the page and the tree both use: JSON and frames recorded, terminal channels held.
function wire(store: any, features = ["ui_tree_v1"]) {
  const json: any[] = [];
  const frames: { ch: number; kind: number; payload: Uint8Array }[] = [];
  const runs: any[] = [];
  const handlers = new Map<string, Set<(m: any) => void>>();
  const channels = new Map<number, (f: any) => void>();
  const link: any = {
    up: true,
    serial: 1,
    store,
    status: { kind: "up" },
    features,
    sendJson: (m: any) => (json.push(m), true),
    sendFrame: (ch: number, kind: number, payload: Uint8Array) => void frames.push({ ch, kind, payload }),
    onChannel: (ch: number, fn: ((f: any) => void) | null) => void (fn ? channels.set(ch, fn) : channels.delete(ch)),
    onJson: (type: string, fn: (m: any) => void) => {
      let s = handlers.get(type);
      if (!s) handlers.set(type, (s = new Set()));
      s.add(fn);
      return () => s!.delete(fn);
    },
    run: async (c: any) => (runs.push(c), { ok: true, data: {} }),
    takeBack() {},
    emit: (m: any) => handlers.get(m.type)?.forEach((fn) => fn(m)),
  };
  return { link, json, frames, runs, channels };
}

// An app over that link, its tree client started on a profile.
function paired(b: any, opts: { phone?: boolean; sections?: Record<string, any>; features?: string[] } = {}) {
  const m = makeApp({ phone: opts.phone, sections: opts.sections });
  const w = wire(m.store, opts.features);
  const client = new b.UiTreeClient(w.link, { profile: () => (opts.phone ? "compact" : "desktop"), viewport: () => ({ w: opts.phone ? 390 : 1280, h: 800, scale: 2 }) });
  m.app.link = w.link;
  m.app.run = (c: any) => w.link.run(c);
  m.app.ui = client;
  m.app.unpair = () => void w.runs.push({ type: "unpaired" });
  return { ...m, ...w, client };
}

const shell = (b: any, root: FakeElement, app: any, screen: any = { kind: "main" }, guard = new b.HandoffGuard(true)) =>
  b.render(b.h(b.Shell, { app, screen, reconnecting: false, toasts: [], guard, onPaired: () => {} }), root as any);

// class names only the deleted screens drew: none may come back in what the shell draws
const LEGACY_CLASSES = ["sidebar", "deck", "deck-grid", "phone-screen", "phone-bar", "atlas-page", "tabstrip", "tab-bars", "bell-row", "popover", "windowed", "card", "composer-bar", "panels-sheet"];
const noLegacy = (root: FakeElement, what: string) =>
  assert.deepEqual(root.findAll((e) => LEGACY_CLASSES.some((c) => e.hasClass(c))).map((e) => e.className), [], `${what}: a legacy screen's class`);

// ---- 2. the shell ----

test("paired and up: the shell draws UiTreeHost (desktop and phone widths), never a screen of its own", async () => {
  const b = await B();
  for (const phone of [false, true]) {
    const profile = phone ? "compact" : "desktop";
    await withDom(b, async ({ root }) => {
      const p = paired(b, { phone });
      p.client.start();
      assert.deepEqual(p.json.at(-1), { type: "ui.subscribe", root: "deckhand.root", profile, have: 0, viewport: { w: phone ? 390 : 1280, h: 800, scale: 2 } });
      // before the tree: a line saying so, still nothing legacy
      shell(b, root, p.app);
      await flush();
      assert.match(root.textContent, /Loading the interface/);
      assert.equal(root.one("uit-host"), null);
      p.link.emit(JSON.parse(desk(profile)[0]));
      shell(b, root, p.app);
      await flush();
      const host = root.one("uit-host");
      assert.ok(host, `${profile}: the tree`);
      assert.equal(host!.hasClass("uit-host-compact"), phone, `${profile}: the compact host on a phone`);
      assert.ok(root.one("main-shell")?.contains(host), "inside the shell's main");
      assert.match(root.textContent, /Fix the build/, "the sessions, from the tree");
      if (!phone) assert.match(root.textContent, /My sessions/, "the user's sidebar, from the tree");
      assert.equal(root.one("pair-host"), null);
      assert.equal(root.one("away"), null);
      noLegacy(root, profile);
      // the terminal surface: a phone's has the key bar, a desktop's none
      assert.equal(!!root.one("keybar"), phone, `${profile}: the key bar`);
      if (phone) assert.deepEqual(root.one("keybar")!.findAll((e) => e.localName === "button").map((e) => e.textContent), ["Esc", "Tab", "←", "↓", "↑", "→", "^C", "⇧Tab", "Ctrl", "Alt", "Paste"]);
      assert.ok(root.one("device-btn"), "This browser's button");
    });
  }
});

test("unpaired: the pair screen alone (no tree, no This browser, no confirmation bar)", async () => {
  const b = await B();
  await withDom(b, async ({ root }) => {
    const p = paired(b, { sections: { confirmations: { pending_confirmations: [{ token: "t1", summary: "Run it?", command: { type: "x" }, class: "", caller: {} }] } } });
    shell(b, root, p.app, { kind: "pair" });
    await flush();
    assert.ok(root.one("pair-host")?.one("pair"), "the pair form");
    assert.ok(root.find((e) => e.getAttribute("aria-label") === "Pairing code"));
    for (const c of ["uit-host", "device-btn", "confirm-bar", "main-shell"]) assert.equal(root.one(c), null, c);
    noLegacy(root, "pair");
  });
});

test("emergency recovery: host_unavailable, api_mismatch and a core without ui_tree_v1; Try again asks for the tree; a ui.full gives it back", async () => {
  const b = await B();
  await withDom(b, async ({ root }) => {
    const p = paired(b);
    p.client.start();
    p.link.emit(JSON.parse(desk("desktop")[0]));
    shell(b, root, p.app);
    await flush();
    assert.ok(root.one("uit-host"));
    assert.equal(b.recoveryWhy(p.client), "");
    // the core's UI host could not start: the page's own recovery, no tree
    p.link.emit({ v: 1, type: "ui.reset", why: "host_unavailable" });
    shell(b, root, p.app);
    await flush();
    assert.equal(b.recoveryWhy(p.client), "host_unavailable");
    const rec = root.one("recovery");
    assert.ok(rec, "the recovery");
    assert.equal(rec!.getAttribute("role"), "alert");
    assert.match(rec!.textContent, /could not start/);
    assert.equal(root.one("uit-host"), null, "no tree drawn over it");
    noLegacy(root, "host_unavailable");
    const asked = p.json.length;
    rec!.button("Try again")!.click();
    assert.equal(p.json.length, asked + 1);
    assert.equal(p.json.at(-1).type, "ui.subscribe");
    p.link.emit(JSON.parse(desk("desktop")[0]));
    shell(b, root, p.app);
    await flush();
    assert.equal(root.one("recovery"), null);
    assert.ok(root.one("uit-host"), "the tree is back");
    // a tree this page cannot read: Reload page, and the tree is dropped
    p.link.emit({ v: 1, type: "ui.reset", why: "api_mismatch" });
    shell(b, root, p.app);
    await flush();
    assert.equal(p.client.tree, null);
    assert.match(root.one("recovery")!.textContent, /out of date/);
    assert.ok(root.one("recovery")!.button("Reload page"));
    // other resets (host_restart, too_large) keep the tree's own Reloading view, not this one
    p.link.emit(JSON.parse(desk("desktop")[0]));
    p.link.emit({ v: 1, type: "ui.reset", why: "host_restart" });
    shell(b, root, p.app);
    await flush();
    assert.equal(root.one("recovery"), null);
    assert.ok(root.one("uit-native-recovery"), "the tree host's own reloading line");
  });
  await withDom(b, async ({ root }) => {
    const p = paired(b, { features: [] });
    shell(b, root, p.app);
    await flush();
    assert.equal(b.recoveryWhy(p.client), "unsupported");
    assert.match(root.one("recovery")!.textContent, /needs an update/);
    noLegacy(root, "unsupported");
  });
});

test("the confirmation bar: the shell's own, outside the tree, above every layer the tree draws; Confirm sends the command it showed", async () => {
  const b = await B();
  const zs = (css: string) => [...css.matchAll(/z-index:\s*(\d+)/g)].map((m) => Number(m[1]));
  const app = readFileSync(join(src, "app.css"), "utf8");
  const bar = Number(/\.confirm-bar\s*\{[^}]*z-index:\s*(\d+)/.exec(app)?.[1]);
  assert.ok(bar >= 80, "z-index 80 or more");
  const tree = zs(readFileSync(join(src, "uitree", "uitree.css"), "utf8"));
  assert.ok(tree.length && tree.every((z) => z < bar), `every uit- layer under it: ${tree.join(",")}`);
  const page = [...app.matchAll(/^\.([a-z-]+)[^{]*\{[^}]*z-index:\s*(\d+)/gm)].filter((m) => m[1] !== "confirm-bar").map((m) => Number(m[2]));
  assert.ok(page.every((z) => z < bar), "and every layer of the page's own");
  for (const phone of [false, true]) {
    await withDom(b, async ({ root }) => {
      const sections = { confirmations: { pending_confirmations: [{ token: "t1", summary: "Delete the branch?", command: { type: "git_delete", branch: "x" }, class: "", caller: {} }] } };
      const p = paired(b, { phone, sections });
      p.client.start();
      p.link.emit(JSON.parse(desk(phone ? "compact" : "desktop")[0]));
      shell(b, root, p.app);
      await flush();
      const c = root.one("confirm-bar")!;
      const host = root.one("uit-host")!;
      assert.ok(c && host);
      assert.equal(host.contains(c), false, "never inside the tree");
      assert.equal(c.parentNode, host.parentNode!.parentNode, "a sibling of the shell's main");
      assert.equal(c.getAttribute("role"), "alertdialog");
      c.button("Confirm")!.click();
      await flush();
      assert.deepEqual(p.runs.at(-1), { type: "git_delete", branch: "x", confirm: "t1" });
    });
  }
});

// A browser that can push (a secure page with a service worker, PushManager and Notification),
// whose /api/push/config answers with this; put back after.
async function withPush(config: { status: number; body: object }, run: () => Promise<void>) {
  const g = globalThis as any;
  const saved = { fetch: g.fetch, Notification: g.Notification, navigator: Object.getOwnPropertyDescriptor(g, "navigator") };
  g.window.isSecureContext = true;
  g.window.PushManager = class {};
  g.Notification = { permission: "default" };
  Object.defineProperty(g, "navigator", { configurable: true, value: { userAgent: "Mozilla/5.0 (Macintosh)", maxTouchPoints: 0, serviceWorker: { getRegistration: async () => undefined } } });
  g.fetch = async () => ({ ok: config.status < 400, status: config.status, json: async () => config.body, text: async () => JSON.stringify(config.body) });
  try {
    await run();
  } finally {
    g.fetch = saved.fetch;
    g.Notification = saved.Notification;
    if (saved.navigator) Object.defineProperty(g, "navigator", saved.navigator);
  }
}

test("This browser: the corner button opens the page's own sheet (push notifications, Unpair), outside the tree", async () => {
  const b = await B();
  await withDom(b, async ({ root }) => {
    await withPush({ status: 200, body: { vapid_public_key: "k", subscribed: false, count: 0 } }, async () => {
      const p = paired(b);
      p.client.start();
      p.link.emit(JSON.parse(desk("desktop")[0]));
      shell(b, root, p.app);
      await flush();
      assert.equal(root.find((e) => e.getAttribute("aria-label") === "This browser" && e.getAttribute("role") === "dialog"), null, "closed at first");
      root.one("device-btn")!.click();
      assert.equal(p.app.overlay.device, true);
      shell(b, root, p.app);
      await flush();
      await flush();
      const sheet = root.find((e) => e.getAttribute("role") === "dialog" && e.getAttribute("aria-label") === "This browser")!;
      assert.ok(sheet);
      assert.equal(root.one("uit-host")!.contains(sheet), false);
      const push = sheet.one("device-push")!;
      assert.match(push.textContent, /Alerts on this device/);
      assert.ok(push.button("Enable"), "Enable, from the user's tap");
      sheet.button("Unpair")!.click();
      assert.deepEqual(p.runs.at(-1), { type: "unpaired" });
      sheet.button("Close")!.click();
      assert.equal(p.app.overlay.device, false);
    });
  });
  // the push setup cannot be read: why, and no Enable that would fail the same way
  await withDom(b, async ({ root }) => {
    await withPush({ status: 503, body: { error: "Web push is not set up on this Mac" } }, async () => {
      const p = paired(b);
      p.app.overlay.device = true;
      shell(b, root, p.app, { kind: "away", n: 1, title: "Disconnected", text: "", button: "Try again here", act: () => {} });
      await settle();
      const push = root.one("device-push")!;
      assert.match(push.textContent, /Web push is not set up on this Mac/);
      assert.equal(push.find((el) => el.localName === "button"), null);
      assert.ok(root.one("away") && root.one("device-btn"), "on the away screen too");
    });
  });
});

// ---- 3. a split's first share ----

function splitTree(dir: "row" | "column", weights: (number | null)[]) {
  const axis = dir === "row" ? "w" : "h";
  const nodes: any[] = [{ id: "0x1", k: "split", key: "panes", l: { dir, split: 77 }, c: [] as string[] }];
  weights.forEach((v, i) => {
    const id = "0x" + (0x10 + i).toString(16);
    nodes[0].c.push(id);
    nodes.push({ id, p: "0x1", k: "text", key: "pane" + i, t: "P" + i, ...(v === null ? {} : { l: { [axis]: { k: "grow", v } } }) });
  });
  return { v: 1, type: "ui.full", gen: 1, view_rev: 1, api: 1, profile: "desktop", theme: { hash: "0x1", tokens: {} }, root: "0x1", nodes, actions: [], providers: [{ id: "deckhand", trust: "bundled" }] };
}

test("SplitView: the first pane takes the core's share (its grow weight over all of them) until the user drags; none: half", async () => {
  const b = await B();
  const decode = (m: any) => {
    const r = b.decodeFull(m);
    assert.ok(r.ok, r.ok ? "" : r.err);
    return r.value;
  };
  // every per_mille the bundled root writes (0.05..0.95 as the two sides' f32 grow weights)
  fc.assert(
    fc.property(fc.integer({ min: 50, max: 950 }), fc.constantFrom("row" as const, "column" as const), (pm, dir) => {
      const t = decode(splitTree(dir, [pm / 1000, 1 - pm / 1000]));
      assert.ok(Math.abs(b.growRatio(t.nodes.get("0x1"), t) - pm / 1000) < 1e-6, `${pm} ${dir}`);
    }),
    { seed: 14, numRuns: 300 },
  );
  // more than two: the first over the total; none (or a first without one): half
  const t3 = decode(splitTree("row", [1, 2, 1]));
  assert.equal(b.growRatio(t3.nodes.get("0x1"), t3), 0.25);
  for (const w of [[null, null], [null, 2], [0.7, null]] as (number | null)[][]) {
    const t = decode(splitTree("row", w));
    assert.equal(b.growRatio(t.nodes.get("0x1"), t), w[0] === null ? 0.5 : 0.95, JSON.stringify(w));
  }
  await withDom(b, async ({ root, storage }) => {
    const draw = (m: any) => b.render(b.h(b.UiTreeView, { tree: decode(m), dispatch: () => true, surface: () => null }), root as any);
    const pane = () => root.one("uit-pane")!;
    const handle = () => root.one("uit-split-handle")!;
    draw(splitTree("row", [0.3, 0.7]));
    await flush();
    assert.ok(Math.abs(parseFloat(pane().style.flexBasis) - 30) < 1e-4, pane().style.flexBasis);
    assert.equal(handle().getAttribute("aria-valuenow"), "30");
    // the core changes its share (the Mac dragged): followed while the user has not
    draw(splitTree("row", [0.65, 0.35]));
    await flush();
    assert.equal(handle().getAttribute("aria-valuenow"), "65");
    assert.equal(storage.size, 0, "nothing written by a render");
    // the user drags: theirs from then on, kept per split key
    const box = root.one("uit-k-split")!;
    box.getBoundingClientRect = () => ({ left: 0, top: 0, width: 1000, height: 500, right: 1000, bottom: 500 }) as any;
    handle().dispatchEvent(Object.assign(new FakeEvent("pointerdown", { bubbles: true, button: 0, pointerId: 1 })));
    handle().dispatchEvent(Object.assign(new FakeEvent("pointermove", { bubbles: true, pointerId: 1, clientX: 420 })));
    handle().dispatchEvent(new FakeEvent("pointerup", { bubbles: true, pointerId: 1 }));
    await flush();
    assert.equal(handle().getAttribute("aria-valuenow"), "42");
    assert.equal(storage.get("deckhand.uitree.split.77"), "0.42");
    draw(splitTree("row", [0.2, 0.8]));
    await flush();
    assert.equal(handle().getAttribute("aria-valuenow"), "42", "the user's ratio wins over the core's");
  });
});

// ---- 4. a mirror terminal ----

function termTree(mirror: boolean) {
  const nodes = [
    { id: "0x1", k: "column", key: "root", c: ["0x2"] },
    { id: "0x2", p: "0x1", k: "surface", key: "peek_view", sf: { k: "terminal", view: "0x7", vk: 1 }, ...(mirror ? { fl: ["mirror"] } : {}) },
  ];
  return { v: 1, type: "ui.full", gen: 1, view_rev: 1, api: 1, profile: "desktop", theme: { hash: "0x1", tokens: {} }, root: "0x1", nodes, actions: [], providers: [{ id: "deckhand", trust: "bundled" }] };
}

// Draws a terminal surface (mirror or not) for tab 7 over a fresh link, lets it attach and take
// output, then the user types, pastes and scrolls into it.
async function drive(b: any, root: FakeElement, mirror: boolean) {
  const p = paired(b);
  const r = b.decodeFull(termTree(mirror));
  assert.ok(r.ok);
  const deps = { link: p.link, host: "Studio Mac", phone: false, dispatch: () => true };
  const draw = () => b.render(b.h(b.AppCtx.Provider, { value: p.app }, b.h(b.UiTreeView, { tree: r.value, dispatch: () => true, surface: (n: any) => b.h(b.SurfaceView, { node: n, deps }) })), root as any);
  const before = b.termViews.length;
  draw();
  await flush();
  const view = b.termViews[before];
  assert.ok(view, "a terminal view");
  assert.equal(b.termViews.length, before + 1, "one view");
  const attach = p.json.find((m: any) => m.type === "term.attach");
  assert.equal(attach?.tab_id, 7, "attached to the view's tab");
  p.link.emit({ type: "term.attached", id: attach.id, tab_id: 7, channel: 3, offset: 0 });
  await flush();
  // output arrives on its channel and is drawn
  p.channels.get(3)!({ kind: Kind.Data, payload: new TextEncoder().encode("hello\r\n") });
  await wait(40); // the credit's batch delay
  // the pane is pointed at and focused, its size changes, the user types, pastes and scrolls
  root.one("uit-term")!.dispatchEvent(new FakeEvent("pointerdown", { bubbles: true, button: 0 }));
  draw();
  await flush();
  view.type("rm -rf build\r");
  view.paste("echo hi");
  await wait(200); // past a refit's delay
  return { p, view, root };
}

test("a mirror terminal is a read-only live preview: output and credit only, never a key, a focus report or term.resize; an interactive one sends them", async () => {
  const b = await B();
  await withDom(b, async ({ root }) => {
    const { p, view } = await drive(b, root, true);
    assert.ok(root.one("term-mirror"), "the preview");
    assert.match(root.textContent, /Read-only preview/);
    assert.equal(root.one("uit-mirror"), null, "not the old placeholder");
    assert.equal(root.one("keybar"), null);
    assert.ok(view.writes >= 1, "output is drawn");
    assert.deepEqual(p.json.filter((m: any) => m.type === "term.resize"), [], "never term.resize");
    const kinds = p.frames.map((f) => f.kind);
    assert.ok(kinds.includes(Kind.Credit), "its output is credited (flow control)");
    assert.deepEqual(kinds.filter((k) => k !== Kind.Credit), [], "no DATA (keys, paste, wheel) and no FOCUS report");
    assert.ok(view.keyboard.every((on: boolean) => on === false), "never takes the keyboard");
    b.render(null, root as any);
    await flush();
    assert.equal(view.disposed, true, "dropped when it goes, never kept");
    assert.deepEqual(p.json.at(-1), { type: "term.detach", channel: 3 });
  });
  // the same steps on an interactive surface: it sizes its terminal, focuses it and types into it
  await withDom(b, async ({ root }) => {
    const { p, view } = await drive(b, root, false);
    assert.equal(root.one("term-mirror"), null);
    const resize = p.json.filter((m: any) => m.type === "term.resize");
    assert.deepEqual(resize, [{ type: "term.resize", tab_id: 7, cols: 100, rows: 30, cell_w: 8, cell_h: 16 }]);
    const kinds = new Set(p.frames.map((f) => f.kind));
    assert.ok(kinds.has(Kind.Data) && kinds.has(Kind.Focus) && kinds.has(Kind.Credit), [...kinds].join(","));
    const typed = p.frames.filter((f) => f.kind === Kind.Data).map((f) => new TextDecoder().decode(f.payload)).join("");
    assert.match(typed, /rm -rf build\r/);
    assert.ok(view.keyboard.includes(true), "it has the keyboard");
  });
});
