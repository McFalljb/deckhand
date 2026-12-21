// A terminal in a pane: one xterm.js copy (term.ts) and its stream (termstream.ts), attached to the
// tab the pane shows. Only shown tabs are attached; the core alone answers queries and sizes it.
// On a touch screen a key bar and a text box stand under it (TouchTerm).

import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import type { ComponentChildren } from "preact";
import { createTerm, type Fit, type TermView } from "../term.ts";
import { TermStream } from "../termstream.ts";
import { ReopenGuard } from "../state.ts";
import { tabRow } from "../store/select.ts";
import { useApp } from "../store/hooks.ts";
import { FIELD } from "../ui/kit.tsx";
import { covering, useClient } from "./ctx.ts";
import { Icon } from "./icons.tsx";
import {
  AT_BOTTOM,
  arrowSeq,
  composeSend,
  composerHeight,
  isComposerSendKey,
  keybarKeys,
  type KeybarKey,
  newestButtonLabel,
  nextScrollBackState,
  readClipboardForPaste,
  SHIFT_TAB,
  type ScrollBackState,
  TabMemo,
} from "../termkeys.ts";
import { applyMods } from "../phoneinput.ts";
import { stillMine } from "../store/connection.ts";
import { TERM_FONT_MAX, TERM_FONT_MIN } from "../termtouch.ts";
import { storageGet, storageSet } from "../ui/dom.ts";
import type { Client } from "../net/client.ts";

export interface TermHandle {
  view: TermView;
  stream: TermStream;
}

// The pane that has the keyboard registers here (window.request term_fit, the key bar).
let focusedHandle: TermHandle | null = null;
export function focusedFit(): Fit | null {
  return focusedHandle?.view.fit() ?? null;
}
// Each shown terminal by its tab: a new terminal's grid is the one its pane fits (term_fit).
const byTab = new Map<number, TermHandle>();
export function fitFor(tabId: number): Fit | null {
  const h = byTab.get(tabId) ?? focusedHandle;
  return h?.view.fit() ?? null;
}
// Every terminal in the page's look now (theme.ts applyLook).
export function rethemeTerms(): void {
  for (const t of allViews) t.view.retheme();
}

// A phone's own keyboard (its primary pointer a finger): typing goes through the terminal's field
// (termfield.ts); a stylus phone still counts. A device whose primary pointer is fine (a narrow
// desktop window, a tablet driven by its trackpad) keeps xterm.js's own keyboard handling (Ctrl+V,
// Alt+letter as on the desktop). Looked at again when a pointer comes or goes.
export function touchTyping(): boolean {
  return window.matchMedia("(pointer: coarse)").matches;
}
export function useTouchTyping(): boolean {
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
  const client = useClient();
  const touch = useTouchTyping();
  const box = useRef<HTMLDivElement>(null);
  const h = useRef<Held | null>(null);
  const [note, setNote] = useState("");
  const latest = useRef(props);
  latest.current = props;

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
    props.handleRef?.(held);
  };
  // out of this pane: kept attached while it fits the few kept, else let go
  const hide = (keep: boolean) => {
    const held = h.current;
    if (!held) return;
    h.current = null;
    for (const [k, v] of byTab) if (v === held) byTab.delete(k);
    if (focusedHandle === held) focusedHandle = null;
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
    if (keep && held.stream.attached && held.stream.tabId) keepTerm(held, touch);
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
  const status = useApp((s) => tabRow(props.tabId)(s)?.status);
  const latestStatus = useRef(status);
  latestStatus.current = status;
  const reopen = () => {
    const t = h.current;
    if (!t || t.stream.attached || t.stream.tabId !== latest.current.tabId || !client.link.up) return;
    if (t.guard.want(latestStatus.current, latest.current.attachable)) t.stream.reattach();
  };
  useEffect(() => {
    h.current?.guard.status(status);
    reopen();
  }, [status]);

  // the tab it shows; again after the link came back (a fresh channel and snapshot)
  const linkUp = useApp((s) => s.connection.phase === "up");
  const linkSerial = client.link.serial;
  useEffect(() => {
    if (!linkUp) dropKept(); // their channels went with the link
    let t = h.current;
    if (t && t.stream.tabId !== props.tabId && t.stream.tabId) {
      hide(true);
      t = null;
    }
    if (!t) {
      const kept = takeKept(props.tabId);
      show(kept ?? newHeld(client));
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
    // a touch screen types through the terminal's own field (termfield.ts), the desktop through xterm.js
    t.view.setKeyboard(props.focused && props.keyboard, touch);
  }, [props.focused, props.keyboard, props.tabId, touch]);

  // a touch scroll in a TUI sends what the wheel would only into the pane typed into, and not
  // while one of the page's sheets is over it (a coast stops). setCovered blocks stdin & blurs when
  // covered and re-enables stdin on uncover without stealing focus from newly opened inputs.
  const covered = useApp((s) => covering(s.ui));
  const reports = props.focused && !covered;
  useEffect(() => {
    h.current?.view.setCovered(covered);
    h.current?.view.setScrollReports(reports);
    h.current?.view.setPinch(touch && reports);
  }, [covered, reports, props.tabId, touch]);

  return (
    <div class="absolute inset-0 bg-base" onMouseDown={() => latest.current.onFocus?.()}>
      <div class="term" ref={box} />
      {note ? <div class="absolute inset-0 grid place-items-center bg-base p-6 text-center text-secondary">{note}</div> : null}
    </div>
  );
}

// ---- a touch screen's terminal ----
// Its keys are always in reach: a row that scrolls sideways, each key 44 px, with the keyboard and
// the text box pinned at its end. A waiting agent's quick replies take the row's place.
const enc = new TextEncoder();
const SELECT_ROWS = 5000;
const KEY = "inline-flex h-11 min-h-11 min-w-11 shrink-0 cursor-pointer select-none touch-manipulation items-center justify-center rounded-md px-3 text-md active:bg-active";
const hold = (e: Event) => e.preventDefault(); // the terminal keeps the keyboard
const drafts = new TabMemo<string>(); // unsent text per tab

export function TouchTerm(props: { tabId: number; attachable: boolean }) {
  const client = useClient();
  const term = useRef<TermHandle | null>(null);
  const [keyboard, setKeyboard] = useState(false);
  const [mods, setModsState] = useState({ ctrl: false, alt: false });
  const modsRef = useRef(mods);
  const [scrollBack, setScrollBack] = useState<ScrollBackState>(AT_BOTTOM);
  const [composing, setComposing] = useState(false);
  const harness = useApp((s) => tabRow(props.tabId)(s)?.harness);
  const waiting = useApp((s) => !!tabRow(props.tabId)(s)?.waiting);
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
  const paste = async () => {
    const target = term.current;
    const { epoch } = client.state.connection;
    const serial = client.link.serial;
    const clip = navigator.clipboard;
    const res = await readClipboardForPaste({
      readText: clip?.readText ? () => clip.readText() : null,
      secureContext: !!window.isSecureContext,
      attached: !!target?.stream.attached,
    });
    if (res.kind !== "pasted") return client.toast(res.message);
    // the clipboard's permission question may outlive the terminal, and this page's hold of the view
    if (!target || target !== term.current || serial !== client.link.serial || !target.stream.attached || !stillMine(client.state.connection, epoch)) return;
    clearMods();
    target.view.resetField();
    target.view.paste(res.text); // bracketed when the program asked; out through onInput
  };
  useEffect(clearMods, [props.tabId, waiting]);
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
  // text goes once as a paste, then Enter apart
  const send = (text: string): boolean => {
    const t = term.current;
    const plan = composeSend(text, !!t?.stream.attached);
    if ("error" in plan) client.toast(plan.error, true);
    if (!("paste" in plan)) return false;
    clearMods();
    t!.view.paste(plan.paste);
    t!.stream.input(enc.encode("\r"));
    return true;
  };
  return (
    <div class="flex min-h-0 min-w-0 flex-1 flex-col">
      <div class="phone-term relative min-h-0 flex-1" onFocusIn={() => setKeyboard(true)} onFocusOut={() => setKeyboard(false)}>
        <TermPane
          tabId={props.tabId}
          attachable={props.attachable}
          focused
          keyboard
          armed={() => modsRef.current.ctrl || modsRef.current.alt}
          disarm={clearMods}
          onInput={withMods}
          onScrollBack={setScrollBack}
          handleRef={(h) => {
            term.current = h;
            if (!h) setKeyboard(false);
          }}
        />
        {scrollBack.scrolledUp ? (
          <button
            type="button"
            class={"absolute bottom-3 right-3 z-4 inline-flex min-h-11 min-w-11 animate-rise cursor-pointer touch-manipulation items-center rounded-full border bg-elevated px-4 text-md font-semibold shadow-medium " + (scrollBack.newOutput > 0 ? "border-focus text-accent-text" : "border-default text-primary")}
            aria-label="Jump to newest output"
            onPointerDown={hold}
            onClick={() => {
              term.current?.view.stopScroll();
              term.current?.view.scrollToBottom();
            }}
          >
            {newestButtonLabel(scrollBack)}
          </button>
        ) : null}
      </div>
      {composing ? <Composer key={props.tabId} tabId={props.tabId} send={send} /> : null}
      <div class="flex shrink-0 items-center gap-1 border-t border-default bg-panel px-1 py-1">
        <div class="flex min-w-0 flex-1 gap-1 overflow-x-auto overscroll-x-contain [scrollbar-width:none]" role="toolbar" aria-label={waiting ? "Quick replies" : "Terminal keys"}>
          {keybarKeys({ waiting, harness: harness ?? null }).map((k) => {
            const on = k.kind === "modifier" ? mods[k.mod] : undefined;
            const ink = on ? "bg-accent-primary text-on-accent" : k.kind === "ctrl_c" ? "bg-subtle text-danger" : waiting ? "bg-warning-subtle text-warning" : "bg-subtle text-primary";
            return <button key={k.label} type="button" class={`${KEY} ${ink}`} aria-label={k.aria ?? k.label} aria-pressed={on} onPointerDown={hold} onClick={() => press(k)}>{k.label}</button>;
          })}
          <TermKey label="Text smaller" onClick={() => setTermFont(termFontSize() - 1)}>A−</TermKey>
          <TermKey label="Text larger" onClick={() => setTermFont(termFontSize() + 1)}>A+</TermKey>
          <TermKey label="Select text" onClick={() => client.overlay({ select: term.current?.view.allText(SELECT_ROWS) ?? "" })}>Select</TermKey>
          <TermKey label="Reconnect this terminal" onClick={() => term.current?.stream.reattach()}><Icon name="reload" /></TermKey>
          <TermKey label="Scroll to the newest output" onClick={() => term.current?.view.scrollToBottom()}><Icon name="down" /></TermKey>
        </div>
        <button type="button" class={`${KEY} ${composing ? "bg-selected text-primary" : "bg-subtle text-secondary"}`} aria-label="Write a message" aria-pressed={composing} onClick={() => setComposing(!composing)}>
          <Icon name="compose" />
        </button>
        <button type="button" class={`${KEY} ${keyboard ? "bg-selected text-primary" : "bg-subtle text-secondary"}`} aria-label={keyboard ? "Hide keyboard" : "Show keyboard"} onPointerDown={hold} onClick={toggle}>
          <Icon name="keyboard" />
        </button>
      </div>
    </div>
  );
}

function TermKey(props: { label: string; onClick: () => void; children: ComponentChildren }) {
  return <button type="button" class={`${KEY} bg-subtle text-secondary`} aria-label={props.label} onPointerDown={hold} onClick={props.onClick}>{props.children}</button>;
}

// A box the phone's own dictation and autocorrect work in.
function Composer({ tabId, send }: { tabId: number; send: (text: string) => boolean }) {
  const [text, setText] = useState(drafts.get(tabId) ?? "");
  const area = useRef<HTMLTextAreaElement>(null);
  const write = (t: string) => {
    drafts.set(tabId, t);
    setText(t);
  };
  const go = () => {
    if (send(text)) write("");
  };
  useEffect(() => area.current?.focus(), []);
  useLayoutEffect(() => {
    const el = area.current!;
    el.style.height = "auto";
    const { height, overflowY } = composerHeight(el.scrollHeight);
    el.style.height = `${height}px`;
    el.style.overflowY = overflowY;
  }, [text]);
  return (
    <div class="flex shrink-0 items-end gap-1 border-t border-default bg-panel p-1">
      <textarea
        ref={area}
        class={FIELD + " resize-none"}
        rows={1}
        aria-label="Message"
        placeholder="Message…"
        value={text}
        onInput={(e) => write(e.currentTarget.value)}
        onKeyDown={(e) => isComposerSendKey(e) && (e.preventDefault(), go())}
      />
      <button type="button" class={`${KEY} bg-accent-primary text-on-accent disabled:opacity-50`} aria-label="Send" disabled={!text.trim()} onPointerDown={hold} onClick={go}>
        <Icon name="send" />
      </button>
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
const KEEP_TOUCH = 3;
const kept = new Map<number, Held>(); // tab id → its terminal, oldest first

function newHeld(client: Client): Held {
  const el = document.createElement("div");
  el.className = "term-fill";
  const view = createTerm({ fontSize: termFontSize() });
  const stream = new TermStream(client.link, view);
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
  view.onLink((url) => client.overlay({ link: url }));
  stream.events((e) => {
    held.note = e.kind === "error" ? "No terminal for this tab yet." : e.kind === "closed" ? "This tab's terminal closed." : "";
    held.onNote(held.note);
    if (e.kind === "live") held.guard.live();
    if (e.kind === "closed") held.onClosed();
  });
  allViews.add(held);
  return held;
}

function keepTerm(held: Held, touch: boolean): void {
  held.view.setKeyboard(false);
  held.view.setScrollReports(false);
  held.view.setPinch(false);
  held.stream.focus(false);
  const tab = held.stream.tabId;
  const old = kept.get(tab);
  if (old && old !== held) dropTerm(old);
  kept.delete(tab);
  kept.set(tab, held);
  const max = touch ? KEEP_TOUCH : KEEP_DESKTOP;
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
