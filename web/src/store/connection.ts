// Who has the view (docs/PROTOCOL.md §5b: one viewer at a time). The page never fights the Mac's
// window for it: losing it is immediate, and only the user's tap on Take view here asks for it
// back (a reconnect, a wake or a notification never does). Until the link says it is here, nothing
// is sent. Pure transitions, so every order of them is tested (tests/view.test.ts).

import type { LinkStatus } from "../link.ts";
import type { Connection } from "./types.ts";

export type ConnectionEvent = LinkStatus | { kind: "take" } | { kind: "wait" };

export function connectionNext(c: Connection, e: ConnectionEvent): Connection {
  switch (e.kind) {
    case "connecting":
    case "reconnecting":
      return { ...c, phase: e.kind };
    case "up":
      // regained only by the user's own take
      if (!c.owner && !c.taking) return { ...c, phase: "displaced" };
      return { ...c, phase: "up", by: "", why: "", owner: true, taking: false, waiting: false, epoch: c.owner ? c.epoch : c.epoch + 1 };
    case "displaced":
    case "stopped":
    case "unpaired":
      return {
        ...c,
        phase: e.kind,
        by: e.kind === "displaced" ? e.by : "",
        why: e.kind === "stopped" ? e.why : "",
        owner: false,
        taking: false,
        waiting: false,
        epoch: c.owner ? c.epoch + 1 : c.epoch,
      };
    case "take":
      return { ...c, taking: true };
    case "wait":
      return c.phase === "displaced" ? { ...c, waiting: true } : c;
  }
}

// May this page act now: the link is up and the view is here.
export const canAct = (c: Connection): boolean => c.phase === "up" && c.owner;

// A decision the user began at `epoch` (a clipboard prompt, a confirmation) still holds.
export const stillMine = (c: Connection, epoch: number): boolean => canAct(c) && c.epoch === epoch;
