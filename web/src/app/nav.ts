// A notification's destination (a push's URL: /#s/<id> a session, /#deck no session): the core
// command that shows it in the core's UI tree. It reaches the page by the hash (the page opened at
// it, or a hashchange) or, for the URL already showing, by the service worker's message (the same
// URL fires no hashchange). A destination is never permission to move control: App.tsx runs it only
// while this page has the view (HandoffGuard), else keeps it until the user takes the view back.

// The message sw.js posts when a tapped notification's URL is the one already showing.
export const SW_NAVIGATE = "deckhand:navigate";

// The command a hash asks for, or null (none: the hash names no destination).
export function routeCommand(hash: string): { type: "focus_session"; session: number } | { type: "show_no_session" } | null {
  const [kind, a] = hash.replace(/^#/, "").split("/");
  const id = Number(a);
  if (kind === "s" && Number.isSafeInteger(id) && id > 0) return { type: "focus_session", session: id };
  if (kind === "deck") return { type: "show_no_session" };
  return null;
}

// The destination waiting for the view: the latest one offered, run once, and only while this page
// has the view (a reconnect or a wake alone never gives it back: HandoffGuard).
export class PendingRoute {
  private hash = "";
  offer(hash: string): void {
    this.hash = routeCommand(hash) ? hash : "";
  }
  get waiting(): boolean {
    return this.hash !== "";
  }
  take(hasView: boolean): ReturnType<typeof routeCommand> {
    if (!hasView || !this.hash) return null;
    const c = routeCommand(this.hash);
    this.hash = "";
    return c;
  }
}

// Takes the waiting destination (PendingRoute.take) and, when one is taken, clears it from the URL
// (path and query kept): a reload (a core update, Reload page) never runs it again and so never
// moves the shared view back to an old notification's session.
type Win = { location: { hash: string; pathname: string; search: string }; history: { replaceState(state: unknown, title: string, url: string): void } };
export function takeRoute(route: PendingRoute, hasView: boolean, win: Win): ReturnType<typeof routeCommand> {
  const c = route.take(hasView);
  if (c && win.location.hash) win.history.replaceState(null, "", win.location.pathname + win.location.search);
  return c;
}

type Target = { addEventListener(t: string, f: (e: any) => void): void; removeEventListener(t: string, f: (e: any) => void): void };

// hashchange and the service worker's message, each to onRoute with the page's hash; returns the
// unlisten.
export function listenRoutes(win: Target & { location: { hash: string } }, sw: Target | undefined, onRoute: (hash: string) => void): () => void {
  const onHash = () => onRoute(win.location.hash);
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
