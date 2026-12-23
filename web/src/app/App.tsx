// The page: pairing, who has the view, and the compact or desktop layout over the store, with what
// stands over either. The layout follows the page's width alone (compact below 768 px).

import { render } from "preact";
import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import { pairKey, whoami } from "../api.ts";
import tile from "../../../assets/icon/deckhand.svg";
import { Client } from "../net/client.ts";
import { app as store } from "../store/app.ts";
import { canAct } from "../store/connection.ts";
import { shallow, useApp } from "../store/hooks.ts";
import { applyLook, resolveMode, resolveTheme } from "../theme.ts";
import { Button, cx } from "../ui/kit.tsx";
import { pairScreen } from "../ui/pair.ts";
import { Palette } from "../views/Palette.tsx";
import { Compact } from "./Compact.tsx";
import { ClientCtx, covering, paletteKey, textSizeKey, useClient } from "./ctx.ts";
import { Desktop } from "./Desktop.tsx";
import { Drawers } from "./Drawers.tsx";
import { Icon } from "./icons.tsx";
import { listenRoutes, PendingRoute, takeRoute } from "./nav.ts";
import { ConfirmBar, Sheets, Toasts } from "./Sheets.tsx";
import { fitFor, focusedFit, rethemeTerms, setTermFont, termFontSize } from "./Term.tsx";

export const COMPACT = "(max-width: 767.98px)";

export function start(root: HTMLElement) {
  render(<Root />, root);
}

function Root() {
  const client = useMemo(
    () =>
      new Client(store, (tab) => {
        const f = tab === null ? focusedFit() : fitFor(tab);
        return f && { ok: true, cols: f.cols, rows: f.rows, cell: [f.cellW, f.cellH] };
      }),
    [],
  );
  usePage(client);
  // a page with its key opens the link at once (whoami alongside: it renews the cookie); one
  // without asks first whether it is paired
  useEffect(() => {
    const keyed = !!pairKey();
    if (keyed) client.link.start();
    void whoami().then((w) => {
      if (w && !w.paired) client.unpaired();
      else if (!keyed) client.link.start(); // unreachable: the link keeps trying and says so
    });
    return () => client.dispose();
  }, [client]);
  return (
    <ClientCtx.Provider value={client}>
      <Shell />
    </ClientCtx.Provider>
  );
}

// What follows the browser itself: its width, its visible height (a keyboard takes part of it), its
// light or dark, a notification's destination, and the page's keys.
function usePage(client: Client): void {
  useEffect(() => {
    const mq = window.matchMedia(COMPACT);
    const width = () => client.stream.setProfile(mq.matches ? "compact" : "desktop");
    width();
    mq.addEventListener("change", width);
    const vv = window.visualViewport;
    const height = () => {
      document.documentElement.style.setProperty("--vvh", `${vv?.height ?? window.innerHeight}px`);
      document.documentElement.style.setProperty("--vvtop", `${Math.max(0, vv?.offsetTop ?? 0)}px`);
    };
    height();
    vv?.addEventListener("resize", height);
    vv?.addEventListener("scroll", height);
    window.addEventListener("resize", height);
    const onKey = (e: KeyboardEvent) => {
      const s = store.getState();
      if (!canAct(s.connection)) return;
      const inTerminal = !!(e.target as Element | null)?.closest?.(".term");
      if (paletteKey(e, inTerminal)) {
        e.preventDefault();
        e.stopPropagation();
        client.palette(s.ui.palette === null ? "" : null);
        return;
      }
      const d = textSizeKey(e);
      if (d === null) return;
      e.preventDefault(); // never the page's zoom
      setTermFont(d && termFontSize() + d);
    };
    window.addEventListener("keydown", onKey, true);
    return () => {
      mq.removeEventListener("change", width);
      vv?.removeEventListener("resize", height);
      vv?.removeEventListener("scroll", height);
      window.removeEventListener("resize", height);
      window.removeEventListener("keydown", onKey, true);
    };
  }, [client]);

  // a notification's destination runs once this page has the view, never by a reconnect alone
  useEffect(() => {
    const route = new PendingRoute();
    const go = () => {
      const s = store.getState();
      const c = takeRoute(route, canAct(s.connection) && s.rev !== null, window);
      if (c?.type === "focus_session") client.focusSession(c.session);
      else if (c) client.page("now");
    };
    route.offer(location.hash);
    const unlisten = listenRoutes(window, navigator.serviceWorker, (hash) => {
      route.offer(hash);
      go();
    });
    const off = store.subscribe(() => route.waiting && go());
    return () => {
      unlisten();
      off();
    };
  }, [client]);

  const look = useApp((s) => ({ theme: s.settings.theme, appearance: s.settings.appearance, size: s.settings.text_size, still: s.settings.reduce_motion }), shallow);
  useEffect(() => {
    const mq = window.matchMedia("(prefers-color-scheme: light)");
    const apply = () => {
      // before the core's settings came: the browser's own light or dark (theme.gen.css :root)
      if (store.getState().rev === null) return;
      applyLook(resolveTheme(look.theme), resolveMode(look.appearance, mq.matches));
      document.documentElement.dataset.text = look.size ?? "default";
      document.documentElement.dataset.still = look.still ? "1" : "";
      rethemeTerms();
    };
    apply();
    mq.addEventListener("change", apply);
    return () => mq.removeEventListener("change", apply);
  }, [look]);
}

export function Shell() {
  const phase = useApp((s) => s.connection.phase);
  const waiting = useApp((s) => s.connection.waiting);
  const ready = useApp((s) => s.rev !== null);
  if (phase === "unpaired") return <><PairHost /><Toasts /></>;
  if (phase === "stopped" || (phase === "displaced" && !(waiting && ready))) return <><Away /><Toasts /></>;
  if (!ready) return <><Loading /><Toasts /></>;
  return <Main />;
}

function Main() {
  const compact = useApp((s) => s.ui.profile === "compact");
  const inert = useApp((s) => !canAct(s.connection));
  const over = useApp((s) => covering(s.ui));
  const palette = useApp((s) => s.ui.palette !== null);
  return (
    <>
      <Banner />
      {/* a link that is away shows the last view, inert */}
      <div class={cx("flex min-h-0 flex-1 flex-col", inert && "opacity-60")} inert={inert || over} aria-busy={inert}>{compact ? <Compact /> : <Desktop />}</div>
      {inert ? null : (
        <>
          <Drawers />
          {palette ? <Palette /> : null}
          <Sheets />
          <ConfirmBar />
        </>
      )}
      <Toasts />
    </>
  );
}

// The one line that says why the page is inert, and the way back.
function Banner() {
  const client = useClient();
  const phase = useApp((s) => s.connection.phase);
  const taking = useApp((s) => s.connection.taking);
  const by = useApp((s) => s.connection.by);
  const error = useApp((s) => s.connection.viewError);
  if (error && phase === "up") {
    return (
      <div role="alert" class="flex shrink-0 items-center gap-2 bg-danger-subtle px-3 py-1 pt-(--safe-top) text-md">
        <span class="flex-1">{error} Your sessions keep running.</span>
        <Button onClick={() => location.reload()}>Reload page</Button>
      </div>
    );
  }
  if (phase === "up") return null;
  if (phase === "displaced") {
    return (
      <div role="status" class="flex shrink-0 items-center gap-2 border-b border-default bg-elevated px-3 py-1 pt-(--safe-top) text-md">
        <span class="min-w-0 flex-1">{by || "Your Mac is showing these sessions"}. This page is not updating.</span>
        <Button intent="primary" disabled={taking} onClick={() => client.take()}>Take view here</Button>
      </div>
    );
  }
  return (
    <div role="status" class="flex shrink-0 items-center gap-2 border-b border-default bg-elevated px-3 py-2 pt-(--safe-top) text-md">
      <Icon name="offline" size={16} />
      Reconnecting…
    </div>
  );
}

function PairHost() {
  const client = useClient();
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => box.current!.replaceChildren(pairScreen(() => client.paired())), []);
  return <div class="flex min-h-0 flex-1 overflow-auto" ref={box} />;
}

// Another window has the view, or the core ended this one: nothing is taken back without a tap.
function Away() {
  const client = useClient();
  const { phase, by, why, taking } = useApp((s) => s.connection);
  const ready = useApp((s) => s.rev !== null);
  const displaced = phase === "displaced";
  return (
    <main class="grid min-h-0 flex-1 place-items-center overflow-auto p-6">
      <div class="flex w-full max-w-sm flex-col gap-3 text-center">
        {displaced ? <img class="self-center" src={tile} alt="" width="112" height="112" /> : null}
        <h1 class="text-xl font-semibold">{displaced ? by || "Your Mac is showing these sessions" : "Disconnected"}</h1>
        <p class="text-md text-secondary">{displaced ? "Your sessions keep running. Take the view to use them here: the other window lets go." : why}</p>
        <Button intent="primary" disabled={taking} onClick={() => client.take()}>{taking ? "Connecting…" : displaced ? "Take view here" : "Try again here"}</Button>
        {displaced && ready ? <Button disabled={taking} onClick={() => client.wait()}>Keep it there</Button> : null}
      </div>
    </main>
  );
}

function Loading() {
  const phase = useApp((s) => s.connection.phase);
  const error = useApp((s) => s.connection.viewError);
  const [slow, setSlow] = useState(false);
  useEffect(() => {
    const t = setTimeout(() => setSlow(true), 8000);
    return () => clearTimeout(t);
  }, []);
  return (
    <main class="grid min-h-0 flex-1 place-items-center p-6" role="status">
      <div class="flex flex-col items-center gap-3 text-center text-md text-secondary">
        <p>{error || (phase === "up" ? "Loading your sessions…" : "Connecting…")}</p>
        {error || slow ? <Button onClick={() => location.reload()}>Reload page</Button> : null}
      </div>
    </main>
  );
}
