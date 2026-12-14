// The page: pairing, the link's status, then the sidebar, Atlas and a session: side by side on a
// desktop, one screen at a time on a phone. One Preact tree; state renders at most once a frame.

import { render } from "preact";
import { useEffect, useMemo, useReducer, useRef, useState } from "preact/hooks";
import { pairKey, unpair, whoami } from "../api.ts";
import { Link, type LinkStatus, type Result, type WindowRequest } from "../link.ts";
import { AppCtx, textSizeKey, useApp, wishes, type App, type Overlay, type ToastAction } from "./ctx.ts";
import { go, listenRoutes, parseHash, type NavSetters } from "./nav.ts";
import { Deck } from "./Deck.tsx";
import { Bell } from "./Bell.tsx";
import { ConfirmBar, CopySheet, LinkSheet, Menu, Sheet, Toasts, type ToastItem } from "./Overlays.tsx";
import { PanelsSheet, PhoneHome, PhoneSession, SelectSheet } from "./Phone.tsx";
import { AtlasPage } from "./AtlasPage.tsx";
import { fitFor, focusedFit, setTermFont, termFontSize } from "./Term.tsx";
import { pairScreen } from "../ui/pair.ts";
import { forgetTypingMode, initialPhoneScreen } from "./phone.ts";
import { storageGet, storageRemove } from "../ui/dom.ts";
import { UiTreeClient } from "../uitree/store.ts";
import { UiTreeHost } from "../uitree/Host.tsx";

const PHONE = "(max-width: 760px)";
const NO_OVERLAY: Overlay = { menu: null, bell: false, sheet: null, link: null, copy: null, atlas: false, panels: null, select: null };

// away's n: each time it is shown (its key: a new one starts with its button not busy)
type Screen = { kind: "pair" } | { kind: "away"; n: number; title: string; text: string; button: string; act: () => void } | { kind: "main" };
let awayShown = 0;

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
  const [route, setRoute] = useState<App["route"]>(() => parseHash(location.hash));
  const toastId = useRef(0);
  const initialRouteDone = useRef(false);
  // every way to a route (go, a link or push tap): it shows, over Atlas too (nav.ts)
  const nav: NavSetters = { setRoute, setOverlay: setOverlayState, done: () => void (initialRouteDone.current = true) };
  // a browser left in the old saved text-box mode types straight in again, once (phone.ts)
  useEffect(() => {
    if (forgetTypingMode({ get: storageGet, remove: storageRemove }))
      toast("Typing goes straight into the terminal again. The text box is in the session menu (⋯).");
  }, []);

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
          if (ui.supported) ui.start(); // the core serves a UI tree: ask for it (again after a reconnect)
          tick(0);
        },
      }),
    [],
  );
  const ui = useMemo(
    () =>
      new UiTreeClient(link, {
        profile: () => (window.matchMedia(PHONE).matches ? "compact" : "desktop"),
        viewport: () => ({ w: window.innerWidth, h: window.innerHeight, scale: window.devicePixelRatio || 1 }),
      }),
    [link],
  );
  useEffect(() => ui.subscribe(() => tick(0)), [ui]);
  useEffect(() => ui.setProfile(phone ? "compact" : "desktop"), [phone]);

  function onStatus(s: LinkStatus) {
    setReconnecting(s.kind === "reconnecting");
    // handoff: a page without the view sends no UI events; only a user's take gives it back (link.ts)
    if (s.kind === "up") ui.setControlled(true);
    else if (s.kind === "displaced" || s.kind === "stopped" || s.kind === "unpaired") ui.setControlled(false);
    switch (s.kind) {
      case "up":
        setScreen((x) => (x.kind === "away" ? { kind: "main" } : x));
        break;
      case "displaced":
        // by "": this Mac's window has the view (it took it back, or it was there when this page
        // connected on its own: a connect never takes it from the Mac without the user)
        setScreen(
          s.by
            ? {
                kind: "away",
                n: ++awayShown,
                title: s.by,
                text: "Your sessions keep running. Take them back to show them here (the other window lets go).",
                button: "Take back",
                act: () => link.takeBack(),
              }
            : {
                kind: "away",
                n: ++awayShown,
                title: "Your Mac is showing these sessions",
                text: "Your sessions keep running. View them here to show them in this browser (the Mac window lets go).",
                button: "View here",
                act: () => link.takeBack(),
              },
        );
        break;
      case "unpaired":
        setScreen({ kind: "pair" });
        break;
      case "stopped":
        // Try again is the user's: it takes the view here, from the Mac's window too
        setScreen({ kind: "away", n: ++awayShown, title: "Disconnected", text: s.why, button: "Try again here", act: () => link.takeBack() });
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

  // the phone's width, its visible height (the keyboard takes part of it), the hash route
  useEffect(() => {
    const mq = window.matchMedia(PHONE);
    const onMq = () => setPhone(mq.matches);
    const unlisten = listenRoutes(window, navigator.serviceWorker, nav);
    mq.addEventListener("change", onMq);
    const vv = () => {
      const v = window.visualViewport;
      document.documentElement.style.setProperty("--vvh", `${v ? v.height : window.innerHeight}px`);
      document.documentElement.style.setProperty("--vvtop", `${v ? Math.max(0, v.offsetTop) : 0}px`);
    };
    window.visualViewport?.addEventListener("resize", vv);
    window.visualViewport?.addEventListener("scroll", vv);
    window.addEventListener("resize", vv);
    vv();
    // terminal text size: ⌘= ⌘- ⌘0 (Ctrl+Shift off a Mac), never the page's zoom
    const onKey = (e: KeyboardEvent) => {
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

  // Attention-first Deck on phone open: one-shot on default root route once initial state is ready.
  useEffect(() => {
    if (screen.kind !== "main") return;
    const res = initialPhoneScreen({
      phone,
      ready: link.store.ready,
      web: link.store.web,
      hash: location.hash,
      currentScreen: route.screen,
      alreadyResolved: initialRouteDone.current,
    });
    if (res.resolved) initialRouteDone.current = true;
    if (res.nextScreen && res.nextScreen !== route.screen) {
      setRoute((r) => ({ ...r, screen: res.nextScreen! }));
    }
  }, [screen.kind, phone, link.store.ready, link.store.web, route.screen]);

  const app: App = {
    link,
    store: link.store,
    phone,
    ui,
    async run(command: object): Promise<Result> {
      const r = await link.run(command);
      // needs_confirmation by the user: it waits in the confirmation bar, from state
      if (!r.ok && r.error !== "needs_confirmation" && r.error !== "not connected") toast(r.error || "That did not work", true);
      return r;
    },
    toast,
    overlay,
    setOverlay: (o) => setOverlayState((x) => ({ ...x, ...o })),
    route,
    go: (r) => go(nav, location, route, r),
    fit: focusedFit,
    wish(key, value) {
      wishes.set(key, { v: value, at: performance.now() });
      tick(0);
      window.setTimeout(() => tick(0), 3100); // the wish lapses: draw the state's value
    },
    async unpair() {
      await unpair();
      location.hash = "";
      location.reload();
    },
  };

  return (
    <AppCtx.Provider value={app}>
      {screen.kind === "pair" ? (
        <PairHost
          onPaired={() => {
            setScreen({ kind: "main" });
            link.start(true); // just paired: the user wants the sessions here
          }}
        />
      ) : screen.kind === "away" ? (
        <Away key={screen.n} s={screen} />
      ) : (
        <Main />
      )}
      {reconnecting && screen.kind === "main" ? (
        <div class="status-line" role="status" aria-live="polite">
          <span class="status-dot" aria-hidden="true" />
          Reconnecting…
        </div>
      ) : null}
      {screen.kind === "main" ? (
        <>
          <ConfirmBar />
          {overlay.bell ? <Bell /> : null}
          <Menu />
          <Sheet />
          <LinkSheet />
          <CopySheet />
          <PanelsSheet />
          <SelectSheet />
        </>
      ) : null}
      <Toasts items={toasts} />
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
  return (
    <div class="away">
      <div class="away-box">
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

// A phone: the sidebar (or the Deck) or a session, Atlas over either. A desktop: the sidebar
// beside a session, the Deck or Atlas.
export function Main() {
  const app = useApp();
  const { store } = app;
  if (!store.ready) return <div class="loading">Connecting…</div>;
  const stale = store.stale || app.link.status.kind === "reconnecting";
  if (app.ui?.tree) {
    return (
      <div class={"main-shell" + (stale ? " stale" : "")}>
        <UiTreeHost client={app.ui} />
      </div>
    );
  }
  const session = app.route.screen === "session" && app.route.session ? <PhoneSession id={app.route.session} /> : null;
  return (
    <div class={"main-shell" + (stale ? " stale" : "")}>
      {app.phone ? (
        <>
          {session ?? <PhoneHome />}
          {app.overlay.atlas ? <AtlasPage phone /> : null}
        </>
      ) : (
        <div class="window">
          <PhoneHome />
          <div class="centre">{app.overlay.atlas ? <AtlasPage /> : (session ?? <Deck />)}</div>
        </div>
      )}
    </div>
  );
}
