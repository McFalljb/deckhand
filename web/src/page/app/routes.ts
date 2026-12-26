// The links of notifications: `/#s/ses_5` is a session, and `/#deck` is none. A link says where to go, and never does anything else.

import { listenRoutes } from "../../app/nav.ts";
import type { SessionId } from "../../net/protocol.ts";
import type { Page, Place } from "../store/page.ts";

/** `undefined`: it names no place. */
export function destination(hash: string): Place | undefined {
  if (hash === "#deck") return null;
  const session = /^#s\/(ses_[1-9]\d{0,18}(?:@[0-9a-f]{16})?)$/.exec(hash)?.[1];
  return session ? { session: session as SessionId, tab: null } : undefined;
}

type Around = Parameters<typeof listenRoutes>[0] & Pick<Window, "history" | "location">;
/** The page goes to where it was opened, and to each notification that is tapped later. If no link is live, it does so then. */
export function followRoutes(page: Page, win: Around, sw: Parameters<typeof listenRoutes>[1]): () => void {
  const go = (hash: string) => {
    const to = destination(hash);
    if (to === undefined) return;
    // (else it would go there again whenever it is loaded anew)
    win.history.replaceState(null, "", win.location.pathname + win.location.search);
    if (to) page.toSession(to.session);
    else page.toPage("now");
  };
  go(win.location.hash);
  return listenRoutes(win, sw, go);
}
