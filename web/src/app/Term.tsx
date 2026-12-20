// A terminal in a pane: one xterm.js copy (term.ts) and its stream (termstream.ts), attached to the
// tab the pane shows. Only shown tabs are attached; the core alone answers queries and sizes it.
// A phone's terminal surface adds one context-aware key bar (PhoneTerm); a mirror (a view another pane holds) is
// a read-only live preview that never types, focuses or resizes (TermMirror).

import { useEffect, useRef, useState } from "preact/hooks";
import { createTerm, type Fit, type TermView } from "../term.ts";
import { TermStream } from "../termstream.ts";
import { agentTabKind, ReopenGuard } from "../state.ts";
import { tabView } from "../status.ts";
import { covering, useApp } from "./ctx.ts";
import { Icon } from "./icons.tsx";
import {
  AT_BOTTOM,
  arrowSeq,
  keybarKeys,
  type KeybarKey,
  newestButtonLabel,
  nextScrollBackState,
  readClipboardForPaste,
  SHIFT_TAB,
  type ScrollBackState,
} from "../termkeys.ts";
import { applyMods } from "../phoneinput.ts";
import { TERM_FONT_MAX, TERM_FONT_MIN } from "../termtouch.ts";
import { storageGet, storageSet } from "../ui/dom.ts";

export interface TermHandle {
  view: TermView;
  stream: TermStream;
  phoneAction?: (id: string, current?: () => boolean) => void;
}

// The pane that has the keyboard registers here (window.request term_fit, the key bar).
let focusedHandle: TermHandle | null = null;
export function focusedFit(): Fit | null {
  return focusedHandle?.view.fit() ?? null;
}
// Each shown terminal by its tab: a new terminal's grid is the one its pane fits (term_fit).
const byTab = new Map<number, TermHandle>();
export function termFor(tabId: number): TermView | undefined {
  return byTab.get(tabId)?.view;
}
export function fitFor(tabId: number): Fit | null {
  const h = byTab.get(tabId) ?? focusedHandle;
  return h?.view.fit() ?? null;
}

// A phone's own keyboard (its primary pointer a finger): typing goes through the terminal's field
// (termfield.ts); a stylus phone still counts. A device whose primary pointer is fine (a narrow
// desktop window, a tablet driven by its trackpad) keeps xterm.js's own keyboard handling (Ctrl+V,
// Alt+letter as on the desktop). Looked at again when a pointer comes or goes.
export function touchTyping(): boolean {
  return window.matchMedia("(pointer: coarse)").matches;
}
function useTouchTyping(): boolean {
  const [on, set] = useState(touchTyping);
  useEffect(() => {
    const qs = ["(pointer: coarse)", "(any-pointer: fine)"].map((q) => window.matchMedia(q));
    const f = () => set(touchTyping());
    for (const q of qs) q.addEventListener("change", f);
    return () => {
      for (const q of qs) q.removeEventListener("change", f);
    };
  }, []);
  return on;
}

export function termFontSize(): number {
  const saved = Number(storageGet("deckhand.termFont"));
  if (saved >= TERM_FONT_MIN && saved <= TERM_FONT_MAX) return saved;
  return 13;
}

// Every terminal's text size at once (this browser's choice; 0: back to the default).
const allViews = new Set<TermHandle>();
export function setTermFont(px: number): void {
  if (px) px = Math.max(TERM_FONT_MIN, Math.min(TERM_FONT_MAX, px));
  storageSet("deckhand.termFont", px ? String(px) : "");
  const size = termFontSize();
  for (const t of allViews) {
    t.view.setFontSize(size);
    t.stream.refit();
  }
}

export function TermPane(props: {
  tabId: number;
  attachable: boolean; // the tab has a terminal the core can stream (running, has_term)
  focused: boolean;
  keyboard: boolean; // typing goes straight in (desktop, or a phone's own keyboard through the terminal's field)
  onFocus?: () => void;
  onInput?: (b: Uint8Array) => Uint8Array; // the phone's sticky modifiers
  armed?: () => boolean; // one of them is down for the next typed character
  disarm?: () => void; // let them go
  onScrollBack?: (s: ScrollBackState) => void;
  handleRef?: (h: TermHandle | null) => void;
}) {
  const app = useApp();
  const touch = useTouchTyping();
  const box = useRef<HTMLDivElement>(null);
  const h = useRef<Held | null>(null);
  const [note, setNote] = useState("");
  const latest = useRef(props);
  latest.current = props;
  const light = document.documentElement.dataset.light === "1";
  const look = document.documentElement.dataset.look ?? "";

  // into this pane: a kept one (no snapshot: what it had is still there), else a new copy
  const show = (held: Held) => {
    h.current = held;
    held.input = (b) => {
      const f = latest.current.onInput;
      held.stream.input(f ? f(b) : b);
    };
    held.plain = (b) => held.stream.input(b);
    held.armed = () => !!latest.current.armed?.();
    held.disarm = () => latest.current.disarm?.();
    held.onNote = setNote;
    held.onClosed = () => reopen();
    held.onScrollBack = (s) => latest.current.onScrollBack?.(s);
    setNote(held.note);
    latest.current.onScrollBack?.(held.scrollBack);
    box.current!.appendChild(held.el);
    if (!held.mounted) {
      held.view.mount(held.el); // xterm.js measures its cells in the page
      held.mounted = true;
    }
    held.view.setLight(document.documentElement.dataset.light === "1");
    props.handleRef?.(held);
  };
  // out of this pane: kept attached while it fits the few kept, else let go
  const hide = (keep: boolean) => {
    const held = h.current;
    if (!held) return;
    h.current = null;
    for (const [k, v] of byTab) if (v === held) byTab.delete(k);
    if (focusedHandle === held) focusedHandle = null;
    held.phoneAction = undefined;
    held.onNote = () => {};
    held.onClosed = () => {};
    held.onScrollBack = () => {};
    held.input = () => {};
    held.plain = () => {};
    held.armed = () => false;
    held.disarm = () => {};
    held.el.remove();
    latest.current.onScrollBack?.(AT_BOTTOM);
    props.handleRef?.(null);
    if (keep && held.stream.attached && held.stream.tabId) keepTerm(held, app.phone);
    else dropTerm(held);
  };

  useEffect(() => {
    const ro = new ResizeObserver(() => h.current?.stream.refit());
    ro.observe(box.current!);
    const vis = () => h.current?.stream.focus(document.visibilityState === "visible");
    document.addEventListener("visibilitychange", vis);
    return () => {
      ro.disconnect();
      document.removeEventListener("visibilitychange", vis);
      hide(true); // another session, another layout: kept for coming back
    };
  }, []);

  // the tab's process ran again (Restart) after the core closed its stream: the new terminal
  // (ReopenGuard: bounded, and never stuck); the status change and the close come in either order
  const status = app.store.tab(props.tabId)?.tab.status;
  const latestStatus = useRef(status);
  latestStatus.current = status;
  const reopen = () => {
    const t = h.current;
    if (!t || t.stream.attached || t.stream.tabId !== latest.current.tabId || !app.link.up) return;
    if (t.guard.want(latestStatus.current, latest.current.attachable)) t.stream.reattach();
  };
  useEffect(() => {
    h.current?.guard.status(status);
    reopen();
  }, [status]);

  // the tab it shows; again after the link came back (a fresh channel and snapshot)
  const linkUp = app.link.up;
  const linkSerial = app.link.serial;
  useEffect(() => {
    if (!linkUp) dropKept(); // their channels went with the link
    let t = h.current;
    if (t && t.stream.tabId !== props.tabId && t.stream.tabId) {
      hide(true);
      t = null;
    }
    if (!t) {
      const kept = takeKept(props.tabId);
      show(kept ?? newHeld(app, app.phone));
      t = h.current!;
      if (kept) {
        // shown again as it was: its grid is this pane's, it has the keyboard back
        if (document.visibilityState === "visible") t.stream.focus(true);
        t.stream.refit(true);
      }
    }
    for (const [k, v] of byTab) if (v === t) byTab.delete(k);
    byTab.set(props.tabId, t);
    if (!props.attachable) {
      t.stream.detach();
      return;
    }
    if (!linkUp) return;
    if (t.stream.tabId === props.tabId && t.stream.attached) return;
    if (t.stream.tabId === props.tabId) t.stream.reattach();
    else t.stream.attach(props.tabId);
  }, [props.tabId, props.attachable, linkUp, linkSerial]);

  useEffect(() => {
    const t = h.current;
    if (!t) return;
    if (props.focused) focusedHandle = t;
    // a phone types through the terminal's own field (termfield.ts), the desktop through xterm.js
    t.view.setKeyboard(props.focused && props.keyboard, app.phone && touch);
  }, [props.focused, props.keyboard, props.tabId, app.phone, touch]);

  // a touch scroll in a TUI sends what the wheel would only into the pane typed into, and not
  // while one of the page's sheets is over it (a coast stops). setCovered blocks stdin & blurs when
  // covered and re-enables stdin on uncover without stealing focus from newly opened inputs.
  const covered = covering(app.overlay);
  const reports = props.focused && !covered;
  useEffect(() => {
    h.current?.view.setCovered(covered);
    h.current?.view.setScrollReports(reports);
    h.current?.view.setPinch(app.phone && reports);
  }, [covered, reports, props.tabId, app.phone]);

  useEffect(() => {
    h.current?.view.setLight(light);
  }, [light, look]);

  return (
    <div class="term-host" onMouseDown={() => latest.current.onFocus?.()}>
      <div class="term" ref={box} />
      {note ? <div class="term-note">{note}</div> : null}
    </div>
  );
}

// Bundled Actions sheet intents target the displayed tab, never a kept terminal.
export function phoneTermAction(id: string, tabId: number, current?: () => boolean): void {
  const handle = byTab.get(tabId);
  if (handle && handle === focusedHandle && (!current || current())) handle.phoneAction?.(id, current);
}

const enc = new TextEncoder();
const SELECT_ROWS = 5000;
export function PhoneTerm(props: { tabId: number; attachable: boolean; focused: boolean; onFocus?: () => void }) {
  const app = useApp();
  const term = useRef<TermHandle | null>(null);
  const [keyboard, setKeyboard] = useState(false);
  const [mods, setModsState] = useState({ ctrl: false, alt: false });
  const modsRef = useRef(mods);
  const [scrollBack, setScrollBack] = useState<ScrollBackState>(AT_BOTTOM);
  const tab = app.store.tab(props.tabId)?.tab;
  const harness = agentTabKind(tab);
  const waiting = !!tab && (tab.waiting || tabView(app.store, tab).dot === "waiting");
  const setMods = (m: { ctrl: boolean; alt: boolean }) => {
    modsRef.current = m;
    setModsState(m);
  };
  const clearMods = () => {
    if (modsRef.current.ctrl || modsRef.current.alt) setMods({ ctrl: false, alt: false });
  };
  const withMods = (b: Uint8Array): Uint8Array => {
    const m = modsRef.current;
    if (!m.ctrl && !m.alt) return b;
    clearMods();
    return applyMods(b, m);
  };
  const input = (b: Uint8Array) => {
    term.current?.view.resetField();
    term.current?.stream.input(b);
  };
  const key = (seq: string) => input(withMods(enc.encode(seq)));
  const plain = (seq: string) => (clearMods(), input(enc.encode(seq)));
  const arrow = (d: "A" | "B" | "C" | "D") => {
    const m = modsRef.current;
    clearMods();
    input(enc.encode(arrowSeq(d, m, !!term.current?.view.appCursor())));
  };
  const paste = async (current?: () => boolean) => {
    const target = term.current;
    const serial = app.link.serial;
    const clip = typeof navigator !== "undefined" ? navigator.clipboard : undefined;
    const res = await readClipboardForPaste({
      readText: clip?.readText ? () => clip.readText() : null,
      secureContext: !!window.isSecureContext,
      attached: !!term.current?.stream.attached,
    });
    if (res.kind !== "pasted") return app.toast(res.message);
    // Clipboard permission may outlive both the terminal and control of the view.
    if (!target || target !== term.current || serial !== app.link.serial || !target.stream.attached || (current && !current())) return;
    clearMods();
    target.view.resetField();
    target.view.paste(res.text); // bracketed when the program asked; out through onInput
  };

  useEffect(clearMods, [props.tabId, waiting]);
  const action = (id: string, current?: () => boolean) => {
    switch (id) {
      case "term_copy": return app.setOverlay({ copy: term.current?.view.screenText() ?? "" });
      case "term_select": return app.setOverlay({ select: term.current?.view.allText(SELECT_ROWS) ?? "" });
      case "term_interrupt": return plain("\x03");
      case "term_paste": return void paste(current);
    }
  };
  const press = (k: KeybarKey) => {
    switch (k.kind) {
      case "modifier": return setMods({ ...modsRef.current, [k.mod]: !modsRef.current[k.mod] });
      case "arrow": return arrow(k.dir);
      case "ctrl_c": return plain("\x03");
      case "paste": return void paste();
      case "seq": return waiting || k.seq === SHIFT_TAB ? plain(k.seq) : key(k.seq);
    }
  };
  const toggle = () => {
    if (keyboard) term.current?.view.blur();
    else term.current?.view.showKeyboard();
    setKeyboard(!keyboard);
  };
  return (
    <div class="phone-term-wrap">
      <div class="phone-term" onFocusIn={() => setKeyboard(true)} onFocusOut={() => setKeyboard(false)}>
        <TermPane
          tabId={props.tabId}
          attachable={props.attachable}
          focused={props.focused}
          keyboard={true}
          onFocus={props.onFocus}
          armed={() => modsRef.current.ctrl || modsRef.current.alt}
          disarm={clearMods}
          onInput={withMods}
          onScrollBack={setScrollBack}
          handleRef={(h) => {
            term.current = h;
            if (h) h.phoneAction = action;
            else setKeyboard(false);
          }}
        />
        {scrollBack.scrolledUp ? (
          <button
            type="button"
            class={"term-newest" + (scrollBack.newOutput > 0 ? " has-new" : "")}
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
      </div>
      <div class="keybar" role="toolbar" aria-label={waiting ? "Quick replies" : "Terminal keys"}>
        {keybarKeys({ waiting, harness }).map((k) => {
          const on = k.kind === "modifier" ? mods[k.mod] : undefined;
          const style = k.kind === "ctrl_c" ? "error" : k.kind === "arrow" || k.label === "↵" ? "arrow-key"
            : waiting && "123yn".includes(k.label) ? "waiting" : k.label.length > 3 ? "wide" : "";
          return <button key={k.label} type="button" class={`key ${style}${on ? " on" : ""}`} aria-label={k.aria ?? k.label}
            aria-pressed={on} onPointerDown={(e) => e.preventDefault()} onClick={() => press(k)}>{k.label}</button>;
        })}
        <button type="button" class={"key toggle" + (keyboard ? " hide" : "")} aria-label={keyboard ? "Hide keyboard" : "Show keyboard"}
          onPointerDown={(e) => e.preventDefault()} onClick={toggle}>
          {keyboard ? "Hide" : null}<Icon name="keyboard" size={17} />
        </button>
      </div>
    </div>
  );
}

// ---- a mirror: a read-only live preview ----
// A view another pane holds (Fleet Peek on another session's agent): its own stream on its own
// channel, read-only (termstream.ts): output shows, nothing goes back. No key, paste, wheel
// report or focus report is sent and it never asks for term.resize (the holding pane sizes the
// terminal); it never takes the keyboard and is never kept for later.
export function TermMirror(props: { tabId: number }) {
  const app = useApp();
  const box = useRef<HTMLDivElement>(null);
  const [note, setNote] = useState("");
  const linkUp = app.link.up;
  const linkSerial = app.link.serial;
  useEffect(() => {
    if (!props.tabId || !linkUp) return;
    const el = document.createElement("div");
    el.className = "term-fill";
    const view = createTerm({ light: document.documentElement.dataset.light === "1", fontSize: termFontSize() });
    const stream = new TermStream(app.link, view, true);
    box.current!.appendChild(el);
    view.mount(el);
    view.setKeyboard(false);
    view.setScrollReports(false);
    view.setPinch(false);
    view.onLink((url) => app.setOverlay({ link: url }));
    stream.events((e) => setNote(e.kind === "error" ? "No terminal for this tab yet." : e.kind === "closed" ? "This tab's terminal closed." : ""));
    stream.attach(props.tabId);
    return () => {
      stream.dispose();
      view.dispose();
      el.remove();
    };
  }, [props.tabId, linkUp, linkSerial]);
  return (
    <div class="term-host term-mirror" role="region" aria-label="Read-only preview of another pane's terminal">
      <div class="term" ref={box} />
      <span class="term-mirror-badge">Read-only preview</span>
      {note ? <div class="term-note">{note}</div> : null}
    </div>
  );
}

// ---- kept terminals ----
// A pane that shows another tab, or goes (another session, another layout), keeps its terminal
// attached here, the last few only: showing that tab again needs no snapshot, and its scrollback
// is all there. Kept ones still take their tab's output (credit as on screen), never the keyboard;
// past the few, the oldest is detached and dropped (shown again: a fresh snapshot, as before).
interface Held extends TermHandle {
  el: HTMLDivElement;
  mounted: boolean;
  note: string;
  onNote: (s: string) => void;
  onClosed: () => void; // the core closed the stream (the process went)
  guard: ReopenGuard; // attaching again after a close
  input: (b: Uint8Array) => void;
  plain: (b: Uint8Array) => void;
  armed: () => boolean;
  disarm: () => void;
  scrollBack: ScrollBackState;
  onScrollBack: (s: ScrollBackState) => void;
}

const KEEP_DESKTOP = 6;
const KEEP_PHONE = 3;
const kept = new Map<number, Held>(); // tab id → its terminal, oldest first

function newHeld(app: ReturnType<typeof useApp>, phone: boolean): Held {
  const el = document.createElement("div");
  el.className = "term-fill";
  const view = createTerm({ light: document.documentElement.dataset.light === "1", fontSize: termFontSize() });
  const stream = new TermStream(app.link, view);
  const held: Held = {
    view,
    stream,
    el,
    mounted: false,
    note: "",
    onNote: () => {},
    onClosed: () => {},
    guard: new ReopenGuard(),
    input: () => {},
    plain: () => {},
    armed: () => false,
    disarm: () => {},
    scrollBack: AT_BOTTOM,
    onScrollBack: () => {},
  };
  view.onInput((b) => held.input(b));
  view.onPlainInput((b) => held.plain(b));
  view.onArmed(() => held.armed());
  view.onDisarm(() => held.disarm());
  view.onScrollInput((b) => held.stream.input(b)); // only while shown: kept ones have reports off
  view.onScrollState((s) => {
    const next = nextScrollBackState(held.scrollBack, s ? { kind: "scroll", ...s } : { kind: "reset" });
    if (next !== held.scrollBack) {
      held.scrollBack = next;
      held.onScrollBack(next);
    }
  });
  view.onOutput((lines) => {
    const next = nextScrollBackState(held.scrollBack, { kind: "output", lines });
    if (next !== held.scrollBack) {
      held.scrollBack = next;
      held.onScrollBack(next);
    }
  });
  view.onPinch((px) => setTermFont(px));
  view.onLink((url) => app.setOverlay({ link: url }));
  stream.events((e) => {
    held.note = e.kind === "error" ? "No terminal for this tab yet." : e.kind === "closed" ? "This tab's terminal closed." : "";
    held.onNote(held.note);
    if (e.kind === "live") held.guard.live();
    if (e.kind === "closed") held.onClosed();
  });
  allViews.add(held);
  return held;
}

function keepTerm(held: Held, phone: boolean): void {
  held.view.setKeyboard(false);
  held.view.setScrollReports(false);
  held.view.setPinch(false);
  held.stream.focus(false);
  const tab = held.stream.tabId;
  const old = kept.get(tab);
  if (old && old !== held) dropTerm(old);
  kept.delete(tab);
  kept.set(tab, held);
  const max = phone ? KEEP_PHONE : KEEP_DESKTOP;
  for (const [k, v] of kept) {
    if (kept.size <= max) break;
    kept.delete(k);
    dropTerm(v);
  }
}

function takeKept(tab: number): Held | null {
  const held = kept.get(tab) ?? null;
  kept.delete(tab);
  if (held && !held.stream.attached) {
    dropTerm(held);
    return null;
  }
  return held;
}

function dropTerm(held: Held): void {
  allViews.delete(held);
  held.stream.dispose();
  held.view.dispose();
  held.el.remove();
}

function dropKept(): void {
  for (const v of kept.values()) dropTerm(v);
  kept.clear();
}
