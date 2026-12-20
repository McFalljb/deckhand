// The page: a thin shell around the core's UI tree (uitree/Host.tsx), the same on a desktop and a
// phone (the tree's profile follows the 760 px line). The shell owns only what no tree may: pairing,
// the link's state (reconnecting, another device has the view, disconnected), the emergency
// recovery when the core serves no tree this page can draw, the protected confirmation bar (outside
// the tree, above every layer it draws), a link or text the core hands the page, this browser's
// own settings (push notifications, unpair) and toasts. One Preact tree; state renders at most
// once a frame.

import { render } from "preact";
import { useEffect, useMemo, useReducer, useRef, useState } from "preact/hooks";
import { pairKey, unpair, whoami } from "../api.ts";
import { Link, type LinkStatus, type WindowRequest } from "../link.ts";
import { currentPushEnv, disablePush, enablePush, fetchPushConfig, pushSupportState, sendTestPush, type PushSupportState } from "../push.ts";
import { pairScreen } from "../ui/pair.ts";
import { UiTreeClient } from "../uitree/store.ts";
import { InspectUI } from "../uitree/InspectUI.tsx";
import { UiTreeHost } from "../uitree/Host.tsx";
import { HandoffGuard } from "../uitree/inspector.ts";
import { AppCtx, IS_MAC, NO_OVERLAY, textSizeKey, useApp, type App, type Overlay, type ToastAction } from "./ctx.ts";
import { listenRoutes, PendingRoute, takeRoute } from "./nav.ts";
import { editorPalette } from "../uitree/WebEditor.tsx";
import { fitFor, focusedFit, phoneTermAction, setTermFont, termFontSize, termFor } from "./Term.tsx";
import { TERM_FONT_MAX, TERM_FONT_MIN } from "../termtouch.ts";
import { Icon } from "./icons.tsx";
import tile from "../../../assets/icon/deckhand.svg";

const PHONE = "(max-width: 760px), (orientation: landscape) and (pointer: coarse) and (max-height: 570px)";

// away's n: each time it is shown (its key: a new one starts with its button not busy)
export type Screen = { kind: "pair" } | { kind: "away"; n: number; title: string; text: string; button: string; act: () => void } | { kind: "main" };
let awayShown = 0;

export interface ToastItem {
  id: number;
  text: string;
  err: boolean;
  action?: ToastAction;
}

export function start(root: HTMLElement) {
  render(<Root />, root);
}

function Root() {
  const [, tick] = useReducer((x: number) => x + 1, 0);
  const [screen, setScreen] = useState<Screen>({ kind: "main" });
  const [reconnecting, setReconnecting] = useState(false);
  const [overlay, setOverlayState] = useState<Overlay>(NO_OVERLAY);
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const [phone, setPhone] = useState(() => window.matchMedia(PHONE).matches);
  const toastId = useRef(0);

  const toast = (text: string, err = false, action?: ToastAction) => {
    const id = ++toastId.current;
    const drop = () => setToasts((t) => t.filter((x) => x.id !== id));
    // an action (Undo) runs once and takes its toast away; it stays a while longer
    const act = action && { label: action.label, run: () => (drop(), action.run()) };
    setToasts((t) => [...t.slice(-2), { id, text, err, action: act }]);
    window.setTimeout(drop, act ? 8000 : err ? 6000 : 3000);
  };

  const link = useMemo(
    () =>
      new Link({
        status: (s: LinkStatus) => onStatus(s),
        toast: (text, err) => toast(text, err),
        request: (req) => onRequest(req),
        up: () => {
          if (ui.supported) ui.start(); // ask for the tree (again after a reconnect)
          tick(0);
        },
      }),
    [],
  );
  const ui = useMemo(
    () =>
      new UiTreeClient(link, {
        profile: () => (window.matchMedia(PHONE).matches ? "compact" : "desktop"),
        viewport: () => {
          const scale = Math.max(1, parseFloat(getComputedStyle(document.documentElement).fontSize) / 16);
          return { w: Math.floor(window.innerWidth / scale), h: Math.floor(window.innerHeight / scale), scale: window.devicePixelRatio || 1 };
        },
        paletteDevice(id, tab, doc, line) {
          switch (id) {
            case "inspect_ui": return setOverlayState((o) => ({ ...o, inspect: !o.inspect }));
            case "text_reset": return setTermFont(0);
            case "text_bigger": return setTermFont(termFontSize() + 1);
            case "text_smaller": return setTermFont(termFontSize() - 1);
            case "term_copy":
            case "term_select":
            case "term_interrupt":
            case "term_paste": {
              const epoch = guard.epoch;
              return phoneTermAction(id, tab, () => guard.current(epoch) && ui.controlled);
            }
            case "term_find": {
              const text = window.prompt("Find in terminal");
              if (text && !termFor(tab)?.findText(text)) toast("No matching terminal text");
              return;
            }
            case "term_prev_prompt":
            case "term_next_prompt":
              if (!termFor(tab)?.jumpPrompt(id === "term_prev_prompt")) toast("No shell prompt in that direction");
              return;
            case "goto_symbol":
              if (!editorPalette(id, tab, doc, line)) toast("Symbol not available");
              return;
            case "goto_line": {
              const line = window.prompt("Go to line");
              if (line && !editorPalette(id, tab, doc, Number(line))) toast("No such line");
              return;
            }
            case "find_in_file":
            case "toggle_wrap":
              if (!editorPalette(id, tab, doc)) toast("Editor not available");
          }
        },
      }),
    [link],
  );
  // the view's owner on this page: the tree's sends and a notification's destination follow it
  const guard = useMemo(() => new HandoffGuard(ui.controlled), [ui]);
  const route = useMemo(() => new PendingRoute(), []);
  useEffect(() => ui.subscribe(() => tick(0)), [ui]);
  useEffect(() => ui.setProfile(phone ? "compact" : "desktop"), [phone]);

  function onStatus(s: LinkStatus) {
    setReconnecting(s.kind === "reconnecting");
    // handoff: a page without the view sends no UI events; only a user's take gives it back (link.ts)
    if (s.kind === "up") ui.setControlled(true);
    else if (s.kind === "displaced" || s.kind === "stopped" || s.kind === "unpaired") ui.setControlled(false);
    // the user's take: the guard gives the view back once the link has it (HandoffGuard)
    const take = () => {
      guard.requestTakeBack();
      link.takeBack();
    };
    switch (s.kind) {
      case "up":
        setScreen((x) => (x.kind === "away" ? { kind: "main" } : x));
        break;
      case "displaced":
        // by "": this Mac's window has the view (it took it back, or it was there when this page
        // connected on its own: a connect never takes it from the Mac without the user)
        setScreen({
          kind: "away",
          n: ++awayShown,
          title: s.by || "Your Mac is showing these sessions",
          text: s.by
            ? "Your sessions keep running. Take them back to show them here (the other window lets go)."
            : "Your sessions keep running. View them here to show them in this browser (the Mac window lets go).",
          button: s.by ? "Take back" : "View here",
          act: take,
        });
        break;
      case "unpaired":
        setScreen({ kind: "pair" });
        break;
      case "stopped":
        // Try again is the user's: it takes the view here, from the Mac's window too
        setScreen({ kind: "away", n: ++awayShown, title: "Disconnected", text: s.why, button: "Try again here", act: take });
        break;
    }
    tick(0);
  }

  function onRequest(req: WindowRequest): Record<string, unknown> | null {
    switch (req.op) {
      case "term_fit": {
        const f = typeof req.tab_id === "number" ? fitFor(req.tab_id) : focusedFit();
        return f ? { ok: true, cols: f.cols, rows: f.rows, cell: [f.cellW, f.cellH] } : null;
      }
      case "clipboard_set":
        if (typeof req.text === "string") setOverlayState((o) => ({ ...o, copy: req.text }));
        return { ok: true };
      case "open_url":
        if (typeof req.text === "string") setOverlayState((o) => ({ ...o, link: req.text }));
        return { ok: true };
      case "notify":
        toast([req.text, req.message].filter(Boolean).join(": "));
        return { ok: true };
    }
    return null; // not a browser's: answered {ok:false}
  }

  // state → a render at most once a frame
  useEffect(() => {
    let queued = false;
    return link.store.subscribe(() => {
      if (queued) return;
      queued = true;
      requestAnimationFrame(() => {
        queued = false;
        tick(0);
      });
    });
  }, []);

  // the phone's width, its visible height (the keyboard takes part of it), a notification's
  // destination (the hash the page opened at, a hashchange, the service worker's message)
  useEffect(() => {
    const mq = window.matchMedia(PHONE);
    const onMq = () => setPhone(mq.matches);
    route.offer(location.hash);
    const unlisten = listenRoutes(window, navigator.serviceWorker, (hash) => {
      route.offer(hash);
      tick(0);
    });
    mq.addEventListener("change", onMq);
    const vv = () => {
      const v = window.visualViewport;
      const height = v?.height ?? window.innerHeight;
      document.documentElement.style.setProperty("--vvh", `${height}px`);
      document.documentElement.dataset.kbd = height <= 570 ? "1" : "0";
      document.documentElement.style.setProperty("--vvtop", `${v ? Math.max(0, v.offsetTop) : 0}px`);
    };
    window.visualViewport?.addEventListener("resize", vv);
    window.visualViewport?.addEventListener("scroll", vv);
    let timer: ReturnType<typeof setTimeout>;
    const resize = () => {
      clearTimeout(timer);
      timer = setTimeout(() => ui.resize(), 120);
    };
    window.addEventListener("resize", resize);
    window.addEventListener("resize", vv);
    vv();
    // terminal text size: ⌘= ⌘- ⌘0 (Ctrl+Shift off a Mac), never the page's zoom
    const onKey = (e: KeyboardEvent) => {
      if (guard.owner && ui.controlled && ui.tree && e.code === "KeyU" && e.altKey && (IS_MAC ? e.metaKey : e.ctrlKey) && !e.shiftKey) {
        e.preventDefault();
        e.stopPropagation();
        if (!e.repeat) setOverlayState((o) => ({ ...o, inspect: !o.inspect }));
        return;
      }
      if (guard.owner && ui.paletteKey(e, IS_MAC)) {
        e.preventDefault();
        e.stopPropagation();
        return;
      }
      const d = textSizeKey(e);
      if (d === null) return;
      e.preventDefault();
      setTermFont(d && termFontSize() + d);
    };
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      mq.removeEventListener("change", onMq);
      window.visualViewport?.removeEventListener("resize", vv);
      window.visualViewport?.removeEventListener("scroll", vv);
      clearTimeout(timer);
      window.removeEventListener("resize", resize);
      window.removeEventListener("resize", vv);
      unlisten();
    };
  }, []);

  // start: a page with its key opens the link at once (whoami alongside: it renews the cookie, and
  // the link's refused hello asks it again); one without asks first (paired? else the pair screen)
  useEffect(() => {
    const keyed = !!pairKey();
    if (keyed) link.start();
    (async () => {
      const w = await whoami();
      if (w && !w.paired) setScreen({ kind: "pair" });
      else if (!keyed) link.start(); // unreachable: the link keeps trying and says so
    })();
    return () => link.dispose();
  }, [link]);

  useAppearance(link.store.settings.appearance, link.store.settings.theme);

  const app: App = {
    link,
    store: link.store,
    phone,
    ui,
    async run(command: object) {
      const r = await link.run(command);
      // needs_confirmation by the user: it waits in the confirmation bar, from state
      if (!r.ok && r.error !== "needs_confirmation" && r.error !== "not connected") toast(r.error || "That did not work", true);
      return r;
    },
    toast,
    overlay,
    setOverlay: (o) => setOverlayState((x) => ({ ...x, ...o })),
    fit: focusedFit,
    unpair: () =>
      unpairBrowser({
        unpair,
        toast,
        reload: () => {
          location.hash = "";
          location.reload();
        },
      }),
  };

  // a notification's destination, once this page has the view (never by a reconnect alone)
  guard.follow(ui.controlled);
  useEffect(() => {
    const cmd = takeRoute(route, screen.kind === "main" && link.up && link.store.ready && !!ui.tree && ui.controlled && guard.owner, window);
    if (cmd) void app.run(cmd);
  });

  return (
    <Shell
      app={app}
      screen={screen}
      reconnecting={reconnecting}
      toasts={toasts}
      guard={guard}
      onPaired={() => {
        setScreen({ kind: "main" });
        startPaired(guard, link);
      }}
    />
  );
}

// Just paired (again, in this page too): the user wants the sessions here, so the link starts with
// their take and the guard gives this page the view once the link has it (an unpair before lost it).
export function startPaired(guard: HandoffGuard, link: { start(take: boolean): void }): void {
  guard.requestTakeBack();
  link.start(true);
}

// Unpair this browser: the page reloads (to the pair screen) only once the server let go; a failure
// says so and leaves the page as it is (still paired, the sheet open).
export async function unpairBrowser(d: { unpair: () => Promise<boolean>; toast: (text: string, err: boolean) => void; reload: () => void }): Promise<boolean> {
  const ok = await d.unpair();
  if (ok) d.reload();
  else d.toast("Could not unpair this browser: check the connection and try again", true);
  return ok;
}

// What the page draws for a screen: pairing, another device has the view, or the tree; the
// confirmation bar, the page's sheets and toasts over it.
export function Shell(props: { app: App; screen: Screen; reconnecting: boolean; toasts: ToastItem[]; guard: HandoffGuard; onPaired: () => void }) {
  const { app, screen } = props;
  return (
    <AppCtx.Provider value={app}>
      {screen.kind === "pair" ? (
        <PairHost onPaired={props.onPaired} />
      ) : screen.kind === "away" ? (
        <Away key={screen.n} s={screen} />
      ) : (
        <Main guard={props.guard} reconnecting={props.reconnecting} />
      )}
      {props.reconnecting && screen.kind === "main" ? (
        <div class="status-line" role="status" aria-live="polite">
          <Icon name="mark_offline" />
          Reconnecting… Controls are unavailable.
        </div>
      ) : null}
      {screen.kind !== "pair" ? <DeviceButton /> : null}
      {screen.kind === "main" ? <ConfirmBar /> : null}
      <LinkSheet />
      <CopySheet />
      <SelectSheet />
      {screen.kind !== "pair" ? <DeviceSheet /> : null}
      <Toasts items={props.toasts} />
    </AppCtx.Provider>
  );
}

// The look's light or dark variant: the user's setting, "system" following this browser.
function useAppearance(mode: unknown, look: unknown) {
  const [, tick] = useReducer((x: number) => x + 1, 0);
  useEffect(() => {
    const mq = window.matchMedia("(prefers-color-scheme: light)");
    mq.addEventListener("change", tick);
    return () => mq.removeEventListener("change", tick);
  }, []);
  const m = String(mode ?? "system");
  const el = document.documentElement;
  el.dataset.look = String(look ?? "graphite");
  if (m === "light" || m === "dark") el.dataset.appearance = m;
  else delete el.dataset.appearance;
  el.dataset.light = m === "light" || (m !== "dark" && window.matchMedia("(prefers-color-scheme: light)").matches) ? "1" : "0";
}

function PairHost({ onPaired }: { onPaired: () => void }) {
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    box.current!.replaceChildren(pairScreen(onPaired));
  }, []);
  return <div class="pair-host" ref={box} />;
}

function Away({ s }: { s: Extract<Screen, { kind: "away" }> }) {
  const [busy, setBusy] = useState(false);
  const displaced = useApp().link.status.kind === "displaced";
  return (
    <div class="away">
      <div class="away-box">
        {displaced && <img class="handoff-art" src={tile} alt="" width="126" height="126" />}
        <h1>{s.title}</h1>
        <p class="muted">{s.text}</p>
        <button
          type="button"
          class="btn primary wide"
          disabled={busy}
          onClick={() => {
            setBusy(true);
            s.act();
          }}
        >
          {busy ? "Connecting…" : s.button}
        </button>
      </div>
    </div>
  );
}

// Why the page shows its emergency recovery instead of the tree ("" none): a core that serves no
// tree (no ui_tree_v1), one whose tree this page cannot read (api_mismatch: a reload brings the
// current page), whose UI host could not start (host_unavailable), or no tree yet and the last
// ui.full refused (malformed, a chunk out of order: refused).
export type RecoveryWhy = "" | "unsupported" | "api_mismatch" | "host_unavailable" | "refused";
export function recoveryWhy(ui: UiTreeClient | undefined): RecoveryWhy {
  if (!ui || !ui.supported) return "unsupported";
  if (ui.reset === "api_mismatch" || ui.reset === "host_unavailable") return ui.reset;
  if (!ui.tree && ui.error) return "refused";
  return "";
}

// Paired and up: the core's tree, desktop or compact, and nothing else of the page's own; until it
// comes, a line saying so; when no tree can come, the emergency recovery.
export function Main(props: { guard?: HandoffGuard; reconnecting?: boolean }) {
  const app = useApp();
  const ui = app.ui;
  const remembered = useRef(0);
  if (!app.store.ready) return <div class="loading">Connecting…</div>;
  const why = recoveryWhy(ui);
  if (why) return <Recovery why={why} />;
  if (!ui!.tree) return <div class="loading">Loading the interface…</div>;
  const stale = props.reconnecting || app.store.stale || app.link.status.kind === "reconnecting";
  return (
    <div class={"main-shell" + (stale ? " stale" : "")} inert={stale} aria-busy={stale}>
      <UiTreeHost client={ui!} guard={props.guard} />
      {app.overlay.inspect && ui!.controlled && props.guard?.owner && !stale &&
        <InspectUI tree={ui!.tree} remembered={remembered} close={() => app.setOverlay({ inspect: false })} />}
    </div>
  );
}

const RECOVERY: Record<Exclude<RecoveryWhy, "">, { title: string; text: (host: string) => string }> = {
  unsupported: {
    title: "This Deckhand needs an update",
    text: (host) => `The Deckhand Core on ${host} does not serve the interface this page draws. Update Deckhand there, then reload this page. Your sessions keep running.`,
  },
  api_mismatch: {
    title: "This page is out of date",
    text: (host) => `The interface on ${host} is newer than this page. Reload the page to get the current one. Your sessions keep running.`,
  },
  host_unavailable: {
    title: "The interface could not start",
    text: (host) => `Deckhand's interface could not start on ${host}. Your sessions keep running, and anything waiting for your approval still shows below.`,
  },
  refused: {
    title: "The interface did not load",
    text: (host) => `This page could not read the interface ${host} sent. Try again, or reload the page. Your sessions keep running.`,
  },
};

// The minimal recovery the page owns (no Lua): what happened, and the way back.
function Recovery({ why }: { why: Exclude<RecoveryWhy, ""> }) {
  const app = useApp();
  const host = app.store.machines.find((m) => m.no === 0)?.name || "your Mac";
  const r = RECOVERY[why];
  const retry = why === "host_unavailable" || why === "refused";
  return (
    <div class="away recovery" role="alert">
      <div class="away-box">
        <h1>{r.title}</h1>
        <p class="muted">{r.text(host)}</p>
        {retry ? (
          <button type="button" class="btn primary wide" onClick={() => app.ui?.start()}>
            Try again
          </button>
        ) : null}
        <button type="button" class={"btn wide" + (retry ? "" : " primary")} onClick={() => location.reload()}>
          Reload page
        </button>
      </div>
    </div>
  );
}

// ---- protected: the confirmation bar ----
// The oldest confirmation waiting for the user (another caller's command that asks first). Drawn by
// the page outside the tree and above every layer it draws (app.css .confirm-bar): no mod can cover
// or imitate it.
export function ConfirmBar() {
  const app = useApp();
  const list = app.store.confirmations;
  const c = list[0];
  if (!c) return null;
  const more = list.length > 1 ? ` (+${list.length - 1})` : "";
  const token = c.token;
  return (
    <div class="confirm-bar" role="alertdialog" aria-label="Confirm">
      <Icon name="alert" size={16} class="waiting-ink" />
      <div class="confirm-text">{c.summary + more}</div>
      <button type="button" class="btn" onClick={() => app.run({ type: "cancel_confirmation", token })}>
        Cancel
      </button>
      <button
        type="button"
        class="btn primary"
        onClick={() => {
          // never confirm what replaced the one the user read
          if (app.store.confirmations[0]?.token !== token) return;
          if (!c.command || typeof c.command !== "object") {
            app.toast("This needs a newer page to confirm: cancel it, or confirm it at the Mac", true);
            return;
          }
          // its answer (errors as the core words them: app.run's toast)
          void app.run({ ...c.command, confirm: token });
        }}
      >
        Confirm
      </button>
    </div>
  );
}

export function Toasts({ items }: { items: ToastItem[] }) {
  return (
    <div class="toasts" role="status" aria-live="polite">
      {items.map((t) => (
        <div class={"toast" + (t.err ? " err" : "") + (t.action ? " has-act" : "")} key={t.id}>
          {t.action ? <span class="toast-text">{t.text}</span> : t.text}
          {t.action ? <button type="button" class="btn small toast-act" onClick={t.action.run}>{t.action.label}</button> : null}
        </div>
      ))}
    </div>
  );
}

// A link from a terminal: shown, opened only on a tap (a program printed it, not the user).
function LinkSheet() {
  const app = useApp();
  const url = app.overlay.link;
  if (!url) return null;
  const close = () => app.setOverlay({ link: null });
  let safe = "";
  try {
    const u = new URL(url);
    if (u.protocol === "http:" || u.protocol === "https:") safe = u.href;
  } catch {
    /* not a URL */
  }
  return (
    <div class="scrim" onMouseDown={close}>
      <div class={"sheet" + (app.phone ? " bottom" : "")} onMouseDown={(e) => e.stopPropagation()}>
        <div class="sheet-title">Open this link?</div>
        <p class="sheet-url">{url}</p>
        <div class="prompt-actions">
          <button type="button" class="btn" onClick={() => app.setOverlay({ link: null, copy: url })}>
            Copy
          </button>
          {safe ? (
            <a class="btn primary" href={safe} target="_blank" rel="noopener noreferrer" onClick={close}>
              Open
            </a>
          ) : null}
        </div>
      </div>
    </div>
  );
}

// No async clipboard on a page that is not a secure context: the text, selected, with a Copy
// button (execCommand works on a tap); it can always be copied by hand.
function CopySheet() {
  const app = useApp();
  const text = app.overlay.copy;
  const area = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    area.current?.select();
  }, [text]);
  if (text === null) return null;
  const close = () => app.setOverlay({ copy: null });
  return (
    <div class="scrim" onMouseDown={close}>
      <div class={"sheet" + (app.phone ? " bottom" : "")} onMouseDown={(e) => e.stopPropagation()}>
        <div class="sheet-title">Copy</div>
        <textarea ref={area} class="field copy-area" readOnly value={text} rows={6} />
        <div class="prompt-actions">
          <button type="button" class="btn" onClick={close}>
            Close
          </button>
          <button
            type="button"
            class="btn primary"
            onClick={() => {
              const done = () => {
                app.toast("Copied");
                close();
              };
              if (navigator.clipboard && window.isSecureContext) {
                navigator.clipboard.writeText(text).then(done, () => app.toast("Select the text and copy it by hand", true));
                return;
              }
              area.current?.select();
              if (document.execCommand("copy")) done();
              else app.toast("Select the text and copy it by hand", true);
            }}
          >
            Copy
          </button>
        </div>
      </div>
    </div>
  );
}

// A terminal's text to select from (PhoneTerm's Select text: a drag on a phone's terminal scrolls,
// it never selects). Copy copies what is selected in it, else all of it; the selection is kept as
// it changes, since the tap on Copy may clear it first.
function SelectSheet() {
  const app = useApp();
  const text = app.overlay.select;
  const pre = useRef<HTMLPreElement>(null);
  const picked = useRef("");
  useEffect(() => {
    if (text === null) return;
    picked.current = "";
    const el = pre.current;
    if (el) el.scrollTop = el.scrollHeight; // the newest line
    const changed = () => {
      const sel = document.getSelection?.();
      const inside = !!sel && sel.rangeCount > 0 && !!el && el.contains(sel.anchorNode) && el.contains(sel.focusNode);
      if (inside) picked.current = sel!.toString();
    };
    document.addEventListener("selectionchange", changed);
    return () => document.removeEventListener("selectionchange", changed);
  }, [text]);
  if (text === null) return null;
  const close = () => app.setOverlay({ select: null });
  return (
    <div class="scrim" onMouseDown={close}>
      <div class={"sheet" + (app.phone ? " bottom" : "")} role="dialog" aria-label="Select text" onMouseDown={(e) => e.stopPropagation()}>
        <div class="sheet-title">Select text</div>
        <pre ref={pre} class="select-text">{text}</pre>
        <div class="prompt-actions">
          <button type="button" class="btn" onClick={close}>
            Close
          </button>
          <button type="button" class="btn primary" onClick={() => app.setOverlay({ select: null, copy: picked.current || text })}>
            Copy
          </button>
        </div>
      </div>
    </div>
  );
}

// ---- This browser: what only the page can do (a browser's own push opt-in, unpairing it) ----

function DeviceButton() {
  const app = useApp();
  return (
    <button type="button" class={app.phone ? "device-btn phone" : "device-btn"} aria-label="This browser" title="This browser" onClick={() => app.setOverlay({ device: true })}>
      <Icon name="browser" size={16} />
    </button>
  );
}

export function DeviceSheet() {
  const app = useApp();
  const [unpair, setUnpair] = useState<"idle" | "confirm" | "busy" | "failed">("idle");
  if (!app.overlay.device) return null;
  const close = () => {
    setUnpair("idle");
    app.setOverlay({ device: false });
  };
  const confirming = unpair !== "idle";
  const busy = unpair === "busy";
  return (
    <div class="scrim" onMouseDown={close} onKeyDown={(e) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      if (confirming && !busy) setUnpair("idle");
      else close();
    }}>
      <div class={"sheet device-sheet" + (app.phone ? " bottom" : "")} role="dialog" aria-label="This browser" onMouseDown={(e) => e.stopPropagation()}>
        <div class="sheet-title">This browser</div>
        <div class="device-sub">These settings apply only to this browser.</div>
        <TextSizeRow />
        <PushRow />
        <div class="device-row">
          <span class="device-text">
            <span class="device-title">{confirming ? "Unpair this browser?" : "Pairing"}</span>
            <span class="device-sub">Unpairing removes this browser’s access and notifications. You’ll need a new code to reconnect.</span>
            {unpair === "failed" && <span class="device-sub error-ink" role="alert">Still paired. Check your connection and try again.</span>}
          </span>
          {!confirming && <button type="button" class="btn small danger" onClick={() => setUnpair("confirm")}>Unpair…</button>}
        </div>
        {confirming && (
          <div class="prompt-actions">
            <button type="button" class="btn" disabled={busy} onClick={() => setUnpair("idle")}>Cancel</button>
            <button type="button" class="btn danger" disabled={busy} onClick={async () => {
              setUnpair("busy");
              if (!(await app.unpair())) setUnpair("failed");
            }}>
              {busy ? "Unpairing…" : "Unpair"}
            </button>
          </div>
        )}
        <div class="prompt-actions">
          <button type="button" class="btn" onClick={close}>Close</button>
        </div>
      </div>
    </div>
  );
}

// Terminal text smaller / larger (every terminal on this page, kept in this browser; ⌘- ⌘= and a
// two-finger pinch do the same).
function TextSizeRow() {
  const [, tick] = useReducer((x: number) => x + 1, 0);
  const size = termFontSize();
  const step = (d: number) => {
    setTermFont(termFontSize() + d);
    tick(0);
  };
  return (
    <div class="device-row">
      <span class="device-text">
        <span class="device-title">Terminal text</span>
        <span class="device-sub">{size} px</span>
      </span>
      <button type="button" class="btn small" aria-label="Text smaller" disabled={size <= TERM_FONT_MIN} onClick={() => step(-1)}>
        A−
      </button>
      <button type="button" class="btn small" aria-label="Text larger" disabled={size >= TERM_FONT_MAX} onClick={() => step(1)}>
        A+
      </button>
    </div>
  );
}

const PUSH_HINT: Record<PushSupportState, string> = {
  ready: "Alerts on this device when an agent waits for you or hits an error.",
  insecure: "Push needs HTTPS: open Deckhand over HTTPS (for example, Tailscale Serve).",
  "ios-install-needed": "On iOS, add Deckhand to your Home Screen (Share › Add to Home Screen) and open it from there.",
  unsupported: "This browser has no Web Push.",
  denied: "Notifications are blocked for this site in the browser's settings.",
};

// Push notifications for this paired browser: Enable or Disable, and a test once enabled. Each runs
// from the user's tap (the browser asks permission only for a user gesture).
function PushRow() {
  const app = useApp();
  const [support, setSupport] = useState<PushSupportState>(() => pushSupportState(currentPushEnv()));
  const [on, setOn] = useState<boolean | null>(null); // null: still reading
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");
  const [attempt, retry] = useReducer((x: number) => x + 1, 0);
  useEffect(() => {
    if (support !== "ready") return;
    setErr("");
    let live = true;
    (async () => {
      const cfg = await fetchPushConfig();
      if (!cfg.ok) {
        if (live) setErr(cfg.error ?? "Could not read the push setup");
        return;
      }
      let local = false;
      try {
        local = !!(await (await navigator.serviceWorker?.getRegistration?.("/"))?.pushManager?.getSubscription?.());
      } catch {}
      if (live) setOn(!!cfg.data?.subscribed && local);
    })();
    return () => {
      live = false;
    };
  }, [attempt]);
  const act = async (what: "toggle" | "test") => {
    setBusy(true);
    setErr("");
    const r = what === "test" ? await sendTestPush() : on ? await disablePush() : await enablePush();
    setBusy(false);
    if (!r.ok) {
      if (r.denied) setSupport("denied");
      else setErr(r.error ?? "Could not update notifications. Try again.");
      return;
    }
    if (what === "test") return app.toast("Test notification sent");
    setOn(!on);
    app.toast(on ? "Push notifications disabled" : "Push notifications enabled");
  };
  const loading = support === "ready" && on === null && !err;
  return (
    <div class="device-row device-push">
      <span class="device-text">
        <span class="device-title">Push notifications</span>
        <span class={"device-sub" + (err ? " error-ink" : "")} aria-live="polite">{err || (loading ? "Checking notifications…" : busy ? "Updating notifications…" : PUSH_HINT[support])}</span>
      </span>
      {support === "ready" && err && on === null ? (
        <button type="button" class="btn small" onClick={() => retry(0)}>Retry</button>
      ) : support === "ready" ? (
        <>
          {on ? (
            <button type="button" class="btn small" disabled={busy} onClick={() => act("test")}>
              Test
            </button>
          ) : null}
          <button type="button" class={"btn small" + (on ? "" : " primary")} disabled={busy || on === null} onClick={() => act("toggle")}>
            {on ? "Disable" : "Enable"}
          </button>
        </>
      ) : null}
    </div>
  );
}
