// W06's windowless web and phone proof (Release-Plan W06; Deckhand-Handoff/Web-and-Phone.md "Prove
// the same editable layout mod on native and desktop web, including Mac window closed and Linux
// core only"). The input is what the real headless build/deckhand-ui-host sent, with no window at
// all, for the bundled package plus an outside author's one-file sidebar replacement
// (user/components/my_sidebar.lua): src/ui_proof_test.odin's
// w06_proof_b_integrated_desk_and_outside_mod writes tests/ui-wire/w06/desk_<profile>.jsonl from
// the binary's own stdout (only with UI_WIRE_REGOLD=1) after checking it byte for byte
// against the host in process. Here:
// 1. desktop web decodes those bytes exactly, and draws the user's sidebar, the tab strip, the
//    split terminals then the IDE editor surfaces, Settings and the protected approval over it;
// 2. a ui.patch ahead of the replica's view_rev is held (no ack, the tree drawn unchanged) until
//    the replica catches up, then applied once;
// 3. the phone (compact) renders the host-composed tree behind HandoffGuard: losing control
//    makes the tree inert and shows HandoffBanner; reconnect alone never regains it until the
//    user taps View here / Take Back.

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { FakeEvent, flush, loadBundle, makeApp, withDom, type FakeElement } from "./fakedom.ts";
import { decodeFullText, decodePatchText, encodeFull, encodePatch, uiirCheck, type UiLink } from "../src/uitree/store.ts";
import type { UiTree } from "../src/uitree/types.ts";

const here = dirname(fileURLToPath(import.meta.url));
const lines = (profile: string) => readFileSync(join(here, "..", "..", "tests", "ui-wire", "w06", `desk_${profile}.jsonl`), "utf8").split("\n").filter(Boolean);

const B = () =>
  loadBundle(`export { UiTreeHost } from "../uitree/Host.tsx";\nexport { UiTreeClient } from "../uitree/store.ts";`);

function fakeLink(version = 0) {
  const sent: any[] = [];
  const runs: any[] = [];
  const handlers = new Map<string, Set<(m: any) => void>>();
  const storeSubs = new Set<() => void>();
  const store = { version, subscribe: (fn: () => void) => (storeSubs.add(fn), () => storeSubs.delete(fn)) };
  const link: UiLink & { emit(m: any): void; bump(v: number): void } = {
    get up() {
      return true;
    },
    features: ["ui_tree_v1"],
    store,
    sendJson: (m) => (sent.push(m), true),
    onJson: (type, fn) => {
      let s = handlers.get(type);
      if (!s) handlers.set(type, (s = new Set()));
      s.add(fn);
      return () => s!.delete(fn);
    },
    run: async (c) => (runs.push(c), { ok: true }),
    emit: (m) => handlers.get(m.type)?.forEach((fn) => fn(m)),
    bump: (v) => {
      store.version = v;
      storeSubs.forEach((fn) => fn());
    },
  };
  return { link, sent, runs };
}

const byKey = (t: UiTree, key: string) => [...t.nodes.values()].filter((n) => n.key === key);
const userSidebar = (t: UiTree) => byKey(t, "deckhand.sidebar").find((n) => t.providers[n.provider]?.id === "user" && t.providers[n.provider]?.trust === "user");

test("the binary's bytes: every ui.full and ui.patch decodes and re-encodes exactly, and applies", () => {
  for (const profile of ["desktop", "compact"]) {
    const [full, ...patches] = lines(profile);
    const r = decodeFullText(full);
    assert.ok(r.ok, r.ok ? "" : r.err);
    assert.equal(encodeFull(r.value), full, `${profile}: ui.full byte for byte`);
    assert.equal(uiirCheck(r.value), "");
    assert.equal(r.value.profile, profile);
    for (const key of ["modes", "mode:sessions", "mode:ide", "mode:jobs", "mode:tools", "mode:settings"]) {
      assert.ok(byKey(r.value, key)[0]?.sem.label.trim(), `${profile}: accessible name for ${key}`);
    }
    assert.ok(patches.length >= 1, `${profile}: a patch`);
    for (const p of patches) {
      const d = decodePatchText(p);
      assert.ok(d.ok, d.ok ? "" : d.err);
      assert.equal(encodePatch(d.value), p, `${profile}: ui.patch byte for byte`);
    }
    // the outside author's sidebar stands for the stock one; no path or token reached the browser
    assert.ok(userSidebar(r.value), `${profile}: the user's sidebar`);
    assert.equal(byKey(r.value, "sessions").length, 0, `${profile}: not the stock sidebar`);
    assert.ok(!full.includes("/tmp/deckhand") && !full.includes("TOKEN-never-shown"));
  }
});

test("desktop web, Mac window closed: the user's sidebar, tabs, split terminals then the IDE editor, Settings and the approval over it", async () => {
  const b = await B();
  const [full, patch, ide] = lines("desktop");
  const { link, runs } = fakeLink(41);
  const client = new b.UiTreeClient(link, { profile: () => "desktop", viewport: () => ({ w: 1280, h: 800, scale: 2 }) });
  client.start();
  link.emit(JSON.parse(full));
  const t: UiTree = client.tree;
  assert.ok(t);
  const surfaces = [...t.nodes.values()].filter((n) => n.kind === "surface").map((n) => `${n.surface!.kind}:${n.surface!.view}`);
  assert.ok(surfaces.includes("terminal:0x7") && surfaces.includes("terminal:0x9"), surfaces.join(" "));
  const split = byKey(t, "panes")[0] ?? byKey(t, "split:1")[0];
  assert.equal(split?.kind, "split");
  await withDom(b, async ({ root }) => {
    const { app } = makeApp();
    const drawn: string[] = [];
    const surface = (n: any) => (drawn.push(`${n.surface.kind}:${n.surface.view}`), b.h("div", { class: "fake-surface", "data-kind": n.surface.kind }));
    b.render(b.h(b.AppCtx.Provider, { value: app }, b.h(b.UiTreeHost, { client, surface })), root as any);
    await flush();
    assert.match(root.textContent, /My sessions/);
    assert.match(root.textContent, /Fix the build/);
    assert.deepEqual(drawn.sort(), ["terminal:0x7", "terminal:0x9"]);
    const tabs = root.findAll((e) => e.getAttribute("role") === "tab");
    assert.ok(tabs.length >= 3, "the tab strip (and Settings' rail)");
    const dialogs = root.all("uit-k-dialog");
    assert.ok(dialogs.length >= 2, "Settings and the approval layer");
    const settings = dialogs.find((e) => e.getAttribute("data-uit-key") === "deckhand.settings")!;
    assert.match(settings.style.height, /^[1-9]\d*px$/, "a definite height for the scrolling body, as on native");
    assert.equal(settings.style.maxHeight, undefined, "leave the viewport cap to the dialog layer");
    const natives = root.all("uit-native").filter((e) => e.getAttribute("data-protected") === "");
    assert.ok(natives.length >= 1, "the protected approval");
    assert.match(root.textContent, /Approval needed/);
    // The complete guidance remains linked to the disabled control, outside the button.
    const edit = root.find((e) => e.tagName === "BUTTON" && e.textContent === "Edit" && !!root.find((d) =>
      d.getAttribute("id") === e.getAttribute("aria-describedby") && d.textContent === "Edit at your Mac · Test Mac"));
    assert.ok(edit?.disabled, "the Mac-only instruction editor stays visible but disabled");
    // the approval layer comes after Settings in the document: painted over it
    const order = root.findAll((e) => e.hasClass("uit-k-dialog") || e.hasClass("uit-native")).map((e) => (e.hasClass("uit-native") ? "native" : e.getAttribute("data-uit-key")));
    assert.ok(order.indexOf("deckhand.settings") >= 0 && order.lastIndexOf("native") > order.indexOf("deckhand.settings"), order.join(" "));
    assert.equal(byKey(t, "tab:8").length, 0, "the file is not a Session tab");
    link.bump(43);
    link.emit(JSON.parse(patch));
    link.emit(JSON.parse(ide));
    await flush();
    assert.deepEqual(root.all("fake-surface").map((e) => e.getAttribute("data-kind")), ["editor"]);
    assert.equal(byKey(client.tree, "editor")[0]?.surface?.view, "0x8");
    // The IDE tab runs its action.
    const editorTab = root.find((e) => e.getAttribute("role") === "tab" && e.textContent.includes("main.odin"));
    assert.ok(editorTab, "the editor's tab");
    editorTab!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(runs.length, 1);
    assert.equal(runs[0].type, "focus_tab");
    assert.equal(runs[0].tab_id, 8);
  });
  client.stop();
});

test("delayed link: a ui.patch ahead of view_rev is held, unacked and undrawn, until the replica catches up", async () => {
  const b = await B();
  const [full, patch] = lines("desktop");
  const { link, sent } = fakeLink(41);
  const client = new b.UiTreeClient(link, { profile: () => "desktop", viewport: () => ({ w: 1280, h: 800, scale: 2 }) });
  client.start();
  link.emit(JSON.parse(full));
  const gen0 = client.tree.gen;
  sent.length = 0;
  await withDom(b, async ({ root }) => {
    const { app } = makeApp();
    let renders = 0;
    const surface = () => (renders++, b.h("div", { class: "fake-surface" }));
    b.render(b.h(b.AppCtx.Provider, { value: app }, b.h(b.UiTreeHost, { client, surface })), root as any);
    await flush();
    const before = root.textContent;
    const tree0 = client.tree;
    const p = JSON.parse(patch);
    assert.equal(p.view_rev, 42);
    link.emit(p); // the replica is still at 41
    await flush();
    assert.equal(client.tree, tree0, "held: the same tree");
    assert.equal(sent.length, 0, "not acked while held");
    assert.equal(root.textContent, before, "nothing redrawn: no flicker");
    assert.doesNotMatch(root.textContent, /Fix the build \(again\)/);
    link.bump(42);
    await flush();
    assert.equal(client.tree.gen, gen0 + 1, "applied once the replica caught up");
    assert.deepEqual(sent, [{ type: "ui.ack", gen: gen0 + 1 }]);
    assert.match(root.textContent, /Fix the build \(again\)/);
    assert.ok(renders >= 2);
  });
  client.stop();
});

test("phone (compact): handoff guard keeps the tree inert until explicit user take-back and never renders legacy inspector bars", async () => {
  const b = await B();
  const [full] = lines("compact");
  const { link, sent } = fakeLink(41);
  const client = new b.UiTreeClient(link, { profile: () => "compact", viewport: () => ({ w: 390, h: 844, scale: 3 }) });
  client.start();
  link.emit(JSON.parse(full));
  assert.equal(client.tree.profile, "compact");
  await withDom(b, async ({ root }) => {
    const { app } = makeApp({ phone: true });
    (app.link as any).takeBack = () => client.setControlled(true);
    const draw = () => b.render(b.h(b.AppCtx.Provider, { value: app }, b.h(b.UiTreeHost, { client, surface: () => b.h("div", { class: "fake-terminal" }) })), root as any);
    draw();
    await flush();
    assert.equal(root.one("uit-insp"), null, "legacy PhoneInspector is deleted");
    assert.equal(root.one("uit-session-head"), null, "legacy TSX session header is deleted");
    assert.equal(root.one("uit-handoff"), null);
    // another device takes the view: HandoffBanner appears and the view goes inert
    client.setControlled(false);
    draw();
    await flush();
    assert.ok(root.one("uit-handoff"));
    assert.match(root.textContent, /Your drafts stay on this device/);
    assert.ok(root.one("uit-handoff-view")?.attrs.has("inert"));
    const before = sent.length;
    root.find((e) => e.tagName === "BUTTON" && !e.closest(".uit-handoff"))?.click();
    assert.equal(sent.length, before, "no UI events sent without ownership");
    // a reconnect alone never regains ownership (view stays inert and host guard blocks dispatch even with client.controlled = true)
    client.setControlled(true);
    draw();
    await flush();
    assert.ok(root.one("uit-handoff"), "reconnect alone keeps handoff banner");
    assert.ok(root.one("uit-handoff-view")?.attrs.has("inert"), "reconnect alone keeps view inert");
    const beforeReconnect = sent.length;
    root.find((e) => e.tagName === "BUTTON" && !e.closest(".uit-handoff"))?.click();
    assert.equal(sent.length, beforeReconnect, "host guard blocks dispatch after reconnect before explicit take-back");
    // explicit user tap takes control back
    root.one("uit-handoff")!.find((e) => e.localName === "button")!.click();
    draw();
    await flush();
    assert.equal(root.one("uit-handoff"), null, "user take-back clears handoff banner");
  });
  client.stop();
});

test("desktop menus clear the tab strip and canvas, including editable copies", async () => {
  const b = await B();
  const { link, sent } = fakeLink(41);
  const client = new b.UiTreeClient(link, { profile: () => "desktop", viewport: () => ({ w: 1280, h: 800, scale: 2 }) });
  client.start();
  const m = JSON.parse(lines("desktop")[0]);
  const strip = m.nodes.find((n: any) => n.key === "strip");
  const trigger = m.nodes.find((n: any) => n.key === "new");
  link.emit(m);
  await withDom(b, async ({ root }) => {
    const { app } = makeApp();
    Object.assign(window, { innerHeight: 800 });
    b.render(b.h(b.AppCtx.Provider, { value: app }, b.h(b.UiTreeHost, { client, surface: () => null })), root as any);
    await flush();
    const plus = root.find((e) => e.getAttribute("data-uit-id") === trigger.id)!;
    plus.click();
    strip.c.push("0x11", "0x12");
    for (const pv of [0, 1]) m.nodes.push({ id: pv ? "0x12" : "0x11", pv, p: strip.id, k: "menu", key: pv ? "tab_menu" : "new_menu", e: { toggle: trigger.e.press } });
    link.emit({ ...m, gen: ++m.gen });
    await flush();
    const menu = root.find((e) => e.getAttribute("data-uit-key") === "new_menu")!;
    const copy = root.find((e) => e.getAttribute("data-uit-key") === "tab_menu")!;
    assert.equal(menu.style.position, "fixed");
    const [top, , , left] = menu.style.inset.split(/\s+/).map(parseFloat);
    assert.ok(top >= plus.getBoundingClientRect().bottom && top < window.innerHeight, menu.style.inset);
    assert.ok(left >= 0 && left + menu.getBoundingClientRect().width <= window.innerWidth, menu.style.inset);
    assert.ok(copy.closest(".uit-k-column"));
    assert.equal(copy.closest(".uit-k-scroll"), null);
    assert.notEqual(copy.style.position, "fixed");
    assert.ok(copy.hasClass("uit-from-mod"));
    // This fixture starts with Settings and a protected approval over the desk.
    // A menu behind the approval must not take Escape or the scrim click.
    const send = (e: FakeEvent, target: FakeElement) => {
      e.target = target;
      root.ownerDocument.dispatchEvent(e);
    };
    const blocked = sent.length;
    send(new FakeEvent("keydown", { key: "Escape" }), menu);
    send(new FakeEvent("pointerdown", { button: 0 }), root.all("uit-scrim").at(-1)!);
    send(new FakeEvent("click", { button: 0 }), root.all("uit-scrim").at(-1)!);
    assert.equal(sent.length, blocked);
    for (const n of m.nodes) if (n.k === "dialog") n.fl.push("hidden");
    link.emit({ ...m, gen: ++m.gen });
    await flush();
    for (const events of [[new FakeEvent("keydown", { key: "Escape" })], [new FakeEvent("pointerdown", { button: 0 }), new FakeEvent("click", { button: 0 })]]) {
      const before = sent.length;
      for (const e of events) send(e, root.one("uit-root")!);
      assert.equal(sent.length, before + 1);
      assert.equal(sent.at(-1).node, "0x11");
      assert.equal(sent.at(-1).event, "toggle");
    }
  });
  client.stop();
});
