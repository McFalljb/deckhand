// The session view and Atlas: renders the real Main, PhoneHome, PhoneSession, AtlasPage,
// PhoneTerminal, TermPane and TermField components with Preact in the fake DOM (fakedom.ts),
// verifying the composer, the key bars, Atlas's own page, the Deck's inline answers and the
// panels sheet, on a phone and on a desktop.

import { test } from "node:test";
import assert from "node:assert/strict";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { build, type Plugin } from "esbuild";
import { Store } from "../src/state.ts";
import { createTermField, type TermField } from "../src/termfield.ts";
import type { TermView } from "../src/term.ts";
import type { App, Overlay } from "../src/app/ctx.ts";
import { FakeDocument, FakeElement, FakeEvent, NO_OVERLAY } from "./fakedom.ts";

const here = dirname(fileURLToPath(import.meta.url));
const appDir = join(here, "..", "src", "app");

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
    host: null,
    field: null,
    appCursorMode: false,
    keyboardCalls: [],
    coveredCalls: [],
    showKeyboardCalls: 0,
    activeElementAtShowKeyboard: [],
    scrollToBottomCalls: 0,
    scrollReportsCalls: [],
    pinchCalls: [],
    pasteCalls: [],
    emitScroll: (s) => scrollStateFn?.(s),
    emitOutput: (lines) => outputFn?.(lines),
  };
  termRecords.push(rec);

  let fallbackTextarea: FakeElement | null = null;
  let fieldOn = false;
  const ensureField = (): TermField | null => {
    if (rec.field || !rec.host) return rec.field;
    rec.field = createTermField(rec.host as unknown as HTMLElement, {
      typed: () => {},
      send: () => {},
      paste: () => {},
      armed: () => false,
      disarm: () => {},
      focused: () => {},
      appCursor: () => rec.appCursorMode,
      cursorAt: () => ({ left: 0, top: 0, height: 18 }),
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
    reset() {},
    resize() {},
    write(_data, done) {
      done?.();
    },
    fit: () => ({ cols: 80, rows: 24, cellW: 8, cellH: 16 }),
    scrollToBottom() {
      rec.scrollToBottomCalls++;
      scrollStateFn?.({ baseY: 100, viewportY: 100, alternate: false });
    },
    focus() {
      fallbackTextarea?.focus();
    },
    blur() {
      fallbackTextarea?.blur();
    },
    setKeyboard(on, viaField) {
      rec.keyboardCalls.push({ on, viaField: !!viaField });
      if (viaField) {
        fieldOn = on;
        const f = ensureField();
        if (!on) {
          f?.blur();
          fallbackTextarea?.blur();
        }
        return;
      }
      fieldOn = false;
      rec.field?.blur();
      if (on) fallbackTextarea?.focus();
      else fallbackTextarea?.blur();
    },
    setCovered(on) {
      rec.coveredCalls.push(on);
      if (on) {
        rec.field?.blur();
        fallbackTextarea?.blur();
      }
    },
    showKeyboard() {
      rec.showKeyboardCalls++;
      // Mirrors web/src/term.ts:332-336
      if (rec.field) rec.field.focus();
      else fallbackTextarea?.focus();
      rec.activeElementAtShowKeyboard.push((document as unknown as FakeDocument).activeElement);
    },
    setScrollReports(on) {
      rec.scrollReportsCalls.push(on);
    },
    stopScroll() {},
    setPinch(on) {
      rec.pinchCalls.push(on);
    },
    screenText: () => "",
    allText: () => "",
    paste(text) {
      rec.pasteCalls.push(text);
      // Mirrors web/src/term.ts where term.paste emits synchronously through term.onData -> inputFn
      inputFn?.(new TextEncoder().encode(text));
    },
    appCursor: () => rec.appCursorMode,
    setLight() {},
    setFontSize() {},
    onInput(fn) {
      inputFn = fn;
    },
    onScrollInput() {},
    onPlainInput() {},
    onArmed() {},
    onDisarm() {},
    resetField() {
      if (fieldOn) rec.field?.resetField();
    },
    onScrollState(fn) {
      scrollStateFn = fn;
    },
    onOutput(fn) {
      outputFn = fn;
    },
    onPinch() {},
    onLink() {},
    dispose() {
      rec.field?.dispose();
      rec.field = null;
    },
  };
}

// ---- bundle Phone.tsx + AtlasPage.tsx + ctx.ts once via esbuild (with fake createTerm) ----

interface LoadedBundle {
  h: typeof import("preact").h;
  render: typeof import("preact").render;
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

async function loadPhoneBundle(): Promise<LoadedBundle> {
  if (bundlePromise) return bundlePromise;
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
          export { h, render } from "preact";
          export { PanelsSheet, PhoneHome, PhoneSession } from "./Phone.tsx";
          export { Deck } from "./Deck.tsx";
          export { Main } from "./App.tsx";
          export { AppCtx } from "./ctx.ts";
          export { composerDrafts, composerModes } from "./phone.ts";
        `,
        resolveDir: appDir,
        loader: "ts",
      },
      bundle: true,
      write: false,
      format: "esm",
      jsx: "automatic",
      jsxImportSource: "preact",
      plugins: [stubTerm],
    });
    const code = res.outputFiles[0].text;
    const url = `data:text/javascript;base64,${Buffer.from(code).toString("base64")}`;
    return (await import(url)) as LoadedBundle;
  })();
  return bundlePromise;
}

// ---- test runner helper ----

async function flush() {
  for (let i = 0; i < 4; i++) await new Promise((r) => setTimeout(r, 15));
}

let nextTabId = 42;

async function withPhoneDom(
  run: (ctx: {
    doc: FakeDocument;
    root: FakeElement;
    bundle: LoadedBundle;
    makeApp: (opts: {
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
    }) => {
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
  const g = globalThis as any;
  const saved = {
    document: g.document,
    window: g.window,
    Event: g.Event,
    ResizeObserver: g.ResizeObserver,
    requestAnimationFrame: g.requestAnimationFrame,
    cancelAnimationFrame: g.cancelAnimationFrame,
  };

  termRecords.length = 0;
  const doc = new FakeDocument();
  const root = doc.createElement("div");
  doc.body.appendChild(root);

  const matchMedia = (q: string) => ({
    matches: q === "(pointer: coarse)" || q === "(max-width: 760px)",
    media: q,
    addEventListener() {},
    removeEventListener() {},
  });

  g.document = doc;
  g.Event = FakeEvent;
  g.requestAnimationFrame = (cb: () => void) => setTimeout(cb, 0);
  g.cancelAnimationFrame = (id: any) => clearTimeout(id);
  g.ResizeObserver = class {
    observe() {}
    disconnect() {}
  };
  const winCapture = new Map<string, Set<(e: any) => void>>();
  const winBubble = new Map<string, Set<(e: any) => void>>();
  g.window = {
    innerWidth: 1280,
    matchMedia,
    setTimeout,
    clearTimeout,
    setInterval,
    clearInterval,
    addEventListener(type: string, fn: (e: any) => void, capture?: boolean | { capture?: boolean }) {
      const cap = typeof capture === "boolean" ? capture : !!capture?.capture;
      const map = cap ? winCapture : winBubble;
      let set = map.get(type);
      if (!set) map.set(type, (set = new Set()));
      set.add(fn);
    },
    removeEventListener(type: string, fn: (e: any) => void, capture?: boolean | { capture?: boolean }) {
      const cap = typeof capture === "boolean" ? capture : !!capture?.capture;
      (cap ? winCapture : winBubble).get(type)?.delete(fn);
    },
    dispatchEvent(e: any) {
      for (const fn of [...(winCapture.get(e.type) ?? [])]) fn(e);
      if (!e.propagationStopped) {
        for (const fn of [...(winBubble.get(e.type) ?? [])]) fn(e);
      }
    },
    visualViewport: { height: 700, offsetTop: 0, addEventListener() {}, removeEventListener() {} },
  };
  const bundle = await loadPhoneBundle();
  bundle.composerDrafts.reset();
  bundle.composerModes.reset();

  const makeApp = (opts: {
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
  }) => {
    const store = new Store();
    const homeStatus = opts.homeStatus ?? "running";
    const homeTabId = nextTabId++;
    const sessionTabSpecs = opts.sessionTabs ?? [{ kind: { pi_tab: {} }, title: "pi", status: "running", waiting: false }];
    const sessionTabs = sessionTabSpecs.map((spec) => ({
      id: spec.id ?? nextTabId++,
      machine: 0,
      kind: spec.kind,
      title: spec.title,
      status: spec.status ?? "running",
      agent: "idle",
      waiting: !!spec.waiting,
      question: false,
      unseen: false,
      has_term: true,
    }));
    const tabIds = sessionTabs.map((t) => t.id);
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
      "tabs:100": [
        {
          id: homeTabId,
          machine: 0,
          kind: { pi_tab: {} },
          title: "Atlas",
          status: homeStatus,
          agent: "idle",
          waiting: false,
          question: false,
          unseen: false,
          has_term: true,
          ...(opts.homeTabOver ?? {}),
        },
      ],
    };
    if (opts.homeMark) {
      sections["webst:100"] = { from: homeTabId, tabs: { [String(homeTabId)]: opts.homeMark } };
    }
    if (opts.sessionId) {
      openSessions.push({
        id: opts.sessionId,
        machine: 0,
        agent: "pi",
        pi_session_id: "s-1",
        project_id: 1,
        cwd: "/alpha",
        active_tab: sessionTabs[0].id,
        title: "Work",
      });
      sections[`tabs:${opts.sessionId}`] = sessionTabs;
      const marks: Record<string, [string, string, number, string?]> = {};
      for (const t of sessionTabs) {
        if (t.waiting) marks[String(t.id)] = ["waiting", "waiting", -1, "Choose 1-3"];
      }
      if (Object.keys(marks).length) {
        sections[`webst:${opts.sessionId}`] = { from: Number(Object.keys(marks)[0]), tabs: marks };
      }
    }
    if (opts.extraSections) {
      Object.assign(sections, opts.extraSections);
    }
    store.applyFull({ version: 1, state: sections });

    const commands: object[] = [];
    const sentInput: Uint8Array[] = [];
    const toasts: Array<{ text: string; err: boolean }> = [];
    const goCalls: Array<Partial<App["route"]>> = [];
    const jsonListeners = new Map<string, Set<(m: any) => void>>();
    let nextChan = 1;
    const attach = opts.attach ?? true;
    const link: any = {
      up: true,
      serial: 1,
      status: { kind: "up" },
      store,
      run: async (cmd: object) => {
        commands.push(cmd);
        return { ok: true, data: {} };
      },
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
      sendFrame(_ch: number, kind: number, payload: Uint8Array) {
        if (kind === 1) sentInput.push(payload); // Kind.Data
      },
    };

    const overlay: Overlay = { ...NO_OVERLAY, atlas: opts.atlasOpen };
    const app: App = {
      link,
      store,
      phone: opts.phone ?? true,
      run: link.run,
      toast(text, err = false) {
        toasts.push({ text, err: !!err });
      },
      overlay,
      setOverlay(o) {
        Object.assign(overlay, o);
      },
      route: opts.sessionId
        ? { screen: "session", session: opts.sessionId, project: 0 }
        : { screen: "home", session: 0, project: 0 },
      go(r) {
        goCalls.push(r);
        Object.assign(app.route, r);
      },
      fit: () => null,
      wish() {},
      async unpair() {},
    };
    return { app, store, commands, sentInput, toasts, goCalls, tabIds };
  };

  try {
    await run({ doc, root, bundle, makeApp });
  } finally {
    bundle.render(null, root as unknown as Element);
    bundle.composerDrafts.reset();
    bundle.composerModes.reset();
    await flush();
    g.document = saved.document;
    g.window = saved.window;
    g.Event = saved.Event;
    g.ResizeObserver = saved.ResizeObserver;
    g.requestAnimationFrame = saved.requestAnimationFrame;
    g.cancelAnimationFrame = saved.cancelAnimationFrame;
  }
}

const findKeysToggle = (el: FakeElement) =>
  el.find((n) => n.localName === "button" && n.getAttribute("aria-label") === "Switch to terminal keys");
const findComposeToggle = (el: FakeElement) =>
  el.find((n) => n.localName === "button" && n.getAttribute("aria-label") === "Switch to message composer");
const findComposer = (el: FakeElement) =>
  el.find((n) => n.localName === "textarea" && n.hasClass("composer-input"));
const findSend = (el: FakeElement) =>
  el.find((n) => n.localName === "button" && n.hasClass("send"));

test("phone Atlas Chat tab defaults to persistent composer and toggles cleanly to Keys + Show keyboard", async () => {
  await withPhoneDom(async ({ doc, root, bundle, makeApp }) => {
    const { app } = makeApp({ atlasOpen: true, homeStatus: "running" });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.Main, {})), root as unknown as Element);
    await flush();

    const atlasPage = root.find((el) => el.hasClass("atlas-page") && el.hasClass("phone"));
    assert.ok(atlasPage, "AtlasPage renders in phone mode");

    // Atlas Chat is a pi_tab (agent tab), so it opens in persistent multi-line Composer mode.
    const composer = findComposer(atlasPage);
    assert.ok(composer, "Atlas Chat tab on phone defaults to the message composer");
    assert.equal(composer.getAttribute("autocorrect"), "on");
    assert.equal(composer.getAttribute("autocapitalize"), "sentences");
    assert.equal(composer.getAttribute("enterkeyhint"), "enter");
    assert.ok(findSend(atlasPage), "composer renders Send button");

    const keysBtn = findKeysToggle(atlasPage);
    assert.ok(keysBtn, "composer bar renders one-tap Keys toggle");

    // Switch to Raw Terminal Keys mode.
    keysBtn.dispatchEvent(new FakeEvent("click", { bubbles: true, cancelable: true }));
    await flush();

    const showKb = atlasPage.find((el) => el.localName === "button" && el.hasClass("show-kb"));
    assert.ok(showKb, "Keys mode renders the Show keyboard button (.show-kb)");
    assert.match(showKb.textContent, /Show keyboard/);
    assert.ok(findComposeToggle(atlasPage), "Keys mode renders one-tap Compose toggle to return");

    const keybar = atlasPage.find((el) => el.hasClass("keybar"));
    assert.ok(keybar, "Keys mode renders the key bar");

    assert.equal(termRecords.length, 1, "one TermPane mounted for Atlas Chat");
    const rec = termRecords[0];
    const lastKb = rec.keyboardCalls[rec.keyboardCalls.length - 1];
    assert.deepEqual(lastKb, { on: true, viaField: true }, "Atlas terminal enables phone field keyboard input in Keys mode");
    assert.ok(rec.field, "hidden terminal input field must exist");

    // Pointer down must preventDefault so iOS does not blur/steal focus before click.
    const pd = new FakeEvent("pointerdown", { bubbles: true, cancelable: true });
    showKb.dispatchEvent(pd);
    assert.equal(pd.defaultPrevented, true, "Show keyboard onPointerDown must call preventDefault()");

    // Click must focus the terminal's hidden textarea synchronously inside the click handler
    // (before dispatchEvent returns) so iOS raises the on-screen keyboard.
    assert.equal(doc.activeElement, null, "nothing focused before tap");
    const click = new FakeEvent("click", { bubbles: true, cancelable: true });
    showKb.dispatchEvent(click);
    assert.equal(rec.showKeyboardCalls, 1, "click must invoke view.showKeyboard()");
    assert.equal(
      doc.activeElement,
      rec.field.el as unknown as FakeElement,
      "terminal input field must be focused synchronously inside the click handler",
    );
  });
});

test("phone Atlas open over a session focuses Atlas's own terminal field and leaves the session terminal covered", async () => {
  await withPhoneDom(async ({ doc, root, bundle, makeApp }) => {
    const { app } = makeApp({ atlasOpen: true, homeStatus: "running", sessionId: 55 });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.Main, {})), root as unknown as Element);
    await flush();

    const atlasPage = root.find((el) => el.hasClass("atlas-page") && el.hasClass("phone"));
    assert.ok(atlasPage, "AtlasPage renders over PhoneSession");

    // Toggle Atlas to Keys mode to verify raw terminal field routing.
    const keysBtn = findKeysToggle(atlasPage);
    assert.ok(keysBtn);
    keysBtn.dispatchEvent(new FakeEvent("click", { bubbles: true, cancelable: true }));
    await flush();

    const atlasShowKb = atlasPage.find((el) => el.localName === "button" && el.hasClass("show-kb"));
    assert.ok(atlasShowKb, "AtlasPage has its own Show keyboard button in Keys mode");

    // Two terminals exist: the covered session terminal and Atlas's terminal.
    assert.equal(termRecords.length, 2, "session terminal and Atlas terminal mounted");
    const atlasRec = termRecords.find((r) => r.host && atlasPage.contains(r.host));
    const sessionRec = termRecords.find((r) => r !== atlasRec);
    assert.ok(atlasRec && sessionRec, "distinct records for Atlas and session terminals");

    assert.deepEqual(
      sessionRec.keyboardCalls[sessionRec.keyboardCalls.length - 1],
      { on: false, viaField: true },
      "underlying session terminal is covered while Atlas is open",
    );
    assert.deepEqual(
      atlasRec.keyboardCalls[atlasRec.keyboardCalls.length - 1],
      { on: true, viaField: true },
      "Atlas terminal has keyboard enabled (inDrawer) in Keys mode",
    );

    atlasShowKb.dispatchEvent(new FakeEvent("click", { bubbles: true, cancelable: true }));
    assert.equal(
      doc.activeElement,
      atlasRec.field?.el as unknown as FakeElement,
      "clicking Atlas Show keyboard focuses Atlas's field, not the session's",
    );
  });
});

test("phone Atlas hides composer on non-Chat tabs and restores it with draft intact when returning to Chat", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app } = makeApp({ atlasOpen: true, homeStatus: "running" });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.Main, {})), root as unknown as Element);
    await flush();

    const atlasPage = root.find((el) => el.hasClass("atlas-page") && el.hasClass("phone"));
    assert.ok(atlasPage);

    const composer = findComposer(atlasPage);
    assert.ok(composer);
    composer.value = "unsent atlas note";
    composer.dispatchEvent(new FakeEvent("input", { bubbles: true }));
    await flush();

    const tabBtn = (label: string) =>
      atlasPage.find((el) => el.localName === "button" && el.getAttribute("role") === "tab" && el.textContent.startsWith(label));

    const inboxBtn = tabBtn("Inbox");
    const chatBtn = tabBtn("Chat");
    assert.ok(inboxBtn && chatBtn, "Atlas has Chat and Inbox tabs");

    inboxBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(findComposer(atlasPage), null, "non-Chat Atlas tabs do not show the composer");
    assert.equal(
      atlasPage.find((el) => el.localName === "button" && el.hasClass("show-kb")),
      null,
      "non-Chat Atlas tabs do not show the terminal Show keyboard button",
    );

    chatBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    const restored = findComposer(atlasPage);
    assert.ok(restored, "returning to Chat restores the composer");
    assert.equal(restored.value, "unsent atlas note", "unsent Atlas draft survives switching Atlas tabs");
  });
});

test("phone Atlas shows Start Atlas when not started and Restart bar when exited", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app } = makeApp({ atlasOpen: true, homeStatus: "not_started" });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.Main, {})), root as unknown as Element);
    await flush();

    const atlasPage = root.find((el) => el.hasClass("atlas-page") && el.hasClass("phone"));
    assert.ok(atlasPage);
    assert.equal(findComposer(atlasPage), null, "not started: no composer");
    assert.equal(atlasPage.find((el) => el.hasClass("show-kb")), null, "not started: no Show keyboard");
    assert.ok(
      atlasPage.find((el) => el.localName === "button" && el.textContent.includes("Start Atlas")),
      "not started: Start Atlas button shown",
    );
  });

  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app } = makeApp({ atlasOpen: true, homeStatus: "exited" });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.Main, {})), root as unknown as Element);
    await flush();

    const atlasPage = root.find((el) => el.hasClass("atlas-page") && el.hasClass("phone"));
    assert.ok(atlasPage);
    assert.ok(atlasPage.find((el) => el.hasClass("exited-bar")), "exited Atlas on phone renders ExitedBar");
    assert.ok(
      atlasPage.find((el) => el.localName === "button" && el.textContent === "Restart"),
      "exited Atlas on phone offers Restart",
    );
    assert.ok(findComposer(atlasPage), "exited Atlas still uses PhoneTerminal");
  });
});

test("phone Atlas renders crisp short mobile tab labels, Take Back notice, Shift+Tab/Paste keys, and floating Newest button", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app } = makeApp({ atlasOpen: true, homeStatus: "running" });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.Main, {})), root as unknown as Element);
    await flush();

    const atlasPage = root.find((el) => el.hasClass("atlas-page") && el.hasClass("phone"));
    assert.ok(atlasPage);

    const tabs = atlasPage
      .findAll((el) => el.localName === "button" && el.getAttribute("role") === "tab")
      .map((el) => el.textContent);
    assert.deepEqual(tabs, ["Chat", "Inbox", "Memory", "Insights", "Activity"]);

    // Switch to Keys mode to inspect full raw key bar.
    findKeysToggle(atlasPage)!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();

    const keybar = atlasPage.find((el) => el.hasClass("keybar"));
    assert.ok(keybar);
    const keyLabels = keybar.findAll((el) => el.localName === "button").map((el) => el.textContent);
    assert.deepEqual(keyLabels.slice(0, 7), ["Esc", "Tab", "←", "↓", "↑", "→", "^C"], "core keys including ^C stay visible up front");
    assert.ok(keyLabels.includes("⇧Tab"), "key bar includes Shift+Tab");
    assert.ok(keyLabels.includes("Paste"), "key bar includes Paste");

    // Floating "↓ Newest" appears when scrolled up, counts new output, and jumps to bottom on tap.
    assert.equal(atlasPage.find((el) => el.hasClass("term-newest")), null, "hidden at bottom");
    const rec = termRecords[0];
    rec.emitScroll({ baseY: 120, viewportY: 80, alternate: false });
    await flush();
    let newest = atlasPage.find((el) => el.hasClass("term-newest"));
    assert.ok(newest, "floating Newest button shown when scrolled up");
    assert.equal(newest.textContent, "↓ Newest");

    rec.emitOutput(4);
    await flush();
    newest = atlasPage.find((el) => el.hasClass("term-newest"));
    assert.ok(newest);
    assert.equal(newest.textContent, "↓ Newest · 4");

    newest.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(rec.scrollToBottomCalls, 1, "tapping Newest calls scrollToBottom()");
    assert.equal(atlasPage.find((el) => el.hasClass("term-newest")), null, "hides once back at bottom");

    // Inbox on phone clearly mentions Take Back on your Mac.
    const inboxBtn = atlasPage.find((el) => el.localName === "button" && el.getAttribute("role") === "tab" && el.textContent.startsWith("Inbox"));
    assert.ok(inboxBtn);
    inboxBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.match(atlasPage.textContent, /Take Back/, "phone Atlas Inbox notice mentions Take Back on Mac");
  });
});

test("phone key bar Paste clears toggled Alt/Ctrl synchronously before view.paste()", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const g = globalThis as any;
    const origNav = Object.getOwnPropertyDescriptor(g, "navigator");
    let clipText = "a";
    Object.defineProperty(g, "navigator", {
      configurable: true,
      value: { clipboard: { readText: async () => clipText } },
    });
    g.window.isSecureContext = true;
    try {
      const { app, sentInput } = makeApp({
        atlasOpen: false,
        sessionId: 77,
        sessionTabs: [{ kind: { shell_tab: {} }, title: "zsh" }],
      });
      bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneSession, { id: 77 })), root as unknown as Element);
      await flush();

      // Shell tab defaults directly to raw terminal keys mode.
      assert.equal(findComposer(root), null, "shell tab defaults to raw terminal typing, not composer");
      const keyBtn = (label: string) =>
        root.find((el) => el.localName === "button" && el.hasClass("key") && el.textContent === label);

      const altBtn = keyBtn("Alt");
      const ctrlBtn = keyBtn("Ctrl");
      const pasteBtn = keyBtn("Paste");
      assert.ok(altBtn && ctrlBtn && pasteBtn);

      // Arm Alt, then tap Paste for a 1-char string: must send raw "a", not ESC+"a".
      altBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
      await flush();
      assert.equal(altBtn.hasClass("on"), true);

      sentInput.length = 0;
      clipText = "a";
      pasteBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
      await flush();
      assert.deepEqual(
        sentInput.map((b) => [...b]),
        [[0x61]],
        "Alt must be cleared synchronously before paste so 1-char paste is not prefixed with ESC",
      );
      assert.equal(altBtn.hasClass("on"), false);

      // Arm Ctrl, then tap Paste for a 1-char string: must send raw "a", not 0x01 (^A).
      ctrlBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
      await flush();
      assert.equal(ctrlBtn.hasClass("on"), true);

      sentInput.length = 0;
      clipText = "a";
      pasteBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
      await flush();
      assert.deepEqual(
        sentInput.map((b) => [...b]),
        [[0x61]],
        "Ctrl must be cleared synchronously before paste so 1-char paste is not turned into Ctrl-A",
      );
      assert.equal(ctrlBtn.hasClass("on"), false);
    } finally {
      if (origNav) Object.defineProperty(g, "navigator", origNav);
      else delete g.navigator;
    }
  });
});

test("phone composer: agent tabs default to persistent multi-line composer, Enter inserts newline, Send and Cmd/Ctrl+Enter submit multi-line prompts and keep composer open", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app, sentInput } = makeApp({
      atlasOpen: false,
      sessionId: 80,
      sessionTabs: [{ kind: { claude_tab: {} }, title: "claude" }],
    });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneSession, { id: 80 })), root as unknown as Element);
    await flush();

    const composer = findComposer(root);
    const sendBtn = findSend(root);
    assert.ok(composer && sendBtn, "Claude agent tab defaults to composer with Send button");
    assert.equal(root.find((el) => el.hasClass("show-kb")), null, "Show keyboard hidden while composer is active");

    // Pressing plain Return/Enter must NOT preventDefault and must NOT send (allows real \n in textarea).
    composer.value = "first line";
    composer.dispatchEvent(new FakeEvent("input", { bubbles: true }));
    await flush();

    const plainEnter = new FakeEvent("keydown", { bubbles: true, cancelable: true, key: "Enter" });
    composer.dispatchEvent(plainEnter);
    assert.equal(plainEnter.defaultPrevented, false, "plain Enter inserts a newline instead of submitting");
    assert.equal(termRecords[0].pasteCalls.length, 0, "plain Enter does not paste/send");
    assert.equal(composer.value, "first line", "draft stays intact after plain Enter");

    // Multi-line prompt submitted via Send button: pastes once (bracketed paste path), Enter apart, stays open.
    composer.value = "first line\nsecond line";
    composer.dispatchEvent(new FakeEvent("input", { bubbles: true }));
    await flush();

    sentInput.length = 0;
    sendBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    await new Promise((r) => setTimeout(r, 45));

    assert.deepEqual(termRecords[0].pasteCalls, ["first line\nsecond line"], "multi-line text goes through view.paste() once");
    assert.deepEqual(
      sentInput.map((b) => new TextDecoder().decode(b)),
      ["first line\nsecond line", "\r"],
      "multi-line prompt pastes as one payload followed by separate CR submit",
    );
    assert.ok(findComposer(root), "composer stays open after sending on an agent tab");
    assert.equal(findComposer(root)!.value, "", "draft cleared after sending");

    // Cmd+Enter and Ctrl+Enter also send cleanly for hardware keyboards.
    const c2 = findComposer(root)!;
    c2.value = "via cmd enter\nline 2";
    c2.dispatchEvent(new FakeEvent("input", { bubbles: true }));
    await flush();

    termRecords[0].pasteCalls.length = 0;
    sentInput.length = 0;
    const cmdEnter = new FakeEvent("keydown", { bubbles: true, cancelable: true, key: "Enter", metaKey: true });
    c2.dispatchEvent(cmdEnter);
    await flush();
    await new Promise((r) => setTimeout(r, 45));
    assert.equal(cmdEnter.defaultPrevented, true, "Cmd+Enter prevents newline and sends");
    assert.deepEqual(termRecords[0].pasteCalls, ["via cmd enter\nline 2"]);
    assert.equal(findComposer(root)!.value, "");

    const c3 = findComposer(root)!;
    c3.value = "via ctrl enter";
    c3.dispatchEvent(new FakeEvent("input", { bubbles: true }));
    await flush();

    termRecords[0].pasteCalls.length = 0;
    const ctrlEnter = new FakeEvent("keydown", { bubbles: true, cancelable: true, key: "Enter", ctrlKey: true });
    c3.dispatchEvent(ctrlEnter);
    await flush();
    assert.equal(ctrlEnter.defaultPrevented, true, "Ctrl+Enter prevents newline and sends");
    assert.deepEqual(termRecords[0].pasteCalls, ["via ctrl enter"]);
    assert.ok(findComposer(root), "composer stays open after Ctrl+Enter send");
  });
});

test("phone composer: preserves per-tab drafts across tab switches and Composer<->Keys toggles, and prunes closed tabs", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app, store, tabIds } = makeApp({
      atlasOpen: false,
      sessionId: 81,
      sessionTabs: [
        { kind: { pi_tab: {} }, title: "pi" },
        { kind: { claude_tab: { codex: true } }, title: "codex" },
        { kind: { shell_tab: {} }, title: "zsh" },
      ],
    });
    const [piId, codexId, shellId] = tabIds;

    const rerender = () =>
      bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneSession, { id: 81 })), root as unknown as Element);
    const switchTab = async (nextId: number) => {
      const open = store.openSessions.map((s) => (s.id === 81 ? { ...s, active_tab: nextId } : s));
      store.applyDelta({ version: store.version + 1, sections: { sessions: { open_sessions: open, current_session: 81, home: 100 } } });
      rerender();
      await flush();
    };

    rerender();
    await flush();

    // Type draft on pi tab.
    let composer = findComposer(root)!;
    assert.ok(composer, "pi tab defaults to composer");
    composer.value = "pi draft\nline 2";
    composer.dispatchEvent(new FakeEvent("input", { bubbles: true }));
    await flush();

    // Toggle to Keys mode and back: draft must survive and Compose button shows has-draft.
    findKeysToggle(root)!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(findComposer(root), null, "Keys mode hides composer");
    const composeBtn = findComposeToggle(root);
    assert.ok(composeBtn, "agent tab in Keys mode shows Compose toggle");
    assert.equal(composeBtn.hasClass("has-draft"), true, "Compose button indicates unsent draft");

    composeBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    composer = findComposer(root)!;
    assert.equal(composer.value, "pi draft\nline 2", "draft survives Composer -> Keys -> Composer toggle");

    // Switch to codex tab and type a second distinct draft.
    await switchTab(codexId);
    composer = findComposer(root)!;
    assert.ok(composer, "codex tab defaults to composer");
    assert.equal(composer.value, "", "codex tab starts with empty draft");
    composer.value = "codex draft";
    composer.dispatchEvent(new FakeEvent("input", { bubbles: true }));
    await flush();

    // Switch to shell tab: defaults to raw typing (no composer).
    await switchTab(shellId);
    assert.equal(findComposer(root), null, "shell tab defaults to raw typing");
    assert.ok(root.find((el) => el.hasClass("show-kb")), "shell tab shows Show keyboard");
    assert.equal(findComposeToggle(root), null, "shell tab does not show agent Compose toggle");

    // Switch back to pi tab: exact draft restored.
    await switchTab(piId);
    composer = findComposer(root)!;
    assert.equal(composer.value, "pi draft\nline 2", "pi tab draft restored after tab switches");

    // Sending on pi tab clears ONLY pi's draft, leaving codex's draft intact.
    findSend(root)!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(bundle.composerDrafts.get(piId), "");
    assert.equal(bundle.composerDrafts.get(codexId), "codex draft");

    // Closing codex tab (removing it from store) prunes its draft from composerDrafts.
    const remaining = store.tabs(81).filter((t) => t.id !== codexId);
    store.applyDelta({ version: store.version + 1, sections: { "tabs:81": remaining } });
    rerender();
    await flush();
    assert.equal(bundle.composerDrafts.get(codexId), "", "closed tab draft is pruned");
    assert.equal(bundle.composerDrafts.size, 0);
  });
});

test("phone composer: waiting state keeps quick-reply buttons above composer without wiping draft, and /, Shift+Tab, Paste work", async () => {
  await withPhoneDom(async ({ doc, root, bundle, makeApp }) => {
    const g = globalThis as any;
    const origNav = Object.getOwnPropertyDescriptor(g, "navigator");
    let clipText = "pasted snippet";
    let shouldDeny = false;
    Object.defineProperty(g, "navigator", {
      configurable: true,
      value: {
        clipboard: {
          readText: async () => {
            if (shouldDeny) throw new Error("NotAllowedError");
            return clipText;
          },
        },
      },
    });
    g.window.isSecureContext = true;

    try {
      const { app, sentInput, toasts } = makeApp({
        atlasOpen: false,
        sessionId: 82,
        sessionTabs: [{ kind: { pi_tab: {} }, title: "pi", waiting: true }],
      });
      bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneSession, { id: 82 })), root as unknown as Element);
      await flush();

      // Waiting quick-reply buttons AND composer are both visible at the same time.
      const waitingBar = root.find((el) => el.hasClass("waiting-bar"));
      assert.ok(waitingBar, "waiting state renders quick-reply bar above composer");
      const waitingLabels = waitingBar.findAll((el) => el.localName === "button").map((el) => el.textContent);
      assert.deepEqual(waitingLabels, ["y", "n", "↑", "↓", "Enter", "Esc", "^C", "1", "2", "3"]);

      const composer = findComposer(root)!;
      assert.ok(composer, "composer remains visible while agent is waiting");

      // Tap "/" helper: inserts "/" and focuses composer.
      const slashBtn = root.find((el) => el.localName === "button" && el.getAttribute("aria-label") === "Insert slash command");
      assert.ok(slashBtn);
      slashBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
      await flush();
      assert.equal(composer.value, "/");
      assert.equal(doc.activeElement, composer, "tapping / focuses the composer");
      assert.equal(composer.selectionStart, 1);

      // Tap waiting quick-reply "y": sends "y" without clearing draft!
      sentInput.length = 0;
      const yBtn = waitingBar.find((el) => el.localName === "button" && el.textContent === "y")!;
      yBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
      await flush();
      assert.deepEqual(sentInput.map((b) => new TextDecoder().decode(b)), ["y"]);
      assert.equal(composer.value, "/", "tapping waiting quick-reply keeps draft intact");

      // Tap ⇧Tab helper: sends CSI Z (\x1b[Z) directly without disturbing draft.
      sentInput.length = 0;
      const shiftTabBtn = root.find((el) => el.localName === "button" && el.getAttribute("aria-label") === "Shift Tab");
      assert.ok(shiftTabBtn);
      shiftTabBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
      await flush();
      assert.deepEqual(sentInput.map((b) => new TextDecoder().decode(b)), ["\x1b[Z"]);
      assert.equal(composer.value, "/", "⇧Tab keeps draft intact");

      // Tap Paste helper: inserts clipboard text at cursor inside composer.
      const pasteBtn = root.find((el) => el.localName === "button" && el.getAttribute("aria-label") === "Paste into composer");
      assert.ok(pasteBtn);
      composer.setSelectionRange(1, 1);
      pasteBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
      await flush();
      assert.equal(composer.value, "/pasted snippet");
      assert.equal(composer.selectionStart, "/pasted snippet".length);

      // Clipboard denied fallback: keeps draft, focuses composer, and shows helpful toast.
      shouldDeny = true;
      toasts.length = 0;
      pasteBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
      await flush();
      assert.equal(composer.value, "/pasted snippet", "denied Paste keeps existing draft");
      assert.equal(doc.activeElement, composer, "denied Paste focuses composer for manual Paste");
      assert.ok(toasts.some((t) => /Paste/.test(t.text)), "denied Paste shows fallback toast");
    } finally {
      if (origNav) Object.defineProperty(g, "navigator", origNav);
      else delete g.navigator;
    }
  });
});

test("phone composer safety: empty or whitespace-only Send is disabled and sends nothing while waiting", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app, sentInput } = makeApp({
      atlasOpen: false,
      sessionId: 83,
      sessionTabs: [{ kind: { claude_tab: {} }, title: "claude", waiting: true }],
    });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneSession, { id: 83 })), root as unknown as Element);
    await flush();

    const composer = findComposer(root)!;
    const sendBtn = findSend(root)!;
    assert.ok(composer && sendBtn);
    assert.equal(sendBtn.disabled, true, "Send button is disabled when persistent composer is empty");

    // Even if Send click or Cmd+Enter is dispatched on empty or whitespace-only draft, NOTHING is sent.
    sentInput.length = 0;
    sendBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    composer.dispatchEvent(new FakeEvent("keydown", { bubbles: true, cancelable: true, key: "Enter", metaKey: true }));
    await flush();
    await new Promise((r) => setTimeout(r, 45));
    assert.equal(sentInput.length, 0, "empty Send must never send bare CR into a waiting permission prompt");
    assert.equal(termRecords[0].pasteCalls.length, 0);

    composer.value = "   \n  ";
    composer.dispatchEvent(new FakeEvent("input", { bubbles: true }));
    await flush();
    assert.equal(findSend(root)!.disabled, true, "Send button stays disabled for whitespace-only draft");
    findSend(root)!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    composer.dispatchEvent(new FakeEvent("keydown", { bubbles: true, cancelable: true, key: "Enter", ctrlKey: true }));
    await flush();
    await new Promise((r) => setTimeout(r, 45));
    assert.equal(sentInput.length, 0, "whitespace-only Send must never send bare CR");

    // Once real text is entered, Send enables and submits cleanly.
    composer.value = "check logs";
    composer.dispatchEvent(new FakeEvent("input", { bubbles: true }));
    await flush();
    assert.equal(findSend(root)!.disabled, false, "Send button enables for non-whitespace text");
  });
});

test("phone composer: per-tab Keys/Composer mode persists across tab switches, prunes closed tabs, and Compose toggle hands off keyboard focus smoothly", async () => {
  await withPhoneDom(async ({ doc, root, bundle, makeApp }) => {
    const { app, store, tabIds } = makeApp({
      atlasOpen: false,
      sessionId: 84,
      sessionTabs: [
        { kind: { pi_tab: {} }, title: "pi" },
        { kind: { claude_tab: { codex: true } }, title: "codex" },
      ],
    });
    const [piId, codexId] = tabIds;

    const rerender = () =>
      bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneSession, { id: 84 })), root as unknown as Element);
    const switchTab = async (nextId: number) => {
      const open = store.openSessions.map((s) => (s.id === 84 ? { ...s, active_tab: nextId } : s));
      store.applyDelta({ version: store.version + 1, sections: { sessions: { open_sessions: open, current_session: 84, home: 100 } } });
      rerender();
      await flush();
    };

    rerender();
    await flush();

    // Switch tab A (pi) to Keys mode.
    findKeysToggle(root)!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(findComposer(root), null, "tab A switched to Keys mode");
    assert.equal(bundle.composerModes.get(piId), false);

    // Visit tab B (codex): stays in its default Composer mode.
    await switchTab(codexId);
    assert.ok(findComposer(root), "tab B keeps default Composer mode");

    // Return to tab A: remembers tab A's Keys mode!
    await switchTab(piId);
    assert.equal(findComposer(root), null, "returning to tab A remembers Keys mode");
    const composeBtn = findComposeToggle(root)!;
    assert.ok(composeBtn);

    // Tapping Compose calls view.showKeyboard() synchronously in the click gesture and focuses the composer textarea.
    const rec = termRecords[0]; // Tab A's kept terminal was restored on switchTab(piId)
    const beforeCalls = rec.showKeyboardCalls;
    composeBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    assert.equal(rec.showKeyboardCalls, beforeCalls + 1, "Compose toggle invokes showKeyboard() synchronously to keep iOS keyboard open");
    await flush();
    assert.equal(doc.activeElement, findComposer(root), "composer textarea takes focus after switching from Keys");
    assert.equal(bundle.composerModes.get(piId), undefined, "returning to default mode clears override entry");

    // Switch tab B to Keys, switch back to tab A, then close tab B: tab B's mode override is pruned.
    await switchTab(codexId);
    findKeysToggle(root)!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(bundle.composerModes.get(codexId), false);

    await switchTab(piId);
    const remaining = store.tabs(84).filter((t) => t.id !== codexId);
    store.applyDelta({ version: store.version + 1, sections: { "tabs:84": remaining } });
    rerender();
    await flush();
    assert.equal(bundle.composerModes.get(codexId), undefined, "closed tab mode override is pruned");
    assert.equal(bundle.composerModes.size, 0);
  });
});

test("phone composer: surfaces toast if terminal detaches before the 30 ms Enter submit fires", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app, sentInput, toasts } = makeApp({
      atlasOpen: false,
      sessionId: 85,
      sessionTabs: [{ kind: { pi_tab: {} }, title: "pi" }],
    });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneSession, { id: 85 })), root as unknown as Element);
    await flush();

    const composer = findComposer(root)!;
    composer.value = "run tests";
    composer.dispatchEvent(new FakeEvent("input", { bubbles: true }));
    await flush();

    sentInput.length = 0;
    toasts.length = 0;
    findSend(root)!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    // Simulate link disconnect immediately after paste, before the 30 ms CR timeout fires.
    app.link.serial += 1;
    await new Promise((r) => setTimeout(r, 50));

    assert.deepEqual(
      sentInput.map((b) => new TextDecoder().decode(b)),
      ["run tests"],
      "no CR sent once detached",
    );
    assert.ok(
      toasts.some((t) => t.err && /Disconnected before sending Enter/.test(t.text)),
      "toast alerts user when disconnected before Enter fires",
    );
  });
});

test("desktop: the sidebar beside the Deck or a session; agent tabs type into the terminal, the composer a tap away; Atlas in the centre, never the Mac's", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app, commands } = makeApp({ atlasOpen: false, phone: false, sessionId: 60, sessionTabs: [{ kind: { claude_tab: {} }, title: "claude" }] });
    app.route = { screen: "home", session: 0, project: 0 };
    const render = () => bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.Main, {})), root as unknown as Element);
    render();
    await flush();
    const centre = () => root.one("centre")!;
    assert.ok(root.one("side-col")?.one("sidebar"), "the sidebar's column");
    assert.equal(root.one("phone-switch"), null, "no Sessions | Deck switch: the Deck is beside it");
    assert.ok(centre().one("deck"), "no session: the Deck");

    app.route = { screen: "session", session: 60, project: 0 };
    render();
    await flush();
    assert.ok(centre().one("phone-screen")?.one("tabstrip"), "the session, one tab at a time");
    assert.equal(findComposer(root), null, "an agent tab types into the terminal");
    assert.equal(root.one("keybar"), null, "no key bar: the keyboard has the keys");
    assert.equal(root.one("show-kb"), null);
    const rec = termRecords[termRecords.length - 1];
    assert.deepEqual(rec.keyboardCalls[rec.keyboardCalls.length - 1], { on: true, viaField: false }, "xterm.js takes the keys");
    findComposeToggle(root)!.click();
    await flush();
    assert.ok(findComposer(root), "Compose opens the composer");

    root.one("agent-btn")!.click();
    render();
    await flush();
    const page = centre().one("atlas-page")!;
    assert.ok(page && !page.hasClass("phone"), "Atlas in the centre, with its full tab names");
    assert.match(page.textContent, /Insights & Problems/);
    assert.equal(root.one("side-col") !== null, true, "the sidebar stays");
    assert.equal(commands.some((c: any) => c.type === "set_home"), false, "the Mac's Atlas stays as it is");
  });
});

test("PhoneHome consolidates Atlas into the header button with live status dot, unread badge, and no duplicate bar", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app } = makeApp({
      atlasOpen: false,
      homeStatus: "running",
      homeTabOver: { waiting: true },
      homeMark: ["waiting", "waiting", -1, "Need review"],
      agentUnread: 4,
    });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.Main, {})), root as unknown as Element);
    await flush();

    // Duplicate .phone-atlas-bar strip is gone; only one Atlas trigger exists in .phone-bar.
    assert.equal(root.find((el) => el.hasClass("phone-atlas-bar")), null, "no duplicate .phone-atlas-bar strip");
    assert.equal(root.find((el) => el.hasClass("atlas-sidebar-btn")), null, "no compact AtlasSidebarButton on PhoneHome");

    const atlasBtn = root.find((el) => el.localName === "button" && el.hasClass("agent-btn"));
    assert.ok(atlasBtn, "header renders consolidated .agent-btn");
    assert.equal(atlasBtn.getAttribute("aria-label"), "Atlas, needs you, 4 unread");
    assert.equal(atlasBtn.getAttribute("aria-pressed"), "false");
    assert.ok(atlasBtn.find((el) => el.hasClass("agent-status-dot") && el.hasClass("waiting")), "waiting status dot shown");
    const badge = atlasBtn.find((el) => el.hasClass("badge"));
    assert.ok(badge && badge.textContent === "4", "unread badge shown");

    atlasBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    assert.equal(app.overlay.atlas, true, "tapping header Atlas button opens phone Atlas drawer");
  });
});

test("agent-aware waiting bar keeps ↑/↓ (DECCKM aware) and ^C (clears mods) in both Composer and Keys modes", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app, sentInput } = makeApp({
      atlasOpen: false,
      sessionId: 90,
      sessionTabs: [{ kind: { claude_tab: {} }, title: "claude", waiting: true }],
    });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneSession, { id: 90 })), root as unknown as Element);
    await flush();

    // Claude waiting bar above composer orders choice-menu keys first and keeps ↑/↓/^C.
    const wb = root.find((el) => el.hasClass("waiting-bar"))!;
    assert.ok(wb);
    assert.deepEqual(
      wb.findAll((el) => el.localName === "button").map((el) => el.textContent),
      ["1", "2", "3", "↑", "↓", "Enter", "Esc", "^C", "y", "n"],
    );

    // Switch to raw Keys mode: waiting bar STILL keeps ↑, ↓, Enter, Esc, ^C available.
    findKeysToggle(root)!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    const keybar = root.find((el) => el.hasClass("keybar"))!;
    const labels = keybar.findAll((el) => el.localName === "button").map((el) => el.textContent);
    assert.deepEqual(labels, ["1", "2", "3", "↑", "↓", "Enter", "Esc", "^C", "y", "n"]);

    const btn = (l: string) => keybar.find((el) => el.localName === "button" && el.textContent === l)!;

    // Normal cursor mode: ↑ sends CSI A, ↓ sends CSI B.
    termRecords[0].appCursorMode = false;
    sentInput.length = 0;
    btn("↑").dispatchEvent(new FakeEvent("click", { bubbles: true }));
    btn("↓").dispatchEvent(new FakeEvent("click", { bubbles: true }));
    assert.deepEqual(
      sentInput.map((b) => new TextDecoder().decode(b)),
      ["\x1b[A", "\x1b[B"],
    );

    // DECCKM app-cursor mode: ↑ sends SS3 A, ↓ sends SS3 B.
    termRecords[0].appCursorMode = true;
    sentInput.length = 0;
    btn("↑").dispatchEvent(new FakeEvent("click", { bubbles: true }));
    btn("↓").dispatchEvent(new FakeEvent("click", { bubbles: true }));
    assert.deepEqual(
      sentInput.map((b) => new TextDecoder().decode(b)),
      ["\x1bOA", "\x1bOB"],
    );

    // ^C sends 0x03.
    sentInput.length = 0;
    btn("^C").dispatchEvent(new FakeEvent("click", { bubbles: true }));
    assert.deepEqual(
      sentInput.map((b) => [...b]),
      [[3]],
    );
  });

  // Arm Ctrl in non-waiting Keys mode, flip tab to waiting, tap ^C -> clears Ctrl and sends [3].
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app, store, sentInput, tabIds } = makeApp({
      atlasOpen: false,
      sessionId: 902,
      sessionTabs: [{ kind: { shell_tab: {} }, title: "zsh", waiting: false }],
    });
    const rerender = () =>
      bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneSession, { id: 902 })), root as unknown as Element);
    rerender();
    await flush();

    const ctrlBtn = root.find((el) => el.localName === "button" && el.hasClass("key") && el.textContent === "Ctrl")!;
    ctrlBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(ctrlBtn.hasClass("on"), true, "Ctrl armed");

    // Tab enters waiting state while Ctrl is armed.
    store.applyDelta({ version: 2, sections: { "webst:902": { from: tabIds[0], tabs: { [String(tabIds[0])]: ["waiting", "waiting", -1, "Continue?"] } } } });
    rerender();
    await flush();

    sentInput.length = 0;
    const ctrlC = root.find((el) => el.localName === "button" && el.hasClass("key") && el.textContent === "^C")!;
    assert.ok(ctrlC);
    ctrlC.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    assert.deepEqual(sentInput.map((b) => [...b]), [[3]], "^C sends 0x03");

    // Leave waiting state: Ctrl modifier must have been cleared by ^C.
    store.applyDelta({ version: 3, sections: { "webst:902": { from: 0, tabs: {} } } });
    rerender();
    await flush();
    const ctrlAfter = root.find((el) => el.localName === "button" && el.hasClass("key") && el.textContent === "Ctrl")!;
    assert.equal(ctrlAfter.hasClass("on"), false, "^C cleared armed Ctrl modifier");
  });
});

test("PhoneSession Next waiting pill button and guarded horizontal header swipe jump to other waiting targets", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app, commands, goCalls, tabIds } = makeApp({
      atlasOpen: false,
      sessionId: 91,
      sessionTabs: [{ kind: { pi_tab: {} }, title: "pi", waiting: true }],
      deck: [
        { session: 91, group: "needs_you", tab: 0 },
        { session: 92, group: "needs_you", tab: 920 },
        { session: 93, group: "needs_you", tab: 930 },
        { session: 94, group: "working", tab: 940 },
      ],
    });
    // Set exact tab id on row 0 to match current tab.
    app.store.web!.deck[0].tab = tabIds[0];

    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneSession, { id: 91 })), root as unknown as Element);
    await flush();

    const nextBtn = root.find((el) => el.localName === "button" && el.getAttribute("aria-label") === "Next waiting session");
    assert.ok(nextBtn, "Next waiting pill shown when other sessions wait");
    assert.equal(nextBtn.textContent, "Next · 2");

    commands.length = 0;
    goCalls.length = 0;
    nextBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.deepEqual(commands, [
      { type: "focus_session", session: 92 },
      { type: "focus_tab", tab_id: 920 },
    ]);
    assert.deepEqual(goCalls, [{ screen: "session", session: 92 }]);

    // Guarded swipe left on header -> next waiting (92); swipe right -> previous waiting (93).
    const header = root.find((el) => el.localName === "header" && el.hasClass("phone-bar"))!;
    assert.ok(header);

    commands.length = 0;
    header.dispatchEvent(new FakeEvent("touchstart", { touches: [{ clientX: 220, clientY: 20 }] }));
    header.dispatchEvent(new FakeEvent("touchend", { changedTouches: [{ clientX: 140, clientY: 24 }] }));
    await flush();
    assert.deepEqual(commands, [
      { type: "focus_session", session: 92 },
      { type: "focus_tab", tab_id: 920 },
    ]);

    commands.length = 0;
    header.dispatchEvent(new FakeEvent("touchstart", { touches: [{ clientX: 100, clientY: 20 }] }));
    header.dispatchEvent(new FakeEvent("touchend", { changedTouches: [{ clientX: 180, clientY: 22 }] }));
    await flush();
    assert.deepEqual(commands, [
      { type: "focus_session", session: 93 },
      { type: "focus_tab", tab_id: 930 },
    ]);

    // Left-edge swipe (iOS back-swipe), multi-touch, or short swipe does NOT jump.
    commands.length = 0;
    header.dispatchEvent(new FakeEvent("touchstart", { touches: [{ clientX: 12, clientY: 20 }] }));
    header.dispatchEvent(new FakeEvent("touchend", { changedTouches: [{ clientX: 120, clientY: 20 }] }));
    header.dispatchEvent(new FakeEvent("touchstart", { touches: [{ clientX: 200, clientY: 20 }] }));
    header.dispatchEvent(new FakeEvent("touchmove", { touches: [{ clientX: 180, clientY: 20 }, { clientX: 190, clientY: 20 }] }));
    header.dispatchEvent(new FakeEvent("touchend", { changedTouches: [{ clientX: 100, clientY: 20 }] }));
    header.dispatchEvent(new FakeEvent("touchstart", { touches: [{ clientX: 200, clientY: 20 }] }));
    header.dispatchEvent(new FakeEvent("touchend", { changedTouches: [{ clientX: 170, clientY: 20 }] }));
    await flush();
    assert.deepEqual(commands, [], "left-edge, multi-touch, and short swipes ignored");
  });

  // When only the current session/tab is waiting, the Next pill is hidden.
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app, tabIds } = makeApp({
      atlasOpen: false,
      sessionId: 95,
      sessionTabs: [{ kind: { pi_tab: {} }, title: "pi", waiting: true }],
      deck: [{ session: 95, group: "needs_you", tab: 0 }],
    });
    app.store.web!.deck[0].tab = tabIds[0];
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneSession, { id: 95 })), root as unknown as Element);
    await flush();
    assert.equal(root.find((el) => el.getAttribute("aria-label") === "Next waiting session"), null);
  });
});

test("Deck inline Needs-you actions: confirmations, held bars, open action items + PanelsSheet, and safe Reply fallback", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app, commands, goCalls } = makeApp({
      atlasOpen: false,
      phone: true,
      deck: [
        { session: 201, group: "needs_you", tab: 2010 },
        { session: 202, group: "needs_you", tab: 2020 },
        { session: 203, group: "needs_you", tab: 2030 },
        { session: 204, group: "needs_you", tab: 2040 },
      ],
      extraSections: {
        sessions: {
          home: 100,
          current_session: 0,
          open_sessions: [
            { id: 100, machine: 0, agent: "pi", pi_session_id: "h", project_id: 0, cwd: "/h", active_tab: 99, home: true, title: "Atlas" },
            { id: 201, machine: 0, agent: "pi", pi_session_id: "s1", project_id: 1, cwd: "/a", active_tab: 2010, title: "Confirm card" },
            { id: 202, machine: 0, agent: "claude", pi_session_id: "s2", project_id: 1, cwd: "/a", active_tab: 2020, title: "Held card" },
            { id: 203, machine: 0, agent: "pi", pi_session_id: "s3", project_id: 1, cwd: "/a", active_tab: 2030, title: "Question card" },
            { id: 204, machine: 0, agent: "claude", pi_session_id: "s4", project_id: 1, cwd: "/a", active_tab: 2040, title: "Prompt card" },
          ],
        },
        "tabs:201": [{ id: 2010, machine: 0, kind: { pi_tab: {} }, title: "pi", status: "running", agent: "idle", waiting: true, question: false, unseen: false }],
        "tabs:202": [{ id: 2020, machine: 0, kind: { claude_tab: {} }, title: "claude", status: "running", agent: "idle", waiting: true, question: false, unseen: false }],
        "tabs:203": [{ id: 2030, machine: 0, kind: { pi_tab: {} }, title: "pi", status: "running", agent: "idle", waiting: false, question: true, unseen: false }],
        "tabs:204": [{ id: 2040, machine: 0, kind: { claude_tab: {} }, title: "claude", status: "running", agent: "idle", waiting: true, question: false, unseen: false }],
        "webst:201": { from: 2010, tabs: { "2010": ["waiting", "waiting", -1, "Needs confirm"] } },
        "webst:202": { from: 2020, tabs: { "2020": ["waiting", "waiting", -1, "Held message"] } },
        "webst:203": { from: 2030, tabs: { "2030": ["question", "question", -1, "1 open action item"] } },
        "webst:204": { from: 2040, tabs: { "2040": ["waiting", "waiting", -1, "Run npm test?"] } },
        confirmations: {
          pending_confirmations: [
            {
              token: "tok-201",
              summary: "Close running tab?",
              command: { type: "close_tab", tab_id: 2010 },
              class: "tab_close",
              caller: { kind: "panel", tab_id: 2010 },
            },
          ],
        },
        webbars: [
          {
            tab: 2020,
            harness: "claude",
            kind: "held",
            tone: "waiting",
            text: "1 message from Atlas waits",
            actions: [
              { label: "Drop", command: { type: "claude_held", tab_id: 2020, op: "drop" } },
              { label: "Send now", command: { type: "claude_held", tab_id: 2020, op: "send" } },
            ],
          },
        ],
        "action_items:2030": [
          {
            id: "ai-1",
            rev: 3,
            title: "Choose rollout strategy",
            context: "Canary rolls out to 10% first.",
            mode: "single",
            options: [{ label: "Canary" }, { label: "Full" }],
            status: "open",
          },
        ],
      },
    });

    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.Deck, {})), root as unknown as Element);
    await flush();

    const cards = root.findAll((el) => el.hasClass("card"));
    assert.equal(cards.length, 4);

    // Card 1: Pending confirmation -> Confirm & Cancel act inline without opening session, and pointerdown stops Peek propagation.
    const cancelBtn = cards[0].find((el) => el.localName === "button" && el.textContent === "Cancel")!;
    const confirmBtn = cards[0].find((el) => el.localName === "button" && el.textContent === "Confirm")!;
    assert.ok(cancelBtn && confirmBtn);
    const pd = new FakeEvent("pointerdown", { bubbles: true, cancelable: true });
    confirmBtn.dispatchEvent(pd);
    assert.equal(pd.propagationStopped, true, "pointerdown on inline action stops propagation so Peek long-press does not fire");
    commands.length = 0;
    goCalls.length = 0;
    cancelBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    confirmBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.deepEqual(commands, [
      { type: "cancel_confirmation", token: "tok-201" },
      { type: "close_tab", tab_id: 2010, confirm: "tok-201" },
    ]);
    assert.deepEqual(goCalls, [], "inline confirmation buttons must not navigate into session");

    // Card 2: Per-tab held bar -> Drop & Send now act inline without opening session.
    const dropBtn = cards[1].find((el) => el.localName === "button" && el.textContent === "Drop")!;
    const sendNowBtn = cards[1].find((el) => el.localName === "button" && el.textContent === "Send now")!;
    assert.ok(dropBtn && sendNowBtn);
    commands.length = 0;
    goCalls.length = 0;
    dropBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    sendNowBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.deepEqual(commands, [
      { type: "claude_held", tab_id: 2020, op: "drop" },
      { type: "claude_held", tab_id: 2020, op: "send" },
    ]);
    assert.deepEqual(goCalls, [], "inline tab bar buttons must not navigate into session");

    // Card 3: Open action item -> shows title + option preview chips + Answer button; never sends action_item_answer.
    assert.match(cards[2].textContent, /Choose rollout strategy/);
    assert.deepEqual(
      cards[2].findAll((el) => el.hasClass("card-opt-chip")).map((el) => el.textContent),
      ["Canary", "Full"],
    );
    const answerBtn = cards[2].find((el) => el.localName === "button" && el.textContent === "Answer")!;
    assert.ok(answerBtn);
    commands.length = 0;
    goCalls.length = 0;
    answerBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(commands.some((c: any) => c.type === "action_item_answer"), false, "never sends User_Here action_item_answer from web");
    assert.deepEqual(goCalls, [{ screen: "session", session: 203 }]);
    assert.equal(app.overlay.panels, 203, "phone opens Panels sheet for open action item");

    // Card 4: Plain waiting prompt -> safe Reply button opens session/tab (never sends raw y/Enter).
    const replyBtn = cards[3].find((el) => el.localName === "button" && el.textContent === "Reply")!;
    assert.ok(replyBtn);
    commands.length = 0;
    goCalls.length = 0;
    replyBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.deepEqual(commands, [
      { type: "focus_session", session: 204 },
      { type: "focus_tab", tab_id: 2040 },
    ]);
    assert.deepEqual(goCalls, [{ screen: "session", session: 204 }]);

    // PanelsSheet renders the open action item with read-only Mac notice.
    app.overlay.panels = 203;
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PanelsSheet, {})), root as unknown as Element);
    await flush();
    assert.match(root.textContent, /Action items \(1\)/);
    assert.match(root.textContent, /Choose rollout strategy/);
    assert.match(root.textContent, /Canary rolls out to 10% first/);
    assert.match(root.textContent, /Answer in Deckhand on your Mac/);
  });
});

test("desktop: Answer opens the Panels sheet; mod panels (table, markdown, buttons that run their action) show and count there; an open row has its mod's icon and colour", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app, commands } = makeApp({
      atlasOpen: false,
      phone: false,
      sessionId: 60,
      deck: [{ session: 60, group: "needs_you", tab: 0 }],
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

    // the Deck's Answer: the session, and its Panels sheet (the right column is gone on a desktop too)
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.Deck, {})), root as unknown as Element);
    await flush();
    root.button("Answer")!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(app.route.session, 60);
    assert.equal(app.overlay.panels, 60, "a desktop opens the Panels sheet too");

    // the sheet: the action item, then the mod panels of this session and the global ones
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PanelsSheet, {})), root as unknown as Element);
    await flush();
    assert.match(root.textContent, /Pick one/);
    const mods = root.all("mod-panel");
    assert.deepEqual(mods.map((m) => m.one("mod-panel-head")!.textContent.replace("mod: fin", "").trim()), ["Stats", "Notes", "Acts"]);
    assert.deepEqual(mods[0].findAll((el) => el.localName === "td").map((el) => el.textContent), ["Turns", "4"]);
    assert.equal(mods[1].one("mod-panel-md")!.textContent, "# Hello");
    commands.length = 0;
    root.button("Run it")!.click();
    await flush();
    assert.deepEqual(commands, [{ type: "mod_panel_action", mod_id: "fin", panel_id: "acts", action_id: "run_1", session_id: 60 }]);

    // the session's Panels button counts them, and the open row wears its mod's icon and colour
    app.overlay.panels = null;
    app.route = { screen: "session", session: 60, project: 0 };
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.Main, {})), root as unknown as Element);
    await flush();
    const panelsBtn = () => root.find((el) => el.localName === "button" && el.getAttribute("aria-label") === "Panels");
    assert.equal(panelsBtn()!.one("badge")!.textContent, "1", "the action item: mod panels are reachable, not counted");
    // only mod panels (a global one is on every session): the button, no number
    app.store.applyDelta({ version: 3, sections: { [`action_items:${tabId}`]: [] } } as any);
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.Main, {})), root as unknown as Element);
    await flush();
    assert.ok(panelsBtn(), "the Panels button stays: the mod panels are behind it");
    assert.equal(panelsBtn()!.one("badge"), null, "no badge for mod panels alone");
    const row = root.one("open-row")!;
    assert.equal(row.one("mod-icon")!.textContent, "★");
    assert.equal(row.one("mod-icon")!.style.color, "var(--accent)");
    assert.equal(row.one("title")!.style.color, "var(--accent)");
  });
});

test("Deck inline Confirm refuses to approve a replaced confirmation when Deck reorders or swaps tokens between pointerdown and click", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app, store, commands } = makeApp({
      atlasOpen: false,
      phone: true,
      deck: [
        { session: 301, group: "needs_you", tab: 3010 },
        { session: 302, group: "needs_you", tab: 3020 },
      ],
      extraSections: {
        sessions: {
          home: 100,
          current_session: 0,
          open_sessions: [
            { id: 100, machine: 0, agent: "pi", pi_session_id: "h", project_id: 0, cwd: "/h", active_tab: 99, home: true, title: "Atlas" },
            { id: 301, machine: 0, agent: "pi", pi_session_id: "s1", project_id: 1, cwd: "/a", active_tab: 3010, title: "Card A" },
            { id: 302, machine: 0, agent: "pi", pi_session_id: "s2", project_id: 1, cwd: "/a", active_tab: 3020, title: "Card B" },
          ],
        },
        "tabs:301": [{ id: 3010, machine: 0, kind: { pi_tab: {} }, title: "pi", status: "running", agent: "idle", waiting: true, question: false, unseen: false }],
        "tabs:302": [{ id: 3020, machine: 0, kind: { pi_tab: {} }, title: "pi", status: "running", agent: "idle", waiting: true, question: false, unseen: false }],
        "webst:301": { from: 3010, tabs: { "3010": ["waiting", "waiting", -1, "Confirm A"] } },
        "webst:302": { from: 3020, tabs: { "3020": ["waiting", "waiting", -1, "Confirm B"] } },
        confirmations: {
          pending_confirmations: [
            { token: "tok-A", summary: "Run A?", command: { type: "panel_action", tab_id: 3010, action: "a" }, class: "panel_action", caller: { kind: "panel", tab_id: 3010 } },
            { token: "tok-B", summary: "Delete B?", command: { type: "close_tab", tab_id: 3020 }, class: "tab_close", caller: { kind: "panel", tab_id: 3020 } },
          ],
        },
      },
    });

    const rerender = () =>
      bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.Deck, {})), root as unknown as Element);
    rerender();
    await flush();

    // 1. User presses pointerdown on Card A's Confirm (tok-A) in slot 0.
    let cards = root.findAll((el) => el.hasClass("card"));
    const cardAConfirm = cards[0].find((el) => el.localName === "button" && el.textContent === "Confirm")!;
    assert.ok(cardAConfirm);
    cardAConfirm.dispatchEvent(new FakeEvent("pointerdown", { bubbles: true, cancelable: true }));

    // Before click fires, Deck reorders Card B into slot 0!
    store.applyDelta({
      version: 2,
      sections: {
        web: {
          ...store.web!,
          deck: [
            { session: 302, group: "needs_you", tab: 3020 },
            { session: 301, group: "needs_you", tab: 3010 },
          ],
        },
      },
    });
    rerender();
    await flush();

    // Click lands on the Confirm button now occupying slot 0 (Card B, tok-B): must NOT confirm tok-B!
    cards = root.findAll((el) => el.hasClass("card"));
    const slot0Confirm = cards[0].find((el) => el.localName === "button" && el.textContent === "Confirm")!;
    assert.notEqual(slot0Confirm, cardAConfirm, "keyed Card and Confirm button are distinct DOM nodes after reorder");
    commands.length = 0;
    slot0Confirm.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.deepEqual(commands, [], "reordered Card B confirmation must NOT execute when pointerdown targeted tok-A");

    // 2. Token swap on the same card (Card B) between pointerdown (tok-B) and click (tok-B2): must NOT confirm tok-B2!
    slot0Confirm.dispatchEvent(new FakeEvent("pointerdown", { bubbles: true, cancelable: true }));
    store.applyDelta({
      version: 3,
      sections: {
        confirmations: {
          pending_confirmations: [
            { token: "tok-B2", summary: "Dangerous B2?", command: { type: "close_session", session: 302 }, class: "tab_close", caller: { kind: "panel", tab_id: 3020 } },
          ],
        },
      },
    });
    rerender();
    await flush();

    cards = root.findAll((el) => el.hasClass("card"));
    const swappedConfirm = cards[0].find((el) => el.localName === "button" && el.textContent === "Confirm")!;
    assert.notEqual(swappedConfirm, slot0Confirm, "keyed Confirm button remounts when token swaps");
    commands.length = 0;
    swappedConfirm.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.deepEqual(commands, [], "replaced tok-B2 must NOT execute after pointerdown on tok-B");

    // 3. A fresh pointerdown + click on tok-B2 succeeds cleanly.
    swappedConfirm.dispatchEvent(new FakeEvent("pointerdown", { bubbles: true, cancelable: true }));
    swappedConfirm.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.deepEqual(commands, [{ type: "close_session", session: 302, confirm: "tok-B2" }]);

    // 4. After clicking/scrolling elsewhere in Deck (pointerdown + pointerup), a subsequent bare
    // accessibility click (no pointerdown, e.g. VoiceOver / button.click()) still succeeds.
    const deckEl = root.find((el) => el.hasClass("deck"))!;
    deckEl.dispatchEvent(new FakeEvent("pointerdown", { bubbles: true }));
    deckEl.dispatchEvent(new FakeEvent("pointerup", { bubbles: true }));
    await new Promise((r) => setTimeout(r, 10));
    commands.length = 0;
    swappedConfirm.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.deepEqual(commands, [{ type: "close_session", session: 302, confirm: "tok-B2" }]);
  });
});

// The pinned Harness Health banner and Receipts (atlas/Pinned.tsx) over Atlas.
const PINNED_OVERVIEW = {
  harness_health: { paused: true, model: "p/m", auth_paused_model: "p/m", kind: "auth", reason: "Atlas paused (p/m): auth error", consecutive_failures: 1, since_ts: 0 },
  receipts: { window_days: 14, verified_count: 1, items: [{ case_id: "c1", title: "MCP launch errors", counter_query: "", baseline_hits: 12, baseline_uses: 20, post_hits: 0, post_uses: 18, verified_ts: 1, summary: "" }] },
  verifying: [],
};
const answerOverview = (link: any) => {
  const run = link.run;
  link.run = async (cmd: any) => (cmd.type === "atlas_overview" ? (await run(cmd), { ok: true, data: PINNED_OVERVIEW }) : run(cmd));
};

test("Pinned strip: the Atlas session's screen has it (never on another session's Atlas view tab), and mounts one with the drawer open", async () => {
  const pinned = (root: any) => root.findAll((el: any) => el.hasClass("atlas-pinned"));
  // the Atlas session (100), on its Chat tab: the strip right under the header strip
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app } = makeApp({ atlasOpen: false, phone: true, homeTabOver: { kind: { atlas_view_tab: { view: "memory" } }, title: "Memory" } });
    answerOverview(app.link);
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneSession, { id: 100 })), root as unknown as Element);
    await flush();
    await flush();
    const strips = pinned(root);
    assert.equal(strips.length, 1);
    assert.ok(strips[0].parentNode.hasClass("phone-screen") && strips[0].parentNode.hasClass("session"), "on the session screen, above its tabs");
    assert.match(strips[0].textContent, /Atlas paused · Auth expired on p\/m/);
    assert.ok(root.find((el: any) => el.hasClass("atlas-view-pane")), "the view below it");
  });
  // another session with an Atlas view tab: none (the desktop shows none there either)
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app, commands } = makeApp({ atlasOpen: false, phone: true, sessionId: 101, sessionTabs: [{ kind: { atlas_view_tab: { view: "memory" } }, title: "Memory" }] });
    answerOverview(app.link);
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneSession, { id: 101 })), root as unknown as Element);
    await flush();
    await flush();
    assert.equal(pinned(root).length, 0);
    assert.ok(root.find((el: any) => el.hasClass("atlas-view-pane")), "the view itself still shows");
    assert.equal(commands.filter((c: any) => c.type === "atlas_overview").length, 0, "and nothing reads for a strip");
  });
  // the drawer open over the Atlas session: one strip (the drawer's), one read
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app, commands } = makeApp({ atlasOpen: true, phone: true, homeTabOver: { kind: { atlas_view_tab: { view: "memory" } }, title: "Memory" } });
    answerOverview(app.link);
    app.route = { screen: "session", session: 100, project: 0 };
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.Main, {})), root as unknown as Element);
    await flush();
    await flush();
    const strips = pinned(root);
    assert.equal(strips.length, 1, "one strip, not the session's and the drawer's");
    assert.ok(strips[0].parentNode.hasClass("atlas-page"), "the drawer's");
    assert.equal(commands.filter((c: any) => c.type === "atlas_overview").length, 1);
  });
});

test("phone Deck Findings v4: max 1 actionable card, Fix it / Stop / two-step Review & Merge -> Confirm merge, Continue on Mac, Revert, 0 push notifications", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    let pushCalls = 0;
    const prevNotif = (globalThis as any).Notification;
    (globalThis as any).Notification = function () { pushCalls += 1; };
    try {
      const { app, commands } = makeApp({ atlasOpen: false, phone: true, deck: [] });
      let findingRow: any = {
        id: "f_phone0000001", v: 1, case_id: "case_pc_phone", title: "Retry storm",
        cause: "no jitter", change: "add jitter", repo: "tools",
        group: "active", status: "found", actions: ["fix", "later", "not_this"],
        target: { key: "poll:retry", filters: { harness: "pi", role: "worker" }, tools: ["bash"], version: 3 },
        attempts: [], decision: { kind: "", reason: "", note: "", until: 0, at: 0 }, history: [],
        merge_ready_reason: "",
      };
      const extraRow: any = { ...findingRow, id: "f_phone0000002", title: "Second finding" };
      const origRun = app.link.run;
      app.link.run = async (cmd: any) => {
        commands.push(cmd);
        if (cmd.type === "loop_findings_list") {
          return { ok: true, data: { findings: [findingRow, extraRow], reasons: ["wrong_fix"] } };
        }
        if (cmd.type === "loop_finding_fix") {
          if (cmd.action === "fix") {
            findingRow = {
              ...findingRow, v: 2, status: "fixing", lane_phase: "pr_open", actions: ["merge_preview", "stop"],
              attempts: [{ n: 1, revert: false, reverts: "", started_at: 1, ended_at: 0, end: "", pr: { number: 31, url: "https://github.com/acme/tools/pull/31", head_sha: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", size_known: true, additions: 9, deletions: 2, ci: "success", ci_sha: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", review: "approve", review_sha: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb" }, merged_sha: "", merged_at: 0, live: { at: 0, verified: false, how: "" }, outcome: { pre: { from: 0, to: 0, hits: 0, opportunities: 0 }, frozen_at: 0, verdicts: [] } }],
            };
            return { ok: true, data: { finding_id: findingRow.id, attempt_n: 1, action: "fix", phase: "pr_open", pr_number: 31 } };
          }
          if (cmd.action === "revert") {
            findingRow = { ...findingRow, v: 4, status: "reverting", lane_phase: "running", actions: ["stop"] };
            return { ok: true, data: { finding_id: findingRow.id, attempt_n: 2, action: "revert", phase: "running" } };
          }
          if (cmd.action === "stop") {
            findingRow = { ...findingRow, v: 5, status: "merged", lane_phase: "stopped", actions: ["revert", "untracked"] };
            return { ok: true, data: { finding_id: findingRow.id, attempt_n: 2, action: "stop", phase: "stopped" } };
          }
        }
        if (cmd.type === "loop_finding_merge_preview") {
          return {
            ok: true,
            data: {
              outcome: "preview_ready", continue_on_mac: false, merge_token: "aabbccdd11223344",
              repo: "acme/tools", pr_number: 31, pr_url: "https://github.com/acme/tools/pull/31",
              diff_url: "https://github.com/acme/tools/pull/31/files", base_ref: "main",
              base_sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", head_sha: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
              additions: 9, deletions: 2, files: ["src/retry.odin"], ci_state: "success", review_decision: "approve",
            },
          };
        }
        if (cmd.type === "loop_finding_merge_confirm") {
          findingRow = { ...findingRow, v: 3, status: "merged", lane_phase: "done", actions: ["revert", "untracked"] };
          return { ok: true, data: { ok: true, status: "merged", merged_sha: "cccccccccccccccccccccccccccccccccccccccc", continue_on_mac: false } };
        }
        return origRun(cmd);
      };

      bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.Deck, {})), root as unknown as Element);
      await flush();
      await flush();
      assert.equal(root.all("finding").length, 1, "Deck caps findings at 1 actionable card");
      // Tap Fix it -> Review & Merge -> Confirm merge -> Revert -> Stop
      root.button("Fix it")!.click();
      await flush();
      await flush();
      assert.ok(root.button("Review & Merge") && root.button("Stop"), "pr_open buttons rendered");
      root.button("Review & Merge")!.click();
      await flush();
      await flush();
      assert.ok(root.button("Confirm merge"), "two-step Confirm merge shown");
      root.button("Confirm merge")!.click();
      await flush();
      await flush();
      assert.deepEqual(commands.filter((c: any) => c.type === "loop_finding_merge_confirm"), [
        { type: "loop_finding_merge_confirm", id: "f_phone0000001", v: 2, merge_token: "aabbccdd11223344" },
      ]);
      root.button("Revert")!.click();
      await flush();
      await flush();
      root.button("Stop")!.click();
      await flush();
      await flush();
      assert.equal(pushCalls, 0, "zero push notifications fired by findings flow");
    } finally {
      (globalThis as any).Notification = prevNotif;
    }
  });
});

test("phone Deck Findings v4: opening AtlasPage over Deck disarms Deck's held merge preview", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app } = makeApp({ atlasOpen: false, phone: true, deck: [] });
    app.route = { screen: "deck", session: 0, project: 0 };
    const row = {
      id: "f_overlay00001", v: 2, case_id: "case_pc_ov", title: "Overlay disarm",
      cause: "c", change: "ch", repo: "tools",
      group: "active", status: "fixing", lane_phase: "pr_open", actions: ["merge_preview", "stop"],
      target: { key: "poll:ov", filters: { harness: "pi", role: "worker" }, tools: ["bash"], version: 3 },
      attempts: [{ n: 1, revert: false, reverts: "", started_at: 1, ended_at: 0, end: "", pr: { number: 31, url: "https://github.com/acme/tools/pull/31", head_sha: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", size_known: true, additions: 9, deletions: 2, ci: "success", ci_sha: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", review: "approve", review_sha: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb" }, merged_sha: "", merged_at: 0, live: { at: 0, verified: false, how: "" }, outcome: { pre: { from: 0, to: 0, hits: 0, opportunities: 0 }, frozen_at: 0, verdicts: [] } }],
      decision: { kind: "", reason: "", note: "", until: 0, at: 0 }, history: [], merge_ready_reason: "",
    };
    const origRun = app.link.run;
    app.link.run = async (cmd: any) => {
      if (cmd.type === "loop_findings_list") return { ok: true, data: { findings: [row], reasons: ["wrong_fix"] } };
      if (cmd.type === "loop_finding_merge_preview") {
        return {
          ok: true,
          data: {
            outcome: "preview_ready", continue_on_mac: false, merge_token: "aabbccdd11223344",
            repo: "acme/tools", pr_number: 31, pr_url: "https://github.com/acme/tools/pull/31",
            diff_url: "https://github.com/acme/tools/pull/31/files", base_ref: "main",
            base_sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", head_sha: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            additions: 9, deletions: 2, files: ["src/retry.odin"], ci_state: "success", review_decision: "approve",
          },
        };
      }
      return origRun(cmd);
    };

    const renderMain = () => {
      bundle.render(bundle.h(bundle.AppCtx.Provider, { value: { ...app, overlay: { ...app.overlay } } }, bundle.h(bundle.Main, {})), root as unknown as Element);
    };
    renderMain();
    await flush();
    await flush();

    // Arm merge preview on Deck.
    root.button("Review & Merge")!.click();
    await flush();
    assert.ok(root.button("Confirm merge"), "Deck preview armed");

    // Open AtlasPage over Deck, then close AtlasPage -> Deck's preview MUST have been disarmed!
    app.overlay = { ...app.overlay, atlas: true };
    renderMain();
    await flush();
    app.overlay = { ...app.overlay, atlas: false };
    renderMain();
    await flush();
    assert.equal(root.button("Confirm merge"), null, "opening/closing AtlasPage over Deck MUST disarm Deck's merge preview");

    // R2 P1 #4: Navigating Deck -> Home -> Deck (unmount/remount) MUST also disarm merge preview!
    root.button("Review & Merge")!.click();
    await flush();
    assert.ok(root.button("Confirm merge"), "Deck preview re-armed");
    app.route = { screen: "home", session: 0, project: 0 };
    renderMain();
    await flush();
    app.route = { screen: "deck", session: 0, project: 0 };
    renderMain();
    await flush();
    await flush();
    assert.equal(root.button("Confirm merge"), null, "navigating Deck -> Home -> Deck MUST disarm merge preview");
  });
});

