// The one fake DOM for Preact component tests: elements, text, attributes and bubbling events,
// enough for Preact to render into and for a test to click, type and read what is drawn. Not a
// test file itself (node --test runs tests/*.test.ts).

import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { build, type Plugin } from "esbuild";
import { Store } from "../src/state.ts";
import { NO_OVERLAY, type App } from "../src/app/ctx.ts";

const here = dirname(fileURLToPath(import.meta.url));
const appDir = join(here, "..", "src", "app");

export class FakeEvent {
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

export class FakeNode {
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
  get parentElement(): FakeNode | null {
    return this.parentNode && this.parentNode.nodeType === 1 ? this.parentNode : null;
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
  // the DOM's append / replaceChildren (ui/dom.ts builds the pair screen with them)
  append(...nodes: FakeNode[]) {
    for (const n of nodes) this.appendChild(n);
  }
  replaceChildren(...nodes: FakeNode[]) {
    for (const c of this.childNodes) c.parentNode = null;
    this.childNodes = [];
    this.append(...nodes);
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

export class FakeElement extends FakeNode {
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
  scrollLeft = 0;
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
  ondragstart: unknown = null;
  ondragend: unknown = null;
  ondragover: unknown = null;
  ondragleave: unknown = null;
  ondrop: unknown = null;
  onmousedown: unknown = null;
  onkeydown: unknown = null;
  oninput: unknown = null;
  onbeforeinput: unknown = null;
  onsubmit: unknown = null;
  onchange: unknown = null;
  oncontextmenu: unknown = null;
  onscroll: unknown = null;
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
  setPointerCapture() {}
  scrollTo() {}
  getBoundingClientRect() {
    return { left: 0, top: 0, right: 320, bottom: 200, width: 320, height: 200 };
  }
  getClientRects() {
    return [this.getBoundingClientRect()];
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
  querySelectorAll(sel: string): FakeElement[] {
    return this.findAll((el) => el.closest(sel) === el);
  }
  querySelector(sel: string): FakeElement | null {
    if (sel.startsWith(".")) {
      const classes = sel.slice(1).split(".");
      return this.find((el) => classes.every((c) => el.hasClass(c)));
    }
    return this.find((el) => el.localName === sel.toLowerCase());
  }
  // every element with the class; the first one; a button by its exact text
  all(cls: string): FakeElement[] {
    return this.findAll((el) => el.hasClass(cls));
  }
  one(cls: string): FakeElement | null {
    return this.all(cls)[0] ?? null;
  }
  button(text: string): FakeElement | null {
    return this.find((el) => el.localName === "button" && el.textContent.trim() === text);
  }
  click() {
    if (!this.disabled) this.dispatchEvent(new FakeEvent("click", { bubbles: true }));
  }
  // types text into a field (Preact's onInput reads the target's value)
  typeIn(text: string) {
    this.value = text;
    this.dispatchEvent(new FakeEvent("input", { bubbles: true }));
  }
}

export class FakeDocument extends FakeNode {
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
  dispatchEvent(ev: FakeEvent): boolean {
    for (const fn of [...(this.listeners.get(ev.type) ?? [])]) fn(ev);
    return !ev.defaultPrevented;
  }
  getSelection() {
    return { toString: () => "" };
  }
}

// Cross a task boundary so renders, effects and resolved mock replies drain as microtasks.
export function flush() {
  return new Promise<void>((resolve) => setImmediate(resolve));
}
export const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

// The app's components bundled once (esbuild, Preact's automatic JSX), as the page's own build does.
export interface Bundle {
  h: typeof import("preact").h;
  render: typeof import("preact").render;
  options: typeof import("preact").options;
  AppCtx: any;
  [name: string]: any;
}
const bundles = new Map<string, Promise<Bundle>>();
// xterm.js needs a real DOM: a test that mounts a terminal gives term.ts's stand-in (a module
// exporting createTerm); by default none may
const NO_TERM = `export function createTerm() { throw new Error("no terminal in this test"); }`;
const stubTerm = (contents: string): Plugin => ({
  name: "stub-term",
  setup(b) {
    b.onResolve({ filter: /^\.\.\/term\.ts$/ }, () => ({ path: "virtual:term", namespace: "test" }));
    b.onLoad({ filter: /^virtual:term$/, namespace: "test" }, () => ({ contents, loader: "js" }));
  },
});
export function loadBundle(exports: string, term = NO_TERM): Promise<Bundle> {
  const key = exports + "\u0000" + term;
  let b = bundles.get(key);
  if (!b) {
    b = (async () => {
      const res = await build({
        stdin: { contents: `export { h, render, options } from "preact";\nexport { AppCtx } from "./ctx.ts";\n${exports}`, resolveDir: appDir, loader: "ts" },
        bundle: true,
        loader: { ".svg": "dataurl" },
        write: false,
        format: "esm",
        jsx: "automatic",
        jsxImportSource: "preact",
        plugins: [stubTerm(term)],
      });
      const url = `data:text/javascript;base64,${Buffer.from(res.outputFiles[0].text).toString("base64")}`;
      const bundle = (await import(url)) as Bundle;
      // No paint in the fake DOM: don't race Preact's fallback frame timer and nested effect timer.
      bundle.options.requestAnimationFrame = queueMicrotask;
      return bundle;
    })();
    bundles.set(key, b);
  }
  return b;
}

// Runs a test with a document, a window (its key listeners kept: press sends a key to them) and
// local storage in place, and puts the real ones back after.
export async function withDom(bundle: Bundle, run: (ctx: { root: FakeElement; storage: Map<string, string>; press: (key: string, target?: FakeElement) => FakeEvent; click: (target: FakeElement) => FakeEvent }) => Promise<void>) {
  const g = globalThis as any;
  const saved = { document: g.document, window: g.window, localStorage: g.localStorage, Event: g.Event, ResizeObserver: g.ResizeObserver, getComputedStyle: g.getComputedStyle };
  const doc = new FakeDocument();
  const root = doc.createElement("div");
  doc.body.appendChild(root);
  const storage = new Map<string, string>();
  const intervals: any[] = [];
  const keys = new Set<(e: any) => void>();
  const clicks = new Set<(e: any) => void>();
  g.document = doc;
  g.Event = FakeEvent;
  g.localStorage = {
    getItem: (k: string) => storage.get(k) ?? null,
    setItem: (k: string, v: string) => void storage.set(k, String(v)),
    removeItem: (k: string) => void storage.delete(k),
  };
  g.ResizeObserver = class {
    observe() {}
    disconnect() {}
  };
  // every element unpadded, in a row (elided text reads these)
  g.getComputedStyle = () => ({ paddingLeft: "0", paddingRight: "0", fontWeight: "400", fontSize: "13px", fontFamily: "system-ui", flexDirection: "row", alignItems: "normal" });
  g.window = {
    setTimeout,
    clearTimeout,
    setInterval: (fn: () => void, ms: number) => {
      const id = setInterval(fn, ms);
      intervals.push(id);
      return id;
    },
    clearInterval: (id: any) => clearInterval(id),
    addEventListener: (type: string, fn: (e: any) => void, capture?: boolean) => void (type === "keydown" ? keys.add(fn) : type === "click" && capture && clicks.add(fn)),
    removeEventListener: (type: string, fn: (e: any) => void) => void (type === "keydown" ? keys.delete(fn) : type === "click" && clicks.delete(fn)),
    innerWidth: 1280,
    // no media query matches (a desktop's fine pointer, wider than a phone)
    matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }),
  };
  // a key reaching the window's (bubble) listeners, from the element that has the keyboard
  const press = (key: string, target?: FakeElement) => {
    const e = new FakeEvent("keydown", { key });
    e.target = target ?? null;
    for (const fn of [...keys]) fn(e);
    return e;
  };
  // Window capture precedes the button's own click handler.
  const click = (target: FakeElement) => {
    const e = new FakeEvent("click", { bubbles: true, button: 0 });
    e.target = target;
    for (const fn of [...clicks]) fn(e);
    if (!e.propagationStopped) target.dispatchEvent(e);
    return e;
  };
  try {
    await run({ root, storage, press, click });
  } finally {
    bundle.render(null, root as unknown as Element);
    await flush();
    for (const id of intervals) clearInterval(id);
    g.document = saved.document;
    g.window = saved.window;
    g.localStorage = saved.localStorage;
    g.Event = saved.Event;
    g.ResizeObserver = saved.ResizeObserver;
    g.getComputedStyle = saved.getComputedStyle;
  }
}

// An app over a replica holding these sections: its commands recorded, answered by onRun (ok by
// default); setOverlay changes what a re-render reads.
export function makeApp(opts: { phone?: boolean; sections?: Record<string, any>; onRun?: (cmd: any) => any } = {}) {
  const store = new Store();
  store.applyFull({ version: 1, state: { projects: { projects: [{ id: 1, machine: 0, group: "projects", name: "app", cwd: "/Users/me/code/app", label: "~/code/app" }] }, sessions: { open_sessions: [], current_session: 0, home: 0 }, ...(opts.sections ?? {}) } });
  const commands: any[] = [];
  const toasts: string[] = [];
  const run = async (cmd: any) => {
    commands.push(cmd);
    return (await opts.onRun?.(cmd)) ?? { ok: true, data: {} };
  };
  const link: any = { up: true, serial: 1, store, run, status: { kind: "up" } };
  const app: App = {
    link,
    store,
    phone: !!opts.phone,
    run,
    toast: (t: string) => void toasts.push(t),
    overlay: { ...NO_OVERLAY },
    setOverlay(o) {
      Object.assign(app.overlay, o);
    },
    fit: () => null,
    async unpair() {
      return true;
    },
  };
  return { app, store, commands, toasts };
}
