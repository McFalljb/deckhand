// W06's windowless web and phone proof (Release-Plan W06; Deckhand-Handoff/Web-and-Phone.md "Prove
// the same editable layout mod on native and desktop web, including Mac window closed and Linux
// core only"). The input is what the real headless build/deckhand-ui-host sent, with no window at
// all, for the bundled package plus an outside author's one-file sidebar replacement
// (user/components/my_sidebar.lua): src/ui_proof_test.odin's
// w06_proof_b_integrated_desk_and_outside_mod writes tests/ui-wire/w06/desk_<profile>.jsonl from
// the binary's own stdout (-define:DECKHAND_UPDATE_TEST=true) after checking it byte for byte
// against the host in process. Here:
// 1. desktop web decodes those bytes exactly, and draws the user's sidebar, the tab strip, the
//    split terminals then the IDE editor surfaces, Settings and the protected approval over it;
// 2. a ui.patch ahead of the replica's view_rev is held (no ack, the tree drawn unchanged) until
//    the replica catches up, then applied once;
// 3. the phone (compact) shows Phone Study 03's Inspector collapsed (never opened by itself),
//    leaves the terminal's focus alone, keeps a worker's reply draft apart from the terminal and
//    from other sessions, and sends nothing while another device has the view until the user
//    takes it back (HandoffGuard).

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
  loadBundle(`export { UiTreeHost } from "../uitree/Host.tsx";\nexport { UiTreeClient } from "../uitree/store.ts";\nexport { sideDrafts } from "../uitree/inspector.ts";`);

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
    assert.equal(byKey(r.value, "modes")[0]?.sem.label, "Project modes", profile);
    for (const [key, label] of Object.entries({ sessions: "Session", ide: "IDE", jobs: "Jobs", tools: "Tools", settings: "Settings" })) {
      assert.equal(byKey(r.value, `mode:${key}`)[0]?.sem.label.split(" ")[0], label, `${profile}: ${key}`);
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
    assert.equal(settings.style.height, "740px", "a definite height for the scrolling body, as on native");
    assert.equal(settings.style.maxHeight, undefined, "leave the viewport cap to the dialog layer");
    const natives = root.all("uit-native").filter((e) => e.getAttribute("data-protected") === "");
    assert.ok(natives.length >= 1, "the protected approval");
    assert.match(root.textContent, /Approval needed/);
    assert.match(root.textContent, /Edit at your Mac · Test Mac/);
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

test("compact bundled Inspector: show questions and dispatch panel actions; fold to protected notices", async () => {
  const b = await B();
  const { link, sent, runs } = fakeLink(41);
  const client = new b.UiTreeClient(link, { profile: () => "compact", viewport: () => ({ w: 390, h: 844, scale: 3 }) });
  client.start();
  const m = JSON.parse(lines("compact")[0]);
  const stock = (key: string) => m.nodes.find((n: any) => n.key === key);
  const bar = stock("inspector_bar"), expand = stock("expand"), inspector = stock("deckhand.inspector");
  bar.c.unshift("0x11");
  m.nodes.push({ id: "0x11", p: bar.id, k: "badge", key: "questions", t: "2 questions" });
  link.emit(m);
  await withDom(b, async ({ root }) => {
    const { app } = makeApp({ phone: true, sections: { sessions: { open_sessions: [{ id: 5, project_id: 1, active_tab: 7 }], current_session: 5, home: 0 } } });
    b.render(b.h(b.AppCtx.Provider, { value: app }, b.h(b.UiTreeHost, { client, surface: () => null })), root as any);
    await flush();
    const sheet = () => root.one("uit-insp")!;
    const events = () => sent.filter((e) => e.type === "ui.event").map((e) => [e.gen, e.node, e.event]);
    sheet().one("uit-insp-title")!.click();
    await flush();
    assert.deepEqual(events(), [], "the overview does not send");
    sheet().all("uit-insp-row").find((e) => e.textContent.includes("Questions"))!.click();
    await flush();
    assert.deepEqual(events(), [[m.gen, expand.id, "press"]], "request peek");
    // The core only sends protected notices and a summary at peek. The same button now expands.
    inspector.c.push("0x12");
    const sections = { id: "0x12", p: inspector.id, k: "scroll", key: "sections", c: ["0x13", "0x14"] };
    m.nodes.push(sections, { id: "0x13", p: sections.id, k: "native", key: "confirm:3", n: "approval" },
      { id: "0x14", p: sections.id, k: "text", key: "peek", t: "2 questions · no background shells" });
    expand.t = expand.sem.label = "Expand";
    m.actions[expand.e.press - 1].args.size = "expanded";
    link.emit({ ...m, gen: ++m.gen });
    await flush();
    assert.deepEqual(events(), [[m.gen - 1, expand.id, "press"], [m.gen, expand.id, "press"]]);
    assert.equal(sheet().all("uit-native-approval").length, 1);
    assert.equal(sheet().button("Expand"), null);
    bar.c = bar.c.filter((id: string) => id !== expand.id);
    m.nodes = m.nodes.filter((n: any) => n !== expand && n.key !== "peek");
    const args = { tab_id: 7, panel: "subagents", row: "reviewer", action: "steer", text: "Check Safari" };
    const press = m.actions.push({ id: "panel.action", args, kind: 0 });
    sections.c = ["0x13", "0x15", "0x18"];
    m.nodes.push({ id: "0x15", p: sections.id, k: "column", key: "section:questions", c: ["0x16", "0x17"] },
      { id: "0x16", p: "0x15", k: "text", key: "q:7:1", t: "Which folder?" },
      { id: "0x17", p: "0x15", k: "text", key: "q:7:2", t: "Which branch?" },
      { id: "0x18", p: sections.id, k: "column", key: "section:crew", c: ["0x19"] },
      { id: "0x19", p: "0x18", k: "button", key: "send", t: "Steer", e: { press } });
    link.emit({ ...m, gen: ++m.gen });
    await flush();
    assert.match(sheet().textContent, /Which folder\?.*Which branch\?/);
    sheet().button("Steer")!.click();
    assert.deepEqual(runs, [{ ...args, type: "panel.action", _ui_provenance: { provider: "deckhand", component: 0, node: "0x19" } }]);
    assert.equal(sheet().all("uit-native-approval").length, 1);
    sheet().one("uit-insp-title")!.click();
    await flush();
    assert.ok(sheet().hasClass("uit-insp-collapsed"));
    assert.equal(sheet().all("uit-native-approval").length, 1);
    assert.doesNotMatch(sheet().textContent, /Which folder|Which branch|need you|Peek/);
    assert.equal(events().length, 2);
  });
  client.stop();
});

const css = readFileSync(join(here, "..", "src", "uitree", "uitree.css"), "utf8");
const hiddenWithoutTools = /\.uit-session:not\(\.uit-show-tools\)([^{}]+)\{\s*display: none;/.exec(css)?.[1] ?? "";

test("compact Session tools: closing hides the handoff menu with its Cancel control, never protected descendants", () => {
  assert.ok(hiddenWithoutTools.includes('[data-uit-key="handoff_menu"]'));
  assert.ok(hiddenWithoutTools.includes(":not(:has([data-protected]))"));
});

test("compact Session tools: the tabs' context menu stays available with tools closed", () => {
  assert.ok(hiddenWithoutTools.includes('[data-uit-key="tab_actions"]'));
  assert.ok(!hiddenWithoutTools.includes('[data-uit-key="tab_menu"]'));
});

test("compact Session tools: closing hides new_menu with its controls", async () => {
  const b = await B();
  const { link } = fakeLink(41);
  const client = new b.UiTreeClient(link, { profile: () => "compact", viewport: () => ({ w: 390, h: 844, scale: 3 }) });
  client.start();
  const m = JSON.parse(lines("compact")[0]);
  const strip = m.nodes.find((n: any) => n.key === "strip");
  strip.c.push("0x11");
  m.nodes.push({ id: "0x11", p: strip.id, k: "menu", key: "new_menu" });
  link.emit(m);
  await withDom(b, async ({ root }) => {
    const { app } = makeApp({ phone: true, sections: { sessions: { open_sessions: [{ id: 5, project_id: 1, active_tab: 7 }], current_session: 5, home: 0 } } });
    b.render(b.h(b.AppCtx.Provider, { value: app }, b.h(b.UiTreeHost, { client, surface: () => null })), root as any);
    await flush();
    const tools = root.find((e) => e.getAttribute("aria-label") === "Session tools")!;
    tools.click();
    await flush();
    const menu = root.find((e) => e.getAttribute("data-uit-key") === "new_menu")!;
    assert.ok(menu.closest(".uit-show-tools"));
    tools.click();
    await flush();
    assert.ok(menu.closest(".uit-session.uit-show-tab"));
    for (const key of ["tab_actions", "new_menu"]) assert.ok(hiddenWithoutTools.includes(`[data-uit-key="${key}"]`), key);
  });
  client.stop();
});

test("phone (compact): the pull-up Inspector stays collapsed, leaves the terminal's focus, keeps side drafts apart; nothing goes without the view", async () => {
  const b = await B();
  b.sideDrafts.reset();
  const [full] = lines("compact");
  const { link } = fakeLink(41);
  const client = new b.UiTreeClient(link, { profile: () => "compact", viewport: () => ({ w: 390, h: 844, scale: 3 }) });
  client.start();
  link.emit(JSON.parse(full));
  assert.equal(client.tree.profile, "compact");
  const tab = (id: number, title: string, kind: string, extra: any = {}) => ({ id, machine: 0, kind: { [kind]: {} }, title, status: "running", agent: "working", waiting: false, question: false, unseen: false, ...extra });
  const sections = {
    sessions: { open_sessions: [{ id: 5, machine: 0, agent: "pi", pi_session_id: "", project_id: 1, cwd: "", active_tab: 7, title: "Ship it" }, { id: 4, machine: 0, agent: "pi", pi_session_id: "", project_id: 1, cwd: "", active_tab: 40, title: "Fix the build" }], current_session: 5, home: 0 },
    "tabs:5": [tab(7, "pi", "pi_tab"), tab(41, "Reviewer", "claude_tab", { waiting: true }), tab(42, "Researcher", "pi_tab"), tab(9, "zsh", "shell_tab")],
    "tabs:4": [tab(40, "pi", "pi_tab"), tab(42, "Researcher", "pi_tab")],
    notifications: { notices: { items: [] } },
  };
  await withDom(b, async ({ root }) => {
    const { app, store, commands } = makeApp({ phone: true, sections });
    (app.link as any).takeBack = () => client.setControlled(true);
    const doc = (root as any).ownerDocument;
    const surface = () => b.h("textarea", { class: "fake-terminal", "aria-label": "Terminal input" });
    const draw = () => b.render(b.h(b.AppCtx.Provider, { value: app }, b.h(b.UiTreeHost, { client, surface })), root as any);
    draw();
    await flush();
    // the terminal has the keyboard, with half a prompt
    const term = root.find((e) => e.hasClass("fake-terminal")) as FakeElement;
    term.value = "git rebase -i ma";
    term.focus();
    assert.equal(doc.activeElement, term);
    const insp = () => root.find((e) => e.hasClass("uit-insp"));
    assert.ok(insp()?.hasClass("uit-insp-collapsed"), "collapsed: never opened by itself");
    assert.equal(insp()?.getAttribute("data-session"), "5");
    assert.match(root.textContent, /Inspector/);
    // an update arrives while collapsed: only the dot changes; no focus moves, nothing is sent
    store.applyDelta({ version: 2, sections: { notifications: { notices: { items: [{ id: 1, kind: "finished", title: "Tests passed", read: false, session: 5 }] } } } });
    draw();
    await flush();
    assert.ok(insp()?.hasClass("uit-insp-collapsed"), "still collapsed");
    assert.ok(root.find((e) => e.hasClass("uit-insp-dot")), "the dot");
    assert.equal(doc.activeElement, term, "the terminal keeps the keyboard");
    assert.equal(term.value, "git rebase -i ma");
    assert.equal(commands.length, 0, "nothing sent");
    // the user opens it, the Crew, the Reviewer, and writes to it: a draft of its own
    const click = (el: FakeElement | null | undefined) => {
      assert.ok(el, "a control to click");
      el!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    };
    click(root.find((e) => e.getAttribute("aria-label") === "Open inspector"));
    await flush();
    assert.match(root.textContent, /1 working · 1 waiting/);
    click(root.find((e) => e.hasClass("uit-insp-row") && /Crew/.test(e.textContent)));
    await flush();
    click(root.find((e) => e.hasClass("uit-insp-row") && /Reviewer/.test(e.textContent)));
    await flush();
    const box = root.find((e) => e.getAttribute("aria-label") === "Reply to Reviewer") as FakeElement;
    assert.ok(box, "the Reviewer's reply box");
    assert.match(root.one("uit-insp-worker")!.textContent, /Waiting for you/);
    assert.doesNotMatch(root.textContent, /Pause Reviewer|Stop…/);
    box.value = "Check Safari too";
    box.dispatchEvent(new FakeEvent("input", { bubbles: true }));
    await flush();
    assert.equal(b.sideDrafts.get("w:5:41"), "Check Safari too");
    assert.equal(b.sideDrafts.get("w:4:41"), "", "another session's is its own");
    assert.equal(term.value, "git rebase -i ma", "the terminal's prompt untouched");
    const back = () => click(root.find((e) => e.getAttribute("aria-label") === "Previous inspector view"));
    back();
    await flush();
    const reviewer = root.all("uit-insp-row").find(e => e.textContent.includes("Reviewer"))!;
    assert.match(reviewer.textContent, /Draft.*Waiting for you/);
    click(reviewer);
    await flush();
    click(root.button("Close tab…"));
    await flush();
    assert.ok(root.button("Cancel"));
    // another device takes the view: the send is off, the draft stays
    client.setControlled(false);
    draw();
    await flush();
    assert.match(root.textContent, /Your drafts stay on this device/);
    const send = () => root.find((e) => e.getAttribute("aria-label") === "Send to Reviewer") as FakeElement;
    assert.equal(send().disabled, true, "no send without the view");
    // a reconnect alone (the link says controlled again) never takes it back
    client.setControlled(true);
    draw();
    await flush();
    assert.ok(root.find((e) => e.hasClass("uit-handoff")), "still asks the user");
    assert.equal(send().disabled, true, "and still sends nothing");
    click(root.find((e) => e.hasClass("uit-handoff"))?.find((e) => e.localName === "button"));
    draw();
    await flush();
    assert.equal(root.find((e) => e.hasClass("uit-handoff")), null, "the user took it back");
    assert.equal(send().disabled, false, "the send is back");
    click(send());
    await flush();
    assert.deepEqual(commands, [{ type: "claude_prompt", tab_id: 41, text: "Check Safari too" }], "the reply went to the worker, never the terminal");
    assert.equal(root.button("Cancel"), null, "take back drops the old close decision");
    click(root.button("Close tab…"));
    await flush();
    click(root.button("Close tab…"));
    await flush();
    assert.deepEqual(commands[1], { type: "close_tab", tab_id: 41 });
    back();
    await flush();
    back();
    await flush();
    click(root.all("uit-insp-row").find(e => e.textContent.includes("Background shells")));
    await flush();
    click(root.all("uit-insp-row").find(e => e.textContent.includes("zsh")));
    await flush();
    assert.match(root.textContent, /Output unavailable/);
    click(root.button("Open shell"));
    await flush();
    assert.deepEqual(commands[2], { type: "focus_tab", tab_id: 9 });
    assert.equal(term.value, "git rebase -i ma");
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
    assert.equal(menu.style.inset, `${plus.getBoundingClientRect().bottom + 4}px auto auto 8px`);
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
