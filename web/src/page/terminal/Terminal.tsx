// The terminal of the tab on the screen. Where the user's first pointer is a finger, a row of keys stands under it, and a field to
// write in with the phone's own corrections and dictation.

import type { ComponentChildren } from "preact";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "preact/hooks";
import { textSizeKey } from "../../app/ctx.ts";
import { Icon } from "../../app/icons.tsx";
import type { TabId } from "../../net/protocol.ts";
import { composerHeight, composeSend, isComposerSendKey, keybarKeys, newestButtonLabel, readClipboardForPaste, SHIFT_TAB, type KeybarKey } from "../../termkeys.ts";
import { Button, cx, FIELD } from "../../ui/kit.tsx";
import { watch } from "../app/browser.ts";
import { usePage, useViews } from "../app/context.ts";
import type { Parts } from "../parts.ts";
import { tabName } from "../screens/look.tsx";
import { change } from "../store/drafts.ts";
import { agentOf } from "../store/select.ts";
import { useStore } from "../use.ts";
import { fontSize, setFontSize, terminalsOf } from "./ofpage.ts";
import type { Terminal as Its } from "./terminal.ts";

const FINGER = "(pointer: coarse)";
/** Drawn again when a mouse or a keyboard comes or goes. */
function useFinger(): boolean {
  const [is, set] = useState(() => window.matchMedia(FINGER).matches);
  useEffect(() => {
    const all = [FINGER, "(any-pointer: fine)"].map((it) => window.matchMedia(it)), looks = () => set(all[0].matches);
    all.forEach((it) => it.addEventListener("change", looks));
    return () => all.forEach((it) => it.removeEventListener("change", looks));
  }, []);
  return is;
}

export const Terminal: Parts["Terminal"] = ({ core, tab, isShown }) => {
  const terminals = terminalsOf(usePage()), store = useStore(core.shown, (it) => it.welcome?.store_epoch), isFinger = useFinger();
  // (in another store the same id is another tab)
  const it = useMemo(() => terminals.of(tab), [terminals, tab, store]);
  const isLive = useStore(core.shown, ({ link }) => link.is === "live"), stands = useStore(it.state, (now) => now), place = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    place.current!.append(it.screen.el);
    it.screen.mount();
    terminals.shows(it);
    const room = new ResizeObserver(() => it.resized());
    room.observe(place.current!);
    return () => {
      room.disconnect();
      it.looked(false);
      it.screen.takes("none");
      it.screen.el.remove();
      terminals.hides(it);
    };
  }, [it]);
  // Whoever has the keyboard decides the size for everybody: not under a sheet, and not in a window behind others.
  useLayoutEffect(() => {
    const isVisible = () => document.visibilityState === "visible";
    return watch(() => it.looked(isVisible(), isVisible() && isShown && document.hasFocus()), [document, "visibilitychange"], [window, "focus", "blur"]);
  }, [it, isShown]);
  useLayoutEffect(() => it.screen.takes(!isShown || !isLive ? "none" : isFinger ? "field" : "keys"), [it, isShown, isLive, isFinger]);
  // A tab that comes to the screen has the keyboard. One that was only covered gets it back if nobody else took it.
  const last = useRef<typeof it | null>(null);
  useEffect(() => {
    if (!isShown || !isLive || isFinger) return;
    if (last.current !== it || !document.activeElement || document.activeElement === document.body) it.screen.focus();
    last.current = it;
  }, [it, isShown, isLive, isFinger]);
  useEffect(() => {
    const presses = (event: KeyboardEvent) => {
      const by = textSizeKey(event);
      if (by === null) return;
      event.preventDefault(); // (the browser would make the whole page larger)
      setFontSize(by && fontSize() + by);
    };
    window.addEventListener("keydown", presses, true);
    return () => window.removeEventListener("keydown", presses, true);
  }, []);
  return (
    <div class="flex min-h-0 min-w-0 flex-1 flex-col">
      <div class={cx("relative min-h-0 flex-1 bg-base", isFinger && "phone-term")}>
        <div class="term" ref={place} />
        {stands.is === "on" ? null : (
          <div class="absolute inset-0 flex flex-col items-center justify-center gap-3 bg-base p-6 text-center text-secondary" role="status">
            <p>{stands.is === "gone" ? stands.why : "Opening…"}</p>
            {stands.is === "gone" ? <Button onClick={() => it.again()}>Reconnect</Button> : null}
          </div>
        )}
        {isFinger ? <Newest it={it} /> : null}
      </div>
      {isFinger ? <Keys it={it} tab={tab} /> : null}
    </div>
  );
};

/** The way back to what is printed now. */
function Newest({ it }: { it: Its }) {
  const back = useStore(it.screen.state, (now) => now.back);
  if (!back.scrolledUp) return null;
  const look = back.newOutput > 0 ? "border-focus text-accent-text" : "border-default text-primary";
  return (
    <button type="button" aria-label="Jump to newest output" onPointerDown={keepsKeyboard} onClick={() => it.screen.toEnd()} class={cx("absolute bottom-3 right-3 z-4 inline-flex min-h-11 min-w-11 animate-rise cursor-pointer touch-manipulation items-center rounded-full border bg-elevated px-4 text-md font-semibold shadow-medium", look)}>
      {newestButtonLabel(back)}
    </button>
  );
}

// ---- under it

const SELECT_ROWS = 5000;
const keepsKeyboard = (event: Event) => event.preventDefault();
/** `keepsKeyboard`: pressing it doesn't take the phone's keyboard away. */
function Key({ label, isOn, look = "bg-subtle text-secondary", onClick, children }: { label: string; isOn?: boolean; look?: string; onClick: () => void; children: ComponentChildren }) {
  return (
    <button type="button" aria-label={label} aria-pressed={isOn} onPointerDown={keepsKeyboard} onClick={onClick} class={cx("inline-flex h-11 min-h-11 min-w-11 shrink-0 cursor-pointer select-none touch-manipulation items-center justify-center rounded-md px-3 text-md active:bg-active", look)}>
      {children}
    </button>
  );
}

/** The keys that a phone's keyboard lacks. If the program waits for the user, the answers that it may want are there instead. */
function Keys({ it, tab }: { it: Its; tab: TabId }) {
  const page = usePage(), { screen } = it, held = useStore(screen.state, (now) => now);
  const [hasKeyboard, setKeyboard] = useState(false), [isWriting, setWriting] = useState(false);
  const isWaiting = useViews((views) => views.tabs?.[tab]?.mark === "waiting"), harness = useViews((views) => agentOf(views, tab)?.harness);
  useEffect(() => {
    // (the field of the terminal is not one of Preact's)
    const looks = (event: Event) => setKeyboard(event.type === "focusin");
    for (const type of ["focusin", "focusout"]) screen.el.addEventListener(type, looks);
    return () => {
      setKeyboard(false);
      ["focusin", "focusout"].forEach((type) => screen.el.removeEventListener(type, looks));
    };
  }, [screen]);
  useEffect(() => screen.lets(), [screen, isWaiting]);
  const pastes = async () => {
    const to = () => (it.canType() && screen.input !== "none" ? it.on : null), had = to(), { clipboard } = navigator;
    const got = await readClipboardForPaste({ readText: clipboard?.readText && (() => clipboard.readText()), secureContext: window.isSecureContext, attached: had !== null });
    if (got.kind !== "pasted") return page.says(got.message);
    // (the browser may have asked the user first, for as long as they like)
    if (to() !== had) return page.says("Nothing was pasted: this terminal has changed meanwhile.", true);
    screen.paste(got.text);
  };
  const presses = (key: KeybarKey) => {
    switch (key.kind) {
      case "modifier": return screen.holds(key.mod);
      case "arrow": return screen.arrow(key.dir);
      case "ctrl_c": return screen.key("\x03", true);
      case "paste": return void pastes();
      case "seq": return screen.key(key.seq, isWaiting || key.seq === SHIFT_TAB);
    }
  };
  const look = (key: KeybarKey) => (key.kind === "modifier" && held[key.mod] ? "bg-accent-primary text-on-accent" : key.kind === "ctrl_c" ? "bg-subtle text-danger" : isWaiting ? "bg-warning-subtle text-warning" : "bg-subtle text-primary");
  return (
    <>
      {isWriting ? <Writes key={tab} it={it} tab={tab} /> : null}
      <div class="flex shrink-0 items-center gap-1 border-t border-default bg-panel px-1 py-1">
        <div class="flex min-w-0 flex-1 gap-1 overflow-x-auto overscroll-x-contain [scrollbar-width:none]" role="toolbar" aria-label={isWaiting ? "Quick replies" : "Terminal keys"}>
          {keybarKeys({ waiting: isWaiting, harness: harness === "antigravity" ? "agy" : harness }).map((key) => (
            <Key key={key.label} label={key.aria ?? key.label} isOn={key.kind === "modifier" ? held[key.mod] : undefined} look={look(key)} onClick={() => presses(key)}>{key.label}</Key>
          ))}
          <Key label="Text smaller" onClick={() => setFontSize(fontSize() - 1)}>A−</Key>
          <Key label="Text larger" onClick={() => setFontSize(fontSize() + 1)}>A+</Key>
          <Key label="Select text" onClick={() => page.asks({ is: "select", text: screen.text(SELECT_ROWS) })}>Select</Key>
          <Key label="Reconnect this terminal" onClick={() => it.again()}><Icon name="reload" /></Key>
          <Key label="Scroll to the newest output" onClick={() => screen.toEnd()}><Icon name="down" /></Key>
        </div>
        <Key label="Write a message" isOn={isWriting} look={isWriting ? "bg-selected text-primary" : undefined} onClick={() => setWriting(!isWriting)}><Icon name="compose" /></Key>
        <Key label={hasKeyboard ? "Hide keyboard" : "Show keyboard"} look={hasKeyboard ? "bg-selected text-primary" : undefined} onClick={() => (hasKeyboard ? screen.blur() : screen.focus())}><Icon name="keyboard" /></Key>
      </div>
    </>
  );
}

/** Text that goes there as one paste, with Enter after it. Until then it is the page's: it outlasts this field, and its tab. */
function Writes({ it, tab }: { it: Its; tab: TabId }) {
  const page = usePage(), { drafts } = page, text = useStore(drafts, (all) => all.get(tab)?.text ?? ""), area = useRef<HTMLTextAreaElement>(null);
  const title = useViews((views) => { const row = views.tabs?.[tab]; return row ? tabName(row)(views) : ""; });
  const writes = (text: string) => change(drafts, tab, { of: { terminal: tab }, title, chosen: [], text, isSending: false, mayBeSent: false, isOver: false });
  const sends = () => {
    const plan = composeSend(text, it.canType());
    if ("error" in plan) page.says(plan.error, true);
    if (!("paste" in plan)) return;
    if (it.screen.paste(plan.paste, Uint8Array.of(13))) change(drafts, tab, null);
  };
  useEffect(() => area.current!.focus(), []);
  useLayoutEffect(() => {
    const { style } = area.current!;
    style.height = "auto";
    const { height, overflowY } = composerHeight(area.current!.scrollHeight);
    [style.height, style.overflowY] = [`${height}px`, overflowY];
  }, [text]);
  return (
    <div class="flex shrink-0 items-end gap-1 border-t border-default bg-panel p-1">
      <textarea ref={area} class={cx(FIELD, "resize-none")} rows={1} aria-label="Message" placeholder="Message…" value={text} onInput={(event) => writes(event.currentTarget.value)} onKeyDown={(event) => isComposerSendKey(event) && (event.preventDefault(), sends())} />
      <button type="button" aria-label="Send" disabled={!text.trim()} onPointerDown={keepsKeyboard} onClick={sends} class="inline-flex h-11 min-w-11 shrink-0 cursor-pointer touch-manipulation items-center justify-center rounded-md bg-accent-primary px-3 text-on-accent active:bg-active disabled:opacity-50"><Icon name="send" /></button>
    </div>
  );
}
