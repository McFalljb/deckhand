// Phone Atlas keyboard tests: renders the real PhoneHome, PhoneSession, AtlasPage, PhoneTerminal,
// TermPane, and TermField components with Preact in a minimal fake DOM, verifying that Atlas's
// Chat tab on a phone exposes the key bar and Show keyboard button and focuses the terminal's
// hidden input synchronously inside the click handler (required for iOS to raise the keyboard).

import { test } from "node:test";
import assert from "node:assert/strict";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { build, type Plugin } from "esbuild";
import { Store } from "../src/state.ts";
import { createTermField, type TermField } from "../src/termfield.ts";
import type { TermView } from "../src/term.ts";
import type { App, Overlay } from "../src/app/ctx.ts";

const here = dirname(fileURLToPath(import.meta.url));
const appDir = join(here, "..", "src", "app");

// ---- minimal DOM for Preact + TermPane + createTermField ----

class FakeEvent {
  type: string;
  bubbles: boolean;
  cancelable: boolean;
  defaultPrevented = false;
  target: FakeNode | null = null;
  currentTarget: FakeNode | null = null;
  constructor(type: string, init: { bubbles?: boolean; cancelable?: boolean } = {}) {
    this.type = type;
    this.bubbles = !!init.bubbles;
    this.cancelable = init.cancelable ?? true;
  }
  preventDefault() {
    if (this.cancelable) this.defaultPrevented = true;
  }
  stopPropagation() {}
}

class FakeNode {
  nodeType: number;
  parentNode: FakeNode | null = null;
  childNodes: FakeNode[] = [];
  private _data = "";
  constructor(nodeType: number, data = "") {
    this.nodeType = nodeType;
    this._data = data;
  }
  get data() {
    return this._data;
  }
  set data(v: string) {
    this._data = String(v);
  }
  get textContent(): string {
    if (this.nodeType === 3) return this._data;
    return this.childNodes.map((c) => c.textContent).join("");
  }
  set textContent(v: string) {
    if (this.nodeType === 3) {
      this._data = String(v);
    } else {
      for (const c of this.childNodes) c.parentNode = null;
      this.childNodes = [];
      if (v) this.appendChild(new FakeNode(3, String(v)));
    }
  }
  get firstChild(): FakeNode | null {
    return this.childNodes[0] ?? null;
  }
  get nextSibling(): FakeNode | null {
    if (!this.parentNode) return null;
    const i = this.parentNode.childNodes.indexOf(this);
    return i >= 0 ? (this.parentNode.childNodes[i + 1] ?? null) : null;
  }
  appendChild<T extends FakeNode>(child: T): T {
    if (child.parentNode) child.parentNode.removeChild(child);
    child.parentNode = this;
    this.childNodes.push(child);
    return child;
  }
  insertBefore<T extends FakeNode>(child: T, ref: FakeNode | null): T {
    if (!ref) return this.appendChild(child);
    if (child.parentNode) child.parentNode.removeChild(child);
    const i = this.childNodes.indexOf(ref);
    if (i < 0) return this.appendChild(child);
    child.parentNode = this;
    this.childNodes.splice(i, 0, child);
    return child;
  }
  removeChild<T extends FakeNode>(child: T): T {
    const i = this.childNodes.indexOf(child);
    if (i >= 0) {
      this.childNodes.splice(i, 1);
      child.parentNode = null;
    }
    return child;
  }
  remove() {
    this.parentNode?.removeChild(this);
  }
  contains(other: FakeNode | null): boolean {
    let cur = other;
    while (cur) {
      if (cur === this) return true;
      cur = cur.parentNode;
    }
    return false;
  }
}

class FakeElement extends FakeNode {
  localName: string;
  tagName: string;
  namespaceURI = "http://www.w3.org/1999/xhtml";
  ownerDocument: FakeDocument;
  attrs = new Map<string, string>();
  style: Record<string, any> = { setProperty(k: string, v: string) { this[k] = v; } };
  dataset: Record<string, string> = {};
  value = "";
  rows = 1;
  disabled = false;
  // Preact checks `"on" + event in el` to decide whether to lowercase event names (e.g. onPointerDown -> "pointerdown").
  onclick: unknown = null;
  onpointerdown: unknown = null;
  onmousedown: unknown = null;
  onkeydown: unknown = null;
  oninput: unknown = null;
  onbeforeinput: unknown = null;
  onsubmit: unknown = null;
  listeners = new Map<string, Set<(e: any) => void>>();

  constructor(tag: string, ownerDocument: FakeDocument) {
    super(1);
    this.localName = tag.toLowerCase();
    this.tagName = tag.toUpperCase();
    this.ownerDocument = ownerDocument;
  }
  get className(): string {
    return this.attrs.get("class") ?? "";
  }
  set className(v: string) {
    this.attrs.set("class", String(v));
  }
  setAttribute(name: string, value: string) {
    this.attrs.set(name, String(value));
  }
  getAttribute(name: string): string | null {
    return this.attrs.get(name) ?? null;
  }
  removeAttribute(name: string) {
    this.attrs.delete(name);
  }
  addEventListener(type: string, fn: (e: any) => void) {
    let set = this.listeners.get(type);
    if (!set) this.listeners.set(type, (set = new Set()));
    set.add(fn);
  }
  removeEventListener(type: string, fn: (e: any) => void) {
    this.listeners.get(type)?.delete(fn);
  }
  dispatchEvent(ev: FakeEvent): boolean {
    ev.target = this;
    ev.currentTarget = this;
    for (const fn of [...(this.listeners.get(ev.type) ?? [])]) fn.call(this, ev);
    return !ev.defaultPrevented;
  }
  focus(_opts?: { preventScroll?: boolean }) {
    this.ownerDocument.activeElement = this;
    this.dispatchEvent(new FakeEvent("focus"));
  }
  blur() {
    if (this.ownerDocument.activeElement === this) {
      this.ownerDocument.activeElement = null;
      this.dispatchEvent(new FakeEvent("blur"));
    }
  }
  setSelectionRange(_start: number, _end: number) {}
  scrollIntoView() {}
  getBoundingClientRect() {
    return { left: 0, top: 0, right: 320, bottom: 200, width: 320, height: 200 };
  }
  hasClass(cls: string): boolean {
    return this.className.split(/\s+/).includes(cls);
  }
  findAll(pred: (el: FakeElement) => boolean, out: FakeElement[] = []): FakeElement[] {
    for (const child of this.childNodes) {
      if (child instanceof FakeElement) {
        if (pred(child)) out.push(child);
        child.findAll(pred, out);
      }
    }
    return out;
  }
  find(pred: (el: FakeElement) => boolean): FakeElement | null {
    return this.findAll(pred)[0] ?? null;
  }
  querySelector(sel: string): FakeElement | null {
    if (sel.startsWith(".")) {
      const classes = sel.slice(1).split(".");
      return this.find((el) => classes.every((c) => el.hasClass(c)));
    }
    return this.find((el) => el.localName === sel.toLowerCase());
  }
}

class FakeDocument extends FakeNode {
  activeElement: FakeElement | null = null;
  visibilityState = "visible";
  documentElement: FakeElement;
  body: FakeElement;
  listeners = new Map<string, Set<(e: any) => void>>();
  constructor() {
    super(9);
    this.documentElement = new FakeElement("html", this);
    this.body = new FakeElement("body", this);
    this.appendChild(this.documentElement);
    this.documentElement.appendChild(this.body);
  }
  createElement(tag: string): FakeElement {
    return new FakeElement(tag, this);
  }
  createElementNS(_ns: string, tag: string): FakeElement {
    return new FakeElement(tag, this);
  }
  createTextNode(text: string): FakeNode {
    return new FakeNode(3, text);
  }
  addEventListener(type: string, fn: (e: any) => void) {
    let set = this.listeners.get(type);
    if (!set) this.listeners.set(type, (set = new Set()));
    set.add(fn);
  }
  removeEventListener(type: string, fn: (e: any) => void) {
    this.listeners.get(type)?.delete(fn);
  }
}

// ---- instrumented fake TermView backed by the real createTermField ----

interface FakeTermRecord {
  host: FakeElement | null;
  field: TermField | null;
  keyboardCalls: Array<{ on: boolean; viaField: boolean }>;
  showKeyboardCalls: number;
  activeElementAtShowKeyboard: Array<FakeElement | null>;
  scrollToBottomCalls: number;
  pinchCalls: boolean[];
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
    keyboardCalls: [],
    showKeyboardCalls: 0,
    activeElementAtShowKeyboard: [],
    scrollToBottomCalls: 0,
    pinchCalls: [],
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
      appCursor: () => false,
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
    showKeyboard() {
      rec.showKeyboardCalls++;
      // Mirrors web/src/term.ts:332-336
      if (rec.field) rec.field.focus();
      else fallbackTextarea?.focus();
      rec.activeElementAtShowKeyboard.push((document as unknown as FakeDocument).activeElement);
    },
    setScrollReports() {},
    stopScroll() {},
    setPinch(on) {
      rec.pinchCalls.push(on);
    },
    screenText: () => "",
    allText: () => "",
    paste(text) {
      // Mirrors web/src/term.ts where term.paste emits synchronously through term.onData -> inputFn
      inputFn?.(new TextEncoder().encode(text));
    },
    appCursor: () => false,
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
  AppCtx: any;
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
          export { PhoneHome, PhoneSession } from "./Phone.tsx";
          export { AppCtx } from "./ctx.ts";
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

const NO_OVERLAY: Overlay = {
  menu: null,
  palette: false,
  bell: false,
  sheet: null,
  link: null,
  copy: null,
  job: null,
  peek: null,
  atlas: false,
  panels: null,
  select: null,
};

async function flush() {
  for (let i = 0; i < 4; i++) await new Promise((r) => setTimeout(r, 15));
}

let nextTabId = 42;

async function withPhoneDom(
  run: (ctx: {
    doc: FakeDocument;
    root: FakeElement;
    bundle: LoadedBundle;
    makeApp: (opts: { atlasOpen: boolean; homeStatus?: string; sessionId?: number }) => { app: App; store: Store; commands: object[]; sentInput: Uint8Array[] };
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
  g.window = {
    matchMedia,
    setTimeout,
    clearTimeout,
    addEventListener() {},
    removeEventListener() {},
    visualViewport: { height: 700, offsetTop: 0, addEventListener() {}, removeEventListener() {} },
  };
  const bundle = await loadPhoneBundle();

  const makeApp = (opts: { atlasOpen: boolean; homeStatus?: string; sessionId?: number }) => {
    const store = new Store();
    const homeStatus = opts.homeStatus ?? "running";
    const homeTabId = nextTabId++;
    const sessionTabId = nextTabId++;
    const openSessions: any[] = [
      { id: 100, machine: 0, agent: "pi", pi_session_id: "home-1", project_id: 0, cwd: "/home", active_tab: homeTabId, home: true, title: "Atlas" },
    ];
    const sections: Record<string, any> = {
      projects: { projects: [{ id: 1, machine: 0, group: "projects", name: "alpha", cwd: "/alpha", label: "alpha" }] },
      sessions: { open_sessions: openSessions, current_session: opts.sessionId ?? 0, home: 100 },
      view: { home_open: false, layout: { left_open: true, right_open: false, left_width: 300, right_width: 320, left_tab: "sessions", collapsed: [] } },
      settings: { settings: { agent_name: "Atlas" } },
      web: { atlas: true, open: [], watch: [] },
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
        },
      ],
    };
    if (opts.sessionId) {
      openSessions.push({
        id: opts.sessionId,
        machine: 0,
        agent: "pi",
        pi_session_id: "s-1",
        project_id: 1,
        cwd: "/alpha",
        active_tab: sessionTabId,
        title: "Work",
      });
      sections[`tabs:${opts.sessionId}`] = [
        {
          id: sessionTabId,
          machine: 0,
          kind: { pi_tab: {} },
          title: "pi",
          status: "running",
          agent: "idle",
          waiting: false,
          question: false,
          unseen: false,
          has_term: true,
        },
      ];
    }
    store.applyFull({ version: 1, state: sections });

    const commands: object[] = [];
    const sentInput: Uint8Array[] = [];
    const jsonListeners = new Map<string, Set<(m: any) => void>>();
    let nextChan = 1;
    const link: any = {
      up: true,
      serial: 1,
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
        if (m?.type === "term.attach") {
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
      phone: true,
      run: link.run,
      toast() {},
      overlay,
      setOverlay(o) {
        Object.assign(overlay, o);
      },
      route: opts.sessionId
        ? { screen: "session", session: opts.sessionId, project: 0 }
        : { screen: "home", session: 0, project: 0 },
      go() {},
      fit: () => null,
      wish() {},
      async unpair() {},
    };
    return { app, store, commands, sentInput };
  };

  try {
    await run({ doc, root, bundle, makeApp });
  } finally {
    bundle.render(null, root as unknown as Element);
    await flush();
    g.document = saved.document;
    g.window = saved.window;
    g.Event = saved.Event;
    g.ResizeObserver = saved.ResizeObserver;
    g.requestAnimationFrame = saved.requestAnimationFrame;
    g.cancelAnimationFrame = saved.cancelAnimationFrame;
  }
}

test("phone Atlas Chat tab renders Show keyboard and key bar, and clicking Show keyboard focuses the terminal field synchronously in the click handler", async () => {
  await withPhoneDom(async ({ doc, root, bundle, makeApp }) => {
    const { app } = makeApp({ atlasOpen: true, homeStatus: "running" });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneHome, {})), root as unknown as Element);
    await flush();

    const atlasPage = root.find((el) => el.hasClass("atlas-page") && el.hasClass("phone"));
    assert.ok(atlasPage, "AtlasPage renders in phone mode");

    const showKb = atlasPage.find((el) => el.localName === "button" && el.hasClass("show-kb"));
    assert.ok(showKb, "Atlas Chat tab on phone must render the Show keyboard button (.show-kb)");
    assert.match(showKb.textContent, /Show keyboard/);

    const keybar = atlasPage.find((el) => el.hasClass("keybar"));
    assert.ok(keybar, "Atlas Chat tab on phone must render the key bar");

    assert.equal(termRecords.length, 1, "one TermPane mounted for Atlas Chat");
    const rec = termRecords[0];
    const lastKb = rec.keyboardCalls[rec.keyboardCalls.length - 1];
    assert.deepEqual(lastKb, { on: true, viaField: true }, "Atlas terminal must enable phone field keyboard input");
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
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneSession, { id: 55 })), root as unknown as Element);
    await flush();

    const atlasPage = root.find((el) => el.hasClass("atlas-page") && el.hasClass("phone"));
    assert.ok(atlasPage, "AtlasPage renders over PhoneSession");

    const atlasShowKb = atlasPage.find((el) => el.localName === "button" && el.hasClass("show-kb"));
    assert.ok(atlasShowKb, "AtlasPage has its own Show keyboard button");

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
      "Atlas terminal has keyboard enabled (inDrawer)",
    );

    atlasShowKb.dispatchEvent(new FakeEvent("click", { bubbles: true, cancelable: true }));
    assert.equal(
      doc.activeElement,
      atlasRec.field?.el as unknown as FakeElement,
      "clicking Atlas Show keyboard focuses Atlas's field, not the session's",
    );
  });
});

test("phone Atlas hides Show keyboard on non-Chat tabs and restores it when returning to Chat", async () => {
  await withPhoneDom(async ({ doc, root, bundle, makeApp }) => {
    const { app } = makeApp({ atlasOpen: true, homeStatus: "running" });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneHome, {})), root as unknown as Element);
    await flush();

    const atlasPage = root.find((el) => el.hasClass("atlas-page") && el.hasClass("phone"));
    assert.ok(atlasPage);

    const tabBtn = (label: string) =>
      atlasPage.find((el) => el.localName === "button" && el.getAttribute("role") === "tab" && el.textContent.startsWith(label));

    const inboxBtn = tabBtn("Inbox");
    const chatBtn = tabBtn("Chat");
    assert.ok(inboxBtn && chatBtn, "Atlas has Chat and Inbox tabs");

    inboxBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(
      atlasPage.find((el) => el.localName === "button" && el.hasClass("show-kb")),
      null,
      "non-Chat Atlas tabs do not show the terminal Show keyboard button",
    );

    chatBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    const showKbAgain = atlasPage.find((el) => el.localName === "button" && el.hasClass("show-kb"));
    assert.ok(showKbAgain, "returning to Chat restores Show keyboard");
    const atlasRec = termRecords.find((r) => r.host && atlasPage.contains(r.host));
    assert.ok(atlasRec?.field);
    showKbAgain.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    assert.equal(doc.activeElement, atlasRec.field.el as unknown as FakeElement);
  });
});

test("phone Atlas shows Start Atlas when not started and Restart bar when exited", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app } = makeApp({ atlasOpen: true, homeStatus: "not_started" });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneHome, {})), root as unknown as Element);
    await flush();

    const atlasPage = root.find((el) => el.hasClass("atlas-page") && el.hasClass("phone"));
    assert.ok(atlasPage);
    assert.equal(atlasPage.find((el) => el.hasClass("show-kb")), null, "not started: no Show keyboard");
    assert.ok(
      atlasPage.find((el) => el.localName === "button" && el.textContent.includes("Start Atlas")),
      "not started: Start Atlas button shown",
    );
  });

  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app } = makeApp({ atlasOpen: true, homeStatus: "exited" });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneHome, {})), root as unknown as Element);
    await flush();

    const atlasPage = root.find((el) => el.hasClass("atlas-page") && el.hasClass("phone"));
    assert.ok(atlasPage);
    assert.ok(atlasPage.find((el) => el.hasClass("exited-bar")), "exited Atlas on phone renders ExitedBar");
    assert.ok(
      atlasPage.find((el) => el.localName === "button" && el.textContent === "Restart"),
      "exited Atlas on phone offers Restart",
    );
    assert.ok(atlasPage.find((el) => el.hasClass("show-kb")), "exited Atlas still uses PhoneTerminal");
  });
});

test("phone Atlas renders crisp short mobile tab labels, Take Back notice, Shift+Tab/Paste keys, and floating Newest button", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app } = makeApp({ atlasOpen: true, homeStatus: "running" });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneHome, {})), root as unknown as Element);
    await flush();

    const atlasPage = root.find((el) => el.hasClass("atlas-page") && el.hasClass("phone"));
    assert.ok(atlasPage);

    const tabs = atlasPage
      .findAll((el) => el.localName === "button" && el.getAttribute("role") === "tab")
      .map((el) => el.textContent);
    assert.deepEqual(tabs, ["Chat", "Inbox", "Skills", "Mods", "Memory", "Safety"]);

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
      const { app, sentInput } = makeApp({ atlasOpen: true, homeStatus: "running" });
      bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneHome, {})), root as unknown as Element);
      await flush();

      const atlasPage = root.find((el) => el.hasClass("atlas-page") && el.hasClass("phone"));
      assert.ok(atlasPage);
      const keyBtn = (label: string) =>
        atlasPage.find((el) => el.localName === "button" && el.hasClass("key") && el.textContent === label);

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
