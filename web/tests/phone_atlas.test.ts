// Session view, composer, key bars, AtlasPage, Deck inline actions, PanelsSheet, and Findings v4 in Preact + fakedom.

import { test } from "node:test";
import assert from "node:assert/strict";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { build, type Plugin } from "esbuild";
import { Store } from "../src/state.ts";
import { createTermField, type TermField } from "../src/termfield.ts";
import type { TermView } from "../src/term.ts";
import type { App, Overlay } from "../src/app/ctx.ts";
import { FakeDocument, FakeElement, FakeEvent, NO_OVERLAY, flush, wait } from "./fakedom.ts";

const appDir = join(dirname(fileURLToPath(import.meta.url)), "..", "src", "app");

// ---- instrumented fake TermView backed by the real createTermField ----

interface FakeTermRecord {
  host: FakeElement | null;
  field: TermField | null;
  appCursorMode: boolean;
  keyboardCalls: Array<{ on: boolean; viaField: boolean }>;
  coveredCalls: boolean[];
  showKeyboardCalls: number;
  activeElementAtShowKeyboard: Array<FakeElement | null>;
  scrollToBottomCalls: number;
  scrollReportsCalls: boolean[];
  pinchCalls: boolean[];
  pasteCalls: string[];
  emitScroll: (s: { baseY: number; viewportY: number; alternate: boolean } | null) => void;
  emitOutput: (lines: number) => void;
}

const termRecords: FakeTermRecord[] = [];

function createFakeTerm(): TermView {
  let scrollStateFn: ((s: { baseY: number; viewportY: number; alternate: boolean } | null) => void) | null = null;
  let outputFn: ((lines: number) => void) | null = null;
  let inputFn: ((b: Uint8Array) => void) | null = null;
  const rec: FakeTermRecord = {
    host: null, field: null, appCursorMode: false, keyboardCalls: [], coveredCalls: [],
    showKeyboardCalls: 0, activeElementAtShowKeyboard: [], scrollToBottomCalls: 0,
    scrollReportsCalls: [], pinchCalls: [], pasteCalls: [],
    emitScroll: (s) => scrollStateFn?.(s),
    emitOutput: (lines) => outputFn?.(lines),
  };
  termRecords.push(rec);

  let fallbackTextarea: FakeElement | null = null;
  let fieldOn = false;
  const ensureField = (): TermField | null => {
    if (rec.field || !rec.host) return rec.field;
    rec.field = createTermField(rec.host as unknown as HTMLElement, {
      typed: () => {}, send: () => {}, paste: () => {}, armed: () => false, disarm: () => {},
      focused: () => {}, appCursor: () => rec.appCursorMode, cursorAt: () => ({ left: 0, top: 0, height: 18 }),
    });
    return rec.field;
  };

  return {
    mount(el) {
      rec.host = el as unknown as FakeElement;
      fallbackTextarea = (document as unknown as FakeDocument).createElement("textarea");
      fallbackTextarea.className = "xterm-helper-textarea";
      rec.host.appendChild(fallbackTextarea);
    },
    reset() {}, resize() {},
    write(_data, done) { done?.(); },
    fit: () => ({ cols: 80, rows: 24, cellW: 8, cellH: 16 }),
    scrollToBottom() {
      rec.scrollToBottomCalls++;
      scrollStateFn?.({ baseY: 100, viewportY: 100, alternate: false });
    },
    focus() { fallbackTextarea?.focus(); },
    blur() { fallbackTextarea?.blur(); },
    setKeyboard(on, viaField) {
      rec.keyboardCalls.push({ on, viaField: !!viaField });
      if (viaField) {
        fieldOn = on;
        const f = ensureField();
        if (!on) { f?.blur(); fallbackTextarea?.blur(); }
        return;
      }
      fieldOn = false;
      rec.field?.blur();
      if (on) fallbackTextarea?.focus();
      else fallbackTextarea?.blur();
    },
    setCovered(on) {
      rec.coveredCalls.push(on);
      if (on) { rec.field?.blur(); fallbackTextarea?.blur(); }
    },
    showKeyboard() {
      rec.showKeyboardCalls++;
      if (rec.field) rec.field.focus();
      else fallbackTextarea?.focus();
      rec.activeElementAtShowKeyboard.push((document as unknown as FakeDocument).activeElement);
    },
    setScrollReports(on) { rec.scrollReportsCalls.push(on); },
    stopScroll() {},
    setPinch(on) { rec.pinchCalls.push(on); },
    screenText: () => "", allText: () => "",
    paste(text) {
      rec.pasteCalls.push(text);
      inputFn?.(new TextEncoder().encode(text));
    },
    appCursor: () => rec.appCursorMode,
    setLight() {}, setFontSize() {},
    onInput(fn) { inputFn = fn; },
    onScrollInput() {}, onPlainInput() {}, onArmed() {}, onDisarm() {},
    resetField() { if (fieldOn) rec.field?.resetField(); },
    onScrollState(fn) { scrollStateFn = fn; },
    onOutput(fn) { outputFn = fn; },
    onPinch() {}, onLink() {},
    dispose() { rec.field?.dispose(); rec.field = null; },
  };
}

// ---- bundle Phone.tsx + Deck.tsx + App.tsx once via esbuild (with fake createTerm) ----

interface LoadedBundle {
  h: typeof import("preact").h;
  render: typeof import("preact").render;
  options: typeof import("preact").options;
  PhoneHome: import("preact").FunctionComponent<{}>;
  PhoneSession: import("preact").FunctionComponent<{ id: number }>;
  PanelsSheet: import("preact").FunctionComponent<{}>;
  Deck: import("preact").FunctionComponent<{}>;
  Main: import("preact").FunctionComponent<{}>;
  AppCtx: any;
  composerDrafts: import("../src/app/phone.ts").ComposerDrafts;
  composerModes: import("../src/app/phone.ts").ComposerModes;
}

let bundlePromise: Promise<LoadedBundle> | null = null;
function loadPhoneBundle(): Promise<LoadedBundle> {
  if (!bundlePromise) {
    bundlePromise = (async () => {
      (globalThis as any).__deckhandTestCreateTerm = createFakeTerm;
      const stubTerm: Plugin = {
        name: "stub-term",
        setup(b) {
          b.onResolve({ filter: /^\.\.\/term\.ts$/ }, () => ({ path: "virtual:term", namespace: "test" }));
          b.onLoad({ filter: /^virtual:term$/, namespace: "test" }, () => ({
            contents: `export function createTerm() { return globalThis.__deckhandTestCreateTerm(); }`,
            loader: "js",
          }));
        },
      };
      const res = await build({
        stdin: {
          contents: `
            export { h, render, options } from "preact";
            export { PanelsSheet, PhoneHome, PhoneSession } from "./Phone.tsx";
            export { Deck } from "./Deck.tsx";
            export { Main } from "./App.tsx";
            export { AppCtx } from "./ctx.ts";
            export { composerDrafts, composerModes } from "./phone.ts";
          `,
          resolveDir: appDir,
          loader: "ts",
        },
        bundle: true, write: false, format: "esm", jsx: "automatic", jsxImportSource: "preact",
        plugins: [stubTerm],
      });
      const bundle = (await import(`data:text/javascript;base64,${Buffer.from(res.outputFiles[0].text).toString("base64")}`)) as LoadedBundle;
      bundle.options.requestAnimationFrame = queueMicrotask;
      return bundle;
    })();
  }
  return bundlePromise;
}

// ---- LIFO DOM & app fixture ----

let nextTabId = 42;

interface MakeAppOpts {
  atlasOpen: boolean;
  phone?: boolean;
  homeStatus?: string;
  homeTabOver?: Record<string, any>;
  homeMark?: [string, string, number, string?];
  agentUnread?: number;
  sessionId?: number;
  sessionTabs?: Array<{ id?: number; kind: Record<string, any>; title: string; status?: string; waiting?: boolean }>;
  deck?: Array<{ session: number; group: "needs_you" | "finished" | "working" | "idle"; tab: number }>;
  extraSections?: Record<string, any>;
  attach?: boolean;
}

async function withPhoneDom(
  run: (ctx: {
    doc: FakeDocument;
    root: FakeElement;
    bundle: LoadedBundle;
    onCleanup: (fn: () => void) => void;
    setClipboard: (readText: () => Promise<string>) => void;
    mount: (app: App, node: any) => Promise<void>;
    makeApp: (opts: MakeAppOpts) => {
      app: App;
      store: Store;
      commands: object[];
      sentInput: Uint8Array[];
      toasts: Array<{ text: string; err: boolean }>;
      goCalls: Array<Partial<App["route"]>>;
      tabIds: number[];
    };
  }) => Promise<void>,
) {
  const bundle = await loadPhoneBundle();

  const g = globalThis as any;
  const cleanups: Array<() => void> = [];
  const saveProp = (obj: any, key: string, val: any) => {
    const desc = Object.getOwnPropertyDescriptor(obj, key);
    Object.defineProperty(obj, key, { configurable: true, writable: true, value: val });
    cleanups.push(() => {
      if (desc) Object.defineProperty(obj, key, desc);
      else delete obj[key];
    });
  };

  termRecords.length = 0;
  const doc = new FakeDocument();
  const root = doc.createElement("div");
  doc.body.appendChild(root);

  const winCapture = new Map<string, Set<(e: any) => void>>();
  const winBubble = new Map<string, Set<(e: any) => void>>();
  const addWin = (type: string, fn: (e: any) => void, cap?: boolean | { capture?: boolean }) => {
    const map = (typeof cap === "boolean" ? cap : !!cap?.capture) ? winCapture : winBubble;
    let set = map.get(type);
    if (!set) map.set(type, (set = new Set()));
    set.add(fn);
  };
  const rmWin = (type: string, fn: (e: any) => void, cap?: boolean | { capture?: boolean }) => {
    ((typeof cap === "boolean" ? cap : !!cap?.capture) ? winCapture : winBubble).get(type)?.delete(fn);
  };

  const timeouts = new Set<ReturnType<typeof setTimeout>>();
  const intervals = new Set<ReturnType<typeof setInterval>>();
  const rafs = new Set<ReturnType<typeof setTimeout>>();
  const cancelPendingTimers = () => {
    for (const id of rafs) clearTimeout(id);
    rafs.clear();
    for (const id of timeouts) clearTimeout(id);
    timeouts.clear();
    for (const id of intervals) clearInterval(id);
    intervals.clear();
  };

  let hasTeardownErr = false;
  let teardownErr: unknown;
  const runGuarded = (fn: () => void) => {
    try {
      fn();
    } catch (e) {
      if (!hasTeardownErr) {
        hasTeardownErr = true;
        teardownErr = e;
      }
    }
  };
  const runGuardedAsync = async (fn: () => Promise<void>) => {
    try {
      await fn();
    } catch (e) {
      if (!hasTeardownErr) {
        hasTeardownErr = true;
        teardownErr = e;
      }
    }
  };

  const mount = async (app: App, node: any) => {
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, node), root as unknown as Element);
    await flush();
    await flush();
  };

  const makeApp = (opts: MakeAppOpts) => {
    const store = new Store();
    const homeTabId = nextTabId++;
    const sessionTabs = (opts.sessionTabs ?? [{ kind: { pi_tab: {} }, title: "pi", status: "running", waiting: false }]).map((spec) => ({
      id: spec.id ?? nextTabId++, machine: 0, kind: spec.kind, title: spec.title,
      status: spec.status ?? "running", agent: "idle", waiting: !!spec.waiting, question: false, unseen: false, has_term: true,
    }));
    const openSessions: any[] = [
      { id: 100, machine: 0, agent: "pi", pi_session_id: "home-1", project_id: 0, cwd: "/home", active_tab: homeTabId, home: true, title: "Atlas" },
    ];
    const sections: Record<string, any> = {
      projects: { projects: [{ id: 1, machine: 0, group: "projects", name: "alpha", cwd: "/alpha", label: "alpha" }] },
      sessions: { open_sessions: openSessions, current_session: opts.sessionId ?? 0, home: 100 },
      view: { home_open: false, layout: { left_open: true, right_open: false, left_width: 300, right_width: 320, left_tab: "sessions", collapsed: [] } },
      settings: { settings: { agent_name: "Atlas" } },
      notifications: { agent: { unread: opts.agentUnread ?? 0 } },
      web: { atlas: true, open: [], watch: [], deck: opts.deck ?? [], fleet: { waiting: 0, errors: 0, unseen: 0, working: 0 } },
      "tabs:100": [{
        id: homeTabId, machine: 0, kind: { pi_tab: {} }, title: "Atlas", status: opts.homeStatus ?? "running",
        agent: "idle", waiting: false, question: false, unseen: false, has_term: true, ...(opts.homeTabOver ?? {}),
      }],
    };
    if (opts.homeMark) sections["webst:100"] = { from: homeTabId, tabs: { [String(homeTabId)]: opts.homeMark } };
    if (opts.sessionId) {
      openSessions.push({ id: opts.sessionId, machine: 0, agent: "pi", pi_session_id: "s-1", project_id: 1, cwd: "/alpha", active_tab: sessionTabs[0].id, title: "Work" });
      sections[`tabs:${opts.sessionId}`] = sessionTabs;
      const marks: Record<string, [string, string, number, string?]> = {};
      for (const t of sessionTabs) if (t.waiting) marks[String(t.id)] = ["waiting", "waiting", -1, "Choose 1-3"];
      if (Object.keys(marks).length) sections[`webst:${opts.sessionId}`] = { from: Number(Object.keys(marks)[0]), tabs: marks };
    }
    if (opts.extraSections) Object.assign(sections, opts.extraSections);
    store.applyFull({ version: 1, state: sections });

    const commands: object[] = [];
    const sentInput: Uint8Array[] = [];
    const toasts: Array<{ text: string; err: boolean }> = [];
    const goCalls: Array<Partial<App["route"]>> = [];
    const jsonListeners = new Map<string, Set<(m: any) => void>>();
    let nextChan = 1;
    const attach = opts.attach ?? true;
    const link: any = {
      up: true, serial: 1, status: { kind: "up" }, store,
      run: async (cmd: object) => (commands.push(cmd), { ok: true, data: {} }),
      onJson: (type: string, fn: (m: any) => void) => {
        let set = jsonListeners.get(type);
        if (!set) jsonListeners.set(type, (set = new Set()));
        set.add(fn);
        return () => set!.delete(fn);
      },
      onChannel: () => () => {},
      sendJson(m: any) {
        if (m?.type === "term.attach" && attach) {
          const reply = { type: "term.attached", id: m.id, tab_id: m.tab_id, channel: nextChan++ };
          for (const fn of [...(jsonListeners.get("term.attached") ?? [])]) fn(reply);
        }
      },
      sendFrame(_ch: number, kind: number, payload: Uint8Array) { if (kind === 1) sentInput.push(payload); },
    };
    const overlay: Overlay = { ...NO_OVERLAY, atlas: opts.atlasOpen };
    const app: App = {
      link, store, phone: opts.phone ?? true, run: link.run,
      toast(text, err = false) { toasts.push({ text, err: !!err }); },
      overlay, setOverlay(o) { Object.assign(overlay, o); },
      route: opts.sessionId ? { screen: "session", session: opts.sessionId, project: 0 } : { screen: "home", session: 0, project: 0 },
      go(r) { goCalls.push(r); Object.assign(app.route, r); },
      fit: () => null, wish() {}, async unpair() {},
    };
    return { app, store, commands, sentInput, toasts, goCalls, tabIds: sessionTabs.map((t) => t.id) };
  };

  try {
    saveProp(g, "document", doc);
    saveProp(g, "Event", FakeEvent);
    saveProp(g, "requestAnimationFrame", (cb: () => void) => {
      const id = setTimeout(() => {
        rafs.delete(id);
        cb();
      }, 0);
      rafs.add(id);
      return id;
    });
    saveProp(g, "cancelAnimationFrame", (id: any) => {
      rafs.delete(id);
      clearTimeout(id);
    });
    saveProp(g, "ResizeObserver", class { observe() {} disconnect() {} });
    saveProp(g, "window", {
      innerWidth: 1280,
      isSecureContext: true,
      matchMedia: (q: string) => ({ matches: q === "(pointer: coarse)" || q === "(max-width: 760px)", media: q, addEventListener() {}, removeEventListener() {} }),
      setTimeout: (fn: (...args: any[]) => void, ms?: number, ...args: any[]) => {
        const id = setTimeout((...cbArgs: any[]) => {
          timeouts.delete(id);
          fn(...cbArgs);
        }, ms, ...args);
        timeouts.add(id);
        return id;
      },
      clearTimeout: (id: any) => {
        timeouts.delete(id);
        clearTimeout(id);
      },
      setInterval: (fn: (...args: any[]) => void, ms?: number, ...args: any[]) => {
        const id = setInterval(fn, ms, ...args);
        intervals.add(id);
        return id;
      },
      clearInterval: (id: any) => {
        intervals.delete(id);
        clearInterval(id);
      },
      addEventListener: addWin, removeEventListener: rmWin,
      dispatchEvent(e: any) {
        for (const fn of [...(winCapture.get(e.type) ?? [])]) fn(e);
        if (!e.propagationStopped) for (const fn of [...(winBubble.get(e.type) ?? [])]) fn(e);
      },
      visualViewport: { height: 700, offsetTop: 0, addEventListener() {}, removeEventListener() {} },
    });

    bundle.composerDrafts.reset();
    bundle.composerModes.reset();

    await run({
      doc, root, bundle, mount, makeApp,
      onCleanup: (fn) => cleanups.push(fn),
      setClipboard: (readText) => saveProp(g, "navigator", { clipboard: { readText } }),
    });
  } finally {
    runGuarded(() => bundle.render(null, root as unknown as Element));
    runGuarded(() => bundle.composerDrafts.reset());
    runGuarded(() => bundle.composerModes.reset());
    runGuarded(cancelPendingTimers);
    await runGuardedAsync(flush);
    runGuarded(cancelPendingTimers);
    while (cleanups.length) {
      const fn = cleanups.pop()!;
      runGuarded(fn);
    }
  }
  if (hasTeardownErr) throw teardownErr;
}

const findKeysToggle = (el: FakeElement) => el.find((n) => n.localName === "button" && n.getAttribute("aria-label") === "Switch to terminal keys");
const findComposeToggle = (el: FakeElement) => el.find((n) => n.localName === "button" && n.getAttribute("aria-label") === "Switch to message composer");
const findComposer = (el: FakeElement) => el.find((n) => n.localName === "textarea" && n.hasClass("composer-input"));
const findSend = (el: FakeElement) => el.find((n) => n.localName === "button" && n.hasClass("send"));
const dec = (bs: Uint8Array[]) => bs.map((b) => new TextDecoder().decode(b));

function makeDeckSections(cards: Array<{ id: number; tabId: number; agent: string; title: string; mark: [string, string, number, string]; waiting?: boolean; question?: boolean }>) {
  const open_sessions: any[] = [{ id: 100, machine: 0, agent: "pi", pi_session_id: "h", project_id: 0, cwd: "/h", active_tab: 99, home: true, title: "Atlas" }];
  const extra: Record<string, any> = {};
  for (const c of cards) {
    open_sessions.push({ id: c.id, machine: 0, agent: c.agent, pi_session_id: `s${c.id}`, project_id: 1, cwd: "/a", active_tab: c.tabId, title: c.title });
    extra[`tabs:${c.id}`] = [{
      id: c.tabId, machine: 0, kind: { [c.agent === "claude" ? "claude_tab" : "pi_tab"]: {} },
      title: c.agent, status: "running", agent: "idle", waiting: c.waiting ?? true, question: c.question ?? false, unseen: false,
    }];
    extra[`webst:${c.id}`] = { from: c.tabId, tabs: { [String(c.tabId)]: c.mark } };
  }
  return { sessions: { home: 100, current_session: 0, open_sessions }, ...extra };
}

const PR_31 = {
  n: 1, revert: false, reverts: "", started_at: 1, ended_at: 0, end: "",
  pr: { number: 31, url: "https://github.com/acme/tools/pull/31", head_sha: "b".repeat(40), size_known: true, additions: 9, deletions: 2, ci: "success", ci_sha: "b".repeat(40), review: "approve", review_sha: "b".repeat(40) },
  merged_sha: "", merged_at: 0, live: { at: 0, verified: false, how: "" },
  outcome: { pre: { from: 0, to: 0, hits: 0, opportunities: 0 }, frozen_at: 0, verdicts: [] },
};
const PREVIEW_31 = {
  outcome: "preview_ready", continue_on_mac: false, merge_token: "aabbccdd11223344",
  repo: "acme/tools", pr_number: 31, pr_url: "https://github.com/acme/tools/pull/31",
  diff_url: "https://github.com/acme/tools/pull/31/files", base_ref: "main",
  base_sha: "a".repeat(40), head_sha: "b".repeat(40), additions: 9, deletions: 2,
  files: ["src/retry.odin"], ci_state: "success", review_decision: "approve",
};
const mkFinding = (over: Record<string, any> = {}) => ({
  id: "f_phone0000001", v: 1, case_id: "case_pc_phone", title: "Retry storm",
  cause: "no jitter", change: "add jitter", repo: "tools",
  group: "active", status: "found", actions: ["fix", "later", "not_this"],
  target: { key: "poll:retry", filters: { harness: "pi", role: "worker" }, tools: ["bash"], version: 3 },
  attempts: [], decision: { kind: "", reason: "", note: "", until: 0, at: 0 }, history: [], merge_ready_reason: "",
  ...over,
});

// ---- Atlas phone chrome, keyboard routing, tab switching, start/exit states ----

test("phone Atlas: Chat composer default, Keys + Show keyboard focus routing, overlay over session, non-Chat draft survival, start/exit bars", async () => {
  // 1. Default composer -> Keys toggle -> synchronous Show keyboard focus.
  await withPhoneDom(async ({ doc, root, bundle, mount, makeApp }) => {
    const { app } = makeApp({ atlasOpen: true, homeStatus: "running" });
    await mount(app, bundle.h(bundle.Main, {}));
    const atlasPage = root.find((el) => el.hasClass("atlas-page") && el.hasClass("phone"))!;
    assert.ok(atlasPage);

    const composer = findComposer(atlasPage)!;
    assert.ok(composer && findSend(atlasPage));
    assert.deepEqual([composer.getAttribute("autocorrect"), composer.getAttribute("autocapitalize"), composer.getAttribute("enterkeyhint")], ["on", "sentences", "enter"]);

    findKeysToggle(atlasPage)!.click();
    await flush();
    const showKb = atlasPage.find((el) => el.localName === "button" && el.hasClass("show-kb"))!;
    assert.ok(showKb && /Show keyboard/.test(showKb.textContent) && findComposeToggle(atlasPage) && atlasPage.one("keybar"));
    assert.equal(termRecords.length, 1);
    const rec = termRecords[0];
    assert.deepEqual(rec.keyboardCalls.at(-1), { on: true, viaField: true });
    assert.ok(rec.field);

    const pd = new FakeEvent("pointerdown", { bubbles: true, cancelable: true });
    showKb.dispatchEvent(pd);
    assert.equal(pd.defaultPrevented, true, "Show keyboard pointerdown prevents blur");
    assert.equal(doc.activeElement, null);
    showKb.click();
    assert.equal(rec.showKeyboardCalls, 1);
    assert.equal(doc.activeElement, rec.field.el as unknown as FakeElement, "synchronous focus inside click");

    // Mobile tab labels, raw keybar layout, floating Newest button, and Take Back Inbox notice.
    const tabs = atlasPage.findAll((el) => el.localName === "button" && el.getAttribute("role") === "tab").map((el) => el.textContent);
    assert.deepEqual(tabs, ["Chat", "Inbox", "Memory", "Insights", "Activity"]);
    const keyLabels = atlasPage.one("keybar")!.findAll((el) => el.localName === "button").map((el) => el.textContent);
    assert.deepEqual(keyLabels.slice(0, 7), ["Esc", "Tab", "←", "↓", "↑", "→", "^C"]);
    assert.ok(keyLabels.includes("⇧Tab") && keyLabels.includes("Paste"));

    assert.equal(atlasPage.one("term-newest"), null);
    rec.emitScroll({ baseY: 120, viewportY: 80, alternate: false });
    await flush();
    assert.equal(atlasPage.one("term-newest")?.textContent, "↓ Newest");
    rec.emitOutput(4);
    await flush();
    assert.equal(atlasPage.one("term-newest")?.textContent, "↓ Newest · 4");
    atlasPage.one("term-newest")!.click();
    await flush();
    assert.equal(rec.scrollToBottomCalls, 1);
    assert.equal(atlasPage.one("term-newest"), null);

    // Return to composer, type draft, switch to Inbox (hides composer & show-kb, shows Take Back), return to Chat.
    findComposeToggle(atlasPage)!.click();
    await flush();
    findComposer(atlasPage)!.typeIn("unsent atlas note");
    await flush();
    const tabBtn = (label: string) => atlasPage.find((el) => el.localName === "button" && el.getAttribute("role") === "tab" && el.textContent.startsWith(label))!;
    tabBtn("Inbox").click();
    await flush();
    assert.equal(findComposer(atlasPage), null);
    assert.equal(atlasPage.one("show-kb"), null);
    assert.match(atlasPage.textContent, /Take Back/);
    tabBtn("Chat").click();
    await flush();
    assert.equal(findComposer(atlasPage)?.value, "unsent atlas note");
  });

  // 2. Atlas open over a session covers session terminal and focuses Atlas's own field.
  await withPhoneDom(async ({ doc, root, bundle, mount, makeApp }) => {
    const { app } = makeApp({ atlasOpen: true, homeStatus: "running", sessionId: 55 });
    await mount(app, bundle.h(bundle.Main, {}));
    const atlasPage = root.find((el) => el.hasClass("atlas-page") && el.hasClass("phone"))!;
    findKeysToggle(atlasPage)!.click();
    await flush();
    assert.equal(termRecords.length, 2);
    const atlasRec = termRecords.find((r) => r.host && atlasPage.contains(r.host))!;
    const sessionRec = termRecords.find((r) => r !== atlasRec)!;
    assert.deepEqual(sessionRec.keyboardCalls.at(-1), { on: false, viaField: true });
    assert.deepEqual(atlasRec.keyboardCalls.at(-1), { on: true, viaField: true });
    atlasPage.one("show-kb")!.click();
    assert.equal(doc.activeElement, atlasRec.field?.el as unknown as FakeElement);
  });

  // 3. not_started shows Start Atlas; exited shows ExitedBar + Restart + composer.
  await withPhoneDom(async ({ root, bundle, mount, makeApp }) => {
    const { app } = makeApp({ atlasOpen: true, homeStatus: "not_started" });
    await mount(app, bundle.h(bundle.Main, {}));
    const p = root.find((el) => el.hasClass("atlas-page") && el.hasClass("phone"))!;
    assert.equal(findComposer(p), null);
    assert.equal(p.one("show-kb"), null);
    assert.ok(p.find((el) => el.localName === "button" && el.textContent.includes("Start Atlas")));
  });
  await withPhoneDom(async ({ root, bundle, mount, makeApp }) => {
    const { app } = makeApp({ atlasOpen: true, homeStatus: "exited" });
    await mount(app, bundle.h(bundle.Main, {}));
    const p = root.find((el) => el.hasClass("atlas-page") && el.hasClass("phone"))!;
    assert.ok(p.one("exited-bar") && p.button("Restart") && findComposer(p));
  });
});

// ---- Phone keybar Paste modifier clearing & Composer submit/safety/drafts/modes ----

test("phone keybar Paste clears armed Alt/Ctrl synchronously before view.paste()", async () => {
  await withPhoneDom(async ({ root, bundle, mount, makeApp, setClipboard }) => {
    setClipboard(async () => "a");
    const { app, sentInput } = makeApp({ atlasOpen: false, sessionId: 77, sessionTabs: [{ kind: { shell_tab: {} }, title: "zsh" }] });
    await mount(app, bundle.h(bundle.PhoneSession, { id: 77 }));
    assert.equal(findComposer(root), null, "shell defaults to raw keys");
    const keyBtn = (l: string) => root.find((el) => el.localName === "button" && el.hasClass("key") && el.textContent === l)!;

    for (const mod of ["Alt", "Ctrl"]) {
      const btn = keyBtn(mod);
      btn.click();
      await flush();
      assert.equal(btn.hasClass("on"), true, `${mod} armed`);
      sentInput.length = 0;
      keyBtn("Paste").click();
      await flush();
      assert.deepEqual(sentInput.map((b) => [...b]), [[0x61]], `${mod} cleared before 1-char paste`);
      assert.equal(btn.hasClass("on"), false);
    }
  });
});

test("phone composer: multi-line submit (Send, Cmd/Ctrl+Enter), empty/whitespace guard, detach-before-Enter toast", async () => {
  // 1. Multi-line Send, plain Enter newline, Cmd+Enter, Ctrl+Enter.
  await withPhoneDom(async ({ root, bundle, mount, makeApp }) => {
    const { app, sentInput } = makeApp({ atlasOpen: false, sessionId: 80, sessionTabs: [{ kind: { claude_tab: {} }, title: "claude" }] });
    await mount(app, bundle.h(bundle.PhoneSession, { id: 80 }));
    const composer = findComposer(root)!;
    assert.ok(composer && findSend(root) && root.one("show-kb") === null);

    composer.typeIn("first line");
    await flush();
    const plainEnter = new FakeEvent("keydown", { bubbles: true, cancelable: true, key: "Enter" });
    composer.dispatchEvent(plainEnter);
    assert.equal(plainEnter.defaultPrevented, false);
    assert.equal(termRecords[0].pasteCalls.length, 0);
    assert.equal(composer.value, "first line");

    composer.typeIn("first line\nsecond line");
    await flush();
    sentInput.length = 0;
    findSend(root)!.click();
    await wait(45);
    assert.deepEqual(termRecords[0].pasteCalls, ["first line\nsecond line"]);
    assert.deepEqual(dec(sentInput), ["first line\nsecond line", "\r"]);
    assert.equal(findComposer(root)!.value, "");

    for (const [text, mod] of [["via cmd enter\nline 2", { metaKey: true }], ["via ctrl enter", { ctrlKey: true }]] as const) {
      const c = findComposer(root)!;
      c.typeIn(text);
      await flush();
      termRecords[0].pasteCalls.length = 0;
      sentInput.length = 0;
      const ev = new FakeEvent("keydown", { bubbles: true, cancelable: true, key: "Enter", ...mod });
      c.dispatchEvent(ev);
      await wait(45);
      assert.equal(ev.defaultPrevented, true);
      assert.deepEqual(termRecords[0].pasteCalls, [text]);
      assert.equal(findComposer(root)!.value, "");
    }
  });

  // 2. Empty & whitespace-only Send disabled and sends nothing while waiting.
  await withPhoneDom(async ({ root, bundle, mount, makeApp }) => {
    const { app, sentInput } = makeApp({ atlasOpen: false, sessionId: 83, sessionTabs: [{ kind: { claude_tab: {} }, title: "claude", waiting: true }] });
    await mount(app, bundle.h(bundle.PhoneSession, { id: 83 }));
    const composer = findComposer(root)!;
    for (const [draft, mod] of [["", { metaKey: true }], ["   \n  ", { ctrlKey: true }]] as const) {
      composer.typeIn(draft);
      await flush();
      assert.equal(findSend(root)!.disabled, true);
      sentInput.length = 0;
      findSend(root)!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
      composer.dispatchEvent(new FakeEvent("keydown", { bubbles: true, cancelable: true, key: "Enter", ...mod }));
      await wait(45);
      assert.equal(sentInput.length, 0);
      assert.equal(termRecords[0].pasteCalls.length, 0);
    }
    composer.typeIn("check logs");
    await flush();
    assert.equal(findSend(root)!.disabled, false);
  });

  // 3. Link detach before 30ms CR timer fires alerts user and skips CR.
  await withPhoneDom(async ({ root, bundle, mount, makeApp }) => {
    const { app, sentInput, toasts } = makeApp({ atlasOpen: false, sessionId: 85, sessionTabs: [{ kind: { pi_tab: {} }, title: "pi" }] });
    await mount(app, bundle.h(bundle.PhoneSession, { id: 85 }));
    findComposer(root)!.typeIn("run tests");
    await flush();
    sentInput.length = 0;
    toasts.length = 0;
    findSend(root)!.click();
    app.link.serial += 1;
    await wait(50);
    assert.deepEqual(dec(sentInput), ["run tests"]);
    assert.ok(toasts.some((t) => t.err && /Disconnected before sending Enter/.test(t.text)));
  });
});

test("phone composer: per-tab drafts & Keys/Composer modes persist across switches, hand off focus, and prune closed tabs", async () => {
  await withPhoneDom(async ({ doc, root, bundle, mount, makeApp }) => {
    const { app, store, tabIds } = makeApp({
      atlasOpen: false, sessionId: 81,
      sessionTabs: [{ kind: { pi_tab: {} }, title: "pi" }, { kind: { claude_tab: { codex: true } }, title: "codex" }, { kind: { shell_tab: {} }, title: "zsh" }],
    });
    const [piId, codexId, shellId] = tabIds;
    const rerender = () => mount(app, bundle.h(bundle.PhoneSession, { id: 81 }));
    const switchTab = async (nextId: number) => {
      const open = store.openSessions.map((s) => (s.id === 81 ? { ...s, active_tab: nextId } : s));
      store.applyDelta({ version: store.version + 1, sections: { sessions: { open_sessions: open, current_session: 81, home: 100 } } });
      await rerender();
    };
    await rerender();

    // Draft on pi survives Composer -> Keys (has-draft + mode override) -> switch to codex & shell -> return to pi.
    findComposer(root)!.typeIn("pi draft\nline 2");
    await flush();
    findKeysToggle(root)!.click();
    await flush();
    assert.equal(findComposer(root), null);
    assert.equal(bundle.composerModes.get(piId), false);
    assert.equal(findComposeToggle(root)!.hasClass("has-draft"), true);

    // Visit codex (keeps default Composer), type second draft; visit shell (raw keys, no Compose toggle).
    await switchTab(codexId);
    assert.equal(findComposer(root)!.value, "");
    findComposer(root)!.typeIn("codex draft");
    await flush();
    findKeysToggle(root)!.click();
    await flush();
    assert.equal(bundle.composerModes.get(codexId), false);

    await switchTab(shellId);
    assert.equal(findComposer(root), null);
    assert.ok(root.one("show-kb"));
    assert.equal(findComposeToggle(root), null);

    // Return to pi: remembers Keys mode; Compose toggle calls showKeyboard() synchronously, focuses composer, clears override, keeps draft.
    await switchTab(piId);
    assert.equal(findComposer(root), null);
    const beforeCalls = termRecords[0].showKeyboardCalls;
    findComposeToggle(root)!.click();
    assert.equal(termRecords[0].showKeyboardCalls, beforeCalls + 1, "synchronous showKeyboard on Compose toggle");
    await flush();
    assert.equal(doc.activeElement, findComposer(root));
    assert.equal(bundle.composerModes.get(piId), undefined);
    assert.equal(findComposer(root)!.value, "pi draft\nline 2");

    // Sending on pi clears only pi's draft; closing codex prunes both its draft and mode override.
    findSend(root)!.click();
    await flush();
    assert.deepEqual([bundle.composerDrafts.get(piId), bundle.composerDrafts.get(codexId)], ["", "codex draft"]);
    store.applyDelta({ version: store.version + 1, sections: { "tabs:81": store.tabs(81).filter((t) => t.id !== codexId) } });
    await rerender();
    assert.deepEqual([bundle.composerDrafts.size, bundle.composerModes.size], [0, 0]);
  });
});

test("phone waiting bar & helpers: quick-reply preserves draft, /, Shift+Tab, Paste fallback, DECCKM arrows, and ^C clears Ctrl", async () => {
  await withPhoneDom(async ({ doc, root, bundle, mount, makeApp, setClipboard }) => {
    let shouldDeny = false;
    setClipboard(async () => {
      if (shouldDeny) throw new Error("NotAllowedError");
      return "pasted snippet";
    });
    const { app, sentInput, toasts } = makeApp({ atlasOpen: false, sessionId: 82, sessionTabs: [{ kind: { pi_tab: {} }, title: "pi", waiting: true }] });
    await mount(app, bundle.h(bundle.PhoneSession, { id: 82 }));

    const wb = root.one("waiting-bar")!;
    assert.deepEqual(wb.findAll((el) => el.localName === "button").map((el) => el.textContent), ["y", "n", "↑", "↓", "Enter", "Esc", "^C", "1", "2", "3"]);
    const composer = findComposer(root)!;
    assert.ok(composer);

    // "/" inserts and focuses composer.
    root.find((el) => el.localName === "button" && el.getAttribute("aria-label") === "Insert slash command")!.click();
    await flush();
    assert.deepEqual([composer.value, doc.activeElement, composer.selectionStart], ["/", composer, 1]);

    // Quick-reply "y" & Shift+Tab send without wiping draft.
    sentInput.length = 0;
    wb.button("y")!.click();
    await flush();
    assert.deepEqual(dec(sentInput), ["y"]);
    assert.equal(composer.value, "/");

    sentInput.length = 0;
    root.find((el) => el.localName === "button" && el.getAttribute("aria-label") === "Shift Tab")!.click();
    await flush();
    assert.deepEqual(dec(sentInput), ["\x1b[Z"]);
    assert.equal(composer.value, "/");

    // Paste inserts at cursor; denied Paste keeps draft, focuses composer, and toasts.
    const pasteBtn = root.find((el) => el.localName === "button" && el.getAttribute("aria-label") === "Paste into composer")!;
    composer.setSelectionRange(1, 1);
    pasteBtn.click();
    await flush();
    assert.deepEqual([composer.value, composer.selectionStart], ["/pasted snippet", 15]);

    shouldDeny = true;
    toasts.length = 0;
    pasteBtn.click();
    await flush();
    assert.deepEqual([composer.value, doc.activeElement], ["/pasted snippet", composer]);
    assert.ok(toasts.some((t) => /Paste/.test(t.text)));
  });

  // Claude waiting bar in Composer & Keys modes + DECCKM arrow encoding + ^C clearing armed Ctrl.
  await withPhoneDom(async ({ root, bundle, mount, makeApp }) => {
    const { app, sentInput } = makeApp({ atlasOpen: false, sessionId: 90, sessionTabs: [{ kind: { claude_tab: {} }, title: "claude", waiting: true }] });
    await mount(app, bundle.h(bundle.PhoneSession, { id: 90 }));
    const claudeKeys = ["1", "2", "3", "↑", "↓", "Enter", "Esc", "^C", "y", "n"];
    assert.deepEqual(root.one("waiting-bar")!.findAll((el) => el.localName === "button").map((el) => el.textContent), claudeKeys);

    findKeysToggle(root)!.click();
    await flush();
    const keybar = root.one("keybar")!;
    assert.deepEqual(keybar.findAll((el) => el.localName === "button").map((el) => el.textContent), claudeKeys);

    for (const [appCursor, want] of [[false, ["\x1b[A", "\x1b[B"]], [true, ["\x1bOA", "\x1bOB"]]] as const) {
      termRecords[0].appCursorMode = appCursor;
      sentInput.length = 0;
      keybar.button("↑")!.click();
      keybar.button("↓")!.click();
      assert.deepEqual(dec(sentInput), want);
    }
    sentInput.length = 0;
    keybar.button("^C")!.click();
    assert.deepEqual(sentInput.map((b) => [...b]), [[3]]);
  });

  await withPhoneDom(async ({ root, bundle, mount, makeApp }) => {
    const { app, store, sentInput, tabIds } = makeApp({ atlasOpen: false, sessionId: 902, sessionTabs: [{ kind: { shell_tab: {} }, title: "zsh", waiting: false }] });
    await mount(app, bundle.h(bundle.PhoneSession, { id: 902 }));
    const keyBtn = (l: string) => root.find((el) => el.localName === "button" && el.hasClass("key") && el.textContent === l)!;
    keyBtn("Ctrl").click();
    await flush();
    assert.equal(keyBtn("Ctrl").hasClass("on"), true);

    store.applyDelta({ version: 2, sections: { "webst:902": { from: tabIds[0], tabs: { [String(tabIds[0])]: ["waiting", "waiting", -1, "Continue?"] } } } });
    await mount(app, bundle.h(bundle.PhoneSession, { id: 902 }));
    sentInput.length = 0;
    keyBtn("^C").click();
    assert.deepEqual(sentInput.map((b) => [...b]), [[3]]);

    store.applyDelta({ version: 3, sections: { "webst:902": { from: 0, tabs: {} } } });
    await mount(app, bundle.h(bundle.PhoneSession, { id: 902 }));
    assert.equal(keyBtn("Ctrl").hasClass("on"), false, "^C cleared armed Ctrl");
  });
});

// ---- Desktop layout, PhoneHome consolidated Atlas button, Next waiting & header swipe ----

test("desktop layout, PhoneHome header Atlas button, and PhoneSession Next waiting pill + guarded header swipe", async () => {
  // 1. Desktop sidebar + Deck / Session / Atlas in centre.
  await withPhoneDom(async ({ root, bundle, mount, makeApp }) => {
    const { app, commands } = makeApp({ atlasOpen: false, phone: false, sessionId: 60, sessionTabs: [{ kind: { claude_tab: {} }, title: "claude" }] });
    app.route = { screen: "home", session: 0, project: 0 };
    await mount(app, bundle.h(bundle.Main, {}));
    assert.ok(root.one("side-col")?.one("sidebar") && root.one("centre")?.one("deck"));
    assert.equal(root.one("phone-switch"), null);

    app.route = { screen: "session", session: 60, project: 0 };
    await mount(app, bundle.h(bundle.Main, {}));
    assert.ok(root.one("centre")?.one("phone-screen")?.one("tabstrip"));
    assert.equal(findComposer(root), null);
    assert.equal(root.one("keybar"), null);
    assert.equal(root.one("show-kb"), null);
    assert.deepEqual(termRecords.at(-1)!.keyboardCalls.at(-1), { on: true, viaField: false });
    findComposeToggle(root)!.click();
    await flush();
    assert.ok(findComposer(root));

    root.one("agent-btn")!.click();
    await mount(app, bundle.h(bundle.Main, {}));
    const page = root.one("centre")!.one("atlas-page")!;
    assert.ok(page && !page.hasClass("phone") && root.one("side-col"));
    assert.match(page.textContent, /Insights & Problems/);
    assert.equal(commands.some((c: any) => c.type === "set_home"), false);
  });

  // 2. PhoneHome consolidated header button with live dot, unread badge, no duplicate bar.
  await withPhoneDom(async ({ root, bundle, mount, makeApp }) => {
    const { app } = makeApp({ atlasOpen: false, homeStatus: "running", homeTabOver: { waiting: true }, homeMark: ["waiting", "waiting", -1, "Need review"], agentUnread: 4 });
    await mount(app, bundle.h(bundle.Main, {}));
    assert.equal(root.one("phone-atlas-bar"), null);
    assert.equal(root.one("atlas-sidebar-btn"), null);
    const btn = root.find((el) => el.localName === "button" && el.hasClass("agent-btn"))!;
    assert.equal(btn.getAttribute("aria-label"), "Atlas, needs you, 4 unread");
    assert.equal(btn.getAttribute("aria-pressed"), "false");
    assert.ok(btn.find((el) => el.hasClass("agent-status-dot") && el.hasClass("waiting")));
    assert.equal(btn.one("badge")?.textContent, "4");
    btn.click();
    assert.equal(app.overlay.atlas, true);
  });

  // 3. PhoneSession Next waiting pill + guarded header swipe + hidden when alone.
  await withPhoneDom(async ({ root, bundle, mount, makeApp }) => {
    const { app, commands, goCalls, tabIds } = makeApp({
      atlasOpen: false, sessionId: 91, sessionTabs: [{ kind: { pi_tab: {} }, title: "pi", waiting: true }],
      deck: [{ session: 91, group: "needs_you", tab: 0 }, { session: 92, group: "needs_you", tab: 920 }, { session: 93, group: "needs_you", tab: 930 }, { session: 94, group: "working", tab: 940 }],
    });
    app.store.web!.deck[0].tab = tabIds[0];
    await mount(app, bundle.h(bundle.PhoneSession, { id: 91 }));

    const nextBtn = root.find((el) => el.localName === "button" && el.getAttribute("aria-label") === "Next waiting session")!;
    assert.equal(nextBtn.textContent, "Next · 2");
    commands.length = 0; goCalls.length = 0;
    nextBtn.click();
    await flush();
    assert.deepEqual(commands, [{ type: "focus_session", session: 92 }, { type: "focus_tab", tab_id: 920 }]);
    assert.deepEqual(goCalls, [{ screen: "session", session: 92 }]);

    const header = root.find((el) => el.localName === "header" && el.hasClass("phone-bar"))!;
    const swipe = async (x0: number, x1: number, multi = false) => {
      commands.length = 0;
      header.dispatchEvent(new FakeEvent("touchstart", { touches: [{ clientX: x0, clientY: 20 }] }));
      if (multi) header.dispatchEvent(new FakeEvent("touchmove", { touches: [{ clientX: x0 - 20, clientY: 20 }, { clientX: x0 - 10, clientY: 20 }] }));
      header.dispatchEvent(new FakeEvent("touchend", { changedTouches: [{ clientX: x1, clientY: 22 }] }));
      await flush();
    };
    await swipe(220, 140);
    assert.deepEqual(commands, [{ type: "focus_session", session: 92 }, { type: "focus_tab", tab_id: 920 }]);
    await swipe(100, 180);
    assert.deepEqual(commands, [{ type: "focus_session", session: 93 }, { type: "focus_tab", tab_id: 930 }]);
    for (const [x0, x1, multi] of [[12, 120, false], [200, 100, true], [200, 170, false]] as const) {
      await swipe(x0, x1, multi);
      assert.deepEqual(commands, [], "left-edge, multi-touch, and short swipes ignored");
    }
  });

  await withPhoneDom(async ({ root, bundle, mount, makeApp }) => {
    const { app, tabIds } = makeApp({ atlasOpen: false, sessionId: 95, sessionTabs: [{ kind: { pi_tab: {} }, title: "pi", waiting: true }], deck: [{ session: 95, group: "needs_you", tab: 0 }] });
    app.store.web!.deck[0].tab = tabIds[0];
    await mount(app, bundle.h(bundle.PhoneSession, { id: 95 }));
    assert.equal(root.find((el) => el.getAttribute("aria-label") === "Next waiting session"), null);
  });
});

// ---- Deck inline Needs-you actions, desktop PanelsSheet & mod panels, confirmation swap refusal ----

test("Deck inline Needs-you actions, desktop PanelsSheet & mod panels, and Confirm swap/reorder refusal", async () => {
  // 1. Phone Deck 4 card types + PanelsSheet read-only Mac notice.
  await withPhoneDom(async ({ root, bundle, mount, makeApp }) => {
    const { app, commands, goCalls } = makeApp({
      atlasOpen: false, phone: true,
      deck: [201, 202, 203, 204].map((s) => ({ session: s, group: "needs_you" as const, tab: s * 10 })),
      extraSections: {
        ...makeDeckSections([
          { id: 201, tabId: 2010, agent: "pi", title: "Confirm card", mark: ["waiting", "waiting", -1, "Needs confirm"] },
          { id: 202, tabId: 2020, agent: "claude", title: "Held card", mark: ["waiting", "waiting", -1, "Held message"] },
          { id: 203, tabId: 2030, agent: "pi", title: "Question card", mark: ["question", "question", -1, "1 open action item"], waiting: false, question: true },
          { id: 204, tabId: 2040, agent: "claude", title: "Prompt card", mark: ["waiting", "waiting", -1, "Run npm test?"] },
        ]),
        confirmations: { pending_confirmations: [{ token: "tok-201", summary: "Close running tab?", command: { type: "close_tab", tab_id: 2010 }, class: "tab_close", caller: { kind: "panel", tab_id: 2010 } }] },
        webbars: [{ tab: 2020, harness: "claude", kind: "held", tone: "waiting", text: "1 message from Atlas waits", actions: [{ label: "Drop", command: { type: "claude_held", tab_id: 2020, op: "drop" } }, { label: "Send now", command: { type: "claude_held", tab_id: 2020, op: "send" } }] }],
        "action_items:2030": [{ id: "ai-1", rev: 3, title: "Choose rollout strategy", context: "Canary rolls out to 10% first.", mode: "single", options: [{ label: "Canary" }, { label: "Full" }], status: "open" }],
      },
    });
    await mount(app, bundle.h(bundle.Deck, {}));
    const cards = root.all("card");
    assert.equal(cards.length, 4);

    // Card 1: Confirm & Cancel act inline; pointerdown stops Peek propagation.
    const pd = new FakeEvent("pointerdown", { bubbles: true, cancelable: true });
    cards[0].button("Confirm")!.dispatchEvent(pd);
    assert.equal(pd.propagationStopped, true);
    commands.length = 0; goCalls.length = 0;
    cards[0].button("Cancel")!.click();
    cards[0].button("Confirm")!.click();
    await flush();
    assert.deepEqual(commands, [{ type: "cancel_confirmation", token: "tok-201" }, { type: "close_tab", tab_id: 2010, confirm: "tok-201" }]);
    assert.deepEqual(goCalls, []);

    // Card 2: Held bar Drop & Send now act inline.
    commands.length = 0; goCalls.length = 0;
    cards[1].button("Drop")!.click();
    cards[1].button("Send now")!.click();
    await flush();
    assert.deepEqual(commands, [{ type: "claude_held", tab_id: 2020, op: "drop" }, { type: "claude_held", tab_id: 2020, op: "send" }]);
    assert.deepEqual(goCalls, []);

    // Card 3: Open action item chips + Answer opens PanelsSheet without sending action_item_answer.
    assert.match(cards[2].textContent, /Choose rollout strategy/);
    assert.deepEqual(cards[2].all("card-opt-chip").map((el) => el.textContent), ["Canary", "Full"]);
    commands.length = 0; goCalls.length = 0;
    cards[2].button("Answer")!.click();
    await flush();
    assert.equal(commands.some((c: any) => c.type === "action_item_answer"), false);
    assert.deepEqual(goCalls, [{ screen: "session", session: 203 }]);
    assert.equal(app.overlay.panels, 203);

    // Card 4: Reply jumps to session/tab.
    commands.length = 0; goCalls.length = 0;
    cards[3].button("Reply")!.click();
    await flush();
    assert.deepEqual(commands, [{ type: "focus_session", session: 204 }, { type: "focus_tab", tab_id: 2040 }]);
    assert.deepEqual(goCalls, [{ screen: "session", session: 204 }]);

    app.overlay.panels = 203;
    await mount(app, bundle.h(bundle.PanelsSheet, {}));
    for (const rx of [/Action items \(1\)/, /Choose rollout strategy/, /Canary rolls out to 10% first/, /Answer in Deckhand on your Mac/]) {
      assert.match(root.textContent, rx);
    }
  });

  // 2. Desktop Answer -> PanelsSheet with mod panels (table, markdown, buttons), Panels badge, and mod open-row styling.
  await withPhoneDom(async ({ root, bundle, mount, makeApp }) => {
    const { app, commands } = makeApp({
      atlasOpen: false, phone: false, sessionId: 60, deck: [{ session: 60, group: "needs_you", tab: 0 }],
      extraSections: {
        web: { atlas: true, open: [60], watch: [], deck: [], fleet: { waiting: 0, errors: 0, unseen: 0, working: 0 } },
        "webo:60": { title: "Work", place: "alpha", chat: false, at: 0, mod_color: "accent", mod_icon: "★" },
        mods: {
          mod_panels: [
            { mod_id: "fin", session_id: 60, panel_id: "stats", kind: "table", title: "Stats", columns: ["Metric", "Value"], rows: [["Turns", "4"]] },
            { mod_id: "fin", session_id: 0, panel_id: "notes", kind: "markdown", title: "Notes", markdown: "# Hello" },
            { mod_id: "fin", session_id: 60, panel_id: "acts", kind: "buttons", title: "Acts", buttons: [{ action_id: "run_1", label: "Run it", tone: "accent" }] },
            { mod_id: "fin", session_id: 61, panel_id: "other", kind: "markdown", title: "Other session's", markdown: "no" },
          ],
        },
      },
    });
    const tabId = app.store.tabs(60)[0].id;
    app.store.applyDelta({ version: 2, sections: { [`action_items:${tabId}`]: [{ id: "ai-1", rev: 1, title: "Pick one", mode: "single", options: [{ label: "A" }], status: "open" }], web: { ...app.store.web!, deck: [{ session: 60, group: "needs_you", tab: tabId }] } } } as any);

    await mount(app, bundle.h(bundle.Deck, {}));
    root.button("Answer")!.click();
    await flush();
    assert.deepEqual([app.route.session, app.overlay.panels], [60, 60]);

    await mount(app, bundle.h(bundle.PanelsSheet, {}));
    assert.match(root.textContent, /Pick one/);
    const mods = root.all("mod-panel");
    assert.deepEqual(mods.map((m) => m.one("mod-panel-head")!.textContent.replace("mod: fin", "").trim()), ["Stats", "Notes", "Acts"]);
    assert.deepEqual(mods[0].findAll((el) => el.localName === "td").map((el) => el.textContent), ["Turns", "4"]);
    assert.equal(mods[1].one("mod-panel-md")!.textContent, "# Hello");
    commands.length = 0;
    root.button("Run it")!.click();
    await flush();
    assert.deepEqual(commands, [{ type: "mod_panel_action", mod_id: "fin", panel_id: "acts", action_id: "run_1", session_id: 60 }]);

    app.overlay.panels = null;
    app.route = { screen: "session", session: 60, project: 0 };
    await mount(app, bundle.h(bundle.Main, {}));
    const panelsBtn = () => root.find((el) => el.localName === "button" && el.getAttribute("aria-label") === "Panels")!;
    assert.equal(panelsBtn().one("badge")!.textContent, "1");
    app.store.applyDelta({ version: 3, sections: { [`action_items:${tabId}`]: [] } } as any);
    await mount(app, bundle.h(bundle.Main, {}));
    assert.equal(panelsBtn().one("badge"), null);
    const row = root.one("open-row")!;
    assert.deepEqual([row.one("mod-icon")!.textContent, row.one("mod-icon")!.style.color, row.one("title")!.style.color], ["★", "var(--accent)", "var(--accent)"]);
  });

  // 3. Deck inline Confirm refuses replaced confirmation on reorder or token swap; fresh gesture & accessibility click succeed.
  await withPhoneDom(async ({ root, bundle, mount, makeApp }) => {
    const { app, store, commands } = makeApp({
      atlasOpen: false, phone: true,
      deck: [{ session: 301, group: "needs_you", tab: 3010 }, { session: 302, group: "needs_you", tab: 3020 }],
      extraSections: {
        ...makeDeckSections([
          { id: 301, tabId: 3010, agent: "pi", title: "Card A", mark: ["waiting", "waiting", -1, "Confirm A"] },
          { id: 302, tabId: 3020, agent: "pi", title: "Card B", mark: ["waiting", "waiting", -1, "Confirm B"] },
        ]),
        confirmations: {
          pending_confirmations: [
            { token: "tok-A", summary: "Run A?", command: { type: "panel_action", tab_id: 3010, action: "a" }, class: "panel_action", caller: { kind: "panel", tab_id: 3010 } },
            { token: "tok-B", summary: "Delete B?", command: { type: "close_tab", tab_id: 3020 }, class: "tab_close", caller: { kind: "panel", tab_id: 3020 } },
          ],
        },
      },
    });
    const rerender = () => mount(app, bundle.h(bundle.Deck, {}));
    await rerender();

    // Reorder between pointerdown (tok-A) and click (slot 0 now tok-B).
    const cardAConfirm = root.all("card")[0].button("Confirm")!;
    cardAConfirm.dispatchEvent(new FakeEvent("pointerdown", { bubbles: true, cancelable: true }));
    store.applyDelta({ version: 2, sections: { web: { ...store.web!, deck: [{ session: 302, group: "needs_you", tab: 3020 }, { session: 301, group: "needs_you", tab: 3010 }] } } });
    await rerender();
    const slot0Confirm = root.all("card")[0].button("Confirm")!;
    assert.notEqual(slot0Confirm, cardAConfirm);
    commands.length = 0;
    slot0Confirm.click();
    await flush();
    assert.deepEqual(commands, [], "reordered Card B must NOT confirm after pointerdown on tok-A");

    // Token swap on same card between pointerdown (tok-B) and click (tok-B2).
    slot0Confirm.dispatchEvent(new FakeEvent("pointerdown", { bubbles: true, cancelable: true }));
    store.applyDelta({ version: 3, sections: { confirmations: { pending_confirmations: [{ token: "tok-B2", summary: "Dangerous B2?", command: { type: "close_session", session: 302 }, class: "tab_close", caller: { kind: "panel", tab_id: 3020 } }] } } });
    await rerender();
    const swappedConfirm = root.all("card")[0].button("Confirm")!;
    assert.notEqual(swappedConfirm, slot0Confirm);
    commands.length = 0;
    swappedConfirm.click();
    await flush();
    assert.deepEqual(commands, [], "swapped tok-B2 must NOT confirm after pointerdown on tok-B");

    // Fresh pointerdown + click succeeds.
    swappedConfirm.dispatchEvent(new FakeEvent("pointerdown", { bubbles: true, cancelable: true }));
    swappedConfirm.click();
    await flush();
    assert.deepEqual(commands, [{ type: "close_session", session: 302, confirm: "tok-B2" }]);

    // Accessibility bare click after unrelated pointerdown+pointerup in Deck succeeds.
    const deckEl = root.one("deck")!;
    deckEl.dispatchEvent(new FakeEvent("pointerdown", { bubbles: true }));
    deckEl.dispatchEvent(new FakeEvent("pointerup", { bubbles: true }));
    await wait(10);
    commands.length = 0;
    swappedConfirm.click();
    await flush();
    assert.deepEqual(commands, [{ type: "close_session", session: 302, confirm: "tok-B2" }]);
  });
});

// ---- Pinned strip placement & Findings v4 phone Deck lifecycle + overlay/route disarm ----

test("Pinned strip placement: Atlas session has 1 strip, non-Atlas session has 0, drawer over Atlas has 1", async () => {
  const overview = {
    harness_health: { paused: true, model: "p/m", auth_paused_model: "p/m", kind: "auth", reason: "Atlas paused (p/m): auth error", consecutive_failures: 1, since_ts: 0 },
    receipts: { window_days: 14, verified_count: 1, items: [{ case_id: "c1", title: "MCP launch errors", counter_query: "", baseline_hits: 12, baseline_uses: 20, post_hits: 0, post_uses: 18, verified_ts: 1, summary: "" }] },
    verifying: [],
  };
  const wireOverview = (link: any) => {
    const run = link.run;
    link.run = async (cmd: any) => (cmd.type === "atlas_overview" ? (await run(cmd), { ok: true, data: overview }) : run(cmd));
  };

  await withPhoneDom(async ({ root, bundle, mount, makeApp }) => {
    const { app } = makeApp({ atlasOpen: false, phone: true, homeTabOver: { kind: { atlas_view_tab: { view: "memory" } }, title: "Memory" } });
    wireOverview(app.link);
    await mount(app, bundle.h(bundle.PhoneSession, { id: 100 }));
    const strips = root.all("atlas-pinned");
    assert.equal(strips.length, 1);
    assert.ok((strips[0].parentNode as FakeElement).hasClass("phone-screen") && (strips[0].parentNode as FakeElement).hasClass("session"));
    assert.match(strips[0].textContent, /Atlas paused · Auth expired on p\/m/);
    assert.ok(root.one("atlas-view-pane"));
  });

  await withPhoneDom(async ({ root, bundle, mount, makeApp }) => {
    const { app, commands } = makeApp({ atlasOpen: false, phone: true, sessionId: 101, sessionTabs: [{ kind: { atlas_view_tab: { view: "memory" } }, title: "Memory" }] });
    wireOverview(app.link);
    await mount(app, bundle.h(bundle.PhoneSession, { id: 101 }));
    assert.equal(root.all("atlas-pinned").length, 0);
    assert.ok(root.one("atlas-view-pane"));
    assert.equal(commands.filter((c: any) => c.type === "atlas_overview").length, 0);
  });

  await withPhoneDom(async ({ root, bundle, mount, makeApp }) => {
    const { app, commands } = makeApp({ atlasOpen: true, phone: true, homeTabOver: { kind: { atlas_view_tab: { view: "memory" } }, title: "Memory" } });
    wireOverview(app.link);
    app.route = { screen: "session", session: 100, project: 0 };
    await mount(app, bundle.h(bundle.Main, {}));
    const strips = root.all("atlas-pinned");
    assert.equal(strips.length, 1);
    assert.ok((strips[0].parentNode as FakeElement).hasClass("atlas-page"));
    assert.equal(commands.filter((c: any) => c.type === "atlas_overview").length, 1);
  });
});

test("phone Deck Findings v4: max 1 actionable card, Fix/Merge/Revert/Stop with 0 push notifications, and disarm on Atlas overlay or route change", async () => {
  // 1. Full lifecycle + 0 push notifications.
  await withPhoneDom(async ({ root, bundle, mount, makeApp, onCleanup }) => {
    let pushCalls = 0;
    const prevNotif = (globalThis as any).Notification;
    (globalThis as any).Notification = function () { pushCalls += 1; };
    onCleanup(() => { (globalThis as any).Notification = prevNotif; });

    const { app, commands } = makeApp({ atlasOpen: false, phone: true, deck: [] });
    let row: any = mkFinding();
    const extraRow = mkFinding({ id: "f_phone0000002", title: "Second finding" });
    const origRun = app.link.run;
    app.link.run = async (cmd: any) => {
      commands.push(cmd);
      if (cmd.type === "loop_findings_list") return { ok: true, data: { findings: [row, extraRow], reasons: ["wrong_fix"] } };
      if (cmd.type === "loop_finding_fix") {
        if (cmd.action === "fix") {
          row = { ...row, v: 2, status: "fixing", lane_phase: "pr_open", actions: ["merge_preview", "stop"], attempts: [PR_31] };
          return { ok: true, data: { finding_id: row.id, attempt_n: 1, action: "fix", phase: "pr_open", pr_number: 31 } };
        }
        if (cmd.action === "revert") {
          row = { ...row, v: 4, status: "reverting", lane_phase: "running", actions: ["stop"] };
          return { ok: true, data: { finding_id: row.id, attempt_n: 2, action: "revert", phase: "running" } };
        }
        if (cmd.action === "stop") {
          row = { ...row, v: 5, status: "merged", lane_phase: "stopped", actions: ["revert", "untracked"] };
          return { ok: true, data: { finding_id: row.id, attempt_n: 2, action: "stop", phase: "stopped" } };
        }
      }
      if (cmd.type === "loop_finding_merge_preview") return { ok: true, data: PREVIEW_31 };
      if (cmd.type === "loop_finding_merge_confirm") {
        row = { ...row, v: 3, status: "merged", lane_phase: "done", actions: ["revert", "untracked"] };
        return { ok: true, data: { ok: true, status: "merged", merged_sha: "c".repeat(40), continue_on_mac: false } };
      }
      return origRun(cmd);
    };

    await mount(app, bundle.h(bundle.Deck, {}));
    assert.equal(root.all("finding").length, 1, "Deck caps findings at 1 actionable card");
    for (const label of ["Fix it", "Review & Merge", "Confirm merge", "Revert", "Stop"]) {
      const btn = root.button(label);
      assert.ok(btn, `${label} button present`);
      btn.click();
      await flush();
      await flush();
    }
    assert.deepEqual(commands.filter((c: any) => c.type === "loop_finding_merge_confirm"), [
      { type: "loop_finding_merge_confirm", id: "f_phone0000001", v: 2, merge_token: "aabbccdd11223344" },
    ]);
    assert.equal(pushCalls, 0, "zero push notifications fired");
  });

  // 2. Opening AtlasPage over Deck OR navigating Deck -> Home -> Deck disarms held merge preview.
  await withPhoneDom(async ({ root, bundle, mount, makeApp }) => {
    const { app } = makeApp({ atlasOpen: false, phone: true, deck: [] });
    app.route = { screen: "deck", session: 0, project: 0 };
    const row = mkFinding({ id: "f_overlay00001", v: 2, case_id: "case_pc_ov", title: "Overlay disarm", status: "fixing", lane_phase: "pr_open", actions: ["merge_preview", "stop"], attempts: [PR_31] });
    const origRun = app.link.run;
    app.link.run = async (cmd: any) =>
      cmd.type === "loop_findings_list" ? { ok: true, data: { findings: [row], reasons: ["wrong_fix"] } }
        : cmd.type === "loop_finding_merge_preview" ? { ok: true, data: PREVIEW_31 }
        : origRun(cmd);

    const renderMain = () => mount({ ...app, overlay: { ...app.overlay } }, bundle.h(bundle.Main, {}));
    await renderMain();
    root.button("Review & Merge")!.click();
    await flush();
    assert.ok(root.button("Confirm merge"), "Deck preview armed");

    app.overlay = { ...app.overlay, atlas: true };
    await renderMain();
    app.overlay = { ...app.overlay, atlas: false };
    await renderMain();
    assert.equal(root.button("Confirm merge"), null, "AtlasPage overlay disarms Deck preview");

    root.button("Review & Merge")!.click();
    await flush();
    assert.ok(root.button("Confirm merge"), "Deck preview re-armed");
    app.route = { screen: "home", session: 0, project: 0 };
    await renderMain();
    app.route = { screen: "deck", session: 0, project: 0 };
    await renderMain();
    assert.equal(root.button("Confirm merge"), null, "Deck -> Home -> Deck disarms preview");
  });
});
