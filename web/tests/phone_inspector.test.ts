// Compact phone shell, PTY geometry/focus, explicit handoff (HandoffGuard / HandoffBanner), and
// Skipper branding contrast (M4 cutover replacing the deleted PhoneInspector.tsx).

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { flush, loadBundle, makeApp, withDom, type FakeElement } from "./fakedom.ts";
import { HandoffGuard } from "../src/uitree/handoff.ts";
import type { UiLink } from "../src/uitree/store.ts";

const here = dirname(fileURLToPath(import.meta.url));
const B = () =>
  loadBundle(`
    export { HandoffBanner, UiTreeHost } from "../uitree/Host.tsx";
    export { UiTreeClient } from "../uitree/store.ts";
    export { HandoffGuard } from "../uitree/handoff.ts";
  `);

function fakeUiLink() {
  const sent: any[] = [];
  const handlers = new Map<string, Set<(m: any) => void>>();
  const link: UiLink & { emit(m: any): void } = {
    get up() {
      return true;
    },
    features: ["ui_tree_v1"],
    store: { version: 1, subscribe: () => () => {} },
    sendJson: (m) => (sent.push(m), true),
    onJson: (type, fn) => {
      let s = handlers.get(type);
      if (!s) handlers.set(type, (s = new Set()));
      s.add(fn);
      return () => s!.delete(fn);
    },
    run: async () => ({ ok: true }),
    emit: (m) => handlers.get(m.type)?.forEach((fn) => fn(m)),
  };
  return { link, sent };
}

function compactSessionTree(opts: { sheetOpen?: boolean; gen?: number } = {}) {
  const nodes: any[] = [
    { id: "0x1", k: "column", key: "deckhand.root", c: ["0x2"] },
    { id: "0x2", k: "column", key: "shell", p: "0x1", c: opts.sheetOpen ? ["0x3", "0x4", "0x5"] : ["0x3", "0x4"] },
    { id: "0x3", k: "row", key: "session_head", p: "0x2", c: ["0x31", "0x32"] },
    { id: "0x31", k: "button", key: "back", p: "0x3", t: "Back", e: { press: 1 } },
    { id: "0x32", k: "text", key: "title", p: "0x3", t: "Ship M4" },
    { id: "0x4", k: "surface", key: "terminal", p: "0x2", sf: { k: "terminal", view: "0x7", vk: 1 } },
  ];
  if (opts.sheetOpen) {
    nodes.push(
      { id: "0x5", k: "dialog", key: "tabs_sheet", p: "0x2", t: "Tabs", fl: ["modal", "end_sheet"], c: ["0x51"] },
      { id: "0x51", k: "button", key: "switch_shell", p: "0x5", t: "Shell", e: { press: 2 } },
    );
  }
  return {
    v: 1,
    type: "ui.full",
    gen: opts.gen ?? 1,
    view_rev: 1,
    api: 1,
    profile: "compact",
    theme: { hash: "0x1", tokens: {} },
    root: "0x1",
    nodes,
    actions: [
      { id: "show_no_session" },
      { id: "focus_tab", args: { tab_id: 9 } },
    ],
    providers: [{ id: "deckhand", trust: "bundled" }],
  };
}

test("handoff guard: only a tap takes the view; losing it drops earlier decisions; a wake never steals", () => {
  const g = new HandoffGuard(true);
  const epoch = g.epoch;
  assert.ok(g.current(epoch));
  g.lose();
  assert.ok(!g.current(epoch), "a decision shown before is stale");
  assert.equal(g.regain(false), false, "a reconnect or a wake leaves the view where it is");
  assert.ok(!g.owner);
  assert.ok(g.regain(true));
  assert.ok(!g.current(epoch), "still stale after taking it back: decide afresh");
  assert.ok(g.current(g.epoch));
});

test("handoff guard: Take Back regains the view only when the link has it again after the tap", () => {
  const g = new HandoffGuard(true);
  g.follow(true);
  assert.ok(g.owner);
  g.follow(false); // another device took the view
  assert.ok(!g.owner);
  const lost = g.epoch;
  g.requestTakeBack(); // the user taps Take Back: not yet theirs
  assert.ok(!g.owner, "no send before the take succeeds");
  g.follow(false); // still pending, or it failed
  assert.ok(!g.owner && g.takeBackRequested);
  g.follow(true); // the link has it: the user's take
  assert.ok(g.owner && !g.takeBackRequested && g.epoch > lost);
  // a reconnect that hands the view back without a tap never regains it
  g.follow(false);
  g.follow(true);
  assert.ok(!g.owner, "a reconnect alone keeps the view where it is");
  // tapped while the link already says controlled (after that reconnect): the link's next say-so
  g.requestTakeBack();
  assert.ok(!g.owner, "not in the tap itself");
  g.follow(true);
  assert.ok(g.owner);
});

test("HandoffBanner: renders Mac vs browser labels and fires onTake on tap", async () => {
  const b = await B();
  await withDom(b, async ({ root }) => {
    let took = 0;
    b.render(b.h(b.HandoffBanner, { by: "", mac: true, onTake: () => took++ }), root as any);
    await flush();
    assert.match(root.textContent, /Your Mac is showing these sessions\. Your drafts stay on this device\./);
    root.button("View here")!.click();
    assert.equal(took, 1);

    b.render(b.h(b.HandoffBanner, { by: "iPad Safari", mac: false, onTake: () => took++ }), root as any);
    await flush();
    assert.match(root.textContent, /Viewed in iPad Safari\. Your drafts stay on this device\./);
    root.button("Take Back")!.click();
    assert.equal(took, 2);
  });
});

test("compact full-bleed shell: mounts session_head + PTY without legacy bars, preserves PTY focus across updates, and blocks sends when displaced", async () => {
  const b = await B();
  const { link, sent } = fakeUiLink();
  const client = new b.UiTreeClient(link, { profile: () => "compact", viewport: () => ({ w: 390, h: 844, scale: 3 }) });
  client.start();
  link.emit(compactSessionTree({ gen: 1 }));
  await withDom(b, async ({ root }) => {
    const { app, commands } = makeApp({ phone: true });
    let tookBack = 0;
    (app.link as any).takeBack = () => {
      tookBack++;
      client.setControlled(true);
    };
    const doc = (root as any).ownerDocument;
    const surface = () => b.h("textarea", { class: "fake-pty", "aria-label": "Terminal input" });
    const draw = () => b.render(b.h(b.AppCtx.Provider, { value: app }, b.h(b.UiTreeHost, { client, surface })), root as any);
    draw();
    await flush();

    // Full-bleed compact session: Lua session_head + PTY, zero legacy TSX inspector/header chrome
    assert.ok(root.one("uit-full-bleed"), "compact session_head enables uit-full-bleed");
    assert.ok(root.find((e) => e.getAttribute("data-uit-key") === "session_head"));
    assert.equal(root.one("uit-session-head"), null);
    assert.equal(root.one("uit-insp"), null);

    // PTY keeps focus and typed text across re-renders
    const pty = root.one("fake-pty") as FakeElement;
    pty.focus();
    pty.value = "git status";
    assert.equal(doc.activeElement, pty);
    link.emit(compactSessionTree({ gen: 2 }));
    draw();
    await flush();
    assert.equal(root.one("fake-pty"), pty, "refresh keeps the same mounted PTY textarea");
    assert.equal(doc.activeElement, pty, "background tree refresh must not steal PTY focus");
    assert.equal(pty.value, "git status");

    // Losing ownership renders HandoffBanner, marks tree inert, and blocks UI dispatches
    client.setControlled(false);
    draw();
    await flush();
    assert.ok(root.one("uit-handoff"));
    assert.ok(root.one("uit-handoff-view")?.attrs.has("inert"));
    const before = sent.length;
    root.button("Back")!.click();
    assert.equal(sent.length, before, "no event sent while displaced");
    assert.equal(commands.length, 0);

    // Automatic reconnect alone does not regain ownership (stays inert and blocks dispatches even when client.controlled is true)
    client.setControlled(true);
    draw();
    await flush();
    assert.ok(root.one("uit-handoff"), "reconnect alone keeps banner up");
    assert.ok(root.one("uit-handoff-view")?.attrs.has("inert"), "reconnect alone keeps view inert");
    const beforeReconnectClick = sent.length;
    root.button("Back")!.click();
    assert.equal(sent.length, beforeReconnectClick, "host guard blocks dispatch after reconnect until explicit take-back");

    // Explicit View here / Take Back restores ownership
    root.one("uit-handoff")!.find((e) => e.localName === "button")!.click();
    draw();
    await flush();
    assert.equal(tookBack, 1);
    assert.equal(root.one("uit-handoff"), null);
    assert.ok(!root.one("uit-handoff-view")?.attrs.has("inert"));

    // On-demand bottom sheet dialog (M3) renders cleanly inside the compact shell
    link.emit(compactSessionTree({ sheetOpen: true, gen: 3 }));
    draw();
    await flush();
    const sheet = root.find((e) => e.getAttribute("data-uit-key") === "tabs_sheet");
    assert.ok(sheet?.hasClass("uit-k-dialog"), "M3 bottom sheet uses Lua dialog IR");
    assert.equal(sheet?.getAttribute("data-uit-placement"), "end");
  });
  client.stop();
});

test("branding: Skipper Mark.svg wraps Skipper in the crisp dark-navy squircle badge for dark and light themes", () => {
  const svg = readFileSync(join(here, "..", "..", "assets", "icon", "Mark.svg"), "utf8");
  assert.match(svg, /<title>Skipper<\/title>/);
  assert.match(svg, /viewBox="-4 -4 40 40"/);
  assert.match(svg, /fill="#0f2847"/, "dark-navy squircle background keeps light head legible in light mode");
  assert.match(svg, /stroke="#34506e"/, "subtle rim keeps squircle legible in dark mode");
  assert.match(svg, /fill="#ff8854"/, "orange watch cap");
  assert.match(svg, /stroke="#57e1cb"/, "teal eyes");
});
