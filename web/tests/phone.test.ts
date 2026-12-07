// The phone's choices (src/app/phone.ts): typing straight in by default (the text box a one-time
// compose, never a saved mode), the exit bar, desktop-only palette entries, Insert path.

import { test } from "node:test";
import assert from "node:assert/strict";
import {
  atlasButtonLabel,
  atlasHeaderStatus,
  COMPOSER_MAX_HEIGHT,
  COMPOSER_MIN_HEIGHT,
  ComposerDrafts,
  ComposerModes,
  composerHeight,
  composeSend,
  confirmPendingCommand,
  deckCardAction,
  detectHeaderSwipe,
  exitBar,
  forgetTypingMode,
  hasDeckAttention,
  initialPhoneScreen,
  insertPath,
  insertTextAt,
  isAgentTab,
  isComposerSendKey,
  nextWaitingTarget,
  OLD_TYPING_KEY,
  paletteShows,
  phoneSessionItems,
  readClipboardForComposer,
  sessionActionItems,
  sessionPendingConfirmation,
  waitingBarKeys,
} from "../src/app/phone.ts";
import { Store, type ActionItem, type PendingConfirmation, type Tab, type WebAttention, type WebView } from "../src/state.ts";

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

function mem(init: Record<string, string>) {
  const m = new Map(Object.entries(init));
  return { m, get: (k: string) => m.get(k) ?? null, remove: (k: string) => void m.delete(k) };
}

test("typing: a browser left in the saved text-box mode types straight in again, once; nothing else is touched", () => {
  const s = mem({ [OLD_TYPING_KEY]: "field", "deckhand.termFont": "14" });
  assert.equal(forgetTypingMode(s, { done: false }), true);
  assert.equal(s.m.has(OLD_TYPING_KEY), false);
  assert.equal(s.m.get("deckhand.termFont"), "14");
  assert.equal(forgetTypingMode(s, { done: false }), false, "once: nothing saved any more");
  const d = mem({ [OLD_TYPING_KEY]: "direct" });
  assert.equal(forgetTypingMode(d, { done: false }), false);
  assert.equal(d.m.has(OLD_TYPING_KEY), false, "the old key goes either way");
});

test("typing: the text box is a one-time compose in the session menu; its Send pastes once, Enter apart, and closes", () => {
  const calls: string[] = [];
  const f = (n: string) => () => void calls.push(n);
  const base = { smaller: f("s"), larger: f("l"), copy: f("c"), compose: f("compose"), select: f("select"), closeTab: f("ct"), closeSession: f("cs") };
  const items = phoneSessionItems({ ...base, tab: tab(1, "shell_tab"), terminal: true });
  const labels = items.filter((i) => !i.sep).map((i) => i.label);
  assert.ok(labels.includes("Type in a text box"));
  assert.ok(!labels.some((l) => /straight into the terminal|text field/.test(l ?? "")), "no mode switch");
  items.find((i) => i.label === "Type in a text box")!.run!();
  assert.deepEqual(calls, ["compose"]);
  assert.ok(!phoneSessionItems({ ...base, tab: tab(2, "changes_tab"), terminal: false }).some((i) => i.label === "Type in a text box"), "only over a terminal");
  assert.ok(!phoneSessionItems({ ...base, tab: tab(3, "pi_tab"), terminal: true }).some((i) => i.label === "Close this tab"), "pi's tab closes with its session");
  assert.deepEqual(composeSend("fix the tests\nplease", true), { paste: "fix the tests\nplease", enter: true, close: true });
  assert.deepEqual(composeSend("", true), { paste: null, enter: true, close: true });
});

test("exit bar: an exited agent tab offers Restart (and Close but for pi), as the desktop's; a running tab has none", () => {
  assert.equal(exitBar(tab(1, "pi_tab")), null);
  assert.deepEqual(exitBar(tab(1, "pi_tab", "exited", { exit: { known: true, code: 1, signal: 0 } })), { text: "Exited (code 1)", restart: "pi_restart", close: false });
  assert.deepEqual(exitBar(tab(2, "claude_tab", "exited", { exit: { known: true, code: 0, signal: 9 } })), { text: "Exited (signal 9)", restart: "claude_restart", close: true });
  assert.deepEqual(exitBar(tab(3, "shell_tab", "exited")), { text: "Exited", restart: "", close: true });
});

test("palette: layout entries that change the desktop's window are not on a phone", () => {
  for (const id of ["split_right", "split_down", "close_pane", "equalize_panes", "zoom_pane", "focus_pane_left", "focus_pane_down", "toggle_left", "toggle_right", "dim_panes"]) {
    assert.equal(paletteShows(id, true), false, id);
    assert.equal(paletteShows(id, false), true, id);
  }
  for (const id of ["new_shell_tab", "close_tab", "next_tab", "text_bigger", "settings"]) assert.equal(paletteShows(id, true), true, id);
});

test("insert path: the Mac's drop rule: a shell's path shell-quoted, an agent's plain unless it must be; marked generated (the core's Codex check)", () => {
  const tabs = [tab(1, "pi_tab"), tab(2, "shell_tab"), tab(3, "changes_tab"), tab(4, "claude_tab", "exited"), tab(5, "claude_tab")];
  assert.deepEqual(insertPath(tabs, 2, "/p/my file's.ts"), { cmd: { type: "send_text", tab_id: 2, text: "'/p/my file'\\''s.ts' ", generated: true } });
  // an agent's prompt: plain, but quoted when a word starts / ! $ @ (a command or a picker) or has a space or quote
  assert.deepEqual(insertPath(tabs, 1, "rel/a.ts"), { cmd: { type: "send_text", tab_id: 1, text: "rel/a.ts ", generated: true } });
  assert.equal((insertPath(tabs, 5, "/p/a.ts") as any).cmd.text, "'/p/a.ts' ");
  assert.equal((insertPath(tabs, 5, "notes @x.md") as any).cmd.text, "'notes @x.md' ");
  assert.equal((insertPath(tabs, 5, "@x.md") as any).cmd.text, "'@x.md' ");
  assert.equal((insertPath(tabs, 5, "/p/a.ts") as any).cmd.generated, true, "the core refuses it into a Codex that waits, as the Mac's drop");
  assert.equal(insertPath(tabs, 3, "/p/a.ts"), null, "not a terminal");
  assert.equal(insertPath(tabs, 4, "/p/a.ts"), null, "exited");
  assert.equal(insertPath(tabs, 9, "/p/a.ts"), null, "no such tab");
});

test("insert path: a name with a control character (C0, DEL, C1) is refused with why, never typed", () => {
  const tabs = [tab(2, "shell_tab"), tab(1, "pi_tab")];
  for (const p of ["/p/a\nb", "/p/a\x1bb", "/p/a\x7fb", "/p/a\u0085b", "/p/a\u009bb"]) {
    assert.deepEqual(insertPath(tabs, 2, p), { error: "a name has a control character" }, JSON.stringify(p));
    assert.deepEqual(insertPath(tabs, 1, p), { error: "a name has a control character" }, JSON.stringify(p));
  }
  assert.ok("cmd" in (insertPath(tabs, 2, "/p/é ü.ts") as any), "other non-ASCII goes");
});

test("Atlas drawer: its own terminal is not covered by the drawer (typing, touch scroll); a menu over it still covers it", async () => {
  const { covering } = await import("../src/app/phone.ts");
  const none = { menu: null, sheet: null, palette: false, bell: false, link: null, copy: null, job: null, peek: null } as any;
  assert.equal(covering(none, true), true, "the session under the drawer: covered");
  assert.equal(covering(none, true, true), false, "the drawer's own terminal");
  assert.equal(covering({ ...none, sheet: { title: "", items: [] } }, true, true), true);
  assert.equal(covering(none, false), false);
});

test("Atlas overlay: only phone overlay.atlas covers underlying terminals; desktop Atlas in SessionPanes is never covered by homeOpen", async () => {
  const { covering, drawerShown } = await import("../src/app/phone.ts");
  const none = { menu: null, sheet: null, palette: false, bell: false, link: null, copy: null, job: null, peek: null, atlas: false, panels: null, select: null } as any;

  // Phone: Mac's home_open does not cover phone; phone's own overlay.atlas covers underlying terminal but not inDrawer
  assert.equal(drawerShown(true, none, true), false, "the Mac's home_open does not cover the phone");
  assert.equal(drawerShown(true, { ...none, atlas: true }, false), true, "phone's own overlay.atlas shows drawer");
  assert.equal(covering(none, drawerShown(true, { ...none, atlas: true }, false), false), true, "underlying phone terminal is covered while phone Atlas is open");
  assert.equal(covering(none, drawerShown(true, { ...none, atlas: true }, false), true), false, "phone Atlas's own inDrawer terminal is not covered");

  // Desktop: Atlas renders inside SessionPanes (drawerShown is false even when homeOpen is true)
  assert.equal(drawerShown(false, none, true), false, "desktop renders Atlas inside SessionPanes, not as a covering overlay");
  assert.equal(drawerShown(false, { ...none, atlas: true }, false), false);
  assert.equal(covering(none, drawerShown(false, none, true), false), false, "desktop Atlas terminals accept input and scroll while homeOpen is true");
  assert.equal(covering({ ...none, palette: true }, drawerShown(false, none, true), false), true, "real overlays like palette still cover desktop terminals");
});

test("exit bar: after Restart the pane attaches to the new process (its old terminal's close is not the end)", async () => {
  const { ReopenGuard } = await import("../src/state.ts");
  const g = new ReopenGuard();
  assert.equal(g.want("running", true), true, "the new process: attach");
  g.live(); // its bytes came: it worked
  assert.equal(g.want("exited", true), false, "still dead: its last output stays");
  assert.equal(g.want("running", true), true, "the next Restart attaches again");
  assert.equal(g.want("running", false), false, "not attachable");
  assert.equal(g.want(undefined, true), false, "the tab is gone");
});

test("reopen: a stream that is attached then closed at once (another machine's missing terminal) stops after a few tries", async () => {
  const { ReopenGuard, REOPEN_TRIES } = await import("../src/state.ts");
  const g = new ReopenGuard();
  let n = 0;
  for (let i = 0; i < 50; i++) if (g.want("running", true)) n++; // attached, no bytes, Close, again…
  assert.equal(n, REOPEN_TRIES, "capped: no loop");
  g.status("exited"); // the process went again: a new Restart is a new chance
  assert.equal(g.want("running", true), true);
});

test("reopen: a reattach that got an error does not block the next real Restart", async () => {
  const { ReopenGuard } = await import("../src/state.ts");
  const g = new ReopenGuard();
  assert.equal(g.want("running", true), true); // reattach … error (no bytes ever came)
  g.status("exited"); // the user's next Restart: the tab leaves running…
  assert.equal(g.want("running", true), true, "…and attaches again");
});
test("text box: Send while the terminal is not attached keeps the box open with its text, and says why", () => {
  assert.deepEqual(composeSend("a long message", false), { keep: true, error: "Not sent: this tab's terminal is not connected. Your text is still in the box." });
  assert.deepEqual(composeSend("", false), { keep: true, error: "Not sent: this tab's terminal is not connected. Your text is still in the box." });
});

test("typing: the switch back shows its toast at most once per page, and a storage that cannot remove is treated as done", () => {
  const once = { done: false };
  const stuck = { get: (_k: string) => "field", remove: (_k: string) => {} }; // removeItem failed (swallowed)
  assert.equal(forgetTypingMode(stuck, once), false, "the key is still there after remove: no toast, every load");
  const s = mem({ [OLD_TYPING_KEY]: "field" });
  const once2 = { done: false };
  assert.equal(forgetTypingMode(s, once2), true);
  s.m.set(OLD_TYPING_KEY, "field");
  assert.equal(forgetTypingMode(s, once2), false, "once per page load");
  const throwing = { get: (_k: string): string | null => { throw new Error("SecurityError"); }, remove: (_k: string) => { throw new Error("SecurityError"); } };
  assert.equal(forgetTypingMode(throwing, { done: false }), false, "no storage: nothing to switch");
});

test("Atlas on a phone: opening and closing it never opens or closes the Mac's drawer; starting it is its own, labelled button", async () => {
  const { atlasToggle, atlasNeedsStart } = await import("../src/app/phone.ts");
  assert.deepEqual(atlasToggle(true, false, false), { atlas: true, cmd: null }, "open: the phone's own, no set_home");
  assert.deepEqual(atlasToggle(true, true, true), { atlas: false, cmd: null }, "close: the Mac's drawer stays as it is");
  assert.deepEqual(atlasToggle(true, true, false), { atlas: false, cmd: null });
  assert.deepEqual(atlasToggle(false, false, false), { atlas: false, cmd: { type: "set_home", open: true } }, "the desktop follows the core");
  assert.deepEqual(atlasToggle(false, false, true), { atlas: false, cmd: { type: "set_home", open: false } });
  assert.equal(atlasNeedsStart(undefined), true, "never started: no tab");
  assert.equal(atlasNeedsStart("not_started"), true, "restored, not started");
  assert.equal(atlasNeedsStart("running"), false);
  assert.equal(atlasNeedsStart("exited"), false, "the exit bar's Restart");
});

test("Atlas on a phone: Start Atlas starts its pi without the Mac's drawer (start_home, never set_home)", async () => {
  const { ATLAS_START } = await import("../src/app/phone.ts");
  assert.deepEqual(ATLAS_START, { type: "start_home" });
});

test("palette: on a phone, nothing that changes the Mac's view: Changes into its panes, the sidebar's sorts and Show hidden", () => {
  for (const id of ["show_changes", "show_hidden", "sort_projects", "sort_sessions", "sort_chats"]) {
    assert.equal(paletteShows(id, true), false, id);
    assert.equal(paletteShows(id, false), true, id);
  }
  for (const id of ["filter", "clear_filter", "quick_running", "quick_waiting", "quick_pinned", "show_deck", "show_jobs", "new_shell_tab"]) assert.equal(paletteShows(id, true), true, id + " (phone-local on a phone)");
});

test("filter: a browser's filter and chips are its own (\"web\".filter), never the Mac's sidebar filter", async () => {
  const { ownFilter } = await import("../src/app/treefilter.ts");
  assert.deepEqual(ownFilter(null), { text: "", running: false, waiting: false, pinned: false }, "before the core's first answer");
  const web = { filter: { text: "api", running: true, waiting: false, pinned: false } } as any;
  assert.deepEqual(ownFilter(web), { text: "api", running: true, waiting: false, pinned: false });
  assert.deepEqual(ownFilter({} as any), { text: "", running: false, waiting: false, pinned: false }, "none set yet");
});

test("panels on a phone: the session's panels (pi's, a Claude tab's subagents, background and todos) once each, in tab order", async () => {
  const { sessionPanels, panelView } = await import("../src/app/phone.ts");
  const P = (id: string, title: string, rows: { text: string; tone?: string; head?: boolean }[] = []) => ({ id, title, rows: rows.map((r) => ({ text: r.text, tone: r.tone ?? "normal", head: !!r.head })) });
  const of: Record<number, any[]> = {
    1: [P("todos", "Todos", [{ text: "Todos 1/2", head: true }, { text: "✓ a" }, { text: "○ b" }])],
    2: [P("subagents", "Subagents", [{ text: "explore: running" }]), P("background", "Background", [{ text: "npm test" }])],
    3: [P("todos", "Todos (another tab)")],
  };
  const got = sessionPanels([tab(1, "pi_tab"), tab(2, "claude_tab"), tab(3, "shell_tab")], (id) => of[id] ?? []);
  assert.deepEqual(got.map((p) => p.id), ["todos", "subagents", "background"], "one per id, the first tab's");
  assert.deepEqual(sessionPanels([], () => []), []);
  // a bridge's first head row is the panel's title, as the window draws it
  const v = panelView(got[0]);
  assert.equal(v.head, "Todos 1/2");
  assert.deepEqual(v.rows.map((r) => r.text), ["✓ a", "○ b"]);
  assert.deepEqual(panelView(got[1]), { head: "Subagents", rows: got[1].rows });
});

test("panels on a phone: the sheet stops the terminal's typing, as any sheet", async () => {
  const { covering } = await import("../src/app/phone.ts");
  const none = { menu: null, sheet: null, palette: false, bell: false, link: null, copy: null, job: null, peek: null, atlas: false, panels: null } as any;
  assert.equal(covering(none, false), false);
  assert.equal(covering({ ...none, panels: 3 }, false), true);
});

test("select text: over a terminal the session menu has Select text (the scrollback and screen in a sheet to select from); its sheet stops the typing", async () => {
  const { covering } = await import("../src/app/phone.ts");
  const calls: string[] = [];
  const f = (n: string) => () => void calls.push(n);
  const base = { smaller: f("s"), larger: f("l"), copy: f("copy"), compose: f("compose"), select: f("select"), closeTab: f("ct"), closeSession: f("cs") };
  const items = phoneSessionItems({ ...base, tab: tab(1, "shell_tab"), terminal: true });
  items.find((i) => i.label === "Select text")!.run!();
  assert.deepEqual(calls, ["select"]);
  assert.ok(!phoneSessionItems({ ...base, tab: tab(2, "changes_tab"), terminal: false }).some((i) => i.label === "Select text"), "only over a terminal");
  const none = { menu: null, sheet: null, palette: false, bell: false, link: null, copy: null, job: null, peek: null, atlas: false, panels: null, select: null } as any;
  assert.equal(covering({ ...none, select: "text" }, false), true);
});

test("Atlas's button: shown once Atlas has a session, or before its first start when the core offers it (pi installed)", async () => {
  const { atlasShown } = await import("../src/app/phone.ts");
  assert.equal(atlasShown(7, null), true, "a Home session");
  assert.equal(atlasShown(0, { atlas: true } as any), true, "never started: Start Atlas starts it");
  assert.equal(atlasShown(0, { atlas: false } as any), false, "no pi: no button");
  assert.equal(atlasShown(0, null), false);
});

test("file editing on a phone: the editor's text is 16 px (iOS zooms the page into a field under 16 px) with its own line height", async () => {
  const { codeMetrics } = await import("../src/app/phone.ts");
  assert.deepEqual(codeMetrics(true), { cls: "code-edit phone", lineH: 22 });
  assert.deepEqual(codeMetrics(false), { cls: "code-edit", lineH: 18 });
});

test("panels on a phone: a fold is that session's own, never another session's", async () => {
  const { PanelFolds } = await import("../src/app/phone.ts");
  const f = new PanelFolds();
  f.toggle(1, "todos");
  assert.equal(f.has(1, "todos"), true);
  assert.equal(f.has(2, "todos"), false, "another session's Todos stay open");
  f.toggle(1, "todos");
  assert.equal(f.has(1, "todos"), false);
});

test("Atlas desktop navigation: desktopLeaveAtlasCmd never emits redundant set_home{open:false} (core syncs home_open on session focus)", async () => {
  const { desktopLeaveAtlasCmd } = await import("../src/app/phone.ts");
  assert.equal(desktopLeaveAtlasCmd(false, true), null, "desktop sidebar tab switches and session focus need no extra set_home");
  assert.equal(desktopLeaveAtlasCmd(false, false), null);
  assert.equal(desktopLeaveAtlasCmd(true, true), null, "phone never alters core home_open");
});

test("Bell notification routing: job notifications on phone route to Jobs screen without touching Mac sidebar", async () => {
  const { bellNotificationRoute } = await import("../src/app/phone.ts");
  assert.deepEqual(bellNotificationRoute({ job_id: "nightly" }, false, true), { kind: "jobs", screen: "jobs", setLeftTab: false });
  assert.deepEqual(bellNotificationRoute({ job_id: "nightly" }, false, false), { kind: "jobs", screen: "home", setLeftTab: true });
  assert.deepEqual(bellNotificationRoute({ session_id: 7, tab_id: 12, job_id: "nightly" }, true, true), { kind: "session", sessionId: 7, tabId: 12 });
  assert.deepEqual(bellNotificationRoute({ session_id: 7, job_id: "nightly" }, false, true), { kind: "jobs", screen: "jobs", setLeftTab: false });
  assert.deepEqual(bellNotificationRoute({ session_id: 99 }, false, true), { kind: "none" });
});

test("Atlas tabs: phone uses crisp short labels, desktop keeps full labels", async () => {
  const { atlasTabs } = await import("../src/app/phone.ts");
  assert.deepEqual(
    atlasTabs(true).map(([, label]) => label),
    ["Chat", "Inbox", "Skills", "Mods", "Memory", "Safety"],
  );
  assert.deepEqual(
    atlasTabs(false).map(([, label]) => label),
    ["Chat", "Inbox", "Instructions & Skills", "Mods", "Memory", "History & Safety"],
  );
  assert.deepEqual(
    atlasTabs(true).map(([id]) => id),
    atlasTabs(false).map(([id]) => id),
    "same 6 tab ids in both modes",
  );
});

test("phone terminal scroll-back state: tracks scrolled-up state, new output counts, alt-screen and reset", async () => {
  const { AT_BOTTOM, newestButtonLabel, nextScrollBackState } = await import("../src/app/phone.ts");
  let s = AT_BOTTOM;
  assert.equal(nextScrollBackState(s, { kind: "output", lines: 5 }), AT_BOTTOM, "output at bottom stays at bottom");
  assert.equal(nextScrollBackState(s, { kind: "scroll", baseY: 50, viewportY: 50, alternate: false }), AT_BOTTOM);

  s = nextScrollBackState(s, { kind: "scroll", baseY: 50, viewportY: 20, alternate: false });
  assert.deepEqual(s, { scrolledUp: true, newOutput: 0 });
  assert.equal(newestButtonLabel(s), "↓ Newest");

  s = nextScrollBackState(s, { kind: "output", lines: 3 });
  assert.deepEqual(s, { scrolledUp: true, newOutput: 3 });
  assert.equal(newestButtonLabel(s), "↓ Newest · 3");

  // Zero-line writes (spinner/status redraws) are a no-op and preserve reference equality.
  assert.equal(nextScrollBackState(s, { kind: "output", lines: 0 }), s);
  assert.equal(nextScrollBackState(s, { kind: "output" }), s);

  // Staying scrolled up keeps accumulated newOutput.
  assert.equal(nextScrollBackState(s, { kind: "scroll", baseY: 53, viewportY: 20, alternate: false }), s);

  s = nextScrollBackState(s, { kind: "output", lines: 120 });
  assert.equal(newestButtonLabel(s), "↓ Newest · 99+");

  // Entering alternate screen or returning to bottom clears state.
  assert.deepEqual(nextScrollBackState(s, { kind: "scroll", baseY: 0, viewportY: 0, alternate: true }), AT_BOTTOM);
  assert.deepEqual(nextScrollBackState(s, { kind: "scroll", baseY: 173, viewportY: 173, alternate: false }), AT_BOTTOM);
  assert.deepEqual(nextScrollBackState(s, { kind: "reset" }), AT_BOTTOM);
});

test("scrollBackOutputLines ignores in-place spinner redraws and counts real new lines", async () => {
  const { scrollBackOutputLines } = await import("../src/termtext.ts");
  // Spinner / progress redraw with no newlines and no baseY growth -> 0
  assert.equal(scrollBackOutputLines(100, 100, 5000, 0), 0);
  // Multi-line in-place TUI redraw below scrollback cap (baseY unchanged) -> 0
  assert.equal(scrollBackOutputLines(100, 100, 5000, 3), 0);
  // Real new lines growing scrollback -> exact baseY delta
  assert.equal(scrollBackOutputLines(100, 104, 5000, 4), 4);
  // At scrollback cap (baseY can no longer grow): real newlines count, spinner ticks still report 0
  assert.equal(scrollBackOutputLines(5000, 5000, 5000, 0), 0);
  assert.equal(scrollBackOutputLines(5000, 5000, 5000, 2), 2);
});

test("phone key bar: Shift+Tab sends CSI Z and Paste reads clipboard with graceful fallback", async () => {
  const { readClipboardForPaste, SHIFT_TAB } = await import("../src/app/phone.ts");
  assert.equal(SHIFT_TAB, "\x1b[Z");

  assert.deepEqual(
    await readClipboardForPaste({ readText: async () => "hello world", secureContext: true, attached: true, canCompose: true }),
    { kind: "pasted", text: "hello world" },
  );
  assert.deepEqual(
    await readClipboardForPaste({ readText: async () => "", secureContext: true, attached: true, canCompose: true }),
    { kind: "empty", message: "Clipboard is empty." },
  );
  assert.deepEqual(
    await readClipboardForPaste({ readText: async () => "x", secureContext: true, attached: false, canCompose: true }),
    { kind: "empty", message: "Terminal is not connected." },
  );

  // Safari / non-secure context fallback: opens compose box when available.
  const insecure = await readClipboardForPaste({ readText: null, secureContext: false, attached: true, canCompose: true });
  assert.equal(insecure.kind, "fallback");
  assert.equal(insecure.openCompose, true);

  // Clipboard permission denied: opens compose box in session, or shows clear instruction in drawer.
  const deniedSession = await readClipboardForPaste({
    readText: async () => {
      throw new Error("NotAllowedError");
    },
    secureContext: true,
    attached: true,
    canCompose: true,
  });
  assert.equal(deniedSession.kind, "fallback");
  assert.equal(deniedSession.openCompose, true);

  const deniedDrawer = await readClipboardForPaste({
    readText: async () => {
      throw new Error("NotAllowedError");
    },
    secureContext: true,
    attached: true,
    canCompose: false,
  });
  assert.equal(deniedDrawer.kind, "fallback");
  assert.equal(deniedDrawer.openCompose, false);
  assert.match(deniedDrawer.message, /Paste/);
});

test("isAgentTab classifies all agent harnesses and excludes shell and non-terminal tabs", () => {
  assert.equal(isAgentTab(tab(1, "pi_tab")), true);
  assert.equal(isAgentTab(tab(2, "claude_tab")), true);
  assert.equal(isAgentTab({ ...tab(3, "claude_tab"), kind: { claude_tab: { codex: true } } }), true);
  assert.equal(isAgentTab(tab(4, "agy_tab")), true);
  assert.equal(isAgentTab(tab(5, "copilot_tab")), true);

  assert.equal(isAgentTab(tab(6, "shell_tab")), false);
  assert.equal(isAgentTab(tab(7, "changes_tab")), false);
  assert.equal(isAgentTab(tab(8, "editor_tab")), false);
  assert.equal(isAgentTab(tab(9, "markdown_tab")), false);
  assert.equal(isAgentTab(undefined), false);
  assert.equal(isAgentTab(null), false);
});

test("composer helpers: persistent send keeps agent composer open, empty/whitespace persistent send is a no-op, Enter inserts newline, Cmd/Ctrl+Enter sends", () => {
  assert.deepEqual(composeSend("line 1\nline 2", true, true), { paste: "line 1\nline 2", enter: true, close: false });
  assert.deepEqual(composeSend("", true, true), { noop: true }, "empty persistent composer must never send bare CR");
  assert.deepEqual(composeSend("   \n\t ", true, true), { noop: true }, "whitespace-only persistent composer is a no-op");
  assert.deepEqual(composeSend("", false, true), { noop: true }, "empty persistent composer is a no-op even when detached");
  assert.deepEqual(composeSend("", true, false), { paste: null, enter: true, close: true }, "shell one-shot box preserves empty Enter send");
  assert.deepEqual(composeSend("ls -la", true, false), { paste: "ls -la", enter: true, close: true });
  assert.deepEqual(composeSend("line 1\nline 2", false, true), {
    keep: true,
    error: "Not sent: this tab's terminal is not connected. Your text is still in the box.",
  });

  // Return/Enter inserts a newline instead of sending; Cmd+Enter / Ctrl+Enter sends.
  assert.equal(isComposerSendKey({ key: "Enter" }), false);
  assert.equal(isComposerSendKey({ key: "Enter", metaKey: false, ctrlKey: false }), false);
  assert.equal(isComposerSendKey({ key: "Enter", metaKey: true }), true);
  assert.equal(isComposerSendKey({ key: "Enter", ctrlKey: true }), true);
  assert.equal(isComposerSendKey({ key: "Enter", metaKey: true, isComposing: true }), false);
  assert.equal(isComposerSendKey({ key: "a", metaKey: true }), false);

  // Auto-grow height clamps cleanly between min and max (~5 lines) with internal scroll beyond max.
  assert.deepEqual(composerHeight(28), { height: COMPOSER_MIN_HEIGHT, overflowY: "hidden" });
  assert.deepEqual(composerHeight(88), { height: 88, overflowY: "hidden" });
  assert.deepEqual(composerHeight(240), { height: COMPOSER_MAX_HEIGHT, overflowY: "auto" });

  // Cursor text insertion (for "/" and Paste).
  assert.deepEqual(insertTextAt("", 0, 0, "/"), { text: "/", cursor: 1 });
  assert.deepEqual(insertTextAt("hello world", 5, 11, " deckhand"), { text: "hello deckhand", cursor: 14 });
  assert.deepEqual(insertTextAt("abc", 1, 1, "/"), { text: "a/bc", cursor: 2 });
});

test("phoneSessionItems offers Terminal keys / Message composer on agent tabs and preserves Type in a text box on shells", () => {
  const calls: string[] = [];
  const f = (n: string) => () => void calls.push(n);
  const base = { smaller: f("s"), larger: f("l"), copy: f("c"), compose: f("compose"), toggleCompose: f("toggle"), select: f("select"), closeTab: f("ct"), closeSession: f("cs") };

  const agentComposing = phoneSessionItems({ ...base, tab: tab(1, "pi_tab"), terminal: true, composing: true });
  assert.ok(agentComposing.some((i) => i.label === "Terminal keys"));
  agentComposing.find((i) => i.label === "Terminal keys")!.run!();

  const agentKeys = phoneSessionItems({ ...base, tab: tab(2, "claude_tab"), terminal: true, composing: false });
  assert.ok(agentKeys.some((i) => i.label === "Message composer"));
  agentKeys.find((i) => i.label === "Message composer")!.run!();

  const shellRaw = phoneSessionItems({ ...base, tab: tab(3, "shell_tab"), terminal: true, composing: false });
  assert.ok(shellRaw.some((i) => i.label === "Type in a text box"));
  shellRaw.find((i) => i.label === "Type in a text box")!.run!();

  const shellBox = phoneSessionItems({ ...base, tab: tab(3, "shell_tab"), terminal: true, composing: true });
  assert.ok(shellBox.some((i) => i.label === "Terminal keys"));

  assert.deepEqual(calls, ["toggle", "toggle", "compose"]);
});

test("ComposerDrafts persists drafts per tab, appends file paths with spacing, and prunes closed tabs", () => {
  const drafts = new ComposerDrafts();
  drafts.set(1, "draft one");
  drafts.set(2, "draft two");
  assert.equal(drafts.get(1), "draft one");
  assert.equal(drafts.get(2), "draft two");
  assert.equal(drafts.get(3), "");
  assert.equal(drafts.size, 2);

  assert.equal(drafts.appendPath(1, "src/app.ts "), "draft one src/app.ts ");
  assert.equal(drafts.appendPath(1, "src/foo.ts "), "draft one src/app.ts src/foo.ts ");
  assert.equal(drafts.appendPath(3, "README.md "), "README.md ");

  drafts.clear(1);
  assert.equal(drafts.get(1), "");
  assert.equal(drafts.get(2), "draft two");

  // Pruning removes closed tabs and keeps live ones.
  drafts.prune(new Set([2]));
  assert.equal(drafts.get(2), "draft two");
  assert.equal(drafts.get(3), "");
  assert.equal(drafts.size, 1);

  drafts.set(2, "");
  assert.equal(drafts.size, 0, "setting empty string drops the entry");
});

test("ComposerModes stores per-tab composer/keys overrides and prunes closed tabs", () => {
  const modes = new ComposerModes();
  assert.equal(modes.get(1), undefined);
  modes.set(1, false);
  modes.set(2, true);
  assert.equal(modes.get(1), false);
  assert.equal(modes.get(2), true);
  assert.equal(modes.size, 2);

  modes.prune(new Set([1]));
  assert.equal(modes.get(1), false);
  assert.equal(modes.get(2), undefined);
  assert.equal(modes.size, 1);

  modes.clear(1);
  assert.equal(modes.get(1), undefined);
  assert.equal(modes.size, 0);
});

test("readClipboardForComposer pastes clipboard text or falls back gracefully", async () => {
  assert.deepEqual(
    await readClipboardForComposer({ readText: async () => "multi\nline", secureContext: true }),
    { kind: "pasted", text: "multi\nline" },
  );
  assert.deepEqual(
    await readClipboardForComposer({ readText: async () => "", secureContext: true }),
    { kind: "empty", message: "Clipboard is empty." },
  );
  const insecure = await readClipboardForComposer({ readText: null, secureContext: false });
  assert.equal(insecure.kind, "fallback");
  assert.equal(insecure.openCompose, false);
  const denied = await readClipboardForComposer({
    readText: async () => {
      throw new Error("NotAllowedError");
    },
    secureContext: true,
  });
  assert.equal(denied.kind, "fallback");
  assert.match(denied.message, /Paste/);
});

test("attention-first initial phone route: lands on Deck once when attention is needed on root route, never hijacks deep links, desktop, or later updates", () => {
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

  assert.equal(hasDeckAttention(null), false);
  assert.equal(hasDeckAttention(mkWeb()), false);
  assert.equal(hasDeckAttention(mkWeb({ fleet: { waiting: 1, errors: 0, unseen: 0, working: 0 } })), true);
  assert.equal(hasDeckAttention(mkWeb({ fleet: { waiting: 0, errors: 1, unseen: 0, working: 0 } })), true);
  assert.equal(hasDeckAttention(mkWeb({ deck: [{ session: 2, group: "needs_you", tab: 5 }] })), true);
  assert.equal(hasDeckAttention(mkWeb({ deck: [{ session: 2, group: "working", tab: 5 }] })), false);

  // Not ready yet: stays unresolved until store.ready && store.web.
  assert.deepEqual(
    initialPhoneScreen({ phone: true, ready: false, web: null, hash: "", currentScreen: "home", alreadyResolved: false }),
    { resolved: false, nextScreen: null },
  );
  assert.deepEqual(
    initialPhoneScreen({ phone: true, ready: true, web: null, hash: "", currentScreen: "home", alreadyResolved: false }),
    { resolved: false, nextScreen: null },
  );

  // Phone + root route + waiting session -> one-shot redirect to Deck.
  const waitingWeb = mkWeb({ fleet: { waiting: 2, errors: 0, unseen: 0, working: 0 } });
  assert.deepEqual(
    initialPhoneScreen({ phone: true, ready: true, web: waitingWeb, hash: "", currentScreen: "home", alreadyResolved: false }),
    { resolved: true, nextScreen: "deck" },
  );
  assert.deepEqual(
    initialPhoneScreen({ phone: true, ready: true, web: waitingWeb, hash: "#", currentScreen: "home", alreadyResolved: false }),
    { resolved: true, nextScreen: "deck" },
  );

  // One-shot guard: once resolved (e.g., user tapped Sessions), never hijack back to Deck.
  assert.deepEqual(
    initialPhoneScreen({ phone: true, ready: true, web: waitingWeb, hash: "", currentScreen: "home", alreadyResolved: true }),
    { resolved: true, nextScreen: null },
  );

  // Phone + root route + no attention -> stays on home and marks resolved so later waiting never hijacks.
  assert.deepEqual(
    initialPhoneScreen({ phone: true, ready: true, web: mkWeb(), hash: "", currentScreen: "home", alreadyResolved: false }),
    { resolved: true, nextScreen: null },
  );

  // Explicit deep links are preserved untouched.
  for (const hash of ["#s/7", "#jobs", "#settings", "#deck"]) {
    assert.deepEqual(
      initialPhoneScreen({ phone: true, ready: true, web: waitingWeb, hash, currentScreen: "home", alreadyResolved: false }),
      { resolved: true, nextScreen: null },
      hash,
    );
  }

  // Desktop routing is completely unchanged.
  assert.deepEqual(
    initialPhoneScreen({ phone: false, ready: true, web: waitingWeb, hash: "", currentScreen: "home", alreadyResolved: false }),
    { resolved: true, nextScreen: null },
  );
});

test("Deck inline actions: confirmation caller-only matching, open action items ahead of waiting bars, info/error bars excluded, and safe jump fallback", () => {
  const t1 = tab(10, "pi_tab");
  const t2 = tab(11, "claude_tab");
  const confOwn: PendingConfirmation = {
    token: "tok-1",
    summary: "Close running tab?",
    command: { type: "close_tab", tab_id: 11 },
    class: "tab_close",
    caller: { kind: "panel", tab_id: 11 },
  };
  const confOtherTab: PendingConfirmation = {
    token: "tok-10",
    summary: "Run panel action?",
    command: { type: "panel_action", tab_id: 10 },
    class: "panel_action",
    caller: { kind: "panel", tab_id: 10 },
  };
  const fsConf: PendingConfirmation = {
    token: "tok-fs",
    summary: "Move to Trash?",
    command: { type: "delete_path", session: 5, path: "a.ts" },
    class: "fs_delete",
    caller: { kind: "ui" },
  };
  const foreignCallerConf: PendingConfirmation = {
    token: "tok-foreign",
    summary: "Close tab 11 from another session?",
    command: { type: "close_tab", tab_id: 11, session: 5 },
    class: "tab_close",
    caller: { kind: "panel", tab_id: 999 },
  };
  const modCallerConf: PendingConfirmation = {
    token: "tok-mod",
    summary: "Mod action targeting session 5?",
    command: { type: "close_session", session: 5 },
    class: "tab_close",
    caller: { kind: "mod", mod_id: "helper" },
  };
  const badConf: PendingConfirmation = {
    token: "tok-bad",
    summary: "Future command?",
    command: null,
    class: "unknown",
    caller: { kind: "panel", tab_id: 11 },
  };

  // Safe confirmation command builder mirrors ConfirmBar semantics.
  assert.deepEqual(confirmPendingCommand([confOwn], "tok-1"), {
    ok: true,
    command: { type: "close_tab", tab_id: 11, confirm: "tok-1" },
    fsChanged: false,
  });
  assert.deepEqual(confirmPendingCommand([fsConf], "tok-fs"), {
    ok: true,
    command: { type: "delete_path", session: 5, path: "a.ts", confirm: "tok-fs" },
    fsChanged: true,
  });
  assert.deepEqual(confirmPendingCommand([confOwn], "gone"), { ok: false, stale: true });
  assert.equal(confirmPendingCommand([badConf], "tok-bad").ok, false);

  // Matching confirmation uses caller.tab_id ONLY (prefers preferredTabId, never foreign/target callers).
  assert.equal(sessionPendingConfirmation([confOtherTab, confOwn], new Set([10, 11]), 11), confOwn);
  assert.equal(sessionPendingConfirmation([confOtherTab], new Set([10, 11]), 11), confOtherTab);
  assert.equal(
    sessionPendingConfirmation([foreignCallerConf], new Set([10, 11]), 11),
    null,
    "confirmation from another session's caller targeting session B's tab must NOT attach to session B's card",
  );
  assert.equal(
    sessionPendingConfirmation([modCallerConf, fsConf], new Set([10, 11]), 11),
    null,
    "non-tab caller targeting this session must NOT attach to this session's card",
  );

  // Action items reader filters to open items only and prefers target tab.
  const openItem: ActionItem = {
    id: "ai-1",
    rev: 2,
    title: "Rollout strategy",
    mode: "single",
    options: [{ label: "Canary" }, { label: "Full" }, { label: "Skip" }, { label: "Hold" }],
    status: "open",
  };
  const pendingItem: ActionItem = { ...openItem, id: "ai-2", status: "answered_pending" };
  const items = sessionActionItems([t1, t2], (id) => (id === 10 ? [pendingItem] : [openItem]), 11);
  assert.equal(items.length, 1);
  assert.equal(items[0].item.id, "ai-1");

  // Priority: confirmation > open action item > waiting per-tab bar > phone jump fallback; non-needs_you -> none.
  assert.equal(
    deckCardAction({
      group: "working",
      tabs: [t1, t2],
      targetTab: t2,
      confirmations: [confOwn],
      tabBars: [],
      openActionItems: items,
      dot: "working",
      phone: true,
    }).kind,
    "none",
  );

  const actConf = deckCardAction({
    group: "needs_you",
    tabs: [t1, t2],
    targetTab: t2,
    confirmations: [confOwn],
    tabBars: [{ tab: 11, harness: "claude", kind: "held", tone: "waiting", text: "1 held", actions: [{ label: "Send now", command: { type: "claude_held", tab_id: 11, op: "send" } }] }],
    openActionItems: items,
    dot: "waiting",
    phone: true,
  });
  assert.equal(actConf.kind, "confirmation");

  // Open action item ranks ahead of waiting/info webbars (and never sends doomed action_item_answer).
  const actItemOverBar = deckCardAction({
    group: "needs_you",
    tabs: [t1, t2],
    targetTab: t2,
    confirmations: [],
    tabBars: [
      { tab: 11, harness: "claude", kind: "held", tone: "waiting", text: "1 message waits", actions: [{ label: "Send now", command: { type: "claude_held", tab_id: 11, op: "send" } }] },
    ],
    openActionItems: [
      ...items,
      { tabId: 10, item: { id: "ai-3", rev: 1, title: "Second Q", mode: "open", status: "open" } },
    ],
    dot: "question",
    phone: true,
  });
  assert.equal(actItemOverBar.kind, "action_item");
  if (actItemOverBar.kind === "action_item") {
    assert.equal(actItemOverBar.item.id, "ai-1");
    assert.equal(actItemOverBar.more, 1);
    assert.deepEqual(actItemOverBar.previewOptions, ["Canary", "Full", "Skip"]);
  }

  // Per-tab waiting bar (tab: 11, tone: "waiting") surfaces when there is no confirmation or open action item;
  // harness-wide bars (tab: 0) and non-waiting bars (tone: "info" / "error") are ignored.
  const actBar = deckCardAction({
    group: "needs_you",
    tabs: [t1, t2],
    targetTab: t2,
    confirmations: [],
    tabBars: [
      { tab: 0, harness: "claude", kind: "claude_reload", tone: "info", text: "reload", actions: [{ label: "Later", command: { type: "claude_reload_later" } }] },
      { tab: 11, harness: "claude", kind: "claude_update", tone: "info", text: "Restart available", actions: [{ label: "Restart", command: { type: "claude_restart_changed" } }] },
      { tab: 11, harness: "claude", kind: "held", tone: "waiting", text: "1 message waits", actions: [{ label: "Drop", command: { type: "claude_held", tab_id: 11, op: "drop" } }, { label: "Send now", command: { type: "claude_held", tab_id: 11, op: "send" } }] },
    ],
    openActionItems: [],
    dot: "waiting",
    phone: true,
  });
  assert.equal(actBar.kind, "bar");
  if (actBar.kind === "bar") assert.equal(actBar.bar.kind, "held");

  // Waiting tab with an "info" Restart bar (or "error" bar) still gets its safe Reply jump instead of Restart.
  assert.deepEqual(
    deckCardAction({
      group: "needs_you",
      tabs: [t2],
      targetTab: t2,
      confirmations: [],
      tabBars: [
        { tab: 11, harness: "claude", kind: "claude_reload", tone: "info", text: "Restart available", actions: [{ label: "Restart", command: { type: "claude_restart_changed" } }] },
        { tab: 11, harness: "claude", kind: "status", tone: "error", text: "Hooks silent", actions: [{ label: "Show settings", settings: "agents" }] },
      ],
      openActionItems: [],
      dot: "waiting",
      phone: true,
    }),
    { kind: "jump", label: "Reply" },
    "waiting tab with info Restart bar or error bar keeps Reply jump instead of surfacing unrelated bar",
  );

  // Waiting terminal prompt fallback: Reply / Open on phone, crisp none on desktop.
  assert.deepEqual(
    deckCardAction({ group: "needs_you", tabs: [t1], targetTab: t1, confirmations: [], tabBars: [], openActionItems: [], dot: "waiting", phone: true }),
    { kind: "jump", label: "Reply" },
  );
  assert.deepEqual(
    deckCardAction({ group: "needs_you", tabs: [t1], targetTab: t1, confirmations: [], tabBars: [], openActionItems: [], dot: "error", phone: true }),
    { kind: "jump", label: "Open" },
  );
  assert.deepEqual(
    deckCardAction({ group: "needs_you", tabs: [t1], targetTab: t1, confirmations: [], tabBars: [], openActionItems: [], dot: "waiting", phone: false }),
    { kind: "none" },
  );
});

test("waitingBarKeys: agent-aware ordering always keeps arrows, Enter, Esc, ^C, and quick answers available", () => {
  const labels = (h: Parameters<typeof waitingBarKeys>[0]) => waitingBarKeys(h).map((k) => k.label);
  assert.deepEqual(labels("claude"), ["1", "2", "3", "↑", "↓", "Enter", "Esc", "^C", "y", "n"]);
  assert.deepEqual(labels("codex"), ["1", "2", "3", "↑", "↓", "Enter", "Esc", "^C", "y", "n"]);
  assert.deepEqual(labels("pi"), ["y", "n", "↑", "↓", "Enter", "Esc", "^C", "1", "2", "3"]);
  assert.deepEqual(labels("agy"), ["y", "n", "↑", "↓", "Enter", "Esc", "^C", "1", "2", "3"]);
  assert.deepEqual(labels("copilot"), ["y", "n", "↑", "↓", "Enter", "Esc", "^C", "1", "2", "3"]);
  assert.deepEqual(labels(null), ["y", "n", "Enter", "^C", "Esc", "↑", "↓", "1", "2", "3"]);

  for (const h of ["claude", "codex", "pi", "agy", "copilot", null] as const) {
    const keys = waitingBarKeys(h);
    assert.ok(keys.some((k) => k.kind === "arrow" && k.dir === "A"), `${String(h)} has Up arrow`);
    assert.ok(keys.some((k) => k.kind === "arrow" && k.dir === "B"), `${String(h)} has Down arrow`);
    assert.ok(keys.some((k) => k.kind === "ctrl_c"), `${String(h)} has ^C`);
    assert.ok(keys.some((k) => k.kind === "seq" && k.seq === "\r"), `${String(h)} has Enter`);
    assert.ok(keys.some((k) => k.kind === "seq" && k.seq === "\x1b"), `${String(h)} has Esc`);
  }
});

test("nextWaitingTarget: skips current (session, tab), wraps forward/backward in Deck attention order, and counts other targets", () => {
  const rows: WebAttention[] = [
    { session: 1, group: "needs_you", tab: 10 },
    { session: 2, group: "needs_you", tab: 20 },
    { session: 3, group: "needs_you", tab: 30 },
    { session: 4, group: "working", tab: 40 },
    { session: 5, group: "idle", tab: 50 },
  ];

  assert.deepEqual(nextWaitingTarget([], 1, 10), { target: null, count: 0 });
  assert.deepEqual(nextWaitingTarget([rows[0]], 1, 10), { target: null, count: 0 }, "only current waiting -> none");
  assert.deepEqual(nextWaitingTarget([rows[0]], 1, 11), { target: rows[0], count: 1 }, "another waiting tab in same session -> returned");

  // Forward and backward cycling with wrap-around.
  assert.deepEqual(nextWaitingTarget(rows, 1, 10, 1), { target: rows[1], count: 2 });
  assert.deepEqual(nextWaitingTarget(rows, 3, 30, 1), { target: rows[0], count: 2 });
  assert.deepEqual(nextWaitingTarget(rows, 1, 10, -1), { target: rows[2], count: 2 });
  assert.deepEqual(nextWaitingTarget(rows, 2, 20, -1), { target: rows[0], count: 2 });

  // Current session is not waiting -> forward picks first, backward picks last.
  assert.deepEqual(nextWaitingTarget(rows, 4, 40, 1), { target: rows[0], count: 3 });
  assert.deepEqual(nextWaitingTarget(rows, 4, 40, -1), { target: rows[2], count: 3 });
});

test("detectHeaderSwipe: guards left screen edge, minimum travel, horizontal axis dominance, duration, and multi-touch", () => {
  assert.equal(detectHeaderSwipe({ startX: 200, startY: 20, endX: 152, endY: 25, elapsedMs: 180 }), 1, "swipe left 48px -> next");
  assert.equal(detectHeaderSwipe({ startX: 60, startY: 20, endX: 120, endY: 22, elapsedMs: 180 }), -1, "swipe right from x=60 -> prev");
  assert.equal(detectHeaderSwipe({ startX: 60, startY: 20, endX: 10, endY: 22, elapsedMs: 180 }), 1, "swipe left from x=60 -> next");
  assert.equal(detectHeaderSwipe({ startX: 12, startY: 20, endX: 100, endY: 20, elapsedMs: 180 }), 0, "left edge startX=12 ignored (iOS Safari back-swipe)");
  assert.equal(detectHeaderSwipe({ startX: 23, startY: 20, endX: 100, endY: 20, elapsedMs: 180 }), 0, "left edge startX=23 ignored");
  assert.equal(detectHeaderSwipe({ startX: 24, startY: 20, endX: 72, endY: 20, elapsedMs: 180 }), -1, "startX=24 allowed");
  assert.equal(detectHeaderSwipe({ startX: 200, startY: 20, endX: 153, endY: 20, elapsedMs: 180 }), 0, "47px too short");
  assert.equal(detectHeaderSwipe({ startX: 200, startY: 20, endX: 140, endY: 60, elapsedMs: 180 }), 0, "diagonal |dx| == |dy|*1.5 rejected");
  assert.equal(detectHeaderSwipe({ startX: 200, startY: 20, endX: 100, endY: 20, elapsedMs: 601 }), 0, "too slow (>600ms)");
  assert.equal(detectHeaderSwipe({ startX: 200, startY: 20, endX: 100, endY: 20, elapsedMs: -1 }), 0, "negative elapsed");
  assert.equal(detectHeaderSwipe({ startX: 200, startY: 20, endX: 100, endY: 20, elapsedMs: 150, multiTouch: true }), 0, "multi-touch ignored");
});

test("atlasHeaderStatus & atlasButtonLabel: reflects waiting/error/working/unseen status and unread count", () => {
  const s = new Store();
  const baseState = (tabOver: Partial<Tab> = {}, mark?: [string, string, number, string?], unread = 0) => ({
    sessions: {
      home: 100,
      open_sessions: [{ id: 100, machine: 0, agent: "pi", pi_session_id: "h", project_id: 0, cwd: "/h", active_tab: 500, home: true, title: "Atlas" }],
    },
    notifications: { agent: { unread } },
    "tabs:100": [tab(500, "pi_tab", "running", tabOver)],
    ...(mark ? { "webst:100": { from: 500, tabs: { "500": mark } } } : {}),
  });

  s.applyFull({ version: 1, state: baseState() });
  assert.deepEqual(atlasHeaderStatus(s), { dot: "none", unread: 0 });
  assert.equal(atlasButtonLabel("Atlas", atlasHeaderStatus(s)), "Atlas");

  s.applyFull({ version: 2, state: baseState({ waiting: true }, ["waiting", "waiting", -1, "Approve?"], 3) });
  assert.deepEqual(atlasHeaderStatus(s), { dot: "waiting", unread: 3 });
  assert.equal(atlasButtonLabel("Atlas", atlasHeaderStatus(s)), "Atlas, needs you, 3 unread");

  s.applyFull({ version: 3, state: baseState({ agent: "error" }, ["error", "error", -1], 0) });
  assert.deepEqual(atlasHeaderStatus(s), { dot: "error", unread: 0 });
  assert.equal(atlasButtonLabel("Atlas", atlasHeaderStatus(s)), "Atlas, error");

  s.applyFull({ version: 4, state: baseState({ agent: "working" }, undefined, 1) });
  assert.deepEqual(atlasHeaderStatus(s), { dot: "working", unread: 1 });
  assert.equal(atlasButtonLabel("Atlas", atlasHeaderStatus(s)), "Atlas, working, 1 unread");

  s.applyFull({ version: 5, state: baseState({ unseen: true }, ["unseen", "done", -1], 0) });
  assert.deepEqual(atlasHeaderStatus(s), { dot: "unseen", unread: 0 });
  assert.equal(atlasButtonLabel("Atlas", atlasHeaderStatus(s)), "Atlas, finished");
});
