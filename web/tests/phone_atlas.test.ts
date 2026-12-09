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
  propagationStopped = false;
  target: FakeNode | null = null;
  currentTarget: FakeNode | null = null;
  key?: string;
  button?: number;
  clientX?: number;
  pointerId?: number;
  metaKey?: boolean;
  ctrlKey?: boolean;
  shiftKey?: boolean;
  isComposing?: boolean;
  touches: Array<{ clientX: number; clientY: number }> = [];
  changedTouches: Array<{ clientX: number; clientY: number }> = [];
  constructor(
    type: string,
    init: {
      bubbles?: boolean;
      cancelable?: boolean;
      key?: string;
      button?: number;
      clientX?: number;
      pointerId?: number;
      metaKey?: boolean;
      ctrlKey?: boolean;
      shiftKey?: boolean;
      isComposing?: boolean;
      touches?: Array<{ clientX: number; clientY: number }>;
      changedTouches?: Array<{ clientX: number; clientY: number }>;
    } = {},
  ) {
    this.type = type;
    this.bubbles = !!init.bubbles;
    this.cancelable = init.cancelable ?? true;
    this.key = init.key;
    this.button = init.button;
    this.clientX = init.clientX;
    this.pointerId = init.pointerId;
    this.metaKey = init.metaKey;
    this.ctrlKey = init.ctrlKey;
    this.shiftKey = init.shiftKey;
    this.isComposing = init.isComposing;
    this.touches = init.touches ?? [];
    this.changedTouches = init.changedTouches ?? [];
  }
  preventDefault() {
    if (this.cancelable) this.defaultPrevented = true;
  }
  stopPropagation() {
    this.propagationStopped = true;
  }
}

// node:assert builds a "+ actual - expected" diff of an assertion's failing value even when a message
// is given, inspecting it with customInspect off (util.inspect.custom does not help), and that diff
// costs memory quadratic in the inspected lines: an element whose parent, children and document were
// enumerable dragged the whole fake document in, and one failing assert.equal(element, null) grew a
// test process past 300 GB. So the links between nodes are not enumerable: an element inspects as
// itself only.
function hideLinks(o: object, ...keys: string[]): void {
  for (const k of keys) Object.defineProperty(o, k, { enumerable: false, writable: true, configurable: true, value: (o as any)[k] });
}

class FakeNode {
  nodeType: number;
  parentNode: FakeNode | null = null;
  childNodes: FakeNode[] = [];
  private _data = "";
  constructor(nodeType: number, data = "") {
    this.nodeType = nodeType;
    this._data = data;
    hideLinks(this, "parentNode", "childNodes");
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
  selectionStart = 0;
  selectionEnd = 0;
  scrollTop = 0;
  clientHeight = 600;
  scrollHeight = 44;
  // Preact checks `"on" + event in el` to decide whether to lowercase event names (e.g. onPointerDown -> "pointerdown").
  onclick: unknown = null;
  onauxclick: unknown = null;
  onpointerdown: unknown = null;
  onpointermove: unknown = null;
  onpointerup: unknown = null;
  onpointercancel: unknown = null;
  onpointerleave: unknown = null;
  ondblclick: unknown = null;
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
    hideLinks(this, "ownerDocument", "listeners");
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
    let cur: FakeNode | null = this;
    while (cur) {
      if (cur instanceof FakeElement) {
        ev.currentTarget = cur;
        for (const fn of [...(cur.listeners.get(ev.type) ?? [])]) fn.call(cur, ev);
      }
      if (!ev.bubbles || ev.propagationStopped) break;
      cur = cur.parentNode;
    }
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
  setSelectionRange(start: number, end: number) {
    this.selectionStart = start;
    this.selectionEnd = end;
  }
  scrollIntoView() {}
  getBoundingClientRect() {
    return { left: 0, top: 0, right: 320, bottom: 200, width: 320, height: 200 };
  }
  hasClass(cls: string): boolean {
    return this.className.split(/\s+/).includes(cls);
  }
  closest(sel: string): FakeElement | null {
    const parts = sel.split(",").map((s) => s.trim()).filter(Boolean);
    let cur: FakeNode | null = this;
    while (cur) {
      if (cur instanceof FakeElement) {
        for (const p of parts) {
          if (p.startsWith(".")) {
            const classes = p.slice(1).split(".");
            if (classes.every((c) => cur instanceof FakeElement && cur.hasClass(c))) return cur;
          } else if (p.startsWith("[") && p.endsWith("]")) {
            const m = p.slice(1, -1).match(/^([a-zA-Z0-9_-]+)="([^"]*)"$/);
            if (m && cur.getAttribute(m[1]) === m[2]) return cur;
          } else if (cur.localName === p.toLowerCase()) {
            return cur;
          }
        }
      }
      cur = cur.parentNode;
    }
    return null;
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
  SessionPanes: import("preact").FunctionComponent<{ s: any }>;
  Sidebar: import("preact").FunctionComponent<{ width: number; minWidth?: number; maxWidth?: number; defaultWidth?: number; onResize: (w: number, done: boolean) => void; forceSessions?: boolean }>;
  RightPanels: import("preact").FunctionComponent<{}>;
  ModHintBars: import("preact").FunctionComponent<{}>;
  Main: import("preact").FunctionComponent<{ compact: boolean }>;
  desktopSidebarWidths: (rawLeft: number, rawRight: number, compact: boolean) => { leftWidth: number; rightWidth: number };
  desktopMaxLeftWidth: (viewportW: number, rightOpen: boolean) => number;
  covering: (o: Overlay, atlasOverlayShown: boolean, inDrawer?: boolean) => boolean;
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
          export { SessionPanes } from "./Panes.tsx";
          export { Sidebar } from "./Sidebar.tsx";
          export { RightPanels, ModHintBars } from "./Bars.tsx";
          export { Main, desktopSidebarWidths, desktopMaxLeftWidth } from "./App.tsx";
          export { AppCtx } from "./ctx.ts";
          export { composerDrafts, composerModes, covering } from "./phone.ts";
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
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneHome, {})), root as unknown as Element);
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
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneSession, { id: 55 })), root as unknown as Element);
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
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneHome, {})), root as unknown as Element);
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
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneHome, {})), root as unknown as Element);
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
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneHome, {})), root as unknown as Element);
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
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneHome, {})), root as unknown as Element);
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
    assert.ok(
      root.find((el) => el.localName === "button" && el.getAttribute("aria-label") === "Insert file path"),
      "local session agent tab includes @ File pill",
    );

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

test("phone composer: preserves per-tab drafts across tab switches, Files view, Composer<->Keys toggles, and prunes closed tabs", async () => {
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

    // Open Files view via @ File pill and return via folder button: draft still intact.
    const fileBtn = root.find((el) => el.localName === "button" && el.getAttribute("aria-label") === "Insert file path");
    assert.ok(fileBtn);
    fileBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(findComposer(root), null, "Files view replaces terminal pane");

    const backToTab = root.find((el) => el.localName === "button" && el.getAttribute("aria-label") === "Back to the tab");
    assert.ok(backToTab);
    backToTab.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(findComposer(root)!.value, "pi draft\nline 2", "pi draft survives opening and closing Files");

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

test("PhoneHome consolidates Atlas into the header button with live status dot, unread badge, and no duplicate bar", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app } = makeApp({
      atlasOpen: false,
      homeStatus: "running",
      homeTabOver: { waiting: true },
      homeMark: ["waiting", "waiting", -1, "Need review"],
      agentUnread: 4,
    });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneHome, {})), root as unknown as Element);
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

test("desktop Atlas in SessionPanes: renders pinned view tabs + divider + dynamic tabs, protects pinned tabs from close, and keeps terminals uncovered while homeOpen is true", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const atlasTabs = [
      { id: 1001, machine: 0, kind: { pi_tab: {} }, title: "Chat", pinned: true, pane: 1, status: "running", agent: "idle", waiting: false, question: false, unseen: false, has_term: true },
      { id: 1002, machine: 0, kind: { atlas_view_tab: { view: "inbox" } }, title: "Inbox", pinned: true, pane: 1, status: "running", agent: "unknown", waiting: false, question: false, unseen: false },
      { id: 1003, machine: 0, kind: { atlas_view_tab: { view: "memory" } }, title: "Memory", pinned: true, pane: 1, status: "running", agent: "unknown", waiting: false, question: false, unseen: false },
      { id: 1004, machine: 0, kind: { atlas_view_tab: { view: "insights" } }, title: "Insights & Problems", pinned: true, pane: 1, status: "running", agent: "unknown", waiting: false, question: false, unseen: false },
      { id: 1005, machine: 0, kind: { atlas_view_tab: { view: "mods" } }, title: "Mods", pinned: true, pane: 1, status: "running", agent: "unknown", waiting: false, question: false, unseen: false },
      { id: 1006, machine: 0, kind: { atlas_view_tab: { view: "jobs" } }, title: "Jobs", pinned: true, pane: 1, status: "running", agent: "unknown", waiting: false, question: false, unseen: false },
      { id: 1007, machine: 0, kind: { atlas_view_tab: { view: "history_safety" } }, title: "Activity & Audit", pinned: true, pane: 1, status: "running", agent: "unknown", waiting: false, question: false, unseen: false },
      { id: 1008, machine: 0, kind: { shell_tab: {} }, title: "zsh", pinned: false, pane: 1, status: "running", agent: "unknown", waiting: false, question: false, unseen: false, has_term: true },
    ];
    const atlasSession = {
      id: 100,
      machine: 0,
      agent: "pi",
      pi_session_id: "home-1",
      project_id: 0,
      cwd: "/data/home",
      active_tab: 1001,
      home: true,
      title: "Atlas",
    };
    const { app, store, commands, goCalls } = makeApp({
      atlasOpen: false,
      phone: false,
      extraSections: {
        sessions: { open_sessions: [atlasSession], current_session: 100, home: 100 },
        view: {
          home_open: true,
          atlas_pending: 3,
          layout: { left_open: true, right_open: false, left_width: 300, right_width: 320, left_tab: "sessions", collapsed: [] },
        },
        "tabs:100": atlasTabs,
        "panes:100": {
          panes: [{ id: 1, active: 1001, slot: 0 }],
          nodes: [{ id: 1, leaf: true, pane: 1, dir: "right", ratio: 0.5, a: 0, b: 0, parent: -1 }],
          root: 0,
          focused_pane: 1,
          zoomed_pane: 0,
        },
        jobs: { jobs: [{ id: "daily", name: "Daily Check", schedule: "0 9 * * *", enabled: true }], machine_jobs: [] },
      },
    });
    const renderAtlas = () =>
      bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.SessionPanes, { s: store.session(100)! })), root as unknown as Element);

    renderAtlas();
    await flush();

    // Tab strip renders 7 pinned tabs, 1 divider, 1 dynamic shell tab.
    const tabEls = root.findAll((el) => el.getAttribute("role") === "tab");
    assert.equal(tabEls.length, 8);
    assert.equal(root.findAll((el) => el.hasClass("tab-pin-divider")).length, 1, "vertical divider between pinned and dynamic tabs");

    // Pinned tabs have no close button and ignore middle-click; dynamic shell tab has close button and responds to middle-click.
    for (let i = 0; i < 7; i++) {
      assert.equal(tabEls[i].hasClass("pinned"), true, `tab ${i} is pinned`);
      assert.equal(tabEls[i].find((el) => el.hasClass("tab-close")), null, `pinned tab ${i} has no close button`);
    }
    const inboxBadge = tabEls[1].find((el) => el.hasClass("tab-badge"));
    assert.ok(inboxBadge, "Inbox pinned tab shows pending badge");
    assert.equal(inboxBadge.textContent, "3");

    const shellTabEl = tabEls[7];
    assert.equal(shellTabEl.hasClass("pinned"), false);
    const shellClose = shellTabEl.find((el) => el.hasClass("tab-close"));
    assert.ok(shellClose, "dynamic shell tab shows close button");

    commands.length = 0;
    tabEls[1].dispatchEvent(new FakeEvent("auxclick", { bubbles: true, button: 1 }));
    await flush();
    assert.deepEqual(commands, [], "middle-clicking a pinned tab does not close it");

    shellTabEl.dispatchEvent(new FakeEvent("auxclick", { bubbles: true, button: 1 }));
    await flush();
    assert.deepEqual(commands, [{ type: "close_tab", tab_id: 1008 }], "middle-clicking a dynamic tab closes it");

    // Active Chat terminal on desktop receives keyboard + scroll reports even when store.homeOpen === true!
    assert.equal(termRecords.length, 1);
    assert.deepEqual(termRecords[0].keyboardCalls[termRecords[0].keyboardCalls.length - 1], { on: true, viaField: false });
    assert.equal(termRecords[0].scrollReportsCalls[termRecords[0].scrollReportsCalls.length - 1], true, "desktop Atlas terminal must NOT be covered by homeOpen");

    // Switching to each Atlas management view renders AtlasViewPanel cleanly with no duplicate header;
    // the views moved out of Atlas (mods, jobs: a saved workspace's tabs) say where they live now.
    const expectedChecks: Array<[number, string, RegExp]> = [
      [1002, "inbox", /Inbox/],
      [1003, "memory", /What Atlas knows/],
      [1004, "insights", /Cases.*Model & Role Routing Telemetry.*Curator Inventory.*Rules Hygiene & Weekly Curator/],
      [1005, "mods", /Extensions & Mods configuration now lives in Settings/],
      [1006, "jobs", /Scheduled Jobs live in the Left Sidebar/],
      [1007, "history_safety", /Live Safety Meters & Emergency Controls.*Change Log/],
    ];
    for (const [tabId, view, textRe] of expectedChecks) {
      store.applyDelta({
        version: store.version + 1,
        sections: {
          "panes:100": {
            panes: [{ id: 1, active: tabId, slot: 0 }],
            nodes: [{ id: 1, leaf: true, pane: 1, dir: "right", ratio: 0.5, a: 0, b: 0, parent: -1 }],
            root: 0,
            focused_pane: 1,
            zoomed_pane: 0,
          },
        },
      });
      renderAtlas();
      await flush();
      const viewPane = root.find((el) => el.hasClass("atlas-view-pane"));
      assert.ok(viewPane, `atlas-view-pane rendered for ${view}`);
      assert.equal(viewPane.getAttribute("data-atlas-view"), view);
      assert.equal(root.find((el) => el.hasClass("atlas-page-head")), null, `no duplicate atlas-page-head inside desktop pane for ${view}`);
      assert.match(viewPane.textContent, textRe, `expected content for ${view}`);
      if (view === "mods" || view === "jobs") {
        const go = viewPane.find((el) => el.localName === "button" && el.hasClass("primary"))!;
        commands.length = 0;
        goCalls.length = 0;
        go.dispatchEvent(new FakeEvent("click", { bubbles: true }));
        await flush();
        if (view === "mods") assert.deepEqual(goCalls, [{ screen: "settings" }], "Mods goes to Settings (at Extensions & Mods: atlas_web.test.ts)");
        else assert.deepEqual(commands.slice(0, 2), [{ type: "set_left_tab", tab: "jobs" }, { type: "set_layout", left_open: true }], "Jobs opens the left Jobs tab");
      }
    }

    // Activity & Audit (the last view shown): Undo since… is at the Mac (the core refuses a
    // browser's ledger_undo since_ts), so there is no window button and no confirmation.
    const pane = () => root.find((el) => el.hasClass("atlas-view-pane"))!;
    const button = (label: string) => pane().find((el) => el.localName === "button" && el.textContent === label);
    assert.equal(button("Last 24h"), null);
    assert.match(pane().textContent, /is done in Deckhand on your Mac/);
    // the ledger's kind filter asks the core for that kind
    commands.length = 0;
    button("skill")!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.ok(commands.some((c: any) => c.type === "ledger_list" && c.kind === "skill"), "kind filter");
    commands.length = 0;
    button("rules & prompts")!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.ok(commands.some((c: any) => c.type === "ledger_list" && c.kind === "prompt"), "a rule is recorded as a prompt");
  });
});

// The pinned Harness Health banner and Receipts (atlas/Pinned.tsx) over Atlas on every surface: the
// desktop's Atlas session (App.tsx Main) and a phone's session screen showing an Atlas view tab.
const PINNED_OVERVIEW = {
  harness_health: { paused: true, model: "p/m", auth_paused_model: "p/m", kind: "auth", reason: "Atlas paused (p/m): auth error", consecutive_failures: 1, since_ts: 0 },
  receipts: { window_days: 14, verified_count: 1, items: [{ case_id: "c1", title: "MCP launch errors", counter_query: "", baseline_hits: 12, baseline_uses: 20, post_hits: 0, post_uses: 18, verified_ts: 1, summary: "" }] },
  verifying: [],
};
const answerOverview = (link: any) => {
  const run = link.run;
  link.run = async (cmd: any) => (cmd.type === "atlas_overview" ? (await run(cmd), { ok: true, data: PINNED_OVERVIEW }) : run(cmd));
};

test("Pinned strip: the desktop's Atlas session has it over its panes (and another session has none)", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const atlasTabs = [
      { id: 1002, machine: 0, kind: { atlas_view_tab: { view: "memory" } }, title: "Memory", pinned: true, pane: 1, status: "running", agent: "unknown", waiting: false, question: false, unseen: false },
    ];
    const { app, store } = makeApp({
      atlasOpen: false,
      phone: false,
      sessionId: 501,
      extraSections: {
        sessions: {
          home: 100,
          current_session: 100,
          open_sessions: [
            { id: 100, machine: 0, agent: "pi", pi_session_id: "h", project_id: 0, cwd: "/h", active_tab: 1002, home: true, title: "Atlas" },
            { id: 501, machine: 0, agent: "pi", pi_session_id: "s501", project_id: 1, cwd: "/a", active_tab: 5010, title: "Work" },
          ],
        },
        "tabs:100": atlasTabs,
        "tabs:501": [{ id: 5010, machine: 0, kind: { atlas_view_tab: { view: "memory" } }, title: "Memory", status: "running", agent: "unknown", waiting: false, question: false, unseen: false }],
        view: { home_open: true, layout: { left_open: false, right_open: false, left_width: 300, right_width: 320, left_tab: "sessions", collapsed: [] } },
      },
    });
    answerOverview(app.link);
    app.compact = false;
    const render = () => bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.Main, { compact: false })), root as unknown as Element);
    render();
    await flush();
    await flush();
    const home = root.find((el) => el.hasClass("atlas-home"))!;
    assert.ok(home, "the Atlas session is wrapped");
    const kids = home.childNodes.filter((n: any) => n.nodeType === 1) as any[];
    assert.ok(kids[0].hasClass("atlas-pinned"), "the strip first");
    assert.ok(kids[1].find((el: any) => el.hasClass("atlas-view-pane")), "then the panes");
    assert.match(kids[0].textContent, /Atlas paused · Auth expired on p\/mauth error/);
    assert.match(kids[0].textContent, /Receipts \(last 14d\): 1 fix verified/);

    // another session: no strip
    store.applyDelta({ version: store.version + 1, sections: { sessions: { ...store.sections.get("sessions"), current_session: 501 } } } as any);
    render();
    await flush();
    assert.equal(root.find((el) => el.hasClass("atlas-pinned")), null);
    assert.equal(root.find((el) => el.hasClass("atlas-home")), null);
  });
});

test("Pinned strip: a phone has it on the Atlas session's screen, as the desktop does (never on another session's Atlas view tab), and mounts one with the drawer open", async () => {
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
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.PhoneSession, { id: 100 })), root as unknown as Element);
    await flush();
    await flush();
    const strips = pinned(root);
    assert.equal(strips.length, 1, "one strip, not the session's and the drawer's");
    assert.ok(strips[0].parentNode.hasClass("atlas-page"), "the drawer's");
    assert.equal(commands.filter((c: any) => c.type === "atlas_overview").length, 1);
  });
});

test("desktop Sidebar clears project highlight when Atlas is active and keeps Atlas open when clicking Files tab", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const atlasSession = {
      id: 100,
      machine: 0,
      agent: "pi",
      pi_session_id: "home-1",
      project_id: 0,
      cwd: "/data/home",
      active_tab: 1001,
      home: true,
      title: "Atlas",
    };
    const { app, commands } = makeApp({
      atlasOpen: false,
      phone: false,
      extraSections: {
        projects: {
          projects: [{ id: 1, machine: 0, group: "projects", name: "alpha", cwd: "/alpha", label: "alpha" }],
          selected_project: 1,
        },
        sessions: { open_sessions: [atlasSession], current_session: 100, home: 100 },
        view: {
          home_open: true,
          layout: { left_open: true, right_open: false, left_width: 300, right_width: 320, left_tab: "sessions", collapsed: [] },
        },
        web: { atlas: true, atlas_files_dir: "/data/atlas", open: [], watch: [], deck: [], fleet: { waiting: 0, errors: 0, unseen: 0, working: 0 } },
        webtree: ["1"],
        "webp:1": { id: 1, name: "alpha", path: "/alpha", pin: -1, hidden: false },
      },
    });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.Sidebar, { width: 300, onResize: () => {} })), root as unknown as Element);
    await flush();

    const atlasBtn = root.find((el) => el.hasClass("atlas-sidebar-btn"));
    assert.ok(atlasBtn);
    assert.equal(atlasBtn.hasClass("active"), true, "AtlasSidebarButton is highlighted when Atlas is active");

    const projRow = root.find((el) => el.hasClass("project-row"));
    assert.ok(projRow);
    assert.equal(projRow.hasClass("current"), false, "project row has no .current highlight while Atlas is active");
    const projTitle = projRow.find((el) => el.hasClass("title"));
    assert.ok(projTitle);
    assert.equal(projTitle.hasClass("bold"), false, "project row title is not bold while Atlas is active");

    // Clicking Files tab switches left_tab without sending set_home{open: false}.
    const filesTabBtn = root.find((el) => el.localName === "button" && el.textContent === "Files");
    assert.ok(filesTabBtn);
    commands.length = 0;
    filesTabBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.deepEqual(commands, [{ type: "set_left_tab", tab: "files" }]);
  });
});

test("Desktop RightPanels prioritizes open Action Items above panels and wraps mod panel tables", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    const { app, commands } = makeApp({
      atlasOpen: false,
      phone: false,
      sessionId: 401,
      extraSections: {
        sessions: {
          home: 100,
          current_session: 401,
          open_sessions: [
            { id: 100, machine: 0, agent: "pi", pi_session_id: "h", project_id: 0, cwd: "/h", active_tab: 99, home: true, title: "Atlas" },
            { id: 401, machine: 0, agent: "pi", pi_session_id: "s401", project_id: 1, cwd: "/a", active_tab: 4010, title: "Deploy" },
          ],
        },
        "tabs:401": [{ id: 4010, machine: 0, kind: { pi_tab: {} }, title: "pi", status: "running", agent: "idle", waiting: false, question: true, unseen: false }],
        "action_items:4010": [
          {
            id: "ai-desktop-1",
            rev: 1,
            title: "Approve migration window",
            context: "Requires 30s read-only pause.",
            mode: "single",
            options: [{ label: "Tonight" }, { label: "Weekend" }],
            default_plan: "Weekend",
            status: "open",
          },
        ],
        "panels:4010": [{ id: "todos", title: "Todos", rows: [{ id: "r1", text: "Run smoke checks" }] }],
        mods: {
          mod_panels: [
            {
              mod_id: "metrics",
              session_id: 401,
              panel_id: "tbl",
              kind: "table",
              title: "Latency",
              columns: ["Endpoint", "p99"],
              rows: [["/api/run", "42ms"]],
            },
            {
              mod_id: "metrics",
              session_id: 401,
              panel_id: "md",
              kind: "markdown",
              title: "Summary",
              markdown: "All green",
            },
            {
              mod_id: "metrics",
              session_id: 401,
              panel_id: "btns",
              kind: "buttons",
              title: "Controls",
              buttons: [{ action_id: "refresh", label: "Refresh", tone: "accent" }],
            },
          ],
          mod_bars: [
            {
              mod_id: "metrics",
              session_id: 401,
              bar_id: "hint",
              text: "Canary active",
              tone: "waiting",
              action_id: "inspect",
            },
          ],
        },
      },
    });

    bundle.render(
      bundle.h(
        bundle.AppCtx.Provider,
        { value: app },
        bundle.h("div", {}, bundle.h(bundle.ModHintBars, {}), bundle.h(bundle.RightPanels, {})),
      ),
      root as unknown as Element,
    );
    await flush();

    // RightPanels renders Action Items first, before regular panels and mod panels, and omits empty state.
    const sections = root.findAll((el) => el.localName === "section" && el.hasClass("panel"));
    assert.ok(sections.length >= 3);
    assert.equal(sections[0].hasClass("action-items-panel"), true, "Action items panel is prioritized first");
    assert.match(sections[0].textContent, /Action items \(1\)/);
    assert.match(sections[0].textContent, /Approve migration window/);
    assert.match(sections[0].textContent, /Requires 30s read-only pause/);
    assert.match(sections[0].textContent, /Default: Weekend/);
    assert.match(sections[0].textContent, /Answer in Deckhand on your Mac/);
    assert.deepEqual(
      sections[0].findAll((el) => el.hasClass("card-opt-chip")).map((el) => el.textContent),
      ["Tonight", "Weekend"],
    );
    assert.equal(root.find((el) => el.hasClass("empty")), null, "empty notice hidden when panels/actions exist");

    // Mod table is wrapped in a scroll container (.mod-panel-table-wrap) and mod bar action runs.
    const wrap = root.find((el) => el.hasClass("mod-panel-table-wrap"));
    assert.ok(wrap && wrap.find((el) => el.hasClass("mod-panel-table")));
    assert.ok(root.find((el) => el.hasClass("mod-panel-md")));
    const modRunBtn = root.find((el) => el.hasClass("pill-btn"));
    assert.ok(modRunBtn);
    commands.length = 0;
    modRunBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.deepEqual(commands, [{ type: "mod.action", mod_id: "metrics", action_id: "inspect" }]);

    // Compact/tablet sidebar clamping keeps centre >= 521px even at 761px viewport.
    assert.deepEqual(bundle.desktopSidebarWidths(360, 340, true), { leftWidth: 240, rightWidth: 300 });
    assert.deepEqual(bundle.desktopSidebarWidths(220, 280, true), { leftWidth: 220, rightWidth: 280 });
    assert.deepEqual(bundle.desktopSidebarWidths(360, 340, false), { leftWidth: 360, rightWidth: 340 });
    assert.equal(bundle.desktopMaxLeftWidth(1200, true), 440);
    assert.equal(bundle.desktopMaxLeftWidth(1200, false), 560);
    assert.equal(bundle.desktopMaxLeftWidth(900, true), 240);
  });
});

test("Sidebar Divider: clicking without dragging never emits set_layout, and desktop drag respects viewport cap", async () => {
  await withPhoneDom(async ({ root, bundle, makeApp }) => {
    (globalThis as any).window.innerWidth = 1120; // with right_open=true -> maxLeftW = 1120 - 760 = 360
    const { app, commands } = makeApp({
      atlasOpen: false,
      phone: false,
      sessionId: 501,
      extraSections: {
        sessions: {
          home: 100,
          current_session: 501,
          open_sessions: [
            { id: 100, machine: 0, agent: "pi", pi_session_id: "h", project_id: 0, cwd: "/h", active_tab: 99, home: true, title: "Atlas" },
            { id: 501, machine: 0, agent: "pi", pi_session_id: "s501", project_id: 1, cwd: "/a", active_tab: 5010, title: "Work" },
          ],
        },
        "tabs:501": [{ id: 5010, machine: 0, kind: { pi_tab: {} }, title: "pi", status: "running", agent: "idle", waiting: false, question: false, unseen: false }],
        view: {
          home_open: false,
          layout: { left_open: true, right_open: true, left_width: 480, right_width: 320, left_tab: "sessions", collapsed: [] },
        },
      },
    });
    app.compact = false;
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.Main, { compact: false })), root as unknown as Element);
    await flush();

    const divider = root.find((el) => el.hasClass("col-divider"))!;
    assert.ok(divider);

    // Click without dragging must NOT emit set_layout.
    commands.length = 0;
    divider.dispatchEvent(new FakeEvent("pointerdown", { bubbles: true, clientX: 360, pointerId: 1 }));
    divider.dispatchEvent(new FakeEvent("pointerup", { bubbles: true, clientX: 360, pointerId: 1 }));
    await flush();
    assert.deepEqual(commands, [], "clicking divider without dragging emits no set_layout");

    // Dragging beyond viewport cap clamps 1:1 to desktopMaxLeftWidth(1120, true) = 360.
    divider.dispatchEvent(new FakeEvent("pointerdown", { bubbles: true, clientX: 360, pointerId: 2 }));
    divider.dispatchEvent(new FakeEvent("pointermove", { bubbles: true, clientX: 520, pointerId: 2 }));
    divider.dispatchEvent(new FakeEvent("pointerup", { bubbles: true, clientX: 520, pointerId: 2 }));
    await flush();
    assert.deepEqual(commands, [{ type: "set_layout", left_width: 360 }]);
  });
});

test("Compact mode (761-1080px): sidebar resize and right-panel overlay/scrim/Escape stay strictly browser-local and cover terminal", async () => {
  await withPhoneDom(async ({ doc, root, bundle, makeApp }) => {
    (globalThis as any).window.innerWidth = 900;
    const { app, commands } = makeApp({
      atlasOpen: false,
      phone: false,
      sessionId: 601,
      extraSections: {
        sessions: {
          home: 100,
          current_session: 601,
          open_sessions: [
            { id: 100, machine: 0, agent: "pi", pi_session_id: "h", project_id: 0, cwd: "/h", active_tab: 99, home: true, title: "Atlas" },
            { id: 601, machine: 0, agent: "pi", pi_session_id: "s601", project_id: 1, cwd: "/a", active_tab: 6010, title: "Tablet" },
          ],
        },
        "tabs:601": [{ id: 6010, machine: 0, kind: { pi_tab: {} }, title: "pi", status: "running", agent: "idle", waiting: false, question: false, unseen: false }],
        view: {
          home_open: false,
          // Even if the Mac has right_open=true, compact mode must NOT auto-open the overlay.
          layout: { left_open: true, right_open: true, left_width: 340, right_width: 320, left_tab: "sessions", collapsed: [] },
        },
      },
    });
    app.compact = true;
    const rerender = () =>
      bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.Main, { compact: true })), root as unknown as Element);
    app.setOverlay = (o) => {
      app.overlay = { ...app.overlay, ...o };
      rerender();
    };
    rerender();
    await flush();

    // Mac's shared layout.right_open=true does not auto-open the overlay on compact viewports.
    assert.equal(root.find((el) => el.hasClass("right")), null, "right overlay starts closed in compact mode");
    assert.equal(bundle.covering(app.overlay, false), false);

    // Dragging the sidebar divider in compact mode clamps locally to [200, 280] and never sends set_layout.
    commands.length = 0;
    const divider = root.find((el) => el.hasClass("col-divider"))!;
    divider.dispatchEvent(new FakeEvent("pointerdown", { bubbles: true, clientX: 240, pointerId: 1 }));
    divider.dispatchEvent(new FakeEvent("pointermove", { bubbles: true, clientX: 330, pointerId: 1 }));
    divider.dispatchEvent(new FakeEvent("pointerup", { bubbles: true, clientX: 330, pointerId: 1 }));
    await flush();
    assert.deepEqual(commands, [], "compact sidebar drag never sends set_layout");
    const winEl = root.find((el) => el.hasClass("window"))!;
    assert.equal(winEl.style["--left-w"], "280px", "compact sidebar width clamped locally to 280px");

    // TopBar's right-panels toggle opens the overlay locally without sending set_layout.
    const toggleBtn = root.find((el) => el.localName === "button" && (el.getAttribute("aria-label") ?? "").startsWith("Right panels"))!;
    assert.ok(toggleBtn);
    toggleBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.deepEqual(commands, [], "opening compact right overlay never sends set_layout");
    assert.ok(root.find((el) => el.hasClass("right")), "right overlay rendered");
    assert.ok(root.find((el) => el.hasClass("right-scrim")), "right scrim rendered");
    assert.equal(bundle.covering(app.overlay, false), true, "covering() returns true while compact right overlay is open");

    // Terminal receives setCovered(true) (and blurs) without re-running setKeyboard.
    const termRec = termRecords[termRecords.length - 1];
    assert.ok(termRec);
    const kbCountBeforeClose = termRec.keyboardCalls.length;
    assert.equal(termRec.coveredCalls[termRec.coveredCalls.length - 1], true, "terminal setCovered(true) called while covered");

    // Pressing Escape inside #sidebar-filter must NOT close compactPanels (bubble-phase target guard).
    const filterInput = root.find((el) => el.getAttribute("id") === "sidebar-filter")!;
    assert.ok(filterInput, "left sidebar #sidebar-filter exists");
    filterInput.focus();
    const escInInput = new FakeEvent("keydown", { bubbles: true, cancelable: true, key: "Escape" });
    escInInput.target = filterInput;
    (globalThis as any).window.dispatchEvent(escInInput);
    await flush();
    assert.ok(root.find((el) => el.hasClass("right")), "Escape inside #sidebar-filter does not close compactPanels");
    assert.equal(bundle.covering(app.overlay, false), true);

    // Clicking .right-scrim closes locally without sending set_layout and WITHOUT stealing focus from filterInput.
    const scrim = root.find((el) => el.hasClass("right-scrim"))!;
    scrim.dispatchEvent(new FakeEvent("mousedown", { bubbles: true }));
    await flush();
    assert.deepEqual(commands, [], "closing via right-scrim never sends set_layout");
    assert.equal(root.find((el) => el.hasClass("right")), null, "right overlay closed by scrim");
    assert.equal(bundle.covering(app.overlay, false), false);
    assert.equal(termRec.coveredCalls[termRec.coveredCalls.length - 1], false, "terminal setCovered(false) called on uncover");
    assert.equal(termRec.keyboardCalls.length, kbCountBeforeClose, "uncovering must NOT re-call setKeyboard / steal focus");
    assert.equal(doc.activeElement, filterInput, "closing overlay does not steal focus away from sidebar input");

    // Re-open, then press Escape on a non-editable target -> closes locally without sending set_layout.
    toggleBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.ok(root.find((el) => el.hasClass("right")));
    const esc = new FakeEvent("keydown", { bubbles: true, cancelable: true, key: "Escape" });
    esc.target = doc.body;
    (globalThis as any).window.dispatchEvent(esc);
    await flush();
    assert.equal(esc.defaultPrevented, true, "Escape handled by compact overlay shortcut");
    assert.deepEqual(commands, [], "closing via Escape never sends set_layout");
    assert.equal(root.find((el) => el.hasClass("right")), null, "right overlay closed by Escape");
    assert.equal(bundle.covering(app.overlay, false), false);
    assert.equal(termRec.coveredCalls[termRec.coveredCalls.length - 1], false, "terminal setCovered(false) restored after Escape");
  });
});
