// The phone's screens (below 760 px): home is the left column full width (or the Deck), a session
// is one tab at a time with a key bar; the phone's keyboard types straight into the terminal, and a
// text box (dictation, autocorrect, a long message) is a one-time compose from the session menu.
// The same components as the desktop underneath.

import { useEffect, useRef, useState } from "preact/hooks";
import { isTerminalTab, tabKind, type OpenSession, type Tab } from "../state.ts";
import { stripView, tabView } from "../status.ts";
import { menuAt, useApp, wished } from "./ctx.ts";
import { HarnessIcon, Icon, StatusMark } from "./icons.tsx";
import { IconButton, Sidebar } from "./Sidebar.tsx";
import { ChangesView } from "./Changes.tsx";
import { Deck } from "./Deck.tsx";
import { JobsPanel } from "./Jobs.tsx";
import { ExitedBar, fileTabPath, newTabItems, tabHarness, tabTitle } from "./Panes.tsx";
import { FilesPanel, FileTab } from "./Files.tsx";
import { covering, setTermFont, termFontSize, TermPane, type TermHandle } from "./Term.tsx";
import { applyMods } from "../phoneinput.ts";
import { agentName, toggleAtlas } from "./Bars.tsx";
import { AtlasPage, AtlasSidebarButton } from "./AtlasPage.tsx";
import { unreadCount } from "./Bell.tsx";
import { TabBars } from "./TabBars.tsx";
import { modeBadge } from "./harness.ts";
import {
  AT_BOTTOM,
  atlasShown,
  composeSend,
  drawerShown,
  newestButtonLabel,
  PanelFolds,
  panelView,
  phoneSessionItems,
  readClipboardForPaste,
  sessionPanels,
  SHIFT_TAB,
  type ScrollBackState,
} from "./phone.ts";

const enc = new TextEncoder();
const SELECT_ROWS = 5000; // Select text: the last rows of the scrollback and the screen

export function PhoneHome() {
  const app = useApp();
  const deck = app.route.screen === "deck";
  const jobs = app.route.screen === "jobs";
  const fleet = app.store.web?.fleet;
  return (
    <div class="phone-screen">
      <header class="phone-bar">
        <span class="brand">Deckhand</span>
        <span class="spacer" />
        <IconButton icon="search" label="Search or run a command" run={() => app.setOverlay({ palette: true })} />
        <IconButton icon="bell" label="Notifications" badge={unreadCount(app)} run={() => app.setOverlay({ bell: true })} />
        <IconButton icon="sliders" label="Settings" run={() => app.go({ screen: "settings" })} />
        {atlasShown(app.store.homeSession, app.store.web) ? (
          <button type="button" class="agent-btn" aria-label={agentName(app)} onClick={() => toggleAtlas(app)}>
            <span class="agent-avatar">{agentName(app)[0]}</span>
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
      {atlasShown(app.store.homeSession, app.store.web) ? <div class="phone-atlas-bar"><AtlasSidebarButton compact /></div> : null}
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
  // the text box: a one-time compose from the session menu (dictation, autocorrect, a long message,
  // iOS Paste), closed once it sends; never a saved mode (phone.ts)
  const [compose, setCompose] = useState(false);
  // the session's Files (the desktop's sidebar tab) in place of its tab; a file opened from it
  // opens in a tab, which then shows
  const [files, setFiles] = useState(false);
  const activeTab = store.session(id)?.active_tab ?? 0;
  useEffect(() => {
    setFiles(false);
    setCompose(false);
  }, [activeTab]);

  // makes it current at the core, which starts its restored tabs
  useEffect(() => {
    if (app.link.up && store.currentSession !== id) app.run({ type: "focus_session", session: id });
  }, [id, app.link.up]);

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
  const panels = sessionPanels(tabs, (t) => store.panels(t));

  const menu = (e: MouseEvent) =>
    menuAt(
      app,
      e,
      phoneSessionItems({
        tab,
        terminal: terminal && !files,
        smaller: () => setTermFont(termFontSize(true) - 1),
        larger: () => setTermFont(termFontSize(true) + 1),
        copy: () => app.setOverlay({ copy: term.current?.view.screenText() ?? "" }),
        select: () => app.setOverlay({ select: term.current?.view.allText(SELECT_ROWS) ?? "" }),
        compose: () => {
          // still the tap's own handler: the terminal's field takes the focus now, so iOS raises
          // its keyboard; the box takes the focus from it once it shows (the keyboard stays up)
          term.current?.view.showKeyboard();
          setCompose(true);
        },
        closeTab: () => tab && app.run({ type: "close_tab", tab_id: tab.id }),
        closeSession: () => app.run({ type: "close_session", session: s.id }).then((r) => r.ok && app.go({ screen: "home" })),
      }),
    );

  return (
    <div class="phone-screen session">
      <header class="phone-bar">
        <IconButton icon="back" label="Back" run={() => app.go({ screen: "home" })} />
        <div class="bar-text">
          <div class="bar-title">{w?.title ?? s.title}</div>
          <div class="bar-sub">{[w?.chat ? "Chats" : w?.place, store.machineName(s.machine)].filter(Boolean).join(" · ")}</div>
        </div>
        {panels.length ? <IconButton icon="sidebar-right" label="Panels" badge={panels.length} run={() => app.setOverlay({ panels: s.id })} /> : null}
        <IconButton icon="folder" label={files ? "Back to the tab" : "Files"} on={files} run={() => setFiles(!files)} />
        <IconButton icon="more" label="Session menu" run={menu} />
      </header>
      <PhoneStrip s={s} active={tab?.id ?? 0} />
      {tab && !files ? <TabBars tab={tab} /> : null}
      {files ? (
        <div class="phone-term">
          <div class="sidebar phone-files">
            <FilesPanel onOpen={() => setFiles(false)} />
          </div>
        </div>
      ) : !tab ? (
        <div class="phone-term">
          <div class="pane-note">No tabs.</div>
        </div>
      ) : terminal ? (
        <PhoneTerminal tab={tab} term={term} compose={compose} setCompose={setCompose} />
      ) : (
        <div class="phone-term">
          {tabKind(tab) === "changes_tab" ? (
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

// A terminal tab on the phone: the terminal, its key bar, and Show keyboard (or the compose box).
// Typing goes straight into the terminal through its own hidden field (termfield.ts): a tap on the
// terminal or Show keyboard focuses it, in the tap's own handler, so iOS raises its keyboard.
export function PhoneTerminal(props: { tab: Tab; term: { current: TermHandle | null }; inDrawer?: boolean; compose?: boolean; setCompose?: (on: boolean) => void }) {
  const app = useApp();
  const { tab, term } = props;
  const [mods, setMods] = useState({ ctrl: false, alt: false });
  const [scrollBack, setScrollBack] = useState<ScrollBackState>(AT_BOTTOM);
  const [keybarEdge, setKeybarEdge] = useState({ left: false, right: false });
  const modsRef = useRef(mods);
  modsRef.current = mods;
  const field = useRef<HTMLTextAreaElement>(null);
  const keybarRef = useRef<HTMLDivElement>(null);
  const waiting = tabView(app.store, tab).dot === "waiting";
  const covered = covering(app.overlay, drawerShown(app.phone, app.overlay, !!app.store.homeOpen), !!props.inDrawer);
  // the compose box takes the focus from the terminal's field once it shows
  useEffect(() => {
    if (props.compose) field.current?.focus();
  }, [props.compose]);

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
  }, [waiting]);

  const clearMods = () => {
    if (!modsRef.current.ctrl && !modsRef.current.alt) return;
    const next = { ctrl: false, alt: false };
    modsRef.current = next;
    setMods(next);
  };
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
    if (!f) return;
    const plan = composeSend(f.value, !!term.current?.stream.attached);
    if ("keep" in plan) return void app.toast(plan.error, true);
    f.value = "";
    clearMods();
    props.setCompose?.(false);
    if (!term.current) return;
    if (plan.paste) {
      term.current.view.paste(plan.paste); // bracketed when the program asked; out through onInput
      window.setTimeout(() => input(enc.encode("\r")), 30); // Enter after the paste, apart
    } else input(enc.encode("\r"));
  };
  const paste = async () => {
    const canCompose = !!props.setCompose;
    const hasClipboard = typeof navigator !== "undefined" && typeof navigator.clipboard?.readText === "function";
    const secure = typeof window !== "undefined" && !!window.isSecureContext;
    const attached = !!term.current?.stream.attached;
    if (attached && canCompose && (!secure || !hasClipboard)) {
      // synchronously inside the tap gesture so iOS raises the keyboard for the compose box
      term.current?.view.showKeyboard();
      props.setCompose?.(true);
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
      props.setCompose?.(true);
    }
    app.toast(res.message);
  };
  const K = (label: string, fn: () => void, cls = "", aria?: string) => (
    <button type="button" class={"key " + cls} aria-label={aria ?? label} onPointerDown={(e) => e.preventDefault()} onClick={fn}>
      {label}
    </button>
  );

  return (
    <>
      <div class="phone-term">
        <TermPane
          tabId={tab.id}
          attachable={tab.status !== "not_started"}
          focused
          keyboard={!covered}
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
      <div class={"keybar-wrap" + (keybarEdge.left ? " more-left" : "") + (keybarEdge.right ? " more-right" : "")}>
        <div class="keybar" ref={keybarRef} onScroll={syncKeybarEdge}>
          {waiting ? (
            <>
              {["1", "2", "3", "y", "n"].map((k) => K(k, () => key(k), "wide"))}
              {K("Enter", () => key("\r"), "wide")}
              {K("Esc", () => key("\x1b"))}
            </>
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
              {K("Paste", () => void paste(), "", "Paste from clipboard")}
            </>
          )}
        </div>
      </div>
      <div class="inputrow">
        {props.compose ? (
          <>
            <IconButton icon="close" label="Close the text box" run={() => props.setCompose?.(false)} />
            <textarea
              ref={field}
              class="field input"
              rows={1}
              placeholder="Type or dictate…"
              autocomplete="off"
              autocapitalize="sentences"
              enterkeyhint="send"
              aria-label="Text for the terminal"
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
                  e.preventDefault();
                  send();
                }
              }}
              onBeforeInput={(e) => {
                // sticky Ctrl or Alt, then a letter typed in the box: that key goes at once
                const ie = e as InputEvent;
                const m = modsRef.current;
                if ((m.ctrl || m.alt) && ie.inputType === "insertText" && ie.data && [...ie.data].length === 1) {
                  e.preventDefault();
                  input(withMods(enc.encode(ie.data)));
                }
              }}
            />
            <button type="button" class="btn primary send" aria-label="Send" onClick={send}>
              <Icon name="send" size={16} />
            </button>
          </>
        ) : (
          <button type="button" class="btn show-kb" onPointerDown={(e) => e.preventDefault()} onClick={() => term.current?.view.showKeyboard()}>
            <Icon name="keyboard" size={18} />
            <span>Show keyboard</span>
          </button>
        )}
      </div>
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
          const mode = modeBadge(t.kind);
          return (
            <button type="button" role="tab" aria-selected={t.id === active ? "true" : "false"} class={"tab" + (t.id === active ? " on" : "")} onClick={() => {
                app.wish(`ptab:${s.id}`, t.id);
                app.run({ type: "focus_tab", tab_id: t.id });
              }}>
              {v.dot !== "none" ? <StatusMark mark={v.mark} progress={v.progress} /> : null}
              {h && h !== "shell" ? <HarnessIcon harness={h} size={13} /> : null}
              <span class="tab-title">{tabTitle(t)}</span>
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
  const panels = s ? sessionPanels(app.store.tabs(s.id), (t) => app.store.panels(t)) : [];
  return (
    <div class="scrim" onMouseDown={close}>
      <div class="sheet bottom panels-sheet" role="dialog" aria-label="Panels" onMouseDown={(e) => e.stopPropagation()}>
        <div class="sheet-title">Panels</div>
        <div class="panels-scroll">
          {panels.length === 0 ? <p class="empty small">The session's agent publishes its todos, subagents and shells here.</p> : null}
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
