// The page's routes (the hash: #s/<id>, #deck, else home) and every way to one: a click (go), a
// link or push tap that changes the hash (hashchange), and a push tap for the route already
// showing (the service worker's message: the same URL fires no hashchange). Each goes through
// navigate, which shows the route and closes this page's Atlas drawn over it.
import type { App, Overlay } from "./ctx.ts";

type Route = App["route"];

// What navigate changes in the page (App.tsx Root's state).
export interface NavSetters {
  setRoute(r: Route): void;
  setOverlay(f: (o: Overlay) => Overlay): void;
  done(): void; // the user went somewhere: the first-open landing (initialPhoneScreen) is over
}

// Atlas is drawn over the route, so going to one closes it and what was asked for shows. The
// other overlays stay (the Panels sheet Answer opens).
export function routed(o: Overlay): Overlay {
  return o.atlas ? { ...o, atlas: false } : o;
}

export function navigate(s: NavSetters, next: Route): void {
  s.done();
  s.setRoute(next);
  s.setOverlay(routed);
}

export function parseHash(hash: string): Route {
  const [kind, a] = hash.replace(/^#/, "").split("/");
  if (kind === "s" && Number(a)) return { screen: "session", session: Number(a), project: 0 };
  if (kind === "deck") return { screen: "deck", session: 0, project: 0 };
  return { screen: "home", session: 0, project: 0 };
}

export function hashFor(r: Route): string {
  return r.screen === "session" && r.session ? `s/${r.session}` : r.screen === "deck" ? "deck" : "";
}

// App.go: the hash follows (a link, Back), then the route shows.
export function go(s: NavSetters, loc: { hash: string }, current: Route, r: Partial<Route>): void {
  const next = { ...current, ...r };
  const hash = hashFor(next);
  if (loc.hash.replace(/^#/, "") !== hash) loc.hash = hash;
  navigate(s, next);
}

// The message sw.js posts when a tapped notification's URL is the one already showing.
export const SW_NAVIGATE = "deckhand:navigate";

type Target = { addEventListener(t: string, f: (e: any) => void): void; removeEventListener(t: string, f: (e: any) => void): void };

// hashchange and the service worker's message, each to navigate; returns the unlisten.
export function listenRoutes(win: Target & { location: { hash: string } }, sw: Target | undefined, s: NavSetters): () => void {
  const onHash = () => navigate(s, parseHash(win.location.hash));
  const onMessage = (e: { data?: { type?: string } }) => {
    if (e.data?.type === SW_NAVIGATE) onHash();
  };
  win.addEventListener("hashchange", onHash);
  sw?.addEventListener("message", onMessage);
  return () => {
    win.removeEventListener("hashchange", onHash);
    sw?.removeEventListener("message", onMessage);
  };
}
