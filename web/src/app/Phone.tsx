// The phone's screens (below 760 px): home is the left column full width (or the Deck), a session
// is one tab at a time. Agent tabs default to a persistent auto-growing multi-line message composer
// with one-tap switching to raw terminal keys; shell tabs default to raw terminal typing with the
// key bar. The same components as the desktop underneath.

import { useEffect, useRef, useState } from "preact/hooks";
import { agentTabKind, atlasInboxBadge, atlasViewOf, isTerminalTab, sessionFilesDir, tabKind, type OpenSession, type Tab } from "../state.ts";
import { stripView, tabView } from "../status.ts";
import { menuAt, useApp, wished } from "./ctx.ts";
import { HarnessIcon, Icon, StatusMark } from "./icons.tsx";
import { focusSession, IconButton, Sidebar } from "./Sidebar.tsx";
import { ChangesView } from "./Changes.tsx";
import { Deck } from "./Deck.tsx";
import { JobsPanel } from "./Jobs.tsx";
import { ExitedBar, fileTabPath, newTabItems, tabHarness, tabTitle } from "./Panes.tsx";
import { FilesPanel, FileTab } from "./Files.tsx";
import { covering, setTermFont, termFontSize, TermPane, type TermHandle } from "./Term.tsx";
import { applyMods } from "../phoneinput.ts";
import { agentName, toggleAtlas } from "./Bars.tsx";
import { AtlasPage, AtlasViewPanel } from "./AtlasPage.tsx";
import { unreadCount } from "./Bell.tsx";
import { TabBars } from "./TabBars.tsx";
import { modeBadge } from "./harness.ts";
import {
  AT_BOTTOM,
  atlasButtonLabel,
  atlasHeaderStatus,
  atlasShown,
  composerDrafts,
  composerHeight,
  composerModes,
  composeSend,
  detectHeaderSwipe,
  drawerShown,
  insertTextAt,
  isAgentTab,
  isComposerSendKey,
  newestButtonLabel,
  nextWaitingTarget,
  PanelFolds,
  panelView,
  phoneSessionItems,
  readClipboardForComposer,
  readClipboardForPaste,
  sessionActionItems,
  sessionPanels,
  SHIFT_TAB,
  waitingBarKeys,
  type ScrollBackState,
} from "./phone.ts";

const enc = new TextEncoder();
const SELECT_ROWS = 5000; // Select text: the last rows of the scrollback and the screen

export function PhoneHome() {
  const app = useApp();
  const deck = app.route.screen === "deck";
  const jobs = app.route.screen === "jobs";
  const fleet = app.store.web?.fleet;
  const showAtlas = atlasShown(app.store.homeSession, app.store.web);
  const atlasName = showAtlas ? agentName(app) : "";
  const atlasOpen = !!app.overlay.atlas;
  const atlasStatus = showAtlas ? atlasHeaderStatus(app.store) : null;
  return (
    <div class="phone-screen">
      <header class="phone-bar">
        <span class="brand">Deckhand</span>
        <span class="spacer" />
        <IconButton icon="search" label="Search or run a command" run={() => app.setOverlay({ palette: true })} />
        <IconButton icon="bell" label="Notifications" badge={unreadCount(app)} run={() => app.setOverlay({ bell: true })} />
        <IconButton icon="sliders" label="Settings" run={() => app.go({ screen: "settings" })} />
        {showAtlas && atlasStatus ? (
          <button
            type="button"
            class={"agent-btn" + (atlasOpen ? " on" : "") + (atlasStatus.dot !== "none" ? " has-" + atlasStatus.dot : "")}
            aria-label={atlasButtonLabel(atlasName, atlasStatus)}
            aria-pressed={atlasOpen ? "true" : "false"}
            onClick={() => toggleAtlas(app)}
          >
            <span class="agent-avatar">{atlasName[0]}</span>
            {atlasStatus.dot !== "none" ? (
              <span
                class={
                  "agent-status-dot " +
                  (atlasStatus.dot === "unseen" ? "done" : atlasStatus.dot === "working" ? "running" : atlasStatus.dot)
                }
                aria-hidden="true"
              />
            ) : null}
            {!atlasOpen && atlasStatus.unread > 0 ? <span class="badge">{atlasStatus.unread > 99 ? "99+" : atlasStatus.unread}</span> : null}
          </button>
        ) : null}
      </header>
      <div class="segmented phone-switch">
        <button type="button" class={!deck && !jobs ? "on" : ""} onClick={() => app.go({ screen: "home" })}>
          Sessions
        </button>
        <button type="button" class={deck ? "on" : ""} onClick={() => app.go({ screen: "deck" })}>
          Deck{fleet?.waiting ? ` · ${fleet.waiting}` : ""}
          {fleet?.waiting ? <span class="chip-dot waiting inline-dot" /> : null}
        </button>
        <button type="button" class={jobs ? "on" : ""} onClick={() => app.go({ screen: "jobs" })}>
          Jobs
        </button>
      </div>
      <div class="phone-body">{deck ? <Deck /> : jobs ? <div class="sidebar"><JobsPanel /></div> : <Sidebar width={0} onResize={() => {}} forceSessions />}</div>
      {drawerShown(app.phone, app.overlay, !!app.store.homeOpen) ? <AtlasPage phone /> : null}
    </div>
  );
}

export function PhoneSession({ id }: { id: number }) {
  const app = useApp();
  const { store } = app;
  const s = store.session(id);
  const term = useRef<TermHandle | null>(null);
  const headerRef = useRef<HTMLElement>(null);
  const swipeJumpRef = useRef<(dir: -1 | 1) => void>(() => {});
  // Per-tab composer/keys mode overrides live in composerModes (pruned with drafts when tabs close).
  const [, setModeTick] = useState(0);
  const [focusComposerReq, setFocusComposerReq] = useState(0);
  // the session's Files (the desktop's sidebar tab) in place of its tab; a file opened from it
  // opens in a tab, which then shows
  const [files, setFiles] = useState(false);
  const activeTab = store.session(id)?.active_tab ?? 0;
  useEffect(() => {
    setFiles(false);
  }, [activeTab]);

  // makes it current at the core, which starts its restored tabs
  useEffect(() => {
    if (app.link.up && store.currentSession !== id) app.run({ type: "focus_session", session: id });
  }, [id, app.link.up]);

  // Guarded horizontal swipe on the session header jumps to the next / previous waiting target.
  useEffect(() => {
    const el = headerRef.current;
    if (!el) return;
    let touch: { x: number; y: number; t: number; multi: boolean } | null = null;
    const onStart = (e: TouchEvent) => {
      if (e.touches.length !== 1) {
        touch = null;
        return;
      }
      const p = e.touches[0];
      touch = { x: p.clientX, y: p.clientY, t: performance.now(), multi: false };
    };
    const onMove = (e: TouchEvent) => {
      if (e.touches.length !== 1 && touch) touch.multi = true;
    };
    const onEnd = (e: TouchEvent) => {
      const cur = touch;
      touch = null;
      if (!cur) return;
      const p = e.changedTouches[0];
      if (!p) return;
      const dir = detectHeaderSwipe({
        startX: cur.x,
        startY: cur.y,
        endX: p.clientX,
        endY: p.clientY,
        elapsedMs: performance.now() - cur.t,
        multiTouch: cur.multi,
      });
      if (dir !== 0) swipeJumpRef.current(dir);
    };
    const onCancel = () => {
      touch = null;
    };
    el.addEventListener("touchstart", onStart, { passive: true });
    el.addEventListener("touchmove", onMove, { passive: true });
    el.addEventListener("touchend", onEnd, { passive: true });
    el.addEventListener("touchcancel", onCancel, { passive: true });
    return () => {
      el.removeEventListener("touchstart", onStart);
      el.removeEventListener("touchmove", onMove);
      el.removeEventListener("touchend", onEnd);
      el.removeEventListener("touchcancel", onCancel);
    };
  }, [!!s]);

  if (!s) {
    return (
      <div class="phone-screen">
        <header class="phone-bar">
          <IconButton icon="back" label="Back" run={() => app.go({ screen: "home" })} />
          <span class="bar-title">Session closed</span>
        </header>
        <p class="empty">This session is closed.</p>
      </div>
    );
  }
  const tabs = store.tabs(s.id);
  // a tapped tab shows at once (wished), as the desktop strip's; the core's focus_tab confirms it
  const shownTab = wished(`ptab:${s.id}`, s.active_tab);
  const tab = tabs.find((t) => t.id === shownTab) ?? tabs[0];
  const w = store.webTitle(s.id);
  const terminal = !!tab && isTerminalTab(tab);
  const activeTabId = tab?.id ?? 0;
  const defaultCompose = isAgentTab(tab);
  const composing = terminal && (composerModes.get(activeTabId) ?? defaultCompose);
  const setComposing = (on: boolean, focus = false) => {
    if (activeTabId) {
      if (on === defaultCompose) composerModes.clear(activeTabId);
      else composerModes.set(activeTabId, on);
      setModeTick((n) => n + 1);
    }
    if (on && focus) setFocusComposerReq((n) => n + 1);
  };
  const hasFiles = !!sessionFilesDir(store, s);
  const panels = sessionPanels(tabs, (t) => store.panels(t));
  const openActions = sessionActionItems(tabs, (t) => store.actionItems(t), activeTabId);
  const panelsBadge = panels.length + openActions.length;
  const nextWaiting = nextWaitingTarget(store.web?.deck, s.id, activeTabId, 1);
  swipeJumpRef.current = (dir: -1 | 1) => {
    const res = nextWaitingTarget(store.web?.deck, s.id, activeTabId, dir);
    if (res.target) focusSession(app, res.target.session, res.target.tab || undefined);
  };

  const menu = (e: MouseEvent) =>
    menuAt(
      app,
      e,
      phoneSessionItems({
        tab,
        terminal: terminal && !files,
        composing,
        smaller: () => setTermFont(termFontSize(true) - 1),
        larger: () => setTermFont(termFontSize(true) + 1),
        copy: () => app.setOverlay({ copy: term.current?.view.screenText() ?? "" }),
        select: () => app.setOverlay({ select: term.current?.view.allText(SELECT_ROWS) ?? "" }),
        compose: () => {
          // still the tap's own handler: the terminal's field takes the focus now, so iOS raises
          // its keyboard; the box takes the focus from it once it shows (the keyboard stays up)
          term.current?.view.showKeyboard();
          setComposing(true, true);
        },
        toggleCompose: () => {
          if (composing) {
            setComposing(false);
          } else {
            term.current?.view.showKeyboard();
            setComposing(true, true);
          }
        },
        closeTab: () => tab && app.run({ type: "close_tab", tab_id: tab.id }),
        closeSession: () => app.run({ type: "close_session", session: s.id }).then((r) => r.ok && app.go({ screen: "home" })),
      }),
    );

  return (
    <div class="phone-screen session">
      <header class="phone-bar" ref={headerRef}>
        <IconButton icon="back" label="Back" run={() => app.go({ screen: "home" })} />
        <div class="bar-text">
          <div class="bar-title">{w?.title ?? s.title}</div>
          <div class="bar-sub">{[w?.chat ? "Chats" : w?.place, store.machineName(s.machine)].filter(Boolean).join(" · ")}</div>
        </div>
        {nextWaiting.target ? (
          <button
            type="button"
            class="phone-next-waiting"
            aria-label="Next waiting session"
            title={`Next waiting (${nextWaiting.count})`}
            onClick={() => focusSession(app, nextWaiting.target!.session, nextWaiting.target!.tab || undefined)}
          >
            <span class="chip-dot waiting" aria-hidden="true" />
            <span>Next{nextWaiting.count > 1 ? ` · ${nextWaiting.count}` : ""}</span>
          </button>
        ) : null}
        {panelsBadge ? <IconButton icon="sidebar-right" label="Panels" badge={panelsBadge} run={() => app.setOverlay({ panels: s.id })} /> : null}
        <IconButton icon="folder" label={files ? "Back to the tab" : "Files"} on={files} run={() => setFiles(!files)} />
        <IconButton icon="more" label="Session menu" run={menu} />
      </header>
      <PhoneStrip s={s} active={tab?.id ?? 0} />
      {tab && !files ? <TabBars tab={tab} /> : null}
      {files ? (
        <div class="phone-term">
          <div class="sidebar phone-files">
            <FilesPanel
              onOpen={() => setFiles(false)}
              onInsertPath={
                composing && tab
                  ? (formatted) => {
                      composerDrafts.appendPath(tab.id, formatted);
                      setFiles(false);
                      return true;
                    }
                  : undefined
              }
            />
          </div>
        </div>
      ) : !tab ? (
        <div class="phone-term">
          <div class="pane-note">No tabs.</div>
        </div>
      ) : terminal ? (
        <PhoneTerminal
          tab={tab}
          term={term}
          compose={composing}
          setCompose={setComposing}
          focusComposerReq={focusComposerReq}
          onPickFile={hasFiles ? () => setFiles(true) : undefined}
        />
      ) : (
        <div class="phone-term">
          {atlasViewOf(tab) ? (
            <AtlasViewPanel view={atlasViewOf(tab)!} phone />
          ) : tabKind(tab) === "changes_tab" ? (
            <ChangesView s={s} tab={tab} />
          ) : fileTabPath(tab) ? (
            <FileTab s={s} tab={tab} path={fileTabPath(tab)} markdown={tabKind(tab) === "markdown_tab"} />
          ) : (
            <div class="pane-note">This tab shows in the Deckhand window.</div>
          )}
        </div>
      )}
      {drawerShown(app.phone, app.overlay, !!store.homeOpen) ? <AtlasPage phone /> : null}
    </div>
  );
}

// A terminal tab on the phone: agent tabs dock the persistent multi-line composer by default (with
// a one-tap Keys toggle to switch to raw terminal typing + full key bar); shell tabs keep raw
// terminal typing (through the terminal's own hidden field: termfield.ts) by default.
export function PhoneTerminal(props: {
  tab: Tab;
  term: { current: TermHandle | null };
  inDrawer?: boolean;
  compose?: boolean;
  setCompose?: (on: boolean, focus?: boolean) => void;
  focusComposerReq?: number;
  onPickFile?: () => void;
}) {
  const app = useApp();
  const { tab, term } = props;
  const agent = isAgentTab(tab);
  const [, setLocalModeTick] = useState(0);
  const [localFocusReq, setLocalFocusReq] = useState(0);
  const controlled = props.compose !== undefined;
  const composing = controlled ? !!props.compose : (composerModes.get(tab.id) ?? agent);
  const focusReq = controlled ? (props.focusComposerReq ?? 0) : localFocusReq;
  const setComposing = (on: boolean, focus = false) => {
    if (controlled) {
      props.setCompose?.(on, focus);
    } else {
      if (on === agent) composerModes.clear(tab.id);
      else composerModes.set(tab.id, on);
      setLocalModeTick((n) => n + 1);
      if (on && focus) setLocalFocusReq((n) => n + 1);
    }
  };

  const [, setDraftTick] = useState(0);
  const draft = composerDrafts.get(tab.id);
  const setTabDraft = (tabId: number, text: string) => {
    composerDrafts.set(tabId, text);
    setDraftTick((n) => n + 1);
  };
  const tabIdRef = useRef(tab.id);
  tabIdRef.current = tab.id;

  const [mods, setMods] = useState({ ctrl: false, alt: false });
  const [scrollBack, setScrollBack] = useState<ScrollBackState>(AT_BOTTOM);
  const [keybarEdge, setKeybarEdge] = useState({ left: false, right: false });
  const modsRef = useRef(mods);
  modsRef.current = mods;
  const field = useRef<HTMLTextAreaElement>(null);
  const keybarRef = useRef<HTMLDivElement>(null);
  const waiting = tabView(app.store, tab).dot === "waiting";
  const covered = covering(app.overlay, drawerShown(app.phone, app.overlay, !!app.store.homeOpen), !!props.inDrawer);

  // Prune drafts and mode overrides for tabs that have closed so neither map leaks.
  useEffect(() => {
    if (!app.store.ready) return;
    const live = new Set<number>([tab.id]);
    for (const s of app.store.openSessions) {
      for (const t of app.store.tabs(s.id)) live.add(t.id);
    }
    composerDrafts.prune(live);
    composerModes.prune(live);
  }, [app.store.version, tab.id]);

  const syncHeight = () => {
    const f = field.current;
    if (!f) return;
    f.style.height = "auto";
    const sh = f.scrollHeight || 0;
    if (sh > 0) {
      const m = composerHeight(sh);
      f.style.height = `${m.height}px`;
      f.style.overflowY = m.overflowY;
    } else {
      f.style.height = "";
      f.style.overflowY = "hidden";
    }
  };
  useEffect(() => {
    if (composing) syncHeight();
  }, [composing, tab.id, draft]);

  // Focus the composer only when explicitly opened (e.g. Compose button, session menu, or Paste fallback),
  // never unexpectedly on initial tab open or tab switch.
  const lastFocusReq = useRef(focusReq);
  useEffect(() => {
    if (focusReq !== lastFocusReq.current) {
      lastFocusReq.current = focusReq;
      if (composing) field.current?.focus();
    }
  }, [focusReq, composing]);

  const syncKeybarEdge = () => {
    const el = keybarRef.current;
    if (!el) return;
    const sw = el.scrollWidth || 0;
    const cw = el.clientWidth || 0;
    const sl = el.scrollLeft || 0;
    const left = sl > 2;
    const right = sw > cw + 2 && sl + cw < sw - 2;
    setKeybarEdge((cur) => (cur.left === left && cur.right === right ? cur : { left, right }));
  };
  useEffect(() => {
    syncKeybarEdge();
    const el = keybarRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(syncKeybarEdge);
    ro.observe(el);
    return () => ro.disconnect();
  }, [waiting, composing, tab.id]);

  const clearMods = () => {
    if (!modsRef.current.ctrl && !modsRef.current.alt) return;
    const next = { ctrl: false, alt: false };
    modsRef.current = next;
    setMods(next);
  };
  useEffect(() => {
    if (composing) clearMods();
  }, [composing]);

  const toggleMod = (k: "ctrl" | "alt") => {
    const next = { ...modsRef.current, [k]: !modsRef.current[k] };
    modsRef.current = next;
    setMods(next);
  };

  const withMods = (b: Uint8Array): Uint8Array => {
    const m = modsRef.current;
    if (!m.ctrl && !m.alt) return b;
    clearMods();
    return applyMods(b, m);
  };
  // a key-bar key: any word the phone keyboard is composing ends first (never sent again after it)
  const input = (b: Uint8Array) => {
    term.current?.view.resetField();
    term.current?.stream.input(b);
  };
  const key = (seq: string) => input(withMods(enc.encode(seq)));
  const arrow = (d: "A" | "B" | "C" | "D") => {
    const m = modsRef.current;
    const mod = m.ctrl ? 5 : m.alt ? 3 : 0;
    clearMods();
    input(enc.encode(mod ? `\x1b[1;${mod}${d}` : term.current?.view.appCursor() ? `\x1bO${d}` : `\x1b[${d}`));
  };
  const send = () => {
    const f = field.current;
    const text = f ? f.value : composerDrafts.get(tab.id);
    const t = term.current;
    const plan = composeSend(text, !!t?.stream.attached, agent);
    if ("noop" in plan) return;
    if ("keep" in plan) return void app.toast(plan.error, true);
    composerDrafts.clear(tab.id);
    setDraftTick((n) => n + 1);
    if (f) {
      f.value = "";
      syncHeight();
    }
    clearMods();
    if (plan.close) setComposing(false);
    if (!t) return;
    if (plan.paste) {
      const sentSerial = app.link.serial;
      t.view.paste(plan.paste); // bracketed when the program asked; out through onInput
      window.setTimeout(() => {
        if (t.stream.attached && app.link.serial === sentSerial) {
          t.view.resetField();
          t.stream.input(enc.encode("\r"));
        } else {
          app.toast("Disconnected before sending Enter — check prompt", true);
        }
      }, 30); // Enter after the paste, apart
    } else {
      t.view.resetField();
      t.stream.input(enc.encode("\r"));
    }
  };
  const insertSlash = () => {
    const f = field.current;
    const cur = f ? f.value : composerDrafts.get(tab.id);
    const focused = !!f && document.activeElement === f;
    const hasSel = typeof f?.selectionStart === "number";
    const start = cur.length === 0 ? 0 : focused && hasSel ? f!.selectionStart : hasSel ? f!.selectionStart : cur.length;
    const end = focused && typeof f?.selectionEnd === "number" ? f!.selectionEnd : start;
    const next = insertTextAt(cur, start, end, "/");
    setTabDraft(tab.id, next.text);
    if (f) {
      f.value = next.text;
      syncHeight();
      if (!focused) f.focus();
      f.setSelectionRange(next.cursor, next.cursor);
    }
  };
  const pasteIntoComposer = async () => {
    const tabId = tab.id;
    const f = field.current;
    const cur = f ? f.value : composerDrafts.get(tabId);
    const focused = !!f && document.activeElement === f;
    const start = focused && typeof f?.selectionStart === "number" ? f.selectionStart : cur.length;
    const end = focused && typeof f?.selectionEnd === "number" ? f.selectionEnd : start;
    const hasClipboard = typeof navigator !== "undefined" && typeof navigator.clipboard?.readText === "function";
    const secure = typeof window !== "undefined" && !!window.isSecureContext;
    const res = await readClipboardForComposer({
      readText: hasClipboard ? () => navigator.clipboard.readText() : null,
      secureContext: secure,
    });
    if (res.kind === "pasted") {
      const base = composerDrafts.get(tabId);
      const next = insertTextAt(base, start, end, res.text);
      setTabDraft(tabId, next.text);
      if (field.current && tabIdRef.current === tabId) {
        field.current.value = next.text;
        syncHeight();
        field.current.focus();
        field.current.setSelectionRange(next.cursor, next.cursor);
      }
      return;
    }
    if (res.kind === "fallback" && tabIdRef.current === tabId) {
      field.current?.focus();
    }
    app.toast(res.message);
  };
  const pasteRaw = async () => {
    const canCompose = true;
    const hasClipboard = typeof navigator !== "undefined" && typeof navigator.clipboard?.readText === "function";
    const secure = typeof window !== "undefined" && !!window.isSecureContext;
    const attached = !!term.current?.stream.attached;
    if (attached && (!secure || !hasClipboard)) {
      // synchronously inside the tap gesture so iOS raises the keyboard for the compose box
      term.current?.view.showKeyboard();
      setComposing(true, true);
    }
    const res = await readClipboardForPaste({
      readText: hasClipboard ? () => navigator.clipboard.readText() : null,
      secureContext: secure,
      attached,
      canCompose,
    });
    if (res.kind === "pasted") {
      clearMods();
      term.current?.view.resetField();
      term.current?.view.paste(res.text);
      return;
    }
    if (res.kind === "fallback" && res.openCompose) {
      setComposing(true, true);
    }
    app.toast(res.message);
  };
  const K = (label: string, fn: () => void, cls = "", aria?: string) => (
    <button key={label} type="button" class={"key " + cls} aria-label={aria ?? label} onPointerDown={(e) => e.preventDefault()} onClick={fn}>
      {label}
    </button>
  );
  const harness = agentTabKind(tab);
  const waitingKeys = (
    <>
      {waitingBarKeys(harness).map((wk) => {
        if (wk.kind === "arrow") return K(wk.label, () => arrow(wk.dir), "", wk.aria);
        if (wk.kind === "ctrl_c") return K(wk.label, () => (clearMods(), input(new Uint8Array([3]))), "", wk.aria);
        return K(wk.label, () => key(wk.seq), wk.wide ? "wide" : "", wk.aria);
      })}
    </>
  );

  return (
    <>
      <div class="phone-term">
        <TermPane
          tabId={tab.id}
          attachable={tab.status !== "not_started"}
          focused
          keyboard={!covered && !composing}
          inDrawer={props.inDrawer}
          armed={() => modsRef.current.ctrl || modsRef.current.alt}
          disarm={clearMods}
          onInput={withMods}
          onScrollBack={setScrollBack}
          handleRef={(h) => (term.current = h)}
        />
        {scrollBack.scrolledUp ? (
          <button
            type="button"
            class={"term-newest" + (tab.status === "exited" ? " above-exited" : "") + (scrollBack.newOutput > 0 ? " has-new" : "")}
            aria-label="Jump to newest output"
            onPointerDown={(e) => e.preventDefault()}
            onClick={() => {
              term.current?.view.stopScroll();
              term.current?.view.scrollToBottom();
            }}
          >
            {newestButtonLabel(scrollBack)}
          </button>
        ) : null}
        {tab.status === "not_started" ? <div class="pane-note over">Starting…</div> : null}
        {tab.status === "exited" ? <ExitedBar tab={tab} /> : null}
      </div>
      {composing ? (
        <>
          {waiting ? (
            <div class={"keybar-wrap waiting-bar" + (keybarEdge.left ? " more-left" : "") + (keybarEdge.right ? " more-right" : "")}>
              <div class="keybar" ref={keybarRef} onScroll={syncKeybarEdge}>
                {waitingKeys}
              </div>
            </div>
          ) : null}
          <div class="composer-bar" role="toolbar" aria-label="Message tools">
            {agent ? (
              <>
                <button type="button" class="composer-pill mono" aria-label="Insert slash command" onPointerDown={(e) => e.preventDefault()} onClick={insertSlash}>
                  /
                </button>
                {props.onPickFile ? (
                  <button type="button" class="composer-pill" aria-label="Insert file path" onPointerDown={(e) => e.preventDefault()} onClick={props.onPickFile}>
                    @ File
                  </button>
                ) : null}
                <button
                  type="button"
                  class="composer-pill mono"
                  aria-label="Shift Tab"
                  onPointerDown={(e) => e.preventDefault()}
                  onClick={() => (clearMods(), input(enc.encode(SHIFT_TAB)))}
                >
                  ⇧Tab
                </button>
              </>
            ) : null}
            <button type="button" class="composer-pill" aria-label="Paste into composer" onPointerDown={(e) => e.preventDefault()} onClick={() => void pasteIntoComposer()}>
              Paste
            </button>
            <button
              type="button"
              class="composer-pill mode-btn"
              aria-label="Switch to terminal keys"
              onPointerDown={(e) => e.preventDefault()}
              onClick={() => setComposing(false)}
            >
              <Icon name="keyboard" size={14} />
              <span>Keys</span>
            </button>
          </div>
          <div class="inputrow composer">
            <textarea
              ref={field}
              class="field input composer-input"
              rows={1}
              value={draft}
              placeholder={agent ? "Message or dictate…" : "Type or dictate…"}
              autocomplete="off"
              autocorrect="on"
              autocapitalize="sentences"
              spellcheck={true}
              enterkeyhint="enter"
              aria-label={agent ? "Message composer" : "Text for the terminal"}
              onInput={(e) => {
                setTabDraft(tab.id, (e.currentTarget as HTMLTextAreaElement).value);
                syncHeight();
              }}
              onKeyDown={(e) => {
                if (isComposerSendKey(e)) {
                  e.preventDefault();
                  send();
                }
              }}
            />
            <button
              type="button"
              class="btn primary send"
              aria-label="Send"
              disabled={agent && draft.trim().length === 0}
              onPointerDown={(e) => e.preventDefault()}
              onClick={send}
            >
              <Icon name="send" size={16} />
            </button>
          </div>
        </>
      ) : (
        <>
          <div class={"keybar-wrap" + (keybarEdge.left ? " more-left" : "") + (keybarEdge.right ? " more-right" : "")}>
            <div class="keybar" ref={keybarRef} onScroll={syncKeybarEdge}>
              {waiting ? (
                waitingKeys
              ) : (
                <>
                  {K("Esc", () => key("\x1b"))}
                  {K("Tab", () => key("\t"))}
                  {K("←", () => arrow("D"), "", "Left")}
                  {K("↓", () => arrow("B"), "", "Down")}
                  {K("↑", () => arrow("A"), "", "Up")}
                  {K("→", () => arrow("C"), "", "Right")}
                  {K("^C", () => (clearMods(), input(new Uint8Array([3]))), "", "Control C")}
                  {K("⇧Tab", () => (clearMods(), input(enc.encode(SHIFT_TAB))), "", "Shift Tab")}
                  {K("Ctrl", () => toggleMod("ctrl"), mods.ctrl ? "on" : "")}
                  {K("Alt", () => toggleMod("alt"), mods.alt ? "on" : "")}
                  {K("Paste", () => void pasteRaw(), "", "Paste from clipboard")}
                </>
              )}
            </div>
          </div>
          <div class="inputrow">
            <button type="button" class="btn show-kb" onPointerDown={(e) => e.preventDefault()} onClick={() => term.current?.view.showKeyboard()}>
              <Icon name="keyboard" size={18} />
              <span>Show keyboard</span>
            </button>
            {agent ? (
              <button
                type="button"
                class={"btn composer-toggle" + (draft ? " has-draft" : "")}
                aria-label="Switch to message composer"
                onPointerDown={(e) => e.preventDefault()}
                onClick={() => {
                  // Keep iOS soft-keyboard activation inside the tap gesture while switching to composer.
                  term.current?.view.showKeyboard();
                  setComposing(true, true);
                }}
              >
                <Icon name="compose" size={16} />
                <span>Compose</span>
              </button>
            ) : null}
          </div>
        </>
      )}
    </>
  );
}

function PhoneStrip({ s, active }: { s: OpenSession; active: number }) {
  const app = useApp();
  const tabs = app.store.tabs(s.id);
  const strip = useRef<HTMLDivElement>(null);
  useEffect(() => {
    strip.current?.querySelector(".tab.on")?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [active]);
  return (
    <div class="tabstrip phone" role="tablist" ref={strip}>
      <div class="tabs-scroll">
        {tabs.map((t) => {
          const v = stripView(app.store, t);
          const h = tabHarness(t);
          const av = atlasViewOf(t);
          const mode = modeBadge(t.kind);
          const inboxBadge = av === "inbox" ? atlasInboxBadge(app.store) : null;
          return (
            <button type="button" role="tab" aria-selected={t.id === active ? "true" : "false"} class={"tab" + (t.id === active ? " on" : "")} onClick={() => {
                app.wish(`ptab:${s.id}`, t.id);
                app.run({ type: "focus_tab", tab_id: t.id });
              }}>
              {v.dot !== "none" ? <StatusMark mark={v.mark} progress={v.progress} /> : null}
              {h && h !== "shell" ? <HarnessIcon harness={h} size={13} /> : null}
              <span class="tab-title">{tabTitle(t)}</span>
              {inboxBadge ? <span class={"tab-badge" + (inboxBadge.warn ? " warn" : "")}>{inboxBadge.label}</span> : null}
              {mode ? <span class={"tab-mode" + (mode.warn ? " warn" : "")}>{mode.label}</span> : null}
            </button>
          );
        })}
        <button type="button" class="icon-btn strip-add" aria-label="New tab" onClick={(e) => menuAt(app, e as unknown as MouseEvent, newTabItems(app, s))}>
          <Icon name="plus" size={16} />
        </button>
      </div>
    </div>
  );
}

// The right column's panels on a phone (the desktop's RightPanels): a sheet over the session, live
// as its agents publish. Folding a panel here is the phone's own (never set_panel_collapsed: the
// Mac's right column keeps its folds).
export function PanelsSheet() {
  const app = useApp();
  const id = app.overlay.panels;
  const folds = useRef(new PanelFolds()).current; // per session
  const [, redraw] = useState(0);
  if (id === null) return null;
  const close = () => app.setOverlay({ panels: null });
  const s = app.store.session(id);
  const tabs = s ? app.store.tabs(s.id) : [];
  const panels = s ? sessionPanels(tabs, (t) => app.store.panels(t)) : [];
  const openActions = s ? sessionActionItems(tabs, (t) => app.store.actionItems(t)) : [];
  return (
    <div class="scrim" onMouseDown={close}>
      <div class="sheet bottom panels-sheet" role="dialog" aria-label="Panels" onMouseDown={(e) => e.stopPropagation()}>
        <div class="sheet-title">Panels</div>
        <div class="panels-scroll">
          {openActions.length > 0 ? (
            <section class="panel action-items-panel">
              <div class="panel-head">
                <span>Action items ({openActions.length})</span>
              </div>
              <p class="muted small action-items-note">
                Answer in Deckhand on your Mac (tap Take Back there while this phone holds the view).
              </p>
              {openActions.map(({ tabId, item }) => (
                <div class="action-item-card" key={`${tabId}:${item.id}`}>
                  <div class="action-item-title">{item.title}</div>
                  {item.context ? <div class="action-item-ctx">{item.context}</div> : null}
                  {item.options && item.options.length > 0 ? (
                    <div class="card-action-chips">
                      {item.options.map((o) => (
                        <span key={o.label} class="card-opt-chip">
                          {o.label}
                        </span>
                      ))}
                    </div>
                  ) : null}
                  {item.default_plan ? <div class="muted small">Default: {item.default_plan}</div> : null}
                </div>
              ))}
            </section>
          ) : null}
          {panels.length === 0 && openActions.length === 0 ? <p class="empty small">The session's agent publishes its todos, subagents and shells here.</p> : null}
          {panels.map((p) => {
            const shut = folds.has(id, p.id);
            const { head, rows } = panelView(p);
            return (
              <section class="panel" key={p.id}>
                <button
                  type="button"
                  class="panel-head"
                  aria-expanded={!shut}
                  onClick={() => {
                    folds.toggle(id, p.id);
                    redraw((n) => n + 1);
                  }}
                >
                  <Icon name={shut ? "chevron-right" : "chevron-down"} size={12} />
                  <span>{head}</span>
                </button>
                {shut
                  ? null
                  : rows.map((r) => (
                      <div class={"panel-row tone-" + (r.tone || "normal") + (r.head ? " head" : "")}>
                        <span>{r.text}</span>
                      </div>
                    ))}
              </section>
            );
          })}
        </div>
        <button type="button" class="btn wide sheet-cancel" onClick={close}>
          Close
        </button>
      </div>
    </div>
  );
}

// Select text on a phone: the terminal's scrollback and screen as plain text in a sheet, where the
// phone's own selection works (touch and hold, drag the handles, the system's Copy), scrolled to
// the newest line. Copy copies what is selected in it, else all of it: the selection is kept as it
// changes, since a tap on the button may clear it first. A terminal's own selection (xterm's) is a
// mouse drag, and a drag on a phone scrolls.
export function SelectSheet() {
  const app = useApp();
  const text = app.overlay.select;
  const pre = useRef<HTMLPreElement>(null);
  const picked = useRef("");
  const [some, setSome] = useState(false);
  useEffect(() => {
    if (text === null) return;
    picked.current = "";
    setSome(false);
    const el = pre.current;
    if (el) el.scrollTop = el.scrollHeight;
    const changed = () => {
      const sel = document.getSelection();
      const inside = !!sel && sel.rangeCount > 0 && !!el && el.contains(sel.anchorNode) && el.contains(sel.focusNode);
      const t = inside ? sel!.toString() : "";
      // a tap outside the text (the button) clears it: keep the last selection until the sheet closes
      if (t || inside) {
        picked.current = t;
        setSome(!!t);
      }
    };
    document.addEventListener("selectionchange", changed);
    return () => document.removeEventListener("selectionchange", changed);
  }, [text]);
  if (text === null) return null;
  const close = () => app.setOverlay({ select: null });
  const copy = () => {
    const what = picked.current || text;
    const done = () => {
      app.toast(picked.current ? "Copied" : "Copied all");
      close();
    };
    if (navigator.clipboard && window.isSecureContext) {
      navigator.clipboard.writeText(what).then(done, () => app.toast("Select the text and use the phone's Copy", true));
      return;
    }
    // not a secure context: the older copy command, from a field holding the text (in this tap)
    const ta = document.createElement("textarea");
    ta.value = what;
    ta.readOnly = true;
    ta.style.cssText = "position:fixed;top:0;left:0;opacity:0;font-size:16px";
    document.body.appendChild(ta);
    ta.focus();
    ta.setSelectionRange(0, what.length);
    const ok = document.execCommand("copy");
    ta.remove();
    if (ok) done();
    else app.toast("Select the text and use the phone's Copy", true);
  };
  return (
    <div class="scrim" onMouseDown={close}>
      <div class="sheet bottom select-sheet" role="dialog" aria-label="Select text" onMouseDown={(e) => e.stopPropagation()}>
        <div class="sheet-title">Select text</div>
        <p class="muted small sheet-body">Touch and hold to select, then Copy.</p>
        <pre ref={pre} class="select-text">{text || " "}</pre>
        <div class="prompt-actions">
          <button type="button" class="btn" onClick={close}>
            Close
          </button>
          <button type="button" class="btn primary" onPointerDown={(e) => e.preventDefault()} onMouseDown={(e) => e.preventDefault()} onClick={copy}>
            {some ? "Copy" : "Copy all"}
          </button>
        </div>
      </div>
    </div>
  );
}
