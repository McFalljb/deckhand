// Phone reading mode tests: pure helpers (reading.ts) and fake-DOM Preact component tests
// for ChangesView (Diff reading mode) and FileTab / CodeView (Code reading mode).

import { test } from "node:test";
import assert from "node:assert/strict";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";
import { Store } from "../src/state.ts";
import type { App, Overlay } from "../src/app/ctx.ts";
import {
  clampCodeFont,
  CODE_FONT_DEFAULT,
  CODE_FONT_KEY,
  CODE_FONT_MAX,
  CODE_FONT_MIN,
  codeLineHeight,
  defaultDiffWrap,
  detectDiffSwipe,
  joinCheckoutPath,
  loadCodeFont,
  pinchCodeFont,
  saveCodeFont,
  stagedLabel,
} from "../src/app/reading.ts";

const here = dirname(fileURLToPath(import.meta.url));
const appDir = join(here, "..", "src", "app");

// ---- pure helper tests ----

test("reading: default diff wrap is on for phones and off for desktop", () => {
  assert.equal(defaultDiffWrap(true), true);
  assert.equal(defaultDiffWrap(false), false);
});

test("reading: diff swipe direction, axis ratio, duration, selection, and horizontal scroll guards", () => {
  const base = {
    startX: 200,
    startY: 200,
    endX: 110,
    endY: 205,
    elapsedMs: 180,
    wrapped: true,
    startScrollLeft: 0,
    endScrollLeft: 0,
    maxScrollLeft: 0,
    hasSelection: false,
  };
  assert.equal(detectDiffSwipe(base), 1, "swipe left steps to next file");
  assert.equal(detectDiffSwipe({ ...base, endX: 290 }), -1, "swipe right steps to previous file");
  assert.equal(detectDiffSwipe({ ...base, endX: 160 }), 0, "short drag ignored");
  assert.equal(detectDiffSwipe({ ...base, endY: 280 }), 0, "mostly vertical drag ignored");
  assert.equal(detectDiffSwipe({ ...base, elapsedMs: 750 }), 0, "slow drag ignored");
  assert.equal(detectDiffSwipe({ ...base, hasSelection: true }), 0, "active text selection never swipes");

  // Unwrapped with horizontal overflow: mid-scroll or scrolled gestures never switch files.
  const unwrapped = { ...base, wrapped: false, maxScrollLeft: 320 };
  assert.equal(detectDiffSwipe({ ...unwrapped, startScrollLeft: 100, endScrollLeft: 100 }), 0, "mid-horizontal-scroll blocked");
  assert.equal(detectDiffSwipe({ ...unwrapped, startScrollLeft: 100, endScrollLeft: 100, endX: 290 }), 0, "mid-horizontal-scroll right blocked");
  assert.equal(detectDiffSwipe({ ...unwrapped, startScrollLeft: 0, endScrollLeft: 40 }), 0, "actual horizontal scroll blocked");
  assert.equal(detectDiffSwipe({ ...unwrapped, startScrollLeft: 0, endScrollLeft: 0 }), 0, "swipe left from left edge when room to scroll right");
  assert.equal(detectDiffSwipe({ ...unwrapped, startScrollLeft: 320, endScrollLeft: 320 }), 1, "swipe left at right edge without scrolling");
  assert.equal(detectDiffSwipe({ ...unwrapped, startScrollLeft: 0, endScrollLeft: 0, endX: 290 }), -1, "swipe right at left edge without scrolling");

  // Unwrapped diff that fits horizontally (no horizontal scroll available) allows swiping freely.
  assert.equal(detectDiffSwipe({ ...base, wrapped: false, maxScrollLeft: 0 }), 1);
  assert.equal(detectDiffSwipe({ ...base, wrapped: false, maxScrollLeft: 0, endX: 290 }), -1);
});

test("reading: code font clamping, persistence, line height, and two-finger pinch scaling", () => {
  assert.equal(clampCodeFont(Number.NaN), CODE_FONT_DEFAULT);
  assert.equal(clampCodeFont(6), CODE_FONT_MIN);
  assert.equal(clampCodeFont(30), CODE_FONT_MAX);
  assert.equal(clampCodeFont(14.6), 15);
  assert.equal(codeLineHeight(13), 19);

  const mem = new Map<string, string>();
  const store = {
    get: (k: string) => mem.get(k) ?? null,
    set: (k: string, v: string) => void mem.set(k, v),
  };
  assert.equal(loadCodeFont(store), CODE_FONT_DEFAULT);
  assert.equal(saveCodeFont(17, store), 17);
  assert.equal(mem.get(CODE_FONT_KEY), "17");
  assert.equal(loadCodeFont(store), 17);
  assert.equal(saveCodeFont(40, store), CODE_FONT_MAX);
  assert.equal(loadCodeFont(store), CODE_FONT_MAX);
  mem.set(CODE_FONT_KEY, "bad");
  assert.equal(loadCodeFont(store), CODE_FONT_DEFAULT);

  assert.equal(pinchCodeFont(13, 100, 150), 20);
  assert.equal(pinchCodeFont(13, 100, 300), CODE_FONT_MAX);
  assert.equal(pinchCodeFont(13, 100, 40), CODE_FONT_MIN);
  assert.equal(pinchCodeFont(13, 5, 100), null, "startDist < 10 ignored");
});

test("reading: stagedLabel and joinCheckoutPath", () => {
  assert.equal(stagedLabel("all"), "Staged");
  assert.equal(stagedLabel("partly"), "Partly");
  assert.equal(stagedLabel("none"), "Unstaged");
  assert.equal(stagedLabel(undefined), "Unstaged");
  assert.equal(joinCheckoutPath("/repo/app/", "src/main.ts"), "/repo/app/src/main.ts");
  assert.equal(joinCheckoutPath("/repo/app", "/abs/file.ts"), "/abs/file.ts");
});

// ---- minimal fake DOM for Preact component tests ----

class FakeEvent {
  type: string;
  bubbles: boolean;
  cancelable: boolean;
  defaultPrevented = false;
  target: FakeNode | null = null;
  currentTarget: FakeNode | null = null;
  touches: Array<{ identifier: number; clientX: number; clientY: number }> = [];
  changedTouches: Array<{ identifier: number; clientX: number; clientY: number }> = [];
  constructor(
    type: string,
    init: {
      bubbles?: boolean;
      cancelable?: boolean;
      touches?: Array<{ identifier?: number; clientX: number; clientY: number }>;
      changedTouches?: Array<{ identifier?: number; clientX: number; clientY: number }>;
    } = {},
  ) {
    this.type = type;
    this.bubbles = !!init.bubbles;
    this.cancelable = init.cancelable ?? true;
    this.touches = (init.touches ?? []).map((t, i) => ({ identifier: t.identifier ?? i, clientX: t.clientX, clientY: t.clientY }));
    this.changedTouches = (init.changedTouches ?? []).map((t, i) => ({ identifier: t.identifier ?? i, clientX: t.clientX, clientY: t.clientY }));
  }
  preventDefault() {
    if (this.cancelable) this.defaultPrevented = true;
  }
  stopPropagation() {}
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
  disabled = false;
  scrollTop = 0;
  scrollLeft = 0;
  scrollWidth = 320;
  clientWidth = 320;
  clientHeight = 600;
  onclick: unknown = null;
  onmousedown: unknown = null;
  onkeydown: unknown = null;
  oninput: unknown = null;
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
    ev.currentTarget = this;
    for (const fn of [...(this.listeners.get(ev.type) ?? [])]) fn.call(this, ev);
    return !ev.defaultPrevented;
  }
  focus() {
    this.ownerDocument.activeElement = this;
  }
  blur() {
    if (this.ownerDocument.activeElement === this) this.ownerDocument.activeElement = null;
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
}

class FakeDocument extends FakeNode {
  activeElement: FakeElement | null = null;
  visibilityState = "visible";
  documentElement: FakeElement;
  body: FakeElement;
  selectionText = "";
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
  getSelection() {
    return { toString: () => this.selectionText };
  }
  addEventListener() {}
  removeEventListener() {}
}

interface LoadedReadingBundle {
  h: typeof import("preact").h;
  render: typeof import("preact").render;
  ChangesView: import("preact").FunctionComponent<{ s: any; tab: any; phone?: boolean }>;
  FileTab: import("preact").FunctionComponent<{ s: any; tab: any; path: string; markdown: boolean }>;
  AppCtx: any;
  wishes: Map<string, unknown>;
}

let bundlePromise: Promise<LoadedReadingBundle> | null = null;

async function loadReadingBundle(): Promise<LoadedReadingBundle> {
  if (bundlePromise) return bundlePromise;
  bundlePromise = (async () => {
    const res = await build({
      stdin: {
        contents: `
          export { h, render } from "preact";
          export { ChangesView } from "./Changes.tsx";
          export { FileTab } from "./Files.tsx";
          export { AppCtx, wishes } from "./ctx.ts";
        `,
        resolveDir: appDir,
        loader: "ts",
      },
      bundle: true,
      write: false,
      format: "esm",
      jsx: "automatic",
      jsxImportSource: "preact",
    });
    const code = res.outputFiles[0].text;
    const url = `data:text/javascript;base64,${Buffer.from(code).toString("base64")}`;
    return (await import(url)) as LoadedReadingBundle;
  })();
  return bundlePromise;
}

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
  for (let i = 0; i < 4; i++) await new Promise((r) => setTimeout(r, 10));
}

async function withReadingDom(
  run: (ctx: {
    doc: FakeDocument;
    root: FakeElement;
    storage: Map<string, string>;
    bundle: LoadedReadingBundle;
  }) => Promise<void>,
) {
  const g = globalThis as any;
  const saved = {
    document: g.document,
    window: g.window,
    localStorage: g.localStorage,
    Event: g.Event,
    ResizeObserver: g.ResizeObserver,
  };
  const doc = new FakeDocument();
  const root = doc.createElement("div");
  doc.body.appendChild(root);
  const storage = new Map<string, string>();
  const intervals: any[] = [];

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
  g.window = {
    setTimeout,
    clearTimeout,
    setInterval: (fn: () => void, ms: number) => {
      const id = setInterval(fn, ms);
      intervals.push(id);
      return id;
    },
    clearInterval: (id: any) => clearInterval(id),
    addEventListener() {},
    removeEventListener() {},
  };

  const bundle = await loadReadingBundle();
  bundle.wishes.clear();
  try {
    await run({ doc, root, storage, bundle });
  } finally {
    bundle.render(null, root as unknown as Element);
    await flush();
    for (const id of intervals) clearInterval(id);
    g.document = saved.document;
    g.window = saved.window;
    g.localStorage = saved.localStorage;
    g.Event = saved.Event;
    g.ResizeObserver = saved.ResizeObserver;
  }
}

function makeTestApp(opts: {
  phone: boolean;
  sections?: Record<string, any>;
  onRun?: (cmd: any) => Promise<{ ok: boolean; data?: any; error?: string }> | { ok: boolean; data?: any; error?: string };
}) {
  const store = new Store();
  const session = { id: 10, machine: 0, agent: "pi" as const, pi_session_id: "s1", project_id: 1, cwd: "/repo/app", active_tab: 20, title: "Work" };
  const changesTab = { id: 20, machine: 0, kind: { changes_tab: { root: "/repo/app" } }, title: "Changes", status: "running", agent: "idle", waiting: false, question: false, unseen: false };
  const fileTab = { id: 21, machine: 0, kind: { editor_tab: { path: "/repo/app/src/app.ts", view: "file" } }, title: "app.ts", status: "running", agent: "idle", waiting: false, question: false, unseen: false };
  const piTab = { id: 19, machine: 0, kind: { pi_tab: {} }, title: "pi", status: "running", agent: "idle", waiting: false, question: false, unseen: false };

  store.applyFull({
    version: 1,
    state: {
      projects: { projects: [{ id: 1, machine: 0, group: "projects", name: "app", cwd: "/repo/app", label: "~/app" }] },
      sessions: { open_sessions: [session], current_session: 10, home: 0 },
      "tabs:10": [piTab, changesTab, fileTab],
      ...(opts.sections ?? {}),
    },
  });

  const commands: any[] = [];
  const toasts: string[] = [];
  const link: any = {
    up: true,
    serial: 1,
    store,
    run: async (cmd: any) => {
      commands.push(cmd);
      if (opts.onRun) return await opts.onRun(cmd);
      return { ok: true, data: {} };
    },
  };
  const overlay: Overlay = { ...NO_OVERLAY };
  const app: App = {
    link,
    store,
    phone: opts.phone,
    run: link.run,
    toast: (t: string) => void toasts.push(t),
    overlay,
    setOverlay(o) {
      Object.assign(overlay, o);
    },
    route: { screen: "session", session: 10, project: 0 },
    go() {},
    fit: () => null,
    wish() {},
    async unpair() {},
  };
  return { app, store, session, changesTab, fileTab, commands, toasts };
}

// ---- ChangesView tests (desktop vs phone) ----

test("ChangesView: desktop keeps unwrapped diff and inline file list; phone defaults to wrapped diff with file-picker sheet, prev/next, swipe, and 44px action bar", async () => {
  const sampleFiles = [
    { path: "src/first.ts", status: "M", scope: "uncommitted", staged: "none", added: 10, removed: 2 },
    { path: "src/second.ts", status: "M", scope: "uncommitted", staged: "all", added: 4, removed: 1 },
    { path: "src/third.ts", status: "A", scope: "uncommitted", staged: "partly", added: 8, removed: 0 },
  ];
  const makeSections = (selIdx: number) => {
    const sel = sampleFiles[selIdx];
    return {
      "webchg:20": {
        list: { root: "/repo/app", loading: false, branch: "feat/mobile", default_branch: "main", ahead: 1, files: sampleFiles },
        sel: { path: sel.path, scope: sel.scope, status: sel.status },
        busy: "",
        notice: "",
        notice_err: false,
      },
      "webdiff:20": {
        path: sel.path,
        text: "@@ -1,2 +1,2 @@\n-const oldLongLine = 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa';\n+const newLongLine = 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb';\n",
        lines: 3,
        shown: 3,
        cut: false,
        loading: false,
        msg: "",
      },
    };
  };

  // 1. Desktop keeps unwrapped diff and inline file list.
  await withReadingDom(async ({ root, bundle }) => {
    const { app, session, changesTab } = makeTestApp({ phone: false, sections: makeSections(0) });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.ChangesView, { s: session, tab: changesTab })), root as unknown as Element);
    await flush();

    assert.ok(root.find((el) => el.hasClass("ch-list")), "desktop renders inline changed-files list");
    assert.equal(root.find((el) => el.hasClass("ch-phone-bar")), null, "desktop does not render phone header bar");
    const diffPre = root.find((el) => el.hasClass("diff-text"));
    assert.ok(diffPre, "desktop renders diff-text");
    assert.equal(diffPre.hasClass("wrapped"), false, "desktop diff is unwrapped by default");
  });

  // 2. Phone reading mode: wrapped by default, Wrap toggle, file-picker sheet, prev/next, swipe, Stage/Unstage/Discard/Open.
  await withReadingDom(async ({ root, bundle }) => {
    const { app, session, changesTab, commands } = makeTestApp({ phone: true, sections: makeSections(0) });
    const rerender = () =>
      bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.ChangesView, { s: session, tab: changesTab })), root as unknown as Element);
    rerender();
    await flush();

    assert.equal(root.find((el) => el.hasClass("ch-list")), null, "phone does not permanently render inline file list");
    const picker = root.find((el) => el.hasClass("ch-phone-picker"));
    assert.ok(picker, "phone renders compact file-picker header");
    assert.match(picker.textContent, /first\.ts/);
    assert.match(picker.textContent, /\(1\/3\)/);

    // Wrapped by default on phone.
    let diffPre = root.find((el) => el.hasClass("diff-text"));
    assert.ok(diffPre?.hasClass("wrapped"), "phone diff is wrapped by default");
    const wrapBtn = root.find((el) => el.localName === "button" && el.textContent === "Wrap");
    assert.ok(wrapBtn);
    assert.equal(wrapBtn.getAttribute("aria-pressed"), "true");

    // Toggle Wrap off -> unwrapped.
    wrapBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    diffPre = root.find((el) => el.hasClass("diff-text"));
    assert.equal(diffPre?.hasClass("wrapped"), false, "Wrap toggle unwraps diff");
    assert.equal(wrapBtn.getAttribute("aria-pressed"), "false");

    // Unwrapped + mid-horizontal-scroll: swipe left must NOT step files.
    const diffBox = root.find((el) => el.hasClass("ch-diff"))!;
    diffBox.scrollWidth = 900;
    diffBox.clientWidth = 320;
    diffBox.scrollLeft = 100;
    diffBox.dispatchEvent(new FakeEvent("touchstart", { touches: [{ clientX: 250, clientY: 150 }] }));
    diffBox.dispatchEvent(new FakeEvent("touchend", { changedTouches: [{ clientX: 120, clientY: 150 }] }));
    await flush();
    assert.equal(commands.length, 0, "unwrapped mid-horizontal-scroll swipe must not step files");

    // Toggle Wrap back ON -> swipe left steps to next file.
    wrapBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(root.find((el) => el.hasClass("diff-text"))?.hasClass("wrapped"), true);
    diffBox.dispatchEvent(new FakeEvent("touchstart", { touches: [{ clientX: 250, clientY: 150 }] }));
    diffBox.dispatchEvent(new FakeEvent("touchend", { changedTouches: [{ clientX: 120, clientY: 155 }] }));
    await flush();
    assert.deepEqual(commands[commands.length - 1], {
      type: "changes_select",
      tab_id: 20,
      path: "src/second.ts",
      scope: "uncommitted",
      status: "M",
    });

    // Next button (›) steps to next file.
    commands.length = 0;
    const nextBtn = root.find((el) => el.localName === "button" && el.getAttribute("aria-label") === "Next file");
    assert.ok(nextBtn);
    nextBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.deepEqual(commands[0], {
      type: "changes_select",
      tab_id: 20,
      path: "src/second.ts",
      scope: "uncommitted",
      status: "M",
    });

    // Open collapsible file-picker bottom sheet, inspect status/staged indicators, pick 3rd file.
    commands.length = 0;
    picker.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    const sheet = root.find((el) => el.hasClass("ch-phone-sheet"));
    assert.ok(sheet, "tapping picker opens changed-files bottom sheet");
    const sheetRows = sheet.findAll((el) => el.hasClass("ch-row"));
    assert.equal(sheetRows.length, 3, "sheet lists all 3 changed files");
    assert.match(sheetRows[0].textContent, /Unstaged/);
    assert.match(sheetRows[1].textContent, /Staged/);
    assert.match(sheetRows[2].textContent, /Partly/);

    sheetRows[2].dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(root.find((el) => el.hasClass("ch-phone-sheet")), null, "selecting a file closes sheet");
    assert.deepEqual(commands[0], {
      type: "changes_select",
      tab_id: 20,
      path: "src/third.ts",
      scope: "uncommitted",
      status: "A",
    });

    // Collapsible Commit row toggles open and closed.
    assert.equal(root.find((el) => el.hasClass("ch-commit")), null, "commit row hidden by default on phone");
    const commitToggle = root.find((el) => el.localName === "button" && el.textContent === "Commit")!;
    commitToggle.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.ok(root.find((el) => el.hasClass("ch-commit")), "Commit toggle reveals commit row");
    commitToggle.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(root.find((el) => el.hasClass("ch-commit")), null, "Commit toggle hides commit row");

    // Bottom action bar: Stage, Discard (with confirmation), and Open on file 0 (unstaged).
    commands.length = 0;
    const actionBar = root.find((el) => el.hasClass("ch-phone-actions"))!;
    assert.ok(actionBar);
    const stageBtn = actionBar.find((el) => el.localName === "button" && el.textContent === "Stage")!;
    stageBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.deepEqual(commands[0], { type: "changes_stage", tab_id: 20, path: "src/first.ts", status: "M" });

    // Discard asks for confirmation first; Cancel aborts without sending changes_discard.
    commands.length = 0;
    const discardBtn = actionBar.find((el) => el.localName === "button" && el.textContent === "Discard")!;
    discardBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(commands.length, 0, "first Discard tap never sends changes_discard");
    const cancelBtn = root.find((el) => el.localName === "button" && el.textContent === "Cancel")!;
    cancelBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(commands.length, 0, "Cancel aborts discard");

    // Discard -> Confirm discard sends changes_discard.
    root.find((el) => el.localName === "button" && el.textContent === "Discard")!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    root.find((el) => el.localName === "button" && el.textContent === "Confirm discard")!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.deepEqual(commands[0], { type: "changes_discard", tab_id: 20, path: "src/first.ts", status: "M" });

    // Open opens the file in the session via show_file.
    commands.length = 0;
    root.find((el) => el.localName === "button" && el.textContent === "Open")!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.deepEqual(commands[0], { type: "show_file", path: "/repo/app/src/first.ts", session: 10 });

    // Switch store to file 1 (staged: "all") -> Unstage button triggers changes_unstage and swipe right goes to previous file.
    commands.length = 0;
    app.store.applyDelta({ version: 2, sections: makeSections(1) });
    rerender();
    await flush();
    const unstageBtn = root.find((el) => el.localName === "button" && el.textContent === "Unstage")!;
    assert.ok(unstageBtn, "staged file shows Unstage button");
    unstageBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.deepEqual(commands[0], { type: "changes_unstage", tab_id: 20, path: "src/second.ts", status: "M" });

    commands.length = 0;
    const diffBox2 = root.find((el) => el.hasClass("ch-diff"))!;
    diffBox2.dispatchEvent(new FakeEvent("touchstart", { touches: [{ clientX: 80, clientY: 150 }] }));
    diffBox2.dispatchEvent(new FakeEvent("touchend", { changedTouches: [{ clientX: 220, clientY: 150 }] }));
    await flush();
    assert.deepEqual(commands[0], {
      type: "changes_select",
      tab_id: 20,
      path: "src/first.ts",
      scope: "uncommitted",
      status: "M",
    });
  });
});

// ---- FileTab / Code reading mode tests (desktop vs phone) ----

test("FileTab: desktop mounts CodeEdit textarea immediately; phone defaults to read-only CodeView with wrap, font controls, pinch, Edit toggle, and dirty guard", async () => {
  const filePath = "/repo/app/src/app.ts";
  const initialText = "export function greet(name: string) {\n  return `hello ${name}`;\n}\n";

  // 1. Desktop mounts editable CodeEdit directly.
  await withReadingDom(async ({ root, bundle }) => {
    const { app, session, fileTab } = makeTestApp({
      phone: false,
      onRun: (cmd) => {
        if (cmd.type === "file_read") {
          return { ok: true, data: { path: filePath, text: initialText, size: initialText.length, mtime: 1, hash: "h1", markdown: false } };
        }
        return { ok: true, data: {} };
      },
    });
    bundle.render(
      bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.FileTab, { s: session, tab: fileTab, path: filePath, markdown: false })),
      root as unknown as Element,
    );
    await flush();

    assert.ok(root.find((el) => el.localName === "textarea"), "desktop mounts textarea editor immediately");
    assert.equal(root.find((el) => el.hasClass("code-view")), null, "desktop does not mount read-only CodeView");
  });

  // 2. Phone defaults to read-only CodeView (no textarea), supports Wrap, A-/A+, pinch, Edit/Done, and dirty guard.
  await withReadingDom(async ({ root, storage, bundle }) => {
    let savedText = initialText;
    let hashN = 1;
    const { app, session, fileTab, commands } = makeTestApp({
      phone: true,
      onRun: (cmd) => {
        if (cmd.type === "file_read") {
          return { ok: true, data: { path: filePath, text: savedText, size: savedText.length, mtime: hashN, hash: "h" + hashN, markdown: false } };
        }
        if (cmd.type === "file_save") {
          savedText = cmd.text;
          hashN++;
          return { ok: true, data: { path: filePath, size: savedText.length, mtime: hashN, hash: "h" + hashN, markdown: false } };
        }
        return { ok: true, data: {} };
      },
    });
    bundle.render(
      bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.FileTab, { s: session, tab: fileTab, path: filePath, markdown: false })),
      root as unknown as Element,
    );
    await flush();

    // Read-only by default: zero textareas, CodeView wrapped at 13px.
    assert.equal(root.find((el) => el.localName === "textarea"), null, "phone code file must NOT mount a textarea by default");
    const codeView = root.find((el) => el.hasClass("code-view"))!;
    assert.ok(codeView, "phone mounts read-only CodeView");
    assert.equal(codeView.hasClass("wrapped"), true, "phone CodeView wraps lines by default");
    assert.equal(codeView.getAttribute("data-font-size"), "13");

    // Wrap toggle flips .wrapped on CodeView.
    const wrapBtn = root.find((el) => el.localName === "button" && el.textContent === "Wrap")!;
    assert.equal(wrapBtn.getAttribute("aria-pressed"), "true");
    wrapBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(codeView.hasClass("wrapped"), false);
    wrapBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(codeView.hasClass("wrapped"), true);

    // Font size A+ / A- buttons persist to localStorage and clamp.
    const largerBtn = root.find((el) => el.localName === "button" && el.getAttribute("aria-label") === "Larger text")!;
    const smallerBtn = root.find((el) => el.localName === "button" && el.getAttribute("aria-label") === "Smaller text")!;
    largerBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(codeView.getAttribute("data-font-size"), "14");
    assert.equal(storage.get(CODE_FONT_KEY), "14");

    smallerBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(codeView.getAttribute("data-font-size"), "13");
    assert.equal(storage.get(CODE_FONT_KEY), "13");

    // Two-finger pinch on CodeView scales font size, clamps to 10..22, and prevents default browser zoom.
    codeView.dispatchEvent(new FakeEvent("touchstart", { touches: [{ identifier: 1, clientX: 100, clientY: 100 }, { identifier: 2, clientX: 200, clientY: 100 }] }));
    const moveEv = new FakeEvent("touchmove", { cancelable: true, touches: [{ identifier: 1, clientX: 50, clientY: 100 }, { identifier: 2, clientX: 250, clientY: 100 }] });
    codeView.dispatchEvent(moveEv);
    await flush();
    assert.equal(moveEv.defaultPrevented, true, "pinch touchmove prevents browser page zoom");
    assert.equal(codeView.getAttribute("data-font-size"), String(CODE_FONT_MAX), "2x pinch clamps at CODE_FONT_MAX (22)");
    assert.equal(storage.get(CODE_FONT_KEY), String(CODE_FONT_MAX));
    codeView.dispatchEvent(new FakeEvent("touchend", { touches: [] }));

    // Tap Edit -> mounts CodeEdit textarea.
    const editBtn = root.find((el) => el.localName === "button" && el.textContent === "Edit")!;
    editBtn.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.ok(root.find((el) => el.localName === "textarea"), "tapping Edit mounts editable textarea");
    assert.equal(root.find((el) => el.hasClass("code-view")), null, "CodeView unmounts while editing");

    // Tap Done when clean -> returns immediately to read-only CodeView.
    root.find((el) => el.localName === "button" && el.textContent === "Done")!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(root.find((el) => el.localName === "textarea"), null, "Done while clean returns to read-only");
    assert.ok(root.find((el) => el.hasClass("code-view")));

    // Tap Edit, make a dirty edit, tap Done -> guarded (never silently discarded!).
    root.find((el) => el.localName === "button" && el.textContent === "Edit")!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    const ta = root.find((el) => el.localName === "textarea")!;
    ta.value = initialText + "// edited on phone\n";
    ta.dispatchEvent(new FakeEvent("input", { bubbles: true }));
    await flush();

    root.find((el) => el.localName === "button" && el.textContent === "Done")!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.ok(root.find((el) => el.hasClass("file-dirty-guard")), "Done while dirty shows unsaved-changes guard");
    assert.ok(root.find((el) => el.localName === "textarea"), "editor stays mounted until user decides");

    // Keep editing dismisses the guard and keeps dirty text intact.
    root.find((el) => el.localName === "button" && el.textContent === "Keep editing")!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(root.find((el) => el.hasClass("file-dirty-guard")), null);
    assert.equal(root.find((el) => el.localName === "textarea")?.value, initialText + "// edited on phone\n");

    // Done -> Save & Done sends file_save and returns cleanly to read-only CodeView.
    commands.length = 0;
    root.find((el) => el.localName === "button" && el.textContent === "Done")!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    root.find((el) => el.localName === "button" && el.textContent === "Save & Done")!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(commands.some((c) => c.type === "file_save" && c.text === initialText + "// edited on phone\n"), true);
    assert.equal(root.find((el) => el.localName === "textarea"), null, "Save & Done returns to read-only CodeView");
    assert.match(root.find((el) => el.hasClass("code-view"))!.textContent, /edited on phone/);

    // Edit -> dirty -> Done -> Discard drops draft and returns to read-only with saved text.
    root.find((el) => el.localName === "button" && el.textContent === "Edit")!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    const ta2 = root.find((el) => el.localName === "textarea")!;
    ta2.value = "// discarded draft\n";
    ta2.dispatchEvent(new FakeEvent("input", { bubbles: true }));
    await flush();
    root.find((el) => el.localName === "button" && el.textContent === "Done")!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    root.find((el) => el.localName === "button" && el.textContent === "Discard")!.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    await flush();
    assert.equal(root.find((el) => el.localName === "textarea"), null, "Discard returns to read-only CodeView");
    assert.doesNotMatch(root.find((el) => el.hasClass("code-view"))!.textContent, /discarded draft/);
  });
});
