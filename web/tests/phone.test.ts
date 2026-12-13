// Session view, composer, key bar, Deck inline actions, waiting navigation, and Atlas header helpers (src/app/phone.ts).

import { test } from "node:test";
import assert from "node:assert/strict";
import {
  AT_BOTTOM,
  ATLAS_START,
  atlasButtonLabel,
  atlasHeaderStatus,
  atlasNeedsStart,
  atlasShown,
  atlasTabs,
  COMPOSER_MAX_HEIGHT,
  COMPOSER_MIN_HEIGHT,
  ComposerDrafts,
  ComposerModes,
  composerHeight,
  composeSend,
  confirmPendingCommand,
  covering,
  deckCardAction,
  detectHeaderSwipe,
  exitBar,
  forgetTypingMode,
  hasDeckAttention,
  initialPhoneScreen,
  insertTextAt,
  isAgentTab,
  isComposerSendKey,
  newestButtonLabel,
  nextScrollBackState,
  nextWaitingTarget,
  OLD_TYPING_KEY,
  PanelFolds,
  panelView,
  phoneSessionItems,
  readClipboardForComposer,
  readClipboardForPaste,
  sessionActionItems,
  sessionPanels,
  sessionPendingConfirmation,
  SHIFT_TAB,
  waitingBarKeys,
} from "../src/app/phone.ts";
import { ownFilter } from "../src/app/treefilter.ts";
import { scrollBackOutputLines } from "../src/termtext.ts";
import { sessionView, tabView } from "../src/status.ts";
import {
  REOPEN_TRIES,
  ReopenGuard,
  Store,
  type ActionItem,
  type PendingConfirmation,
  type Tab,
  type WebAttention,
  type WebView,
} from "../src/state.ts";

const tab = (id: number, kind: string, status = "running", extra: Partial<Tab> = {}): Tab => ({
  id,
  machine: 0,
  kind: { [kind]: {} },
  title: "",
  status,
  agent: "idle",
  waiting: false,
  question: false,
  unseen: false,
  ...extra,
});

const mem = (init: Record<string, string>) => {
  const m = new Map(Object.entries(init));
  return { m, get: (k: string) => m.get(k) ?? null, remove: (k: string) => void m.delete(k) };
};

const mkWeb = (over: Partial<WebView> = {}): WebView => ({
  fleet: { waiting: 0, errors: 0, unseen: 0, working: 0 },
  next: 0,
  open: [],
  attention: [],
  deck: [],
  filtered: 0,
  here: { name: "mac", label: "mac" },
  watch: [],
  ...over,
});

test("typing migration: forgetTypingMode clears OLD_TYPING_KEY once, preserves other keys, and handles stuck/throwing storage", () => {
  const s = mem({ [OLD_TYPING_KEY]: "field", "deckhand.termFont": "14" });
  const once = { done: false };
  assert.equal(forgetTypingMode(s, once), true);
  assert.equal(s.m.has(OLD_TYPING_KEY), false);
  assert.equal(s.m.get("deckhand.termFont"), "14");
  assert.equal(forgetTypingMode(s, { done: false }), false, "nothing saved any more");
  s.m.set(OLD_TYPING_KEY, "field");
  assert.equal(forgetTypingMode(s, once), false, "at most once per page load");

  const direct = mem({ [OLD_TYPING_KEY]: "direct" });
  assert.equal(forgetTypingMode(direct, { done: false }), false);
  assert.equal(direct.m.has(OLD_TYPING_KEY), false, "direct key removed either way");

  const stuck = { get: (_k: string) => "field", remove: (_k: string) => {} };
  assert.equal(forgetTypingMode(stuck, { done: false }), false, "unremovable storage never toasts");
  const throwing = {
    get: (_k: string): string | null => { throw new Error("SecurityError"); },
    remove: (_k: string) => { throw new Error("SecurityError"); },
  };
  assert.equal(forgetTypingMode(throwing, { done: false }), false, "throwing storage ignored");
});

test("phoneSessionItems: menu labels and callbacks for shell, agent, and non-terminal tabs", () => {
  const calls: string[] = [];
  const f = (n: string) => () => void calls.push(n);
  const base = { smaller: f("s"), larger: f("l"), copy: f("c"), compose: f("compose"), toggleCompose: f("toggle"), select: f("select"), closeTab: f("ct"), closeSession: f("cs") };

  const shellRaw = phoneSessionItems({ ...base, tab: tab(1, "shell_tab"), terminal: true, composing: false });
  const shellLabels = shellRaw.filter((i) => !i.sep).map((i) => i.label);
  assert.ok(shellLabels.includes("Type in a text box"));
  assert.ok(shellLabels.includes("Select text"));
  assert.ok(!shellLabels.some((l) => /straight into the terminal|text field/.test(l ?? "")), "no mode switch");
  shellRaw.find((i) => i.label === "Type in a text box")!.run!();
  shellRaw.find((i) => i.label === "Select text")!.run!();

  assert.ok(phoneSessionItems({ ...base, tab: tab(1, "shell_tab"), terminal: true, composing: true }).some((i) => i.label === "Terminal keys"));

  const nonTerm = phoneSessionItems({ ...base, tab: tab(2, "changes_tab"), terminal: false });
  assert.ok(!nonTerm.some((i) => i.label === "Type in a text box" || i.label === "Select text"), "terminal-only items omitted");

  const agentComposing = phoneSessionItems({ ...base, tab: tab(3, "pi_tab"), terminal: true, composing: true });
  assert.ok(!agentComposing.some((i) => i.label === "Close this tab"), "pi tab closes with session");
  agentComposing.find((i) => i.label === "Terminal keys")!.run!();

  const agentKeys = phoneSessionItems({ ...base, tab: tab(4, "claude_tab"), terminal: true, composing: false });
  agentKeys.find((i) => i.label === "Message composer")!.run!();

  assert.deepEqual(calls, ["compose", "select", "toggle", "toggle"]);
});

test("composer helpers: composeSend, isComposerSendKey, composerHeight, insertTextAt, isAgentTab, drafts & mode stores", () => {
  const disconnected = { keep: true, error: "Not sent: this tab's terminal is not connected. Your text is still in the box." };
  const sendCases: Array<[string, boolean, boolean | undefined, unknown, string]> = [
    ["fix the tests\nplease", true, undefined, { paste: "fix the tests\nplease", enter: true, close: true }, "one-shot multi-line"],
    ["", true, undefined, { paste: null, enter: true, close: true }, "one-shot empty sends Enter"],
    ["a long message", false, undefined, disconnected, "one-shot detached keeps text"],
    ["", false, undefined, disconnected, "one-shot detached empty keeps box"],
    ["ls -la", true, false, { paste: "ls -la", enter: true, close: true }, "explicit non-persistent"],
    ["", true, false, { paste: null, enter: true, close: true }, "explicit non-persistent empty"],
    ["line 1\nline 2", true, true, { paste: "line 1\nline 2", enter: true, close: false }, "persistent stays open"],
    ["", true, true, { noop: true }, "persistent empty is noop"],
    ["   \n\t ", true, true, { noop: true }, "persistent whitespace is noop"],
    ["", false, true, { noop: true }, "persistent detached empty is noop"],
    ["line 1\nline 2", false, true, disconnected, "persistent detached keeps text"],
  ];
  for (const [text, attached, persist, want, label] of sendCases) {
    assert.deepEqual(composeSend(text, attached, persist), want, label);
  }

  const keyCases: Array<[Parameters<typeof isComposerSendKey>[0], boolean]> = [
    [{ key: "Enter" }, false],
    [{ key: "Enter", metaKey: false, ctrlKey: false }, false],
    [{ key: "Enter", metaKey: true }, true],
    [{ key: "Enter", ctrlKey: true }, true],
    [{ key: "Enter", metaKey: true, isComposing: true }, false],
    [{ key: "a", metaKey: true }, false],
  ];
  for (const [ev, want] of keyCases) assert.equal(isComposerSendKey(ev), want);

  assert.deepEqual(composerHeight(28), { height: COMPOSER_MIN_HEIGHT, overflowY: "hidden" });
  assert.deepEqual(composerHeight(88), { height: 88, overflowY: "hidden" });
  assert.deepEqual(composerHeight(240), { height: COMPOSER_MAX_HEIGHT, overflowY: "auto" });

  assert.deepEqual(insertTextAt("", 0, 0, "/"), { text: "/", cursor: 1 });
  assert.deepEqual(insertTextAt("hello world", 5, 11, " deckhand"), { text: "hello deckhand", cursor: 14 });
  assert.deepEqual(insertTextAt("abc", 1, 1, "/"), { text: "a/bc", cursor: 2 });

  const agentCases: Array<[Tab | null | undefined, boolean]> = [
    [tab(1, "pi_tab"), true],
    [tab(2, "claude_tab"), true],
    [{ ...tab(3, "claude_tab"), kind: { claude_tab: { codex: true } } }, true],
    [tab(4, "agy_tab"), true],
    [tab(5, "copilot_tab"), true],
    [tab(6, "shell_tab"), false],
    [tab(7, "changes_tab"), false],
    [tab(8, "editor_tab"), false],
    [tab(9, "markdown_tab"), false],
    [undefined, false],
    [null, false],
  ];
  for (const [t, want] of agentCases) assert.equal(isAgentTab(t), want);

  // ComposerDrafts & ComposerModes per-tab lifecycle and pruning.
  const drafts = new ComposerDrafts();
  drafts.set(1, "draft one");
  drafts.set(2, "draft two");
  assert.deepEqual([drafts.get(1), drafts.get(2), drafts.get(3), drafts.size], ["draft one", "draft two", "", 2]);
  drafts.clear(1);
  assert.deepEqual([drafts.get(1), drafts.get(2)], ["", "draft two"]);
  drafts.prune(new Set([2]));
  assert.deepEqual([drafts.get(2), drafts.get(3), drafts.size], ["draft two", "", 1]);
  drafts.set(2, "");
  assert.equal(drafts.size, 0, "empty string drops entry");

  const modes = new ComposerModes();
  assert.equal(modes.get(1), undefined);
  modes.set(1, false);
  modes.set(2, true);
  assert.deepEqual([modes.get(1), modes.get(2), modes.size], [false, true, 2]);
  modes.prune(new Set([1]));
  assert.deepEqual([modes.get(1), modes.get(2), modes.size], [false, undefined, 1]);
  modes.clear(1);
  assert.deepEqual([modes.get(1), modes.size], [undefined, 0]);
});

test("exitBar, covering overlays, ReopenGuard cap/reset, and ownFilter", () => {
  assert.equal(exitBar(tab(1, "pi_tab")), null);
  assert.deepEqual(exitBar(tab(1, "pi_tab", "exited", { exit: { known: true, code: 1, signal: 0 } })), { text: "Exited (code 1)", restart: "pi_restart", close: false });
  assert.deepEqual(exitBar(tab(2, "claude_tab", "exited", { exit: { known: true, code: 0, signal: 9 } })), { text: "Exited (signal 9)", restart: "claude_restart", close: true });
  assert.deepEqual(exitBar(tab(3, "shell_tab", "exited")), { text: "Exited", restart: "", close: true });

  const none = { menu: null, sheet: null, bell: false, link: null, copy: null, atlas: false, panels: null, select: null };
  assert.equal(covering(none), false);
  const over: Record<string, unknown> = { menu: { items: [], x: 0, y: 0 }, sheet: { title: "", items: [] }, bell: true, link: "https://x", copy: "t", panels: 3, select: "" };
  for (const [k, v] of Object.entries(over)) {
    assert.equal(covering({ ...none, [k]: v }), true, k);
    assert.equal(covering({ ...none, [k]: v }, true), true, `${k} over Atlas terminal`);
  }
  assert.equal(covering({ ...none, atlas: true }), true, "session under Atlas");
  assert.equal(covering({ ...none, atlas: true }, true), false, "Atlas's own terminal");

  const g1 = new ReopenGuard();
  assert.equal(g1.want("running", true), true);
  g1.live();
  assert.equal(g1.want("exited", true), false);
  assert.equal(g1.want("running", true), true);
  assert.equal(g1.want("running", false), false);
  assert.equal(g1.want(undefined, true), false);

  const g2 = new ReopenGuard();
  let tries = 0;
  for (let i = 0; i < 50; i++) if (g2.want("running", true)) tries++;
  assert.equal(tries, REOPEN_TRIES, "capped: no loop");
  g2.status("exited");
  assert.equal(g2.want("running", true), true, "exited resets cap for next Restart");

  const g3 = new ReopenGuard();
  assert.equal(g3.want("running", true), true);
  g3.status("exited");
  assert.equal(g3.want("running", true), true, "error before bytes does not block next Restart");

  assert.deepEqual(ownFilter(null), { text: "", running: false, waiting: false, pinned: false });
  assert.deepEqual(ownFilter({ filter: { text: "api", running: true, waiting: false, pinned: false } } as any), { text: "api", running: true, waiting: false, pinned: false });
  assert.deepEqual(ownFilter({} as any), { text: "", running: false, waiting: false, pinned: false });
});

test("Atlas chrome, session panels, scroll-back state, and clipboard paste helpers", async () => {
  assert.deepEqual(ATLAS_START, { type: "start_home" });
  for (const [st, want] of [[undefined, true], ["not_started", true], ["running", false], ["exited", false]] as const) {
    assert.equal(atlasNeedsStart(st), want, String(st));
  }
  assert.equal(atlasShown(7, null), true);
  assert.equal(atlasShown(0, { atlas: true } as any), true);
  assert.equal(atlasShown(0, { atlas: false } as any), false);
  assert.equal(atlasShown(0, null), false);

  assert.deepEqual(atlasTabs(true).map(([, l]) => l), ["Chat", "Inbox", "Memory", "Insights", "Activity"]);
  assert.deepEqual(atlasTabs(false).map(([, l]) => l), ["Chat", "Inbox", "Memory", "Insights & Problems", "Activity & Audit"]);
  assert.deepEqual(atlasTabs(true).map(([id]) => id), atlasTabs(false).map(([id]) => id));

  const P = (id: string, title: string, rows: Array<{ text: string; tone?: string; head?: boolean }> = []) => ({
    id, title, rows: rows.map((r) => ({ text: r.text, tone: r.tone ?? "normal", head: !!r.head })),
  });
  const of: Record<number, any[]> = {
    1: [P("todos", "Todos", [{ text: "Todos 1/2", head: true }, { text: "✓ a" }, { text: "○ b" }])],
    2: [P("subagents", "Subagents", [{ text: "explore: running" }]), P("background", "Background", [{ text: "npm test" }])],
    3: [P("todos", "Todos (another tab)")],
  };
  const panels = sessionPanels([tab(1, "pi_tab"), tab(2, "claude_tab"), tab(3, "shell_tab")], (id) => of[id] ?? []);
  assert.deepEqual(panels.map((p) => p.id), ["todos", "subagents", "background"]);
  assert.deepEqual(sessionPanels([], () => []), []);
  const v0 = panelView(panels[0]);
  assert.equal(v0.head, "Todos 1/2");
  assert.deepEqual(v0.rows.map((r) => r.text), ["✓ a", "○ b"]);
  assert.deepEqual(panelView(panels[1]), { head: "Subagents", rows: panels[1].rows });

  const folds = new PanelFolds();
  folds.toggle(1, "todos");
  assert.deepEqual([folds.has(1, "todos"), folds.has(2, "todos")], [true, false]);
  folds.toggle(1, "todos");
  assert.equal(folds.has(1, "todos"), false);

  // Scroll-back state & output line counting.
  let s = AT_BOTTOM;
  assert.equal(nextScrollBackState(s, { kind: "output", lines: 5 }), AT_BOTTOM);
  assert.equal(nextScrollBackState(s, { kind: "scroll", baseY: 50, viewportY: 50, alternate: false }), AT_BOTTOM);
  s = nextScrollBackState(s, { kind: "scroll", baseY: 50, viewportY: 20, alternate: false });
  assert.deepEqual(s, { scrolledUp: true, newOutput: 0 });
  assert.equal(newestButtonLabel(s), "↓ Newest");
  s = nextScrollBackState(s, { kind: "output", lines: 3 });
  assert.deepEqual(s, { scrolledUp: true, newOutput: 3 });
  assert.equal(newestButtonLabel(s), "↓ Newest · 3");
  assert.equal(nextScrollBackState(s, { kind: "output", lines: 0 }), s);
  assert.equal(nextScrollBackState(s, { kind: "output" }), s);
  assert.equal(nextScrollBackState(s, { kind: "scroll", baseY: 53, viewportY: 20, alternate: false }), s);
  s = nextScrollBackState(s, { kind: "output", lines: 120 });
  assert.equal(newestButtonLabel(s), "↓ Newest · 99+");
  assert.deepEqual(nextScrollBackState(s, { kind: "scroll", baseY: 0, viewportY: 0, alternate: true }), AT_BOTTOM);
  assert.deepEqual(nextScrollBackState(s, { kind: "scroll", baseY: 173, viewportY: 173, alternate: false }), AT_BOTTOM);
  assert.deepEqual(nextScrollBackState(s, { kind: "reset" }), AT_BOTTOM);

  for (const [b0, b1, cap, nl, want] of [[100, 100, 5000, 0, 0], [100, 100, 5000, 3, 0], [100, 104, 5000, 4, 4], [5000, 5000, 5000, 0, 0], [5000, 5000, 5000, 2, 2]]) {
    assert.equal(scrollBackOutputLines(b0, b1, cap, nl), want);
  }

  // Shift+Tab and clipboard helpers.
  assert.equal(SHIFT_TAB, "\x1b[Z");
  const deny = async (): Promise<string> => { throw new Error("NotAllowedError"); };
  assert.deepEqual(await readClipboardForPaste({ readText: async () => "hello world", secureContext: true, attached: true, canCompose: true }), { kind: "pasted", text: "hello world" });
  assert.deepEqual(await readClipboardForPaste({ readText: async () => "", secureContext: true, attached: true, canCompose: true }), { kind: "empty", message: "Clipboard is empty." });
  assert.deepEqual(await readClipboardForPaste({ readText: async () => "x", secureContext: true, attached: false, canCompose: true }), { kind: "empty", message: "Terminal is not connected." });
  const insec = await readClipboardForPaste({ readText: null, secureContext: false, attached: true, canCompose: true });
  assert.deepEqual([insec.kind, insec.kind === "fallback" && insec.openCompose], ["fallback", true]);
  const denSess = await readClipboardForPaste({ readText: deny, secureContext: true, attached: true, canCompose: true });
  assert.deepEqual([denSess.kind, denSess.kind === "fallback" && denSess.openCompose], ["fallback", true]);
  const denDraw = await readClipboardForPaste({ readText: deny, secureContext: true, attached: true, canCompose: false });
  assert.equal(denDraw.kind, "fallback");
  if (denDraw.kind === "fallback") {
    assert.equal(denDraw.openCompose, false);
    assert.match(denDraw.message, /Paste/);
  }

  assert.deepEqual(await readClipboardForComposer({ readText: async () => "multi\nline", secureContext: true }), { kind: "pasted", text: "multi\nline" });
  assert.deepEqual(await readClipboardForComposer({ readText: async () => "", secureContext: true }), { kind: "empty", message: "Clipboard is empty." });
  const cInsec = await readClipboardForComposer({ readText: null, secureContext: false });
  assert.deepEqual([cInsec.kind, cInsec.kind === "fallback" && cInsec.openCompose], ["fallback", false]);
  const cDen = await readClipboardForComposer({ readText: deny, secureContext: true });
  assert.equal(cDen.kind, "fallback");
  if (cDen.kind === "fallback") assert.match(cDen.message, /Paste/);
});

test("attention-first initial phone route, waitingBarKeys, nextWaitingTarget, detectHeaderSwipe, and Atlas header status", () => {
  const waitingWeb = mkWeb({ fleet: { waiting: 2, errors: 0, unseen: 0, working: 0 } });
  assert.equal(hasDeckAttention(null), false);
  assert.equal(hasDeckAttention(mkWeb()), false);
  assert.equal(hasDeckAttention(mkWeb({ fleet: { waiting: 1, errors: 0, unseen: 0, working: 0 } })), true);
  assert.equal(hasDeckAttention(mkWeb({ fleet: { waiting: 0, errors: 1, unseen: 0, working: 0 } })), true);
  assert.equal(hasDeckAttention(mkWeb({ deck: [{ session: 2, group: "needs_you", tab: 5 }] })), true);
  assert.equal(hasDeckAttention(mkWeb({ deck: [{ session: 2, group: "working", tab: 5 }] })), false);

  const routeCases: Array<[Parameters<typeof initialPhoneScreen>[0], ReturnType<typeof initialPhoneScreen>, string]> = [
    [{ phone: true, ready: false, web: null, hash: "", currentScreen: "home", alreadyResolved: false }, { resolved: false, nextScreen: null }, "not ready"],
    [{ phone: true, ready: true, web: null, hash: "", currentScreen: "home", alreadyResolved: false }, { resolved: false, nextScreen: null }, "no web yet"],
    [{ phone: true, ready: true, web: waitingWeb, hash: "", currentScreen: "home", alreadyResolved: false }, { resolved: true, nextScreen: "deck" }, "root empty hash"],
    [{ phone: true, ready: true, web: waitingWeb, hash: "#", currentScreen: "home", alreadyResolved: false }, { resolved: true, nextScreen: "deck" }, "root # hash"],
    [{ phone: true, ready: true, web: waitingWeb, hash: "", currentScreen: "home", alreadyResolved: true }, { resolved: true, nextScreen: null }, "already resolved"],
    [{ phone: true, ready: true, web: mkWeb(), hash: "", currentScreen: "home", alreadyResolved: false }, { resolved: true, nextScreen: null }, "no attention"],
    [{ phone: false, ready: true, web: waitingWeb, hash: "", currentScreen: "home", alreadyResolved: false }, { resolved: true, nextScreen: null }, "desktop unchanged"],
    ...["#s/7", "#jobs", "#settings", "#deck"].map(
      (hash): [Parameters<typeof initialPhoneScreen>[0], ReturnType<typeof initialPhoneScreen>, string] => [
        { phone: true, ready: true, web: waitingWeb, hash, currentScreen: "home", alreadyResolved: false },
        { resolved: true, nextScreen: null },
        `deep link ${hash}`,
      ],
    ),
  ];
  for (const [arg, want, label] of routeCases) assert.deepEqual(initialPhoneScreen(arg), want, label);

  // waitingBarKeys: exact order + universal navigation/cancel invariant.
  const keyOrders: Array<[Parameters<typeof waitingBarKeys>[0], string[]]> = [
    ["claude", ["1", "2", "3", "↑", "↓", "Enter", "Esc", "^C", "y", "n"]],
    ["codex", ["1", "2", "3", "↑", "↓", "Enter", "Esc", "^C", "y", "n"]],
    ["pi", ["y", "n", "↑", "↓", "Enter", "Esc", "^C", "1", "2", "3"]],
    ["agy", ["y", "n", "↑", "↓", "Enter", "Esc", "^C", "1", "2", "3"]],
    ["copilot", ["y", "n", "↑", "↓", "Enter", "Esc", "^C", "1", "2", "3"]],
    [null, ["y", "n", "Enter", "^C", "Esc", "↑", "↓", "1", "2", "3"]],
  ];
  for (const [h, wantLabels] of keyOrders) {
    const keys = waitingBarKeys(h);
    assert.deepEqual(keys.map((k) => k.label), wantLabels, String(h));
    assert.ok(keys.some((k) => k.kind === "arrow" && k.dir === "A") && keys.some((k) => k.kind === "arrow" && k.dir === "B"));
    assert.ok(keys.some((k) => k.kind === "ctrl_c") && keys.some((k) => k.kind === "seq" && k.seq === "\r") && keys.some((k) => k.kind === "seq" && k.seq === "\x1b"));
  }

  // nextWaitingTarget: wrap forward/backward, skip current, count others.
  const rows: WebAttention[] = [
    { session: 1, group: "needs_you", tab: 10 },
    { session: 2, group: "needs_you", tab: 20 },
    { session: 3, group: "needs_you", tab: 30 },
    { session: 4, group: "working", tab: 40 },
    { session: 5, group: "idle", tab: 50 },
  ];
  assert.deepEqual(nextWaitingTarget([], 1, 10), { target: null, count: 0 });
  assert.deepEqual(nextWaitingTarget([rows[0]], 1, 10), { target: null, count: 0 });
  assert.deepEqual(nextWaitingTarget([rows[0]], 1, 11), { target: rows[0], count: 1 });
  assert.deepEqual(nextWaitingTarget(rows, 1, 10, 1), { target: rows[1], count: 2 });
  assert.deepEqual(nextWaitingTarget(rows, 3, 30, 1), { target: rows[0], count: 2 });
  assert.deepEqual(nextWaitingTarget(rows, 1, 10, -1), { target: rows[2], count: 2 });
  assert.deepEqual(nextWaitingTarget(rows, 2, 20, -1), { target: rows[0], count: 2 });
  assert.deepEqual(nextWaitingTarget(rows, 4, 40, 1), { target: rows[0], count: 3 });
  assert.deepEqual(nextWaitingTarget(rows, 4, 40, -1), { target: rows[2], count: 3 });

  // detectHeaderSwipe boundary table.
  const swipeCases: Array<[Parameters<typeof detectHeaderSwipe>[0], number, string]> = [
    [{ startX: 200, startY: 20, endX: 152, endY: 25, elapsedMs: 180 }, 1, "left 48px"],
    [{ startX: 60, startY: 20, endX: 120, endY: 22, elapsedMs: 180 }, -1, "right from 60"],
    [{ startX: 60, startY: 20, endX: 10, endY: 22, elapsedMs: 180 }, 1, "left from 60"],
    [{ startX: 12, startY: 20, endX: 100, endY: 20, elapsedMs: 180 }, 0, "left edge 12"],
    [{ startX: 23, startY: 20, endX: 100, endY: 20, elapsedMs: 180 }, 0, "left edge 23"],
    [{ startX: 24, startY: 20, endX: 72, endY: 20, elapsedMs: 180 }, -1, "startX=24 allowed"],
    [{ startX: 200, startY: 20, endX: 153, endY: 20, elapsedMs: 180 }, 0, "47px short"],
    [{ startX: 200, startY: 20, endX: 140, endY: 60, elapsedMs: 180 }, 0, "diagonal 1.5x"],
    [{ startX: 200, startY: 20, endX: 100, endY: 20, elapsedMs: 601 }, 0, ">600ms"],
    [{ startX: 200, startY: 20, endX: 100, endY: 20, elapsedMs: -1 }, 0, "negative elapsed"],
    [{ startX: 200, startY: 20, endX: 100, endY: 20, elapsedMs: 150, multiTouch: true }, 0, "multi-touch"],
  ];
  for (const [ev, want, label] of swipeCases) assert.equal(detectHeaderSwipe(ev), want, label);

  // atlasHeaderStatus & atlasButtonLabel.
  const s = new Store();
  const statusCases: Array<[Partial<Tab>, [string, string, number, string?] | undefined, number, { dot: string; unread: number }, string]> = [
    [{}, undefined, 0, { dot: "none", unread: 0 }, "Atlas"],
    [{ waiting: true }, ["waiting", "waiting", -1, "Approve?"], 3, { dot: "waiting", unread: 3 }, "Atlas, needs you, 3 unread"],
    [{ agent: "error" }, ["error", "error", -1], 0, { dot: "error", unread: 0 }, "Atlas, error"],
    [{ agent: "working" }, undefined, 1, { dot: "working", unread: 1 }, "Atlas, working, 1 unread"],
    [{ unseen: true }, ["unseen", "done", -1], 0, { dot: "unseen", unread: 0 }, "Atlas, finished"],
  ];
  statusCases.forEach(([tabOver, mark, unread, wantSt, wantLabel], idx) => {
    s.applyFull({
      version: idx + 1,
      state: {
        sessions: { home: 100, open_sessions: [{ id: 100, machine: 0, agent: "pi", pi_session_id: "h", project_id: 0, cwd: "/h", active_tab: 500, home: true, title: "Atlas" }] },
        notifications: { agent: { unread } },
        "tabs:100": [tab(500, "pi_tab", "running", tabOver)],
        ...(mark ? { "webst:100": { from: 500, tabs: { "500": mark } } } : {}),
      },
    });
    assert.deepEqual(atlasHeaderStatus(s), wantSt);
    assert.equal(atlasButtonLabel("Atlas", atlasHeaderStatus(s)), wantLabel);
  });
});

test("Deck inline actions: confirmation caller matching, priority ordering, bar filtering, and jump fallback", () => {
  const t1 = tab(10, "pi_tab");
  const t2 = tab(11, "claude_tab");
  const confOwn: PendingConfirmation = { token: "tok-1", summary: "Close running tab?", command: { type: "close_tab", tab_id: 11 }, class: "tab_close", caller: { kind: "panel", tab_id: 11 } };
  const fsConf: PendingConfirmation = { token: "tok-fs", summary: "Move to Trash?", command: { type: "delete_path", session: 5, path: "a.ts" }, class: "fs_delete", caller: { kind: "ui" } };
  const modConf: PendingConfirmation = { token: "tok-mod", summary: "Mod?", command: { type: "close_session", session: 5 }, class: "tab_close", caller: { kind: "mod", mod_id: "helper" } };
  const modTabConf: PendingConfirmation = { token: "tok-mod-tab", summary: "Mod close tab?", command: { type: "close_tab", tab_id: 11 }, class: "tab_close", caller: { kind: "mod", mod_id: "helper" } };
  const badConf: PendingConfirmation = { token: "tok-bad", summary: "Future?", command: null, class: "unknown", caller: { kind: "panel", tab_id: 11 } };

  assert.deepEqual(confirmPendingCommand([confOwn], "tok-1"), { ok: true, command: { type: "close_tab", tab_id: 11, confirm: "tok-1" } });
  assert.deepEqual(confirmPendingCommand([fsConf], "tok-fs"), { ok: true, command: { type: "delete_path", session: 5, path: "a.ts", confirm: "tok-fs" } });
  assert.deepEqual(confirmPendingCommand([confOwn], "gone"), { ok: false, stale: true });
  assert.equal(confirmPendingCommand([badConf], "tok-bad").ok, false);
  assert.equal(sessionPendingConfirmation([modConf, modTabConf, fsConf], new Set([10, 11]), 11), null, "non-tab caller never attaches to card even when command targets tab_id");

  const openItem: ActionItem = { id: "ai-1", rev: 2, title: "Rollout strategy", mode: "single", options: [{ label: "Canary" }, { label: "Full" }, { label: "Skip" }, { label: "Hold" }], status: "open" };
  const pendingItem: ActionItem = { ...openItem, id: "ai-2", status: "answered_pending" };
  const items = sessionActionItems([t1, t2], (id) => (id === 10 ? [pendingItem] : [openItem]), 11);
  assert.deepEqual(items.map((x) => x.item.id), ["ai-1"]);

  const heldBar = { tab: 11, harness: "claude", kind: "held", tone: "waiting", text: "1 held", actions: [{ label: "Send now", command: { type: "claude_held", tab_id: 11, op: "send" } }] };
  const infoBar = { tab: 11, harness: "claude", kind: "claude_reload", tone: "info", text: "Restart available", actions: [{ label: "Restart", command: { type: "claude_restart_changed" } }] };
  const harnessBar = { tab: 0, harness: "claude", kind: "claude_reload", tone: "info", text: "reload", actions: [{ label: "Later", command: { type: "claude_reload_later" } }] };
  const errBar = { tab: 11, harness: "claude", kind: "status", tone: "error", text: "Hooks silent", actions: [{ label: "Show settings", settings: "agents" }] };

  const base = { group: "needs_you" as const, tabs: [t1, t2], targetTab: t2, confirmations: [] as PendingConfirmation[], tabBars: [] as any[], openActionItems: [] as any[], dot: "waiting" as const, phone: true };
  assert.equal(deckCardAction({ ...base, group: "working", confirmations: [confOwn], openActionItems: items, dot: "working" }).kind, "none");
  assert.equal(deckCardAction({ ...base, confirmations: [confOwn], tabBars: [heldBar], openActionItems: items }).kind, "confirmation");

  const actItem = deckCardAction({
    ...base, tabBars: [heldBar], dot: "question",
    openActionItems: [...items, { tabId: 10, item: { id: "ai-3", rev: 1, title: "Second Q", mode: "open", status: "open" } }],
  });
  assert.equal(actItem.kind, "action_item");
  if (actItem.kind === "action_item") {
    assert.deepEqual([actItem.item.id, actItem.more, actItem.previewOptions], ["ai-1", 1, ["Canary", "Full", "Skip"]]);
  }

  const actBar = deckCardAction({ ...base, tabBars: [harnessBar, infoBar, heldBar] });
  assert.equal(actBar.kind, "bar");
  if (actBar.kind === "bar") assert.equal(actBar.bar.kind, "held");

  assert.deepEqual(deckCardAction({ ...base, tabs: [t2], tabBars: [infoBar, errBar] }), { kind: "jump", label: "Reply" });
  assert.deepEqual(deckCardAction({ ...base, tabs: [t1], targetTab: t1 }), { kind: "jump", label: "Reply" });
  assert.deepEqual(deckCardAction({ ...base, tabs: [t1], targetTab: t1, dot: "error" }), { kind: "jump", label: "Open" });
  assert.deepEqual(deckCardAction({ ...base, tabs: [t1], targetTab: t1, phone: false }), { kind: "none" });
});

test("phone DFS: confirmations follow callers across status changes, never the target session", () => {
  const sometimes = { pending: 0, preferred: 0, fallback: 0, foreign: 0, stale: 0, cleared: 0 };
  const ids = [10, 11, 20, 21];
  const tabs = (id: number) => [tab(id * 10, "pi_tab"), tab(id * 10 + 1, "shell_tab")];
  const sessions = [1, 2].map((id) => ({ id, active_tab: id * 10 + 1 }));

  function visit(path: number[]) {
    if (path.length < 4) {
      for (const id of ids) visit([...path, id]);
      return;
    }
    const s = new Store();
    s.applyFull({ version: 1, state: { sessions: { open_sessions: sessions }, "tabs:1": tabs(1), "tabs:2": tabs(2) } });
    const pending = new Map<number, string>();
    for (const [step, caller] of path.entries()) {
      const trace = path.slice(0, step + 1).join(" → ");
      const old = pending.get(caller);
      if (old) pending.delete(caller);
      else pending.set(caller, `request-${step}`);
      const confirmations = [...pending].map(([id, token]) => ({
        caller: { kind: "panel", tab_id: id }, token, command: { type: "close_tab", tab_id: id < 20 ? 21 : 11, session: id < 20 ? 2 : 1 },
      }));
      const owner = caller < 20 ? 1 : 2;
      const waiting = tabs(owner).filter((t) => pending.has(t.id));
      const marks = Object.fromEntries(waiting.map((t) => [t.id, ["waiting", "permission", -1, pending.get(t.id)]]));
      assert.ok(s.applyDelta({
        version: step + 2,
        sections: {
          confirmations: { pending_confirmations: confirmations },
          [`webst:${owner}`]: waiting.length ? { from: waiting[0].id, tabs: marks } : null,
        },
      }));
      if (old) {
        assert.deepEqual(confirmPendingCommand(s.confirmations, old), { ok: false, stale: true }, trace);
        sometimes.stale++;
      }
      for (const session of s.openSessions) {
        const [first, active] = s.tabs(session.id);
        const preferred = pending.get(active.id);
        const fallback = pending.get(first.id);
        const token = preferred ?? fallback;
        const view = sessionView(s, session);
        assert.equal(view.msg, fallback ?? preferred ?? "", trace);
        assert.equal(view.dot, token ? "waiting" : "none", trace);
        for (const t of [first, active]) assert.equal(tabView(s, t).msg, pending.get(t.id) ?? "", trace);
        assert.equal(sessionPendingConfirmation(s.confirmations, new Set([first.id, active.id]), active.id), confirmations.find((c) => c.token === token) ?? null, trace);
        const action = deckCardAction({
          group: "needs_you", tabs: [first, active], targetTab: active,
          confirmations: s.confirmations, tabBars: [], openActionItems: [], dot: view.dot, phone: true,
        });
        if (token) {
          assert.ok(action.kind === "confirmation", trace);
          assert.equal(action.confirmation.token, token, trace);
          assert.deepEqual(confirmPendingCommand(s.confirmations, token), {
            ok: true, command: { type: "close_tab", tab_id: session.id === 1 ? 21 : 11, session: 3 - session.id, confirm: token },
          }, trace);
          sometimes.pending++;
          if (preferred && fallback) sometimes.preferred++;
          if (!preferred) sometimes.fallback++;
        } else {
          assert.deepEqual(action, { kind: "jump", label: "Reply" }, trace);
          if (pending.size) sometimes.foreign++;
          if (!pending.size) sometimes.cleared++;
        }
      }
    }
  }
  visit([]);
  for (const [branch, n] of Object.entries(sometimes)) assert.ok(n, branch);
});
